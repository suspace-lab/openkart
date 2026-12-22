//! Resident event template instances. Geometry/textures stay shared; each live
//! occurrence owns its source clocks, material controllers and mutable morphs.
use super::*;
#[derive(Clone)]
struct Template {
    source: usize,
    actor: usize,
    node: usize,
    local: [f64; 16],
}
#[derive(Clone)]
struct Instance {
    template: u32,
    source: usize,
    active: Option<(u32, u32)>,
}
#[derive(Clone)]
pub(super) struct Events {
    pub owner: u32,
    templates: BTreeMap<u32, Template>,
    instances: Vec<Instance>,
    order: Vec<usize>,
}
impl Events {
    pub(super) fn includes_draw(&self, source: DrawSource) -> bool {
        match source {
            DrawSource::Event { scene, .. } => self.order.contains(&scene),
            _ => true,
        }
    }
}
pub(crate) fn event_evidence(instance: &SceneInstance, submitted: impl Fn(usize) -> u32) -> Option<[usize; 3]> {
    let events = instance.events.as_ref()?;
    let indices = instance.draws.iter().enumerate().filter_map(|(index, draw)| {
        matches!(draw.source, DrawSource::Event { .. }).then(|| submitted(index) as usize)
    }).sum();
    Some([events.templates.len(), events.order.len(), indices])
}

pub(crate) fn track_event_owner(instance: &SceneInstance) -> Option<u32> {
    instance.events.as_ref().map(|events| events.owner)
}

pub fn event_sources(
    world: &mut World,
    view: u32,
    owner: u32,
    bindings: &[u32],
) -> Result<(), RuntimeError> {
    if bindings.is_empty() || bindings.len() % 4 != 0 || bindings.len() / 4 > 32 {
        return Err(error("Event template bindings"));
    }
    crate::process_fx::validate_kind(world, owner, "event-effects")?;
    let model =
        crate::world_scene::get_model(world, view).ok_or_else(|| error("Stale event view"))?;
    simulation::validate(world, model.session)?;
    if model.view.sealed || model.instance.events.is_some() {
        return Err(error("Event template bank sealed"));
    }
    let mut templates = BTreeMap::new();
    let mut instances = vec![];
    let mut sources = std::collections::BTreeSet::new();
    for row in bindings.chunks_exact(4) {
        let (source, actor, node) = (row[1] as usize, row[2] as usize, row[3] as usize);
        if row[0] == 0
            || source >= model.instance.sources.len()
            || actor >= model.instance.actors.len()
            || node >= super::actor(world, view, actor)?.matrices.len()
            || !sources.insert(source)
            || templates.contains_key(&row[0])
        {
            return Err(error("Event template actor/source"));
        }
        templates.insert(
            row[0],
            Template {
                source,
                actor,
                node,
                local: model.instance.sources[source].parent,
            },
        );
        instances.push(Instance {
            template: row[0],
            source,
            active: None,
        });
    }
    let session = model.session;
    let expected = crate::process_fx::event_templates(world, owner)?
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    if expected != templates.keys().copied().collect() {
        return Err(error("Event template coverage missing"));
    }
    crate::process_fx::bind_event_owner(world, owner, session)?;
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    for template in templates.values() {
        model.instance.sources[template.source].visible = false;
        for draw in &mut model.instance.draws {
            if draw.source == DrawSource::Scene(template.source) {
                draw.source = DrawSource::Event {
                    scene: template.source,
                    actor: template.actor,
                };
            }
        }
    }
    model.instance.events = Some(Events {
        owner,
        templates,
        instances,
        order: vec![],
    });
    Ok(())
}
fn instance(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    template: &Template,
    scene: u32,
) -> Result<usize, &'static str> {
    let start = (
        model.instance.sources.len(),
        model.instance.controllers.len(),
        model.instance.geometries.len(),
        model.instance.materials.len(),
        model.instance.draws.len(),
        model.instance.animations.len(),
        model.instance.morphs.len(),
        model.instance.edges.len(),
    );
    let result = (|| {
        let mut source = model.instance.sources[template.source].clone();
        source.scene = scene;
        source.retired = false;
        source.visible = false;
        let mut controllers = BTreeMap::<usize, usize>::new();
        let mut materials = BTreeMap::<usize, usize>::new();
        let mut geometry = BTreeMap::<usize, usize>::new();
        fn clone_controller(
            id: usize,
            model: &mut ModelParts<'_, impl AssetAccess>,
            ids: &mut BTreeMap<usize, usize>,
        ) -> usize {
            *ids.entry(id).or_insert_with(|| {
                let next = model.instance.controllers.len();
                model
                    .instance
                    .controllers
                    .push(model.instance.controllers[id].clone());
                next
            })
        }
        for id in &mut source.visibility {
            if *id >= 0 {
                *id = clone_controller(*id as usize, model, &mut controllers) as i32;
            }
        }
        let drawings = model
            .instance
            .draws
            .iter()
            .filter(|draw| draw.source.scene() == Some(template.source))
            .cloned()
            .collect::<Vec<_>>();
        for mut draw in drawings {
            crate::scene_budget::draw_growth(model.instance.draws.len(), 1)?;
            draw.source = DrawSource::Event {
                scene: start.0,
                actor: template.actor,
            };
            draw.material = *materials.entry(draw.material).or_insert_with(|| {
                let next = model.instance.materials.len();
                let material = model.instance.materials[draw.material].clone();
                model.instance.materials.push(material);
                next
            });
            if model.instance.geometries[draw.geometry].dynamic {
                draw.geometry = *geometry.entry(draw.geometry).or_insert_with(|| {
                    let next = model.instance.geometries.len();
                    model
                        .instance
                        .geometries
                        .push(model.instance.geometries[draw.geometry].clone());
                    next
                });
            }
            model.instance.draws.push(draw);
        }
        let animations = model
            .instance
            .animations
            .iter()
            .filter(|a| a.source == template.source)
            .cloned()
            .collect::<Vec<_>>();
        for mut animation in animations {
            animation.source = start.0;
            animation.material = *materials
                .get(&animation.material)
                .ok_or("Event animated material binding")?;
            for id in &mut animation.controllers {
                if *id >= 0 {
                    *id = clone_controller(*id as usize, model, &mut controllers) as i32;
                }
            }
            model.instance.animations.push(animation);
        }
        for mut morph in model
            .instance
            .morphs
            .iter()
            .filter(|m| m.source == template.source)
            .cloned()
            .collect::<Vec<_>>()
        {
            morph.source = start.0;
            morph.morph.instance_geometry(
                *geometry
                    .get(&morph.morph.geometry)
                    .ok_or("Event morph instance geometry")?,
            );
            model.instance.morphs.push(morph);
        }
        for mut edge in model
            .instance
            .edges
            .iter()
            .filter(|e| e.source == template.source)
            .cloned()
            .collect::<Vec<_>>()
        {
            edge.source = start.0;
            edge.body = *geometry.get(&edge.body).unwrap_or(&edge.body);
            edge.geometry = edge.geometry.map(|id| *geometry.get(&id).unwrap_or(&id));
            model.instance.edges.push(edge);
        }
        if let Some(bank) = &source.bank {
            source.bank = Some(bank.deep_clone(&mut scenes.banks, &geometry, &materials)?);
        }
        model.instance.sources.push(source);
        Ok(start.0)
    })();
    match result {
        Ok(source) => {
            model.instance.owned_scenes.push(scene);
            model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
            Ok(source)
        }
        Err(error) => {
            model.instance.sources.truncate(start.0);
            model.instance.controllers.truncate(start.1);
            model.instance.geometries.truncate(start.2);
            model.instance.materials.truncate(start.3);
            model.instance.draws.truncate(start.4);
            model.instance.animations.truncate(start.5);
            model.instance.morphs.truncate(start.6);
            model.instance.edges.truncate(start.7);
            Err(error)
        }
    }
}
/// Continuation facts only. All clocks, slots and visibility stay in the
/// resident SceneInstance. Rows are the original owned ProcessFX observation.
#[derive(Resource, Default)]
pub(crate) struct EventWork {
    view: Option<u32>,
    rows: Vec<crate::process_fx::EventSceneFrame>,
    cursor: usize,
    initialized: bool,
    growth: Option<EventGrowth>,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct EventGrowth {
    pub view: u32,
    pub template: u32,
}
impl EventWork {
    pub(crate) fn pending(&self) -> Option<EventGrowth> {
        self.growth
    }
    pub(crate) fn cancel(&mut self) {
        self.view = None;
        self.rows.clear();
        self.cursor = 0;
        self.initialized = false;
        self.growth = None;
    }
}
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct EventPreparation<'w, 's> {
    access: super::preparation::Preparation<'w, 's>,
    effects: Option<Res<'w, crate::process_fx::FxOwners>>,
    work: ResMut<'w, EventWork>,
}
impl EventPreparation<'_, '_> {
    pub(crate) fn refresh(&mut self, view: u32) -> Result<(), RuntimeError> {
        let result = (|| {
            if self.work.view.is_none() {
                let Some(owner) = self.access.event_owner(view)? else {
                    return Ok(());
                };
                let rows = self
                    .effects
                    .as_ref()
                    .ok_or_else(|| error("Event effect owner disposed"))?
                    .event_scenes(owner)?;
                self.work.view = Some(view);
                self.work.rows = rows;
                self.work.cursor = 0;
                self.work.initialized = false;
            } else if self.work.view != Some(view) {
                return Err(error("Reentrant event view preparation"));
            }
            self.work.growth = None;
            let work = &mut *self.work;
            self.access.visit(view, |model, scenes| {
                refresh_rows(view, model, scenes, work).map_err(error)
            })
        })();
        if result.is_err() {
            self.work.cancel();
        }
        result
    }
}
fn refresh_rows(
    view: u32,
    model: &mut ModelFrame<'_>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    work: &mut EventWork,
) -> Result<(), &'static str> {
    let SceneInstance {
        events,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
        ..
    } = model.instance;
    let events = events.as_mut().ok_or("Event bank missing")?;
    if !work.initialized {
        let active = work
            .rows
            .iter()
            .map(|row| row.scene)
            .collect::<std::collections::BTreeSet<_>>();
        for slot in &mut events.instances {
            if slot.active.is_some_and(|(id, _)| !active.contains(&id)) {
                slot.active = None;
            }
            sources[slot.source].visible = false;
        }
        events.order.clear();
        work.initialized = true;
    }
    while work.cursor < work.rows.len() {
        let row = &work.rows[work.cursor];
        let (template_id, scene_id, at_ms) = (row.template, row.scene, row.at_ms);
        if !events.templates.contains_key(&template_id) {
            return Err("Unregistered event template");
        }
        let index = if let Some(index) = events
            .instances
            .iter()
            .position(|slot| slot.active.is_some_and(|(id, _)| id == scene_id))
        {
            index
        } else if let Some(index) = events
            .instances
            .iter()
            .position(|slot| slot.template == template_id && slot.active.is_none())
        {
            index
        } else {
            work.growth = Some(EventGrowth {
                view,
                template: template_id,
            });
            return Ok(());
        };
        let slot = &mut events.instances[index];
        if slot.template != template_id {
            return Err("Event instance template identity");
        }
        if slot.active != Some((scene_id, at_ms)) {
            super::source_command_columns(
                sources,
                geometries,
                materials,
                animations,
                controllers,
                morphs,
                scenes,
                slot.source,
                0,
                at_ms,
                0.,
            )?;
            slot.active = Some((scene_id, at_ms));
        }
        sources[slot.source].visible = true;
        events.order.push(slot.source);
        work.cursor += 1;
    }
    work.cancel();
    Ok(())
}
/// A rare structural transaction, invoked only for an unallocated slot. It
/// clones one template at the original row position; the normal typed system
/// resumes that row afterwards. No existing controller owner leaves its ECS row.
pub(crate) fn admit_growth(world: &mut World) -> Result<(), RuntimeError> {
    let Some(request) = world.resource::<EventWork>().pending() else {
        return Ok(());
    };
    let result = (|| {
        let (template, source_scene) = {
            let model = super::model(world, request.view)?;
            let events = model
                .instance
                .events
                .as_ref()
                .ok_or_else(|| error("Event bank missing"))?;
            let template = events
                .templates
                .get(&request.template)
                .ok_or_else(|| error("Unregistered event template"))?
                .clone();
            let source_scene = model.instance.sources[template.source].scene;
            (template, source_scene)
        };
        let scene = core::scenes::clone_template(world, source_scene).map_err(error)?;
        let compiled = super::preparation::run(world, request.view, |model, scenes| {
            instance(model, scenes, &template, scene)
        })
        .map_err(error);
        let source = match compiled {
            Ok(source) => source,
            Err(failure) => {
                core::scenes::dispose(world, scene);
                return Err(failure);
            }
        };
        let model = super::native_model_mut(world, request.view)?;
        model
            .instance
            .events
            .as_mut()
            .ok_or_else(|| error("Event bank missing"))?
            .instances
            .push(Instance {
                template: request.template,
                source,
                active: None,
            });
        world.resource_mut::<EventWork>().growth = None;
        Ok(())
    })();
    if result.is_err() {
        world.resource_mut::<EventWork>().cancel();
    }
    result
}
pub(super) fn after_actors(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
) -> Result<(), &'static str> {
    if let Some(events) = &model.instance.events {
        for slot in &events.instances {
            if slot.active.is_some() {
                let template = &events.templates[&slot.template];
                model.instance.sources[slot.source].parent = core::matrix_multiply(
                    scenes
                        .actor(model.instance.actors[template.actor])?
                        .matrices[template.node],
                    template.local,
                );
            }
        }
    }
    Ok(())
}
// Optimization note (event-instance-growth): native slots retain independent clocks
// and mutable material/morph state, sharing immutable geometry. GPU cache rebuild
// on rare bank growth is NOT_MEASURED; require overlapping/reused/expired events,
// scene budgets, equal-depth order, recovery and CPU/GPU A/B before compaction.

pub(super) struct DrawOrder {
    anchors: Vec<usize>,
    instances: BTreeMap<usize, usize>,
}
impl DrawOrder {
    pub(super) fn from_visible(instance: &SceneInstance, visible: &[usize]) -> Option<Self> {
        let events = instance.events.as_ref()?;
        let end = instance.draws.len();
        let mut first = vec![end; instance.actors.len()];
        let mut last = vec![None; instance.actors.len()];
        for &id in visible {
            if let DrawSource::Actor(actor) = instance.draws[id].source {
                first[actor] = first[actor].min(id);
                last[actor] = Some(id);
            }
        }
        let mut following = end;
        let mut anchors = vec![end; last.len()];
        for actor in (0..last.len()).rev() {
            anchors[actor] = last[actor].map_or(following, |id| id + 1);
            following = following.min(first[actor]);
        }
        let instances = events
            .order
            .iter()
            .copied()
            .enumerate()
            .map(|(rank, scene)| (scene, rank))
            .collect();
        Some(Self { anchors, instances })
    }

    pub(super) fn key(&self, draw: &Draw, id: usize) -> (usize, bool, usize, usize, usize) {
        match draw.source {
            DrawSource::Event { scene, actor } => (
                self.anchors[actor],
                false,
                actor,
                self.instances[&scene],
                id,
            ),
            _ => (id, true, 0, 0, id),
        }
    }
}

#[cfg(test)]
mod continuation_tests {
    use super::*;
    use bevy::ecs::system::SystemState;
    fn row(scene: u32, template: u32, at_ms: u32) -> crate::process_fx::EventSceneFrame {
        crate::process_fx::EventSceneFrame {
            scene,
            template,
            at_ms,
        }
    }
    fn clock(world: &mut World, scene: u32) -> f64 {
        core::in_world(world, || core::buffer(4, 12, scene, 0, 10, None)).unwrap()[0]
    }
    fn run(world: &mut World) {
        let mut state = SystemState::<EventPreparation>::new(world);
        {
            state.get_mut(world).refresh(7).unwrap();
        }
        state.apply(world);
    }
    #[test]
    fn event_rows_resume_after_real_growth_and_preserve_partial_failure_order() {
        let mut world = World::new();
        let scene = core::in_world(&mut world, || {
            core::prepare();
            let scene = core::batch(&[39], &[1., 0., 1., 0., 0., 1.]).unwrap()[0] as u32;
            let mut metadata = vec![0.; 12];
            metadata[0] = -1.;
            metadata[3] = 0.;
            core::buffer(4, 0, scene, 0, 12, Some(&metadata)).unwrap();
            let mut prs = vec![0.; 32];
            prs[1] = 1.;
            core::buffer(4, 13, scene, 0, 32, Some(&prs)).unwrap();
            scene
        });
        world.init_resource::<Handles>();
        world.init_resource::<crate::actor_model::PoseCollector>();
        world.init_resource::<crate::asset_core_scene::bank::Registry>();
        world.init_resource::<crate::gpu_publication::Queue>();
        world.init_resource::<EventWork>();
        let mut instance = SceneInstance::default();
        instance.sources.push(Source {
            bank: None,
            track_projection: None,
            scene,
            retired: false,
            visible: false,
            sample_hidden: false,
            sample_hidden_callbacks: false,
            placement_started_at: None,
            item_camera: None,
            frozen_publication: false,
            graphics_auto: false,
            parent: ident(),
            parent_inverse: Default::default(),
            parents: vec![-1],
            enabled: vec![1.],
            visibility: vec![-1],
            sky: false,
            ranges: vec![[0., 100.]],
            sprite_world: None,
        });
        instance.events = Some(Events {
            owner: 77,
            templates: BTreeMap::from([(
                1,
                Template {
                    source: 0,
                    actor: 0,
                    node: 0,
                    local: ident(),
                },
            )]),
            instances: vec![Instance {
                template: 1,
                source: 0,
                active: None,
            }],
            order: vec![],
        });
        let entity = world
            .spawn((
                Model { session: 1 },
                SceneAssets::default(),
                instance,
                ViewPacket::default(),
            ))
            .id();
        world.resource_mut::<Handles>().models.insert(7, entity);
        // Supply the owned stage observation directly; no replacement FX/state
        // implementation is involved. Clock and clone operations use real core.
        {
            let mut work = world.resource_mut::<EventWork>();
            work.view = Some(7);
            work.rows = vec![row(100, 1, 10), row(101, 1, 20)];
        }
        let original = world
            .get::<SceneInstance>(entity)
            .unwrap()
            .events
            .as_ref()
            .unwrap() as *const Events as usize;
        run(&mut world);
        assert_eq!(world.resource::<EventWork>().cursor, 1);
        assert_eq!(world.resource::<EventWork>().pending().unwrap().template, 1);
        assert_eq!(clock(&mut world, scene), 10.);
        admit_growth(&mut world).unwrap();
        let clone = world.get::<SceneInstance>(entity).unwrap().sources[1].scene;
        assert_eq!(
            clock(&mut world, clone),
            10.,
            "clone must occur after the first row restart"
        );
        assert_eq!(
            world.get::<ViewPacket>(entity).unwrap().resource_generation,
            1
        );
        run(&mut world);
        assert!(world.resource::<EventWork>().view.is_none());
        assert_eq!(clock(&mut world, scene), 10.);
        assert_eq!(clock(&mut world, clone), 20.);
        let state = world.get::<SceneInstance>(entity).unwrap();
        assert_eq!(state.events.as_ref().unwrap().order, vec![0, 1]);
        assert!(state.sources.iter().all(|source| source.visible));
        assert_eq!(
            state.events.as_ref().unwrap() as *const Events as usize,
            original
        );
        // A subsequent already-allocated row needs no admission and retires the
        // expired slot before publishing the surviving source in original order.
        {
            let mut work = world.resource_mut::<EventWork>();
            work.view = Some(7);
            work.rows = vec![row(101, 1, 20)];
        }
        run(&mut world);
        assert!(world.resource::<EventWork>().pending().is_none());
        assert_eq!(world.query::<&core::SceneColumns>().iter(&world).count(), 2);
        let state = world.get::<SceneInstance>(entity).unwrap();
        assert!(!state.sources[0].visible);
        assert!(state.sources[1].visible);
        assert_eq!(state.events.as_ref().unwrap().order, vec![1]);
        // Exercise the production static-error kernel without invoking the host
        // exception transport on a native test binary. Earlier row changes must
        // remain visible when the next unregistered template is rejected.
        let mut work = EventWork {
            view: Some(7),
            rows: vec![row(102, 1, 30), row(103, 99, 40)],
            ..Default::default()
        };
        let mut observed = Ok(());
        let mut access = SystemState::<super::super::preparation::Preparation>::new(&mut world);
        access
            .get_mut(&mut world)
            .visit(7, |model, scenes| {
                observed = refresh_rows(7, model, scenes, &mut work);
                Ok(())
            })
            .unwrap();
        access.apply(&mut world);
        assert_eq!(observed, Err("Unregistered event template"));
        assert_eq!(clock(&mut world, scene), 30.);
        assert_eq!(clock(&mut world, clone), 20.);
        let state = world.get::<SceneInstance>(entity).unwrap();
        assert_eq!(state.events.as_ref().unwrap().order, vec![0]);
        assert_eq!(
            state.events.as_ref().unwrap().instances[0].active,
            Some((102, 30))
        );
        assert!(state.sources[0].visible);
        assert!(!state.sources[1].visible);
        assert_eq!(
            state.events.as_ref().unwrap() as *const Events as usize,
            original
        );
    }
}

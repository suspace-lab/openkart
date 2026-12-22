//! Opaque authored M2 sub-scenes follow the actual published actor socket.
use super::*;
#[derive(Clone)]
pub(super) struct Attachment {
    pub(super) source: usize,
    pub(super) actor: usize,
    pub(super) node: usize,
    owner: u32,
    slot: i32,
    head_band: bool,
    // Legacy rows identify the mounted child; typed NodeRef rows identify the
    // socket itself and must include that socket's authored visibility.
    socket_anchor: bool,
    particle: Option<crate::process_fx::SharedParticle>,
    flight: Option<crate::process_fx::headband::Shared>,
}
/// A selector can own several attached sources. Restart each selector once,
/// leaving static attachments and independently driven particles alone.
pub(crate) fn start_race_decorations(
    world: &mut World,
    view: u32,
    retry: bool,
) -> Result<(), RuntimeError> {
    let rows = get_model(world, view)
        .ok_or_else(|| error("Stale map"))?
        .instance
        .attachments
        .clone();
    let mut seen = std::collections::BTreeSet::new();
    for row in rows.iter() {
        if row.owner == 0 || row.particle.is_some() || !seen.insert(row.owner) {
            continue;
        }
        if retry {
            crate::process_fx::command(world, row.owner, 2, &[0.], "")?;
        }
        // Race preparation starts the equipped aura's finite loop and exit.
        if !row.head_band {
            crate::process_fx::command(world, row.owner, 3, &[0.], "")?;
        }
    }
    Ok(())
}

pub fn attachments(world: &mut World, view: u32, bindings: &[u32]) -> Result<(), RuntimeError> {
    bind_attachments(world, view, bindings, false)
}
pub(crate) fn socket_attachments(
    world: &mut World,
    view: u32,
    bindings: &[u32],
) -> Result<(), RuntimeError> {
    bind_attachments(world, view, bindings, true)
}
/// Binding identity remains borrowed until the actual model is retired, even
/// after its public view handle is revoked. Do not keep a second owner registry.
pub(crate) fn retains_headband(instance: &SceneInstance, owner: u32) -> bool {
    instance
        .attachments
        .iter()
        .any(|row| row.head_band && row.owner == owner)
}
fn bind_attachments(
    world: &mut World,
    view: u32,
    bindings: &[u32],
    socket_anchor: bool,
) -> Result<(), RuntimeError> {
    let (extended, bindings) = if bindings.first() == Some(&u32::MAX) {
        (true, &bindings[1..])
    } else {
        (false, bindings)
    };
    let stride = if extended { 6 } else { 3 };
    if bindings.len() % stride != 0 || bindings.len() / stride > 128 {
        return Err(error("Actor scene attachment budget"));
    }

    let model = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale attached scene view"))?;
    simulation::validate(world, model.session)?;
    if model.view.sealed || !model.instance.attachments.is_empty() {
        return Err(error("Actor scene attachments sealed"));
    }
    let mut rows = vec![];
    let mut sources = std::collections::BTreeSet::new();
    for row in bindings.chunks_exact(stride) {
        let (source, actor, node) = (row[0] as usize, row[1] as usize, row[2] as usize);
        if source >= model.instance.sources.len()
            || (actor != u32::MAX as usize
                && (actor >= model.instance.actors.len()
                    || node >= super::actor(world, view, actor)?.matrices.len()))
            || (actor == u32::MAX as usize && (!extended || node != 0))
            || model.instance.sources[source].sky
            || !sources.insert(source)
        {
            return Err(error("Actor scene attachment binding"));
        }
        let (owner, slot, head_band) = if extended {
            if row[5] > 2 || row[4] > 3 || (row[5] == 2 && (row[3] == 0 || row[4] != 0)) {
                return Err(error("Decoration attachment selector"));
            }
            if row[3] != 0 {
                crate::process_fx::validate_kind(
                    world,
                    row[3],
                    if row[5] == 2 {
                        "particle-modification"
                    } else {
                        "decoration"
                    },
                )?;
            }
            (row[3], row[4] as i32, row[5] == 1)
        } else {
            (0, 0, false)
        };
        rows.push(Attachment {
            source,
            actor,
            node,
            owner,
            slot,
            head_band,
            socket_anchor,
            particle: if extended && row[5] == 2 {
                Some(crate::process_fx::particle_owner(world, owner)?)
            } else {
                None
            },
            flight: if head_band && slot == 2 {
                Some(crate::process_fx::headband_owner(world, owner)?)
            } else {
                None
            },
        });
    }

    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    for row in &rows {
        let source = &mut model.instance.sources[row.source];
        source.sample_hidden = row.head_band;
        source.frozen_publication = row.particle.is_some();
        // Raw scene materials are local to this source. Apply once before
        // pipeline specialization, without changing the shared asset graph.
        if let Some(bank) = &source.bank {
            for &(_, material) in bank.targets.iter().flatten() {
                decoration_depth(&mut model.instance.materials[material].values);
            }
        }
    }
    model.instance.attachments = rows.into();
    Ok(())
}

fn decoration_depth(m: &mut [f64; 32]) {
    let (blend, src, dst, write) = (m[20], m[21], m[22], m[24]);
    // Only textured, depth-writing SrcAlpha blends without an authored cutout.
    if m[1] == 0. || blend == 0. || src != 5. || write == 0. || m[4] != 0. {
        return;
    }
    match dst {
        // Additive light has no solid coverage, even in the soft fringe.
        // Keep depth testing against solid geometry and let later effects add.
        2. => m[24] = 0.,
        // Source-over surfaces still need self-occlusion. Discard only fully
        // transparent fragments before they can write the depth buffer.
        6. => m[4..7].copy_from_slice(&[1., 5., 0.]),
        _ => {}
    }
}

pub(super) fn before_sources(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    time: f64,
) -> Result<(), &'static str> {
    for row in model.instance.attachments.iter() {
        let Some(flight) = &row.flight else { continue };
        let mut flight = flight.lock().map_err(|_| "Head band owner poisoned")?;
        let source = &model.instance.sources[row.source];
        let nodes = if flight.needs_nodes() {
            let bank = source
                .bank
                .as_ref()
                .ok_or("Head band requires native scene bank")?;
            [
                bank.named_node(&mut scenes.banks, "m0")?,
                bank.named_node(&mut scenes.banks, "m1")?,
            ]
        } else {
            [None, None]
        };
        scenes.instance(source.scene, |scene| {
            flight.apply(scene, row.owner, source.parent, time, nodes)
        })?;
    }
    Ok(())
}
pub(crate) fn update_opening(
    instance: &SceneInstance,
    generation: u32,
    time: u32,
    shrinking: bool,
) -> Result<(), RuntimeError> {
    for particle in instance
        .attachments
        .iter()
        .filter_map(|row| row.particle.as_ref())
    {
        particle
            .lock()
            .map_err(|_| error("Particle owner poisoned"))?
            .advance_opening(generation, time, shrinking)?;
    }
    Ok(())
}

pub(super) fn after_actors(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
) -> Result<(), &'static str> {
    for row in model.instance.attachments.iter() {
        if row.actor == u32::MAX as usize {
            model.instance.sources[row.source].visible = true;
        } else {
            model.instance.sources[row.source].parent = scenes
                .actor(model.instance.actors[row.actor])?
                .attachment_matrix(row.node)?;
            if let Some(particle) = &row.particle {
                if let Some(scale) = particle
                    .lock()
                    .map_err(|_| "Particle owner poisoned")?
                    .opening_scale()
                {
                    for value in &mut model.instance.sources[row.source].parent[..12] {
                        *value *= scale;
                    }
                }
            }
            model.instance.sources[row.source].visible =
                scenes.actor(model.instance.actors[row.actor])?.visible[row.node];
            if let Some(start) = scenes.actor(model.instance.actors[row.actor])?
                .flying_pet_effect(row.node)
            {
                model.instance.sources[row.source].visible &= start.is_some();
                let previous = model.instance.sources[row.source].placement_started_at;
                if let Some(time) =
                    start.filter(|time| Some(PlacementStart::Animation(*time)) != previous)
                {
                    restart_source_columns(
                        &model.instance.sources,
                        &mut model.instance.geometries,
                        &mut model.instance.materials,
                        &model.instance.animations,
                        &mut model.instance.controllers,
                        &mut model.instance.morphs,
                        scenes,
                        row.source,
                        time,
                    )?;
                }
                model.instance.sources[row.source].placement_started_at =
                    start.map(PlacementStart::Animation);
            }
        }
    }
    Ok(())
}
// Optimization note (actor-scene-batching): immutable source/socket/selector bindings
// retain published socket timing and one reducer call per actual actor frame.
// Merging scene banks is NOT_MEASURED; preserve hidden HeadBand sampling, Aura
// selection, resets, hierarchy, leases and independent image/CPU/GPU A/B.

pub(super) fn source_only(rows: &[Attachment]) -> bool {
    !rows.is_empty() && rows.iter().all(|row| row.actor == u32::MAX as usize)
}

pub(super) fn sources(rows: &[Attachment]) -> impl Iterator<Item = usize> + '_ {
    rows.iter().map(|row| row.source)
}

use bevy::ecs::system::SystemParam;
#[cfg(test)]
use bevy::ecs::system::SystemState;
/// Attachment sockets read the published actor; scene selectors, owner clocks
/// and shared-bank outputs remain in their original ECS columns.
#[derive(SystemParam)]
pub(crate) struct AttachedPreparation<'w, 's> {
    decoration: crate::process_fx::DecorationParams<'w, 's>,
    actors: Query<'w, 's, &'static crate::actor_model::Actor>,
}
impl AttachedPreparation<'_, '_> {
    fn parent_visible(&self, view: u32, row: &Attachment) -> Result<bool, RuntimeError> {
        if row.actor == u32::MAX as usize {
            return Ok(true);
        }
        let entity = *self
            .decoration
            .instance(view)?
            .actors
            .get(row.actor)
            .ok_or_else(|| error("Stale actor"))?;
        let actor = self.actors.get(entity).map_err(|_| error("Stale actor"))?;
        if row.socket_anchor {
            actor
                .visible
                .get(row.node)
                .copied()
                .ok_or_else(|| error("Stale actor socket"))
        } else {
            actor.attachment_parent_visible(row.node).map_err(error)
        }
    }

    pub(crate) fn refresh(&mut self, view: u32, time: u32) -> Result<(), RuntimeError> {
        // Arc clone is immutable authored bindings, never the mutable owner.
        let rows = self.decoration.instance(view)?.attachments.clone();
        let mut stepped = std::collections::BTreeMap::new();
        for row in rows.iter() {
            if row.owner == 0 {
                continue;
            }
            if let Some(particle) = &row.particle {
                let particle = particle
                    .lock()
                    .map_err(|_| error("Particle owner poisoned"))?;
                let parent_visible = self.parent_visible(view, row)?;
                let mut instance = self.decoration.instance_mut(view)?;
                instance.sources[row.source].graphics_auto = particle.graphics_auto();
                instance.sources[row.source].frozen_publication = !particle.resident_hierarchy();
                instance.sources[row.source].visible = particle.frame().0 && parent_visible;
                continue;
            }
            let binding = (row.actor, row.head_band);
            if let Some(previous) = stepped.get(&row.owner) {
                if previous != &binding {
                    return Err(error(
                        "Decoration owner attached to different actors/policies",
                    ));
                }
            } else {
                self.decoration.step(row.owner, time as f64, None)?;
                stepped.insert(row.owner, binding);
            }
            let selected = self.decoration.slot(row.owner)?;
            let parent_visible = self.parent_visible(view, row)?;
            self.decoration.instance_mut(view)?.sources[row.source].visible =
                parent_visible && selected == row.slot;
        }
        Ok(())
    }
}
#[cfg(test)]
fn initialize(world: &mut World) {
    world.init_resource::<crate::process_fx::FxOwners>();
    world.init_resource::<crate::asset_core_scene::bank::Registry>();
    world.init_resource::<crate::gpu_publication::Queue>();
}

#[cfg(test)]
mod typed_tests {
    use super::*;
    use crate::asset_core_scene::{bank, Banks};

    fn blended(dst: f64) -> [f64; 32] {
        let mut m = [0.; 32];
        m[1] = 1.;
        m[5] = 8.;
        m[20..25].copy_from_slice(&[1., 5., dst, 4., 1.]);
        m
    }

    #[test]
    fn decoration_glow_tests_depth_without_occluding_later_effects() {
        let mut glow = blended(2.);
        let mut expected = glow;
        expected[24] = 0.;
        decoration_depth(&mut glow);
        assert_eq!(glow, expected);
    }

    #[test]
    fn decoration_source_over_keeps_depth_for_nonzero_coverage() {
        let mut surface = blended(6.);
        let mut expected = surface;
        expected[4..7].copy_from_slice(&[1., 5., 0.]);
        decoration_depth(&mut surface);
        assert_eq!(surface, expected);
    }

    #[test]
    fn decoration_depth_preserves_other_material_states() {
        for dst in [2., 6.] {
            for (column, value) in [(1, 0.), (4, 1.), (20, 0.), (21, 2.), (22, 1.), (24, 0.)] {
                let mut m = blended(dst);
                m[5..7].copy_from_slice(&[7., 0.5]);
                m[column] = value;
                let original = m;
                decoration_depth(&mut m);
                assert_eq!(m, original, "changed material with column {column}={value}");
            }
        }
    }

    fn source(scene: u32, owner: bank::Shared) -> Source {
        Source {
            bank: Some(bank::Binding::new(owner, 0)),
            track_projection: None,
            scene,
            retired: false,
            visible: false,
            sample_hidden: false,
            sample_hidden_callbacks: false,
            placement_started_at: None,
            item_camera: None,
            frozen_publication: false,
            graphics_auto: true,
            parent: ident(),
            parent_inverse: Default::default(),
            parents: vec![-1],
            enabled: vec![1.],
            visibility: vec![-1],
            sky: false,
            ranges: vec![[0., 0.]],
            sprite_world: None,
        }
    }
    #[test]
    fn attached_decoration_steps_once_and_publishes_every_shared_bank_view() {
        let mut world = World::new();
        world.insert_resource(simulation::Owner {
            generation: 1,
            active: true,
            ..Default::default()
        });
        let scene = core::in_world(&mut world, || {
            core::prepare();
            core::batch(&[39], &[1., 0., 1., 0., 0., 1.]).unwrap()[0] as u32
        });
        let graph = crate::asset_resources::AssetGraph {
            root: serde_json::Value::Null,
            objects: Default::default(),
            fields: Default::default(),
            base: None,
            road_records: Default::default(),
        };
        let owner = bank::create(&mut world, bank::Bank::new(&graph, &[]).unwrap());
        world.init_resource::<Banks>();
        world
            .resource_mut::<Banks>()
            .insert(1, scene, owner.clone());
        let decoration =
            crate::process_fx::create(&mut world, "decoration", &[1., 0., 0., 2., 0.], "").unwrap();
        crate::process_fx::command(
            &mut world,
            decoration,
            5,
            &[],
            &serde_json::to_string(&vec![[1, scene, 1]; 2]).unwrap(),
        )
        .unwrap();
        let mut index = Handles::default();
        let mut entities = Vec::new();
        for view in [9, 3] {
            let instance = SceneInstance {
                sources: vec![source(scene, owner.clone()), source(scene, owner.clone())],
                attachments: if view == 9 {
                    vec![
                        Attachment {
                            source: 0,
                            actor: u32::MAX as usize,
                            node: 0,
                            owner: decoration,
                            slot: 0,
                            head_band: false,
                            socket_anchor: false,
                            particle: None,
                            flight: None,
                        },
                        Attachment {
                            source: 1,
                            actor: u32::MAX as usize,
                            node: 0,
                            owner: decoration,
                            slot: 1,
                            head_band: false,
                            socket_anchor: false,
                            particle: None,
                            flight: None,
                        },
                    ]
                    .into()
                } else {
                    Default::default()
                },
                ..Default::default()
            };
            let entity = world
                .spawn((
                    Model { session: 1 },
                    SceneAssets::default(),
                    instance,
                    ViewPacket::default(),
                ))
                .id();
            index.models.insert(view, entity);
            entities.push(entity);
        }
        world.insert_resource(index);
        initialize(&mut world);
        let mut params = SystemState::<AttachedPreparation>::new(&mut world);
        params.get_mut(&mut world).refresh(9, 17).unwrap();
        let instance = world.get::<SceneInstance>(entities[0]).unwrap();
        assert!(instance.sources[0].visible);
        assert!(!instance.sources[1].visible);
        for entity in &entities {
            assert!(world
                .resource::<crate::gpu_publication::Queue>()
                .pending_publication(*entity)
                .is_some());
        }
        let bank = world.query::<&bank::BankState>().single(&world).unwrap();
        assert_eq!((bank.invocation, bank.phase), (1, 4));
        // Same-time invocation does not disappear. The second authored phase
        // remains phase2 at equality; crossing its deadline triggers one reset.
        params.get_mut(&mut world).refresh(9, 17).unwrap();
        assert_eq!(
            world
                .query::<&bank::BankState>()
                .single(&world)
                .unwrap()
                .invocation,
            1
        );
        params.get_mut(&mut world).refresh(9, 18).unwrap();
        assert_eq!(
            world
                .query::<&bank::BankState>()
                .single(&world)
                .unwrap()
                .invocation,
            2
        );
        let instance = world.get::<SceneInstance>(entities[0]).unwrap();
        assert!(!instance.sources[0].visible);
        assert!(instance.sources[1].visible);
        let flags = core::in_world(&mut world, || core::buffer(4, 2, scene, 1, 1, None)).unwrap();
        assert_eq!(flags, [1.]);
        let clocks =
            core::in_world(&mut world, || core::buffer(4, 12, scene, 0, 10, None)).unwrap();
        assert_eq!(clocks[0], 18.);

        start_race_decorations(&mut world, 9, false).unwrap();
        for time in [19, 20] {
            params.get_mut(&mut world).refresh(9, time).unwrap();
        }
        assert!(world
            .get::<SceneInstance>(entities[0])
            .unwrap()
            .sources
            .iter()
            .all(|s| !s.visible));
        start_race_decorations(&mut world, 9, true).unwrap();
        let snapshot = crate::process_fx::command(&mut world, decoration, 0, &[], "").unwrap();
        assert_eq!(&snapshot[..4], &[4., 0., 0., 0.]);
        params.get_mut(&mut world).refresh(9, 0).unwrap();
        let instance = world.get::<SceneInstance>(entities[0]).unwrap();
        assert!(!instance.sources[0].visible && instance.sources[1].visible);
    }

    #[test]
    fn retry_clears_headband_flight_and_restores_default_slot() {
        let mut world = World::new();
        world.insert_resource(simulation::Owner {
            generation: 1,
            active: true,
            ..Default::default()
        });
        initialize(&mut world);
        let owner =
            crate::process_fx::create(&mut world, "decoration", &[2., 0., 0., 4., 0.], "").unwrap();
        let mut state = vec![2., 15.];
        state.extend(ident());
        let snapshot = crate::process_fx::command(&mut world, owner, 4, &state, "").unwrap();
        assert_eq!(snapshot[1], 2.);
        let flight = crate::process_fx::headband_owner(&world, owner).unwrap();
        assert!(flight.lock().unwrap().needs_nodes());
        let entity = world
            .spawn((
                Model { session: 1 },
                SceneAssets::default(),
                SceneInstance {
                    attachments: vec![Attachment {
                        source: 0,
                        actor: u32::MAX as usize,
                        node: 0,
                        owner,
                        slot: 0,
                        head_band: true,
                        socket_anchor: false,
                        particle: None,
                        flight: Some(flight.clone()),
                    }]
                    .into(),
                    ..Default::default()
                },
                ViewPacket::default(),
            ))
            .id();
        let mut index = Handles::default();
        index.models.insert(9, entity);
        world.insert_resource(index);
        start_race_decorations(&mut world, 9, true).unwrap();
        assert!(!flight.lock().unwrap().needs_nodes());
        let snapshot = crate::process_fx::command(&mut world, owner, 0, &[], "").unwrap();
        assert_eq!(&snapshot[..4], &[1., 0., 0., 0.]);
    }
}

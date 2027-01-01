//! Typed per-view preparation access. Queries borrow only the view and scene
//! instances used by this phase; the handle index owns no mutable model data.
use super::*;
use bevy::ecs::system::{SystemParam, SystemState};

/// A session-owned presentation template has its own scene handle and hence
/// its own callback bank. Only the driver advances the original scene.
#[derive(Component)]
struct TrackView(Entity);

fn create_track_view(world: &mut World, track: u32) -> Result<u32, RuntimeError> {
    let authority = world
        .resource::<core::SceneIndex>()
        .entity(track)
        .ok_or_else(|| error("Stale track"))?;
    let view = core::scenes::clone_template(world, track).map_err(error)?;
    let entity = world.resource::<core::SceneIndex>().entity(view).unwrap();
    world.entity_mut(entity).insert(TrackView(authority));
    Ok(view)
}

impl crate::BevyRenderer {
    pub fn create_track_view(&mut self, session: u32, track: u32) -> Result<u32, RuntimeError> {
        let mut world = self.main_world()?;
        crate::simulation::validate(&world, session)?;
        create_track_view(&mut world, track)
    }
}

type Params = (
    Query<
        'static,
        'static,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static mut ViewPacket,
        ),
    >,
    Query<'static, 'static, &'static mut core::SceneColumns>,
    Query<'static, 'static, &'static mut crate::actor_model::Actor>,
    Res<'static, core::SceneIndex>,
    ResMut<'static, crate::actor_model::PoseCollector>,
    Query<'static, 'static, &'static mut crate::asset_core_scene::bank::BankState>,
    Query<'static, 'static, &'static mut crate::actor_animation_owner::TransitionState>,
    Query<'static, 'static, &'static mut crate::actor_animation_owner::PetState>,
    Commands<'static, 'static>,
    Res<'static, crate::asset_core_scene::bank::Registry>,
    Query<'static, 'static, &'static TrackView>,
);
#[derive(Resource)]
struct Access(SystemState<Params>);

type InputParams = (
    Query<
        'static,
        'static,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static mut ViewPacket,
        ),
    >,
    Query<'static, 'static, &'static mut crate::actor_model::Actor>,
);
#[derive(Resource)]
struct InputAccess(SystemState<InputParams>);
pub(super) fn set_inputs(
    world: &mut World,
    view: u32,
    inputs: &[f64],
    viewport: &[f64],
) -> Result<(), RuntimeError> {
    let entity = model_entity(world, view)?;
    let domains = get_model(world, view)
        .ok_or_else(|| error("Stale map"))?
        .preparation_domains();
    crate::gpu_publication::mark_domains(world, entity, domains);
    if !world.contains_resource::<InputAccess>() {
        let state = SystemState::<InputParams>::new(world);
        world.insert_resource(InputAccess(state));
    }
    world.resource_scope(|world, mut access: Mut<InputAccess>| {
        let (mut models, mut actors) = access.0.get_mut(world);
        let (identity, assets, mut instance, mut packet) =
            models.get_mut(entity).map_err(|_| error("Stale map"))?;
        let model = ModelParts {
            session: identity.session,
            assets,
            instance: &mut instance,
            view: &mut packet,
        };
        for (entity, input) in model.instance.actors.iter().zip(inputs.chunks_exact(64)) {
            actors
                .get_mut(*entity)
                .map_err(|_| error("Stale actor"))?
                .input
                .copy_from_slice(input);
        }
        model.view.viewport.copy_from_slice(viewport);
        Ok(())
    })
}

pub(crate) struct Scenes<'a, 'w, 's> {
    rows: &'a mut Query<'w, 's, &'static mut core::SceneColumns>,
    snapshots: Option<BTreeMap<u32, core::SceneColumns>>,
    track_views: &'a Query<'w, 's, &'static TrackView>,
    index: &'a core::SceneIndex,
    pub(crate) actors: &'a mut Query<'w, 's, &'static mut crate::actor_model::Actor>,
    pub(crate) pose: &'a mut crate::actor_model::PoseCollector,
    pub(crate) animations: crate::actor_animation_owner::QueryAnimations<'a, 'w, 's>,
    pub(crate) banks: crate::asset_core_scene::bank::BankContext<'a, 'w, 's>,
}
impl Scenes<'_, '_, '_> {
    pub(crate) fn actor(&self, entity: Entity) -> Result<&crate::actor_model::Actor, &'static str> {
        self.actors.get(entity).map_err(|_| "Stale actor")
    }
    pub(crate) fn actor_mut(
        &mut self,
        entity: Entity,
    ) -> Result<Mut<'_, crate::actor_model::Actor>, &'static str> {
        if self.snapshots.is_some() {
            return Err("Projection actors are read-only");
        }
        self.actors.get_mut(entity).map_err(|_| "Stale actor")
    }
    fn entity(&self, scene: u32) -> Result<Entity, &'static str> {
        self.index.entity(scene).ok_or("Stale map source")
    }
    pub(super) fn source_time(
        &mut self,
        scene: u32,
        time: f64,
        simulation_time: Option<u32>,
    ) -> Result<f64, &'static str> {
        let display = self.entity(scene)?;
        let Ok(&TrackView(authority)) = self.track_views.get(display) else {
            return Ok(time);
        };
        // Secondary cameras project the accepted display sample, even if
        // another simulation packet has arrived since the primary view.
        if let Some(rows) = &self.snapshots {
            return Ok(rows
                .get(&scene)
                .ok_or("Stale projected track")?
                .frame_time());
        }
        let [mut target, origin] = self
            .rows
            .get_many_mut([display, authority])
            .map_err(|_| "Stale track view")?;
        target.copy_controller_states_from(&origin)?;
        // The race display clock restarts at zero. The driver's packet clock
        // can span retries. Carry only the display remainder across epochs.
        Ok(match simulation_time {
            Some(t) => {
                let accepted = f64::from(t) - crate::race_lifecycle::INITIAL_EFFECTIVE_TIME_MS;
                origin.frame_time() + (time - accepted)
            }
            None => time,
        })
    }
    pub(crate) fn matrix(&self, scene: u32, node: u32) -> Option<[f64; 16]> {
        if let Some(rows) = &self.snapshots {
            return rows.get(&scene)?.matrix(node);
        }
        self.rows.get(self.index.entity(scene)?).ok()?.matrix(node)
    }
    pub(crate) fn client_matrix(&self, scene: u32, node: u32) -> Option<[f64; 16]> {
        if let Some(rows) = &self.snapshots {
            return rows.get(&scene)?.client_matrix(node);
        }
        self.rows
            .get(self.index.entity(scene)?)
            .ok()?
            .client_matrix(node)
    }
    pub(crate) fn instance<T>(
        &mut self,
        scene: u32,
        run: impl FnOnce(&mut core::SceneInstance<'_>) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        if let Some(rows) = self.snapshots.as_mut() {
            return run(&mut rows
                .get_mut(&scene)
                .ok_or("Stale projected source")?
                .instance());
        }
        let entity = self.entity(scene)?;
        let mut columns = self.rows.get_mut(entity).map_err(|_| "Stale map source")?;
        run(&mut columns.instance())
    }
    pub(crate) fn meta(
        &mut self,
        scene: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> Result<Vec<f64>, &'static str> {
        self.instance(scene, |scene| scene.meta(offset, count, input))
    }
    pub(crate) fn states(
        &mut self,
        scene: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> Result<Vec<f64>, &'static str> {
        self.instance(scene, |scene| scene.states(offset, count, input))
    }
    pub(crate) fn prs(
        &mut self,
        scene: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> Result<Vec<f64>, &'static str> {
        self.instance(scene, |scene| scene.prs(offset, count, input))
    }
    pub(crate) fn play(&mut self, scene: u32, time: f64) -> Result<(), &'static str> {
        self.instance(scene, |scene| scene.play(time))
    }
    pub(crate) fn hierarchy(&mut self, scene: u32) -> Result<u64, &'static str> {
        if self.snapshots.is_none() {
            let display = self.entity(scene)?;
            if let Ok(&TrackView(authority)) = self.track_views.get(display) {
                let [mut target, origin] = self
                    .rows
                    .get_many_mut([display, authority])
                    .map_err(|_| "Stale track view")?;
                if target.reuse_track_hierarchy(&origin) {
                    return Ok(0);
                }
            }
        }
        self.instance(scene, |scene| {
            let mut ports = 0;
            let mut step = scene.hierarchy();
            // Native libm gain
            // NOT_MEASURED; prove all billboard modes/ULP/pixels and CPU/GPU A/B.
            // Math.acos/sin/cos do not reenter this World, so the unique owner stays
            // borrowed for the whole continuation instead of re-resolving the handle.
            while step.status == 3 {
                let request = step.billboard.ok_or("Map hierarchy failed")?;
                let angle = crate::asset_core_scene::angle_acos(request[0]);
                let heading = if request[2] == 3. {
                    if request[1] != 0. {
                        1.570796012878418 - angle
                    } else {
                        angle + 1.570796012878418
                    }
                } else {
                    angle
                };
                let trig = [
                    crate::process_fx::angle_cos(heading),
                    crate::process_fx::angle_sin(heading),
                ];
                ports += 1;
                step = scene.continue_hierarchy(trig);
            }
            if step.status != 0 {
                return Err("Map hierarchy failed");
            }
            Ok(ports)
        })
    }
}

pub(crate) fn run<T, E: From<&'static str>>(
    world: &mut World,
    view: u32,
    run: impl FnOnce(&mut ModelFrame<'_>, &mut Scenes<'_, '_, '_>) -> Result<T, E>,
) -> Result<T, E> {
    let entity = *world
        .resource::<Handles>()
        .models
        .get(&view)
        .ok_or_else(|| E::from("Stale map"))?;
    let domains = get_model(world, view)
        .ok_or_else(|| E::from("Stale map"))?
        .preparation_domains();
    crate::gpu_publication::mark_domains(world, entity, domains);
    world.init_resource::<crate::asset_core_scene::bank::Registry>();
    world.init_resource::<crate::actor_model::PoseCollector>();
    if !world.contains_resource::<Access>() {
        let state = SystemState::<Params>::new(world);
        world.insert_resource(Access(state));
    }
    world.resource_scope(|world, mut access: Mut<Access>| {
        let world_id = world.id();
        let (
            mut models,
            mut rows,
            mut actors,
            index,
            mut pose,
            mut bank_rows,
            mut transitions,
            mut pets,
            mut commands,
            registry,
            track_views,
        ) = access.0.get_mut(world);
        let (identity, assets, mut instance, mut packet) =
            models.get_mut(entity).map_err(|_| E::from("Stale map"))?;
        let mut model = ModelParts {
            session: identity.session,
            assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let result = run(
            &mut model,
            &mut Scenes {
                rows: &mut rows,
                snapshots: None,
                track_views: &track_views,
                actors: &mut actors,
                index: &index,
                pose: &mut pose,
                animations: crate::actor_animation_owner::QueryAnimations::new(
                    world_id,
                    &mut transitions,
                    &mut pets,
                ),
                banks: crate::asset_core_scene::bank::BankContext::new(
                    &mut bank_rows,
                    &mut commands,
                    &registry,
                ),
            },
        );
        let completed_domains = model.preparation_domains();
        // Cold Event growth reserves the new BankState in Commands. Apply even
        // after a partial error, before the next semantic playback command.
        drop(model);
        drop(rows);
        drop(actors);
        drop(index);
        drop(models);
        drop(pose);
        drop(bank_rows);
        drop(transitions);
        drop(pets);
        drop(commands);
        drop(registry);
        access.0.apply(world);
        if completed_domains != domains {
            crate::gpu_publication::mark_domains(world, entity, completed_domains);
        }
        crate::asset_core_scene::bank::drain_retired(world);
        result
    })
}

type InspectParams = (
    Query<'static, 'static, &'static crate::actor_model::Actor>,
    Query<'static, 'static, &'static mut crate::actor_animation_owner::TransitionState>,
    Query<'static, 'static, &'static mut crate::actor_animation_owner::PetState>,
);
#[derive(Resource)]
struct InspectAccess(SystemState<InspectParams>);
pub(crate) fn actor_state(
    world: &mut World,
    view: u32,
    actor: u32,
    kind: u32,
) -> Result<Vec<f64>, RuntimeError> {
    let model = super::model(world, view)?;
    let entity = *model
        .instance
        .actors
        .get(actor as usize)
        .ok_or_else(|| super::error("Stale actor"))?;
    crate::simulation::validate(world, model.session)?;
    if !world.contains_resource::<InspectAccess>() {
        let state = SystemState::<InspectParams>::new(world);
        world.insert_resource(InspectAccess(state));
    }
    let id = world.id();
    world.resource_scope(|world, mut state: Mut<InspectAccess>| {
        let (actors, mut transitions, mut pets) = state.0.get_mut(world);
        let actor = actors
            .get(entity)
            .map_err(|_| super::error("Stale actor"))?;
        actor
            .state(
                kind,
                &mut crate::actor_animation_owner::QueryAnimations::new(
                    id,
                    &mut transitions,
                    &mut pets,
                ),
            )
            .map_err(super::error)
    })
}

/// Real view-publication system parameters: the scheduler can see the complete
/// access set instead of treating this numerical phase as an exclusive World.
#[derive(SystemParam)]
pub(crate) struct Preparation<'w, 's> {
    track_views: Query<'w, 's, &'static TrackView>,
    world_id: bevy::ecs::world::WorldId,
    model_index: Res<'w, Handles>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static mut ViewPacket,
        ),
    >,
    rows: Query<'w, 's, &'static mut core::SceneColumns>,
    actors: Query<'w, 's, &'static mut crate::actor_model::Actor>,
    index: Res<'w, core::SceneIndex>,
    pose: ResMut<'w, crate::actor_model::PoseCollector>,
    banks: Query<'w, 's, &'static mut crate::asset_core_scene::bank::BankState>,
    transitions: Query<'w, 's, &'static mut crate::actor_animation_owner::TransitionState>,
    pets: Query<'w, 's, &'static mut crate::actor_animation_owner::PetState>,
    commands: Commands<'w, 's>,
    registry: Res<'w, crate::asset_core_scene::bank::Registry>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl Preparation<'_, '_> {
    pub(crate) fn event_owner(&self, view: u32) -> Result<Option<u32>, RuntimeError> {
        let entity = *self
            .model_index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale map"))?;
        let (_, _, instance, _) = self.models.get(entity).map_err(|_| error("Stale map"))?;
        Ok(instance.events.as_ref().map(|events| events.owner))
    }
    pub(crate) fn visit<T>(
        &mut self,
        view: u32,
        action: impl FnOnce(&mut ModelFrame<'_>, &mut Scenes<'_, '_, '_>) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        let entity = *self
            .model_index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale map"))?;
        // Mark before any mutable producer runs: partially failed callback state
        // remains pending under the same publication rules as the old entry.
        let (identity, assets, mut instance, mut packet) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale map"))?;
        let mut model = ModelParts {
            session: identity.session,
            assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let domains = model.preparation_domains();
        self.publications.mark(entity, domains);
        let mut scenes = Scenes {
            rows: &mut self.rows,
            snapshots: None,
            track_views: &self.track_views,
            index: &self.index,
            actors: &mut self.actors,
            pose: &mut self.pose,
            animations: crate::actor_animation_owner::QueryAnimations::new(
                self.world_id,
                &mut self.transitions,
                &mut self.pets,
            ),
            banks: crate::asset_core_scene::bank::BankContext::new(
                &mut self.banks,
                &mut self.commands,
                &self.registry,
            ),
        };
        let result = action(&mut model, &mut scenes);
        let completed_domains = model.preparation_domains();
        if completed_domains != domains {
            self.publications.mark(entity, completed_domains);
        }
        result
    }
    pub(crate) fn publish(
        &mut self,
        view: u32,
        time: f64,
        camera: &ViewCamera,
    ) -> Result<(), RuntimeError> {
        let entity = *self
            .model_index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale map"))?;
        self.visit(view, |model, scenes| {
            update(model, scenes, time, camera).map_err(error)
        })?;
        let retained = self
            .models
            .get(entity)
            .map_err(|_| error("Stale map"))?
            .3
            .retained_domains;
        self.publications.retain_unchanged(entity, retained);
        Ok(())
    }
    pub(crate) fn after_actors(&mut self, view: u32, time: f64) -> Result<(), RuntimeError> {
        self.visit(view, |model, scenes| {
            if !has_native_actors(model) {
                return Ok(());
            }
            effects_owner::after_actors(model, scenes, time as u32).map_err(error)?;
            preview_fx_owner::after_actors(model, scenes, time as u32).map_err(error)?;
            events_owner::after_actors(model, scenes).map_err(error)?;
            attached_owner::after_actors(model, scenes).map_err(error)?;
            flag_owner::after_actors(model, scenes, time as u32).map_err(error)?;
            crate::race_fx::RecordedFx::prepare(model.instance, scenes, time as u32)
                .map_err(error)?;
            participants_owner::prepare_timelines(model.instance, scenes, time as u32)
                .map_err(error)?;
            Ok(())
        })
    }
}

impl Preparation<'_, '_> {
    pub(crate) fn preview_tail(
        &mut self,
        view: u32,
        camera: &ViewCamera,
    ) -> Result<(), RuntimeError> {
        self.visit(view, |model, scenes| {
            preview_fx_owner::prepare(model, scenes, camera)
        })
    }
}

// Cold creation borrows resident scene components and animation rows together.
// Deferred new animations are inserted once after all borrows end, also on Err.
type ConstructParams = (
    Query<
        'static,
        'static,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static mut ViewPacket,
        ),
    >,
    Query<'static, 'static, &'static mut crate::actor_animation_owner::TransitionState>,
    Query<'static, 'static, &'static mut crate::actor_animation_owner::PetState>,
    Commands<'static, 'static>,
    Res<'static, crate::actor_animation_owner::Registry>,
);
#[derive(Resource)]
struct ConstructAccess(SystemState<ConstructParams>);
pub(crate) fn construct<T, E: From<&'static str>>(
    world: &mut World,
    view: u32,
    run: impl FnOnce(
        &mut ModelFrame<'_>,
        &mut dyn crate::actor_animation_owner::AnimationAccess,
    ) -> Result<T, E>,
) -> Result<T, E> {
    let entity = *world
        .resource::<Handles>()
        .models
        .get(&view)
        .ok_or("Stale map")?;
    crate::gpu_publication::mark(world, entity);
    world.init_resource::<crate::actor_animation_owner::Registry>();
    if !world.contains_resource::<ConstructAccess>() {
        let state = SystemState::<ConstructParams>::new(world);
        world.insert_resource(ConstructAccess(state));
    }
    world.resource_scope(|world, access: Mut<ConstructAccess>| {
        struct Apply<'a, 'b> {
            world: &'a mut World,
            access: Mut<'b, ConstructAccess>,
        }
        impl Drop for Apply<'_, '_> {
            fn drop(&mut self) {
                self.access.0.apply(self.world);
                crate::actor_animation_owner::drain_retired(self.world);
            }
        }
        // Defined before all row borrows: on unwind the row/animation guards
        // drop first, then this barrier applies their sole pending owners.
        let mut barrier = Apply { world, access };
        let world_id = barrier.world.id();
        let (mut models, mut transitions, mut pets, mut commands, registry) =
            barrier.access.0.get_mut(barrier.world);
        let (identity, assets, mut instance, mut packet) = models
            .get_mut(entity)
            .map_err(|_| E::from("Reentrant map construction"))?;
        let mut model = ModelParts {
            session: identity.session,
            assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let mut animations = crate::actor_animation_owner::ColdAnimations::new(
            world_id,
            &mut transitions,
            &mut pets,
            &mut commands,
            &registry,
        );
        let result = run(&mut model, &mut animations);
        animations.finish();
        drop(animations);
        drop(model);
        drop(instance);
        drop(packet);
        drop(models);
        drop(transitions);
        drop(pets);
        drop(commands);
        drop(registry);
        drop(barrier);
        result
    })
}

/// Actor sampling declares the narrower component access it actually needs:
/// assets and view facts read-only, only instance output and animation rows write.
#[derive(SystemParam)]
pub(crate) struct ActorPreparation<'w, 's> {
    world_id: bevy::ecs::world::WorldId,
    model_index: Res<'w, Handles>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static ViewPacket,
        ),
    >,
    actors: Query<'w, 's, &'static mut crate::actor_model::Actor>,
    pose: ResMut<'w, crate::actor_model::PoseCollector>,
    transitions: Query<'w, 's, &'static mut crate::actor_animation_owner::TransitionState>,
    pets: Query<'w, 's, &'static mut crate::actor_animation_owner::PetState>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl ActorPreparation<'_, '_> {
    pub(crate) fn prepare(
        &mut self,
        view: u32,
        time: f64,
        camera: &ViewCamera,
    ) -> Result<(), RuntimeError> {
        let entity = *self
            .model_index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale map"))?;
        let (identity, assets, mut instance, packet) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale map"))?;
        let read = ModelRef {
            session: identity.session,
            assets,
            instance: &instance,
            view: packet,
        };
        if !has_native_actors(&read) {
            return Ok(());
        }
        let domains = read.preparation_domains();
        self.publications.mark(entity, domains);
        #[cfg(feature = "diagnostics")]
        let _trace = crate::diagnostics::span(21);
        for fx in &instance.recorded_fx {
            fx.warm_kart(&instance.actors, &mut self.actors, time as u32)
                .map_err(error)?;
        }
        let result = actor_rows(
            &mut instance,
            packet.viewport,
            &mut self.actors,
            &mut self.pose,
            &mut crate::actor_animation_owner::QueryAnimations::new(
                self.world_id,
                &mut self.transitions,
                &mut self.pets,
            ),
            time as u32,
            camera.projection,
            camera.view,
            true,
        )
        .map_err(error);
        let completed = ModelRef {
            session: identity.session,
            assets,
            instance: &instance,
            view: packet,
        }
        .preparation_domains();
        if completed != domains {
            self.publications.mark(entity, completed);
        }
        result
    }
}

#[cfg(test)]
mod component_access_tests {
    use super::*;
    use bevy::ecs::system::{IntoSystem, System};
    fn publication_probe(_: Preparation) {}
    fn actor_probe(_: ActorPreparation) {}
    #[test]
    fn publication_scheduler_reads_assets_and_identity_but_writes_instance_and_packet() {
        let mut world = World::new();
        let mut system = IntoSystem::into_system(publication_probe);
        let access = system.initialize(&mut world);
        let access = access.combined_access();
        for id in [
            world.component_id::<Model>().unwrap(),
            world.component_id::<SceneAssets>().unwrap(),
        ] {
            assert!(access.has_component_read(id));
            assert!(!access.has_component_write(id));
        }
        for id in [
            world.component_id::<SceneInstance>().unwrap(),
            world.component_id::<ViewPacket>().unwrap(),
        ] {
            assert!(access.has_component_write(id));
        }
    }
    #[test]
    fn actor_scheduler_keeps_view_facts_and_assets_read_only() {
        let mut world = World::new();
        let mut system = IntoSystem::into_system(actor_probe);
        let access = system.initialize(&mut world);
        let access = access.combined_access();
        for id in [
            world.component_id::<Model>().unwrap(),
            world.component_id::<SceneAssets>().unwrap(),
            world.component_id::<ViewPacket>().unwrap(),
        ] {
            assert!(access.has_component_read(id));
            assert!(!access.has_component_write(id));
        }
        assert!(access.has_component_write(world.component_id::<SceneInstance>().unwrap()));
        assert!(
            access.has_component_write(world.component_id::<crate::actor_model::Actor>().unwrap())
        );
    }
}

#[derive(Resource)]
struct ProjectionAccess(SystemState<Preparation<'static, 'static>>);
/// Render a projection of an already accepted native world. This is not an
/// engine frame: inputs, actors, physics, FX and live scene banks never advance.
pub(crate) fn project_world(
    world: &mut World,
    view: u32,
    parent: u32,
    camera: &[f64],
    viewport: &[f64],
    outlines: bool,
) -> Result<f64, RuntimeError> {
    if view == parent {
        return Err(error("Projection cannot replace its source view"));
    }
    let camera = ViewCamera::decode(camera).map_err(error)?;
    if viewport.len() != 2
        || viewport
            .iter()
            .any(|v| !v.is_finite() || *v <= 0. || *v > 4096.)
    {
        return Err(error("Projection viewport"));
    }
    if !world.contains_resource::<ProjectionAccess>() {
        let access = SystemState::new(world);
        world.insert_resource(ProjectionAccess(access));
    }
    let session = super::get_model(world, parent)
        .ok_or_else(|| error("Stale projection source"))?
        .session;
    crate::simulation::validate(world, session)?;
    let (time, assets, instance, packet) =
        world.resource_scope(|world, mut access: Mut<ProjectionAccess>| {
            let result = access
                .0
                .get_mut(world)
                .project(view, parent, &camera, viewport, outlines);
            access.0.apply(world);
            result
        })?;
    let entity = super::model_entity(world, view)?;
    world.entity_mut(entity).insert((assets, instance, packet));
    crate::gpu_publication::mark_domains(world, entity, crate::gpu_publication::Domains::ALL);
    Ok(time)
}
impl Preparation<'_, '_> {
    fn project(
        &mut self,
        view: u32,
        parent: u32,
        camera: &ViewCamera,
        viewport: &[f64],
        outlines: bool,
    ) -> Result<(f64, SceneAssets, SceneInstance, ViewPacket), RuntimeError> {
        let source_entity = *self
            .model_index
            .models
            .get(&parent)
            .ok_or_else(|| error("Stale projection source"))?;
        let target_entity = *self
            .model_index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale projection view"))?;
        let (source, assets, instance, packet) = self
            .models
            .get(source_entity)
            .map_err(|_| error("Stale projection source"))?;
        if instance.role.projection_parent().is_some() || !packet.sealed {
            return Err(error("Projection requires a prepared world"));
        }
        let time = packet
            .prepared_time
            .ok_or_else(|| error("Projection source has no accepted frame"))?;
        validate_view_frame(time, camera)?;
        let session = source.session;
        let source_generation = packet.resource_generation;
        let (target, _, target_instance, target_packet) = self
            .models
            .get(target_entity)
            .map_err(|_| error("Stale projection view"))?;
        if target.session != session
            || target_instance
                .role
                .projection_parent()
                .is_some_and(|id| id != parent)
            || target_instance.role.projection_parent().is_none()
                && (target_packet.sealed
                    || !target_instance.sources.is_empty()
                    || !target_instance.actors.is_empty())
        {
            return Err(error("Projection view ownership mismatch"));
        }
        let assets = assets.clone();
        // Immutable mesh/palette/texture columns remain shared until a projection
        // callback writes. Snapshot clocks are temporary, never new live owners.
        let mut projected = SceneInstance {
            role: ViewRole::Projection(parent),
            race_enabled: true,
            depth16: instance.depth16,
            presentation_materials: instance.presentation_materials.clone(),
            outline_settings: crate::presentation_state::OutlineSettings {
                enabled: outlines && instance.outline_settings.enabled,
                ..instance.outline_settings
            },
            gpu_skin: instance.gpu_skin,
            specialize_shaders: instance.specialize_shaders,
            specialize_fog: instance.specialize_fog,
            toon_texture: instance.toon_texture,
            geometries: instance.geometries.clone(),
            materials: instance.materials.clone(),
            draws: instance.draws.clone(),
            sources: instance.sources.clone(),
            controllers: instance.controllers.clone(),
            animations: instance.animations.clone(),
            morphs: instance.morphs.clone(),
            edges: instance.edges.clone(),
            actors: instance.actors.clone(),
            attachments: instance.attachments.clone(),
            events: instance.events.clone(),
            dynamic_textures: instance.dynamic_textures.clone(),
            texture_overrides: instance.texture_overrides.clone(),
            fog: instance.fog,
            drift_pbr: instance.drift_pbr.clone(),
            ..Default::default()
        };
        let mut packet = ViewPacket {
            viewport: [viewport[0], viewport[1]],
            revision: target_packet.revision,
            resource_generation: source_generation,
            ..Default::default()
        };
        let mut snapshots = BTreeMap::new();
        for source in &projected.sources {
            if source.retired {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = snapshots.entry(source.scene)
            {
                let entity = self
                    .index
                    .entity(source.scene)
                    .ok_or_else(|| error("Stale projected source scene"))?;
                entry.insert(
                    self.rows
                        .get(entity)
                        .map_err(|_| error("Stale projected source scene"))?
                        .clone(),
                );
            }
        }
        let mut animations = crate::actor_animation_owner::QueryAnimations::new(
            self.world_id,
            &mut self.transitions,
            &mut self.pets,
        );
        {
            let mut output = crate::actor_model::ActorUpdateContext {
                geometries: &mut projected.geometries,
                materials: &mut projected.materials,
                draws: &mut projected.draws,
                pose_collector: &mut self.pose,
                animations: &mut animations,
                gpu_skin: projected.gpu_skin,
                race_outline_aa: false,
                outline_settings: projected.outline_settings,
                viewport: packet.viewport,
            };
            for actor in &projected.actors {
                self.actors
                    .get(*actor)
                    .map_err(|_| error("Stale projected actor"))?
                    .project(&mut output, camera.projection, camera.view)
                    .map_err(error)?;
            }
        }
        let mut banks = crate::asset_core_scene::bank::BankContext::new(
            &mut self.banks,
            &mut self.commands,
            &self.registry,
        );
        banks.snapshot();
        let mut scenes = Scenes {
            rows: &mut self.rows,
            snapshots: Some(snapshots),
            track_views: &self.track_views,
            actors: &mut self.actors,
            index: &self.index,
            pose: &mut self.pose,
            animations,
            banks,
        };
        let mut model = ModelParts {
            session,
            assets: &assets,
            instance: &mut projected,
            view: &mut packet,
        };
        update(&mut model, &mut scenes, time, camera).map_err(error)?;
        // The GPU consumes only the sealed columns. Do not retain borrowed
        // actors, clocks, effect authority or scene leases in this render view.
        projected.actors.clear();
        projected.attachments = Default::default();
        projected.events = None;
        projected.race_enabled = false;
        for source in &mut projected.sources {
            source.bank = None;
        }
        Ok((time, assets, projected, packet))
    }
}

#[cfg(test)]
mod projection_tests {
    use super::*;

    #[test]
    fn track_views_resample_the_driver_phase_without_writing_back() {
        let mut world = World::new();
        world.init_resource::<simulation::Owner>();
        let session = simulation::begin(&mut world).unwrap();
        world.init_resource::<Handles>();
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        world.init_resource::<crate::gpu_publication::Queue>();
        let view = crate::views::create_view(&mut world).unwrap();
        create(&mut world, view, session, false).unwrap();
        let bytes = super::super::classic_camera_tests::bytes(false, true);
        let asset = crate::asset_resources::ResourceAsset::new("track", &bytes).unwrap();
        let manifest = crate::asset_core_scene::create(&mut world, session, &asset, &[]).unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
        let track = manifest["scene"].as_u64().unwrap() as u32;
        let display = create_track_view(&mut world, track).unwrap();
        let mut parent = ident().to_vec();
        parent.push(0.);
        raw_source(
            &mut world,
            view,
            &asset,
            &parent,
            &[-3., f64::from(display)],
        )
        .unwrap();
        let sample = |world: &mut World, time| {
            let mut packet = vec![3., 0., time, 1.];
            packet.extend(ident());
            crate::asset_core_scene::access(world, session, track, 8, &packet).unwrap();
        };
        let snapshot = |world: &mut World| {
            [(12, 30), (6, 48), (16, 96)]
                .into_iter()
                .flat_map(|(kind, count)| {
                    core::buffer_in_world(world, 4, kind, track, 0, count, None)
                        .unwrap()
                        .into_iter()
                        .map(f64::to_bits)
                })
                .collect::<Vec<_>>()
        };
        sample(&mut world, 0.);
        let prime = snapshot(&mut world);
        frame(&mut world, view, 1.5, &camera(0.).words()).unwrap();
        assert_eq!(snapshot(&mut world), prime);
        sample(&mut world, 27.);
        let accepted = snapshot(&mut world);
        for x in [0., 9., -2.] {
            command(&mut world, view, 0, 66, 0.).unwrap();
            frame(&mut world, view, 82., &camera(x).words()).unwrap();
            assert_eq!(snapshot(&mut world), accepted);
            assert_eq!(
                core::scenes::client_matrix(&world, display, 0).unwrap()[12],
                42.
            );
        }
        sample(&mut world, 82.);
        assert_eq!(
            core::scenes::client_matrix(&world, track, 0),
            core::scenes::client_matrix(&world, display, 0)
        );
        // A retry resets effective race time, while input timestamps continue.
        get_model_mut(&mut world, view)
            .unwrap()
            .instance
            .simulation_time = Some(crate::race_lifecycle::INITIAL_EFFECTIVE_TIME_MS as u32 + 2);
        frame(&mut world, view, 3., &camera(0.).words()).unwrap();
        let mut time =
            |scene| core::buffer_in_world(&mut world, 4, 16, scene, 0, 1, None).unwrap()[0];
        assert_eq!((time(track), time(display)), (82., 83.));
        simulation::end(&mut world, session).unwrap();
        assert!(core::scenes::matrix(&world, display, 0).is_none());
    }

    fn camera(x: f64) -> ViewCamera {
        let mut view = ident();
        view[12] = -x;
        let mut world = ident();
        world[12] = x;
        ViewCamera {
            projection: ident(),
            view,
            world,
            frustum: [0.5, 1., 0.1, 200.],
            occlusion: 0.,
        }
    }
    #[test]
    fn projections_reuse_the_accepted_pose_without_advancing_or_owning_it() {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        let session = crate::simulation::begin(&mut world).unwrap();
        world.init_resource::<Handles>();
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::actor_model::PoseCollector>();
        world.init_resource::<crate::asset_core_scene::bank::Registry>();
        world.init_resource::<crate::gpu_publication::Queue>();
        let mut actor = crate::actor_model::actor_component_tests::actor();
        actor.matrices[0][12] = 1.;
        actor.matrices[0][14] = -10.;
        actor.draws = vec![0];
        let mut material = [0.; 32];
        material[0] = -1.;
        material[7] = 1.;
        let source = world
            .spawn((
                Model { session },
                SceneAssets::default(),
                SceneInstance {
                    race_enabled: true,
                    geometries: vec![Geometry {
                        unculled_indices: None,
                        skin: None,
                        normals: vec![0.; 9].into(),
                        dynamic: true,
                        vertex_capacity: 3,
                        index_capacity: 3,
                        vertices: vec![0.; 27].into(),
                        indices: vec![0, 1, 2].into(),
                    }],
                    materials: vec![Material {
                        values: material,
                        coating: None,
                    }]
                    .into(),
                    draws: vec![Draw {
                        source: crate::world_scene::DrawSource::Scene(0),
                        node: 0,
                        geometry: 0,
                        material: 0,
                        first: 0,
                        count: 3,
                        bias: 0.,
                        key_offset: 0.,
                        sort_node: 0,
                        transparent: false,
                        phase: 0,
                        display_space_effect: false,
                        hud_marker: None,
                    }]
                    .into(),
                    ..Default::default()
                },
                ViewPacket {
                    viewport: [800., 600.],
                    ..Default::default()
                },
            ))
            .id();
        let target = world
            .spawn((
                Model { session },
                SceneAssets::default(),
                SceneInstance::default(),
                ViewPacket::default(),
            ))
            .id();
        world
            .resource_mut::<Handles>()
            .models
            .extend([(1, source), (2, target)]);
        world.resource_mut::<crate::views::Handles>().active = Some(1);
        crate::world_scene::append_actor(&mut world, 1, actor).unwrap();
        let actor = world.get::<SceneInstance>(source).unwrap().actors[0];
        run::<_, RuntimeError>(&mut world, 1, |model, scenes| {
            update(model, scenes, 1000., &camera(0.)).map_err(error)
        })
        .unwrap();
        let input = world.get::<crate::actor_model::Actor>(actor).unwrap().input;
        let matrices = world
            .get::<crate::actor_model::Actor>(actor)
            .unwrap()
            .matrices
            .clone();
        let original = world.get::<ViewPacket>(source).unwrap().uniforms.to_vec();
        for (revision, x) in [(1, 5.), (2, -4.)] {
            world
                .get_mut::<ViewPacket>(source)
                .unwrap()
                .resource_generation = revision + 3;
            assert_eq!(
                project_world(&mut world, 2, 1, &camera(x).words(), &[256., 256.], false).unwrap(),
                1000.
            );
            let projected = world.get::<ViewPacket>(target).unwrap();
            assert_eq!(projected.revision, revision);
            assert_eq!(projected.resource_generation, revision + 3);
            assert_eq!(projected.order.as_slice(), &[0]);
            assert_eq!(projected.uniforms[28], (1. - x) as f32);
            assert_eq!(
                world.get::<ViewPacket>(source).unwrap().uniforms.as_slice(),
                original
            );
            assert!(world
                .get::<SceneInstance>(target)
                .unwrap()
                .actors
                .is_empty());
            assert_eq!(
                world
                    .get::<crate::actor_model::Actor>(actor)
                    .unwrap()
                    .input
                    .map(f64::to_bits),
                input.map(f64::to_bits)
            );
            assert_eq!(
                world
                    .get::<crate::actor_model::Actor>(actor)
                    .unwrap()
                    .matrices,
                matrices
            );
            activate_prepared_world(&mut world, 2).unwrap();
            assert_eq!(world.resource::<crate::views::Handles>().active, Some(1));
        }
        super::super::dispose(&mut world, 2).unwrap();
        assert!(world.get::<crate::actor_model::Actor>(actor).is_some());
        super::super::dispose(&mut world, 1).unwrap();
        assert!(world.get::<crate::actor_model::Actor>(actor).is_none());
    }
}

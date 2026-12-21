//! The same numerical crate runs inside this App's Main World, not another host.
use crate::views::{Actor, Handles};
use crate::RuntimeError;
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;

#[derive(Resource, Default)]
pub struct Owner {
    pub generation: u32,
    pub active: bool,
    pub stages: std::collections::BTreeMap<u32, std::sync::Arc<crate::stages::Stage>>,
    pub next_stage: u32,
}
#[derive(Component, Clone, Copy)]
pub struct SceneBinding {
    session: u32,
    scene: u32,
    node: u32,
    revision: Option<u64>,
}
#[derive(Resource)]
pub struct PoseCache {
    query: bevy::ecs::query::QueryState<(Entity, &'static SceneBinding)>,
    bindings: Vec<(Entity, SceneBinding)>,
    pending: Vec<(Entity, u64, Option<[f32; 16]>)>,
    pub visits: u64,
    pub reads: u64,
}
pub fn initialize(world: &mut World) {
    let query = world.query::<(Entity, &SceneBinding)>();
    world.insert_resource(PoseCache {
        query,
        bindings: Vec::new(),
        pending: Vec::new(),
        visits: 0,
        reads: 0,
    });
}
fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
pub fn validate(world: &World, session: u32) -> Result<(), RuntimeError> {
    let owner = world
        .get_resource::<Owner>()
        .ok_or_else(|| error("Stale simulation session"))?;
    if !owner.active || session != owner.generation {
        Err(error("Stale simulation session"))
    } else {
        Ok(())
    }
}
pub fn begin(world: &mut World) -> Result<u32, RuntimeError> {
    if world.resource::<Owner>().active {
        return Err(error("Simulation session already active"));
    }
    let next = world
        .resource::<Owner>()
        .generation
        .checked_add(1)
        .ok_or_else(|| error("Simulation generation exhausted"))?;
    core::flush_entity_retirements(world);
    core::reset_world(world);
    let mut owner = world.resource_mut::<Owner>();
    owner.generation = next;
    owner.active = true;
    Ok(next)
}
pub fn release_driving(world: &mut World, session: u32) -> Result<(), RuntimeError> {
    validate(world, session)?;
    if crate::race_lifecycle::has_native(world, session) {
        return Err(error(
            "Dispose the driving lifecycle before releasing its lease",
        ));
    }
    core::flush_entity_retirements(world);
    core::reset_driving_world(world);
    crate::presentation_rules::clear(world);
    Ok(())
}
pub fn end(world: &mut World, session: u32) -> Result<(), RuntimeError> {
    validate(world, session)?;
    let scene_views = world
        .get_resource::<crate::views::Handles>()
        .into_iter()
        .flat_map(|handles| handles.models.iter())
        .filter(|(_, entity)| {
            world
                .get::<crate::world_scene::Model>(**entity)
                .is_some_and(|model| model.session == session)
        })
        .map(|(view, _)| *view)
        .collect::<Vec<_>>();
    let mut outcome = Ok(());
    for view in scene_views {
        let release = crate::world_scene::dispose(world, view);
        outcome = outcome.and(release);
    }
    crate::asset_core_scene::clear(world, session);
    core::flush_entity_retirements(world);
    core::reset_world(world);
    crate::race_lifecycle::clear(world);
    crate::presentation_rules::clear(world);
    crate::race_audio::clear(world);
    crate::race_frame::clear(world);
    crate::engine_frame::clear(world);
    core::flush_entity_retirements(world);
    crate::asset_core_scene::bank::drain_retired(world);
    {
        let mut owner = world.resource_mut::<Owner>();
        owner.active = false;
        owner.stages.clear();
    }
    // Only a view host can bind actors to scene nodes.
    world.try_resource_scope(|world, mut cache: Mut<PoseCache>| {
        cache.bindings.clear();
        let PoseCache {
            query, bindings, ..
        } = &mut *cache;
        bindings.extend(
            query
                .iter(world)
                .map(|(entity, binding)| (entity, *binding)),
        );
        for (entity, _) in &cache.bindings {
            world.entity_mut(*entity).remove::<SceneBinding>();
        }
        cache.bindings.clear();
        cache.pending.clear();
    });
    crate::ecs_ownership::release_session(world, session);
    outcome
}
pub fn batch(
    world: &mut World,
    session: u32,
    ops: &[u32],
    args: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    validate(world, session)?;
    core::batch_in_world(world, ops, args).map_err(error)
}
pub fn buffer(
    world: &mut World,
    session: u32,
    domain: u32,
    kind: u32,
    id: u32,
    offset: u32,
    count: u32,
    input: Option<&[f64]>,
) -> Result<Vec<f64>, RuntimeError> {
    validate(world, session)?;
    core::flush_entity_retirements(world);
    core::buffer_in_world(
        world,
        domain,
        kind,
        id,
        offset as usize,
        count as usize,
        input,
    )
    .map_err(error)
}
pub fn stats(world: &mut World, session: u32) -> Result<Vec<u32>, RuntimeError> {
    if session != 0 {
        validate(world, session)?;
    }
    let generation = world.resource::<Owner>().generation;
    let active = world.resource::<Owner>().active;
    core::prepare_world(world);
    let entities = world.entities().len();
    let mut values = vec![1, entities];
    values.extend((0..10).map(|kind| core::domain_records(world, kind)));
    values.extend([generation, u32::from(active)]);
    values.extend(core::owned_roots_in_world(world));
    Ok(values)
}
pub fn bind(
    world: &mut World,
    session: u32,
    view: u32,
    actor: u32,
    scene: u32,
    node: u32,
) -> Result<(), RuntimeError> {
    validate(world, session)?;
    let entity = *world
        .resource::<Handles>()
        .actors
        .get(&actor)
        .ok_or_else(|| error("Stale actor"))?;
    if world.get::<Actor>(entity).unwrap().view != view {
        return Err(error("Foreign actor"));
    }
    if core::scenes::matrix(world, scene, node).is_none() {
        return Err(error("Stale scene node"));
    }
    world.entity_mut(entity).insert(SceneBinding {
        session,
        scene,
        node,
        revision: None,
    });
    Ok(())
}
pub fn unbind(world: &mut World, view: u32, actor: u32) -> Result<(), RuntimeError> {
    let entity = *world
        .resource::<Handles>()
        .actors
        .get(&actor)
        .ok_or_else(|| error("Stale actor"))?;
    let actor = world.get::<Actor>(entity).unwrap();
    if actor.view != view {
        return Err(error("Foreign actor"));
    }
    world.entity_mut(entity).remove::<SceneBinding>();
    Ok(())
}
// Cached observation scratch keeps complete validation before any publication,
// including inactive views. Source data is read directly from the actual ECS
// SceneColumns; observation never samples PRS or advances a scene clock.
// Optimization note (app-pose-extraction): grouping repeated nodes by scene could
// reduce handle/index lookups (NOT_MEASURED). Preserve deletion, rebinding,
// epochs, visit/read counters and invalid-sibling atomic commit before A/B.
pub fn update_actors(world: &mut World) -> Result<(), RuntimeError> {
    world.resource_scope(|world, mut cache: Mut<PoseCache>| {
        let PoseCache {
            query,
            bindings,
            pending,
            visits,
            reads,
        } = &mut *cache;
        bindings.clear();
        pending.clear();
        bindings.extend(
            query
                .iter(world)
                .map(|(entity, binding)| (entity, *binding)),
        );
        if bindings.is_empty() {
            return Ok(());
        }
        *visits += bindings.len() as u64;
        let owner = world.resource::<Owner>();
        if !owner.active
            || bindings
                .iter()
                .any(|(_, binding)| binding.session != owner.generation)
        {
            return Err(error("Stale simulation session"));
        }
        for (entity, binding) in bindings.iter() {
            let source = world
                .get_resource::<core::SceneIndex>()
                .and_then(|index| index.entity(binding.scene))
                .and_then(|entity| world.get::<core::SceneColumns>(entity))
                .ok_or_else(|| error("Stale bound scene node"))?;
            let (revision, matrix) = source
                .matrix_changed(binding.node, binding.revision)
                .ok_or_else(|| error("Stale bound scene node"))?;
            pending.push((
                *entity,
                revision,
                matrix.map(|matrix| matrix.map(|value| value as f32)),
            ));
        }
        // All source lookups succeeded. Commit both revisions and matrices only
        // now, so an invalid sibling cannot hide a later pending matrix update.
        for (entity, revision, matrix) in pending.iter() {
            if let Some(matrix) = matrix {
                *reads += 1;
                crate::views::set_actor_matrix(world, *entity, matrix);
                world.get_mut::<SceneBinding>(*entity).unwrap().revision = Some(*revision);
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_driving_clears_held_source_inputs_under_shared_session_lease() {
        let mut world = World::new();
        world.init_resource::<Owner>();
        let session = begin(&mut world).unwrap();
        // Touch holds action 3 in race 1; keyboard press of action 3 is suppressed while touch is held.
        assert_eq!(
            crate::presentation_rules::sources(&mut world, session, false, &[1., 3., 1., 0.])
                .unwrap(),
            vec![0]
        );
        assert!(crate::presentation_rules::sources(
            &mut world,
            session,
            false,
            &[0., 3., 1., 208.]
        )
        .unwrap()
        .is_empty());
        // Primary driving lease ends while a borrowed background scene keeps the same session handle.
        release_driving(&mut world, session).unwrap();
        assert_eq!(
            crate::presentation_rules::sources(&mut world, session, false, &[0., 3., 1., 208.])
                .unwrap(),
            vec![0]
        );
    }
}

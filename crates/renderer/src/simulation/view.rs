//! Desktop-only view ownership. Release models while the scene bank is live,
//! then detach cached actor bindings before session-owned entities retire.
use super::{error, validate, Owner};
use crate::views::{Actor, Handles};
use crate::RuntimeError;
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;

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

pub fn end(world: &mut World, session: u32) -> Result<(), RuntimeError> {
    super::end_session(world, session, dispose_views, detach_bindings)
}

fn dispose_views(world: &mut World, session: u32) -> Result<(), RuntimeError> {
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
    outcome
}

fn detach_bindings(world: &mut World) {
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

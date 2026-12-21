//! The same numerical crate runs inside this App's Main World, not another host.
#[cfg(feature = "desktop")]
mod view;
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
#[cfg(feature = "desktop")]
pub use view::*;

#[derive(Resource, Default)]
pub struct Owner {
    pub generation: u32,
    pub active: bool,
    pub stages: std::collections::BTreeMap<u32, std::sync::Arc<crate::stages::Stage>>,
    pub next_stage: u32,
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
pub fn end_headless(world: &mut World, session: u32) -> Result<(), RuntimeError> {
    end_session(world, session, |_, _| Ok(()), |_| {})
}

// Keep a single teardown order for both hosts. A failed view release must
// still retire this generation and leave the world reusable.
fn end_session(
    world: &mut World,
    session: u32,
    dispose_views: impl FnOnce(&mut World, u32) -> Result<(), RuntimeError>,
    detach_bindings: impl FnOnce(&mut World),
) -> Result<(), RuntimeError> {
    validate(world, session)?;
    let outcome = dispose_views(world, session);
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
    detach_bindings(world);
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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_view_disposal_still_retires_the_race_and_invalidates_old_handles() {
        let mut world = World::new();
        world.init_resource::<Owner>();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        let session = begin(&mut world).unwrap();
        let race = crate::race_lifecycle::create(&mut world, session, &[], true).unwrap();
        let entity = crate::race_lifecycle::race_entity(&world, session, race).unwrap();
        let owned = world.spawn_empty().id();
        crate::ecs_ownership::mark_session(&mut world, owned, session);
        let err = end_session(
            &mut world,
            session,
            |world, id| {
                assert_eq!(id, session);
                assert!(world.get_entity(entity).is_ok());
                Err(error("view release failed"))
            },
            |world| {
                assert!(world.get_entity(entity).is_err());
                assert!(world.get_entity(owned).is_ok());
                assert!(validate(world, session).is_err());
            },
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "view release failed");
        assert!(world.get_entity(owned).is_err());
        let next = begin(&mut world).unwrap();
        assert_ne!(next, session);
        assert!(end_session(&mut world, session, |_, _| panic!(), |_| panic!()).is_err());
        validate(&world, next).unwrap();
        end_headless(&mut world, next).unwrap();
    }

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

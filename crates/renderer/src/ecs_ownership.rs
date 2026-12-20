//! Explicit lifecycle scopes. GPU/shared leases keep their own retirement boundary;
//! only entities deliberately registered in a scope participate in its cleanup.
use bevy::prelude::*;
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionOwned {
    pub generation: u32,
}
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaceOwned {
    pub session: u32,
    pub race: u32,
}
pub fn mark_session(world: &mut World, entity: Entity, generation: u32) {
    world.entity_mut(entity).insert(SessionOwned { generation });
}
pub(crate) fn race_scope(session: u32, race: u32) -> (SessionOwned, RaceOwned) {
    (
        SessionOwned {
            generation: session,
        },
        RaceOwned { session, race },
    )
}
pub fn mark_race(world: &mut World, entity: Entity, session: u32, race: u32) {
    world.entity_mut(entity).insert(race_scope(session, race));
}
/// Called only after the owner's explicit checkpoint/alias/render lease teardown.
/// Shared asset banks and GPU leases are never registered as single-race children.
pub fn release_race(world: &mut World, session: u32, race: u32) -> usize {
    let mut query = world.query::<(Entity, &RaceOwned)>();
    let retired = query
        .iter(world)
        .filter(|(_, owner)| owner.session == session && owner.race == race)
        .map(|(entity, _)| entity)
        .collect::<Vec<_>>();
    let count = retired.len();
    for entity in retired {
        world.despawn(entity);
    }
    count
}
pub fn release_session(world: &mut World, generation: u32) -> usize {
    let mut query = world.query::<(Entity, &SessionOwned)>();
    let retired = query
        .iter(world)
        .filter(|(_, owner)| owner.generation == generation)
        .map(|(entity, _)| entity)
        .collect::<Vec<_>>();
    let count = retired.len();
    for entity in retired {
        world.despawn(entity);
    }
    count
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_scopes_preserve_shared_assets_and_other_sessions() {
        let mut world = World::new();
        let shared = world.spawn_empty().id();
        let a = world.spawn_empty().id();
        let b = world.spawn_empty().id();
        let c = world.spawn_empty().id();
        mark_race(&mut world, a, 1, 1);
        mark_race(&mut world, b, 1, 2);
        mark_session(&mut world, c, 2);
        assert_eq!(release_race(&mut world, 1, 1), 1);
        assert!(world.get_entity(shared).is_ok());
        assert!(world.get_entity(b).is_ok());
        assert_eq!(release_session(&mut world, 1), 1);
        assert!(world.get_entity(c).is_ok());
        assert_eq!(release_race(&mut world, 1, 1), 0);
    }
}

//! One coupled Track root: all route actors/jobs/events/maps share positions,
//! IO and leave→actor-commit→enter continuation barriers. Splitting rows into
//! independently scheduled writers would change that existing protocol.
use super::World as TrackState;
#[cfg(any(test, feature = "test-fixtures"))]
use crate::ecs_storage::with_world;
use bevy_ecs::{prelude::*, world::WorldId};
#[cfg(any(test, feature = "test-fixtures"))]
use std::ops::{Deref, DerefMut};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub entity: Entity,
    pub world: WorldId,
}
#[derive(Component)]
pub struct TrackColumns {
    pub(crate) state: Option<Box<TrackState>>,
    pub(super) identity: Identity,
    access_revision: u64,
}
impl TrackColumns {
    pub fn phase(&mut self) -> Result<super::native::TrackPhase<'_>, &'static str> {
        self.access_revision = self.access_revision.wrapping_add(1);
        Ok(super::native::TrackPhase {
            identity: self.identity,
            state: self.state.as_deref_mut().ok_or("Reentrant Track phase")?,
        })
    }
    pub(crate) fn mark_written(&mut self) {
        self.access_revision = self.access_revision.wrapping_add(1);
    }
    pub fn phase_active(&self) -> bool {
        self.state.is_none()
    }
    pub fn access_revision(&self) -> u64 {
        self.access_revision
    }
}
#[derive(Resource)]
pub(crate) struct Root(Identity);
impl Root {
    pub(crate) fn entity(&self) -> Entity {
        self.0.entity
    }
}
#[derive(Resource)]
pub(crate) struct Capacities(pub(crate) [u32; 512]);
impl Default for Capacities {
    fn default() -> Self {
        Self([0; 512])
    }
}
pub(crate) struct Owner {
    #[cfg(any(test, feature = "test-fixtures"))]
    identity: Identity,
}
impl Owner {
    pub(crate) fn prepare(world: &mut World) {
        if world.contains_resource::<Root>() {
            return;
        }
        let identity = Identity {
            entity: Entity::PLACEHOLDER,
            world: world.id(),
        };
        let entity = world
            .spawn(TrackColumns {
                state: Some(Box::new(TrackState::default())),
                identity,
                access_revision: 0,
            })
            .id();
        let identity = Identity { entity, ..identity };
        world.get_mut::<TrackColumns>(entity).unwrap().identity = identity;
        world.insert_resource(Root(identity));
    }

    pub(crate) fn entity(world: &World) -> Option<Entity> {
        Some(world.get_resource::<Root>()?.0.entity)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    fn loan(&self) -> Loan<'_> {
        let state = with_world(|world| {
            assert_eq!(world.id(), self.identity.world, "Foreign Track World");
            world
                .get_mut::<TrackColumns>(self.identity.entity)
                .expect("Stale Track root")
                .state
                .take()
                .expect("Reentrant Track phase")
        });
        Loan {
            owner: self,
            state: Some(state),
            dirty: false,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn borrow(&self) -> Read<'_> {
        Read(self.loan())
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn borrow_mut(&self) -> Write<'_> {
        Write(self.loan())
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn records(&self) -> u32 {
        with_world(|world| {
            u32::from(
                world.id() == self.identity.world
                    && world.get::<TrackColumns>(self.identity.entity).is_some(),
            )
        })
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) struct Primary;
#[cfg(any(test, feature = "test-fixtures"))]
impl Primary {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn with<R>(&self, f: impl FnOnce(&Owner) -> R) -> R {
        let owner = with_world(|world| {
            Owner::prepare(world);
            Owner {
                identity: world.resource::<Root>().0,
            }
        });
        f(&owner)
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
struct Loan<'a> {
    owner: &'a Owner,
    state: Option<Box<TrackState>>,
    dirty: bool,
}
#[cfg(any(test, feature = "test-fixtures"))]
impl Drop for Loan<'_> {
    fn drop(&mut self) {
        let state = self.state.take().unwrap();
        with_world(|world| {
            assert_eq!(
                world.id(),
                self.owner.identity.world,
                "Foreign Track restore"
            );
            let mut columns = world
                .get_mut::<TrackColumns>(self.owner.identity.entity)
                .expect("Track removed during phase");
            assert!(columns.state.is_none(), "Track acquired a second authority");
            columns.state = Some(state);
            if self.dirty {
                columns.access_revision = columns.access_revision.wrapping_add(1);
            }
        });
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) struct Read<'a>(Loan<'a>);
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) struct Write<'a>(Loan<'a>);
#[cfg(any(test, feature = "test-fixtures"))]
impl Deref for Read<'_> {
    type Target = TrackState;
    fn deref(&self) -> &Self::Target {
        self.0.state.as_deref().unwrap()
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl Deref for Write<'_> {
    type Target = TrackState;
    fn deref(&self) -> &Self::Target {
        self.0.state.as_deref().unwrap()
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl DerefMut for Write<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.dirty = true;
        self.0.state.as_deref_mut().unwrap()
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn with_phase<R>(
    run: impl FnOnce(&mut super::native::TrackPhase<'_>) -> Result<R, &'static str>,
) -> Result<R, &'static str> {
    with_world(|world| with_phase_in(world, run))
}

pub fn with_phase_in<R>(
    world: &mut World,
    run: impl FnOnce(&mut super::native::TrackPhase<'_>) -> Result<R, &'static str>,
) -> Result<R, &'static str> {
    Owner::prepare(world);
    let entity = Owner::entity(world).ok_or("Stale Track root")?;
    let mut columns = world
        .get_mut::<TrackColumns>(entity)
        .ok_or("Stale Track root")?;
    run(&mut columns.phase()?)
}
pub fn root_count(world: &bevy_ecs::world::World) -> usize {
    world
        .get_resource::<Root>()
        .filter(|root| {
            root.0.world == world.id() && world.get::<TrackColumns>(root.0.entity).is_some()
        })
        .map_or(0, |_| 1)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub(super) fn with_capacities<R>(run: impl FnOnce(&mut [u32; 512]) -> R) -> R {
    with_world(|world| {
        world.init_resource::<Capacities>();
        run(&mut world.resource_mut::<Capacities>().0)
    })
}
#[cfg(any(test, feature = "test-fixtures"))]
pub(super) fn capacities_records() -> u32 {
    with_world(|world| u32::from(world.contains_resource::<Capacities>()))
}

// The component owns actors, jobs, events and map lifetimes. Its course
// geometry can be shared through Arc. Compatibility buffers update geometry
// through copy-on-write and retain their original ordered projection.

//! Authored actor identity separated from authoritative ECS state. Each entity
//! owns exactly one stable actor Box. Scheduled phases borrow resident columns;
//! scoped-loan test fixtures separately preserve the older borrowing style.
use bevy_ecs::prelude::*;
use bevy_ecs::{system::SystemParam, world::WorldId};
use openkart_simulation::app_runtime as core;
use std::{
    marker::PhantomData,
    ops::{Deref, DerefMut},
};
type Result<T, E = &'static str> = std::result::Result<T, E>;
#[derive(Component)]
pub struct ActorColumns<T: Send + Sync + 'static> {
    state: Option<Box<T>>,
    revision: u64,
}
impl<T: Send + Sync + 'static> ActorColumns<T> {
    pub fn state(&self) -> Option<&T> {
        self.state.as_deref()
    }
    #[cfg(test)]
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
/// Explicit hot actor access. The payload remains in its component throughout
/// the phase; only checked, phase-local borrow guards are collected.
#[derive(SystemParam)]
pub struct ActorParams<'w, 's, T: Send + Sync + 'static> {
    world: WorldId,
    rows: Query<'w, 's, (Entity, &'static mut ActorColumns<T>)>,
}
pub struct ActorBorrow<'a, T: Send + Sync + 'static>(Mut<'a, ActorColumns<T>>);
impl<T: Send + Sync> Deref for ActorBorrow<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
            .state
            .as_deref()
            .expect("Validated resident AI actor")
    }
}
impl<T: Send + Sync> DerefMut for ActorBorrow<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0
            .state
            .as_deref_mut()
            .expect("Validated resident AI actor")
    }
}
pub struct NativePhase<'a, T: Send + Sync + 'static> {
    rows: Vec<ActorBorrow<'a, T>>,
    dirty: bool,
}
impl<'a, T: Send + Sync> Deref for NativePhase<'a, T> {
    type Target = [ActorBorrow<'a, T>];
    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}
impl<T: Send + Sync> DerefMut for NativePhase<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.dirty = true;
        &mut self.rows
    }
}
impl<T: Send + Sync> Drop for NativePhase<'_, T> {
    fn drop(&mut self) {
        if self.dirty {
            for row in &mut self.rows {
                row.0.revision = row.0.revision.wrapping_add(1);
            }
        }
    }
}
impl<T: Send + Sync> ActorParams<'_, '_, T> {
    pub fn get<'a>(&'a self, actors: &Actors<T>, index: usize) -> Option<&'a T> {
        if actors.world != Some(self.world) {
            return None;
        }
        self.rows.get(*actors.handles.get(index)?).ok()?.1.state()
    }
    pub fn iter<'a>(&'a self, actors: &'a Actors<T>) -> impl Iterator<Item = &'a T> {
        (0..actors.len()).filter_map(move |i| self.get(actors, i))
    }
    pub fn phase<'a>(&'a mut self, actors: &Actors<T>) -> Result<NativePhase<'a, T>> {
        if !actors.handles.is_empty() && actors.world != Some(self.world) {
            return Err("Foreign AI actor World");
        }
        let mut wanted = std::collections::BTreeSet::new();
        for entity in &actors.handles {
            if !wanted.insert(*entity) {
                return Err("Duplicate AI actor entity");
            }
            let (_, row) = self
                .rows
                .get(*entity)
                .map_err(|_| "Stale AI actor entity")?;
            if row.state.is_none() {
                return Err("Reentrant AI actor phase");
            }
        }
        // Query iteration yields disjoint mutable component guards. Preserve
        // authored handle order explicitly rather than ECS/archetype order.
        let mut rows = self
            .rows
            .iter_mut()
            .filter(|(entity, _)| wanted.contains(entity))
            .map(|(entity, row)| (entity, ActorBorrow(row)))
            .collect::<std::collections::BTreeMap<_, _>>();
        let ordered = actors
            .handles
            .iter()
            .map(|entity| rows.remove(entity).expect("Validated resident AI actor"))
            .collect();
        Ok(NativePhase {
            rows: ordered,
            dirty: false,
        })
    }
}
/// Shared numerical kernels can use cold ABI loans or scheduled resident
/// queries without copying actor authority or changing authored iteration.
pub trait Access<T: Send + Sync + 'static> {
    type Row<'a>: DerefMut<Target = T>
    where
        Self: 'a;
    type Phase<'a>: DerefMut<Target = [Self::Row<'a>]>
    where
        Self: 'a;
    fn phase<'a>(&'a mut self, actors: &Actors<T>) -> Result<Self::Phase<'a>>;
    fn native(&self) -> bool {
        false
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
pub struct LegacyAccess;
#[cfg(any(test, feature = "test-fixtures"))]
impl<T: Send + Sync + 'static> Access<T> for LegacyAccess {
    type Row<'a> = Box<T>;
    type Phase<'a> = Phase<T>;
    fn phase<'a>(&'a mut self, actors: &Actors<T>) -> Result<Phase<T>> {
        actors.phase()
    }
}
impl<T: Send + Sync + 'static> Access<T> for ActorParams<'_, '_, T> {
    type Row<'a>
        = ActorBorrow<'a, T>
    where
        Self: 'a;
    type Phase<'a>
        = NativePhase<'a, T>
    where
        Self: 'a;
    fn phase<'a>(&'a mut self, actors: &Actors<T>) -> Result<NativePhase<'a, T>> {
        ActorParams::phase(self, actors)
    }
    fn native(&self) -> bool {
        true
    }
}
pub struct Actors<T: Send + Sync + 'static> {
    world: Option<bevy_ecs::world::WorldId>,
    handles: Vec<Entity>,
    retirements: Option<core::EntityRetirements>,
    marker: PhantomData<fn() -> T>,
}
impl<T: Send + Sync + 'static> Actors<T> {
    pub fn new() -> Self {
        Self {
            world: None,
            handles: Vec::new(),
            retirements: None,
            marker: PhantomData,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn from_values(values: impl IntoIterator<Item = T>) -> Self {
        core::with_ecs_world(|world| Self::from_values_in(world, values))
    }
    pub fn from_values_in(world: &mut World, values: impl IntoIterator<Item = T>) -> Self {
        let mut actors = Self::new();
        for value in values {
            actors.push_in(world, value);
        }
        actors
    }
    pub fn len(&self) -> usize {
        self.handles.len()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn push(&mut self, state: T) {
        core::with_ecs_world(|world| self.push_in(world, state));
    }
    pub fn push_in(&mut self, world: &mut World, state: T) {
        if let Some(id) = self.world {
            assert_eq!(id, world.id(), "Foreign AI actor World");
        } else {
            self.world = Some(world.id());
            self.retirements = Some(core::EntityRetirements::in_world(world));
        }
        self.handles.push(
            world
                .spawn(ActorColumns {
                    state: Some(Box::new(state)),
                    revision: 0,
                })
                .id(),
        );
    }
    pub fn check_world(&self, world: &World) -> Result<()> {
        if self.world.is_some_and(|id| id != world.id()) {
            return Err("Foreign AI actor World");
        }
        Ok(())
    }
    pub fn clear_in(&mut self, world: &mut World) -> Result<()> {
        self.check_world(world)?;
        for entity in self.handles.drain(..) {
            world.despawn(entity);
        }
        Ok(())
    }
    pub fn get<'a>(&self, world: &'a World, index: usize) -> Option<&'a T> {
        if self.world != Some(world.id()) {
            return None;
        }
        world
            .get::<ActorColumns<T>>(*self.handles.get(index)?)?
            .state()
    }
    pub fn iter<'a>(&'a self, world: &'a World) -> impl Iterator<Item = &'a T> {
        self.handles
            .iter()
            .enumerate()
            .filter_map(move |(index, _)| self.get(world, index))
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn phase(&self) -> Result<Phase<T>> {
        if self.handles.is_empty() {
            return Ok(Phase {
                world: self.world,
                handles: Vec::new(),
                values: Vec::new(),
                dirty: false,
            });
        }
        core::with_ecs_world(|world| {
            if self.world != Some(world.id()) {
                return Err("Foreign AI actor World");
            }
            // Validate every entity generation/loan before taking any authority.
            for entity in &self.handles {
                let state = world
                    .get::<ActorColumns<T>>(*entity)
                    .ok_or("Stale AI actor entity")?;
                if state.state.is_none() {
                    return Err("Reentrant AI actor phase");
                }
            }
            let mut values = Vec::with_capacity(self.handles.len());
            for entity in &self.handles {
                values.push(
                    world
                        .get_mut::<ActorColumns<T>>(*entity)
                        .unwrap()
                        .state
                        .take()
                        .unwrap(),
                );
            }
            Ok(Phase {
                world: self.world,
                handles: self.handles.clone(),
                values,
                dirty: false,
            })
        })
    }
}
impl<T: Send + Sync + 'static> Drop for Actors<T> {
    fn drop(&mut self) {
        if let Some(queue) = self.retirements.as_ref() {
            queue.retire(self.handles.drain(..));
        }
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
pub struct Phase<T: Send + Sync + 'static> {
    world: Option<bevy_ecs::world::WorldId>,
    handles: Vec<Entity>,
    values: Vec<Box<T>>,
    dirty: bool,
}
#[cfg(any(test, feature = "test-fixtures"))]
impl<T: Send + Sync + 'static> Deref for Phase<T> {
    type Target = [Box<T>];
    fn deref(&self) -> &Self::Target {
        &self.values
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl<T: Send + Sync + 'static> DerefMut for Phase<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.dirty = true;
        &mut self.values
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl<T: Send + Sync + 'static> Drop for Phase<T> {
    fn drop(&mut self) {
        if self.handles.is_empty() {
            return;
        }
        core::with_ecs_world(|world| {
            assert_eq!(self.world, Some(world.id()), "Foreign AI phase restore");
            for (entity, value) in self.handles.iter().zip(self.values.drain(..)) {
                let mut actor = world
                    .get_mut::<ActorColumns<T>>(*entity)
                    .expect("AI actor removed during phase");
                assert!(
                    actor.state.is_none(),
                    "AI actor acquired duplicate authority"
                );
                actor.state = Some(value);
                if self.dirty {
                    actor.revision = actor.revision.wrapping_add(1);
                }
            }
        });
    }
}
// Resident queries retain a checked phase-local handle map to preserve authored
// pair and side-effect order. A persistent typed arena may avoid this bounded
// allocation; verify stale-generation rejection, partial failure and CPU tails
// before replacing it. Cold ABI loans below remain outside scheduled simulation.

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    #[test]
    fn scheduled_query_keeps_payload_resident_and_authored_order_on_failure() {
        use bevy_ecs::system::SystemState;
        let mut world = World::new();
        let mut actors = core::in_world(&mut world, || Actors::from_values([[1., 2.], [3., 4.]]));
        actors.handles.reverse();
        let handles = actors.handles.clone();
        let pointer = actors.get(&world, 0).unwrap().as_ptr();
        let mut query = SystemState::<ActorParams<[f64; 2]>>::new(&mut world);
        {
            let mut access = query.get_mut(&mut world);
            let result: Result<()> = (|| {
                let mut phase = access.phase(&actors)?;
                assert_eq!(phase[0][0], 3.);
                assert_eq!(phase[1][0], 1.);
                assert_eq!(phase[0].as_ptr(), pointer);
                // No take/restore window exists, even inside a mutable phase.
                assert!(phase.iter().all(|row| row.0.state.is_some()));
                phase[0][1] = 7.;
                Err("expected partial failure")
            })();
            assert_eq!(result, Err("expected partial failure"));
            assert_eq!(access.get(&actors, 0).unwrap()[1], 7.);
            assert_eq!(access.get(&actors, 0).unwrap().as_ptr(), pointer);
        }
        assert_eq!(
            world
                .get::<ActorColumns<[f64; 2]>>(handles[0])
                .unwrap()
                .revision(),
            1
        );
        // A stale second handle must reject before mutating the first row.
        world.despawn(handles[1]);
        let mut access = query.get_mut(&mut world);
        assert!(access.phase(&actors).is_err());
        assert_eq!(access.get(&actors, 0).unwrap()[1], 7.);
    }
    #[test]
    fn actual_component_phase_preserves_author_order_restores_and_retires() {
        let mut world = World::new();
        let actors = core::in_world(&mut world, || {
            Actors::<[f64; 2]>::from_values([[-0., 1.], [2., 3.]])
        });
        let entities = actors.handles.clone();
        let pointer = actors.get(&world, 0).unwrap().as_ptr();
        core::in_world(&mut world, || {
            let result: Result<()> = (|| {
                let mut phase = actors.phase()?;
                phase[0][1] = 7.;
                assert_eq!(phase[0].as_ptr(), pointer);
                assert!(actors.phase().is_err());
                Err("expected")
            })();
            assert_eq!(result, Err("expected"));
            assert!(catch_unwind(AssertUnwindSafe(|| {
                let mut phase = actors.phase().unwrap();
                phase[1][0] = 11.;
                panic!("expected unwind")
            }))
            .is_err());
        });
        assert_eq!(
            actors.get(&world, 0).unwrap()[0].to_bits(),
            (-0f64).to_bits()
        );
        assert_eq!(actors.get(&world, 0).unwrap().as_ptr(), pointer);
        assert_eq!(actors.get(&world, 0).unwrap()[1], 7.);
        assert_eq!(actors.get(&world, 1).unwrap()[0], 11.);
        assert_eq!(
            world
                .get::<ActorColumns<[f64; 2]>>(entities[0])
                .unwrap()
                .revision(),
            2
        );
        assert!(actors.get(&World::new(), 0).is_none());
        world.despawn(entities[0]);
        let replacement = world
            .spawn(ActorColumns {
                state: Some(Box::new([23., 24.])),
                revision: 0,
            })
            .id();
        core::in_world(&mut world, || assert!(actors.phase().is_err()));
        assert_eq!(
            world
                .get::<ActorColumns<[f64; 2]>>(replacement)
                .unwrap()
                .state()
                .unwrap()[0],
            23.
        );
        drop(actors);
        core::flush_entity_retirements(&mut world);
        assert!(world.get_entity(entities[1]).is_err());
        assert!(world.get_entity(replacement).is_ok());
    }
}

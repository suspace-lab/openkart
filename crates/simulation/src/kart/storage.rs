//! Exclusive same-World phase loans for the two physics roots. Handles contain
//! identity only; each component owns one stable Box and never a mirrored state.
#[cfg(any(test, feature = "test-fixtures"))]
use crate::ecs_storage::with_world;
use bevy_ecs::{component::Mutable, prelude::*, world::WorldId};
use std::marker::PhantomData;
#[cfg(any(test, feature = "test-fixtures"))]
use std::ops::{Deref, DerefMut};

pub(crate) trait Columns: Component<Mutability = Mutable> {
    type State: Send + Sync + 'static;
    fn new(value: Box<Self::State>) -> Self;
    #[cfg(any(test, feature = "test-fixtures"))]
    fn state(&self) -> &Option<Box<Self::State>>;
    fn state_mut(&mut self) -> &mut Option<Box<Self::State>>;
    fn written(&mut self);
}
#[derive(Resource)]
pub(crate) struct Owner<C: Columns> {
    entity: Entity,
    world: WorldId,
    marker: PhantomData<fn() -> C>,
}
impl<C: Columns> Owner<C> {
    #[cfg(test)]
    pub fn new(value: C::State) -> Self {
        with_world(|world| Self::spawn(world, value))
    }
    pub(crate) fn spawn(world: &mut World, value: C::State) -> Self {
        Self {
            entity: world.spawn(C::new(Box::new(value))).id(),
            world: world.id(),
            marker: PhantomData,
        }
    }
    pub(crate) fn entity(&self) -> Entity {
        self.entity
    }
    pub(crate) fn world(&self) -> WorldId {
        self.world
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    fn loan(&self) -> Loan<'_, C> {
        let value = with_world(|world| {
            assert_eq!(
                world.id(),
                self.world,
                "Physics root belongs to another World"
            );
            let mut columns = world
                .get_mut::<C>(self.entity)
                .expect("Stale physics root entity");
            columns
                .state_mut()
                .take()
                .expect("Reentrant physics root phase")
        });
        Loan {
            owner: self,
            value: Some(value),
            dirty: false,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn borrow(&self) -> Read<'_, C> {
        Read(self.loan())
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn borrow_mut(&self) -> Write<'_, C> {
        Write(self.loan())
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn records(&self) -> u32 {
        with_world(|world| {
            u32::from(world.id() == self.world && world.get::<C>(self.entity).is_some())
        })
    }
}
/// Identity of the primary vehicle selected at the production session boundary.
pub(crate) struct Primary<C>(PhantomData<fn() -> C>);

impl<C: Columns> Primary<C> {
    pub(crate) const fn new() -> Self {
        Self(PhantomData)
    }

    pub(crate) fn prepare(&self, world: &mut World, state: impl FnOnce() -> C::State) {
        if !world.contains_resource::<Owner<C>>() {
            let owner = Owner::<C>::spawn(world, state());
            world.insert_resource(owner);
        }
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn with<R>(&self, f: impl FnOnce(&Owner<C>) -> R) -> R
    where
        C::State: Default,
    {
        let owner = with_world(|world| {
            self.prepare(world, C::State::default);
            let owner = world.resource::<Owner<C>>();
            Owner {
                entity: owner.entity,
                world: owner.world,
                marker: PhantomData,
            }
        });
        f(&owner)
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
struct Loan<'a, C: Columns> {
    owner: &'a Owner<C>,
    value: Option<Box<C::State>>,
    dirty: bool,
}
#[cfg(any(test, feature = "test-fixtures"))]
impl<C: Columns> Drop for Loan<'_, C> {
    fn drop(&mut self) {
        let value = self.value.take().expect("Physics phase already restored");
        with_world(|world| {
            assert_eq!(
                world.id(),
                self.owner.world,
                "Physics restore belongs to another World"
            );
            let mut columns = world
                .get_mut::<C>(self.owner.entity)
                .expect("Physics root removed during exclusive phase");
            assert!(
                columns.state().is_none(),
                "Physics root acquired a second authority"
            );
            *columns.state_mut() = Some(value);
            if self.dirty {
                columns.written();
            }
        });
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) struct Read<'a, C: Columns>(Loan<'a, C>);
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) struct Write<'a, C: Columns>(Loan<'a, C>);
#[cfg(any(test, feature = "test-fixtures"))]
impl<C: Columns> Deref for Read<'_, C> {
    type Target = C::State;
    fn deref(&self) -> &Self::Target {
        self.0.value.as_deref().unwrap()
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl<C: Columns> Deref for Write<'_, C> {
    type Target = C::State;
    fn deref(&self) -> &Self::Target {
        self.0.value.as_deref().unwrap()
    }
}
#[cfg(any(test, feature = "test-fixtures"))]
impl<C: Columns> DerefMut for Write<'_, C> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.dirty = true;
        self.0.value.as_deref_mut().unwrap()
    }
}

// Deferred optimization (physics-compatibility-domain-loan): only the explicit
// compatibility adapter uses these stable Box loans. Native KernelParams borrows Kart/Step
// in place and all numerical kernels share the same code. Removing the external
// adapter entirely is not yet measured; preserve reentry rejection, stable public
// pointers, substep/callback order, checkpoints and partial-failure semantics.

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    #[derive(Component)]
    struct TestColumns {
        state: Option<Box<[f64; 3]>>,
        writes: u64,
    }
    impl Columns for TestColumns {
        type State = [f64; 3];
        fn new(state: Box<Self::State>) -> Self {
            Self {
                state: Some(state),
                writes: 0,
            }
        }
        fn state(&self) -> &Option<Box<Self::State>> {
            &self.state
        }
        fn state_mut(&mut self) -> &mut Option<Box<Self::State>> {
            &mut self.state
        }
        fn written(&mut self) {
            self.writes += 1;
        }
    }
    #[test]
    fn same_box_restores_on_error_and_unwind_and_rejects_reentry_stale_and_foreign() {
        let mut world = World::new();
        crate::app_runtime::in_world(&mut world, || {
            let owner = Owner::<TestColumns>::new([-0., 2., 3.]);
            let address = owner.borrow().as_ptr();
            let result: Result<(), &str> = (|| {
                let mut value = owner.borrow_mut();
                value[1] = 7.;
                assert_eq!(value.as_ptr(), address);
                assert!(with_world(|w| w
                    .get::<TestColumns>(owner.entity)
                    .unwrap()
                    .state
                    .is_none()));
                assert!(catch_unwind(AssertUnwindSafe(|| drop(owner.borrow()))).is_err());
                Err("phase failure")
            })();
            assert_eq!(result, Err("phase failure"));
            assert_eq!(owner.borrow().as_ptr(), address);
            assert!(catch_unwind(AssertUnwindSafe(|| {
                let mut v = owner.borrow_mut();
                v[2] = 11.;
                panic!("phase unwind")
            }))
            .is_err());
            with_world(|w| {
                let value = w.get::<TestColumns>(owner.entity).unwrap();
                assert_eq!(value.state.as_ref().unwrap().as_ptr(), address);
                assert_eq!(
                    value.state.as_ref().unwrap()[0].to_bits(),
                    (-0f64).to_bits()
                );
                assert_eq!(value.state.as_ref().unwrap()[1..], [7., 11.]);
                assert_eq!(value.writes, 2);
            });
            let foreign = Owner::<TestColumns> {
                entity: owner.entity,
                world: World::new().id(),
                marker: PhantomData,
            };
            assert!(catch_unwind(AssertUnwindSafe(|| drop(foreign.borrow()))).is_err());
            assert_eq!(owner.borrow().as_ptr(), address);
            with_world(|w| {
                w.despawn(owner.entity);
            });
            assert!(catch_unwind(AssertUnwindSafe(|| drop(owner.borrow()))).is_err());
        });
    }
}

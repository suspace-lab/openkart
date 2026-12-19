//! Shared ECS storage helpers and the standalone ABI registry.
//! Production App callers supply their own World.
use bevy_ecs::prelude::*;
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
use std::cell::Ref;
use std::cell::{RefCell, RefMut};
#[cfg(not(feature = "app-world"))]
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
#[cfg(not(feature = "app-world"))]
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
thread_local! { static REGISTRY:RefCell<World>=RefCell::new(World::new()); }
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(crate) fn with_world<R>(f: impl FnOnce(&mut World) -> R) -> R {
    assert_app_scope();
    REGISTRY.with(|world| f(&mut world.borrow_mut()))
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(crate) fn registry_entities() -> u32 {
    with_world(|world| world.entities().len())
}
struct State<T: 'static>(Rc<RefCell<Box<T>>>);
/// Cached reference to the same non-send resource stored in the registry.
/// A kernel borrows its domain, not the registry: nested road/route/scene calls
/// keep their original RefCell checks without holding a global World borrow.
pub(crate) struct Cell<T: 'static> {
    value: Rc<RefCell<Box<T>>>,
}
impl<T: 'static> Cell<T> {
    #[cfg(not(feature = "app-world"))]
    pub fn new(value: T) -> Self {
        let value = Rc::new(RefCell::new(Box::new(value)));
        with_world(|world| world.insert_non_send_resource(State(value.clone())));
        Self { value }
    }
    #[cfg(feature = "app-world")]
    pub(crate) fn in_world(world: &mut World, initialize: impl FnOnce() -> T) -> Self {
        if let Some(state) = world.get_non_send_resource::<State<T>>() {
            return Self {
                value: state.0.clone(),
            };
        }
        let value = Rc::new(RefCell::new(Box::new(initialize())));
        world.insert_non_send_resource(State(value.clone()));
        Self { value }
    }
    #[cfg(feature = "app-world")]
    pub(crate) fn registered(world: &World) -> bool {
        world.get_non_send_resource::<State<T>>().is_some()
    }
    #[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
    pub fn borrow(&self) -> Ref<'_, T> {
        assert_app_scope();
        Ref::map(self.value.borrow(), |v| &**v)
    }
    #[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
    pub fn borrow_mut(&self) -> RefMut<'_, T> {
        assert_app_scope();
        self.borrow_mut_in_world()
    }

    pub(crate) fn borrow_mut_in_world(&self) -> RefMut<'_, T> {
        RefMut::map(self.value.borrow_mut(), |v| &mut **v)
    }
    #[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
    pub fn records(&self) -> u32 {
        // Read the actual registered resource; hot kernels use the cached handle.
        with_world(|world| {
            u32::from(
                world
                    .get_non_send_resource::<State<T>>()
                    .is_some_and(|s| Rc::ptr_eq(&s.0, &self.value)),
            )
        })
    }
}
#[cfg(not(feature = "app-world"))]
#[derive(Component)]
pub(crate) struct Row<T: Send + Sync + 'static>(Arc<RwLock<Box<T>>>);
#[cfg(not(feature = "app-world"))]
pub(crate) struct Read<'a, T>(RwLockReadGuard<'a, Box<T>>);
#[cfg(not(feature = "app-world"))]
pub(crate) struct Write<'a, T>(RwLockWriteGuard<'a, Box<T>>);
#[cfg(not(feature = "app-world"))]
impl<T> Deref for Read<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
#[cfg(not(feature = "app-world"))]
impl<T> Deref for Write<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
#[cfg(not(feature = "app-world"))]
impl<T> DerefMut for Write<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}
#[cfg(not(feature = "app-world"))]
impl<T: Send + Sync> Row<T> {
    pub fn read(&self) -> Read<'_, T> {
        Read(self.0.try_read().expect("Reentrant ECS component read"))
    }
    pub fn write(&self) -> Write<'_, T> {
        Write(self.0.try_write().expect("Reentrant ECS component write"))
    }
}
#[cfg(not(feature = "app-world"))]
struct Entry<T: Send + Sync + 'static> {
    entity: Entity,
    row: Row<T>,
}
/// Author-order handles cache the exact Arc stored in each component. Only
/// spawn/despawn/scheduling borrow World; arithmetic never hashes Entity IDs.
// Deferred optimization (ecs-row-layout): stable boxed ABI values and checked locks retain
// public alias/lifecycle guarantees. Packed hot columns and phase-owned access
// may reduce indirections (not yet measured); prove callbacks, retry, view stability
// and end-to-end CPU/memory A/B before removing these checks.
#[cfg(not(feature = "app-world"))]
pub(crate) struct Rows<T: Send + Sync + 'static> {
    handles: Vec<Option<Entry<T>>>,
}
#[cfg(not(feature = "app-world"))]
impl<T: Send + Sync> Default for Rows<T> {
    fn default() -> Self {
        Self::new()
    }
}
#[cfg(not(feature = "app-world"))]
impl<T: Send + Sync> Rows<T> {
    pub const fn new() -> Self {
        Self {
            handles: Vec::new(),
        }
    }
    pub fn len(&self) -> usize {
        self.handles.len()
    }
    pub fn entity(&self, id: usize) -> Option<Entity> {
        Some(self.handles.get(id)?.as_ref()?.entity)
    }
    pub fn get(&self, id: usize) -> Option<Read<'_, T>> {
        assert_app_scope();
        Some(self.handles.get(id)?.as_ref()?.row.read())
    }
    pub fn get_mut(&mut self, id: usize) -> Option<Write<'_, T>> {
        assert_app_scope();
        Some(self.handles.get(id)?.as_ref()?.row.write())
    }
    pub fn read(&self, id: usize) -> Read<'_, T> {
        self.get(id).expect("ECS row handle invalid")
    }
    pub fn write(&mut self, id: usize) -> Write<'_, T> {
        self.get_mut(id).expect("ECS row handle invalid")
    }
    pub fn iter(&self) -> impl Iterator<Item = Read<'_, T>> {
        (0..self.len()).filter_map(|id| self.get(id))
    }
    pub fn push(&mut self, value: T) {
        let row = Row(Arc::new(RwLock::new(Box::new(value))));
        let entity = with_world(|w| w.spawn(Row(row.0.clone())).id());
        self.handles.push(Some(Entry { entity, row }));
    }
    pub fn despawn(&mut self, id: usize) {
        if let Some(entry) = self.handles.get_mut(id).and_then(Option::take) {
            with_world(|w| {
                w.despawn(entry.entity);
            });
        }
    }
    pub fn entities(&self) -> u32 {
        self.handles.iter().filter(|e| e.is_some()).count() as u32
    }
}
#[cfg(not(feature = "app-world"))]
impl<T: Send + Sync> Drop for Rows<T> {
    fn drop(&mut self) {
        if self.handles.iter().any(Option::is_some) {
            // No registry access after TLS teardown; live reentry is an error.
            let _ = REGISTRY.try_with(|w| {
                let mut w = w.borrow_mut();
                for entry in self.handles.iter().flatten() {
                    w.despawn(entry.entity);
                }
            });
        }
    }
}
#[cfg(not(feature = "app-world"))]
impl<T: Send + Sync> FromIterator<T> for Rows<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut rows = Self::new();
        for value in iter {
            rows.push(value);
        }
        rows
    }
}

#[inline]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
fn assert_app_scope() {
    #[cfg(feature = "app-world")]
    assert!(
        fixture_world::app_scope_active(),
        "Core used outside App World scope"
    );
}

#[cfg(all(feature = "app-world", any(test, feature = "test-fixtures")))]
mod fixture_world {
    use super::*;

    thread_local! { static APP_WORLD_ID:std::cell::Cell<Option<bevy_ecs::world::WorldId>> = const {std::cell::Cell::new(None)}; }
    thread_local! { static APP_LOAN:std::cell::Cell<bool> = const {std::cell::Cell::new(false)}; }

    // Fixture for comparing historical implicit borrows to production ECS access.
    /// Temporarily lend the actual App World to existing checked kernel accessors.
    /// The idle TLS World is empty scratch, never a second authoritative registry.
    /// No App update, callback or nested lease may run inside this synchronous scope.
    pub(crate) fn with_fixture_world<R>(world: &mut World, action: impl FnOnce() -> R) -> R {
        APP_WORLD_ID.with(|owner| match owner.get() {
            Some(id) => assert_eq!(id, world.id(), "Core belongs to another App World"),
            None => owner.set(Some(world.id())),
        });
        assert!(
            !APP_LOAN.with(|active| active.replace(true)),
            "Reentrant App World lease"
        );
        REGISTRY.with(|registry| std::mem::swap(world, &mut registry.borrow_mut()));
        struct Restore<'a>(&'a mut World);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                REGISTRY.with(|registry| std::mem::swap(self.0, &mut registry.borrow_mut()));
                APP_LOAN.with(|active| active.set(false));
            }
        }
        let _restore = Restore(world);
        action()
    }

    pub(crate) fn app_scope_active() -> bool {
        APP_LOAN.try_with(|active| active.get()).unwrap_or(false)
    }
}

#[cfg(all(feature = "app-world", any(test, feature = "test-fixtures")))]
pub(crate) use fixture_world::{app_scope_active, with_fixture_world};

//! Actual animation components and immutable generational leases. External
//! capabilities route to the same App; hot actor phases borrow disjoint queries.
use crate::{
    actor_animation::{AwardAccess, AwardPublication, Transition},
    actor_asset::PetAnimation,
};
use bevy::{ecs::world::WorldId, prelude::*};
use std::{
    marker::PhantomData,
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex},
};
type R<T> = Result<T, &'static str>;
#[derive(Component)]
pub(crate) struct TransitionState(pub Transition);
#[derive(Component)]
pub(crate) struct PetState(pub PetAnimation);
#[derive(Resource, Default)]
pub(crate) struct Registry(Arc<Mutex<Vec<Entity>>>);
pub(crate) struct Lease<T> {
    pub entity: Entity,
    world: WorldId,
    retired: Arc<Mutex<Vec<Entity>>>,
    marker: PhantomData<fn() -> T>,
}
impl<T> Drop for Lease<T> {
    fn drop(&mut self) {
        if let Ok(mut retired) = self.retired.lock() {
            retired.push(self.entity);
        }
        crate::cold_runtime::try_drain_animations(self.world);
    }
}
pub(crate) type Shared<T> = Arc<Lease<T>>;
fn lease<T>(world: &mut World, entity: Entity) -> Shared<T> {
    world.init_resource::<Registry>();
    Arc::new(Lease {
        entity,
        world: world.id(),
        retired: world.resource::<Registry>().0.clone(),
        marker: PhantomData,
    })
}
pub(crate) fn create_transition(
    world: &mut World,
    state: Transition,
) -> crate::actor_animation::SharedTransition {
    let entity = world.spawn(TransitionState(state)).id();
    lease(world, entity)
}
pub(crate) fn create_pet(world: &mut World, state: PetAnimation) -> crate::actor_asset::SharedPet {
    let entity = world.spawn(PetState(state)).id();
    lease(world, entity)
}
pub(crate) fn drain_retired(world: &mut World) {
    let Some(registry) = world.get_resource::<Registry>() else {
        return;
    };
    let queue = registry.0.clone();
    loop {
        let retired = std::mem::take(&mut *queue.lock().expect("Animation retirement queue"));
        if retired.is_empty() {
            break;
        }
        for entity in retired {
            world.despawn(entity);
        }
    }
}
pub(crate) fn stats(world: &mut World) -> [usize; 2] {
    [
        world.query::<&TransitionState>().iter(world).count(),
        world.query::<&PetState>().iter(world).count(),
    ]
}
pub(crate) struct CharacterFrame<'a> {
    state: Mut<'a, Transition>,
    award: Option<Mut<'a, Transition>>,
    descendants: Vec<Mut<'a, Transition>>,
}
impl Deref for CharacterFrame<'_> {
    type Target = Transition;
    fn deref(&self) -> &Transition {
        &self.state
    }
}
impl DerefMut for CharacterFrame<'_> {
    fn deref_mut(&mut self) -> &mut Transition {
        &mut self.state
    }
}
struct Children<'a, 'w> {
    first: Option<&'a mut Transition>,
    rest: &'a mut [Mut<'w, Transition>],
}
impl AwardAccess for Children<'_, '_> {
    fn reset(&mut self) -> R<()> {
        let first = self
            .first
            .as_deref_mut()
            .ok_or("Unbound award controller")?;
        let (next, rest) = match self.rest.split_first_mut() {
            Some((next, rest)) => (Some(&mut **next), rest),
            None => (None, &mut [][..]),
        };
        first.reset_with_award(&mut Children { first: next, rest })
    }
    fn request(&mut self, state: u32) -> R<()> {
        self.first
            .as_deref_mut()
            .ok_or("Unbound award controller")?
            .resource_request(state)
    }
    fn pending(&self) -> R<bool> {
        Ok(self
            .first
            .as_deref()
            .ok_or("Unbound award controller")?
            .resource_pending())
    }
    fn sample(&mut self, time: u32) -> R<AwardPublication<'_>> {
        let owner = self
            .first
            .as_deref_mut()
            .ok_or("Unbound award controller")?;
        owner.update(time)?;
        Ok(owner.publication())
    }
}
impl CharacterFrame<'_> {
    pub fn reset(&mut self) -> R<()> {
        self.state.reset_with_award(&mut Children {
            first: self.award.as_deref_mut(),
            rest: &mut self.descendants,
        })
    }
    pub fn command(&mut self, op: u32, state: u32) -> R<()> {
        self.state.command_with_award(
            op,
            state,
            &mut Children {
                first: self.award.as_deref_mut(),
                rest: &mut self.descendants,
            },
        )
    }
    pub fn drive(&mut self, time: u32, input: &[f64]) -> R<()> {
        self.state.drive_with_award(
            time,
            input,
            &mut Children {
                first: self.award.as_deref_mut(),
                rest: &mut self.descendants,
            },
        )
    }
    pub fn sample_controller(&mut self, time: u32) -> R<()> {
        self.state.sample_controller_with_award(
            time,
            &mut Children {
                first: self.award.as_deref_mut(),
                rest: &mut self.descendants,
            },
        )
    }
}
fn frame<'a>(
    state: Mut<'a, TransitionState>,
    award: Option<Mut<'a, TransitionState>>,
) -> CharacterFrame<'a> {
    CharacterFrame {
        state: state.map_unchanged(|state| &mut state.0),
        award: award.map(|award| award.map_unchanged(|state| &mut state.0)),
        descendants: Vec::new(),
    }
}
fn chain(
    world: WorldId,
    owner: &Lease<Transition>,
    mut next: impl FnMut(Entity) -> R<Option<crate::actor_animation::SharedTransition>>,
) -> R<bevy::ecs::entity::UniqueEntityVec> {
    validate(world, owner)?;
    let mut entities = vec![owner.entity];
    let mut current = owner.entity;
    while let Some(award) = next(current)? {
        validate(world, &award)?;
        if entities.contains(&award.entity) || entities.len() >= 4096 {
            return Err("Cyclic or over-budget character awards");
        };
        current = award.entity;
        entities.push(current);
    }
    Ok(entities.into_iter().collect())
}
fn chained_frame<'a>(mut states: Vec<Mut<'a, TransitionState>>) -> R<CharacterFrame<'a>> {
    if states.is_empty() {
        return Err("Stale character transition");
    };
    let first = states.remove(0);
    let award = (!states.is_empty()).then(|| states.remove(0));
    let mut result = frame(first, award);
    result.descendants = states
        .into_iter()
        .map(|state| state.map_unchanged(|state| &mut state.0))
        .collect();
    Ok(result)
}
fn validate<T>(world: WorldId, owner: &Lease<T>) -> R<()> {
    if world != owner.world {
        Err("Foreign animation World")
    } else {
        Ok(())
    }
}
pub(crate) trait AnimationAccess {
    fn transition<'a>(&'a mut self, owner: &Lease<Transition>) -> R<CharacterFrame<'a>>;
    fn pet<'a>(&'a mut self, owner: &Lease<PetAnimation>) -> R<Mut<'a, PetAnimation>>;
    fn create_transition(
        &mut self,
        state: Transition,
    ) -> R<crate::actor_animation::SharedTransition>;
    fn bind_award(
        &mut self,
        owner: &Lease<Transition>,
        award: crate::actor_animation::SharedTransition,
        active: bool,
    ) -> R<()>;
}
impl Lease<Transition> {
    pub(crate) fn lock<'a>(&self, access: &'a mut dyn AnimationAccess) -> R<CharacterFrame<'a>> {
        access.transition(self)
    }
}
impl Lease<PetAnimation> {
    pub(crate) fn lock<'a>(&self, access: &'a mut dyn AnimationAccess) -> R<Mut<'a, PetAnimation>> {
        access.pet(self)
    }
}
pub(crate) struct WorldAnimations<'a>(pub &'a mut World);
impl AnimationAccess for WorldAnimations<'_> {
    fn transition<'a>(&'a mut self, owner: &Lease<Transition>) -> R<CharacterFrame<'a>> {
        validate(self.0.id(), owner)?;
        let award = self
            .0
            .get::<TransitionState>(owner.entity)
            .ok_or("Stale character transition")?
            .0
            .award
            .clone();
        if let Some(award) = award {
            if self
                .0
                .get::<TransitionState>(award.entity)
                .ok_or("Stale character award")?
                .0
                .award
                .is_some()
            {
                let entities = chain(self.0.id(), owner, |entity| {
                    self.0
                        .get::<TransitionState>(entity)
                        .map(|state| state.0.award.clone())
                        .ok_or("Stale character award")
                })?;
                return chained_frame(
                    self.0
                        .query::<&mut TransitionState>()
                        .iter_many_unique_mut(self.0, entities)
                        .collect(),
                );
            }
            validate(self.0.id(), &award)?;
            let [state, award] = self
                .0
                .query::<&mut TransitionState>()
                .get_many_mut(self.0, [owner.entity, award.entity])
                .map_err(|_| "Aliased or stale character award")?;
            Ok(frame(state, Some(award)))
        } else {
            Ok(frame(
                self.0
                    .get_mut::<TransitionState>(owner.entity)
                    .ok_or("Stale character transition")?,
                None,
            ))
        }
    }
    fn pet<'a>(&'a mut self, owner: &Lease<PetAnimation>) -> R<Mut<'a, PetAnimation>> {
        validate(self.0.id(), owner)?;
        Ok(self
            .0
            .get_mut::<PetState>(owner.entity)
            .ok_or("Stale pet animation")?
            .map_unchanged(|state| &mut state.0))
    }
    fn create_transition(
        &mut self,
        state: Transition,
    ) -> R<crate::actor_animation::SharedTransition> {
        Ok(create_transition(self.0, state))
    }
    fn bind_award(
        &mut self,
        owner: &Lease<Transition>,
        award: crate::actor_animation::SharedTransition,
        active: bool,
    ) -> R<()> {
        validate(self.0.id(), owner)?;
        validate(self.0.id(), &award)?;
        let ancestors = chain(self.0.id(), &award, |entity| {
            self.0
                .get::<TransitionState>(entity)
                .map(|state| state.0.award.clone())
                .ok_or("Stale character award")
        })?;
        if ancestors.contains(&owner.entity) {
            return Err("Cyclic character award");
        };
        let [mut state, mut other] = self
            .0
            .query::<&mut TransitionState>()
            .get_many_mut(self.0, [owner.entity, award.entity])
            .map_err(|_| "Character and award cannot share a transition")?;
        other.0.control("single", false)?;
        state.0.award_shared(award, active)
    }
}
pub(crate) struct QueryAnimations<'a, 'w, 's> {
    world: WorldId,
    transitions: &'a mut Query<'w, 's, &'static mut TransitionState>,
    pets: &'a mut Query<'w, 's, &'static mut PetState>,
}

/// Sole cold construction payload until the normal Commands barrier installs
/// it. No existing component is removed, copied, or replaced during a borrow.
struct PendingTransition {
    entity: Entity,
    state: TransitionState,
    added: bevy::ecs::component::Tick,
    changed: bevy::ecs::component::Tick,
    caller: &'static std::panic::Location<'static>,
}
impl PendingTransition {
    fn borrow(&mut self) -> Mut<'_, TransitionState> {
        use bevy::ecs::{change_detection::MaybeLocation, component::Tick};
        Mut::new(
            &mut self.state,
            &mut self.added,
            &mut self.changed,
            Tick::new(0),
            Tick::new(1),
            MaybeLocation::new_with(|| &mut self.caller),
        )
    }
}

/// Cold constructors use the same actual Query owners as hot animation. Newly
/// allocated transitions may be sampled/bound before the Commands barrier;
/// finish moves their sole payload into the reserved Entity even on Err.
pub(crate) struct ColdAnimations<'a, 'w, 's> {
    world: WorldId,
    transitions: &'a mut Query<'w, 's, &'static mut TransitionState>,
    pets: &'a mut Query<'w, 's, &'static mut PetState>,
    commands: &'a mut Commands<'w, 's>,
    retired: Arc<Mutex<Vec<Entity>>>,
    pending: Vec<PendingTransition>,
}
impl<'a, 'w, 's> ColdAnimations<'a, 'w, 's> {
    pub(crate) fn new(
        world: WorldId,
        transitions: &'a mut Query<'w, 's, &'static mut TransitionState>,
        pets: &'a mut Query<'w, 's, &'static mut PetState>,
        commands: &'a mut Commands<'w, 's>,
        registry: &Registry,
    ) -> Self {
        Self {
            world,
            transitions,
            pets,
            commands,
            retired: registry.0.clone(),
            pending: Vec::new(),
        }
    }
    pub(crate) fn finish(&mut self) {
        for pending in self.pending.drain(..) {
            self.commands.entity(pending.entity).insert(pending.state);
        }
    }
    fn award(&self, entity: Entity) -> R<Option<crate::actor_animation::SharedTransition>> {
        if let Some(pending) = self.pending.iter().find(|p| p.entity == entity) {
            return Ok(pending.state.0.award.clone());
        }
        self.transitions
            .get(entity)
            .map(|s| s.0.award.clone())
            .map_err(|_| "Stale character award")
    }
    fn borrow_many<'b>(&'b mut self, entities: &[Entity]) -> R<Vec<Mut<'b, TransitionState>>> {
        use std::collections::{BTreeMap, BTreeSet};
        let pending: BTreeSet<_> = self.pending.iter().map(|p| p.entity).collect();
        let existing: bevy::ecs::entity::UniqueEntityVec = entities
            .iter()
            .copied()
            .filter(|e| !pending.contains(e))
            .collect();
        let ids: Vec<_> = existing.iter().copied().collect();
        let rows: Vec<_> = self.transitions.iter_many_unique_mut(existing).collect();
        if rows.len() != ids.len() {
            return Err("Aliased or stale character award");
        }
        let mut all: BTreeMap<_, _> = ids.into_iter().zip(rows).collect();
        for row in &mut self.pending {
            if entities.contains(&row.entity) {
                all.insert(row.entity, row.borrow());
            }
        }
        entities
            .iter()
            .map(|e| all.remove(e).ok_or("Aliased or stale character award"))
            .collect()
    }
}
impl Drop for ColdAnimations<'_, '_, '_> {
    fn drop(&mut self) {
        self.finish();
    }
}
impl AnimationAccess for ColdAnimations<'_, '_, '_> {
    fn transition<'a>(&'a mut self, owner: &Lease<Transition>) -> R<CharacterFrame<'a>> {
        validate(self.world, owner)?;
        if !self.pending.iter().any(|p| p.entity == owner.entity)
            && self.transitions.get(owner.entity).is_err()
        {
            return Err("Stale character transition");
        }
        let entities = chain(self.world, owner, |entity| self.award(entity))?;
        chained_frame(self.borrow_many(&entities)?)
    }
    fn pet<'a>(&'a mut self, owner: &Lease<PetAnimation>) -> R<Mut<'a, PetAnimation>> {
        validate(self.world, owner)?;
        self.pets
            .get_mut(owner.entity)
            .map(|s| s.map_unchanged(|s| &mut s.0))
            .map_err(|_| "Stale pet animation")
    }
    fn create_transition(
        &mut self,
        state: Transition,
    ) -> R<crate::actor_animation::SharedTransition> {
        use bevy::ecs::component::Tick;
        let entity = self.commands.spawn_empty().id();
        self.pending.push(PendingTransition {
            entity,
            state: TransitionState(state),
            added: Tick::new(0),
            changed: Tick::new(0),
            caller: std::panic::Location::caller(),
        });
        Ok(Arc::new(Lease {
            entity,
            world: self.world,
            retired: self.retired.clone(),
            marker: PhantomData,
        }))
    }
    fn bind_award(
        &mut self,
        owner: &Lease<Transition>,
        award: crate::actor_animation::SharedTransition,
        active: bool,
    ) -> R<()> {
        validate(self.world, owner)?;
        validate(self.world, &award)?;
        let ancestors = chain(self.world, &award, |entity| self.award(entity))?;
        if ancestors.contains(&owner.entity) {
            return Err("Cyclic character award");
        }
        let mut rows = self.borrow_many(&[owner.entity, award.entity])?;
        let mut state = rows.remove(0);
        let mut other = rows.remove(0);
        other.0.control("single", false)?;
        state.0.award_shared(award, active)
    }
}
impl<'a, 'w, 's> QueryAnimations<'a, 'w, 's> {
    pub(crate) fn new(
        world: WorldId,
        transitions: &'a mut Query<'w, 's, &'static mut TransitionState>,
        pets: &'a mut Query<'w, 's, &'static mut PetState>,
    ) -> Self {
        Self {
            world,
            transitions,
            pets,
        }
    }
}
impl AnimationAccess for QueryAnimations<'_, '_, '_> {
    fn transition<'a>(&'a mut self, owner: &Lease<Transition>) -> R<CharacterFrame<'a>> {
        validate(self.world, owner)?;
        let award = self
            .transitions
            .get(owner.entity)
            .map_err(|_| "Stale character transition")?
            .0
            .award
            .clone();
        if let Some(award) = award {
            if self
                .transitions
                .get(award.entity)
                .map_err(|_| "Stale character award")?
                .0
                .award
                .is_some()
            {
                let entities = chain(self.world, owner, |entity| {
                    self.transitions
                        .get(entity)
                        .map(|state| state.0.award.clone())
                        .map_err(|_| "Stale character award")
                })?;
                return chained_frame(self.transitions.iter_many_unique_mut(entities).collect());
            }
            validate(self.world, &award)?;
            let [state, award] = self
                .transitions
                .get_many_mut([owner.entity, award.entity])
                .map_err(|_| "Aliased or stale character award")?;
            Ok(frame(state, Some(award)))
        } else {
            Ok(frame(
                self.transitions
                    .get_mut(owner.entity)
                    .map_err(|_| "Stale character transition")?,
                None,
            ))
        }
    }
    fn pet<'a>(&'a mut self, owner: &Lease<PetAnimation>) -> R<Mut<'a, PetAnimation>> {
        validate(self.world, owner)?;
        Ok(self
            .pets
            .get_mut(owner.entity)
            .map_err(|_| "Stale pet animation")?
            .map_unchanged(|state| &mut state.0))
    }
    fn create_transition(
        &mut self,
        _state: Transition,
    ) -> R<crate::actor_animation::SharedTransition> {
        Err("Animation construction requires a cold World phase")
    }
    fn bind_award(
        &mut self,
        owner: &Lease<Transition>,
        award: crate::actor_animation::SharedTransition,
        active: bool,
    ) -> R<()> {
        validate(self.world, owner)?;
        validate(self.world, &award)?;
        let ancestors = chain(self.world, &award, |entity| {
            self.transitions
                .get(entity)
                .map(|state| state.0.award.clone())
                .map_err(|_| "Stale character award")
        })?;
        if ancestors.contains(&owner.entity) {
            return Err("Cyclic character award");
        };
        let [mut state, mut other] = self
            .transitions
            .get_many_mut([owner.entity, award.entity])
            .map_err(|_| "Character and award cannot share a transition")?;
        other.0.control("single", false)?;
        state.0.award_shared(award, active)
    }
}
// Optimization note (animation-phase-partition): shared award, Collection and Pet
// histories require authored calls and sparse pose reuse. These direct queries
// remove state locks; parallel sampling would require disjoint histories/outputs
// and exact repeated/hidden/rewind/error/retirement plus CPU/GPU A/B. NOT_MEASURED.

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostics_do_not_retire_pending_owners() {
        let mut world = World::new();
        let owner = create_transition(&mut world, fixture());
        let entity = owner.entity;
        drop(owner);
        assert_eq!(stats(&mut world), [1, 0]);
        assert!(world.get::<TransitionState>(entity).is_some());
        drain_retired(&mut world);
        assert_eq!(stats(&mut world), [0, 0]);
    }
    fn fixture() -> Transition {
        let mut wire = vec![1., 40.];
        for _ in 0..48 {
            wire.extend([0., 0., 0., 0.]);
        }
        wire.extend([
            0., 0., 0., 0., 1., 0., 0., 3., 1., 3., 0., 0., 0., -1., 0., 0.,
        ]);
        let mut reader = crate::actor_math::Reader { data: &wire, at: 0 };
        let value = Transition::read(&mut reader).unwrap();
        assert_eq!(reader.at, wire.len());
        value
    }
    #[test]
    fn cold_pending_and_resident_awards_share_one_owner_without_taking_components() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let root = create_transition(&mut world, fixture());
        let pointer = world
            .get::<TransitionState>(root.entity)
            .unwrap()
            .0
            .pose
            .as_ptr();
        let id = world.id();
        let mut access = SystemState::<(
            Query<&mut TransitionState>,
            Query<&mut PetState>,
            Commands,
            Res<Registry>,
        )>::new(&mut world);
        let (child, grandchild, pending_pointer) = {
            let (mut transitions, mut pets, mut commands, registry) = access.get_mut(&mut world);
            let mut cold =
                ColdAnimations::new(id, &mut transitions, &mut pets, &mut commands, &registry);
            let child = cold.create_transition(fixture()).unwrap();
            let grandchild = cold.create_transition(fixture()).unwrap();
            let pending_pointer = cold.transition(&child).unwrap().pose.as_ptr();
            cold.bind_award(&child, grandchild.clone(), true).unwrap();
            cold.bind_award(&root, child.clone(), true).unwrap();
            cold.transition(&grandchild)
                .unwrap()
                .resource_request(3)
                .unwrap();
            cold.transition(&root).unwrap().command(3, 3).unwrap();
            assert!(!cold.transition(&grandchild).unwrap().resource_pending());
            assert_eq!(
                cold.transitions.get(root.entity).unwrap().0.pose.as_ptr(),
                pointer
            );
            assert!(cold.transitions.get(child.entity).is_err());
            assert!(cold.bind_award(&grandchild, root.clone(), false).is_err());
            cold.finish();
            (child, grandchild, pending_pointer)
        };
        access.apply(&mut world);
        assert_eq!(
            world
                .get::<TransitionState>(root.entity)
                .unwrap()
                .0
                .pose
                .as_ptr(),
            pointer
        );
        assert_eq!(
            world
                .get::<TransitionState>(child.entity)
                .unwrap()
                .0
                .pose
                .as_ptr(),
            pending_pointer
        );
        assert!(world.get::<TransitionState>(grandchild.entity).is_some());
        drop(child);
        drop(grandchild);
        drain_retired(&mut world);
        assert_eq!(stats(&mut world), [3, 0]);
        drop(root);
        drain_retired(&mut world);
        assert_eq!(stats(&mut world), [0, 0]);
    }
    #[test]
    fn cold_unwind_keeps_partial_resident_writes_and_retires_reserved_entities_after_apply() {
        use bevy::ecs::system::SystemState;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        let mut world = World::new();
        let root = create_transition(&mut world, fixture());
        let id = world.id();
        let mut access = SystemState::<(
            Query<&mut TransitionState>,
            Query<&mut PetState>,
            Commands,
            Res<Registry>,
        )>::new(&mut world);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let (mut transitions, mut pets, mut commands, registry) = access.get_mut(&mut world);
            let mut cold =
                ColdAnimations::new(id, &mut transitions, &mut pets, &mut commands, &registry);
            let _orphan = cold.create_transition(fixture()).unwrap();
            cold.transition(&root)
                .unwrap()
                .resource_controller_state(91);
            panic!("cold constructor fixture failure");
        }));
        assert!(result.is_err());
        // The constructor's transaction barrier performs this even on unwind.
        access.apply(&mut world);
        drain_retired(&mut world);
        assert_eq!(
            world
                .get::<TransitionState>(root.entity)
                .unwrap()
                .0
                .resource_controller_state_value(),
            91
        );
        assert_eq!(world.entities().len(), 1);
        assert_eq!(stats(&mut world), [1, 0]);
        drop(root);
        drain_retired(&mut world);
        assert_eq!(world.entities().len(), 0);
    }
    #[test]
    fn component_award_chain_resets_in_order_and_retires_without_cycles() {
        let mut world = World::new();
        let a = create_transition(&mut world, fixture());
        let b = create_transition(&mut world, fixture());
        let c = create_transition(&mut world, fixture());
        let pointer = world
            .get::<TransitionState>(a.entity)
            .unwrap()
            .0
            .pose
            .as_ptr();
        {
            let mut ctx = WorldAnimations(&mut world);
            ctx.bind_award(&b, c.clone(), true).unwrap();
            ctx.bind_award(&a, b.clone(), true).unwrap();
            ctx.transition(&c).unwrap().resource_request(3).unwrap();
            assert!(ctx.transition(&c).unwrap().resource_pending());
            ctx.transition(&a).unwrap().command(3, 3).unwrap();
            assert!(!ctx.transition(&c).unwrap().resource_pending());
            ctx.transition(&a).unwrap().drive(17, &[0.; 12]).unwrap();
            assert!(ctx.bind_award(&c, a.clone(), false).is_err());
        }
        assert_eq!(
            world
                .get::<TransitionState>(a.entity)
                .unwrap()
                .0
                .pose
                .as_ptr(),
            pointer
        );
        assert!(WorldAnimations(&mut World::new()).transition(&a).is_err());
        drop(c);
        drop(b);
        drop(a);
        drain_retired(&mut world);
        assert_eq!(stats(&mut world), [0, 0]);
    }
    #[test]
    fn hot_query_borrows_actual_states_and_preserves_other_entities() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let a = create_transition(&mut world, fixture());
        let other = create_transition(&mut world, fixture());
        let id = world.id();
        let mut state =
            SystemState::<(Query<&mut TransitionState>, Query<&mut PetState>)>::new(&mut world);
        {
            let (mut transitions, mut pets) = state.get_mut(&mut world);
            let mut ctx = QueryAnimations::new(id, &mut transitions, &mut pets);
            ctx.transition(&a).unwrap().resource_controller_state(99);
        }
        assert_eq!(
            world
                .get::<TransitionState>(a.entity)
                .unwrap()
                .0
                .resource_controller_state_value(),
            99
        );
        assert_eq!(
            world
                .get::<TransitionState>(other.entity)
                .unwrap()
                .0
                .resource_controller_state_value(),
            3
        );
        let old = a.entity;
        world.despawn(old);
        let replacement = world.spawn(TransitionState(fixture())).id();
        assert_ne!(replacement, old);
        assert!(WorldAnimations(&mut world).transition(&a).is_err());
        drop(a);
        drop(other);
        drain_retired(&mut world);
        assert!(world.get_entity(replacement).is_ok());
    }
}

#[derive(Resource)]
pub(crate) struct GraphicsRetired;
/// External animation capabilities may outlive the renderer. Keep their exact
/// Main World/Entity identities, and release graphics entities, resources and
/// plugin-owned devices. The World is moved, never cloned or reconstructed.
pub(crate) fn retire_graphics(app: &mut App) {
    let mut world = std::mem::take(app.world_mut());
    let entities = world
        .query::<(Entity, Option<&TransitionState>, Option<&PetState>)>()
        .iter(&world)
        .filter_map(|(entity, character, pet)| {
            (character.is_none() && pet.is_none()).then_some(entity)
        })
        .collect::<Vec<_>>();
    for entity in entities {
        world.despawn(entity);
    }
    drain_retired(&mut world);
    let registry = world.remove_resource::<Registry>();
    world.clear_resources();
    if let Some(registry) = registry {
        world.insert_resource(registry);
    }
    world.insert_resource(GraphicsRetired);
    let mut cpu = App::empty();
    *cpu.world_mut() = world;
    *app = cpu;
}

#[cfg(test)]
mod graphics_retirement_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    struct PluginWitness(Arc<AtomicBool>);
    impl Plugin for PluginWitness {
        fn build(&self, _: &mut App) {}
    }
    impl Drop for PluginWitness {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    #[test]
    fn retirement_drops_plugin_resources_and_preserves_the_actual_world() {
        let mut app = App::new();
        let dropped = Arc::new(AtomicBool::new(false));
        app.add_plugins(PluginWitness(dropped.clone()));
        let id = app.world().id();
        let entity = app.world_mut().spawn_empty().id();
        app.world_mut().insert_resource(Registry::default());
        retire_graphics(&mut app);
        assert_eq!(app.world().id(), id);
        assert!(app.world().get_entity(entity).is_err());
        assert!(dropped.load(Ordering::SeqCst));
        assert!(app.world().contains_resource::<Registry>());
    }
}

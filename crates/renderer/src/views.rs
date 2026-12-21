//! Main World owns legacy mesh handles, scoped actors and views.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use std::collections::{BTreeMap, HashSet};

pub const IDENTITY: [f32; 16] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

#[derive(Component)]
pub struct View {
    pub paint: Vec<f32>,
    pub revision: u64,
    pub actors: BTreeMap<u32, Entity>,
}
#[derive(Component)]
pub struct Actor {
    pub view: u32,
    pub mesh: u32,
    matrix: [f32; 16],
}
/// Typed table of published handles. The resource owns handle allocation;
/// each table points to ECS rows of one admitted owner kind.
pub struct HandleTable<T>(BTreeMap<u32, T>);
impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}
impl<T> std::ops::Deref for HandleTable<T> {
    type Target = BTreeMap<u32, T>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<T> std::ops::DerefMut for HandleTable<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Resource, Default)]
pub struct Handles {
    next: u32,
    pub meshes: HandleTable<Entity>,
    pub views: HandleTable<Entity>,
    pub models: HandleTable<Entity>,
    pub actors: HandleTable<Entity>,
    pub active: Option<u32>,
}
impl Handles {
    fn allocate(&mut self) -> Result<u32, RuntimeError> {
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| error("Handle space exhausted"))?;
        Ok(self.next)
    }
}
fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
/// Retained preview panels can coexist with the home backdrop and both
/// tuning dialogs; the original UI paints one item preview per visible card.
/// Keep that authored page intact instead of thinning the grid.
pub const MAX_VIEWS: usize = 64;

pub fn create_view(world: &mut World) -> Result<u32, RuntimeError> {
    if world.resource::<Handles>().views.len() >= MAX_VIEWS {
        return Err(error("View budget exceeded"));
    }
    let id = world.resource_mut::<Handles>().allocate()?;
    let entity = world
        .spawn(View {
            paint: crate::ui_paint::DEFAULT.to_vec(),
            revision: 0,
            actors: BTreeMap::new(),
        })
        .id();
    world.resource_mut::<Handles>().views.insert(id, entity);
    Ok(id)
}
pub fn upload(world: &mut World, clip: &[f32], indices: &[u32]) -> Result<u32, RuntimeError> {
    if clip.is_empty()
        || clip.len() % 4 != 0
        || clip.len() > 4_000_000
        || indices.is_empty()
        || indices.len() % 3 != 0
        || indices.len() > 3_000_000
        || clip.iter().any(|v| !v.is_finite())
        || indices.iter().any(|i| *i as usize >= clip.len() / 4)
    {
        return Err(error("Invalid bounded mesh"));
    }
    if world.resource::<Handles>().meshes.len() >= 64 {
        return Err(error("Mesh budget exceeded"));
    }
    let id = world.resource_mut::<Handles>().allocate()?;
    // Preserve handle validation and actor lifetime for the legacy upload ABI.
    let entity = world.spawn_empty().id();
    world.resource_mut::<Handles>().meshes.insert(id, entity);
    Ok(id)
}
pub fn create_actor(world: &mut World, view: u32, mesh: u32) -> Result<u32, RuntimeError> {
    let h = world.resource::<Handles>();
    if !h.views.contains_key(&view) || !h.meshes.contains_key(&mesh) {
        return Err(error("Stale view or mesh"));
    }
    if h.actors.len() >= 4096 {
        return Err(error("Actor budget exceeded"));
    }
    let view_entity = h.views[&view];
    let id = world.resource_mut::<Handles>().allocate()?;
    let entity = world
        .spawn((
            Actor {
                view,
                mesh,
                matrix: IDENTITY,
            },
            ChildOf(view_entity),
        ))
        .id();
    world.resource_mut::<Handles>().actors.insert(id, entity);
    let mut view = world.get_mut::<View>(view_entity).unwrap();
    view.actors.insert(id, entity);
    Ok(id)
}
pub fn transforms(
    world: &mut World,
    view: u32,
    ids: &[u32],
    matrices: &[f32],
) -> Result<(), RuntimeError> {
    let h = world.resource::<Handles>();
    if !h.views.contains_key(&view)
        || ids.len() > 4096
        || matrices.len() != ids.len() * 16
        || matrices.iter().any(|v| !v.is_finite())
    {
        return Err(error("Invalid bounded transform batch"));
    }
    let mut seen = HashSet::new();
    for id in ids {
        let actor = h
            .actors
            .get(id)
            .and_then(|entity| world.get::<Actor>(*entity));
        if !seen.insert(*id)
            || actor.is_none_or(|actor| actor.view != view)
            || world
                .get::<crate::simulation::SceneBinding>(
                    h.actors.get(id).copied().unwrap_or(Entity::PLACEHOLDER),
                )
                .is_some()
        {
            return Err(error("Stale, duplicate or foreign actor"));
        }
    }
    // Validate the entire batch before modifying any actor; no partial writes.
    for (id, matrix) in ids.iter().zip(matrices.chunks_exact(16)) {
        let entity = world.resource::<Handles>().actors[id];
        set_actor_matrix(world, entity, matrix.try_into().unwrap());
    }
    Ok(())
}
pub fn remove_actor(world: &mut World, view: u32, id: u32) -> Result<(), RuntimeError> {
    let entity = *world
        .resource::<Handles>()
        .actors
        .get(&id)
        .ok_or_else(|| error("Stale actor"))?;
    if world.get::<Actor>(entity).unwrap().view != view {
        return Err(error("Foreign actor"));
    }
    let view_entity = world.resource::<Handles>().views[&view];
    {
        let mut view = world.get_mut::<View>(view_entity).unwrap();
        view.actors.remove(&id);
    }
    world.resource_mut::<Handles>().actors.remove(&id);
    world.despawn(entity);
    Ok(())
}
pub fn remove_view(world: &mut World, id: u32) -> Result<(), RuntimeError> {
    let entity = world
        .resource_mut::<Handles>()
        .views
        .remove(&id)
        .ok_or_else(|| error("Stale view"))?;
    let actors = std::mem::take(&mut world.get_mut::<View>(entity).unwrap().actors);
    for actor in actors.into_keys() {
        world.resource_mut::<Handles>().actors.remove(&actor);
    }
    if world.resource::<Handles>().active == Some(id) {
        world.resource_mut::<Handles>().active = None;
    }
    world.despawn(entity);
    Ok(())
}
pub fn remove_mesh(world: &mut World, id: u32) -> Result<(), RuntimeError> {
    let h = world.resource::<Handles>();
    if h.actors
        .values()
        .any(|entity| world.get::<Actor>(*entity).unwrap().mesh == id)
    {
        return Err(error("Mesh still has live actors"));
    }
    let entity = world
        .resource_mut::<Handles>()
        .meshes
        .remove(&id)
        .ok_or_else(|| error("Stale mesh"))?;
    world.despawn(entity);
    Ok(())
}

impl Actor {
    fn set_matrix(&mut self, matrix: &[f32; 16]) {
        if self
            .matrix
            .iter()
            .zip(matrix)
            .any(|(old, new)| old.to_bits() != new.to_bits())
        {
            self.matrix.copy_from_slice(matrix);
        }
    }
}

/// Both matrix writers preserve f32 bit identity, including signed zero.
/// Render publication/ACK belongs to the extracted ViewPacket domains.
pub fn set_actor_matrix(world: &mut World, entity: Entity, matrix: &[f32; 16]) {
    world.get_mut::<Actor>(entity).unwrap().set_matrix(matrix);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_one_view_despawns_its_actors_and_preserves_other_views() {
        let mut world = World::new();
        world.init_resource::<Handles>();
        let first = create_view(&mut world).unwrap();
        let second = create_view(&mut world).unwrap();
        let mesh = upload(&mut world, &[0.; 12], &[0, 1, 2]).unwrap();
        let first_actor = create_actor(&mut world, first, mesh).unwrap();
        let second_actor = create_actor(&mut world, second, mesh).unwrap();
        let handles = world.resource::<Handles>();
        let first_entity = handles.actors[&first_actor];
        let second_entity = handles.actors[&second_actor];

        remove_view(&mut world, first).unwrap();

        let handles = world.resource::<Handles>();
        assert!(!handles.actors.contains_key(&first_actor));
        assert!(world.get::<Actor>(first_entity).is_none());
        assert_eq!(handles.actors[&second_actor], second_entity);
        assert!(world.get::<Actor>(second_entity).is_some());
    }
}

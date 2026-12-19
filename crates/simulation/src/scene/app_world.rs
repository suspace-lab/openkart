//! Explicit owner access for authored scenes and the App's scene wire commands.
use super::{
    allocate_scene, install_scene_in, native::SceneInstance, prepare_template_clone,
    remove_scene_in, seal as seal_scene, SceneColumns, SceneIndex,
};
use crate::app_runtime::{BufferAccess, Result};
use bevy_ecs::{entity::Entity, world::World};

fn resolve(world: &World, handle: u32) -> Option<Entity> {
    let entity = world.get_resource::<SceneIndex>()?.entity(handle)?;
    world.get::<SceneColumns>(entity)?;
    Some(entity)
}

fn select(world: &mut World, handle: u32) -> Result<Entity> {
    let entity = resolve(world, handle).ok_or("Stale scene")?;
    world.resource_mut::<SceneIndex>().selected = handle as usize;
    Ok(entity)
}

pub fn with_instance<R>(
    world: &mut World,
    handle: u32,
    run: impl FnOnce(&mut SceneInstance<'_>) -> Result<R>,
) -> Result<R> {
    let entity = select(world, handle)?;
    let mut columns = world.get_mut::<SceneColumns>(entity).ok_or("Stale scene")?;
    run(&mut columns.instance())
}

pub fn matrix(world: &World, handle: u32, node: u32) -> Option<[f64; 16]> {
    world
        .get::<SceneColumns>(resolve(world, handle)?)?
        .matrix(node)
}

pub fn client_matrix(world: &World, handle: u32, node: u32) -> Option<[f64; 16]> {
    world
        .get::<SceneColumns>(resolve(world, handle)?)?
        .client_matrix(node)
}

fn configure(world: &mut World, counts: [u32; 5], compact: bool, create: bool) -> i32 {
    world.init_resource::<SceneIndex>();
    let Some(scene) = allocate_scene(counts, compact, |bytes| {
        world.resource::<SceneIndex>().admits(bytes, create)
    }) else {
        return -1;
    };
    let handle = install_scene_in(world, scene);
    if create {
        handle as i32
    } else {
        0
    }
}

pub fn create(world: &mut World, counts: [u32; 5], compact: bool) -> Result<u32> {
    u32::try_from(configure(world, counts, compact, true)).map_err(|_| "Raw core scene create")
}

pub fn seal(world: &mut World, handle: u32) -> Result<()> {
    let entity = select(world, handle)?;
    let mut columns = world.get_mut::<SceneColumns>(entity).ok_or("Stale scene")?;
    if seal_scene(&mut columns.scene) == 0 {
        Ok(())
    } else {
        Err("Raw core scene seal")
    }
}

pub fn dispose(world: &mut World, handle: u32) -> bool {
    if select(world, handle).is_err() {
        return false;
    }
    remove_scene_in(world, handle);
    true
}

pub fn clone_template(world: &mut World, handle: u32) -> Result<u32> {
    let entity = resolve(world, handle).ok_or("Stale scene template")?;
    let columns = world
        .get::<SceneColumns>(entity)
        .ok_or("Stale scene template")?;
    if !world
        .resource::<SceneIndex>()
        .admits(columns.scene.payload_bytes, true)
    {
        return Err("Scene clone budget");
    }
    let mut scene = Box::new((*columns.scene).clone());
    prepare_template_clone(&mut scene);
    Ok(install_scene_in(world, scene))
}

pub(crate) fn access_buffer<A: BufferAccess>(
    world: &mut World,
    kind: u32,
    id: u32,
    access: &A,
) -> Result<A::Output> {
    let entity = select(world, id)?;
    world
        .get_mut::<SceneColumns>(entity)
        .ok_or("Stale scene")?
        .scene
        .access_buffer(kind, access)
}

fn selected(world: &World) -> Option<Entity> {
    let index = world.get_resource::<SceneIndex>()?;
    resolve(world, u32::try_from(index.selected).ok()?)
}

// Validated arguments from the existing numeric command ABI.
pub(crate) fn command(world: &mut World, op: u32, args: &[f64]) -> i32 {
    let word = |at: usize| args[at] as u32;
    match op {
        35 | 36 => {
            let entity = if op == 36 {
                select(world, word(0)).ok()
            } else {
                selected(world)
            };
            entity
                .and_then(|entity| world.get_mut::<SceneColumns>(entity))
                .map_or(-1, |mut columns| {
                    columns.scene.command(word(usize::from(op == 36)))
                })
        }
        37..=39 => {
            let create = op == 39;
            if create && word(5) > 1 {
                return -1;
            }
            configure(
                world,
                std::array::from_fn(word),
                op == 38 || create && word(5) != 0,
                create,
            )
        }
        40 => {
            if let Some(handle) = world
                .get_resource::<SceneIndex>()
                .and_then(|index| u32::try_from(index.selected).ok())
            {
                remove_scene_in(world, handle);
            }
            0
        }
        41 => selected(world)
            .and_then(|entity| world.get_mut::<SceneColumns>(entity))
            .map_or(-1, |mut columns| seal_scene(&mut columns.scene)),
        42 => {
            if select(world, word(0)).is_ok() {
                0
            } else {
                -1
            }
        }
        _ => unreachable!(),
    }
}

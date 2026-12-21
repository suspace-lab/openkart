//! The dedicated grid is sealed before its first tick. Additional read handles
//! live only in its native index and have the same lifetime as that World.
use super::*;
use crate::app_runtime::Result;

pub(crate) fn grid_snapshots(world: &mut World, first: u32, count: usize) -> Result<Vec<u32>> {
    let entity = world
        .get_resource::<GeometryIndex>()
        .ok_or("Missing geometry index")?
        .entity(first)
        .ok_or("Missing snapshot")?;
    if world.get_resource::<Order>().map(|o| o.snapshot) != Some(entity) {
        return Err("Wrong grid snapshot");
    }
    let mut ids = vec![first];
    for _ in 1..count {
        let value = world
            .get::<Geometry>(entity)
            .ok_or("Stale snapshot")?
            .value
            .clone();
        let peer = world.spawn(Geometry { value }).id();
        let mut index = world.resource_mut::<GeometryIndex>();
        ids.push(index.handles.len() as u32);
        index.handles.push(Some(peer));
    }
    Ok(ids)
}

#[derive(Clone)]
pub(crate) struct GridState {
    scenes: Vec<(u32, Entity, SceneColumns)>,
    handles: Vec<Option<Entity>>,
    geometry: Vec<(Entity, Box<Dynamic>)>,
    order: Option<Order>,
    snapshot: Option<Box<ObstacleWorld>>,
    command: Option<Command>,
}
impl GridState {
    pub(crate) fn capture(world: &World) -> Result<Self> {
        let handles = world
            .get_resource::<GeometryIndex>()
            .map(|g| g.handles.clone())
            .unwrap_or_default();
        let geometry = handles
            .iter()
            .flatten()
            .map(|&e| {
                Ok((
                    e,
                    world
                        .get::<Geometry>(e)
                        .ok_or("Missing grid geometry")?
                        .value
                        .clone(),
                ))
            })
            .collect::<Result<_>>()?;
        let scenes = world
            .get_resource::<SceneIndex>()
            .into_iter()
            .flat_map(SceneIndex::bindings)
            .map(|(id, e)| {
                Ok((
                    id,
                    e,
                    world
                        .get::<SceneColumns>(e)
                        .ok_or("Missing grid scene")?
                        .clone(),
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            handles,
            geometry,
            scenes,
            order: world.get_resource::<Order>().cloned(),
            snapshot: world.get_resource::<Snapshot>().map(|s| s.0.clone()),
            command: world.get_resource::<Command>().cloned(),
        })
    }
    pub(crate) fn validate(&self, world: &World) -> Result<()> {
        if self.order.as_ref() != world.get_resource::<Order>()
            || self.order.as_ref().is_some_and(|o| {
                o.actors
                    .iter()
                    .any(|(_, e)| world.get::<ObstacleActor>(*e).is_none())
            })
            || self.snapshot.is_some() != world.contains_resource::<Snapshot>()
            || self.command.is_some() != world.contains_resource::<Command>()
            || self.handles
                != world
                    .get_resource::<GeometryIndex>()
                    .map(|g| g.handles.as_slice())
                    .unwrap_or_default()
            || self.geometry.iter().any(|(e, d)| {
                world.get::<Geometry>(*e).is_none_or(|g| {
                    g.value.scene != d.scene || g.value.geometry.len() != d.geometry.len()
                })
            })
            || !self.scenes.iter().map(|(id, e, _)| (*id, *e)).eq(world
                .get_resource::<SceneIndex>()
                .into_iter()
                .flat_map(SceneIndex::bindings))
            || self
                .scenes
                .iter()
                .any(|(_, e, _)| world.get::<SceneColumns>(*e).is_none())
        {
            return Err("Grid scene or geometry generation changed");
        }
        Ok(())
    }
    pub(crate) fn restore(&self, world: &mut World) {
        for (_, e, s) in &self.scenes {
            world.get_mut::<SceneColumns>(*e).unwrap().clone_from(s);
        }
        for (e, d) in &self.geometry {
            world.get_mut::<Geometry>(*e).unwrap().value.clone_from(d);
        }
        if let Some(s) = &self.snapshot {
            world.resource_mut::<Snapshot>().0.clone_from(s);
        }
        if let Some(c) = &self.command {
            world.resource_mut::<Command>().clone_from(c);
        }
    }
}

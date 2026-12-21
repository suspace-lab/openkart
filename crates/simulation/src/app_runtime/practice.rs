//! Typed checkpoints for the existing App's eligible practice simulation.
use super::Result;
use crate::{
    checkpoint::DrivingCheckpoint,
    kart::{storage::Owner, substep::StepColumns, KartColumns},
    road_columns::RoadColumns,
    track::{storage, storage::TrackColumns},
};
use bevy_ecs::{prelude::*, world::WorldId};

#[derive(Resource, Default)]
pub(super) struct ConfigurationEpoch(u64);
impl ConfigurationEpoch {
    pub(super) fn invalidate(&mut self) {
        self.0 = self.0.saturating_add(1);
    }
}
pub(super) fn prepare_world(world: &mut World) {
    world.init_resource::<ConfigurationEpoch>();
}
#[cfg(any(test, feature = "test-fixtures"))]
pub(super) fn invalidate_configuration() {
    crate::ecs_storage::with_world(invalidate_world_configuration);
}
pub(super) fn invalidate_world_configuration(world: &mut World) {
    world
        .get_resource_or_insert_with(ConfigurationEpoch::default)
        .invalidate();
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    world: WorldId,
    generation: u64,
    route_generation: u64,
    road_owner: Entity,
    kart: Entity,
    step: Entity,
    track: Entity,
}

impl Identity {
    fn resolve(world: &World) -> Result<Self> {
        let generation = world
            .get_resource::<ConfigurationEpoch>()
            .map_or(0, |epoch| epoch.0);
        if generation == u64::MAX {
            return Err("Practice configuration epoch exhausted");
        }
        let road_owner = world
            .get_resource::<Owner<RoadColumns>>()
            .ok_or("Stale practice road")?
            .entity();
        let road = world
            .get::<RoadColumns>(road_owner)
            .and_then(|root| root.state.as_deref()?.as_ref());
        if !road.is_some_and(|road| road.sealed) {
            return Err("Practice checkpoint requires sealed static roads");
        }
        let track = storage::Owner::entity(world).ok_or("Stale practice track")?;
        let route_generation = world
            .get::<TrackColumns>(track)
            .and_then(|root| root.state.as_deref())
            .ok_or("Stale practice track")?
            .epoch;
        let kart = world
            .get_resource::<Owner<KartColumns>>()
            .ok_or("Stale practice kart")?
            .entity();
        let step = world
            .get_resource::<Owner<StepColumns>>()
            .ok_or("Stale practice step")?
            .entity();
        Ok(Self {
            world: world.id(),
            generation,
            route_generation,
            road_owner,
            kart,
            step,
            track,
        })
    }

    fn read<'w>(
        &self,
        world: &'w World,
    ) -> Result<(
        &'w crate::kart::Kart,
        &'w crate::kart::substep::Step,
        &'w crate::track::World,
    )> {
        let kart = world
            .get::<KartColumns>(self.kart)
            .and_then(|c| c.state.as_deref())
            .ok_or("Stale or borrowed practice kart")?;
        let step = world
            .get::<StepColumns>(self.step)
            .and_then(|c| c.state.as_deref())
            .ok_or("Stale or borrowed practice step")?;
        let track = world
            .get::<TrackColumns>(self.track)
            .and_then(|c| c.state.as_deref())
            .ok_or("Stale or borrowed practice track")?;
        Ok((kart, step, track))
    }
}

/// Opaque same-App state with immutable road/triangle/route tables kept resident.
#[derive(Clone)]
pub struct PracticeCheckpoint {
    identity: Identity,
    state: DrivingCheckpoint,
}
impl PracticeCheckpoint {
    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Identity>() + self.state.retained_bytes()
    }
}

/// Capture at a completed coordinator/frame boundary.
pub fn capture_practice(world: &World, actor: u32) -> Result<PracticeCheckpoint> {
    let identity = Identity::resolve(world)?;
    let (kart, step, track) = identity.read(world)?;
    Ok(PracticeCheckpoint {
        identity,
        state: DrivingCheckpoint::capture(kart, step, track, actor)?,
    })
}

/// Check all owners and immutable configuration before any restore writes.
pub fn validate_practice(world: &World, checkpoint: &PracticeCheckpoint) -> Result<()> {
    if Identity::resolve(world)? != checkpoint.identity {
        return Err("Practice checkpoint belongs to another configuration");
    }
    let (_, step, track) = checkpoint.identity.read(world)?;
    checkpoint.state.validate(step, track)
}

pub fn restore_practice(world: &mut World, checkpoint: &PracticeCheckpoint) -> Result<()> {
    validate_practice(world, checkpoint)?;
    let Identity {
        kart, step, track, ..
    } = checkpoint.identity;
    let [mut kart, mut step, mut track] = world
        .get_entity_mut([kart, step, track])
        .map_err(|_| "Stale practice root")?;
    let mut kart = kart.get_mut::<KartColumns>().unwrap();
    let mut step = step.get_mut::<StepColumns>().unwrap();
    let mut track = track.get_mut::<TrackColumns>().unwrap();
    checkpoint.state.restore(
        kart.state.as_deref_mut().unwrap(),
        step.state.as_deref_mut().unwrap(),
        track.state.as_deref_mut().unwrap(),
    );
    use crate::kart::storage::Columns;
    kart.written();
    step.written();
    track.mark_written();
    Ok(())
}

use super::{native_kernel::ForkedVehicle, VehicleBinding};
use crate::{
    checkpoint::VehicleCheckpoint,
    track::{practice as routes, ActorRouteState},
};

/// The existing primary snapshot owns the one shared track. Forks contribute
/// only their mutable car columns and a route row, never a copy of geometry.
#[derive(Clone)]
pub struct GridPhysics {
    identity: Identity,
    primary: VehicleCheckpoint,
    track: routes::Checkpoint,
    dynamic: crate::dynamic::ecs::GridState,
    peers: Vec<(VehicleBinding, VehicleCheckpoint)>,
    routes: Vec<ActorRouteState>,
}
impl GridPhysics {
    fn peer(
        world: &World,
        b: VehicleBinding,
    ) -> Result<(&crate::kart::Kart, &crate::kart::substep::Step)> {
        if b.world != world.id() || b.kart != b.step || world.get::<ForkedVehicle>(b.kart).is_none()
        {
            return Err("Stale grid vehicle");
        }
        let kart = world
            .get::<KartColumns>(b.kart)
            .and_then(|c| c.state.as_deref())
            .ok_or("Missing grid kart")?;
        let step = world
            .get::<StepColumns>(b.step)
            .and_then(|c| c.state.as_deref())
            .ok_or("Missing grid step")?;
        Ok((kart, step))
    }
    pub fn capture(world: &World, bindings: &[VehicleBinding]) -> Result<Self> {
        let id = Identity::resolve(world)?;
        let (kart, step, track) = id.read(world)?;
        let primary = VehicleCheckpoint::grid(kart, step)?;
        if bindings.is_empty()
            || bindings.len() > 8
            || bindings[0]
                != (VehicleBinding {
                    world: id.world,
                    kart: id.kart,
                    step: id.step,
                })
        {
            return Err("Invalid grid primary");
        }
        let routes = routes::grid_routes(id.read(world)?.2, bindings.len())?;
        let mut peers = Vec::with_capacity(routes.len());
        for (i, &b) in bindings.iter().enumerate().skip(1) {
            if bindings[..i].contains(&b) {
                return Err("Duplicate grid vehicle");
            }
            let (kart, step) = Self::peer(world, b)?;
            peers.push((b, VehicleCheckpoint::grid(kart, step)?));
        }
        Ok(Self {
            identity: id,
            primary,
            track: routes::capture_grid(track, 0)?,
            dynamic: crate::dynamic::ecs::GridState::capture(world)?,
            peers,
            routes,
        })
    }
    pub fn restore(&self, world: &mut World, bindings: &[VehicleBinding]) -> Result<()> {
        let id = self.identity;
        if Identity::resolve(world)? != id {
            return Err("Grid configuration changed");
        }
        let (_, step, track) = id.read(world)?;
        self.primary.validate_grid(step)?;
        routes::validate(track, &self.track)?;
        self.dynamic.validate(world)?;
        if bindings.len() != self.peers.len() + 1
            || bindings[0]
                != (VehicleBinding {
                    world: id.world,
                    kart: id.kart,
                    step: id.step,
                })
        {
            return Err("Grid binding mismatch");
        }
        // Validate even the final fork before the first write. Exclusive World
        // access keeps all resolved columns live for the infallible copy below.
        for ((b, saved), current) in self.peers.iter().zip(&bindings[1..]) {
            if b != current {
                return Err("Grid vehicle generation changed");
            }
            saved.validate_grid(Self::peer(world, *b)?.1)?;
        }
        use crate::kart::storage::Columns;
        let [mut kart, mut step] = world
            .get_entity_mut([id.kart, id.step])
            .map_err(|_| "Stale grid root")?;
        let mut kart = kart.get_mut::<KartColumns>().unwrap();
        let mut step = step.get_mut::<StepColumns>().unwrap();
        self.primary.restore(
            kart.state.as_deref_mut().unwrap(),
            step.state.as_deref_mut().unwrap(),
        );
        kart.written();
        step.written();
        self.dynamic.restore(world);
        let mut query = world.query::<(&mut KartColumns, &mut StepColumns)>();
        for (b, saved) in &self.peers {
            let (mut kart, mut step) = query.get_mut(world, b.kart).unwrap();
            saved.restore(
                kart.state.as_deref_mut().unwrap(),
                step.state.as_deref_mut().unwrap(),
            );
            kart.written();
            step.written();
        }
        let mut track = world.get_mut::<TrackColumns>(id.track).unwrap();
        routes::restore(track.state.as_deref_mut().unwrap(), &self.track);
        track.mark_written();
        routes::restore_peers(track.state.as_deref_mut().unwrap(), &self.routes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_runtime::{batch, buffer, in_world, reset};
    use crate::ecs_storage;

    fn words(domain: u32, kind: u32, id: u32, count: usize) -> Vec<u64> {
        buffer(domain, kind, id, 0, count, None)
            .unwrap()
            .into_iter()
            .map(f64::to_bits)
            .collect()
    }

    #[test]
    fn restores_typed_state_and_rejects_stale_or_inflight_owners_atomically() {
        let mut world = bevy_ecs::world::World::new();
        in_world(&mut world, || {
            reset();
            assert_eq!(
                batch(&[1, 46, 51], &[1., 4., 1., 1., 0., 1., 0., 1., 0., 0., 1.]).unwrap(),
                vec![0.; 3]
            );
            assert_eq!(batch(&[43], &[]).unwrap(), vec![0.]);
            let mut io = [0.; 64];
            io[14] = -1.;
            io[15] = -1.;
            io[16] = -1.;
            buffer(2, 0, 0, 0, 64, Some(&io)).unwrap();
            buffer(1, 0, 0, 0, 3, Some(&[-0., 2.125, -7.5])).unwrap();
            buffer(1, 1, 0, 0, 3, Some(&[1., 0., 1.])).unwrap();
            buffer(2, 3, 0, 0, 3, Some(&[-0., -4., 9.])).unwrap();
            buffer(3, 6, 0, 0, 9, Some(&[0., 2., -0., 3., 4., 5., 6., 7., 8.])).unwrap();
            buffer(3, 10, 0, 0, 2, Some(&[0., 12345.])).unwrap();
            buffer(3, 11, 0, 0, 3, Some(&[700., -0., 42.])).unwrap();
            let x = ecs_storage::with_world(|world| capture_practice(world, 0)).unwrap();
            let fields = [
                (1, 0, 512),
                (1, 1, 35),
                (1, 2, 150),
                (1, 3, 100),
                (2, 0, 64),
                (2, 3, 1503),
                (2, 4, 32),
                (3, 4, 768),
                (3, 5, 128),
                (3, 6, 9),
                (3, 10, 9),
                (3, 11, 32),
            ];
            let before: Vec<_> = fields.iter().map(|&(d, k, n)| words(d, k, 0, n)).collect();
            for &(domain, kind, count) in &fields {
                // Preserve static eligibility while replacing mutable contents.
                if (domain, kind) != (2, 0) {
                    buffer(domain, kind, 0, 0, count, Some(&vec![0.; count])).unwrap();
                }
            }
            crate::ecs_storage::with_world(|world| restore_practice(world, &x)).unwrap();
            for (index, &(d, k, n)) in fields.iter().enumerate() {
                assert_eq!(words(d, k, 0, n), before[index]);
            }
            assert!(x.retained_bytes() < 40_000);
            assert_eq!(batch(&[59], &[0., 1.]).unwrap(), vec![0.]);
            assert!(ecs_storage::with_world(|world| validate_practice(world, &x)).is_err());
            batch(&[60], &[0.]).unwrap();
            crate::ecs_storage::with_world(|world| validate_practice(world, &x)).unwrap();
            buffer(1, 0, 0, 0, 1, Some(&[987.])).unwrap();
            // A metadata write invalidates the whole checkpoint even if its
            // value happens to equal the previous immutable triangle table.
            buffer(2, 1, 0, 0, 1, Some(&[0.])).unwrap();
            assert!(ecs_storage::with_world(|world| restore_practice(world, &x)).is_err());
            assert_eq!(buffer(1, 0, 0, 0, 1, None).unwrap(), vec![987.]);
            let next = ecs_storage::with_world(|world| capture_practice(world, 0)).unwrap();
            batch(&[52], &[]).unwrap();
            assert!(ecs_storage::with_world(|world| validate_practice(world, &next)).is_err());
            reset();
        });
    }
}

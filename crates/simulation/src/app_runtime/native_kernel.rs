//! Explicit numerical dependencies. Native schedules borrow their actual ECS
//! columns; only the public compatibility adapter selects the thread-local scope.
use crate::app_runtime::{self as core, physics, route, Result as KernelResult};
use crate::kart::substep::native::{static_contacts_error, static_ray_error};
use bevy_ecs::{prelude::*, system::SystemParam};
type V = [f64; 3];

pub trait Kernel {
    fn command(&mut self, operation: u32, delta: f64, parameter: u32) -> KernelResult<u32> {
        self.physics(|phase| Ok(phase.command(operation, delta, parameter)))
    }
    fn physics<R>(
        &mut self,
        run: impl FnOnce(&mut physics::PhysicsPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R>;
    fn route<R>(
        &mut self,
        run: impl FnOnce(&mut route::TrackPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R>;
    fn buffer(
        &mut self,
        domain: u32,
        kind: u32,
        id: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> KernelResult<Vec<f64>>;
    fn outer_frame(
        &mut self,
        packet: &[f64],
        policy: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<Vec<f64>>;
    /// Native schedules can return the frame directly. Custom kernels that
    /// implement the vector interface alone retain the same wire contract.
    fn drive_frame(
        &mut self,
        packet: &[f64],
        policy: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<core::FrameOutput> {
        core::FrameOutput::from_wire(&self.outer_frame(packet, policy)?)
    }
    fn scene_sample(&mut self, scene: u32, node: u32, time: f64) -> KernelResult<[f64; 16]>;
    fn scene_sample_authored_motion(
        &mut self,
        scene: u32,
        node: u32,
        age: f64,
    ) -> KernelResult<[f64; 16]>;
    fn scene_client_matrix(&mut self, scene: u32, node: u32) -> Option<[f64; 16]>;
    fn scene_matrix(&mut self, scene: u32, node: u32) -> Option<[f64; 16]>;
    fn scene_play(&mut self, scene: u32, time: f64) -> KernelResult<()>;
    fn update_road(&mut self, id: u32, elapsed: u32, rebase: bool) -> KernelResult<()>;
    fn obstacle_position(&mut self, position: V) -> KernelResult<()>;
    fn obstacle_prepare(&mut self, time: u32, paired: u32) -> i32;
    fn obstacle_update(&mut self, time: u32) -> i32;
    fn obstacle_pair(&mut self) -> i32;
    fn obstacle_commit(&mut self) -> i32;
    fn static_ray(&mut self, origin: V, direction: V) -> KernelResult<Option<physics::RayHit>>;
    fn presentation_ray(
        &mut self,
        _origin: V,
        _direction: V,
    ) -> KernelResult<Option<physics::PresentationHit>> {
        Err("Native display ray capability required")
    }
    fn static_contacts(&mut self, values: &[f64; 15]) -> KernelResult<Vec<V>>;
    fn dynamic_ray(
        &mut self,
        handle: u32,
        origin: V,
        direction: V,
    ) -> KernelResult<Option<physics::RayHit>>;
    fn dynamic_contacts(
        &mut self,
        handle: u32,
        values: &[f64; 15],
    ) -> KernelResult<Vec<physics::Contact>>;
    fn obstacle_bounds(&mut self, handle: u32) -> KernelResult<(f64, V)>;
    fn drift_initialize(&mut self) -> KernelResult<()> {
        self.physics(|phase| {
            phase.drift_initialize();
            Ok(())
        })
    }
    fn drift_command(&mut self, command: &serde_json::Value) -> KernelResult<serde_json::Value> {
        self.physics(|phase| phase.drift_command(command))
    }
    fn track_query(&mut self, operation: u32, owner: u32) -> i32 {
        self.route(|phase| Ok(phase.query(operation, owner)))
            .unwrap_or(-1)
    }
    fn track_event(&mut self, operation: u32, owner: u32) -> i32 {
        self.route(|phase| Ok(phase.event(operation, owner)))
            .unwrap_or(-1)
    }
    fn track_map(&mut self, operation: u32, owner: u32) -> i32 {
        self.route(|phase| Ok(phase.map(operation, owner)))
            .unwrap_or(-1)
    }
    fn event_geometry_count(&mut self, owner: u32, count: u32) -> i32 {
        self.route(|phase| Ok(phase.event_geometry_count(owner, count)))
            .unwrap_or(-1)
    }
}

/// Old external ABI only. Both adapters execute the same Driver/Step kernels.
#[cfg(any(test, feature = "test-fixtures"))]
pub struct LegacyKernel;
#[cfg(any(test, feature = "test-fixtures"))]
impl Kernel for LegacyKernel {
    fn command(&mut self, operation: u32, delta: f64, parameter: u32) -> KernelResult<u32> {
        Ok(crate::kart::kart_kernel(operation, delta, parameter))
    }
    fn physics<R>(
        &mut self,
        run: impl FnOnce(&mut physics::PhysicsPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R> {
        physics::with_phase(run)
    }
    fn route<R>(
        &mut self,
        run: impl FnOnce(&mut route::TrackPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R> {
        crate::track::storage::with_phase(run)
    }
    fn buffer(
        &mut self,
        d: u32,
        k: u32,
        id: u32,
        o: usize,
        n: usize,
        v: Option<&[f64]>,
    ) -> KernelResult<Vec<f64>> {
        core::buffer(d, k, id, o, n, v)
    }
    fn outer_frame(
        &mut self,
        p: &[f64],
        f: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<Vec<f64>> {
        core::kart_outer_frame_with_policy(p, f)
    }
    fn scene_sample(&mut self, s: u32, n: u32, t: f64) -> KernelResult<[f64; 16]> {
        core::scene_sample(s, n, t)
    }
    fn scene_sample_authored_motion(&mut self, s: u32, n: u32, t: f64) -> KernelResult<[f64; 16]> {
        core::scene_sample_authored_motion(s, n, t)
    }
    fn scene_client_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        core::scene_client_matrix(s, n)
    }
    fn scene_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        core::scene_matrix(s, n)
    }
    fn scene_play(&mut self, s: u32, t: f64) -> KernelResult<()> {
        core::scene_play(s, t)
    }
    fn update_road(&mut self, id: u32, t: u32, r: bool) -> KernelResult<()> {
        core::update_moving_road(id, t, r)
    }
    fn obstacle_position(&mut self, p: V) -> KernelResult<()> {
        crate::dynamic::app_obstacle_position(p)
    }
    fn obstacle_prepare(&mut self, t: u32, p: u32) -> i32 {
        crate::dynamic::obstacle_world_prepare(t, p)
    }
    fn obstacle_update(&mut self, t: u32) -> i32 {
        crate::dynamic::obstacle_world_update(t)
    }
    fn obstacle_pair(&mut self) -> i32 {
        crate::dynamic::obstacle_world_pair()
    }
    fn obstacle_commit(&mut self) -> i32 {
        crate::dynamic::obstacle_world_commit()
    }
    fn static_ray(&mut self, o: V, d: V) -> KernelResult<Option<physics::RayHit>> {
        physics::static_ray(o, d)
    }
    fn static_contacts(&mut self, v: &[f64; 15]) -> KernelResult<Vec<V>> {
        physics::static_contacts(v)
    }
    fn dynamic_ray(&mut self, h: u32, o: V, d: V) -> KernelResult<Option<physics::RayHit>> {
        physics::dynamic_ray(h, o, d)
    }
    fn dynamic_contacts(&mut self, h: u32, v: &[f64; 15]) -> KernelResult<Vec<physics::Contact>> {
        physics::dynamic_contacts(h, v)
    }
    fn obstacle_bounds(&mut self, h: u32) -> KernelResult<(f64, V)> {
        physics::obstacle_bounds(h)
    }
}

use crate::kart::storage::Owner;
use crate::track::storage::Root as TrackRoot;

#[derive(Component)]
pub(super) struct ForkedVehicle;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VehicleBinding {
    pub(super) world: bevy_ecs::world::WorldId,
    pub(super) kart: Entity,
    pub(super) step: Entity,
}

#[derive(SystemParam)]
pub struct KernelParams<'w, 's> {
    selected: Local<'s, Option<VehicleBinding>>,
    karts: Query<'w, 's, &'static mut physics::KartColumns>,
    steps: Query<'w, 's, &'static mut physics::StepColumns>,
    roads: Query<'w, 's, &'static mut physics::RoadColumns>,
    tracks: Query<'w, 's, &'static mut route::TrackColumns>,
    kart_owner: Option<Res<'w, Owner<physics::KartColumns>>>,
    step_owner: Option<Res<'w, Owner<physics::StepColumns>>>,
    road_owner: Option<Res<'w, Owner<physics::RoadColumns>>>,
    track_owner: Option<Res<'w, TrackRoot>>,
    pub(crate) dynamic: crate::dynamic::ecs::DynamicParams<'w, 's>,
    epoch: Option<ResMut<'w, super::practice::ConfigurationEpoch>>,
}
impl KernelParams<'_, '_> {
    pub fn primary_vehicle(&self) -> KernelResult<VehicleBinding> {
        let kart = self
            .kart_owner
            .as_deref()
            .ok_or("Native kart owner rejected")?;
        let step = self
            .step_owner
            .as_deref()
            .ok_or("Native step owner rejected")?;
        Ok(VehicleBinding {
            world: kart.world(),
            kart: kart.entity(),
            step: step.entity(),
        })
    }

    fn vehicle(&self) -> KernelResult<VehicleBinding> {
        match *self.selected {
            Some(vehicle) => Ok(vehicle),
            None => self.primary_vehicle(),
        }
    }

    /// Select both columns for the whole Driver call, including nested reads.
    /// A failed callback (or unwinding) restores the enclosing selection.
    pub fn with_vehicle<R>(
        &mut self,
        vehicle: VehicleBinding,
        run: impl FnOnce(&mut Self) -> KernelResult<R>,
    ) -> KernelResult<R> {
        self.validate_vehicle(vehicle)?;
        if !self.karts.contains(vehicle.kart) || !self.steps.contains(vehicle.step) {
            return Err("Stale native vehicle binding");
        }
        struct Scope<'a, 'w, 's>(&'a mut KernelParams<'w, 's>, Option<VehicleBinding>);
        impl Drop for Scope<'_, '_, '_> {
            fn drop(&mut self) {
                *self.0.selected = self.1;
            }
        }
        let previous = self.selected.replace(vehicle);
        let scope = Scope(self, previous);
        run(scope.0)
    }

    pub fn observation(&self) -> KernelResult<physics::PhysicsRead<'_>> {
        let vehicle = self.vehicle()?;
        physics::PhysicsRead::from_columns(
            self.karts
                .get(vehicle.kart)
                .map_err(|_| "Native kart owner rejected")?,
            self.steps
                .get(vehicle.step)
                .map_err(|_| "Native step owner rejected")?,
        )
    }

    pub fn physics_for<R>(
        &mut self,
        vehicle: VehicleBinding,
        run: impl FnOnce(&mut physics::PhysicsPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R> {
        self.validate_vehicle(vehicle)?;
        let mut kart = self
            .karts
            .get_mut(vehicle.kart)
            .map_err(|_| "Native kart owner rejected")?;
        let mut step = self
            .steps
            .get_mut(vehicle.step)
            .map_err(|_| "Native step owner rejected")?;
        run(&mut physics::PhysicsPhase::from_columns(
            &mut kart, &mut step, false,
        )?)
    }

    fn validate_vehicle(&self, vehicle: VehicleBinding) -> KernelResult<()> {
        if !self
            .kart_owner
            .as_deref()
            .is_some_and(|owner| owner.world() == vehicle.world)
        {
            return Err("Foreign native vehicle binding");
        }
        Ok(())
    }

    fn road_entity(&self) -> KernelResult<Entity> {
        self.road_owner
            .as_deref()
            .map(Owner::entity)
            .ok_or("Native road owner rejected")
    }

    fn track_entity(&self) -> KernelResult<Entity> {
        self.track_owner
            .as_deref()
            .map(TrackRoot::entity)
            .ok_or("Native track owner rejected")
    }

    pub fn outer_frame_for(
        &mut self,
        vehicle: VehicleBinding,
        packet: &[f64],
        policy: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<Vec<f64>> {
        self.drive_frame_for(vehicle, packet, policy)
            .map(core::FrameOutput::into_wire)
    }

    fn drive_frame_for(
        &mut self,
        vehicle: VehicleBinding,
        packet: &[f64],
        policy: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<core::FrameOutput> {
        crate::kart::substep::outer_frame::validate(packet)?;
        self.with_environment(vehicle, true, |phase, environment| {
            let (step, kart) = phase.parts();
            crate::kart::substep::outer_frame::advance_in(step, kart, environment, packet, policy)
        })
    }

    pub(super) fn wire_advance(
        &mut self,
        frame: bool,
        delta: f64,
        resume: u32,
    ) -> KernelResult<i32> {
        self.with_environment(self.vehicle()?, false, |phase, environment| {
            let (step, kart) = phase.parts();
            Ok(if frame {
                step.frame_in(environment, kart, delta, resume)
            } else {
                step.step_in(environment, kart, delta, resume)
            })
        })
    }

    fn with_environment<R>(
        &mut self,
        vehicle: VehicleBinding,
        outer_frame: bool,
        run: impl FnOnce(
            &mut physics::PhysicsPhase<'_>,
            &mut NativeEnvironment<'_, '_, '_, '_>,
        ) -> KernelResult<R>,
    ) -> KernelResult<R> {
        self.validate_vehicle(vehicle)?;
        let road_entity = self.road_entity()?;
        let track_entity = self.track_entity()?;
        let Self {
            karts,
            steps,
            roads,
            tracks,
            dynamic,
            ..
        } = self;
        let mut kart = karts
            .get_mut(vehicle.kart)
            .map_err(|_| "Native kart owner rejected")?;
        let mut step = steps
            .get_mut(vehicle.step)
            .map_err(|_| "Native step owner rejected")?;
        let mut phase = physics::PhysicsPhase::from_columns(&mut kart, &mut step, outer_frame)?;
        let mut road = roads
            .get_mut(road_entity)
            .map_err(|_| "Native road owner rejected")?;
        let mut track = tracks
            .get_mut(track_entity)
            .map_err(|_| "Native track owner rejected")?;
        let mut environment = NativeEnvironment {
            road: &mut road,
            track: track.phase()?,
            dynamic,
        };
        run(&mut phase, &mut environment)
    }
}

/// Copy resolved physics data into a separately addressable car. Static
/// metadata is shared while the vehicle, substeps and scratch remain private.
pub struct VehicleSeed {
    kart: Box<crate::kart::Kart>,
    step: Box<crate::kart::substep::Step>,
}

pub fn fork_vehicle(
    world: &mut World,
    source: VehicleBinding,
    route_actor: u32,
) -> KernelResult<VehicleBinding> {
    vehicle_seed(world, source)?.spawn(world, route_actor)
}

pub fn vehicle_seed(world: &mut World, source: VehicleBinding) -> KernelResult<VehicleSeed> {
    if source.world != world.id() {
        return Err("Invalid native vehicle fork");
    }
    let kart = world
        .get::<physics::KartColumns>(source.kart)
        .and_then(|columns| columns.state.as_ref())
        .cloned()
        .ok_or("Native kart owner rejected")?;
    let step = world
        .get::<physics::StepColumns>(source.step)
        .and_then(|columns| columns.state.as_ref())
        .cloned()
        .ok_or("Native step owner rejected")?;
    Ok(VehicleSeed { kart, step })
}

impl VehicleSeed {
    pub(crate) fn spawn(self, world: &mut World, route_actor: u32) -> KernelResult<VehicleBinding> {
        use crate::kart::storage::Columns;
        if route_actor >= crate::track::ACTOR_CAPACITY {
            return Err("Invalid route actor");
        }
        let Self { kart, mut step } = self;
        step.configure_vehicle_fork(route_actor)?;
        let entity = world
            .spawn((
                ForkedVehicle,
                physics::KartColumns::new(kart),
                physics::StepColumns::new(step),
            ))
            .id();
        Ok(VehicleBinding {
            world: world.id(),
            kart: entity,
            step: entity,
        })
    }
}
/// The caller that owns a fork also owns its release. A primary car survives
/// until its driving lease is reset.
pub fn release_vehicle(world: &mut World, vehicle: VehicleBinding) -> bool {
    if vehicle.world != world.id()
        || vehicle.kart != vehicle.step
        || world.get::<ForkedVehicle>(vehicle.kart).is_none()
    {
        return false;
    }
    world.despawn(vehicle.kart)
}

impl Kernel for KernelParams<'_, '_> {
    fn physics<R>(
        &mut self,
        run: impl FnOnce(&mut physics::PhysicsPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R> {
        self.physics_for(self.vehicle()?, run)
    }

    fn route<R>(
        &mut self,
        run: impl FnOnce(&mut route::TrackPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R> {
        let mut track = self
            .tracks
            .get_mut(self.track_entity()?)
            .map_err(|_| "Native track owner rejected")?;
        run(&mut track.phase()?)
    }
    fn buffer(
        &mut self,
        d: u32,
        k: u32,
        id: u32,
        o: usize,
        n: usize,
        v: Option<&[f64]>,
    ) -> KernelResult<Vec<f64>> {
        let configuration_write =
            v.is_some() && n != 0 && matches!((d, k), (0, 0 | 1) | (2, 1 | 2) | (3, 0..=3));
        if configuration_write && self.epoch.is_none() {
            return Err("Native configuration epoch missing");
        }
        let result = match d {
            0 => self
                .roads
                .get_mut(self.road_entity()?)
                .map_err(|_| "Native road owner rejected")?
                .exchange(k, o, n, v),
            1 | 2 => self.physics(|phase| phase.buffer(d, k, o, n, v)),
            3 => self.route(|phase| phase.buffer(k, id, o, n, v)),
            4 => self.dynamic.scene_buffer(id, k, o, n, v),
            5 | 6 => self.dynamic.buffer(d, k, id, o, n, v),
            _ => Err("Cold buffer domain outside native frame"),
        };
        if result.is_ok() && configuration_write {
            self.epoch.as_deref_mut().unwrap().invalidate();
        }
        result
    }
    fn outer_frame(
        &mut self,
        packet: &[f64],
        policy: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<Vec<f64>> {
        self.outer_frame_for(self.vehicle()?, packet, policy)
    }
    fn drive_frame(
        &mut self,
        packet: &[f64],
        policy: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<core::FrameOutput> {
        self.drive_frame_for(self.vehicle()?, packet, policy)
    }
    fn scene_sample(&mut self, s: u32, n: u32, t: f64) -> KernelResult<[f64; 16]> {
        self.dynamic.scene_sample(s, n, t)
    }
    fn scene_sample_authored_motion(&mut self, s: u32, n: u32, t: f64) -> KernelResult<[f64; 16]> {
        self.dynamic.scene_sample_authored_motion(s, n, t)
    }
    fn scene_client_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        self.dynamic.scene_client_matrix(s, n)
    }
    fn scene_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        self.dynamic.scene_matrix(s, n)
    }
    fn scene_play(&mut self, s: u32, t: f64) -> KernelResult<()> {
        self.dynamic.scene_play(s, t)
    }
    fn update_road(&mut self, id: u32, t: u32, r: bool) -> KernelResult<()> {
        if self.dynamic.update_road(id, t, r) < 0 {
            Err("Native moving road rejected")
        } else {
            Ok(())
        }
    }
    fn obstacle_position(&mut self, p: V) -> KernelResult<()> {
        self.dynamic.obstacle_position(p)
    }
    fn obstacle_prepare(&mut self, t: u32, p: u32) -> i32 {
        self.dynamic.prepare(t, p)
    }
    fn obstacle_update(&mut self, t: u32) -> i32 {
        self.dynamic.update(t)
    }
    fn obstacle_pair(&mut self) -> i32 {
        self.dynamic.pair()
    }
    fn obstacle_commit(&mut self) -> i32 {
        self.dynamic.commit()
    }
    fn static_ray(&mut self, o: V, d: V) -> KernelResult<Option<physics::RayHit>> {
        let mut road = self
            .roads
            .get_mut(self.road_entity()?)
            .map_err(|_| "Native road owner rejected")?;
        let hit = road.ray(o, d, false).map_err(static_ray_error)?;
        // Preserve the original Step triangle -> authored road descriptor mapping.
        hit.map(|(triangle, fraction, normal)| {
            let step = self
                .steps
                .get(self.vehicle()?.step)
                .map_err(|_| "Native step owner rejected")?;
            let triangles = step.triangles().ok_or("Native step phase active")?;
            let road = *triangles
                .get(triangle * 4)
                .ok_or("AI road descriptor rejected")? as usize;
            Ok(physics::RayHit {
                triangle,
                fraction,
                normal,
                road,
            })
        })
        .transpose()
    }
    fn presentation_ray(&mut self, o: V, d: V) -> KernelResult<Option<physics::PresentationHit>> {
        let step = self
            .steps
            .get(self.vehicle()?.step)
            .map_err(|_| "Native step owner rejected")?;
        let mut road = self
            .roads
            .get_mut(self.road_entity()?)
            .map_err(|_| "Native road owner rejected")?;
        step.presentation_ray(
            o,
            d,
            |o, d, w| road.ray(o, d, w),
            |h, o, d, w, l| self.dynamic.ray(h, o, d, w, l),
        )
    }
    fn static_contacts(&mut self, v: &[f64; 15]) -> KernelResult<Vec<V>> {
        self.roads
            .get_mut(self.road_entity()?)
            .map_err(|_| "Native road owner rejected")?
            .contacts(v)
            .map_err(static_contacts_error)
    }
    fn dynamic_ray(&mut self, h: u32, o: V, d: V) -> KernelResult<Option<physics::RayHit>> {
        self.dynamic.dynamic_ray(h, o, d)
    }
    fn dynamic_contacts(&mut self, h: u32, v: &[f64; 15]) -> KernelResult<Vec<physics::Contact>> {
        self.dynamic.dynamic_contacts(h, v)
    }
    fn obstacle_bounds(&mut self, h: u32) -> KernelResult<(f64, V)> {
        self.dynamic.obstacle_bounds(h)
    }
}

struct NativeEnvironment<'a, 'b, 'w, 's> {
    road: &'a mut physics::RoadColumns,
    track: route::TrackPhase<'a>,
    dynamic: &'b mut crate::dynamic::ecs::DynamicParams<'w, 's>,
}
impl crate::kart::substep::environment::StepEnvironment for NativeEnvironment<'_, '_, '_, '_> {
    #[inline(always)]
    fn static_ray(&mut self, o: V, d: V, w: bool) -> Result<Option<(usize, f64, V)>, i32> {
        self.road.ray(o, d, w)
    }
    fn dynamic_ray(
        &mut self,
        h: u32,
        o: V,
        d: V,
        w: bool,
        l: bool,
    ) -> Result<Option<(usize, f64, V, V)>, i32> {
        self.dynamic.ray(h, o, d, w, l)
    }
    fn placement(&mut self, handle: u32, triangle: usize) -> Option<usize> {
        self.dynamic.placement(handle, triangle)
    }
    fn static_normals(&mut self, v: &[f64], out: &mut [V]) -> Result<usize, i32> {
        self.road.normals(v, out)
    }
    fn dynamic_normals(&mut self, h: u32, v: &[f64], out: &mut [V]) -> Result<usize, i32> {
        self.dynamic.normals(h, v, out)
    }
    fn contact_records(&mut self, h: u32, v: &[f64], out: &mut [[f64; 8]]) -> Result<usize, i32> {
        self.dynamic.contact_records(h, v, out)
    }
    fn route_query(&mut self, op: u32, a: u32, v: &[f64]) -> Result<[f64; 23], i32> {
        self.track.simulation_query(op, a, v)
    }
    fn route_rail(&mut self, s: usize) -> bool {
        self.track.simulation_rail(s)
    }
    fn event(&mut self, id: u32, v: &[f64], t: f64, d: f64, p: f64) -> i32 {
        self.track.simulation_event(id, v, t, d, p)
    }
}

impl<K: Kernel + ?Sized> Kernel for &mut K {
    fn command(&mut self, operation: u32, delta: f64, parameter: u32) -> KernelResult<u32> {
        (**self).command(operation, delta, parameter)
    }
    fn physics<R>(
        &mut self,
        run: impl FnOnce(&mut physics::PhysicsPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R> {
        (**self).physics(run)
    }
    fn route<R>(
        &mut self,
        run: impl FnOnce(&mut route::TrackPhase<'_>) -> KernelResult<R>,
    ) -> KernelResult<R> {
        (**self).route(run)
    }
    fn buffer(
        &mut self,
        d: u32,
        k: u32,
        id: u32,
        o: usize,
        n: usize,
        v: Option<&[f64]>,
    ) -> KernelResult<Vec<f64>> {
        (**self).buffer(d, k, id, o, n, v)
    }
    fn outer_frame(
        &mut self,
        p: &[f64],
        f: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<Vec<f64>> {
        (**self).outer_frame(p, f)
    }
    fn drive_frame(
        &mut self,
        packet: &[f64],
        policy: impl FnMut(core::ModeFrame<'_>) -> KernelResult<()>,
    ) -> KernelResult<core::FrameOutput> {
        (**self).drive_frame(packet, policy)
    }
    fn scene_sample(&mut self, s: u32, n: u32, t: f64) -> KernelResult<[f64; 16]> {
        (**self).scene_sample(s, n, t)
    }
    fn scene_sample_authored_motion(&mut self, s: u32, n: u32, t: f64) -> KernelResult<[f64; 16]> {
        (**self).scene_sample_authored_motion(s, n, t)
    }
    fn scene_client_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        (**self).scene_client_matrix(s, n)
    }
    fn scene_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        (**self).scene_matrix(s, n)
    }
    fn scene_play(&mut self, s: u32, t: f64) -> KernelResult<()> {
        (**self).scene_play(s, t)
    }
    fn update_road(&mut self, id: u32, t: u32, r: bool) -> KernelResult<()> {
        (**self).update_road(id, t, r)
    }
    fn obstacle_position(&mut self, p: V) -> KernelResult<()> {
        (**self).obstacle_position(p)
    }
    fn obstacle_prepare(&mut self, t: u32, p: u32) -> i32 {
        (**self).obstacle_prepare(t, p)
    }
    fn obstacle_update(&mut self, t: u32) -> i32 {
        (**self).obstacle_update(t)
    }
    fn obstacle_pair(&mut self) -> i32 {
        (**self).obstacle_pair()
    }
    fn obstacle_commit(&mut self) -> i32 {
        (**self).obstacle_commit()
    }
    fn static_ray(&mut self, o: V, d: V) -> KernelResult<Option<physics::RayHit>> {
        (**self).static_ray(o, d)
    }
    fn presentation_ray(&mut self, o: V, d: V) -> KernelResult<Option<physics::PresentationHit>> {
        (**self).presentation_ray(o, d)
    }
    fn static_contacts(&mut self, v: &[f64; 15]) -> KernelResult<Vec<V>> {
        (**self).static_contacts(v)
    }
    fn dynamic_ray(&mut self, h: u32, o: V, d: V) -> KernelResult<Option<physics::RayHit>> {
        (**self).dynamic_ray(h, o, d)
    }
    fn dynamic_contacts(&mut self, h: u32, v: &[f64; 15]) -> KernelResult<Vec<physics::Contact>> {
        (**self).dynamic_contacts(h, v)
    }
    fn obstacle_bounds(&mut self, h: u32) -> KernelResult<(f64, V)> {
        (**self).obstacle_bounds(h)
    }
}

// Typed phases borrow the selected components in place. The numeric exchange
// remains at authored configuration seams and the compatibility ABI.
#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::system::SystemState;
    #[test]
    fn selected_vehicle_bindings_isolate_real_components_and_reject_stale_or_foreign() {
        let mut world = World::new();
        setup(&mut world);
        let mut state = SystemState::<KernelParams>::new(&mut world);
        let primary = state.get_mut(&mut world).primary_vehicle().unwrap();
        let fork = fork_vehicle(&mut world, primary, 5).unwrap();
        {
            let mut kernel = state.get_mut(&mut world);
            let velocity = kernel.physics(|p| Ok(p.velocity())).unwrap();
            kernel
                .physics_for(fork, |phase| {
                    phase.set_velocity([-0., 19., 8.]);
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                kernel.physics(|p| Ok(bits(&p.velocity()))).unwrap(),
                bits(&velocity)
            );
            assert_eq!(
                kernel
                    .physics_for(fork, |p| Ok(bits(&p.velocity())))
                    .unwrap(),
                bits(&[-0., 19., 8.])
            );
        }
        let mut other = World::new();
        core::prepare_world(&mut other);
        let mut other_state = SystemState::<KernelParams>::new(&mut other);
        assert_eq!(
            other_state
                .get_mut(&mut other)
                .physics_for(fork, |_| Ok(())),
            Err("Foreign native vehicle binding"),
        );
        assert!(release_vehicle(&mut world, fork));
        assert!(!release_vehicle(&mut world, fork));
        assert!(state
            .get_mut(&mut world)
            .physics_for(fork, |_| Ok(()))
            .is_err());
    }

    #[test]
    fn m1_kernel_scoped_grid_isolates_driver_and_observation() -> KernelResult<()> {
        use crate::kart::layout::{kart_word, step_word};
        let mut world = World::new();
        let mut driver = setup(&mut world);
        let before = state(&mut world);
        let position = [2., 1., 0.];
        let (fork, mut peer) = driver.fork_grid(&mut world, &[position])?.pop().unwrap();
        assert_eq!(peer.initial_position(), position);
        let mut access = SystemState::<KernelParams>::new(&mut world);
        {
            let mut kernel = access.get_mut(&mut world);
            let primary = kernel.primary_vehicle()?;
            kernel.with_vehicle(fork, |k| {
                assert_eq!(k.observation()?.io()[step_word::ROUTE_ACTOR], 1.);
                assert_eq!(k.buffer(1, 0, 0, 0, 3, None)?, position);
                let input = [1., 0., -1., -1., 0., 0., 0., 0.];
                peer.with_kernel(k).coordinator(10000., &input)?;
                peer.with_kernel(k).coordinator(10016., &input)?;
                peer.with_kernel(k).input(&input)?;
                assert_eq!(
                    k.observation()?.numbers()[kart_word::THROTTLE..kart_word::CONTROL_END],
                    input[..kart_word::CONTROL_END - kart_word::THROTTLE]
                );
                assert!(peer.with_kernel(k).request_reset(true)?);
                assert_eq!(
                    k.with_vehicle(primary, |_| Err::<(), _>("nested")),
                    Err("nested")
                );
                assert_eq!(k.buffer(2, 0, 0, step_word::ROUTE_ACTOR, 1, None)?, [1.]);
                Ok(())
            })?;
            assert_eq!(
                kernel.with_vehicle(fork, |_| Err::<(), _>("injected")),
                Err("injected")
            );
            assert_eq!(bits(kernel.observation()?.numbers()), before[0]);
            assert_eq!(bits(kernel.observation()?.io()), before[5]);
            assert_eq!(driver.reset_phase, 0.);
            assert_ne!(peer.reset_phase, 0.);
            driver
                .with_kernel(&mut kernel)
                .input(&[0., 1., 1., 1., 0.])?;
            kernel.with_vehicle(fork, |k| {
                assert_eq!(k.observation()?.io()[step_word::ROUTE_ACTOR], 1.);
                Ok(())
            })?;
        }
        let mut other = World::new();
        core::prepare_world(&mut other);
        assert!(core::with_kernel(&mut other, |k| k.with_vehicle(fork, |_| Ok(()))).is_err());
        assert!(release_vehicle(&mut world, fork));
        assert!(access
            .get_mut(&mut world)
            .with_vehicle(fork, |_| Ok(()))
            .is_err());
        Ok(())
    }

    fn bits(v: &[f64]) -> Vec<u64> {
        v.iter().map(|x| x.to_bits()).collect()
    }
    #[test]
    fn m1_gate_checkpoint_teleport_reanchors_the_next_segment() -> KernelResult<()> {
        let mut world = World::new();
        let mut driver = setup(&mut world);
        let pose = [0., 1., 90., 0., 0., 1., 0., 1., 0.];
        driver.begin_gate_step();
        core::with_kernel(&mut world, |k| {
            let mut d = driver.with_kernel(k);
            d.complete_checkpoint_pose(&pose, true)?;
            assert_eq!(d.previous, pose[..3]);
            d.coordinator(10000., &[0.; 8])?;
            assert!(d.gate_passes().is_empty());
            Ok(())
        })
    }

    fn setup(world: &mut World) -> crate::race_driver::Driver {
        core::in_world(world, || {
            core::prepare();
            assert_eq!(crate::configure(1, 4), 0);
            core::buffer(
                0,
                0,
                0,
                0,
                12,
                Some(&[-100., 0., -100., 0., 0., 100., 100., 0., -100., 0., 1., 0.]),
            )
            .unwrap();
            assert_eq!(crate::seal(), 0);
            assert_eq!(crate::kart::substep::simulation_configure(1, 1, 0), 0);
            assert_eq!(crate::track::track_configure(1, 2, 0, 0, 0, 0), 0);
            core::buffer(3, 0, 0, 0, 8, Some(&[100., 0., 2., 0., 0., 0., 0., 0.])).unwrap();
            core::buffer(
                3,
                1,
                0,
                0,
                18,
                Some(&[
                    0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 100., 0., 0., 1., 0., 1., 0.,
                ]),
            )
            .unwrap();
            core::buffer(2, 1, 0, 0, 4, Some(&[0., 0., 1., 0.])).unwrap();
            core::buffer(
                2,
                2,
                0,
                0,
                12,
                Some(&[0., 0., 0., 0., 0., 0., 0., 0., 0., 1., 0., 0.]),
            )
            .unwrap();
            physics::with_phase(|p| {
                let a = p.values_mut();
                a.fill(0.);
                a[1] = 1.;
                a[5] = 5.;
                a[9] = 1.;
                a[14] = 1.;
                a[16] = 1.;
                a[256..380].fill(1.);
                a[256] = 100.;
                a[257] = 0.7;
                a[258] = 1.4;
                a[265..267].fill(0.);
                a[270] = 0.;
                a[281] = 0.;
                a[293] = 0.;
                a[295] = 0.;
                a[307] = 0.;
                a[308] = 1.;
                a[325] = 0.;
                a[332..334].fill(0.);
                a[340] = 1.;
                a[341] = 100.;
                a[140..143].copy_from_slice(&[0., -9.8, 0.]);
                a[230] = 10000.;
                for slot in [39, 40, 41, 42, 43, 44, 86, 87, 88, 89] {
                    a[32 + slot] = 1.;
                }
                a[32 + 56] = 980.;
                a[32 + 5] = -1.;
                a[32 + 16] = u32::MAX as f64;
                a[32 + 85] = -1.;
                a[240..245].fill(-1.);
                a[245..248].fill(0.);
                p.flags_mut().fill(0);
                p.flags_mut()[20] = 1;
                let io = p.io_mut();
                io.fill(0.);
                io[14] = -1.;
                io[15] = -1.;
                io[16] = -1.;
                io[32] = 0.;
                io[43] = -1.;
                Ok(())
            })
            .unwrap();
            core::route::initialize(0, [0., 1., 0.]).unwrap();
            let mut packet = vec![0.; 38];
            packet[0] = 10000.;
            packet[1] = 1.;
            packet[6..9].fill(1.);
            packet[9] = 0.5;
            packet[10..13].copy_from_slice(&[1200., 100., 50.]);
            packet[18..21].fill(1.);
            packet[23..35].fill(1.);
            let mut driver = crate::race_driver::Driver::new(&packet, 0, None).unwrap();
            driver.configure_capabilities(r#"{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}"#).unwrap();
            driver
        })
    }
    fn state(world: &mut World) -> Vec<Vec<u64>> {
        core::in_world(world, || {
            [
                (1, 0, 512),
                (1, 1, 35),
                (1, 2, 150),
                (1, 3, 100),
                (1, 4, 64),
                (2, 0, 64),
                (2, 3, 1503),
                (2, 4, 32),
                (3, 4, 768),
                (3, 5, 128),
                (3, 6, 9),
                (0, 2, 15),
                (0, 3, 1024),
            ]
            .into_iter()
            .map(|(d, k, n)| {
                // Road output capacity depends on the configured query budget.
                let values = if d == 0 && k == 3 {
                    core::buffer(d, k, 0, 0, 5, None).unwrap()
                } else {
                    core::buffer(d, k, 0, 0, n, None).unwrap()
                };
                bits(&values)
            })
            .collect()
        })
    }
    #[test]
    fn direct_outer_kernel_and_driver_keep_authority_numeric_bits_and_callback_order() {
        let mut world = World::new();
        let initial_driver = setup(&mut world);
        let address = world
            .query::<&physics::KartColumns>()
            .single(&world)
            .unwrap()
            .values()
            .unwrap()
            .as_ptr();
        let mut access = SystemState::<KernelParams>::new(&mut world);
        let mut legacy = initial_driver.clone();
        let mut direct = initial_driver;
        let mut observed_substeps = 0.;
        for time in [10000., 10004., 10004., 10002., 10008.] {
            let checkpoint = core::capture_practice(&world, 0).unwrap();
            let old_order = std::cell::RefCell::new(Vec::new());
            let old = core::in_world(&mut world, || {
                legacy.coordinator_with_handlers(
                    time,
                    &[1., 0., 0., 0., 0., 0., 0., 0.],
                    |phase, driver| {
                        old_order.borrow_mut().push(phase);
                        driver.motion_lock(false)
                    },
                    |_, _| Ok(()),
                    |_| Ok(()),
                    |phase, _| {
                        old_order.borrow_mut().push(phase);
                        Ok(())
                    },
                )
            });
            let expected = state(&mut world);
            core::restore_practice(&mut world, &checkpoint).unwrap();
            let new_order = std::cell::RefCell::new(Vec::new());
            let actual = {
                let mut kernel = access.get_mut(&mut world);
                assert!(!crate::ecs_storage::app_scope_active());
                let result = direct.with_kernel(&mut kernel).coordinator_with_handlers(
                    time,
                    &[1., 0., 0., 0., 0., 0., 0., 0.],
                    |phase, driver| {
                        assert!(!crate::ecs_storage::app_scope_active());
                        new_order.borrow_mut().push(phase);
                        driver.motion_lock(false)
                    },
                    |_, _| Ok(()),
                    |_| {
                        assert!(!crate::ecs_storage::app_scope_active());
                        Ok(())
                    },
                    |phase, _| {
                        new_order.borrow_mut().push(phase);
                        Ok(())
                    },
                );
                observed_substeps += kernel
                    .physics(|p| {
                        assert_eq!(p.values().as_ptr(), address);
                        Ok(p.io()[29])
                    })
                    .unwrap();
                result
            };
            assert_eq!(actual, old);
            assert!(
                actual.is_ok(),
                "synthetic normal frame {time} must complete: {actual:?}"
            );
            assert_eq!(*new_order.borrow(), [0, 3, 1, 5, 2, 4]);
            assert_eq!(*new_order.borrow(), *old_order.borrow());
            assert_eq!(state(&mut world), expected);
            assert!(!world
                .query::<&physics::KartColumns>()
                .single(&world)
                .unwrap()
                .phase_active());
            assert!(!world
                .query::<&physics::StepColumns>()
                .single(&world)
                .unwrap()
                .phase_active());
        }
        assert!(observed_substeps > 0.);
        let checkpoint = core::capture_practice(&world, 0).unwrap();
        let old = core::in_world(&mut world, || {
            legacy.coordinator_with_policy(
                10012.,
                &[1., 0., 0., 0., 0., 0., 0., 0.],
                |_, _| Ok(()),
                |_, _| Ok(()),
                |frame| {
                    if frame.stage == 0 {
                        Err("expected policy failure")
                    } else {
                        Ok(())
                    }
                },
            )
        });
        let expected = state(&mut world);
        core::restore_practice(&mut world, &checkpoint).unwrap();
        let actual = {
            let mut kernel = access.get_mut(&mut world);
            direct.with_kernel(&mut kernel).coordinator_with_policy(
                10012.,
                &[1., 0., 0., 0., 0., 0., 0., 0.],
                |_, _| Ok(()),
                |_, _| Ok(()),
                |frame| {
                    assert!(!crate::ecs_storage::app_scope_active());
                    if frame.stage == 0 {
                        Err("expected policy failure")
                    } else {
                        Ok(())
                    }
                },
            )
        };
        assert_eq!(old, Err("expected policy failure"));
        assert_eq!(actual, old);
        assert_eq!(state(&mut world), expected);
        // The shared outer failure kernel resets continuation guards, and the
        // same authoritative Boxes remain in their components throughout.
        let mut kernel = access.get_mut(&mut world);
        kernel
            .physics(|p| {
                assert_eq!(p.values().as_ptr(), address);
                Ok(())
            })
            .unwrap();
    }
    #[test]
    fn direct_physics_restores_no_boxes_and_preserves_partial_errors_and_configuration_epoch() {
        let mut world = World::new();
        let _ = setup(&mut world);
        let checkpoint = core::capture_practice(&world, 0).unwrap();
        let mut access = SystemState::<KernelParams>::new(&mut world);
        {
            let mut kernel = access.get_mut(&mut world);
            assert_eq!(
                kernel.physics::<()>(|p| {
                    p.set_velocity([-0., 11., 12.]);
                    Err("expected partial error")
                }),
                Err("expected partial error")
            );
            assert_eq!(
                kernel.physics(|p| Ok(bits(&p.velocity()))).unwrap(),
                bits(&[-0., 11., 12.])
            );
            assert!(kernel.outer_frame(&[f64::NAN], |_| Ok(())).is_err());
            // Successful authored-table edits invalidate existing snapshots in
            // exactly the same Main World resource as the old external ABI.
            kernel.buffer(3, 0, 0, 0, 1, Some(&[101.])).unwrap();
        }
        assert!(core::validate_practice(&world, &checkpoint).is_err());
        assert!(!world
            .query::<&physics::KartColumns>()
            .single(&world)
            .unwrap()
            .phase_active());
    }
}

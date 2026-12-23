//! Typed driving coordinator handlers for route events, map items and item
//! effects.
use crate::app_runtime::Result;
use std::sync::Arc;
mod event_sources;
pub use event_sources::GridCourse;
mod local_item_effects;
pub use local_item_effects::ai_item_drag_multiplier;
mod interactions;
mod maps;
mod reactions;
pub use reactions::{ItemReaction, WaterEscape};
mod recovery;
pub use recovery::{HitRecoveryProfile, Recovery, RecoveryGrades};
/// Resolved from the kart's BodyParam row for the selected race mode.
#[derive(Clone, Copy, Debug, Default)]
pub struct StartBoost {
    pub duration_ms: f64,
    pub forward_accel: f64,
}
impl StartBoost {
    pub fn write(self, values: &mut [f64; 512]) {
        values[kart_word::START_BOOSTER_TIME_SPEED] = self.duration_ms;
        values[kart_word::START_FORWARD_ACCEL_SPEED] = self.forward_accel;
    }
}
/// Optional vehicle configuration word. Older packets leave it zero.
pub const EXTENDED_RECOVERY: usize = 355;
/// The receiving kart's resolved recovery rules. Zero keeps the prior late rules.
pub const HIT_RECOVERY_PROFILE: usize = 356;
#[cfg(test)]
mod observation_tests;
mod read_kernel;
mod route_presentation;
pub use route_presentation::RoutePresentation;
mod reset_and_coordinator;
use crate::{
    kart::{
        layout::{kart_word, observation, Flag, RuntimeField},
        substep::frame_word,
    },
    wrong_way,
};
mod packet;
use packet::DrivePacket;

/// A direct forward crossing accepted by the route traversal. Segment times
/// are effective simulation milliseconds, independent of HUD lap rounding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GatePass {
    pub gate: u32,
    pub lap: u32,
    pub fraction: f64,
    pub t0: f64,
    pub t1: f64,
    pub finish: bool,
}
impl GatePass {
    pub fn time_ms(self) -> f64 {
        self.t0 + self.fraction * (self.t1 - self.t0)
    }
}

pub struct ScenePlacement {
    pub scene: u32,
    pub parent: [f64; 16],
    pub visible: bool,
    /// Restart the visible scene once per activation, using its simulation clock.
    pub restart_at: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct RouteEvent {
    pub tag: String,
    pub frame: [f64; 9],
    pub section: u32,
    pub entering: bool,
    pub next: bool,
}
/// Hot result: semantic projection borrows the authoritative physics columns.
/// Full ABI column snapshots are constructed only at an explicit raw boundary.
#[derive(Clone, Debug)]
pub struct DriverFrame {
    pub io: [f64; 64],
    pub packet: [f64; 38],
    pub route: [f64; 9],
    pub reset_phase: f64,
    pub reset_start: f64,
    pub interaction: bool,
    pub pose_revision: u32,
    pub elapsed: f64,
    pub gauge_full: bool,
    pub effects: Vec<[f64; 6]>,
}
struct ObservationColumns {
    body: [f64; 18],
    runtime: [f64; 94],
    environment: [f64; 18],
    wheels: [f64; 56],
    animation: [f64; 5],
    rail: [f64; 9],
    flags: [u8; observation::FLAGS],
}

impl ObservationColumns {
    fn capture(values: &[f64; 512], flags: &[u8]) -> Self {
        Self {
            body: values[observation::BODY].try_into().unwrap(),
            runtime: values[observation::RUNTIME].try_into().unwrap(),
            environment: values[observation::ENVIRONMENT].try_into().unwrap(),
            wheels: values[observation::WHEELS].try_into().unwrap(),
            animation: values[observation::ANIMATION].try_into().unwrap(),
            rail: values[observation::RAIL].try_into().unwrap(),
            flags: flags[..observation::FLAGS].try_into().unwrap(),
        }
    }
}

impl DriverFrame {
    pub fn complete(self, values: &[f64; 512], flags: &[u8]) -> DriverObservation {
        self.complete_with(ObservationColumns::capture(values, flags))
    }
    fn complete_with(self, columns: ObservationColumns) -> DriverObservation {
        DriverObservation {
            body: columns.body,
            runtime: columns.runtime,
            environment: columns.environment,
            wheels: columns.wheels,
            animation: columns.animation,
            rail: columns.rail,
            flags: columns.flags,
            io: self.io,
            packet: self.packet,
            route: self.route,
            reset_phase: self.reset_phase,
            reset_start: self.reset_start,
            interaction: self.interaction,
            pose_revision: self.pose_revision,
            elapsed: self.elapsed,
            gauge_full: self.gauge_full,
            effects: self.effects,
        }
    }
}
/// Complete owned snapshot for the explicit legacy public ABI.
#[derive(Clone, Debug)]
pub struct DriverObservation {
    pub body: [f64; 18],
    pub runtime: [f64; 94],
    pub environment: [f64; 18],
    pub wheels: [f64; 56],
    pub animation: [f64; 5],
    pub rail: [f64; 9],
    pub flags: [u8; observation::FLAGS],
    pub io: [f64; 64],
    pub packet: [f64; 38],
    pub route: [f64; 9],
    pub reset_phase: f64,
    pub reset_start: f64,
    pub interaction: bool,
    pub pose_revision: u32,
    pub elapsed: f64,
    pub gauge_full: bool,
    pub effects: Vec<[f64; 6]>,
}
impl DriverObservation {
    /// Observation-frame boundary encoding. Retains every f64 bit and
    /// flag representation; this is an observation, never a second authority.
    pub fn into_wire(self) -> Vec<f64> {
        let mut out = Vec::with_capacity(354 + self.effects.len() * 6);
        out.push(1.);
        out.extend(self.body);
        out.extend(self.runtime);
        out.extend(self.environment);
        out.extend(self.wheels);
        out.extend(self.animation);
        out.extend(self.rail);
        out.extend(self.flags.map(f64::from));
        out.extend(self.io);
        out.extend(self.packet);
        out.extend(self.route);
        out.extend([
            self.reset_phase,
            self.reset_start,
            self.interaction as u8 as f64,
            self.pose_revision as f64,
            self.elapsed,
            self.gauge_full as u8 as f64,
            self.effects.len() as f64,
        ]);
        out.extend(self.effects.into_iter().flatten());
        out
    }
}

/// Each driver shares its immutable starting state with its checkpoints.
struct InitialState {
    values: [f64; 512],
    flags: [u8; crate::kart::FLAG_LEN],
    io: [f64; 64],
    packet: DrivePacket,
    team_queue: Vec<f64>,
}

/// Fresh vehicle state only. Route bindings and course ownership stay in the host world.
pub struct GridVehicle {
    seed: crate::app_runtime::VehicleSeed,
    packet: DrivePacket,
    scale: f64,
}
#[derive(Clone)]
pub struct Driver {
    packet: DrivePacket,
    pub actor: u32,
    pub previous: [f64; 3],
    pub reset_phase: f64,
    pub reset_start: f64,
    pub interaction: bool,
    pub pose_revision: u32,
    pub elapsed: f64,
    pub events: Vec<f64>,
    pub gauge_full: bool,
    obstacle: Option<u32>,
    paired: bool,
    committed: bool,
    maps: Vec<maps::Item>,
    pub affect_basis: Option<[f64; 16]>,
    initial: Arc<InitialState>,
    pub check_framerate: bool,
    pub camera_mode: u32,
    pub finish_motion: u32,
    surfaces: Vec<String>,
    registered_surfaces: Vec<String>,
    surfaces_bound: bool,
    listeners_ready: bool,
    team_queue: Vec<f64>,
    body_scale: f64,
    local_item_effects: local_item_effects::Effects,
    shared_course: bool,
    track_events: event_sources::Events,
    moving_road: Option<(u32, u32)>,
    rail_capture: Option<f64>,
    gate_passes: Option<Vec<GatePass>>,
    pub route_events: Vec<RouteEvent>,
    pub route_presentation: RoutePresentation,
    dynamic_affect: Option<(u32, [f64; 16])>,
    pending_warp_rail: bool,
    wrong_way: wrong_way::WrongWay,
    wrong_way_enabled: bool,
    wrong_way_visible: bool,
}
impl Driver {
    pub fn begin_gate_step(&mut self) {
        self.gate_passes.get_or_insert_with(Vec::new).clear();
    }

    pub fn gate_passes(&self) -> &[GatePass] {
        self.gate_passes.as_deref().unwrap_or_default()
    }

    pub fn needs_course_scene(&self) -> bool {
        self.moving_road.is_some()
            || self.packet.event_rows() != 0
            || !self.maps.is_empty()
            || self.obstacle.is_some()
    }

    pub fn initial_position(&self) -> [f64; 3] {
        std::array::from_fn(|axis| self.initial.values[kart_word::POSITION + axis])
    }

    pub fn with_kernel<'a, K: crate::app_runtime::Kernel>(
        &'a mut self,
        kernel: &'a mut K,
    ) -> DriverKernel<'a, K> {
        DriverKernel {
            driver: self,
            kernel,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn new(packet: &[f64], actor: u32, obstacle: Option<u32>) -> Result<Self> {
        Self::new_with(
            &mut crate::app_runtime::LegacyKernel,
            packet,
            actor,
            obstacle,
        )
    }

    pub fn new_with(
        kernel: &mut impl crate::app_runtime::Kernel,
        packet: &[f64],
        actor: u32,
        obstacle: Option<u32>,
    ) -> Result<Self> {
        if packet.len() < frame_word::HEADER_WORDS
            || packet.iter().any(|v| !v.is_finite())
            || packet[frame_word::RAIL_ROWS] < 0.
            || packet[frame_word::EVENT_ROWS] < 0.
            || packet[frame_word::RAIL_ROWS].fract() != 0.
            || packet[frame_word::EVENT_ROWS].fract() != 0.
            || packet[frame_word::RAIL_ROWS] > 100001.
            || packet[frame_word::EVENT_ROWS] > 512.
            || packet.len()
                != frame_word::HEADER_WORDS
                    + (packet[frame_word::RAIL_ROWS] as usize
                        + packet[frame_word::EVENT_ROWS] as usize)
                        * 5
        {
            return Err("Native race handler configuration is invalid");
        }
        // Validate every referenced domain before taking ownership.
        kernel.route(|route| route.state(actor))?;
        if packet[frame_word::TEAM_QUEUE_COUNT] != 0. && packet[frame_word::TEAM_QUEUE_COUNT] != 1.
        {
            return Err("Native Driver requires a complete cold team queue");
        }
        let team_queue = if packet[frame_word::TEAM_QUEUE_COUNT] == 1. {
            vec![packet[frame_word::TEAM_QUEUE_FRONT]]
        } else {
            vec![]
        };
        let (position, initial_values, initial_flags, initial_io) = kernel.physics(|phase| {
            phase.drift_initialize();
            Ok((
                phase.position(),
                *phase.values(),
                *phase.flags(),
                *phase.io(),
            ))
        })?;
        Ok(Self {
            packet: DrivePacket::new(packet),
            actor,
            previous: position,
            reset_phase: 0.,
            reset_start: 0.,
            interaction: true,
            pose_revision: 0,
            elapsed: 0.,
            events: vec![],
            gauge_full: false,
            obstacle,
            paired: false,
            committed: false,
            maps: vec![],
            affect_basis: None,
            initial: Arc::new(InitialState {
                values: initial_values,
                flags: initial_flags,
                io: initial_io,
                packet: DrivePacket::new(packet),
                team_queue: team_queue.clone(),
            }),
            check_framerate: false,
            camera_mode: 0,
            finish_motion: 0,
            surfaces: vec![String::new()],
            registered_surfaces: vec![],
            surfaces_bound: false,
            listeners_ready: true,
            team_queue,
            body_scale: 1.,
            local_item_effects: Default::default(),
            track_events: Default::default(),
            shared_course: false,
            moving_road: None,
            rail_capture: None,
            gate_passes: None,
            route_events: vec![],
            route_presentation: RoutePresentation::default(),
            dynamic_affect: None,
            pending_warp_rail: false,
            wrong_way: Default::default(),
            wrong_way_enabled: true,
            wrong_way_visible: true,
        })
    }
    /// Fork the unadvanced, ordinary grid. The caller owns the returned
    /// bindings. No fork reads a previously positioned car as its template.
    pub fn fork_grid(
        &self,
        world: &mut bevy_ecs::world::World,
        positions: &[[f64; 3]],
    ) -> Result<Vec<(crate::app_runtime::VehicleBinding, Self)>> {
        self.fork_grid_with(world, positions, vec![])
    }

    pub fn grid_vehicle(&self, world: &mut bevy_ecs::world::World) -> Result<GridVehicle> {
        use crate::app_runtime as core;
        let binding = core::with_kernel(world, |k| k.primary_vehicle())?;
        Ok(GridVehicle {
            seed: core::vehicle_seed(world, binding)?,
            packet: self.initial.packet.clone(),
            scale: self.body_scale,
        })
    }

    pub fn fork_grid_with(
        &self,
        world: &mut bevy_ecs::world::World,
        positions: &[[f64; 3]],
        vehicles: Vec<GridVehicle>,
    ) -> Result<Vec<(crate::app_runtime::VehicleBinding, Self)>> {
        use crate::app_runtime::{self as core, Kernel};
        if !vehicles.is_empty() && vehicles.len() != positions.len() {
            return Err("Grid vehicle count mismatch");
        }
        let mut vehicles = vehicles.into_iter();
        self.require_route_listeners()?;
        if self.maps.iter().any(|item| !item.is_force_zone()) {
            return Err("Unsupported grid course: personal map effect");
        }
        if self.actor != 0
            || positions.len() > 7
            || positions.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("Invalid starting grid");
        }
        let primary = core::with_kernel(world, |k| k.primary_vehicle())?;
        let mut rows = Vec::with_capacity(positions.len());
        for (index, &position) in positions.iter().enumerate() {
            let actor = index as u32 + 1;
            let (vehicle, packet, scale) = match vehicles.next() {
                Some(v) => (
                    v.seed.spawn(world, actor),
                    std::borrow::Cow::Owned(v.packet),
                    v.scale,
                ),
                None => (
                    core::fork_vehicle(world, primary, actor),
                    std::borrow::Cow::Borrowed(&self.initial.packet),
                    self.body_scale,
                ),
            };
            let result = vehicle.and_then(|vehicle| {
                let driver = core::with_kernel(world, |kernel| {
                    kernel.with_vehicle(vehicle, |kernel| {
                        kernel.physics(|p| {
                            p.values_mut()[..3].copy_from_slice(&position);
                            Ok(())
                        })?;
                        kernel.route(|track| track.initialize(actor, position))?;
                        let mut driver = Self::new_with(kernel, packet.as_wire(), actor, None)?;
                        driver.configure_registered_surfaces(
                            self.surfaces.clone(),
                            &self.registered_surfaces,
                        )?;
                        driver.surfaces_bound = true;
                        let surface = kernel.route(|track| track.surface(actor))?;
                        driver.route_presentation.initialize(
                            driver.surfaces.get(surface).ok_or("Invalid grid surface")?,
                        );
                        driver.pose_revision = self.pose_revision;
                        driver.check_framerate = self.check_framerate;
                        driver.body_scale = scale;
                        driver.rail_capture = self.rail_capture;
                        driver.moving_road = self.moving_road;
                        driver.configure_wrong_way(self.wrong_way_enabled, self.wrong_way_visible);
                        driver.with_kernel(kernel).capability_io()?;
                        Ok(driver)
                    })
                });
                if driver.is_err() {
                    core::release_vehicle(world, vehicle);
                }
                driver.map(|driver| (vehicle, driver))
            });
            match result {
                Ok(row) => rows.push(row),
                Err(error) => {
                    for (vehicle, _) in rows {
                        core::release_vehicle(world, vehicle);
                    }
                    return Err(error);
                }
            }
        }
        Ok(rows)
    }

    pub fn configure_surfaces(&mut self, surfaces: Vec<String>) -> Result<()> {
        self.configure_registered_surfaces(surfaces, &[])
    }
    /// Free-direction modes disable the circuit penalty. License wrongWayOff
    /// hides only the warning while retaining the native reset rule.
    pub fn configure_wrong_way(&mut self, enabled: bool, visible: bool) {
        self.wrong_way_enabled = enabled;
        self.wrong_way_visible = visible;
        self.wrong_way.reset();
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn restart(&mut self) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .restart()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn route(&self) -> Result<Vec<f64>> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .route()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn motion_lock(&self, locked: bool) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .motion_lock(locked)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn acknowledge(&self, mask: u32) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .acknowledge(mask)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn input(&self, input: &[f64]) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .input(input)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn enqueue_team_target(&mut self, target: f64) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .enqueue_team_target(target)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn consume_team_charge(&self) -> Result<f64> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .consume_team_charge()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn cancel(&mut self, preserve: bool) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .cancel(preserve)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn driving_command(
        &mut self,
        code: u32,
        direction: f64,
        input: &[f64],
        start_window: bool,
        forward_reverse_swapped: bool,
    ) -> Result<bool> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .driving_command(
            code,
            direction,
            input,
            start_window,
            forward_reverse_swapped,
        )
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn synchronize_clock(&self, time: f64, preserve: bool) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .synchronize_clock(time, preserve)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn request_reset(&mut self, manual: bool) -> Result<bool> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .request_reset(manual)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn reset_tick(&mut self, time: f64) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .reset_tick(time)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn cancel_ground_boost(&self) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .cancel_ground_boost()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn consume_ground_boost_result(&self) -> Result<Option<bool>> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .consume_ground_boost_result()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn queue_ground_boost(&self, strength: f64, duration: f64) -> Result<bool> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .queue_ground_boost(strength, duration)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn low_height_reset_pose(&mut self) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .low_height_reset_pose()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn locked_clock(&self, time: f64) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .locked_clock(time)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn restore_interaction(&mut self) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .restore_interaction()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn warp_presentation(&mut self, active: bool) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .warp_presentation(active)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn warp_press_protected(&self, active: bool) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .warp_press_protected(active)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn consume_rail_reset(&self) -> Result<bool> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .consume_rail_reset()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn complete_checkpoint_pose(&mut self, pose: &[f64], clear: bool) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .complete_checkpoint_pose(pose, clear)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn coordinator(&mut self, time: f64, input: &[f64]) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .coordinator(time, input)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn coordinator_with_ai(
        &mut self,
        time: f64,
        input: &[f64],
        ai: impl FnMut(u32, &mut Driver) -> Result<()>,
    ) -> Result<()> {
        let mut ai = ai;
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .coordinator_with_ai(time, input, |event, runner| ai(event, &mut *runner.driver))
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn coordinator_with_surfaces(
        &mut self,
        time: f64,
        input: &[f64],
        ai: impl FnMut(u32, &mut Driver) -> Result<()>,
        surface: impl FnMut(&RouteEvent, &mut Driver) -> Result<()>,
    ) -> Result<()> {
        let mut ai = ai;
        let mut surface = surface;
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .coordinator_with_surfaces(
            time,
            input,
            |event, runner| ai(event, &mut *runner.driver),
            |event, runner| surface(event, &mut *runner.driver),
        )
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn coordinator_with_policy(
        &mut self,
        time: f64,
        input: &[f64],
        ai: impl FnMut(u32, &mut Driver) -> Result<()>,
        surface: impl FnMut(&RouteEvent, &mut Driver) -> Result<()>,
        policy: impl FnMut(crate::app_runtime::ModeFrame<'_>) -> Result<()>,
    ) -> Result<()> {
        let mut ai = ai;
        let mut surface = surface;
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .coordinator_with_policy(
            time,
            input,
            |event, runner| ai(event, &mut *runner.driver),
            |event, runner| surface(event, &mut *runner.driver),
            policy,
        )
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn coordinator_with_handlers(
        &mut self,
        time: f64,
        input: &[f64],
        ai: impl FnMut(u32, &mut Driver) -> Result<()>,
        surface: impl FnMut(&RouteEvent, &mut Driver) -> Result<()>,
        policy: impl FnMut(crate::app_runtime::ModeFrame<'_>) -> Result<()>,
        actors: impl FnMut(u32, &mut Driver) -> Result<()>,
    ) -> Result<()> {
        let mut ai = ai;
        let mut surface = surface;
        let mut actors = actors;
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .coordinator_with_handlers(
            time,
            input,
            |event, runner| ai(event, &mut *runner.driver),
            |event, runner| surface(event, &mut *runner.driver),
            policy,
            |event, runner| actors(event, &mut *runner.driver),
        )
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn mode_inventory(&mut self) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .mode_inventory()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn scene_placements(&self) -> Result<Vec<ScenePlacement>> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .scene_placements()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn automatic_reset(&mut self) -> Result<bool> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .automatic_reset()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn low_speed(&self, input: &[f64]) -> Result<bool> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .low_speed(input)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn recording_sample(&self, time: f64) -> Result<[f64; 9]> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .recording_sample(time)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn observe(&mut self) -> Result<DriverObservation> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .observe()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn read_frame(&self) -> Result<DriverFrame> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .frame()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn snapshot(&mut self) -> Result<Vec<f64>> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .snapshot()
    }
}

/// Borrowed access to the same Driver and explicit numerical dependencies.
pub struct DriverKernel<'a, K: crate::app_runtime::Kernel> {
    driver: &'a mut Driver,
    kernel: &'a mut K,
}
struct DriverReadKernel<'a, K: crate::app_runtime::Kernel> {
    driver: &'a Driver,
    kernel: &'a mut K,
}
impl<K: crate::app_runtime::Kernel> std::ops::Deref for DriverKernel<'_, K> {
    type Target = Driver;
    fn deref(&self) -> &Driver {
        self.driver
    }
}
impl<K: crate::app_runtime::Kernel> std::ops::DerefMut for DriverKernel<'_, K> {
    fn deref_mut(&mut self) -> &mut Driver {
        self.driver
    }
}
fn values_with<K: crate::app_runtime::Kernel>(
    kernel: &mut K,
    offset: usize,
    count: usize,
) -> Result<Vec<f64>> {
    kernel.physics(|phase| {
        let end = offset.checked_add(count).ok_or("Buffer range rejected")?;
        Ok(phase
            .values()
            .get(offset..end)
            .ok_or("Buffer range rejected")?
            .to_vec())
    })
}
fn put_with<K: crate::app_runtime::Kernel>(
    kernel: &mut K,
    offset: usize,
    values: &[f64],
) -> Result<()> {
    kernel.physics(|phase| {
        let end = offset
            .checked_add(values.len())
            .ok_or("Buffer range rejected")?;
        phase
            .values_mut()
            .get_mut(offset..end)
            .ok_or("Buffer range rejected")?
            .copy_from_slice(values);
        Ok(())
    })
}
fn flag_with<K: crate::app_runtime::Kernel>(kernel: &mut K, id: Flag) -> Result<bool> {
    kernel.physics(|phase| Ok(phase.flag(id)))
}
fn set_flag_with<K: crate::app_runtime::Kernel>(
    kernel: &mut K,
    id: Flag,
    value: bool,
) -> Result<()> {
    kernel.physics(|phase| {
        phase.set_flag(id, value);
        Ok(())
    })
}
fn kart_anchor_with<K: crate::app_runtime::Kernel>(
    kernel: &mut K,
    upright: bool,
) -> Result<[f64; 16]> {
    let body = kernel.physics(|phase| Ok(phase.body()))?;
    let [x, y, z] = body.position;
    let [rx, ry, rz] = body.right;
    let [fx, fy, fz] = body.forward;
    let [ux, uy, uz] = body.up;
    Ok(Driver::kart_anchor_from_client(
        [x, -z, y],
        [[rx, -rz, ry], [-fx, fz, -fy], [ux, -uz, uy]],
        upright,
    ))
}
fn apply_affect_sample_with<K: crate::app_runtime::Kernel>(
    kernel: &mut K,
    affect_basis: &mut Option<[f64; 16]>,
    anchor: [f64; 16],
    basis: [f64; 16],
    kind: u32,
) -> Result<()> {
    let pose = crate::scene_math::multiply(anchor, basis);
    if kind == crate::track::MapItemKind::HiddenMine as u32 {
        // Scale the posture columns for the visual anchor, then express the
        // absolute visual posture in the target's existing driving basis by
        // removing the kart translation and applying the inverse orientation.
        let mut visual = pose;
        for column in visual[..12].chunks_exact_mut(4) {
            column[..3]
                .iter_mut()
                .for_each(|word| *word = crate::f(*word * 1.5));
        }
        visual[12..15].fill(0.);
        let mut kart_basis = kart_anchor_with(kernel, false)?;
        kart_basis[12..15].fill(0.);
        *affect_basis = Some(crate::scene_math::multiply(
            crate::scene_math::inverse(kart_basis),
            visual,
        ));
    } else if kind != 2 {
        *affect_basis = Some(basis);
    }
    if kind != 1 {
        put_with(
            kernel,
            kart_word::POSITION,
            &[pose[12], pose[14], -pose[13]],
        )?;
        if kind == 2 {
            put_with(
                kernel,
                kart_word::RIGHT,
                &[
                    pose[0], pose[2], -pose[1], -pose[4], -pose[6], pose[5], pose[8], pose[10],
                    -pose[9],
                ],
            )?;
        }
        put_with(kernel, kart_word::VELOCITY, &[0.; 6])?;
    }
    Ok(())
}

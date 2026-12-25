//! Independent, synchronous driving for native callers. Each session owns all
//! mutable physics and route state. A sealed course can be shared across threads.
use std::sync::Arc;

use crate::{
    checkpoint::DrivingCheckpoint,
    dynamic::owned::{CollisionOwner, CollisionTriangle, OwnedCollision},
    kart::{self, substep},
    track, wrong_way, RoadGeometry, World as Road, V,
};

use crate::kart::layout::{kart_word, step_word, Flag, RuntimeField};
use substep::{frame_word, TriangleDescriptor};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug)]
pub struct CourseFrame {
    pub position: V,
    pub forward: V,
    pub up: V,
}

#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub length: f64,
    pub frame_start: usize,
    pub frame_count: usize,
    pub outgoing_start: usize,
    pub outgoing_count: usize,
    pub incoming_start: usize,
    pub incoming_count: usize,
    pub surface: u32,
    pub rail: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub triangles: [[V; 3]; 2],
    pub forward: V,
    pub final_gate: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub section: u32,
    pub gate: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct RoadTriangle {
    pub vertices: [V; 3],
    pub normal: V,
    pub surface: u32,
    pub auxiliary: V,
}

/// A moving road triangle at the current simulation boundary. Use the same
/// surface indices as the immutable course and provide world-space velocity.
#[derive(Clone, Copy, Debug)]
pub struct MovingRoadTriangle {
    pub road: RoadTriangle,
    pub velocity: V,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(u8)]
pub enum ObstaclePress {
    #[default]
    None,
    HardStop,
    Directional,
}

/// An obstacle triangle in the committed collision order for this frame.
#[derive(Clone, Copy, Debug)]
pub struct ObstacleTriangle {
    pub vertices: [V; 3],
    pub normal: V,
    pub velocity: V,
    pub velocity_factor: f64,
    pub press: ObstaclePress,
}

/// The dynamic collision inputs to install at a completed frame boundary.
#[derive(Clone, Copy, Default)]
pub struct DynamicCollision<'a> {
    pub moving_road: &'a [MovingRoadTriangle],
    pub obstacles: &'a [ObstacleTriangle],
}

#[derive(Clone, Default)]
struct SessionCollision {
    geometry: OwnedCollision,
    moving_descriptors: Arc<[TriangleDescriptor]>,
}

impl SessionCollision {
    fn new(input: DynamicCollision<'_>, track: &StaticTrack) -> Result<Self> {
        let static_count = track.triangle_surfaces.len() / 4;
        let surfaces = track.surfaces.len() / 12;
        if input.moving_road.len() > 32_768
            || input.obstacles.len() > 32_768
            || static_count + input.moving_road.len() > 100_000
        {
            return Err("Invalid simulation dynamic collision capacity");
        }
        if input.moving_road.iter().any(|t| {
            t.road.surface as usize >= surfaces
                || !t
                    .road
                    .vertices
                    .iter()
                    .flatten()
                    .chain(&t.road.normal)
                    .chain(&t.road.auxiliary)
                    .chain(&t.velocity)
                    .all(|word| word.is_finite())
        }) || input.obstacles.iter().any(|t| {
            !t.velocity_factor.is_finite()
                || !t
                    .vertices
                    .iter()
                    .flatten()
                    .chain(&t.normal)
                    .chain(&t.velocity)
                    .all(|word| word.is_finite())
        }) {
            return Err("Invalid simulation dynamic collision data");
        }

        let moving_descriptors = input
            .moving_road
            .iter()
            .map(|t| TriangleDescriptor {
                surface: t.road.surface as f64,
                auxiliary: t.road.auxiliary,
            })
            .collect();

        let geometry = OwnedCollision::new(
            input.moving_road.iter().map(|t| CollisionTriangle {
                vertices: t.road.vertices,
                normal: t.road.normal,
                velocity: t.velocity,
                velocity_factor: 0.,
                press_mode: ObstaclePress::None as u8,
            }),
            input.obstacles.iter().map(|t| CollisionTriangle {
                vertices: t.vertices,
                normal: t.normal,
                velocity: t.velocity,
                velocity_factor: t.velocity_factor,
                press_mode: t.press as u8,
            }),
        );

        Ok(Self {
            geometry,
            moving_descriptors,
        })
    }

    fn configure_step(&self, step: &mut substep::Step) {
        let handle = |owner| {
            if self.geometry.count(owner) == 0 {
                -1.
            } else {
                owner as u32 as f64
            }
        };
        step.io[step_word::MOVING_ROAD] = handle(CollisionOwner::MovingRoad);
        step.io[step_word::OBSTACLE_SNAPSHOT] = handle(CollisionOwner::Obstacles);
        step.install_owned_collision(
            Arc::clone(&self.moving_descriptors),
            self.geometry.count(CollisionOwner::Obstacles),
        );
    }

    fn retained_bytes(&self) -> usize {
        self.geometry.retained_bytes() + std::mem::size_of_val(self.moving_descriptors.as_ref())
    }
}

/// Static road behavior used by the shared substep kernel.
#[derive(Clone, Copy, Debug)]
pub struct RoadSurface {
    pub kind: RoadKind,
    pub strength: f64,
    pub forward_only: bool,
    pub valid: bool,
    pub target: V,
    pub drag: f64,
    pub off_course: bool,
}

impl Default for RoadSurface {
    fn default() -> Self {
        Self {
            kind: RoadKind::Ordinary,
            strength: 0.,
            forward_only: false,
            valid: false,
            target: [0.; 3],
            drag: 1.,
            off_course: false,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default)]
pub enum RoadKind {
    #[default]
    Ordinary,
    Reset,
    Booster,
    MagnetRoad,
    HalfWall,
    Acceleration,
    Gravity,
    Force,
    Guide,
    Slip,
    Dirt,
    BoosterCharge,
    Drag,
    Jump,
    Other,
}

pub struct TrackSource<'a> {
    pub triangles: &'a [RoadTriangle],
    pub surfaces: &'a [RoadSurface],
    pub sections: &'a [Section],
    pub frames: &'a [CourseFrame],
    pub gates: &'a [Gate],
    pub edges: &'a [Edge],
    pub start_section: u32,
    pub finish_section: u32,
    pub laps: u32,
}

pub struct StaticTrack {
    road: Arc<RoadGeometry>,
    route: Arc<track::Geometry>,
    triangle_surfaces: Arc<Vec<f64>>,
    surfaces: Arc<Vec<f64>>,
    start_section: u32,
    finish_section: u32,
    laps: u32,
}

impl StaticTrack {
    /// Validate and seal authored geometry once, before sharing the track.
    pub fn new(source: TrackSource<'_>) -> Result<Self> {
        let TrackSource {
            triangles,
            surfaces,
            sections,
            frames,
            gates,
            edges,
            start_section,
            finish_section,
            laps,
        } = source;
        if !(1..=100_000).contains(&triangles.len())
            || !(1..=100_001).contains(&surfaces.len())
            || !(1..=4096).contains(&sections.len())
            || frames.len() > 65_536
            || gates.len() > 32_768
            || edges.len() > 65_536
            || [start_section, finish_section]
                .iter()
                .any(|&id| id as usize >= sections.len())
            || laps == 0
        {
            return Err("Invalid static track dimensions");
        }
        for section in sections {
            if section.rail
                || !section.length.is_finite()
                || section.length < 0.
                || !valid_range(section.frame_start, section.frame_count, frames.len())
                || !valid_range(section.outgoing_start, section.outgoing_count, edges.len())
                || !valid_range(section.incoming_start, section.incoming_count, edges.len())
            {
                return Err("Invalid or unsupported static section");
            }
        }
        if edges.iter().any(|edge| {
            edge.section as usize >= sections.len() || edge.gate as usize >= gates.len()
        }) || triangles
            .iter()
            .any(|triangle| triangle.surface as usize >= surfaces.len())
        {
            return Err("Invalid static track references");
        }
        let mut road = Road::new(triangles.len(), 4);
        let geometry = Arc::get_mut(&mut road.geometry).unwrap();
        for (row, triangle) in geometry.triangles.chunks_exact_mut(12).zip(triangles) {
            row[..9].copy_from_slice(triangle.vertices.as_flattened());
            row[9..].copy_from_slice(&triangle.normal);
        }
        if road.build_index() != 0 {
            return Err("Static collision index rejected");
        }
        let mut route = track::Geometry {
            sections: sections
                .iter()
                .flat_map(|s| {
                    [
                        s.length,
                        s.frame_start as f64,
                        s.frame_count as f64,
                        s.outgoing_start as f64,
                        s.outgoing_count as f64,
                        s.incoming_start as f64,
                        s.incoming_count as f64,
                        s.surface as f64 * 2.,
                    ]
                })
                .collect(),
            frames: frames
                .iter()
                .flat_map(|frame| {
                    [frame.position, frame.forward, frame.up]
                        .into_iter()
                        .flatten()
                })
                .collect(),
            gates: gates
                .iter()
                .flat_map(|gate| {
                    let mut row = [0.; 22];
                    row[..18].copy_from_slice(gate.triangles.as_flattened().as_flattened());
                    row[18..21].copy_from_slice(&gate.forward);
                    row[21] = f64::from(gate.final_gate);
                    row
                })
                .collect(),
            edges: edges
                .iter()
                .flat_map(|edge| [edge.section, edge.gate])
                .collect(),
            prefixes: vec![0.; frames.len()],
            prefix_ready: false,
        };
        if !route
            .frames
            .iter()
            .chain(&route.gates)
            .all(|value| value.is_finite())
            || route.prepare_prefixes() != 0
        {
            return Err("Invalid static route geometry");
        }
        let triangle_surfaces = triangles
            .iter()
            .flat_map(|t| {
                [
                    t.surface as f64,
                    t.auxiliary[0],
                    t.auxiliary[1],
                    t.auxiliary[2],
                ]
            })
            .collect::<Vec<_>>();
        let surfaces = surfaces
            .iter()
            .flat_map(|s| {
                [
                    s.kind as u8 as f64,
                    s.strength,
                    0.,
                    0.,
                    f64::from(s.forward_only),
                    f64::from(s.valid),
                    s.target[0],
                    s.target[1],
                    s.target[2],
                    s.drag,
                    f64::from(s.off_course),
                    0.,
                ]
            })
            .collect::<Vec<_>>();
        if !triangle_surfaces
            .iter()
            .chain(&surfaces)
            .all(|value| value.is_finite())
        {
            return Err("Invalid road surface data");
        }
        Ok(Self {
            road: road.geometry,
            route: Arc::new(route),
            triangle_surfaces: Arc::new(triangle_surfaces),
            surfaces: Arc::new(surfaces),
            start_section,
            finish_section,
            laps,
        })
    }
}

fn valid_range(start: usize, count: usize, length: usize) -> bool {
    start <= length && count <= length - start
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ControlInput {
    pub throttle: f64,
    pub reverse: f64,
    pub steering: f64,
    pub raw_steering: f64,
    pub invert_steering: bool,
    pub drift_pressed: bool,
    pub use_booster: bool,
    pub small_boost_pressed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepConfig {
    pub maximum_elapsed_ms: u32,
    pub wheel_position: f64,
    pub collision_scale: V,
    pub spring: f64,
    pub compression_damping: f64,
    pub rebound_damping: f64,
}

impl Default for StepConfig {
    fn default() -> Self {
        Self {
            maximum_elapsed_ms: 100,
            wheel_position: 0.5,
            collision_scale: [1.; 3],
            spring: 1200.,
            compression_damping: 100.,
            rebound_damping: 50.,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub position: V,
    pub right: V,
    pub forward: V,
    pub up: V,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            position: [0., 1., 0.],
            right: [1., 0., 0.],
            forward: [0., 0., 1.],
            up: [0., 1., 0.],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleSetup {
    pub mass: f64,
    pub half_width: f64,
    pub half_length: f64,
    pub forward_acceleration: f64,
    pub drag: f64,
    pub gravity: V,
    pub booster_slots: u8,
}

impl Default for VehicleSetup {
    fn default() -> Self {
        Self {
            mass: 100.,
            half_width: 0.7,
            half_length: 1.4,
            forward_acceleration: 6000.,
            drag: 0.5,
            gravity: [0., -9.8, 0.],
            booster_slots: 2,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct WheelTelemetry {
    pub grounded: bool,
    pub compression: f64,
    pub compression_change: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrongWay {
    Clear,
    Warning,
    Sustained,
}

#[derive(Clone, Copy, Debug)]
pub struct RouteProgress {
    pub section: u32,
    pub lap: u32,
    pub local_distance: f64,
    pub completed_distance: f64,
    pub continuous_distance: f64,
    pub finished: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResetRequests {
    pub automatic: bool,
    pub rail: bool,
    pub wrong_way: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct SimTelemetry {
    pub pose: Pose,
    pub world_velocity: V,
    /// Right, up and forward components in the kart basis.
    pub local_velocity: V,
    pub angular_velocity: V,
    pub wheels: [WheelTelemetry; 4],
    pub wall_contact: bool,
    pub off_course: bool,
    pub drift_phase: u32,
    pub drift_active: bool,
    pub short_boost_window: bool,
    pub short_boost_gauge: f64,
    pub pending_gauge: f64,
    pub committed_gauge: f64,
    pub boost_inventory: u32,
    pub route: RouteProgress,
    pub wrong_way: WrongWay,
    pub reset_requested: bool,
    pub reset_requests: ResetRequests,
}

/// A checkpoint can be restored by any session using the same track, vehicle
/// and step configuration. It retains the typed state and shared track handle.
#[derive(Clone)]
pub struct SimSnapshot {
    track: Arc<StaticTrack>,
    configuration: SessionConfig,
    state: DrivingCheckpoint,
    frame: FrameState,
    collision: SessionCollision,
}

impl SimSnapshot {
    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>() - std::mem::size_of_val(&self.state)
            + self.state.retained_bytes()
            + self.collision.retained_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SessionConfig {
    step: StepConfig,
    vehicle: VehicleSetup,
}

impl SessionConfig {
    fn matches(self, other: Self) -> bool {
        let Self { step, vehicle } = self;
        let fields = |step: StepConfig, vehicle: VehicleSetup| {
            [
                step.wheel_position,
                step.spring,
                step.compression_damping,
                step.rebound_damping,
                vehicle.mass,
                vehicle.half_width,
                vehicle.half_length,
                vehicle.forward_acceleration,
                vehicle.drag,
            ]
            .into_iter()
            .chain(step.collision_scale)
            .chain(vehicle.gravity)
            .map(f64::to_bits)
        };
        step.maximum_elapsed_ms == other.step.maximum_elapsed_ms
            && vehicle.booster_slots == other.vehicle.booster_slots
            && fields(step, vehicle).eq(fields(other.step, other.vehicle))
    }
}

#[derive(Clone)]
struct FrameState {
    packet: [f64; frame_word::HEADER_WORDS],
    previous: V,
    drift_held: bool,
    wrong_way: wrong_way::WrongWay,
}

/// An owned simulation using the production vehicle, road and route kernels.
/// Courses provide shared static collision. Each session owns the dynamic
/// collision rows submitted by its caller and advances the same substep solver.
pub struct SimSession {
    track: Arc<StaticTrack>,
    config: SessionConfig,
    kart: kart::Kart,
    step: substep::Step,
    route: track::World,
    road: Road,
    frame: FrameState,
    collision: SessionCollision,
}

impl SimSession {
    pub fn new(
        track: Arc<StaticTrack>,
        vehicle: VehicleSetup,
        step: StepConfig,
        pose: Pose,
        time_ms: u32,
    ) -> Result<Self> {
        let config = SessionConfig { step, vehicle };
        let (kart, mut physics_step, frame) = initialize(config, pose, time_ms)?;
        let road = Road::with_geometry(Arc::clone(&track.road), 4, true);
        let mut route = track::World::with_geometry(Arc::clone(&track.route), &[], 0);
        route.configure_course(
            track.start_section,
            track.finish_section,
            track.laps,
            pose.position,
        );
        physics_step.configure(
            (track.triangle_surfaces.len() / 4) as u32,
            (track.surfaces.len() / 12) as u32,
            0,
        );
        physics_step.triangles = Arc::clone(&track.triangle_surfaces);
        physics_step.roads = Arc::clone(&track.surfaces);
        physics_step.io[step_word::STATIC_TRIANGLE_COUNT] =
            (track.triangle_surfaces.len() / 4) as f64;
        Ok(Self {
            track,
            config,
            kart,
            step: physics_step,
            route,
            road,
            frame,
            collision: SessionCollision::default(),
        })
    }

    pub fn reset(&mut self, pose: Pose, time_ms: u32) -> Result<()> {
        let next = Self::new(
            Arc::clone(&self.track),
            self.config.vehicle,
            self.config.step,
            pose,
            time_ms,
        )?;
        *self = next;
        Ok(())
    }

    /// Replace the moving-road and obstacle collision snapshots for the next
    /// frame. Arrays are ordered as authored. Validation precedes all writes.
    pub fn set_dynamic_collision(&mut self, input: DynamicCollision<'_>) -> Result<()> {
        substep::practice::completed_frame(&self.step)?;
        let next = SessionCollision::new(input, &self.track)?;
        next.configure_step(&mut self.step);
        self.collision = next;
        Ok(())
    }

    pub fn capture(&self) -> Result<SimSnapshot> {
        Ok(SimSnapshot {
            track: Arc::clone(&self.track),
            configuration: self.config,
            state: DrivingCheckpoint::capture_owned(&self.kart, &self.step, &self.route, 0)?,
            frame: self.frame.clone(),
            collision: self.collision.clone(),
        })
    }

    pub fn restore(&mut self, snapshot: &SimSnapshot) -> Result<()> {
        if !Arc::ptr_eq(&self.track, &snapshot.track)
            || !self.config.matches(snapshot.configuration)
        {
            return Err("Incompatible simulation snapshot configuration");
        }
        snapshot.state.validate_owned(
            &self.step,
            &self.route,
            snapshot
                .collision
                .geometry
                .count(CollisionOwner::MovingRoad),
            snapshot.collision.geometry.count(CollisionOwner::Obstacles),
        )?;
        self.restore_validated(snapshot);
        Ok(())
    }

    fn restore_validated(&mut self, snapshot: &SimSnapshot) {
        self.collision = snapshot.collision.clone();
        self.collision.configure_step(&mut self.step);
        snapshot
            .state
            .restore(&mut self.kart, &mut self.step, &mut self.route);
        self.frame = snapshot.frame.clone();
    }

    /// Advance one accepted outer frame with the same two-millisecond substeps
    /// and f64/f32 rounding as production. Times use the u32 clock.
    pub fn advance(&mut self, time_ms: u32, input: ControlInput) -> Result<SimTelemetry> {
        if ![
            input.throttle,
            input.reverse,
            input.steering,
            input.raw_steering,
        ]
        .iter()
        .all(|n| n.is_finite())
        {
            return Err("Invalid simulation control input");
        }
        self.advance_frame(time_ms, input)?;
        Ok(self.telemetry())
    }

    /// Advance the outer frame clock by one two-millisecond physics slice.
    pub fn step(&mut self, input: ControlInput) -> Result<SimTelemetry> {
        let last = self.frame.packet[frame_word::TIME] as u32;
        let time = last.checked_add(2).ok_or("Simulation clock exhausted")?;
        self.advance(time, input)
    }

    fn advance_frame(&mut self, time_ms: u32, input: ControlInput) -> Result<()> {
        let previous = self.frame.previous;
        let packet = &mut self.frame.packet;
        packet[frame_word::TIME] = time_ms as f64;
        packet[frame_word::THROTTLE..frame_word::COLLISION_X].copy_from_slice(&[
            input.throttle,
            input.reverse,
            input.steering,
            input.raw_steering,
            f64::from(input.invert_steering),
        ]);
        if input.drift_pressed != self.frame.drift_held {
            self.kart
                .set_drift_pressed(input.drift_pressed, input.raw_steering);
            self.frame.drift_held = input.drift_pressed;
        }
        if input.small_boost_pressed {
            self.kart.set_forward_pressed(true);
        }
        if input.use_booster {
            self.step.io[step_word::SEAMLESS_BOOST_REQUEST] = 1.;
        }
        substep::outer_frame::validate(packet)?;
        let mut environment = SessionEnvironment {
            road: &mut self.road,
            route: &mut self.route,
            collision: &mut self.collision.geometry,
        };
        let result = substep::outer_frame::advance_in(
            &mut self.step,
            &mut self.kart,
            &mut environment,
            packet,
            |_| Ok(()),
        )?;
        packet.copy_from_slice(&result.header);
        let position = crate::v(&self.kart.values, kart_word::POSITION);
        self.route.advance_owned(previous, position)?;
        self.frame.previous = position;
        let wrong = self.route.with_direction_frames(0, |frames| {
            wrong_way::opposing(
                frames,
                crate::v(&self.kart.values, kart_word::FORWARD),
                crate::v(&self.kart.values, kart_word::VELOCITY),
            )
        })?;
        self.frame.wrong_way.update(wrong, time_ms);
        Ok(())
    }

    pub fn telemetry(&self) -> SimTelemetry {
        let a = &self.kart.values;
        let route = self.route.actor_progress(0);
        let wrong_way = match self.frame.wrong_way.state {
            0 => WrongWay::Clear,
            1 => WrongWay::Warning,
            _ => WrongWay::Sustained,
        };
        let reset_requests = ResetRequests {
            automatic: self.kart.flags[Flag::AutomaticResetRequest as usize] != 0,
            rail: self.kart.flags[Flag::RailResetRequest as usize] != 0,
            wrong_way: wrong_way == WrongWay::Sustained,
        };
        SimTelemetry {
            pose: Pose {
                position: crate::v(a, kart_word::POSITION),
                right: crate::v(a, kart_word::RIGHT),
                forward: crate::v(a, kart_word::FORWARD),
                up: crate::v(a, kart_word::UP),
            },
            world_velocity: crate::v(a, kart_word::VELOCITY),
            local_velocity: [
                a[RuntimeField::LocalRightSpeed.word()],
                a[RuntimeField::LocalUpSpeed.word()],
                a[RuntimeField::LocalForwardSpeed.word()],
            ],
            angular_velocity: crate::v(a, kart_word::ANGULAR),
            wheels: std::array::from_fn(|wheel| WheelTelemetry {
                grounded: a[kart_word::HIT + wheel] != 0.,
                compression: a[kart_word::COMPRESSION + wheel],
                compression_change: a[kart_word::CHANGE + wheel],
            }),
            wall_contact: self.kart.flags[Flag::CollisionMotionHit as usize] != 0
                || self.step.io[step_word::OBSTACLE_RESPONSE_HIT] != 0.,
            off_course: self.step.io[step_word::OFF_COURSE_CONTACT] != 0.
                || a[kart_word::POSITION_Y] < -5.,
            drift_phase: self.kart.flags[Flag::TriggerPhase as usize] as u32,
            drift_active: self.kart.flags[Flag::ActiveDrift as usize] != 0,
            short_boost_window: a[RuntimeField::DriftLifecycleB50.word()] > 0.,
            short_boost_gauge: a[RuntimeField::InstantGauge.word()],
            pending_gauge: a[RuntimeField::PendingGauge.word()],
            committed_gauge: a[RuntimeField::CommittedGauge.word()],
            boost_inventory: a[kart_word::NITRO_COUNT] as u32,
            route: RouteProgress {
                section: route.section() as u32,
                lap: route.lap() as u32,
                local_distance: route.local_distance(),
                completed_distance: route.completed_distance(),
                continuous_distance: route.continuous_distance(),
                finished: route.lap() > self.track.laps as f64,
            },
            wrong_way,
            reset_requested: reset_requests.automatic
                || reset_requests.rail
                || reset_requests.wrong_way,
            reset_requests,
        }
    }
}

fn initialize(
    config: SessionConfig,
    pose: Pose,
    time_ms: u32,
) -> Result<(kart::Kart, substep::Step, FrameState)> {
    let SessionConfig { step, vehicle } = config;
    if !(1..=3).contains(&vehicle.booster_slots)
        || !(1..=1000).contains(&step.maximum_elapsed_ms)
        || ![
            vehicle.mass,
            vehicle.half_width,
            vehicle.half_length,
            step.wheel_position,
        ]
        .into_iter()
        .chain(step.collision_scale)
        .all(|n| n.is_finite() && n > 0.)
        || ![
            vehicle.forward_acceleration,
            vehicle.drag,
            step.spring,
            step.compression_damping,
            step.rebound_damping,
        ]
        .into_iter()
        .chain(vehicle.gravity)
        .chain(pose.position)
        .chain(pose.right)
        .chain(pose.forward)
        .chain(pose.up)
        .all(|n| n.is_finite())
    {
        return Err("Invalid simulation setup");
    }
    let mut kart = kart::fresh_kart();
    let a = &mut kart.values;
    a[kart_word::POSITION..kart_word::VELOCITY].copy_from_slice(&pose.position);
    a[kart_word::RIGHT..kart_word::FORWARD].copy_from_slice(&pose.right);
    a[kart_word::FORWARD..kart_word::UP].copy_from_slice(&pose.forward);
    a[kart_word::UP..kart_word::UP + 3].copy_from_slice(&pose.up);
    a[kart_word::GRAVITY..kart_word::STAGED_FORCE].copy_from_slice(&vehicle.gravity);
    a[kart_word::CLOCK_MS] = time_ms as f64;
    a[kart_word::SPEED_SLOTS..kart_word::SLOT_DISABLED].fill(-1.);
    a[kart_word::MASS..kart_word::SUSPENSION_SPRING].copy_from_slice(&[
        vehicle.mass,
        vehicle.half_width,
        vehicle.half_length,
    ]);
    a[kart_word::AIR_FRICTION] = 0.5;
    a[kart_word::START_FORWARD_ACCEL_SPEED] = vehicle.forward_acceleration;
    a[kart_word::BOOST_ACCEL_FACTOR] = 1.5;
    a[kart_word::BACKWARD_ACCEL] = vehicle.forward_acceleration;
    a[kart_word::GRIP_BRAKE] = 4000.;
    a[kart_word::SLIP_BRAKE] = 2000.;
    a[kart_word::MAX_STEER_DEG..kart_word::DRIFT_TRIG_FACTOR].copy_from_slice(&[25., 1., 1., 1.]);
    a[kart_word::DRIFT_TRIG_FACTOR..kart_word::DRIFT_MAX_GAUGE]
        .copy_from_slice(&[1., 0.2, 0.5, 0.2, 0.2, 1.]);
    a[kart_word::DRIFT_MAX_GAUGE] = 3750.;
    a[kart_word::SPEED_SLOT_COUNT] = f64::from(vehicle.booster_slots);
    a[kart_word::NORMAL_BOOSTER_TIME] = 3000.;
    a[kart_word::START_BOOSTER_TIME_SPEED] = 3000.;
    a[kart_word::CLASSIC_PHYSICS] = 1.;
    a[kart_word::MAX_ELAPSED_MS] = step.maximum_elapsed_ms as f64;
    for field in [
        RuntimeField::DriveScale,
        RuntimeField::SteeringExponentialScale,
        RuntimeField::DragScale,
        RuntimeField::GravityDivisor,
        RuntimeField::CatchupDragScale,
        RuntimeField::CatchupSteeringScale,
        RuntimeField::DraftAccelerationScale,
        RuntimeField::ChargerDurationScale,
    ] {
        a[field.word()] = 1.;
    }
    a[RuntimeField::LiveForwardAccel.word()] = vehicle.forward_acceleration;
    a[RuntimeField::LiveDragFactor.word()] = vehicle.drag;
    a[RuntimeField::MassGravityForce.word()] = crate::f(-vehicle.mass * vehicle.gravity[1]);
    let mut physics_step = substep::fresh_step();
    physics_step.io[step_word::OBSTACLE_SNAPSHOT..step_word::OBSTACLE_WHEEL_HIT].fill(-1.);
    physics_step.io[step_word::RAIL_WHEEL_TRIANGLE] = -1.;
    let mut packet = [0.; frame_word::HEADER_WORDS];
    packet[frame_word::TIME] = time_ms as f64;
    packet[frame_word::COLLISION_X..frame_word::WHEEL_POSITION]
        .copy_from_slice(&step.collision_scale);
    packet[frame_word::WHEEL_POSITION] = step.wheel_position;
    packet[frame_word::SUSPENSION_SPRING..frame_word::BOOSTER_HELD].copy_from_slice(&[
        step.spring,
        step.compression_damping,
        step.rebound_damping,
    ]);
    packet[frame_word::VISUAL_X..frame_word::HAS_TRANSITION_ANCHOR].fill(1.);
    packet[frame_word::PRIMARY_SCALE..frame_word::SCALE_RESET_PENDING].fill(1.);
    let frame = FrameState {
        packet,
        previous: pose.position,
        drift_held: false,
        wrong_way: Default::default(),
    };
    Ok((kart, physics_step, frame))
}

struct SessionEnvironment<'a> {
    road: &'a mut Road,
    route: &'a mut track::World,
    collision: &'a mut OwnedCollision,
}

impl substep::environment::StepEnvironment for SessionEnvironment<'_> {
    fn static_ray(
        &mut self,
        origin: V,
        direction: V,
        walls: bool,
    ) -> std::result::Result<Option<(usize, f64, V)>, i32> {
        self.road.simulation_ray(origin, direction, walls)
    }

    fn static_normals(
        &mut self,
        values: &[f64],
        output: &mut [V],
    ) -> std::result::Result<usize, i32> {
        self.road.simulation_normals(values, output)
    }

    fn dynamic_ray(
        &mut self,
        handle: u32,
        origin: V,
        direction: V,
        walls: bool,
        latest_tie: bool,
    ) -> std::result::Result<Option<(usize, f64, V, V)>, i32> {
        self.collision
            .ray(handle, origin, direction, walls, latest_tie)
    }
    fn dynamic_normals(
        &mut self,
        handle: u32,
        query: &[f64],
        output: &mut [V],
    ) -> std::result::Result<usize, i32> {
        self.collision.normals(handle, query, output)
    }
    fn contact_records(
        &mut self,
        handle: u32,
        query: &[f64],
        output: &mut [[f64; 8]],
    ) -> std::result::Result<usize, i32> {
        self.collision.contact_records(handle, query, output)
    }

    fn route_query(
        &mut self,
        operation: u32,
        actor: u32,
        input: &[f64],
    ) -> std::result::Result<[f64; 23], i32> {
        self.route.simulation_query(operation, actor, input)
    }

    fn route_rail(&mut self, section: usize) -> bool {
        self.route.simulation_rail(section)
    }

    fn event(&mut self, id: u32, values: &[f64], time: f64, duration: f64, present: f64) -> i32 {
        self.route
            .simulation_event(id, values, time, duration, present)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Arc<StaticTrack> {
        track_with_surface(RoadSurface::default())
    }

    fn track_with_surface(surface: RoadSurface) -> Arc<StaticTrack> {
        let triangles = [RoadTriangle {
            vertices: [[-100., 0., -100.], [0., 0., 100.], [100., 0., -100.]],
            normal: [0., 1., 0.],
            surface: 0,
            auxiliary: [0., 1., 0.],
        }];
        let straight = CourseFrame {
            position: [0.; 3],
            forward: [0., 0., 1.],
            up: [0., 1., 0.],
        };
        let turn = CourseFrame {
            position: [0., 0., 4.],
            forward: [1., 0., 1.],
            ..straight
        };
        let exit = CourseFrame {
            position: [12., 0., 18.],
            forward: [1., 0., 1.],
            ..straight
        };
        let sections = [Section {
            length: 22.,
            frame_start: 0,
            frame_count: 3,
            incoming_start: 0,
            incoming_count: 0,
            outgoing_start: 0,
            outgoing_count: 0,
            surface: 0,
            rail: false,
        }];
        Arc::new(
            StaticTrack::new(TrackSource {
                triangles: &triangles,
                surfaces: &[surface],
                sections: &sections,
                frames: &[straight, turn, exit],
                gates: &[],
                edges: &[],
                start_section: 0,
                finish_section: 0,
                laps: 3,
            })
            .unwrap(),
        )
    }

    fn session(track: &Arc<StaticTrack>) -> SimSession {
        SimSession::new(
            Arc::clone(track),
            VehicleSetup::default(),
            StepConfig::default(),
            Pose {
                position: [0., 0.5, 2.5],
                ..Pose::default()
            },
            1000,
        )
        .unwrap()
    }

    #[test]
    fn track_sweep_road_consumers_react_to_ground_contact() {
        for (kind, state, slip_drag, drag) in [
            (RoadKind::Ordinary, 0., 0., 1.),
            (RoadKind::Booster, 13., 0., 1.),
            (RoadKind::Force, 14., 0., 1.),
            (RoadKind::Guide, 15., 0., 1.),
            (RoadKind::Gravity, 16., 0., 1.),
            (RoadKind::Slip, 0., 2., 1.),
            (RoadKind::Dirt, 0., 1., 1.),
            (RoadKind::BoosterCharge, 0., 0., 1.),
            (RoadKind::Drag, 0., 0., 2.5),
        ] {
            let track = track_with_surface(RoadSurface {
                kind,
                strength: match kind {
                    RoadKind::Booster => 3_000.,
                    RoadKind::Force => 12.,
                    _ => 1.,
                },
                valid: true,
                target: [5., 0., 12.],
                drag,
                ..RoadSurface::default()
            });
            let mut race = session(&track);
            let mut touched = false;
            let mut response = false;
            for _ in 0..180 {
                let frame = race
                    .step(ControlInput {
                        throttle: 1.,
                        ..Default::default()
                    })
                    .unwrap();
                touched |= frame.wheels.iter().any(|wheel| wheel.grounded);
                response |= if matches!(kind, RoadKind::BoosterCharge) {
                    frame.committed_gauge > 0.
                } else {
                    touched
                        && race.kart.values[RuntimeField::PhysicsState.word()] == state
                        && race.kart.values[kart_word::SLIP_MODE_DRAG] == slip_drag
                        && race.kart.values[kart_word::SURFACE_DRAG] == drag
                };
            }
            assert!(touched && response, "{kind:?} did not dispatch on contact");
        }
    }

    #[test]
    fn track_sweep_moving_platform_owns_contact_above_static_road() {
        let track = track();
        let mut race = session(&track);
        race.set_dynamic_collision(DynamicCollision {
            moving_road: &[moving_triangle(0)],
            obstacles: &[],
        })
        .unwrap();
        let mut hit = false;
        for _ in 0..180 {
            let frame = race.step(ControlInput::default()).unwrap();
            hit |= frame.wheels.iter().any(|wheel| wheel.grounded)
                && race.step.io[step_word::PRIMARY_WHEEL_TRIANGLE]
                    >= race.step.io[step_word::STATIC_TRIANGLE_COUNT];
        }
        assert!(hit, "the kart never selected the moving road triangle");
    }

    fn controls(lane: usize, tick: usize) -> ControlInput {
        let steer = ((tick % 7) as f64 - 3.) * (lane as f64 + 1.) / 12.;
        ControlInput {
            throttle: 1.,
            steering: steer,
            raw_steering: steer,
            ..Default::default()
        }
    }

    fn fingerprint(session: &SimSession) -> Vec<u64> {
        let mut bits = substep::test_state_bits(&session.step, &session.kart);
        bits.extend(
            session
                .route
                .positions
                .iter()
                .chain(session.route.test_io_words())
                .chain(&session.route.actor_progress(0).into_wire())
                .chain(&session.frame.packet)
                .chain(&session.frame.previous)
                .map(|value| value.to_bits()),
        );
        bits.extend(session.frame.wrong_way.test_bits());
        bits.push(u64::from(session.frame.drift_held));
        bits
    }

    fn drive(track: &Arc<StaticTrack>, lane: usize) -> Vec<u64> {
        let mut session = session(track);
        for tick in 1..=48 {
            session
                .advance(1000 + 8 * tick as u32, controls(lane, tick))
                .unwrap();
        }
        assert!(session
            .telemetry()
            .pose
            .position
            .iter()
            .all(|v| v.is_finite()));
        fingerprint(&session)
    }

    fn legacy(session: SimSession, lane: usize) -> Vec<u64> {
        let track = &session.track;
        let run = || {
            if !session.collision.moving_descriptors.is_empty()
                || session.collision.geometry.count(CollisionOwner::Obstacles) != 0
            {
                session.collision.geometry.install_legacy_test();
            }
            crate::WORLD.with(|owner| {
                *owner.borrow_mut() = Some(Road::with_geometry(Arc::clone(&track.road), 4, true))
            });
            session.route.test_install_legacy();
            substep::test_install_legacy(&session.step, &session.kart);
            let mut packet = session.frame.packet;
            let mut previous = session.frame.previous;
            for tick in 1..=48 {
                let input = controls(lane, tick);
                packet[frame_word::TIME] = (1000 + 8 * tick as u32) as f64;
                packet[frame_word::THROTTLE] = input.throttle;
                packet[frame_word::STEERING] = input.steering;
                packet[frame_word::RAW_STEERING] = input.raw_steering;
                let frame = substep::outer_frame::advance(&packet).unwrap();
                packet.copy_from_slice(&frame[..frame_word::HEADER_WORDS]);
                let current = crate::kart::KART
                    .with(|kart| crate::v(&kart.borrow().values, kart_word::POSITION));
                track::test_legacy_segment(previous, current);
                previous = current;
            }
            let mut bits = substep::test_legacy_bits();
            track::test_append_legacy_bits(&mut bits);
            bits.extend(packet.iter().chain(&previous).map(|value| value.to_bits()));
            bits
        };
        #[cfg(feature = "app-world")]
        return crate::app_runtime::in_world(&mut bevy_ecs::world::World::new(), run);
        #[cfg(not(feature = "app-world"))]
        run()
    }

    #[test]
    fn shared_static_track_produces_identical_bits_in_parallel_and_compatibility_adapter() {
        let track = track();
        let reference: Vec<_> = (0..4).map(|lane| drive(&track, lane)).collect();
        assert_ne!(
            reference[0], reference[1],
            "distinct input histories must diverge"
        );
        let start = std::sync::Barrier::new(reference.len());
        std::thread::scope(|scope| {
            let jobs: Vec<_> = reference
                .iter()
                .enumerate()
                .map(|(lane, expected)| {
                    let track = Arc::clone(&track);
                    let start = &start;
                    scope.spawn(move || {
                        start.wait();
                        let parallel = drive(&track, lane);
                        assert_eq!(&parallel, expected);
                        let compatible = legacy(session(&track), lane);
                        assert_eq!(&parallel[..compatible.len()], compatible);
                    })
                })
                .collect();
            for job in jobs {
                job.join().unwrap();
            }
        });
    }

    #[test]
    fn restore_replays_a_branch_bitwise_and_rejects_foreign_configuration() {
        let track = track();
        let mut session = session(&track);
        for tick in 1..=12 {
            session
                .advance(
                    1000 + tick * 8,
                    ControlInput {
                        throttle: 1.,
                        steering: 0.5,
                        raw_steering: 0.5,
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let corner = session.capture().unwrap();
        let before = fingerprint(&session);
        let branch = |session: &mut SimSession, lane| {
            for tick in 13..=48 {
                session
                    .advance(1000 + tick as u32 * 8, controls(lane, tick))
                    .unwrap();
            }
            fingerprint(session)
        };
        let a = branch(&mut session, 0);
        session.restore(&corner).unwrap();
        assert_eq!(fingerprint(&session), before);
        let b = branch(&mut session, 2);
        assert_ne!(a, b);
        session.restore(&corner).unwrap();
        assert_eq!(branch(&mut session, 0), a);
        let foreign = super::tests::track();
        let mut other = super::tests::session(&foreign);
        let untouched = fingerprint(&other);
        assert!(other.restore(&corner).is_err());
        assert_eq!(fingerprint(&other), untouched);
        let mut sibling = super::tests::session(&track);
        sibling.restore(&corner).unwrap();
        assert_eq!(branch(&mut sibling, 0), a);
    }

    fn moving_triangle(lane: usize) -> MovingRoadTriangle {
        let y = 0.125 + lane as f64 * 0.03125;
        MovingRoadTriangle {
            road: RoadTriangle {
                vertices: [[-100., y, -100.], [0., y, 100.], [100., y, -100.]],
                normal: [0., 1., 0.],
                surface: 0,
                auxiliary: [-0., 1., 0.],
            },
            velocity: [0.125 + lane as f64 * 0.0625, 0., 0.],
        }
    }

    fn obstacle_triangle() -> ObstacleTriangle {
        ObstacleTriangle {
            vertices: [[-10., -2., 2.9], [10., -2., 2.9], [0., 5., 2.9]],
            normal: [0., 0., -1.],
            velocity: [0.125, 0., -1.],
            velocity_factor: 1.,
            press: ObstaclePress::None,
        }
    }

    fn dynamic_session(track: &Arc<StaticTrack>, lane: usize) -> SimSession {
        let mut instance = session(track);
        instance
            .set_dynamic_collision(DynamicCollision {
                moving_road: &[moving_triangle(lane)],
                obstacles: &[obstacle_triangle()],
            })
            .unwrap();
        assert!(Arc::ptr_eq(
            &track.triangle_surfaces,
            &instance.step.triangles
        ));
        instance
    }

    fn advance_lane(session: &mut SimSession, lane: usize, ticks: std::ops::RangeInclusive<usize>) {
        for tick in ticks {
            session
                .advance(1000 + 8 * tick as u32, controls(lane, tick))
                .unwrap();
        }
    }

    fn dynamic_bits(instance: &SimSession) -> Vec<u64> {
        let mut bits = fingerprint(instance);
        instance.collision.geometry.append_test_bits(&mut bits);
        bits.extend(
            instance
                .collision
                .moving_descriptors
                .iter()
                .flat_map(|row| row.wire())
                .map(f64::to_bits),
        );
        bits
    }

    #[test]
    fn dynamic_collision_uses_legacy_order_and_isolated_parallel_state() {
        let track = track();
        let serial: Vec<_> = (0..4)
            .map(|lane| {
                let mut instance = dynamic_session(&track, lane);
                advance_lane(&mut instance, lane, 1..=48);
                (fingerprint(&instance), dynamic_bits(&instance))
            })
            .collect();
        let barrier = std::sync::Barrier::new(serial.len());
        std::thread::scope(|scope| {
            let jobs: Vec<_> = serial
                .iter()
                .enumerate()
                .map(|(lane, (expected, expected_dynamic))| {
                    let track = &track;
                    let barrier = &barrier;
                    scope.spawn(move || {
                        let mut instance = dynamic_session(track, lane);
                        barrier.wait();
                        advance_lane(&mut instance, lane, 1..=48);
                        assert_eq!(&dynamic_bits(&instance), expected_dynamic);
                        let compatible = legacy(dynamic_session(track, lane), lane);
                        assert_eq!(&expected[..compatible.len()], compatible);
                    })
                })
                .collect();
            for job in jobs {
                job.join().unwrap();
            }
        });
    }

    #[test]
    fn dynamic_restore_replays_collisions_across_capacity_changes() {
        let track = track();
        let mut instance = dynamic_session(&track, 0);
        advance_lane(&mut instance, 0, 1..=4);
        let moving_id = instance.step.io[step_word::STATIC_TRIANGLE_COUNT];
        assert_eq!(
            instance.step.io[step_word::PRIMARY_WHEEL_TRIANGLE],
            moving_id
        );
        assert!(instance.collision.geometry.test_used_obstacles());

        let snapshot = instance.capture().unwrap();
        let before = dynamic_bits(&instance);
        let mut invalid = moving_triangle(0);
        invalid.road.auxiliary[1] = f64::NAN;
        assert!(instance
            .set_dynamic_collision(DynamicCollision {
                moving_road: &[invalid],
                obstacles: &[],
            })
            .is_err());
        assert_eq!(dynamic_bits(&instance), before);

        advance_lane(&mut instance, 0, 5..=32);
        let original = dynamic_bits(&instance);
        instance
            .set_dynamic_collision(DynamicCollision::default())
            .unwrap();
        assert_eq!(instance.step.io[step_word::PRIMARY_WHEEL_TRIANGLE], -1.);
        advance_lane(&mut instance, 2, 33..=40);
        assert_ne!(dynamic_bits(&instance), original);
        instance.restore(&snapshot).unwrap();
        assert_eq!(dynamic_bits(&instance), before);
        advance_lane(&mut instance, 0, 5..=32);
        assert_eq!(dynamic_bits(&instance), original);

        let mut sibling = session(&track);
        sibling.restore(&snapshot).unwrap();
        assert_eq!(dynamic_bits(&sibling), before);
        advance_lane(&mut sibling, 0, 5..=32);
        assert_eq!(dynamic_bits(&sibling), original);
    }
}

//! Physics ABI 3. One vehicle per instance, fixed storage, no external callbacks.
//! All orchestration and numerical kernels share these slots; there is no per-kernel
//! body/runtime serialization. Offsets are checked by the facade at admission.
#[cfg(not(feature = "app-world"))]
use super::OwnerCell;
use super::{cross, f, sub, v, V};
mod boost_and_gauge;
mod commands;
pub(crate) mod drift_infinite;
mod dynamics;
pub(crate) mod layout;
use layout::{kart_word, mode_word, step_word, Flag, RuntimeField};
#[cfg(test)]
mod capability_tests;
#[cfg(feature = "test-fixtures")]
mod driving_probe;
mod rail_and_ground;
#[cfg(feature = "app-world")]
pub(crate) mod read;
#[cfg(feature = "app-world")]
pub(crate) mod storage;
pub(crate) mod substep;
#[cfg(test)]
mod tests;

pub const LEN: usize = 512;
pub const RUNTIME_LEN: usize = 94;
pub const FLAG_LEN: usize = 36;
const FORCE: usize = kart_word::FORCE;
const TORQUE: usize = kart_word::TORQUE;
const GRAVITY: usize = kart_word::GRAVITY;
const STAGED_FORCE: usize = kart_word::STAGED_FORCE;
const STAGED_TORQUE: usize = kart_word::STAGED_TORQUE;
const EXTRA: usize = kart_word::EXTRA;
const SPECIAL: usize = kart_word::SPECIAL;
const SURFACE: usize = kart_word::SURFACE;
const AVERAGE: usize = kart_word::AVERAGE;
const NORMALS: usize = kart_word::NORMALS;
const COMPRESSION: usize = kart_word::COMPRESSION;
const CHANGE: usize = kart_word::CHANGE;
const HIT: usize = kart_word::HIT;
const GROUNDED: usize = kart_word::GROUNDED;
const C: usize = 256;
const NORMAL: usize = kart_word::NORMAL;
const VELOCITY: usize = kart_word::VELOCITY;
const ANGULAR: usize = kart_word::ANGULAR;
const RIGHT: usize = kart_word::RIGHT;
const FORWARD: usize = kart_word::FORWARD;
const UP: usize = kart_word::UP;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoosterHudEvent {
    pub sequence: u32,
    pub at_ms: u32,
    /// None is the mode-0 cancellation edge.
    pub duration_ms: Option<u32>,
}

#[derive(Clone)]
pub struct Kart {
    pub(crate) values: [f64; LEN],
    pub(crate) flags: [u8; FLAG_LEN],
    special_queries: [f64; 150],
    special_hits: [f64; 100],
    // Same-world mode policy state. Kept outside ABI3 values/scratch so wheel
    // queries (456..495) and public512 snapshot layout remain unchanged.
    mode: [f64; 64],
    drift_infinite: Option<drift_infinite::Charge>,
    pub(super) booster_hud_event: Option<BoosterHudEvent>,
}
#[derive(Clone, Copy)]
struct WheelQuery {
    point: V,
    normal: V,
    motion: V,
}
fn wheel_query(words: &[f64], wheel: usize) -> Option<WheelQuery> {
    let row = &words[kart_word::WHEEL_QUERY..kart_word::COLLISION_BOX]
        .as_chunks::<10>()
        .0[wheel];
    let [present, px, py, pz, nx, ny, nz, mx, my, mz] = *row;
    (present != 0.).then_some(WheelQuery {
        point: [px, py, pz],
        normal: [nx, ny, nz],
        motion: [mx, my, mz],
    })
}

#[inline]
fn publish_wheel_query(words: &mut [f64], wheel: usize, query: Option<WheelQuery>) {
    let row = &mut words[kart_word::WHEEL_QUERY..kart_word::COLLISION_BOX]
        .as_chunks_mut::<10>()
        .0[wheel];
    let [present, coordinates @ ..] = row;
    *present = f64::from(query.is_some());
    if let Some(WheelQuery {
        point,
        normal,
        motion,
    }) = query
    {
        let [[px, py, pz], [nx, ny, nz], [mx, my, mz]] = [point, normal, motion];
        *coordinates = [px, py, pz, nx, ny, nz, mx, my, mz];
    }
}

#[cfg(any(test, feature = "app-world"))]
pub fn force_zone_vector(velocity: [f64; 3]) -> [f64; 3] {
    let force = velocity.map(|v| f(-800. * v));
    let length = f(force.iter().map(|v| v * v).sum::<f64>()).sqrt();
    if length > 35000. {
        let n = f(length);
        force.map(|v| f(35000. * f(v / n)))
    } else {
        force
    }
}

impl Kart {
    /// Shared consume kernel for Driver commands and direct ECS audio reads.
    /// Keep the authored acknowledgement order; this never advances physics.
    #[cfg(feature = "app-world")]
    pub(super) fn acknowledge(&mut self, mask: u32) {
        if mask & 1 != 0 {
            self.set(RuntimeField::CollisionAudioStrength, 0.);
        }
        if mask & 2 != 0 {
            self.set(RuntimeField::SteeringCollisionAudioGain, 0.);
        }
        if mask & 4 != 0 {
            self.flags[Flag::StrongLateralCollision as usize] = 0;
            self.flags[Flag::P3553CrashEffectRequest as usize] = 0;
        }
        for (bit, flag) in [
            (3, Flag::SpeedSlotReorderedEdge),
            (4, Flag::ShockWaveRequest),
            (5, Flag::TachometerGaugePreserveMarker),
        ] {
            if mask & (1 << bit) != 0 {
                self.flags[flag as usize] = 0;
            }
        }
    }
}
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
pub(crate) mod practice;
#[cfg(feature = "app-world")]
impl Default for Kart {
    fn default() -> Self {
        fresh_kart()
    }
}
pub(crate) fn fresh_kart() -> Kart {
    Kart {
        values: [0.0; LEN],
        flags: [0; FLAG_LEN],
        special_queries: [0.0; 150],
        special_hits: [0.0; 100],
        mode: [0.; 64],
        drift_infinite: None,
        booster_hud_event: None,
    }
}
#[cfg(feature = "test-fixtures")]
pub use driving_probe::{simulate_driving_probe, DrivingProbe};
#[cfg(feature = "app-world")]
#[derive(bevy_ecs::prelude::Component)]
pub struct KartColumns {
    pub(crate) state: Option<Box<Kart>>,
    access_revision: u64,
}
#[cfg(feature = "app-world")]
impl storage::Columns for KartColumns {
    type State = Kart;
    fn new(value: Box<Kart>) -> Self {
        Self {
            state: Some(value),
            access_revision: 0,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    fn state(&self) -> &Option<Box<Kart>> {
        &self.state
    }
    fn state_mut(&mut self) -> &mut Option<Box<Kart>> {
        &mut self.state
    }
    fn written(&mut self) {
        self.access_revision = self.access_revision.wrapping_add(1);
    }
}
#[cfg(feature = "app-world")]
impl KartColumns {
    pub fn values(&self) -> Option<&[f64; LEN]> {
        self.state.as_ref().map(|value| &value.values)
    }
    pub fn flags(&self) -> Option<&[u8; FLAG_LEN]> {
        self.state.as_ref().map(|value| &value.flags)
    }
    /// Conservative write-access revision, distinct from simulation commit.
    pub fn access_revision(&self) -> u64 {
        self.access_revision
    }
    pub fn phase_active(&self) -> bool {
        self.state.is_none()
    }
}
#[cfg(feature = "app-world")]
pub(crate) static KART: storage::Primary<KartColumns> = storage::Primary::new();
#[cfg(not(feature = "app-world"))]
thread_local! { pub(crate) static KART: OwnerCell<Kart> = OwnerCell::new(fresh_kart()); }
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_abi_version() -> u32 {
    super::prepare_ecs_domains();
    3
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_values_ptr() -> usize {
    KART.with(|k| k.borrow().values.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_flags_ptr() -> usize {
    KART.with(|k| k.borrow().flags.as_ptr() as usize)
}
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_values_len() -> usize {
    LEN
}
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_runtime_len() -> usize {
    RUNTIME_LEN
}
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_flags_len() -> usize {
    FLAG_LEN
}

fn scale(a: V, s: f64) -> V {
    [f(a[0] * s), f(a[1] * s), f(a[2] * s)]
}
fn add(a: V, b: V) -> V {
    [f(a[0] + b[0]), f(a[1] + b[1]), f(a[2] + b[2])]
}
// Keep f64 accumulation with the XZY reduction order, including the zero
// products in diagonal scaling. Reassociating this order changes accumulated
// trajectories, thresholds, signed zeros and non-finite results.
fn dot(a: V, b: V) -> f64 {
    f(f(f(a[0] * b[0]) + f(a[2] * b[2])) + f(a[1] * b[1]))
}
fn dot_xyz(a: V, b: V) -> f64 {
    f(f(f(a[0] * b[0]) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
fn length(a: V) -> f64 {
    f(dot(a, a).sqrt())
}
fn diagonal(a: V, s: f64) -> V {
    [
        f(f(f(s * a[0]) + f(0.0 * a[1])) + f(0.0 * a[2])),
        f(f(f(0.0 * a[0]) + f(s * a[1])) + f(0.0 * a[2])),
        f(f(f(0.0 * a[0]) + f(0.0 * a[1])) + f(s * a[2])),
    ]
}
fn put(a: &mut [f64], i: usize, b: V) {
    a[i..i + 3].copy_from_slice(&b);
}
fn plus(a: &mut [f64], i: usize, b: V) {
    put(a, i, add(v(a, i), b));
}
fn minus(a: &mut [f64], i: usize, b: V) {
    put(a, i, sub(v(a, i), b));
}
fn to_z_up(a: V) -> V {
    [a[0], f(-a[2]), a[1]]
}
fn to_y_up(a: V) -> V {
    [a[0], a[2], f(-a[1])]
}
fn z_up_cross(a: V, b: V) -> V {
    to_y_up(cross(to_z_up(a), to_z_up(b)))
}
// Preserve NaN propagation and signed-zero ties instead of Rust's ordinary
// min/max operand selection. IEEE minimum/maximum or SIMD variants must keep
// NaN, both zero signs, thresholds and accumulated trajectories unchanged.
pub(super) fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() || b.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else if a < b {
        a
    } else {
        b
    }
}
pub(super) fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_positive() || b.is_sign_positive() {
            0.0
        } else {
            -0.0
        }
    } else if a > b {
        a
    } else {
        b
    }
}

fn ordered_min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}
fn ordered_max(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}

pub(super) fn uint(value: f64) -> u32 {
    if !value.is_finite() || value == 0.0 {
        0
    } else if value >= 0.0 && value < 4294967296.0 {
        value as u32
    } else {
        value.trunc().rem_euclid(4294967296.0) as u32
    }
}

/// P3563 AE3B1A. World coordinates are Y-up, native products are X, Z, Y.
pub fn magnet_force(origin: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = std::array::from_fn(|i| target[i] as f32 - origin[i] as f32);
    let length = f64::from((x * x + z * z) + y * y).sqrt() as f32;
    if length > 0. && length.is_finite() {
        [x, y, z].map(|d| f64::from(d / length * 4000.))
    } else {
        [0.; 3]
    }
}

impl Kart {
    fn finish_frame(&mut self, time: f64) -> u32 {
        // Each item tick supplies a fresh force for all substeps of one frame.
        put(&mut self.values, EXTRA, [0.; 3]);
        self.charger_expiry(time);
        let speed = f(length(v(&self.values, VELOCITY)) * f(3.5999999046325684));
        self.set(RuntimeField::CachedDisplaySpeedKmh, speed);
        self.values[kart_word::FINAL_PHYSICS_STATE] = self.n(RuntimeField::PhysicsState);
        self.values[kart_word::FINAL_DISPLAY_SPEED] = self.n(RuntimeField::CachedDisplaySpeedKmh);
        self.values[kart_word::FINAL_DUAL_MODE] = self.n(RuntimeField::DualBoosterMode);
        self.values[kart_word::FINAL_DUAL_STATE] = self.n(RuntimeField::DualBoosterState);
        self.values[kart_word::FINAL_DUAL_REMAINING] =
            max(0.0, self.n(RuntimeField::DualReadyRemainingMs).trunc());
        self.update_dual();
        let commands = self.team_gauge(time);
        self.team_slot_window(time);
        self.settle_wall(uint(time));
        commands
    }
    fn drift_infinite_update(&mut self, dt: f64) {
        if self.flag(Flag::RaceMotionLocked) || self.flag(Flag::FullPhysicsBypass) {
            return;
        }
        let speed = self.n(RuntimeField::CachedDisplaySpeedKmh);
        let extra = if self.flag(Flag::ChargerEnabled) && self.flag(Flag::ChargerActive) {
            self.values[kart_word::CHARGE_BOOST_BY_SPEED_ADDED]
        } else {
            0.
        };
        if let Some(charge) = self.drift_infinite.as_mut() {
            let amount = charge.update(dt, speed, extra);
            let max = f(self.values[kart_word::DRIFT_MAX_GAUGE]);
            self.values[RuntimeField::CommittedGauge.word()] =
                f(max.min(f(self.values[RuntimeField::CommittedGauge.word()] + amount)));
        }
    }
    fn n(&self, i: RuntimeField) -> f64 {
        self.values[i.word()]
    }
    fn set(&mut self, i: RuntimeField, x: f64) {
        self.values[i.word()] = x;
    }
    fn flag(&self, i: Flag) -> bool {
        self.flags[i as usize] != 0
    }
    fn rebuild(&mut self) {
        let a = &mut self.values;
        let force = v(a, STAGED_FORCE);
        let torque = v(a, STAGED_TORQUE);
        put(a, FORCE, force);
        put(a, TORQUE, torque);
        put(a, STAGED_FORCE, [0.0; 3]);
        put(a, STAGED_TORQUE, [0.0; 3]);
        put(a, SURFACE, [0.0; 3]);
        a[RuntimeField::LocalForwardSpeed.word()] = dot(v(a, VELOCITY), v(a, FORWARD));
        a[RuntimeField::LocalRightSpeed.word()] = dot(v(a, VELOCITY), v(a, RIGHT));
        a[RuntimeField::LocalUpSpeed.word()] = dot(v(a, VELOCITY), v(a, UP));
        a[RuntimeField::BodySpeed.word()] = length(v(a, VELOCITY));
    }
}

#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_kernel(operation: u32, delta: f64, parameter: u32) -> u32 {
    KART.with(|cell| cell.borrow_mut().command(operation, delta, parameter))
}

// FNV-1a over storage:slot:name in canonical storage/slot order. A layout
// change must update this fingerprint and review/bump the physics/snapshot ABI.
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_runtime_layout() -> u32 {
    0x09f4e991
}

#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_special_queries_ptr() -> usize {
    KART.with(|k| k.borrow().special_queries.as_ptr() as usize)
}
#[cfg(not(feature = "app-world"))]
#[cfg_attr(not(feature = "app-world"), no_mangle)]
pub extern "C" fn kart_special_hits_ptr() -> usize {
    KART.with(|k| k.borrow().special_hits.as_ptr() as usize)
}

#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn prepare_ecs() {
    KART.with(|k| {
        drop(k.borrow());
    });
    substep::prepare_ecs();
}
#[cfg(feature = "bevy-ecs")]
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(super) fn ecs_entities(kind: u32) -> u32 {
    if kind == 0 {
        KART.with(|k| k.records())
    } else {
        substep::ecs_entities()
    }
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_access_buffer<A: crate::app_runtime::BufferAccess>(
    kind: u32,
    access: &A,
) -> crate::app_runtime::Result<A::Output> {
    KART.with(|cell| cell.borrow_mut().access_buffer(kind, access))
}

#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_drift_initialize() {
    KART.with(|cell| {
        let mut kart = cell.borrow_mut();
        kart.drift_infinite = if kart.values[kart_word::DRIFT_INFINITE_CHARGE] != 0. {
            Some(drift_infinite::Charge::new(
                kart.values[kart_word::DRIFT_MAX_GAUGE],
            ))
        } else {
            None
        };
    });
}
#[cfg(feature = "app-world")]
#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn app_drift_command(
    command: &serde_json::Value,
) -> Result<serde_json::Value, &'static str> {
    KART.with(|cell| {
        let mut kart = cell.borrow_mut();
        kart.drift_infinite
            .as_mut()
            .ok_or("Native DriftInfinite charge missing")?
            .command(command)
    })
}

#[cfg(feature = "app-world")]
impl Kart {
    pub(crate) fn exchange(
        &mut self,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.access_buffer(
            kind,
            &crate::app_runtime::BufferExchange {
                offset,
                count,
                input,
            },
        )
    }

    pub(crate) fn access_buffer<A: crate::app_runtime::BufferAccess>(
        &mut self,
        kind: u32,
        access: &A,
    ) -> crate::app_runtime::Result<A::Output> {
        match kind {
            0 => access.access(&mut self.values),
            1 => access.access(&mut self.flags),
            2 => access.access(&mut self.special_queries),
            3 => access.access(&mut self.special_hits),
            4 => access.access(&mut self.mode),
            _ => Err("Unknown kart buffer"),
        }
    }
}

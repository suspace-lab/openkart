//! Native Kart/Step borrow phase. These references are the authoritative SoA,
//! not a mirrored packet. The compatibility ABI remains outside this context.
use super::*;
use crate::app_runtime::Result;

#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub angular: [f64; 3],
    pub right: [f64; 3],
    pub forward: [f64; 3],
    pub up: [f64; 3],
    pub mass: f64,
    pub half_width: f64,
    pub half_length: f64,
}
pub struct PhysicsPhase<'a> {
    kart: &'a mut Kart,
    step: &'a mut Step,
}
/// A phase borrows each numerical owner once. It cannot cross a callback,
/// route continuation, or another phase; the Rust lifetime prevents retention.
// Compatibility calls lend stable Boxes. KernelParams, practice checkpoints
// and the owned simulation borrow their respective numerical state explicitly.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn with_phase<R>(action: impl FnOnce(&mut PhysicsPhase<'_>) -> Result<R>) -> Result<R> {
    borrow_phase(false, action)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub(super) fn with_outer_phase<R>(
    action: impl FnOnce(&mut PhysicsPhase<'_>) -> Result<R>,
) -> Result<R> {
    borrow_phase(true, action)
}
#[cfg(any(test, feature = "test-fixtures"))]
fn borrow_phase<R>(
    outer: bool,
    action: impl FnOnce(&mut PhysicsPhase<'_>) -> Result<R>,
) -> Result<R> {
    STEP.with(|step| {
        let mut step = step.borrow_mut();
        if outer && (!step.configured || step.busy || step.frame_active) {
            return Err("Invalid native outer frame owner");
        }
        KART.with(|kart| {
            let mut kart = kart.borrow_mut();
            action(&mut PhysicsPhase {
                kart: &mut kart,
                step: &mut step,
            })
        })
    })
}
impl PhysicsPhase<'_> {
    pub(crate) fn from_columns<'a>(
        kart: &'a mut KartColumns,
        step: &'a mut StepColumns,
        outer: bool,
    ) -> Result<PhysicsPhase<'a>> {
        let s = step
            .state
            .as_deref_mut()
            .ok_or("Native step phase active")?;
        if outer && (!s.configured || s.busy || s.frame_active) {
            return Err("Invalid native outer frame owner");
        }
        let k = kart
            .state
            .as_deref_mut()
            .ok_or("Native kart phase active")?;
        kart.access_revision = kart.access_revision.wrapping_add(1);
        step.access_revision = step.access_revision.wrapping_add(1);
        Ok(PhysicsPhase { kart: k, step: s })
    }
    pub fn buffer(
        &mut self,
        domain: u32,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> Result<Vec<f64>> {
        match domain {
            1 => self.kart.exchange(kind, offset, count, input),
            2 => self.step.exchange(kind, offset, count, input),
            _ => Err("Invalid physics buffer domain"),
        }
    }
    pub fn drift_initialize(&mut self) {
        self.kart.drift_infinite = if self.kart.values[kart_word::DRIFT_INFINITE_CHARGE] != 0. {
            Some(super::super::drift_infinite::Charge::new(
                self.kart.values[kart_word::DRIFT_MAX_GAUGE],
            ))
        } else {
            None
        };
    }
    pub fn drift_command(&mut self, command: &serde_json::Value) -> Result<serde_json::Value> {
        self.kart
            .drift_infinite
            .as_mut()
            .ok_or("Native DriftInfinite charge missing")?
            .command(command)
    }
    pub fn acknowledge(&mut self, mask: u32) {
        self.kart.acknowledge(mask);
    }
    pub(crate) fn kart_mut(&mut self) -> &mut Kart {
        self.kart
    }
    pub(crate) fn parts(&mut self) -> (&mut Step, &mut Kart) {
        (&mut *self.step, &mut *self.kart)
    }
    pub fn body(&self) -> Body {
        let a = &self.kart.values;
        Body {
            position: v(a, kart_word::POSITION),
            velocity: v(a, kart_word::VELOCITY),
            angular: v(a, kart_word::ANGULAR),
            right: v(a, kart_word::RIGHT),
            forward: v(a, kart_word::FORWARD),
            up: v(a, kart_word::UP),
            mass: a[kart_word::MASS],
            half_width: a[kart_word::HALF_WIDTH],
            half_length: a[kart_word::HALF_LENGTH],
        }
    }
    pub fn position(&self) -> [f64; 3] {
        v(&self.kart.values, kart_word::POSITION)
    }
    pub(crate) fn rail_wheel_contact(&self) -> bool {
        !(self.step.io[step_word::RAIL_WHEEL_TRIANGLE] < 0.)
    }
    /// Authored wheel contact is latched over every numerical substep. The
    /// existing low-height boundary also covers unmarked voids, not airtime.
    pub fn left_course(&self) -> bool {
        self.step.io[step_word::OFF_COURSE_CONTACT] != 0.
            || self.kart.values[kart_word::POSITION_Y] < -5.
    }
    /// Accepted force-zone clock and the velocity captured at first contact.
    /// These reserved mode columns are checkpointed with the numerical owner.
    pub fn force_zone(&mut self, at: f64, life: f64, velocity: [f64; 3]) {
        self.kart.force_zone(at, life, velocity);
    }
    pub fn velocity(&self) -> [f64; 3] {
        v(&self.kart.values, kart_word::VELOCITY)
    }
    pub fn magnet_force(&mut self, force: [f64; 3]) {
        put(&mut self.kart.values, EXTRA, force);
    }
    pub fn draft_locked(&self) -> bool {
        self.flag(Flag::RaceMotionLocked)
            || self.flag(Flag::PressProtected1C0)
            || self.flag(Flag::FullPhysicsBypass)
    }
    pub fn set_catch_up(&mut self, drag: f32, steering: f32) {
        self.kart.set(RuntimeField::CatchupDragScale, drag.into());
        self.kart
            .set(RuntimeField::CatchupSteeringScale, steering.into());
    }

    #[cfg(feature = "test-fixtures")]
    pub fn catch_up_scales(&self) -> [f64; 2] {
        [
            RuntimeField::CatchupDragScale,
            RuntimeField::CatchupSteeringScale,
        ]
        .map(|field| self.kart.n(field))
    }

    pub fn set_draft_scale(&mut self, scale: f32) {
        self.kart
            .set(RuntimeField::DraftAccelerationScale, scale.into());
        if let Some(charge) = &mut self.kart.drift_infinite {
            charge.draft(scale > 1.);
        }
    }
    pub fn set_velocity(&mut self, value: [f64; 3]) {
        self.kart.values[VELOCITY..ANGULAR].copy_from_slice(&value);
    }
    pub(crate) fn current_update_ms(&self) -> f64 {
        self.kart.n(RuntimeField::CurrentUpdateMs)
    }
    pub(crate) fn clock_interval(&self) -> (u32, u32) {
        let a = &self.kart.values;
        (
            a[kart_word::CLOCK_MS] as u32,
            a[kart_word::MAX_ELAPSED_MS] as u32,
        )
    }
    pub(crate) fn flag(&self, flag: Flag) -> bool {
        self.kart.flag(flag)
    }
    pub(crate) fn set_flag(&mut self, flag: Flag, value: bool) {
        self.kart.flags[flag as usize] = u8::from(value);
    }
    pub(crate) fn set_drive_input(&mut self, input: &[f64]) {
        self.kart.values[kart_word::THROTTLE..kart_word::CONTROL_END]
            .copy_from_slice(&input[..kart_word::CONTROL_END - kart_word::THROTTLE]);
    }
    pub(crate) fn team_gauge_external(&self) -> bool {
        self.kart.values[kart_word::EXTERNAL_TEAM_GAUGE] != 0.
    }
    pub(crate) fn consume_team_charge(&mut self) -> f64 {
        if !self.team_gauge_external() {
            return 0.;
        }
        let charge = self.kart.n(RuntimeField::TeamGaugeCharge);
        self.kart.set(RuntimeField::TeamGaugeCharge, 0.);
        charge
    }

    #[cfg(feature = "test-fixtures")]
    pub fn team_drift_fixture(&mut self, pending: f64, slot: Option<f64>) {
        if let Some(item) = slot {
            self.kart.values[kart_word::SPEED_SLOTS] = item;
            self.kart.recount_boosters();
        }
        self.kart.set(RuntimeField::PendingGauge, pending);
        self.kart.retire_gauge(true);
    }

    #[cfg(feature = "test-fixtures")]
    pub fn team_duration_fixture(&self) -> (f64, Option<u32>) {
        (
            self.kart.values[kart_word::TEAM_BOOSTER_TIME],
            self.kart
                .booster_hud_event
                .and_then(|event| event.duration_ms),
        )
    }
    pub(crate) fn synchronize_clock(&mut self, time: f64, preserve: bool) {
        let words = &mut self.kart.values;
        let rhythm_enabled = words[kart_word::RHYTHM_ENABLED] != 0.;
        if preserve && rhythm_enabled && words[kart_word::RHYTHM_PREVIOUS_PENDING] == 0. {
            words[kart_word::RHYTHM_PREVIOUS_PENDING] = 1.;
            words[kart_word::RHYTHM_PREVIOUS_MS] = words[kart_word::CLOCK_MS];
        } else if !preserve || !rhythm_enabled {
            words[kart_word::RHYTHM_PREVIOUS_PENDING] = 0.;
        }
        words[kart_word::CLOCK_MS] = time;
    }
    pub(crate) fn recording_sample(&self, time: f64) -> [f64; 9] {
        let [x, y, z] = self.position();
        let [qw, qx, qy, qz] =
            crate::kart_basis::quaternion(crate::kart_basis::body_basis(&self.kart.values));
        let state = crate::app_runtime::number_word(self.kart.n(RuntimeField::PhysicsState));
        let mut status = crate::app_runtime::runtime_status(
            state,
            self.kart.values[kart_word::DRIFTING] != 0.,
            self.flag(Flag::InstantAccelerationActive),
            None,
        );
        if state != 10 && self.kart.n(RuntimeField::DualBoosterMode) == 1. {
            status |= 0x1000;
        }
        [time, x, f(-z), y, qw, qx, qy, qz, status as f64]
    }
    pub fn values(&self) -> &[f64; LEN] {
        &self.kart.values
    }
    pub fn values_mut(&mut self) -> &mut [f64; LEN] {
        &mut self.kart.values
    }
    pub fn flags(&self) -> &[u8; crate::kart::FLAG_LEN] {
        &self.kart.flags
    }
    pub fn flags_mut(&mut self) -> &mut [u8; crate::kart::FLAG_LEN] {
        &mut self.kart.flags
    }
    pub fn item_recovery_boost(&mut self) {
        self.kart.request_start_boost(1000., true);
    }
    pub(crate) fn prepare_event_contacts(
        &mut self,
        contacts: impl ExactSizeIterator<Item = EventContact>,
    ) -> Result<()> {
        self.step.io[step_word::EVENT_COUNT] = contacts.len() as f64;
        self.step.event_inputs.replace_prefix(contacts)
    }
    pub fn io(&self) -> &[f64; 64] {
        &self.step.io
    }
    pub fn io_mut(&mut self) -> &mut [f64; 64] {
        &mut self.step.io
    }
    pub fn configure_environment(&mut self, moving: Option<u32>, rail_capture: Option<f64>) {
        self.step.io[step_word::MOVING_ROAD] = moving.map_or(-1., |id| id as f64);
        self.step.io[step_word::RAIL_CAPTURE_DISTANCE] = rail_capture.unwrap_or(0.);
        self.step.io[step_word::RAIL_CONFIGURED] = rail_capture.is_some() as u8 as f64;
    }
    /// Authored road IDs are shared by static and appended moving triangles.
    /// Validate the cold table before consumers can mistake a missing tag for
    /// the deliberately empty descriptor at ID zero.
    pub fn validate_road_bindings(&self, surfaces: &[String], moving: &[u32]) -> Result<()> {
        if !self.step.configured
            || surfaces.len() != self.step.roads.len() / 12
            || surfaces.first().is_none_or(|tag| !tag.is_empty())
        {
            return Err("Native road surface bindings do not cover uploaded descriptors");
        }
        for triangle in 0..self.step.triangles.len() / 4 {
            self.road_descriptor(triangle)?;
        }
        let offset = self.moving_metadata_offset()?;
        let has_moving = offset < self.step.triangles.len() / 4;
        if has_moving
            && (moving.len() != 1 || self.step.io[step_word::MOVING_ROAD] != moving[0] as f64)
            || !has_moving && !moving.is_empty()
        {
            return Err("Native moving road bindings disagree with uploaded metadata");
        }
        Ok(())
    }
    pub fn road_descriptor(&self, triangle: usize) -> Result<usize> {
        let road = *self
            .step
            .triangles
            .get(
                triangle
                    .checked_mul(4)
                    .ok_or("Native road triangle index overflow")?,
            )
            .ok_or("Native road triangle binding missing")?;
        if !road.is_finite()
            || road < 0.
            || road.fract() != 0.
            || road >= (self.step.roads.len() / 12) as f64
        {
            return Err("Native road descriptor binding missing");
        }
        Ok(road as usize)
    }
    fn moving_metadata_offset(&self) -> Result<usize> {
        let offset = self.step.io[step_word::STATIC_TRIANGLE_COUNT];
        if !offset.is_finite()
            || offset < 0.
            || offset.fract() != 0.
            || offset > (self.step.triangles.len() / 4) as f64
        {
            return Err("Native moving road metadata offset invalid");
        }
        Ok(offset as usize)
    }
    pub fn moving_road_descriptor(&self, triangle: usize) -> Result<usize> {
        self.road_descriptor(
            self.moving_metadata_offset()?
                .checked_add(triangle)
                .ok_or("Native road triangle index overflow")?,
        )
    }
    pub fn use_obstacle_snapshot(&mut self, owner: Option<u32>) {
        self.step.io[step_word::OBSTACLE_SNAPSHOT] = owner.map_or(-1., |id| id as f64);
    }
    pub fn clear_pending_start(&mut self) {
        self.step.io[step_word::SEAMLESS_BOOST_REQUEST] = 0.;
    }
    pub fn cancel_boost(&mut self) {
        if self.step.io[step_word::GROUND_BOOST_REQUEST] != 0. {
            self.step.io[step_word::GROUND_BOOST_RESULT_READY] = 1.;
            self.step.io[step_word::GROUND_BOOST_ACCEPTED] = 0.;
        }
        self.step.io[step_word::GROUND_BOOST_REQUEST] = 0.;
        self.step.io[step_word::GROUND_BOOST_ACTIVE] = 0.;
    }
    pub fn clear_ground_boost(&mut self) {
        self.step.io[step_word::GROUND_BOOST_REQUEST..step_word::OBSTACLE_SNAPSHOT].fill(0.);
    }
    pub fn consume_ground_boost_result(&mut self) -> Option<bool> {
        let state = [
            self.step.io[step_word::GROUND_BOOST_RESULT_READY],
            self.step.io[step_word::GROUND_BOOST_ACCEPTED],
        ];
        self.step.io[step_word::GROUND_BOOST_RESULT_READY] = 0.;
        self.step.io[step_word::GROUND_BOOST_ACCEPTED] = 0.;
        (state[0] != 0.).then_some(state[1] != 0.)
    }
    pub fn queue_ground_boost(&mut self, strength: f64, duration: f64) -> bool {
        let io = &mut self.step.io;
        if !strength.is_finite()
            || !(f(strength) > 0.)
            || !duration.is_finite()
            || duration <= 0.
            || io[step_word::GROUND_BOOST_REQUEST] != 0.
            || io[step_word::GROUND_BOOST_ACTIVE] != 0.
            || io[step_word::GROUND_BOOST_RESULT_READY] != 0.
            || self.kart.flag(Flag::RaceMotionLocked)
            || self.kart.flag(Flag::FullPhysicsBypass)
        {
            return false;
        }
        io[step_word::GROUND_BOOST_REQUEST] = 1.;
        io[step_word::REQUESTED_GROUND_BOOST_STRENGTH] = f(strength);
        io[step_word::REQUESTED_GROUND_BOOST_MS] = duration;
        true
    }
    pub fn request_mode(&mut self, reverse: bool, mode: u32) {
        self.kart.request_mode(reverse, mode as f64);
    }
    pub fn enter_rail(&mut self) {
        self.kart.enter_rail();
    }
    pub fn reenter_rail_after_reset(&mut self) {
        if matches!(self.kart.n(RuntimeField::MotionMode), 2.0 | 3.0) {
            self.kart.set(RuntimeField::MotionMode, 0.0);
        }
        // The pre-reset rail frame belongs to a different position.
        self.io_mut()[step_word::RAIL_FRAME_ACCEPTED] = 0.0;
        self.enter_rail();
    }
    pub fn stop_drift(&mut self) {
        self.kart.stop_drift();
    }
    pub fn start_button_boost(&mut self) {
        self.kart.start_button_boost();
    }
    pub fn clear_booster_hud_event(&mut self) {
        self.kart.booster_hud_event = None;
    }
    pub fn cancel_booster_hud(&mut self) {
        self.kart.cancel_booster_hud();
    }
    /// The magnet input historically accepted any nonzero status, including
    /// invalid slot counts. In that case the inventory must stay untouched.
    pub fn apply_magnet_press(&mut self) -> bool {
        self.inventory_mode().is_err() || self.kart.consume_item(5.)
    }
    pub fn grant_booster(&mut self) -> bool {
        self.inventory_mode().is_ok() && self.kart.grant_booster()
    }
    pub fn add_gauge(&mut self, fraction: f64) {
        self.kart.add_gauge(fraction);
    }
    #[cfg(feature = "test-fixtures")]
    pub fn probe_longitudinal_force(&mut self, dt: f64) -> [f64; 3] {
        self.kart.values[FORCE..FORCE + 3].fill(0.);
        self.kart.longitudinal(dt);
        v(&self.kart.values, FORCE)
    }
    pub fn normal_booster(&mut self, held: bool) -> Result<u32> {
        self.inventory_mode()?;
        Ok(self.kart.normal_booster_with_charger(held))
    }
    pub fn arm_dual(&mut self) {
        self.kart.arm_dual();
    }
    pub fn reorder(&mut self) -> Result<bool> {
        self.inventory_mode()?;
        Ok(self.kart.reorder())
    }
    pub fn story_booster(&mut self, duration: f64) {
        self.kart.apply_booster(false, false, Some(duration));
    }
    pub fn start_booster(&mut self) {
        self.kart.start_booster();
    }
    pub fn commit_gauge(&mut self) {
        self.kart.commit_gauge();
    }
    pub fn refresh_inventory(&mut self) -> Result<bool> {
        self.inventory_mode()?;
        let full = self.kart.mode_inventory();
        self.kart.publish_gauge();
        Ok(full)
    }
    /// Ordinary multiplayer overlap ends the drift tail even without a hit.
    /// Story impulses share the velocity writer but do not enter this path.
    pub fn apply_multiplayer_overlap(&mut self) {
        if self.kart.values[kart_word::CLASSIC_PHYSICS] == 0. {
            self.kart.flags[Flag::DriftTailLatch as usize] = 0;
        }
    }
    pub fn apply_pair_impulse(&mut self, linear: [f64; 3], angular: [f64; 3], strength: f64) {
        self.kart.values[NORMAL..kart_word::CONTACT_MOTION].copy_from_slice(&linear);
        self.kart.values[kart_word::CONTACT_MOTION..kart_word::CONTACT_AUX]
            .copy_from_slice(&angular);
        self.kart.apply_pair_impulse(strength);
    }
    fn inventory_mode(&self) -> Result<()> {
        if [1., 2., 3.].contains(&self.kart.values[kart_word::SPEED_SLOT_COUNT]) {
            Ok(())
        } else {
            Err("Native driving kernel rejected")
        }
    }
}

/// Complete ordered road/moving/obstacle ray used by display-only grounding.
#[derive(Clone, Copy, Debug)]
pub struct PresentationHit {
    pub point: [f64; 3],
    pub normal: [f64; 3],
    pub velocity: [f64; 3],
    pub obstacle: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub triangle: usize,
    pub fraction: f64,
    pub normal: [f64; 3],
    pub road: usize,
}
pub(crate) fn static_ray_error(code: i32) -> &'static str {
    match code {
        -1 => "AI static ray owner is unsealed or batch exceeded",
        -2 => "AI static ray input is invalid",
        -3 => "AI static ray search span rejected",
        -20 => "AI static ray owner unavailable",
        _ => "AI static ray rejected",
    }
}
pub(crate) fn static_contacts_error(code: i32) -> &'static str {
    match code {
        -1 => "AI static contacts owner is unsealed",
        -2 => "AI static contacts input is invalid",
        -3 => "AI static contacts search span rejected",
        -20 => "AI static contacts owner unavailable",
        _ => "AI static contacts rejected",
    }
}
/// The original index traversal and scratch publication are shared with ABI4.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn static_ray(origin: [f64; 3], direction: [f64; 3]) -> Result<Option<RayHit>> {
    let hit = crate::simulation_ray(origin, direction, false).map_err(static_ray_error)?;
    hit.map(|(triangle, fraction, normal)| {
        STEP.with(|step| {
            let step = step.borrow();
            let road = *step
                .triangles
                .get(triangle * 4)
                .ok_or("AI road descriptor rejected")? as usize;
            Ok(RayHit {
                triangle,
                fraction,
                normal,
                road,
            })
        })
    })
    .transpose()
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn static_contacts(values: &[f64; 15]) -> Result<Vec<[f64; 3]>> {
    let mut normals = Vec::new();
    crate::simulation_contacts(values, |normal| normals.push(normal))
        .map_err(static_contacts_error)?;
    Ok(normals)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn dynamic_ray(handle: u32, origin: [f64; 3], direction: [f64; 3]) -> Result<Option<RayHit>> {
    Ok(
        crate::dynamic::app_ray(handle, origin, direction)?.map(|(triangle, fraction, normal)| {
            RayHit {
                triangle,
                fraction,
                normal,
                road: 0,
            }
        }),
    )
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn dynamic_contacts(
    handle: u32,
    values: &[f64; 15],
) -> Result<Vec<crate::dynamic::NativeContact>> {
    crate::dynamic::app_contacts(handle, values)
}
#[cfg(any(test, feature = "test-fixtures"))]
pub fn obstacle_bounds(handle: u32) -> Result<(f64, [f64; 3])> {
    crate::dynamic::app_obstacle_bounds(handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_runtime as core;

    #[test]
    fn ksv_sample_preserves_dual_boost_readiness_and_use() {
        let mut step = fresh_step();
        let mut kart = fresh_kart();
        let phase = PhysicsPhase {
            kart: &mut kart,
            step: &mut step,
        };
        phase.kart.values[kart_word::DRIFTING] = 1.;
        phase.kart.flags[Flag::InstantAccelerationActive as usize] = 1;
        for (state, dual_mode, status) in [
            (3., 0., 0x8081),
            (3., 1., 0x9081),
            (4., 1., 0x9082),
            (10., 3., 0xa080),
        ] {
            phase.kart.set(RuntimeField::PhysicsState, state);
            phase.kart.set(RuntimeField::DualBoosterMode, dual_mode);
            assert_eq!(phase.recording_sample(7100.)[8], f64::from(status));
        }
    }

    fn exact(a: &[f64], b: &[f64]) {
        assert_eq!(
            a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }
    #[test]
    fn multiplayer_overlap_only_clears_the_nonclassic_tail() {
        let mut step = fresh_step();
        let mut kart = fresh_kart();
        let mut phase = PhysicsPhase {
            kart: &mut kart,
            step: &mut step,
        };
        phase.kart.flags[Flag::DriftTailLatch as usize] = 1;
        phase.kart.flags[Flag::ActiveDrift as usize] = 1;
        phase.apply_pair_impulse([1.; 3], [2.; 3], 3.);
        assert!(phase.flag(Flag::DriftTailLatch));
        for classic in [1., 0.] {
            phase.kart.values[kart_word::CLASSIC_PHYSICS] = classic;
            let before = phase.kart.values;
            let mut flags = phase.kart.flags;
            phase.apply_multiplayer_overlap();
            flags[Flag::DriftTailLatch as usize] = classic as u8;
            assert_eq!(phase.kart.flags, flags);
            exact(&phase.kart.values, &before);
        }
    }

    #[test]
    fn multiplayer_magnet_checks_the_front_slot_and_shifts_disabled_slots() {
        use kart_word::{NITRO_COUNT, SLOT_DISABLED, SPEED_SLOTS, SPEED_SLOT_COUNT};
        let mut step = fresh_step();
        let mut kart = fresh_kart();
        let mut phase = PhysicsPhase {
            kart: &mut kart,
            step: &mut step,
        };
        phase.kart.values[SPEED_SLOT_COUNT] = 3.;
        phase.kart.values[SPEED_SLOTS..SPEED_SLOTS + 3].copy_from_slice(&[5., 6., 14.]);
        phase.kart.values[SLOT_DISABLED..SLOT_DISABLED + 3].copy_from_slice(&[1., 0., 1.]);
        assert!(!phase.apply_magnet_press());
        phase.kart.values[SLOT_DISABLED] = 0.;
        for flag in [Flag::RaceMotionLocked, Flag::FullPhysicsBypass] {
            phase.kart.flags[flag as usize] = 1;
            assert!(!phase.apply_magnet_press());
            phase.kart.flags[flag as usize] = 0;
        }
        assert!(phase.apply_magnet_press());
        assert!(!phase.apply_magnet_press());
        exact(
            &phase.kart.values[SPEED_SLOTS..SPEED_SLOTS + 3],
            &[6., 14., -1.],
        );
        exact(
            &phase.kart.values[SLOT_DISABLED..SLOT_DISABLED + 3],
            &[0., 1., 0.],
        );
        assert_eq!(phase.kart.values[NITRO_COUNT], 2.);
    }

    #[test]
    fn multiplayer_compensation_skips_disabled_slots_and_obeys_mode_and_capacity() {
        use kart_word::{NITRO_COUNT, SLOT_DISABLED, SPEED_SLOTS, SPEED_SLOT_COUNT};
        let mut step = fresh_step();
        let mut kart = fresh_kart();
        let mut phase = PhysicsPhase {
            kart: &mut kart,
            step: &mut step,
        };
        phase.kart.values[SPEED_SLOT_COUNT] = 3.;
        phase.kart.values[SPEED_SLOTS..SPEED_SLOTS + 3].fill(-1.);
        phase.kart.values[SLOT_DISABLED] = 1.;
        phase.kart.mode[mode_word::MODE_GAUGE_FACTOR] = 5.;
        assert!(phase.grant_booster());
        phase.kart.mode[mode_word::POLICY_ENABLED] = 1.;
        assert!(phase.grant_booster());
        assert!(!phase.grant_booster());
        exact(
            &phase.kart.values[SPEED_SLOTS..SPEED_SLOTS + 3],
            &[-1., 6., 5.],
        );
        assert_eq!(phase.kart.values[NITRO_COUNT], 1.);
    }

    #[test]
    fn invalid_slot_counts_leave_inventory_untouched_and_do_not_gate_gauge() {
        let mut step = fresh_step();
        let mut kart = fresh_kart();
        let mut phase = PhysicsPhase {
            kart: &mut kart,
            step: &mut step,
        };
        for count in [0., 1.5, 4., f64::NAN] {
            phase.kart.values[kart_word::SPEED_SLOT_COUNT] = count;
            phase.kart.values[kart_word::SPEED_SLOTS] = -1.;
            let before = phase.kart.values;
            // The magnet caller tests for a nonzero result even for invalid slots.
            assert!(phase.apply_magnet_press());
            assert!(!phase.grant_booster());
            exact(&phase.kart.values, &before);
        }
        phase.kart.values[kart_word::DRIFT_MAX_GAUGE] = 1000.;
        phase.add_gauge(0.123456789);
        assert_eq!(
            phase.kart.n(RuntimeField::CommittedGauge),
            123.45679473876953
        );
        phase.add_gauge(1.);
        assert_eq!(phase.kart.n(RuntimeField::CommittedGauge), 1000.);
    }

    #[test]
    fn typed_clock_and_team_charge_preserve_compatibility_words() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            with_phase(|phase| {
                let nan = f64::from_bits(0x7ff8_0000_0000_0012);
                let clock = kart_word::CLOCK_MS..=kart_word::RHYTHM_PREVIOUS_MS;
                for (rhythm, pending, preserve) in [
                    (1., -0., true),
                    (nan, 1., true),
                    (1., nan, true),
                    (-0., 1., true),
                    (1., 1., false),
                ] {
                    let input = [-0., 17., rhythm, 3., pending, 5.];
                    phase.values_mut()[clock.clone()].copy_from_slice(&input);
                    phase.synchronize_clock(42., preserve);
                    let mut expected = input;
                    if preserve && rhythm != 0. && pending == 0. {
                        expected[4..].copy_from_slice(&[1., -0.]);
                    } else if !preserve || rhythm == 0. {
                        expected[4] = 0.;
                    }
                    expected[0] = 42.;
                    exact(&phase.values()[clock.clone()], &expected);
                }
                let charge = RuntimeField::TeamGaugeCharge.word();
                phase.values_mut()[charge] = -0.;
                phase.values_mut()[kart_word::EXTERNAL_TEAM_GAUGE] = -0.;
                exact(
                    &[phase.consume_team_charge(), phase.values()[charge]],
                    &[0., -0.],
                );
                phase.values_mut()[kart_word::EXTERNAL_TEAM_GAUGE] = nan;
                exact(
                    &[phase.consume_team_charge(), phase.values()[charge]],
                    &[-0., 0.],
                );
                Ok(())
            })
            .unwrap();
        });
    }
    #[test]
    fn road_bindings_validate_all_descriptors_and_preserve_moving_triangle_identity() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(core::batch(&[46], &[2., 3., 0.]).unwrap(), vec![0.]);
            core::buffer(2, 1, 0, 0, 8, Some(&[1., 0., 1., 0., 2., 0., 1., 0.])).unwrap();
            core::buffer(2, 0, 0, 40, 1, Some(&[1.])).unwrap();
            let tags = vec![String::new(), "JM000".into(), "DJ000".into()];
            with_phase(|p| {
                p.validate_road_bindings(&tags, &[0])?;
                assert!(p.validate_road_bindings(&tags, &[]).is_err());
                assert!(p.validate_road_bindings(&tags, &[1]).is_err());
                assert_eq!(p.road_descriptor(0)?, 1);
                assert_eq!(p.moving_road_descriptor(0)?, 2);
                assert!(p.moving_road_descriptor(1).is_err());
                assert!(p.validate_road_bindings(&tags[..2], &[0]).is_err());
                assert!(p.validate_road_bindings(&[], &[0]).is_err());
                Ok(())
            })
            .unwrap();
            for bad in [-1., 0.5, 3., f64::NAN] {
                core::buffer(2, 1, 0, 0, 1, Some(&[bad])).unwrap();
                assert_eq!(
                    with_phase(|p| p.validate_road_bindings(&tags, &[0])),
                    Err("Native road descriptor binding missing")
                );
            }
            core::buffer(2, 1, 0, 0, 1, Some(&[1.])).unwrap();
            for bad in [-1., 0.5, 3., f64::NAN] {
                core::buffer(2, 0, 0, 40, 1, Some(&[bad])).unwrap();
                assert_eq!(
                    with_phase(|p| p.moving_road_descriptor(0)),
                    Err("Native moving road metadata offset invalid")
                );
            }
        });
    }
    #[test]
    fn pair_impulse_preserves_component_ownership_and_exact_state() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, core::prepare);
        assert_eq!(core::physics::root_count(&world), 3);
        let address = world
            .query::<&crate::kart::KartColumns>()
            .single(&world)
            .unwrap()
            .values()
            .unwrap()
            .as_ptr();
        world.clear_trackers();
        core::in_world(&mut world, || {
            core::buffer(
                1,
                0,
                0,
                0,
                18,
                Some(&[
                    -0., 2., 3., 4., 5., 6., 7., 8., 9., 1., 0., 0., 0., 1., 0., 0., 0., 1.,
                ]),
            )
            .unwrap();
            let before = core::buffer(1, 0, 0, 0, 512, None).unwrap();
            let flags = core::buffer(1, 1, 0, 0, 35, None).unwrap();
            let linear = [-0., 0.25, -2.];
            let angular = [1., -0., 3.];
            let strength = 7.;
            // Verified against operation 77 before removing the dispatcher.
            let mut expected = before.clone();
            let mut expected_flags = flags;
            expected[3..9].copy_from_slice(&[4., 5.25, 4., 8., 8., 12.]);
            expected[400..406].copy_from_slice(&[-0., 0.25, -2., 1., -0., 3.]);
            expected[RuntimeField::CollisionMotionStrength.word()] = strength;
            expected[RuntimeField::CollisionAudioStrength.word()] = strength;
            expected_flags[Flag::CollisionMotionHit as usize] = 1.;
            with_phase(|p| {
                let body = p.body();
                exact(&body.position, &before[..3]);
                assert_eq!(p.values().as_ptr(), address);
                p.apply_pair_impulse(linear, angular, strength);
                Ok(())
            })
            .unwrap();
            exact(&core::buffer(1, 0, 0, 0, 512, None).unwrap(), &expected);
            exact(
                &core::buffer(1, 1, 0, 0, 35, None).unwrap(),
                &expected_flags,
            );
            assert_eq!(
                with_phase::<()>(|p| {
                    p.set_velocity([11., 12., 13.]);
                    Err("expected phase failure")
                }),
                Err("expected phase failure")
            );
        });
        let mut query = world.query::<&crate::kart::KartColumns>();
        let columns = query.single(&world).unwrap();
        assert!(!columns.phase_active());
        assert_eq!(columns.values().unwrap().as_ptr(), address);
        exact(&columns.values().unwrap()[3..6], &[11., 12., 13.]);
        assert!(columns.access_revision() > 0);
        assert_eq!(world.query_filtered::<bevy_ecs::entity::Entity,bevy_ecs::prelude::Changed<crate::kart::KartColumns>>().iter(&world).count(),1);
        core::in_world(&mut world, core::reset);
        assert_eq!(core::physics::root_count(&world), 3);
    }
}

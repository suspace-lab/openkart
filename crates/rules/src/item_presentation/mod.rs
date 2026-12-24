//! High-frequency item presentation ECS module.
//!
//! Owns per-frame projectile trajectory interpolation (rocket, waterFly,
//! waterBomb, movingUfo), shield/aura attachment lifecycle timers & anchors,
//! one-shot hit-SFX visibility gating, slot readiness & infected post-lock
//! gating, and same-World aim reticle state/projection.
//!
//! All world animations/effects share the race clock and clean up cleanly on
//! scene switch, next race, or dispose.

pub mod lifecycle;
pub mod projectile;
pub mod systems;

pub use lifecycle::{
    project_reticle, AnchorMode, EffectRecord, PostLockWindows, ReticleProjection, SlotReadiness,
};
pub use projectile::{FlightKind, ItemFlightState, Mat4, MovingUfoState, Vec3};
use systems::{
    advance_projectiles_in_place, evaluate_presentation_in_place, ItemPresentationFrameOutput,
};
pub use systems::{place_world_matrix, ParticipantPoseCache, ParticipantPoseEntry};

use crate::magnet::Magnet;
use serde_json::Value;
use std::collections::BTreeMap;

/// Participant ID, world position and basis before any per-consumer conversion.
pub type ItemPoseRow = (String, Vec3, [Vec3; 3]);

const IDENTITY_MAT4: Mat4 = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// In-World owner for per-race high-frequency item presentation state.
///
/// Hosted directly inside the Main World's `DrivingKernel` / `RuleState` component
/// (no nested `bevy::ecs::World` or sub-`Schedule` allocation) and released with
/// the owning race session.
// Deferred optimization (item-presentation-binary-reply): `ItemAuthority` `update`/`render`
// still serialize a single compact JSON batch per frame (already eliminating
// per-effect `anchor` and `map-item-place` round-trips). If profiling shows the
// single batch JSON to be hot, replace it with a typed float buffer or direct
// scene-node pose binding.
pub struct ItemPresentation {
    now_ms: f64,
    poses: ParticipantPoseCache,
    output: ItemPresentationFrameOutput,
    effects: BTreeMap<u32, EffectRecord>,
    ufos: BTreeMap<u32, MovingUfoState>,
    pub slots: SlotReadiness,
    pub post_locks: PostLockWindows,
    pub aiming: Magnet,
    pub aim_confirmed: bool,
    pub post_lock_applied: bool,
}

impl Default for ItemPresentation {
    fn default() -> Self {
        Self::new()
    }
}

impl ItemPresentation {
    pub fn new() -> Self {
        Self {
            now_ms: 0.0,
            poses: ParticipantPoseCache::default(),
            output: ItemPresentationFrameOutput::default(),
            effects: BTreeMap::new(),
            ufos: BTreeMap::new(),
            slots: SlotReadiness::default(),
            post_locks: PostLockWindows::default(),
            aiming: Magnet::default(),
            aim_confirmed: false,
            post_lock_applied: false,
        }
    }

    #[cfg(test)]
    pub fn active_effect_count(&self) -> usize {
        self.effects.len()
    }

    #[cfg(test)]
    pub fn active_ufo_count(&self) -> usize {
        self.ufos.len()
    }

    /// Update the shared race clock and same-World participant pose cache.
    pub fn sync_poses(&mut self, now_ms: f64, poses: ParticipantPoseCache) {
        self.now_ms = now_ms;
        self.poses = poses;
    }

    /// Register a new presentation effect record.
    pub fn spawn_effect(&mut self, record: EffectRecord) {
        self.effects.insert(record.handle, record);
    }

    /// Register a MovingUfo pursuit record.
    pub fn spawn_moving_ufo(&mut self, state: MovingUfoState) {
        self.ufos.insert(state.event_id, state);
    }

    /// Remove a MovingUfo pursuit record (e.g., on hit/blocked).
    pub fn remove_moving_ufo(&mut self, event_id: u32) {
        self.ufos.remove(&event_id);
    }

    /// Remove a specific effect record (e.g., on early escape/blocked/dispose).
    pub fn release_effect(&mut self, handle: u32) {
        self.effects.remove(&handle);
    }

    /// Mutate an existing effect record (e.g., bomb-resolved, rolling-resolved, stun binding).
    pub fn update_effect(&mut self, handle: u32, f: impl FnOnce(&mut EffectRecord)) -> bool {
        let Some(rec) = self.effects.get_mut(&handle) else {
            return false;
        };
        f(rec);
        true
    }

    /// Advance stateful projectiles on the race clock directly in place.
    pub fn advance_projectiles(
        &mut self,
        now_ms: f64,
        poses: ParticipantPoseCache,
    ) -> &[(u32, Vec3)] {
        self.sync_poses(now_ms, poses);
        advance_projectiles_in_place(
            self.now_ms,
            &self.poses,
            &mut self.ufos,
            &mut self.effects,
            &mut self.output,
        );
        &self.output.ai_projectiles
    }

    /// Evaluate expiry, visibility, one-shot hit-SFX triggers, and pre-placed
    /// world matrices directly in place before view rendering.
    pub fn evaluate_before_view(
        &mut self,
        time_ms: f64,
        poses: ParticipantPoseCache,
    ) -> &ItemPresentationFrameOutput {
        self.sync_poses(time_ms, poses);
        evaluate_presentation_in_place(
            self.now_ms,
            &self.poses,
            &mut self.effects,
            &mut self.output,
        );
        &self.output
    }

    /// Project the active aim/magnet target reticle to screen coordinates using
    /// same-World participant poses.
    pub fn project_target_reticle(
        &self,
        target_id: Option<&str>,
        phase_index: i32,
        world_inverse: &Mat4,
        projection: &Mat4,
        width: f64,
        height: f64,
    ) -> ReticleProjection {
        let Some(id) = target_id else {
            return ReticleProjection {
                index: -1,
                visible: false,
                position: [0.0, 0.0, 0.0],
            };
        };
        let Some(entry) = self.poses.poses.get(id) else {
            return ReticleProjection {
                index: -1,
                visible: false,
                position: [0.0, 0.0, 0.0],
            };
        };
        if !entry.present {
            return ReticleProjection {
                index: -1,
                visible: false,
                position: [0.0, 0.0, 0.0],
            };
        }
        project_reticle(
            entry.z_up_position,
            phase_index,
            world_inverse,
            projection,
            width,
            height,
        )
    }

    /// Reset all per-race records and transient timers on scene switch / next race / dispose.
    pub fn dispose(&mut self, now_ms: f64) {
        self.effects.clear();
        self.ufos.clear();
        self.slots.reset();
        self.post_locks.clear();
        self.aiming.cancel(now_ms);
        self.aim_confirmed = false;
        self.post_lock_applied = false;
        self.output.expired.clear();
        self.output.visible.clear();
        self.output.audio_triggers.clear();
        self.output.anchors.clear();
        self.output.ai_projectiles.clear();
    }
}

/// Helper: parse a 16-element matrix from a JSON array, falling back to identity if absent.
pub fn parse_mat4(value: &Value) -> Result<Option<Mat4>, &'static str> {
    if value.is_null() {
        return Ok(None);
    }
    let arr = value.as_array().ok_or("Invalid item matrix")?;
    if arr.len() != 16 {
        return Err("Invalid item matrix length");
    }
    let mut out = [0.0; 16];
    for (i, item) in arr.iter().enumerate() {
        let v = item.as_f64().ok_or("Invalid item matrix element")?;
        if !v.is_finite() {
            return Err("Nonfinite item matrix element");
        }
        out[i] = v;
    }
    Ok(Some(out))
}

/// Helper: parse a 3-element vector from a JSON array.
pub fn parse_vec3(value: &Value) -> Result<Option<Vec3>, &'static str> {
    if value.is_null() {
        return Ok(None);
    }
    let arr = value.as_array().ok_or("Invalid item vector")?;
    if arr.len() != 3 {
        return Err("Invalid item vector length");
    }
    let mut out = [0.0; 3];
    for (i, item) in arr.iter().enumerate() {
        let v = item.as_f64().ok_or("Invalid item vector element")?;
        if !v.is_finite() {
            return Err("Nonfinite item vector element");
        }
        out[i] = v;
    }
    Ok(Some(out))
}

pub fn identity_mat4() -> Mat4 {
    IDENTITY_MAT4
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translation_mat4(x: f64, y: f64, z: f64) -> Mat4 {
        [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
        ]
    }

    #[test]
    fn slot_readiness_and_post_lock_gating_follow_timer_boundaries() {
        let mut slots = SlotReadiness::default();
        slots.set_deadlines(vec![1500.0, 0.0]);
        assert!(!slots.is_ready(0, 1499.0));
        assert!(slots.is_ready(0, 1500.0));
        assert!(slots.is_ready(1, 0.0));
        // HUD hides slot while now <= deadline (strictly later)
        assert_eq!(slots.visible_slots(&[8, 10], 1500.0), vec![-1, 10]);
        assert_eq!(slots.visible_slots(&[8, 10], 1501.0), vec![8, 10]);
        slots.reset();
        assert_eq!(slots.visible_slots(&[8, 10], 0.0), vec![8, 10]);

        let mut locks = PostLockWindows::default();
        locks.enter(1, 1000.0, 5000.0).unwrap(); // unlocks at 4000
        assert!(!locks.blocked(999.0));
        assert!(locks.blocked(1000.0));
        assert!(locks.blocked(3999.0));
        assert!(!locks.blocked(4000.0));
    }

    #[test]
    fn rocket_waterfly_and_waterbomb_trajectories_follow_flight_curves() {
        // WaterBomb: <= half-life slides, > half-life snaps to destination.
        let src = translation_mat4(10.0, 20.0, 0.0);
        let mut wb = ItemFlightState::new(
            FlightKind::WaterBomb,
            100.0,
            1000.0,
            src,
            Some([50.0, 60.0, 2.0]),
        )
        .unwrap();
        let m_early = wb.update(300.0, &src, None);
        // launch = src - col1*2 = (10, 18, 0); elapsed=200 => offset=6 => (10, 12, 0)
        assert!((m_early[12] - 10.0).abs() < 1e-5);
        assert!((m_early[13] - 12.0).abs() < 1e-5);
        let m_late = wb.update(601.0, &src, None);
        assert_eq!([m_late[12], m_late[13], m_late[14]], [50.0, 60.0, 2.0]);

        // Rocket: recurrent base + parabolic height + tangent basis.
        let tgt = translation_mat4(10.0, 120.0, 0.0);
        let mut r = ItemFlightState::new(FlightKind::Rocket, 0.0, 1000.0, src, None).unwrap();
        let m_mid = r.update_rocket(500.0, Some(&tgt));
        assert!(m_mid[14] > 3.5); // parabolic peak 3 + 1 = 4
                                  // Idempotent for same tick
        assert_eq!(r.update_rocket(500.0, Some(&tgt)), m_mid);

        // WaterFly: rises before 400ms, cubic Bézier afterwards.
        let mut wf = ItemFlightState::new(FlightKind::WaterFly, 0.0, 1400.0, src, None).unwrap();
        let m_rise = wf.update(200.0, &src, Some(&tgt));
        assert!(m_rise[14] > 1.5 && m_rise[14] < 2.0);
        let m_fly = wf.update(900.0, &src, Some(&tgt));
        assert!(m_fly[14] > 4.0); // cubic + parabolic height peak ~5
    }

    #[test]
    fn moving_ufo_pursuit_advances_on_race_clock() {
        let mut ufo = MovingUfoState::new(7, "p1".into(), [0.0, 0.0, 0.0], 1000.0, 5000.0).unwrap();
        let p1 = ufo.update(1500.0, [100.0, 0.0, 0.0]);
        assert!(p1[0] > 10.0);
        assert!(p1[1] != 0.0); // lateral weave
                               // Same timestamp is a no-op
        assert_eq!(ufo.update(1500.0, [100.0, 0.0, 0.0]), p1);
    }

    #[test]
    fn evaluates_attachments_audio_triggers_projectiles_and_disposes_cleanly() {
        let mut pres = ItemPresentation::new();
        let mut poses = ParticipantPoseCache::default();
        poses.poses.insert(
            "p1".into(),
            ParticipantPoseEntry {
                anchor_upright: translation_mat4(5.0, 6.0, 7.0),
                anchor_raw: translation_mat4(5.0, 6.0, 7.0),
                z_up_position: [5.0, 7.0, -6.0],
                present: true,
            },
        );
        poses.poses.insert(
            "p2".into(),
            ParticipantPoseEntry {
                anchor_upright: translation_mat4(50.0, 60.0, 0.0),
                anchor_raw: translation_mat4(50.0, 60.0, 0.0),
                z_up_position: [50.0, 0.0, -60.0],
                present: true,
            },
        );

        // 1. FollowPlayer shield aura with queued hit-SFX (starts at 100ms, expires at 500ms)
        pres.spawn_effect(EffectRecord {
            handle: 1,
            event_id: 10,
            player: "p1".into(),
            target_player: None,
            at: 100.0,
            until: 500.0,
            in_world: false,
            rolling_pending: false,
            anchor: IDENTITY_MAT4,
            anchor_mode: AnchorMode::FollowPlayer {
                upright: true,
                freeze: false,
                anchored: false,
            },
            audio_pending: true,
        });

        // 2. Rocket projectile from p1 -> p2
        let rocket = ItemFlightState::new(
            FlightKind::Rocket,
            100.0,
            1000.0,
            translation_mat4(5.0, 6.0, 7.0),
            None,
        )
        .unwrap();
        pres.spawn_effect(EffectRecord {
            handle: 2,
            event_id: 11,
            player: "p1".into(),
            target_player: Some("p2".into()),
            at: 100.0,
            until: 1100.0,
            in_world: true,
            rolling_pending: false,
            anchor: rocket.matrix,
            anchor_mode: AnchorMode::Projectile(rocket),
            audio_pending: false,
        });

        // Before start (50ms): neither visible, audio not triggered.
        let f0 = pres.evaluate_before_view(50.0, poses.clone());
        assert!(f0.visible.is_empty());
        assert!(f0.audio_triggers.is_empty());

        // At 200ms: advance projectiles + evaluate -> both visible, audio triggers ONCE for handle 1.
        pres.advance_projectiles(200.0, poses.clone());
        let f1 = pres.evaluate_before_view(200.0, poses.clone());
        assert_eq!(f1.audio_triggers, vec![1]);
        assert!(f1.visible.contains(&1) && f1.visible.contains(&2));
        let (_, anchor1, world1) = f1.anchors.iter().find(|(h, _, _)| *h == 1).unwrap();
        assert_eq!([anchor1[12], anchor1[13], anchor1[14]], [5.0, 6.0, 7.0]);
        assert_eq!(*world1, place_world_matrix(*anchor1));
        assert_eq!([world1[12], world1[13], world1[14]], [5.0, 7.0, -6.0]);

        // At 300ms: audio does NOT trigger a second time.
        let f2 = pres.evaluate_before_view(300.0, poses.clone());
        assert!(f2.audio_triggers.is_empty());

        // At 500ms: handle 1 expires and despawns; handle 2 remains alive.
        let f3 = pres.evaluate_before_view(500.0, poses.clone());
        assert_eq!(f3.expired, vec![1]);
        assert_eq!(pres.active_effect_count(), 1);

        // Dispose cleans up all remaining entities and state.
        pres.dispose(600.0);
        assert_eq!(pres.active_effect_count(), 0);
        assert_eq!(pres.active_ufo_count(), 0);
    }

    #[test]
    fn waterfly_without_a_caster_rises_at_the_fixed_start_and_targets_local() {
        let mut pres = ItemPresentation::new();
        let start = translation_mat4(5., 6., 7.);
        let mut poses = ParticipantPoseCache {
            fallback_raw: start,
            ..Default::default()
        };
        let local_pose = |x| ParticipantPoseEntry {
            anchor_raw: translation_mat4(x, 60., 0.),
            anchor_upright: translation_mat4(x, 60., 0.),
            z_up_position: [x, 0., -60.],
            present: true,
        };
        poses.poses.insert("local".into(), local_pose(50.));
        let flight = ItemFlightState::new(FlightKind::WaterFly, 0., 2000., start, None).unwrap();
        pres.spawn_effect(EffectRecord {
            handle: 1,
            event_id: 1,
            player: "__stage_launcher__".into(),
            target_player: Some("local".into()),
            at: 0.,
            until: 2000.,
            in_world: true,
            rolling_pending: false,
            anchor: flight.matrix,
            anchor_mode: AnchorMode::Projectile(flight),
            audio_pending: false,
        });
        let initial = pres.evaluate_before_view(100., poses.clone()).anchors[0].1;
        assert_eq!(&initial[12..14], &[5., 6.]);
        poses.poses.insert("local".into(), local_pose(90.));
        let risen = pres.evaluate_before_view(300., poses.clone()).anchors[0].1;
        assert_eq!(&risen[12..14], &[5., 6.]);
        assert!(risen[14] > initial[14]);
        let approaching = pres.evaluate_before_view(1999., poses).anchors[0].1;
        assert!((approaching[12] - 90.).abs() < 1.);
    }

    #[test]
    fn remote_lift_keeps_fired_scene_on_its_ground_anchor() {
        let mut presentation = ItemPresentation::new();
        let ground = translation_mat4(4., 5., 2.);
        presentation.spawn_effect(EffectRecord {
            handle: 1,
            event_id: 9,
            player: "ai-0".into(),
            target_player: None,
            at: 10000.,
            until: 12500.,
            in_world: true,
            rolling_pending: false,
            anchor: ground,
            anchor_mode: AnchorMode::FollowPlayer {
                upright: true,
                freeze: true,
                anchored: true,
            },
            audio_pending: false,
        });
        let lifted = translation_mat4(4., 5., 8.);
        let mut poses = ParticipantPoseCache::default();
        poses.poses.insert(
            "ai-0".into(),
            ParticipantPoseEntry {
                anchor_upright: lifted,
                anchor_raw: lifted,
                z_up_position: [4., 8., -5.],
                present: true,
            },
        );
        assert_eq!(
            presentation
                .evaluate_before_view(10600., poses.clone())
                .anchors[0]
                .1,
            ground
        );
        assert_eq!(
            presentation.evaluate_before_view(12500., poses).expired,
            vec![1]
        );
    }
}

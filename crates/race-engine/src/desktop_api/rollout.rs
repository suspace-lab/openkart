//! Immutable driving and display samples for training, the native grid and
//! remote observers. Capturing one does not consume presentation events.
use super::HeadlessRaceHost;
use crate::{race_lifecycle as life, race_protocol::InputFrame, RuntimeError};
pub use life::orchestrator::RiderPose;
pub use life::practice::RolloutCheckpoint;
use openkart_rules::slipstream::Output as DraftOutput;
use openkart_simulation::app_runtime::{
    physics::PhysicsRead, DriftPose, DriftSurface, DriftTimeline,
};

// Only the live actor and camera's variable physics columns. Chassis tuning
// stays on the admitted vehicle. Overlaying this read-only sample lets every
// car use the same animation, suspension and follow-camera computations.
const MOTION_VALUES: [usize; 19] = [
    32 + 52,
    387,
    32 + 25,
    281,
    32 + 59, // rider motion
    210,
    211,
    212,
    213,
    32 + 24,
    224, // wheels and steering
    424,
    425,
    426, // booster
    32 + 63,
    32 + 20,
    265,
    266,
    348, // camera
];
const MOTION_FLAGS: [usize; 5] = [6, 18, 19, 22, 25];

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KartMotion {
    values: [f64; MOTION_VALUES.len()],
    flags: [u8; MOTION_FLAGS.len()],
}

impl KartMotion {
    pub(crate) fn capture(values: &[f64; 512], flags: &[u8; 36]) -> Self {
        Self {
            values: MOTION_VALUES.map(|i| values[i]),
            flags: MOTION_FLAGS.map(|i| flags[i]),
        }
    }

    pub(crate) fn apply(&self, values: &mut [f64; 512], flags: &mut [u8; 36]) {
        for (i, value) in MOTION_VALUES.into_iter().zip(self.values) {
            values[i] = value;
        }
        for (i, flag) in MOTION_FLAGS.into_iter().zip(self.flags) {
            flags[i] = flag;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TeamNitroFrame {
    /// The displayed kart gauge moves toward its team's queued targets.
    pub ratio: f64,
    pub settled_at_ms: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RolloutFrame {
    /// Local presentation only. Never changes a replay or network payload.
    #[serde(skip)]
    pub pose_clock: Option<(u32, f64)>,
    /// Local lesson adjudication only, sampled before the next grid step.
    #[serde(skip)]
    pub left_course: bool,
    /// Discrete driving feedback for projected HUDs. Older presentation
    /// frames omit the flag, as do new frames when the cue is inactive.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub small_boost_ready: bool,
    /// Same-step force and feedback. Trails and timers stay in the grid checkpoint.
    #[serde(default, skip_serializing_if = "DraftOutput::is_idle")]
    pub draft: DraftOutput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_nitro: Option<TeamNitroFrame>,
    /// Authoritative wheel, road and dual-booster decisions for projected FX.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_surface: Option<DriftSurface>,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub right: [f64; 3],
    pub forward: [f64; 3],
    pub up: [f64; 3],
    pub camera_mode: u32,
    pub average_wheel_hit_normal: [f64; 3],
    pub slots: [f64; 3],
    pub speed_kmh: f64,
    pub gauge_ratio: f64,
    pub booster_state: u32,
    pub wheel_contact: bool,
    pub drifting: bool,
    pub crashes: u32,
    pub lap: u32,
    pub section: u32,
    pub continuous_distance: f64,
    pub time_ms: f64,
    pub countdown_step: u32,
    pub countdown_start_ms: Option<f64>,
    pub phase: u32,
    pub elapsed_ms: f64,
    pub finish_ms: Option<f64>,
    pub wrong_way: bool,
    pub reset_kart_action: bool,
    #[serde(default)]
    pub rider: Option<RiderPose>,
    #[serde(default)]
    pub motion: Option<KartMotion>,
    #[serde(default)]
    pub best_lap_ms: f64,
    #[serde(default)]
    pub local_distance: f64,
    #[serde(default)]
    pub completed_distance: f64,
    #[serde(default)]
    pub slot_count: u32,
    #[serde(default)]
    pub slot_disabled: [bool; 3],
    #[serde(default)]
    pub slot_window_start_ms: f64,
}

impl HeadlessRaceHost {
    pub fn prepare_rollout(&mut self, course: &mut super::SharedCourse, static_scene: Option<u32>) {
        course.share(&mut self.world);
        if let Some(scene) = static_scene {
            // Static geometry has already been admitted to the physics and
            // route owners. No scene sampling occurs on this path.
            let session = self.world.resource::<crate::simulation::Owner>().generation;
            crate::asset_core_scene::release_bank(&mut self.world, session, scene);
            openkart_simulation::app_runtime::scenes::dispose(&mut self.world, scene);
        }
        self.solo = Some(Box::new(life::orchestrator::native_phase::SoloAccess::new(
            &mut self.world,
        )));
    }
    pub fn restart_rollout(&mut self, session: u32, race: u32) -> Result<(), RuntimeError> {
        let control = crate::race_protocol::ControlFrame::decode(&[3., 0., 0., 0., 0.])?;
        life::orchestrator::control_typed(&mut self.world, session, race, &control)?;
        Ok(())
    }

    pub fn capture_rollout(
        &self,
        session: u32,
        race: u32,
    ) -> Result<RolloutCheckpoint, RuntimeError> {
        RolloutCheckpoint::capture(&self.world, session, race)
    }

    pub fn restore_rollout(
        &mut self,
        session: u32,
        race: u32,
        checkpoint: &RolloutCheckpoint,
    ) -> Result<(), RuntimeError> {
        checkpoint.restore(&mut self.world, session, race)
    }

    /// Only for dedicated training worlds. Do not interleave with presentation.
    pub fn advance_rollout(
        &mut self,
        session: u32,
        race: u32,
        packet: &[f64],
        wrong_way: bool,
    ) -> Result<RolloutFrame, RuntimeError> {
        let input = InputFrame::decode(packet, false)?;
        let solo = self.solo.as_mut().ok_or("Missing training owner")?;
        crate::engine_frame::rollout(&mut self.world, session, race, |world| {
            let frame = solo.advance(world, session, race, &input, wrong_way)?;
            crate::race_frame::training_slots(world, session, race, frame.section as usize)?;
            Ok(frame)
        })
    }
}

impl RolloutFrame {
    pub(crate) fn projected_fx(&self) -> (DriftTimeline, (DriftPose, DriftSurface)) {
        let mut v = [0.; 512];
        let mut flags = [0; 36];
        if let Some(m) = self.motion {
            m.apply(&mut v, &mut flags);
        }
        let state = self.booster_state;
        let pose = DriftPose {
            position: self.position,
            right: self.right,
            forward: self.forward,
            up: self.up,
            velocity: self.velocity,
            drifting: self.drifting,
        };
        // Older frames only carry enough information to approximate wheel contact.
        let surface = self.drift_surface.unwrap_or_else(|| DriftSurface {
            blocked: std::array::from_fn(|i| {
                !self.wheel_contact
                    || (self.motion.is_some() && !(v[212 + i] > 0.3 && v[212 + i] < 1.))
            }),
            slip: false,
            mode: if matches!(v[95] as u32, 2 | 3) { 2 } else { 0 },
            normal: self.drifting
                && self.wheel_contact
                && self.speed_kmh > 50.
                && self
                    .velocity
                    .iter()
                    .zip(self.forward)
                    .map(|(x, y)| x * y)
                    .sum::<f64>()
                    > 0.,
            dual_team: false,
        });
        (
            DriftTimeline {
                state,
                mode: v[426] as u32,
                exceed: flags[6] != 0,
                team: state == 4 || (state == 10 && surface.dual_team),
            },
            (pose, surface),
        )
    }

    pub fn valid_presentation(&self) -> bool {
        self.slot_count <= 3
            && self.draft.is_valid()
            && self.team_nitro.is_none_or(|team| {
                (0. ..=1.).contains(&team.ratio) && f64::from(team.settled_at_ms) <= self.time_ms
            })
            && self.drift_surface.is_none_or(|surface| surface.mode <= 2)
            && [
                self.best_lap_ms,
                self.local_distance,
                self.completed_distance,
                self.slot_window_start_ms,
            ]
            .into_iter()
            .all(f64::is_finite)
            && self.rider.is_none_or(|p| {
                p.visual_mode <= 3
                    && matches!(p.finish_motion, 0 | 12 | 13)
                    && p.scale
                        .into_iter()
                        .chain(p.secondary)
                        .chain(p.affect.into_iter().flatten())
                        .all(f64::is_finite)
            })
            && self
                .motion
                .is_none_or(|m| m.values.into_iter().all(f64::is_finite))
    }

    pub(crate) fn project(
        frame: &crate::race_protocol::FrameResult,
        physics: PhysicsRead<'_>,
        (camera_mode, rider): (u32, RiderPose),
        count: usize,
        mut wrong_way: bool,
    ) -> Self {
        let route = frame.driver.route;
        let phase = frame.life[0] as u32;
        let finished = matches!(phase, 3 | 4) || frame.life[3] > 0.;
        let elapsed_ms = frame.elapsed.max(0.);
        let finish_ms = finished.then(|| {
            frame
                .actions
                .iter()
                .find(|a| a[0] == 13.)
                .map_or(elapsed_ms, |a| a[1])
        });
        let reset_kart_action = frame.actions.iter().any(|a| a[0] == 17.);
        for effect in &frame.driver.effects {
            if effect[0] == 11. {
                wrong_way = effect[2] == 1.;
            }
        }
        let a = physics.numbers();
        let vector = |i: usize| [a[i], a[i + 1], a[i + 2]];
        let mut slots = [0.; 3];
        slots[..count].copy_from_slice(&a[240..240 + count]);
        let (drifting, crashes) = physics.driving_events();
        Self {
            pose_clock: None,
            left_course: physics.left_course(),
            draft: DraftOutput::default(),
            team_nitro: physics
                .team_nitro()
                .map(|(ratio, settled_at_ms)| TeamNitroFrame {
                    ratio,
                    settled_at_ms,
                }),
            small_boost_ready: physics.driving_feedback().small_boost_ready,
            drift_surface: physics.drift_surface(),
            position: vector(0),
            velocity: vector(3),
            right: vector(9),
            forward: vector(12),
            up: vector(15),
            camera_mode,
            average_wheel_hit_normal: vector(195),
            rider: Some(rider),
            motion: Some(KartMotion::capture(a, physics.flags())),
            best_lap_ms: frame.life[5].max(0.),
            local_distance: route[2],
            completed_distance: route[3],
            slot_count: count as u32,
            slot_disabled: std::array::from_fn(|i| i < count && a[245 + i] != 0.),
            slot_window_start_ms: crate::race_frame::slot_window_start_ms(a),
            slots,
            speed_kmh: a[32 + 57].max(0.),
            gauge_ratio: a[223].clamp(0., 1.),
            booster_state: a[32 + 35] as u32,
            wheel_contact: a[222] != 0.,
            drifting,
            crashes,
            lap: (route[1] as u32).max(1).max(frame.life[6] as u32),
            section: route[0] as u32,
            continuous_distance: route[4],
            time_ms: frame.time,
            countdown_step: frame.life[1] as u32,
            countdown_start_ms: openkart_race_hud::presentation::CountdownDisplay::scheduled_start(
                phase,
                frame.life[1] as u32,
                frame.life[2],
            ),
            phase,
            elapsed_ms,
            finish_ms,
            wrong_way: wrong_way && !reset_kart_action && !finished,
            reset_kart_action,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnected_projection_preserves_authoritative_drift_fx() {
        let mut v = [0.; 512];
        v[212..214].fill(0.5);
        v[426] = 3.;
        let surface = DriftSurface {
            blocked: [true, false],
            slip: true,
            mode: 1,
            normal: false,
            dual_team: true,
        };
        let frame = RolloutFrame {
            booster_state: 10,
            speed_kmh: 72.,
            velocity: [20., 0., 0.],
            forward: [1., 0., 0.],
            wheel_contact: true,
            drifting: true,
            motion: Some(KartMotion::capture(&v, &[0; 36])),
            drift_surface: Some(surface),
            ..Default::default()
        };
        let wire = serde_json::to_value(frame).unwrap();
        let mut legacy = wire.clone();
        legacy.as_object_mut().unwrap().remove("drift_surface");
        let legacy = serde_json::from_value::<RolloutFrame>(legacy).unwrap();
        let (timeline, (_, fallback)) = legacy.projected_fx();
        assert_eq!(legacy.drift_surface, None);
        assert_eq!(fallback.blocked, [false; 2]);
        assert!(!fallback.slip);
        assert_eq!(fallback.mode, 0);
        assert!(fallback.normal);
        assert!(!timeline.team);
        assert!(
            RolloutFrame {
                booster_state: 4,
                ..legacy
            }
            .projected_fx()
            .0
            .team
        );

        let resumed = serde_json::from_value::<RolloutFrame>(wire).unwrap();
        assert!(resumed.valid_presentation());
        let (timeline, (_, projected)) = resumed.projected_fx();
        assert_eq!(projected, surface);
        assert_eq!(
            timeline,
            DriftTimeline {
                state: 10,
                mode: 3,
                exceed: false,
                team: true,
            }
        );
        let normal_dual = RolloutFrame {
            drift_surface: Some(DriftSurface {
                dual_team: false,
                ..surface
            }),
            ..resumed
        };
        assert!(!normal_dual.projected_fx().0.team);
        let invalid = RolloutFrame {
            drift_surface: Some(DriftSurface { mode: 3, ..surface }),
            ..resumed
        };
        assert!(!invalid.valid_presentation());
    }

    #[test]
    fn projected_motion_is_optional_and_validated_before_display() {
        let frame = RolloutFrame::default();
        let mut legacy = serde_json::to_value(frame).unwrap();
        let local = RolloutFrame {
            pose_clock: Some((7, 112.)),
            drift_surface: Some(DriftSurface {
                blocked: [true, false],
                slip: false,
                mode: 0,
                normal: true,
                dual_team: true,
            }),
            ..frame
        };
        let mut projection = serde_json::to_value(local).unwrap();
        assert_eq!(
            projection.as_object_mut().unwrap().remove("drift_surface"),
            Some(serde_json::to_value(local.drift_surface.unwrap()).unwrap())
        );
        assert_eq!(projection, legacy);
        assert!(legacy.get("small_boost_ready").is_none());
        let ready = RolloutFrame {
            small_boost_ready: true,
            ..frame
        };
        let wire = serde_json::to_value(ready).unwrap();
        assert_eq!(wire["small_boost_ready"], true);
        assert_eq!(serde_json::from_value::<RolloutFrame>(wire).unwrap(), ready);
        let mut flags = [0; 36];
        flags[6] = 1;
        let mut v = [0.; 512];
        v[426] = 3.;
        let dual = RolloutFrame {
            booster_state: 10,
            motion: Some(KartMotion::capture(&v, &flags)),
            ..local
        };
        assert_eq!(
            dual.projected_fx().0,
            DriftTimeline {
                state: 10,
                mode: 3,
                exceed: true,
                team: true
            }
        );
        for field in [
            "rider",
            "motion",
            "slot_count",
            "slot_disabled",
            "slot_window_start_ms",
            "best_lap_ms",
            "local_distance",
            "completed_distance",
        ] {
            legacy.as_object_mut().unwrap().remove(field);
        }
        assert_eq!(
            serde_json::from_value::<RolloutFrame>(legacy).unwrap(),
            frame
        );
        let mut values = [0.; 512];
        values[210] = f64::NAN;
        assert!(!RolloutFrame {
            motion: Some(KartMotion::capture(&values, &[0; 36])),
            ..frame
        }
        .valid_presentation());
    }
}

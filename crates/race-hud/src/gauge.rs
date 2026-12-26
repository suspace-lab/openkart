//! Pure drift/boost gauge state, pulse timing, and HT charge marker math.

fn f(v: f64) -> f64 {
    v as f32 as f64
}

use crate::sine::native_sine;

/// Gauge alpha pulse state mirroring the original flat gauge controller.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GaugePulse {
    pub main_ratio: f64,
    pub instant_ratio: f64,
    pub deadline_ms: u32,
}

pub fn create_gauge_pulse() -> GaugePulse {
    GaugePulse::default()
}

pub fn gauge_pulse_alpha(time: u32) -> Result<u32, String> {
    let angle = f(f(f64::from(time)) * f(0.0025));
    let sine = f(native_sine(angle)?);
    Ok((f(f(f(sine.abs()) * f(255.0))) as i64 as u32) & 255)
}

/// Updates the flat gauge pulse. Returns the next state and marker alpha.
pub fn update_gauge_pulse(
    state: GaugePulse,
    time: u32,
    main: f64,
    instant: f64,
    tachometer: &str,
) -> Result<(GaugePulse, u32), String> {
    if !main.is_finite() || !instant.is_finite() {
        return Err("Invalid flat gauge pulse ratio".into());
    }
    let scale = f(if tachometer == "V1GenTacho" {
        0.99000001
    } else {
        1.0
    });
    let main_ratio = f(f(main) * scale);
    let instant_ratio = f(f(instant) * scale);
    let mut deadline = state.deadline_ms;
    if state.main_ratio != main_ratio || state.instant_ratio != instant_ratio {
        deadline = u32::MAX;
    }
    if deadline == u32::MAX {
        deadline = time.wrapping_add(1000);
    }
    let next = GaugePulse {
        main_ratio,
        instant_ratio,
        deadline_ms: if deadline == 0 || time >= deadline {
            0
        } else {
            deadline
        },
    };
    let alpha = if deadline == 0 || time >= deadline {
        255
    } else {
        gauge_pulse_alpha(time)?
    };
    Ok((next, alpha))
}

/// Animation controller for a full boost gauge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoostGaugeController {
    pub pulse: GaugePulse,
    pub full_anchor_ms: u32,
    pub main_full_active: bool,
    pub team_full_active: bool,
    pub team_full_anchor_ms: u32,
}

impl Default for BoostGaugeController {
    fn default() -> Self {
        Self {
            pulse: create_gauge_pulse(),
            full_anchor_ms: 0,
            main_full_active: false,
            team_full_active: false,
            team_full_anchor_ms: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoostGaugeFrame {
    pub ratio: f64,
    pub full_visible: bool,
    pub full_alpha: u32,
}

impl BoostGaugeFrame {
    pub fn from_team_settlement(tick: u32, settled_at: u32, ratio: f64) -> Self {
        let elapsed = tick.wrapping_sub(settled_at);
        if settled_at != 0 && elapsed < 1000 {
            Self::draining(elapsed)
        } else {
            Self {
                ratio,
                full_visible: false,
                full_alpha: 255,
            }
        }
    }

    fn draining(elapsed: u32) -> Self {
        let remaining = f(1.0 - f(f(f64::from(elapsed)) / 1000.0)).max(0.0);
        let wave =
            f(native_sine(f(f(f64::from(elapsed)) * f(0.005)))
                .expect("elapsed is below one second"));
        Self {
            ratio: remaining,
            full_visible: true,
            full_alpha: (f(f(wave.abs()) * 255.0) as i64 as u32) & 255,
        }
    }
}

impl BoostGaugeController {
    pub fn request_main_full(&mut self) {
        self.main_full_active = true;
        self.full_anchor_ms = 0;
    }

    pub fn request_team_full(&mut self) {
        self.team_full_active = true;
        self.team_full_anchor_ms = 0;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn full_frame(active: &mut bool, anchor: &mut u32, tick: u32, ratio: f64) -> BoostGaugeFrame {
        if !*active {
            return BoostGaugeFrame {
                ratio,
                full_visible: false,
                full_alpha: 255,
            };
        }
        if *anchor == 0 {
            *anchor = tick;
        }
        let elapsed = tick.wrapping_sub(*anchor);
        if elapsed >= 1000 {
            *active = false;
            *anchor = 0;
            return BoostGaugeFrame {
                ratio: 0.0,
                full_visible: false,
                full_alpha: 255,
            };
        }
        BoostGaugeFrame::draining(elapsed)
    }

    pub fn main_frame(&mut self, tick: u32, ratio: f64) -> Result<BoostGaugeFrame, String> {
        if !ratio.is_finite() {
            return Err("Invalid boost gauge ratio".into());
        }
        Ok(Self::full_frame(
            &mut self.main_full_active,
            &mut self.full_anchor_ms,
            tick,
            ratio,
        ))
    }

    pub fn team_frame(&mut self, tick: u32, ratio: f64) -> Result<BoostGaugeFrame, String> {
        if !ratio.is_finite() {
            return Err("Invalid team boost gauge ratio".into());
        }
        Ok(Self::full_frame(
            &mut self.team_full_active,
            &mut self.team_full_anchor_ms,
            tick,
            ratio,
        ))
    }
}

/// HT BGP charge pose ported from the renderer's authored charge math.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HtChargePose {
    pub right: f64,
    pub u: f64,
    pub position: [f64; 3],
    pub height: f64,
}

pub fn ht_charge_pose(ratio: f64, team: bool) -> Result<HtChargePose, String> {
    if !ratio.is_finite() || !(0.0..=1.0).contains(&ratio) {
        return Err("Invalid HT charge ratio".into());
    }
    let r = f(ratio);
    let right = f(192.0 * r - 96.0);
    let height = if team {
        if right < f(-91.7) {
            r
        } else if right > f(91.7) {
            f(1.0 - r)
        } else {
            1.0
        }
    } else if r < f(0.047) {
        r
    } else if r < f(0.31) {
        1.0
    } else if r < f(0.6) {
        f(0.8)
    } else if r < f(0.677) {
        1.0
    } else if r < f(0.93) {
        1.0
    } else {
        0.5
    };
    Ok(HtChargePose {
        right,
        u: f((right + 128.0) / 256.0),
        position: [
            right.min(91.0),
            if team && r > f(0.31) && r < f(0.668) {
                -2.0
            } else {
                0.0
            },
            0.0,
        ],
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_marks_changes_with_a_one_second_deadline_and_alpha() {
        let state = create_gauge_pulse();
        let (next, alpha) = update_gauge_pulse(state, 100, 0.5, 0.0, "MqTacho").unwrap();
        assert_eq!(next.main_ratio, 0.5);
        assert_eq!(next.deadline_ms, 1100);
        assert_eq!(alpha, gauge_pulse_alpha(100).unwrap());
        let (expired, alpha) = update_gauge_pulse(next, 1200, 0.5, 0.0, "MqTacho").unwrap();
        assert_eq!(expired.deadline_ms, 0);
        assert_eq!(alpha, 255);
        assert!(update_gauge_pulse(state, 0, f64::NAN, 0.0, "MqTacho").is_err());
    }

    #[test]
    fn boost_gauge_full_animation_decays_and_expires_after_one_second() {
        let mut controller = BoostGaugeController::default();
        controller.request_main_full();
        let start = controller.main_frame(500, 1.0).unwrap();
        assert!(start.full_visible);
        assert!((start.ratio - 1.0).abs() < 1e-9);
        let half = controller.main_frame(1000, 1.0).unwrap();
        assert!(half.full_visible);
        assert!((half.ratio - 0.5).abs() < 1e-6);
        let end = controller.main_frame(1500, 1.0).unwrap();
        assert!(!end.full_visible);
        assert_eq!(end.ratio, 0.0);
        assert_eq!(end.full_alpha, 255);
    }

    #[test]
    fn ht_charge_pose_preserves_authored_notches() {
        assert_eq!(
            ht_charge_pose(0.0, false).unwrap(),
            HtChargePose {
                right: -96.0,
                u: 0.125,
                position: [-96.0, 0.0, 0.0],
                height: 0.0
            }
        );
        let half = ht_charge_pose(0.5, false).unwrap();
        assert_eq!(half.position, [0.0, 0.0, 0.0]);
        assert_eq!(half.height, 0.800000011920929);
        assert_eq!(
            ht_charge_pose(0.5, true).unwrap().position,
            [0.0, -2.0, 0.0]
        );
        assert!(ht_charge_pose(1.01, false).is_err());
    }
}

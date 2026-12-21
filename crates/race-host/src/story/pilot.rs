//! Headless controller. Only produces ordinary button changes, never writes race state.
use crate::{session::Action, FrameObservation};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

#[derive(Default)]
pub(crate) struct Pilot {
    anchor: Option<([f64; 2], u32)>,
    reversed_until: u32,
    detour_until: u32,
    detour: f64,
    backwards_since: Option<u32>,
}

impl Pilot {
    pub fn lookahead(speed: f64) -> [f64; 2] {
        let near = (speed / 6.).max(20.);
        [near, (near + 12.).max(speed / 1.8)]
    }
    fn reverse(&mut self, now: u32, p: [f64; 2], speed: f64, angle: f64) -> bool {
        if now < self.reversed_until {
            return true;
        }
        if self.reversed_until > 0 {
            // A straight-ahead target may be blocked by scenery. Returning to
            // exactly the same line after reversing just hits the same object.
            self.detour_until = now + 1900;
            self.detour = if self.detour > 0. { -8. } else { 8. };
            self.reversed_until = 0;
            self.anchor = Some((p, now));
            self.backwards_since = None;
            return false;
        }
        if angle.abs() > FRAC_PI_2 && speed < 35. {
            if now.saturating_sub(*self.backwards_since.get_or_insert(now)) >= 400 {
                self.reversed_until = now + 1200;
                return true;
            }
        } else {
            self.backwards_since = None;
        }
        let (q, since) = *self.anchor.get_or_insert((p, now));
        if (p[0] - q[0]).hypot(p[1] - q[1]) > 1. {
            self.anchor = Some((p, now))
        } else if speed < 15. && now.saturating_sub(since) >= 1500 {
            self.reversed_until = now + 1200;
            return true;
        }
        false
    }
    pub fn buttons(
        &mut self,
        obs: &FrameObservation,
        points: [Option<[f64; 3]>; 2],
        cap: f64,
    ) -> Result<Action, String> {
        let [Some(a), Some(b)] = points else {
            return Err("story pilot cannot sample route".into());
        };
        let [x, _, z] = obs.position;
        let angle = |q: [f64; 3]| {
            let dot = |v: [f64; 3]| (q[0] - x) * v[0] + (q[2] - z) * v[2];
            dot(obs.right).atan2(dot(obs.forward))
        };
        let (near, far) = (angle(a), angle(b));
        let speed = obs.speed_kmh;
        if !near.is_finite() || !far.is_finite() || !speed.is_finite() {
            return Err("invalid pilot observation".into());
        }
        let reverse = self.reverse(obs.elapsed_ms as u32, [x, z], speed, near);
        let steering = if reverse {
            -near
        } else if (obs.elapsed_ms as u32) < self.detour_until {
            near + self.detour.atan2((a[0] - x).hypot(a[2] - z))
        } else {
            near
        };
        let length = (a[0] - x).hypot(a[2] - z)
            * (b[0] - x).hypot(b[2] - z)
            * (a[0] - b[0]).hypot(a[2] - b[2]);
        let curvature = if length > 1e-6 {
            2. * ((a[0] - x) * (b[2] - z) - (b[0] - x) * (a[2] - z)).abs() / length
        } else {
            0.
        };
        let corner = if curvature > 1e-6 {
            3.6 * (20. / curvature).sqrt()
        } else {
            cap
        };
        let allowance = |angle: f64| {
            if angle.abs() > FRAC_PI_4 {
                30.
            } else {
                cap / (1. + 2. * angle * angle)
            }
        };
        let target = corner.min(allowance(near)).min(allowance(far)).max(30.);
        Ok(Action {
            forward: !reverse && speed < target,
            brake: reverse || speed > target + 5.,
            left: steering > 0.065,
            right: steering < -0.065,
            ..Default::default()
        })
    }
}

#[test]
fn stuck_reverse_has_a_deadline() {
    let mut pilot = Pilot::default();
    for (time, expected) in [
        (0, false),
        (1499, false),
        (1500, true),
        (2699, true),
        (2700, false),
    ] {
        assert_eq!(pilot.reverse(time, [0.; 2], 0., 0.), expected);
    }
}

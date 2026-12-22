//! The two GoItemCloud2 triangles span a vertical curtain. Test the swept
//! segment, not distance to the emitter or the car at the end of a frame.
use super::*;

pub(super) const SCREEN_MS: u32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Goggles {
    pub trans: f32,
    pub cloud_time: f32,
}

impl Default for Goggles {
    fn default() -> Self {
        Self {
            trans: 0.5,
            cloud_time: 0.7,
        }
    }
}

impl Item {
    pub(super) fn screen_override(self, mode: ItemMode, gear: Accessories) -> Option<u32> {
        let goggles = gear.goggles?;
        let scale = if mode == ItemMode::CrossoverIndi {
            goggles.cloud_time
        } else {
            0.7
        };
        (self == Self::Cloud2).then_some((SCREEN_MS as f32 * scale) as u32)
    }

    pub fn cloud_profile(self) -> Option<usize> {
        match self {
            Self::Cloud2 => Some(0),
            Self::DarkCloud2 => Some(1),
            Self::RainbowCloud2 => Some(2),
            _ => None,
        }
    }
}

impl ItemView {
    pub fn cloud_screen(&self, slot: usize) -> Option<(usize, u32)> {
        let cue = self.cues.iter().rev().find(|e| {
            e.target == slot
                && e.phase == "cloudScreen"
                && e.time <= self.now
                && self.now - e.time < e.cloud_ms.unwrap_or(SCREEN_MS)
        })?;
        Some((cue.item?.cloud_profile()?, cue.time))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cloud {
    right: [f64; 2],
    previous: [Option<Point>; 8],
}

impl Cloud {
    pub(super) fn new(car: &Racer) -> Self {
        let [x, z] = [car.anchor[0], -car.anchor[1]];
        let len = x.hypot(z);
        Self {
            right: if len > 0. {
                [x / len, z / len]
            } else {
                [1., 0.]
            },
            previous: [None; 8],
        }
    }
    pub(super) fn pose(&self, [x, y, z]: Point) -> [f64; 16] {
        let [a, b] = self.right;
        [a, -b, 0., 0., b, a, 0., 0., 0., 0., 1., 0., x, -z, y, 1.]
    }
    pub(super) fn crosses(&mut self, slot: usize, car: &Racer, center: Point) -> bool {
        let before = std::mem::replace(&mut self.previous[slot], car.active.then_some(car.pos));
        car.active && before.is_some_and(|p| self.intersects(p, car.pos, center))
    }
    fn intersects(&self, p: Point, q: Point, center: Point) -> bool {
        let [a, b] = self.right;
        let depth = |v: Point| a * (v[2] - center[2]) - b * (v[0] - center[0]);
        let (start, end) = (depth(p), depth(q));
        if start == 0. || (start > 0. && end > 0.) || (start < 0. && end < 0.) {
            return false;
        }
        let t = start / (start - end);
        let offset = |k: usize| p[k] + (q[k] - p[k]) * t - center[k];
        (a * offset(0) + b * offset(2)).abs() < 20. && (-1. ..=4.).contains(&offset(1))
    }
}

#[test]
fn segment_must_cut_the_curtain() {
    let c = Cloud {
        right: [1., 0.],
        previous: [None; 8],
    };
    let cross = |x, y| c.intersects([x, y, -6.], [x, y, 3.], [0.; 3]);
    assert!(cross(19.99, 0.) && cross(0., 4.));
    assert!(!cross(20., 0.) && !cross(0., 4.1) && !cross(0., -1.01));
    assert!(!c.intersects([0., 1., 0.], [4., 1., 0.], [0.; 3]));
}

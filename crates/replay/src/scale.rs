//! Clocked vehicle scale sampling for remote drivers and live replay.

use openkart_simulation::{event_scale, flatten_restore};

fn f(value: f64) -> f64 {
    value as f32 as f64
}

pub enum ScaleEffect {
    Reset,
    Flatten(u32),
    Grow { start: [f64; 3], percent: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaleGrowth {
    pub at_ms: f64,
    pub start: [f64; 3],
    pub target: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaleSnapshot {
    pub body: f64,
    pub main: [f64; 3],
    pub flatten: [f64; 3],
    pub growth: Option<ScaleGrowth>,
    pub restore: Option<f64>,
}

#[derive(Clone)]
pub struct Scale {
    body: f64,
    main: [f64; 3],
    flatten: [f64; 3],
    growth: Option<ScaleGrowth>,
    restore: Option<f64>,
}
impl Scale {
    pub fn new(body: f64) -> Self {
        Self {
            body,
            main: [1.; 3],
            flatten: [1.; 3],
            growth: None,
            restore: None,
        }
    }
    pub fn receive(&mut self, event: ScaleEffect, time: f64) {
        match event {
            ScaleEffect::Reset => {
                self.main = [1.; 3];
                self.flatten = [1.; 3];
                self.growth = None;
                self.restore = None;
            }
            ScaleEffect::Flatten(mode) => self.flatten_mode(mode, time),
            ScaleEffect::Grow { start, percent } => {
                let target = f(f(percent) / f(100.));
                self.growth = Some(ScaleGrowth {
                    at_ms: time,
                    start,
                    target: [target; 3],
                });
            }
        }
    }
    pub fn flatten_mode(&mut self, mode: u32, time: f64) {
        if mode == 0 {
            if self.flatten.contains(&f(0.2)) {
                self.restore = Some(time);
            }
        } else {
            self.flatten = [
                f(if mode == 2 { 0.2 } else { 1.2 }),
                f(if mode == 3 { 0.2 } else { 1.2 }),
                f(if mode == 1 { 0.2 } else { 1.2 }),
            ];
        }
    }
    pub fn update(&mut self, time: f64) {
        if let Some(growth) = self.growth {
            let elapsed = time - growth.at_ms;
            self.main = event_scale(growth.start, growth.target, elapsed.clamp(0., 950.));
            if elapsed > 950. {
                self.growth = None;
            }
        }
        if let Some(at) = self.restore {
            self.flatten = flatten_restore((time - at).clamp(0., 600.));
            if self.flatten.iter().all(|v| *v >= 1.) {
                self.flatten = [1.; 3];
                self.restore = None;
            }
        }
    }
    pub fn snapshot(&self) -> ScaleSnapshot {
        ScaleSnapshot {
            body: self.body,
            main: self.main,
            flatten: self.flatten,
            growth: self.growth,
            restore: self.restore,
        }
    }
    pub fn visual(&self) -> [f64; 3] {
        // Round the body scale before flattening.
        let component = |i| {
            f(self.flatten[i]
                * if self.body == 1. {
                    self.main[i]
                } else {
                    f(self.main[i] * self.body)
                })
        };
        [component(0), component(2), component(1)]
    }
}
// Keep the outer-frame curve tables, rounding and anchor completion exact.
// SIMD/curve simplification requires 950/600ms boundary, flatten-mode,
// reliable-order and independent CPU/full-frame GPU checks before changing
// these rules.

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(value: [f64; 3]) -> [u32; 3] {
        value.map(|component| (component as f32).to_bits())
    }

    #[test]
    fn growth_preserves_float_order_axis_mapping_and_completion() {
        let mut scale = Scale::new(1.0132345123);
        scale.receive(
            ScaleEffect::Grow {
                start: [1.; 3],
                percent: 200.,
            },
            12.5,
        );
        scale.receive(ScaleEffect::Flatten(2), 15.);
        scale.update(512.5);
        assert_eq!(
            bits(scale.snapshot().main),
            [0x40124925, 0x40000000, 0x3fdb6db7]
        );
        assert_eq!(bits(scale.visual()), [0x3eed27a0, 0x4005664a, 0x401ba201]);

        scale.update(962.5);
        assert_eq!(scale.snapshot().main, [2.; 3]);
        assert_eq!(scale.snapshot().growth.unwrap().at_ms, 12.5);
        scale.update(962.5001);
        assert_eq!(scale.snapshot().main, [2.; 3]);
        assert_eq!(scale.snapshot().growth, None);
    }

    #[test]
    fn flatten_modes_restore_and_reset_keep_exact_anchors() {
        let mut scale = Scale::new(1.);
        let full = f(1.2);
        let flat = f(0.2);
        for (mode, visual) in [
            (1, [full, flat, full]),
            (2, [flat, full, full]),
            (3, [full, full, flat]),
        ] {
            scale.receive(ScaleEffect::Flatten(mode), 0.);
            assert_eq!(scale.visual(), visual);
        }
        scale.receive(ScaleEffect::Flatten(0), 20.);
        scale.update(120.);
        assert_eq!(scale.visual(), [f(1.4), f(0.6), 1.]);
        scale.update(569.99);
        assert_eq!(scale.snapshot().restore, Some(20.));
        scale.update(570.);
        assert_eq!(scale.snapshot().restore, None);
        assert_eq!(scale.visual(), [1.; 3]);

        scale.receive(ScaleEffect::Flatten(1), 600.);
        scale.receive(ScaleEffect::Flatten(0), 601.);
        scale.receive(
            ScaleEffect::Grow {
                start: [2.; 3],
                percent: 250.,
            },
            602.,
        );
        scale.update(650.);
        scale.receive(ScaleEffect::Reset, 651.);
        scale.update(700.);
        assert_eq!(scale.snapshot(), Scale::new(1.).snapshot());
    }
}

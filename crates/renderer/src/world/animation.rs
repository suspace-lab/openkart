//! FloatTontroller timing and f32 sampling, shared PRS clock semantics.
use openkart_simulation::app_runtime as core;
fn f(v: f64) -> f64 {
    v as f32 as f64
}
#[derive(Clone)]
pub struct Controller {
    pub base: [f64; 3],
    pub kind: u32,
    color: bool,
    pub state: [f64; 10],
    pub keys: Vec<[f64; 4]>,
    pub cursor: usize,
    pub authored: [f64; 2],
}
impl Controller {
    pub fn parse(v: &[f64]) -> Result<Self, &'static str> {
        if v.len() < 17
            || v.iter().any(|v| !v.is_finite())
            || ![0., 1., 3., 10., 11., 13.].contains(&v[3])
            || v[4] < 1.
            || v[4] > 100000.
            || v[4].fract() != 0.
            || v.len() != 17 + v[4] as usize * 4
        {
            return Err("Invalid scalar controller");
        }
        let keys: Vec<[f64; 4]> = v[17..]
            .chunks_exact(4)
            .map(|v| v.try_into().unwrap())
            .collect();
        // FloatTontroller consumes DWORDs in file order. The P1616 sampler
        // (0xb18d90) resets and advances its cursor using unsigned comparisons.
        // Authored pre-roll and descending tails both reach this sampler.
        if keys
            .iter()
            .any(|key| key[0] < 0. || key[0] > u32::MAX as f64 || key[0].fract() != 0.)
        {
            return Err("Controller key time is not a DWORD");
        }
        Ok(Self {
            base: v[..3].try_into().unwrap(),
            kind: v[3] as u32 % 10,
            color: v[3] >= 10.,
            state: v[5..15].try_into().unwrap(),
            keys,
            cursor: 0,
            authored: [v[15], v[16]],
        })
    }
    pub fn update(&mut self, time: u32) -> Result<f64, &'static str> {
        let start = if self.keys.len() > 1 {
            self.keys[0][0]
        } else {
            0.
        };
        let stop = if self.keys.len() > 1 {
            self.keys.last().unwrap()[0]
        } else {
            0.
        };
        let time = if self.color {
            self.color_time(time, start, stop)?
        } else {
            core::controller_time(&self.base, &mut self.state, time, start, stop)?
        };
        if time < self.keys[self.cursor][0] {
            self.cursor = 0;
        }
        while self.cursor + 1 < self.keys.len() && time > self.keys[self.cursor + 1][0] {
            self.cursor += 1;
        }
        let a = self.keys[self.cursor];
        if self.cursor + 1 == self.keys.len() || self.kind == 3 {
            return Ok(if self.color { a[1] } else { f(a[1]) });
        }
        let b = self.keys[self.cursor + 1];
        let span = (b[0] as u32).wrapping_sub(a[0] as u32);
        // PARITY-LOCK(world-controller-prefirst-wrap): preserve host >>>0 for
        // negative pre-first-key cycle times; Rust saturating casts change the
        // authored extrapolation. Native interpolation gains NOT_MEASURED;
        // require scalar/color/morph cycle boundaries and CPU/GPU/pixel A/B.
        let t = if span == 0 {
            0.
        } else {
            f(f(core::number_word(time - a[0]) as f64) / f(span as f64))
        };
        if self.color {
            let mut output = 0u32;
            for shift in [0, 8, 16, 24] {
                let start = ((a[1] as u32 >> shift) & 255) as f64;
                let end = ((b[1] as u32 >> shift) & 255) as f64;
                let value = if self.kind == 1 {
                    f(f(start * f(1. - t)) + f(end * t))
                } else {
                    let delta = end - start;
                    let mut value = f(f(f(a[3] + b[2]) - f(delta * 2.)) * t);
                    value = f(value + f(f(delta * 3.) - f(f(a[3] + a[3]) + b[2])));
                    value = f(value * t);
                    value = f(value + a[3]);
                    value = f(value * t);
                    f(value + start)
                };
                output |= (core::number_word(value) & 255) << shift;
            }
            return Ok(output as f64);
        }
        if self.kind == 1 {
            return Ok(f(f(a[1] * f(1. - t)) + f(b[1] * t)));
        }
        // PARITY-LOCK(world-float-controller): preserve legacy f32 sites instead of
        // spline/FMA library evaluation. SIMD/library gains NOT_MEASURED; require
        // key boundaries, reverse cycles, alpha/UV and rendered full-frame A/B.
        let delta = f(b[1] - a[1]);
        let cubic = f(f(a[3] + b[2]) - f(delta + delta));
        let quadratic = f(f(delta * f(3.)) - f(f(a[3] + a[3]) + b[2]));
        let mut value = f(cubic * t);
        value = f(value + quadratic);
        value = f(value * t);
        value = f(value + a[3]);
        value = f(value * t);
        Ok(f(value + a[1]))
    }
    fn color_time(&mut self, now: u32, start: f64, stop: f64) -> Result<f64, &'static str> {
        if self.state[0] == 0. {
            self.state[0] = now as f64;
        }
        let word = |value: f64| -> Result<u32, &'static str> {
            if !value.is_finite() || !(0. ..=4_294_967_296.).contains(&value) {
                return Err("Color controller time conversion");
            }
            Ok(core::number_word(f(value)))
        };
        let frequency = self.base[1];
        let length = word(f(
            f((stop as u32).wrapping_sub(start as u32) as f64) * frequency
        ))?;
        let anchor = (self.base[0] as u32).wrapping_add(self.state[0] as u32);
        let mut elapsed = 0u32;
        if now >= anchor {
            elapsed = now
                .wrapping_add(self.base[0] as u32)
                .wrapping_sub(self.state[0] as u32);
            if frequency != 1. {
                elapsed = word(f(f(elapsed as f64) * frequency))?;
            }
        }
        let sampled = if length == 0 {
            elapsed
        } else {
            match self.base[2] as u32 {
                0 => (start as u32).wrapping_add(elapsed % length),
                1 => {
                    let cycle = elapsed / length;
                    if cycle != self.state[1] as u32 {
                        self.state[2] = if self.state[2] == 0. { 1. } else { 0. };
                    }
                    self.state[1] = cycle as f64;
                    if self.state[2] != 0. {
                        length - elapsed % length
                    } else {
                        elapsed % length
                    }
                }
                2 => elapsed.clamp(start as u32, stop as u32),
                _ => now,
            }
        };
        Ok(sampled as f64)
    }
    pub fn command(&mut self, op: u32, time: u32, arg: f64) -> Result<(), &'static str> {
        if self.color {
            // ColorTontroller belongs to scene reset, not texture/PRS play,
            // stop or cycle commands. Preserve that original lifecycle split.
            if op == 0 {
                self.cursor = 0;
                self.state[0] = time as f64;
                self.state[1] = 0.;
                self.state[2] = 0.;
            }
            return Ok(());
        }
        match op {
            0 | 1 => {
                let cycle = self.state[4];
                let cycle_set = self.state[8];
                self.state = [time as f64, 0., 0., 1., 0., 0., 0., 0., 0., 0.];
                self.state[4] = cycle;
                self.state[8] = cycle_set;
                self.cursor = 0;
                if op == 1 && arg != 0. && self.authored[1] != 0. {
                    let len = core::number_word(f(f((self.authored[1] as u32)
                        .wrapping_sub(self.authored[0] as u32)
                        as f64)
                        * self.base[1]));
                    self.state[3] = f(f(len as f64) / f(arg));
                }
            }
            2 => {
                self.state[4] = arg;
                self.state[8] = 1.;
            }
            3 => {
                self.update(time)?;
                let start = if self.keys.len() > 1 {
                    self.keys[0][0]
                } else {
                    0.
                };
                let stop = if self.keys.len() > 1 {
                    self.keys.last().unwrap()[0]
                } else {
                    0.
                };
                self.state[5] =
                    core::controller_time(&self.base, &mut self.state, time, start, stop)?;
                self.state[9] = 1.;
            }
            _ => return Err("Unknown controller command"),
        }
        Ok(())
    }
}

// PARITY-LOCK(world-material-color): channel-wise integer packing and authored
// color timing retain the original f32/truncation sites. SIMD/vector color
// libraries have gain NOT_MEASURED; require cubic/linear/step keys, phase/wrap,
// ping-pong/reset and independent color/image/CPU/GPU A/B before replacement.

#[cfg(test)]
mod tests {
    use super::*;
    fn wire(times: &[u32]) -> Vec<f64> {
        let mut v = vec![0., 1., 0., 1., times.len() as f64];
        v.extend([0., 0., 0., 1., 0., 0., 0., 0., 0., 0.]);
        v.extend([times[0] as f64, *times.last().unwrap() as f64]);
        for &time in times {
            v.extend([time as f64, 1., 0., 0.]);
        }
        v
    }
    #[test]
    fn delayed_visible_callbacks_share_the_explicit_scene_epoch() {
        // A hidden sparkle first receives its material callback 750ms after
        // playback. It must sample the same authored time as the visible PRS.
        // Zero is the legacy lazy-start sentinel, so panels use their UI clock.
        let mut values = wire(&[0, 1000]);
        values[2] = 2.;
        values[18] = 0.;
        values[22] = 1.;
        let mut visible = Controller::parse(&values).unwrap();
        let mut sparkle = Controller::parse(&values).unwrap();
        let mut color_values = values.clone();
        color_values[3] = 11.;
        color_values[18] = 0xff000000_u32 as f64;
        color_values[22] = 0xffffffff_u32 as f64;
        let mut color = Controller::parse(&color_values).unwrap();
        for epoch in [9000, 17000] {
            for controller in [&mut visible, &mut sparkle, &mut color] {
                controller.command(0, epoch, 0.).unwrap();
                controller.command(2, 0, 2.).unwrap();
                controller.command(1, epoch, 0.).unwrap();
            }
            assert_eq!(visible.update(epoch).unwrap(), 0.);
            assert_eq!(visible.update(epoch + 250).unwrap(), 0.25);
            assert_eq!(sparkle.update(epoch + 750).unwrap(), 0.75);
            assert_eq!(color.update(epoch + 750).unwrap(), 0xffbfbfbf_u32 as f64);
            assert_eq!(visible.update(epoch + 750).unwrap(), 0.75);
        }
    }
    #[test]
    fn authored_preroll_retains_dword_order_and_unsigned_sampling() {
        // Exact P872 castle_I02 object131 key times; no sorting or rewriting.
        let times = [(-333_i32) as u32, 833, 1833, 2833, 3833, 4333, 4366, 4833];
        let mut controller = Controller::parse(&wire(&times)).unwrap();
        assert_eq!(
            controller
                .keys
                .iter()
                .map(|key| key[0] as u32)
                .collect::<Vec<_>>(),
            times
        );
        for time in [1, 333, 834, 1834, 5000, 10000] {
            assert_eq!(controller.update(time).unwrap(), 1.);
        }
        // Default boosterPlay's final key is a large unsigned tail, not
        // a backwards signed-time step. Both resource forms must coexist.
        assert!(Controller::parse(&wire(&[0, 33, 1000, 4228297052])).is_ok());
        assert!(Controller::parse(&wire(&[0, 0, 1])).is_ok());
    }

    #[test]
    fn authored_descending_tail_uses_unsigned_cursor_and_wrap_span() {
        // P1616 bgLoop.1s, Plane251/P_002_Geom texture alpha.
        let times = [0, 12000, 15333, 4228297052, 48671402];
        let mut values = wire(&times);
        values[3] = 0.;
        for (record, value) in values[17..].chunks_exact_mut(4).zip([0., 0., 1., 0., 0.]) {
            record[1] = value;
        }
        let mut controller = Controller::parse(&values).unwrap();
        let epoch = 9000;
        controller.command(0, epoch, 0.).unwrap();
        controller.command(1, epoch, 0.).unwrap();
        assert_eq!(controller.update(epoch).unwrap(), 0.);
        assert_eq!(controller.update(epoch + 15333).unwrap(), 1.);
        assert_eq!(controller.update(epoch + 20000).unwrap(), 1.);
        assert_eq!(controller.cursor, 2);
        assert_eq!(controller.update(epoch + 1000).unwrap(), 0.);
        assert_eq!(controller.cursor, 0);
    }
}

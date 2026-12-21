//! The existing KartWheelMotion, consuming one velocity/compression input block.
use crate::actor_math::{f, Reader};
pub struct Binding {
    pub node: usize,
    p: [f64; 3],
    s: [f64; 3],
}
pub struct Wheels {
    pub handle: Binding,
    pub main: Vec<Binding>,
    pub ext: Vec<Option<Binding>>,
    pub steer: Vec<Option<Binding>>,
    rider: Option<Binding>,
    fixed: bool,
    ignore: bool,
    ext_kind: u32,
    ext_speed: f64,
    pub compression: [f64; 4],
    pub angle: f64,
    pub ext_angles: [f64; 2],
    rates: [f64; 2],
    previous: u32,
}
impl Binding {
    fn read(r: &mut Reader, n: usize) -> Result<Self, &'static str> {
        Ok(Self {
            node: r.index(n)?,
            p: r.row()?,
            s: r.row()?,
        })
    }
    fn optional(r: &mut Reader, n: usize) -> Result<Option<Self>, &'static str> {
        if r.take()? == 0. {
            Ok(None)
        } else {
            Ok(Some(Self::read(r, n)?))
        }
    }
}
impl Wheels {
    pub fn read(r: &mut Reader, n: usize) -> Result<Self, &'static str> {
        let fixed = r.take()? != 0.;
        let ignore = r.take()? != 0.;
        let ext_kind = r.count(2)? as u32;
        let ext_speed = r.take()?;
        let handle = Binding::read(r, n)?;
        let mut main = vec![];
        for _ in 0..4 {
            main.push(Binding::read(r, n)?);
        }
        let mut ext = vec![];
        let mut steer = vec![];
        for _ in 0..2 {
            ext.push(Binding::optional(r, n)?);
        }
        for _ in 0..2 {
            steer.push(Binding::optional(r, n)?);
        }
        let rider = Binding::optional(r, n)?;
        Ok(Self {
            rider,
            handle,
            main,
            ext,
            steer,
            fixed,
            ignore,
            ext_kind,
            ext_speed,
            compression: [0.; 4],
            angle: 0.,
            ext_angles: [0.; 2],
            rates: [0.; 2],
            previous: 0,
        })
    }
    pub fn frame(&mut self, time: u32, input: &[f64], mut publish: impl FnMut(usize, [f64; 16])) {
        let speed = f(f(
            f(f(input[28] * input[28]) + f(input[29] * input[29])) + f(input[30] * input[30])
        )
        .sqrt());
        let rate = f(self.ext_speed);
        if self.ext_kind == 0 {
            self.rates = [rate; 2];
        } else if self.ext_kind == 1 {
            self.rates = [f(speed * rate); 2];
        } else if input[37] == 1. || input[37] == 3. {
            self.rates = [rate; 2];
        }
        if self.previous == 0 {
            self.angle = 0.;
            self.ext_angles = [0.; 2];
        } else {
            let seconds = f(f(time.wrapping_sub(self.previous) as f64) * f(0.0010000000474974513));
            let delta = f(seconds * speed);
            let turn = f(6.283185005187988);
            self.angle = if self.angle <= f(turn - delta) {
                f(self.angle + delta)
            } else {
                f(delta - f(turn - self.angle))
            };
            if !self.angle.is_finite() {
                self.angle = 0.;
            }
            for i in 0..2 {
                self.ext_angles[i] = f(self.ext_angles[i] + f(seconds * self.rates[i]));
            }
        }
        self.previous = time;
        // GhostKartView.updateRolling changes only wheel roll. It retains the
        // authored translations and does not own handle/rider/compression.
        if input[38] == 2. {
            let roll = rotation(self.angle, true);
            for b in &self.main {
                publish(b.node, transform(b, b.p, roll));
            }
            for (i, b) in self.ext.iter().enumerate() {
                if let Some(b) = b {
                    publish(
                        b.node,
                        transform(b, b.p, rotation(self.ext_angles[i], true)),
                    );
                }
            }
            return;
        }
        if !self.fixed {
            for i in 0..4 {
                self.compression[i] = f(input[31 + i] - f(0.5)).clamp(f(-0.1), f(0.1));
            }
        }
        let angle = f(-f(input[35] * f(-3.)));
        let steer = if self.ignore {
            identity()
        } else {
            rotation(angle, false)
        };
        let roll = rotation(self.angle, true);
        let front = mul(steer, roll);
        publish(
            self.handle.node,
            transform(&self.handle, self.handle.p, steer),
        );
        if let Some(b) = &self.rider {
            publish(
                b.node,
                transform(
                    b,
                    [f(input[36] * f(-0.05)), 0., 0.],
                    motorcycle(f(input[36] * f(-0.2))),
                ),
            );
        }
        for (i, b) in self.main.iter().enumerate() {
            publish(
                b.node,
                transform(
                    b,
                    [0., 0., self.compression[i]],
                    if i < 2 { front } else { roll },
                ),
            );
        }
        for b in self.steer.iter().flatten() {
            publish(b.node, transform(b, b.p, steer));
        }
        for (i, b) in self.ext.iter().enumerate() {
            if let Some(b) = b {
                publish(
                    b.node,
                    transform(b, b.p, rotation(self.ext_angles[i], true)),
                );
            }
        }
    }
    pub fn reset(&mut self) {
        self.compression = [0.; 4];
        self.angle = 0.;
        self.ext_angles = [0.; 2];
        self.rates = [0.; 2];
        self.previous = 0;
    }
}
fn identity() -> [f64; 9] {
    [1., 0., 0., 0., 1., 0., 0., 0., 1.]
}
fn rotation(a: f64, x: bool) -> [f64; 9] {
    let s = f(a.sin());
    let c = f(a.cos());
    if x {
        [1., 0., 0., 0., c, f(-s), 0., s, c]
    } else {
        [c, f(-s), 0., s, c, 0., 0., 0., 1.]
    }
}
// PARITY-LOCK(actor-wheel-f32): keep the original fround matrix/axis sites
// rather than glam/FMA. Library/SIMD gains NOT_MEASURED; require wheel/mount
// matrices, wrap/compression, motorcycle/reset and image/frame A/B.
fn mul(a: [f64; 9], b: [f64; 9]) -> [f64; 9] {
    std::array::from_fn(|i| {
        let r = i / 3;
        let c = i % 3;
        f(f(f(a[r * 3] * b[c]) + f(a[r * 3 + 1] * b[3 + c])) + f(a[r * 3 + 2] * b[6 + c]))
    })
}
fn transform(b: &Binding, p: [f64; 3], basis: [f64; 9]) -> [f64; 16] {
    let mut m = [0.; 16];
    for r in 0..3 {
        for c in 0..3 {
            m[c * 4 + r] = f(basis[r * 3 + c] * b.s[c]);
        }
        m[12 + r] = p[r];
    }
    m[15] = 1.;
    m
}

fn motorcycle(a: f64) -> [f64; 9] {
    let length = f(f(2.).sqrt());
    let y = f(-1. / length);
    let z = f(1. / length);
    let sine = f(a.sin());
    let cosine = f(a.cos());
    let inverse = f(1. - cosine);
    let xy = f(f(0. * y) * inverse);
    let xz = f(f(0. * z) * inverse);
    let yz = f(f(y * z) * inverse);
    let xs = f(0. * sine);
    let ys = f(y * sine);
    let zs = f(z * sine);
    [
        f(f(0. * inverse) + cosine),
        f(zs + xy),
        f(xz - ys),
        f(xy - zs),
        f(f(f(y * y) * inverse) + cosine),
        f(xs + yz),
        f(ys + xz),
        f(yz - xs),
        f(f(f(z * z) * inverse) + cosine),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_in_binding_order_and_ghost_only_rolls_wheels() {
        // The last extension shares the handle node, so last-write order matters.
        let mut data = vec![0., 0., 1., 0.8];
        for (i, node) in [0, 1, 2, 3, 4, 5, 0, 6, 7, 8].into_iter().enumerate() {
            if i >= 5 {
                data.push(1.);
            }
            data.extend([node as f64, i as f64, 0., 0., 1., 1., 1.]);
        }
        let mut wheels = Wheels::read(&mut Reader { data: &data, at: 0 }, 9).unwrap();
        let mut input = [0.; 64];
        input[28] = 10.;
        input[31..35].fill(0.55);
        input[36] = 0.5;
        input[38] = 1.;
        let mut rows = Vec::new();
        wheels.frame(100, &input, |node, matrix| rows.push((node, matrix)));
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            [0, 8, 1, 2, 3, 4, 6, 7, 5, 0]
        );
        assert_eq!(rows[1].1[12], f(-0.025));
        assert_eq!(rows.last().unwrap().1[12], 6.);
        let compression = wheels.compression;
        rows.clear();
        input[38] = 2.;
        input[31..35].fill(0.);
        wheels.frame(150, &input, |node, matrix| rows.push((node, matrix)));
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 0]
        );
        assert_eq!(rows[0].1[12], 1.);
        assert_eq!(wheels.compression, compression);
        assert_ne!(wheels.angle, 0.);
        wheels.reset();
        assert_eq!(wheels.angle, 0.);
        assert_eq!(wheels.compression, [0.; 4]);
    }
}

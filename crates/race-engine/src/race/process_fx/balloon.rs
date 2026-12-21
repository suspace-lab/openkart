//! Original BalloonMotion spring/hitch and triangular wire publisher.
use super::{error, f, uint};
use crate::RuntimeError;
use std::sync::{Arc, Mutex};
pub type SharedBalloon = Arc<Mutex<Balloon>>;
fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b {
        a
    } else if b < a {
        b
    } else if a == 0. && (a.is_sign_negative() || b.is_sign_negative()) {
        -0.
    } else {
        a
    }
}
fn transform(matrix: &[f64; 12], row: usize, point: [f64; 3]) -> f64 {
    let o = row * 4;
    f(
        f(f(f(matrix[o] * point[0]) + f(matrix[o + 1] * point[1])) + f(matrix[o + 2] * point[2]))
            + matrix[o + 3],
    )
}
pub fn extract(m: &[f64; 16]) -> [f64; 12] {
    [
        m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14],
    ]
}
#[derive(Clone)]
struct Motion {
    anchor: [f64; 3],
    rest: f64,
    limit: f64,
    floating: f64,
    drag: f64,
    initial: [f64; 3],
    world: [f64; 3],
    velocity: [f64; 3],
    output: [f64; 3],
    recent: Vec<f64>,
    last: u32,
}
impl Motion {
    fn new(v: &[f64]) -> Result<Self, RuntimeError> {
        if v.len() != 6 {
            return Err(error("Balloon motion configuration requires six values"));
        }
        Ok(Self {
            anchor: [v[0], v[1], 0.],
            rest: v[2],
            limit: v[3],
            floating: v[4],
            drag: v[5],
            initial: [v[0], v[1], v[2]],
            world: [0.; 3],
            velocity: [0.; 3],
            output: [0.; 3],
            recent: vec![],
            last: 0,
        })
    }
    fn reset(&mut self) -> [f64; 3] {
        self.last = 0;
        self.recent.clear();
        self.world = [0.; 3];
        self.velocity = [0.; 3];
        self.initial
    }
    fn snapshot(&self) -> Vec<f64> {
        let mut v = self.anchor.to_vec();
        v.extend([self.rest, self.limit, self.floating, self.drag]);
        v.extend(self.initial);
        v.extend(self.world);
        v.extend(self.velocity);
        v.extend(self.output);
        v.extend([self.last as f64, self.recent.len() as f64]);
        v.extend(&self.recent);
        v
    }
    fn hitch(&mut self, delta: f64) -> f64 {
        self.recent.push(delta);
        if self.recent.len() > 30 {
            self.recent.remove(0);
        }
        let mut sorted = self.recent.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = sorted[sorted.len() >> 1];
        if delta > median * 4. + 0.004 {
            median
        } else {
            delta
        }
    }
    fn step(&mut self, anchor: [f64; 3], delta: f64) {
        let rest = self.rest;
        let maximum = f(rest + rest);
        let [x, y, z] = std::array::from_fn(|i| f(self.world[i] - anchor[i]));
        let distance = f(f(f(f(x * x) + f(y * y)) + f(z * z)).sqrt());
        let inverse = f(1. / distance);
        let (mut dx, mut dy, mut dz, mut normalizer) = (x, y, z, inverse);
        if distance >= maximum {
            let [cx, cy, cz] = [x, y, z].map(|v| f(f(v * inverse) * rest));
            dx = f(cx + cx);
            dy = f(cy + cy);
            dz = f(cz + cz);
            self.world = [f(anchor[0] + dx), f(anchor[1] + dy), f(anchor[2] + dz)];
            normalizer = f(1. / maximum);
        }
        let length = if distance >= maximum {
            maximum
        } else {
            distance
        };
        let (mut fx, mut fy, mut fz) = (0., 0., 0.);
        if length >= rest {
            let mut stretch = f(min(f(self.limit * rest), length) - rest);
            if maximum <= stretch {
                stretch = maximum;
            }
            stretch = f(stretch * -1000.);
            fx = f(f(dx * normalizer) * stretch);
            fy = f(f(dy * normalizer) * stretch);
            fz = f(f(dz * normalizer) * stretch);
        }
        let velocity = self.velocity;
        let vx = f(f(f(f(fx - f(self.drag * velocity[0])) / 1.) * delta) + velocity[0]);
        let vy = f(
            f(f(f(f(fy + self.floating) - f(self.drag * velocity[1])) / 1.) * delta) + velocity[1],
        );
        let vz = f(f(f(f(fz - f(self.drag * velocity[2])) / 1.) * delta) + velocity[2]);
        self.velocity = [vx, vy, vz];
        self.world = [
            f(f(vx * delta) + self.world[0]),
            f(f(vy * delta) + self.world[1]),
            f(f(vz * delta) + self.world[2]),
        ];
    }
    fn integrate(&mut self, m: &[f64; 12], delta: f64) -> [f64; 3] {
        let anchor = std::array::from_fn(|i| transform(m, i, self.anchor));
        let mut remaining = min(delta, 0.05);
        while remaining > 0. {
            let step = min(remaining, 0.01);
            remaining = f(remaining - step);
            self.step(anchor, step);
        }
        let [x, y, z] = [
            f(self.world[0] - m[3]),
            f(self.world[1] - m[7]),
            f(self.world[2] - m[11]),
        ];
        self.output = [
            f(f(f(y * m[4]) + f(x * m[0])) + f(z * m[8])),
            f(f(f(y * m[5]) + f(x * m[1])) + f(z * m[9])),
            f(f(f(y * m[6]) + f(x * m[2])) + f(z * m[10])),
        ];
        self.output
    }
    fn update(&mut self, m: &[f64; 12], local: [f64; 3], time: f64) -> (bool, [f64; 3]) {
        let now = uint(time);
        if self.last != 0 {
            if self.last < now {
                let delta = f(f(now.wrapping_sub(self.last) as f64) * f(0.001));
                let output = self.integrate(m, delta);
                self.last = now;
                return (true, output);
            }
            return (false, local);
        }
        self.world = std::array::from_fn(|i| transform(m, i, local));
        self.velocity = [0.; 3];
        self.last = now;
        (false, local)
    }
}
#[derive(Clone)]
pub struct Wire {
    pub positions: [f64; 90],
    pub normals: [f64; 90],
    pub orientation: [f64; 9],
    pub points: [f64; 30],
}
impl Default for Wire {
    fn default() -> Self {
        Self {
            positions: [0.; 90],
            normals: [0.; 90],
            orientation: [0.; 9],
            points: [0.; 30],
        }
    }
}
fn points(points: &mut [f64], anchor: [f64; 3], end: [f64; 3], typed: bool) {
    let dx = f(anchor[0] + anchor[0]);
    let dy = f(anchor[1] + anchor[1]);
    for i in 0..10 {
        let o = i * 3;
        if i == 0 {
            points[o..o + 3].copy_from_slice(&[0.; 3]);
            continue;
        }
        if i == 9 {
            points[o..o + 3].copy_from_slice(&if typed { end.map(f) } else { end });
            continue;
        }
        let a = f(i as f64 / 9.);
        let r = f(1. - a);
        points[o] = f(f(f(dx * r) * a) + f(f(end[0] * a) * a));
        points[o + 1] = f(f(f(dy * r) * a) + f(f(end[1] * a) * a));
        points[o + 2] = f(f(f(end[2] * r) * a) + f(f(end[2] * a) * a));
    }
}
fn get(p: &[f64], i: f64) -> f64 {
    if i.fract() == 0. && i >= 0. {
        p.get(i as usize).copied().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}
fn tangent(p: &[f64], index: f64) -> [f64; 3] {
    let o = index * 3.;
    let (from, to) = if index == 0. {
        (o, o + 3.)
    } else if index == 9. {
        (o - 3., o)
    } else {
        (o - 3., o + 3.)
    };
    let x = f(get(p, to) - get(p, from));
    let y = f(get(p, to + 1.) - get(p, from + 1.));
    let z = f(get(p, to + 2.) - get(p, from + 2.));
    let length = f(f(f(f(y * y) + f(x * x)) + f(z * z)).sqrt());
    if length == 0. {
        [0., 1., 0.]
    } else {
        [f(x / length), f(y / length), f(z / length)]
    }
}
fn put(p: &mut [f64], at: f64, v: f64) {
    if at.fract() == 0. && at >= 0. {
        if let Some(slot) = p.get_mut(at as usize) {
            *slot = f(v);
        }
    }
}
fn vertex(
    w: &mut Wire,
    offset: f64,
    corner: f64,
    p: [f64; 3],
    size: f64,
    a: [f64; 3],
    b: [f64; 3],
) {
    let at = offset + corner * 3.;
    let v: [f64; 3] = if corner == 0. {
        std::array::from_fn(|i| f(f(size * a[i]) + p[i]))
    } else {
        let sign = if corner == 1. { -1. } else { 1. };
        std::array::from_fn(|i| {
            let half = f(f(f(size * a[i]) * 0.5));
            let side = f(f(f(size * b[i]) * 0.85) * sign);
            f(f(p[i] - half) + side)
        })
    };
    for i in 0..3 {
        put(&mut w.positions, at + i as f64, v[i]);
    }
    let [d0, d1, d2] = std::array::from_fn(|i| f(v[i] - p[i]));
    let length = f(f(f(f(d1 * d1) + f(d0 * d0)) + f(d2 * d2)).sqrt());
    let n = if length == 0. {
        [1., 0., 0.]
    } else {
        [f(d0 / length), f(d1 / length), f(d2 / length)]
    };
    for i in 0..3 {
        put(&mut w.normals, at + i as f64, n[i]);
    }
}
impl Wire {
    fn frame(&mut self, anchor: [f64; 3]) {
        let (mut ax, mut ay, mut az) = (0., 0., f(anchor[0] + anchor[0]));
        for i in 0..10 {
            let o = i * 3;
            let [tx, ty, tz] = tangent(&self.points, i as f64);
            let length = f(f(f(tz * tz) + f(ty * ty)).sqrt());
            if length != 0. {
                ax = 0.;
                ay = f(tz / length);
                az = f(-ty / length);
            }
            let bx = f(f(tz * ay) - f(ty * az));
            let by = f(tx * az);
            let bz = f(-f(tx * ay));
            let p = self.points[o..o + 3].try_into().unwrap();
            for corner in 0..3 {
                vertex(
                    self,
                    (i * 9) as f64,
                    corner as f64,
                    p,
                    0.02,
                    [ax, ay, az],
                    [bx, by, bz],
                );
            }
            if i == 9 {
                self.orientation = [bx, ax, tx, by, ay, ty, bz, az, tz];
            }
        }
    }
    fn update(&mut self, anchor: [f64; 3], end: [f64; 3]) {
        points(&mut self.points, anchor, end, true);
        self.frame(anchor);
    }
    fn snapshot(&self) -> Vec<f64> {
        let mut v = self.positions.to_vec();
        v.extend(self.normals);
        v.extend(self.orientation);
        v.extend(self.points);
        v
    }
    fn from(v: &[f64]) -> Result<Self, RuntimeError> {
        if v.len() != 219 {
            return Err(error("Invalid balloon wire packet"));
        }
        Ok(Self {
            positions: v[..90].try_into().unwrap(),
            normals: v[90..180].try_into().unwrap(),
            orientation: v[180..189].try_into().unwrap(),
            points: v[189..219].try_into().unwrap(),
        })
    }
}
pub fn indices() -> Vec<f64> {
    wire_indices().map(f64::from).collect()
}
pub(crate) fn wire_indices() -> impl Iterator<Item = u32> {
    (0..9).flat_map(|segment| {
        let a = segment * 3;
        let b = a + 3;
        [
            [a, a + 1, b],
            [a + 1, b + 1, b],
            [a + 1, a + 2, b + 1],
            [a + 2, b + 2, b + 1],
            [a + 2, a, b + 2],
            [a, b, b + 2],
        ]
        .into_iter()
        .flatten()
    })
}
pub struct BalloonFrame {
    pub matrix: [f64; 16],
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
}
pub struct Balloon {
    motion: Motion,
    anchor: [f64; 3],
    local: [f64; 3],
    wire: Wire,
    quaternion: [f64; 4],
    matrix: [f64; 16],
}
impl Balloon {
    pub fn new(values: &[f64]) -> Result<Self, RuntimeError> {
        let motion = Motion::new(values)?;
        let local = motion.initial;
        let mut state = Self {
            motion,
            anchor: local,
            local,
            wire: Wire::default(),
            quaternion: [0., 0., 0., 1.],
            matrix: [0.; 16],
        };
        state.publish(local);
        Ok(state)
    }
    fn publish(&mut self, position: [f64; 3]) {
        self.local = position;
        self.wire.update(self.anchor, position);
        let o = self.wire.orientation;
        let orientation = [
            o[0], o[3], o[6], 0., o[1], o[4], o[7], 0., o[2], o[5], o[8], 0., 0., 0., 0., 1.,
        ];
        self.quaternion = crate::actor_math::quaternion_number(orientation);
        self.matrix = crate::actor_math::compose_number(position, self.quaternion, [1.; 3]);
    }
    /// Read the already-published swing pose; never advance spring clocks.
    pub(crate) fn published_matrix(&self) -> [f64; 16] {
        self.matrix
    }
    pub fn frame(&mut self, time: f64, parent: [f64; 16]) -> BalloonFrame {
        let (_, position) = self.motion.update(&extract(&parent), self.local, time);
        self.publish(position);
        self.observation()
    }
    fn observation(&self) -> BalloonFrame {
        BalloonFrame {
            matrix: self.matrix,
            positions: self.wire.positions.iter().map(|v| *v as f32).collect(),
            normals: self.wire.normals.iter().map(|v| *v as f32).collect(),
        }
    }
    fn pose_packet(&self) -> Vec<f64> {
        let mut v = self.local.to_vec();
        v.extend(self.quaternion);
        v.extend(self.matrix);
        v
    }
    fn packet(&self) -> Vec<f64> {
        let mut v = self.pose_packet();
        v.extend(self.wire.snapshot());
        v.extend(self.motion.snapshot());
        v
    }
    pub fn command(&mut self, op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        let a = |at: usize| {
            v.get(at..at + 3)
                .and_then(|v| v.try_into().ok())
                .ok_or_else(|| error("Balloon packet truncated"))
        };
        let m = |at: usize| {
            v.get(at..at + 12)
                .and_then(|v| v.try_into().ok())
                .ok_or_else(|| error("Balloon matrix packet truncated"))
        };
        let value = *v.first().unwrap_or(&0.);
        match op {
            0 => Ok(self.motion.snapshot()),
            1 => {
                let (kind, p) = self.motion.update(&m(1)?, a(13)?, value);
                let mut out = vec![kind as u8 as f64];
                out.extend(p);
                out.extend(self.motion.snapshot());
                Ok(out)
            }
            2 => {
                let p = self.motion.reset();
                self.publish(p);
                let mut out = p.to_vec();
                out.extend(self.motion.snapshot());
                Ok(out)
            }
            3 => {
                let filtered = self.motion.hitch(value);
                let mut out = vec![filtered];
                out.extend(self.motion.snapshot());
                Ok(out)
            }
            4 => {
                let p = self.motion.integrate(&m(1)?, value);
                let mut out = p.to_vec();
                out.extend(self.motion.snapshot());
                Ok(out)
            }
            5 => {
                self.motion.step(a(1)?, value);
                Ok(self.motion.snapshot())
            }
            6 => {
                let parent = v
                    .get(1..17)
                    .and_then(|v| v.try_into().ok())
                    .ok_or_else(|| error("Balloon parent packet truncated"))?;
                self.frame(value, parent);
                Ok(self.packet())
            }
            8 | 10 => {
                let p = self.motion.reset();
                self.publish(p);
                Ok(if op == 8 {
                    self.packet()
                } else {
                    self.pose_packet()
                })
            }
            9 => Ok(self.packet()),
            _ => Err(error("Unknown balloon motion operation")),
        }
    }
}
pub fn compute(op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    let n = |i: usize| v.get(i).copied().unwrap_or(f64::NAN);
    let vec3 = |i: usize| [n(i), n(i + 1), n(i + 2)];
    match op {
        120 => Ok(indices()),
        121 => {
            if v.len() < 7 {
                return Err(error("Balloon points packet truncated"));
            }
            let mut out = vec![0.; 30];
            points(&mut out, vec3(1), vec3(4), n(0) != 0.);
            Ok(out)
        }
        122 => Ok(tangent(v.get(1..).unwrap_or(&[]), n(0)).to_vec()),
        123 => {
            let mut w = Wire::from(v.get(12..).unwrap_or(&[]))?;
            vertex(&mut w, n(0), n(1), vec3(2), n(5), vec3(6), vec3(9));
            Ok(w.snapshot())
        }
        124 => {
            let mut w = Wire::from(v.get(3..).unwrap_or(&[]))?;
            w.frame(vec3(0));
            Ok(w.snapshot())
        }
        125 => {
            let mut w = Wire::from(v.get(6..).unwrap_or(&[]))?;
            w.update(vec3(0), vec3(3));
            Ok(w.snapshot())
        }
        126 => {
            let m = v
                .get(..16)
                .and_then(|v| v.try_into().ok())
                .ok_or_else(|| error("Balloon parent packet truncated"))?;
            Ok(extract(&m).to_vec())
        }
        127 => {
            let m = v
                .get(1..13)
                .and_then(|v| v.try_into().ok())
                .ok_or_else(|| error("Balloon matrix packet truncated"))?;
            let row = n(0);
            Ok(vec![if row >= 0. && row <= 2. && row.fract() == 0. {
                transform(&m, row as usize, vec3(13))
            } else {
                f64::NAN
            }])
        }
        _ => Err(error("Unknown balloon numeric operation")),
    }
}
// PARITY-LOCK(balloon-ordered-math): preserve the source's mixed Number/f32
// rounding, upper-median30 history, transpose transform and quaternion compose.
// glam/SIMD or another integrator could change hitch/curve/frame behavior. CPU,
// init/memory gains NOT_MEASURED; require independent fields/aliases/geometry,
// translated/scaled parents, wrap/reset and same-App native draw/release A/B.

#[test]
fn balloon_long_frame_uses_capped_elapsed_time() {
    let matrix = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];
    let mut motion = Motion::new(&[0., 0.7, 1., 1.3, 80., 3.]).unwrap();
    let start = motion.initial;
    for i in 1..=31 {
        motion.update(&matrix, start, (i * 16) as f64);
    }
    let mut moved = matrix;
    moved[3] = 0.55;
    let mut expected = motion.clone();
    expected.integrate(&moved, 0.05);
    motion.update(&moved, start, 596.);
    assert_eq!(motion.world, expected.world);
    assert_eq!(motion.velocity, expected.velocity);
    assert_eq!(motion.reset(), start);
    assert_eq!(motion.velocity, [0.; 3]);
}

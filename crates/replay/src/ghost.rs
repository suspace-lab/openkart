use super::{error, Answer};
use openkart_resources::affine_math::{f, interpolate_quaternion as quat, quaternion_dot};
use openkart_simulation::hypot3;
use serde_json::{json, Value};
type Stamp = [f64; 9];
type Q = [f64; 4];
type V = [f64; 3];
fn norm(q: Q) -> Q {
    let maximum = q.iter().map(|v| v.abs()).fold(0f64, f64::max);
    let n = if maximum == 0. {
        0.
    } else {
        let mut sum = 0.;
        let mut compensation = 0.;
        for x in q {
            let scaled = x / maximum;
            let square = scaled * scaled - compensation;
            let next = sum + square;
            compensation = (next - sum) - square;
            sum = next;
        }
        sum.sqrt() * maximum
    };
    if n == 0. {
        [1., 0., 0., 0.]
    } else {
        q.map(|v| v / n)
    }
}
fn dot(a: Q, b: Q) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn same(q: Q, r: Q) -> Q {
    if dot(q, r) < 0. {
        q.map(|v| -v)
    } else {
        q
    }
}
fn multiply(a: Q, b: Q) -> Q {
    let [w, x, y, z] = a;
    let [v, i, j, k] = b;
    [
        w * v - x * i - y * j - z * k,
        w * i + x * v + y * k - z * j,
        w * j - x * k + y * v + z * i,
        w * k + x * j - y * i + z * v,
    ]
}
fn logarithm(q: Q) -> Q {
    let q = norm(q);
    let n = hypot3([q[1], q[2], q[3]]);
    if n < 1e-9 {
        [0.; 4]
    } else {
        let r = q[0].clamp(-1., 1.).acos() / n;
        [0., q[1] * r, q[2] * r, q[3] * r]
    }
}
fn exp(q: Q) -> Q {
    let n = hypot3([q[1], q[2], q[3]]);
    if n < 1e-9 {
        [1., 0., 0., 0.]
    } else {
        let r = n.sin() / n;
        [n.cos(), q[1] * r, q[2] * r, q[3] * r]
    }
}
fn slerp(a: Q, b: Q, t: f64) -> Q {
    let b = same(b, a);
    let angle = dot(a, b).clamp(-1., 1.).acos();
    if angle < 1e-6 {
        return norm(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
    }
    let sine = angle.sin();
    let x = ((1. - t) * angle).sin() / sine;
    let y = (t * angle).sin() / sine;
    std::array::from_fn(|i| x * a[i] + y * b[i])
}
// Spherical interpolation with zero, hemisphere and epsilon handling.
pub fn three_slerp(a: Q, b: Q, t: f64) -> Q {
    if t == 0. {
        return a;
    }
    if t == 1. {
        return b;
    }
    let cosine = dot(a, b);
    let b = if cosine < 0. { b.map(|v| -v) } else { b };
    let cosine = cosine.abs();
    if cosine >= 1. {
        return a;
    }
    let sin2 = 1. - cosine * cosine;
    if sin2 <= f64::EPSILON {
        return norm(std::array::from_fn(|i| (1. - t) * a[i] + t * b[i]));
    }
    let sine = sin2.sqrt();
    let angle = sine.atan2(cosine);
    let x = ((1. - t) * angle).sin() / sine;
    let y = (t * angle).sin() / sine;
    std::array::from_fn(|i| a[i] * x + b[i] * y)
}
fn q(s: Stamp) -> Q {
    [s[4], s[5], s[6], s[7]]
}
fn position(s: Stamp) -> V {
    [s[1], s[2], s[3]]
}
fn pose(s: Stamp) -> Value {
    json!({"timeMs":s[0],"x":s[1],"y":s[2],"z":s[3],"quaternion":{"w":s[4],"x":s[5],"y":s[6],"z":s[7]},"status":s[8]})
}
#[derive(Clone, Copy)]
struct Sample {
    stamp: Stamp,
    render: Option<RenderSample>,
}

#[derive(Clone, Copy)]
struct RenderSample {
    velocity: V,
    speed_kmh: f64,
    basis: [[f64; 3]; 3],
}

impl Sample {
    fn wire(&self) -> Value {
        match self.render {
            None => pose(self.stamp),
            Some(render) => {
                let row = |v: V| json!({"x":v[0],"y":v[1],"z":v[2]});
                json!({
                    "sample": pose(self.stamp),
                    "velocity": row(render.velocity),
                    "speedKmh": render.speed_kmh,
                    "renderBasisClient": render.basis.map(row),
                })
            }
        }
    }
}
pub struct Ghost {
    stamps: Vec<Stamp>,
    last: Option<f64>,
    head: Option<V>,
    velocity: V,
    current: Option<Stamp>,
    current_time: Option<f64>,
    camera_velocity: V,
    render_basis: Option<[[f64; 3]; 3]>,
    render_velocity: Option<(V, f64)>,
    view: ViewMotion,
    recorded: bool,
    last_sample: Option<Sample>,
}
impl Ghost {
    pub fn new(a: &[f64]) -> Result<Self, String> {
        if a.is_empty() || a.len() % 9 != 0 {
            return Err(error("KSV playback record has no frames."));
        }
        let stamps = a
            .chunks_exact(9)
            .map(|a| {
                [
                    a[0] * 100.,
                    f(a[1] / 10.),
                    f(a[2] / 10.),
                    f(f(a[3] / 50.) + 590.),
                    f(a[4] / 10000.),
                    f(a[5] / 10000.),
                    f(a[6] / 10000.),
                    f(a[7] / 10000.),
                    a[8],
                ]
            })
            .collect();
        Ok(Self {
            stamps,
            last: None,
            head: None,
            velocity: [0.; 3],
            current: None,
            current_time: None,
            camera_velocity: [0.; 3],
            render_basis: None,
            render_velocity: None,
            view: ViewMotion::default(),
            recorded: false,
            last_sample: None,
        })
    }
    pub fn dual_team(&mut self, state: u32) -> bool {
        if state == 10 {
            if self.view.last_booster != 10 {
                self.view.burst_team = self.view.last_booster == 4;
            }
        } else {
            self.view.last_booster = state;
        }
        state == 4 || (state == 10 && self.view.burst_team)
    }
    pub fn source_sample(&mut self, time: f64, lead: f64, mode: &str, cached: bool) -> Answer {
        let local = time - lead;
        let mut sample = if cached {
            self.last_sample
                .ok_or_else(|| error("Missing resident replay sample"))?
        } else {
            self.sample(local.max(0.), mode)
        };
        if !sample.stamp[0].is_finite() {
            return Err(error("Missing replay stamp time"));
        }
        sample.stamp[0] += lead;
        let mut out = pose(sample.stamp);
        if local >= self.stamps.last().unwrap()[0] {
            out["ended"] = json!(true);
        }
        if sample.render.is_some() {
            out["renderSample"] = sample.wire();
        }
        if !cached {
            if let Some(stamp) = self.current.as_mut() {
                stamp[0] += lead;
            }
            self.current_time = Some(time);
        }
        Ok(out)
    }
    pub fn source_stamps(&self, lead: f64) -> Vec<Value> {
        self.stamps.iter().map(|s|json!({"timeMs":s[0]+lead,"x":s[1],"y":s[2],"z":s[3],"w":s[4],"qx":s[5],"qy":s[6],"qz":s[7],"status":s[8]})).collect()
    }
    pub fn is_recorded(&self) -> bool {
        self.recorded
    }
    pub fn recorded_presentation(&self) -> Option<RecordedPresentation> {
        if !self.recorded {
            return None;
        }
        let s = self.current?;
        let status = s[8] as u32;
        let code = if status & 8192 != 0 && status & 4096 == 0 {
            10
        } else {
            [0, 3, 4, 2, 18, 13, 14, 1][(status & 7) as usize]
        };
        let v = self.camera_velocity;
        let speed = hypot3([v[0], v[2], -v[1]]) * 3.6;
        Some(RecordedPresentation {
            booster_state: code,
            instant_acceleration: status & 32768 != 0,
            speed_kmh: speed,
        })
    }
    pub fn camera(&self, time: f64) -> Option<(V, [[f64; 3]; 3], V)> {
        if self.current_time != Some(time) {
            return None;
        }
        let (p, b) = self.pose()?;
        Some((p, b, self.camera_velocity))
    }
    pub fn actor(&self) -> Option<(V, [[f64; 3]; 3], V, u32, f64)> {
        let s = self.current?;
        let b = self
            .render_basis
            .unwrap_or_else(|| openkart_simulation::kart_basis::basis(q(s)));
        Some((
            position(s),
            std::array::from_fn(|i| std::array::from_fn(|j| b[j][i])),
            self.camera_velocity,
            s[8] as u32,
            s[0],
        ))
    }
    pub fn view_motion(&mut self) -> Option<ViewMotionValue> {
        let s = self.current?;
        let body_basis = openkart_simulation::kart_basis::basis(q(s));
        let basis = self.render_basis.unwrap_or(body_basis);
        let forward = [f(-basis[0][1]), f(-basis[2][1]), basis[1][1]];
        let body_forward = [f(-body_basis[0][1]), f(-body_basis[2][1]), body_basis[1][1]];
        let position = [s[1], s[3], f(-s[2])];
        let smoothed = self
            .render_velocity
            .map(|(v, speed)| ([v[0], v[2], -v[1]], speed));
        Some(
            self.view
                .update(position, forward, body_forward, s[0], smoothed),
        )
    }
    pub fn pose(&self) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let s = self.current?;
        let rows = openkart_simulation::kart_basis::basis(q(s));
        Some((
            position(s),
            std::array::from_fn(|i| std::array::from_fn(|j| rows[j][i])),
        ))
    }
    pub fn route_stamps(&self, from: f64, to: f64) -> Vec<Stamp> {
        self.stamps
            .iter()
            .filter(|s| s[0] > from && s[0] <= to)
            .copied()
            .collect()
    }
    fn upper(&self, time: f64) -> usize {
        let (mut l, mut r) = (0, self.stamps.len());
        while l < r {
            let m = (l + r) >> 1;
            if self.stamps[m][0] <= time {
                l = m + 1;
            } else {
                r = m;
            }
        }
        l
    }
    fn native(&self, time: f64) -> Stamp {
        let next = self.upper(time);
        if next == 0 {
            return self.stamps[0];
        }
        if next == self.stamps.len() {
            return *self.stamps.last().unwrap();
        }
        let a = self.stamps[next - 1];
        let b = self.stamps[next];
        let d: V = std::array::from_fn(|i| f(b[i + 1] - a[i + 1]));
        let distance = f(f(f(f(d[0] * d[0]) + f(d[1] * d[1])) + f(d[2] * d[2])).sqrt());
        let elapsed = b[0] - a[0];
        if distance >= 100. || elapsed <= 0. {
            return b;
        }
        let t = f((time - a[0]) / elapsed);
        let mut qa = [a[5], a[6], a[7], a[4]];
        let qb = [b[5], b[6], b[7], b[4]];
        if quaternion_dot(qb, qa) < 0. {
            qa = qa.map(|v| -v);
        }
        let rotation = quat(qa, qb, t);
        [
            time,
            f(f(b[1] - a[1]) * t + a[1]),
            f(f(b[2] - a[2]) * t + a[2]),
            f(f(b[3] - a[3]) * t + a[3]),
            rotation[3],
            rotation[0],
            rotation[1],
            rotation[2],
            a[8],
        ]
    }
    fn previous(&self, index: usize) -> usize {
        let mut i = index;
        while i > 0 {
            i -= 1;
            if self.stamps[i][0] < self.stamps[index][0] {
                return i;
            }
        }
        index
    }
    fn next(&self, index: usize) -> usize {
        for i in index + 1..self.stamps.len() {
            if self.stamps[i][0] > self.stamps[index][0] {
                return i;
            }
        }
        index
    }
    fn velocity(&self, index: usize) -> V {
        let a = self.stamps[self.previous(index)];
        let b = self.stamps[self.next(index)];
        let dt = b[0] - a[0];
        if dt <= 0. {
            [0.; 3]
        } else {
            std::array::from_fn(|i| (b[i + 1] - a[i + 1]) / dt)
        }
    }
    fn acceleration(&self, index: usize) -> V {
        let l = self.previous(index);
        let r = self.next(index);
        if l == index || r == index {
            return [0.; 3];
        }
        let (a, b, c) = (self.stamps[l], self.stamps[index], self.stamps[r]);
        let before = b[0] - a[0];
        let after = c[0] - b[0];
        if before <= 0. || after <= 0. {
            [0.; 3]
        } else {
            std::array::from_fn(|i| {
                2. * ((c[i + 1] - b[i + 1]) / after - (b[i + 1] - a[i + 1]) / before)
                    / (c[0] - a[0])
            })
        }
    }
    fn control(&self, index: usize) -> Q {
        let rotation = norm(q(self.stamps[index]));
        let a = same(norm(q(self.stamps[self.previous(index)])), rotation);
        let b = same(norm(q(self.stamps[self.next(index)])), rotation);
        let inverse = [rotation[0], -rotation[1], -rotation[2], -rotation[3]];
        let x = logarithm(multiply(inverse, a));
        let y = logarithm(multiply(inverse, b));
        multiply(
            rotation,
            exp(std::array::from_fn(|i| (x[i] + y[i]) * (-0.25))),
        )
    }
    fn spline(&self, time: f64, c2: bool) -> Stamp {
        let upper = self.upper(time);
        let index = if upper == 0 { 0 } else { upper - 1 };
        let next = (index + 1).min(self.stamps.len() - 1);
        let a = self.stamps[index];
        let b = self.stamps[next];
        let sample_time = if upper == 0 || upper >= self.stamps.len() {
            a[0]
        } else {
            time
        };
        let dt = b[0] - a[0];
        let t = if dt <= 0. {
            0.
        } else {
            (sample_time - a[0]) / dt
        };
        let va = self.velocity(index);
        let vb = self.velocity(next);
        let p = if c2 {
            let aa = self.acceleration(index);
            let ab = self.acceleration(next);
            let h = [
                1. - 10. * t.powi(3) + 15. * t.powi(4) - 6. * t.powi(5),
                t - 6. * t.powi(3) + 8. * t.powi(4) - 3. * t.powi(5),
                0.5 * t.powi(2) - 1.5 * t.powi(3) + 1.5 * t.powi(4) - 0.5 * t.powi(5),
                10. * t.powi(3) - 15. * t.powi(4) + 6. * t.powi(5),
                -4. * t.powi(3) + 7. * t.powi(4) - 3. * t.powi(5),
                0.5 * t.powi(3) - t.powi(4) + 0.5 * t.powi(5),
            ];
            let terms = [
                (h[0], position(a)),
                (h[1] * dt, va),
                (h[2] * dt * dt, aa),
                (h[3], position(b)),
                (h[4] * dt, vb),
                (h[5] * dt * dt, ab),
            ];
            let mut p = [0.; 3];
            for (h, v) in terms {
                for i in 0..3 {
                    p[i] += h * v[i];
                }
            }
            p
        } else {
            let h = [
                2. * t * t * t - 3. * t * t + 1.,
                t * t * t - 2. * t * t + t,
                -2. * t * t * t + 3. * t * t,
                t * t * t - t * t,
            ];
            std::array::from_fn(|i| {
                h[0] * a[i + 1] + h[1] * dt * va[i] + h[2] * b[i + 1] + h[3] * dt * vb[i]
            })
        };
        let t = t.clamp(0., 1.);
        let rotation = slerp(
            slerp(norm(q(a)), norm(q(b)), t),
            slerp(self.control(index), self.control(next), t),
            2. * t * (1. - t),
        );
        [
            time,
            p[0],
            p[1],
            p[2],
            rotation[0],
            rotation[1],
            rotation[2],
            rotation[3],
            a[8],
        ]
    }
    fn sample(&mut self, time: f64, mode: &str) -> Sample {
        let s = match mode {
            "c1" => self.spline(time, false),
            "c2" => self.spline(time, true),
            _ => self.native(time),
        };
        self.current = Some(s);
        self.recorded = false;
        self.current_time = Some(time);
        self.camera_velocity = [0.; 3];
        self.render_basis = None;
        self.render_velocity = None;
        if mode != "native-smooth" {
            let sample = Sample {
                stamp: s,
                render: None,
            };
            self.last_sample = Some(sample);
            return sample;
        }
        let head = position(s);
        let elapsed = self.last.map(|t| time - t).unwrap_or(0.);
        self.last = Some(time);
        if elapsed > 0. {
            if let Some(tail) = self.head {
                let blend = f(f(elapsed) * 0.01).min(1.);
                let remainder = f(1. - blend);
                for i in 0..3 {
                    let v = f(f(f(head[i] - tail[i]) / f(elapsed)) * 1000.);
                    self.velocity[i] = f(f(v * blend) + f(self.velocity[i] * remainder));
                }
            }
        }
        self.head = Some(head);
        let v = self.velocity;
        let speed = hypot3(v);
        let [w, x, y, z] = q(s);
        let basis = if speed == 0. {
            [
                [
                    1. - 2. * (y * y + z * z),
                    2. * (x * y - w * z),
                    2. * (x * z + w * y),
                ],
                [
                    2. * (x * y + w * z),
                    1. - 2. * (x * x + z * z),
                    2. * (y * z - w * x),
                ],
                [
                    2. * (x * z - w * y),
                    2. * (y * z + w * x),
                    1. - 2. * (x * x + y * y),
                ],
            ]
        } else {
            let direction = v.map(|v| v * (-1. / speed));
            let up = [
                2. * (x * z + w * y),
                2. * (y * z - w * x),
                1. - 2. * (x * x + y * y),
            ];
            let right = [
                -(up[1] * direction[2] - up[2] * direction[1]),
                -(up[2] * direction[0] - up[0] * direction[2]),
                -(up[0] * direction[1] - up[1] * direction[0]),
            ];
            std::array::from_fn(|i| [right[i], direction[i], up[i]])
        };
        self.camera_velocity = self.velocity;
        self.render_basis = Some(basis);
        self.render_velocity = Some((self.velocity, f(speed * 3.6)));
        let sample = Sample {
            stamp: s,
            render: Some(RenderSample {
                velocity: v,
                speed_kmh: f(speed * 3.6),
                basis,
            }),
        };
        self.last_sample = Some(sample);
        sample
    }
    pub fn sample_position(&mut self, time: f64) -> Result<V, String> {
        let point = position(self.sample(time, "native").stamp);
        if !point.into_iter().all(f64::is_finite) {
            return Err(error("Invalid numeric field"));
        }
        Ok(point)
    }
    pub fn command(&mut self, op: u32, a: &[f64], mode: &str) -> Answer {
        match op {
            0 => {
                let time = a.first().copied().ok_or_else(|| error("Missing ghost sample time"))?;
                Ok(self.sample(time, mode).wire())
            }
            1 => {
                self.view = ViewMotion::default();
                self.last = None;
                self.head = None;
                self.velocity = [0.; 3];
                self.last_sample=None;
                Ok(Value::Null)
            }
            2 => {
                if a.len() != 2 {
                    return Err(error("Invalid route range"));
                }
                Ok(json!(self.stamps.iter().filter(|s|s[0]>a[0]&&s[0]<=a[1]).map(|s|json!({"timeMs":s[0],"x":s[1],"y":s[2],"z":s[3],"w":s[4],"qx":s[5],"qy":s[6],"qz":s[7],"status":s[8]})).collect::<Vec<_>>()))
            }
            3 => {
                if a.len() != 5 {
                    return Err(error("Invalid ghost presentation packet"));
                }
                let first = self.sample(a[0], mode);
                let stamp = self.current.unwrap();

                let before = self.sample(a[1], mode);
                let previous = self.current.unwrap();
                let seconds = a[2];
                let velocity = if seconds > 0. {
                    std::array::from_fn(|i| (stamp[i + 1] - previous[i + 1]) / seconds)
                } else {
                    [0.,-0.,0.]
                };
                self.current = Some(stamp);
                self.current.as_mut().unwrap()[0] += a[4];
                self.current_time = Some(a[3]);
                self.camera_velocity = velocity;
                self.render_basis = None;
                self.render_velocity = None;
                self.recorded = true;
                self.last_sample = Some(first);
                let b = openkart_simulation::kart_basis::basis(q(stamp));
                let row = |v: V| json!({"x":v[0],"y":v[1],"z":v[2]});
                let body = json!({"position":{"x":stamp[1],"y":stamp[3],"z":f(-stamp[2])},"right":row([b[0][0],b[2][0],f(-b[1][0])]),"forward":row([f(-b[0][1]),f(-b[2][1]),b[1][1]]),"up":row([b[0][2],b[2][2],f(-b[1][2])]),"linearVelocity":row([velocity[0],velocity[2],-velocity[1]])});
                Ok(
                    json!({"sample":first.wire(),"before":before.wire(),"body":body,"speedKmh":hypot3([velocity[0],velocity[2],-velocity[1]])*3.6}),
                )
            }
            6=>{let s=self.current.ok_or_else(||error("Ghost pose is not sampled"))?;let b=openkart_simulation::kart_basis::basis(q(s));Ok(json!({"position":{"x":s[1],"y":s[3],"z":f(-s[2])},"right":{"x":b[0][0],"y":b[2][0],"z":f(-b[1][0])},"forward":{"x":f(-b[0][1]),"y":f(-b[2][1]),"z":b[1][1]},"up":{"x":b[0][2],"y":b[2][2],"z":f(-b[1][2])}}))},
            4=>Ok(self.view_motion().map(|m|json!({"forwardSpeed":m.forward_speed,"rawSteer":m.raw_steer,"displaySpeedKmh":m.display_speed,"velocity":{"x":m.velocity[0],"y":m.velocity[1],"z":m.velocity[2]}})).unwrap_or(Value::Null)),
            _ => Err(error("Invalid ghost operation")),
        }
    }
}
// Preserve f64 Hermite/SQUAD interpolation and explicit f32 rounding rather
// than alternate interpolation orders. Duplicate-time, sign, teleport,
// smooth-history and CPU/GPU comparisons validate these rules.

pub struct RecordedPresentation {
    pub booster_state: u32,
    pub instant_acceleration: bool,
    pub speed_kmh: f64,
}

#[derive(Default)]
struct ViewMotion {
    position: Option<V>,
    heading: f64,
    time: f64,
    last_booster: u32,
    burst_team: bool,
}
#[derive(Clone, Copy)]
pub struct ViewMotionValue {
    pub forward_speed: f64,
    pub raw_steer: f64,
    pub display_speed: f64,
    pub velocity: V,
}
impl ViewMotion {
    fn update(
        &mut self,
        position: V,
        forward: V,
        body_forward: V,
        time: f64,
        smooth: Option<(V, f64)>,
    ) -> ViewMotionValue {
        // Render smoothing may turn toward sliding velocity while the physical
        // body holds its heading. Only accepted body yaw drives rider steering.
        let heading = body_forward[0].atan2(body_forward[2]);
        let mut out = ViewMotionValue {
            forward_speed: 0.,
            raw_steer: 0.,
            display_speed: 0.,
            velocity: [0.; 3],
        };
        if let Some(previous) = self.position {
            let seconds = (time - self.time) / 1000.;
            if seconds > 0. {
                let d: V = std::array::from_fn(|i| position[i] - previous[i]);
                out.velocity = d.map(|v| v / seconds);
                out.display_speed =
                    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / seconds * 3.6;
                out.forward_speed =
                    (d[0] * forward[0] + d[1] * forward[1] + d[2] * forward[2]) / seconds;
                out.raw_steer = inferred_presentation_steer(self.heading, heading, seconds);
            }
        }
        if let Some((velocity, speed)) = smooth {
            out.velocity = velocity;
            out.forward_speed =
                velocity[0] * forward[0] + velocity[1] * forward[1] + velocity[2] * forward[2];
            out.display_speed = speed;
        }
        self.position = Some(position);
        self.heading = heading;
        self.time = time;
        out
    }
}

/// Render-cadence motion history derived from ghost heading changes. It is
/// independent of the simulation's integration velocity and of camera sampling.
pub fn inferred_presentation_steer(previous: f64, heading: f64, seconds: f64) -> f64 {
    if seconds <= 0. || !seconds.is_finite() {
        return 0.;
    }
    let mut turn = heading - previous;
    if !turn.is_finite() {
        return 0.;
    }
    while turn > std::f64::consts::PI {
        turn -= std::f64::consts::TAU;
    }
    while turn < -std::f64::consts::PI {
        turn += std::f64::consts::TAU;
    }
    if turn.abs() >= std::f64::consts::PI / 180. * seconds {
        turn.signum()
    } else {
        0.
    }
}

#[cfg(test)]
mod inferred_motion_tests {
    use super::*;

    #[test]
    fn cached_ghost_sample_keeps_public_rebase_and_render_state() {
        let words = [
            0., 0., 0., 0., 10000., 0., 0., 0., 0., 2., 100., 200., 50., 10000., 0., 0., 0., 8.,
        ];
        for mode in ["native", "native-smooth"] {
            let mut ghost = Ghost::new(&words).unwrap();
            let mut raw_ghost = Ghost::new(&words).unwrap();
            let mut expected = raw_ghost.command(0, &[50.], mode).unwrap();
            let sample = ghost.source_sample(150., 100., mode, false).unwrap();
            assert_eq!(sample["timeMs"], json!(150.));
            assert_eq!(ghost.current_time, Some(150.));
            if mode == "native-smooth" {
                expected["sample"]["timeMs"] = json!(150.);
                assert_eq!(sample["renderSample"], expected);
            } else {
                expected["timeMs"] = json!(150.);
                assert_eq!(sample, expected);
            }
            let mut cached = ghost.source_sample(350., 100., mode, true).unwrap();
            assert_eq!(
                cached.as_object_mut().unwrap().remove("ended"),
                Some(json!(true))
            );
            assert_eq!(cached, sample);
            assert_eq!(ghost.current_time, Some(150.));
        }
    }
    #[test]
    fn body_yaw_filters_render_slide_and_sampling_noise() {
        let body = [0., 0., 1.];
        let mut view = ViewMotion::default();
        view.update([0.; 3], body, body, 0., None);
        let motion = view.update(
            [1., 0., 1.],
            [1., 0., 0.],
            body,
            100.,
            Some(([10., 0., 10.], 50.)),
        );
        assert_eq!(motion.raw_steer, 0.);
        assert_eq!((motion.forward_speed, motion.display_speed), (10., 50.));
        for seconds in [0.01, 0.05, 0.1, 1.] {
            let degree = std::f64::consts::PI / 180.;
            assert_eq!(
                inferred_presentation_steer(0., 0.25 * degree * seconds, seconds),
                0.
            );
            assert_eq!(
                inferred_presentation_steer(0., 2. * degree * seconds, seconds),
                1.
            );
            assert_eq!(
                inferred_presentation_steer(0., -2. * degree * seconds, seconds),
                -1.
            );
        }
        assert_eq!(inferred_presentation_steer(3.13, -3.13, 0.1), 1.);
        assert_eq!(inferred_presentation_steer(-3.13, 3.13, 0.1), -1.);
        assert_eq!(inferred_presentation_steer(0., 1., 0.), 0.);
    }
}

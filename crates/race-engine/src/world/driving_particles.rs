//! Main's P872 particle reducers. State and vertices remain resident in Bevy.
use crate::actor_math::f;
use crate::number_math::{cos, sin, tan};
use crate::process_fx::WeatherDraw;
type V = [f64; 3];
type M = [f64; 16];
pub fn normalize(v: V) -> V {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let r = 1. / if n == 0. { 1. } else { n };
    v.map(|x| x * r)
}
pub fn point(m: M, v: V) -> V {
    let w = 1. / (m[3] * v[0] + m[7] * v[1] + m[11] * v[2] + m[15]);
    std::array::from_fn(|i| (m[i] * v[0] + m[i + 4] * v[1] + m[i + 8] * v[2] + m[i + 12]) * w)
}
pub fn direction(m: M, v: V) -> V {
    normalize(std::array::from_fn(|i| {
        m[i] * v[0] + m[i + 4] * v[1] + m[i + 8] * v[2]
    }))
}
fn quaternion(mut m: M) -> [f64; 4] {
    let mut scales = std::array::from_fn::<_, 3, _>(|i| {
        let a = i * 4;
        (m[a] * m[a] + m[a + 1] * m[a + 1] + m[a + 2] * m[a + 2]).sqrt()
    });
    // Three Matrix4.decompose negates X for reflected transforms.
    let determinant = m[0] * (m[5] * m[10] - m[9] * m[6]) - m[4] * (m[1] * m[10] - m[9] * m[2])
        + m[8] * (m[1] * m[6] - m[5] * m[2]);
    if determinant < 0. {
        scales[0] = -scales[0];
    }
    for i in 0..3 {
        let r = 1. / scales[i];
        for j in 0..3 {
            m[i * 4 + j] *= r;
        }
    }
    crate::actor_math::quaternion_number(m)
}
pub fn rotate(v: V, q: [f64; 4]) -> V {
    // Three Vector3.applyQuaternion (not a matrix approximation).
    let [x, y, z] = v;
    let [qx, qy, qz, qw] = q;
    let tx = 2. * (qy * z - qz * y);
    let ty = 2. * (qz * x - qx * z);
    let tz = 2. * (qx * y - qy * x);
    [
        x + qw * tx + qy * tz - qz * ty,
        y + qw * ty + qz * tx - qx * tz,
        z + qw * tz + qx * ty - qy * tx,
    ]
}
fn quad(vertices: &mut Vec<f32>, p: V, right: V, up: V, half: f64, alpha: f64) {
    for [x, y, u, v] in [
        [-1., -1., 0., 0.],
        [1., -1., 0., 1.],
        [-1., 1., 1., 0.],
        [1., 1., 1., 1.],
    ] {
        let x = f(x * half);
        let y = f(y * half);
        for i in 0..3 {
            vertices.push(f(f(p[i] + f(right[i] * x)) + f(up[i] * y)) as f32);
        }
        vertices.extend([u as f32, v as f32, 1., 1., 1., alpha as f32]);
    }
}
fn draw(vertices: Vec<f32>, count: usize, visible: bool) -> WeatherDraw {
    WeatherDraw {
        vertices,
        count,
        visible,
    }
}
#[derive(Default)]
pub struct Exhaust {
    particles: Vec<ExhaustParticle>,
    previous: u32,
    emitted: u32,
}
struct ExhaustParticle {
    position: V,
    direction: V,
    vehicle: V,
    speed: f64,
    vehicle_speed: f64,
    scale: f64,
    render_scale: f64,
    alpha: f64,
}
impl Exhaust {
    pub fn reset(&mut self, tick: u32) {
        self.particles.clear();
        self.previous = tick;
        self.emitted = tick;
    }
    pub fn step<E>(
        &mut self,
        tick: u32,
        speed: f64,
        velocity: V,
        root: M,
        ports: &[V],
        next: &mut impl FnMut() -> Result<u32, E>,
    ) -> Result<(), E> {
        let elapsed = tick.wrapping_sub(self.previous);
        if elapsed == 0 {
            return Ok(());
        }
        self.previous = tick;
        let delta = f(f(elapsed as f64) * f(0.001));
        let loss = f(750. * delta);
        let growth = f(7. * delta);
        for p in &mut self.particles {
            for i in 0..3 {
                let v = f(f(p.direction[i] * p.speed) + f(p.vehicle[i] * p.vehicle_speed));
                p.position[i] = f(p.position[i] + f(v * delta));
            }
            p.speed = f(p.speed - f(0.01)).max(0.);
            p.vehicle_speed = f(p.vehicle_speed * f(0.9));
            p.alpha = f(p.alpha - loss).trunc().max(0.);
            p.render_scale = p.scale;
            p.scale = f(p.scale + growth);
        }
        let interval = (120_i32 - (f(f(speed) * f(0.3)).trunc() as i32)) as u32;
        if tick.wrapping_sub(self.emitted) > interval {
            let velocity = velocity.map(f);
            let vehicle_speed = f((velocity[0] * velocity[0]
                + velocity[1] * velocity[1]
                + velocity[2] * velocity[2])
                .sqrt());
            let vehicle = normalize(velocity).map(f);
            let q = quaternion(root);
            for port in ports {
                let jitter = f(f(next()? as f64 / 32767.) * f(0.2) - f(0.1));
                let direction = normalize(rotate([jitter, 1., jitter], q)).map(f);
                let distance = f(f(next()? as f64 / 32767.) * f(0.1));
                let origin = point(root, *port).map(f);
                let position = std::array::from_fn(|i| f(origin[i] + f(direction[i] * distance)));
                if self.particles.len() == 10 {
                    self.particles.remove(0);
                }
                self.particles.push(ExhaustParticle {
                    position,
                    direction,
                    vehicle,
                    speed: 5.,
                    vehicle_speed,
                    scale: 1.,
                    render_scale: 1.,
                    alpha: 125.,
                });
            }
            self.emitted = tick;
        }
        Ok(())
    }
    pub fn geometry(&self, camera: M, visible: bool) -> WeatherDraw {
        let right = normalize(camera[..3].try_into().unwrap());
        let up = normalize(camera[4..7].try_into().unwrap());
        let mut vertices = Vec::with_capacity(self.particles.len() * 36);
        for p in &self.particles {
            quad(
                &mut vertices,
                p.position,
                right,
                up,
                f(f(0.13) * p.render_scale),
                f(p.alpha / 255.),
            );
        }
        draw(vertices, self.particles.len() * 6, visible)
    }
}
#[derive(Default)]
pub struct Wind {
    particles: Vec<WindParticle>,
    previous: Option<u32>,
    emitted: u32,
    enabled: bool,
}
struct WindParticle {
    angle: f64,
    frame: u32,
    position: V,
}
// The original 50-slot ring reserves one slot to distinguish empty from full.
const WIND_PARTICLE_LIMIT: usize = 49;

impl Wind {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn step<E>(
        &mut self,
        tick: u32,
        speed: f64,
        velocity: V,
        view: M,
        next: &mut impl FnMut() -> Result<u32, E>,
    ) -> Result<(), E> {
        if self.previous == Some(tick) {
            return Ok(());
        }
        self.previous = Some(tick);
        let speed = f(speed);
        self.enabled = speed > 170.;
        if !self.enabled {
            return Ok(());
        }
        let level = if speed > 400. {
            5
        } else {
            f(f(f(speed - 170.) / 230.) * 5.).trunc() as usize
        };
        let (interval, radius, count) = [
            (120, 38., 2),
            (110, 37.5, 3),
            (100, 37., 4),
            (80, 36.5, 4),
            (70, 36., 5),
            (70, 36., 5),
        ][level];
        if self.emitted == 0 {
            self.emitted = tick;
        }
        let elapsed = tick.wrapping_sub(self.emitted);
        // Transform the reversed velocity through the actual view basis, with
        // translation removed. Preserve client XYZ rounding before the fixed tilt.
        let reversed = velocity.map(|v| f(-v));
        let relative = std::array::from_fn(|i| {
            f(f(f(view[i] * reversed[0]) + f(view[i + 8] * reversed[2]))
                + f(view[i + 4] * reversed[1]))
        });
        let [x, y, z] = crate::actor_camera::norm(crate::actor_camera::client(relative));
        let tilt = f(10. * std::f64::consts::PI / 180.);
        let (s, c) = (f(sin(tilt)), f(cos(tilt)));
        let direction = [x, f(f(s * y) + f(c * z)), -f(f(c * y) - f(s * z))];
        // P872 and P3563 both use the elapsed milliseconds since the last emission.
        let distance = f(f(f(elapsed as f64) * f(speed * 0.25)) * f(0.001));
        for p in &mut self.particles {
            for i in 0..3 {
                p.position[i] = f(p.position[i] + f(direction[i] * distance));
            }
        }
        if elapsed > interval {
            let pi = std::f64::consts::PI;
            let half = f(pi / 2.);
            let spawn = normalize([f(-tan(f(75. * pi / 180.))), 0., 50.]);
            for (start, end) in [(-half, half), (half, f(3. * pi / 2.))] {
                let step = f(f(end - start) / f(count as f64));
                for i in 0..count {
                    let jitter = f(f(next()? as f64 / 32767.) * f(5. * pi / 180.));
                    let angle = f(f(start + f(step * i as f64)) + jitter);
                    let position = rotate(spawn, [0., 0., -sin(angle / 2.), cos(angle / 2.)])
                        .map(|v| f(v * radius));
                    let frame = next()? & if level < 2 { 2 } else { 3 };
                    if self.particles.len() == WIND_PARTICLE_LIMIT {
                        self.particles.remove(0);
                    }
                    self.particles.push(WindParticle {
                        angle,
                        frame,
                        position,
                    });
                }
            }
            self.emitted = tick;
        }
        Ok(())
    }
    pub fn geometry(&self, visible: bool) -> WeatherDraw {
        let mut vertices = vec![];
        if self.enabled {
            for p in &self.particles {
                let c = f(cos(p.angle));
                let s = f(sin(p.angle));
                let frame = f(f(p.frame as f64 * 42.) / 128.);
                for corner in [0, 1, 2, 2, 1, 3] {
                    let [x, y, z] = [
                        [0., 0.2, -70.],
                        [0., -0.2, -70.],
                        [0.3, 0.2, -24.5],
                        [0.3, -0.2, -24.5],
                    ][corner];
                    vertices.extend([
                        f(f(f(x) * c + f(f(y) * s)) + p.position[0]) as f32,
                        f(f(f(-x) * s + f(f(y) * c)) + p.position[1]) as f32,
                        f(f(z) + p.position[2]) as f32,
                        if corner < 2 { 1. } else { 0. },
                        if corner == 1 || corner == 3 {
                            frame as f32
                        } else {
                            0.
                        },
                        1.,
                        1.,
                        1.,
                        1.,
                    ]);
                }
            }
        }
        let count = vertices.len() / 9;
        draw(vertices, count, visible)
    }
}
#[derive(Default)]
pub struct Crash {
    pub started: Option<u32>,
    cloud: Emitter,
    spark: Emitter,
}
#[derive(Default)]
struct Emitter {
    particles: Vec<Spark>,
    active: bool,
    started: u32,
    previous: u32,
    emitted: u32,
}
struct Spark {
    position: V,
    direction: V,
    born: u32,
    scale: f64,
}
#[derive(Clone, Copy)]
struct Config {
    life: u32,
    interval: u32,
    initial: usize,
    speed: f64,
    decay: f64,
    size: f64,
}
const CLOUD: Config = Config {
    life: 250,
    interval: 60,
    initial: 2,
    speed: 12.,
    decay: 0.9_f32 as f64,
    size: 0.7_f32 as f64,
};
const SPARK: Config = Config {
    life: 300,
    interval: 50,
    initial: 3,
    speed: 31.,
    decay: 0.98_f32 as f64,
    size: 0.1_f32 as f64,
};
impl Emitter {
    fn spawn<E>(&mut self, tick: u32, next: &mut impl FnMut() -> Result<u32, E>) -> Result<(), E> {
        let angle =
            f(f(f(next()? as f64 / 32767.) * f(std::f64::consts::PI))
                - f(std::f64::consts::PI / 2.));
        let direction = [f(sin(angle)), f(cos(angle)), 0.];
        let radius = f(f(next()? as f64 / 32767.) * f(0.6));
        let position = direction.map(|v| f(v * radius));
        if self.particles.len() == 50 {
            self.particles.remove(0);
        }
        self.particles.push(Spark {
            position,
            direction,
            born: tick,
            scale: 1.,
        });
        Ok(())
    }
    fn start<E>(
        &mut self,
        tick: u32,
        c: Config,
        next: &mut impl FnMut() -> Result<u32, E>,
    ) -> Result<(), E> {
        self.active = true;
        self.started = tick;
        self.previous = tick;
        for _ in 0..c.initial {
            self.spawn(tick, next)?;
        }
        Ok(())
    }
    fn step<E>(
        &mut self,
        tick: u32,
        c: Config,
        next: &mut impl FnMut() -> Result<u32, E>,
    ) -> Result<(), E> {
        if !self.active {
            return Ok(());
        }
        if tick.wrapping_sub(self.started) > 180 {
            self.active = false;
        }
        if tick.wrapping_sub(self.emitted) > c.interval {
            self.spawn(tick, next)?;
            self.emitted = tick;
        }
        let distance = f(f(f(tick.wrapping_sub(self.previous) as f64) * f(0.001)) * c.speed);
        self.particles.retain_mut(|p| {
            if tick.wrapping_sub(p.born) > c.life {
                return false;
            }
            for i in 0..3 {
                p.position[i] = f(p.position[i] + f(p.direction[i] * distance));
            }
            p.scale = f(p.scale * c.decay);
            true
        });
        self.previous = tick;
        Ok(())
    }
    fn geometry(&self, c: Config, right: V, up: V, visible: bool) -> WeatherDraw {
        let mut vertices = vec![];
        for p in &self.particles {
            quad(
                &mut vertices,
                p.position,
                right,
                up,
                f(f(c.size * p.scale) * 0.5),
                1.,
            );
        }
        draw(vertices, self.particles.len() * 6, visible)
    }
}
impl Crash {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn start<E>(
        &mut self,
        tick: u32,
        next: &mut impl FnMut() -> Result<u32, E>,
    ) -> Result<(), E> {
        self.started = Some(tick);
        self.cloud.start(tick, CLOUD, next)?;
        self.spark.start(tick, SPARK, next)
    }
    pub fn visible(&self, tick: u32) -> bool {
        self.started.is_some_and(|s| tick.wrapping_sub(s) <= 300)
    }
    pub fn geometry(&self, tick: u32, root: M, camera: M) -> [WeatherDraw; 2] {
        let inverse = openkart_simulation::app_runtime::matrix_inverse(root);
        let right = direction(inverse, camera[..3].try_into().unwrap()).map(f);
        let up = direction(inverse, camera[4..7].try_into().unwrap()).map(f);
        [
            self.spark.geometry(SPARK, right, up, self.visible(tick)),
            self.cloud.geometry(CLOUD, right, up, self.visible(tick)),
        ]
    }
    pub fn step<E>(
        &mut self,
        tick: u32,
        next: &mut impl FnMut() -> Result<u32, E>,
    ) -> Result<(), E> {
        self.cloud.step(tick, CLOUD, next)?;
        self.spark.step(tick, SPARK, next)
    }
}
// PARITY-LOCK(driving-particle-number-math): preserve main's f32 sites and
// Number quaternion arithmetic. Transcendentals use existing sparse V8 ports;
// SIMD/libm replacement needs independent vertex/RNG/pixel and CPU/GPU A/B.

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_simulation::app_runtime::matrix_inverse;

    const IDENTITY_VIEW: M = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];

    #[test]
    fn p3563_wind_preserves_the_view_basis_and_native_distance() {
        // Read from the native particle update with client-space direction
        // [1, 0, up]. Translation is irrelevant to the direction and tilt.
        let rows = [
            (0., [1.5000001192092896, 0., 0.]),
            (
                0.25,
                [1.4552139043807983, 0.35827648639678955, 0.063173808157444],
            ),
        ];
        for (up, expected) in rows {
            let mut wind = Wind {
                particles: vec![WindParticle {
                    angle: 0.,
                    frame: 0,
                    position: [0.; 3],
                }],
                emitted: 1000,
                ..Wind::default()
            };
            let mut view = IDENTITY_VIEW;
            view[1] = up;
            view[13] = 50.;
            wind.step(1020, 300., [-1., 0., 0.], view, &mut || {
                panic!("The 100 ms emission interval has not elapsed")
            })
            .unwrap_or_else(|_: ()| unreachable!());
            assert_eq!(wind.particles[0].position, expected);
            assert_eq!(wind.geometry(true).count, 6);
        }
    }

    #[test]
    fn wind_keeps_only_the_newest_49_particles() {
        let mut wind = Wind::default();
        let view = IDENTITY_VIEW;
        for tick in (1000..=1500).step_by(100) {
            wind.step(tick, 400., [0., 0., -80.], view, &mut || Ok::<u32, ()>(0))
                .unwrap();
        }
        assert_eq!(wind.geometry(true).count, 49 * 6);
        assert!(wind.particles[0].angle > f(-std::f64::consts::PI / 2.));
        assert_eq!(wind.particles[39].angle, f(-std::f64::consts::PI / 2.));
    }

    #[test]
    fn main_oracle_vertices_and_shared_crt_sequence() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/driving-fx-main.json"))
                .unwrap();
        let root: M = serde_json::from_value(fixture["root"].clone()).unwrap();
        let camera: M = serde_json::from_value(fixture["camera"].clone()).unwrap();
        let view = matrix_inverse(camera);
        let velocity: V = serde_json::from_value(fixture["velocity"].clone()).unwrap();
        let ports: Vec<V> = serde_json::from_value(fixture["ports"].clone()).unwrap();
        let (mut exhaust, mut wind, mut crash) =
            (Exhaust::default(), Wind::default(), Crash::default());
        let mut seeds = [12345_u32; 3];
        fn next(seed: &mut u32) -> Result<u32, ()> {
            *seed = seed.wrapping_mul(214013).wrapping_add(2531011);
            Ok((*seed >> 16) & 32767)
        }
        fn exact(actual: &[f32], expected: &serde_json::Value, label: &str, tick: u32) {
            let expected: Vec<f32> = serde_json::from_value(expected.clone()).unwrap();
            assert_eq!(actual.len(), expected.len(), "{label} length @{tick}");
            for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "{label} vertex {i} @{tick}: {a} vs {b}"
                );
            }
        }
        for row in fixture["rows"].as_array().unwrap() {
            let tick = row["tick"].as_u64().unwrap() as u32;
            let speed = row["speed"].as_f64().unwrap();
            if row["reset"] == true {
                exhaust.reset(tick);
                wind.reset();
                crash.reset();
            }
            exhaust
                .step(tick, speed, velocity, root, &ports, &mut || {
                    next(&mut seeds[0])
                })
                .unwrap();
            let e = exhaust.geometry(camera, true);
            exact(&e.vertices, &row["exhaust"]["vertices"], "exhaust", tick);
            assert_eq!(e.count, row["exhaust"]["count"].as_u64().unwrap() as usize);
            wind.step(tick, speed, velocity, view, &mut || next(&mut seeds[1]))
                .unwrap();
            let w = wind.geometry(true);
            exact(&w.vertices, &row["wind"]["vertices"], "wind", tick);
            assert_eq!(w.count, row["wind"]["count"].as_u64().unwrap() as usize);
            if row["trigger"] == true {
                crash.start(tick, &mut || next(&mut seeds[2])).unwrap();
            }
            let [spark, cloud] = crash.geometry(tick, root, camera);
            // Main retains the previous upload while its 300ms owner is hidden.
            if crash.visible(tick) {
                exact(&spark.vertices, &row["crash"]["spark"], "spark", tick);
                exact(&cloud.vertices, &row["crash"]["cloud"], "cloud", tick);
            }
            assert_eq!(
                crash.visible(tick),
                row["crash"]["visible"].as_bool().unwrap()
            );
            crash.step(tick, &mut || next(&mut seeds[2])).unwrap();
            for (index, label) in ["exhaust", "wind", "crash"].iter().enumerate() {
                assert_eq!(
                    seeds[index],
                    row[label]["random"].as_u64().unwrap() as u32,
                    "{label} random @{tick}"
                );
            }
        }
    }
}

use super::{angle_cos, angle_sin, angle_tan, error, f};
use crate::RuntimeError;
#[derive(Clone, Copy, Default)]
pub struct Body {
    pub position: [f64; 3],
    pub right: [f64; 3],
    pub forward: [f64; 3],
    pub up: [f64; 3],
    pub state: u32,
}
#[derive(Clone, Copy)]
pub struct WeatherInput {
    pub time: u32,
    pub width: f64,
    pub height: f64,
    pub camera_view: [f64; 16],
    pub camera_position: [f64; 3],
    pub body: Body,
    pub mirror: bool,
}
#[derive(Clone, Default)]
pub struct WeatherDraw {
    pub vertices: Vec<f32>,
    pub count: usize,
    pub visible: bool,
}
pub(crate) const WEATHER_PARTICLE_CAPACITY: usize = 200;
fn identity() -> [f64; 9] {
    [1., 0., 0., 0., 1., 0., 0., 0., 1.]
}
fn dot(a: f64, b: f64, c: f64, x: f64, y: f64, z: f64) -> f64 {
    f(f(f(a * x) + f(b * y)) + f(c * z))
}
fn multiply(a: [f64; 9], b: [f64; 9]) -> [f64; 9] {
    std::array::from_fn(|i| {
        let row = i / 3 * 3;
        let col = i % 3;
        dot(
            a[row],
            a[row + 1],
            a[row + 2],
            b[col],
            b[3 + col],
            b[6 + col],
        )
    })
}
#[derive(Clone)]
struct Frame {
    basis: [f64; 9],
    position: [f64; 3],
    previous: [f64; 9],
    previous_position: [f64; 3],
    rotation: [f64; 9],
    translation: [f64; 3],
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            basis: identity(),
            position: [0.; 3],
            previous: identity(),
            previous_position: [0.; 3],
            rotation: identity(),
            translation: [0.; 3],
        }
    }
}
impl Frame {
    fn reset(&mut self) {
        self.previous = identity();
        self.previous_position = [0.; 3]
    }
    fn bind_rain(&mut self, body: Body, alternate: bool) {
        let r = body.right;
        let p = body.forward;
        let u = body.up;
        let source = [
            r[0],
            f(-p[0]),
            u[0],
            f(-r[2]),
            p[2],
            f(-u[2]),
            r[1],
            f(-p[1]),
            u[1],
        ];
        let angle = f(-0.06);
        let tilt = f(if alternate { -1.2 } else { 0.4 });
        let cos = f(angle_cos(angle));
        let sin = f(angle_sin(angle));
        let ct = f(angle_cos(tilt));
        let st = f(angle_sin(tilt));
        let intermediate = multiply(source, [cos, -sin, 0., sin, cos, 0., 0., 0., 1.]);
        self.basis = multiply(intermediate, [1., 0., 0., 0., ct, -st, 0., st, ct]);
        self.position = [
            body.position[0],
            f(-body.position[2]),
            f(body.position[1] + if alternate { -2. } else { 2. }),
        ]
    }
    fn camera(&mut self, input: WeatherInput) {
        let m = input.camera_view;
        self.basis = [-m[0], m[2], m[1], m[8], -m[10], -m[9], -m[4], m[6], m[5]].map(f);
        self.position = [
            f(input.camera_position[0]),
            f(-input.camera_position[2]),
            f(input.camera_position[1]),
        ]
    }
    fn copy(&mut self, other: &Frame) {
        self.basis = other.basis;
        self.position = other.position
    }
    fn prepare(&mut self, first: bool) {
        let a = self.basis;
        let b = self.previous;
        self.rotation = std::array::from_fn(|i| {
            let row = i / 3;
            let col = i % 3;
            if first {
                if row == col {
                    1.
                } else {
                    0.
                }
            } else {
                dot(
                    a[row],
                    a[3 + row],
                    a[6 + row],
                    b[col],
                    b[3 + col],
                    b[6 + col],
                )
            }
        });
        let d = std::array::from_fn::<_, 3, _>(|i| f(self.previous_position[i] - self.position[i]));
        self.translation = std::array::from_fn(|i| {
            if first {
                0.
            } else {
                dot(a[i], a[3 + i], a[6 + i], d[0], d[1], d[2])
            }
        });
        self.previous = a;
        self.previous_position = self.position
    }
    fn rebase(&self, position: &mut [f64; 3]) {
        let m = self.rotation;
        let p = *position;
        *position = std::array::from_fn(|i| {
            f(dot(m[i * 3], m[i * 3 + 1], m[i * 3 + 2], p[0], p[1], p[2]) + self.translation[i])
        })
    }
    fn move_(
        &self,
        position: &mut [f64; 3],
        speed: f64,
        elapsed: u32,
        wind: f64,
        first: f64,
        second: f64,
    ) {
        let m = self.basis;
        for axis in 0..3 {
            let fall = f(f(f(f(-m[6 + axis]) * speed) * f(elapsed as f64)) * f(0.001));
            let side = f(f(f(m[3 + axis] * wind) * first) * f(0.05));
            let cross = f(f(f(m[axis] * wind) * second) * f(0.05));
            position[axis] = f(position[axis] + f(f(cross + side) + fall))
        }
    }
}
fn spans(angle: f64, width: f64, height: f64) -> [f64; 2] {
    let span = f(angle_tan(angle));
    [span, f(span * f(width / height))]
}
fn project(position: [f64; 3], horizontal: f64, vertical: f64, rain: bool) -> ([f64; 3], bool) {
    let depth = f(-position[1]);
    let scale = f(if rain { 200. / 190. } else { 400. / 390. });
    let offset = f(-10. * scale);
    let inverse = f(1. / depth);
    let out = [
        f(f(-position[0] * f(1. / horizontal)) * inverse),
        f(f(position[2] * f(1. / vertical)) * inverse),
        f(f(f(scale * depth) + offset) * inverse),
    ];
    let valid = (10. ..=200.).contains(&depth)
        && out[0] >= if rain { -1.2 } else { -1. }
        && out[0] <= if rain { 1.2 } else { 1. }
        && out[1] >= -1.
        && out[1] <= if rain { 1.5 } else { 1. };
    (out, valid)
}
#[derive(Clone, Default)]
struct Particle {
    active: bool,
    position: [f64; 3],
    size: f64,
    speed: f64,
    life: u32,
    u0: f64,
    u1: f64,
}
#[derive(Clone)]
struct DrawSlot {
    particle: usize,
    projected: [f64; 3],
    alpha: f64,
}
pub(crate) struct Weather {
    pub(crate) random: u32,
    rain: bool,
    particles: Vec<Particle>,
    draws: Vec<DrawSlot>,
    normal: Frame,
    alternate: Frame,
    frame: Frame,
    bound: bool,
    enabled: bool,
    previous: u32,
    spawn_accumulator: u32,
    fade_remaining: u32,
    queued: u32,
    first_draw: bool,
    draw_alpha: f64,
    visible: usize,
    positions: Vec<f32>,
    colors: Vec<f32>,
    uvs: Vec<f32>,
}
impl Weather {
    pub(crate) fn is_rain(&self) -> bool {
        self.rain
    }
    pub(crate) fn new(rain: bool, random: u32, enabled: bool) -> Self {
        let mut v = Self {
            random,
            rain,
            particles: vec![Particle::default(); WEATHER_PARTICLE_CAPACITY],
            draws: (0..WEATHER_PARTICLE_CAPACITY)
                .map(|particle| DrawSlot {
                    particle,
                    projected: [0.; 3],
                    alpha: 0.,
                })
                .collect(),
            normal: Frame::default(),
            alternate: Frame::default(),
            frame: Frame::default(),
            bound: false,
            enabled: false,
            previous: 0,
            spawn_accumulator: 0,
            fade_remaining: 0,
            queued: 0,
            first_draw: true,
            draw_alpha: f(1.),
            visible: 0,
            positions: vec![0.; 2400],
            colors: vec![0.; 3200],
            uvs: vec![0.; 1600],
        };
        v.reset(enabled);
        v
    }
    pub(crate) fn reset(&mut self, enabled: bool) {
        for p in &mut self.particles {
            p.active = false
        }
        if self.rain {
            self.positions.fill(0.);
            self.colors.fill(0.);
        }
        self.visible = 0;
        self.enabled = false;
        self.previous = 0;
        self.bound = false;
        self.first_draw = true;
        self.frame.reset();
        self.spawn_accumulator = 0;
        self.fade_remaining = 0;
        self.queued = 0;
        self.draw_alpha = f(1.);
        if self.rain {
            self.set_enabled(enabled)
        } else {
            self.enabled = true
        }
    }
    pub(crate) fn needs_update(&self, time: u32, mirror: bool) -> Result<bool, RuntimeError> {
        if mirror {
            if self.rain {
                return Err(error("Rain has no independent mirror update"));
            }
            if time != self.previous {
                return Err(error(
                    "Mirror snow effects require the same frame's world update",
                ));
            }
            return Ok(true);
        }
        Ok(time != self.previous)
    }
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if enabled {
            if !self.enabled {
                self.fade_remaining = 1500
            }
        } else {
            self.fade_remaining = 0
        }
        self.enabled = enabled
    }
    fn spawn(
        &mut self,
        mut count: u32,
        horizontal: f64,
        vertical: f64,
        next: &mut impl FnMut(u32) -> Result<u32, RuntimeError>,
    ) -> Result<(), RuntimeError> {
        for p in &mut self.particles {
            if count == 0 {
                break;
            }
            if p.active {
                continue;
            }
            p.active = true;
            p.size = if self.rain {
                10. + (next(self.random)? % 14) as f64
            } else {
                5. + (next(self.random)? % 7) as f64
            };
            let depth = f(10. + f((next(self.random)? % 100) as f64) * f(0.01) * f(190.));
            let x = f(f((next(self.random)? % 200) as f64) * f(0.01) - f(1.));
            let y = f(f((next(self.random)? % 200) as f64) * f(0.01)
                - f(if self.rain { 0.5 } else { 1. }));
            p.position = [
                f(f(x * horizontal) * depth),
                -depth,
                f(f(y * vertical) * depth),
            ];
            p.speed = if self.rain {
                300. + (next(self.random)? % 300) as f64
            } else {
                40. + (next(self.random)? % 40) as f64
            };
            p.u1 = if !self.rain || y < 0.5 {
                f((next(self.random)? % 2) as f64 * 0.5)
            } else {
                0.
            };
            p.u0 = f(p.u1 - 0.5);
            p.life = if self.rain {
                2000 + next(self.random)? % 3000
            } else {
                2000 + next(self.random)? % 5000
            };
            count -= 1
        }
        Ok(())
    }
    pub(crate) fn update(
        &mut self,
        input: WeatherInput,
        next: &mut impl FnMut(u32) -> Result<u32, RuntimeError>,
    ) -> Result<WeatherDraw, RuntimeError> {
        let tick = input.time;
        if input.mirror {
            if self.rain {
                return Err(error("Rain has no independent mirror update"));
            }
            if tick != self.previous {
                return Err(error(
                    "Mirror snow effects require the same frame's world update",
                ));
            }
            return self.mirror(input, next);
        }
        if tick == self.previous {
            return Ok(self.draw());
        }
        if self.rain && !self.bound {
            self.normal.bind_rain(input.body, false);
            self.alternate.bind_rain(input.body, true);
            self.bound = true
        }
        let elapsed = tick.wrapping_sub(self.previous).min(1000);
        self.previous = tick;
        let mut fade = f(1.);
        if self.fade_remaining > 0 {
            if self.fade_remaining > elapsed {
                self.fade_remaining -= elapsed;
                fade = f(f((1500 - self.fade_remaining) as f64) * f(1. / 1500.))
            } else {
                self.fade_remaining = 0
            }
        }
        self.spawn_accumulator += elapsed;
        let mut count = self.queued;
        if self.spawn_accumulator > if self.rain { 300 } else { 500 } {
            count += self.spawn_accumulator >> 7;
            self.spawn_accumulator = 0
        }
        self.queued = 0;
        let [horizontal, vertical] = spans(
            if self.rain {
                f(0.6544979810714722)
            } else {
                0.7853975892066956
            },
            input.width,
            input.height,
        );
        if self.enabled {
            self.spawn(count, horizontal, vertical, next)?
        }
        let delta = if self.rain {
            if input.body.state == 0 {
                self.frame.copy(&self.normal)
            } else {
                self.frame.copy(&self.alternate)
            }
            self.frame.prepare(false);
            elapsed
        } else {
            self.frame.camera(input);
            self.frame.prepare(self.first_draw);
            let delta = if self.first_draw { 0 } else { elapsed };
            self.first_draw = false;
            self.draw_alpha = fade;
            delta
        };
        for p in &mut self.particles {
            if p.active {
                self.frame.rebase(&mut p.position)
            }
        }
        let wind = f(f((next(self.random)? % 50) as f64 - 25.) * f(delta as f64) * f(0.001));
        let mut draws = Vec::new();
        for (index, p) in self.particles.iter_mut().enumerate() {
            if !p.active {
                continue;
            }
            if p.life <= delta {
                p.active = false;
                continue;
            }
            p.life -= delta;
            self.frame.move_(
                &mut p.position,
                p.speed,
                delta,
                wind,
                (next(self.random)? % 20) as f64,
                (next(self.random)? % 20) as f64,
            );
            let (projected, valid) = project(p.position, horizontal, vertical, self.rain);
            self.draws[draws.len()].projected = projected;
            if !valid {
                p.life = 0;
                self.queued += 1;
                continue;
            }
            let alpha = f((if p.life >= 1000 {
                1.
            } else {
                p.life as f64 * 0.001
            }) * fade);
            self.draws[draws.len()].particle = index;
            self.draws[draws.len()].alpha = alpha;
            draws.push((p.clone(), projected, alpha))
        }
        self.quads(&draws, input.width, input.height);
        Ok(self.draw())
    }
    fn mirror(
        &mut self,
        input: WeatherInput,
        next: &mut impl FnMut(u32) -> Result<u32, RuntimeError>,
    ) -> Result<WeatherDraw, RuntimeError> {
        let [horizontal, vertical] = spans(0.7853975892066956, input.width, input.height);
        self.frame.camera(input);
        self.frame.prepare(false);
        for p in &mut self.particles {
            if p.active {
                self.frame.rebase(&mut p.position)
            }
        }
        next(self.random)?;
        let mut draws = Vec::new();
        for (index, p) in self.particles.iter_mut().enumerate() {
            if !p.active {
                continue;
            }
            if p.life == 0 {
                p.active = false;
                continue;
            }
            next(self.random)?;
            next(self.random)?;
            let (projected, valid) = project(p.position, horizontal, vertical, false);
            self.draws[draws.len()].projected = projected;
            if !valid {
                p.life = 0;
                self.queued += 1;
                continue;
            }
            let alpha = f((if p.life >= 1000 {
                1.
            } else {
                p.life as f64 * 0.001
            }) * self.draw_alpha);
            self.draws[draws.len()].particle = index;
            self.draws[draws.len()].alpha = alpha;
            draws.push((p.clone(), projected, alpha))
        }
        self.quads(&draws, input.width, input.height);
        Ok(self.draw())
    }
    fn quads(&mut self, draws: &[(Particle, [f64; 3], f64)], width: f64, height: f64) {
        let mut vertex = 0;
        for (p, projected, alpha) in draws {
            let size = f(f(1.8 - projected[2]) * p.size);
            let dx = size * 2. / width.max(1.);
            let dy = if self.rain {
                size * 2.4 * 2. / height.max(1.)
            } else {
                size * 2. / height.max(1.)
            };
            for corner in 0..4 {
                self.positions[vertex * 3] = (if corner < 2 {
                    projected[0] - dx
                } else {
                    projected[0] + dx
                }) as f32;
                self.positions[vertex * 3 + 1] = (if corner == 0 || corner == 3 {
                    projected[1] + dy
                } else {
                    projected[1] - dy
                }) as f32;
                self.positions[vertex * 3 + 2] = f(f(projected[2] * 2.) - 1.) as f32;
                self.colors[vertex * 4..vertex * 4 + 4].copy_from_slice(&[
                    1.,
                    1.,
                    1.,
                    *alpha as f32,
                ]);
                self.uvs[vertex * 2] = (if corner < 2 {
                    if self.rain {
                        f(p.u1 - 0.5)
                    } else {
                        p.u0
                    }
                } else {
                    p.u1
                }) as f32;
                self.uvs[vertex * 2 + 1] = if corner == 1 || corner == 2 { 0.5 } else { 0. };
                vertex += 1
            }
        }
        self.visible = draws.len()
    }
    pub(crate) fn draw(&self) -> WeatherDraw {
        let mut vertices = Vec::with_capacity(self.visible * 36);
        for i in 0..self.visible * 4 {
            vertices.extend_from_slice(&self.positions[i * 3..i * 3 + 3]);
            vertices.extend_from_slice(&self.uvs[i * 2..i * 2 + 2]);
            vertices.extend_from_slice(&self.colors[i * 4..i * 4 + 4]);
        }
        WeatherDraw {
            vertices,
            count: self.visible * 6,
            visible: self.visible != 0,
        }
    }
    pub(crate) fn state(&self) -> Vec<f64> {
        vec![
            (self.visible * 6) as f64,
            self.particles.iter().filter(|p| p.active).count() as f64,
            self.enabled as u8 as f64,
            self.previous as f64,
            self.spawn_accumulator as f64,
            self.fade_remaining as f64,
            self.queued as f64,
            self.first_draw as u8 as f64,
            self.draw_alpha,
            self.bound as u8 as f64,
        ]
    }
    pub(crate) fn set_field(&mut self, index: u32, value: f64) -> Result<(), RuntimeError> {
        match index {
            2 => self.enabled = value != 0.,
            3 => self.previous = super::uint(value),
            4 => self.spawn_accumulator = super::uint(value),
            5 => self.fade_remaining = super::uint(value),
            6 => self.queued = super::uint(value),
            7 => self.first_draw = value != 0.,
            8 => self.draw_alpha = value,
            9 => self.bound = value != 0.,
            _ => return Err(error("Unknown native weather field")),
        }
        Ok(())
    }
    pub(crate) fn snapshot(&self) -> Vec<f64> {
        let mut out = self.state();
        out.extend(self.positions.iter().map(|v| *v as f64));
        out.extend(self.colors.iter().map(|v| *v as f64));
        out.extend(self.uvs.iter().map(|v| *v as f64));
        for p in &self.particles {
            out.extend([
                p.active as u8 as f64,
                p.position[0],
                p.position[1],
                p.position[2],
                p.size,
                p.speed,
                p.life as f64,
                p.u0,
                p.u1,
            ]);
        }
        for draw in &self.draws {
            out.extend([
                draw.particle as f64,
                draw.projected[0],
                draw.projected[1],
                draw.projected[2],
                draw.alpha,
            ]);
        }
        for frame in [&self.frame, &self.normal, &self.alternate] {
            out.extend(frame.basis);
            out.extend(frame.position);
            out.extend(frame.previous);
            out.extend(frame.previous_position);
            out.extend(frame.rotation);
            out.extend(frame.translation);
        }
        out
    }
}
const LAYOUT: [f64; 70] = [
    1., 1.5, 0., 0., 0., 0.5, 0.5, 0.8, 0.125, 0., 0.5, 0.25, 0.75, 0.5, 0.7, 0.2, 0., 0.5, 0.25,
    0.75, 0.5, 0.5, 0.3, 0., 0.5, 0., 0.75, 0.25, 0.333, 0.25, 0., 0., 0.5, 0.5, 1., 0.125, 0.125,
    0., 0.5, 0., 0.75, 0.25, -0.181, 0.25, 0., 0.75, 0., 1., 0.25, -0.25, 0.4, 0., 0.5, 0.25, 0.75,
    0.5, -0.4, 0.5, 0., 0., 0.5, 0.5, 1., -0.8, 1., 0., 0., 0.5, 0.5, 1.,
];
const SHEAR: [f64; 10] = [0., 0., 0., 0., 0., 0., 0., 0.1, 0.125, 0.25];
pub(crate) struct Lens {
    pub(crate) point: [f64; 3],
    pub(crate) enabled: bool,
    pub(crate) visible: bool,
    pub(crate) positions: Vec<f32>,
}
impl Lens {
    pub(crate) fn new(point: [f64; 3]) -> Self {
        Self {
            point,
            enabled: false,
            visible: false,
            positions: vec![0.; 120],
        }
    }
    pub(crate) fn reset(&mut self) {
        self.enabled = false;
        self.visible = false
    }
    pub(crate) fn set_enabled(&mut self, value: bool) {
        self.enabled = value;
        if !value {
            self.visible = false
        }
    }
    pub(crate) fn positions(&mut self, x: f64, y: f64, width: f64, height: f64) {
        let aspect = f(f(width) / f(height));
        for i in 0..10 {
            let row = i * 7;
            let cx = f(x * f(LAYOUT[row]));
            let cy = f(y * f(LAYOUT[row]));
            let hw = f(f(LAYOUT[row + 1]) * f(0.4));
            let hh = f(hw * aspect);
            let shear = f(x * f(SHEAR[i]));
            let left = f(cx - hw);
            let right = f(cx + hw);
            let top = f(cy + hh);
            let bottom = f(cy - hh);
            let points = [
                f(left + shear),
                top,
                -1.,
                f(right + shear),
                top,
                -1.,
                left,
                bottom,
                -1.,
                right,
                bottom,
                -1.,
            ];
            for (j, v) in points.into_iter().enumerate() {
                self.positions[i * 12 + j] = v as f32
            }
        }
    }
    pub(crate) fn update(
        &mut self,
        projection: [f64; 16],
        view: [f64; 16],
        width: f64,
        height: f64,
    ) -> WeatherDraw {
        if !self.enabled {
            return self.draw();
        }
        let matrix: [f64; 16] = std::array::from_fn(|i| {
            let row = i % 4;
            let col = i / 4 * 4;
            projection[row] * view[col]
                + projection[row + 4] * view[col + 1]
                + projection[row + 8] * view[col + 2]
                + projection[row + 12] * view[col + 3]
        });
        let point = self.point;
        let clip: [f64; 4] = std::array::from_fn(|i| {
            f(matrix[i] * point[0]
                + matrix[i + 4] * point[1]
                + matrix[i + 8] * point[2]
                + matrix[i + 12])
        });
        let [x, y, z, w] = clip;
        let sx = f(x / w);
        let sy = f(y / w);
        if !(w > f(0.00001)) || sx < -1. || sx > 1. || sy < -1. || sy > 1. || z < -w {
            self.visible = false;
            return self.draw();
        }
        self.positions(sx, sy, width, height);
        self.visible = true;
        self.draw()
    }
    pub(crate) fn draw(&self) -> WeatherDraw {
        let mut vertices = Vec::with_capacity(360);
        for i in 0..10 {
            let row = i * 7;
            let uv = [
                f(LAYOUT[row + 3]),
                f(LAYOUT[row + 4]),
                f(LAYOUT[row + 5]),
                f(LAYOUT[row + 4]),
                f(LAYOUT[row + 3]),
                f(LAYOUT[row + 6]),
                f(LAYOUT[row + 5]),
                f(LAYOUT[row + 6]),
            ];
            for j in 0..4 {
                vertices.extend_from_slice(&self.positions[i * 12 + j * 3..i * 12 + j * 3 + 3]);
                vertices.extend([uv[j * 2] as f32, uv[j * 2 + 1] as f32, 1., 1., 1., 1.]);
            }
        }
        WeatherDraw {
            vertices,
            count: if self.visible { 60 } else { 0 },
            visible: self.visible,
        }
    }
    pub(crate) fn snapshot(&self) -> Vec<f64> {
        let mut out = vec![self.enabled as u8 as f64, self.visible as u8 as f64];
        out.extend(self.point);
        out.extend(self.positions.iter().map(|v| *v as f64));
        out
    }
}
// PARITY-LOCK(process-weather-transcendentals): host Math sin/cos/tan primitives
// preserve the original Float64 result before each Float32 boundary. Native
// libm/SIMD are candidates, not claimed faster; validate all pose/near/depth and
// 200-slot RNG/clip/mirror boundaries before adopting. Benefit NOT_MEASURED.
pub(crate) fn lens_uv() -> Vec<f64> {
    let mut out = Vec::with_capacity(80);
    for i in 0..10 {
        let r = i * 7;
        out.extend([
            f(LAYOUT[r + 3]),
            f(LAYOUT[r + 4]),
            f(LAYOUT[r + 5]),
            f(LAYOUT[r + 4]),
            f(LAYOUT[r + 3]),
            f(LAYOUT[r + 6]),
            f(LAYOUT[r + 5]),
            f(LAYOUT[r + 6]),
        ]);
    }
    out
}
pub(crate) fn quad_indices(count: usize, lens: bool) -> impl Iterator<Item = u32> {
    (0..count).flat_map(move |i| {
        let v = i as u32 * 4;
        if lens {
            [v, v + 1, v + 2, v + 2, v + 1, v + 3]
        } else {
            [v, v + 1, v + 2, v, v + 2, v + 3]
        }
    })
}

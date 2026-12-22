//! Stateful viewing cameras, sharing the Main World and resident body sources.
use crate::actor_camera::{
    add, basis, client, column, cross, dot, interpolate, qdot, quaternion, scale,
};
use crate::view_frame::ViewCamera;
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::ecs::system::{SystemParam, SystemState};
use bevy::prelude::*;
use core::Kernel;
use openkart_simulation::app_runtime as core;
use std::collections::BTreeMap;
pub(crate) mod inset;
type V = [f64; 3];
type B = [V; 3];
type Q = [f64; 4];
fn f(n: f64) -> f64 {
    n as f32 as f64
}
fn err(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] - b[i]))
}
fn neg(a: V) -> V {
    scale(a, -1.)
}
fn length(a: V) -> f64 {
    f(dot(a, a).sqrt())
}
fn norm(a: V) -> V {
    let n = length(a);
    if n == 0. {
        [1.; 3]
    } else {
        a.map(|v| f(v / n))
    }
}
fn world_point(a: V) -> V {
    [a[0], a[2], f(-a[1])]
}
fn rows(columns: B) -> B {
    std::array::from_fn(|r| std::array::from_fn(|c| columns[c][r]))
}
fn mix(a: f64, b: f64, t: f64) -> f64 {
    f(f(f(1. - t) * a) + f(b * t))
}
fn blend(target: V, previous: V, t: f64) -> V {
    add(scale(target, t), scale(previous, f(1. - t)))
}
fn fraction(n: u32, d: f64) -> f64 {
    f(f(n as f64) / f(d)).min(1.)
}
// PARITY-LOCK(camera-trig-import): preserve the original Number transcendental
// primitives and f32 boundaries. Native libm/Bevy projection math could remove
// imports; gains NOT_MEASURED. Require signed-zero, all camera states, accumulated
// poses/pixels, recovery and isolated CPU/GPU A/B before replacing them.
fn trig(n: f64) -> (f64, f64) {
    (f(crate::number_math::cos(n)), f(crate::number_math::sin(n)))
}
fn qmix(previous: Q, next: Q, t: f64) -> Q {
    interpolate(
        if qdot(previous, next) < 0. {
            previous.map(|v| f(v * -1.))
        } else {
            previous
        },
        next,
        t,
    )
}
fn resolution(degrees: f64) -> f64 {
    let half = f32::from_bits(0x3c0efa2e) as f64;
    let ratio = f(f(900.) / f(1600.));
    f(f(crate::number_math::atan(f(f(crate::number_math::tan(f(
        degrees * half,
    ))) / ratio)))
        / half)
}
fn base_fov() -> f64 {
    resolution(f32::from_bits(0x426f5c9d) as f64)
}
fn multiply(from: B, by: B) -> B {
    by.map(|row| {
        add(
            add(scale(from[0], row[0]), scale(from[1], row[1])),
            scale(from[2], row[2]),
        )
    })
}
fn yaw_pitch(position: V, target: V, yaw: f64, pitch: f64) -> B {
    let direction = norm(sub(target, position));
    let (c, s) = trig(f(yaw));
    let forward = [
        f(f(f(c * direction[0]) + f(f(-s) * direction[1])) + f(0. * direction[2])),
        f(f(f(s * direction[0]) + f(c * direction[1])) + f(0. * direction[2])),
        f(f(f(0. * direction[0]) + f(0. * direction[1])) + direction[2]),
    ];
    let right = norm(cross(forward, [0., 0., 1.]));
    let up = cross(right, forward);
    let back = neg(forward);
    let side = neg(right);
    let (c, s) = trig(f(pitch));
    [
        std::array::from_fn(|i| f(f(f(side[i] * 1.) + f(back[i] * 0.)) + f(up[i] * 0.))),
        std::array::from_fn(|i| f(f(f(side[i] * 0.) + f(back[i] * c)) + f(up[i] * s))),
        std::array::from_fn(|i| f(f(f(side[i] * 0.) + f(back[i] * f(-s))) + f(up[i] * c))),
    ]
}
#[derive(Clone)]
pub struct Frame {
    pub position: V,
    pub columns: B,
    pub hfov: f64,
    pub near: f64,
    pub far: f64,
    pub look_target: Option<V>,
    pub look_up: V,
}
impl Frame {
    fn values(&self) -> Vec<f64> {
        let mut out = self.position.to_vec();
        for column in self.columns {
            out.extend(column);
        }
        out.extend([self.hfov, self.near, self.far]);
        out
    }
}
struct Body {
    position: V,
    columns: B,
    velocity: V,
}
#[derive(Resource, Default)]
struct Cameras {
    next: u32,
    entries: BTreeMap<u32, Camera>,
    authored: BTreeMap<u32, (u32, u32, [f64; 3])>,
}
#[derive(SystemParam)]
pub(crate) struct CameraParams<'w, 's> {
    cameras: ResMut<'w, Cameras>,
    kernel: core::KernelParams<'w, 's>,
    sources: crate::race_lifecycle::DriverParams<'w, 's>,
    modes: crate::race_modes::ModeParams<'w, 's>,
    replay: crate::replay_runtime::CameraParams<'w>,
}
#[derive(SystemParam)]
pub(crate) struct CameraReadParams<'w> {
    cameras: Option<Res<'w, Cameras>>,
}
impl CameraReadParams<'_> {
    pub(crate) fn matrix(&self, id: u32, aspect: f64) -> Result<[f64; 53], RuntimeError> {
        matrix_from(self.cameras.as_deref(), id, aspect)
    }
    pub(crate) fn resolve(
        &self,
        owner: Option<u32>,
        viewport: [f64; 2],
        input: &CameraInput,
    ) -> Result<ViewCamera, RuntimeError> {
        resolve_input(owner, viewport, input, |id, aspect| self.matrix(id, aspect))
    }
}
/// Fixed external input facts. Validation remains inside the selected bound or
/// unbound branch: a bound camera deliberately ignores host matrix words.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CameraInput {
    Viewport,
    Semantic([f64; 2]),
    Explicit([f64; 53]),
    Unsupported,
}
impl CameraInput {
    pub(crate) fn decode(values: &[f64]) -> Self {
        match values.len() {
            0 => Self::Viewport,
            2 => Self::Semantic(values.try_into().unwrap()),
            53 => Self::Explicit(values.try_into().unwrap()),
            _ => Self::Unsupported,
        }
    }
    fn bound_facts(&self, viewport: [f64; 2]) -> Result<(f64, f64), &'static str> {
        let (aspect, black) = match self {
            Self::Viewport => (viewport[0] / viewport[1], 0.),
            Self::Semantic(v) => (v[0], v[1]),
            Self::Explicit(v) => (v[49], v[52]),
            Self::Unsupported => return Err("Native camera semantic input"),
        };
        if !aspect.is_finite() || aspect <= 0. || ![0., 1.].contains(&black) {
            return Err("Native camera viewport");
        }
        Ok((aspect, black))
    }
}
fn resolve_input(
    owner: Option<u32>,
    viewport: [f64; 2],
    input: &CameraInput,
    mut matrix: impl FnMut(u32, f64) -> Result<[f64; 53], RuntimeError>,
) -> Result<ViewCamera, RuntimeError> {
    if let Some(owner) = owner {
        let (aspect, black) = input.bound_facts(viewport).map_err(err)?;
        let mut values = matrix(owner, aspect)?;
        values[52] = black;
        ViewCamera::decode(&values).map_err(err)
    } else {
        let CameraInput::Explicit(values) = input else {
            return Err(err("Unbound camera input"));
        };
        ViewCamera::decode(values).map_err(err)
    }
}
pub(crate) fn resolve(
    world: &World,
    owner: Option<u32>,
    viewport: [f64; 2],
    input: &CameraInput,
) -> Result<ViewCamera, RuntimeError> {
    resolve_input(owner, viewport, input, |id, aspect| {
        matrix(world, id, aspect)
    })
}
struct Camera {
    kind: u32,
    initialized: bool,
    last: u32,
    last_exact: Option<f64>,
    elapsed: u32,
    renew: bool,
    phase: u32,
    anchor: u32,
    position: V,
    target: V,
    orientation: B,
    q: Q,
    height: f64,
    distance_scale: f64,
    speed: f64,
    fov: f64,
    race_fov: f64,
    gaze_elapsed: f64,
    zoom: f64,
    mode: f64,
    frame: Option<Frame>,
}
impl Camera {
    fn new(kind: u32, mode: f64) -> Self {
        Self {
            kind,
            initialized: false,
            last: 0,
            last_exact: None,
            elapsed: 0,
            renew: true,
            phase: 0,
            anchor: 0,
            position: [0.; 3],
            target: [0.; 3],
            orientation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            q: [0., 0., 0., 1.],
            height: if kind == 1 { 40. } else { 3. },
            distance_scale: f(if kind == 3 { 1.6 } else { 1.5 }),
            speed: 0.,
            race_fov: if kind == 6 {
                if mode != 0. {
                    75.
                } else {
                    f32::from_bits(0x426f5c9d) as f64
                }
            } else {
                base_fov()
            },
            gaze_elapsed: 0.,
            fov: if kind == 6 {
                if mode != 0. {
                    75.
                } else {
                    f32::from_bits(0x426f5c9d) as f64
                }
            } else if kind == 2 || kind == 3 {
                f(91.308533)
            } else {
                base_fov()
            },
            zoom: 0.,
            mode,
            frame: None,
        }
    }
    fn frame(&self, position: V, columns: B, hfov: f64, near: f64, far: f64) -> Frame {
        Frame {
            position: world_point(position),
            columns: columns.map(world_point),
            hfov,
            near,
            far,
            look_target: None,
            look_up: [0., 1., 0.],
        }
    }
    fn update(
        &mut self,
        time: f64,
        body: Body,
        input: [f64; 4],
        state: f64,
        action: bool,
        scale_z: f64,
        far: f64,
        anchor: Option<(V, V)>,
        mut ray: impl FnMut(V, f64) -> Option<f64>,
    ) -> Result<Option<Frame>, RuntimeError> {
        let tick = core::number_word(time);
        let elapsed = if self.kind == 0 {
            if self.initialized {
                tick.wrapping_sub(self.last)
            } else {
                0
            }
        } else {
            if self.last == 0 {
                self.last = tick;
            }
            tick.wrapping_sub(self.last)
        };
        self.last = tick;
        let position = body.position;
        let mut body_columns = body.columns;
        body_columns[1] = body_columns[1].map(|value| if value == 0. { 0. } else { value });
        let body_basis = rows(body_columns);
        let active = (state >= 1. && state <= 11.) || (state >= 13. && state <= 16.) || action;
        let output = match self.kind {
            0 => {
                let orientation = quaternion(body_basis);
                let speed = length(body.velocity);
                if !self.initialized {
                    self.q = orientation;
                    self.speed = speed;
                    self.fov = base_fov();
                    self.zoom = 0.;
                } else {
                    self.q = qmix(self.q, orientation, fraction(elapsed, 400.));
                    self.speed = mix(
                        self.speed,
                        speed,
                        fraction(elapsed, if self.speed > speed { 100. } else { 10000. }),
                    );
                    self.fov = mix(
                        self.fov,
                        if active {
                            resolution(f32::from_bits(0x42bbdda8) as f64)
                        } else {
                            base_fov()
                        },
                        fraction(elapsed, if active { 1000. } else { 1500. }),
                    );
                }
                let zoom = f(self.zoom + f(input[0]));
                if zoom > -50. && zoom <= 0. {
                    self.zoom = zoom;
                }
                let b = basis(self.q);
                let pitch = f(f(self.speed.max(0.) / 400.) + f(0.25));
                let (c, s) = trig(pitch);
                let pitched = b.map(|v| {
                    [
                        v[0],
                        f(f(c * v[1]) + f(s * v[2])),
                        f(f(f(-s) * v[1]) + f(c * v[2])),
                    ]
                });
                let mut distance = f(f(self.speed * f(0.015)) + f(5.5));
                distance = f(5.5).max(f(f(self.speed * f(0.03)) + distance));
                let scale = f(scale_z);
                let small = scale < 1.;
                let height = f(f(f(
                    f(f(f(scale - f(if small { 1.4 } else { 1. })) * f(0.7)) + 1.) * f(1.5),
                ) + f(1.5))
                    + f(self.speed / 60.));
                distance =
                    f(f(f(f(scale - f(if small { 1.3 } else { 1. })) * f(0.5)) + 1.) * distance);
                let mut body_back = neg(column(body_basis, 1));
                body_back[2] = f(body_back[2] - f(0.4));
                let back = column(b, 1);
                let up = column(b, 2);
                let desired = std::array::from_fn(|i| {
                    f(
                        f(f(position[i] + f(body_back[i] * self.zoom)) + f(back[i] * distance))
                            + f(up[i] * height),
                    )
                });
                if !self.initialized || length(sub(self.position, desired)) > 180. {
                    self.position = desired
                } else {
                    for i in 0..3 {
                        self.position[i] =
                            mix(self.position[i], desired[i], fraction(elapsed, 120.));
                    }
                }
                self.initialized = true;
                self.frame(
                    self.position,
                    [column(pitched, 0), column(pitched, 1), column(pitched, 2)],
                    self.fov,
                    0.13,
                    far,
                )
            }
            1 => {
                let height = f(self.height - f(input[0]));
                if height > 10. && height < 90. {
                    self.height = height;
                }
                let mut forward = neg(column(body_basis, 1));
                let b;
                if forward[2] == 1. {
                    b = [[-1., 0., 0.], [0., -1., 0.], [0., 0., 1.]];
                } else {
                    forward[2] = 0.;
                    let right = neg(norm(cross(forward, [0., 0., 1.])));
                    let back = neg(norm(forward));
                    let up = norm(cross(cross(forward, [0., 0., 1.]), forward));
                    b = rows([right, back, up]);
                }
                let center = add(position, scale(forward, 9.));
                if !self.initialized {
                    self.orientation = b;
                    self.position = center;
                    self.initialized = true;
                } else if length(sub(center, self.position)) > 240. {
                    self.position = center;
                } else {
                    self.position = blend(center, self.position, fraction(elapsed, 200.));
                }
                let (c, s) = trig(f(f(input[1]) * f(-0.1)));
                let current = self.orientation;
                let turn = |x, y, z| {
                    std::array::from_fn(|i| {
                        f(f(f(x * current[0][i]) + f(y * current[1][i])) + f(z * current[2][i]))
                    })
                };
                self.orientation = [turn(c, f(-s), 0.), turn(s, c, 0.), turn(0., 0., 1.)];
                let back = neg(column(self.orientation, 1));
                self.frame(
                    [
                        self.position[0],
                        self.position[1],
                        f(self.position[2] + self.height),
                    ],
                    [
                        neg(norm(cross(back, [0., 0., 1.]))),
                        [0., 0., 1.],
                        norm(back),
                    ],
                    base_fov(),
                    1.5,
                    far,
                )
            }
            2 | 3 => {
                let side = self.kind == 3;
                self.distance_scale = if side {
                    f(self.distance_scale + f(input[1] * f(0.1))).clamp(0.5, 3.)
                } else {
                    f(self.distance_scale + f(input[0] * f(-0.1))).clamp(1.5, 3.)
                };
                if side {
                    self.height = f(self.height + f(input[0] * f(0.2))).clamp(3., 10.);
                }
                if self.phase == 0 {
                    self.anchor = tick;
                }
                if self.anchor == 0 {
                    self.anchor = tick;
                }
                let elapsed_curve = if tick >= self.anchor {
                    tick - self.anchor
                } else {
                    0
                };
                let linear = |times: [u32; 3], values: [f64; 3]| {
                    let duration = times[2];
                    let t = if duration == 0 {
                        0
                    } else {
                        elapsed_curve % duration
                    };
                    if t <= times[1] {
                        mix(
                            f(values[0]),
                            f(values[1]),
                            f(f(t as f64) / f(times[1] as f64)),
                        )
                    } else {
                        mix(
                            f(values[1]),
                            f(values[2]),
                            f(f((t - times[1]) as f64) / f((times[2] - times[1]) as f64)),
                        )
                    }
                };
                let (orientation, mut desired, mut forward, distance) = if side {
                    let distance = linear([0, 9000, 10000], [14., 8., 14.]);
                    let sign = if self.mode == 0. { 1. } else { -1. };
                    let yaw = linear(
                        [0, 9000, 10000],
                        [
                            f(2.9845123291015625 * sign),
                            f(2.5132737159729004 * sign),
                            f(2.9845123291015625 * sign),
                        ],
                    );
                    let (c, s) = trig(yaw);
                    let direction = std::array::from_fn(|row| {
                        f(f(f(body_basis[row][0] * f(-s)) + f(body_basis[row][1] * c))
                            + f(body_basis[row][2] * 0.))
                    });
                    let desired = add(
                        add(position, [0., 0., self.height]),
                        scale(scale(direction, self.distance_scale), distance),
                    );
                    let forward = neg(column(body_basis, 1));
                    let target = add(position, scale(forward, 5.));
                    let towards = norm(sub(target, desired));
                    let right = cross(towards, [0., 0., 1.]);
                    (
                        quaternion([neg(right), neg(towards), cross(right, towards)]),
                        desired,
                        forward,
                        distance,
                    )
                } else {
                    let front = self.mode == 0.;
                    let yaw = if front {
                        f(3.141592025756836)
                    } else {
                        linear(
                            [0, 3000, 6000],
                            [1.8215919733047485, 4.341591835021973, 1.8215919733047485],
                        )
                    };
                    let pitch = if front {
                        f(0.1)
                    } else {
                        linear([0, 2500, 5000], [0.5, 0.25, 0.5])
                    };
                    let (cy, sy) = trig(yaw);
                    let (cp, sp) = trig(pitch);
                    let oriented = multiply(
                        multiply(body.columns, [[cy, sy, 0.], [f(-sy), cy, 0.], [0., 0., 1.]]),
                        [[1., 0., 0.], [0., cp, sp], [0., f(-sp), cp]],
                    );
                    let forward = neg(oriented[1]);
                    (
                        quaternion(oriented),
                        sub(
                            add(position, [0., 0., 1.]),
                            scale(scale(forward, self.distance_scale), 9.),
                        ),
                        forward,
                        9.,
                    )
                };
                let mut fov = if side { f(91.308533) } else { self.fov };
                let b;
                if self.phase == 0 {
                    self.position = desired;
                    self.q = orientation;
                    self.phase = 1;
                    self.fov = f(91.308533);
                    b = basis(orientation);
                } else if self.phase == 1 {
                    self.target = position;
                    if length(sub(desired, self.position)) > 180. {
                        self.position = add(desired, scale(forward, distance));
                        self.q = orientation;
                    } else {
                        if !side {
                            let mut previous_forward = neg(basis(self.q)[1]);
                            previous_forward[2] = 0.;
                            forward[2] = 0.;
                            let bend = f(f(1. - dot(norm(previous_forward), norm(forward))) * 150.)
                                .min(10.);
                            desired[2] = f(desired[2] + f(bend * 0.5));
                            desired = add(desired, scale(norm(sub(position, desired)), bend));
                        }
                        self.position = blend(
                            desired,
                            self.position,
                            fraction(elapsed, if side { 180. } else { 120. }),
                        );
                        if let Some(ground) = ray(
                            add(self.position, [0., 0., 1.]),
                            if side { -2. } else { -10. },
                        ) {
                            if side {
                                if f(position[2] + 5.) > ground
                                    && f(ground + f(0.9)) > self.position[2]
                                {
                                    self.position[2] = f(ground + f(0.9));
                                }
                            } else if f(ground + 1.) > self.position[2] {
                                self.position[2] = f(ground + 1.);
                            }
                        } else if !side {
                            for step in 1..6 {
                                let height = f(step as f64 * 2.);
                                if let Some(ground) =
                                    ray(add(self.position, [0., 0., height]), f(-f(height + 1.)))
                                {
                                    self.position[2] = f(ground + 1.);
                                    break;
                                }
                            }
                        }
                        if !side {
                            self.fov = mix(
                                self.fov,
                                f(if active { 124.5871 } else { 91.308533 }),
                                fraction(elapsed, if active { 1000. } else { 1500. }),
                            );
                        }
                        self.q = qmix(
                            self.q,
                            orientation,
                            fraction(elapsed, if side { 300. } else { 120. }),
                        );
                    }
                    b = basis(self.q);
                    if !side {
                        fov = self.fov;
                    }
                } else {
                    self.target = blend(position, self.target, fraction(elapsed, 100.));
                    let towards = sub(self.target, self.position);
                    let right = cross(towards, [0., 0., 1.]);
                    b = [
                        neg(norm(right)),
                        neg(norm(towards)),
                        norm(cross(right, towards)),
                    ];
                    let distance = length(towards);
                    let base = f(91.308533);
                    fov = if f(distance + 15.) >= base {
                        15.
                    } else {
                        f(base - distance)
                    };
                }
                self.frame(self.position, b, fov, 1.5, far)
            }
            4 => {
                if self.renew {
                    let Some((anchor, target)) = anchor else {
                        self.frame = None;
                        return Ok(None);
                    };
                    self.position = client(anchor);
                    self.target = client(target);
                    self.elapsed = 0;
                    self.initialized = true;
                    self.renew = false;
                } else {
                    self.elapsed = self.elapsed.wrapping_add(elapsed);
                }
                let b = yaw_pitch(self.position, self.target, input[2], input[3]);
                for i in 0..3 {
                    self.position[i] =
                        f(f(self.position[i] - f(b[1][i] * f(input[0])))
                            - f(b[0][i] * f(input[1])));
                }
                self.target = add(self.position, neg(b[1]));
                self.renew = self.elapsed > 4000 || length(sub(self.position, position)) > 100.;
                self.frame(self.position, b, base_fov(), 1.5, far)
            }
            5 => {
                if self.last_exact.is_some_and(|last| time < last) {
                    self.initialized = false;
                    self.renew = true;
                    self.last_exact = None;
                    self.elapsed = 0;
                }
                if self.last_exact == Some(time) {
                    return Ok(self.frame.clone());
                }
                let elapsed = self
                    .last_exact
                    .map_or(0., |last| (time.trunc() - last.trunc()).max(0.));
                self.last_exact = Some(time);
                let body_world = world_point(position);
                if self.renew || !self.initialized {
                    let Some((anchor, _)) = anchor else {
                        self.frame = None;
                        self.renew = true;
                        return Ok(None);
                    };
                    self.position = anchor;
                    self.target = body_world;
                    self.elapsed = 0;
                    self.gaze_elapsed = 0.;
                    self.renew = false;
                    self.initialized = true;
                } else {
                    self.gaze_elapsed += elapsed;
                    self.target = blend(body_world, self.target, f(f(elapsed) / 100.).min(1.));
                }
                let distance = |a: V, b: V| {
                    let d = sub(a, b);
                    f(f(f(f(d[0] * d[0]) + f(d[2] * d[2])) + f(d[1] * d[1])).sqrt())
                };
                let fov = (f(base_fov() - distance(self.target, self.position))).max(15.);
                self.renew =
                    self.gaze_elapsed > 4000. || distance(body_world, self.position) > 120.;
                let back = norm(sub(self.position, self.target));
                let right = norm(cross([0., 1., 0.], back));
                Frame {
                    position: self.position,
                    columns: [right, back, cross(back, right)],
                    hfov: fov,
                    near: 1.5,
                    far,
                    look_target: Some(self.target),
                    look_up: [0., 1., 0.],
                }
            }
            6 | 7 => {
                let initial = self.phase == 0;
                if initial || self.anchor == 0 {
                    self.anchor = tick;
                }
                let elapsed = if tick >= self.anchor {
                    tick - self.anchor
                } else {
                    0
                };
                let yt = elapsed % 6000;
                let pt = elapsed % 5000;
                let start = f32::from_bits(0x3fe929ed) as f64;
                let end = f32::from_bits(0x408aee52) as f64;
                let yaw = if yt <= 3000 {
                    mix(start, end, f(f(yt as f64) / f(3000.)))
                } else {
                    mix(end, start, f(f((yt - 3000) as f64) / f(3000.)))
                };
                let pitch = if pt <= 2500 {
                    mix(f(0.5), f(0.25), f(f(pt as f64) / f(2500.)))
                } else {
                    mix(f(0.25), f(0.5), f(f((pt - 2500) as f64) / f(2500.)))
                };
                // Kind 7 uses the magnet Use track with the same orbit transform.
                let (yaw, pitch, radius) = if self.kind == 7 {
                    let radius = match elapsed {
                        0..=500 => mix(21., 13., fraction(elapsed, 500.)),
                        501..=2000 => mix(13., 9., fraction(elapsed - 500, 1500.)),
                        _ => 9.,
                    };
                    (f(3.141592025756836), f(0.1), radius)
                } else {
                    (yaw, pitch, 8.)
                };
                let (c, s) = trig(f(yaw));
                let (pc, ps) = trig(f(pitch));
                let columns = body.columns.map(world_point);
                let columns = multiply(
                    multiply(columns, [[c, s, 0.], [f(-s), c, 0.], [0., 0., 1.]]),
                    [[1., 0., 0.], [0., pc, ps], [0., f(-ps), pc]],
                );
                let forward = neg(columns[1]);
                let mut distance = f(scale_z);
                if distance >= 1. {
                    distance = f(f(f(f(distance) - f(1.)) / f(10.)) + f(1.));
                }
                let offset = scale(scale(scale(forward, 2.), radius), distance);
                let base = add(world_point(position), [0., 1., 0.]);
                let mut position = std::array::from_fn(|i| f(f(base[i]) - f(offset[i])));
                if initial {
                    self.fov = self.race_fov;
                    self.phase = 1;
                } else {
                    position = add(position, scale(forward, radius));
                }
                Frame {
                    position,
                    columns,
                    hfov: self.fov,
                    near: 1.5,
                    far,
                    look_target: Some(std::array::from_fn(
                        |i| f(f(position[i]) - f(columns[1][i])),
                    )),
                    look_up: columns[2],
                }
            }
            _ => return Err(err("Unknown viewing camera kind")),
        };
        self.frame = Some(output.clone());
        Ok(Some(output))
    }
}
// PARITY-LOCK(view-camera-number-order): preserve the original f32 boundaries,
// host Math trig, quaternion curve and legacy basis conventions rather than glam
// look_at/slerp or FMA. Candidates are NOT_MEASURED; require independent matrices,
// reset/rewind/wrap/ray/paused modes, pixels and CPU/GPU A/B before promotion.
impl CameraParams<'_, '_> {
    fn body(
        &mut self,
        kind: u32,
        id: u32,
        session: u32,
        time: f64,
        values: &[f64],
    ) -> Result<Body, RuntimeError> {
        match kind {
            0 => {
                if values.len() != 15 {
                    return Err(err(
                        "Viewing camera needs a legacy body or native body handle",
                    ));
                }
                let v = |at| [values[at], values[at + 1], values[at + 2]];
                Ok(Body {
                    position: client(v(0)),
                    velocity: client(v(3)),
                    columns: [client(v(6)), neg(client(v(9))), client(v(12))],
                })
            }
            1 => {
                let (position, columns, velocity) = self
                    .replay
                    .sample(id, time)
                    .ok_or_else(|| err("Stale replay viewing camera source"))?;
                Ok(Body {
                    position,
                    columns,
                    velocity,
                })
            }
            2 => {
                self.sources.validate(session)?;
                self.kernel
                    .physics(|phase| {
                        let k = phase.values();
                        Ok(Body {
                            position: client(k[0..3].try_into().unwrap()),
                            velocity: client(k[3..6].try_into().unwrap()),
                            columns: [
                                client(k[9..12].try_into().unwrap()),
                                neg(client(k[12..15].try_into().unwrap())),
                                client(k[15..18].try_into().unwrap()),
                            ],
                        })
                    })
                    .map_err(err)
            }
            3 => {
                self.sources.validate(session)?;
                let (position, columns) = self
                    .sources
                    .ai_pose(session, id, &self.modes)
                    .ok_or_else(|| err("Stale AI viewing camera source"))?;
                Ok(Body {
                    position,
                    columns,
                    velocity: [0.; 3],
                })
            }
            _ => Err(err("Unknown viewing camera body source")),
        }
    }
}

fn ground<K: core::Kernel>(kernel: &mut K, origin: V, down: f64) -> Option<f64> {
    let origin = world_point(origin);
    // The old rays batch returned its integer status as a successful transport
    // result. Keep reading retained output even when the ray reports failure.
    let _ = kernel.static_ray(origin, [0., down, 0.]);
    let out = kernel.buffer(0, 3, 0, 0, 2, None).ok()?;
    if out[0] < 0. || !out[1].is_finite() {
        None
    } else {
        Some(f(origin[1] + f(down * out[1])))
    }
}

fn u(v: f64) -> Result<u32, RuntimeError> {
    if !v.is_finite() || v < 0. || v.fract() != 0. || v > u32::MAX as f64 {
        Err(err("Invalid viewing camera handle"))
    } else {
        Ok(v as u32)
    }
}
pub(crate) fn initialize(world: &mut World) {
    world.init_resource::<Cameras>();
    world.init_resource::<crate::simulation::Owner>();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.init_resource::<crate::race_modes::ModeOwners>();
}
#[derive(Resource)]
struct CommandAccess(SystemState<CameraParams<'static, 'static>>);
pub fn command(world: &mut World, op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    initialize(world);
    if !world.contains_resource::<CommandAccess>() {
        let state = SystemState::new(world);
        world.insert_resource(CommandAccess(state));
    }
    world.resource_scope(|world, mut state: Mut<CommandAccess>| {
        state.0.get_mut(world).command(op, v)
    })
}
impl CameraParams<'_, '_> {
    fn command(&mut self, op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        match op {
            62 => {
                if v.len() != 2 || v[0] > 6. {
                    return Err(err("Invalid viewing camera configuration"));
                }
                let kind = u(v[0])?;
                let registry = &mut *self.cameras;
                registry.next = registry
                    .next
                    .checked_add(1)
                    .ok_or_else(|| err("Viewing camera handle overflow"))?;
                let id = registry.next;
                registry.entries.insert(id, Camera::new(kind, v[1]));
                Ok(vec![id as f64])
            }
            63 => self.event(v),
            64 => {
                if v.len() < 2 {
                    return Err(err("Invalid viewing camera control"));
                }
                let id = u(v[0])?;
                if v[1] == 3. {
                    self.cameras
                        .entries
                        .remove(&id)
                        .ok_or_else(|| err("Stale viewing camera"))?;
                    self.cameras.authored.remove(&id);
                    return Ok(vec![]);
                }
                let registry = &mut *self.cameras;
                let camera = registry
                    .entries
                    .get_mut(&id)
                    .ok_or_else(|| err("Stale viewing camera"))?;
                match v[1] as u32 {
                    // Cold practice value restore. The live owner/handle and
                    // its release responsibility never enter a host snapshot.
                    6 => {
                        if camera.kind != 6 || v.len() != 6 {
                            return Err(err("Invalid practice orbit state"));
                        }
                        let phase = u(v[2])?;
                        let anchor = u(v[3])?;
                        if phase > 1 || v[4..].iter().any(|n| !n.is_finite() || *n <= 0.) {
                            return Err(err("Invalid practice orbit state"));
                        }
                        camera.phase = phase;
                        camera.anchor = anchor;
                        camera.fov = v[4];
                        camera.race_fov = v[5];
                        Ok(vec![])
                    }
                    0 => {
                        match camera.kind {
                            0 => camera.initialized = false,
                            1 => {
                                camera.initialized = false;
                                camera.height = 40.;
                            }
                            2 | 3 => camera.phase = 0,
                            4 => camera.renew = true,
                            5 => {
                                camera.frame = None;
                                camera.last_exact = None;
                                camera.elapsed = 0;
                                camera.renew = true;
                                camera.initialized = false;
                            }
                            6 => {
                                camera.phase = 0;
                                camera.anchor = 0;
                                camera.fov = camera.race_fov;
                            }
                            _ => {}
                        }
                        Ok(vec![])
                    }
                    // GazeCameraman seed: an owner-supplied anchor and initial
                    // target (world coordinates); the next update interpolates.
                    5 => {
                        if camera.kind != 5
                            || v.len() != 8
                            || v[2..].iter().any(|value| !value.is_finite())
                        {
                            return Err(err("Invalid gaze camera seed"));
                        }
                        camera.position = [v[2], v[3], v[4]];
                        camera.target = [v[5], v[6], v[7]];
                        camera.frame = None;
                        camera.last_exact = None;
                        camera.elapsed = 0;
                        camera.gaze_elapsed = 0.;
                        camera.renew = false;
                        camera.initialized = true;
                        Ok(vec![])
                    }
                    1 => {
                        if v.len() != 3 {
                            return Err(err("Invalid viewing camera pause"));
                        }
                        camera.phase = if v[2] != 0. { 2 } else { 1 };
                        Ok(vec![])
                    }
                    2 => {
                        let mut renew = camera.renew;
                        if camera.kind == 5 && v.len() == 3 {
                            if camera.last_exact.is_some_and(|last| v[2] < last) {
                                camera.frame = None;
                                camera.last_exact = None;
                                camera.elapsed = 0;
                                camera.gaze_elapsed = 0.;
                                camera.renew = true;
                                camera.initialized = false;
                            }
                            renew = if camera.last_exact == Some(v[2]) {
                                false
                            } else {
                                camera.renew || !camera.initialized
                            };
                        }
                        Ok(vec![
                            renew as u8 as f64,
                            camera.phase as f64,
                            camera.initialized as u8 as f64,
                            camera.zoom,
                            camera.elapsed as f64,
                            camera.fov,
                            camera.race_fov,
                            camera.anchor as f64,
                        ])
                    }
                    4 => {
                        if v.len() != 3 {
                            return Err(err("Invalid viewing camera resolution"));
                        }
                        camera.race_fov = if camera.mode != 0. {
                            75.
                        } else {
                            let mode = v[2] as u32;
                            let width = if mode == 0 {
                                1600.
                            } else if mode == 2 {
                                1400.
                            } else {
                                1920.
                            };
                            let height = if mode == 0 {
                                900.
                            } else if mode == 2 {
                                1050.
                            } else {
                                1080.
                            };
                            let half = f32::from_bits(0x3c0efa2e) as f64;
                            f(f(crate::number_math::atan(f(f(crate::number_math::tan(f(
                                (f32::from_bits(0x426f5c9d) as f64) * half,
                            ))) / f(f(height) / f(width)))))
                                / half)
                        };
                        Ok(vec![])
                    }
                    _ => Err(err("Unknown viewing camera control")),
                }
            }
            65 => {
                if v.len() != 2 {
                    return Err(err("Invalid viewing camera projection"));
                }
                let frame = self
                    .cameras
                    .entries
                    .get(&u(v[0])?)
                    .and_then(|camera| camera.frame.as_ref())
                    .ok_or_else(|| err("Viewing camera has no frame"))?;
                {
                    let matrix = projection(frame, v[1])?;
                    let mut values = matrix.to_vec();
                    values.extend(core::matrix_inverse(matrix[..16].try_into().unwrap()));
                    Ok(values)
                }
            }
            66 => {
                if v.len() != 5 {
                    return Err(err("Invalid authored camera binding"));
                }
                let scene = u(v[0])?;
                let node = u(v[1])?;
                let c = &mut *self.cameras;
                c.next = c
                    .next
                    .checked_add(1)
                    .ok_or_else(|| err("Authored camera handle overflow"))?;
                let id = c.next;
                c.authored.insert(id, (scene, node, [v[2], v[3], v[4]]));
                c.entries.insert(id, Camera::new(7, 0.));
                Ok(vec![id as f64])
            }
            67 => {
                if v.len() != 1 {
                    return Err(err("Invalid authored camera frame"));
                }
                let id = u(v[0])?;
                let (scene, node, projection) = *self
                    .cameras
                    .authored
                    .get(&id)
                    .ok_or_else(|| err("Stale authored camera source"))?;
                let m = self
                    .kernel
                    .scene_client_matrix(scene, node)
                    .ok_or_else(|| err("Authored camera source matrix unavailable"))?;
                let position = [m[12], m[14], -m[13]];
                let back = [m[4], m[6], -m[5]];
                let up = [m[8], m[10], -m[9]];
                let frame = Frame {
                    position,
                    columns: [[m[0], m[2], -m[1]], back, up],
                    hfov: projection[0],
                    near: projection[1],
                    far: projection[2],
                    look_target: Some(std::array::from_fn(|i| position[i] - back[i])),
                    look_up: up,
                };
                let values = frame.values();
                self.cameras.entries.get_mut(&id).unwrap().frame = Some(frame);
                Ok(values)
            }
            68 => {
                if v.len() != 16 {
                    return Err(err("Invalid result camera placement"));
                }
                let b: B = std::array::from_fn(|i| v[1 + i * 3..4 + i * 3].try_into().unwrap());
                let p: V = v[10..13].try_into().unwrap();
                let offset: V = v[13..16].try_into().unwrap();
                let offset = world_point(b.map(|row| dot(row, offset)));
                let (c, s) = trig(f(v[0]));
                let rotation = b.map(|r| {
                    [
                        f(f(f(r[0] * c) + f(r[1] * s)) + f(r[2] * 0.)),
                        f(f(f(r[0] * -s) + f(r[1] * c)) + f(r[2] * 0.)),
                        f(f(f(r[0] * 0.) + f(r[1] * 0.)) + f(r[2] * 1.)),
                    ]
                });
                let position = [
                    f(p[0] + offset[0]),
                    f(p[1] + offset[1]),
                    f(-f(f(-p[2]) + f(-offset[2]))),
                ];
                let mut out = position.to_vec();
                out.extend(world_point(column(rotation, 0)));
                out.extend(world_point(neg(column(rotation, 1))));
                out.extend(world_point(column(rotation, 2)));
                Ok(out)
            }
            69 => {
                if v.len() != 1 {
                    return Err(err("Invalid resolution camera configuration"));
                }
                let mode = v[0] as u32;
                let width = if mode == 0 {
                    1600.
                } else if mode == 2 {
                    1400.
                } else {
                    1920.
                };
                let height = if mode == 0 {
                    900.
                } else if mode == 2 {
                    1050.
                } else {
                    1080.
                };
                let half = f32::from_bits(0x3c0efa2e) as f64;
                let ratio = f(f(height) / f(width));
                Ok([0x426f5c9d, 0x42bbdda8, 0x42dcf18e, 0x42e88415]
                    .map(|bits| {
                        let tangent = f(crate::number_math::tan(f(
                            (f32::from_bits(bits) as f64) * half
                        )));
                        let angle = f(crate::number_math::atan(f(tangent / ratio)));
                        f(angle / half)
                    })
                    .to_vec())
            }
            _ => Err(err("Unknown viewing camera operation")),
        }
    }
    fn event(&mut self, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        if v.len() != 22 && v.len() != 37 {
            return Err(err("Invalid viewing camera event"));
        }
        if v.iter().any(|n| !n.is_finite()) {
            return Err(err("Nonfinite viewing camera input"));
        }
        let id = u(v[0])?;
        let source = self.body(u(v[6])?, u(v[7])?, u(v[8])?, v[1], &v[22..])?;
        let camera = self
            .cameras
            .entries
            .get_mut(&id)
            .ok_or_else(|| err("Stale viewing camera"))?;
        if camera.kind == 4 || camera.kind == 5 {
            camera.mode = v[20];
        }
        let mut anchor = if v[13] != 0. {
            Some(([v[14], v[15], v[16]], [v[17], v[18], v[19]]))
        } else {
            None
        };
        if v[8] != 0.
            && (camera.kind == 4 || camera.kind == 5)
            && (camera.renew || !camera.initialized)
        {
            let position = world_point(source.position);
            let route = camera.kind == 4 || camera.mode == 2.;
            let candidate = if route {
                self.kernel
                    .route(|route| Ok(route.camera_anchor(position, 60.)))
                    .ok()
                    .flatten()
                    .map(|(mut p, d)| {
                        p[1] = position[1];
                        (p, Some(d))
                    })
            } else {
                let right = world_point(source.columns[0]);
                let forward = world_point(neg(source.columns[1]));
                let up = world_point(source.columns[2]);
                Some((
                    std::array::from_fn(|i| {
                        f(f(f(position[i] + f(forward[i] * 30.)) + f(up[i] * 4.))
                            + f(right[i] * if camera.mode == 1. { -7. } else { 7. }))
                    }),
                    None,
                ))
            };
            if let Some((mut p, direction)) = candidate {
                if let Some(height) =
                    ground(&mut self.kernel, client([p[0], f(p[1] + 5.), p[2]]), -10.)
                {
                    p[1] = height;
                }
                p[1] = f(p[1]
                    + if camera.kind == 4 {
                        if camera.mode == 0. {
                            2.
                        } else {
                            7.
                        }
                    } else if camera.mode == 2. {
                        2.
                    } else {
                        7.
                    });
                let target = if let Some(direction) = direction {
                    std::array::from_fn(|i| f(p[i] - f(direction[i] * 60.)))
                } else {
                    position
                };
                anchor = Some((p, target));
            }
        }
        let result = camera.update(
            v[1],
            source,
            [v[9], v[10], v[11], v[12]],
            v[3],
            v[4] != 0.,
            v[5],
            v[2],
            anchor,
            |origin, down| {
                if v[8] != 0. {
                    ground(&mut self.kernel, origin, down)
                } else {
                    None
                }
            },
        );
        let values = result.map(|frame| {
            frame
                .map(|frame| {
                    let mut values = frame.values();
                    if let Some(target) = frame.look_target {
                        values.extend(target);
                    }
                    values
                })
                .unwrap_or_default()
        });
        values
    }
}

pub fn projection(frame: &Frame, aspect: f64) -> Result<[f64; 53], RuntimeError> {
    if !aspect.is_finite() || aspect <= 0. {
        return Err(err("Invalid viewing camera aspect"));
    }
    if let Some(target) = frame.look_target {
        let (mut values, fov) = crate::race_camera::matrix_camera(
            frame.position,
            std::array::from_fn(|i| frame.position[i] - target[i]),
            frame.look_up,
            frame.hfov,
            aspect,
            frame.near,
            frame.far,
        );
        values[52] = fov;
        return Ok(values);
    }
    let [right, back, up] = frame.columns;
    let p = frame.position;
    let d = |v: V| f(f(f(v[0] * p[0]) + f(v[2] * p[2])) + f(v[1] * p[1]));
    let original_view = [
        -right[0],
        up[0],
        back[0],
        0.,
        -right[1],
        up[1],
        back[1],
        0.,
        -right[2],
        up[2],
        back[2],
        0.,
        d(right),
        -d(up),
        -d(back),
        1.,
    ];
    let world = core::matrix_inverse(original_view);
    let view = core::matrix_inverse(world);
    let fov = crate::number_math::atan(
        crate::number_math::tan(frame.hfov * std::f64::consts::PI / 360.) / aspect,
    ) * 360.
        / std::f64::consts::PI;
    let near = frame.near;
    let far = frame.far;
    let top = near * crate::number_math::tan(std::f64::consts::PI / 180. * 0.5 * fov);
    let height = 2. * top;
    let width = aspect * height;
    let left = -0.5 * width;
    let right = left + width;
    let bottom = top - height;
    let projection = [
        2. * near / (right - left),
        0.,
        0.,
        0.,
        0.,
        2. * near / (top - bottom),
        0.,
        0.,
        (right + left) / (right - left),
        (top + bottom) / (top - bottom),
        -(far + near) / (far - near),
        -1.,
        0.,
        0.,
        -2. * far * near / (far - near),
        0.,
    ];
    let mut out = [0.; 53];
    out[..16].copy_from_slice(&projection);
    out[16..32].copy_from_slice(&view);
    out[32..48].copy_from_slice(&world);
    out[48] = f(crate::number_math::tan(fov * std::f64::consts::PI / 360.));
    out[49] = aspect;
    out[50] = near;
    out[51] = far;
    out[52] = fov;
    if out.iter().any(|n| !n.is_finite()) {
        Err(err("Nonfinite viewing camera projection"))
    } else {
        Ok(out)
    }
}
fn matrix_from(cameras: Option<&Cameras>, id: u32, aspect: f64) -> Result<[f64; 53], RuntimeError> {
    projection(
        cameras
            .and_then(|c| c.entries.get(&id))
            .and_then(|c| c.frame.as_ref())
            .ok_or_else(|| err("Stale viewing camera frame"))?,
        aspect,
    )
}
pub fn matrix(world: &World, id: u32, aspect: f64) -> Result<[f64; 53], RuntimeError> {
    matrix_from(world.get_resource::<Cameras>(), id, aspect)
}

/// [viewing camera owners, authored bindings, retained frame observations].
pub fn stats(world: &World) -> Vec<f64> {
    let Some(c) = world.get_resource::<Cameras>() else {
        return vec![0.; 3];
    };
    vec![
        c.entries.len() as f64,
        c.authored.len() as f64,
        c.entries.values().filter(|c| c.frame.is_some()).count() as f64,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_commands_borrow_cold_authoritative_registry_without_body_or_core_scope() {
        let mut world = World::new();
        // Kind six in fixed race-resolution mode needs no host transcendental
        // imports. It exercises the actual complete SystemParam dependency set.
        assert_eq!(command(&mut world, 62, &[6., 1.]).unwrap(), [1.]);
        let address = world.resource::<Cameras>().entries.get(&1).unwrap() as *const Camera;
        assert_eq!(command(&mut world, 64, &[1., 2.]).unwrap()[1], 0.);
        command(&mut world, 64, &[1., 1., 1.]).unwrap();
        assert_eq!(command(&mut world, 64, &[1., 2.]).unwrap()[1], 2.);
        assert_eq!(
            world.resource::<Cameras>().entries.get(&1).unwrap() as *const Camera,
            address
        );
        assert!(!world.resource::<crate::simulation::Owner>().active);
        command(&mut world, 64, &[1., 3.]).unwrap();
        assert!(world.resource::<Cameras>().entries.is_empty());
    }

    #[test]
    fn bound_input_keeps_shape_branch_and_ignores_unused_host_matrix_words() {
        assert_eq!(
            CameraInput::decode(&[]).bound_facts([1600., 900.]),
            Ok((1600. / 900., 0.))
        );
        assert_eq!(
            CameraInput::decode(&[2., 1.]).bound_facts([0., 0.]),
            Ok((2., 1.))
        );
        let mut words = [f64::NAN; 53];
        words[49] = 1.25;
        words[52] = -0.;
        let input = CameraInput::decode(&words);
        let (aspect, black) = input.bound_facts([f64::NAN; 2]).unwrap();
        assert_eq!(aspect, 1.25);
        assert_eq!(black.to_bits(), (-0.0f64).to_bits());
        assert_eq!(
            CameraInput::decode(&[1.; 52]).bound_facts([1.; 2]),
            Err("Native camera semantic input")
        );
        assert_eq!(
            CameraInput::decode(&[0., 0.]).bound_facts([1.; 2]),
            Err("Native camera viewport")
        );
        assert_eq!(
            CameraInput::decode(&[1., 2.]).bound_facts([1.; 2]),
            Err("Native camera viewport")
        );
        assert_eq!(
            CameraInput::Viewport.bound_facts([1., 0.]),
            Err("Native camera viewport")
        );
    }

    #[test]
    fn resolve_selects_authority_once_without_advancing_or_decoding_ignored_words() {
        let mut host = [f64::NAN; 53];
        host[49] = 2.;
        host[52] = -0.;
        let input = CameraInput::decode(&host);
        let authority: [f64; 53] = std::array::from_fn(|i| i as f64);
        let mut calls = 0;
        for _ in 0..2 {
            let camera = resolve_input(Some(17), [0.; 2], &input, |id, aspect| {
                assert_eq!(id, 17);
                assert_eq!(aspect, 2.);
                calls += 1;
                Ok(authority)
            })
            .unwrap();
            let mut expected = authority;
            expected[52] = -0.;
            for (expected, actual) in expected.iter().zip(camera.words()) {
                assert_eq!(expected.to_bits(), actual.to_bits());
            }
        }
        assert_eq!(calls, 2);
        let mut explicit = authority;
        explicit[17] = -0.;
        let camera = resolve_input(None, [0.; 2], &CameraInput::decode(&explicit), |_, _| {
            panic!("unbound camera must retain its explicit matrix")
        })
        .unwrap();
        for (expected, actual) in explicit.iter().zip(camera.words()) {
            assert_eq!(expected.to_bits(), actual.to_bits());
        }
    }
}

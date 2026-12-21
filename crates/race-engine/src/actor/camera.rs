//! Versioned FollowCamera state and projection; no per-node host publication.
use crate::actor_math::{f, Pose};
use openkart_simulation::app_runtime as core;
use openkart_simulation::driving_camera::{rebase_lens, DrivingLens, LensFrame};
type V = [f64; 3];
type B = [[f64; 3]; 3];
type Q = [f64; 4];
fn bits(x: u32) -> f64 {
    f32::from_bits(x) as f64
}
pub(crate) fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] + b[i]))
}
pub(crate) fn scale(a: V, s: f64) -> V {
    a.map(|v| f(v * s))
}
pub(crate) fn dot(a: V, b: V) -> f64 {
    f(f(f(a[0] * b[0]) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
fn length(a: V) -> f64 {
    f(dot(a, a).sqrt())
}
pub(crate) fn norm(a: V) -> V {
    let n = length(a);
    if n == 0. {
        a
    } else {
        a.map(|v| f(v / n))
    }
}
pub(crate) fn cross(a: V, b: V) -> V {
    [
        f(f(a[1] * b[2]) - f(a[2] * b[1])),
        f(f(a[2] * b[0]) - f(a[0] * b[2])),
        f(f(a[0] * b[1]) - f(a[1] * b[0])),
    ]
}
pub(crate) fn client(a: V) -> V {
    [f(a[0]), f(-a[2]), f(a[1])]
}
fn world(a: V) -> V {
    [a[0], a[2], f(-a[1])]
}
pub(crate) fn column(b: B, i: usize) -> V {
    [b[0][i], b[1][i], b[2][i]]
}
fn set(b: &mut B, i: usize, v: V) {
    for r in 0..3 {
        b[r][i] = v[r];
    }
}
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    f(f(f(f(1.) - t) * a) + f(b * t))
}
fn clamp(t: f64) -> f64 {
    if t < 1. {
        t
    } else {
        1.
    }
}
pub(crate) fn quaternion(b: B) -> Q {
    let trace = f(f(b[0][0] + b[1][1]) + b[2][2]);
    if trace > 0. {
        let root = f(f(trace + 1.).sqrt());
        let s = f(0.5 / root);
        return [
            f(f(b[1][2] - b[2][1]) * s),
            f(f(b[2][0] - b[0][2]) * s),
            f(f(b[0][1] - b[1][0]) * s),
            f(root * 0.5),
        ];
    }
    let d = [b[0][0], b[1][1], b[2][2]];
    let mut i = 0;
    if d[1] > d[i] {
        i = 1;
    }
    if d[2] > d[i] {
        i = 2;
    }
    let j = (i + 1) % 3;
    let k = (j + 1) % 3;
    let root = f(f(f(f(d[i] - d[j]) - d[k]) + 1.).sqrt());
    let s = f(0.5 / root);
    let mut q = [0.; 4];
    q[i] = f(root * 0.5);
    q[j] = f(f(b[i][j] + b[j][i]) * s);
    q[k] = f(f(b[i][k] + b[k][i]) * s);
    q[3] = f(f(b[j][k] - b[k][j]) * s);
    q
}
pub(crate) fn qdot(a: Q, b: Q) -> f64 {
    f(f(f(f(a[0] * b[0]) + f(a[3] * b[3])) + f(a[1] * b[1])) + f(a[2] * b[2]))
}
pub(crate) fn interpolate(a: Q, b: Q, t: f64) -> Q {
    let dot = qdot(b, a);
    let curve = f(1. - f(dot * bits(0x3f52a2d1)));
    let weight = f(f(curve * curve) * bits(0x3f15e2d1));
    let shape = |x: f64| f(f(f(f(f(f(x + x) - 3.) * f(weight * x)) + 1.) + weight) * x);
    let t = if t > 0.5 {
        f(1. - shape(f(1. - t)))
    } else {
        shape(t)
    };
    let mut q = std::array::from_fn(|i| f(f(f(b[i] - a[i]) * t) + a[i]));
    let n = f(f(f(f(q[3] * q[3]) + f(q[0] * q[0])) + f(q[1] * q[1])) + f(q[2] * q[2]));
    let refine =
        |x: f64| f(f(f(f(f(x * x) * n) - bits(0x3f758559)) * bits(0xbf0852f1)) + bits(0x3f82be63));
    let mut s = f(f(f(n - bits(0x3f758559)) * bits(0xbf0852f1)) + bits(0x3f82be63));
    if n <= bits(0x3f6a4b55) {
        s = f(s * refine(s));
        if n <= bits(0x3f26f151) {
            s = f(s * refine(s));
        }
    }
    for v in &mut q {
        *v = f(*v * s);
    }
    q
}
pub(crate) fn basis(q: Q) -> B {
    let p: Pose = [0., 0., 0., q[0], q[1], q[2], q[3]];
    let m = crate::actor_math::matrix(p);
    std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r]))
}
/// RaceDisplay's original 4:3 source projection fit, shared by all race cameras.
pub(crate) fn fit_race_projection(matrix: &mut [f64; 53], aspect: f64) {
    let base = 4. / 3.;
    for index in [0, 4, 8, 12] {
        matrix[index] *= (base / aspect).min(1.);
    }
    for index in [1, 5, 9, 13] {
        matrix[index] *= (aspect / base).min(1.);
    }
    matrix[49] = aspect;
}
/// Refit an already published race camera while simulation/camera time is
/// paused. Only the projection's x/y rows and viewport aspect change; the
/// source lens, view, world and owner filters remain the committed observation.
pub(crate) fn refit_race_projection(
    previous: &[f64],
    aspect: f64,
) -> Result<[f64; 53], &'static str> {
    if previous.len() != 53
        || previous.iter().any(|v| !v.is_finite())
        || !aspect.is_finite()
        || aspect <= 0.
        || previous[49] <= 0.
    {
        return Err("Invalid paused race camera projection");
    }
    let mut matrix: [f64; 53] = previous.try_into().unwrap();
    if matrix[49] == aspect {
        return Ok(matrix);
    }
    let base = 4. / 3.;
    let x = (base / matrix[49]).min(1.);
    let y = (matrix[49] / base).min(1.);
    for index in [0, 4, 8, 12] {
        matrix[index] /= x;
    }
    for index in [1, 5, 9, 13] {
        matrix[index] /= y;
    }
    fit_race_projection(&mut matrix, aspect);
    if matrix.iter().any(|v| !v.is_finite()) {
        return Err("Nonfinite paused race camera projection");
    }
    Ok(matrix)
}
/// Same process-scoped height latch as the old P872/later camera factories.
#[derive(bevy::prelude::Resource, Default)]
pub struct ProcessHeights(pub [bool; 2]);
#[derive(Default, Clone)]
pub struct Follow {
    initialized: bool,
    previous: u32,
    q: Q,
    speed: f64,
    position: V,
    fov: f64,
    back: f64,
    special_fov: f64,
    pitch: f64,
    air: u32,
    contact: u32,
    pub snapshot: Vec<f64>,
    pub camera: Vec<f64>,
    pub vertical_fov: f64,
    pub adaptive_fov: bool,
    pub height_following: bool,
    targets: Option<[f64; 4]>,
    profile: u32,
    state: u32,
    entering: bool,
    instant: bool,
    motorcycle: bool,
}
impl Follow {
    pub fn stats(&self) -> serde_json::Value {
        serde_json::json!({"profile":self.profile,"state":self.state,"transformEntering":self.entering,"instant":self.instant,"motorcycle":self.motorcycle,"targets":self.targets,"smoothedFov":self.fov,"horizontalFov":self.snapshot.get(12),"projectionX":self.camera.first(),"adaptive":self.adaptive_fov})
    }
    pub fn reset(&mut self) {
        self.initialized = false;
        self.camera.clear();
    }
    /// Capture every visual-filter input owned by this camera so a practice
    /// rewind can resume the same driving lens instead of reseeding base FOV.
    pub(crate) fn capture_practice_state(&self) -> Vec<f64> {
        let flag = |value: bool| u8::from(value) as f64;
        let mut out = vec![
            flag(self.initialized),
            self.previous as f64,
            self.q[0],
            self.q[1],
            self.q[2],
            self.q[3],
            self.speed,
            self.position[0],
            self.position[1],
            self.position[2],
            self.fov,
            self.back,
            self.special_fov,
            self.pitch,
            self.air as f64,
            self.contact as f64,
            self.vertical_fov,
            flag(self.height_following),
            flag(self.targets.is_some()),
        ];
        out.extend(self.targets.unwrap_or([0.; 4]));
        out.extend([
            self.profile as f64,
            self.state as f64,
            flag(self.entering),
            flag(self.instant),
            flag(self.motorcycle),
            self.snapshot.len() as f64,
        ]);
        out.extend_from_slice(&self.snapshot);
        out.push(self.camera.len() as f64);
        out.extend_from_slice(&self.camera);
        out
    }
    pub(crate) fn practice_height_latch(&self) -> (usize, bool) {
        (usize::from(self.profile != 0), self.height_following)
    }
    /// Validate the complete state before touching this owner. The state is
    /// written only by capture_practice_state and crosses the host as numbers.
    pub(crate) fn restore_practice_state(&mut self, values: &[f64]) -> Result<(), &'static str> {
        let error = "Invalid follow camera practice state";
        if values.len() < 30 || values.iter().any(|value| !value.is_finite()) {
            return Err(error);
        }
        let word = |value: f64| -> Result<u32, &'static str> {
            if (0. ..=u32::MAX as f64).contains(&value) && value.fract() == 0. {
                Ok(value as u32)
            } else {
                Err(error)
            }
        };
        let flag = |value: f64| -> Result<bool, &'static str> {
            match value {
                0. => Ok(false),
                1. => Ok(true),
                _ => Err(error),
            }
        };
        let mut cursor = 0;
        let initialized = flag(values[cursor])?;
        cursor += 1;
        let previous = word(values[cursor])?;
        cursor += 1;
        let q: Q = values[cursor..cursor + 4].try_into().unwrap();
        cursor += 4;
        let speed = values[cursor];
        cursor += 1;
        let position: V = values[cursor..cursor + 3].try_into().unwrap();
        cursor += 3;
        let fov = values[cursor];
        cursor += 1;
        let back = values[cursor];
        cursor += 1;
        let special_fov = values[cursor];
        cursor += 1;
        let pitch = values[cursor];
        cursor += 1;
        let air = word(values[cursor])?;
        cursor += 1;
        let contact = word(values[cursor])?;
        cursor += 1;
        let vertical_fov = values[cursor];
        cursor += 1;
        let height_following = flag(values[cursor])?;
        cursor += 1;
        let targets_present = flag(values[cursor])?;
        cursor += 1;
        let targets: [f64; 4] = values[cursor..cursor + 4].try_into().unwrap();
        cursor += 4;
        let profile = word(values[cursor])?;
        cursor += 1;
        let state = word(values[cursor])?;
        cursor += 1;
        let entering = flag(values[cursor])?;
        cursor += 1;
        let instant = flag(values[cursor])?;
        cursor += 1;
        let motorcycle = flag(values[cursor])?;
        cursor += 1;
        if DrivingLens::from_code(profile as f64).is_none() {
            return Err(error);
        }
        let snapshot_len = word(values[cursor])? as usize;
        cursor += 1;
        if snapshot_len != 0 && snapshot_len != 15 {
            return Err(error);
        }
        if values.len() < cursor + snapshot_len + 1 {
            return Err(error);
        }
        let snapshot = values[cursor..cursor + snapshot_len].to_vec();
        cursor += snapshot_len;
        let camera_len = word(values[cursor])? as usize;
        cursor += 1;
        if camera_len != 0 && camera_len != 53 || values.len() != cursor + camera_len {
            return Err(error);
        }
        let camera = values[cursor..].to_vec();
        self.initialized = initialized;
        self.previous = previous;
        self.q = q;
        self.speed = speed;
        self.position = position;
        self.fov = fov;
        self.back = back;
        self.special_fov = special_fov;
        self.pitch = pitch;
        self.air = air;
        self.contact = contact;
        self.vertical_fov = vertical_fov;
        self.height_following = height_following;
        self.targets = targets_present.then_some(targets);
        self.profile = profile;
        self.state = state;
        self.entering = entering;
        self.instant = instant;
        self.motorcycle = motorcycle;
        self.snapshot = snapshot;
        self.camera = camera;
        Ok(())
    }
    pub fn frame(
        &mut self,
        time: u32,
        input: &[f64],
        surface: &str,
    ) -> Result<[f64; 53], &'static str> {
        self.frame_with_fairy(time, input, surface, None)
    }
    pub fn frame_with_fairy(
        &mut self,
        time: u32,
        input: &[f64],
        surface: &str,
        fairy_fov: Option<f64>,
    ) -> Result<[f64; 53], &'static str> {
        if input.len() != 36
            || input.iter().any(|v| !v.is_finite())
            || input[30] <= 0.
            || fairy_fov.is_some_and(|v| !v.is_finite())
        {
            return Err("Invalid follow camera inputs");
        }
        let profile = DrivingLens::from_code(input[35]).ok_or("Invalid driving camera profile")?;
        let lens = profile.targets(input[30], self.adaptive_fov);
        if self.initialized {
            if let Some(previous) = self.targets.filter(|previous| *previous != lens) {
                self.fov = rebase_lens(self.fov, previous, lens);
            }
        }
        self.targets = Some(lens);
        let v = |i| [input[i], input[i + 1], input[i + 2]];
        let dt = if self.initialized {
            time.wrapping_sub(self.previous)
        } else {
            0
        };
        self.previous = time;
        let motion = input[15] as u32;
        let contact = input[16] != 0.;
        let bike = input[17] != 0.;
        let special = input[18] != 0.;
        let right = client(v(3));
        let fw = client(v(6));
        let back = fw.map(|x| if x == 0. { 0. } else { f(-x) });
        let up = client(v(9));
        let mut b = std::array::from_fn(|i| [right[i], back[i], up[i]]);
        let mut duration = if motion == 2 || motion == 3 {
            200.
        } else {
            400.
        };
        if !contact && bike {
            let elapsed = time.wrapping_sub(self.contact);
            if elapsed < 700 {
                duration = f(f(f((700 - elapsed) as f64) * 0.5) + 400.);
            }
            self.air = time;
        }
        if bike && !special && contact {
            let elapsed = time.wrapping_sub(self.air);
            if elapsed < 700 {
                duration = f(f(f((700 - elapsed) as f64) * 0.5) + 400.);
            }
            self.contact = time;
            let normal = client(v(20));
            let back = column(b, 1);
            let mut up = column(b, 2);
            let x = norm(cross(normal, back));
            let ratio = f(dot(x, up) / f(length(x) * length(up)));
            if ratio > -1. && ratio < 1. {
                let angle = f(f(ratio.acos()) * bits(1113927396));
                up[2] = f(up[2] + f(f(f(90. - angle).abs()) * 0.5));
                up = norm(up);
                set(&mut b, 0, cross(up, scale(back, -1.)));
                set(&mut b, 2, up);
            }
        }
        if motion == 2 || motion == 3 {
            duration = 200.;
        }
        if !special && bits(0x3e4ccccd) > b[2][2] {
            let mut up = column(b, 2);
            up[2] = bits(0x3e4ccccd);
            up = norm(up);
            let back = column(b, 1);
            set(&mut b, 0, cross(up, scale(back, -1.)));
            set(&mut b, 2, up);
        }
        if special {
            if input[23] > 0. {
                self.pitch = f(self.pitch + f(0.1));
                if self.pitch > 10. {
                    self.pitch = 10.;
                }
            } else {
                if 25. > self.back {
                    self.back = f(self.back + 0.25);
                }
                if self.pitch > -3. {
                    self.pitch = f(self.pitch + bits(0xbcf5c28f));
                }
                if 25. > self.special_fov {
                    self.special_fov = f(self.special_fov + f(25. / f(25. * 4.)));
                }
            }
        }
        if input[34] != 0. {
            if surface.starts_with("zoomOut") {
                let a = f(parse(slice(surface, 7, 9)));
                if a > self.special_fov {
                    self.special_fov =
                        f(self.special_fov + f(a / f(parse(slice(surface, 10, 13)))));
                }
            } else if surface.starts_with("zoomIn") {
                let a = f(parse(slice(surface, 6, 8)));
                if self.special_fov > f(-a) {
                    self.special_fov = f(self.special_fov - f(a / f(parse(slice(surface, 9, 12)))));
                }
            }
            if !surface.starts_with("zoom") && !(input[33] != 0. && special) {
                if self.back > 0. {
                    self.back = f(self.back - 0.125);
                }
                if self.special_fov > 0. {
                    self.special_fov = f(self.special_fov - 0.125);
                    if self.special_fov < 0. {
                        self.special_fov = 0.;
                    }
                } else if self.special_fov < 0. {
                    self.special_fov = f(self.special_fov + 0.125);
                    if self.special_fov > 0. {
                        self.special_fov = 0.;
                    }
                }
                if self.pitch < 0. {
                    self.pitch = f(self.pitch + bits(0x3c75c28f));
                } else if self.pitch > 0. {
                    self.pitch = f(self.pitch - bits(0x3c75c28f));
                }
            }
        }
        let orientation = quaternion(b);
        let speed = length(client(v(12)));
        if !self.initialized {
            self.q = orientation;
            self.speed = speed;
            self.fov = lens[0];
        } else {
            if qdot(self.q, orientation) < 0. {
                self.q = self.q.map(|v| f(-v));
            }
            self.q = interpolate(self.q, orientation, clamp(f(f(dt as f64) / duration)));
            let speed_duration = if self.speed > speed { 100. } else { 10000. };
            self.speed = lerp(self.speed, speed, clamp(f(f(dt as f64) / speed_duration)));
            self.fov = profile.advance(
                self.fov,
                lens,
                LensFrame {
                    delta_ms: dt,
                    motion_mode: motion,
                    physics_state: input[24] as u32,
                    action_8: input[25] != 0.,
                    transform_entering: input[26] != 0.,
                },
            );
        }
        let sc = v(27);
        let mut pitch = f(0.25 - f(bits(0x3c23d70a) * self.back));
        pitch = f(pitch + f(f(self.speed.max(0.)) / 400.));
        pitch = f(pitch + f(f(1. - f(sc[2])) * f(0.08)));
        let smooth = basis(self.q);
        let sin = f(pitch.sin());
        let cos = f(pitch.cos());
        let view_basis = smooth.map(|v| {
            [
                v[0],
                f(f(cos * v[1]) + f(sin * v[2])),
                f(f(f(-sin) * v[1]) + f(cos * v[2])),
            ]
        });
        let variant = input[32] as u32;
        let mut back = if variant == 0 { 5.5 } else { 4. };
        let mut height = if variant == 0 { 3. } else { bits(0x400ccccd) };
        back = f(back + f(f(f(sc[2]) - 1.) * bits(0x404ccccd)));
        height = f(height + f(f(f(sc[2]) - 1.) * bits(0x3fcccccd)));
        let mut distance = f(back + f(self.speed * bits(0x3c75c28f)));
        distance = f(distance + f(self.speed * bits(0x3cf5c28f)));
        if back > distance {
            distance = back;
        }
        let mut elevation = f(f(height * f(f(self.pitch) * f(0.05))) + height);
        elevation = f(elevation + f(self.speed / 60.));
        let position = add(
            add(client(v(0)), scale(column(smooth, 1), distance)),
            scale(column(smooth, 2), elevation),
        );
        if !self.initialized {
            self.position = position;
        } else {
            let height = if input[33] != 0. && special && self.height_following {
                position[2]
            } else {
                let height = lerp(self.position[2], position[2], clamp(f(f(dt as f64) / 100.)));
                if input[33] != 0. && special && height >= f(position[2] * bits(1058642330)) {
                    self.height_following = true;
                }
                height
            };
            self.position = [position[0], position[1], height];
        }
        self.initialized = true;
        let base_hfov = f(f(self.fov + self.special_fov) - f(f(1. - f(sc[1]).min(1.)) * 8.));
        let hfov = match fairy_fov {
            Some(fairy) => f(f(base_hfov) * fairy).max(65.),
            None => base_hfov,
        };
        let position = world(self.position);
        let basis = [
            world(column(view_basis, 0)),
            world(column(view_basis, 1)),
            world(column(view_basis, 2)),
        ];
        self.snapshot.clear();
        self.snapshot.reserve(15);
        self.snapshot.extend(position);
        self.snapshot.extend_from_slice(basis.as_flattened());
        self.snapshot
            .extend([hfov, 1.5, if input[31] > 1.5 { input[31] } else { 250. }]);
        let camera_dot =
            |v: V| f(f(f(v[0] * position[0]) + f(v[2] * position[2])) + f(v[1] * position[1]));
        let [r, fw, u] = basis;
        let view = [
            -r[0],
            u[0],
            fw[0],
            0.,
            -r[1],
            u[1],
            fw[1],
            0.,
            -r[2],
            u[2],
            fw[2],
            0.,
            camera_dot(r),
            -camera_dot(u),
            -camera_dot(fw),
            1.,
        ];
        let world = core::matrix_inverse(view);
        let view = core::matrix_inverse(world);
        let aspect = input[30];
        // RaceDisplay keeps its 4:3 source lens, then fits the actual viewport.
        let lens_aspect = if input[33] == 0. {
            aspect
        } else if profile == DrivingLens::Adaptive || self.adaptive_fov {
            aspect.max(4. / 3.)
        } else {
            4. / 3.
        };
        let source_aspect = if input[33] == 0. { aspect } else { 4. / 3. };
        let fov = ((hfov * std::f64::consts::PI / 360.).tan() / lens_aspect).atan() * 360.
            / std::f64::consts::PI;
        let near = 1.5;
        let far = if input[31] > near { input[31] } else { 250. };
        self.vertical_fov = fov;
        let top = near * (std::f64::consts::PI / 180. * 0.5 * fov).tan();
        let height = 2. * top;
        let width = source_aspect * height;
        let left = -0.5 * width;
        let right = left + width;
        let bottom = top - height;
        let mut projection = [0.; 16];
        projection[0] = 2. * near / (right - left);
        projection[5] = 2. * near / (top - bottom);
        projection[8] = (right + left) / (right - left);
        projection[9] = (top + bottom) / (top - bottom);
        projection[10] = -(far + near) / (far - near);
        projection[11] = -1.;
        projection[14] = -2. * far * near / (far - near);
        let mut out = [0.; 53];
        out[..16].copy_from_slice(&projection);
        out[16..32].copy_from_slice(&view);
        out[32..48].copy_from_slice(&world);
        out[48] = f((fov * std::f64::consts::PI / 360.).tan());
        out[49] = aspect;
        out[50] = near;
        out[51] = far;
        out[52] = 0.;
        if input[33] != 0. {
            fit_race_projection(&mut out, aspect);
        }
        if out.iter().any(|v| !v.is_finite()) {
            return Err("Nonfinite follow camera output");
        }
        self.profile = input[35] as u32;
        self.state = input[24] as u32;
        self.entering = input[26] != 0.;
        self.instant = input[25] != 0.;
        self.motorcycle = bike;
        self.camera.clear();
        self.camera.extend_from_slice(&out);
        Ok(out)
    }
}
fn slice(s: &str, a: usize, b: usize) -> &str {
    if !s.is_ascii() {
        return "";
    }
    s.get(a.min(s.len())..b.min(s.len())).unwrap_or("")
}
fn parse(s: &str) -> f64 {
    let s = s.trim_start();
    let end = s
        .char_indices()
        .skip(usize::from(s.starts_with('+') || s.starts_with('-')))
        .find(|(_, c)| !c.is_ascii_digit())
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    s[..end].parse::<i32>().unwrap_or(0) as f64
}
// PARITY-LOCK(actor-follow-f32): smoothing keeps legacy f32 order instead of
// camera-library interpolation. Native trig is used; only final f64 projection
// may differ by libm ULP while shader f32 output must match. Alternative library
// gains NOT_MEASURED; require contact/rail/zoom/reverse/reset and pixel/frame A/B.

#[cfg(test)]
mod generation_tests {
    use super::*;
    fn input(profile: u32, aspect: f64) -> [f64; 36] {
        let mut a = [0.; 36];
        a[3] = 1.;
        a[8] = 1.;
        a[10] = 1.;
        a[16] = 1.;
        a[21] = 1.;
        a[27..30].fill(1.);
        a[30] = aspect;
        a[31] = 250.;
        a[33] = 1.;
        a[35] = profile as f64;
        a
    }
    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 4e-5, "{actual} != {expected}");
    }
    #[test]
    fn p1616_and_p3563_match_every_retained_original_camera_frame() {
        for (profile, source) in [
            (
                1,
                include_str!("../../tests/fixtures/classic-driving-camera.json"),
            ),
            (
                3,
                include_str!("../../tests/fixtures/modern-driving-camera.json"),
            ),
        ] {
            let fixture: serde_json::Value = serde_json::from_str(source).unwrap();
            for sample in fixture["cases"].as_array().unwrap() {
                let ratio = sample["ratio"].as_f64().unwrap_or(0.75);
                let mut a = input(profile, 1. / ratio);
                a[24] = sample["webState"].as_f64().unwrap();
                a[26] = if sample[if profile == 1 {
                    "animationSlot"
                } else {
                    "animationValue"
                }]
                .as_f64()
                    == Some(1.)
                {
                    1.
                } else {
                    0.
                };
                let mut camera = Follow::default();
                for (i, tick) in sample["ticks"].as_array().unwrap().iter().enumerate() {
                    let matrix = camera.frame(tick.as_u64().unwrap() as u32, &a, "").unwrap();
                    let expected = sample["horizontalFovs"][i].as_f64().unwrap();
                    close(camera.snapshot[12], expected);
                    if profile == 3 {
                        close(
                            matrix[0],
                            1. / (expected * std::f64::consts::PI / 360.).tan(),
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn p2626_matches_retained_state_and_transform_slot_sequences() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/standard-driving-camera.json"
        ))
        .unwrap();
        for sample in fixture["cases"].as_array().unwrap() {
            let mut a = input(
                2,
                sample["width"].as_f64().unwrap() / sample["height"].as_f64().unwrap(),
            );
            a[26] = if sample["animationSlot"].as_f64() == Some(1.) {
                1.
            } else {
                0.
            };
            let mut camera = Follow::default();
            for frame in sample["frames"].as_array().unwrap() {
                a[24] = frame["stateCode"].as_f64().unwrap();
                camera
                    .frame(frame["timestampMs"].as_u64().unwrap() as u32, &a, "")
                    .unwrap();
                close(
                    camera.snapshot[12],
                    frame["horizontalFov"].as_f64().unwrap(),
                );
            }
        }
    }
    #[test]
    fn transform_wait_and_extended_boost_states_follow_the_selected_generation() {
        for profile in 0..4 {
            let mut a = input(profile, 4. / 3.);
            let mut camera = Follow::default();
            camera.frame(10000, &a, "").unwrap();
            a[24] = 3.;
            a[26] = 1.;
            camera.frame(11000, &a, "").unwrap();
            close(camera.snapshot[12], if profile <= 1 { 75. } else { 110. });
            a[24] = 7.;
            camera.frame(12000, &a, "").unwrap();
            close(camera.snapshot[12], if profile <= 1 { 75. } else { 110. });
            a[26] = 0.;
            camera.frame(13000, &a, "").unwrap();
            close(camera.snapshot[12], if profile == 0 { 75. } else { 110. });
            a[24] = 0.;
            a[25] = 1.;
            camera.frame(14000, &a, "").unwrap();
            if profile != 0 {
                close(camera.snapshot[12], 110.);
            }
        }
    }
    #[test]
    fn race_projection_fit_preserves_view_depth_and_source_lens_in_wide_and_narrow_viewports() {
        for (aspect, x, y) in [(16. / 9., 0.75, 1.), (1., 1., 0.75), (4. / 3., 1., 1.)] {
            let mut matrix = [2.; 53];
            let previous = matrix;
            fit_race_projection(&mut matrix, aspect);
            assert_eq!(matrix[0], 2. * x);
            assert_eq!(matrix[5], 2. * y);
            assert_eq!(matrix[10..12], previous[10..12]);
            assert_eq!(matrix[14..49], previous[14..49]);
            assert_eq!(matrix[49], aspect);
        }
    }
    #[test]
    fn paused_refit_tracks_wide_portrait_and_original_aspect_without_changing_camera_state() {
        for profile in 0..4 {
            let mut camera = Follow::default();
            let original = camera.frame(10000, &input(profile, 4. / 3.), "").unwrap();
            let snapshot = camera.snapshot.clone();
            let filters = (
                camera.previous,
                camera.q,
                camera.speed,
                camera.position,
                camera.fov,
                camera.back,
                camera.special_fov,
                camera.pitch,
                camera.air,
                camera.contact,
                camera.targets,
            );
            let mut previous = original;
            for aspect in [16. / 9., 9. / 16., 4. / 3.] {
                let next = refit_race_projection(&previous, aspect).unwrap();
                assert!((next[5] / next[0] - aspect).abs() < 1e-12);
                assert_eq!(next[16..49], original[16..49]);
                assert_eq!(next[50..53], original[50..53]);
                for index in [2, 3, 6, 7, 10, 11, 14, 15] {
                    assert_eq!(next[index], original[index]);
                }
                assert_eq!(
                    refit_race_projection(&next, aspect).unwrap(),
                    next,
                    "same-size pause is bitwise idempotent"
                );
                previous = next;
            }
            for index in 0..53 {
                assert!((previous[index] - original[index]).abs() < 1e-12);
            }
            assert_eq!(camera.snapshot, snapshot);
            assert_eq!(camera.camera, original);
            assert_eq!(
                filters,
                (
                    camera.previous,
                    camera.q,
                    camera.speed,
                    camera.position,
                    camera.fov,
                    camera.back,
                    camera.special_fov,
                    camera.pitch,
                    camera.air,
                    camera.contact,
                    camera.targets
                )
            );
        }
    }
    #[test]
    fn paused_refit_rejects_invalid_shape_aspects_and_nonfinite_values_without_mutation() {
        let original = Follow::default()
            .frame(10000, &input(0, 4. / 3.), "")
            .unwrap();
        for aspect in [0., -1., f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(refit_race_projection(&original, aspect).is_err());
        }
        assert!(refit_race_projection(&original[..52], 1.).is_err());
        for (index, value) in [(49, 0.), (49, -1.), (49, f64::INFINITY), (0, f64::NAN)] {
            let mut invalid = original;
            invalid[index] = value;
            let bits = invalid.map(f64::to_bits);
            assert!(refit_race_projection(&invalid, 1.).is_err());
            assert_eq!(invalid.map(f64::to_bits), bits);
        }
    }
    #[test]
    fn viewport_resize_and_adaptive_setting_preserve_lens_progress() {
        let mut a = input(3, 4. / 3.);
        let mut camera = Follow::default();
        camera.frame(10000, &a, "").unwrap();
        a[24] = 3.;
        camera.frame(10500, &a, "").unwrap();
        let old = camera.snapshot[12];
        a[30] = 16. / 9.;
        camera.frame(10500, &a, "").unwrap();
        let lens = DrivingLens::Adaptive.targets(16. / 9., false);
        close(
            camera.snapshot[12],
            lens[0]
                + (old - DrivingLens::Adaptive.targets(4. / 3., false)[0]) / 35.
                    * (lens[1] - lens[0]),
        );
        let mut a = input(2, 16. / 9.);
        let mut camera = Follow::default();
        camera.adaptive_fov = true;
        camera.frame(10000, &a, "").unwrap();
        close(camera.snapshot[12], 91.308533);
        camera.adaptive_fov = false;
        camera.frame(10000, &a, "").unwrap();
        close(camera.snapshot[12], 75.);
        a[35] = 9.;
        assert!(camera.frame(11000, &a, "").is_err());
    }
    #[test]
    fn practice_state_restores_the_smoothed_driving_lens_after_rewind_reset() {
        for profile in 0..4 {
            let mut active = input(profile, 4. / 3.);
            active[24] = 3.;
            let mut camera = Follow::default();
            camera.frame(10000, &input(profile, 4. / 3.), "").unwrap();
            camera.frame(10500, &active, "").unwrap();
            let saved = camera.frame(10750, &active, "").unwrap();
            let saved_vertical = camera.vertical_fov;
            let state = camera.capture_practice_state();
            let mut idle = active;
            idle[24] = 0.;
            camera.frame(12000, &idle, "").unwrap();
            camera.reset();
            camera.frame(10750, &active, "").unwrap();
            assert_ne!(
                camera.vertical_fov, saved_vertical,
                "profile {profile}: reset alone must reseed the base lens"
            );
            camera.restore_practice_state(&state).unwrap();
            assert_eq!(camera.capture_practice_state(), state);
            let restored = camera.frame(10750, &active, "").unwrap();
            assert_eq!(
                camera.vertical_fov.to_bits(),
                saved_vertical.to_bits(),
                "profile {profile}: rewind restore must retain the actual driving lens"
            );
            assert_eq!(restored, saved, "profile {profile}: restored frame");
            for invalid in [
                {
                    let mut values = state.clone();
                    values[0] = 2.;
                    values
                },
                {
                    let mut values = state.clone();
                    values[10] = f64::NAN;
                    values
                },
                {
                    let mut values = state.clone();
                    values[23] = 7.;
                    values
                },
                state[..state.len() - 1].to_vec(),
                {
                    let mut values = state.clone();
                    values.push(0.);
                    values
                },
            ] {
                let before = camera.capture_practice_state();
                assert!(camera.restore_practice_state(&invalid).is_err());
                assert_eq!(camera.capture_practice_state(), before);
            }
        }
    }
    #[test]
    fn fairy_portal_fov_factor_scales_horizontal_fov_down_to_sixty_five_degree_floor() {
        let a = input(0, 4. / 3.);
        let mut camera = Follow::default();
        camera
            .frame_with_fairy(10000, &a, "", Some(0.5_f32 as f64))
            .unwrap();
        assert_eq!(camera.snapshot[12], 65.);
        let mut boosted = input(0, 4. / 3.);
        boosted[24] = 3.;
        let mut camera = Follow::default();
        camera.frame(10000, &boosted, "").unwrap();
        camera
            .frame_with_fairy(11000, &boosted, "", Some(0.8_f32 as f64))
            .unwrap();
        close(camera.snapshot[12], (110_f32 * 0.8_f32) as f64);
        assert!(camera
            .frame_with_fairy(11016, &boosted, "", Some(f64::NAN))
            .is_err());
    }
}

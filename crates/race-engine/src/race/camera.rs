//! ReadyCamera and versioned OrbitCamera consume the native kart and authored PRS.
use bevy::prelude::World;
use openkart_simulation::app_runtime as core;
type V = [f64; 3];
fn f(v: f64) -> f64 {
    v as f32 as f64
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| f(f(a[i]) + f(b[i])))
}
fn scale(a: V, s: f64) -> V {
    a.map(|v| f(v * s))
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V) -> V {
    let len = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let inverse = 1. / if len == 0. { 1. } else { len };
    a.map(|v| v * inverse)
}
pub(crate) fn matrix_camera(
    position: V,
    back: V,
    up: V,
    hfov: f64,
    aspect: f64,
    near: f64,
    far: f64,
) -> ([f64; 53], f64) {
    let mut z = norm(back);
    if z == [0.; 3] {
        z[2] = 1.;
    }
    let mut x = cross(up, z);
    if x[0] * x[0] + x[1] * x[1] + x[2] * x[2] == 0. {
        if up[2].abs() == 1. {
            z[0] += 0.0001;
        } else {
            z[2] += 0.0001;
        }
        z = norm(z);
        x = cross(up, z);
    }
    x = norm(x);
    let y = cross(z, x);
    // Original Camera.lookAt -> Quaternion.setFromRotationMatrix -> compose.
    // PARITY-LOCK(race-camera-compose): retain Three Number expression order
    // rather than using a look-at matrix directly or glam. Gain NOT_MEASURED;
    // require degenerate bases, ready/orbit matrices and pixel A/B.
    let trace = x[0] + y[1] + z[2];
    let q = if trace > 0. {
        let s = 0.5 / (trace + 1.).sqrt();
        [
            (y[2] - z[1]) * s,
            (z[0] - x[2]) * s,
            (x[1] - y[0]) * s,
            0.25 / s,
        ]
    } else if x[0] > y[1] && x[0] > z[2] {
        let s = 2. * (1. + x[0] - y[1] - z[2]).sqrt();
        [
            0.25 * s,
            (y[0] + x[1]) / s,
            (z[0] + x[2]) / s,
            (y[2] - z[1]) / s,
        ]
    } else if y[1] > z[2] {
        let s = 2. * (1. + y[1] - x[0] - z[2]).sqrt();
        [
            (y[0] + x[1]) / s,
            0.25 * s,
            (z[1] + y[2]) / s,
            (z[0] - x[2]) / s,
        ]
    } else {
        let s = 2. * (1. + z[2] - x[0] - y[1]).sqrt();
        [
            (z[0] + x[2]) / s,
            (z[1] + y[2]) / s,
            0.25 * s,
            (x[1] - y[0]) / s,
        ]
    };
    let world = crate::actor_math::compose_number(position, q, [1.; 3]);
    let view = core::matrix_inverse(world);
    // PARITY-LOCK(race-camera-number-trig): V8 Math is kept for exact legacy
    // Number projection/curve boundaries. Rust libm gain NOT_MEASURED; require
    // boundary/ULP and ready/orbit rendered A/B before removing these imports.
    let fov = crate::number_math::atan(
        crate::number_math::tan(hfov * std::f64::consts::PI / 360.) / aspect,
    ) * 360.
        / std::f64::consts::PI;
    let top = near * crate::number_math::tan(std::f64::consts::PI / 180. * 0.5 * fov);
    let height = 2. * top;
    let width = aspect * height;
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
    out[48] = f(crate::number_math::tan(fov * std::f64::consts::PI / 360.));
    out[49] = aspect;
    out[50] = near;
    out[51] = far;
    (out, fov)
}
fn orbit_fov(profile: f64) -> Result<f64, &'static str> {
    if profile == 0. {
        return Ok(75.);
    }
    if ![1., 2., 3.].contains(&profile) {
        return Err("Invalid orbit camera profile");
    }
    // createRaceCameras configures every later OrbitCamera in resolution mode0.
    Ok(openkart_simulation::driving_camera::DrivingLens::Adaptive.targets(16. / 9., false)[0])
}
fn race_matrix_camera(
    position: V,
    back: V,
    up: V,
    hfov: f64,
    aspect: f64,
    near: f64,
    far: f64,
) -> ([f64; 53], f64) {
    let (mut matrix, fov) = matrix_camera(position, back, up, hfov, 4. / 3., near, far);
    crate::actor_camera::fit_race_projection(&mut matrix, aspect);
    (matrix, fov)
}
#[derive(Default)]
pub struct Camera {
    pub ready: Option<(u32, u32, [f64; 3])>,
    pub warp: Option<(u32, u32, [f64; 3])>,
    pub default_far: Option<f64>,
    epoch: Option<u32>,
    orbit_anchor: u32,
    orbit_phase: bool,
    pub previous: Vec<f64>,
    pub fov: f64,
}
impl Camera {
    pub(crate) fn viewport_far(&self, far: f64) -> Result<f64, &'static str> {
        if far == 0. {
            self.default_far.ok_or("Native course camera far clip not bound")
        } else {
            Ok(far)
        }
    }

    pub fn reset(&mut self) {
        self.epoch = None;
        self.orbit_anchor = 0;
        self.orbit_phase = false;
        self.previous.clear();
    }
    pub fn frame(
        &mut self,
        world: &mut World,
        mode: u32,
        time: u32,
        kart: &[f64],
        scale_z: f64,
        aspect: f64,
        far: f64,
        paused: bool,
    ) -> Result<[f64; 53], &'static str> {
        if paused && self.previous.len() == 53 {
            let refitted = crate::actor_camera::refit_race_projection(&self.previous, aspect)?;
            self.previous.copy_from_slice(&refitted);
            return Ok(refitted);
        }
        let epoch = *self.epoch.get_or_insert(time);
        let (out, fov) = if mode == 0 {
            let (scene, node, projection) =
                self.ready.ok_or("Native ready camera is unconfigured")?;
            let local = core::scenes::with_instance(world, scene, |instance| {
                instance.sample(node, time.wrapping_sub(epoch) as f64)
            })
            .map_err(|error| {
                if error == "Stale scene" {
                    "Stale native motion scene"
                } else {
                    error
                }
            })?;
            let r = &kart[9..12];
            let fw = &kart[12..15];
            let u = &kart[15..18];
            let anchor = [
                r[0], -r[2], r[1], 0., -fw[0], fw[2], -fw[1], 0., u[0], -u[2], u[1], 0., kart[0],
                -kart[2], kart[1], 1.,
            ];
            let m = core::matrix_multiply(anchor, local);
            let position = [m[12], m[14], -m[13]];
            let back = [m[4], m[6], -m[5]];
            let back = std::array::from_fn(|i| position[i] - (position[i] - back[i]));
            race_matrix_camera(
                position,
                back,
                [m[8], m[10], -m[9]],
                projection[0],
                aspect,
                projection[1],
                projection[2],
            )
        } else if mode == 3 {
            let (scene, node, projection) =
                self.warp.ok_or("Native warp camera is unconfigured")?;
            // The track graphics parent already maps Z-up to Y-up. Read
            // the camera in the authored space, then convert its axes once.
            let m = core::scenes::client_matrix(world, scene, node)
                .ok_or("Native warp camera client matrix is unavailable")?;
            let position = [m[12], m[14], -m[13]];
            let back = [m[4], m[6], -m[5]];
            let back = std::array::from_fn(|i| position[i] - (position[i] - back[i]));
            race_matrix_camera(
                position,
                back,
                [m[8], m[10], -m[9]],
                projection[0],
                aspect,
                projection[1],
                projection[2],
            )
        } else if mode == 2 {
            let initial = !self.orbit_phase;
            if initial || self.orbit_anchor == 0 {
                self.orbit_anchor = time;
            }
            let elapsed = if time >= self.orbit_anchor {
                time - self.orbit_anchor
            } else {
                0
            };
            let yt = elapsed % 6000;
            let pt = elapsed % 5000;
            let lerp = |a: f64, b: f64, t: f64| f(f(f(f(1.) - t) * a) + f(b * t));
            let fraction = |a: u32, b: u32| f(f(a as f64) / f(b as f64));
            let start = f32::from_bits(0x3fe929ed) as f64;
            let end = f32::from_bits(0x408aee52) as f64;
            let yaw = if yt <= 3000 {
                lerp(start, end, fraction(yt, 3000))
            } else {
                lerp(end, start, fraction(yt - 3000, 3000))
            };
            let pitch = if pt <= 2500 {
                lerp(f(0.5), f(0.25), fraction(pt, 2500))
            } else {
                lerp(f(0.25), f(0.5), fraction(pt - 2500, 2500))
            };
            let c = f(crate::number_math::cos(f(yaw)));
            let s = f(crate::number_math::sin(f(yaw)));
            let pc = f(crate::number_math::cos(f(pitch)));
            let ps = f(crate::number_math::sin(f(pitch)));
            let basis = [
                kart[9..12].try_into().unwrap(),
                scale(kart[12..15].try_into().unwrap(), f(-1.)),
                kart[15..18].try_into().unwrap(),
            ];
            let transform = |basis: [V; 3], p: V| {
                add(
                    add(scale(basis[0], p[0]), scale(basis[1], p[1])),
                    scale(basis[2], p[2]),
                )
            };
            let yaw_basis = [[c, s, 0.], [f(-s), c, 0.], [0., 0., 1.]].map(|p| transform(basis, p));
            let basis =
                [[1., 0., 0.], [0., pc, ps], [0., f(-ps), pc]].map(|p| transform(yaw_basis, p));
            let forward = scale(basis[1], f(-1.));
            let mut distance = f(scale_z);
            if distance >= 1. {
                distance = f(f(f(f(distance) - f(1.)) / f(10.)) + f(1.));
            }
            let offset = scale(scale(scale(forward, 2.), 8.), distance);
            let base = add(kart[..3].try_into().unwrap(), [0., 1., 0.]);
            let mut position = std::array::from_fn(|i| f(f(base[i]) - f(offset[i])));
            if !initial {
                position = add(position, scale(forward, 8.));
            }
            self.orbit_phase = true;
            // Orbit.apply first rounds the absolute look-at target to f32;
            // Three then subtracts that target in Number. Normalizing basis[1]
            // directly loses this cancellation at large world coordinates.
            let back = std::array::from_fn(|i| position[i] - f(f(position[i]) - f(basis[1][i])));
            race_matrix_camera(
                position,
                back,
                basis[2],
                orbit_fov(kart[348])?,
                aspect,
                1.5,
                far,
            )
        } else {
            return Err("Invalid native race camera mode");
        };
        if out.iter().any(|v| !v.is_finite()) {
            return Err("Nonfinite native race camera");
        }
        self.fov = fov;
        self.previous.clear();
        self.previous.extend_from_slice(&out);
        Ok(out)
    }
}

#[cfg(test)]
mod generation_tests {
    use super::World;

    #[test]
    fn result_orbit_keeps_the_original_p872_and_later_resolution_mode0_targets() {
        assert_eq!(super::orbit_fov(0.).unwrap(), 75.);
        for profile in [1., 2., 3.] {
            assert!((super::orbit_fov(profile).unwrap() - 91.308533).abs() < 4e-5);
        }
        assert!(super::orbit_fov(8.).is_err());
    }
    #[test]
    fn paused_ready_and_orbit_resize_only_the_published_projection() {
        let mut input = [0.; 36];
        input[3] = 1.;
        input[8] = 1.;
        input[10] = 1.;
        input[16] = 1.;
        input[21] = 1.;
        input[27..30].fill(1.);
        input[30] = 4. / 3.;
        input[31] = 250.;
        input[33] = 1.;
        let original = crate::actor_camera::Follow::default()
            .frame(10000, &input, "")
            .unwrap();
        for mode in [0, 2, 3] {
            let mut camera = super::Camera {
                ready: Some((7, 9, [75., 1.5, 250.])),
                warp: Some((8, 10, [75., 1., 1000.])),
                default_far: None,
                epoch: Some(1200),
                orbit_anchor: 1400,
                orbit_phase: true,
                previous: original.to_vec(),
                fov: 63.,
            };
            for aspect in [16. / 9., 9. / 16., 4. / 3.] {
                // No kart/scene read is admitted during pause, even at a later
                // wall-clock time. The already published camera owns the pose.
                let next = camera
                    .frame(&mut World::new(), mode, 50000, &[], 1., aspect, 900., true)
                    .unwrap();
                assert!((next[5] / next[0] - aspect).abs() < 1e-12);
                assert_eq!(next[16..49], original[16..49]);
                assert_eq!(next[50..53], original[50..53]);
                assert_eq!(camera.previous, next);
                assert_eq!(
                    camera
                        .frame(&mut World::new(), mode, 60000, &[], 1., aspect, 900., true)
                        .unwrap(),
                    next
                );
                assert_eq!(
                    (
                        camera.epoch,
                        camera.orbit_anchor,
                        camera.orbit_phase,
                        camera.fov
                    ),
                    (Some(1200), 1400, true, 63.)
                );
                assert_eq!(camera.ready, Some((7, 9, [75., 1.5, 250.])));
            }
            let previous = camera.previous.clone();
            for aspect in [0., -1., f64::NAN, f64::INFINITY] {
                assert!(camera
                    .frame(&mut World::new(), mode, 70000, &[], 1., aspect, 900., true)
                    .is_err());
                assert_eq!(camera.previous, previous);
                assert_eq!(
                    (
                        camera.epoch,
                        camera.orbit_anchor,
                        camera.orbit_phase,
                        camera.fov
                    ),
                    (Some(1200), 1400, true, 63.)
                );
            }
        }
    }
}

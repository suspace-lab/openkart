//! Immutable rewind/display samples. No Session, simulation or camera clock is
//! reachable here: sampling a second view cannot advance the authoritative kart.
use crate::actor_math::{compose_number, f, quaternion_number};
use openkart_simulation::app_runtime as core;

fn tangent(value: f64) -> f64 {
    crate::number_math::tan(value)
}

/// sample55: web position/right/forward/up, visual scale, client affect basis16,
/// actor motion11, web velocity3, wheel compression4, motorcycle display, visible,
/// rider raw steer, vehicle physics state, dual mode, display speed.
/// camera10: web position3, quaternion4, vertical FOV, near, far.
/// viewport2: logical width/height; physical target limits belong to its owner.
pub(crate) fn prepare(
    sample: &[f64],
    camera: &[f64],
    viewport: &[f64],
) -> Result<([f64; 64], [f64; 53]), &'static str> {
    if sample.len() != 55
        || camera.len() != 10
        || viewport.len() != 2
        || sample
            .iter()
            .chain(camera)
            .chain(viewport)
            .any(|v| !v.is_finite())
    {
        return Err("Invalid race presentation sample shape or numbers");
    }
    if [35, 37, 38, 41, 50]
        .iter()
        .any(|i| ![0., 1.].contains(&sample[*i]))
        || viewport.iter().any(|v| *v <= 0.)
        || camera[7] <= 0.
        || camera[7] >= 180.
        || camera[8] <= 0.
        || camera[9] <= camera[8]
    {
        return Err("Invalid race presentation flags or camera bounds");
    }

    let r = &sample[3..6];
    let fw = &sample[6..9];
    let up = &sample[9..12];
    // Exactly the resident kart's client basis -> affect -> web scale order.
    // Translation is already in web coordinates and must not be converted twice.
    let matrix = [
        r[0], -r[2], r[1], 0., -fw[0], fw[2], -fw[1], 0., up[0], -up[2], up[1], 0., 0., 0., 0., 1.,
    ];
    let affect: [f64; 16] = sample[15..31].try_into().unwrap();
    let m = core::matrix_multiply(matrix, affect);
    let scale = &sample[12..15];
    let root = [
        f(m[0] * scale[0]),
        f(m[2] * scale[0]),
        -f(m[1] * scale[0]),
        0.,
        f(m[8] * scale[1]),
        f(m[10] * scale[1]),
        -f(m[9] * scale[1]),
        0.,
        -f(m[4] * scale[2]),
        -f(m[6] * scale[2]),
        f(m[5] * scale[2]),
        0.,
        sample[0],
        sample[1],
        sample[2],
        1.,
    ];
    let mut actor = [0.; 64];
    actor[..11].copy_from_slice(&sample[31..42]);
    actor[12..28].copy_from_slice(&root);
    actor[28..31].copy_from_slice(&sample[42..45]);
    actor[31..35].copy_from_slice(&sample[45..49]);
    actor[1] = sample[51];
    actor[35] = sample[32];
    actor[36] = sample[49];
    actor[38..41].fill(1.);
    actor[41] = sample[50];
    actor[42] = sample[53];
    actor[43] = sample[52];
    actor[44] = sample[54];
    actor[46] = 1.;

    let projection = camera_projection(camera, viewport)?;
    if actor.iter().any(|v| !v.is_finite()) {
        return Err("Nonfinite race presentation actor");
    }
    Ok((actor, projection))
}

pub(crate) fn live_actor_motion(v: &[f64], flags: &[f64], packet: &[f64]) -> [f64; 11] {
    [
        v[32 + 52],
        v[387],
        v[32 + 25],
        v[32 + 35],
        flags[6],
        packet[6],
        f64::from(v[281] != 0.),
        flags[22],
        v[32 + 59],
        packet[13],
        flags[25],
    ]
}

pub(crate) fn camera_projection(
    camera: &[f64],
    viewport: &[f64],
) -> Result<[f64; 53], &'static str> {
    if camera.len() != 10
        || viewport.len() != 2
        || camera.iter().chain(viewport).any(|v| !v.is_finite())
        || camera[7] <= 0.
        || camera[7] >= 180.
        || camera[8] <= 0.
        || camera[9] <= camera[8]
        || viewport.iter().any(|v| *v <= 0.)
    {
        return Err("Invalid restored race camera");
    }
    let aspect = viewport[0] / viewport[1];
    if !aspect.is_finite() || aspect <= 0. {
        return Err("Invalid restored race camera aspect");
    }
    let world = compose_number(
        camera[..3].try_into().unwrap(),
        camera[3..7].try_into().unwrap(),
        [1.; 3],
    );
    let view = core::matrix_inverse(world);
    let (fov, near, far) = (camera[7], camera[8], camera[9]);
    // PerspectiveCamera's original 4:3 source lens and Number expression order.
    let top = near * tangent(std::f64::consts::PI / 180. * 0.5 * fov);
    let height = 2. * top;
    let width = (4. / 3.) * height;
    let left = -0.5 * width;
    let right = left + width;
    let bottom = top - height;
    let mut projection = [0.; 53];
    projection[0] = 2. * near / (right - left);
    projection[5] = 2. * near / (top - bottom);
    projection[8] = (right + left) / (right - left);
    projection[9] = (top + bottom) / (top - bottom);
    projection[10] = -(far + near) / (far - near);
    projection[11] = -1.;
    projection[14] = -2. * far * near / (far - near);
    projection[16..32].copy_from_slice(&view);
    projection[32..48].copy_from_slice(&world);
    projection[48] = f(tangent(fov * std::f64::consts::PI / 360.));
    projection[49] = 4. / 3.;
    projection[50] = near;
    projection[51] = far;
    crate::actor_camera::fit_race_projection(&mut projection, aspect);
    if projection.iter().any(|v| !v.is_finite()) || projection[48] <= 0. {
        return Err("Nonfinite race presentation camera");
    }
    Ok(projection)
}

/// Scalar observation for remaining host HUD/viewing consumers. The native
/// View keeps its matrices; observers receive no matrix upload capability.
pub(crate) fn camera_observation(projection: &[f64], fov: f64) -> Result<[f64; 10], &'static str> {
    if projection.len() != 53
        || projection.iter().any(|v| !v.is_finite())
        || !fov.is_finite()
        || fov <= 0.
        || fov >= 180.
        || projection[48] <= 0.
        || projection[49] <= 0.
        || projection[50] <= 0.
        || projection[51] <= projection[50]
        || ![0., 1.].contains(&projection[52])
    {
        return Err("Invalid race camera observation");
    }
    let world: [f64; 16] = projection[32..48].try_into().unwrap();
    let quaternion = quaternion_number(world);
    let observation = [
        world[12],
        world[13],
        world[14],
        quaternion[0],
        quaternion[1],
        quaternion[2],
        quaternion[3],
        fov,
        projection[50],
        projection[51],
    ];
    if observation.iter().any(|v| !v.is_finite()) {
        return Err("Nonfinite race camera observation");
    }
    Ok(observation)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> [f64; 55] {
        let mut sample = [0.; 55];
        sample[..15].copy_from_slice(&[
            10., 20., -30., 1., 0., 0., 0., 0., 1., 0., 1., 0., 1., 2., 3.,
        ]);
        sample[15..31].copy_from_slice(&[
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ]);
        sample[31..51].copy_from_slice(&[
            12., -0.2, 0.3, 4., 1., 2., 1., 1., 0.8, 12., 1., 3., 4., 5., 0.1, 0.2, 0.3, 0.4, 0.7,
            1.,
        ]);
        sample[51..55].copy_from_slice(&[-0.6, 8., 2., 140.]);
        sample
    }
    fn camera() -> [f64; 10] {
        [4., 5., 6., 0., 0., 0., 1., 60., 1., 101.]
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-12, "{a} != {b}");
    }
    #[test]
    fn semantic_sample_preserves_web_pose_actor_motion_and_independent_display_camera() {
        let sample = sample();
        let camera = camera();
        let viewport = [800., 600.];
        let (actor, projection) = prepare(&sample, &camera, &viewport).unwrap();
        let mut expected_motion: [f64; 11] = sample[31..42].try_into().unwrap();
        expected_motion[1] = sample[51];
        assert_eq!(actor[..11], expected_motion);
        assert_eq!(
            actor[12..28],
            [1., 0., 0., 0., 0., 2., 0., 0., 0., 0., 3., 0., 10., 20., -30., 1.]
        );
        assert_eq!(actor[28..35], sample[42..49]);
        assert_eq!(actor[35..42], [-0.2, 0.7, 0., 1., 1., 1., 1.]);
        assert_eq!(actor[42..47], [2., 8., 140., 0., 1.]);
        assert_eq!(actor[47..], [0.; 17]);
        assert_eq!(projection[44..48], [4., 5., 6., 1.]);
        assert_eq!(projection[28..32], [-4., -5., -6., 1.]);
        close(projection[0], 3f64.sqrt() / (4. / 3.));
        close(projection[5], 3f64.sqrt());
        close(projection[10], -1.02);
        close(projection[14], -2.02);
        assert_eq!(camera_observation(&projection, camera[7]).unwrap(), camera);
        assert_eq!(
            prepare(&sample, &camera, &viewport).unwrap(),
            (actor, projection)
        );
        assert_eq!(sample, self::sample());
        assert_eq!(camera, self::camera());
        assert_eq!(viewport, [800., 600.]);
    }
    #[test]
    fn live_and_archived_motion_agree_when_tire_envelope_differs() {
        for (transient, envelope) in [(1., 0.), (0., 1.)] {
            let mut numbers = [0.; 432];
            let flags = [0.; 35];
            let packet = [0.; 31];
            numbers[32 + 52] = 12.;
            numbers[387] = 0.7;
            numbers[281] = 1.;
            numbers[32 + 25] = transient;
            numbers[32 + 31] = envelope;
            let live = live_actor_motion(&numbers, &flags, &packet);
            let mut archived = sample();
            archived[31] = 12.;
            archived[33] = transient;
            archived[37] = 1.;
            archived[51] = 0.7;
            let (actor, _) = prepare(&archived, &camera(), &[800., 600.]).unwrap();
            assert_eq!(live[..3], actor[..3]);
            assert_eq!(live[6], actor[6]);
            assert_eq!(live[2], transient);
            assert_ne!(live[2], envelope);
        }
    }
    #[test]
    fn client_affect_rotation_precedes_web_scale_and_preserves_web_translation() {
        let mut sample = sample();
        sample[15..31].copy_from_slice(&[
            0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1., 0., 100., 200., 300., 1.,
        ]);
        let (actor, _) = prepare(&sample, &camera(), &[800., 600.]).unwrap();
        assert_eq!(
            actor[12..28],
            [0., 0., -1., 0., 0., 2., 0., 0., 3., 0., 0., 0., 10., 20., -30., 1.]
        );
    }
    #[test]
    fn display_viewports_change_projection_without_mutating_pose_or_source_lens() {
        let sample = sample();
        let camera = camera();
        let (actor, original) = prepare(&sample, &camera, &[800., 600.]).unwrap();
        for viewport in [[1920., 1080.], [900., 1600.], [12000., 900.], [800., 600.]] {
            let (next_actor, next) = prepare(&sample, &camera, &viewport).unwrap();
            assert_eq!(next_actor, actor);
            assert_eq!(next[16..49], original[16..49]);
            assert_eq!(next[50..53], original[50..53]);
            close(next[5] / next[0], viewport[0] / viewport[1]);
            assert_eq!(camera_observation(&next, camera[7]).unwrap(), camera);
        }
    }
    #[test]
    fn camera_scalar_observation_keeps_world_quaternion_and_lens() {
        let mut camera = camera();
        let half = 0.5f64.sqrt();
        camera[3..7].copy_from_slice(&[0., half, 0., half]);
        let (_, projection) = prepare(&sample(), &camera, &[1600., 900.]).unwrap();
        let observed = camera_observation(&projection, camera[7]).unwrap();
        assert_eq!(observed[..3], camera[..3]);
        assert_eq!(observed[7..], camera[7..]);
        close(
            observed[3..7]
                .iter()
                .zip(&camera[3..7])
                .map(|(a, b)| a * b)
                .sum::<f64>()
                .abs(),
            1.,
        );
    }
    #[test]
    fn invalid_samples_are_rejected_without_writing_any_input() {
        let sample = sample();
        let camera = camera();
        let viewport = [800., 600.];
        assert!(prepare(&sample[..50], &camera, &viewport).is_err());
        assert!(prepare(&sample, &camera[..9], &viewport).is_err());
        assert!(prepare(&sample, &camera, &viewport[..1]).is_err());
        for index in [35, 37, 38, 41, 50] {
            let mut invalid = sample;
            invalid[index] = 0.5;
            assert!(prepare(&invalid, &camera, &viewport).is_err());
            assert_eq!(invalid[index], 0.5);
        }
        for (index, value) in [(7, 0.), (7, 180.), (8, 0.), (9, 1.), (3, f64::INFINITY)] {
            let mut invalid = camera;
            invalid[index] = value;
            let bits = invalid.map(f64::to_bits);
            assert!(prepare(&sample, &invalid, &viewport).is_err());
            assert_eq!(invalid.map(f64::to_bits), bits);
        }
        for invalid in [
            [0., 600.],
            [-1., 600.],
            [f64::INFINITY, 600.],
            [f64::MAX, f64::MIN_POSITIVE],
        ] {
            assert!(prepare(&sample, &camera, &invalid).is_err());
        }
        let mut invalid = sample;
        invalid[0] = f64::NAN;
        assert!(prepare(&invalid, &camera, &viewport).is_err());
        assert!(invalid[0].is_nan());
        invalid = sample;
        invalid[12] = f64::MAX;
        assert!(
            prepare(&invalid, &camera, &viewport).is_err(),
            "finite inputs cannot publish infinite f32 scale"
        );
        let (_, projection) = prepare(&sample, &camera, &viewport).unwrap();
        assert!(camera_observation(&projection[..52], camera[7]).is_err());
        assert!(camera_observation(&projection, f64::NAN).is_err());
        for (index, value) in [(32, f64::NAN), (49, 0.), (50, 0.), (51, 1.), (52, 2.)] {
            let mut invalid = projection;
            invalid[index] = value;
            assert!(camera_observation(&invalid, camera[7]).is_err());
        }
    }
}

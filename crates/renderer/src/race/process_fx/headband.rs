//! GoItemHeadBand state2. Motion stays in Rust; the shared Scene owns the actual
//! reversible matrices, including descendants, culling and draw publication.
use openkart_simulation::app_runtime as core;
type Matrix = [f64; 16];
pub(crate) type Shared = std::sync::Arc<std::sync::Mutex<Flight>>;
const CLIENT_TO_WORLD: Matrix = [
    1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
];
fn f(v: f64) -> f64 {
    v as f32 as f64
}
#[derive(Clone)]
struct Part {
    node: usize,
    basis: Matrix,
    controls: [[f64; 3]; 4],
}
#[derive(Default)]
pub(crate) struct Flight {
    state: u8,
    at: f64,
    entry: Option<Matrix>,
    frame: Option<Matrix>,
    initialized: bool,
    parts: Vec<Part>,
}
impl Flight {
    pub(crate) fn command(&mut self, state: u8, at: f64, frame: Option<Matrix>) {
        if state != self.state {
            self.parts.clear();
            self.initialized = false;
            self.at = at;
            self.entry = frame;
        }
        // A missing initial pose can arrive later; it does not reset the event clock.
        if state == 2 && self.entry.is_none() {
            self.entry = frame;
        }
        self.state = state;
        self.frame = frame;
    }
    pub(crate) fn needs_nodes(&self) -> bool {
        self.state == 2 && !self.initialized && self.entry.is_some() && self.frame.is_some()
    }
    pub(crate) fn apply(
        &mut self,
        scene: &mut core::SceneInstance<'_>,
        owner: u32,
        parent: Matrix,
        time: f64,
        nodes: [Option<usize>; 2],
    ) -> Result<(), &'static str> {
        if self.state != 2 || self.frame.is_none() {
            scene.release_pose_owner(owner);
            return Ok(());
        }
        if !self.initialized {
            let Some(entry) = self.entry else {
                return Ok(());
            };
            let inverse = core::matrix_inverse(core::matrix_multiply(CLIENT_TO_WORLD, entry));
            let mut parts = Vec::new();
            for (node, sign) in nodes.into_iter().zip([1., -1.]) {
                let Some(node) = node else { continue };
                let authored = scene.sample(node as u32, self.at)?;
                let basis = core::matrix_multiply(inverse, core::matrix_multiply(parent, authored));
                let start = [f(basis[12]), f(basis[13]), f(basis[14])];
                let end = [0., 0., f(4.424)];
                parts.push(Part {
                    node,
                    basis,
                    controls: [
                        start,
                        [f(sign * 1.5), 0., f(end[2] - start[2] * f(0.6))],
                        [f(sign * 1.1), 0., f(end[2] - start[2] * f(0.3))],
                        end,
                    ],
                });
            }
            self.parts = parts;
            self.initialized = true;
        }
        let owner_matrix = core::matrix_multiply(CLIENT_TO_WORLD, self.frame.unwrap());
        let t = f((time - self.at).trunc().clamp(0., 500.) / 500.);
        for part in &self.parts {
            let mut pose = part.basis;
            pose[12..15].copy_from_slice(&cubic(part.controls, t));
            scene.pose_override(
                owner,
                part.node,
                Some(core::ScenePose::World(core::matrix_multiply(
                    owner_matrix,
                    pose,
                ))),
            )?;
        }
        Ok(())
    }
}
// Preserve the P872 vector helper stores and ordered d+c+b+a additions.
// PARITY-LOCK(headband-cubic): SIMD/Horner/FMA change these f32 boundaries;
// gain NOT_MEASURED, require control/clock/moving-parent and pixel A/B.
fn cubic(p: [[f64; 3]; 4], t: f64) -> [f64; 3] {
    let u = f(1. - t);
    std::array::from_fn(|i| {
        let a = f(f(f(p[3][i] * t) * t) * t);
        let b = f(f(f(f(p[2][i] * 3.) * u) * t) * t);
        let c = f(f(f(f(p[1][i] * 3.) * u) * u) * t);
        let d = f(f(f(p[0][i] * u) * u) * u);
        f(f(f(d + c) + b) + a)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::*;
    fn scene(world: &mut World) -> Entity {
        let id = core::in_world(world, || {
            core::prepare();
            core::batch(&[39], &[3., 2., 0., 0., 0., 1.]).unwrap()[0] as u32
        });
        let entity = world.resource::<core::SceneIndex>().entity(id).unwrap();
        let mut columns = world.get_mut::<core::SceneColumns>(entity).unwrap();
        let mut instance = columns.instance();
        let mut meta = vec![0.; 36];
        meta[..3].copy_from_slice(&[-1., 0., 0.]);
        meta[3..6].copy_from_slice(&[0., 2., 2.]);
        meta[6..9].fill(2.);
        meta[9..12].fill(-1.);
        meta[24..27].fill(3.);
        instance.compat_buffer(0, 0, 36, Some(&meta)).unwrap();
        instance.compat_buffer(1, 0, 2, Some(&[1., 2.])).unwrap();
        let mut matrices = identity().repeat(3);
        matrices[28..31].copy_from_slice(&[2., 3., 4.]);
        matrices[44..47].copy_from_slice(&[-2., 3., 4.]);
        instance.compat_buffer(4, 0, 48, Some(&matrices)).unwrap();
        entity
    }
    fn identity() -> Matrix {
        [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ]
    }
    fn frame(scene: &mut core::SceneInstance<'_>, time: f64, parent: Matrix) {
        let input = core::SceneFrameInput {
            time,
            force_hierarchy: 1.,
            camera_available: false,
            cull_camera: false,
            occlusion: 0.,
            client_parent: identity(),
            graphics_parent: parent,
            billboard_camera: [[0.; 3]; 4],
            camera_world: identity(),
            frustum: [0.; 4],
            eye: [0.; 3],
        };
        scene.prepare_frame(3, Some(&[1.; 3]), &input).unwrap();
        assert_eq!(scene.hierarchy().status, 0);
    }
    #[test]
    fn native_flight_preserves_controls_moving_owner_and_reversible_scene_pose() {
        let mut world = World::new();
        let entity = scene(&mut world);
        let mut flight = Flight::default();
        let mut columns = world.get_mut::<core::SceneColumns>(entity).unwrap();
        flight.command(1, 0., None);
        flight.command(2, 100., Some(identity()));
        {
            let mut s = columns.instance();
            flight
                .apply(&mut s, 77, CLIENT_TO_WORLD, 100., [Some(1), Some(2)])
                .unwrap();
            frame(&mut s, 100., CLIENT_TO_WORLD);
        }
        assert_eq!(&columns.matrix(1).unwrap()[12..15], &[2., 4., -3.]);
        {
            let mut s = columns.instance();
            flight
                .apply(&mut s, 77, CLIENT_TO_WORLD, 350., [None, None])
                .unwrap();
            frame(&mut s, 350., CLIENT_TO_WORLD);
        }
        let mid = columns.matrix(1).unwrap();
        for (a, b) in mid[12..15].iter().zip([1.225, 3.021, -0.375]) {
            assert!((*a - b).abs() < 1e-6);
        }
        let mut moving = identity();
        moving[12..15].copy_from_slice(&[10., 20., 30.]);
        flight.command(2, 100., Some(moving));
        let parent = core::matrix_multiply(CLIENT_TO_WORLD, moving);
        {
            let mut s = columns.instance();
            flight
                .apply(&mut s, 77, parent, 600., [None, None])
                .unwrap();
            frame(&mut s, 600., parent);
        }
        let end = columns.matrix(1).unwrap();
        assert_eq!(&end[12..15], &[10., 30. + f(4.424), -20.]);
        assert_eq!(
            columns.matrix(1).unwrap(),
            columns.matrix(2).unwrap(),
            "both parts converge using the original basis"
        );
        flight.command(3, 600., Some(moving));
        {
            let mut s = columns.instance();
            flight
                .apply(&mut s, 77, parent, 600., [None, None])
                .unwrap();
            frame(&mut s, 600., parent);
        }
        assert_eq!(
            &columns.matrix(1).unwrap()[12..15],
            &[12., 34., -23.],
            "exit restores authored local under current owner"
        );
        flight.command(2, 700., Some(moving));
        {
            let mut s = columns.instance();
            flight
                .apply(&mut s, 77, parent, 700., [Some(1), None])
                .unwrap();
            frame(&mut s, 700., parent);
        }
        assert_eq!(
            &columns.matrix(1).unwrap()[12..15],
            &[12., 34., -23.],
            "reentry captures a fresh basis"
        );
        drop(columns);
        let id =
            crate::process_fx::create(&mut world, "decoration", &[2., 0., 0., 4., 0.], "").unwrap();
        let retained = crate::process_fx::headband_owner(&world, id).unwrap();
        retained.lock().unwrap().command(2, 800., Some(identity()));
        {
            let mut columns = world.get_mut::<core::SceneColumns>(entity).unwrap();
            let mut s = columns.instance();
            s.release_pose_owner(77);
            retained
                .lock()
                .unwrap()
                .apply(&mut s, id, CLIENT_TO_WORLD, 1050., [Some(1), Some(2)])
                .unwrap();
            frame(&mut s, 1050., CLIENT_TO_WORLD);
        }
        assert!(crate::process_fx::drop_owner(&mut world, id));
        assert_eq!(
            retained.lock().unwrap().state,
            0,
            "attachment-held lease cannot revive a dropped effect"
        );
        let mut columns = world.get_mut::<core::SceneColumns>(entity).unwrap();
        frame(&mut columns.instance(), 1050., CLIENT_TO_WORLD);
        assert_eq!(
            &columns.matrix(1).unwrap()[12..15],
            &[2., 4., -3.],
            "owner disposal releases scene matrices even when scene survives"
        );
    }
}

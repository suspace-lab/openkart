//! A window borrows a displayed pose. It never becomes the race camera owner.
use super::*;

#[derive(Clone, Copy, Debug, Default)]
pub struct InsetPose {
    pub position: V,
    pub right: V,
    pub forward: V,
    pub up: V,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InsetShot {
    Surround,
    Magnet,
    Gaze { side: bool },
    Spot { center: V, degrees: u16 },
    Rear,
}
pub struct InsetCamera {
    shot: InsetShot,
    owner: Camera,
}

impl InsetCamera {
    pub fn new(shot: InsetShot) -> Self {
        let kind = match shot {
            InsetShot::Gaze { .. } => 5,
            InsetShot::Magnet => 7,
            _ => 6,
        };
        Self {
            shot,
            owner: Camera::new(kind, 1.),
        }
    }

    /// Positions are in the same Y-up world as RolloutFrame. Rear uses the
    /// local driver's pose and the selected trailing driver's position.
    pub fn sample(
        &mut self,
        renderer: &crate::BevyRenderer,
        now: u32,
        pose: InsetPose,
        rear: V,
    ) -> Result<[f64; 53], RuntimeError> {
        let p = pose.position;
        let look = |eye: V, target: V, aspect, far| {
            let (words, _) = crate::race_camera::matrix_camera(
                eye,
                sub(eye, target),
                [0., 1., 0.],
                45.,
                aspect,
                1.,
                far,
            );
            Ok(words)
        };
        let anchor = match self.shot {
            InsetShot::Rear => {
                let eye = add(
                    sub(p, pose.right),
                    add(scale(pose.forward, 3.), scale(pose.up, 2.2)),
                );
                return look(
                    eye,
                    sub(rear, [0., length(sub(rear, p)) / 20., 0.]),
                    133. / 180.,
                    70.,
                );
            }
            InsetShot::Spot { center, degrees } => {
                let (c, s) = trig(f((degrees as f64).to_radians()));
                return look(add(center, [20. * c, 13., -20. * s]), center, 1., 100.);
            }
            InsetShot::Gaze { side } if self.owner.renew || !self.owner.initialized => {
                let mut eye = add(
                    add(p, scale(pose.forward, 30.)),
                    add(
                        scale(pose.up, 4.),
                        scale(pose.right, if side { 7. } else { -7. }),
                    ),
                );
                let mut world = renderer.main_world()?;
                let mut state = SystemState::<core::KernelParams>::new(&mut world);
                if let Some(y) = ground(
                    &mut state.get_mut(&mut world),
                    client(add(eye, [0., 5., 0.])),
                    -10.,
                ) {
                    eye[1] = y;
                }
                eye[1] += 7.;
                Some((eye, p))
            }
            _ => None,
        };
        let body = Body {
            position: client(p),
            velocity: [0.; 3],
            columns: [
                client(pose.right),
                neg(client(pose.forward)),
                client(pose.up),
            ],
        };
        let mut frame = self
            .owner
            .update(
                now.into(),
                body,
                [0.; 4],
                0.,
                false,
                1.,
                100.,
                anchor,
                |_, _| None,
            )?
            .ok_or_else(|| err("Missing inset camera anchor"))?;
        frame.hfov = 45.;
        frame.near = 1.;
        frame.far = 100.;
        // Camera owners return the lens in the last word. map_project
        // expects the binary occlusion switch at the same boundary.
        let mut words = projection(&frame, 1.)?;
        words[52] = 0.;
        Ok(words)
    }
}

impl crate::BevyRenderer {
    /// The alert is a separate model with its own camera, independent of
    /// the rear projection's refresh interval and clipping planes.
    pub fn prepare_siren_alert(
        &mut self,
        view: u32,
        age: u32,
        aspect: f64,
    ) -> Result<(), RuntimeError> {
        let eye = [0.3, -6.5, 3.2];
        let target = [0.3, 0., 2.5];
        let (mut camera, _) = crate::race_camera::matrix_camera(
            eye,
            sub(eye, target),
            [0., 0., 1.],
            75. / 2.25,
            aspect,
            0.5,
            100.,
        );
        camera[52] = 0.;
        let mut world = self.main_world()?;
        {
            let model = crate::world_scene::model_mut(&mut world, view)?;
            if model.instance.sources.len() != 1
                || model.instance.race_enabled
                || !model.instance.actors.is_empty()
                || model.instance.role.projection_parent().is_some()
            {
                return Err(err("Expected a single HUD warning model"));
            }
            model.instance.role = crate::world_scene::ViewRole::HudScene;
        }
        crate::world_scene::frame(&mut world, view, age.into(), &camera)
    }

    /// Sample an existing scenario fleet without issuing a second story tick.
    pub fn inset_fleet_pose(
        &self,
        fleet: u32,
        slot: u32,
    ) -> Result<Option<InsetPose>, RuntimeError> {
        Ok(
            crate::race_modes::scenario_pose(&*self.main_world()?, fleet, slot).map(
                |(p, [right, back, up])| InsetPose {
                    position: world_point(p),
                    right: world_point(right),
                    forward: neg(world_point(back)),
                    up: world_point(up),
                },
            ),
        )
    }
}

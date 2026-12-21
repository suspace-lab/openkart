//! The existing View owns one camera generation per native pose/time cut.
//! Keep that generation after downstream preparation failure: retrying a draw
//! must not rerun follow filters or consume camera FX's shared random stream.
#[derive(Default)]
pub(crate) struct Frame {
    value: Option<([f64; 7], [f64; 53], f64)>,
}
impl Frame {
    pub(crate) fn evidence(&self) -> Option<(u32, [f64; 3])> {
        self.value.as_ref().map(|(key, projection, _)|
            (key[2] as u32, projection[44..47].try_into().unwrap()))
    }
    pub(crate) fn clear(&mut self) {
        self.value = None;
    }
    pub(crate) fn remember(
        &mut self,
        key: [f64; 7],
        projection: &[f64],
        fov: f64,
    ) -> Result<(), &'static str> {
        crate::race_sample::camera_observation(projection, fov)?;
        self.value = Some((key, projection.try_into().unwrap(), fov));
        Ok(())
    }
    pub(crate) fn sample(
        &self,
        key: [f64; 7],
        aspect: f64,
    ) -> Result<Option<([f64; 53], f64)>, &'static str> {
        match &self.value {
            Some((previous, projection, fov)) if *previous == key => Ok(Some((
                crate::actor_camera::refit_race_projection(projection, aspect)?,
                *fov,
            ))),
            _ => Ok(None),
        }
    }
}
pub(crate) fn restore(
    instance: &mut crate::world_scene::SceneInstance,
    projection: &[f64; 53],
    fov: f64,
) {
    instance.race_camera_frame.clear();
    instance.follow.camera = projection.to_vec();
    instance.follow.vertical_fov = fov;
    instance.race_camera.previous = projection.to_vec();
    instance.race_camera.fov = fov;
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_view_retry_and_second_viewport_reuse_one_camera_generation() {
        let mut frame = Frame::default();
        let key = [100., 7., 1., 0., 250., 0., -1.];
        let mut camera_steps = 0;
        let mut random = 123u32;
        let mut prepare = |frame: &mut Frame, key, aspect| {
            if let Some(camera) = frame.sample(key, aspect).unwrap() {
                return camera;
            }
            camera_steps += 1;
            random = random.wrapping_mul(214013).wrapping_add(2531011);
            let camera = [4., 5., 6., 0., 0., 0., 1., 60., 1., 250.];
            let projection = crate::race_sample::camera_projection(&camera, &[800., 600.]).unwrap();
            frame.remember(key, &projection, 60.).unwrap();
            (projection, 60.)
        };
        let initial = prepare(&mut frame, key, 4. / 3.);
        // Downstream View preparation is abandoned; no camera rollback occurs.
        assert_eq!(prepare(&mut frame, key, 4. / 3.), initial);
        let second = prepare(&mut frame, key, 2.);
        assert_eq!(second.0[16..49], initial.0[16..49]);
        assert!((second.0[5] / second.0[0] - 2.).abs() < 1e-12);
        let mut next = key;
        next[1] += 1.;
        prepare(&mut frame, next, 4. / 3.);
        frame.clear();
        prepare(&mut frame, next, 4. / 3.);
        assert_eq!(camera_steps, 3);
        let expected = (0..3).fold(123u32, |n, _| n.wrapping_mul(214013).wrapping_add(2531011));
        assert_eq!(random, expected);
    }
}

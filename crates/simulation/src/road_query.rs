use crate::{World, V};

impl World {
    pub(crate) fn simulation_contacts(
        &mut self,
        values: &[f64],
        mut consume: impl FnMut([f64; 3]),
    ) -> Result<(), i32> {
        self.input[..15].copy_from_slice(&values[..15]);
        let code = self.obb();
        if code != 0 {
            return Err(code);
        }
        for i in 0..self.output[0] as usize {
            let id = self.output[i + 1] as usize;
            consume(crate::v(&self.geometry.triangles, id * 12 + 9));
        }
        Ok(())
    }
    pub(crate) fn simulation_normals(
        &mut self,
        values: &[f64],
        output: &mut [V],
    ) -> Result<usize, i32> {
        let mut count = 0;
        let mut overflow = false;
        self.simulation_contacts(values, |normal| {
            if count < output.len() {
                output[count] = normal;
                count += 1;
            } else {
                overflow = true;
            }
        })?;
        if overflow {
            Err(-22)
        } else {
            Ok(count)
        }
    }
    /// Same input/output scratch publication and ordered selector as ABI rays.
    pub(crate) fn simulation_ray(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
        walls: bool,
    ) -> Result<Option<(usize, f64, [f64; 3])>, i32> {
        self.input[..3].copy_from_slice(&origin);
        self.input[3..6].copy_from_slice(&direction);
        self.input[6] = if walls { 1. } else { 0. };
        let code = self.rays(1);
        if code != 0 {
            return Err(code);
        }
        let id = self.output[0];
        Ok(if id < 0. {
            None
        } else {
            let id = id as usize;
            Some((
                id,
                self.output[1],
                crate::v(&self.geometry.triangles, id * 12 + 9),
            ))
        })
    }
}
// Static and vehicle road queries share the ordered grid traversal, scratch
// publication and f32 rounding boundaries. Batched or SIMD queries must keep
// exact hit/tie identifiers, input/output aliasing, failed rays and accumulated
// drift and vehicle trajectories.

#[cfg(test)]
mod tests {
    use crate::{bounds, f, key, ray, World};
    use std::sync::Arc;

    #[test]
    fn cached_cells_keep_order_across_collisions_and_epoch_wrap() {
        let mut world = World::new(3, 1);
        let grid = Arc::make_mut(&mut world.geometry);
        grid.indices = vec![1, 2, 0, 2, 1];
        grid.grid.insert(key(-1, 0), (0, 2));
        grid.grid.insert(key(0, 0), (2, 2));
        grid.grid.insert(key(1, 0), (4, 1));
        let q = &mut world.query;
        q.epoch = u32::MAX;
        q.seen.fill(1);
        assert_eq!(q.gather(grid, -1, 0, 0, 0).unwrap(), [1, 2, 0]);
        for x in [1, 3, -1, 1, -1] {
            let ids = q.gather(grid, x, x, 0, 0).unwrap();
            assert_eq!(
                ids,
                match x {
                    -1 => &[1, 2][..],
                    1 => &[1][..],
                    _ => &[],
                }
            );
        }
        assert!(q.gather(grid, 0, 4096, 0, 0).is_none());
        assert_eq!(q.gather(grid, -1, 0, 0, 0).unwrap(), [1, 2, 0]);
        assert_eq!(q.gather(grid, 0, 1, 0, 0).unwrap(), [0, 2, 1]);
    }

    #[test]
    fn ray_rounds_after_subtracting_the_origin_and_keeps_last_tie() {
        let t = [65536., 0., 0., 65537., 0., 0., 65536., 0., 1., 0., -1., 0.];
        let outside = 65536. - 0.0001;
        assert_eq!(f(outside), t[0]);
        assert_eq!(ray(&t, [outside, 1., 0.25], [0., -1., 0.]), None);
        let mut world = World::new(2, 1);
        let grid = Arc::make_mut(&mut world.geometry);
        grid.triangles = t.repeat(2);
        grid.indices = vec![0, 1];
        grid.grid.insert(key(16384, 0), (0, 2));
        world.sealed = true;
        for height in [0.5, 1.] {
            let hit = world.simulation_ray([65536., height, 0.25], [0., -1., 0.], false);
            assert_eq!(hit.unwrap().unwrap(), (1, height, [0., -1., 0.]));
        }
    }

    #[test]
    fn box_extrema_preserve_first_corner_signed_zero() {
        let mut b = [0.; 15];
        b[0] = -0.;
        b[6] = -0.;
        assert_eq!(
            bounds(&b).map(f64::to_bits),
            [-0_f64, 0., 0., -0., 0., 0.].map(f64::to_bits)
        );
    }
}

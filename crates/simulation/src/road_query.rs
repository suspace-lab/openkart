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
    #[inline(always)]
    pub(crate) fn simulation_ray(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
        walls: bool,
    ) -> Result<Option<(usize, f64, [f64; 3])>, i32> {
        self.input[..3].copy_from_slice(&origin);
        self.input[3..6].copy_from_slice(&direction);
        self.input[6] = if walls { 1. } else { 0. };
        if !self.sealed || self.batch == 0 {
            return Err(-1);
        }
        let (id, fraction) = self.cast_ray(origin, direction, walls)?;
        self.output[0] = id;
        self.output[1] = fraction;
        Ok(if id < 0. {
            None
        } else {
            let id = id as usize;
            Some((
                id,
                fraction,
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
    fn rounded_rays_match_ordered_product_rounding() {
        let mut seed = 32u32;
        let mut sample = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            f64::from(seed) / 2147483648. - 1.
        };
        let mut hits = 0;
        for _ in 0..8192 {
            let triangle: [f64; 9] = std::array::from_fn(|_| sample());
            let d = std::array::from_fn(|_| f(sample()));
            let origin = std::array::from_fn(|i| {
                (triangle[i] + triangle[i + 3] + triangle[i + 6]) / 3. + sample() * d[i]
            });
            let reference = ray(&triangle, origin, d).map(f64::to_bits);
            hits += usize::from(reference.is_some());
            assert_eq!(
                crate::ray_impl::<true>(&triangle, origin, d).map(f64::to_bits),
                reference
            );
        }
        assert!(hits > 500);
    }

    #[test]
    fn direct_ray_publishes_wire_scratch_and_keeps_errors_atomic() {
        let mut world = World::new(1, 1);
        let grid = Arc::make_mut(&mut world.geometry);
        grid.triangles = vec![0., 0., 0., 1., 0., 0., 0., 0., 1., 1., 0., 0.];
        grid.indices = vec![0];
        grid.grid.insert(key(0, 0), (0, 1));
        let origin = [0.25, 0.5, 0.25];
        let d = [-0., -1.0000000001, 0.];
        assert_eq!(world.simulation_ray(origin, d, true), Err(-1));
        world.sealed = true;
        assert_eq!(world.simulation_ray(origin, d, false), Ok(None));
        assert_eq!(world.output[..2], [-1., f64::INFINITY]);
        let expected = ray(&world.geometry.triangles, origin, d).unwrap();
        assert_eq!(
            world.simulation_ray(origin, d, true),
            Ok(Some((0, expected, [1., 0., 0.])))
        );
        assert_eq!(world.input[3].to_bits(), (-0_f64).to_bits());
        assert_eq!(&world.input[4..7], &[d[1], 0., 1.]);
        assert_eq!(world.simulation_ray(origin, [f64::NAN; 3], true), Err(-2));
        assert_eq!(
            world.simulation_ray(origin, [20000., 0., 0.], true),
            Err(-3)
        );
        assert_eq!(world.output[..2], [0., expected]);
    }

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
    fn reversed_ray_endpoints_keep_grid_order_at_negative_boundaries() {
        let mut world = World::new(2, 1);
        let grid = Arc::make_mut(&mut world.geometry);
        grid.triangles = [-5., 0., 3., -1., 0., 3., -5., 0., 7., 0., 1., 0.].repeat(2);
        grid.indices = vec![1, 0];
        grid.grid.insert(key(-1, -1), (0, 1));
        grid.grid.insert(key(0, 0), (1, 1));
        world.sealed = true;
        for sign in [-1., 1.] {
            let origin = [-4. - sign, 0.5, 4. + sign];
            let direction = [2. * sign, -1., -2. * sign];
            assert_eq!(world.cast_ray(origin, direction, false), Ok((0., 0.5)));
        }
        // Rounding to f32 precedes truncation, even for negative cells.
        assert_eq!(crate::cell(-4. + 1e-8), -1);
        assert_eq!(crate::cell(-4. + 1e-5), 0);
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

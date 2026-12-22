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
    fn minimal_road_publishes_all_index_stats() {
        let mut state = None;
        assert_eq!(World::configure(&mut state, 1, 1), 0);
        let mut world = state.unwrap();
        assert_eq!(world.index_stats(), -1);
        assert_eq!(world.build_index(), 0);
        let output = world.output.as_ptr();
        assert_eq!(world.index_stats(), 0);
        assert_eq!(world.output.as_ptr(), output);
        assert_eq!(world.output[..2], [1., 1.]);
        let stats = world.output[..4].to_vec();
        let mut larger = World::with_geometry(world.geometry.clone(), 2, true);
        assert_eq!(larger.index_stats(), 0);
        assert_eq!(larger.output[..4], stats);
    }

    #[test]
    fn minimal_wheel_batch_publishes_four_hit_positions() {
        let mut world = World::new(1, 4);
        Arc::get_mut(&mut world.geometry).unwrap().triangles =
            vec![-2., 0., -2., 0., 0., 2., 2., 0., -2., 0., 1., 0.];
        assert_eq!(world.build_index(), 0);
        world.input[..16].copy_from_slice(&[
            0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 1., 0., 0.25, 0.5, 1., 0.,
        ]);
        assert_eq!(world.wheel_rays(), 0);
        for (i, hit) in world.output[..20].chunks_exact(5).enumerate() {
            let x = if i % 2 == 0 { 0.25 } else { -0.25 };
            let z = if i < 2 { 0.5 } else { -0.5 };
            assert_eq!(hit, [0., 0.5, x, 0., z]);
        }
    }

    #[test]
    fn diagonal_ray_keeps_last_tie_across_four_cells() {
        // The far half of the square is authored first. Its projected
        // bounds also cover the starting cell, ahead of the shared edge.
        let (lo, hi) = (2.125, 6.125);
        let far = [hi, 0., -lo, hi, 0., -hi, lo, 0., -hi, 0., 1., 0.];
        let near = [lo, 0., -lo, hi, 0., -lo, lo, 0., -hi, 0., 1., 0.];
        let p = [3.875, f(0.5_f64.sqrt()) / 2., -3.875];
        let d = [0.5, -f(0.5_f64.sqrt()), -0.5];
        let fraction = ray(&near, p, d).unwrap();
        assert_eq!(ray(&far, p, d), Some(fraction));
        let mut world = World::new(2, 1);
        Arc::get_mut(&mut world.geometry).unwrap().triangles = [far, near].concat();
        assert_eq!(world.build_index(), 0);
        assert_eq!(world.cast_ray(p, d, false), Ok((1., fraction)));
        assert_eq!(world.query.ids, [0, 1]);
        assert_eq!(world.query.cell(&world.geometry, 0, 0), [0, 1]);
    }

    #[test]
    fn near_collinear_grid_corner_keeps_wheel_and_body_candidates() {
        let t = [-1., 0., 1., -10., 0., -1., f(-1.6), 0., 6., 0., 1., 0.];
        let p = [-4., 0.5, 4.];
        let d = [0., -1., 0.];
        let b = [
            -4.5, 0., 5., 1., 0., 0., 0., 0., 1., 0., 1., 0., 0.5, 1., 0.25,
        ];
        assert_eq!(ray(&t, p, d), Some(0.5));
        assert!(crate::intersects(&t, &b));
        let mut world = World::new(1, 4);
        Arc::get_mut(&mut world.geometry)
            .unwrap()
            .triangles
            .copy_from_slice(&t);
        assert_eq!(world.build_index(), 0);
        let wheel = world.simulation_ray(p, d, false).unwrap();
        let body = world.simulation_normals(&b, &mut [[0.; 3]]).unwrap();
        assert_eq!((wheel, body), (Some((0, 0.5, [0., 1., 0.])), 1));
        // The same cell also contains empty space beyond the edge.
        assert_eq!(world.simulation_ray([-5., 0.5, 5.], d, false), Ok(None));
        let mut outside = b;
        outside[0] -= 1.;
        assert_eq!(world.simulation_normals(&outside, &mut [[0.; 3]]), Ok(0));
    }

    #[test]
    fn large_floor_keeps_every_cell_within_the_build_budget() {
        let mut world = World::new(2, 4);
        Arc::get_mut(&mut world.geometry).unwrap().triangles = vec![
            -2001., 0., 1., -2001., 0., 2001., -1., 0., 1., 0., 1., 0., -1., 0., 1., -2001., 0.,
            2001., -1., 0., 2001., 0., 1., 0.,
        ];
        assert_eq!(world.build_index(), 0);
        assert_eq!(world.index_stats(), 0);
        assert_eq!(world.output[0], 501. * 501.);
        assert_eq!(world.geometry.grid.len(), 250_000);
        assert_eq!(world.geometry.overflow.len(), 1001);
        for (x, z, id) in [
            (-2000.5, 1.5, 0.),
            (-1.5, 2000.5, 1.),
            (-1001., 1001., 1.),
            (-1., 1., 1.),
        ] {
            assert_eq!(
                world.cast_ray([x, 0.5, z], [0., -1., 0.], false),
                Ok((id, 0.5))
            );
        }
        // Straddle the transition into the sorted tail, exactly on the
        // diagonal. Each face must reach the body once, in authored order.
        let b = [
            -8., 0., 8., 1., 0., 0., 0., 0., 1., 0., 1., 0., 0.5, 1., 0.25,
        ];
        assert_eq!(world.simulation_normals(&b, &mut [[0.; 3]; 2]), Ok(2));
        assert_eq!(&world.output[..3], &[2., 0., 1.]);
        assert_eq!(
            world.simulation_ray([4., 0.5, 1.], [0., -1., 0.], false),
            Ok(None)
        );
        let mut huge = World::new(1, 4);
        Arc::get_mut(&mut huge.geometry).unwrap().triangles =
            vec![0., 0., 0., 0., 0., 6000., 6000., 0., 0., 0., 1., 0.];
        assert_eq!(huge.build_index(), -3);
        assert!(!huge.sealed);
    }

    #[test]
    fn sealed_vertex_uses_the_same_rounding_as_the_ray_cell() {
        // A wire coordinate just inside a grid line rounds onto that line.
        // Keep the original f64 vertex for the actual intersection.
        for x in [-4. + 1e-8, -4. + 1e-5] {
            let t = [x, 0., 1., x, 0., 2., x + 1., 0., 1., 0., 1., 0.];
            let mut world = World::new(1, 4);
            Arc::get_mut(&mut world.geometry)
                .unwrap()
                .triangles
                .copy_from_slice(&t);
            assert_eq!(world.build_index(), 0);
            let p = [x, 0.5, 1.25];
            let d = [0., -1., 0.];
            assert_eq!(ray(&t, p, d), Some(0.5));
            assert_eq!(world.cast_ray(p, d, false), Ok((0., 0.5)));
            assert_eq!(world.cast_ray([-4., 0.5, 1.25], d, false).unwrap().0, -1.);
        }
    }

    #[test]
    fn sealed_cells_cover_both_axes_and_their_boundary_vertices() {
        // A small face wholly inside each quadrant, then a face touching
        // the exact four-metre boundary from either side. Test the built
        // index against the narrow phase, without seeding any buckets.
        for x in [-9., -8., -5., -4., -2., 0., 2., 4.] {
            for z in [-5., -4., -2., 0., 2., 4., 5., 8.] {
                let t = [x, 0., z, x, 0., z + 1., x + 1., 0., z, 0., 1., 0.];
                let mut world = World::new(2, 4);
                Arc::get_mut(&mut world.geometry).unwrap().triangles = t.repeat(2);
                assert_eq!(world.build_index(), 0);
                for (dx, dz) in [(0.25, 0.25), (0., 0.), (1., 0.), (0., 1.)] {
                    let p = [x + dx, 0.5, z + dz];
                    let d = [0., -1., 0.];
                    assert_eq!(ray(&t, p, d), Some(0.5));
                    assert_eq!(world.cast_ray(p, d, false), Ok((1., 0.5)), "{p:?}");
                    let b = [
                        p[0], 0., p[2], 1., 0., 0., 0., 0., 1., 0., 1., 0., 0.05, 0.05, 0.05,
                    ];
                    assert!(crate::intersects(&t, &b));
                    assert_eq!(
                        world.simulation_normals(&b, &mut [[0.; 3]; 2]),
                        Ok(2),
                        "{p:?}"
                    );
                    assert_eq!(&world.output[..3], &[2., 0., 1.]);
                }
            }
        }
    }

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

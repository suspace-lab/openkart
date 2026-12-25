//! Road, obstacle and route queries for scenario driving and item placement.
use super::{axis, f, Driver, Result, V};
use openkart_simulation::app_runtime as core;

pub(crate) struct Environment<'a, K: core::Kernel> {
    pub kernel: K,
    pub moving: &'a [u32],
    pub obstacles: &'a [u32],
    pub surfaces: &'a [String],
}
pub(crate) struct Hit<'a> {
    pub normal: V,
    pub surface: &'a str,
    pub fraction: f64,
}
impl<'a, K: core::Kernel> Environment<'a, K> {
    pub(crate) fn route_state(&mut self, actor: u32) -> Result<[f64; 9]> {
        self.kernel.route(|r| r.state(actor))
    }
    pub(crate) fn route_relocate(&mut self, actor: u32) -> Result<[f64; 9]> {
        self.kernel.route(|r| r.relocate(actor))
    }
    pub(crate) fn route_section(&mut self, section: u32) -> Result<usize> {
        self.kernel.route(|r| r.section_surface(section))
    }
    pub(crate) fn route_begin(
        &mut self,
        actor: u32,
        previous: [f64; 3],
        current: [f64; 3],
    ) -> Result<core::route::RouteJob> {
        self.kernel
            .route(|r| r.begin_segment(actor, previous, current))
    }
    pub(crate) fn route_step(
        &mut self,
        job: core::route::RouteJob,
    ) -> Result<core::route::RouteStep> {
        self.kernel.route(|r| r.step(job))
    }
    pub(crate) fn route_cancel(&mut self, job: core::route::RouteJob) -> Result<()> {
        self.kernel.route(|r| {
            r.cancel(job);
            Ok(())
        })
    }
    pub(crate) fn route_sample(
        &mut self,
        actor: u32,
        distance: f64,
        status: u32,
    ) -> Result<Option<[f64; 9]>> {
        self.kernel
            .route(|r| r.sample_ahead(actor, distance, status))
    }
    pub(super) fn ground(&mut self, position: V) -> Result<V> {
        let (origin, direction) = Self::vertical_ray(position, 5., -10.);
        Ok(self
            .road_ray(origin, direction)?
            .map_or(V::default(), |hit| hit.normal))
    }
    pub fn validate_bindings(&mut self) -> Result<()> {
        self.kernel
            .physics(|p| p.validate_road_bindings(self.surfaces, self.moving))
    }
    fn project_hit(&mut self, hit: core::physics::RayHit, moving: bool) -> Result<Hit<'a>> {
        let road = if moving {
            self.kernel
                .physics(|p| p.moving_road_descriptor(hit.triangle))?
        } else {
            hit.road
        };
        let surface = self
            .surfaces
            .get(road)
            .map(String::as_str)
            .ok_or("Native AI road surface binding missing")?;
        Ok(Hit {
            normal: V::read(&hit.normal).ai(),
            surface,
            fraction: hit.fraction,
        })
    }
    fn static_ray(&mut self, origin: V, direction: V) -> Result<Option<Hit<'a>>> {
        self.kernel
            .static_ray(origin.values(), direction.values())?
            .map(|hit| self.project_hit(hit, false))
            .transpose()
    }
    fn dynamic_ray(&mut self, id: u32, origin: V, direction: V) -> Result<Option<Hit<'a>>> {
        self.kernel
            .dynamic_ray(id, origin.values(), direction.values())?
            .map(|hit| self.project_hit(hit, self.moving.contains(&id)))
            .transpose()
    }

    fn vertical_ray(position: V, height: f64, depth: f64) -> (V, V) {
        // Add in AI coordinates first to keep the original f32 rounding.
        (
            position.add(V::new(0., 0., height)).course(),
            V::new(0., 0., depth).course(),
        )
    }

    pub(crate) fn driving_ray(
        &mut self,
        position: V,
        height: f64,
        depth: f64,
    ) -> Result<Option<Hit<'a>>> {
        let (origin, direction) = Self::vertical_ray(position, height, depth);
        self.course_ray(origin, direction)
    }

    // Obstacles must be strictly closer than the selected road.
    pub(crate) fn course_ray(&mut self, origin: V, direction: V) -> Result<Option<Hit<'a>>> {
        let mut selected = self.road_ray(origin, direction)?;
        for id in self.obstacles {
            if let Some(hit) = self.dynamic_ray(*id, origin, direction)? {
                if selected.as_ref().is_none_or(|s| hit.fraction < s.fraction) {
                    selected = Some(hit);
                }
            }
        }
        Ok(selected)
    }

    // Ground items and mines prefer any moving road, ignoring obstacles.
    pub(crate) fn item_road_ray(&mut self, position: V, depth: f64) -> Result<Option<Hit<'a>>> {
        let (origin, direction) = Self::vertical_ray(position, 0., depth);
        self.road_ray(origin, direction)
    }

    // A hit on any moving road excludes the static mesh, even if it is nearer.
    pub(crate) fn road_ray(&mut self, origin: V, direction: V) -> Result<Option<Hit<'a>>> {
        let mut selected: Option<Hit<'a>> = None;
        for id in self.moving {
            if let Some(hit) = self.dynamic_ray(*id, origin, direction)? {
                if selected.as_ref().is_none_or(|s| hit.fraction <= s.fraction) {
                    selected = Some(hit);
                }
            }
        }
        match selected {
            Some(hit) => Ok(Some(hit)),
            None => self.static_ray(origin, direction),
        }
    }
    fn box_values(driver: &Driver, position: V, matrix: &[f64; 9]) -> [f64; 15] {
        let center = position.add(axis(matrix, 2)).course();
        let mut out = [0.; 15];
        out[..3].copy_from_slice(&center.values());
        for i in 0..3 {
            out[3 + i * 3..6 + i * 3].copy_from_slice(&axis(matrix, i).course().values());
        }
        out[12..15].copy_from_slice(&[f(driver.half_width), f(driver.half_length * 2.), 0.5]);
        out
    }
    fn dynamic_contacts(&mut self, id: u32, box_values: &[f64; 15]) -> Result<Vec<(V, V)>> {
        Ok(self
            .kernel
            .dynamic_contacts(id, box_values)?
            .into_iter()
            .map(|contact| {
                (
                    V::read(&contact.normal).ai(),
                    V::read(&contact.velocity).ai(),
                )
            })
            .collect())
    }
    pub fn contacts(
        &mut self,
        driver: &Driver,
        position: V,
        matrix: &[f64; 9],
    ) -> Result<(Vec<V>, Vec<(V, V)>)> {
        let query = Self::box_values(driver, position, matrix);
        let mut roads = vec![];
        for id in self.moving {
            roads.extend(self.dynamic_contacts(*id, &query)?.into_iter().map(|c| c.0));
        }
        roads.extend(
            self.kernel
                .static_contacts(&query)?
                .into_iter()
                .map(|normal| V::read(&normal).ai()),
        );
        let mut obstacles = vec![];
        for id in &driver.obstacles {
            obstacles.extend(self.dynamic_contacts(*id, &query)?);
        }
        Ok((roads, obstacles))
    }
}
#[cfg(test)]
mod road_binding_tests {
    use super::*;
    use bevy_ecs::{system::SystemState, world::World};
    fn assert_hits<K: core::Kernel>(kernel: K) {
        let surfaces = vec![String::new(), "JM000".into(), "DJ000".into()];
        let mut env = Environment {
            kernel,
            moving: &[0],
            obstacles: &[1],
            surfaces: &surfaces,
        };
        env.validate_bindings().unwrap();
        let origin = V::new(0., 1., 0.);
        let direction = V::new(0., -2., 0.);
        let stationary = env.static_ray(origin, direction).unwrap().unwrap();
        assert_eq!(stationary.surface, "JM000");
        assert_eq!(stationary.fraction, 0.5);
        let moving = env.dynamic_ray(0, origin, direction).unwrap().unwrap();
        assert_eq!(moving.surface, "DJ000");
        assert_eq!(moving.fraction, 0.25);
        assert_eq!(
            env.item_road_ray(origin.ai(), direction.y)
                .unwrap()
                .unwrap()
                .surface,
            "DJ000"
        );
        let obstacle = env.course_ray(origin, direction).unwrap().unwrap();
        assert_eq!(obstacle.surface, "");
        assert_eq!(obstacle.fraction, 0.125);
    }
    fn road_world(moving_height: f64, obstacle_height: f64) -> World {
        let mut world = World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(core::batch(&[1], &[1., 4.]).unwrap(), vec![0.]);
            core::buffer(
                0,
                0,
                0,
                0,
                12,
                Some(&[-100., 0., -100., 0., 0., 100., 100., 0., -100., 0., 1., 0.]),
            )
            .unwrap();
            assert_eq!(core::batch(&[43], &[]).unwrap(), vec![0.]);
            assert_eq!(core::batch(&[46], &[2., 3., 0.]).unwrap(), vec![0.]);
            core::buffer(2, 1, 0, 0, 8, Some(&[1., 0., 1., 0., 2., 0., 1., 0.])).unwrap();
            core::buffer(2, 0, 0, 40, 1, Some(&[1.])).unwrap();
            core::buffer(7, 0, 0, 0, 2, Some(&[1., 1.])).unwrap();
            assert_eq!(core::batch(&[6], &[2.]).unwrap(), vec![0.]);
            for (id, height) in [(0, moving_height), (1, obstacle_height)] {
                core::buffer(
                    5,
                    1,
                    id,
                    0,
                    18,
                    Some(&[
                        -100., height, -100., 0., height, 100., 100., height, -100., 0., 1., 0.,
                        0., 0., 0., 0., 0., 0.,
                    ]),
                )
                .unwrap();
            }
        });
        world
    }

    #[test]
    fn obstacle_only_competes_against_the_selected_road() {
        let mut world = road_world(-1., -0.5);
        core::with_kernel(&mut world, |kernel| {
            let surfaces = vec![String::new(), "JM000".into(), "DJ000".into()];
            let mut env = Environment {
                kernel,
                moving: &[0],
                obstacles: &[1],
                surfaces: &surfaces,
            };
            let origin = V::new(0., 1., 0.);
            let direction = V::new(0., -4., 0.);
            assert_eq!(env.road_ray(origin, direction)?.unwrap().fraction, 0.5);
            assert_eq!(env.course_ray(origin, direction)?.unwrap().fraction, 0.375);
            env.moving = &[];
            assert_eq!(env.course_ray(origin, direction)?.unwrap().fraction, 0.25);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn equal_hits_favor_moving_road_over_static_road_and_obstacle() {
        let mut world = road_world(0., 0.);
        core::with_kernel(&mut world, |kernel| {
            let surfaces = vec![String::new(), "JM000".into(), "DJ000".into()];
            let mut env = Environment {
                kernel,
                moving: &[0],
                obstacles: &[1],
                surfaces: &surfaces,
            };
            let origin = V::new(0., 1., 0.);
            let direction = V::new(0., -2., 0.);
            let hit = env.course_ray(origin, direction)?.unwrap();
            assert_eq!(hit.surface, "DJ000");
            assert_eq!(hit.fraction, 0.5);
            env.moving = &[];
            assert_eq!(env.course_ray(origin, direction)?.unwrap().surface, "JM000");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn kernel_preserves_static_moving_and_obstacle_surface_identity() {
        let mut world = road_world(0.5, 0.75);
        let mut params = SystemState::<core::KernelParams>::new(&mut world);
        let mut kernel = params.get_mut(&mut world);
        assert_hits(&mut kernel);
        let empty: Vec<String> = vec![];
        let mut unbound = Environment {
            kernel,
            moving: &[],
            obstacles: &[],
            surfaces: &empty,
        };
        assert!(unbound.validate_bindings().is_err());
        assert!(matches!(
            unbound.static_ray(V::new(0., 1., 0.), V::new(0., -2., 0.)),
            Err("Native AI road surface binding missing")
        ));
    }
}

//! Collision-only owners for the synchronous simulation. Geometry arrives in
//! world coordinates and runs through the same ray and contact kernels as ECS.
use super::{Dynamic, V};

pub(crate) struct CollisionTriangle {
    pub vertices: [V; 3],
    pub normal: V,
    pub velocity: V,
    pub velocity_factor: f64,
    pub press_mode: u8,
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum CollisionOwner {
    MovingRoad,
    Obstacles,
}

#[derive(Clone, Default)]
pub(crate) struct OwnedCollision {
    moving_road: Dynamic,
    obstacles: Dynamic,
}

impl OwnedCollision {
    pub(crate) fn new(
        moving_road: impl ExactSizeIterator<Item = CollisionTriangle>,
        obstacles: impl ExactSizeIterator<Item = CollisionTriangle>,
    ) -> Self {
        Self {
            moving_road: rows(moving_road),
            obstacles: rows(obstacles),
        }
    }

    pub(crate) fn count(&self, owner: CollisionOwner) -> usize {
        match owner {
            CollisionOwner::MovingRoad => self.moving_road.active,
            CollisionOwner::Obstacles => self.obstacles.active,
        }
    }

    pub(crate) fn ray(
        &mut self,
        handle: u32,
        origin: V,
        direction: V,
        walls: bool,
        latest_tie: bool,
    ) -> Result<Option<(usize, f64, V, V)>, i32> {
        Ok(self
            .geometry(handle)?
            .simulation_ray(origin, direction, walls, latest_tie))
    }

    pub(crate) fn normals(
        &mut self,
        handle: u32,
        query: &[f64],
        output: &mut [V],
    ) -> Result<usize, i32> {
        self.geometry(handle)?.normals(query, output)
    }

    pub(crate) fn contact_records(
        &mut self,
        handle: u32,
        query: &[f64],
        output: &mut [[f64; 8]],
    ) -> Result<usize, i32> {
        self.geometry(handle)?.contact_records(query, output)
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        [&self.moving_road, &self.obstacles]
            .into_iter()
            .map(|row| {
                (row.geometry.capacity() + row.properties.capacity()) * size_of::<f64>()
                    + row.ids.capacity() * size_of::<u32>()
            })
            .sum()
    }

    fn geometry(&mut self, handle: u32) -> Result<&mut Dynamic, i32> {
        if handle == CollisionOwner::MovingRoad as u32 {
            Ok(&mut self.moving_road)
        } else if handle == CollisionOwner::Obstacles as u32 {
            Ok(&mut self.obstacles)
        } else {
            Err(-21)
        }
    }

    #[cfg(test)]
    pub(crate) fn install_legacy_test(&self) {
        use super::{dynamic_configure, with_dynamic, DYNAMIC};
        DYNAMIC.with(|arena| {
            arena.borrow_mut().capacities[..2]
                .copy_from_slice(&[self.moving_road.active as u32, self.obstacles.active as u32]);
        });
        assert_eq!(dynamic_configure(2), 0);
        for (handle, owner) in [(0, &self.moving_road), (1, &self.obstacles)] {
            assert!(with_dynamic(handle, false, |target| {
                target.geometry.copy_from_slice(&owner.geometry);
                target.properties.copy_from_slice(&owner.properties);
                true
            }));
        }
    }

    #[cfg(test)]
    pub(crate) fn test_used_obstacles(&self) -> bool {
        self.obstacles.count > 0
    }

    #[cfg(test)]
    pub(crate) fn append_test_bits(&self, out: &mut Vec<u64>) {
        for row in [&self.moving_road, &self.obstacles] {
            out.extend(
                row.geometry
                    .iter()
                    .chain(&row.properties)
                    .map(|v| v.to_bits()),
            );
            out.push(row.count as u64);
            out.extend(row.ids.iter().copied().map(u64::from));
        }
    }
}

fn rows(triangles: impl ExactSizeIterator<Item = CollisionTriangle>) -> Dynamic {
    let count = triangles.len();
    let mut row = Dynamic {
        geometry: Vec::with_capacity(count * 18),
        properties: Vec::with_capacity(count * 2),
        ids: vec![0; count],
        active: count,
        ..Dynamic::default()
    };
    for triangle in triangles {
        row.geometry.extend(triangle.vertices.into_iter().flatten());
        row.geometry.extend(triangle.normal);
        row.geometry.extend(triangle.velocity);
        row.geometry.extend([0.; 3]);
        row.properties
            .extend([triangle.velocity_factor, triangle.press_mode as f64]);
    }
    row
}

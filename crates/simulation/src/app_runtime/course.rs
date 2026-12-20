//! Share immutable course tables between independently bootstrapped worlds.
//! Mutable query caches, route jobs and actor state always stay local.
use super::{route_storage, Owner, RoadColumns, TrackColumns, World};
use crate::{track::Geometry, RoadGeometry};
use std::sync::Arc;

#[derive(Default)]
pub struct SharedCourse {
    road: Option<Arc<RoadGeometry>>,
    route: Option<Arc<Geometry>>,
}

fn identical(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

impl SharedCourse {
    /// Only reuse bit-identical tables. A different course, even one differing
    /// by a signed zero, keeps its original allocation. Writes use Arc::make_mut.
    pub fn share(&mut self, world: &mut World) {
        if let Some(entity) = world
            .get_resource::<Owner<RoadColumns>>()
            .map(|o| o.entity())
        {
            if let Some(mut columns) = world.get_mut::<RoadColumns>(entity) {
                if let Some(road) = columns
                    .state
                    .as_deref_mut()
                    .and_then(Option::as_mut)
                    .filter(|r| r.sealed)
                {
                    let g = &mut road.geometry;
                    let cached = self.road.get_or_insert_with(|| g.clone());
                    if !Arc::ptr_eq(cached, g)
                        && identical(&cached.triangles, &g.triangles)
                        && identical(&cached.centers, &g.centers)
                        && cached.indices == g.indices
                        && cached.grid == g.grid
                    {
                        g.clone_from(cached);
                    }
                }
            }
        }
        if let Some(entity) = route_storage::Owner::entity(world) {
            if let Some(mut columns) = world.get_mut::<TrackColumns>(entity) {
                if let Some(route) = columns.state.as_deref_mut() {
                    let g = &mut route.geometry;
                    let cached = self.route.get_or_insert_with(|| g.clone());
                    if !Arc::ptr_eq(cached, g)
                        && identical(&cached.sections, &g.sections)
                        && identical(&cached.frames, &g.frames)
                        && identical(&cached.prefixes, &g.prefixes)
                        && identical(&cached.gates, &g.gates)
                        && cached.edges == g.edges
                        && cached.prefix_ready == g.prefix_ready
                    {
                        g.clone_from(cached);
                    }
                }
            }
        }
    }
}

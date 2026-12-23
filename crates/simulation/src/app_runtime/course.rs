//! Share immutable course tables between independently bootstrapped worlds.
//! Mutable query caches, route jobs and actor state always stay local.
use super::{route_storage, Owner, RoadColumns, StepColumns, TrackColumns, World};
use crate::{track::Geometry, RoadGeometry};
use std::sync::Arc;

/// A grid may upload the same road to multiple independent worlds. Reuse
/// only a successful seal of the exact same (including signed zero) vertices.
/// All query buffers, mutable actors and descriptor checks remain per world.
#[derive(bevy_ecs::prelude::Resource, Clone, Default)]
pub struct SharedRoad(Arc<std::sync::OnceLock<Arc<RoadGeometry>>>);

impl SharedRoad {
    pub(super) fn seal(&self, road: &mut crate::World) -> i32 {
        if let Some(sealed) = self.0.get() {
            if !road.sealed && identical(&sealed.triangles, &road.geometry.triangles) {
                road.geometry.clone_from(sealed);
                road.sealed = true;
                return 0;
            }
        }
        let status = road.build_index();
        if status == 0 {
            self.0.get_or_init(|| road.geometry.clone());
        }
        status
    }
}

#[derive(Default)]
pub struct SharedCourse {
    road: Option<Arc<RoadGeometry>>,
    route: Option<Arc<Geometry>>,
    triangles: Option<Arc<Vec<f64>>>,
    roads: Option<Arc<Vec<f64>>>,
}

fn identical(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn share_words(slot: &mut Option<Arc<Vec<f64>>>, words: &mut Arc<Vec<f64>>) {
    let cached = slot.get_or_insert_with(|| words.clone());
    if !Arc::ptr_eq(cached, words) && identical(cached, words) {
        words.clone_from(cached);
    }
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
        // These are the static surface descriptors. Moving surfaces and
        // contact scratch belong to the vehicle and stay independent.
        if let Some(entity) = world
            .get_resource::<Owner<StepColumns>>()
            .map(|o| o.entity())
        {
            if let Some(mut columns) = world.get_mut::<StepColumns>(entity) {
                if let Some(step) = columns.state.as_deref_mut() {
                    share_words(&mut self.triangles, &mut step.triangles);
                    share_words(&mut self.roads, &mut step.roads);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_seal_requires_an_identical_successful_upload() {
        let grid = SharedRoad::default();
        let road = |x| {
            let mut road = crate::World::new(1, 1);
            Arc::make_mut(&mut road.geometry).triangles[0] = x;
            road
        };
        assert_eq!(grid.seal(&mut road(f64::NAN)), -2);
        let mut primary = road(0.);
        assert_eq!(grid.seal(&mut primary), 0);
        assert_eq!(grid.seal(&mut primary), -1);
        let mut peer = road(0.);
        assert_eq!(grid.seal(&mut peer), 0);
        assert!(Arc::ptr_eq(&primary.geometry, &peer.geometry));
        let mut changed = road(-0.);
        assert_eq!(grid.seal(&mut changed), 0);
        assert!(!Arc::ptr_eq(&primary.geometry, &changed.geometry));
        assert_eq!(grid.seal(&mut road(f64::INFINITY)), -2);
    }

    #[test]
    fn shared_descriptors_preserve_bits_and_detach_on_write() {
        let mut slot = None;
        let mut first = Arc::new(vec![1., -0.]);
        let mut second = Arc::new(vec![1., -0.]);
        let mut different = Arc::new(vec![1., 0.]);
        share_words(&mut slot, &mut first);
        share_words(&mut slot, &mut second);
        share_words(&mut slot, &mut different);
        assert!(Arc::ptr_eq(&first, &second));
        assert!(!Arc::ptr_eq(&first, &different));
        Arc::make_mut(&mut second)[0] = 2.;
        assert_eq!(first[0], 1.);
        assert_eq!(different[1].to_bits(), 0_f64.to_bits());
    }
}

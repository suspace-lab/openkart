//! Exercise the competition rules without loading assets or running a renderer.
use super::test_fixtures::*;
use super::*;

mod area_effects;
mod defense;
mod inventory;
mod lightning;
mod projectiles;
mod protection;
mod rockets;
mod slot_lock;
mod story_npc;
mod traps;

// The synthetic vectors use the X axis, unchanged by the course transform.
struct FixedSite(Point);

impl ItemCourse for FixedSite {
    fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
        Ok(self.0)
    }
    fn traps(
        &mut self,
        _: usize,
        _: &Racer,
        _: Item,
    ) -> Result<Option<Vec<TrapSite>>, &'static str> {
        Ok(Some(vec![TrapSite {
            point: self.0,
            normal: [0., 0., 1.],
            launch: None,
            fixed: None,
        }]))
    }
}

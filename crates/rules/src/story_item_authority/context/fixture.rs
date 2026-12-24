use super::*;
use crate::{race_items::geometry, scenario_ai::ScenarioFleet};
use bevy_ecs::world::World;
use serde_json::Value;

#[derive(Default)]
pub(in super::super) struct TestContext {
    pub world: World,
    pub scenario: Option<ScenarioFleet>,
}

impl TestContext {
    pub fn scenario_command(&mut self, command: &Value) -> Result<Value, String> {
        let fleet = self
            .scenario
            .as_mut()
            .ok_or("Missing scenario test fleet")?;
        core::in_world(&mut self.world, || fleet.command(command)).map_err(str::to_owned)
    }
}

impl ModeBuffer for TestContext {
    fn buffer(
        &mut self,
        d: u32,
        k: u32,
        id: u32,
        o: usize,
        n: usize,
        v: Option<&[f64]>,
    ) -> core::Result<Vec<f64>> {
        core::in_world(&mut self.world, || core::buffer(d, k, id, o, n, v))
    }
}

impl ItemContext for TestContext {
    fn rule_phase(&self, _id: u32) -> Result<u32, String> {
        Err("Unbound test race rule".into())
    }
    fn license_target_flags(&self, _id: u32, _index: usize) -> Result<Option<TargetFlags>, String> {
        Err("Unbound test license targets".into())
    }
    fn license_target_observation(
        &mut self,
        _id: u32,
        _index: usize,
    ) -> Result<TargetObservation, String> {
        Err("Unbound test license targets".into())
    }
    fn strike_license_target(&mut self, _id: u32, _index: usize) -> Result<(), String> {
        Err("Unbound test license targets".into())
    }
    fn scenario_observation(&mut self, _id: u32) -> Result<Vec<ScenarioObservation>, String> {
        let fleet = self
            .scenario
            .as_mut()
            .ok_or("Missing scenario test fleet")?;
        core::in_world(&mut self.world, || fleet.observe()).map_err(str::to_owned)
    }
    fn scenario_items<T>(
        &mut self,
        _id: u32,
        run: impl FnOnce(&mut dyn ScenarioItems) -> core::Result<T>,
    ) -> Result<T, String> {
        let fleet = self
            .scenario
            .as_mut()
            .ok_or("Missing scenario test fleet")?;
        core::in_world(&mut self.world, || fleet.with_items(run)).map_err(str::to_owned)
    }
    fn item_driver_state(&mut self, _session: u32, _race: u32) -> Result<(bool, [f64; 3]), String> {
        Err("Unbound test driver".into())
    }
    fn item_route(&mut self, actor: u32) -> core::Result<[f64; 3]> {
        core::in_world(&mut self.world, || {
            geometry::route(&mut core::LegacyKernel, actor)
        })
    }
    fn item_stage_route(&mut self, start: [f64; 3], distance: f64) -> core::Result<[f64; 3]> {
        core::in_world(&mut self.world, || {
            geometry::stage_route(&mut core::LegacyKernel, start, distance)
        })
    }
    fn item_cloud_position(&mut self, actor: u32, distance: f64) -> core::Result<Option<[f64; 3]>> {
        core::in_world(&mut self.world, || {
            geometry::cloud_position(&mut core::LegacyKernel, actor, distance)
        })
    }
    fn item_map_position(&mut self, scene: u32, node: u32) -> Option<[f64; 3]> {
        core::in_world(&mut self.world, || core::scene_client_matrix(scene, node))
            .map(|matrix| [matrix[12], matrix[13], matrix[14]])
    }
}

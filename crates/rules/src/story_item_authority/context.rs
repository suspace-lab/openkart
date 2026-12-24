//! Observations and commands loaned by the runtime for one item-rule step.
use crate::lesson::{TargetFlags, TargetObservation};
use crate::lifecycle_rules::ModeBuffer;
use crate::scenario_ai::{ScenarioItems, ScenarioObservation};
use openkart_simulation::app_runtime as core;

pub trait ItemContext: ModeBuffer {
    fn rule_phase(&self, id: u32) -> Result<u32, String>;
    fn license_target_flags(&self, id: u32, index: usize) -> Result<Option<TargetFlags>, String>;
    fn license_target_observation(
        &mut self,
        id: u32,
        index: usize,
    ) -> Result<TargetObservation, String>;
    fn strike_license_target(&mut self, id: u32, index: usize) -> Result<(), String>;
    fn scenario_observation(&mut self, id: u32) -> Result<Vec<ScenarioObservation>, String>;
    fn scenario_items<T>(
        &mut self,
        id: u32,
        run: impl FnOnce(&mut dyn ScenarioItems) -> core::Result<T>,
    ) -> Result<T, String>;
    fn item_driver_state(&mut self, session: u32, race: u32) -> Result<(bool, [f64; 3]), String>;
    fn item_route(&mut self, actor: u32) -> core::Result<[f64; 3]>;
    fn item_stage_route(&mut self, start: [f64; 3], distance: f64) -> core::Result<[f64; 3]>;
    fn item_cloud_position(&mut self, actor: u32, distance: f64) -> core::Result<Option<[f64; 3]>>;
    fn item_map_position(&mut self, scene: u32, node: u32) -> Option<[f64; 3]>;
}

#[cfg(test)]
mod fixture;
#[cfg(test)]
pub(super) use fixture::TestContext;

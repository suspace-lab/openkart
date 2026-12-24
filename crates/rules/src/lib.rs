//! CPU race rules. The runtime owns scheduling, platform services and render resources.

/// Milliseconds per committed race step.
pub const TICK_MS: u32 = 16;

pub mod ability;
pub mod ai;
pub mod dead_racing;
pub mod flag_race;
pub mod ghost_pose;
pub mod input_edge;
pub mod item_presentation;
#[cfg(test)]
mod item_vectors;
pub mod json_number;
pub mod lesson;
pub mod lifecycle_rules;
pub mod magnet;
pub mod race_items;
pub mod race_lifecycle;
pub mod scenario_ai;
pub mod special_slot;
pub mod story_item_authority;
pub mod warp;
pub mod wire;

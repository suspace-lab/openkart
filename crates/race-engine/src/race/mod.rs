pub(crate) use openkart_rules::ai;
pub(crate) mod audio;
#[cfg(any(test, feature = "diagnostics"))]
pub(crate) mod automation;
pub(crate) mod camera;
#[cfg(feature = "desktop")]
pub(crate) mod camera_frame;
pub(crate) mod coordinator;
pub(crate) mod frame;
#[cfg(feature = "desktop")]
pub(crate) mod fx;
pub(crate) mod input;
pub(crate) use openkart_rules::item_presentation;
pub(crate) mod license_arrow;
pub(crate) mod license_coins;
pub(crate) mod license_targets;
pub(crate) mod lifecycle;
pub(crate) mod lifecycle_rules;
pub(crate) mod mode_physics;
pub(crate) mod modes;
pub(crate) mod multiplayer;
pub(crate) mod physics_observation;
#[cfg(feature = "desktop")]
pub(crate) mod practice_view;
pub(crate) mod process_fx;
pub(crate) use openkart_race_core::protocol;
pub(crate) mod recording;
#[cfg(feature = "desktop")]
pub(crate) mod sample;
#[cfg(test)]
#[cfg(feature = "desktop")]
mod sample_participant_tests;
pub(crate) use openkart_rules::scenario_ai;
pub(crate) mod slipstream;
pub(crate) mod spatial_audio;
pub(crate) use openkart_rules::story_item_authority;
pub(crate) mod transfer;

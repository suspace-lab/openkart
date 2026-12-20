//! Thin shared host abstraction over `crates/renderer`'s real simulation,
//! race lifecycle orchestrator, driving camera, world scene, and HUD subsystems.
pub(crate) mod audio;
pub(crate) mod bootstrap;
pub(crate) mod cosmetics;
pub(crate) mod engine;
#[cfg(test)]
#[path = "tests/equipment_sweep/mod.rs"]
mod equipment_sweep;
#[cfg(test)]
#[path = "tests/track_sweep/mod.rs"]
mod track_sweep;
pub mod ghost;
pub mod tuning;
pub(crate) mod hud;
pub(crate) mod map_items;
pub(crate) mod race_equipment;
mod race_pet;
pub(crate) mod session;
pub(crate) mod textures;
pub(crate) mod world;

pub use audio::{
    AudioAssetPaths, AudioDirector, AudioEngine, AudioEvent, AudioFrame, AudioStatus,
    RoadSoundConfig, TrackAudioMetadata,
};
pub use bootstrap::BootstrappedRace;
pub use engine::RaceEngine;
pub use session::{
    action, FrameObservation, FrameRevision, InputEdge, NativeSession, TimedInputEdge,
};
pub use world::{VideoSettings, WorldScene};

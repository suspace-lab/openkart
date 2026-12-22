//! Thin shared host abstraction over `crates/race-engine`'s real simulation,
//! race lifecycle orchestrator, driving camera, world scene, and HUD subsystems.
mod audio_frame;
pub use audio_frame::AudioFrame;
#[cfg(feature = "desktop")]
pub(crate) mod audio;
pub(crate) mod bootstrap;
pub(crate) mod cosmetics;
pub(crate) mod engine;
#[cfg(all(test, feature = "desktop"))]
#[path = "tests/equipment_sweep/mod.rs"]
mod equipment_sweep;
pub mod ghost;
#[cfg(feature = "desktop")]
pub(crate) mod hud;
#[cfg(feature = "desktop")]
mod item_outline;
pub(crate) mod map_items;
pub(crate) mod race_equipment;
#[cfg(feature = "desktop")]
mod race_pet;
pub(crate) mod session;
pub(crate) mod textures;
#[cfg(all(test, feature = "desktop"))]
#[path = "tests/track_sweep/mod.rs"]
mod track_sweep;
pub mod tuning;
#[cfg(feature = "desktop")]
pub(crate) mod world;

#[cfg(feature = "desktop")]
pub use audio::{
    AudioAssetPaths, AudioDirector, AudioEngine, AudioEvent, AudioStatus, RoadSoundConfig,
    TrackAudioMetadata,
};
pub use bootstrap::BootstrappedRace;
pub use engine::RaceEngine;
pub use session::{
    action, inputs, FrameObservation, FrameRevision, InputEdge, NativeSession, TimedInputEdge,
};
#[cfg(feature = "desktop")]
pub use world::{VideoSettings, WorldScene};

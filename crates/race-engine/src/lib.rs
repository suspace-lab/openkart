// Both configurations share internal types. Their display-only methods and
// fields are checked for unused code by the full desktop build.
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]
//! Host-driven Bevy renderer; scoped Main World views and resident GPU assets.
mod actor;
#[cfg(all(feature = "desktop", feature = "test-fixtures"))]
pub use actor::animation::finish_test_fixture;
use actor::camera as actor_camera;
mod asset;
#[cfg(feature = "desktop")]
mod camera_owner;
#[cfg(feature = "desktop")]
pub mod content;
#[cfg(feature = "desktop")]
pub use camera_owner::inset::{InsetCamera, InsetPose, InsetShot};
#[cfg(feature = "desktop")]
pub use world_scene::view_prepare::DriverCamera;
mod canonical_zlib;
#[cfg(feature = "desktop")]
pub mod cold_runtime;
mod collision_queries;
#[cfg(feature = "perf-timing")]
pub mod perf_timing;
#[cfg(feature = "desktop")]
pub use gpu::publication::journal;
#[cfg(all(target_arch = "wasm32", feature = "browser-host"))]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod desktop_api;
#[cfg(feature = "desktop")]
pub use desktop_api::{display_camera, GridOpponent, ReplayDriver};
#[cfg(not(target_arch = "wasm32"))]
#[cfg(all(feature = "desktop", feature = "test-fixtures"))]
pub use desktop_api::{driver_assembly_snapshot, driver_vehicle_snapshot};
pub use desktop_api::{
    DriverActorOptions, DriverCoating, DriverDecoration, DriverDecorationScene,
    DriverDecorationSlot, DriverLinkedCharacter, DriverPetModel, DriverPets, HeadlessRaceHost,
    KartMotion, RiderPose, RolloutCheckpoint, RolloutFrame, SharedCourse, SharedRoad,
};
#[cfg(not(target_arch = "wasm32"))]
pub use race_lifecycle::orchestrator::grid::{
    ContactEvent, GateEvent, GridCheckpoint, GridVehicle, StaticGrid,
};
pub use race_lifecycle::GRID_COUNTDOWN_MS;
#[cfg(feature = "diagnostics")]
mod diagnostics;
mod ecs_ownership;
mod engine_frame;
mod engine_schedule;
#[cfg(feature = "desktop")]
mod error;
#[cfg(feature = "desktop")]
mod gpu;
#[cfg(feature = "desktop")]
mod hud;
mod number_math;
use openkart_rules::json_number;
mod presentation;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(feature = "desktop")]
pub mod preview;
mod race;
#[cfg(feature = "desktop")]
pub mod race_camera_binding;
#[cfg(feature = "desktop")]
pub mod race_course_audio;
#[cfg(feature = "desktop")]
pub mod race_display_handoff;
#[cfg(feature = "desktop")]
pub mod race_environment;
pub mod race_frame_presentation;
#[cfg(feature = "desktop")]
pub mod race_track_events;
pub mod race_vehicle;
#[cfg(feature = "desktop")]
mod render;
#[cfg(feature = "desktop")]
mod renderer_frame;
#[cfg(feature = "desktop")]
mod renderer_recovery;
mod replay;
#[cfg(feature = "desktop")]
mod session_api;
mod simulation;
mod stages;
#[cfg(feature = "desktop")]
mod ui;
#[cfg(feature = "desktop")]
mod view_frame;
#[cfg(feature = "desktop")]
mod views;
mod world;

pub use openkart_race_core::RuntimeError;
use openkart_race_core::RuntimeErrorExt;

/// Resource and animation handles used by the shared renderer.
pub mod resources {
    #[cfg(feature = "desktop")]
    pub use crate::actor::{
        asset::{
            pet_animation::{resource_pet_animation_stats, ResourcePetAnimation},
            resource_character_stats, ResourceCharacterTransition,
        },
        model::{
            collection::resource_character_socket, kart_animation::ResourceKartAnimation,
            linked::ResourceLinkedPresentation,
        },
    };
    pub use crate::asset::resources::*;
}

/// Audio presentation calculations. Hosts own playback and device I/O.
pub mod audio {
    pub use crate::race::audio::audio_gain;
    pub use crate::race::spatial_audio::{
        audio_codec_probe, audio_resource_rules, audio_spatial_math,
    };
}

pub use canonical_zlib::{canonical_deflate9, canonical_zlib_stats};

#[cfg(feature = "desktop")]
pub(crate) use actor::{
    animation as actor_animation, animation_owner as actor_animation_owner, asset as actor_asset,
    model as actor_model, native_topology as actor_native_topology, wheels as actor_wheels,
};
pub(crate) use actor::{math as actor_math, morph as actor_morph, outline as actor_outline};
pub(crate) use asset::{core_scene as asset_core_scene, resources as asset_resources};
use bevy::prelude::*;
#[cfg(feature = "desktop")]
use bevy::{
    app::PluginsState,
    render::{
        render_graph::RenderGraph,
        renderer::{
            RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue,
            WgpuWrapper,
        },
        settings::RenderCreation,
        ExtractSchedule, Render, RenderApp, RenderPlugin, RenderSystems,
    },
    window::{ExitCondition, WindowPlugin},
};
#[cfg(feature = "desktop")]
pub(crate) use gpu::{
    device as gpu_device, fxaa, publication as gpu_publication, render_plugin as gpu_render_plugin,
    retirement as gpu_retirement, shader_compile, smaa,
};
#[cfg(feature = "desktop")]
pub(crate) use hud::{geometry as hud_geometry, scene as hud_scene};
pub(crate) use presentation::{lamp_fx, rules as presentation_rules, state as presentation_state};
#[cfg(feature = "desktop")]
pub(crate) use presentation::{
    materials as presentation_materials, panel_camera as authored_panel_camera, panel_scene,
    panel_viewport,
};
#[cfg(feature = "diagnostics")]
pub(crate) use race::automation as race_automation;
pub use race::lifecycle::{RESTRICT_RACE_RECORDS, SET_RACE_RECORD_TARGET};
pub(crate) use race::{
    ai as race_ai, audio as race_audio, coordinator as race_coordinator, frame as race_frame,
    input as race_input, item_presentation as race_item_presentation, license_coins,
    license_targets, lifecycle as race_lifecycle, lifecycle_rules,
    mode_physics as race_mode_physics, modes as race_modes, multiplayer as race_multiplayer,
    physics_observation, process_fx, protocol as race_protocol, recording, scenario_ai,
    slipstream as race_slipstream, story_item_authority, transfer as race_transfer,
};
#[cfg(feature = "desktop")]
pub(crate) use race::{
    camera as race_camera, camera_frame as race_camera_frame, fx as race_fx,
    practice_view as race_practice_view, sample as race_sample, spatial_audio,
};
#[cfg(feature = "diagnostics")]
pub(crate) use render::diagnostics as render_diagnostics;
#[cfg(feature = "desktop")]
pub(crate) use render::{native_scene_graph, port as render_port, scene_budget, surface_region};
pub(crate) use replay as replay_runtime;
#[cfg(feature = "desktop")]
pub(crate) use replay::local as replay_local;
#[cfg(feature = "desktop")]
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};
#[cfg(feature = "desktop")]
pub(crate) use ui::{
    choices as ui_choices, compute as ui_completion, hud_direct as ui_hud_direct,
    paint as ui_paint, quads as ui_quads, slots as ui_slots, tree as ui_tree,
    tree_paint as ui_tree_paint, widgets as ui_widgets,
};
pub(crate) use world::animation as world_animation;
#[cfg(feature = "desktop")]
pub(crate) use world::{
    draw_scope as world_draw_scope, driving_particles, gpu as world_gpu, scene as world_scene,
    selection as world_selection, texture as world_texture,
};
#[cfg(feature = "desktop")]
include!("desktop.rs");

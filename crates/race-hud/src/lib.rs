//! Shared race HUD orchestration for native and browser hosts.
//!
//! This crate owns the authored display layout, adaptive widescreen anchoring,
//! text/state transitions, slot and gauge geometry, minimap math, and the
//! complete driving-character motion clip binding table. Hosts marshal pack
//! resources and renderer calls; they never duplicate HUD logic.
pub mod assets;
pub mod character_motion;
pub mod dashboard;
pub mod display;
pub mod display_filter;
pub mod enchant_intro;

pub mod finish;
pub mod format;
pub mod gauge;
pub mod minimap;
pub mod orchestrator;
pub mod pause_menu;
pub mod presentation;
pub mod rider_portrait;
pub mod scene;
pub mod sine;
pub mod slots;
pub mod solo;
pub mod touch;
pub mod touch_start;

pub use display::{
    adaptive_hud_offset, adaptive_offsets, authored_race_display_viewport, backbuffer_scale,
    hud_surface_parameter, race_display_viewport, DisplayLayout, RaceViewport, Rect, BASE_HEIGHT,
    BASE_WIDTH,
};
pub use format::{
    classic_rank_digit, format_classic_time, format_race_time, format_speed_text, mq_speed_text,
    rank_suffix,
};
pub use gauge::{
    create_gauge_pulse, gauge_pulse_alpha, ht_charge_pose, update_gauge_pulse,
    BoostGaugeController, BoostGaugeFrame, GaugePulse, HtChargePose,
};
pub use orchestrator::{
    AttributeKind, HudFramePlan, HudGroup, HudInput, HudStyle, NodePatch, OverlayNodes, PackNodes,
    RaceHud, SlotIconNodes,
};
pub use slots::{
    classic_item_rect, classic_slot_rect, disabled_blink_highlight, gameplay_item_rect,
    gameplay_slot_rect, slot_icon_asset, slot_layouts, slot_reorder_curve, SlotDefinitions,
    SlotIcon, SlotLayout, SlotSpec, SlotStyle,
};
pub mod commands;
pub mod document;
pub mod rank;
pub mod retained_boost;
pub mod rewind_overview;
pub mod tachometer;

//! In-place updates for race-owned item presentation on the shared race clock.

use super::lifecycle::{AnchorMode, EffectRecord};
use super::projectile::{mat4_position, mat4_set_position, FlightKind, Mat4, MovingUfoState, Vec3};
use std::collections::BTreeMap;

/// Same-World participant pose snapshot for the current tick.
#[derive(Clone, Debug)]
pub struct ParticipantPoseEntry {
    pub anchor_upright: Mat4,
    pub anchor_raw: Mat4,
    pub z_up_position: Vec3,
    pub present: bool,
}

/// Current-frame participant poses (local Driver + fleet).
#[derive(Default, Clone, Debug)]
pub struct ParticipantPoseCache {
    pub poses: BTreeMap<String, ParticipantPoseEntry>,
    pub fallback_upright: Mat4,
    pub fallback_raw: Mat4,
}

impl ParticipantPoseCache {
    pub fn anchor(&self, player: &str, upright: bool) -> Mat4 {
        if let Some(entry) = self.poses.get(player) {
            if upright {
                entry.anchor_upright
            } else {
                entry.anchor_raw
            }
        } else if upright {
            self.fallback_upright
        } else {
            self.fallback_raw
        }
    }

    pub fn present_anchor(&self, player: &str, upright: bool) -> Option<Mat4> {
        let entry = self.poses.get(player)?;
        if !entry.present {
            return None;
        }
        Some(if upright {
            entry.anchor_upright
        } else {
            entry.anchor_raw
        })
    }

    pub fn is_present(&self, player: &str) -> bool {
        self.poses.get(player).is_some_and(|e| e.present)
    }
}

/// Client-to-world coordinate basis transform.
const CLIENT_TO_WORLD: Mat4 = [
    1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Convert a client-space effect anchor matrix directly to Bevy world space.
pub fn place_world_matrix(anchor: Mat4) -> Mat4 {
    openkart_simulation::app_runtime::matrix_multiply(CLIENT_TO_WORLD, anchor)
}

/// Per-frame output from the projectile and presentation updates.
#[derive(Default, Clone, Debug)]
pub struct ItemPresentationFrameOutput {
    pub expired: Vec<u32>,
    pub visible: Vec<u32>,
    pub audio_triggers: Vec<u32>,
    /// `(handle, client_anchor, world_matrix)` for every visible non-stunned effect.
    pub anchors: Vec<(u32, Mat4, Mat4)>,
    pub ai_projectiles: Vec<(u32, Vec3)>,
}

/// Advance stateful projectiles (rockets & moving UFOs) directly on the race clock
/// without requiring a nested Bevy sub-World.
pub fn advance_projectiles_in_place(
    now: f64,
    poses: &ParticipantPoseCache,
    ufos: &mut BTreeMap<u32, MovingUfoState>,
    effects: &mut BTreeMap<u32, EffectRecord>,
    output: &mut ItemPresentationFrameOutput,
) {
    let mut ufo_positions: BTreeMap<u32, Vec3> = BTreeMap::new();
    output.ai_projectiles.clear();

    ufos.retain(|_, ufo| {
        if now >= ufo.until {
            return false;
        }
        let target_anchor = poses.anchor(&ufo.target_player, false);
        let pos = ufo.update(now, mat4_position(&target_anchor));
        ufo_positions.insert(ufo.event_id, pos);
        output.ai_projectiles.push((ufo.event_id, pos));
        true
    });

    for rec in effects.values_mut() {
        if let AnchorMode::MovingUfo { event_id } = rec.anchor_mode {
            if let Some(&pos) = ufo_positions.get(&event_id) {
                mat4_set_position(&mut rec.anchor, pos);
            }
            continue;
        }
        if now < rec.at || now >= rec.until {
            continue;
        }
        if let AnchorMode::Projectile(ref mut flight) = rec.anchor_mode {
            if flight.kind == FlightKind::Rocket {
                let target = rec
                    .target_player
                    .as_deref()
                    .and_then(|id| poses.present_anchor(id, false));
                rec.anchor = flight.update_rocket(now, target.as_ref());
            }
        }
    }
}

/// Evaluate visibility, expiry, one-shot hit-SFX gating, and pre-placed world matrices
/// directly without a nested Bevy sub-World.
pub fn evaluate_presentation_in_place(
    time: f64,
    poses: &ParticipantPoseCache,
    effects: &mut BTreeMap<u32, EffectRecord>,
    output: &mut ItemPresentationFrameOutput,
) {
    output.expired.clear();
    output.visible.clear();
    output.audio_triggers.clear();
    output.anchors.clear();

    effects.retain(|_, rec| {
        if time >= rec.until {
            rec.audio_pending = false;
            output.expired.push(rec.handle);
            return false;
        }

        let in_world = rec.is_in_world();
        let visible =
            !rec.rolling_pending && (in_world || poses.is_present(&rec.player)) && time >= rec.at;

        if visible && rec.audio_pending {
            rec.audio_pending = false;
            output.audio_triggers.push(rec.handle);
        }

        if !visible {
            return true;
        }

        output.visible.push(rec.handle);

        match &mut rec.anchor_mode {
            AnchorMode::Projectile(flight) => {
                if flight.kind != FlightKind::Rocket {
                    let source = poses.anchor(&rec.player, false);
                    let target = rec
                        .target_player
                        .as_deref()
                        .and_then(|id| poses.present_anchor(id, false));
                    rec.anchor = flight.update(time, &source, target.as_ref());
                }
                output
                    .anchors
                    .push((rec.handle, rec.anchor, place_world_matrix(rec.anchor)));
            }
            AnchorMode::FollowPlayer {
                upright,
                freeze,
                anchored,
            } => {
                if !*freeze || !*anchored {
                    rec.anchor = poses.anchor(&rec.player, *upright);
                    if *freeze {
                        *anchored = true;
                    }
                }
                output
                    .anchors
                    .push((rec.handle, rec.anchor, place_world_matrix(rec.anchor)));
            }
            AnchorMode::WorldStatic | AnchorMode::MovingUfo { .. } => {
                output
                    .anchors
                    .push((rec.handle, rec.anchor, place_world_matrix(rec.anchor)));
            }
            AnchorMode::StunnedLocal => {
                // Local stunned affect is placed by the map-item owner.
            }
        }
        true
    });
}

//! Item presentation lifecycle timers: slot readiness gating, infected post-lock
//! windows, attachment/effect lifecycle + hit-SFX one-shot gating, and reticle projection.

use super::projectile::{ItemFlightState, Mat4, Vec3};
use serde::Serialize;
use std::collections::BTreeMap;

/// Inventory slot readiness: insertion time +500ms.
/// Selection and removal allow equality (`<= now`); HUD waits until strictly
/// later (`deadline > 0 && now <= deadline` hides the slot).
#[derive(Clone, Debug, Default)]
pub struct SlotReadiness {
    deadlines: Vec<f64>,
}

impl SlotReadiness {
    pub fn set_deadlines(&mut self, deadlines: Vec<f64>) {
        self.deadlines = deadlines;
    }

    pub fn is_ready(&self, index: usize, now: f64) -> bool {
        self.deadlines.get(index).copied().unwrap_or(0.0) <= now
    }

    pub fn visible_slots(&self, slots: &[i32], now: f64) -> Vec<i32> {
        slots
            .iter()
            .enumerate()
            .map(|(index, &item)| {
                let deadline = self.deadlines.get(index).copied().unwrap_or(0.0);
                if deadline > 0.0 && now <= deadline {
                    -1
                } else {
                    item
                }
            })
            .collect()
    }

    pub fn reset(&mut self) {
        self.deadlines.clear();
    }
}

/// Infected 27/28 and Pumpkin 44 lock at Affect enter. PostAffect lasts 5000ms,
/// unlocking at `Post.life - 2000`.
#[derive(Clone, Debug, Default)]
pub struct PostLockWindows {
    windows: BTreeMap<u32, (f64, f64)>,
}

impl PostLockWindows {
    pub fn enter(&mut self, event_id: u32, at: f64, life: f64) -> Result<(), &'static str> {
        if event_id < 1
            || !at.is_finite()
            || !life.is_finite()
            || life.fract() != 0.0
            || life < 2000.0
        {
            return Err("Invalid infected lock");
        }
        self.windows.insert(event_id, (at, at + life - 2000.0));
        Ok(())
    }

    pub fn blocked(&mut self, now: f64) -> bool {
        let mut active = false;
        self.windows.retain(|_, &mut (at, until)| {
            if now >= until {
                false
            } else {
                if now >= at {
                    active = true;
                }
                true
            }
        });
        active
    }

    pub fn clear(&mut self) {
        self.windows.clear();
    }
}

#[derive(Clone, Debug)]
pub enum AnchorMode {
    /// Fixed world-space matrix (dropped item, explosion, rolling bomb controlled externally, etc.).
    WorldStatic,
    /// Follows a participant kart pose (shield, aura, fired effect, angel, etc.).
    FollowPlayer {
        upright: bool,
        freeze: bool,
        anchored: bool,
    },
    /// Stateful projectile (rocket, waterFly, waterBomb) interpolated in Rust.
    Projectile(ItemFlightState),
    /// Moving UFO effect whose translation tracks a `MovingUfoState` by `event_id`.
    MovingUfo { event_id: u32 },
    /// Local stunned affect driven by the map-item owner.
    StunnedLocal,
}

#[derive(Clone, Debug)]
pub struct EffectRecord {
    pub handle: u32,
    #[allow(dead_code)]
    pub event_id: u32,
    pub player: String,
    pub target_player: Option<String>,
    pub at: f64,
    pub until: f64,
    pub in_world: bool,
    pub rolling_pending: bool,
    pub anchor: Mat4,
    pub anchor_mode: AnchorMode,
    /// True while this effect has queued hit-SFX not yet fired at the visibility barrier.
    pub audio_pending: bool,
}

impl EffectRecord {
    pub fn is_in_world(&self) -> bool {
        self.in_world
            || matches!(
                self.anchor_mode,
                AnchorMode::WorldStatic
                    | AnchorMode::Projectile(_)
                    | AnchorMode::MovingUfo { .. }
                    | AnchorMode::FollowPlayer {
                        freeze: true,
                        anchored: true,
                        ..
                    }
            )
    }
}

/// Screen-space target reticle projection result matching `MagnetPresentation`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReticleProjection {
    pub index: i32,
    pub visible: bool,
    pub position: Vec3,
}

fn mat4_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = a[row] * b[col * 4]
                + a[4 + row] * b[col * 4 + 1]
                + a[8 + row] * b[col * 4 + 2]
                + a[12 + row] * b[col * 4 + 3];
        }
    }
    out
}

/// Project a client-space target point with the camera inverse and projection matrices.
pub fn project_reticle(
    target_web_pos: Vec3,
    phase_index: i32,
    world_inverse: &Mat4,
    projection: &Mat4,
    width: f64,
    height: f64,
) -> ReticleProjection {
    if phase_index < 0 {
        return ReticleProjection {
            index: -1,
            visible: false,
            position: [0.0, 0.0, 0.0],
        };
    }
    let vp = mat4_mul(projection, world_inverse);
    let [x, y, z] = target_web_pos;
    let w = 1.0 / (vp[3] * x + vp[7] * y + vp[11] * z + vp[15]);
    let ndc_x = (vp[0] * x + vp[4] * y + vp[8] * z + vp[12]) * w;
    let ndc_y = (vp[1] * x + vp[5] * y + vp[9] * z + vp[13]) * w;
    let ndc_z = (vp[2] * x + vp[6] * y + vp[10] * z + vp[14]) * w;
    let visible = ndc_z >= -1.0 && ndc_z <= 1.0;
    ReticleProjection {
        index: phase_index,
        visible,
        position: [ndc_x * width * 0.5, ndc_y * height * 0.5, 0.0],
    }
}

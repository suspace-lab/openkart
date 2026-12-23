//! A hit binds the target's firedkart controller, independent of the projectile
//! or blast model. The same motion can be sampled by several cars at different ages.
use crate::{
    assets::{rows, table_attr as attr, Client},
    item_tables::{model_path, number},
};
use openkart_race_engine::{resources::ResourceAsset, StaticGrid};
use openkart_rules::race_items::{phase_impact, slot_icon, Impact};
use openkart_simulation::race_driver::{ItemReaction, WaterEscape};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

// The inventory keeps the carrier icon. Its timed payload supplies the
// actual blast, motion track and escape window for every kart caught in it.
pub(crate) fn hit_item(name: &str) -> u32 {
    match name {
        "waterbombFly" => 121,
        _ => slot_icon(name) as u32,
    }
}

#[derive(Clone)]
struct Track {
    path: String,
    bytes: Arc<[u8]>,
    node: u32,
    scene: Option<u32>,
}

impl Track {
    fn load(c: &mut Client<'_>, root: &str, row: &Value) -> Option<Self> {
        let path = model_path(c, root, row, &["fired"])?;
        let file = c.find_exact(&path).ok()??;
        let asset = ResourceAsset::new("track", &file.bytes).ok()?;
        let requirements: Value = serde_json::from_str(&asset.scene_requirements().ok()?).ok()?;
        let node = requirements["nodes"]
            .as_array()?
            .iter()
            .find(|node| node["name"] == "firedkart")?["node"]
            .as_u64()?;
        Some(Self {
            path,
            bytes: file.bytes.into(),
            node: node.try_into().ok()?,
            scene: None,
        })
    }
}

#[derive(Clone, Default)]
pub(crate) struct Reactions {
    tracks: BTreeMap<&'static str, Track>,
    after_boost_ms: Option<u32>,
}

impl Reactions {
    // A scene handle is local to a simulation. Hash its source and selected
    // controller instead, in phase order, before or after installation.
    pub(crate) fn fingerprint(&self) -> (Option<u32>, Vec<(&'static str, u32, [u8; 32])>) {
        use sha2::{Digest, Sha256};
        (
            self.after_boost_ms,
            self.tracks
                .iter()
                .map(|(&phase, t)| (phase, t.node, Sha256::digest(&t.bytes).into()))
                .collect(),
        )
    }

    pub(crate) fn load(c: &mut Client<'_>, root: &str, index: usize, doc: &Value) -> Self {
        let state = |key: &str| {
            rows(doc, "state")
                .filter(|r| attr(r, "name") == Some(key))
                .nth(index)
        };
        let mut tracks = BTreeMap::new();
        for (phase, names) in [
            ("hit", &["Affect", "AffectMain", "StateAffect"][..]),
            ("small", &["AffectSmall", "Balloon"][..]),
            ("sub", &["AffectSub"][..]),
        ] {
            if let Some(track) = names
                .iter()
                .find_map(|name| state(name).and_then(|row| Track::load(c, root, row)))
            {
                tracks.insert(phase, track);
            }
        }
        // Most water variants bind the same firedkart for Affect and EscapeAffect.
        if let Some(row) = state("EscapeAffect") {
            if tracks
                .get("hit")
                .is_none_or(|t| Some(&t.path) != model_path(c, root, row, &["fired"]).as_ref())
            {
                if let Some(track) = Track::load(c, root, row) {
                    tracks.insert("escape", track);
                }
            }
        }
        Self {
            tracks,
            after_boost_ms: state("AfterBoost").and_then(|r| number(r, "life")),
        }
    }

    pub(crate) fn command(&self, name: &str, phase: &str, at: u32, life_ms: u32) -> ItemReaction {
        if matches!(phase, "headband" | "eat" | "eatBonus") {
            return ItemReaction::Observe;
        }
        let until = at.saturating_add(life_ms);
        if name == "areaUfo" && phase == "area" {
            return ItemReaction::AreaUfo { until };
        }
        if name == "lockdownRocket" {
            match phase {
                "sub" => return ItemReaction::LockdownDrag(Some(until)),
                "empSpecial" => return ItemReaction::LockdownDrag(None),
                _ => {}
            }
        }
        if name == "talisman" && phase == "escape" {
            return ItemReaction::EscapeTalisman { until };
        }
        let spin = match phase_impact(name, phase) {
            Impact::Other => return ItemReaction::Observe,
            Impact::Drag => {
                return ItemReaction::Drag {
                    until,
                    ufo: name == "ufo",
                }
            }
            Impact::Shrink => return ItemReaction::Shrink { until },
            Impact::ClearUfo => return ItemReaction::ClearUfo,
            Impact::Push => return ItemReaction::ForceZone { at, life_ms },
            Impact::Reverse(longitudinal) => {
                return ItemReaction::Reverse {
                    until,
                    longitudinal,
                }
            }
            Impact::Stun if phase == "sub" => return ItemReaction::Drag { until, ufo: false },
            Impact::Stun => false,
            Impact::Spin => true,
        };
        let motion = self
            .tracks
            .get(phase)
            .or_else(|| self.tracks.get("hit"))
            .and_then(|track| Some((track.scene?, track.node)));
        let id = hit_item(name);
        let escape = WaterEscape::for_item(id).filter(|_| phase != "escape");
        let more_only =
            phase == "hit" && openkart_rules::item_authority::requires_more_recovery(id);
        let after_boost_ms = if more_only {
            // Some variants have no separate recovery row. Zero keeps the
            // landing window active without a separate animation deadline.
            Some(self.after_boost_ms.unwrap_or(0))
        } else if phase == "hit" && openkart_rules::item_authority::allows_landing_boost(id) {
            self.after_boost_ms
        } else {
            None
        };
        ItemReaction::Hit {
            at,
            life_ms,
            motion,
            spin,
            escape,
            after_boost_ms,
            minimum_grade: openkart_rules::item_authority::landing_boost_grade(id),
        }
    }

    /// Install only the phase chosen for this hit, falling back to the main track.
    /// A failed install must leave any previous handle untouched.
    pub(crate) fn install_phase(
        &mut self,
        phase: &str,
        install: impl FnOnce(&str, &[u8]) -> Result<u32, String>,
    ) -> Result<(), String> {
        let key = if self.tracks.contains_key(phase) {
            phase
        } else {
            "hit"
        };
        if let Some(track) = self.tracks.get_mut(key) {
            track.scene = Some(install(&track.path, &track.bytes)?);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn has_track(&self, phase: &str) -> bool {
        self.tracks.contains_key(phase)
    }
}

/// Grid motion sources belong to this world for the whole race. Replay snapshots
/// hold only the driver's active hit, its local age and actual accepted inputs.
#[derive(Default)]
pub(crate) struct MotionBank(pub(crate) BTreeMap<String, Reactions>);

impl MotionBank {
    pub(crate) fn install(&mut self, grid: &mut StaticGrid) -> Result<(), String> {
        let mut scenes = BTreeMap::new();
        for (name, reactions) in &mut self.0 {
            for (phase, track) in &mut reactions.tracks {
                if *phase == "sub"
                    || !matches!(phase_impact(name, phase), Impact::Spin | Impact::Stun)
                {
                    continue;
                }
                let scene = match scenes.get(&track.path) {
                    Some(scene) => *scene,
                    None => {
                        let asset =
                            ResourceAsset::new("track", &track.bytes).map_err(|e| e.to_string())?;
                        let scene = grid.install_item_motion(&asset)?;
                        scenes.insert(track.path.clone(), scene);
                        scene
                    }
                };
                track.scene = Some(scene);
            }
        }
        Ok(())
    }

    pub(crate) fn command(&self, name: &str, phase: &str, at: u32, life_ms: u32) -> ItemReaction {
        self.0
            .get(name)
            .unwrap_or(&Reactions::default())
            .command(name, phase, at, life_ms)
    }
}

#[cfg(test)]
mod tests;

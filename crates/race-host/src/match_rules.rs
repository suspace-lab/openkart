//! Shared by input logs, checkpoints, admission, recordings and settlement.
//! Only effective race settings belong here. Component revisions describe
//! changes in algorithm semantics that cannot be inferred from data.
use crate::{
    host::inputs::{Policy, Roster},
    EquipmentItem, Era, Race, RaceMode, SpeedGrade,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Revision 4 selects the room mode before loading, with shared gauge and catch-up.
pub const PHYSICS_REVISION: u16 = 4;
/// Revision 3 clears the nonclassic drift tail even on separating overlaps.
pub const CONTACT_REVISION: u16 = 3;
/// Lightning dispatches by race order during Use. More includes attached fly hits.
pub const ITEM_REVISION: u16 = 43;
/// Revision 2 separates team item victories from the speed points table.
pub const TEAM_REVISION: u16 = 2;
pub const TEAM_POINTS: [u8; 8] = [10, 8, 6, 5, 4, 3, 2, 1];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RuleSource {
    Legacy {
        character: String,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        kart_id: Option<u16>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        character_id: Option<u16>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        goggle: Option<EquipmentItem>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        head_band: Option<EquipmentItem>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        balloon: Option<EquipmentItem>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        pet_id: Option<u16>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        flying_pet_id: Option<u16>,
    },
    ContentV1 {
        driving_profile: u16,
        room_rules: [u8; 32],
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRules {
    pub revision: u16,
    pub ids: Vec<u8>,
    pub points: [u8; 8],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemRules {
    pub revision: u16,
    pub seed: u32,
    /// The display can independently check the exact ordered pickup layout.
    pub layout: [u8; 32],
    /// Layout, launch parameters, boost durations, tables and motion rules.
    pub digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerRules {
    pub kart: String,
    pub source: RuleSource,
    pub era: Era,
    pub vehicle: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchRules {
    /// Ordered seats after the primary. Shared grids retain their original wire bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peers: Vec<PeerRules>,
    pub physics: u16,
    /// The primary vehicle can follow another car. Mixed grids already
    /// require the full field regardless of which seats can draft.
    pub kart_draft: bool,
    pub mode: RaceMode,
    pub speed: SpeedGrade,
    pub era: Era,
    pub kart: String,
    pub source: RuleSource,
    pub tick_ms: u32,
    pub countdown_ms: u32,
    pub laps: u32,
    pub policy: Policy,
    // Require explicit null for disabled features. Never infer them from
    // local settings when a peer omitted a field.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub teams: Option<TeamRules>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub contact: Option<u16>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub items: Option<ItemRules>,
}

impl MatchRules {
    /// A freshly loaded race has no network queue, teams or interactions.
    pub(crate) fn solo(race: &Race) -> Self {
        let ([_, kart, character], laps) = race.selection();
        let source = if let Some(c) = race.content() {
            RuleSource::ContentV1 {
                driving_profile: c.inputs.vehicle.profile.revision(),
                room_rules: c.identity.room_rules,
            }
        } else {
            RuleSource::Legacy {
                character: character.clone(),
                kart_id: race.loadout.kart_item_id,
                character_id: race.loadout.rider.character,
                goggle: race.loadout.goggle.clone(),
                head_band: race.loadout.head_band.clone(),
                balloon: race.loadout.balloon.clone(),
                pet_id: race
                    .equipment
                    .as_ref()
                    .and_then(|gear| gear.pet.as_ref())
                    .map(|pet| pet.id),
                // The vehicle digest already binds the applied driving packet.
                // Distinct pets may nevertheless have identical driving stats.
                flying_pet_id: race
                    .equipment
                    .as_ref()
                    .and_then(|gear| gear.flying_pet.as_ref())
                    .map(|pet| pet.id),
            }
        };
        Self {
            peers: vec![],
            physics: PHYSICS_REVISION,
            kart_draft: race
                .legacy()
                .ok()
                .and_then(|legacy| legacy.preparation.as_ref())
                .and_then(|cache| cache.driving_parameters())
                .and_then(|(spec, _)| spec["draftTick"].as_f64())
                .is_some_and(|ms| ms >= 1.),
            mode: race.mode,
            speed: race.speed,
            era: race.era,
            kart: kart.clone(),
            source,
            tick_ms: crate::TICK_MS,
            countdown_ms: openkart_race_engine::GRID_COUNTDOWN_MS,
            laps,
            policy: Policy {
                ahead: 0,
                hold_steps: 0,
            },
            teams: None,
            contact: None,
            items: None,
        }
    }

    pub(crate) fn with_grid(mut self, roster: &Roster, policy: Policy) -> Self {
        self.policy = policy;
        self.teams = roster.teams().map(|ids| TeamRules {
            revision: TEAM_REVISION,
            ids: ids.to_vec(),
            points: TEAM_POINTS,
        });
        self
    }

    /// Compact UTF-8 JSON in declaration order. No maps or floating-point
    /// fields. Hash the entire typed value, never the peer's original bytes.
    pub fn digest(&self) -> [u8; 32] {
        Sha256::new()
            .chain_update(b"openkart.match/1\0")
            .chain_update(serde_json::to_vec(self).expect("serializable match rules"))
            .finalize()
            .into()
    }

    /// Compare typed data first. Only compute a diagnostic path on failure,
    /// so adding a rule never requires editing a second comparison list.
    pub fn validate(&self, other: &Self) -> Result<(), String> {
        if self == other {
            return Ok(());
        }
        fn difference(a: &serde_json::Value, b: &serde_json::Value, mut path: String) -> String {
            if let (Some(left), Some(right)) = (a.as_object(), b.as_object()) {
                for (key, value) in left {
                    if let Some(peer) = right.get(key) {
                        if peer != value {
                            path.push('.');
                            path.push_str(key);
                            return difference(value, peer, path);
                        }
                    }
                }
            }
            path
        }
        let field = difference(
            &serde_json::to_value(self).unwrap(),
            &serde_json::to_value(other).unwrap(),
            "rules".into(),
        );
        Err(format!("Incompatible {field}"))
    }
}

#[cfg(test)]
pub(crate) fn sample(policy: Policy) -> MatchRules {
    MatchRules {
        peers: vec![],
        physics: PHYSICS_REVISION,
        kart_draft: false,
        mode: RaceMode::TimeAttack,
        speed: SpeedGrade::Standard,
        era: Era::Modern,
        kart: "box".into(),
        source: RuleSource::ContentV1 {
            driving_profile: 1,
            room_rules: [42; 32],
        },
        tick_ms: crate::TICK_MS,
        countdown_ms: openkart_race_engine::GRID_COUNTDOWN_MS,
        laps: 1,
        policy,
        teams: None,
        contact: None,
        items: None,
    }
}

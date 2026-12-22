//! Shared by input logs, checkpoints, admission, recordings and settlement.
//! Only effective race settings belong here. Component revisions describe
//! changes in algorithm semantics that cannot be inferred from data.
use crate::{
    host::inputs::{Policy, Roster},
    EquipmentItem, Era, Race, RaceMode, SpeedGrade,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PHYSICS_REVISION: u16 = 1;
pub const CONTACT_REVISION: u16 = 2;
pub const ITEM_REVISION: u16 = 3;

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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemRules {
    pub revision: u16,
    pub seed: u32,
    /// Resolved pickup coordinates, parameters, tables and motion rules.
    pub digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchRules {
    pub physics: u16,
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
    pub(crate) fn new(race: &Race, roster: &Roster, policy: Policy) -> Self {
        let source = if let Some(c) = race.content() {
            RuleSource::ContentV1 {
                driving_profile: c.inputs.vehicle.profile.revision(),
                room_rules: c.identity.room_rules,
            }
        } else {
            RuleSource::Legacy {
                character: race.ids[2].clone(),
                kart_id: race.loadout.kart_item_id,
                character_id: race.loadout.rider.character,
                goggle: race.loadout.goggle.clone(),
                head_band: race.loadout.head_band.clone(),
                balloon: race.loadout.balloon.clone(),
            }
        };
        Self {
            physics: PHYSICS_REVISION,
            mode: race.mode,
            speed: race.speed,
            era: race.era,
            kart: race.ids[1].clone(),
            source,
            tick_ms: crate::TICK_MS,
            countdown_ms: openkart_race_engine::GRID_COUNTDOWN_MS,
            laps: race.laps,
            policy,
            teams: roster.teams().map(|ids| TeamRules {
                revision: 1,
                ids: ids.to_vec(),
            }),
            contact: None,
            items: None,
        }
    }

    /// Compact UTF-8 JSON in declaration order. No maps, floats or skipped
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
        physics: PHYSICS_REVISION,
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

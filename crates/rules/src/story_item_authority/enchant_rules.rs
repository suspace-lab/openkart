//! P1141 `TuneGroup 101..120` item abilities for the story authority.
//!
//! The rule table is authored once in `src/domain/tuning/item-abilities.ts` and
//! reaches this engine through the shared `rules.enchant` payload, the same table
//! the Go multiplayer authority consumes. Numeric `item`/`gain` values are the
//! shared P872 item ids; `-1` marks a P1141-only item this table cannot act on.
//!
//! Draw discipline: for each matching effect, exactly one `pick(100)` is
//! consumed and the effect succeeds when the value is below `prob`. Tunes are
//! walked in wire order, then the group's tiers, then authored effect order, so
//! the shared vectors pin the outcome in both languages.
use super::equipment_rules::Equipment;
use super::rules::Entropy;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

type Choice<T> = Result<T, u32>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Shield,
    Gain,
    FiredGain,
    FiringGain,
    Coin,
    WaterEscape,
    TwoRocket,
}

impl Kind {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "shield" => Self::Shield,
            "gain" => Self::Gain,
            "firedGain" => Self::FiredGain,
            "firingGain" => Self::FiringGain,
            "coin" => Self::Coin,
            "waterEscape" => Self::WaterEscape,
            "twoRocket" => Self::TwoRocket,
            _ => return None,
        })
    }
}

#[derive(Clone)]
struct Effect {
    kind: Kind,
    item: i32,
    gain: i32,
    prob: f64,
    game_type: Option<String>,
}

/// `groupId -> tier -> authored effects`.
#[derive(Clone, Default)]
pub(super) struct EnchantRules {
    groups: BTreeMap<u16, BTreeMap<u8, Vec<Effect>>>,
}

impl EnchantRules {
    fn read(wire: &Value) -> Self {
        let mut groups = BTreeMap::new();
        for group in wire["groups"].as_array().into_iter().flatten() {
            let Some(id) = group["id"].as_u64().filter(|id| (101..=120).contains(id)) else {
                continue;
            };
            let mut tiers: BTreeMap<u8, Vec<Effect>> = BTreeMap::new();
            for tier in group["tiers"].as_array().into_iter().flatten() {
                let Some(tier_id) = tier["tier"].as_u64().filter(|tier| (1..=3).contains(tier))
                else {
                    continue;
                };
                let effects = tier["effects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|effect| {
                        let kind = Kind::parse(effect["type"].as_str()?)?;
                        Some(Effect {
                            kind,
                            item: effect["item"].as_i64().unwrap_or(-1) as i32,
                            gain: effect["gain"].as_i64().unwrap_or(-1) as i32,
                            prob: effect["prob"].as_f64().unwrap_or(0.),
                            game_type: effect["gameType"].as_str().map(str::to_owned),
                        })
                    })
                    .collect();
                tiers.insert(tier_id as u8, effects);
            }
            groups.insert(id as u16, tiers);
        }
        Self { groups }
    }
}

impl<'de> Deserialize<'de> for EnchantRules {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::read(&Value::deserialize(deserializer)?))
    }
}

/// Which authored `gameType` gates may fire for this race.
#[derive(Clone, Copy, Default)]
pub(super) struct EnchantContext {
    pub(super) item_game: bool,
    pub(super) ai_game: bool,
    pub(super) boss: bool,
}

impl EnchantContext {
    fn allows(self, game_type: Option<&str>) -> bool {
        match game_type {
            None => true,
            Some("itemGame") => self.item_game,
            Some("aiGame") => self.ai_game,
            Some("BossGame") => self.boss,
            Some("withoutBoss") | Some("withoutBossFlag") => !self.boss,
            Some(_) => false,
        }
    }
}

const WATER_ITEMS: [i32; 12] = [4, 9, 13, 19, 20, 21, 22, 27, 28, 29, 34, 35];

pub(super) fn water_item(item: i32) -> bool {
    WATER_ITEMS.contains(&item)
}

/// Wire encoding is `groupId * 10 + tier` so three tunes stay `Copy`.
fn tunes(equipment: &Equipment) -> impl Iterator<Item = (u16, u8)> + '_ {
    (0..equipment.enchant_count as usize).filter_map(move |index| {
        let code = equipment.enchant[index];
        (code >= 1011).then(|| (code / 10, (code % 10) as u8))
    })
}

/// Walk the player's tunes and stop at the first effect that succeeds.
/// `visit` may consume draws; a failed roll returns `Ok(None)` to continue.
fn scan<T>(
    rules: &EnchantRules,
    equipment: &Equipment,
    context: EnchantContext,
    item: i32,
    entropy: &mut Entropy,
    mut visit: impl FnMut(Kind, u8, &Effect, &mut Entropy) -> Choice<Option<T>>,
) -> Choice<Option<T>> {
    for (group, tier) in tunes(equipment) {
        let Some(tiers) = rules.groups.get(&group) else {
            continue;
        };
        let Some(effects) = tiers.get(&tier) else {
            continue;
        };
        for effect in effects {
            if !context.allows(effect.game_type.as_deref()) {
                continue;
            }
            // Water escape/coin/two-rocket carry no source item.
            if effect.item >= 0 && effect.item != item {
                continue;
            }
            if let Some(result) = visit(effect.kind, tier, effect, entropy)? {
                return Ok(Some(result));
            }
        }
    }
    Ok(None)
}

fn roll(prob: f64, entropy: &mut Entropy) -> Choice<bool> {
    Ok((entropy.pick(100)? as f64) < prob)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DefenseOutcome {
    Block,
    WaterEscape,
}

/// Shield and fast water escape, in the player's authored tune order.
pub(super) fn defense(
    rules: &EnchantRules,
    equipment: &Equipment,
    item: i32,
    context: EnchantContext,
    entropy: &mut Entropy,
) -> Choice<Option<DefenseOutcome>> {
    scan(
        rules,
        equipment,
        context,
        item,
        entropy,
        |kind, _tier, effect, entropy| {
            Ok(match kind {
                Kind::Shield if item >= 0 && effect.item == item => {
                    roll(effect.prob, entropy)?.then_some(DefenseOutcome::Block)
                }
                Kind::WaterEscape if water_item(item) => {
                    roll(effect.prob, entropy)?.then_some(DefenseOutcome::WaterEscape)
                }
                _ => None,
            })
        },
    )
}

/// Dedicated water-escape query used by the shared vectors; production
/// defense() already folds this outcome into its shield/escape decision.
#[cfg(test)]
pub(super) fn water_escape(
    rules: &EnchantRules,
    equipment: &Equipment,
    item: i32,
    context: EnchantContext,
    entropy: &mut Entropy,
) -> Choice<bool> {
    Ok(scan(
        rules,
        equipment,
        context,
        item,
        entropy,
        |kind, _tier, effect, entropy| {
            Ok(match kind {
                Kind::WaterEscape if water_item(item) => {
                    roll(effect.prob, entropy)?.then_some(true)
                }
                _ => None,
            })
        },
    )?
    .unwrap_or(false))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GainHook {
    Acquire,
    Fired,
    Firing,
}

/// `EnchanterGain` (acquire), `EnchanterFiredGain` (hit) and
/// `EnchanterFiringGain` (use) share one shape.
pub(super) fn gain(
    rules: &EnchantRules,
    equipment: &Equipment,
    hook: GainHook,
    item: i32,
    context: EnchantContext,
    entropy: &mut Entropy,
) -> Choice<Option<i32>> {
    let wanted = match hook {
        GainHook::Acquire => Kind::Gain,
        GainHook::Fired => Kind::FiredGain,
        GainHook::Firing => Kind::FiringGain,
    };
    scan(
        rules,
        equipment,
        context,
        item,
        entropy,
        |kind, _tier, effect, entropy| {
            Ok(
                if kind == wanted && effect.item == item && effect.gain >= 0 {
                    roll(effect.prob, entropy)?.then_some(effect.gain)
                } else {
                    None
                },
            )
        },
    )
}

/// `EnchanterGetLucci`: the authored effect carries only a chance, so the
/// authored `+10/+20/+30` text is reproduced as `tier * 10` (local convention).
pub(super) fn coins(
    rules: &EnchantRules,
    equipment: &Equipment,
    context: EnchantContext,
    entropy: &mut Entropy,
) -> Choice<f64> {
    Ok(scan(
        rules,
        equipment,
        context,
        0,
        entropy,
        |kind, tier, effect, entropy| {
            Ok(if kind == Kind::Coin {
                roll(effect.prob, entropy)?.then_some(f64::from(tier) * 10.)
            } else {
                None
            })
        },
    )?
    .unwrap_or(0.))
}

pub(super) fn two_rocket(rules: &EnchantRules, equipment: &Equipment) -> bool {
    tunes(equipment).any(|(group, tier)| {
        rules
            .groups
            .get(&group)
            .and_then(|tiers| tiers.get(&tier))
            .is_some_and(|effects| effects.iter().any(|effect| effect.kind == Kind::TwoRocket))
    })
}

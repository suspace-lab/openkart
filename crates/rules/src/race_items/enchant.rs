//! Item enchantments on the original numeric item IDs. The caller supplies
//! equipped tunes, mode gates and draws. Competition loadouts do not equip
//! these from physical kart tuning codes.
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
pub(crate) struct EnchantRules {
    groups: BTreeMap<u8, BTreeMap<u8, Vec<Effect>>>,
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
            groups.insert(id as u8, tiers);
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
pub(crate) struct EnchantContext {
    pub(crate) item_game: bool,
    pub(crate) ai_game: bool,
    pub(crate) boss: bool,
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

/// Keep the first three valid slots in input order, including duplicates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tunes([(u8, u8); 3]);

impl Tunes {
    pub(crate) fn read(rows: &Value) -> Self {
        let mut slots = Self::default();
        let valid = rows.as_array().into_iter().flatten().filter_map(|row| {
            let group = row["groupId"].as_u64()?;
            let tier = row["tier"].as_u64()?;
            ((101..=120).contains(&group) && (1..=3).contains(&tier))
                .then_some((group as u8, tier as u8))
        });
        for (slot, tune) in slots.0.iter_mut().zip(valid) {
            *slot = tune;
        }
        slots
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DefenseOutcome {
    Block,
    WaterEscape,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GainHook {
    Acquire,
    Fired,
    Firing,
}

impl EnchantRules {
    fn effects(&self, tunes: Tunes) -> impl Iterator<Item = (u8, &Effect)> {
        tunes
            .0
            .into_iter()
            .take_while(|&(group, _)| group != 0)
            .filter_map(|(group, tier)| Some((tier, self.groups.get(&group)?.get(&tier)?)))
            .flat_map(|(tier, effects)| effects.iter().map(move |effect| (tier, effect)))
    }

    // Draw once per eligible effect, even at 0 or 100 percent. A missing
    // draw propagates the requested limit so the caller can resume in order.
    fn first<T>(
        &self,
        tunes: Tunes,
        item: i32,
        context: EnchantContext,
        mut draw: impl FnMut(u32) -> Choice<u32>,
        result: impl Fn(u8, &Effect) -> Option<T>,
    ) -> Choice<Option<T>> {
        for (tier, effect) in self.effects(tunes) {
            if !context.allows(effect.game_type.as_deref())
                || (effect.item >= 0 && effect.item != item)
            {
                continue;
            }
            if let Some(value) = result(tier, effect) {
                if f64::from(draw(100)?) < effect.prob {
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn defense(
        &self,
        tunes: Tunes,
        item: i32,
        context: EnchantContext,
        draw: impl FnMut(u32) -> Choice<u32>,
    ) -> Choice<Option<DefenseOutcome>> {
        self.first(tunes, item, context, draw, |_, effect| match effect.kind {
            Kind::Shield if item >= 0 && effect.item == item => Some(DefenseOutcome::Block),
            Kind::WaterEscape if WATER_ITEMS.contains(&item) => Some(DefenseOutcome::WaterEscape),
            _ => None,
        })
    }

    pub(crate) fn gain(
        &self,
        tunes: Tunes,
        hook: GainHook,
        item: i32,
        context: EnchantContext,
        draw: impl FnMut(u32) -> Choice<u32>,
    ) -> Choice<Option<i32>> {
        let wanted = match hook {
            GainHook::Acquire => Kind::Gain,
            GainHook::Fired => Kind::FiredGain,
            GainHook::Firing => Kind::FiringGain,
        };
        self.first(tunes, item, context, draw, |_, effect| {
            (effect.kind == wanted && effect.item == item && effect.gain >= 0)
                .then_some(effect.gain)
        })
    }

    // The legacy amount is a local convention. EnchanterGetLucci supplies a probability.
    pub(crate) fn coins(
        &self,
        tunes: Tunes,
        context: EnchantContext,
        draw: impl FnMut(u32) -> Choice<u32>,
    ) -> Choice<f64> {
        Ok(self
            .first(tunes, 0, context, draw, |tier, effect| {
                (effect.kind == Kind::Coin).then_some(f64::from(tier) * 10.)
            })?
            .unwrap_or(0.))
    }

    // Two-rocket checks presence only, without mode gates or probability draws.
    pub(crate) fn two_rocket(&self, tunes: Tunes) -> bool {
        self.effects(tunes)
            .any(|(_, effect)| effect.kind == Kind::TwoRocket)
    }
}

#[cfg(test)]
mod tests;

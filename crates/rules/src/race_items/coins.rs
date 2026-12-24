//! Amounts and draw order for numeric item reward tables. The caller owns
//! contact responses, inventory writes, gear cooldowns and event publication.
use super::enchant::{EnchantContext, EnchantRules, Tunes};
use crate::wire::by_id;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

type Choice<T> = Result<T, u32>;

#[derive(Clone, Copy, Default)]
pub(crate) struct KartCoins {
    eat_mine: f64,
    eat_force_zone: f64,
    cube: f64,
}

impl KartCoins {
    pub(crate) fn read(wire: &Value) -> Self {
        Self {
            eat_mine: wire["eatMine"].as_f64().unwrap_or(0.),
            eat_force_zone: wire["eatForceZone"].as_f64().unwrap_or(0.),
            cube: wire["lucciItemCube"].as_f64().unwrap_or(0.),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct CoinChance {
    ordinary: f64,
    bonus_card: f64,
}

#[derive(Clone, Copy, Default)]
struct CharacterCoins {
    mine: CoinChance,
    ufo: CoinChance,
    force_zone: CoinChance,
}

impl CharacterCoins {
    fn read(wire: &Value) -> Self {
        let chance = |ordinary: &str, bonus: &str| CoinChance {
            ordinary: wire[ordinary].as_f64().unwrap_or(0.),
            bonus_card: wire[bonus].as_f64().unwrap_or(0.),
        };
        Self {
            mine: chance("lucciMine", "lucciMineBonusCard"),
            ufo: chance("lucciUfo", "lucciUfoBonusCard"),
            force_zone: chance("lucciForceZone", "lucciForceZoneBonusCard"),
        }
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(from = "Value")]
pub(crate) struct Coins {
    character: BTreeMap<i32, CharacterCoins>,
    mine_amount: f64,
    ufo_amount: f64,
    force_zone_amount: f64,
    cube_amount: f64,
}

impl From<Value> for Coins {
    fn from(wire: Value) -> Self {
        let amount = |key: &str| wire["amounts"][key].as_f64().unwrap_or(0.);
        Self {
            character: by_id(&wire["character"], CharacterCoins::read),
            mine_amount: amount("mine"),
            ufo_amount: amount("ufo"),
            force_zone_amount: amount("forceZone"),
            cube_amount: amount("cube"),
        }
    }
}

impl CoinChance {
    fn award(
        self,
        card: bool,
        amount: f64,
        mut draw: impl FnMut(u32) -> Choice<u32>,
    ) -> Choice<f64> {
        // Both chances share one roll and can pay at most once.
        let chance = if card {
            self.ordinary.max(self.bonus_card)
        } else {
            self.ordinary
        };
        Ok(if chance > 0. && f64::from(draw(100)?) < chance {
            amount
        } else {
            0.
        })
    }
}

impl Coins {
    pub(crate) fn trap(
        &self,
        item: i32,
        map_placed: bool,
        kart: KartCoins,
        character: i32,
        card: bool,
        mut draw: impl FnMut(u32) -> Choice<u32>,
    ) -> Choice<f64> {
        let chance = match item {
            17 => kart.eat_mine,
            25 if !map_placed => kart.eat_force_zone,
            _ => return Ok(0.),
        };
        if chance <= 0. || f64::from(draw(100)?) >= chance {
            return Ok(0.);
        }
        let rates = self.character.get(&character).copied().unwrap_or_default();
        if item == 17 {
            rates.mine.award(card, self.mine_amount, draw)
        } else {
            rates.force_zone.award(card, self.force_zone_amount, draw)
        }
    }

    pub(crate) fn ufo(
        &self,
        item: i32,
        headband_succeeded: bool,
        character: i32,
        card: bool,
        draw: impl FnMut(u32) -> Choice<u32>,
    ) -> Choice<f64> {
        if !matches!(item, 3 | 26) || headband_succeeded {
            return Ok(0.);
        }
        let rates = self.character.get(&character).copied().unwrap_or_default();
        rates.ufo.award(card, self.ufo_amount, draw)
    }

    pub(crate) fn cube(
        &self,
        kart: KartCoins,
        enchant: &EnchantRules,
        tunes: Tunes,
        context: EnchantContext,
        mut draw: impl FnMut(u32) -> Choice<u32>,
    ) -> Choice<f64> {
        let base = if kart.cube > 0. && f64::from(draw(100)?) < kart.cube {
            self.cube_amount
        } else {
            0.
        };
        Ok(base + enchant.coins(tunes, context, draw)?)
    }
}

/// An unpopped balloon has no amount. Effect 1 can pop for zero even on a miss.
pub(crate) fn balloon_amount(
    effect: i32,
    success: bool,
    mut draw: impl FnMut(u32) -> Choice<u32>,
) -> Choice<Option<i32>> {
    if !success && effect != 1 {
        return Ok(None);
    }
    Ok(Some(match effect {
        0 => 5,
        1 => draw(6)? as i32,
        2 => draw(5)? as i32 + 1,
        3 => 10,
        4 => 88,
        _ => 0,
    }))
}

#[cfg(test)]
mod tests;

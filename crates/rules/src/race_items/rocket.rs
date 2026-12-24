//! The firing kart and the struck kart consult different parts of the item table.
use super::{roll, Bonus, Item};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum RocketRules {
    /// Parameter 21 also supplies the kart's resistance chance.
    SharedParameter,
    /// The pack has a dedicated kart resistance column.
    SeparateResistance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    Kart,
    Pet,
}

// Ordinary launch tests the presence of the parameter, not its percentage.
// The classic service can additionally supply an equipped enchantment.
pub(crate) fn ordinary_pair(parameter: Option<f64>, enchanted: bool) -> bool {
    parameter.is_some_and(|value| value >= 0.) || enchanted
}

pub(super) fn double_launch(item: Item, kart: Option<&Bonus>, rng: &mut u32) -> bool {
    if item == Item::Rocket {
        let parameter = kart.and_then(|b| b.chance.get("useTwoRocket"));
        return ordinary_pair(parameter.copied().map(f64::from), false);
    }
    // Keep the established launch draw for other items, including gold's
    // independent probability. A guided shot never inherits a rocket pair.
    let chance = roll(rng, 100);
    item == Item::GoldRocket && kart.is_some_and(|b| b.applies("useTwoGoldRocket", chance))
}

impl RocketRules {
    /// Inspect the merged catalog, not just the karts on the grid.
    pub fn from_table(table: &BTreeMap<u16, Bonus>) -> Self {
        if table.values().any(|b| b.chance.contains_key("rocket")) {
            Self::SeparateResistance
        } else {
            Self::SharedParameter
        }
    }

    // Reward aliases are independent of resistance. In particular, automatic
    // rockets do not acquire the modern direct-shot pet and kart checks.
    pub(super) fn for_contact(self, item: Item) -> Option<Self> {
        match item {
            Item::Rocket => Some(self),
            Item::GoldRocket | Item::GuideRocket if self == Self::SharedParameter => Some(self),
            Item::CokeRocket | Item::CokeRocketWorldCup => Some(Self::SeparateResistance),
            _ => None,
        }
    }

    // The service can suspend at a draw. Live races consume the same ordered
    // checks from their own seeded stream, stopping on the first success.
    pub(crate) fn checks(
        self,
        kart: Option<f64>,
        pet: Option<f64>,
    ) -> impl Iterator<Item = (Block, f64)> {
        let checks = match self {
            Self::SharedParameter => [(Block::Kart, kart), (Block::Pet, pet)],
            Self::SeparateResistance => [(Block::Pet, pet), (Block::Kart, kart)],
        };
        checks.into_iter().filter_map(move |(kind, chance)| {
            let chance = chance?;
            (self == Self::SeparateResistance || chance > 0.).then_some((kind, chance))
        })
    }

    pub(super) fn block(
        self,
        item: Item,
        kart: Option<&Bonus>,
        pet: Option<u32>,
        protected: bool,
        rng: &mut u32,
    ) -> Option<Block> {
        let chance = match self {
            Self::SharedParameter if protected => return None,
            Self::SharedParameter => kart.and_then(|b| b.chance.get("useTwoRocket").copied()),
            // Preserve the kart roll even when its individual row lacks the
            // column. Active shields win but don't suppress these draws.
            Self::SeparateResistance => kart.map(|b| b.chance.get("rocket").copied().unwrap_or(0)),
        };
        let pet = pet.filter(|_| item != Item::GoldRocket);
        self.checks(chance.map(f64::from), pet.map(f64::from))
            .find(|&(_, p)| f64::from(roll(rng, 100)) < p)
            .filter(|_| !protected)
            .map(|(kind, _)| kind)
    }
}

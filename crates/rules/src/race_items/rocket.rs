//! The firing kart and the struck kart consult different parts of the item table.
use super::{roll, Bonus, Item};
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

/// Only direct ordinary and coke rockets use this equipment check.
/// The pet rolls first. A kart row still spends its roll if its column is
/// missing, and an active shield wins without suppressing either draw.
pub(super) fn block(
    kart: Option<&Bonus>,
    pet: Option<u32>,
    protected: bool,
    rng: &mut u32,
) -> Option<Block> {
    let block = if pet.is_some_and(|p| roll(rng, 100) < p) {
        Block::Pet
    } else if kart.is_some_and(|b| b.applies("rocket", roll(rng, 100))) {
        Block::Kart
    } else {
        return None;
    };
    (!protected).then_some(block)
}

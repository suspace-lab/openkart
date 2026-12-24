//! The firing kart and the struck kart consult different parts of the item table.
use super::{roll, Bonus, Item};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    Kart,
    Pet,
}

pub(super) fn double_launch(item: Item, kart: Option<&Bonus>, rng: &mut u32) -> bool {
    if item == Item::Rocket {
        // Ordinary launch checks presence, including an explicit zero, without a draw.
        return kart.is_some_and(|b| b.chance.contains_key("useTwoRocket"));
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

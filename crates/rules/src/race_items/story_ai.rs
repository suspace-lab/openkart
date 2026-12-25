//! P3563 story stages schedule one NPC action for the whole field.
use super::{
    Item::{self, *},
    Racer,
};
use serde::Serialize;

// The order is also the order of the cumulative draw. The mission list maps
// "Cloud2" to 0, not 114. Mine has no entry in the restricted list.
const TABLE: [(Item, u32, &str); 10] = [
    (Cloud2, 10, ""),
    (Ufo, 3, "Ufo"),
    (Devil, 4, "Devil"),
    (WaterFly, 7, "WaterFly"),
    (Rocket, 13, "Rocket"),
    (Banana, 8, "Banana"),
    (WaterBomb, 11, "WaterBomb"),
    (Shield, 7, "Shield"),
    (Mine, 5, ""),
    (Booster, 15, "Booster"),
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct StoryAi {
    level: u32,
    weights: [u32; 10],
    anchor: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Launch {
    pub actor: usize,
    pub item: Item,
    pub target: usize,
}

pub(super) fn story_roll(seed: &mut u32, bound: u32) -> u32 {
    *seed = seed.wrapping_mul(214013).wrapping_add(2531011);
    (*seed >> 16 & 0x7fff) % bound
}

impl StoryAi {
    pub fn new(level: u16, free: bool, list: &str) -> Self {
        let weights = TABLE.map(|(_, weight, key)| {
            if free || (!key.is_empty() && list.split(';').any(|s| s == key)) {
                weight
            } else {
                0
            }
        });
        Self {
            level: level.into(),
            weights,
            anchor: 0,
        }
    }

    pub fn items(&self) -> impl Iterator<Item = Item> + '_ {
        TABLE
            .iter()
            .zip(self.weights)
            .filter_map(|(&(item, _, _), w)| (self.level > 0 && w > 0).then_some(item))
    }

    pub(super) fn decide(&mut self, now: u32, field: &[Racer], seed: &mut u32) -> Option<Launch> {
        let n = field.len();
        if self.level == 0 || n < 2 {
            return None;
        }
        if self.anchor == 0 {
            self.anchor = now;
        }
        if now.wrapping_sub(self.anchor) <= 3000 {
            return None;
        }
        self.anchor = now;

        // Advance the race's reproducible state with the client's CRT generator.
        let mut draw = |bound: u32| story_roll(seed, bound);
        if draw(100) > 20 * self.level + 20 {
            return None;
        }
        let mut order: Vec<_> = (0..n).collect();
        order.sort_by(|&a, &b| field[b].distance.total_cmp(&field[a].distance));
        let mut rank = [0usize; 8];
        for (place, &index) in order.iter().enumerate() {
            rank[index] = place;
        }
        let mut actors = [0; 8];
        for i in 1..n {
            let gap = rank[0].abs_diff(rank[i]) as u32;
            actors[i] = (8 - gap) * if gap == 1 { self.level } else { 1 };
        }
        let actor = choose(&actors, &mut draw)?;
        let mut target = 0;
        if draw(100) >= 40 + 10 * self.level && n > 2 {
            target = 1 + draw((n - 1) as u32) as usize;
            if target == actor {
                target = 1 + target % (n - 1);
            }
        }
        let mut weights = self.weights;
        for ((item, _, _), w) in TABLE.into_iter().zip(&mut weights) {
            let behind = rank[target] > rank[actor];
            match item {
                WaterFly | WaterBomb | Rocket if behind => *w = 0,
                Cloud2 | Banana | Mine if !behind => *w = 0,
                Ufo if target == 0 && rank[0] == 0 && *w != 0 => *w += 4 * self.level + 4,
                _ => {}
            }
        }
        let item = TABLE[choose(&weights, &mut draw)?].0;
        let target = match item {
            Rocket => target,
            WaterFly => order[rank[actor] - 1],
            Ufo if order[0] == actor => return None,
            Ufo => order[0],
            _ => actor,
        };
        Some(Launch {
            actor,
            item,
            target,
        })
    }
}

fn choose(weights: &[u32], draw: &mut impl FnMut(u32) -> u32) -> Option<usize> {
    let total = weights.iter().sum();
    if total == 0 {
        return None;
    }
    let mut roll = draw(total);
    weights.iter().position(|&weight| {
        if roll < weight {
            return true;
        }
        roll -= weight;
        false
    })
}

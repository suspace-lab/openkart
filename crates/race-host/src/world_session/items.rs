//! One slot per racer. Box index is its stable ID. All deadlines use grid steps.
use super::*;
use crate::story::items::{diff, draw, impact_rolls, roll, shield_blocks};
use std::hash::{Hash, Hasher};

const RESPAWN: u64 = 125;
const FLIGHT: u64 = 16;
const SHIELD: u64 = 125;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Shield,
    Rocket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Outcome {
    Pickup(u32),
    Cast,
    Hit,
    Blocked,
    Miss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ItemEvent {
    pub id: u64,
    pub owner: u8,
    pub target: u8,
    pub item: Item,
    pub outcome: Outcome,
    /// Originating cast event, for impact reconciliation.
    pub cast: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Inventory {
    pub slot: Option<Item>,
    pub shield_until: u64,
    pub hit_until: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Flight {
    id: u64,
    owner: usize,
    target: usize,
    impact: u64,
    item: Item,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemState {
    pub cars: Vec<Inventory>,
    pub ready: Vec<u64>,
    pub rng: u32,
    pub events: Vec<ItemEvent>,
    pub last_resolved: Option<u64>,
    flights: std::collections::VecDeque<Flight>,
}

impl ItemState {
    /// Cast ID, owner and target grid indices, and impact step in queue order.
    pub fn flights(&self) -> impl Iterator<Item = (u64, usize, usize, u64)> + '_ {
        self.flights
            .iter()
            .map(|f| (f.id, f.owner, f.target, f.impact))
    }
    // Local corruption check for opaque snapshots, including RNG and inventory
    // values that have no invalid bit patterns. Never used as a wire digest.
    pub(super) fn checksum(&self, step: u32) -> u64 {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        step.hash(&mut hash);
        self.hash(&mut hash);
        hash.finish()
    }
    pub(super) fn validate(&self, saved: &RaceCheckpoint) -> bool {
        let n = saved.header.roster.entries().len();
        let step = u64::from(saved.grid.steps());
        self.cars.len() == n
            && self.ready.iter().all(|&t| t < step + RESPAWN)
            && self
                .cars
                .iter()
                .all(|c| c.shield_until < step + SHIELD && c.hit_until < step + FLIGHT)
            && self.flights.iter().all(|f| {
                f.owner < n
                    && f.target < n
                    && f.impact >= step
                    && f.impact < step + FLIGHT
                    && f.impact == (f.id >> 32) + FLIGHT
                    && self.last_resolved.is_none_or(|id| id < f.id)
            })
            && self
                .flights
                .iter()
                .zip(self.flights.iter().skip(1))
                .all(|(a, b)| a.id < b.id)
            && self.events.iter().enumerate().all(|(i, e)| {
                step > 0 && e.id == ((step - 1) << 32) | (saved.grid.event_count() + i) as u64
            })
            && Some(self.checksum(saved.grid.steps())) == saved.item_checksum
    }

    pub(super) fn advance(
        &mut self,
        boxes: &[[f64; 3]],
        roster: &Roster,
        batch: &[StepInput],
        frames: &[RolloutFrame],
        eligible: [bool; 8],
        offset: usize,
    ) -> [bool; 8] {
        let now = batch[0].step;
        let mut hit = [false; 8];
        let entries = roster.entries();
        self.events.clear();
        let mut emit = |owner: usize, target: usize, item, outcome, cast| {
            let id = (now << 32) | (offset + self.events.len()) as u64;
            self.events.push(ItemEvent {
                id,
                owner: entries[owner].slot,
                target: entries[target].slot,
                item,
                outcome,
                cast,
            });
            id
        };
        let mut picked = [false; 8];
        for (i, c) in self.cars.iter_mut().enumerate() {
            if !eligible[i] || c.hit_until <= now {
                c.hit_until = 0;
            }
            if c.shield_until <= now {
                c.shield_until = 0;
            }
        }
        for (j, &pos) in boxes.iter().enumerate() {
            if self.ready[j] > now {
                continue;
            }
            let winner = frames
                .iter()
                .enumerate()
                .filter(|(i, _)| eligible[*i] && self.cars[*i].slot.is_none())
                .map(|(i, f)| (i, diff(f.position, pos)))
                .filter(|(_, d)| *d <= 4.)
                .min_by(|(i, a), (k, b)| {
                    a.total_cmp(b).then(entries[*i].slot.cmp(&entries[*k].slot))
                });
            if let Some((i, _)) = winner {
                let (index, _) = draw(&mut self.rng, 2);
                let item = [Item::Shield, Item::Rocket][index];
                self.cars[i].slot = Some(item);
                self.ready[j] = now + RESPAWN;
                picked[i] = true;
                emit(i, i, item, Outcome::Pickup(j as u32), None);
            }
        }
        for (i, input) in batch.iter().enumerate() {
            if !eligible[i]
                || picked[i]
                || !input
                    .frame()
                    .edges
                    .iter()
                    .any(|e| e.action as u32 == crate::action::SWAP_SLOT && e.down != 0.)
            {
                continue;
            }
            let Some(item) = self.cars[i].slot else {
                continue;
            };
            let target = match item {
                Item::Shield => {
                    self.cars[i].shield_until = now + SHIELD;
                    i
                }
                Item::Rocket => {
                    let Some(t) = (0..frames.len())
                        .filter(|&k| {
                            k != i
                                && eligible[k]
                                && roster.teams().is_none_or(|ids| ids[i] != ids[k])
                        })
                        .max_by(|&a, &b| {
                            frames[a]
                                .continuous_distance
                                .total_cmp(&frames[b].continuous_distance)
                                .then(b.cmp(&a))
                        })
                    else {
                        continue;
                    };
                    t
                }
            };
            self.cars[i].slot = None;
            roll(&mut self.rng, 100);
            let id = emit(i, target, item, Outcome::Cast, None);
            self.flights.push_back(Flight {
                id,
                owner: i,
                target,
                impact: now + FLIGHT,
                item,
            });
        }
        // Constant flight time preserves cast order. Consume each due cast once,
        // including shield animations and misses, keeping story entropy aligned.
        while self.flights.front().is_some_and(|f| f.impact <= now) {
            let f = self.flights.pop_front().unwrap();
            self.last_resolved = Some(f.id);
            impact_rolls(&mut self.rng);
            if f.item == Item::Shield {
                continue;
            }
            let c = &mut self.cars[f.target];
            let result = if !eligible[f.target] {
                Outcome::Miss
            } else if shield_blocks(c.shield_until, now) {
                c.shield_until = 0;
                Outcome::Blocked
            } else if c.hit_until > now {
                Outcome::Miss
            } else {
                hit[f.target] = true;
                c.hit_until = now + FLIGHT;
                Outcome::Hit
            };
            emit(f.owner, f.target, f.item, result, Some(f.id));
        }
        hit
    }
}

impl WorldSession {
    /// Supply ordered world-space box centers. SWAP_SLOT down uses the held item.
    pub fn enable_items(&mut self, seed: u32, boxes: Vec<[f64; 3]>) -> Result<(), String> {
        use sha2::{Digest, Sha256};
        self.ready()?;
        if self.steps() != 0
            || self.items.is_some()
            || boxes.is_empty()
            || boxes.len() > 4096
            || boxes.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("Invalid or already published item configuration".into());
        }
        let mut hash = Sha256::new();
        for x in boxes.iter().flatten() {
            hash.update(x.to_le_bytes());
        }
        self.header
            .simulation
            .push_str(&format!("+items-v1-{:x}", hash.finalize()));
        self.header.seeds.push(("items-v1".into(), seed.into()));
        self.items = Some(ItemState {
            cars: vec![Inventory::default(); self.roster().entries().len()],
            ready: vec![0; boxes.len()],
            rng: seed,
            events: vec![],
            flights: Default::default(),
            last_resolved: None,
        });
        self.boxes = boxes;
        Ok(())
    }
    pub fn items(&self) -> Option<&ItemState> {
        self.items.as_ref()
    }
}

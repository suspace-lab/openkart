//! The grid adapter translates fixed-step controls and physical reactions.
//! The item rules and the rendered stages are also used by scenario drivers.
use super::*;
use crate::host::session::ItemParameters;
use crate::story::items::{
    game::{Action, Racer},
    kart_pose,
    motion::MotionBank,
    RaceItems,
};
pub use crate::story::items::{
    game::{Inventory, Item, ItemEvent, ItemState, Outcome},
    ItemView,
};
use openkart_simulation::race_driver::ItemReaction;

/// Simulation version for item agreement and recording admission.
pub const VERSION_TAG: &str = "+items-v3-";

pub(super) struct Source {
    pub rider: crate::story::items::Rider,
    pub path: std::path::PathBuf,
    pub region: crate::Region,
    pub track: String,
    pub kart: String,
    pub parameters: Result<ItemParameters, &'static str>,
}
pub(super) struct Field {
    pub bank: RaceItems,
    pub parameters: ItemParameters,
    pub motion: MotionBank,
}

impl ItemState {
    pub(super) fn validate(&self, saved: &RaceCheckpoint) -> bool {
        let n = saved.header.roster.entries().len();
        let step = u64::from(saved.grid.steps());
        self.cars.len() == n
            && self
                .casts
                .iter()
                .all(|c| c.target < n && c.owner < n && c.start <= c.impact)
            && self.events.iter().enumerate().all(|(i, e)| {
                step > 0 && e.id == ((step - 1) << 32) | (saved.grid.event_count() + i) as u64
            })
            && self
                .checksum(saved.grid.steps())
                .is_ok_and(|hash| Some(hash) == saved.item_checksum)
    }

    pub(super) fn advance(
        &mut self,
        field: &Field,
        roster: &Roster,
        batch: &[StepInput],
        frames: &[RolloutFrame],
        eligible: [bool; 8],
        offset: usize,
        stunned: [bool; 8],
        sample: &mut dyn FnMut(usize, f64) -> Result<[f64; 3], &'static str>,
    ) -> Result<Vec<(usize, ItemReaction)>, &'static str> {
        let step = batch[0].step;
        let now = (step * crate::TICK_MS as u64) as u32;
        for c in &mut self.casts {
            if c.hit && c.impact_anchor.is_some() && !stunned[c.target] {
                c.end = c.end.min(now);
            }
        }
        self.release_finished(now);
        let cars = frames
            .iter()
            .enumerate()
            .map(|(i, f)| Racer {
                slot: roster.entries()[i].slot,
                team: roster.teams().map(|teams| teams[i]),
                pos: f.position,
                anchor: kart_pose(f.position, f.right, f.forward, f.up),
                distance: f.continuous_distance,
                active: eligible[i],
                pressed: pressed(&batch[i]),
                held: batch[i].held & (32 | 128) != 0,
                cancel: batch[i].frame().cancel
                    || matches!(
                        batch[i].decision,
                        crate::host::session::inputs::Decision::Release
                    ),
                parameters: field.parameters,
                balloon: field.bank.balloon,
            })
            .collect::<Vec<_>>();
        let actions = self.tick(&field.bank, &cars, now, step, offset, sample)?;
        Ok(actions
            .into_iter()
            .filter_map(|action| {
                Some(match action {
                    Action::Boost(i, life_ms) => (i, ItemReaction::Boost { life_ms }),
                    Action::Pull(i, velocity) => (i, ItemReaction::Pull { velocity }),
                    Action::Impact(index) => {
                        let c = &self.casts[index];
                        (
                            c.target,
                            field.motion.command(
                                &c.name,
                                c.phase,
                                frames[c.target].time_ms as u32,
                                c.end - c.impact,
                            ),
                        )
                    }
                    Action::Balloon(..) => return None,
                })
            })
            .collect())
    }
}
pub(super) fn pressed(input: &StepInput) -> bool {
    input
        .frame()
        .edges
        .iter()
        .any(|e| crate::host::session::action::uses_item(e.action as u32) && e.down != 0.)
}

impl RaceItems {
    pub(crate) fn simulation_suffix(&self, parameters: ItemParameters) -> Result<String, String> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for x in self.cubes.iter().flat_map(|c| c.pos) {
            hash.update(x.to_le_bytes());
        }
        hash.update(serde_json::to_vec(&parameters).map_err(|e| e.to_string())?);
        hash.update(self.rules_fingerprint()?);
        Ok(format!("{VERSION_TAG}{:x}", hash.finalize()))
    }
}

impl WorldSession {
    /// Empty placement lists use the course's own item cubes.
    pub fn enable_items(&mut self, seed: u32, boxes: Vec<[f64; 3]>) -> Result<(), String> {
        self.ready()?;
        if self.steps() != 0
            || self.items.is_some()
            || boxes.len() > 4096
            || boxes.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("Invalid or already published item configuration".into());
        }
        let source = &self.item_source;
        let parameters = source.parameters?;
        let n = self.roster().entries().len();
        let mut client = crate::assets::Client::open_with_region(&source.path, source.region)?;
        let mut bank = RaceItems::field(
            &mut client,
            &source.track,
            &source.kart,
            n,
            &boxes,
            self.roster().teams().is_some(),
        )?;
        if bank.cubes.is_empty() || bank.cubes.len() > 4096 {
            return Err("Expected 1..4096 item boxes".into());
        }
        bank.equip(source.rider, n);
        let mut motion = MotionBank::from_items(&bank);
        motion.install(&mut self.grid)?;
        self.boxes = bank.cubes.iter().map(|c| c.pos).collect();
        self.header
            .simulation
            .push_str(&bank.simulation_suffix(parameters)?);
        self.header.seeds.push(("items-v1".into(), seed.into()));
        self.items = Some(ItemState::new(n, self.boxes.len(), seed));
        self.item_field = Some(Box::new(Field {
            bank,
            parameters,
            motion,
        }));
        Ok(())
    }
    pub fn items(&self) -> Option<&ItemState> {
        self.items.as_ref()
    }
}

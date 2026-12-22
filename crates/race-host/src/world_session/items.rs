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
pub const VERSION_TAG: &str = "+items-v4-";

pub(super) struct Source {
    pub rider: crate::story::items::Rider,
    pub path: std::path::PathBuf,
    pub region: crate::Region,
    pub track: String,
    pub kart: Option<u16>,
    pub start: openkart_simulation::race_driver::StartBoost,
    pub parameters: Result<ItemParameters, &'static str>,
}
pub(super) struct Field {
    pub seed: u32,
    pub digest: sha2::digest::Output<sha2::Sha256>,
    pub bank: openkart_rules::race_items::ItemRules,
    pub parameters: ItemParameters,
    pub motion: MotionBank,
}

pub(super) fn validate(state: &ItemState, saved: &RaceCheckpoint) -> bool {
    let n = saved.header.roster.entries().len();
    let step = u64::from(saved.grid.steps());
    state.cars.len() == n
        && state
            .casts
            .iter()
            .all(|c| c.target < n && c.owner < n && c.start <= c.impact)
        && state.events.iter().enumerate().all(|(i, e)| {
            step > 0 && e.id == ((step - 1) << 32) | (saved.grid.event_count() + i) as u64
        })
        && state
            .checksum(saved.grid.steps())
            .is_ok_and(|hash| Some(hash) == saved.item_checksum)
}

pub(super) fn advance(
    state: &mut ItemState,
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
    for c in &mut state.casts {
        if c.hit && c.impact_anchor.is_some() && !stunned[c.target] {
            c.end = c.end.min(now);
        }
    }
    for (i, input) in batch.iter().enumerate() {
        if !input.frame().cancel {
            for edge in &input.frame().edges {
                if edge.down != 0. {
                    state.talisman_press(i, edge.action as u32, now);
                }
            }
        }
    }
    state.release_finished(now);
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
    let actions = state.tick(&field.bank, &cars, now, step, offset, sample)?;
    Ok(actions
        .into_iter()
        .filter_map(|action| {
            Some(match action {
                Action::Boost(i, life_ms) => (i, ItemReaction::Boost { life_ms }),
                Action::Pull(i, force) => (i, ItemReaction::Pull { force }),
                Action::Impact(index) => {
                    let c = &state.casts[index];
                    (
                        c.target,
                        field.motion.command(
                            &c.name,
                            c.phase,
                            frames[c.target].time_ms as u32,
                            c.end.saturating_sub(now),
                        ),
                    )
                }
                Action::Balloon(..) => return None,
            })
        })
        .collect())
}
pub(super) fn pressed(input: &StepInput) -> bool {
    input
        .frame()
        .edges
        .iter()
        .any(|e| crate::host::session::action::uses_item(e.action as u32) && e.down != 0.)
}

impl RaceItems {
    pub(crate) fn item_digest(
        &self,
        parameters: ItemParameters,
    ) -> Result<sha2::digest::Output<sha2::Sha256>, String> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for x in self.rules.cubes.iter().flatten() {
            hash.update(x.to_le_bytes());
        }
        hash.update(serde_json::to_vec(&parameters).map_err(|e| e.to_string())?);
        hash.update(self.rules_fingerprint()?);
        Ok(hash.finalize())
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
        let source = self
            .item_source
            .as_ref()
            .ok_or("unsupported_feature: content items")?;
        let parameters = source.parameters?;
        let n = self.roster().entries().len();
        let mut client = crate::assets::Client::open_with_region(&source.path, source.region)?;
        let mut bank = RaceItems::field_for_kart(
            &mut client,
            &source.track,
            source.kart.ok_or("missing kart item identity")?,
            n,
            &boxes,
            self.roster().teams().is_some(),
            crate::story::items::Purpose::Grid,
        )?;
        if bank.rules.cubes.is_empty() || bank.rules.cubes.len() > 4096 {
            return Err("Expected 1..4096 item boxes".into());
        }
        bank.equip(source.rider, n)?;
        let digest = bank.item_digest(parameters)?;
        let mut motion = bank.motion;
        motion.install(&mut self.grid)?;
        self.grid.configure_item_start(source.start)?;
        self.items = Some(ItemState::new(n, bank.rules.cubes.len(), seed));
        self.rules.items = Some(Box::new(Field {
            seed,
            digest,
            bank: bank.rules,
            parameters,
            motion,
        }));
        self.rules.encode(&mut self.header);
        Ok(())
    }
    pub fn items(&self) -> Option<&ItemState> {
        self.items.as_ref()
    }
}

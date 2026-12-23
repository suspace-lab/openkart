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

pub(super) struct Source {
    pub rider: crate::item_tables::Rider,
    pub path: std::path::PathBuf,
    pub region: crate::Region,
    pub track: String,
    pub kart: Option<u16>,
    pub start: openkart_simulation::race_driver::StartBoost,
    pub parameters: Result<ItemParameters, &'static str>,
}
pub(super) struct Field {
    pub seed: u32,
    pub bank: openkart_rules::race_items::ItemRules,
    pub parameters: Vec<ItemParameters>,
    pub(super) balloons: Vec<Option<(u32, u32)>>,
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
    sample: &mut dyn openkart_rules::race_items::ItemCourse,
) -> Result<Vec<(usize, ItemReaction)>, &'static str> {
    let step = batch[0].step;
    // Step one prepares the countdown. The transition to two displays 3.
    if frames
        .first()
        .is_some_and(|f| f.phase == 1 && f.countdown_step == 2)
    {
        state.grant_opening_items(&field.bank);
    }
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
            parameters: field.parameters[i],
            balloon: field.balloons[i],
        })
        .collect::<Vec<_>>();
    let actions = state.tick_on_course(&field.bank, &cars, now, step, offset, sample)?;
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

/// World-space positions in pickup resolution order, shared by physics and display.
pub(crate) fn layout_digest(points: impl IntoIterator<Item = [f64; 3]>) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"openkart.layout/1\0");
    for point in points {
        for x in point {
            hash.update(x.to_le_bytes());
        }
    }
    hash.finalize().into()
}

impl RaceItems {
    pub(crate) fn item_digest(
        &self,
        parameters: ItemParameters,
        start: openkart_simulation::race_driver::StartBoost,
    ) -> Result<[u8; 32], String> {
        use sha2::{Digest, Sha256};
        // The grid installs these item-specific words after the common speed
        // vehicle digest was frozen. Hash exactly the values sent to the grid.
        let mut hash = Sha256::new();
        hash.update(b"openkart.items/1\0");
        hash.update(layout_digest(self.rules.cubes.iter().copied()));
        hash.update(start.duration_ms.to_le_bytes());
        hash.update(start.forward_accel.to_le_bytes());
        hash.update(serde_json::to_vec(&parameters).map_err(|e| e.to_string())?);
        hash.update(Sha256::digest(self.rules_fingerprint()?));
        Ok(hash.finalize().into())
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
            .ok_or("Missing item tables, kart item identities and motion rules")?;

        let n = self.roster().entries().len();
        if !self.peer_sources.is_empty() && self.peer_sources.len() + 1 != n {
            return Err("Missing peer item parameters".into());
        }
        let mut client = crate::assets::Client::open_with_region(&source.path, source.region)?;
        let rows: Vec<_> = (0..n)
            .map(|i| {
                if i == 0 || self.peer_sources.is_empty() {
                    source
                } else {
                    &self.peer_sources[i - 1]
                }
            })
            .collect();
        let parameters = rows
            .iter()
            .map(|row| row.parameters)
            .collect::<Result<Vec<_>, _>>()?;
        let starts = rows.iter().map(|row| row.start).collect::<Vec<_>>();
        let balloons = rows.iter().map(|row| row.rider.balloon).collect::<Vec<_>>();
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            &source.track,
            rows.iter()
                .map(|r| r.kart.ok_or("missing kart item identity"))
                .collect::<Result<Vec<_>, _>>()?,
            &boxes,
            self.roster().teams().is_some(),
            crate::story::items::Purpose::Grid,
        )?;
        if bank.rules.cubes.is_empty() || bank.rules.cubes.len() > 4096 {
            return Err("Expected 1..4096 item boxes".into());
        }
        bank.equip(source.rider, 1)?;
        for (i, row) in rows.iter().enumerate().skip(1) {
            row.rider.apply_to_slot(&mut bank.rules, i)?;
        }
        let mut digest = bank.item_digest(parameters[0], source.start)?;
        if !self.peer_sources.is_empty() {
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new()
                .chain_update(b"openkart.items.grid/1\0")
                .chain_update(digest);
            for (&start, (param, balloon)) in starts.iter().zip(parameters.iter().zip(&balloons)) {
                hash.update(start.duration_ms.to_le_bytes());
                hash.update(start.forward_accel.to_le_bytes());
                hash.update(serde_json::to_vec(&(param, balloon)).map_err(|e| e.to_string())?);
            }
            digest = hash.finalize().into();
        }
        let mut motion = bank.motion;
        motion.install(&mut self.grid)?;
        self.grid.configure_item_starts(&starts)?;
        self.items = Some(ItemState::new(n, bank.rules.cubes.len(), seed));
        self.header.rules.items = Some(crate::match_rules::ItemRules {
            revision: crate::match_rules::ITEM_REVISION,
            seed,
            layout: layout_digest(bank.rules.cubes.iter().copied()),
            digest,
        });
        self.item_field = Some(Box::new(Field {
            seed,
            bank: bank.rules,
            parameters,
            balloons,
            motion,
        }));
        Ok(())
    }
    pub fn items(&self) -> Option<&ItemState> {
        self.items.as_ref()
    }
}

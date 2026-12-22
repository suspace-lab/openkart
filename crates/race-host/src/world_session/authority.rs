//! In-process authority for one race. The host owns scheduling and
//! storage. Nothing here polls a clock, waits for I/O or opens a connection.
use super::*;
use crate::{host::inputs::RaceId, GateEvent};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub loading_steps: u32,
    pub grace_steps: u32,
    /// Inclusive committed step count including countdown. Once a car finishes,
    /// the normal finish window replaces this deadline.
    pub first_finish_steps: Option<u32>,
    pub finish_steps: u32,
}

/// Required gameplay agreement. Textures, UI, music and build labels are
/// deliberately absent. An empty seed list denotes no random streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub roster: Roster,
    pub protocol: u32,
    pub simulation: String,
    pub tick_ms: u32,
    pub seeds: Vec<(String, u64)>,
    pub laps: u32,
    pub track: String,
    pub dynamic: bool,
    pub contact: bool,
    pub items: bool,
    pub collision: [u8; 32],
    pub checkpoints: [u8; 32],
    pub vehicle: [u8; 32],
    pub rules: [u8; 32],
    pub policy: Policy,
    pub limits: Limits,
}

impl Manifest {
    pub fn requires_baselines(&self) -> bool {
        self.dynamic || self.contact || self.items || self.roster.teams().is_some()
    }
    fn update_rules(&mut self, world: &WorldSession) {
        self.contact = world.rules.contact;
        self.items = world.rules.items.is_some();
        self.simulation.clone_from(&world.header.simulation);
        self.seeds.clone_from(&world.header.seeds);
    }
    pub fn validate(&self, other: &Self) -> Result<(), String> {
        macro_rules! compare {
            ($($field:ident),+) => {$(
                if self.$field!=other.$field {
                    return Err(format!("Missing or incompatible {}",stringify!($field)));
                }
            )+}
        }
        compare!(
            roster,
            protocol,
            simulation,
            tick_ms,
            seeds,
            laps,
            track,
            dynamic,
            contact,
            items,
            collision,
            checkpoints,
            vehicle,
            rules,
            policy,
            limits
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Loading { deadline: u64 },
    Countdown { go: u64 },
    Racing,
    Settling,
    Settled,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Results {
    pub manifest: Manifest,
    pub steps: u32,
    pub finishers: Vec<GateEvent>,
    pub dnf: Vec<ParticipantId>,
    /// Winning team first. Empty for individual races.
    pub teams: Vec<TeamScore>,
}

/// Only the store issues a receipt. The same RaceId must resolve to the
/// original immutable result, including in the lost-acknowledgement case.
#[derive(Clone, Debug, PartialEq)]
pub struct Receipt(Arc<Results>);
impl Receipt {
    pub fn results(&self) -> &Results {
        &self.0
    }
}

#[derive(Default)]
pub struct MemoryResults(HashMap<RaceId, Receipt>);
impl MemoryResults {
    pub fn commit(&mut self, results: Arc<Results>) -> Result<Receipt, String> {
        let roster = &results.manifest.roster;
        if results.teams != teams::standings(roster, &results.finishers)?
            || (roster.teams().is_some()
                && (results.dnf.len() + results.finishers.len() != roster.entries().len()
                    || roster.entries().iter().any(|e| {
                        results.dnf.contains(&e.participant)
                            == results.finishers.iter().any(|f| f.slot == e.slot)
                    })))
        {
            return Err("Invalid team settlement".into());
        }
        let key = results.manifest.roster.race();
        let receipt = self
            .0
            .entry(key)
            .or_insert_with(|| Receipt(results.clone()));
        if receipt.0 != results {
            return Err("Conflicting result for RaceId".into());
        }
        Ok(receipt.clone())
    }
}

pub struct Authority {
    world: WorldSession,
    manifest: Manifest,
    loaded: [bool; 8],
    cursor: Cursor,
    frozen: Option<Arc<Results>>,
    receipt: Option<Receipt>,
    fault: Option<String>,
}

impl PreparedRace {
    /// Only for verifying pre-rider recordings. Live admission must still
    /// compare the full vehicle and equipment selection.
    pub fn legacy_recording_rules(&self) -> Result<[u8; 32], String> {
        use sha2::{Digest, Sha256};
        self.0.legacy()?;
        Ok(Sha256::digest(
            serde_json::to_vec(&(
                self.0.mode,
                self.0.speed,
                self.0.era,
                openkart_race_engine::GRID_COUNTDOWN_MS,
            ))
            .map_err(|e| e.to_string())?,
        )
        .into())
    }

    pub fn authority(
        &mut self,
        roster: Roster,
        policy: Policy,
        limits: Limits,
    ) -> Result<Authority, String> {
        use sha2::{Digest, Sha256};
        if limits.loading_steps == 0 {
            return Err("Invalid loading_steps".into());
        }
        if limits.first_finish_steps == Some(0) {
            return Err("Invalid first_finish_steps".into());
        }
        if let Ok(l) = self.0.legacy_mut() {
            l.preparation
                .as_mut()
                .ok_or("Missing preparation")?
                .authority
                .get_or_insert_default();
        }
        let world = self.world_session(roster.clone(), policy, None)?;
        let (collision, checkpoints, vehicle, dynamic, rules) = if let Some(c) = self.0.content() {
            let id = c.identity;
            (
                id.collision,
                id.checkpoints,
                id.vehicle,
                false,
                id.room_rules,
            )
        } else {
            let ([collision, checkpoints, vehicle], dynamic) = self
                .0
                .legacy()?
                .preparation
                .as_ref()
                .and_then(|p| p.authority.as_ref()?.get())
                .copied()
                .ok_or("Missing course digests")?;
            // Different karts and characters can share physics but change the
            // draw, defense and reward tables. Compare the agreed selection as
            // well as the physics digest, without including local profile data.
            let mut rules = Sha256::new();
            rules.update(
                serde_json::to_vec(&(
                    self.0.mode,
                    self.0.speed,
                    self.0.era,
                    openkart_race_engine::GRID_COUNTDOWN_MS,
                    &self.0.ids[1..],
                    self.0.loadout.kart_item_id,
                    self.0.loadout.rider.character,
                    &self.0.loadout.head_band,
                    &self.0.loadout.balloon,
                ))
                .map_err(|e| e.to_string())?,
            );
            // Preserve the original agreement bytes for rooms without these selectors.
            if let Some(goggle) = &self.0.loadout.goggle {
                rules.update(serde_json::to_vec(&("goggle", goggle)).map_err(|e| e.to_string())?);
            }
            if let Some(pet) = self.0.equipment.as_ref().and_then(|gear| gear.pet.as_ref()) {
                rules.update(serde_json::to_vec(&("pet", pet.id)).map_err(|e| e.to_string())?);
            }
            (
                collision,
                checkpoints,
                vehicle,
                dynamic,
                rules.finalize().into(),
            )
        };
        let header = &world.header;
        let manifest = Manifest {
            roster,
            protocol: header.format,
            simulation: header.simulation.clone(),
            tick_ms: header.tick_ms,
            seeds: header.seeds.clone(),
            laps: self.0.laps,
            dynamic,
            contact: world.rules.contact,
            items: world.rules.items.is_some(),
            track: self.0.ids[0].clone(),
            collision,
            checkpoints,
            vehicle,
            rules,
            policy,
            limits,
        };
        Ok(Authority {
            world,
            manifest,
            loaded: [false; 8],
            cursor: Cursor {
                phase: Phase::Preparing,
                dnf: [false; 8],
                next: 0,
                deadline: None,
            },
            frozen: None,
            receipt: None,
            fault: None,
        })
    }
}

// Loading is complete for every active branch. Never rewind a published result.
#[derive(Clone, Copy)]
pub(super) struct Cursor {
    phase: Phase,
    dnf: [bool; 8],
    next: u64,
    deadline: Option<u32>,
}

impl Authority {
    /// Bound local speculative work independently of the server admission
    /// window. The last confirmed step can lag behind real time after loss.
    pub const MAX_FORECAST_STEPS: u32 = 64;

    fn require_active(&self) -> Result<(), String> {
        match self.phase() {
            Phase::Countdown { .. } | Phase::Racing => Ok(()),
            _ => Err("Checkpoint requires an active race".into()),
        }
    }

    pub fn checkpoint(&self) -> Result<RaceCheckpoint, String> {
        self.require_active()?;
        let mut saved = self.world.checkpoint()?;
        saved.authority = Some(self.cursor);
        Ok(saved)
    }

    pub fn restore(&mut self, saved: &RaceCheckpoint) -> Result<(), String> {
        self.require_active()?;
        let cursor = saved.authority.ok_or("Missing authority state")?;
        self.world.restore(saved)?;
        self.cursor = cursor;
        Ok(())
    }

    /// Freeze the agreement before clients begin loading.
    pub fn enable_car_contact(&mut self) -> Result<(), String> {
        if self.cursor.phase != Phase::Preparing {
            return Err("Contact policy already published".into());
        }
        self.world.enable_car_contact()?;
        self.manifest.update_rules(&self.world);
        Ok(())
    }
    pub fn enable_items(&mut self, seed: u32, boxes: Vec<[f64; 3]>) -> Result<(), String> {
        if self.phase() != Phase::Preparing {
            return Err("Item policy already published".into());
        }
        self.world.enable_items(seed, boxes)?;
        self.manifest.update_rules(&self.world);
        Ok(())
    }
    pub fn observe(&mut self, id: ParticipantId) -> Result<crate::session::Observation, String> {
        self.world.observe(id)
    }
    pub fn finishers(&self) -> &[GateEvent] {
        self.world.finishers()
    }
    pub fn team_scores(&self) -> Result<Vec<TeamScore>, String> {
        self.world.team_scores()
    }
    pub fn items(&self) -> Option<&items::ItemState> {
        self.world.items()
    }
    pub fn contact_events(&self) -> &[crate::ContactEvent] {
        self.world.contact_events()
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn phase(&self) -> Phase {
        self.cursor.phase
    }
    pub fn steps(&self) -> u32 {
        self.world.steps()
    }
    pub fn diagnostic(&self) -> Option<&str> {
        self.fault.as_deref()
    }
    pub fn events(&self) -> &[GateEvent] {
        self.world.gate_events()
    }
    /// Local-only speculative branch. Preserve the committed grid, queues,
    /// inventory, contact state and clock. No events escape to the host.
    pub fn forecast(
        &mut self,
        commands: &[Vec<StepInput>],
        id: ParticipantId,
    ) -> Result<(Vec<RolloutFrame>, Option<f32>), String> {
        self.require_active()?;
        let index = self
            .manifest
            .roster
            .index(self.manifest.roster.race(), id)?;
        if commands.len() > Self::MAX_FORECAST_STEPS as usize {
            return Err("Forecast exceeds local prediction limit".into());
        }
        let base = self.world.checkpoint()?;
        let active = self.cursor.dnf.map(|d| !d);
        let result = commands
            .iter()
            .map(|inputs| {
                self.world
                    .advance_selected(inputs, false, false, |_| active)?;
                Ok(self.world.grid.frames()[index])
            })
            .collect::<Result<Vec<_>, String>>()
            .and_then(|frames| {
                let route = self.world.observe(id)?.ahead;
                let target = route[1].or(route[0]).or(route[2]).map(|p| p[0]);
                Ok((frames, target))
            });
        self.world.restore(&base)?;
        result
    }
    pub fn physics_time(&self) -> std::time::Duration {
        self.world.physics_time()
    }
    pub fn frames(&self) -> &[RolloutFrame] {
        self.world.grid.frames()
    }
    pub fn is_dnf(&self, id: ParticipantId) -> Result<bool, String> {
        Ok(self.cursor.dnf[self.world.roster().index(self.world.roster().race(), id)?])
    }

    pub fn begin_loading(&mut self, now: u64) -> Result<(), String> {
        if self.cursor.phase != Phase::Preparing || now < self.cursor.next {
            return Err("Cannot start loading".into());
        }
        let deadline = now
            .checked_add(self.manifest.limits.loading_steps.into())
            .ok_or("Loading deadline overflow")?;
        self.loaded.fill(false);
        self.cursor.next = now;
        self.cursor.phase = Phase::Loading { deadline };
        Ok(())
    }

    pub fn loading_timeout(&mut self, now: u64) -> Result<bool, String> {
        let Phase::Loading { deadline } = self.cursor.phase else {
            return Err("Not loading".into());
        };
        if now < self.cursor.next {
            return Err("Stale loading time".into());
        }
        self.cursor.next = now;
        if now >= deadline {
            self.cursor.phase = Phase::Preparing;
            self.loaded.fill(false);
            return Ok(true);
        }
        Ok(false)
    }

    /// The last ready call announces the common absolute GO step. Driving
    /// packets retain M0's local zero-based steps starting on the next tick.
    pub fn loaded(
        &mut self,
        now: u64,
        race: RaceId,
        id: ParticipantId,
        manifest: &Manifest,
    ) -> Result<Option<u64>, String> {
        let index = self.world.roster().index(race, id)?;
        if self.loading_timeout(now)? {
            return Err("Loading timed out".into());
        }
        self.loaded[index] = false;
        self.manifest.validate(manifest)?;
        self.loaded[index] = true;
        if !self.loaded[..self.world.roster().entries().len()]
            .iter()
            .all(|b| *b)
        {
            return Ok(None);
        }
        let first = now.checked_add(1).ok_or("Start step overflow")?;
        let delay = openkart_race_engine::GRID_COUNTDOWN_MS.div_ceil(self.manifest.tick_ms);
        let go = first.checked_add(delay.into()).ok_or("GO step overflow")?;
        self.cursor.next = first;
        self.cursor.phase = Phase::Countdown { go };
        Ok(Some(go))
    }

    pub fn advance(&mut self, race: RaceId, now: u64, inputs: &[StepInput]) -> Result<(), String> {
        self.advance_batch(race, now, inputs).map(drop)
    }

    /// Return the effective inputs in grid order after a successful commit.
    /// A missing packet has a decision even when its held mask is zero.
    pub fn advance_batch(
        &mut self,
        race: RaceId,
        now: u64,
        inputs: &[StepInput],
    ) -> Result<Vec<StepInput>, String> {
        if race != self.world.roster().race() {
            return Err("Wrong race".into());
        }
        let racing = match self.cursor.phase {
            Phase::Countdown { go } => now >= go,
            Phase::Racing => true,
            _ => return Err("Race is not running".into()),
        };
        if now != self.cursor.next {
            return Err("Wrong authority step".into());
        }
        let next = now.checked_add(1).ok_or("Authority step exhausted")?;
        for input in inputs {
            if self.is_dnf(input.participant)? {
                return Err("Retired participant".into());
            }
        }
        let count = self.manifest.roster.entries().len();
        let mut dnf = self.cursor.dnf;
        let grace = u64::from(self.manifest.limits.grace_steps);
        let race_ticks = self.steps().saturating_add(1).saturating_sub(
            openkart_race_engine::GRID_COUNTDOWN_MS.div_ceil(self.manifest.tick_ms),
        );
        let finished: [bool; 8] =
            std::array::from_fn(|i| self.frames().get(i).is_some_and(|f| f.finish_ms.is_some()));
        let deadline = self
            .cursor
            .deadline
            .is_some_and(|end| self.steps().saturating_add(1) >= end);
        let result = self.world.advance_selected(
            inputs,
            deadline,
            self.manifest.limits.finish_steps == 0,
            |queue| {
                if racing && u64::from(race_ticks) > grace {
                    for i in 0..count {
                        if !finished[i] && queue.missing_steps(i) > grace {
                            dnf[i] = true;
                        }
                    }
                }
                dnf.map(|out| !out)
            },
        );
        let batch = result.map_err(|reason| {
            if self.world.failed {
                self.cursor.phase = Phase::Failed;
                self.fault = Some(format!("Race {} step {}: {reason}", race.0, self.steps()));
            }
            reason
        })?;
        self.cursor.next = next;
        self.cursor.dnf = dnf;
        if racing {
            self.cursor.phase = Phase::Racing;
        }
        let steps = self.steps();
        if !self.world.finishers().is_empty() {
            self.cursor
                .deadline
                .get_or_insert(steps.saturating_add(self.manifest.limits.finish_steps));
        }
        // Check after accepting this step's gates. A winner on the last
        // permitted step still opens the full finish window.
        let expired = self
            .cursor
            .deadline
            .or(self.manifest.limits.first_finish_steps)
            .is_some_and(|end| steps >= end);
        if super::classify(self.world.grid.frames(), &mut self.cursor.dnf, expired) {
            let dnf = self
                .manifest
                .roster
                .entries()
                .iter()
                .zip(self.cursor.dnf)
                .filter_map(|(e, out)| out.then_some(e.participant))
                .collect();
            self.frozen = Some(Arc::new(Results {
                manifest: self.manifest.clone(),
                steps,
                finishers: self.world.finishers().to_vec(),
                teams: self.world.team_scores()?,
                dnf,
            }));
            self.cursor.phase = Phase::Settling;
        }
        Ok(batch)
    }

    /// Hand the owning value to storage outside the simulation loop. Failure
    /// leaves the exact same pending value available for retry. No durable WAL.
    pub fn pending(&self) -> Option<Arc<Results>> {
        self.frozen
            .as_ref()
            .filter(|_| self.cursor.phase == Phase::Settling)
            .cloned()
    }
    pub fn acknowledge(&mut self, receipt: Receipt) -> Result<&Receipt, String> {
        if self.frozen.as_ref() != Some(&receipt.0) {
            return Err("Foreign settlement receipt".into());
        }
        self.cursor.phase = Phase::Settled;
        Ok(self.receipt.get_or_insert(receipt))
    }
    pub fn receipt(&self) -> Option<&Receipt> {
        self.receipt.as_ref()
    }

    /// The host assigns a monotonically increasing ID across its rooms.
    pub fn rematch(&mut self, prepared: &mut PreparedRace, new_id: RaceId) -> Result<(), String> {
        if self.cursor.phase != Phase::Settled || new_id.0 <= self.manifest.roster.race().0 {
            return Err("Expected settled race and fresh RaceId".into());
        }
        let mut roster = Roster::new(new_id, self.manifest.roster.entries().to_vec())?;
        if let Some(ids) = self.manifest.roster.teams() {
            roster = roster.with_teams(ids.to_vec())?;
        }
        let mut next = prepared.authority(roster, self.manifest.policy, self.manifest.limits)?;
        if self.world.rules.contact {
            next.enable_car_contact()?;
        }
        if let Some(items) = &self.world.rules.items {
            next.enable_items(items.seed, items.bank.cubes.clone())?;
        }
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod m2_authority;
#[cfg(test)]
mod m4c_tests;

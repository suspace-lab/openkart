//! One fixed-step race. Frames and committed inputs use immutable grid order.
use crate::host::inputs::{Header, InputQueue, ParticipantId, Policy, Roster, StepInput};
use crate::{PreparedRace, RaceMode, RolloutFrame};
use openkart_race_engine::StaticGrid;
pub mod authority;
pub mod items;
mod teams;
pub use teams::TeamScore;

/// A personal finish does not end the field. Apply the deadline only after
/// accepting the current frame's gates, including a finish on the deadline.
pub(crate) fn classify(frames: &[RolloutFrame], dnf: &mut [bool; 8], expired: bool) -> bool {
    for (out, frame) in dnf.iter_mut().zip(frames) {
        if expired {
            *out = frame.finish_ms.is_none();
        }
    }
    !frames.is_empty()
        && frames
            .iter()
            .zip(dnf.iter())
            .all(|(frame, out)| *out || frame.finish_ms.is_some())
}

#[derive(Clone)]
pub enum WorldRecord {
    Step(Vec<StepInput>),
    Reset {
        step: u32,
        participant: ParticipantId,
        accepted: bool,
    },
}

pub struct WorldSession {
    items: Option<items::ItemState>,
    boxes: Vec<[f64; 3]>,
    item_source: items::Source,
    item_field: Option<Box<items::Field>>,
    grid: StaticGrid,
    inputs: InputQueue,
    header: Header,
    log: Option<Vec<WorldRecord>>,
    pending_delivery: bool,
    failed: bool,
}

impl PreparedRace {
    fn start_roster(
        &mut self,
        roster: &Roster,
    ) -> Result<(crate::HeadlessSession, Vec<(u8, [f64; 3])>), String> {
        let entries = roster.entries();
        let mut extra: Vec<_> = entries[1..]
            .iter()
            .map(|entry| (entry.slot, [0.; 3]))
            .collect();
        let session = self.session_for_grid(entries[0].slot, &mut extra)?;
        Ok((session, extra))
    }

    /// Preserve the original native frame and presentation APIs when a
    /// race gains more drivers. No socket or second simulation is needed.
    pub fn native_race(
        &mut self,
        roster: Roster,
        policy: Policy,
    ) -> Result<crate::HeadlessSession, String> {
        let (mut session, extra) = self.start_roster(&roster)?;
        let positions: Vec<_> = extra.into_iter().map(|(_, p)| p).collect();
        session.bind_roster(roster, policy, &positions)?;
        Ok(session)
    }

    /// All cars inherit this prepared kart. Supply a build identifier to capture
    /// effective batches in memory, or None to run without a recording.
    pub fn world_session(
        &mut self,
        roster: Roster,
        policy: Policy,
        capture: Option<String>,
    ) -> Result<WorldSession, String> {
        if self.0.story.is_some() || self.0.mode != RaceMode::TimeAttack {
            return Err("Shared grid requires ordinary time attack".into());
        }
        let entries = roster.entries();
        let (session, extra) = self.start_roster(&roster)?;
        let scene = (session.step_track_scene && session.track_scene_nodes > 0).then(|| {
            (
                session.track_scene,
                crate::host::session::track_scene_packet(
                    session.track_scene_nodes,
                    0.,
                    session.last.position,
                ),
            )
        });
        let log = capture.as_ref().map(|_| Vec::new());
        let build = capture.unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
        if build.is_empty() {
            return Err("Missing recording build".into());
        }
        let mut header = self.input_header(roster.clone(), policy, build)?;
        if let Some(ids) = roster.teams() {
            header.simulation.push_str("+teams-v1-");
            for id in ids {
                header.simulation.push(char::from(b'0' + id));
            }
        }
        let positions: Vec<_> = extra.into_iter().map(|(_, p)| p).collect();
        let slots: Vec<_> = entries.iter().map(|e| e.slot).collect();
        let grid = session
            .engine
            .into_course_grid(session.session, session.race, &positions, &slots, scene)
            .map_err(|e| e.to_string())?;
        Ok(WorldSession {
            items: None,
            boxes: vec![],
            item_field: None,
            item_source: items::Source {
                rider: crate::story::items::Rider::selected(
                    self.0.competition.record_metadata(),
                    self.0.visuals.as_ref().ok_or("Missing race assets")?,
                ),
                path: self.0.pack.directory.clone(),
                region: self.0.pack.region,
                track: self.0.ids[0].clone(),
                kart: self.0.ids[1].clone(),
                config: serde_json::json!({
                    "itemBoostMs":session.scenario_config["itemBoostMs"],
                    "animalBoostMs":session.scenario_config["animalBoostMs"],
                    "itemSlots":session.scenario_config["itemSlots"]
                }),
            },
            grid,
            inputs: InputQueue::new(roster, policy),
            header,
            log,
            pending_delivery: false,
            failed: false,
        })
    }
}

impl WorldSession {
    /// Opt in before the first advance. Replay with the same policy.
    pub fn enable_car_contact(&mut self) -> Result<(), String> {
        self.ready()?;
        let enabled = self.grid.car_contact_enabled();
        self.grid.enable_car_contact()?;
        if !enabled {
            let index = self
                .header
                .simulation
                .find("+items-v2-")
                .unwrap_or(self.header.simulation.len());
            self.header.simulation.insert_str(index, "+car-contact-v2");
        }
        Ok(())
    }
    pub fn contact_events(&self) -> &[crate::ContactEvent] {
        self.grid.contact_events()
    }
    pub fn roster(&self) -> &Roster {
        self.inputs.roster()
    }
    pub fn log(&self) -> Option<(&Header, &[WorldRecord])> {
        self.log.as_deref().map(|rows| (&self.header, rows))
    }
    pub fn steps(&self) -> u32 {
        self.grid.revision().simulation
    }
    pub fn generation(&self) -> u32 {
        self.grid.revision().generation
    }
    /// Project the selected actor's route against the last committed pose.
    pub fn observe(
        &mut self,
        participant: ParticipantId,
    ) -> Result<crate::session::Observation, String> {
        self.ready()?;
        if self.steps() == 0 {
            return Err("Advance the initial grid frame first".into());
        }
        let index = self.roster().index(self.roster().race(), participant)?;
        let points = self.grid.sample_ahead(index, crate::session::DISTANCES)?;
        Ok(crate::session::Observation::project(
            &self.grid.frames()[index],
            points,
        ))
    }
    /// Step numbers use the same zero-based convention as StepInput.
    pub fn gate_events(&self) -> &[crate::GateEvent] {
        self.grid.gate_events()
    }
    pub fn finishers(&self) -> &[crate::GateEvent] {
        self.grid.finishers()
    }
    /// Current totals from accepted ranks, in tie-break order.
    pub fn team_scores(&self) -> Result<Vec<TeamScore>, String> {
        teams::standings(self.roster(), self.finishers())
    }
    pub fn all_finished(&self) -> bool {
        self.grid.all_finished()
    }
    pub fn expired_events(&self) -> &[u32] {
        self.grid.expired_events()
    }
    pub fn physics_time(&self) -> std::time::Duration {
        self.grid.physics_time()
    }
    fn ready(&self) -> Result<(), String> {
        if self.failed {
            return Err("Rebuild failed grid".into());
        }
        if self.pending_delivery {
            return Err("Committed batch requires retry_delivery".into());
        }
        Ok(())
    }

    pub fn request_reset(&mut self, participant: ParticipantId) -> Result<bool, String> {
        self.ready()?;
        let index = self.roster().index(self.roster().race(), participant)?;
        self.failed = true;
        let accepted = self.grid.reset(index)?;
        self.failed = false;
        let step = self.steps();
        if let Some(records) = &mut self.log {
            records.push(WorldRecord::Reset {
                step,
                participant,
                accepted,
            });
        }
        Ok(accepted)
    }

    /// Submit zero or one packet per racer. Missing inputs follow the frozen policy.
    pub fn advance(&mut self, inputs: &[StepInput]) -> Result<&[RolloutFrame], String> {
        let batch = self.advance_selected(inputs, false, false, |_| [true; 8])?;
        if let Some(records) = &mut self.log {
            records.push(WorldRecord::Step(batch));
        }
        Ok(self.grid.frames())
    }

    fn advance_selected(
        &mut self,
        inputs: &[StepInput],
        deadline: bool,
        zero_window: bool,
        select: impl FnOnce(&InputQueue) -> [bool; 8],
    ) -> Result<Vec<StepInput>, String> {
        self.ready()?;
        let batch = self.inputs.freeze_batch(inputs)?;
        let active = select(&self.inputs);
        self.failed = true;
        let mut destinations = [None; 8];
        if let Some(state) = &self.items {
            for (i, c) in state.cars.iter().enumerate() {
                if !items::pressed(&batch[i]) {
                    continue;
                }
                let leader = self
                    .grid
                    .frames()
                    .iter()
                    .enumerate()
                    .filter(|(j, f)| active[*j] && f.finish_ms.is_none())
                    .max_by(|(j, a), (k, b)| {
                        a.continuous_distance
                            .total_cmp(&b.continuous_distance)
                            .then(k.cmp(j))
                    })
                    .map_or(i, |(j, _)| j);
                if let Some((owner, ahead)) = c.slot.and_then(|item| item.destination(i, leader)) {
                    destinations[i] =
                        self.grid.sample_ahead(owner, [ahead])?[0].map(|[x, y, z]| [x, -z, y]);
                }
            }
        }
        // Keep the original inputs for replay. Once bound to items the
        // press must not also consume a speed-race boost in the driver.
        let driving = self.items.as_ref().map(|_| {
            batch
                .iter()
                .map(|input| {
                    let mut f = input.frame().clone();
                    f.edges
                        .retain(|e| !crate::action::uses_item(e.action as u32));
                    f
                })
                .collect::<Vec<_>>()
        });
        self.grid.advance_item_interactions(
            batch
                .iter()
                .enumerate()
                .map(|(i, input)| driving.as_ref().map_or(input.frame(), |frames| &frames[i])),
            active,
            |frames, eligible, offset, stunned| {
                let Some(items) = &mut self.items else {
                    return Vec::new();
                };
                let end = deadline || (zero_window && frames.iter().any(|f| f.finish_ms.is_some()));
                items.advance(
                    self.item_field.as_ref().unwrap(),
                    self.inputs.roster(),
                    &batch,
                    frames,
                    if end { [false; 8] } else { eligible },
                    offset,
                    stunned,
                    destinations,
                )
            },
        )?;
        self.failed = false;
        Ok(batch)
    }

    pub fn advance_with(
        &mut self,
        inputs: &[StepInput],
        deliver: impl FnOnce(&[RolloutFrame]) -> Result<(), String>,
    ) -> Result<(), String> {
        self.advance(inputs)?;
        self.pending_delivery = true;
        self.retry_delivery(deliver)
    }

    pub fn retry_delivery(
        &mut self,
        deliver: impl FnOnce(&[RolloutFrame]) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.pending_delivery {
            return Err("No pending batch delivery".into());
        }
        deliver(self.grid.frames())?;
        self.pending_delivery = false;
        Ok(())
    }
}

#[cfg(test)]
mod m1_world;
#[cfg(test)]
mod m2_checkpoint;

/// Opaque same-world checkpoint. Keep the optional log prefix so returning
/// to a later sibling branch cannot splice together unrelated input logs.
#[derive(Clone)]
pub struct RaceCheckpoint {
    items: Option<items::ItemState>,
    item_checksum: Option<u64>,
    teams: Vec<TeamScore>,
    authority: Option<authority::Cursor>,
    grid: openkart_race_engine::GridCheckpoint,
    header: Header,
    inputs: InputQueue,
    log: Option<Vec<WorldRecord>>,
}
impl WorldSession {
    pub fn checkpoint(&self) -> Result<RaceCheckpoint, String> {
        self.ready()?;
        Ok(RaceCheckpoint {
            authority: None,
            items: self.items.clone(),
            item_checksum: self.items.as_ref().map(|s| s.checksum(self.steps())),
            teams: self.team_scores()?,
            grid: self.grid.checkpoint()?,
            header: self.header.clone(),
            inputs: self.inputs.clone(),
            log: self.log.clone(),
        })
    }

    pub fn restore(&mut self, saved: &RaceCheckpoint) -> Result<(), String> {
        self.ready()?;
        if self.header != saved.header || saved.inputs.roster() != self.roster() {
            return Err("Checkpoint roster or configuration mismatch".into());
        }
        if saved.teams != teams::standings(self.roster(), saved.grid.finishers())?
            || saved.items.is_some() != self.items.is_some()
            || saved
                .items
                .as_ref()
                .is_some_and(|i| i.ready.len() != self.boxes.len() || !i.validate(saved))
        {
            return Err("Invalid item or team checkpoint".into());
        }
        self.grid.restore(&saved.grid)?;
        self.items.clone_from(&saved.items);
        self.inputs.clone_from(&saved.inputs);
        self.log.clone_from(&saved.log);
        Ok(())
    }
}

#[cfg(test)]
mod m4b_contact;

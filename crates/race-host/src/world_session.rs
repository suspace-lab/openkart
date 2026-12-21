//! One fixed-step race. Frames and committed inputs use immutable grid order.
use crate::host::inputs::{Header, InputQueue, ParticipantId, Policy, Roster, StepInput};
use crate::{PreparedRace, RaceMode, RolloutFrame};
use openkart_race_engine::StaticGrid;

pub enum WorldRecord {
    Step(Vec<StepInput>),
    Reset {
        step: u32,
        participant: ParticipantId,
        accepted: bool,
    },
}

pub struct WorldSession {
    grid: StaticGrid,
    inputs: InputQueue,
    log: Option<(Header, Vec<WorldRecord>)>,
    pending_delivery: bool,
    failed: bool,
}

impl PreparedRace {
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
        let mut extra: Vec<_> = entries[1..]
            .iter()
            .map(|entry| (entry.slot, [0.; 3]))
            .collect();
        let session = self.session_for_grid(entries[0].slot, &mut extra)?;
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
        let log = match capture {
            Some(build) if !build.is_empty() => Some((
                self.input_header(roster.clone(), policy, build)?,
                Vec::new(),
            )),
            Some(_) => return Err("Missing recording build".into()),
            None => None,
        };
        let positions: Vec<_> = extra.into_iter().map(|(_, p)| p).collect();
        let slots: Vec<_> = entries.iter().map(|e| e.slot).collect();
        let grid = session
            .engine
            .into_course_grid(session.session, session.race, &positions, &slots, scene)
            .map_err(|e| e.to_string())?;
        Ok(WorldSession {
            grid,
            inputs: InputQueue::new(roster, policy),
            log,
            pending_delivery: false,
            failed: false,
        })
    }
}

impl WorldSession {
    pub fn roster(&self) -> &Roster {
        self.inputs.roster()
    }
    pub fn log(&self) -> Option<(&Header, &[WorldRecord])> {
        self.log.as_ref().map(|(h, rows)| (h, rows.as_slice()))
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
        if let Some((_, records)) = &mut self.log {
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
        self.ready()?;
        self.inputs.submit_batch(inputs)?;
        let batch = self.inputs.freeze()?;
        self.failed = true;
        self.grid.advance(batch.iter().map(StepInput::frame))?;
        self.failed = false;
        if let Some((_, records)) = &mut self.log {
            records.push(WorldRecord::Step(batch));
        }
        Ok(self.grid.frames())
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

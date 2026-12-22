//! Optional in-memory log at the engine commit boundary. Delivery may still fail.
use super::*;
use crate::host::{NativeSession, RaceEngine};
use crate::match_rules::MatchRules;
use openkart_race_core::protocol::ControlKind;

pub const INPUT_FORMAT: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub format: u32,
    pub build: String,
    pub resources: [u8; 32],
    pub rules: MatchRules,
    pub roster: Roster,
}

impl Header {
    pub fn validate(&self, other: &Self) -> Result<(), String> {
        // Build labels are diagnostic metadata only.
        if self.format != other.format {
            return Err("Incompatible input format".into());
        }
        self.rules.validate(&other.rules)?;
        if self.resources != other.resources {
            return Err("Incompatible race resources".into());
        }
        if self.roster != other.roster {
            return Err("Incompatible roster".into());
        }
        Ok(())
    }
}

/// Frozen by the loader, independent of the caller-supplied log and header.
pub(crate) struct InputBinding {
    pub resources: [u8; 32],
    pub rules: MatchRules,
}

impl crate::PreparedRace {
    /// Construct after session bootstrap, when the resolved driving parameters
    /// are available. Ordinary solo driving has no external random streams.
    pub fn input_header(
        &self,
        roster: Roster,
        policy: Policy,
        build: String,
    ) -> Result<Header, String> {
        let binding = self.input_binding()?;
        Ok(Header {
            format: INPUT_FORMAT,
            build,
            resources: binding.resources,
            rules: binding.rules.with_grid(&roster, policy),
            roster,
        })
    }

    pub(crate) fn input_binding(&self) -> Result<InputBinding, String> {
        let race = &self.0;
        let rules = MatchRules::solo(race);
        let resources = if let Some(c) = race.content() {
            c.identity.resources
        } else {
            let legacy = race.legacy()?;
            let cache = legacy.preparation.as_ref().ok_or("Missing preparation")?;
            if let Some(&resources) = cache.input_resources.get() {
                return Ok(InputBinding { resources, rules });
            }
            use sha2::{Digest, Sha256};
            let assets = legacy.visuals.as_ref().ok_or("Missing race assets")?;
            let parameters = cache
                .driving_parameters()
                .ok_or("Bootstrap a session first")?;
            let mut resources = Sha256::new();
            for asset in [&assets.track, &assets.kart, &assets.character] {
                resources.update(&asset.hash);
            }
            // Local recording inputs only. Never send private metadata to peers.
            resources.update(
                serde_json::to_vec(&(&legacy.competition, &race.ids, parameters))
                    .map_err(|error| error.to_string())?,
            );
            *cache
                .input_resources
                .get_or_init(|| resources.finalize().into())
        };
        Ok(InputBinding { resources, rules })
    }
}

#[derive(Debug)]
pub struct Record {
    pub operation: Operation,
    pub story_use: bool,
    pub story_held: u8,
    // Binary replies include lifecycle, input state, actions, route, pose and effects.
    pub(super) reply: Vec<f64>,
    velocity: Option<[f64; 3]>,
}

#[derive(Debug)]
pub struct InputLog {
    pub header: Header,
    pub records: Vec<Record>,
}

pub(in crate::host::session) struct Journal {
    log: InputLog,
    capture: bool,
    step: u64,
    seq: Option<u64>,
    held: u8,
}

impl Journal {
    pub(in crate::host::session) fn local(
        &self,
        packet: &[f64],
    ) -> Result<StepInput, &'static str> {
        let roster = &self.log.header.roster;
        let seq = self
            .seq
            .map_or(Some(0), |s| s.checked_add(1))
            .ok_or("Sequence exhausted")?;
        let mut input = StepInput::decode(
            roster.race(),
            roster.entries()[0].participant,
            self.step,
            seq,
            0,
            packet,
        )?;
        input.held = input.resulting_mask(self.held);
        Ok(input)
    }

    pub(in crate::host::session) fn commit(
        &mut self,
        operation: Operation,
        reply: Vec<f64>,
        story_use: bool,
        story_held: u8,
    ) {
        match &operation {
            Operation::Drive(input) => {
                self.step += 1;
                self.held = input.held;
                if let Decision::Received(seq) = input.decision {
                    self.seq = Some(seq);
                }
            }
            Operation::Control(control)
                if control.kind == ControlKind::Restart
                    || (control.kind == ControlKind::Pause && reply[45] > 0.) =>
            {
                self.held = 0
            }
            _ => {}
        }
        if !self.capture {
            return;
        }
        self.log.records.push(Record {
            operation,
            story_use,
            story_held,
            reply,
            velocity: None,
        });
    }

    pub(in crate::host::session) fn delivered(&mut self, velocity: [f64; 3]) {
        if let Some(record) = self.log.records.last_mut() {
            record.velocity = Some(velocity);
        }
    }
}

impl<E: RaceEngine> NativeSession<E> {
    /// Start on a freshly bootstrapped ordinary session. The loader supplies
    /// the build, content digests and initial random streams of this world.
    pub fn bind_inputs(&mut self, header: Header, capture: bool) -> Result<(), String> {
        self.ready()?;
        if self.request_id != 0
            || self.entrants.is_some()
            || self.journal.is_some()
            || header.build.is_empty()
            || header.format != INPUT_FORMAT
            || header.roster.entries().len() != 1
            || header.roster.entries()[0].slot != 0
        {
            return Err("Expected a fresh single-car session and compatible input header".into());
        }
        let actual = self
            .input_binding
            .as_ref()
            .ok_or("Bind inputs to a prepared solo session")?;
        if actual.resources != header.resources {
            return Err("Input manifest mismatch: session resources".into());
        }
        let mut expected = actual.rules.clone();
        // Only the queue policy and logical participant IDs are set by the caller.
        expected.policy = header.rules.policy;
        expected.validate(&header.rules)?;
        self.journal = Some(Box::new(Journal {
            capture,
            log: InputLog {
                header,
                records: vec![],
            },
            step: 0,
            seq: None,
            held: 0,
        }));
        Ok(())
    }

    pub fn take_input_log(&mut self) -> Option<InputLog> {
        self.journal
            .take()
            .filter(|j| j.capture)
            .map(|journal| journal.log)
    }

    /// The input is already effective. Never transform steering or run an AI here.
    pub fn advance_frozen(
        &mut self,
        input: &StepInput,
    ) -> Result<&super::super::FrameObservation, String> {
        self.ready()?;
        {
            let journal = self
                .journal
                .as_ref()
                .ok_or("Bind inputs before driving a frozen step")?;
            journal
                .log
                .header
                .roster
                .index(input.race, input.participant)?;
            if input.step != journal.step
                || input.resulting_mask(journal.held) != input.held
                || matches!(input.decision, Decision::Received(seq) if journal.seq.is_some_and(|last| seq <= last))
            {
                return Err("Stale or inconsistent frozen input".into());
            }
        }
        if self.has_pending_cancel() {
            return Err("Include cancellation in the frozen input before submission".into());
        }
        self.prepare_packet(input.frame.now)?;
        input.encode(&mut self.packet);
        self.advance_packet(Some(input.clone()))
    }

    pub(in crate::host::session) fn log_control(
        &mut self,
        packet: &[f64],
        reply: Vec<f64>,
    ) -> Result<(), String> {
        if let Some(journal) = &mut self.journal {
            journal.commit(
                Operation::Control(ControlFrame::decode(packet)?),
                reply,
                self.story_use,
                self.story_held,
            );
        }
        Ok(())
    }
}

impl InputLog {
    /// Supply a fresh session created from the same manifest. Stop on the first
    /// differing binary field, including one-shot events and delivery velocity.
    pub fn replay<E: RaceEngine>(
        &self,
        session: &mut NativeSession<E>,
        header: &Header,
    ) -> Result<(), String> {
        self.header
            .validate(header)
            .map_err(|reason| format!("Input log manifest mismatch: {reason}"))?;
        session.bind_inputs(header.clone(), true)?;
        let result = self.compare(session);
        session.take_input_log();
        result
    }

    fn compare<E: RaceEngine>(&self, session: &mut NativeSession<E>) -> Result<(), String> {
        let vehicle = self.header.roster.entries()[0].vehicle;
        for expected in &self.records {
            let step = session.journal.as_ref().unwrap().step;
            let at = |field: &str| format!("step {step} vehicle {} field {field}", vehicle.0);
            session.story_use = expected.story_use;
            session.story_held = expected.story_held;
            match &expected.operation {
                Operation::Drive(input) => session.advance_frozen(input).map(|_| ()),
                Operation::Control(control) => match control.kind {
                    ControlKind::Pause => session.toggle_menu_pause(control.now),
                    ControlKind::Reset => session.request_reset(control.now).map(|_| ()),
                    ControlKind::Restart => session.restart(control.now).map(|_| ()),
                    _ => Err("Unsupported replay control".into()),
                },
            }
            .map_err(|error| at(&error))?;
            let actual = session.journal.as_mut().unwrap().log.records.pop().unwrap();
            if let (Operation::Control(a), Operation::Control(b)) =
                (&actual.operation, &expected.operation)
            {
                if a.kind != b.kind
                    || a.now.to_bits() != b.now.to_bits()
                    || a.flag != b.flag
                    || a.observation_time.to_bits() != b.observation_time.to_bits()
                    || a.acknowledged != b.acknowledged
                    || a.allow_countdown != b.allow_countdown
                {
                    return Err(at("control"));
                }
            }
            if actual.reply.len() != expected.reply.len() {
                return Err(at("reply.length"));
            }
            if let Some(i) = actual
                .reply
                .iter()
                .zip(&expected.reply)
                .position(|(a, b)| a.to_bits() != b.to_bits())
            {
                let field = match i {
                    5 => "elapsed_ms",
                    6 => "phase",
                    7 => "countdown_step",
                    8..=20 => "lifecycle",
                    21..=44 => "input",
                    45 => "action_count",
                    _ if i >= 46 && i < 46 + 5 * expected.reply[45] as usize => "action",
                    _ => "projection",
                };
                return Err(at(&format!("{field} (reply[{i}])")));
            }
            if let Some(v) = expected.velocity {
                if actual.velocity.map(|v| v.map(f64::to_bits)) != Some(v.map(f64::to_bits)) {
                    return Err(at("velocity"));
                }
            }
        }
        Ok(())
    }
}

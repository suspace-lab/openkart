use crate::wire::boolean_or_false;
use crate::wire::{err, number_or_zero, text_or_empty, tick};
use serde::Deserialize;
#[cfg(test)]
use serde_json::json;
use serde_json::{value::RawValue, Value};
fn f(n: f64) -> f64 {
    n as f32 as f64
}
type ChallengerPosition = [Option<f64>; 3];

fn read_challenger_position(value: &Value) -> Option<ChallengerPosition> {
    let values = value.as_array().filter(|values| values.len() == 3)?;
    Some(std::array::from_fn(|i| values[i].as_f64()))
}

fn distance(a: Option<ChallengerPosition>, b: Option<ChallengerPosition>) -> Result<f64, String> {
    let a = a.ok_or_else(|| err("Missing challenger position"))?;
    let b = b.ok_or_else(|| err("Missing challenger position"))?;
    let mut d = [0.; 3];
    for i in 0..3 {
        let x = a[i].ok_or_else(|| err("Invalid challenger position"))?;
        let y = b[i].ok_or_else(|| err("Invalid challenger position"))?;
        if !x.is_finite() || !y.is_finite() {
            return Err(err("Nonfinite challenger position"));
        }
        d[i] = f(x - y);
    }
    Ok(f(f(
        f(f(f(d[0] * d[0]) + f(d[1] * d[1])) + f(d[2] * d[2])).sqrt()
    ) / 8.))
}

#[derive(PartialEq, Eq)]
enum ChallengerKind {
    Shadow,
    Tracing,
    Escape,
    Unknown,
}

impl<'de> Deserialize<'de> for ChallengerKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(deserializer)?.as_str() {
            "Shadow" => Self::Shadow,
            "Tracing" => Self::Tracing,
            "Escape" => Self::Escape,
            _ => Self::Unknown,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChallengerConfig {
    kind: ChallengerKind,
    offset: i32,
    #[serde(deserialize_with = "crate::json_number::deserialize_u32")]
    min_distance: u32,
    #[serde(deserialize_with = "crate::json_number::deserialize_u32")]
    max_distance: u32,
    #[serde(deserialize_with = "crate::json_number::deserialize_u32")]
    collision_limit: u32,
    #[serde(deserialize_with = "crate::json_number::deserialize_u32")]
    duration_ms: u32,
    has_duration: bool,
}

impl ChallengerConfig {
    pub fn from_wire(wire: &Value) -> Result<Self, String> {
        let parameters = Self::deserialize(wire).map_err(err)?;
        if parameters.kind == ChallengerKind::Unknown {
            return Err(err("Invalid challenger kind"));
        }
        Ok(parameters)
    }
}

#[derive(Clone, Default)]
struct ChallengerObservation {
    local_rank: Option<f64>,
    local_finished: bool,
    opponent_finished: bool,
    opponent_valid: bool,
    collision_count: f64,
    local_position: Option<ChallengerPosition>,
    opponent_position: Option<ChallengerPosition>,
}

impl ChallengerObservation {
    fn from_wire(observation: &Value) -> Self {
        Self {
            local_rank: observation["localRank"].as_f64(),
            local_finished: boolean_or_false(&observation["localFinished"]),
            opponent_finished: boolean_or_false(&observation["opponentFinished"]),
            opponent_valid: boolean_or_false(&observation["opponentValid"]),
            collision_count: number_or_zero(&observation["collisionCount"]),
            local_position: read_challenger_position(&observation["localPosition"]),
            opponent_position: read_challenger_position(&observation["opponentPosition"]),
        }
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ChallengerResult {
    success: bool,
    elapsed_ms: u32,
    timestamp: u32,
    pause_accum_ms: u32,
}
#[derive(serde::Serialize)]
#[serde(tag = "call", rename_all = "camelCase")]
pub enum ChallengerCall {
    FreezeLocal,
    FreezeBoth,
    AdvanceReplay { time: u32 },
    SharedUpdate { time: u32 },
    RunningRecovery { time: u32 },
    Countdown { index: usize, time: u32 },
    StartCars { time: u32 },
    ReadBefore,
    LocalWon { reason: ChallengerWin },
    UpdateWorld { time: u32 },
    ReadAfter,
    RecomputeRanks,
    ReadRank,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChallengerWin {
    Course,
    Escape,
}

enum ChallengerAdvance {
    Call(ChallengerCall),
    Done,
}

#[derive(Clone)]
pub struct ChallengerSample {
    decision: ChallengerObservation,
    diagnostic: PursuitDiagnostic,
}

#[derive(Clone, serde::Serialize)]
#[serde(untagged)]
enum PursuitDiagnostic {
    Driver(PursuitFrame),
    Wire(Box<RawValue>),
}

impl PartialEq for PursuitDiagnostic {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Driver(a), Self::Driver(b)) => a == b,
            (Self::Wire(a), Self::Wire(b)) => a.get() == b.get(),
            _ => serde_json::to_value(self).ok() == serde_json::to_value(other).ok(),
        }
    }
}

#[derive(Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PursuitFrame {
    pub local_rank: u32,
    pub local_finished: bool,
    pub opponent_finished: bool,
    pub opponent_valid: bool,
    pub collision_count: u32,
    pub local_position: [f64; 3],
    pub opponent_position: [f64; 3],
}

impl ChallengerSample {
    fn read(wire: &Value) -> Self {
        Self {
            decision: ChallengerObservation::from_wire(wire),
            diagnostic: PursuitDiagnostic::Wire(
                RawValue::from_string(wire.to_string()).expect("serialized challenger observation"),
            ),
        }
    }

    pub fn read_linked_pursuit(wire: &Value) -> Result<Self, &'static str> {
        let decision = ChallengerObservation::from_wire(wire);
        let valid_position = |position: Option<ChallengerPosition>| {
            position.is_some_and(|coordinates| {
                coordinates
                    .iter()
                    .all(|value| value.is_some_and(f64::is_finite))
            })
        };
        if !matches!(decision.local_rank, Some(0. | 1.))
            || ["localFinished", "opponentFinished", "opponentValid"]
                .iter()
                .any(|&key| !wire[key].is_boolean())
            || !valid_position(decision.local_position)
            || !valid_position(decision.opponent_position)
        {
            return Err("Pursuit requires authoritative pose/route observation");
        }
        Ok(Self {
            decision,
            diagnostic: PursuitDiagnostic::Wire(
                serde_json::value::to_raw_value(wire).expect("serialized pursuit observation"),
            ),
        })
    }

    pub fn from_driver(frame: PursuitFrame) -> Result<Self, &'static str> {
        if frame.local_rank > 1
            || !frame
                .local_position
                .into_iter()
                .chain(frame.opponent_position)
                .all(f64::is_finite)
        {
            return Err("Pursuit requires authoritative pose/route observation");
        }
        Ok(Self {
            decision: ChallengerObservation {
                local_rank: Some(f64::from(frame.local_rank)),
                local_finished: frame.local_finished,
                opponent_finished: frame.opponent_finished,
                opponent_valid: frame.opponent_valid,
                collision_count: f64::from(frame.collision_count),
                local_position: Some(frame.local_position.map(Some)),
                opponent_position: Some(frame.opponent_position.map(Some)),
            },
            diagnostic: PursuitDiagnostic::Driver(frame),
        })
    }
}

enum ChallengerStep {
    FreezeLocal,
    AdvanceReplay,
    UpdateShared,
    ResolvePhase,
    Countdown,
    AdvanceCountdown,
    ReadBeforeUpdate,
    ResolveTracingRank,
    FinishTracing,
    ResolveCourseFinish,
    FreezeAfterWin,
    FinishCourseWin,
    FinishCourseLoss,
    CheckTimeAndCollisions,
    FinishTimedLoss,
    AfterStart,
    UpdateWorld,
    ReadAfterUpdate,
    CheckTracingDistance,
    CheckEscapeDistance,
    FreezeAfterEscape,
    FinishEscape,
    ReadFinalRank,
    CheckFinalRank,
}
struct Context {
    step: ChallengerStep,
    now: u32,
    index: usize,
    observation: ChallengerObservation,
    escape: bool,
}
pub struct Challenger {
    parameters: ChallengerConfig,
    state: u32,
    base: u32,
    substate: u32,
    timestamp: u32,
    elapsed: u32,
    pause_mark: u32,
    pause_accum: u32,
    resume_phase: u32,
    fail: bool,
    stop_replay: bool,
    effective_now: u32,
    pending: Option<ChallengerResult>,
    observation_snapshot: Option<PursuitDiagnostic>,
    contexts: Vec<Context>,
}

#[derive(Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChallengerSnapshot {
    pub current_state: u32,
    base: u32,
    substate: u32,
    timestamp: u32,
    elapsed: u32,
    pause_mark: u32,
    pause_accum: u32,
    fail: bool,
    stop_replay: bool,
    effective_now: u32,
    pending: Option<ChallengerResult>,
    observation: Option<PursuitDiagnostic>,
}

struct ChallengerPatch {
    state: Option<u32>,
    base: Option<u32>,
    substate: Option<u32>,
    timestamp: Option<u32>,
    elapsed: Option<u32>,
    pause_mark: Option<u32>,
    pause_accum: Option<u32>,
    effective_now: Option<u32>,
    fail: Option<bool>,
    stop_replay: Option<bool>,
}

impl ChallengerPatch {
    fn read(wire: &Value) -> Self {
        let word = |key| (!wire[key].is_null()).then(|| tick(number_or_zero(&wire[key])));
        let flag = |key| wire.get(key).map(|_| boolean_or_false(&wire[key]));
        Self {
            state: word("currentState"),
            base: word("base"),
            substate: word("substate"),
            timestamp: word("timestamp"),
            elapsed: word("elapsed"),
            pause_mark: word("pauseMark"),
            pause_accum: word("pauseAccum"),
            effective_now: word("effectiveNow"),
            fail: flag("fail"),
            stop_replay: flag("stopReplay"),
        }
    }
}

enum ChallengerCommand {
    Begin(u32),
    Next(Option<ChallengerSample>),
    Abort,
    Pause {
        paused: bool,
        allow_countdown: bool,
    },
    Succeed {
        time: u32,
        timed: bool,
    },
    Fail(u32),
    Remaining,
    Start,
    Distance {
        first: Option<ChallengerPosition>,
        second: Option<ChallengerPosition>,
    },
    Unknown,
}

pub struct ChallengerRequest {
    patch: ChallengerPatch,
    command: ChallengerCommand,
}

impl ChallengerRequest {
    pub fn from_wire(wire: &Value) -> Self {
        let patch = ChallengerPatch::read(&wire["patch"]);
        let time = || tick(number_or_zero(&wire["time"]));
        let command = match text_or_empty(&wire["op"]) {
            "begin" => ChallengerCommand::Begin(time()),
            "next" => ChallengerCommand::Next(wire.get("observation").map(ChallengerSample::read)),
            "abort" => ChallengerCommand::Abort,
            "pause" => ChallengerCommand::Pause {
                paused: boolean_or_false(&wire["paused"]),
                allow_countdown: boolean_or_false(&wire["allowCountdown"]),
            },
            "succeed" => ChallengerCommand::Succeed {
                time: time(),
                timed: boolean_or_false(&wire["timed"]),
            },
            "fail" => ChallengerCommand::Fail(time()),
            "remaining" => ChallengerCommand::Remaining,
            "start" => ChallengerCommand::Start,
            "distance" => ChallengerCommand::Distance {
                first: read_challenger_position(&wire["first"]),
                second: read_challenger_position(&wire["second"]),
            },
            _ => ChallengerCommand::Unknown,
        };
        Self { patch, command }
    }
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum ChallengerReply {
    Call(ChallengerCall),
    Done { done: bool },
    Remaining(Option<i32>),
    Start(u32),
    Distance(f64),
    Empty,
}

impl From<ChallengerAdvance> for ChallengerReply {
    fn from(advance: ChallengerAdvance) -> Self {
        match advance {
            ChallengerAdvance::Call(call) => Self::Call(call),
            ChallengerAdvance::Done => Self::Done { done: true },
        }
    }
}

impl Challenger {
    pub fn new(parameters: ChallengerConfig) -> Self {
        Self {
            parameters,
            state: 0,
            base: 0,
            substate: 0,
            timestamp: 0,
            elapsed: 0,
            pause_mark: 0,
            pause_accum: 0,
            resume_phase: 2,
            fail: false,
            stop_replay: false,
            effective_now: 0,
            pending: None,
            observation_snapshot: None,
            contexts: vec![],
        }
    }
    #[cfg(test)]
    pub fn snapshot(&self) -> Value {
        json!(self.diagnostics())
    }
    pub fn diagnostics(&self) -> ChallengerSnapshot {
        ChallengerSnapshot {
            current_state: self.state,
            base: self.base,
            substate: self.substate,
            timestamp: self.timestamp,
            elapsed: self.elapsed,
            pause_mark: self.pause_mark,
            pause_accum: self.pause_accum,
            fail: self.fail,
            stop_replay: self.stop_replay,
            effective_now: self.effective_now,
            pending: self.pending,
            observation: self.observation_snapshot.clone(),
        }
    }
    fn patch(&mut self, patch: ChallengerPatch) {
        self.state = patch.state.unwrap_or(self.state);
        self.base = patch.base.unwrap_or(self.base);
        self.substate = patch.substate.unwrap_or(self.substate);
        self.timestamp = patch.timestamp.unwrap_or(self.timestamp);
        self.elapsed = patch.elapsed.unwrap_or(self.elapsed);
        self.pause_mark = patch.pause_mark.unwrap_or(self.pause_mark);
        self.pause_accum = patch.pause_accum.unwrap_or(self.pause_accum);
        self.effective_now = patch.effective_now.unwrap_or(self.effective_now);
        self.fail = patch.fail.unwrap_or(self.fail);
        self.stop_replay = patch.stop_replay.unwrap_or(self.stop_replay);
    }
    fn succeed(&mut self, now: u32, timed: bool) {
        if timed {
            self.elapsed = now.wrapping_sub(self.base);
        }
        self.state = 3;
        self.stop_replay = true;
        self.timestamp = now;
    }
    fn fail_race(&mut self, now: u32) {
        self.state = 4;
        self.timestamp = now;
        self.elapsed = self.parameters.duration_ms;
    }
    fn begin(&mut self, raw: u32) -> Result<ChallengerAdvance, String> {
        if self.state == 2 && self.pause_mark != 0 {
            self.pause_accum = self
                .pause_accum
                .wrapping_add(raw.wrapping_sub(self.pause_mark));
            self.pause_mark = 0;
        } else if self.state == 5 {
            if self.pause_mark == 0 {
                self.pause_mark = raw;
            }
            self.pause_accum = self
                .pause_accum
                .wrapping_add(raw.wrapping_sub(self.pause_mark));
            self.pause_mark = raw;
        }
        if self.contexts.len() >= 32 {
            return Err(err("Challenger callback nesting budget"));
        }
        self.contexts.push(Context {
            step: ChallengerStep::FreezeLocal,
            now: raw.wrapping_sub(self.pause_accum),
            index: 0,
            observation: ChallengerObservation::default(),
            escape: false,
        });
        self.next(None)
    }
    pub fn advance_linked(
        &mut self,
        raw: u32,
        start: u32,
        sample: &ChallengerSample,
    ) -> Result<(), String> {
        if self.state == 0 {
            self.state = 2;
            self.base = start;
        }
        let mut advance = self.begin(raw)?;
        for _ in 0..128 {
            let observation = match advance {
                ChallengerAdvance::Done => return Ok(()),
                ChallengerAdvance::Call(
                    ChallengerCall::ReadBefore
                    | ChallengerCall::ReadAfter
                    | ChallengerCall::ReadRank,
                ) => Some(sample.clone()),
                ChallengerAdvance::Call(_) => None,
            };
            advance = self.next(observation)?;
        }
        match advance {
            ChallengerAdvance::Done => Ok(()),
            _ => Err(err("Linked pursuit continuation budget")),
        }
    }
    fn next(&mut self, observation: Option<ChallengerSample>) -> Result<ChallengerAdvance, String> {
        let mut c = self
            .contexts
            .pop()
            .ok_or_else(|| err("Missing challenger update context"))?;
        if let Some(observation) = observation {
            // Publish exactly the observation consumed at the synchronous rule
            // seam. Closed native frames do not call the runtime's replay reader.
            c.observation = observation.decision;
            self.observation_snapshot = Some(observation.diagnostic);
        }
        macro_rules! emit {
            ($pc:expr,$call:expr) => {{
                let effect = $call;
                c.step = $pc;
                self.contexts.push(c);
                return Ok(ChallengerAdvance::Call(effect));
            }};
        }
        loop {
            match c.step {
                ChallengerStep::FreezeLocal => {
                    if self.state != 2 && self.state != 5 {
                        emit!(ChallengerStep::AdvanceReplay, ChallengerCall::FreezeLocal);
                    }
                    c.step = ChallengerStep::AdvanceReplay;
                }
                ChallengerStep::AdvanceReplay => {
                    self.effective_now = c.now;
                    if self.parameters.has_duration
                        && self.base != 0
                        && self.state != 3
                        && !self.stop_replay
                    {
                        emit!(
                            ChallengerStep::UpdateShared,
                            ChallengerCall::AdvanceReplay { time: c.now }
                        );
                    }
                    c.step = ChallengerStep::UpdateShared;
                }
                ChallengerStep::UpdateShared => {
                    emit!(
                        ChallengerStep::ResolvePhase,
                        ChallengerCall::SharedUpdate { time: c.now }
                    );
                }
                ChallengerStep::ResolvePhase => match self.state {
                    0 => {
                        self.base = c.now.wrapping_add(7000);
                        self.state = 1;
                        c.step = ChallengerStep::UpdateWorld;
                    }
                    1 => {
                        c.index = 0;
                        c.step = ChallengerStep::Countdown;
                    }
                    2 => {
                        emit!(
                            ChallengerStep::ReadBeforeUpdate,
                            ChallengerCall::RunningRecovery { time: c.now }
                        );
                    }
                    3 | 4 => {
                        if self.timestamp.wrapping_add(5000) < c.now {
                            let success = self.state == 3;
                            self.state = 6;
                            self.timestamp = c.now;
                            self.pending = Some(ChallengerResult {
                                success,
                                elapsed_ms: self.elapsed,
                                timestamp: c.now,
                                pause_accum_ms: self.pause_accum,
                            });
                        }
                        c.step = ChallengerStep::UpdateWorld;
                    }
                    _ => c.step = ChallengerStep::UpdateWorld,
                },
                ChallengerStep::Countdown => {
                    let thresholds = [6000_u32, 3000, 2000, 1000, 0];
                    while c.index < 5 {
                        let index = c.index;
                        if self.substate == index as u32
                            && self.base
                                <= c.now
                                    .wrapping_add(thresholds[index])
                                    .wrapping_sub(self.parameters.offset as u32)
                        {
                            emit!(
                                ChallengerStep::AdvanceCountdown,
                                ChallengerCall::Countdown { index, time: c.now }
                            );
                        }
                        c.index += 1;
                    }
                    c.step = ChallengerStep::UpdateWorld;
                }
                ChallengerStep::AdvanceCountdown => {
                    if c.index == 4 {
                        self.state = 2;
                        emit!(
                            ChallengerStep::AfterStart,
                            ChallengerCall::StartCars {
                                time: self.base.wrapping_add(self.parameters.offset as u32)
                            }
                        );
                    } else {
                        self.substate += 1;
                        c.index += 1;
                        c.step = ChallengerStep::Countdown;
                    }
                }
                ChallengerStep::ReadBeforeUpdate => {
                    emit!(
                        ChallengerStep::ResolveTracingRank,
                        ChallengerCall::ReadBefore
                    );
                }
                ChallengerStep::ResolveTracingRank => {
                    if self.parameters.kind == ChallengerKind::Tracing
                        && c.observation.local_rank == Some(0.)
                    {
                        emit!(ChallengerStep::FinishTracing, ChallengerCall::FreezeBoth);
                    }
                    c.step = ChallengerStep::ResolveCourseFinish;
                }
                ChallengerStep::FinishTracing => {
                    self.succeed(c.now, true);
                    c.step = ChallengerStep::ResolveCourseFinish;
                }
                ChallengerStep::ResolveCourseFinish => {
                    if c.observation.local_finished {
                        emit!(
                            ChallengerStep::FreezeAfterWin,
                            ChallengerCall::LocalWon {
                                reason: ChallengerWin::Course
                            }
                        );
                    } else if c.observation.opponent_finished {
                        emit!(ChallengerStep::FinishCourseLoss, ChallengerCall::FreezeBoth);
                    } else {
                        c.step = ChallengerStep::CheckTimeAndCollisions;
                    }
                }
                ChallengerStep::FreezeAfterWin => {
                    emit!(ChallengerStep::FinishCourseWin, ChallengerCall::FreezeBoth);
                }
                ChallengerStep::FinishCourseWin => {
                    self.succeed(c.now, true);
                    c.step = ChallengerStep::CheckTimeAndCollisions;
                }
                ChallengerStep::FinishCourseLoss => {
                    self.fail_race(c.now);
                    c.step = ChallengerStep::CheckTimeAndCollisions;
                }
                ChallengerStep::CheckTimeAndCollisions => {
                    if self.parameters.collision_limit != 0 {
                        self.fail =
                            c.observation.collision_count >= self.parameters.collision_limit as f64;
                    }
                    let elapsed = c.now.wrapping_sub(self.base).wrapping_sub(
                        if self.parameters.kind == ChallengerKind::Escape {
                            self.parameters.offset as u32
                        } else {
                            0
                        },
                    );
                    if self.parameters.has_duration && elapsed > self.parameters.duration_ms
                        || self.fail
                    {
                        emit!(ChallengerStep::FinishTimedLoss, ChallengerCall::FreezeBoth);
                    }
                    c.step = ChallengerStep::UpdateWorld;
                }
                ChallengerStep::FinishTimedLoss => {
                    self.fail_race(c.now);
                    c.step = ChallengerStep::UpdateWorld;
                }
                ChallengerStep::AfterStart => {
                    c.step = ChallengerStep::UpdateWorld;
                }
                ChallengerStep::UpdateWorld => {
                    emit!(
                        ChallengerStep::ReadAfterUpdate,
                        ChallengerCall::UpdateWorld { time: c.now }
                    );
                }
                ChallengerStep::ReadAfterUpdate => {
                    emit!(
                        ChallengerStep::CheckTracingDistance,
                        ChallengerCall::ReadAfter
                    );
                }
                ChallengerStep::CheckTracingDistance => {
                    if self.parameters.kind == ChallengerKind::Tracing
                        && c.observation.opponent_valid
                        && self.state == 2
                    {
                        let d = distance(
                            c.observation.local_position,
                            c.observation.opponent_position,
                        )?;
                        if d < f(self.parameters.min_distance as f64)
                            || d > f(self.parameters.max_distance as f64)
                        {
                            self.fail = true;
                        }
                    }
                    emit!(
                        ChallengerStep::CheckEscapeDistance,
                        ChallengerCall::RecomputeRanks
                    );
                }
                ChallengerStep::CheckEscapeDistance => {
                    c.escape = self.parameters.kind == ChallengerKind::Escape
                        && c.observation.opponent_valid
                        && self.state == 2;
                    if c.escape {
                        if distance(
                            c.observation.local_position,
                            c.observation.opponent_position,
                        )? > f(self.parameters.max_distance as f64)
                        {
                            emit!(
                                ChallengerStep::FreezeAfterEscape,
                                ChallengerCall::LocalWon {
                                    reason: ChallengerWin::Escape
                                }
                            );
                        }
                        c.step = ChallengerStep::ReadFinalRank;
                    } else {
                        return Ok(ChallengerAdvance::Done);
                    }
                }
                ChallengerStep::FreezeAfterEscape => {
                    emit!(ChallengerStep::FinishEscape, ChallengerCall::FreezeBoth);
                }
                ChallengerStep::FinishEscape => {
                    self.succeed(c.now, false);
                    c.step = ChallengerStep::ReadFinalRank;
                }
                ChallengerStep::ReadFinalRank => {
                    emit!(ChallengerStep::CheckFinalRank, ChallengerCall::ReadRank);
                }
                ChallengerStep::CheckFinalRank => {
                    if c.observation.local_rank != Some(0.) && c.now > self.base {
                        self.fail = true;
                    }
                    return Ok(ChallengerAdvance::Done);
                }
            }
        }
    }
    pub fn apply(&mut self, request: ChallengerRequest) -> Result<ChallengerReply, String> {
        let ChallengerRequest { patch, command } = request;
        self.patch(patch);
        match command {
            ChallengerCommand::Begin(time) => self.begin(time).map(ChallengerReply::from),
            ChallengerCommand::Next(observation) => {
                self.next(observation).map(ChallengerReply::from)
            }
            ChallengerCommand::Abort => {
                self.contexts.pop();
                Ok(ChallengerReply::Empty)
            }
            ChallengerCommand::Pause {
                paused,
                allow_countdown,
            } => {
                if paused && (self.state == 2 || allow_countdown && self.state == 1) {
                    self.resume_phase = self.state;
                    self.state = 5;
                } else if !paused && self.state == 5 {
                    self.state = self.resume_phase;
                }
                Ok(ChallengerReply::Empty)
            }
            ChallengerCommand::Succeed { time, timed } => {
                self.succeed(time, timed);
                Ok(ChallengerReply::Empty)
            }
            ChallengerCommand::Fail(time) => {
                self.fail_race(time);
                Ok(ChallengerReply::Empty)
            }
            ChallengerCommand::Remaining => {
                if !self.parameters.has_duration {
                    return Ok(ChallengerReply::Remaining(None));
                }
                let p = &self.parameters;
                let value = if self.elapsed != 0 {
                    p.duration_ms.wrapping_sub(self.elapsed) as i32
                } else {
                    let offset = if p.kind == ChallengerKind::Escape {
                        p.offset as u32
                    } else {
                        0
                    };
                    if self.base >= self.effective_now.wrapping_sub(offset) {
                        p.duration_ms as i32
                    } else {
                        offset
                            .wrapping_add(self.base)
                            .wrapping_add(p.duration_ms)
                            .wrapping_sub(self.effective_now) as i32
                    }
                };
                Ok(ChallengerReply::Remaining(Some(value)))
            }
            ChallengerCommand::Start => Ok(ChallengerReply::Start(if self.base == 0 {
                0
            } else {
                self.base.wrapping_add(self.parameters.offset as u32)
            })),
            ChallengerCommand::Distance { first, second } => {
                distance(first, second).map(ChallengerReply::Distance)
            }
            ChallengerCommand::Unknown => Err(err("Unknown challenger operation")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(owner: &mut Challenger, wire: &Value) -> Result<Value, String> {
        owner
            .apply(ChallengerRequest::from_wire(wire))
            .map(|reply| json!(reply))
    }

    const TRACING: &str = r#"{"kind":"Tracing","offset":0,"minDistance":0,"maxDistance":20,"collisionLimit":0,"durationMs":100000,"hasDuration":true}"#;

    #[test]
    fn challenger_boundary_accepts_js_integer_spelling_and_rejects_invalid_range() {
        let mut config: Value = serde_json::from_str(TRACING).unwrap();
        config["collisionLimit"] = json!(0.0);
        let config = ChallengerConfig::from_wire(&config).unwrap();
        assert_eq!(config.collision_limit, 0);

        let mut wire: Value = serde_json::from_str(TRACING).unwrap();
        for invalid in [json!(-1), json!(0.25), json!(4294967296u64), json!(1e100)] {
            wire["collisionLimit"] = invalid;
            assert!(ChallengerConfig::from_wire(&wire).is_err());
        }
        assert!(serde_json::from_str::<Value>("NaN").is_err());
        let mut owner = Challenger::new(config);
        assert_eq!(
            owner
                .apply(ChallengerRequest::from_wire(&json!({"op":"bad"})))
                .err()
                .as_deref(),
            Some("Unknown challenger operation")
        );
    }

    #[test]
    fn accepted_observation_survives_callback_completion_and_is_not_host_patchable() {
        let config = serde_json::from_str(TRACING).unwrap();
        let mut owner = Challenger::new(ChallengerConfig::from_wire(&config).unwrap());
        assert!(owner.snapshot()["observation"].is_null());
        let observation = json!({"localRank":1,"localFinished":false,"opponentFinished":false,"opponentValid":true,"collisionCount":0,"localPosition":[0,0,0],"opponentPosition":[80,0,0]});
        let mut effect = command(
            &mut owner,
            &json!({"op":"begin","time":8000,"patch":{"currentState":2,"base":7000}}),
        )
        .unwrap();
        for _ in 0..64 {
            if boolean_or_false(&effect["done"]) {
                break;
            }
            let request = if ["readBefore", "readAfter", "readRank"]
                .contains(&text_or_empty(&effect["call"]))
            {
                json!({"op":"next","observation":observation})
            } else {
                json!({"op":"next"})
            };
            effect = command(&mut owner, &request).unwrap();
        }
        assert!(boolean_or_false(&effect["done"]));
        assert_eq!(owner.snapshot()["observation"], observation);
        owner.patch(ChallengerPatch::read(
            &json!({"observation":{"localPosition":[999,0,0]}}),
        ));
        assert_eq!(owner.snapshot()["observation"], observation);
    }

    #[test]
    fn linked_pursuit_matches_public_continuations_and_preserves_observation_extensions() {
        let config = serde_json::from_str(TRACING).unwrap();
        let mut linked = Challenger::new(ChallengerConfig::from_wire(&config).unwrap());
        let mut public = Challenger::new(ChallengerConfig::from_wire(&config).unwrap());
        for (time, rank, x) in [(8_000, 1, 80), (9_000, 1, 72), (10_000, 0, 66)] {
            let observation = json!({
                "localRank": rank, "localFinished": false, "opponentFinished": false,
                "opponentValid": true, "collisionCount": 0, "localPosition": [0, 0, 0],
                "opponentPosition": [x, 0, 0], "extra": {"identity": "replay"}
            });
            linked
                .advance_linked(
                    time,
                    7_000,
                    &ChallengerSample::read_linked_pursuit(&observation).unwrap(),
                )
                .unwrap();
            let mut request = json!({"op": "begin", "time": time});
            if time == 8_000 {
                request["patch"] = json!({"currentState": 2, "base": 7_000});
            }
            for _ in 0..128 {
                let reply = command(&mut public, &request).unwrap();
                if boolean_or_false(&reply["done"]) {
                    break;
                }
                request = match text_or_empty(&reply["call"]) {
                    "readBefore" | "readAfter" | "readRank" => {
                        json!({"op": "next", "observation": observation})
                    }
                    _ => json!({"op": "next"}),
                };
            }
            assert_eq!(linked.snapshot(), public.snapshot());
            assert_eq!(
                linked.snapshot()["observation"]["extra"],
                json!({"identity": "replay"})
            );
            assert!(linked.contexts.is_empty() && public.contexts.is_empty());
        }
    }
    #[test]
    fn native_pursuit_sample_preserves_wire_pose_rank_and_signed_zero() {
        let frame = PursuitFrame {
            local_rank: 1,
            local_finished: false,
            opponent_finished: true,
            opponent_valid: true,
            collision_count: 1,
            local_position: [2., -0.0, 16.5],
            opponent_position: [0., 1., 2.],
        };
        let wire = json!(frame);
        let public = ChallengerSample::read_linked_pursuit(&wire).unwrap();
        let native = ChallengerSample::from_driver(frame.clone()).unwrap();
        assert_eq!(native.decision.local_rank, public.decision.local_rank);
        assert_eq!(
            native.decision.local_position,
            public.decision.local_position
        );
        assert_eq!(json!(native.diagnostic), json!(public.diagnostic));
        assert!(json!(native.diagnostic)["localPosition"][1]
            .as_f64()
            .unwrap()
            .is_sign_negative());
        assert!(ChallengerSample::from_driver(PursuitFrame {
            local_rank: 2,
            ..frame
        })
        .is_err());
    }
}

use super::{error, input, newer, Answer};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod commands;
use commands::{Connection, ControlMessage, PeerCommand};

pub(super) fn enc(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        json!({"$number":if v.is_nan(){"NaN"}else if v>0.{"Infinity"}else{"-Infinity"}})
    }
}
pub(super) fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| match v["$number"].as_str() {
        Some("Infinity") => f64::INFINITY,
        Some("-Infinity") => f64::NEG_INFINITY,
        _ => f64::NAN,
    })
}
pub(super) fn jmax(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        if a == 0. && b == 0. {
            if a.is_sign_positive() || b.is_sign_positive() {
                0.
            } else {
                -0.
            }
        } else {
            a.max(b)
        }
    }
}
pub(super) fn round_half_up(value: f64) -> f64 {
    if !value.is_finite() || value == 0. {
        return value;
    }
    let lower = value.floor();
    let rounded = if value - lower < 0.5 {
        lower
    } else {
        lower + 1.
    };
    if rounded == 0. && value.is_sign_negative() {
        -0.
    } else {
        rounded
    }
}
fn age_word(v: f64) -> f64 {
    let rounded = round_half_up(v);
    if rounded.is_nan() {
        rounded
    } else {
        jmax(0., rounded).min(4294967295.)
    }
}
fn sent_key(a: f64, b: f64) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

// Keep nonfinite transport clock words in the existing replay JSON format.
// Decisions and deadlines receive ordinary f64 fields inside the policy.
mod number_wire {
    use super::{enc, num};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;
    pub(super) fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        enc(*value).serialize(serializer)
    }
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        Value::deserialize(deserializer).map(|value| num(&value))
    }

    pub(super) mod optional {
        use super::*;
        pub(in super::super) fn serialize<S: Serializer>(
            value: &Option<f64>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            value.map(enc).serialize(serializer)
        }
        pub(in super::super) fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<f64>, D::Error> {
            Option::<Value>::deserialize(deserializer).map(|value| value.map(|value| num(&value)))
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(from = "SentSequenceWire", into = "SentSequenceWire")]
struct SentSequence {
    sequence: f64,
    sent_at: f64,
}

#[derive(Deserialize, Serialize)]
struct SentSequenceWire(
    #[serde(with = "number_wire")] f64,
    #[serde(with = "number_wire")] f64,
);

impl From<SentSequenceWire> for SentSequence {
    fn from(SentSequenceWire(sequence, sent_at): SentSequenceWire) -> Self {
        Self { sequence, sent_at }
    }
}

impl From<SentSequence> for SentSequenceWire {
    fn from(value: SentSequence) -> Self {
        Self(value.sequence, value.sent_at)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PeerHistory {
    retired: Vec<String>,
    generation: String,
    relay_notice: bool,
    #[serde(with = "number_wire::optional")]
    last_pose_at: Option<f64>,
    #[serde(with = "number_wire::optional")]
    last_relay_request: Option<f64>,
    #[serde(with = "number_wire::optional")]
    cooldown_until: Option<f64>,
    #[serde(with = "number_wire::optional")]
    switches: Option<f64>,
    #[serde(with = "number_wire::optional")]
    sent: Option<f64>,
    #[serde(with = "number_wire::optional")]
    received: Option<f64>,
    #[serde(with = "number_wire::optional")]
    relayed: Option<f64>,
    #[serde(with = "number_wire::optional")]
    dropped: Option<f64>,
    #[serde(with = "number_wire::optional")]
    repairs: Option<f64>,
}

enum PeerFieldValue<'a> {
    Number(f64),
    Text(&'a str),
    Bool(bool),
    Empty,
}

impl<'a> PeerFieldValue<'a> {
    fn read(value: &'a Value, numeric: Option<f64>) -> Self {
        if let Some(number) = numeric {
            Self::Number(number)
        } else if let Some(text) = value.as_str() {
            Self::Text(text)
        } else if let Some(flag) = value.as_bool() {
            Self::Bool(flag)
        } else if value.is_null() {
            Self::Empty
        } else {
            Self::Number(num(value))
        }
    }

    fn number(&self) -> f64 {
        match *self {
            Self::Number(value) => value,
            _ => f64::NAN,
        }
    }

    fn optional_number(&self) -> Option<f64> {
        (!matches!(self, Self::Empty)).then(|| self.number())
    }

    fn text(&self) -> Result<String, String> {
        match *self {
            Self::Text(value) => Ok(value.to_owned()),
            _ => Err(error("Invalid peer field")),
        }
    }

    fn boolean(&self) -> Result<bool, String> {
        match *self {
            Self::Bool(value) => Ok(value),
            _ => Err(error("Invalid peer field")),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PeerState {
    retired: Vec<String>,
    sent_sequences: Vec<SentSequence>,
    #[serde(with = "number_wire")]
    created: f64,
    #[serde(with = "number_wire")]
    repair_at: f64,
    #[serde(with = "number_wire")]
    last_pose_at: f64,
    #[serde(with = "number_wire")]
    last_relay_request: f64,
    #[serde(with = "number_wire")]
    probe_at: f64,
    #[serde(with = "number_wire")]
    ack_at: f64,
    #[serde(with = "number_wire")]
    acked_at: f64,
    #[serde(with = "number_wire")]
    last_rtc_at: f64,
    #[serde(with = "number_wire")]
    cooldown_until: f64,
    #[serde(with = "number_wire")]
    switches: f64,
    #[serde(with = "number_wire")]
    stats_at: f64,
    #[serde(with = "number_wire")]
    sent: f64,
    #[serde(with = "number_wire")]
    received: f64,
    #[serde(with = "number_wire")]
    relayed: f64,
    #[serde(with = "number_wire")]
    dropped: f64,
    #[serde(with = "number_wire")]
    repairs: f64,
    #[serde(with = "number_wire")]
    tokens: f64,
    #[serde(with = "number_wire")]
    token_at: f64,
    #[serde(with = "number_wire::optional")]
    disconnected_at: Option<f64>,
    #[serde(with = "number_wire::optional")]
    healthy_since: Option<f64>,
    #[serde(with = "number_wire::optional")]
    bad_rtt_since: Option<f64>,
    #[serde(with = "number_wire::optional")]
    rtt_at: Option<f64>,
    #[serde(with = "number_wire::optional")]
    rtt: Option<f64>,
    #[serde(with = "number_wire::optional")]
    last_ack_sequence: Option<f64>,
    #[serde(with = "number_wire::optional")]
    last_rtc_sequence: Option<f64>,
    #[serde(with = "number_wire::optional")]
    ping_at: Option<f64>,
    #[serde(with = "number_wire::optional")]
    transport_rtt: Option<f64>,
    generation: String,
    reason: String,
    ice_route: String,
    forced: bool,
    relay_notice: bool,
    candidate: Option<String>,
}

#[derive(Serialize)]
struct ForcePlan {
    clock: bool,
    notify: bool,
}

struct PeerEvaluation {
    motion: bool,
    ack: bool,
    rtt: bool,
}

struct ConnectivityRow<'a> {
    peer: Option<&'a str>,
    open: bool,
}

impl<'a> ConnectivityRow<'a> {
    fn read(row: &'a Value) -> Self {
        Self {
            peer: row["id"].as_str(),
            open: row["open"] == true
                && num(&row["motion"]) <= 8192.
                && num(&row["control"]) <= 4096.,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Connectivity {
    p2p_race_active: bool,
    p2p_peers: usize,
    p2p_healthy_peers: usize,
    #[serde(with = "number_wire::optional")]
    p2p_motion_age_ms: Option<f64>,
    #[serde(with = "number_wire::optional")]
    p2p_ack_age_ms: Option<f64>,
    recent: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PeerDiagnostics<'a> {
    #[serde(with = "number_wire::optional")]
    rtt_ms: Option<f64>,
    #[serde(with = "number_wire")]
    state_age_ms: f64,
    #[serde(with = "number_wire")]
    sent: f64,
    #[serde(with = "number_wire")]
    received: f64,
    #[serde(with = "number_wire")]
    relayed: f64,
    #[serde(with = "number_wire")]
    dropped: f64,
    #[serde(with = "number_wire")]
    repairs: f64,
    forced_relay: bool,
    reason: &'a str,
    #[serde(with = "number_wire::optional")]
    motion_age_ms: Option<f64>,
    #[serde(with = "number_wire::optional")]
    ack_age_ms: Option<f64>,
    #[serde(with = "number_wire")]
    recovery_ms: f64,
    #[serde(with = "number_wire")]
    cooldown_ms: f64,
    #[serde(with = "number_wire")]
    switches: f64,
}

#[derive(Serialize)]
#[serde(untagged)]
enum PeerAnswer<'a> {
    Empty,
    Flag(bool),
    Status(&'a str),
    Mask(i32),
    Force(ForcePlan),
    Send { relay: bool, probe: bool },
    Pong { r#type: &'static str, at: f64 },
    Latency(#[serde(with = "number_wire::optional")] Option<f64>),
    Diagnostics(PeerDiagnostics<'a>),
}

#[derive(Serialize)]
struct PeerReply<'a> {
    state: &'a PeerState,
    answer: PeerAnswer<'a>,
}

impl PeerState {
    fn fresh_rtt(&self, time: f64) -> Option<f64> {
        self.rtt_at.filter(|at| time - at < 3000.).and(self.rtt)
    }

    fn diagnostics(&self, time: f64) -> PeerDiagnostics<'_> {
        PeerDiagnostics {
            rtt_ms: self.fresh_rtt(time),
            state_age_ms: jmax(0., time - self.last_pose_at),
            sent: self.sent,
            received: self.received,
            relayed: self.relayed,
            dropped: self.dropped,
            repairs: self.repairs,
            forced_relay: self.forced,
            reason: &self.reason,
            motion_age_ms: self
                .last_rtc_at
                .is_finite()
                .then(|| jmax(0., time - self.last_rtc_at)),
            ack_age_ms: self
                .acked_at
                .is_finite()
                .then(|| jmax(0., time - self.acked_at)),
            recovery_ms: self
                .healthy_since
                .map_or(0., |since| jmax(0., time - since)),
            cooldown_ms: jmax(0., self.cooldown_until - time),
            switches: self.switches,
        }
    }

    fn new(time: f64, previous: PeerHistory) -> Self {
        let mut retired = previous.retired;
        if !previous.generation.is_empty() {
            if !retired.contains(&previous.generation) {
                retired.push(previous.generation);
            }
            if retired.len() > 16 {
                retired.remove(0);
            }
        }
        Self {
            retired,
            sent_sequences: Vec::new(),
            created: time,
            repair_at: time,
            last_pose_at: previous.last_pose_at.unwrap_or(time),
            last_relay_request: previous.last_relay_request.unwrap_or(f64::NEG_INFINITY),
            probe_at: f64::NEG_INFINITY,
            ack_at: f64::NEG_INFINITY,
            acked_at: f64::NEG_INFINITY,
            last_rtc_at: f64::NEG_INFINITY,
            cooldown_until: previous.cooldown_until.unwrap_or(time),
            switches: previous.switches.unwrap_or(0.),
            stats_at: f64::NEG_INFINITY,
            sent: previous.sent.unwrap_or(0.),
            received: previous.received.unwrap_or(0.),
            relayed: previous.relayed.unwrap_or(0.),
            dropped: previous.dropped.unwrap_or(0.),
            repairs: previous.repairs.unwrap_or(0.),
            tokens: 60.,
            token_at: time,
            disconnected_at: None,
            healthy_since: None,
            bad_rtt_since: None,
            rtt_at: None,
            rtt: None,
            last_ack_sequence: None,
            last_rtc_sequence: None,
            ping_at: None,
            transport_rtt: None,
            generation: String::new(),
            reason: "probing".to_owned(),
            ice_route: "rtc".to_owned(),
            forced: true,
            relay_notice: previous.relay_notice,
            candidate: None,
        }
    }

    fn set_field(&mut self, key: &str, value: PeerFieldValue<'_>) -> Result<(), String> {
        match key {
            "created" => self.created = value.number(),
            "repairAt" => self.repair_at = value.number(),
            "lastPoseAt" => self.last_pose_at = value.number(),
            "lastRelayRequest" => self.last_relay_request = value.number(),
            "probeAt" => self.probe_at = value.number(),
            "ackAt" => self.ack_at = value.number(),
            "ackedAt" => self.acked_at = value.number(),
            "lastRtcAt" => self.last_rtc_at = value.number(),
            "cooldownUntil" => self.cooldown_until = value.number(),
            "switches" => self.switches = value.number(),
            "statsAt" => self.stats_at = value.number(),
            "sent" => self.sent = value.number(),
            "received" => self.received = value.number(),
            "relayed" => self.relayed = value.number(),
            "dropped" => self.dropped = value.number(),
            "repairs" => self.repairs = value.number(),
            "tokens" => self.tokens = value.number(),
            "tokenAt" => self.token_at = value.number(),
            "disconnectedAt" => self.disconnected_at = value.optional_number(),
            "healthySince" => self.healthy_since = value.optional_number(),
            "badRttSince" => self.bad_rtt_since = value.optional_number(),
            "rttAt" => self.rtt_at = value.optional_number(),
            "rtt" => self.rtt = value.optional_number(),
            "lastAckSequence" => self.last_ack_sequence = value.optional_number(),
            "lastRtcSequence" => self.last_rtc_sequence = value.optional_number(),
            "pingAt" => self.ping_at = value.optional_number(),
            "transportRtt" => self.transport_rtt = value.optional_number(),
            "generation" => self.generation = value.text()?,
            "reason" => self.reason = value.text()?,
            "iceRoute" => self.ice_route = value.text()?,
            "forced" => self.forced = value.boolean()?,
            "relayNotice" => self.relay_notice = value.boolean()?,
            "candidate" => {
                self.candidate = if matches!(value, PeerFieldValue::Empty) {
                    None
                } else {
                    Some(value.text()?)
                }
            }
            _ => return Err(error("Invalid peer field")),
        }
        Ok(())
    }

    fn increment(&mut self, key: &str) -> Result<(), String> {
        let count = match key {
            "switches" => &mut self.switches,
            "sent" => &mut self.sent,
            "received" => &mut self.received,
            "relayed" => &mut self.relayed,
            "dropped" => &mut self.dropped,
            "repairs" => &mut self.repairs,
            _ => return Err(error("Invalid peer counter")),
        };
        *count += 1.;
        Ok(())
    }

    fn remove_sent(&mut self, sequence: f64) {
        self.sent_sequences
            .retain(|row| !sent_key(row.sequence, sequence));
    }

    fn force_pre(&mut self, reason: &str, notify: bool) -> ForcePlan {
        let switched = !self.forced;
        if switched {
            self.switches += 1.;
            self.relay_notice = notify;
        }
        ForcePlan {
            clock: switched || reason == "remote-request",
            notify: switched && notify,
        }
    }

    fn force_finish(&mut self, reason: &str, time: Option<f64>) {
        if let Some(time) = time {
            self.cooldown_until = time + 10000.;
            self.sent_sequences.clear();
            self.acked_at = f64::NEG_INFINITY;
            self.last_ack_sequence = None;
        }
        self.forced = true;
        self.reason = reason.to_owned();
        self.healthy_since = None;
        self.bad_rtt_since = None;
    }
}
pub(super) struct Peers {
    next: u32,
    states: BTreeMap<String, PeerState>,
    evaluations: BTreeMap<String, Vec<PeerEvaluation>>,
}
impl Peers {
    pub(super) fn new() -> Self {
        Self {
            next: 0,
            states: BTreeMap::new(),
            evaluations: BTreeMap::new(),
        }
    }

    fn connectivity<'a>(
        &self,
        rows: impl Iterator<Item = ConnectivityRow<'a>>,
        racing: bool,
        time: f64,
    ) -> Connectivity {
        let mut peers = 0;
        let mut healthy = 0;
        let mut best: Option<(&PeerState, f64)> = None;
        for row in rows {
            peers += 1;
            let Some(state) = row.peer.and_then(|id| self.states.get(id)) else {
                continue;
            };
            let pose = time - state.last_rtc_at;
            let ack = time - state.acked_at;
            if racing && row.open && pose <= 2000. && ack <= 2000. {
                healthy += 1;
            }
            let distance = jmax(pose, ack);
            if best.as_ref().is_none_or(|(_, old)| distance < *old) {
                best = Some((state, distance));
            }
        }
        let age = |stamp: f64| stamp.is_finite().then(|| age_word(time - stamp));
        let best = best.map(|(state, _)| state);
        Connectivity {
            p2p_race_active: racing,
            p2p_peers: peers,
            p2p_healthy_peers: healthy,
            p2p_motion_age_ms: best.and_then(|state| age(state.last_rtc_at)),
            p2p_ack_age_ms: best.and_then(|state| age(state.acked_at)),
            recent: healthy > 0,
        }
    }

    pub(super) fn command(&mut self, _op: u32, a: &[f64], text: &str) -> Answer {
        let v = input(text)?;
        let op = v["operation"].as_str().unwrap_or("");
        let created = if op == "create" {
            self.next = self
                .next
                .checked_add(1)
                .ok_or_else(|| error("Peer policy identity exhausted"))?;
            Some(format!("peer{}", self.next))
        } else {
            None
        };
        let id = created
            .as_deref()
            .unwrap_or_else(|| v["peer"].as_str().unwrap_or(""));
        let time = a.first().copied().unwrap_or(f64::NAN);
        if ["maintenance-delay", "gather-delay", "control-size"].contains(&op) {
            return Ok(
                json!({"state":{},"answer":match op{"maintenance-delay"=>json!(1000.),"gather-delay"=>json!(10000.),_=>json!(!(time>256.))}}),
            );
        }
        if op == "mask" {
            let mut mask = 0u32;
            for slot in v["slots"].as_array().into_iter().flatten() {
                mask |= 1u32
                    .wrapping_shl(openkart_simulation::app_runtime::number_word(num(slot)) & 31);
            }
            return Ok(
                json!({"state":{},"answer":(mask&openkart_simulation::app_runtime::number_word(time))as i32}),
            );
        }
        if op == "connectivity" {
            let rows = v["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(ConnectivityRow::read);
            let connectivity = self.connectivity(rows, v["racing"] == true, time);
            return Ok(json!({"state": {}, "answer": connectivity}));
        }
        if op == "create" {
            let previous = if v["previous"].is_null() {
                PeerHistory::default()
            } else {
                serde_json::from_value(v["previous"].clone())
                    .map_err(|_| error("Invalid prior peer policy state"))?
            };
            self.states
                .insert(id.to_owned(), PeerState::new(time, previous));
        }
        if op == "increment-copy" {
            let mut previous: PeerState = serde_json::from_value(v["previous"].clone())
                .map_err(|_| error("Invalid prior peer policy state"))?;
            previous.increment(v["key"].as_str().unwrap_or(""))?;
            self.states.remove(id);
            self.evaluations.remove(id);
            return Ok(json!({"state":previous,"answer":null}));
        }
        let command = PeerCommand::read(op, &v, a, time);
        let remove = matches!(command, PeerCommand::Remove);
        let reply = json!(self.apply(id, command, time)?);
        if remove {
            self.states.remove(id);
            self.evaluations.remove(id);
        }
        Ok(reply)
    }

    fn apply<'a>(
        &'a mut self,
        id: &'a str,
        command: PeerCommand<'_>,
        time: f64,
    ) -> Result<PeerReply<'a>, String> {
        let s = self
            .states
            .get_mut(id)
            .ok_or_else(|| error("Native peer policy owner missing"))?;
        let answer = match command {
            PeerCommand::Create => PeerAnswer::Status(id),
            PeerCommand::Set { key, field } => {
                s.set_field(key.ok_or_else(|| error("Invalid peer field"))?, field)?;
                PeerAnswer::Empty
            }
            PeerCommand::Increment(key) => {
                s.increment(key)?;
                PeerAnswer::Empty
            }
            PeerCommand::Snapshot | PeerCommand::Remove => PeerAnswer::Empty,
            PeerCommand::ForcePre { reason, notify } => {
                PeerAnswer::Force(s.force_pre(reason, notify))
            }
            PeerCommand::ForceFinish { reason, time } => {
                s.force_finish(reason, time);
                PeerAnswer::Empty
            }
            PeerCommand::Request { room } => {
                let allowed = room && s.relay_notice && !(time - s.last_relay_request < 10000.);
                if allowed {
                    s.last_relay_request = time;
                }
                PeerAnswer::Flag(allowed)
            }
            PeerCommand::EvaluatePre {
                open,
                connection,
                motion_buffer,
                control_buffer,
            } => {
                if !open {
                    PeerAnswer::Status(
                        if matches!(connection, Connection::Closed | Connection::Disconnected) {
                            "disconnected"
                        } else if time - s.created >= 15000. {
                            "connect-timeout"
                        } else {
                            "connecting"
                        },
                    )
                } else if motion_buffer > 8192. || control_buffer > 4096. {
                    PeerAnswer::Status("buffered")
                } else {
                    self.evaluations
                        .entry(id.to_owned())
                        .or_default()
                        .push(PeerEvaluation {
                            motion: time - s.last_rtc_at <= 2000.,
                            ack: time - s.acked_at <= 2000.,
                            rtt: s.rtt_at.is_some_and(|at| time - at < 3000.),
                        });
                    PeerAnswer::Empty
                }
            }
            PeerCommand::EvaluateFinish { relay } => {
                let PeerEvaluation { motion, ack, rtt } = self
                    .evaluations
                    .get_mut(id)
                    .and_then(Vec::pop)
                    .ok_or_else(|| error("Missing peer evaluation"))?;
                let bad = relay.map_or(600., |relay| jmax(250., relay + 100.));
                let good = relay.map_or(400., |relay| jmax(200., relay + 50.));
                if !s.forced {
                    if !motion {
                        PeerAnswer::Status("motion-stalled")
                    } else if !ack || !rtt {
                        PeerAnswer::Status("ack-stalled")
                    } else {
                        if s.rtt.unwrap_or(f64::NAN) > bad {
                            if s.bad_rtt_since.is_none() {
                                s.bad_rtt_since = Some(time);
                            }
                            if time - s.bad_rtt_since.unwrap_or(f64::NAN) >= 3000. {
                                PeerAnswer::Status("high-rtt")
                            } else {
                                PeerAnswer::Empty
                            }
                        } else {
                            s.bad_rtt_since = None;
                            PeerAnswer::Empty
                        }
                    }
                } else {
                    if !motion || !ack || !rtt || s.rtt.unwrap_or(f64::NAN) > good {
                        s.healthy_since = None;
                    } else {
                        if s.healthy_since.is_none() {
                            s.healthy_since = Some(time);
                        }
                        if time - s.healthy_since.unwrap_or(f64::NAN) >= 5000.
                            && time >= s.cooldown_until
                        {
                            s.forced = false;
                            s.reason = "healthy".to_owned();
                            s.switches += 1.;
                            s.relay_notice = false;
                        }
                    }
                    PeerAnswer::Empty
                }
            }
            PeerCommand::Route { open } => {
                PeerAnswer::Status(if !s.forced && open && time <= 8192. {
                    s.ice_route.as_str()
                } else {
                    "server"
                })
            }
            PeerCommand::SendPlan { open, buffered } => PeerAnswer::Send {
                relay: s.forced || !open || buffered > 8192.,
                probe: s.forced && open && buffered <= 8192. && time - s.probe_at >= 1000.,
            },
            PeerCommand::Sent { probe, sequence } => {
                if probe {
                    s.probe_at = time;
                }
                let rows = &mut s.sent_sequences;
                rows.retain(|row| !(time - row.sent_at > 2000.));
                if let Some(row) = rows.iter_mut().find(|row| sent_key(row.sequence, sequence)) {
                    row.sent_at = time;
                } else {
                    rows.push(SentSequence {
                        sequence,
                        sent_at: time,
                    });
                }
                if rows.len() > 64 {
                    rows.remove(0);
                }
                PeerAnswer::Empty
            }
            PeerCommand::SendError => {
                s.remove_sent(time);
                s.dropped += 1.;
                PeerAnswer::Empty
            }
            PeerCommand::MaskPeer { relay, slot } => {
                let mask = openkart_simulation::app_runtime::number_word(time);
                let bit =
                    1u32.wrapping_shl(openkart_simulation::app_runtime::number_word(slot) & 31);
                if relay {
                    s.relayed += 1.;
                    PeerAnswer::Mask((mask | bit) as i32)
                } else {
                    PeerAnswer::Mask((mask & !bit) as i32)
                }
            }
            PeerCommand::Token => {
                let elapsed = jmax(0., time - s.token_at);
                let tokens = s.tokens + elapsed * 0.06;
                s.tokens = if tokens.is_nan() {
                    tokens
                } else {
                    tokens.min(60.)
                };
                s.token_at = time;
                if s.tokens < 1. {
                    s.dropped += 1.;
                    PeerAnswer::Flag(false)
                } else {
                    s.tokens -= 1.;
                    PeerAnswer::Flag(true)
                }
            }
            PeerCommand::Sequence => {
                let accepted = s.last_rtc_sequence.is_none()
                    || newer(time, s.last_rtc_sequence.unwrap_or(f64::NAN));
                if accepted {
                    s.last_rtc_sequence = Some(time);
                }
                PeerAnswer::Flag(accepted)
            }
            PeerCommand::Ack => PeerAnswer::Flag(time - s.ack_at >= 250.),
            PeerCommand::ControlOpen { open } => PeerAnswer::Flag(open && !(time > 4096.)),
            PeerCommand::Control(message) => match message {
                ControlMessage::Ping { at } if at.is_finite() => {
                    PeerAnswer::Pong { r#type: "pong", at }
                }
                ControlMessage::Pong { at }
                    if s.ping_at.is_some()
                        && at == s.ping_at.unwrap_or(f64::NAN)
                        && time - at >= 0.
                        && time - at < 3000. =>
                {
                    s.rtt = Some(time - at);
                    s.rtt_at = Some(time);
                    PeerAnswer::Empty
                }
                ControlMessage::MotionAck { sequence }
                    if sequence.is_finite()
                        && sequence.fract() == 0.
                        && (0. ..=4294967295.).contains(&sequence) =>
                {
                    if let Some(row) = s
                        .sent_sequences
                        .iter()
                        .find(|row| sent_key(row.sequence, sequence))
                    {
                        if time - row.sent_at <= 2000.
                            && (s.last_ack_sequence.is_none()
                                || newer(sequence, s.last_ack_sequence.unwrap_or(f64::NAN)))
                        {
                            s.acked_at = time;
                            s.last_ack_sequence = Some(sequence);
                            s.remove_sent(sequence);
                        }
                    }
                    PeerAnswer::Empty
                }
                _ => PeerAnswer::Empty,
            },
            PeerCommand::StatsDue { open } => PeerAnswer::Flag(open && time - s.stats_at >= 5000.),
            PeerCommand::Repair {
                authority,
                pending,
                connection,
                open,
                channel_closed,
            } => {
                if !authority || pending || time - s.repair_at < 5000. {
                    PeerAnswer::Empty
                } else {
                    if matches!(connection, Connection::Disconnected) && s.disconnected_at.is_none()
                    {
                        s.disconnected_at = Some(time);
                    }
                    let closed = matches!(connection, Connection::Closed) || channel_closed;
                    let stalled = open
                        && s.forced
                        && !s.sent_sequences.is_empty()
                        && time - jmax(jmax(s.created, s.last_rtc_at), s.acked_at) >= 5000.;
                    let timeout = !open && time - s.created >= 15000.;
                    if closed
                        || stalled
                        || (s.disconnected_at.is_some()
                            && time - s.disconnected_at.unwrap_or(f64::NAN) >= 3000.)
                        || timeout
                    {
                        s.repairs += 1.;
                        s.repair_at = time;
                        PeerAnswer::Status(if closed || stalled || timeout {
                            "replace"
                        } else {
                            "restart"
                        })
                    } else {
                        PeerAnswer::Empty
                    }
                }
            }
            PeerCommand::Latency { direct } => {
                PeerAnswer::Latency(direct.then(|| s.fresh_rtt(time)).flatten())
            }
            PeerCommand::StatsRtt => {
                if time.is_finite() {
                    s.transport_rtt = Some(time * 1000.);
                }
                PeerAnswer::Empty
            }
            PeerCommand::Diagnostics => PeerAnswer::Diagnostics(s.diagnostics(time)),
            PeerCommand::Unknown => return Err(error("Invalid peer policy operation")),
        };
        Ok(PeerReply { state: s, answer })
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_validation_and_two_phase_callbacks_keep_wire_order() {
        let mut peers = Peers::new();
        let invalid_set = r#"{"operation":"set","peer":"peer2"}"#;
        assert_eq!(
            peers.command(0, &[], invalid_set).unwrap_err(),
            "Native peer policy owner missing"
        );
        let invalid_create = r#"{"operation":"create","previous":true}"#;
        assert_eq!(
            peers.command(0, &[1000.], invalid_create).unwrap_err(),
            "Invalid prior peer policy state"
        );
        let created = peers
            .command(0, &[1000.], r#"{"operation":"create"}"#)
            .unwrap();
        assert_eq!(created["answer"], "peer2");
        assert_eq!(
            peers.command(0, &[], invalid_set).unwrap_err(),
            "Invalid peer field"
        );

        let begin = r#"{"operation":"evaluate0","peer":"peer2","open":true}"#;
        assert_eq!(
            peers.command(0, &[1000., 8193.], begin).unwrap()["answer"],
            "buffered"
        );
        let finish = r#"{"operation":"evaluate1","peer":"peer2"}"#;
        assert_eq!(
            peers.command(0, &[1000.], finish).unwrap_err(),
            "Missing peer evaluation"
        );
        let state = peers.states.get_mut("peer2").unwrap();
        state.forced = false;
        state.last_rtc_at = 1000.;
        state.acked_at = 1000.;
        state.rtt_at = Some(1000.);
        assert!(peers.command(0, &[1000.], begin).unwrap()["answer"].is_null());
        assert!(peers.command(0, &[4001.], begin).unwrap()["answer"].is_null());
        assert_eq!(
            peers.command(0, &[4001.], finish).unwrap()["answer"],
            "motion-stalled"
        );
        assert!(peers.command(0, &[4001.], finish).unwrap()["answer"].is_null());

        let ping = r#"{"operation":"control1","peer":"peer2",
            "kind":[65648, "ignored", 105, 110, 103]}"#;
        assert_eq!(
            peers.command(0, &[4001., 4000.], ping).unwrap()["answer"],
            json!({"type":"pong","at":4000.})
        );
        assert!(peers.command(0, &[4001., f64::NAN], ping).unwrap()["answer"].is_null());
    }

    #[test]
    fn diagnostics_and_connectivity_keep_wire_clock_rules() {
        let mut peers = Peers::new();
        peers
            .command(0, &[9000.], r#"{"operation":"create"}"#)
            .unwrap();
        let state = peers.states.get_mut("peer1").unwrap();
        state.last_rtc_at = 8000.;
        state.acked_at = 9000.5;
        state.rtt_at = Some(7000.5);
        state.rtt = Some(f64::INFINITY);
        state.healthy_since = Some(f64::NAN);
        state.sent = -0.;
        let connectivity = r#"{"operation":"connectivity","racing":true,"rows":[
            {"id":"peer1","open":true,"motion":8192,"control":4096},
            {"id":"peer1","open":true,"motion":8193,"control":4096},
            {"id":"missing","open":true,"motion":0,"control":0},false]}"#;
        assert_eq!(
            peers.command(0, &[10000.], connectivity).unwrap(),
            json!({"state":{},"answer":{
                "p2pRaceActive":true,"p2pPeers":4,"p2pHealthyPeers":1,
                "p2pMotionAgeMs":2000.,"p2pAckAgeMs":1000.,"recent":true
            }})
        );
        let answer = peers.command(0, &[f64::INFINITY], connectivity).unwrap();
        assert_eq!(answer["answer"]["p2pMotionAgeMs"], json!(4294967295.));
        assert_eq!(answer["answer"]["recent"], false);
        let answer = peers.command(0, &[f64::NAN], connectivity).unwrap();
        assert_eq!(answer["answer"]["p2pAckAgeMs"], json!({"$number":"NaN"}));
        let diagnostics = r#"{"operation":"diagnostics","peer":"peer1"}"#;
        let answer = peers.command(0, &[10000.], diagnostics).unwrap();
        assert_eq!(
            answer["answer"],
            json!({
                "rttMs":{"$number":"Infinity"},"stateAgeMs":1000.,"sent":-0.,
                "received":0.,"relayed":0.,"dropped":0.,"repairs":0.,
                "forcedRelay":true,"reason":"probing","motionAgeMs":2000.,
                "ackAgeMs":999.5,"recoveryMs":{"$number":"NaN"},"cooldownMs":0.,
                "switches":0.
            })
        );
        assert!(answer["answer"]["sent"]
            .as_f64()
            .unwrap()
            .is_sign_negative());
        let answer = peers.command(0, &[10000.5], diagnostics).unwrap();
        assert!(answer["answer"]["rttMs"].is_null());
        let latency = r#"{"operation":"latency","peer":"peer1","direct":true}"#;
        let answer = peers.command(0, &[10000.5], latency).unwrap();
        assert!(answer["answer"].is_null());
    }
}
// Optimization note (peer-transport-residency): preserve original token/sequence/ACK,
// freshness, hysteresis, repair deadlines and callback boundaries. A typed plan
// ring could reduce snapshots; gains NOT_MEASURED. First prove timer edges,
// malformed control/send failures/replacement/reentrancy and CPU/full-frame GPU.

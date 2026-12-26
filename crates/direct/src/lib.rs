//! Direct racing. Protocol values contain no engine identifiers.
//! Stream and datagram framing are independent of the underlying transport.
use openkart_race_host::{
    action,
    authority::{Authority, Manifest, Results},
    host::inputs::*,
    session::Action,
    DraftOutput, GateEvent, InputEdge, RolloutFrame, TeamNitroFrame, TeamScore,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub mod prediction;
mod world;
pub use world::*;

/// Direct stream and datagram envelope. Independent of input logs, .okr
/// recordings and gameplay revisions. Check before decoding the payload.
/// v4 carries the host's lobby clock and optional settlement details.
pub const VERSION: u16 = 4;

#[derive(Deserialize)]
#[serde(try_from = "u16")]
struct WireVersion;
impl TryFrom<u16> for WireVersion {
    type Error = String;
    fn try_from(value: u16) -> Result<Self, String> {
        if value != VERSION {
            return Err(format!(
                "Unsupported direct protocol {value}, expected {VERSION}"
            ));
        }
        Ok(Self)
    }
}
pub const MTU: usize = 1200;
pub const MAX_STREAM: usize = 1 << 20;
pub const REDUNDANCY: usize = 4;

pub fn encode<T: Serialize>(race: RaceId, value: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&(VERSION, race.0, value)).map_err(|e| e.to_string())
}
pub fn decode<T: serde::de::DeserializeOwned>(race: RaceId, bytes: &[u8]) -> Result<T, String> {
    if bytes.len() > MAX_STREAM {
        return Err("Message too large".into());
    }
    let (_, id, payload): (WireVersion, u64, T) =
        serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if id != race.0 {
        return Err("Wrong race".into());
    }
    Ok(payload)
}

// Explicit required fields. Never deserialize a Roster without validation.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Agreement {
    roster: Vec<(u64, u64, u8)>,
    dynamic: bool,
    rules: openkart_race_host::match_rules::MatchRules,
    rules_digest: [u8; 32],
    track: String,
    collision: [u8; 32],
    checkpoints: [u8; 32],
    vehicle: [u8; 32],
    limits: openkart_race_host::authority::Limits,
}
impl From<&Manifest> for Agreement {
    fn from(m: &Manifest) -> Self {
        Self {
            roster: m
                .roster
                .entries()
                .iter()
                .map(|e| (e.participant.0, e.vehicle.0, e.slot))
                .collect(),
            dynamic: m.dynamic,
            rules: m.rules.clone(),
            rules_digest: m.rules.digest(),
            track: m.track.clone(),
            collision: m.collision,
            checkpoints: m.checkpoints,
            vehicle: m.vehicle,
            limits: m.limits,
        }
    }
}
impl Agreement {
    fn roster(&self, race: RaceId) -> Result<Roster, String> {
        let mut roster = Roster::new(
            race,
            self.roster
                .iter()
                .map(|&(id, v, slot)| Entry {
                    participant: ParticipantId(id),
                    vehicle: VehicleId(v),
                    slot,
                })
                .collect(),
        )?;
        if let Some(teams) = &self.rules.teams {
            roster = roster.with_teams(teams.ids.clone())?;
        }
        Ok(roster)
    }

    pub fn check(&self, m: &Manifest) -> Result<(), String> {
        let roster = self.roster(m.roster.race())?;
        // Exhaustive construction forces every new manifest field through
        // the wire. Never fill missing peer values from the local manifest.
        m.validate(&Manifest {
            roster,
            rules: self.rules.clone(),
            dynamic: self.dynamic,
            track: self.track.clone(),
            collision: self.collision,
            checkpoints: self.checkpoints,
            vehicle: self.vehicle,
            limits: self.limits,
        })?;
        self.check_rules()
    }

    fn check_rules(&self) -> Result<(), String> {
        if !self.rules.peers.is_empty() && self.rules.peers.len() + 1 != self.roster.len() {
            return Err("Invalid room loadout count".into());
        }
        if self.rules.digest() != self.rules_digest {
            return Err("Incompatible rules digest".into());
        }
        // Recordings and settlement journals can be read before a local
        // manifest exists. A valid historic digest alone cannot admit them.
        if self.rules.physics != openkart_race_host::match_rules::PHYSICS_REVISION {
            return Err("Incompatible rules.physics".into());
        }
        if self
            .rules
            .contact
            .is_some_and(|revision| revision != openkart_race_host::match_rules::CONTACT_REVISION)
        {
            return Err("Incompatible rules.contact".into());
        }
        if let Some(team) = &self.rules.teams {
            if team.revision != openkart_race_host::match_rules::TEAM_REVISION
                || team.points != openkart_race_host::match_rules::TEAM_POINTS
            {
                return Err("Incompatible rules.teams".into());
            }
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy)]
pub struct Event {
    pub id: u64,
    pub step: u32,
    pub slot: u8,
    pub gate: u32,
    pub lap: u32,
    pub time_ms: f64,
    /// Zero denotes an ordinary gate.
    pub rank: u8,
}
impl From<&GateEvent> for Event {
    fn from(e: &GateEvent) -> Self {
        Self {
            id: e.id,
            step: e.step,
            slot: e.slot,
            gate: e.pass.gate,
            lap: e.pass.lap,
            time_ms: e.pass.time_ms(),
            rank: e.rank.unwrap_or(0),
        }
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Finish {
    pub steps: u32,
    pub ranked: Vec<Event>,
    pub dnf: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teams: Vec<TeamScore>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winning_team: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perfect: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details_by_seat: Vec<openkart_race_host::ResultDetail>,
}
impl From<&Results> for Finish {
    fn from(r: &Results) -> Self {
        Self {
            teams: r.teams.clone(),
            perfect: None,
            details_by_seat: vec![],
            winning_team: r.winning_team(),
            steps: r.steps,
            ranked: r.finishers.iter().map(Event::from).collect(),
            dnf: r.dnf.iter().map(|id| id.0).collect(),
        }
    }
}

fn no_reload(mask: &u8) -> bool {
    *mask == 0
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub enum Reliable {
    Applied {
        step: u32,
        #[serde(default, skip_serializing_if = "no_reload")]
        reloading: u8,
        commands: Vec<Option<Controls>>,
    },
    Loaded(Box<Agreement>),
    Lobby {
        ready: u8,
        total: u8,
        remaining_ms: u32,
    },
    Start {
        first: u64,
        go: u64,
    },
    Gate(Event),
    Contact {
        id: u64,
        slots: [u8; 2],
    },
    Item {
        id: u64,
        owner: u8,
        target: u8,
        item: Prize,
        outcome: Effect,
        cast: Option<u64>,
    },
    Baseline(Box<NetworkSnapshot>),
    Result(Finish),
    Receipt(Finish),
    Resync,
    Saved,
}

/// Absolute held mask plus ordered edges packed as (action << 1) | down.
// A lost transition is repaired from the next absolute held mask.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone, Default)]
pub struct Controls(pub u8, pub Vec<u8>);
impl Controls {
    const MAX_EDGES: usize = 12;
    // The receiver also repairs transitions for the eight held buttons.
    const MAX_EFFECTIVE_EDGES: usize = Self::MAX_EDGES + 8;

    pub fn from_edges(held: Action, edges: &[InputEdge]) -> Result<Self, String> {
        let mut packed = vec![];
        for edge in edges {
            if edge.action > 127 {
                return Err("Invalid action".into());
            }
            packed.push((edge.action as u8) << 1 | u8::from(edge.down));
        }
        let result = Self(held.mask(), packed);
        if !result.valid() {
            return Err("Invalid edges".into());
        }
        Ok(result)
    }
    fn valid(&self) -> bool {
        if self.1.len() > Self::MAX_EDGES {
            return false;
        }
        let mut held = Action::from_mask(self.0);
        for &edge in &self.1 {
            let key = u32::from(edge >> 1);
            if key != action::RESET {
                let mut probe = Action::default();
                probe.apply_edge(key, true);
                if probe.mask() == 0 {
                    return false;
                }
            }
            held.apply_edge(key, edge & 1 != 0);
        }
        held.mask() == self.0
    }
    pub fn input(
        &self,
        race: RaceId,
        id: ParticipantId,
        step: u32,
        before: u8,
    ) -> Result<StepInput, String> {
        if !self.valid() {
            return Err("Invalid controls".into());
        }
        let held = Action::from_mask(self.0);
        let mut buf = [InputEdge::default(); 8];
        let mut current = Action::from_mask(before);
        let mut edges = [InputEdge::default(); Self::MAX_EFFECTIVE_EDGES];
        for (out, &edge) in edges.iter_mut().zip(&self.1) {
            let action = u32::from(edge >> 1);
            let down = edge & 1 != 0;
            current.apply_edge(action, down);
            *out = InputEdge { action, down };
        }
        let repairs = held.edges(current, &mut buf);
        let len = self.1.len() + repairs.len();
        edges[self.1.len()..len].copy_from_slice(repairs);
        StepInput::from_edges(
            race,
            id,
            step.into(),
            u64::from(step) + 1,
            held,
            &edges[..len],
        )
        .map_err(String::from)
    }
}
#[derive(Serialize, Deserialize, Debug)]
pub struct Inputs {
    pub participant: u64,
    pub rows: Vec<(u32, u64, Controls)>,
}

/// Created once by the owner of an authenticated seat. Sequence is target + 1,
/// so a future packet can never raise M0's watermark past an earlier command.
pub struct Seat {
    race: RaceId,
    id: ParticipantId,
    policy: Policy,
    future: BTreeMap<u32, Controls>,
    tape: Vec<Option<Controls>>,
    held: u8,
    missing: u64,
    ack: u64,
}
impl Seat {
    pub fn new(roster: &Roster, id: ParticipantId, policy: Policy) -> Result<Self, String> {
        roster.index(roster.race(), id)?;
        Ok(Self {
            race: roster.race(),
            id,
            policy,
            future: BTreeMap::new(),
            tape: vec![],
            held: 0,
            missing: 0,
            ack: 0,
        })
    }
    pub fn depth(&self) -> usize {
        self.future.len()
    }
    pub fn receive(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() > MTU {
            return false;
        }
        let Ok(packet) = decode::<Inputs>(self.race, bytes) else {
            return false;
        };
        if packet.participant != self.id.0
            || packet.rows.is_empty()
            || packet.rows.len() > REDUNDANCY
        {
            return false;
        }
        let next = self.tape.len() as u64;
        let mut inserted = false;
        for (step, seq, c) in packet.rows {
            let t = u64::from(step);
            if seq != t + 1 || t < next || t - next > self.policy.ahead.min(64) || !c.valid() {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = self.future.entry(step) {
                entry.insert(c);
                inserted = true;
            }
        }
        inserted
    }
    pub fn due(&self) -> Result<Option<StepInput>, String> {
        let step = self.tape.len() as u32;
        self.future
            .get(&step)
            .map(|c| c.input(self.race, self.id, step, self.held))
            .transpose()
    }
    /// Called only after a successful authority commit.
    pub fn commit(&mut self) {
        let step = self.tape.len() as u32;
        let next = self.future.remove(&step);
        if let Some(c) = &next {
            self.held = c.0;
            self.missing = 0;
            self.ack = u64::from(step) + 1;
        } else {
            self.missing += 1;
            if self.missing > self.policy.hold_steps {
                self.held = 0;
            }
        }
        self.tape.push(next);
    }
}

// Grid order matches the validated manifest. Quantization is display-only.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Remote(pub [i32; 3], pub [i16; 3], pub u64, pub bool);
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct TeamNitroState {
    pub gauge: TeamNitroFrame,
    pub slots: [f64; 3],
    pub disabled: [bool; 3],
    pub lock_started_ms: f64,
}

impl TeamNitroState {
    fn for_frame(frame: &RolloutFrame) -> Option<Self> {
        frame.team_nitro.map(|gauge| Self {
            gauge,
            slots: frame.slots,
            disabled: frame.slot_disabled,
            lock_started_ms: frame.slot_window_start_ms,
        })
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct State {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub gauge: f64,
    pub drifting: bool,
    #[serde(default, skip_serializing_if = "DraftOutput::is_idle")]
    pub draft: DraftOutput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_nitro: Option<TeamNitroState>,
    pub booster: u32,
    pub lap: u32,
    pub section: u32,
    pub phase: u32,
    pub reset: bool,
}
impl From<&RolloutFrame> for State {
    fn from(f: &RolloutFrame) -> Self {
        Self {
            position: f.position,
            velocity: f.velocity,
            gauge: f.gauge_ratio,
            drifting: f.drifting,
            draft: f.draft,
            team_nitro: TeamNitroState::for_frame(f),
            booster: f.booster_state,
            lap: f.lap,
            section: f.section,
            phase: f.phase,
            reset: f.reset_kart_action,
        }
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct NetworkSnapshot {
    /// Only requested on the ordered presentation stream, never in datagrams.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<RolloutFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<World>,
    /// Owner-only lateral offsets at the first three route samples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<[Option<f32>; 3]>,
    pub owner: u64,
    pub end: u32,
    pub cursor: u64,
    pub cars: Vec<Remote>,
    pub state: State,
    pub held: u8,
    // Static, non-interacting driving has an exact portable representation:
    // replay from the agreed spawn or a locally verified prefix. None is a
    // missing input, distinct from a received neutral frame.
    pub history: Vec<Option<Controls>>,
}
impl NetworkSnapshot {
    /// Only shorten the redundant history. A receiver without enough overlap
    /// will request the reliable baseline, never guess the missing steps.
    pub fn datagram(self, race: RaceId) -> Result<Vec<u8>, String> {
        self.fit(race, MTU)
    }
    fn fit(mut self, race: RaceId, budget: usize) -> Result<Vec<u8>, String> {
        loop {
            let bytes = encode(race, &self)?;
            if bytes.len() <= budget {
                return Ok(bytes);
            }
            if self.history.is_empty() {
                return Err("Use reliable baseline".into());
            }
            self.history.drain(..self.history.len().div_ceil(2));
        }
    }

    pub fn capture(a: &Authority, seats: &[Seat], index: usize, cursor: u64, full: bool) -> Self {
        let world = requires_baselines(a.manifest()).then(|| World::capture(a));
        let cars = Self::cars(a, seats);
        Self::for_owner(a, Some(&seats[index]), index, cursor, full, cars, world)
    }

    fn cars(a: &Authority, seats: &[Seat]) -> Vec<Remote> {
        a.frames()
            .iter()
            .zip(seats)
            .map(|(f, s)| {
                Remote(
                    f.position.map(|v| (v * 1000.).round() as i32),
                    f.forward.map(|v| (v * 32767.).round() as i16),
                    s.ack,
                    a.is_dnf(s.id).unwrap(),
                )
            })
            .collect()
    }

    fn for_owner(
        a: &Authority,
        row: Option<&Seat>,
        index: usize,
        cursor: u64,
        full: bool,
        mut cars: Vec<Remote>,
        world: Option<World>,
    ) -> Self {
        // Spectators see the leading grid slot as a camera target only.
        // Never copy that driver's input tape or acknowledgements to them.
        let (owner, held, history) = if let Some(row) = row {
            let from = if world.is_some() {
                row.tape.len()
            } else if full {
                0
            } else {
                row.tape.len().saturating_sub(18)
            };
            (row.id.0, row.held, row.tape[from..].to_vec())
        } else {
            for car in &mut cars {
                car.2 = 0;
            }
            (0, 0, Vec::new())
        };
        Self {
            frames: vec![],
            world,
            ahead: None,
            owner,
            end: a.steps(),
            cursor,
            cars,
            state: State::from(&a.frames()[index]),
            held,
            history,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn m3_bound_seat_reorders_and_rejects_bad_packets() {
        let race = RaceId(7);
        let id = ParticipantId(2);
        let roster = Roster::new(
            race,
            vec![Entry {
                participant: id,
                slot: 1,
                vehicle: VehicleId(8),
            }],
        )
        .unwrap();
        let mut seat = Seat::new(
            &roster,
            id,
            Policy {
                ahead: 4,
                hold_steps: 1,
            },
        )
        .unwrap();
        let packet = |race, id, t, seq, taps| {
            encode(
                race,
                &Inputs {
                    participant: id,
                    rows: vec![(t, seq, Controls(1, taps))],
                },
            )
            .unwrap()
        };
        for bad in [
            vec![0; MTU + 1],
            vec![1],
            packet(RaceId(6), 2, 0, 1, vec![]),
            packet(race, 3, 0, 1, vec![]),
            packet(race, 2, 5, 6, vec![]),
            packet(race, 2, 0, 2, vec![]),
            packet(race, 2, 0, 1, vec![99]),
        ] {
            assert!(!seat.receive(&bad));
        }
        let tap = packet(
            race,
            2,
            1,
            2,
            vec![action::BOOST as u8 * 2 + 1, action::BOOST as u8 * 2],
        );
        assert!(seat.receive(&tap));
        assert!(!seat.receive(&tap));
        assert!(seat.receive(&packet(race, 2, 0, 1, vec![])));
        assert_eq!(seat.due().unwrap().unwrap().frame().edges.len(), 1);
        seat.commit();
        assert_eq!(seat.due().unwrap().unwrap().frame().edges.len(), 2);
        seat.commit();
        assert!(!seat.receive(&tap));
        seat.commit();
        assert_eq!(seat.held, 1);
        seat.commit();
        assert_eq!(seat.held, 0);
    }
    #[test]
    fn m3_mtu_keeps_newest_controls() {
        let race = RaceId(u64::MAX);
        let mut state = State::from(&RolloutFrame::default());
        state.position = [1234.567890123456; 3];
        let mut s = NetworkSnapshot {
            frames: vec![],
            world: None,
            ahead: None,
            owner: 7,
            end: 100,
            cursor: u64::MAX,
            cars: vec![Remote([i32::MIN; 3], [i16::MIN; 3], 100, false); 8],
            state,
            held: 0,
            history: vec![Some(Controls(0, vec![22; 12])); 18],
        };
        s.history[17] = None;
        assert!(encode(race, &s).unwrap().len() > MTU);
        let bytes = s.datagram(race).unwrap();
        assert!(bytes.len() <= MTU);
        let decoded: NetworkSnapshot = decode(race, &bytes).unwrap();
        assert_eq!(decoded.history.last(), Some(&None));
    }
    #[test]
    fn m3_required_version_and_start() {
        for bytes in [
            "[1,7,\"Resync\"]",
            "[2,7,\"Resync\"]",
            "[3,7,\"Resync\"]",
            "[4,7,{\"Start\":{\"go\":10}}]",
            "[4,7,{\"Loaded\":{}}]",
        ] {
            assert!(decode::<Reliable>(RaceId(7), bytes.as_bytes()).is_err());
        }
    }
}

#[cfg(test)]
mod agreement_tests;
#[cfg(test)]
mod m3;
pub mod transport;

/// Reliable stream order permits a single cursor per race, including after resync.
#[derive(Default)]
pub struct EventCursor(Option<u64>);
impl EventCursor {
    pub fn admit(&mut self, id: u64) -> bool {
        if self.0.is_some_and(|last| id <= last) {
            return false;
        }
        self.0 = Some(id);
        true
    }
}
pub mod room;
#[cfg(all(test, target_os = "linux"))]
mod server_allocator;
pub mod wal;

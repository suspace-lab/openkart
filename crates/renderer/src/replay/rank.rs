use super::event_wire::{Progress, WireIdentity};
use super::{error, input, Answer};
use serde::{Serialize, Serializer};
use serde_json::{json, Value};

pub(super) struct Rank(RankState);

enum RankState {
    Utility(RaceRankConfig),
    Roster(RosterRank),
    WinnerMotion(WinnerMotion),
    Countdown(FinishCountdown),
    Visibility(ReplayVisibility),
    Invalid,
}

struct RaceRankConfig {
    ruleset: WireIdentity,
    revision: WireIdentity,
    ability_ids: Vec<WireIdentity>,
}

struct AbilityVisibility {
    ruleset: WireIdentity,
    revision: WireIdentity,
    local_draw: WireIdentity,
    peer_draw: WireIdentity,
    same_player: bool,
}

impl AbilityVisibility {
    fn read(wire: &Value) -> Result<Option<Self>, String> {
        let Some(ability) = wire.get("ability") else {
            return Ok(None);
        };
        let local = id(&wire["localId"]);
        let peer = id(&wire["participantId"]);
        let invalid = || error("Stealth visibility requires a valid race player identity");
        let draws = ability["draws"].as_object().ok_or_else(invalid)?;
        Ok(Some(Self {
            ruleset: WireIdentity::read(&ability["ruleset"]),
            revision: WireIdentity::read(&ability["revision"]),
            local_draw: WireIdentity::read(draws.get(local).ok_or_else(invalid)?),
            peer_draw: WireIdentity::read(draws.get(peer).ok_or_else(invalid)?),
            same_player: local == peer,
        }))
    }

    fn visible(&self, config: &RaceRankConfig) -> Result<bool, String> {
        if config.ruleset != self.ruleset
            || config.revision != self.revision
            || !config.ability_ids.contains(&self.local_draw)
            || !config.ability_ids.contains(&self.peer_draw)
        {
            return Err(error(
                "Stealth visibility requires a valid race player identity",
            ));
        }
        Ok(self.same_player
            || !matches!(&self.peer_draw, WireIdentity::Identifier(id) if id == "invisibility"))
    }
}

impl RaceRankConfig {
    fn read(value: &Value) -> Self {
        Self {
            ruleset: WireIdentity::read(&value["ruleset"]),
            revision: WireIdentity::read(&value["revision"]),
            ability_ids: value["abilityIds"]
                .as_array()
                .into_iter()
                .flatten()
                .map(WireIdentity::read)
                .collect(),
        }
    }
}
fn id(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.)
}
fn truth(v: &Value) -> bool {
    !v.is_null() && v != &Value::Bool(false)
}
fn compare(a: f64, b: f64) -> std::cmp::Ordering {
    a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
}
impl Rank {
    pub(super) fn new(a: &[f64], text: &str) -> Result<Self, String> {
        let config = input(text)?;
        let state = match a.first().copied().unwrap_or(0.) as u32 {
            0 => RankState::Utility(RaceRankConfig::read(&config)),
            1 => RankState::Roster(RosterRank::from_wire(&config)),
            2 => RankState::WinnerMotion(WinnerMotion::default()),
            3 => RankState::Countdown(FinishCountdown::default()),
            4 => RankState::Visibility(ReplayVisibility::from_wire(&config, a)),
            _ => RankState::Invalid,
        };
        Ok(Self(state))
    }

    pub(super) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        match &mut self.0 {
            RankState::Utility(config) => rank_utility(config, op, a, text),
            RankState::Roster(roster) => roster.command(op, text),
            RankState::WinnerMotion(winner) => winner.command(op, text),
            RankState::Countdown(countdown) => countdown.command(op, a),
            RankState::Visibility(visibility) => visibility.command(op, a),
            RankState::Invalid => Err(error("Invalid rank owner kind")),
        }
    }
}

struct CapturedProgress {
    participant: String,
    progress: Progress,
}

fn serialize_captures<S: Serializer>(
    captures: &[CapturedProgress],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(
        captures
            .iter()
            .map(|entry| (&entry.participant, &entry.progress)),
    )
}

#[derive(Serialize)]
struct RosterRank {
    #[serde(skip)]
    roster: Vec<String>,
    #[serde(skip)]
    local_id: String,
    #[serde(serialize_with = "serialize_captures")]
    samples: Vec<CapturedProgress>,
    departed: Vec<String>,
}

impl RosterRank {
    fn from_wire(config: &Value) -> Self {
        Self {
            roster: config["roster"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|member| id(&member["playerId"]).to_owned())
                .collect(),
            local_id: id(&config["localId"]).to_owned(),
            samples: Vec::new(),
            departed: Vec::new(),
        }
    }

    fn capture(&mut self, participant: &str, progress: Progress) {
        if let Some(entry) = self
            .samples
            .iter_mut()
            .find(|entry| entry.participant == participant)
        {
            entry.progress = progress;
        } else {
            self.samples.push(CapturedProgress {
                participant: participant.to_owned(),
                progress,
            });
        }
    }

    fn record_departures(&mut self, present: &[&str]) {
        for peer in &self.roster {
            if peer != &self.local_id
                && !present.contains(&peer.as_str())
                && !self.departed.contains(peer)
            {
                self.departed.push(peer.clone());
            }
        }
    }

    fn command(&mut self, op: u32, text: &str) -> Answer {
        match op {
            0 => {
                let values = input(text)?;
                for row in values
                    .as_array()
                    .ok_or_else(|| error("Invalid rank capture"))?
                {
                    if truth(&row[1]) {
                        self.capture(id(&row[0]), Progress::from_wire(&row[1]));
                    }
                }
                Ok(Value::Null)
            }
            1 => {
                let present = input(text)?;
                let present = present
                    .as_array()
                    .ok_or_else(|| error("Invalid rank presence"))?
                    .iter()
                    .map(id)
                    .collect::<Vec<_>>();
                self.record_departures(&present);
                Ok(Value::Null)
            }
            2 => Ok(json!(self
                .samples
                .iter()
                .find(|entry| entry.participant == text)
                .map(|entry| &entry.progress))),
            3 => Ok(json!(self.departed.iter().any(|id| id == text))),
            4 => Ok(json!(self)),
            5 => {
                self.samples.clear();
                self.departed.clear();
                Ok(Value::Null)
            }
            _ => Err(error("Invalid rank roster operation")),
        }
    }
}

struct WinnerRequest<'a> {
    participant: &'a str,
    retired: bool,
    local: bool,
    finished: bool,
}

impl<'a> WinnerRequest<'a> {
    fn from_wire(wire: &'a Value) -> Self {
        let participant = id(&wire["id"]);
        let retired = wire["retired"] == true;
        let local = participant == id(&wire["localId"]);
        Self {
            participant,
            retired,
            local,
            finished: !retired
                && !local
                && wire["finished"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|row| id(&row["playerId"]) == participant),
        }
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct WinnerMotion {
    local_pending: bool,
    played: Vec<String>,
}

impl WinnerMotion {
    fn cue(&mut self, request: WinnerRequest<'_>) -> u32 {
        if request.retired || self.played.iter().any(|id| id == request.participant) {
            return 0;
        }
        if request.local {
            if !self.local_pending {
                return 0;
            }
            self.local_pending = false;
        } else if !request.finished {
            return 0;
        }
        self.played.push(request.participant.to_owned());
        12
    }

    fn command(&mut self, op: u32, text: &str) -> Answer {
        match op {
            0 => {
                self.local_pending = true;
                Ok(Value::Null)
            }
            1 => Ok(json!(self.cue(WinnerRequest::from_wire(&input(text)?)))),
            2 => Ok(json!(self)),
            _ => Err(error("Invalid winner motion operation")),
        }
    }
}

#[derive(Default)]
struct FinishCountdown {
    deadline: Option<f64>,
    count: u32,
}

impl FinishCountdown {
    fn tick(&mut self, time: f64, deadline: f64) -> bool {
        if self.deadline != Some(deadline) {
            self.deadline = Some(deadline);
            self.count = 0;
        }
        let second = ((deadline - time) / 1000.).ceil();
        if !(1. ..=10.).contains(&second) || second == self.count as f64 {
            return false;
        }
        self.count = second as u32;
        true
    }

    fn command(&mut self, op: u32, a: &[f64]) -> Answer {
        match op {
            0 => {
                let [time, deadline, ..] = a else {
                    return Ok(json!(false));
                };
                Ok(json!(self.tick(*time, *deadline)))
            }
            1 => Ok(json!({"deadline":self.deadline,"count":self.count,"lastSecond":self.count})),
            _ => Err(error("Invalid finish countdown operation")),
        }
    }
}

struct ReplayVisibility {
    visible: Vec<bool>,
}

impl ReplayVisibility {
    fn from_wire(config: &Value, a: &[f64]) -> Self {
        let visible = if a.first() == Some(&4.) {
            if let Some(values) = config["values"].as_array() {
                values.iter().map(|v| v == true).collect()
            } else {
                vec![true; a.get(1).copied().unwrap_or(0.).floor().max(0.) as usize]
            }
        } else {
            Vec::new()
        };
        Self { visible }
    }

    fn command(&mut self, op: u32, a: &[f64]) -> Answer {
        let index = a.first().copied().unwrap_or(f64::NAN);
        let valid = index.is_finite()
            && index.fract() == 0.
            && index >= 0.
            && (index as usize) < self.visible.len();
        match op {
            0 => Ok(json!(valid && self.visible[index as usize])),
            1 => Ok(json!(self.visible)),
            2 => {
                if valid {
                    let i = index as usize;
                    if !self.visible[i] || self.visible.iter().filter(|v| **v).count() != 1 {
                        self.visible[i] = !self.visible[i];
                    }
                }
                Ok(Value::Null)
            }
            3 => {
                if valid {
                    let i = index as usize;
                    let restore =
                        self.visible[i] && self.visible.iter().filter(|v| **v).count() == 1;
                    for (j, value) in self.visible.iter_mut().enumerate() {
                        *value = restore || j == i;
                    }
                }
                Ok(Value::Null)
            }
            _ => Err(error("Invalid replay visibility operation")),
        }
    }
}

pub(super) fn utility(config: &Value, op: u32, a: &[f64], text: &str) -> Answer {
    rank_utility(&RaceRankConfig::read(config), op, a, text)
}

fn rank_utility(config: &RaceRankConfig, op: u32, a: &[f64], text: &str) -> Answer {
    if op == 3 {
        return Ok(json!(openkart_simulation::app_runtime::number_word(
            a[0].trunc() - a[1].trunc() + 7000.
        )));
    }
    if op == 4 {
        for slot in 0..9 {
            if !a.contains(&(slot as f64)) {
                return Ok(json!(slot));
            }
        }
        return Err(error(
            "No TimeAttack starting slot remains for the local player",
        ));
    }
    if op == 5 {
        for (index, slot) in a.iter().enumerate() {
            if !slot.is_finite()
                || slot.fract() != 0.
                || !(0. ..=7.).contains(slot)
                || a[..index].contains(slot)
            {
                return Err(error("Remote fleet requires unique frozen race slots"));
            }
        }
        return Ok(json!(true));
    }
    let v = input(text)?;
    match op {
        6 => super::timeline::ReplayWindows::read(&v).map(|windows| json!(windows)),
        2 => {
            struct GhostRank {
                lap: f64,
                progress: f64,
            }
            let rows = v
                .as_array()
                .ok_or_else(|| error("Invalid ghost ranking rows"))?
                .iter()
                .map(|row| GhostRank {
                    lap: num(&row["lap"]),
                    progress: num(&row["progress"]),
                })
                .collect::<Vec<_>>();
            let mut order: Vec<usize> = (0..rows.len()).collect();
            order.sort_by(|a, b| {
                let lap = rows[*b].lap - rows[*a].lap;
                if lap != 0. {
                    return compare(lap, 0.);
                }
                let progress = rows[*b].progress - rows[*a].progress;
                if progress != 0. {
                    compare(progress, 0.)
                } else {
                    a.cmp(b)
                }
            });
            Ok(json!(order))
        }
        0 => Ok(json!(
            AbilityVisibility::read(&v)?.map_or(Ok(true), |view| view.visible(config))?
        )),
        1 => live_samples(&v),
        _ => Err(error("Invalid ranking operation")),
    }
}
#[derive(Clone, Copy, Default)]
pub(crate) struct RankProgress {
    distance: f64,
    lap: f64,
    section_sequence: Option<f64>,
    section_distance: Option<f64>,
    finish_elapsed: Option<f64>,
}

impl RankProgress {
    fn read(wire: &Value) -> Self {
        Self {
            distance: num(&wire["distance"]),
            lap: num(&wire["lap"]),
            section_sequence: optional_number(&wire["sectionSequence"]),
            section_distance: optional_number(&wire["sectionDistance"]),
            finish_elapsed: optional_number(&wire["finishElapsedMs"]),
        }
    }

    pub(crate) fn from_live_wire(wire: &Value) -> Option<Self> {
        truth(wire).then(|| Self::read(wire))
    }

    pub(crate) fn from_route(distance: f64, lap: f64, elapsed: Option<u32>) -> Self {
        let number = |value: f64| if value.is_finite() { value } else { 0. };
        Self {
            distance: number(distance),
            lap: number(lap),
            finish_elapsed: elapsed.map(f64::from),
            ..Self::default()
        }
    }

    pub(super) fn from_packet(value: &super::codec::MotionProgress) -> Self {
        let mut progress =
            Self::from_route(value.distance, value.lap.into(), value.finish_elapsed_ms);
        if let Some(section) = &value.section {
            progress.section_sequence = Some(section.section_sequence.into());
            progress.section_distance = section
                .section_distance
                .is_finite()
                .then_some(section.section_distance);
        }
        progress
    }

    fn finish(self, elapsed: Option<f64>) -> Self {
        Self {
            distance: self.distance,
            lap: self.lap,
            finish_elapsed: elapsed,
            ..Default::default()
        }
    }
}

fn optional_number(value: &Value) -> Option<f64> {
    (!value.is_null()).then(|| num(value))
}

#[derive(Clone, Copy, Default)]
pub(crate) enum RankCapture {
    #[default]
    Missing,
    Suppressed,
    Current(RankProgress),
}

impl RankCapture {
    pub(super) fn from_wire(wire: &Value) -> Self {
        if wire.is_null() {
            Self::Missing
        } else if let Some(progress) = RankProgress::from_live_wire(wire) {
            Self::Current(progress)
        } else {
            Self::Suppressed
        }
    }

    pub(crate) fn progress(self) -> Option<RankProgress> {
        match self {
            Self::Current(progress) => Some(progress),
            _ => None,
        }
    }
}

pub(crate) struct MagnetRankRow {
    pub(crate) id: String,
    pub(crate) position: Option<[f64; 3]>,
    pub(crate) capture: RankCapture,
}

pub(crate) struct RankSample<'a> {
    pub(crate) id: &'a str,
    pub(crate) progress: Option<RankProgress>,
}

struct RankFinish {
    player_id: String,
    completion: RankCompletion,
}

#[derive(Clone, Copy)]
struct RankCompletion {
    elapsed_ms: Option<f64>,
}

impl RankCompletion {
    fn from_wire(row: &Value) -> Self {
        Self {
            elapsed_ms: optional_number(&row["elapsedMs"]),
        }
    }
}

pub(crate) struct RankFinishes(Option<Vec<RankFinish>>);

impl Default for RankFinishes {
    fn default() -> Self {
        Self(Some(Vec::new()))
    }
}

impl RankFinishes {
    pub(crate) fn from_wire(value: Option<&Value>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        Self(value.as_array().map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some(RankFinish {
                        player_id: row["playerId"].as_str()?.to_owned(),
                        completion: RankCompletion::from_wire(row),
                    })
                })
                .collect()
        }))
    }

    pub(crate) fn local_rank(
        &self,
        samples: &[RankSample<'_>],
        local_id: &str,
    ) -> Result<Option<f64>, &'static str> {
        let finished = self
            .0
            .as_deref()
            .ok_or("Native magnet live ranking rejected")?;
        let observations = samples.iter().map(|sample| {
            let finish = finished.iter().find(|finish| finish.player_id == sample.id);
            RankObservation {
                progress: sample.progress,
                completion: finish.map(|finish| finish.completion),
            }
        });
        let ranks = order_samples(observations);
        if !ranks.missing.is_empty() {
            return Ok(None);
        }
        Ok(ranks.order.and_then(|order| {
            order
                .iter()
                .position(|index| samples[*index].id == local_id)
                .map(|index| (index + 1) as f64)
        }))
    }
}

struct RankObservation {
    progress: Option<RankProgress>,
    completion: Option<RankCompletion>,
}

impl RankObservation {
    fn effective_progress(self) -> Option<RankProgress> {
        match self.completion {
            Some(completion) => Some(
                self.progress
                    .unwrap_or_default()
                    .finish(completion.elapsed_ms),
            ),
            None => self.progress,
        }
    }
}

#[derive(Serialize)]
struct LiveRank<I> {
    missing: Vec<I>,
    order: Option<Vec<I>>,
}

pub(super) fn live_samples(v: &Value) -> Answer {
    let samples = v["samples"]
        .as_array()
        .ok_or_else(|| error("Invalid rank samples"))?;
    let finished = v["finished"]
        .as_array()
        .ok_or_else(|| error("Invalid rank finishes"))?;
    let local_present = samples.iter().any(|sample| sample["id"] == v["localId"]);
    // Resolve legacy identifiers at the wire boundary. Ranking uses roster
    // indices so arbitrary diagnostic identifiers can still be echoed unchanged.
    let observations: Vec<_> = samples
        .iter()
        .map(|sample| RankObservation {
            progress: RankProgress::from_live_wire(&sample["progress"]),
            completion: finished
                .iter()
                .find(|finish| finish["playerId"] == sample["id"])
                .map(RankCompletion::from_wire),
        })
        .collect();
    let ranks = order_samples(observations);
    let id = |index: usize| &samples[index]["id"];
    let missing = ranks.missing.into_iter().map(id).collect();
    let order = ranks
        .order
        .filter(|_| local_present)
        .map(|indexes| indexes.into_iter().map(id).collect());
    Ok(json!(LiveRank { missing, order }))
}

fn order_samples(observations: impl IntoIterator<Item = RankObservation>) -> LiveRank<usize> {
    let mut missing = Vec::new();
    let mut complete = Vec::new();
    let mut racing = Vec::new();
    for (index, observation) in observations.into_iter().enumerate() {
        match observation.effective_progress() {
            None => missing.push(index),
            Some(progress) => match progress.finish_elapsed {
                Some(elapsed) => complete.push((index, elapsed)),
                None => racing.push((index, progress)),
            },
        }
    }
    complete.sort_by(|(_, a), (_, b)| compare(*a - *b, 0.));
    let sections = racing
        .iter()
        .any(|(_, sample)| sample.section_sequence.is_some());
    let positions = racing
        .into_iter()
        .map(|(index, sample)| {
            let position = if sections {
                [
                    sample.lap,
                    sample.section_sequence?,
                    sample.section_distance?,
                ]
            } else {
                [sample.distance, 0., 0.]
            };
            Some((index, position))
        })
        .collect::<Option<Vec<_>>>();
    let Some(mut positions) = positions else {
        return LiveRank {
            missing,
            order: None,
        };
    };
    positions.sort_by(|(_, a), (_, b)| {
        a.iter()
            .zip(b)
            .find_map(|(a, b)| {
                let difference = *b - *a;
                (difference != 0.).then(|| compare(difference, 0.))
            })
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let order = complete
        .into_iter()
        .map(|(index, _)| index)
        .chain(positions.into_iter().map(|(index, _)| index))
        .chain(missing.iter().copied())
        .collect();
    LiveRank {
        missing,
        order: Some(order),
    }
}
// PARITY-LOCK(rank-stable-sort): stable sort preserves service finish ties and
// roster ordering. Partial selection/parallel sorting gains NOT_MEASURED; require
// exact authoritative finishes, missing/out callbacks and tie A/B before changing.

#[cfg(test)]
mod tests {
    use super::*;

    fn native_samples(wire: &Value) -> Vec<RankSample<'_>> {
        wire["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| RankSample {
                id: row["id"].as_str().unwrap(),
                progress: RankProgress::from_live_wire(&row["progress"]),
            })
            .collect()
    }

    #[test]
    fn native_magnet_and_wire_share_finish_ties_and_missing_rows() {
        let mut wire = json!({
            "samples":[
                {"id":"late-first","progress":{"distance":500}},
                {"id":"local","progress":{"distance":50}},
                {"id":"stale","progress":false},
                {"id":"late-second","progress":{"distance":90}}
            ],
            "finished":[
                {"playerId":"late-first","elapsedMs":500},
                {"playerId":"late-first","elapsedMs":100},
                {"playerId":"late-second","elapsedMs":500}
            ],
            "localId":"local"
        });
        let local_rank = |wire: &Value| {
            RankFinishes::from_wire(wire.get("finished")).local_rank(&native_samples(wire), "local")
        };
        assert_eq!(
            live_samples(&wire).unwrap(),
            json!({"missing":["stale"],"order":["late-first","late-second","local","stale"]}),
        );
        assert_eq!(local_rank(&wire), Ok(None));
        wire["finished"]
            .as_array_mut()
            .unwrap()
            .push(json!({"playerId":"stale","elapsedMs":200}));
        assert_eq!(
            live_samples(&wire).unwrap(),
            json!({"missing":[],"order":["stale","late-first","late-second","local"]}),
        );
        assert_eq!(local_rank(&wire), Ok(Some(4.)));
        wire["finished"] = Value::Null;
        assert_eq!(live_samples(&wire).unwrap_err(), "Invalid rank finishes");
        assert_eq!(
            local_rank(&wire),
            Err("Native magnet live ranking rejected")
        );
    }

    #[test]
    fn section_mode_needs_every_racing_row_and_preserves_legacy_ids() {
        let mut wire = json!({
            "samples":[
                {"id":["local"],"progress":{"lap":1,"sectionSequence":4,"sectionDistance":50}},
                {"id":7,"progress":{"distance":900}}
            ],
            "finished":[],
            "localId":["local"]
        });
        assert_eq!(
            live_samples(&wire).unwrap(),
            json!({"missing":[],"order":null})
        );
        wire["samples"][1]["progress"] = json!({"lap":1,"sectionSequence":4,"sectionDistance":50});
        assert_eq!(
            live_samples(&wire).unwrap(),
            json!({"missing":[],"order":[["local"],7]})
        );
    }
}

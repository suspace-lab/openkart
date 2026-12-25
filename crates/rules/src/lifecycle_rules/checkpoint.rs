use crate::wire::boolean_or_false;
use crate::wire::{err, number_or_zero, text_or_empty};
use serde_json::Value;
#[derive(PartialEq, Eq)]
enum CheckpointKind {
    TimeAttack,
    MaxSpeed,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CheckpointPopup {
    Time { value: f64, at: f64 },
    Speed { value: f64, at: f64 },
}

pub struct Checkpoint {
    kind: CheckpointKind,
    values: Vec<f64>,
    laps: f64,
    passed: usize,
    lap: f64,
    next: f64,
    failed: bool,
    complete: bool,
    pub bonus: f64,
    cues: usize,
    per_lap: Option<usize>,
    popup: Option<CheckpointPopup>,
}

#[derive(Clone, Copy)]
pub struct CheckpointSurface<'a> {
    pub tag: &'a str,
    pub lap: f64,
    pub speed: Option<f64>,
    pub elapsed: Option<f64>,
}

#[derive(Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointSnapshot {
    pub passed: usize,
    lap: f64,
    next: f64,
    pub failed: bool,
    pub complete: bool,
    pub bonus: f64,
    cues: usize,
    per_lap: Option<usize>,
    popup: Option<CheckpointPopup>,
}

pub struct CheckpointConfig {
    kind: CheckpointKind,
    values: Vec<f64>,
    laps: f64,
}

#[derive(Default)]
struct CheckpointPatch {
    lap: Option<f64>,
    next: Option<f64>,
    bonus: Option<f64>,
    passed: Option<usize>,
    failed: Option<bool>,
    complete: Option<bool>,
    cues: Option<usize>,
    per_lap: Option<Option<usize>>,
}

enum CheckpointCommand<'a> {
    Reset,
    Accepts(&'a str),
    Bind(Result<usize, &'static str>),
    Surface(CheckpointSurface<'a>),
    TakeCues,
    Target,
    Unknown,
}

pub struct CheckpointRequest<'a> {
    patch: CheckpointPatch,
    command: CheckpointCommand<'a>,
}

impl<'a> CheckpointRequest<'a> {
    pub fn from_wire(cmd: &'a Value) -> Self {
        let patch = &cmd["patch"];
        let number = |key| patch.get(key).map(|_| number_or_zero(&patch[key]));
        let flag = |key| patch.get(key).map(|_| boolean_or_false(&patch[key]));
        let patch = CheckpointPatch {
            lap: number("lap"),
            next: number("next"),
            bonus: number("bonus"),
            passed: number("passed").map(|value| value as usize),
            failed: flag("failed"),
            complete: flag("complete"),
            cues: number("cues").map(|value| value as usize),
            per_lap: patch
                .get("perLap")
                .map(|value| value.as_u64().map(|n| n as usize)),
        };
        let command = match text_or_empty(&cmd["op"]) {
            "reset" => CheckpointCommand::Reset,
            "accepts" => CheckpointCommand::Accepts(text_or_empty(&cmd["surface"])),
            "bind" => CheckpointCommand::Bind(checkpoint_surface_count(&cmd["surfaces"])),
            "surface" => CheckpointCommand::Surface(CheckpointSurface {
                tag: text_or_empty(&cmd["tag"]),
                lap: number_or_zero(&cmd["lap"]),
                speed: cmd["speed"].as_f64(),
                elapsed: cmd["elapsedMs"].as_f64(),
            }),
            "cues" => CheckpointCommand::TakeCues,
            "target" => CheckpointCommand::Target,
            _ => CheckpointCommand::Unknown,
        };
        Self { patch, command }
    }
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum CheckpointReply {
    Empty,
    Accepted(bool),
    Cues(usize),
    Target(Option<f64>),
}

fn checkpoint_surface_count(wire: &Value) -> Result<usize, &'static str> {
    let surfaces = wire
        .as_array()
        .ok_or("Missing checkpoint surfaces")?
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| {
            s.strip_prefix("checkPoint").is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit())
            })
        })
        .collect::<std::collections::BTreeSet<_>>();
    let count = surfaces.len();
    if count == 0
        || count > 128
        || surfaces.iter().any(|s| {
            s.strip_prefix("checkPoint")
                .is_none_or(|suffix| suffix.starts_with('0'))
                || checkpoint_index(s).is_none_or(|index| index > count)
        })
    {
        return Err("Checkpoint course/target mismatch");
    }
    Ok(count)
}

fn checkpoint_index(surface: &str) -> Option<usize> {
    let suffix = surface.strip_prefix("checkPoint")?;
    if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    suffix.parse().ok()
}
impl CheckpointConfig {
    pub fn from_wire(v: &Value) -> Result<Self, String> {
        Self::parse(v, false)
    }
    // Some CN routes award no extra time at the final gate.
    pub fn from_story(v: &Value) -> Result<Self, String> {
        Self::parse(v, true)
    }
    fn parse(v: &Value, story: bool) -> Result<Self, String> {
        let values = v["values"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 128)
            .ok_or_else(|| err("Invalid checkpoint values"))?
            .iter()
            .enumerate()
            .map(|(i, vv)| {
                let final_gate = story
                    && v["kind"] == "TimeAttack"
                    && v["values"].as_array().is_some_and(|a| i + 1 == a.len());
                vv.as_f64()
                    .filter(|v| {
                        v.is_finite()
                            && (*v > 0. || final_gate && *v == 0.)
                            && v.fract() == 0.
                            && *v <= 9007199254740991.
                    })
                    .ok_or_else(|| err("Invalid checkpoint target"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let laps = number_or_zero(&v["laps"]);
        let kind = match text_or_empty(&v["kind"]) {
            "TimeAttack" => CheckpointKind::TimeAttack,
            "MaxSpeed" => CheckpointKind::MaxSpeed,
            _ => return Err(err("Invalid checkpoint configuration")),
        };
        if laps < 1. || laps.fract() != 0. || laps > 9007199254740991. {
            return Err(err("Invalid checkpoint configuration"));
        }
        Ok(Self { kind, values, laps })
    }
}

impl Checkpoint {
    pub fn popup(&self) -> Option<CheckpointPopup> {
        self.popup
    }

    pub fn visible_popup(&self, now: f64) -> Option<CheckpointPopup> {
        self.popup.filter(|p| match *p {
            CheckpointPopup::Time { value, at } => value != 0. && now - at <= 2000.,
            CheckpointPopup::Speed { at, .. } => now - at <= 2000.,
        })
    }

    pub fn next_speed(&self) -> Option<f64> {
        if self.kind == CheckpointKind::MaxSpeed {
            self.values.get(self.passed).copied()
        } else {
            None
        }
    }
    pub fn all_passed(&self) -> bool {
        // CN time trials may contain an unused bonus after the final lap
        // (gold_S01), or more road markers than bonuses (fengshen_S05).
        // Speed targets are mandatory and retain their original count.
        let required = match (&self.kind, self.per_lap) {
            (CheckpointKind::TimeAttack, Some(per_lap)) => self
                .values
                .len()
                .min(per_lap.saturating_mul(self.laps as usize)),
            _ => self.values.len(),
        };
        self.passed == required && !self.failed
    }
    pub fn new(config: CheckpointConfig) -> Self {
        Self {
            kind: config.kind,
            values: config.values,
            laps: config.laps,
            passed: 0,
            lap: 1.,
            next: 1.,
            failed: false,
            complete: false,
            bonus: 0.,
            cues: 0,
            per_lap: None,
            popup: None,
        }
    }
    pub fn diagnostics(&self) -> CheckpointSnapshot {
        CheckpointSnapshot {
            passed: self.passed,
            lap: self.lap,
            next: self.next,
            failed: self.failed,
            complete: self.complete,
            bonus: self.bonus,
            cues: self.cues,
            per_lap: self.per_lap,
            popup: self.popup,
        }
    }
    fn accepts(&self, surface: &str) -> bool {
        checkpoint_index(surface)
            .is_some_and(|index| index >= 1 && index <= self.per_lap.unwrap_or(128))
    }
    pub fn surface(&mut self, input: CheckpointSurface<'_>) -> Result<bool, String> {
        let mut parts = input.tag.split(':');
        let base = parts.next().unwrap_or_default();
        let Some(index) = checkpoint_index(base) else {
            return Ok(false);
        };
        let exiting = match (parts.next(), parts.next(), parts.next()) {
            (None, None, None) => false,
            (Some(transition @ ("in" | "out")), Some("next" | "prev"), None) => transition == "out",
            _ => return Ok(false),
        };
        if index == 0 || index > self.per_lap.unwrap_or(128) {
            return Ok(false);
        }
        let lap = input.lap;
        if exiting
            || self.failed
            || self.complete
            || lap.fract() != 0.
            || lap < self.lap
            || lap > self.laps
            || lap > 9007199254740991.
        {
            return Ok(true);
        }
        if self.per_lap.is_none() {
            return Err(err("Checkpoint course not bound"));
        }
        if lap == self.lap + 1. {
            self.lap = lap;
            self.next = 1.;
        }
        if lap != self.lap || index as f64 != self.next || self.passed >= self.values.len() {
            return Ok(true);
        }
        let speed = input
            .speed
            .ok_or_else(|| err("Checkpoint needs real speed"))?;
        let elapsed = input
            .elapsed
            .ok_or_else(|| err("Checkpoint needs real time"))?;
        if !speed.is_finite()
            || elapsed.fract() != 0.
            || elapsed < 0.
            || elapsed > 9007199254740991.
        {
            return Err(err("Checkpoint needs real speed/time"));
        }
        let value = self.values[self.passed];
        let measured = speed.trunc();
        self.passed += 1;
        self.next += 1.;
        if self.kind == CheckpointKind::MaxSpeed && measured < value {
            self.failed = true;
            self.popup = None;
            return Ok(true);
        }
        self.cues += 1;
        self.popup = Some(match self.kind {
            CheckpointKind::TimeAttack => {
                self.bonus += value;
                CheckpointPopup::Time {
                    value: (value / 1000.).floor(),
                    at: elapsed,
                }
            }
            CheckpointKind::MaxSpeed => {
                self.complete = self.passed == self.values.len();
                CheckpointPopup::Speed {
                    value: measured,
                    at: match self.visible_popup(elapsed) {
                        Some(CheckpointPopup::Speed { at, .. }) => at,
                        _ => elapsed,
                    },
                }
            }
        });
        Ok(true)
    }
    pub fn apply(&mut self, request: CheckpointRequest<'_>) -> Result<CheckpointReply, String> {
        let CheckpointRequest { patch, command } = request;
        self.lap = patch.lap.unwrap_or(self.lap);
        self.next = patch.next.unwrap_or(self.next);
        self.bonus = patch.bonus.unwrap_or(self.bonus);
        self.passed = patch.passed.unwrap_or(self.passed);
        self.failed = patch.failed.unwrap_or(self.failed);
        self.complete = patch.complete.unwrap_or(self.complete);
        self.cues = patch.cues.unwrap_or(self.cues);
        self.per_lap = patch.per_lap.unwrap_or(self.per_lap);

        match command {
            CheckpointCommand::Reset => {
                self.passed = 0;
                self.lap = 1.;
                self.next = 1.;
                self.failed = false;
                self.complete = false;
                self.bonus = 0.;
                self.popup = None;
                self.cues = 0;
                Ok(CheckpointReply::Empty)
            }
            CheckpointCommand::Accepts(surface) => {
                Ok(CheckpointReply::Accepted(self.accepts(surface)))
            }
            CheckpointCommand::Bind(count) => {
                self.per_lap = Some(count.map_err(err)?);
                Ok(CheckpointReply::Empty)
            }
            CheckpointCommand::Surface(surface) => {
                self.surface(surface).map(CheckpointReply::Accepted)
            }
            CheckpointCommand::TakeCues => {
                Ok(CheckpointReply::Cues(std::mem::take(&mut self.cues)))
            }
            CheckpointCommand::Target => Ok(CheckpointReply::Target(
                self.values
                    .get(self.passed.min(self.values.len() - 1))
                    .copied(),
            )),
            CheckpointCommand::Unknown => Err(err("Unknown checkpoint operation")),
        }
    }
}

#[test]
fn zero_bonus_allowed_only_on_final_story_time_gate() {
    let mut v = serde_json::json!({"kind":"TimeAttack","laps":1,"values":[20,0]});
    assert!(CheckpointConfig::from_wire(&v).is_err());
    assert!(CheckpointConfig::from_story(&v).is_ok());
    v["kind"] = "MaxSpeed".into();
    assert!(CheckpointConfig::from_story(&v).is_err());
    v["kind"] = "TimeAttack".into();
    v["values"] = serde_json::json!([0, 20]);
    assert!(CheckpointConfig::from_story(&v).is_err());
}

#[test]
fn story_time_gates_count_real_crossings_without_inventing_bonuses() -> Result<(), String> {
    // P3563 gold_S01, extra1 step 11 has one more bonus than physical gates.
    let mut course = Checkpoint::new(CheckpointConfig::from_story(&serde_json::json!({
        "kind":"TimeAttack", "laps":2, "values":[15000,20000,5000,10000,25000,14000,19000,4000,9000,12000,13000]
    }))?);
    let tags: Vec<_> = (1..=5).map(|i| format!("checkPoint{i}")).collect();
    course.apply(CheckpointRequest::from_wire(
        &serde_json::json!({"op":"bind","surfaces":tags}),
    ))?;
    for lap in [1., 2.] {
        for tag in &tags {
            assert!(!course.all_passed());
            for _ in 0..2 {
                course.surface(CheckpointSurface {
                    tag,
                    lap,
                    speed: Some(150.),
                    elapsed: Some(1000.),
                })?;
            }
        }
    }
    assert!(course.all_passed());
    assert_eq!(course.diagnostics().passed, 10);
    assert_eq!(course.bonus, 133000.);
    assert!(!course.diagnostics().complete);
    Ok(())
}

#[test]
fn final_speed_gate_must_be_fast_enough() -> Result<(), String> {
    for (speed, pass) in [(159.99, false), (160., true)] {
        let mut c = Checkpoint::new(CheckpointConfig::from_story(&serde_json::json!({
            "kind":"MaxSpeed","laps":1,"values":[160]
        }))?);
        c.apply(CheckpointRequest::from_wire(
            &serde_json::json!({"op":"bind","surfaces":["checkPoint1"]}),
        ))?;
        c.surface(CheckpointSurface {
            tag: "checkPoint1",
            lap: 1.,
            speed: Some(speed),
            elapsed: Some(1000.),
        })?;
        assert_eq!(c.visible_popup(3000.).is_some(), pass);
        assert!(c.visible_popup(3001.).is_none());
        assert_eq!(c.all_passed(), pass);
        assert_eq!(c.diagnostics().complete, pass);
        assert_eq!(c.diagnostics().failed, !pass);
    }
    Ok(())
}

#[test]
fn story_checkpoints_keep_speed_anchor_but_restart_time() -> Result<(), String> {
    for kind in ["TimeAttack", "MaxSpeed"] {
        let mut cp = Checkpoint::new(CheckpointConfig::from_story(
            &serde_json::json!({"kind":kind,"laps":1,"values":if kind=="TimeAttack" {[1000,2000]}else{[100,110]}}),
        )?);
        cp.apply(CheckpointRequest::from_wire(
            &serde_json::json!({"op":"bind","surfaces":["checkPoint1","checkPoint2"]}),
        ))?;
        for (tag, at) in [("checkPoint1", 100.), ("checkPoint2", 500.)] {
            cp.surface(CheckpointSurface {
                tag,
                lap: 1.,
                speed: Some(110.99),
                elapsed: Some(at),
            })?;
        }
        let end = if kind == "TimeAttack" { 2500. } else { 2100. };
        assert!(cp.visible_popup(end).is_some());
        assert!(cp.visible_popup(end + 1.).is_none());
    }
    Ok(())
}

#[test]
fn ordered_contacts_award_each_time_gate_once_across_laps() {
    let config = CheckpointConfig::from_wire(&serde_json::json!({
        "kind":"TimeAttack","values":[2000,3000,5000],"laps":2
    }))
    .unwrap();
    let mut checkpoint = Checkpoint::new(config);
    checkpoint
        .apply(CheckpointRequest::from_wire(&serde_json::json!({
            "op":"bind","surfaces":["checkPoint1","checkPoint2"]
        })))
        .unwrap();
    for (tag, lap, sample, accepted, bonus) in [
        ("checkPoint0", 1., None, false, 0),
        ("checkPoint1:in:next:extra", 1., None, false, 0),
        ("checkPoint1:in:next", -1., None, true, 0),
        ("checkPoint1:out:next", 1., None, true, 0),
        ("checkPoint2:in:next", 1., None, true, 0),
        ("checkPoint1:in:prev", 1., Some((301.75, 120)), true, 2000),
        ("checkPoint1:in:next", 1., None, true, 2000),
        ("checkPoint2", 1., Some((303.75, 135)), true, 5000),
        ("checkPoint1:in:next", 2., Some((308.25, 220)), true, 10000),
        ("checkPoint2:in:next", 2., None, true, 10000),
    ] {
        let speed = sample.map(|(speed, _)| speed);
        let elapsed = sample.map(|(_, time)| f64::from(time));

        let actual = checkpoint
            .surface(CheckpointSurface {
                tag,
                lap,
                speed,
                elapsed,
            })
            .unwrap();
        assert_eq!(actual, accepted, "{tag} at lap {lap}");
        assert_eq!(checkpoint.bonus, f64::from(bonus), "{tag} at lap {lap}");
    }
}

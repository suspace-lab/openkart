use super::{number_or_zero, LessonAction};
use serde::Serialize;
use serde_json::{value::RawValue, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StoryKind {
    Story,
    License,
    TimeAttack,
}

impl StoryKind {
    pub(super) fn from_name(name: &str) -> Self {
        match name {
            "license-lifecycle" => Self::License,
            "time-attack-lifecycle" => Self::TimeAttack,
            _ => Self::Story,
        }
    }
}

#[derive(Default, Serialize)]
#[serde(untagged)]
pub(super) enum Bindings {
    #[default]
    Empty,
    Object(BTreeMap<String, BindingValue>),
    Scalar(Box<RawValue>),
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum BindingValue {
    Original(Box<RawValue>),
    CheckpointBonus(f64),
}

fn wire(value: &Value) -> Box<RawValue> {
    RawValue::from_string(value.to_string()).expect("serialized bindings")
}

#[derive(Default)]
pub(super) struct StoryConfig {
    pub offset: f64,
    time_limit: f64,
    checkpoint_bonus: f64,
    time_attack_checkpoint: bool,
    pub collision_limit: f64,
    pub pursuit_escape: bool,
    pub has_pursuit: bool,
    pub checkpoint: u32,
    pub knockout: u32,
    pub coins: u32,
    pub item_authority: u32,
    pub ai: u32,
    pub pursuit: u32,
    pub lesson: f64,
    pub hints: BTreeMap<String, String>,
    driver: DriverRuleBindings,
    // This is the public bindings projection. Rules read the typed columns.
    bindings: Bindings,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct DriverRuleBindings {
    pub offset: f64,
    pub checkpoint: u64,
    pub knockout: u64,
    pub coins: u64,
    pub item_authority: u64,
    pub ai: u64,
    pub pursuit: u64,
}

impl DriverRuleBindings {
    pub(crate) fn from_wire(value: &Value) -> Self {
        let handle = |key| value[key].as_u64().unwrap_or(0);
        Self {
            offset: number_or_zero(&value["offset"]),
            checkpoint: handle("checkpointHandle"),
            knockout: handle("knockoutHandle"),
            coins: handle("coinsHandle"),
            item_authority: handle("itemAuthorityHandle"),
            ai: handle("aiHandle"),
            pursuit: handle("pursuitHandle"),
        }
    }
}

enum StoryBinding {
    Checkpoint,
    Knockout,
    Coins,
    ItemAuthority,
    Ai,
    Pursuit,
}

impl StoryBinding {
    fn read(key: &str) -> Option<Self> {
        Some(match key {
            "checkpointHandle" => Self::Checkpoint,
            "knockoutHandle" => Self::Knockout,
            "coinsHandle" => Self::Coins,
            "itemAuthorityHandle" => Self::ItemAuthority,
            "aiHandle" => Self::Ai,
            "pursuitHandle" => Self::Pursuit,
            _ => return None,
        })
    }

    fn apply(self, config: &mut StoryConfig, resident: u32, driver: u64) {
        let (resident_slot, driver_slot) = match self {
            Self::Checkpoint => (&mut config.checkpoint, &mut config.driver.checkpoint),
            Self::Knockout => (&mut config.knockout, &mut config.driver.knockout),
            Self::Coins => (&mut config.coins, &mut config.driver.coins),
            Self::ItemAuthority => (
                &mut config.item_authority,
                &mut config.driver.item_authority,
            ),
            Self::Ai => (&mut config.ai, &mut config.driver.ai),
            Self::Pursuit => (&mut config.pursuit, &mut config.driver.pursuit),
        };
        *resident_slot = resident;
        *driver_slot = driver;
    }
}

enum StoryConfigChange {
    Offset(f64),
    TimeLimit(f64),
    CheckpointBonus(f64),
    TimeAttackCheckpoint(bool),
    CollisionLimit(f64),
    PursuitEscape(bool),
    HasPursuit(bool),
    Binding {
        kind: StoryBinding,
        resident: u32,
        driver: u64,
    },
    Lesson(f64),
    Hints(BTreeMap<String, String>),
    Extension,
}

impl StoryConfigChange {
    fn read(key: &str, value: &Value) -> Self {
        let numeric = || value.as_f64().unwrap_or(0.);
        let flag = || value.as_bool().unwrap_or(false);
        match key {
            "offset" => Self::Offset(numeric()),
            "timeLimit" => Self::TimeLimit(numeric()),
            "checkpointBonus" => Self::CheckpointBonus(numeric()),
            "checkpointKind" => Self::TimeAttackCheckpoint(value.as_str() == Some("TimeAttack")),
            "collisionLimit" => Self::CollisionLimit(numeric()),
            "pursuitEscape" => Self::PursuitEscape(flag()),
            "hasPursuit" => Self::HasPursuit(flag()),
            "lessonHandle" => Self::Lesson(numeric()),
            "hints" => Self::Hints(
                value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|hint| (key.clone(), hint.to_owned()))
                    })
                    .collect(),
            ),
            _ => StoryBinding::read(key).map_or(Self::Extension, |kind| Self::Binding {
                kind,
                resident: numeric() as u32,
                driver: value.as_u64().unwrap_or(0),
            }),
        }
    }
}

struct StoryConfigEntry<'a> {
    key: &'a str,
    original: Box<RawValue>,
    change: StoryConfigChange,
}

pub(super) struct StoryConfigPatch<'a> {
    entries: Vec<StoryConfigEntry<'a>>,
}

impl<'a> StoryConfigPatch<'a> {
    pub(super) fn read(value: &'a Value) -> Self {
        Self {
            entries: value
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, value)| StoryConfigEntry {
                    key,
                    original: wire(value),
                    change: StoryConfigChange::read(key, value),
                })
                .collect(),
        }
    }
}

impl StoryConfig {
    pub(super) fn from_wire(value: &Value) -> Self {
        let mut config = Self::default();
        if value.is_object() {
            config.bindings = Bindings::Object(BTreeMap::new());
            config.apply(StoryConfigPatch::read(value));
        } else if !value.is_null() {
            config.bindings = Bindings::Scalar(wire(value));
        }
        config
    }

    pub(super) fn apply(&mut self, patch: StoryConfigPatch<'_>) {
        for entry in patch.entries {
            use StoryConfigChange::*;
            match entry.change {
                Offset(offset) => {
                    self.offset = offset;
                    self.driver.offset = offset;
                }
                TimeLimit(limit) => self.time_limit = limit,
                CheckpointBonus(bonus) => self.checkpoint_bonus = bonus,
                TimeAttackCheckpoint(enabled) => self.time_attack_checkpoint = enabled,
                CollisionLimit(limit) => self.collision_limit = limit,
                PursuitEscape(enabled) => self.pursuit_escape = enabled,
                HasPursuit(enabled) => self.has_pursuit = enabled,
                Binding {
                    kind,
                    resident,
                    driver,
                } => kind.apply(self, resident, driver),
                Lesson(handle) => self.lesson = handle,
                Hints(hints) => self.hints = hints,
                Extension => {}
            }
            self.set_binding(entry.key, BindingValue::Original(entry.original));
        }
    }

    pub(super) fn set_checkpoint_bonus(&mut self, bonus: f64) {
        self.checkpoint_bonus = if bonus.is_finite() { bonus } else { 0. };
        self.set_binding("checkpointBonus", BindingValue::CheckpointBonus(bonus));
    }

    fn set_binding(&mut self, key: &str, value: BindingValue) {
        if matches!(self.bindings, Bindings::Empty) {
            self.bindings = Bindings::Object(BTreeMap::new());
        }
        if let Bindings::Object(fields) = &mut self.bindings {
            if let Some(previous) = fields.get_mut(key) {
                *previous = value;
            } else {
                fields.insert(key.to_owned(), value);
            }
        }
    }

    pub(super) fn limit(&self) -> f64 {
        self.time_limit
            + if self.time_attack_checkpoint {
                self.checkpoint_bonus
            } else {
                0.
            }
    }

    pub(super) fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    pub(super) fn driver_bindings(&self) -> DriverRuleBindings {
        if matches!(self.bindings, Bindings::Object(_)) {
            self.driver
        } else {
            DriverRuleBindings::default()
        }
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn config_keeps_both_handle_conversions_and_raw_diagnostics() {
        let wire = json!({
            "offset":-0.0, "checkpointHandle":4294967296_u64, "knockoutHandle":7.75,
            "coinsHandle":-1, "itemAuthorityHandle":null, "aiHandle":34, "pursuitHandle":5,
            "diagnostic":{"velocity":-0.0,"empty":null}, "hints":{"corner":"begin","bad":13},
            "timeLimit":500, "checkpointKind":"TimeAttack", "checkpointBonus":10
        });
        let mut config = StoryConfig::from_wire(&wire);
        let driver = config.driver_bindings();
        assert_eq!(config.checkpoint, u32::MAX);
        assert_eq!(driver.checkpoint, 4294967296);
        assert_eq!(config.knockout, 7);
        assert_eq!(driver.knockout, 0);
        assert_eq!(config.coins, 0);
        assert_eq!(driver.coins, 0);
        assert_eq!(config.offset.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(driver.offset.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(
            config.hints,
            BTreeMap::from([("corner".into(), "begin".into())])
        );
        assert_eq!(config.limit(), 510.);
        assert_eq!(serde_json::to_value(config.bindings()).unwrap(), wire);

        config.apply(StoryConfigPatch::read(&json!({
            "knockoutHandle":12, "offset":null, "diagnostic":[-0.0,true], "hints":false
        })));
        assert_eq!(config.knockout, 12);
        assert_eq!(config.driver_bindings().knockout, 12);
        assert_eq!(config.offset.to_bits(), 0.0_f64.to_bits());
        assert!(config.hints.is_empty());
        let bindings = serde_json::to_value(config.bindings()).unwrap();
        assert_eq!(bindings["offset"], Value::Null);
        assert_eq!(
            bindings["diagnostic"][0].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(
            DriverRuleBindings::from_wire(&bindings).checkpoint,
            4294967296
        );
    }

    #[test]
    fn config_patches_keep_the_existing_scalar_projection() {
        for wire in [json!(false), json!("author"), json!([])] {
            let mut config = StoryConfig::from_wire(&wire);
            config.apply(StoryConfigPatch::read(&json!({
                "checkpointHandle":7,"timeLimit":40,"checkpointKind":"TimeAttack"
            })));
            config.set_checkpoint_bonus(10.);
            assert_eq!(config.checkpoint, 7);
            assert_eq!(config.driver_bindings().checkpoint, 0);
            assert_eq!(config.limit(), 50.);
            assert_eq!(serde_json::to_value(config.bindings()).unwrap(), wire);
        }
        let mut config = StoryConfig::from_wire(&Value::Null);
        config.apply(StoryConfigPatch::read(
            &json!({"checkpointKind":"TimeAttack"}),
        ));
        config.set_checkpoint_bonus(f64::NAN);
        assert_eq!(config.limit(), 0.);
        assert_eq!(
            serde_json::to_value(config.bindings()).unwrap(),
            json!({"checkpointKind":"TimeAttack","checkpointBonus":null})
        );
    }
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum ActionTime {
    Clock(f64),
    Word(u32),
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(crate) enum RouteHint {
    ShowAction { name: String },
    ClearActions,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum LessonDisplay {
    Show {
        name: &'static str,
        #[serde(rename = "atMs")]
        at_ms: u32,
        action: LessonAction,
    },
    Lock {
        locked: bool,
        action: LessonAction,
    },
    Effect {
        action: LessonAction,
    },
    Hint {
        action: RouteHint,
    },
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum StoryAction {
    ReadyCamera,
    ScheduleStartEffect {
        at_ms: ActionTime,
    },
    CountdownPrepare,
    CountdownNumber {
        value: f64,
    },
    SwitchDriveCamera,
    ReleaseRace {
        start_at_ms: f64,
    },
    CountdownGo,
    Finish {
        elapsed_ms: ActionTime,
    },
    SwitchSurroundCamera,
    PlayResultBgm {
        beat_target: bool,
    },
    FinalLap,
    Lap {
        value: f64,
    },
    ShowResult {
        elapsed_ms: f64,
        previous_best_ms: Option<f64>,
        best_ms: f64,
        is_new_record: bool,
    },
    ReturnToReady,
    PauseRace,
    ResumeRace,
    ResetKart,
    LicenseLesson {
        #[serde(flatten)]
        effect: LessonDisplay,
    },
    StoryResult {
        passed: Option<bool>,
        elapsed_ms: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        collected_lucci: Option<usize>,
    },
}

impl StoryAction {
    pub(super) fn lesson(action: LessonAction) -> Self {
        let effect = match action {
            LessonAction::ShowAction { name, at_ms } => LessonDisplay::Show {
                name,
                at_ms,
                action,
            },
            LessonAction::SetMotionLock { locked } => LessonDisplay::Lock { locked, action },
            _ => LessonDisplay::Effect { action },
        };
        Self::LicenseLesson { effect }
    }

    pub(super) fn hint(action: RouteHint) -> Self {
        Self::LicenseLesson {
            effect: LessonDisplay::Hint { action },
        }
    }

    pub(super) fn countdown(&self) -> Option<&'static str> {
        match *self {
            Self::CountdownPrepare => Some("prepare"),
            Self::CountdownNumber { value } => match value as u32 {
                3 => Some("three"),
                2 => Some("two"),
                1 => Some("one"),
                _ => None,
            },
            Self::CountdownGo => Some("go"),
            _ => None,
        }
    }
}

pub(crate) struct StoryFrame {
    pub raw_now: f64,
    pub progress: f64,
    pub lap: f64,
    pub threshold: f64,
    pub laps: f64,
    pub crash_count: Option<f64>,
}

impl StoryFrame {
    pub(super) fn from_wire(frame: &Value) -> Self {
        Self {
            raw_now: number_or_zero(&frame["rawNowMs"]),
            progress: number_or_zero(&frame["routeProgress"]),
            lap: number_or_zero(&frame["currentLap"]),
            threshold: number_or_zero(&frame["finishThreshold"]),
            laps: number_or_zero(&frame["totalLaps"]),
            crash_count: frame["crashCount"].as_f64(),
        }
    }
    pub(super) fn timing(&self) -> [f64; 5] {
        [
            self.raw_now,
            self.progress,
            self.lap,
            self.threshold,
            self.laps,
        ]
    }
}

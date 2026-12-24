use crate::wire::{boolean_or_nonzero, err, number_or_zero, text_or_empty, tick};
use serde::Serialize;
use serde_json::Value;

/// A target's result as read by the lesson objective.
#[derive(Clone, Copy, Default, PartialEq, Serialize)]
pub struct TargetFlags {
    pub damage: bool,
    pub hit: bool,
    pub struck: bool,
}

/// Target pose and progress sampled by the license runtime.
#[derive(Serialize)]
pub struct TargetObservation {
    pub position: [f64; 3],
    pub right: [f64; 3],
    pub up: [f64; 3],
    pub progress: f64,
    pub finished: bool,
    pub damage: bool,
}

/// Keep missing targets in their original positions. An omitted objective
/// differs from an active objective whose flag is still false.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseFlags {
    pub targets: Vec<Option<TargetFlags>>,
    pub item_uses: Vec<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shield_blocked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devil_encountered: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub water_sequence_entered: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_changed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slots_reordered: Option<bool>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum LicenseObjectiveCriterion {
    DamageTargets,
    StruckTargets,
    MagnetUse,
    ShieldDefense,
    DevilEncounter,
    WaterSequence,
    SpeedBoosterUse,
    SlotReorder,
    ItemChange,
    Goals,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseObjective {
    criterion: LicenseObjectiveCriterion,
    #[serde(default)]
    pub finish_early: bool,
}

pub struct LicenseObjectiveObservation<'a> {
    pub targets: &'a [TargetFlags],
    pub magnet_used: bool,
    pub shield_blocked: bool,
    pub devil_encountered: bool,
    pub water_sequence_entered: bool,
    pub speed_booster_used: bool,
    pub slots_reordered: bool,
    pub item_changed: bool,
    pub goals_met: bool,
}

impl LicenseObjective {
    pub fn completed(&self, observation: LicenseObjectiveObservation<'_>) -> bool {
        match self.criterion {
            LicenseObjectiveCriterion::DamageTargets => {
                let mut damage = observation
                    .targets
                    .iter()
                    .filter(|row| row.damage)
                    .peekable();
                damage.peek().is_some() && damage.all(|row| row.hit)
            }
            LicenseObjectiveCriterion::StruckTargets => {
                !observation.targets.is_empty() && observation.targets.iter().all(|row| row.struck)
            }
            LicenseObjectiveCriterion::MagnetUse => observation.magnet_used,
            // PARITY-LOCK(p3563-school-09): runner 7 latches the local
            // shield hit and reads it on route completion.
            LicenseObjectiveCriterion::ShieldDefense => observation.shield_blocked,
            LicenseObjectiveCriterion::DevilEncounter => observation.devil_encountered,
            LicenseObjectiveCriterion::WaterSequence => observation.water_sequence_entered,
            // PARITY-LOCK(p3563-school-06): runner 22 latches an accepted
            // inventory boost and checks the flag at route finish.
            LicenseObjectiveCriterion::SpeedBoosterUse => observation.speed_booster_used,
            // PARITY-LOCK(p3563-school-08): runner 8 records a permitted
            // slot change and checks the flag at route finish.
            LicenseObjectiveCriterion::SlotReorder => observation.slots_reordered,
            LicenseObjectiveCriterion::ItemChange => observation.item_changed,
            LicenseObjectiveCriterion::Goals => observation.goals_met,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum LessonProfile {
    #[default]
    Classic,
    P3563,
}

#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lesson {
    #[serde(skip)]
    profile: LessonProfile,
    current_phase: u32,
    entered_at_ms: u32,
    last_false_at_ms: u32,
    completed: bool,
    disposed: bool,
}
#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum LessonAction {
    DriveCamera,
    ClearActions,
    SetMotionLock {
        locked: bool,
    },
    ObjectiveComplete,
    ShowAction {
        name: &'static str,
        #[serde(rename = "atMs")]
        at_ms: u32,
    },
    PlayOk,
}

pub struct LessonObservation {
    pub left_course: bool,
    forward: bool,
    reverse: bool,
    forward_speed: f64,
    steer: f64,
}

impl LessonObservation {
    pub fn from_wire(value: &Value) -> Self {
        Self {
            left_course: boolean_or_nonzero(&value["leftCourse"]),
            forward: boolean_or_nonzero(&value["forward"]),
            reverse: boolean_or_nonzero(&value["reverse"]),
            forward_speed: number_or_zero(&value["forwardSpeed"]),
            steer: number_or_zero(&value["steer"]),
        }
    }

    pub fn from_driver(
        left_course: bool,
        forward: bool,
        reverse: bool,
        forward_speed: f64,
        steer: f64,
    ) -> Self {
        Self {
            left_course,
            forward,
            reverse,
            forward_speed: if forward_speed.is_finite() {
                forward_speed
            } else {
                0.
            },
            steer: if steer.is_finite() { steer } else { 0. },
        }
    }
}

pub enum LessonCommand {
    Dispose,
    Update {
        now: u32,
        observation: LessonObservation,
    },
}

impl LessonCommand {
    pub fn from_wire(value: &Value) -> Result<Self, String> {
        match text_or_empty(&value["op"]) {
            "dispose" => Ok(Self::Dispose),
            "update" => Ok(Self::Update {
                now: tick(number_or_zero(&value["time"])),
                observation: LessonObservation::from_wire(&value["observation"]),
            }),
            _ => Err(err("Unknown lesson command")),
        }
    }
}

impl Lesson {
    pub fn new(profile: LessonProfile) -> Self {
        Self {
            profile,
            ..Self::default()
        }
    }

    pub fn apply(&mut self, command: LessonCommand) -> Vec<LessonAction> {
        match command {
            LessonCommand::Dispose => {
                self.disposed = true;
                Vec::new()
            }
            LessonCommand::Update { now, observation } => self.advance(now, &observation),
        }
    }

    pub fn advance(&mut self, now: u32, observation: &LessonObservation) -> Vec<LessonAction> {
        let mut out = vec![];
        if self.disposed || self.completed {
            return out;
        }
        let elapsed = |ms: u32| self.entered_at_ms.wrapping_add(ms) < now;
        let mut advance = false;
        let mut show = None;
        match self.current_phase {
            0 => advance = true,
            1 => {
                if elapsed(2500) {
                    advance = true;
                }
            }
            2 => {
                if elapsed(1000) {
                    advance = true;
                    out.push(LessonAction::DriveCamera);
                    show = Some("\u{c55e}\u{c73c}\u{b85c}1@zz");
                }
            }
            3 | 6 | 9 | 12 => {
                // PARITY-LOCK(p3563-lesson-cues): these cues release modern lesson
                // motion strictly after 3000 ms and reset the 2000 ms
                // sustained-input clock on that frame.
                let second_prompt = self.profile == LessonProfile::Classic;
                if elapsed(if second_prompt { 1000 } else { 3000 }) {
                    advance = true;
                    if second_prompt {
                        show = Some(match self.current_phase {
                            3 => "\u{c55e}\u{c73c}\u{b85c}2@zz",
                            6 => "\u{b4a4}\u{b85c}2@zz",
                            9 => "\u{c624}\u{b978}\u{cabd}2@zz",
                            _ => "\u{c67c}\u{cabd}2@zz",
                        });
                    }
                    self.last_false_at_ms = now;
                }
            }
            5 | 8 | 11 => {
                if elapsed(2000) {
                    advance = true;
                    show = Some(match self.current_phase {
                        5 => "\u{b4a4}\u{b85c}1@zz",
                        8 => "\u{c624}\u{b978}\u{cabd}1@zz",
                        _ => "\u{c67c}\u{cabd}1@zz",
                    });
                }
            }
            4 | 7 | 10 | 13 => {
                let correct = if self.current_phase == 7 {
                    observation.reverse && observation.forward_speed < 0.
                } else {
                    observation.forward
                        && observation.forward_speed > 0.
                        && (self.current_phase == 4
                            || if self.current_phase == 10 {
                                observation.steer < 0.
                            } else {
                                observation.steer > 0.
                            })
                };
                if !correct {
                    self.last_false_at_ms = now;
                } else if now.wrapping_sub(self.last_false_at_ms) > 2000 {
                    if self.current_phase == 13 {
                        self.completed = true;
                        out.extend([
                            LessonAction::ClearActions,
                            LessonAction::SetMotionLock { locked: true },
                            LessonAction::ObjectiveComplete,
                        ]);
                    } else {
                        advance = true;
                        show = Some("ok@zz");
                    }
                }
            }
            _ => {}
        }
        if advance {
            self.entered_at_ms = now;
            self.current_phase += 1;
        }
        if let Some(name) = show {
            out.push(LessonAction::ShowAction { name, at_ms: now });
            if name == "ok@zz" {
                out.extend([
                    LessonAction::SetMotionLock { locked: true },
                    LessonAction::PlayOk,
                ]);
            }
        }
        if advance && matches!(self.current_phase, 4 | 7 | 10 | 13) {
            out.push(LessonAction::SetMotionLock { locked: false });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn license_results_keep_target_indices_and_distinguish_false_from_absent() {
        let flags = LicenseFlags {
            targets: vec![
                None,
                Some(TargetFlags {
                    damage: true,
                    hit: false,
                    struck: true,
                }),
            ],
            item_uses: vec![5, 7],
            shield_blocked: Some(false),
            devil_encountered: None,
            water_sequence_entered: Some(true),
            item_changed: None,
            slots_reordered: Some(false),
        };
        assert_eq!(
            serde_json::to_value(flags).unwrap(),
            serde_json::json!({
                "targets": [null, {"damage": true, "hit": false, "struck": true}],
                "itemUses": [5, 7],
                "shieldBlocked": false,
                "waterSequenceEntered": true,
                "slotsReordered": false
            })
        );
    }

    #[test]
    fn p3563_releases_each_direction_after_one_prompt_and_requires_sustained_input() {
        let mut lesson = Lesson::new(LessonProfile::P3563);
        let idle = LessonObservation::from_driver(false, false, false, 0., 0.);
        lesson.advance(0, &idle);
        assert!(lesson.advance(2500, &idle).is_empty());
        lesson.advance(2501, &idle);
        assert!(lesson.advance(3501, &idle).is_empty());
        let directions = [
            (
                "\u{c55e}\u{c73c}\u{b85c}1@zz",
                LessonObservation::from_driver(false, true, false, 1., 0.),
            ),
            (
                "\u{b4a4}\u{b85c}1@zz",
                LessonObservation::from_driver(false, false, true, -1., 0.),
            ),
            (
                "\u{c624}\u{b978}\u{cabd}1@zz",
                LessonObservation::from_driver(false, true, false, 1., -1.),
            ),
            (
                "\u{c67c}\u{cabd}1@zz",
                LessonObservation::from_driver(false, true, false, 1., 1.),
            ),
        ];
        let mut now = 3502;
        for (index, (name, input)) in directions.iter().enumerate() {
            let prompt = lesson.advance(now, &idle);
            assert!(
                matches!(prompt.last(), Some(LessonAction::ShowAction { name: actual, at_ms })
                if actual == name && *at_ms == now)
            );
            assert!(lesson.advance(now + 3000, input).is_empty());
            now += 3001;
            assert!(matches!(
                lesson.advance(now, input).as_slice(),
                [LessonAction::SetMotionLock { locked: false }]
            ));
            assert!(lesson.advance(now + 2000, input).is_empty());
            if index == 0 {
                now += 2001;
                assert!(lesson.advance(now, &idle).is_empty());
                assert!(lesson.advance(now + 2000, input).is_empty());
            }
            now += 2001;
            let accepted = lesson.advance(now, input);
            if index == 3 {
                assert!(matches!(
                    accepted.as_slice(),
                    [
                        LessonAction::ClearActions,
                        LessonAction::SetMotionLock { locked: true },
                        LessonAction::ObjectiveComplete
                    ]
                ));
                assert!(lesson.advance(now + 1, input).is_empty());
            } else {
                assert!(matches!(
                    accepted.as_slice(),
                    [
                        LessonAction::ShowAction { name: "ok@zz", .. },
                        LessonAction::SetMotionLock { locked: true },
                        LessonAction::PlayOk
                    ]
                ));
                assert!(lesson.advance(now + 2000, &idle).is_empty());
                now += 2001;
            }
        }
    }
}

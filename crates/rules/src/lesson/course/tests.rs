use super::{
    CourseDecision::*, CourseFrame, LicenseObjective, LicenseObjectiveObservation as Input,
};
use crate::lesson::{LicenseObjectiveCriterion::*, TargetFlags};

fn crossing() -> CourseFrame {
    CourseFrame {
        start_ms: 1000.,
        elapsed_origin_ms: 1000,
        now_ms: 2000,
        limit_ms: 10000.,
        progress: 2.,
        threshold: 1.,
        ..Default::default()
    }
}

const HIT: TargetFlags = TargetFlags {
    damage: true,
    hit: true,
    struck: true,
};
const MISSED: TargetFlags = TargetFlags {
    damage: true,
    hit: false,
    struck: false,
};
const PASS: super::CourseDecision = Finish {
    passed: true,
    elapsed_ms: 1000,
};
const FAIL: super::CourseDecision = Finish {
    passed: false,
    elapsed_ms: 1000,
};

#[test]
fn license_crossing_requires_the_configured_objective_and_staying_on_course() {
    let empty = Input::default();
    let cases = [
        (
            "damage-targets",
            Input {
                targets: &[
                    HIT,
                    TargetFlags {
                        damage: false,
                        ..MISSED
                    },
                ],
                ..empty
            },
        ),
        (
            "struck-targets",
            Input {
                targets: &[TargetFlags {
                    damage: false,
                    struck: true,
                    hit: false,
                }],
                ..empty
            },
        ),
        (
            "magnet-use",
            Input {
                magnet_used: true,
                ..empty
            },
        ),
        (
            "shield-defense",
            Input {
                shield_blocked: true,
                ..empty
            },
        ),
        (
            "devil-encounter",
            Input {
                devil_encountered: true,
                ..empty
            },
        ),
        (
            "water-sequence",
            Input {
                water_sequence_entered: true,
                ..empty
            },
        ),
        (
            "speed-booster-use",
            Input {
                speed_booster_used: true,
                ..empty
            },
        ),
        (
            "slot-reorder",
            Input {
                slots_reordered: true,
                ..empty
            },
        ),
        (
            "item-change",
            Input {
                item_changed: true,
                ..empty
            },
        ),
        (
            "goals",
            Input {
                goals_met: true,
                ..empty
            },
        ),
    ]
    .map(|(criterion, input)| {
        let objective: LicenseObjective =
            serde_json::from_value(serde_json::json!({"criterion": criterion})).unwrap();
        (objective, input)
    });
    for (i, (objective, met)) in cases.iter().enumerate() {
        let mut frame = crossing();
        for (j, (_, input)) in cases.iter().enumerate() {
            assert_eq!(
                frame.decide(Some(objective), *input),
                Ok(if i == j { PASS } else { FAIL }),
                "objective {i}, input {j}"
            );
        }
        frame.left_course = true;
        assert_eq!(frame.decide(Some(objective), *met), Ok(FAIL));
    }
}

#[test]
fn target_objectives_require_a_nonempty_complete_set() {
    for criterion in [DamageTargets, StruckTargets] {
        let objective = LicenseObjective {
            criterion,
            finish_early: false,
        };
        for targets in [&[][..], &[HIT, MISSED]] {
            assert_eq!(
                crossing().decide(
                    Some(&objective),
                    Input {
                        targets,
                        ..Default::default()
                    }
                ),
                Ok(FAIL)
            );
        }
    }
}

#[test]
fn license_without_an_objective_checks_course_and_crash_limit_separately() {
    let mut frame = CourseFrame {
        collision_limit: 2.,
        ..crossing()
    };
    assert_eq!(
        frame.decide(None, Input::default()),
        Err("Missing authoritative story crash count")
    );
    for count in [-1., 1.5, 9007199254740992.] {
        frame.crash_count = Some(count);
        assert_eq!(
            frame.decide(None, Input::default()),
            Err("Invalid authoritative story crash count")
        );
    }
    for (count, expected) in [(1., PASS), (2., FAIL)] {
        frame.crash_count = Some(count);
        assert_eq!(frame.decide(None, Input::default()), Ok(expected));
    }
    frame.left_course = true;
    frame.crash_count = None;
    assert_eq!(frame.decide(None, Input::default()), Ok(FAIL));
}

#[test]
fn continuous_rocket_exam_finishes_on_targets_without_magnet_or_finish_line() {
    let objective = LicenseObjective {
        criterion: DamageTargets,
        finish_early: true,
    };
    let met = Input {
        targets: &[HIT],
        ..Default::default()
    };
    let mut frame = CourseFrame {
        progress: 0.,
        limit_ms: 27000.,
        ..crossing()
    };
    assert_eq!(
        frame.decide(Some(&objective), Input::default()),
        Ok(Continue)
    );
    for (now_ms, left_course, passed) in [
        (2000, false, true),
        (28000, false, true),
        (28001, false, false),
        (2000, true, false),
    ] {
        frame.now_ms = now_ms;
        frame.left_course = left_course;
        assert_eq!(
            frame.decide(Some(&objective), met),
            Ok(Finish {
                passed,
                elapsed_ms: now_ms - 1000
            })
        );
    }
}

#[test]
fn departure_then_lesson_then_early_win_precede_ordinary_failures() {
    let objective = LicenseObjective {
        criterion: Goals,
        finish_early: true,
    };
    let met = Input {
        goals_met: true,
        ..Default::default()
    };
    // Replay time is already over the limit and no crash count is available.
    let mut frame = CourseFrame {
        left_course: true,
        has_lesson: true,
        collision_limit: 1.,
        elapsed_origin_ms: super::elapsed_origin(1000, 350),
        limit_ms: 1000.,
        ai_failed: true,
        ..crossing()
    };
    assert_eq!(frame.decide(Some(&objective), met), Ok(FAIL));
    frame.left_course = false;
    assert_eq!(
        frame.decide(Some(&objective), met),
        Ok(AdvanceLesson { elapsed_ms: 1000 })
    );
    frame.has_lesson = false;
    assert_eq!(frame.decide(Some(&objective), met), Ok(PASS));
    frame.collision_limit = 0.;
    frame.ai_failed = false;
    assert_eq!(
        frame.decide(None, met),
        Ok(Finish {
            passed: false,
            elapsed_ms: 1350
        })
    );
}

#[test]
fn school_slot_change_requires_confirmed_reorder_and_timely_finish() {
    let objective = LicenseObjective {
        criterion: SlotReorder,
        finish_early: false,
    };
    for (slots_reordered, now_ms, progress, passed) in [
        (false, 6400, 2., Some(false)),
        (true, 6400, 1., None),
        (true, 6400, 2., Some(true)),
        (true, 6401, 2., Some(false)),
    ] {
        let frame = CourseFrame {
            now_ms,
            progress,
            limit_ms: 5400.,
            ..crossing()
        };
        let input = Input {
            slots_reordered,
            magnet_used: true,
            ..Default::default()
        };
        let expected = passed.map_or(Continue, |passed| Finish {
            passed,
            elapsed_ms: now_ms - 1000,
        });
        assert_eq!(frame.decide(Some(&objective), input), Ok(expected));
    }
}

#[test]
fn linked_completion_still_requires_the_objective_and_no_failure() {
    let objective = LicenseObjective {
        criterion: Goals,
        finish_early: false,
    };
    let met = Input {
        goals_met: true,
        ..Default::default()
    };
    for mut frame in [
        CourseFrame {
            checkpoint_complete: true,
            ..crossing()
        },
        CourseFrame {
            knockout_complete: true,
            ..crossing()
        },
    ] {
        frame.progress = 0.;
        frame.limit_ms = 1000.;
        assert_eq!(frame.decide(Some(&objective), met), Ok(PASS));
        assert_eq!(frame.decide(Some(&objective), Input::default()), Ok(FAIL));
        frame.limit_ms = 999.;
        assert_eq!(frame.decide(Some(&objective), met), Ok(FAIL));
        frame.limit_ms = 0.;
        frame.ai_failed = true;
        assert_eq!(frame.decide(Some(&objective), met), Ok(FAIL));
    }
    for frame in [
        CourseFrame {
            checkpoint_failed: true,
            ..crossing()
        },
        CourseFrame {
            knockout_failed: true,
            ..crossing()
        },
    ] {
        assert_eq!(frame.decide(None, met), Ok(FAIL));
    }
}

#[test]
fn accepted_inventory_boost_only_counts_at_the_course_finish() {
    let objective = LicenseObjective {
        criterion: SpeedBoosterUse,
        finish_early: false,
    };
    for (progress, used, expected) in [
        (1., true, Continue),
        (
            2.,
            false,
            Finish {
                passed: false,
                elapsed_ms: 1350,
            },
        ),
        (
            2.,
            true,
            Finish {
                passed: true,
                elapsed_ms: 1350,
            },
        ),
    ] {
        let frame = CourseFrame {
            progress,
            elapsed_origin_ms: super::elapsed_origin(1000, 350),
            ..crossing()
        };
        let input = Input {
            speed_booster_used: used,
            ..Input::default()
        };
        assert_eq!(frame.decide(Some(&objective), input), Ok(expected));
    }
    assert_eq!(super::elapsed_origin(0, 350), 0);
    assert_eq!(super::elapsed_origin(1000, -350), 1350);
}

#[test]
fn course_result_is_delivered_once_strictly_after_five_seconds() {
    let frame = CourseFrame {
        progress: 0.,
        limit_ms: 999.,
        ..crossing()
    };
    let timeout = frame.decide(None, Input::default()).unwrap();
    assert_eq!(timeout, FAIL);
    let mut pending = Some((timeout, 3));
    assert_eq!(super::take_result(&mut pending, 100, 5100), None);
    assert_eq!(super::take_result(&mut pending, 100, 5101), Some((FAIL, 3)));
    assert_eq!(super::take_result(&mut pending, 100, 5102), None);
}

#[test]
fn course_hints_require_registered_events_in_either_direction() {
    use super::{route_hint, RouteHint::*};
    let hints = [
        ("turn".into(), "left".into()),
        ("a2".into(), "invalid".into()),
    ]
    .into();
    for direction in ["next", "prev"] {
        assert_eq!(
            route_hint(&format!("event:turn:in:{direction}"), &hints),
            Some(Show("left"))
        );
        assert_eq!(
            route_hint(&format!("event:turn:out:{direction}"), &hints),
            Some(Clear)
        );
    }
    for tag in [
        "event:a2:in:prev",
        "event:turn:in:next:",
        "event:turn:in:bad",
        "event:no:out:next",
        "event:turn:pass:prev",
        "checkPoint1",
    ] {
        assert_eq!(route_hint(tag, &hints), None, "{tag}");
    }
}

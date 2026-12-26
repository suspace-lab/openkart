use super::*;

fn data(exam: bool) -> PathBuf {
    std::env::var_os(if exam {
        "OPENKART_TEST_P872_DATA"
    } else {
        "OPENKART_TEST_P3563_DATA"
    })
    .unwrap()
    .into()
}

#[test]
#[ignore = "requires both CN packs"]
fn catalogs() -> Result<(), String> {
    let old = list(&data(true))?;
    let new = list(&data(false))?;
    assert_eq!((old.len(), new.len()), (31, 42));
    let exam = |id| old.iter().find(|c| c.key == Id::Exam(id)).unwrap();
    let school = |id| new.iter().find(|c| c.key == Id::School(id)).unwrap();
    assert_eq!(exam(0x45).track, "northeu_R01");
    assert_eq!(exam(0x45).limit_ms, Some(156000));
    assert_eq!(exam(0x35).limit_ms, Some(170000));
    assert_eq!(exam(0x43).limit_ms, Some(39000));
    // Offline grade validation must use the same active IDs and inclusive
    // deadlines as the regional catalog, even without a mounted pack.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("lessons-v1.json");
    for course in &old {
        let Id::Exam(id) = course.key else {
            unreachable!()
        };
        let limit = course.limit_ms.unwrap().max(1);
        let write = |ms: u32| {
            let save = serde_json::json!({"exams": {(id.to_string()): ms}, "school": {}});
            std::fs::write(&file, save.to_string()).unwrap();
        };
        write(limit);
        assert_eq!(
            Progress::read(dir.path()).unwrap().license_grade(),
            course.grade
        );
        if course.grade.is_some() {
            write(limit + 1);
            assert!(Progress::read(dir.path()).is_err());
        }
    }
    assert_eq!(school(19).kind, Kind::ChangeItem);
    assert_eq!(school(19).limit_ms, Some(4500));
    assert_ne!(school(9).kind, Kind::ChangeItem);
    assert_eq!(school(21).limit_ms, None);
    assert_eq!(school(35).limit_ms, Some(113380));
    Ok(())
}

#[test]
#[ignore = "requires both CN packs"]
fn driving() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    for (key, kart) in [(Id::Exam(0), "practiceR4"), (Id::School(1), "monster10")] {
        let path = data(matches!(key, Id::Exam(_)));
        let mut s = Session::enter(&path, dir.path(), key, kart, "dao")?;
        assert!(
            !s.advance(Action::default(), false, true)?
                .verdict
                .unwrap()
                .passed
        );
        s.retry()?;
        let mut direction = 0;
        let mut prompts = 0;
        for _ in 0..5000 {
            let a = Action {
                forward: direction != 1,
                brake: direction == 1,
                right: direction == 2,
                left: direction == 3,
                ..Default::default()
            };
            let f = s.advance(a, false, false)?;
            for cue in f.cues {
                match cue {
                    LessonAction::PlayOk => direction += 1,
                    LessonAction::ShowAction { name, .. } if name != "ok@zz" => prompts += 1,
                    _ => {}
                }
            }
            if f.verdict.is_some() {
                break;
            }
        }
        assert_eq!(direction, 3, "{key:?} prompts={prompts}");
        assert_eq!(prompts, if key == Id::Exam(0) { 8 } else { 4 });
        let result = s.verdict().unwrap();
        assert!(result.passed);
        drop(s);
        let restarted = Session::enter(&path, dir.path(), key, kart, "dao")?;
        assert_eq!(
            restarted.progress().completion_ms(restarted.course()),
            Some(result.elapsed_ms)
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires both CN packs"]
fn timed_retry() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    for (key, kart) in [
        (Id::Exam(0x45), "practiceR4"),
        (Id::School(19), "monster10"),
    ] {
        let path = data(matches!(key, Id::Exam(_)));
        let mut s = Session::enter(&path, dir.path(), key, kart, "dao")?;
        let limit = s.course().limit_ms.unwrap();
        let initial = s.inventory();
        for _ in 0..20000 {
            let f = s.advance(Action::default(), true, false)?;
            if let Some(result) = f.verdict {
                assert!(!result.passed);
                assert!(result.elapsed_ms > limit);
                break;
            }
        }
        assert!(s.verdict().is_some());
        if key == Id::School(19) {
            assert_eq!(s.inventory(), Some(("magnet", 0)));
        }
        assert!(s.progress().completion_ms(s.course()).is_none());
        s.retry()?;
        assert_eq!(initial, s.inventory());
        assert!(s
            .advance(Action::default(), false, false)?
            .verdict
            .is_none());
    }
    Ok(())
}

#[test]
fn grade_cache_must_agree_with_exam_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let file = path.join("lessons-v1.json");
    let course = Course {
        key: Id::Exam(0x45),
        title: String::new(),
        track: String::new(),
        limit_ms: Some(156000),
        laps: 1,
        kind: Kind::Timed,
        grade: Some(4),
        start_hint: None,
        pass_message: None,
    };
    for invalid in [
        r#"{"exams":{},"school":{},"license_grade":255}"#,
        r#"{"exams":{},"school":{"5":1200},"license_grade":0}"#,
        r#"{"exams":{"69":155000},"school":{},"license_grade":3}"#,
        r#"{"exams":{"69":0},"school":{},"license_grade":4}"#,
        r#"{"exams":{"69":156001},"school":{},"license_grade":4}"#,
        r#"{"exams":{"70":15000},"school":{},"license_grade":4}"#,
    ] {
        std::fs::write(&file, invalid).unwrap();
        assert!(Progress::read(path).is_err(), "{invalid}");
        assert!(Progress::complete(path, &course, 150000).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), invalid);
    }
    std::fs::write(&file, r#"{"exams":{"69":155000},"school":{}}"#).unwrap();
    assert_eq!(Progress::read(path).unwrap().license_grade(), Some(4));
    let repeated = Progress::complete(path, &course, 150000).unwrap();
    assert_eq!(repeated.license_grade(), Some(4));
    assert_eq!(repeated.completion_ms(&course), Some(155000));
}

#[test]
fn grade_and_first_clear_survive_other_lessons_and_invalid_files() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut course = Course {
        key: Id::School(21),
        title: String::new(),
        track: String::new(),
        limit_ms: Some(1000),
        laps: 1,
        kind: Kind::Timed,
        grade: None,
        start_hint: None,
        pass_message: None,
    };
    let progress = Progress::complete(path, &course, 900).unwrap();
    assert_eq!(progress.license_grade(), None);
    course.key = Id::Exam(0x15);
    course.grade = Some(1);
    assert_eq!(progress.completion_ms(&course), None);
    let mut a = Attempt::new(&course);
    let idle = || LessonObservation::from_driver(false, false, false, 0., 0.);
    a.update(&course, 1000, true, idle())?;
    let result = a.result.unwrap();
    assert!(result.passed);
    Progress::complete(path, &course, result.elapsed_ms).unwrap();
    Progress::complete(path, &course, 850).unwrap();
    let progress = Progress::read(path).unwrap();
    assert_eq!(progress.license_grade(), Some(1));
    assert_eq!(progress.completion_ms(&course), Some(1000));
    let file = path.join("lessons-v1.json");
    std::fs::write(&file, b"{").unwrap();
    assert!(Progress::complete(path, &course, 900).is_err());
    assert_eq!(std::fs::read(file).unwrap(), b"{");
    Ok(())
}

#[test]
fn change_requires_both_receipt_and_finish_before_timeout() -> Result<(), String> {
    let course = Course {
        key: Id::School(19),
        title: String::new(),
        track: String::new(),
        limit_ms: Some(4500),
        laps: 1,
        kind: Kind::ChangeItem,
        grade: None,
        start_hint: None,
        pass_message: None,
    };
    for (changed, ms, finish, expected) in [
        (true, 4500, true, Some(true)),
        (false, 4500, true, Some(false)),
        (true, 4501, true, Some(false)),
        (true, 4500, false, None),
    ] {
        let mut a = Attempt::new(&course);
        a.changed = changed;
        a.update(
            &course,
            ms,
            finish,
            LessonObservation::from_driver(false, false, false, 0., 0.),
        )?;
        assert_eq!(a.result.map(|r| r.passed), expected);
    }
    Ok(())
}

#[test]
#[ignore = "requires both CN packs"]
fn curve_courses_use_their_own_limits_and_hints() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    // This steering script crosses the classic finish between the two
    // deadlines. The same controller runs out of time on the school route.
    for (key, kart, limit, pass) in [
        (Id::Exam(0x03), "practiceR4", 20000, true),
        (Id::School(3), "monster10", 13000, false),
    ] {
        let path = data(matches!(key, Id::Exam(_)));
        let mut s = Session::enter(&path, dir.path(), key, kart, "dao")?;
        assert_eq!(s.course().limit_ms, Some(limit));
        let mut shown = false;
        for _ in 0..3000 {
            let o = s.world.observe(DRIVER)?;
            let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
            let f = s.advance(
                Action {
                    forward: true,
                    left: x > 2.,
                    right: x < -2.,
                    ..Default::default()
                },
                false,
                false,
            )?;
            shown |= f
                .cues
                .iter()
                .any(|a| matches!(a, LessonAction::ShowAction { .. }));
            if let Some(result) = f.verdict {
                assert_eq!(f.driver.finish_ms.is_some(), pass);
                assert_eq!(result.elapsed_ms <= limit, pass);
                break;
            }
        }
        assert_eq!(s.verdict().map(|v| v.passed), Some(pass));
        assert_eq!(s.progress().completion_ms(s.course()).is_some(), pass);
        assert!(shown);
    }
    Ok(())
}

#[test]
#[ignore = "requires local CN exam pack"]
fn garage_review_boundary_precedes_finish_and_save() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut lesson = Session::enter(&data(true), dir.path(), Id::Exam(3), "practiceR4", "dao")?;
    let mut frame = crate::RolloutFrame {
        phase: 3,
        finish_ms: Some(15000.),
        left_course: true,
        ..Default::default()
    };
    let result = lesson.accept_driver(frame, Action::default(), false, false)?;
    assert!(!result.verdict.unwrap().passed);
    assert!(!dir.path().join("lessons-v1.json").exists());
    lesson.retry()?;
    frame.left_course = false;
    let result = lesson.accept_driver(frame, Action::default(), false, false)?;
    assert!(result.verdict.unwrap().passed);
    assert_eq!(
        Progress::read(dir.path())
            .unwrap()
            .completion_ms(lesson.course()),
        Some(15000)
    );
    Ok(())
}

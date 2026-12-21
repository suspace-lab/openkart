//! Run with OPENKART_TEST_P3563_DATA set to the local Data directory.
use openkart_rl::*;

fn race() -> Result<PreparedRace, String> {
    selected(RaceOptions::new(1))
}

fn selected(options: RaceOptions) -> Result<PreparedRace, String> {
    on_track("village_R01", options)
}

fn on_track(track: &str, options: RaceOptions) -> Result<PreparedRace, String> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA").expect("set OPENKART_TEST_P3563_DATA");
    PreparedRace::load(
        data.as_ref(),
        track,
        "dragonSaberX",
        "bazzi",
        options,
        Region::Cn,
    )
}

#[test]
#[ignore = "requires a local pack"]
fn default_and_explicit_rules_use_the_same_host() -> Result<(), String> {
    let mut default = Env::new(race()?, 512)?;
    let mut explicit = Env::new(
        selected(RaceOptions {
            era: Era::Modern,
            ..RaceOptions::new(1)
        })?,
        512,
    )?;
    for _ in 0..400 {
        let action = Action::from_mask(1);
        assert_eq!(default.step(action)?, explicit.step(action)?);
    }
    for era in [Era::Origin, Era::Peak] {
        let mut env = Env::new(
            selected(RaceOptions {
                era,
                ..RaceOptions::new(1)
            })?,
            512,
        )?;
        assert_eq!(
            env.step_repeat(Action::from_mask(1), 400)?.status.ticks,
            400
        );
    }
    Ok(())
}

fn follow(o: Observation) -> Action {
    // The native lateral basis points toward the positive (left) steering input.
    let x = o.ahead[1].or(o.ahead[0]).or(o.ahead[2]).unwrap_or_default()[0];
    Action {
        forward: true,
        left: x > 2.,
        right: x < -2.,
        ..Action::default()
    }
}

fn compare(batch: Batch<'_>, expected: Step) {
    let row = expected.observation.row().map(f32::to_bits);
    for (i, values) in batch.observations.chunks_exact(WIDTH).enumerate() {
        assert_eq!(batch.statuses[i], expected.status);
        let actual: &[f32; WIDTH] = values.try_into().unwrap();
        assert_eq!(
            actual.map(f32::to_bits),
            row,
            "tick {} row {i}",
            expected.status.ticks
        );
    }
}

#[test]
#[ignore = "requires local P3563 data"]
fn full_race_replays_exactly() -> Result<(), String> {
    const LIMIT: u32 = 12000;
    let mut env = Env::new(race()?, LIMIT)?;
    let start = env.last();
    let mut trace = Vec::new();
    while !env.last().status.done() {
        let action = follow(env.last().observation);
        trace.push((action, env.step(action)?));
    }
    let finish = env.last();
    assert!(finish.status.terminated && !finish.status.truncated);
    assert!(finish.status.finish_ms.unwrap() > 0.);
    assert!(finish.observation.crashes > 0);
    eprintln!("finish {:?}", finish.status);
    assert_eq!(env.reset()?, start);
    let mut serial = VecEnv::new(race()?, 2, LIMIT, 1)?;
    let mut parallel = VecEnv::new(race()?, 2, LIMIT, 2)?;
    compare(serial.last(), start);
    compare(parallel.last(), start);
    let ptr = parallel.last().observations.as_ptr();
    for (action, expected) in trace {
        let hot = if expected.status.terminated {
            env.step_repeat(action, 32)?
        } else {
            env.step(action)?
        };
        assert_eq!(hot, expected);
        assert_eq!(
            hot.observation.row().map(f32::to_bits),
            expected.observation.row().map(f32::to_bits)
        );
        compare(serial.step(&[action; 2])?, expected);
        compare(parallel.step(&[action; 2])?, expected);
    }
    assert_eq!(ptr, parallel.last().observations.as_ptr());
    assert_eq!(env.step(Action::default())?.status.advanced, 0);
    assert_eq!(parallel.reset_at(0)?, start);
    let batch = parallel.step(&[Action::default(); 2])?;
    assert_eq!(batch.statuses[0].ticks, 1);
    assert_eq!(batch.statuses[1].advanced, 0);
    assert_eq!(&batch.observations[WIDTH..], &finish.observation.row());
    compare(parallel.reset()?, start);
    Ok(())
}

#[test]
#[ignore = "requires local P3563 data"]
fn repeats_and_independent_limits() -> Result<(), String> {
    let mut env = Env::new(race()?, 512)?;
    let mut batch = VecEnv::new(race()?, 2, 512, 2)?;
    assert!(env.step_repeat(Action::default(), 0).is_err());
    assert!(batch.step(&[]).is_err());
    let forward = Action::from_axes(0., 1.);
    let drift = Action {
        drift: true,
        boost: true,
        left: true,
        ..forward
    };
    let mut saw_drift = false;
    for (action, count) in [(forward, 340), (drift, 36), (forward, 30), (drift, 180)] {
        let mut expected = env.last();
        let mut starts = 0;
        let mut crashes = 0;
        for _ in 0..count {
            expected = env.step(action)?;
            starts += expected.status.drift_starts;
            crashes += expected.status.collisions;
            saw_drift |= expected.observation.drifting;
            if expected.status.done() {
                break;
            }
        }
        let result = batch.step_repeat(&[action, Action::default()], count)?;
        assert_eq!(&result.observations[..WIDTH], &expected.observation.row());
        assert_eq!(result.statuses[0].ticks, expected.status.ticks);
        assert_eq!(result.statuses[0].drift_starts, starts);
        assert_eq!(result.statuses[0].collisions, crashes);
        assert_eq!(result.observations[WIDTH + 15], 0.);
    }
    assert!(saw_drift);
    for status in batch.last().statuses {
        assert!(status.truncated && !status.terminated);
        assert_eq!(status.advanced, 106);
    }
    Ok(())
}

#[test]
#[ignore = "requires local P3563 data"]
fn empty_home_stays_empty() {
    // Isolate process-wide environment variables from the test runner.
    let home = std::env::temp_dir().join(format!("openkart-rl-home-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "full_race_replays_exactly"])
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("OPENKART_GHOST_DIR", home.join("records"))
        .status()
        .unwrap();
    std::fs::remove_dir(home).expect("training must leave HOME empty");
    assert!(status.success());
}

#[test]
#[ignore = "requires local P3563 data"]
fn checkpoints_preserve_held_input_events_and_clocks() -> Result<(), String> {
    let mut env = Env::new(race()?, 12000)?;
    let mut other = Env::new(race()?, 12000)?;
    let go = env.step_repeat(Action::default(), 187)?;
    let mut trace = Vec::new();
    while !env.last().status.done() {
        let a = follow(env.last().observation);
        trace.push((a, env.step(a)?));
    }
    assert!(env.last().status.terminated);
    for _ in 0..2 {
        assert_eq!(env.reset_with_preroll(187)?, go);
        for &(action, step) in &trace {
            let got = env.step(action)?;
            assert_eq!(got.status, step.status);
            assert_eq!(
                got.observation.row().map(f32::to_bits),
                step.observation.row().map(f32::to_bits)
            );
        }
    }
    env.reset()?;
    let held = Action {
        forward: true,
        left: true,
        drift: true,
        boost: true,
        ..Default::default()
    };
    env.step_repeat(Action::from_axes(0., 1.), 340)?;
    let anchor = env.step_repeat(held, 24)?;
    let snapshot = env.snapshot()?;
    let start = other.last();
    assert!(other.restore(&snapshot).is_err());
    assert_eq!(other.last(), start);
    let expected = env.step_repeat(held, 35)?;
    env.reset()?;
    assert_eq!(env.restore(&snapshot)?, anchor);
    assert_eq!(env.step_repeat(held, 35)?, expected);
    assert!(env.reset_with_preroll(12000).is_err());
    let mut batch = VecEnv::new(race()?, 2, 400, 2)?;
    assert!(batch.reset_with_preroll(400).is_err());
    batch.reset_with_preroll(187)?;
    batch.reset_at(1)?;
    batch.step_repeat(&[held; 2], 250)?;
    let second = batch.last().observations[WIDTH..].to_vec();
    let b = batch.reset_done(187)?;
    assert_eq!(b.statuses[0], go.status);
    assert_eq!(&b.observations[WIDTH..], &second);
    assert_eq!(b.statuses[1].ticks, 250);
    Ok(())
}

#[test]
#[ignore = "requires local P3563 data"]
fn typed_rollout_matches_published_frames() -> Result<(), String> {
    let mut prepared = race()?;
    let mut published = prepared.session()?;
    let mut rollout = prepared.rollout()?;
    let mut decisions = Env::new(prepared, 12000)?;
    compare_frames(&mut published, &mut rollout, &mut decisions, 12000)?;
    assert!(decisions.last().status.terminated);
    Ok(())
}

#[test]
#[ignore = "requires local P3563 data"]
fn dynamic_rollout_matches_published_frames_before_and_after_restart() -> Result<(), String> {
    let mut prepared = on_track("abyss_I01", RaceOptions::new(1))?;
    let mut published = prepared.session()?;
    let mut rollout = prepared.rollout()?;
    let mut decisions = Env::new(prepared, 12000)?;
    assert_eq!(
        rollout.snapshot().err().as_deref(),
        Some("Dynamic scenes cannot be checkpointed")
    );
    compare_frames(&mut published, &mut rollout, &mut decisions, 1000)?;
    published.restart(0.)?;
    rollout.restart()?;
    decisions.reset()?;
    compare_frames(&mut published, &mut rollout, &mut decisions, 500)
}

fn compare_frames(
    published: &mut openkart_race_host::HeadlessSession,
    rollout: &mut openkart_race_host::RolloutSession,
    decisions: &mut Env,
    ticks: u32,
) -> Result<(), String> {
    use openkart_race_host::{action, InputEdge};
    let mut status = Status::default();
    let mut prior = (false, 0);
    let mut previous = Action::default();
    for tick in 0..=ticks {
        let action = if tick == 0 {
            Action::default()
        } else {
            follow(decisions.last().observation)
        };
        let mut edges = Vec::new();
        for down in [false, true] {
            for (code, held, next) in [
                (action::LEFT, previous.left, action.left),
                (action::RIGHT, previous.right, action.right),
                (action::FORWARD, previous.forward, action.forward),
            ] {
                if held != next && next == down {
                    edges.push(InputEdge { action: code, down });
                }
            }
        }
        previous = action;
        let now = f64::from(tick * TICK_MS);
        let f = published.advance(now, &edges)?;
        let r = rollout.advance(now, &edges)?;
        for (a, b) in [
            (r.position, f.position),
            (r.velocity, f.velocity),
            (r.forward, f.forward),
            (r.up, f.up),
            (r.right, f.right),
            (r.slots, f.slots),
        ] {
            assert_eq!(a.map(f64::to_bits), b.map(f64::to_bits), "tick {tick}");
        }
        for (a, b) in [
            (r.speed_kmh, f.speed_kmh),
            (r.gauge_ratio, f.gauge_ratio),
            (r.continuous_distance, f.continuous_distance),
            (r.elapsed_ms, f.elapsed_ms),
        ] {
            assert_eq!(a.to_bits(), b.to_bits(), "tick {tick}");
        }
        assert_eq!(
            (r.lap, r.section, r.phase, r.booster_state),
            (f.lap, f.section, f.phase, f.booster_state)
        );
        assert_eq!(
            (r.wheel_contact, r.wrong_way, r.reset_kart_action),
            (
                f.wheel_contact,
                f.wrong_way_since.is_some(),
                f.reset_kart_action
            )
        );
        assert_eq!(
            r.finish_ms,
            f.finished
                .then(|| f.results.map_or(f.elapsed_ms, |result| result.finish_ms))
        );
        if tick > 0 {
            decisions.step(action)?;
        }
        status.clear_deltas();
        status.record(&mut prior, r, tick > 0, tick == 12000);
        assert_eq!(status, decisions.last().status);
        let events = (r.drifting, r.crashes);
        assert_eq!(
            events,
            published
                .engine
                .driving_events(published.session)
                .map_err(|e| e.to_string())?
        );
        let points = published
            .engine
            .sample_ahead(published.session, DISTANCES)
            .map_err(|e| e.to_string())?;
        assert_eq!(
            Observation::project(r, points).row().map(f32::to_bits),
            decisions.last().observation.row().map(f32::to_bits)
        );
        assert_eq!(
            rollout
                .sample_ahead(DISTANCES)?
                .map(|p| p.map(|v| v.map(f64::to_bits))),
            points.map(|p| p.map(|v| v.map(f64::to_bits)))
        );
        if decisions.last().status.done() {
            break;
        }
    }
    Ok(())
}

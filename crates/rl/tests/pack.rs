//! Run with OPENKART_TEST_P3563_DATA set to the local Data directory.
use openkart_rl::*;

fn race() -> Result<PreparedRace, String> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA").expect("set OPENKART_TEST_P3563_DATA");
    PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )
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
        .env_remove("OPENKART_GHOST_DIR")
        .status()
        .unwrap();
    std::fs::remove_dir(home).expect("training must leave HOME empty");
    assert!(status.success());
}

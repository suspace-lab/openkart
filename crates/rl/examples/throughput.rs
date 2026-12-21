//! Run each thread count in its own process to measure peak RSS externally.
use openkart_rl::*;
use std::time::Instant;

fn main() -> Result<(), String> {
    let data =
        std::env::var("OPENKART_TEST_P3563_DATA").map_err(|_| "set OPENKART_TEST_P3563_DATA")?;
    let threads = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or("pass thread count")?;
    let prepare = || {
        PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            RaceOptions::new(1),
            Region::Cn,
        )
    };
    const COUNT: usize = 4;
    const STEPS: u32 = 2000;
    const REPEAT: u32 = 8;
    let action = Action::from_axes(0., 1.);
    let start = Instant::now();
    let mut env = Env::new(prepare()?, STEPS)?;
    let cold = start.elapsed();
    env.step_repeat(action, 500)?;
    let mut resets = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        env.reset()?;
        resets.push(start.elapsed());
        env.step_repeat(action, 256)?;
    }
    resets.sort_unstable();
    println!(
        "cold={cold:?} reset_p50={:?} reset_p95={:?}",
        resets[49], resets[94]
    );
    // Include the first actual replay separately from subsequent restores.
    let start = Instant::now();
    let ready = env.reset_with_preroll(187)?;
    let first = start.elapsed();
    let mut warm = Vec::new();
    for _ in 0..100 {
        env.step_repeat(action, 256)?;
        let start = Instant::now();
        let step = env.reset_with_preroll(187)?;
        warm.push(start.elapsed());
        assert_eq!(step, ready);
    }
    warm.sort_unstable();
    println!(
        "preroll=187 first={first:?} warm_p50={:?} warm_p95={:?}",
        warm[49], warm[94]
    );
    drop(env);

    // Time identical inputs with and without lookahead and RL row assembly.
    let mut solo = prepare()?.rollout()?;
    let mut env = Env::new(prepare()?, STEPS)?;
    let mut raw_time = std::time::Duration::ZERO;
    let mut env_time = std::time::Duration::ZERO;
    for _ in 0..50 {
        solo.restart()?;
        for tick in 0..=187 {
            solo.advance(f64::from(tick * TICK_MS), &[])?;
        }
        let edge = [openkart_race_host::InputEdge {
            action: openkart_race_host::action::FORWARD,
            down: true,
        }];
        let start = Instant::now();
        for tick in 188..588 {
            std::hint::black_box(solo.advance(
                f64::from(tick * TICK_MS),
                if tick == 188 { &edge } else { &[] },
            )?);
        }
        raw_time += start.elapsed();
        env.reset_with_preroll(187)?;
        let start = Instant::now();
        for _ in 0..400 {
            std::hint::black_box(env.step(action)?.observation.row());
        }
        env_time += start.elapsed();
        assert_eq!(
            env.last().observation.distance.to_bits(),
            (solo.last().continuous_distance as f32).to_bits()
        );
    }
    println!(
        "solo_ticks_s={:.0} env_ticks_s={:.0}",
        20000. / raw_time.as_secs_f64(),
        20000. / env_time.as_secs_f64()
    );
    drop(solo);
    drop(env);

    let start = Instant::now();
    let mut envs = VecEnv::new(prepare()?, COUNT, STEPS + 400, threads)?;
    println!(
        "batch={COUNT} threads={threads} batch_cold={:?}",
        start.elapsed()
    );
    let actions = [action; COUNT];
    envs.step_repeat(&actions, 400)?;
    let start = Instant::now();
    let mut ticks = 0u64;
    for _ in 0..STEPS / REPEAT {
        let batch = envs.step_repeat(&actions, REPEAT)?;
        ticks += batch
            .statuses
            .iter()
            .map(|s| u64::from(s.advanced))
            .sum::<u64>();
        std::hint::black_box(batch.observations);
    }
    let wall = start.elapsed().as_secs_f64();
    let seconds = ticks as f64 * f64::from(TICK_MS) / 1000.;
    println!("repeat={REPEAT} ticks={ticks} simulated_s={seconds:.3} wall_s={wall:.3} simulated_s_per_s={:.2}", seconds / wall);
    Ok(())
}

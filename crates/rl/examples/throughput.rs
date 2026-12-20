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

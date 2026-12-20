//! A deterministic steering baseline for a local track, without a model.
use openkart_rl::{Action, Env, PreparedRace, RaceOptions, Region};

fn main() -> Result<(), String> {
    let data =
        std::env::var("OPENKART_TEST_P3563_DATA").map_err(|_| "set OPENKART_TEST_P3563_DATA")?;
    let track = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "village_R01".into());
    let race = PreparedRace::load(
        data.as_ref(),
        &track,
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let mut env = Env::new(race, 12_000)?;
    let mut step = env.last();
    while !step.status.done() {
        // Aim at the route 25 units ahead. Use a nearby sample at route gaps.
        let ahead = step.observation.ahead;
        let lateral = ahead[1].or(ahead[0]).or(ahead[2]).unwrap_or_default()[0];
        step = env.step(Action {
            forward: true,
            // Positive lateral displacement in the native route basis is left.
            left: lateral > 2.,
            right: lateral < -2.,
            ..Default::default()
        })?;
    }
    println!(
        "{track} ticks={} finish_ms={:?} distance={} crashes={}",
        step.status.ticks,
        step.status.finish_ms,
        step.observation.distance,
        step.observation.crashes
    );
    Ok(())
}

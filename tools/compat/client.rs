use openkart_renderer::HeadlessRaceHost;
use openkart_runtime::{
    action, HeadlessSession, InputEdge, NativeSession, PreparedRace, RaceOptions, Region,
};
use std::env;

fn main() -> Result<(), String> {
    assert_eq!(openkart_rl::WIDTH, 48);
    assert_eq!(openkart_rl::TICK_MS, 16);
    // Exercise type identity without constructing a race in pack-free CI.
    let _: fn(PreparedRace, u32) -> Result<openkart_rl::Env, String> = openkart_rl::Env::new;
    if env::args().nth(1).as_deref() == Some("--check-api") {
        return Ok(());
    }
    let data = env::var("PACK").unwrap();
    let mut race: openkart_rl::PreparedRace = PreparedRace::load(
        data.as_ref(),
        &env::var("TRACK").unwrap(),
        &env::var("KART").unwrap(),
        &env::var("RIDER").unwrap(),
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let mut train = race.rollout()?;
    match (env::var("SCENE").unwrap().as_str(), train.snapshot()) {
        ("static", Ok(_)) => (),
        ("dynamic", Err(e)) if e == "Dynamic scenes cannot be checkpointed" => (),
        _ => return Err("unexpected snapshot behavior".into()),
    }
    let mut ordinary: HeadlessSession = race.session()?;
    let full: &mut NativeSession<HeadlessRaceHost> = &mut ordinary;
    let go = [InputEdge {
        action: action::FORWARD,
        down: true,
    }];
    for tick in 0..=500 {
        let edges: &[InputEdge] = if tick == 1 { &go } else { &[] };
        let t = f64::from(tick * openkart_rl::TICK_MS);
        let f = full.advance(t, edges)?;
        let r: &openkart_renderer::RolloutFrame = train.advance(t, edges)?;
        let _: &openkart_runtime::RolloutFrame = r;
        let sample = (
            f.position.map(f64::to_bits),
            f.velocity.map(f64::to_bits),
            f.elapsed_ms.to_bits(),
            f.phase,
            f.lap,
            f.section,
        );
        assert_eq!(
            sample,
            (
                r.position.map(f64::to_bits),
                r.velocity.map(f64::to_bits),
                r.elapsed_ms.to_bits(),
                r.phase,
                r.lap,
                r.section
            ),
            "tick {tick}"
        );
        println!("{tick} {sample:?}");
    }
    full.end();
    Ok(())
}

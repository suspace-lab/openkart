//! Run the same unmodified caller on both revisions. The pilot uses the public
//! training observation. The trace records the full native reply and inputs.
use openkart_race_host::{
    session::{Action, Observation},
    InputEdge, PreparedRace, RaceOptions, Region, TICK_MS,
};
use std::env;

fn main() -> Result<(), String> {
    let mut race = PreparedRace::load(
        env::var("PACK").unwrap().as_ref(),
        &env::var("TRACK").unwrap(),
        &env::var("KART").unwrap(),
        &env::var("RIDER").unwrap(),
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let mut pilot = race.rollout()?;
    let mut native = race.session()?;
    let mut held = Action::default();
    let mut edges = [InputEdge::default(); 8];
    for tick in 0..12000 {
        let obs = Observation::read(&mut pilot)?;
        let x = obs.ahead[1]
            .or(obs.ahead[0])
            .or(obs.ahead[2])
            .unwrap_or_default()[0];
        let next = Action {
            forward: tick > 0,
            left: x > 2.,
            right: x < -2.,
            ..Action::default()
        };
        let input = next.edges(held, &mut edges);
        let time = f64::from(tick * TICK_MS);
        let f = native.advance(time, input)?;
        let r = pilot.advance(time, input)?;
        assert_eq!(f.position, r.position, "tick {tick}");
        assert_eq!(f.velocity, r.velocity, "tick {tick}");
        assert_eq!(f.phase, r.phase, "tick {tick}");
        println!("{tick} {input:?} {f:?}");
        if f.finished && f.results_complete {
            return Ok(());
        }
        held = next;
    }
    Err("Pilot failed to reach results".into())
}

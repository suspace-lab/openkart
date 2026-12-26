//! Offline P872 practice. Set OPENKART_TEST_P872_DATA, then run
//! cargo run -p openkart-direct --example dead_racing -- 31 7
//! The two display totals come from the caller, never from rank points.
use openkart_direct::{Controls, Event};
use openkart_race_host::{session::Action, DeadRacingPractice, TeamScore};
use std::path::Path;

fn run(data: &Path, reverse: bool, totals: [u8; 2]) -> Result<(), String> {
    let mut practice = DeadRacingPractice::load(data, "village_A01", 1)?;
    let roster = practice.roster().clone();
    let mut held = [0; 4];
    let mut gates = [0u32; 4];
    assert!(practice.scores(Some(totals)).is_err());
    for step in 0..30000 {
        let mut batch = Vec::new();
        for (i, entry) in roster.entries().iter().enumerate() {
            let mut action = Action::default();
            if step > 0 {
                let obs = practice.observe(entry.participant)?;
                if step == 1 {
                    let first = practice.observe(roster.entries()[0].participant)?;
                    let dot: f32 = first
                        .forward
                        .iter()
                        .zip(obs.forward)
                        .map(|(a, b)| a * b)
                        .sum();
                    assert!(if i < 2 { dot > 0.99 } else { dot < -0.99 });
                }
                let x = obs.ahead[1]
                    .or(obs.ahead[0])
                    .or(obs.ahead[2])
                    .unwrap_or_default()[0];
                // Give each bank a turn leading while both pairs drive the course.
                action.forward = step > 1000 || (i >= 2) == reverse;
                action.left = x > 2.;
                action.right = x < -2.;
            }
            let controls = Controls(action.mask(), vec![]);
            batch.push(controls.input(roster.race(), entry.participant, step, held[i])?);
            held[i] = action.mask();
        }
        let mut first = None;
        for gate in practice.advance(&batch)? {
            let event = Event::from(gate);
            let i = roster
                .entries()
                .iter()
                .position(|e| e.slot == event.slot)
                .unwrap();
            // The two-lap village circuit has 61 gates, starting at
            // gate 0 forward and gate 1 in the opposite direction.
            let n = gates[i];
            let offset = n % 61;
            let expected = if i < 2 { offset } else { (62 - offset) % 61 };
            assert_eq!((event.lap, event.gate), (1 + n / 61, expected));
            gates[i] += 1;
            if event.rank == 1 {
                first = Some((i, event));
            }
        }
        if let Some((i, event)) = first {
            assert!(practice.scores(None).is_err());
            let scores = practice.scores(Some(totals))?;
            assert_eq!(TeamScore::winner(&scores), Some(1 + u8::from(reverse)));
            for team in &scores {
                assert_eq!(team.points, totals[team.team_id as usize - 1]);
            }
            assert_eq!(gates[i], 123);
            assert!(gates.iter().all(|&g| g > 61));
            println!(
                "Practice only, slot {}, {:.3} ms, gates {:?}, {:?}",
                event.slot, event.time_ms, gates, scores
            );
            return Ok(());
        }
    }
    Err(format!("No finish {:?}", gates))
}

fn main() -> Result<(), String> {
    let path = std::env::var_os("OPENKART_TEST_P872_DATA").ok_or("Expected P872 Data")?;
    let mut args = std::env::args().skip(1);
    let mut total = || {
        args.next()
            .and_then(|s| s.parse::<u8>().ok())
            .ok_or("Expected two u8 practice totals")
    };
    let totals = [total()?, total()?];
    if args.next().is_some() {
        return Err("Expected only two totals".into());
    }
    for reverse in [false, true] {
        run(path.as_ref(), reverse, totals)?;
    }
    Ok(())
}

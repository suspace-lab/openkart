//! OPENKART_TEST_P3563_DATA=... cargo run --locked --release -p openkart-race-host --example world_step
//! Pass --items to replay seeded course items on village_I01.
//! Single-threaded static course. Benchmark one whole grid, never independent environments.
use openkart_race_host::{
    action,
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::Action,
    InputEdge, PreparedRace, RaceOptions, Region, WorldSession,
};
use std::time::Instant;

const WARM: usize = 1000;
const STEPS: usize = 10000;
const KART: &str = "dragonSaberX";

const POLICY: Policy = Policy {
    ahead: 0,
    hold_steps: 1,
};

// Generate once in a calibration run. Drop that world before timing playback.
fn script(prepared: &mut PreparedRace, roster: &Roster) -> Result<Vec<Vec<StepInput>>, String> {
    let mut pilot = prepared.world_session(roster.clone(), POLICY, None)?;
    let mut prior = [Action::default(); 8];
    let mut storage = [InputEdge::default(); 8];
    let mut batches = Vec::with_capacity(WARM + STEPS);
    for tick in 0..WARM + STEPS {
        let mut batch = Vec::with_capacity(roster.entries().len());
        for entry in roster.entries() {
            let i = entry.slot as usize;
            let t = tick + i * 37;
            let x = if tick == 0 {
                0.
            } else {
                let obs = pilot.observe(entry.participant)?;
                obs.ahead[1]
                    .or(obs.ahead[0])
                    .or(obs.ahead[2])
                    .unwrap_or_default()[0]
            };
            let next = Action {
                forward: tick > 0 && t % (137 + i * 3) >= 6,
                left: x > 2.,
                right: x < -2.,
                drift: (88..94).contains(&(t % 307)),
                ..Default::default()
            };
            let mut edges = next.edges(prior[i], &mut storage).to_vec();
            if t % 101 == 0 {
                edges.extend([true, false].map(|down| InputEdge {
                    action: action::BOOST,
                    down,
                }));
            }
            prior[i] = next;
            batch.push(StepInput::from_edges(
                roster.race(),
                entry.participant,
                tick as u64,
                tick as u64,
                next,
                &edges,
            )?);
        }
        pilot.advance(&batch)?;
        batches.push(batch);
    }
    Ok(batches)
}

fn stats(values: &mut [u128]) -> [f64; 4] {
    values.sort_unstable();
    [50, 95, 99, 100]
        .map(|percent| values[(values.len() * percent).div_ceil(100) - 1] as f64 / 1000.)
}

// Each run consumes the same first batch. Keep the checkpoint local to
// this roster and seed, and start external input playback at step one.
fn replay_three(
    mut grid: WorldSession,
    first: &[StepInput],
    mut replay: impl FnMut(usize, &mut WorldSession) -> Result<(), String>,
) -> Result<(), String> {
    grid.advance(first)?;
    let start = grid.checkpoint()?;
    for run in 1..=3 {
        if run > 1 {
            grid.restore(&start)?;
        }
        replay(run, &mut grid)?;
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let data =
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("Set OPENKART_TEST_P3563_DATA")?;
    let items = std::env::args_os().skip(1).any(|arg| arg == "--items");
    let track = if items { "village_I01" } else { "village_R01" };
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        track,
        KART,
        "bazzi",
        RaceOptions::new(5),
        Region::Cn,
    )?;
    println!("track={track} kart={KART} rider=bazzi warm={WARM} measured={STEPS} units=us order=p50,p95,p99,max");
    for cars in [1u8, 2, 8] {
        let roster = Roster::new(
            RaceId(u64::from(cars)),
            (0..cars)
                .map(|slot| Entry {
                    participant: ParticipantId(slot.into()),
                    vehicle: VehicleId(slot.into()),
                    slot,
                })
                .collect(),
        )?;
        let batches = script(&mut prepared, &roster)?;
        let mut expected = None;
        let mut grid = prepared.world_session(roster, POLICY, None)?;
        if items {
            grid.enable_items(42, vec![])?;
        }
        replay_three(grid, &batches[0], |run, grid| {
            let mut physics = Vec::with_capacity(STEPS);
            let mut total = Vec::with_capacity(STEPS);
            let mut moving = vec![0usize; cars as usize];
            let mut digest = vec![0u64; cars as usize];
            let mut active = 0;
            for batch in &batches[1..WARM] {
                grid.advance(batch)?;
            }
            for batch in &batches[WARM..] {
                let start = Instant::now();
                let frames = grid.advance(batch)?;
                total.push(start.elapsed().as_nanos());
                for (i, frame) in frames.iter().enumerate() {
                    if frame.phase == 2 && frame.finish_ms.is_none() {
                        active += 1;
                    }
                    if frame.speed_kmh > 1. {
                        moving[i] += 1;
                    }
                    for v in frame.position.into_iter().chain(frame.velocity) {
                        digest[i] = digest[i].rotate_left(7) ^ v.to_bits();
                    }
                }
                physics.push(grid.physics_time().as_nanos());
            }
            assert_eq!(grid.steps() as usize, WARM + STEPS);
            assert_eq!(active, STEPS * cars as usize);
            assert!(moving.iter().all(|&count| count > 0));
            for (i, hash) in digest.iter().enumerate() {
                assert!(!digest[..i].contains(hash));
            }
            assert_eq!(expected.get_or_insert_with(|| digest.clone()), &digest);
            let over = total.iter().filter(|&&ns| ns > 16_000_000).count();
            let p = stats(&mut physics);
            let t = stats(&mut total);
            println!("cars={cars} run={run} commits={} active={active} physics={p:.3?} whole={t:.3?} over16ms={over} moving={moving:?} digest={digest:x?}",grid.steps());
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn repeated_item_branches_match_fresh_worlds() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let roster = Roster::new(
        RaceId(42),
        (0..8)
            .map(|slot| Entry {
                participant: ParticipantId(slot.into()),
                vehicle: VehicleId(slot.into()),
                slot,
            })
            .collect(),
    )?;
    for track in ["village_I01", "abyss_I01"] {
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            track,
            KART,
            "bazzi",
            RaceOptions::new(1),
            Region::Cn,
        )?;
        let mut fresh = || -> Result<_, String> {
            let mut world = prepared.world_session(roster.clone(), POLICY, None)?;
            world.enable_items(42, vec![])?;
            Ok(world)
        };
        replay_three(fresh()?, &[], |run, grid| {
            let left = run != 2;
            let mut reference = fresh()?;
            reference.advance(&[])?;
            let mut previous = Action::default();
            for tick in 1..400 {
                let action = Action {
                    forward: true,
                    left: left && tick > 250,
                    ..Default::default()
                };
                let mut buffer = [InputEdge::default(); 8];
                let edges = action.edges(previous, &mut buffer);
                previous = action;
                let inputs = roster
                    .entries()
                    .iter()
                    .map(|entry| {
                        StepInput::from_edges(
                            roster.race(),
                            entry.participant,
                            tick,
                            tick,
                            action,
                            edges,
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                assert_eq!(grid.advance(&inputs)?, reference.advance(&inputs)?);
                assert_eq!(grid.items(), reference.items());
            }
            Ok(())
        })?;
    }
    Ok(())
}

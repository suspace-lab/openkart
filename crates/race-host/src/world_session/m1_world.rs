use super::*;
use crate::{
    action,
    host::inputs::{Entry, RaceId, VehicleId},
    session::{Action, Observation, DISTANCES},
    InputEdge, RaceOptions, Region, TICK_MS,
};

pub(super) const POLICY: Policy = Policy {
    ahead: 2,
    hold_steps: 1,
};
pub(super) const RACE: RaceId = RaceId(42);
pub(super) fn roster(count: u8) -> Roster {
    Roster::new(
        RACE,
        (0..count)
            .rev()
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(slot as u64 + 1),
                vehicle: VehicleId(20 - slot as u64),
            })
            .collect(),
    )
    .unwrap()
}

pub(super) fn load(track: &str) -> Result<PreparedRace, String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    PreparedRace::load(
        data.as_ref(),
        track,
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )
}

// A stationary or co-moving overlap does not create a P3563 impact.
// Put the second kart alongside the first and moving toward it.
pub(super) fn closing_pair(w: &mut WorldSession) -> Result<(), String> {
    let a = w.grid.frames()[0];
    w.grid.contact_fixture(
        1,
        std::array::from_fn(|i| a.position[i] + a.right[i]),
        std::array::from_fn(|i| a.velocity[i] - 10. * a.right[i]),
    )?;
    Ok(())
}

pub(super) fn script(tick: u64, count: u8) -> Vec<StepInput> {
    let buttons = |t: u64, i: u8| Action {
        forward: t > i as u64 * 5,
        left: t > 220 && i % 2 == 0,
        right: t > 220 && i % 2 == 1,
        drift: t > 240 && i % 3 == 0,
        ..Default::default()
    };
    (0..count)
        .map(|i| {
            let mut storage = [InputEdge::default(); 8];
            let next = buttons(tick, i);
            let mut edges = next
                .edges(buttons(tick.saturating_sub(1), i), &mut storage)
                .to_vec();
            if tick == 205 {
                edges.extend([true, false].map(|down| InputEdge {
                    action: action::BOOST,
                    down,
                }));
            }
            StepInput::from_edges(RACE, ParticipantId(i as u64 + 1), tick, tick, next, &edges)
                .unwrap()
        })
        .collect()
}

#[test]
fn atomic_batch_rejection_preserves_every_sequence() -> Result<(), String> {
    let mut queue = InputQueue::new(roster(8), POLICY);
    let mut inputs = script(0, 8);
    inputs[7].held = 1;
    assert!(queue.submit_batch(&inputs).is_err());
    inputs[7].held = 0;
    inputs.reverse();
    queue.submit_batch(&inputs)?;
    let batch = queue.freeze()?;
    assert_eq!(batch[0].participant, ParticipantId(1));
    assert_eq!(batch[7].participant, ParticipantId(8));
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn static_grid_matches_solo_and_permutation_with_isolated_reset() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut solo = prepared.rollout()?;
    let mut one = prepared.world_session(roster(1), POLICY, None)?;
    let mut two = prepared.world_session(roster(2), POLICY, None)?;
    let mut eight = prepared.world_session(roster(8), POLICY, Some("fixture".into()))?;
    let mut reversed = prepared.world_session(roster(8), POLICY, None)?;
    let mut invalid = script(0, 8);
    invalid[7].race = RaceId(7);
    assert!(eight.advance(&invalid).is_err());
    assert_eq!(eight.steps(), 0);
    let generation = eight.generation();
    for tick in 0..600 {
        let mut inputs = script(tick, 8);
        if tick == 275 {
            assert!(eight.request_reset(ParticipantId(8))?);
            assert!(reversed.request_reset(ParticipantId(8))?);
            assert_eq!(eight.steps(), tick as u32);
            assert_eq!(eight.generation(), generation);
        }
        let edges: Vec<_> = inputs[0]
            .frame()
            .edges
            .iter()
            .map(|edge| InputEdge {
                action: edge.action as u32,
                down: edge.down != 0.,
            })
            .collect();
        let reference = *solo.advance(tick as f64 * TICK_MS as f64, &edges)?;
        let individual = one.advance(&inputs[..1])?[0];
        assert_eq!(reference, individual, "solo at tick {tick}");
        let pair = two.advance(&inputs[..2])?;
        let normal = eight.advance(&inputs)?;
        inputs.reverse();
        let other = reversed.advance(&inputs)?;
        assert_eq!(normal, other, "permutation at tick {tick}");
        assert_eq!(pair[0], reference, "primary at tick {tick}");
        assert_eq!(pair, &normal[..2], "reset isolation at tick {tick}");
        if tick == 255 {
            for (index, frame) in normal.iter().enumerate() {
                assert!(normal[..index]
                    .iter()
                    .all(|other| other.position != frame.position));
            }
            assert_ne!(normal[0].velocity, normal[1].velocity);
        }
    }
    assert_eq!(eight.steps(), 600);
    let records = eight.log().unwrap().1;
    assert_eq!(records.len(), 601);
    assert!(matches!(
        &records[275],
        WorldRecord::Reset {
            step: 275,
            accepted: true,
            ..
        }
    ));
    assert!(matches!(&records[276], WorldRecord::Step(batch) if batch.len()==8));
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn retry_only_delivers_and_kernel_failure_is_terminal() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut grid = prepared.world_session(roster(2), POLICY, Some("fixture".into()))?;
    assert!(grid
        .advance_with(&script(0, 2), |_| Err("failed sink".into()))
        .is_err());
    assert!(grid.advance(&script(1, 2)).is_err());
    grid.retry_delivery(|frames| {
        assert_eq!(frames.len(), 2);
        Ok(())
    })?;
    assert_eq!(grid.steps(), 1);
    assert_eq!(grid.log().unwrap().1.len(), 1);
    let committed = grid.grid.frames().to_vec();
    grid.grid.retire_last_fixture_car();
    assert!(grid.advance(&script(1, 2)).unwrap_err().contains("Stale"));
    assert_eq!(grid.steps(), 1);
    assert_eq!(grid.log().unwrap().1.len(), 1);
    assert_eq!(grid.grid.frames(), committed);
    assert!(grid.advance(&script(1, 2)).unwrap_err().contains("Rebuild"));
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn m4a_obstacle_grid() -> Result<(), String> {
    let mut prepared = load("abyss_I01")?;
    for n in [2, 8] {
        let mut world = prepared.world_session(roster(n), POLICY, None)?;
        assert_eq!(world.grid.course_fixture()[3], n as usize);
        for tick in 0..320 {
            world.advance(&script(tick, n))?;
        }
        assert_eq!(world.grid.samples, [320; 3]);
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn first_finish_does_not_stop_another_driver() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut pilot = prepared.session()?;
    let mut native = prepared.native_race(roster(2), POLICY)?;
    let mut pair = prepared.world_session(roster(2), POLICY, None)?;
    let mut previous = Action::default();
    let mut storage = [InputEdge::default(); 8];
    let mut finished = None;
    for tick in 0..12000u64 {
        let points = pilot
            .engine
            .sample_ahead(pilot.session, DISTANCES)
            .map_err(|e| e.to_string())?;
        let obs = Observation::project(&pilot.last.driving_frame(false, 0), points);
        let x = obs.ahead[1]
            .or(obs.ahead[0])
            .or(obs.ahead[2])
            .unwrap_or_default()[0];
        let next = Action {
            forward: tick > 0,
            left: x > 2.,
            right: x < -2.,
            ..Default::default()
        };
        let edges = next.edges(previous, &mut storage);
        let input = StepInput::from_edges(RACE, ParticipantId(1), tick, tick, next, edges)?;
        let reference = pilot.advance(tick as f64 * TICK_MS as f64, edges)?;
        native.advance_batch(std::slice::from_ref(&input))?;
        let frames = pair.advance(&[input])?;
        assert_eq!(native.driver_frames()?, frames);
        assert!(!classify(frames, &mut [false; 8], false));
        assert_eq!(
            frames[0].position.map(f64::to_bits),
            reference.position.map(f64::to_bits)
        );
        assert_eq!(frames[0].finish_ms.is_some(), reference.finished);
        previous = next;
        if reference.finished {
            let start = *finished.get_or_insert(frames[1].elapsed_ms);
            assert_eq!(frames[1].phase, 2);
            if frames[1].elapsed_ms - start >= 3500. {
                assert_eq!(frames[0].phase, 4);
                assert_eq!(pair.finishers().len(), 1);
                let winner = pair.finishers()[0];
                assert_eq!(winner.rank, Some(1));
                assert_eq!(winner.slot, 0);
                assert!(winner.pass.finish);
                assert!(
                    winner.pass.time_ms() >= winner.pass.t0
                        && winner.pass.time_ms() <= winner.pass.t1
                );
                assert!(!pair.all_finished());
                return pilot.try_end();
            }
        }
    }
    Err("Expected a completed lap".into())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn m1_course_moving_road_once_per_grid_and_timed_solo_parity() -> Result<(), String> {
    use crate::host::TimedInputEdge;
    let mut prepared = load("desert_I01")?;
    let mut solo = prepared.session()?;
    let mut one = prepared.world_session(roster(1), POLICY, None)?;
    let mut pair = prepared.world_session(roster(2), POLICY, None)?;
    let mut eight = prepared.world_session(roster(8), POLICY, None)?;
    for step in 0..320 {
        let now = step as f64 * TICK_MS as f64;
        let mut packet = vec![now, 0., 0., f64::NEG_INFINITY];
        let mut edges = vec![];
        let mut edge = |action, down, at| {
            packet.extend([action as f64, if down { 1. } else { 0. }, at]);
            edges.push(TimedInputEdge {
                action,
                down,
                event_at_ms: at,
            });
        };
        if step == 1 {
            edge(action::FORWARD, true, now);
        }
        if step > 196 && step % 3 == 0 {
            edge(action::LEFT, true, now - 12.);
            edge(action::LEFT, false, now - 3.);
        }
        let held = Action {
            forward: step >= 1,
            ..Default::default()
        }
        .mask();
        let mut inputs = script(step, 8);
        inputs[0] = StepInput::decode(RACE, ParticipantId(1), step, step, held, &packet)?;
        let reference = solo.advance_timed(now, &edges)?;
        let single = one.advance(&inputs[..1])?[0];
        assert_eq!(
            single.position.map(f64::to_bits),
            reference.position.map(f64::to_bits)
        );
        assert_eq!(
            single.velocity.map(f64::to_bits),
            reference.velocity.map(f64::to_bits)
        );
        let two = pair.advance(&inputs[..2])?;
        inputs.reverse();
        assert_eq!(two, &eight.advance(&inputs)?[..2]);
        for (world, n) in [(&mut pair, 2usize), (&mut eight, 8)] {
            let pairs = world.grid.pairs().collect::<Vec<_>>();
            assert_eq!(pairs.len(), n * (n - 1) / 2);
            assert!(pairs.iter().all(|(i, j, d)| i < j && *d != [0.; 3]));
            assert!(pairs
                .windows(2)
                .all(|p| (p[0].0, p[0].1) < (p[1].0, p[1].1)));
            world.observe(ParticipantId(n as u64))?;
            let tick = step as u32;
            assert!(world.grid.observed_samples[..n]
                .iter()
                .all(|s| *s == [tick + 1, tick + 1, tick]));
            assert_eq!(world.grid.samples, [step as u32 + 1; 3]);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn m1_course_event_publication_and_delivery_retry() -> Result<(), String> {
    let mut prepared = load("castle_I01")?;
    for n in [2, 8] {
        let mut world = prepared.world_session(roster(n), POLICY, None)?;
        world.grid.seed_event_fixture()?;
        let mut expired = vec![];
        for tick in 0..340 {
            assert!(world
                .advance_with(&script(tick, n), |_| Err("redraw".into()))
                .is_err());
            world.retry_delivery(|_| Ok(()))?;
            assert_eq!(world.grid.samples, [tick as u32 + 1; 3]);
            expired.extend_from_slice(world.expired_events());
        }
        assert_eq!(expired, vec![0]);
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn m1_finish_timed_segments_and_reversed_delivery_agree_through_settlement() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut entries = roster(2).entries().to_vec();
    entries[1].slot = 3;
    let roster = Roster::new(RACE, entries)?;
    let mut normal = prepared.world_session(roster.clone(), POLICY, None)?;
    let mut native = prepared.native_race(roster.clone(), POLICY)?;
    let mut replay = prepared.world_session(roster, POLICY, None)?;
    let mut previous = [Action::default(); 2];
    let mut storage = [InputEdge::default(); 8];
    let mut hits = 0;
    for tick in 0..12000 {
        let mut batch = Vec::new();
        let now = tick as f64 * TICK_MS as f64;
        for (i, prior) in previous.iter_mut().enumerate() {
            let participant = ParticipantId(i as u64 + 1);
            let x = if tick == 0 {
                0.
            } else {
                let obs = normal.observe(participant)?;
                obs.ahead[1]
                    .or(obs.ahead[0])
                    .or(obs.ahead[2])
                    .unwrap_or_default()[0]
            };
            let action = Action {
                forward: tick > 0,
                left: x > 2.,
                right: x < -2.,
                ..Default::default()
            };
            let mut packet = vec![now, 0., 0., f64::NEG_INFINITY];
            for edge in action.edges(*prior, &mut storage) {
                packet.extend([
                    edge.action as f64,
                    edge.down as u8 as f64,
                    (now - 16.).max(0.),
                ]);
            }
            if tick > 0 {
                let key = action::SWAP_SLOT as f64;
                packet.extend([key, 1., now - 10., key, 0., now - 4.]);
            }
            *prior = action;
            batch.push(StepInput::decode(
                RACE,
                participant,
                tick,
                tick,
                action.mask(),
                &packet,
            )?);
        }
        normal.advance(&batch)?;
        batch.reverse();
        replay.advance(&batch)?;
        native.advance_batch(&batch)?;
        let frames = native.driver_frames()?;
        assert_eq!(frames, normal.grid.frames(), "step {tick}");
        assert_eq!(
            classify(&frames, &mut [false; 8], false),
            normal.all_finished()
        );
        let ranks = native
            .engine
            .race_driver_ranks(native.session, native.race)
            .map_err(|e| e.to_string())?;
        let expected = [0, 3].map(|slot| {
            normal
                .finishers()
                .iter()
                .find(|e| e.slot == slot)
                .and_then(|e| e.rank)
        });
        assert_eq!(ranks, expected);
        assert_eq!(normal.gate_events(), replay.gate_events());
        assert_eq!(normal.finishers(), replay.finishers());
        for event in normal.gate_events() {
            assert_eq!(event.step as u64, tick);
            assert!(matches!(event.slot, 0 | 3));
            assert!((0.0..=6.).contains(&(event.pass.t1 - event.pass.t0)));
            hits += 1;
        }
        if normal.all_finished() {
            assert!(hits > 2);
            assert_eq!(normal.finishers().len(), 2);
            assert_eq!(normal.finishers()[1].rank, Some(2));
            assert_ne!(normal.finishers()[0].slot, normal.finishers()[1].slot);
            return Ok(());
        }
    }
    Err(format!(
        "Missing finish after {hits} gates: {:?}",
        normal.finishers()
    ))
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn native_frame_advances_the_whole_field() -> Result<(), String> {
    for (track, count) in [("village_R01", 1), ("village_R01", 2), ("desert_I01", 8)] {
        let mut p = load(track)?;
        let mut native = p.native_race(roster(count), POLICY)?;
        let mut authority = p.world_session(roster(count), POLICY, None)?;
        let mut bad = script(0, count);
        bad[0].race = RaceId(100);
        assert!(native.advance_batch(&bad).is_err());
        for tick in 0..320 {
            let mut batch = script(tick, count);
            let expected = authority.advance(&batch)?;
            batch.reverse();
            let obs = native.advance_batch(&batch)?;
            assert_eq!(obs.revision.simulation, tick as u32 + 1);
            assert_eq!(obs.position, expected[0].position);
            assert_eq!(native.driver_frames()?, expected, "{track}, tick {tick}");
        }
        native.restart(0.)?;
        let mut fresh = p.world_session(roster(count), POLICY, None)?;
        for tick in 0..20 {
            let batch = script(tick, count);
            native.advance_batch(&batch)?;
            assert_eq!(
                native.driver_frames()?,
                fresh.advance(&batch)?,
                "restart {track} tick {tick}"
            );
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires a local pack and isolated record storage"]
fn local_keyboard_and_pause_share_the_field() -> Result<(), String> {
    use crate::{session::live::DrivingInput, ControlBindings, KeyCode};
    let mut prepared = load("village_R01")?;
    let (mut session, extra) = prepared.start_roster(&roster(2))?;
    session
        .engine
        .race_attach_drivers(
            session.session,
            session.race,
            &[extra[0].1],
            &[0, 1],
            session.step_track_scene && session.track_scene_nodes > 0,
        )
        .map_err(|e| e.to_string())?;
    let mut controls = ControlBindings::default();
    controls.accelerate = [KeyCode::Numpad8].into();
    session.local_drivers.push(DrivingInput::new(controls));
    session.advance(0., &[])?;
    let start = session.driver_frames()?;
    session.local_drivers[0].press(KeyCode::Numpad8, false, 16.);
    for tick in 1..=350 {
        session.advance(tick as f64 * 16., &[])?;
    }
    let racing = session.driver_frames()?;
    assert_eq!(racing[0].phase, 2);
    let distance = |i: usize| {
        (0..3)
            .map(|j| (racing[i].position[j] - start[i].position[j]).abs())
            .sum::<f64>()
    };
    assert!(distance(1) > distance(0) + 1.);
    session.toggle_menu_pause(5600.)?;
    session.local_drivers[0].clear();
    session.advance(5650., &[])?;
    let paused = session.driver_frames()?;
    for i in 0..2 {
        assert_eq!(paused[i].phase, 5);
        assert_eq!(paused[i].position, racing[i].position);
    }
    session.toggle_menu_pause(5650.)?;
    session.advance(5666., &[])?;
    assert!(session.driver_frames()?.iter().all(|f| f.phase == 2));
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires a local pack and isolated record storage"]
fn local_contact_impulses_both_drivers_without_repositioning_after_restart() -> Result<(), String> {
    use crate::{session::live::DrivingInput, ControlBindings};
    let encounter = |enabled: bool| -> Result<_, String> {
        let mut prepared = load("village_R01")?;
        let (mut session, extra) = prepared.start_roster(&roster(2))?;
        let (s, r) = (session.session, session.race);
        if enabled {
            prepared.0.add_local_driver(ControlBindings::default())?;
        }
        prepared.0.attach_desktop_drivers(
            &mut session.engine,
            s,
            r,
            &extra,
            session.step_track_scene && session.track_scene_nodes > 0,
        )?;
        session
            .local_drivers
            .push(DrivingInput::new(ControlBindings::default()));
        let mut hits = Vec::new();
        for side in [false, true] {
            if side {
                session.restart(0.)?;
            }
            for tick in 0..210 {
                session.advance(tick as f64 * 16., &[])?;
            }
            let f = session.driver_frames()?[0];
            assert_eq!(f.phase, 2);
            let axis = if side { f.right } else { f.forward };
            let gap = if side { 1. } else { 2.1 };
            let speeds = if side { [7., -2.] } else { [10., -10.] };
            for (i, speed) in speeds.into_iter().enumerate() {
                let position = std::array::from_fn(|k| f.position[k] + axis[k] * gap * i as f64);
                let along = if side { [18., 12.][i] } else { 0. };
                let velocity = std::array::from_fn(|k| axis[k] * speed + f.forward[k] * along);
                session
                    .engine
                    .race_contact_fixture(s, r, i, position, velocity)
                    .map_err(|e| e.to_string())?;
            }
            session.advance(210. * 16., &[])?;
            hits.push(session.driver_frames()?);
        }
        Ok(hits)
    };
    let ghost = encounter(false)?;
    let solid = encounter(true)?;
    for (hit, pass) in solid.iter().zip(&ghost) {
        for i in 0..2 {
            assert_ne!(hit[i].velocity, pass[i].velocity);
            assert_eq!(hit[i].position, pass[i].position);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn grid_item_motion_escape_and_rewind() -> Result<(), String> {
    use crate::item_media::RaceItems;
    let track = "village_R01";
    let mut prepared = load(track)?;
    let mut world = prepared.world_session(roster(4), POLICY, None)?;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), Region::Cn)?;
    let field = RaceItems::field(&mut client, track, "dragonSaberX", 4, &[[1e5; 3]], false)?;
    let mut bank = field.motion;
    bank.install(&mut world.grid)?;

    // A release in the same tick still counts as one tap. The last water fly
    // serves as a control: holding a direction must never count as more taps.
    let input = |tick: u64, taps: bool| -> Result<Vec<StepInput>, String> {
        let mut batch = vec![];
        for id in 1..=4 {
            let mut edges = vec![];
            if id == 4 && tick == 221 {
                edges.push(InputEdge {
                    action: action::LEFT,
                    down: true,
                });
            }
            if taps && (id == 1 || id == 2) && tick > 220 && tick <= if id == 1 { 227 } else { 231 }
            {
                edges.extend([true, false].map(|down| InputEdge {
                    action: if tick % 2 == 1 {
                        action::LEFT
                    } else {
                        action::RIGHT
                    },
                    down,
                }));
            }
            batch.push(StepInput::from_edges(
                RACE,
                ParticipantId(id),
                tick,
                tick,
                Action {
                    left: id == 4 && tick >= 221,
                    ..Action::default()
                },
                &edges,
            )?);
        }
        Ok(batch)
    };
    let step = |grid: &mut StaticGrid, tick: u64, taps: bool| -> Result<[bool; 8], String> {
        let batch = input(tick, taps)?;
        let mut held = [false; 8];
        grid.advance_item_interactions(
            batch.iter().map(StepInput::frame),
            [true; 8],
            |frames, active, _, stunned| {
                held = stunned;
                if tick != 220 {
                    return vec![];
                }
                assert_eq!(&active[..4], &[true; 4]);
                [
                    (items::Item::WaterFly, 1000),
                    (items::Item::WaterBomb, 2000),
                    (items::Item::Rocket, 1500),
                    (items::Item::WaterFly, 1000),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (item, life))| {
                    (i, bank.command(item, "hit", frames[i].time_ms as u32, life))
                })
                .collect()
            },
        )?;
        Ok(held)
    };
    for tick in 0..220 {
        step(&mut world.grid, tick, true)?;
    }
    let ground = world.grid.frames().to_vec();
    for tick in 220..=224 {
        step(&mut world.grid, tick, true)?;
    }
    let checkpoint = world.grid.checkpoint()?;
    let mut expected = vec![];
    for tick in 225..=410 {
        let held = step(&mut world.grid, tick, true)?;
        let frames = world.grid.frames();
        if tick == 250 {
            assert_eq!(&held[..4], &[true; 4]);
            for (i, f) in frames.iter().enumerate() {
                assert!(
                    f.position[1] - ground[i].position[1] > if i == 2 { 5. } else { 1. },
                    "kart {i} did not rise: {:?} to {:?}",
                    ground[i].position,
                    f.position
                );
                assert!(f.rider.unwrap().affect.is_some());
                assert!(!f.wheel_contact);
            }
        }
        if tick == 255 {
            assert_eq!(&held[..4], &[false, true, true, true]);
        }
        if tick == 285 {
            assert_eq!(&held[..4], &[false, false, true, false]);
        }
        if tick == 410 {
            assert_eq!(&held[..4], &[false; 4]);
            for f in frames {
                assert!(f.wheel_contact && f.rider.unwrap().affect.is_none());
            }
        }
        expected.push(frames.to_vec());
    }
    world.grid.restore(&checkpoint)?;
    for (tick, reference) in (225..=410).zip(expected) {
        step(&mut world.grid, tick, true)?;
        assert_eq!(world.grid.frames(), reference, "rewind at {tick}");
    }
    world.grid.restore(&checkpoint)?;
    for tick in 225..=255 {
        let held = step(&mut world.grid, tick, false)?;
        if tick == 255 {
            assert_eq!(&held[..4], &[true; 4]);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn shared_grid_pet_blocks_devil_for_each_recipient() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (pet, expected) in [(None, "hit"), (Some(87), "escape"), (Some(110), "hit")] {
        let mut prepared = PreparedRace::load_with_equipment(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            RaceOptions::new(1),
            Region::Cn,
            pet.map(|id| crate::RaceEquipmentSelection {
                pet_id: Some(crate::EquipmentItem::Id(id)),
                ..Default::default()
            }),
        )?;
        let mut world = prepared.world_session(roster(3), POLICY, None)?;
        world.enable_items(42, vec![[1e5; 3]])?;
        for tick in 0..=270 {
            if tick == 205 {
                world.items.as_mut().unwrap().cars[0].slot = Some(items::Item::Devil);
            }
            world.advance(&script(tick, 3))?;
        }
        let view = world.items().unwrap().presentation();
        for target in [1, 2] {
            assert!(
                view.active.iter().any(|row| row.item == items::Item::Devil
                    && row.target == target
                    && row.phase == expected),
                "pet {pet:?}, target {target}, expected {expected}, got {:?}",
                view.active
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn shared_grid_equipment_uses_the_selected_rider_for_every_slot() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut prepared = PreparedRace::load_with_equipment(
        data.as_ref(),
        "village_R01",
        "dragonSaberX",
        "brodi",
        RaceOptions::new(1),
        Region::Cn,
        Some(crate::RaceEquipmentSelection {
            goggle_id: Some(crate::EquipmentItem::Id(251)),
            head_band_id: Some(crate::EquipmentItem::Id(55)),
            balloon_id: Some(crate::EquipmentItem::Id(1)),
            ..Default::default()
        }),
    )?;
    let mut world = prepared.world_session(roster(3), POLICY, None)?;
    world.enable_items(42, vec![[1e5; 3]])?;
    let bank = &world.item_field.as_ref().unwrap().bank;
    let gear = serde_json::to_value(&bank.gear).unwrap();
    for i in 0..3 {
        assert_eq!(gear[i]["headband"], 100);
        let lens = bank.gear[i].goggles.unwrap();
        assert_eq!((lens.trans, lens.cloud_time), (0.7, 0.35));
        assert_eq!(gear[i]["lucci_mine"], 100);
        assert_eq!(gear[i]["lucci_force_zone"], 100);
    }
    // Catch a disagreement even when both rigs have identical physics and
    // neither has yet enabled the item field.
    let limits = authority::Limits {
        loading_steps: 100,
        first_finish_steps: None,
        grace_steps: 50,
        finish_steps: 250,
    };
    let mut dressed = prepared.authority(roster(3), POLICY, limits)?;
    let decorations = &mut prepared
        .0
        .legacy_mut()
        .unwrap()
        .visuals
        .as_mut()
        .unwrap()
        .decorations;
    assert!(!decorations.is_empty());
    decorations.clear();
    let mut no_models = prepared.authority(roster(3), POLICY, limits)?;
    assert_eq!(dressed.manifest(), no_models.manifest());
    assert_eq!(bank.balloon.map(|(p, _)| p), Some(80));
    let mut without_headband = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "dragonSaberX",
        "brodi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let stock = without_headband.authority(roster(3), POLICY, limits)?;
    assert_eq!(dressed.manifest().vehicle, stock.manifest().vehicle);
    assert_ne!(dressed.manifest().rules, stock.manifest().rules);
    assert!(stock.manifest().validate(dressed.manifest()).is_err());
    for race in [&mut dressed, &mut no_models] {
        race.enable_items(42, vec![[1e5; 3]])?;
    }
    assert_eq!(dressed.manifest(), no_models.manifest());
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn item_parameters_drive_story_and_grid_boosts() -> Result<(), String> {
    use crate::{host::session::ItemParameters, item_media::RaceItems, story::items::Stats};
    use items::Item;
    let mut prepared = load("village_R01")?;
    let parameters = ItemParameters::new(3., 640., 960.)?;
    for (item, duration) in [(Item::Booster, 640), (Item::AnimalBooster, 960)] {
        let mut native = prepared.session()?;
        let mut grid = prepared.world_session(roster(1), POLICY, None)?;
        let source = grid.item_source.as_mut().unwrap();
        assert_eq!(native.item_parameters?, source.parameters?);
        let mut client = crate::assets::Client::open_with_region(&source.path, source.region)?;
        let story = RaceItems::field_for_kart(
            &mut client,
            &source.track,
            source.kart.unwrap(),
            1,
            &[[1e5; 3]],
            false,
            crate::item_media::Purpose::Story,
        )?;
        let mut story = crate::story::items::StoryItems::new(story);
        source.parameters = Ok(parameters);
        native.item_parameters = Ok(parameters);
        native.story_items_active = true;
        grid.enable_items(23, vec![[1e5; 3]])?;
        assert_eq!(grid.item_field.as_ref().unwrap().parameters[0], parameters);
        let mut stats = Stats::default();
        let mut active_ms = 0u32;
        for tick in 0..=285 {
            let mut edges = Vec::new();
            if tick == 200 {
                edges.push(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
            }
            if tick == 205 {
                grid.items.as_mut().unwrap().cars[0].slot = Some(item);
                story.game.cars[0].slot = Some(item);
                edges.extend([true, false].map(|down| InputEdge {
                    action: action::BOOST,
                    down,
                }));
            }
            let input = StepInput::from_edges(
                RACE,
                ParticipantId(1),
                tick,
                tick,
                Action {
                    forward: tick >= 200,
                    ..Default::default()
                },
                &edges,
            )?;
            let f = grid.advance(&[input])?[0];
            native.advance(tick as f64 * TICK_MS as f64, &edges)?;
            if tick >= 205 {
                story.step(&mut native, 0, &[], true, &mut stats)?;
                assert_eq!(story.bank.media.view.capacity[0], 3);
                assert_eq!(grid.items().unwrap().presentation().capacity[0], 3);
                assert_eq!(native.last.velocity, f.velocity, "{item:?} tick {tick}");
                if tick > 205 {
                    assert_eq!(native.last.booster_state, f.booster_state, "tick {tick}");
                    if f.booster_state == 3 {
                        active_ms += TICK_MS;
                    }
                }
                if tick == 215 {
                    assert!(
                        f.velocity.iter().any(|v| v.abs() > 1.),
                        "{item:?} state={} v={:?} used={}",
                        f.booster_state,
                        f.velocity,
                        stats.used
                    );
                }
            }
        }
        assert_eq!(stats.used, 1);
        assert!(
            active_ms.abs_diff(duration) <= TICK_MS,
            "{item:?}: {active_ms} ms"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn grid_overtake_samples_both_destinations_after_motion() -> Result<(), String> {
    use items::Item;
    let mut prepared = load("village_R01")?;
    let mut reference = prepared.world_session(roster(2), POLICY, None)?;
    let mut world = prepared.world_session(roster(2), POLICY, None)?;
    world.enable_items(19, vec![[1e5; 3]])?;
    for _ in 0..200 {
        reference.advance(&[])?;
        world.advance(&[])?;
    }
    let leader = |frames: &[RolloutFrame]| {
        usize::from(frames[1].continuous_distance > frames[0].continuous_distance)
    };
    let first = leader(reference.grid.frames());
    let passing = 1 - first;
    for tick in 200..360 {
        let input = |i: usize, cast: bool| {
            let mut edges = vec![];
            if i == passing && tick == 200 {
                edges.push(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
            }
            if cast {
                edges.extend([true, false].map(|down| InputEdge {
                    action: action::BOOST,
                    down,
                }));
            }
            StepInput::from_edges(
                RACE,
                ParticipantId(i as u64 + 1),
                tick,
                tick,
                Action {
                    forward: i == passing,
                    ..Default::default()
                },
                &edges,
            )
        };
        let overtaking =
            leader(reference.advance(&[input(0, false)?, input(1, false)?])?) == passing;
        if overtaking {
            let state = world.items.as_mut().unwrap();
            state.cars[first].slot = Some(Item::Barricade);
            state.cars[passing].slot = Some(Item::WaterBomb);
        }
        world.advance(&[input(0, overtaking)?, input(1, overtaking)?])?;
        if overtaking {
            let expected = reference.grid.sample_ahead(passing, [70., 200.])?;
            let casts = &world.items().unwrap().casts;
            assert_eq!(casts.len(), 2);
            assert_eq!(Some(casts[first].from), expected[0]);
            assert_eq!(Some(casts[passing].from), expected[1]);
            return Ok(());
        }
    }
    Err("fixture did not produce a pass".into())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn item_start_boost_in_story_and_direct() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = crate::RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let kart = "888Item9";
    let mut mission = pack.story_mission("Castle_Episode1:5")?;
    pack.prepare_story_kart(&mut mission, kart)?;
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        &mission.track,
        kart,
        "bazzi",
        RaceOptions::new(mission.laps),
        Region::Cn,
    )?;
    let mut speed_grid = prepared.world_session(roster(1), POLICY, None)?;
    let mut item_grid = prepared.world_session(roster(1), POLICY, None)?;
    item_grid.enable_items(1, vec![[1e5; 3]])?;
    prepared.0.attach_story(mission)?;
    let mut story_item = prepared.session()?;
    prepared.0.story.as_mut().unwrap().items = None;
    let mut story_speed = prepared.session()?;
    eprintln!("item start {:?}", story_item.item_start);
    assert_eq!(story_item.item_start.duration_ms, 1450.);
    let mut exits = [0; 4];
    let mut early = [0.; 4];
    let mut start = None;
    for tick in 0..400u64 {
        if story_speed.last.elapsed_ms > 0. && start.is_none() {
            start = Some(tick);
        }
        let edges = if start == Some(tick) {
            vec![InputEdge {
                action: action::FORWARD,
                down: true,
            }]
        } else {
            vec![]
        };
        let input = StepInput::from_edges(
            RACE,
            ParticipantId(1),
            tick,
            tick,
            Action {
                forward: start.is_some(),
                ..Default::default()
            },
            &edges,
        )?;
        let speed = speed_grid.advance(std::slice::from_ref(&input))?[0];
        let item = item_grid.advance(&[input])?[0];
        for s in [&mut story_speed, &mut story_item] {
            s.advance(tick as f64 * TICK_MS as f64, &edges)?;
        }
        if let Some(at) = start {
            for (i, (state, v)) in [
                (speed.booster_state, speed.velocity),
                (item.booster_state, item.velocity),
                (story_speed.last.booster_state, story_speed.last.velocity),
                (story_item.last.booster_state, story_item.last.velocity),
            ]
            .into_iter()
            .enumerate()
            {
                if state == 1 {
                    exits[i] = tick + 1;
                }
                if tick == at + 10 {
                    early[i] = v.into_iter().map(|x| x * x).sum::<f64>().sqrt();
                }
            }
        }
    }
    eprintln!("press {start:?}, first non-boost frames {exits:?}, speed after 10 frames {early:?}");
    assert_eq!(&exits[..2], &exits[2..]);
    assert_eq!(&early[..2], &early[2..]);
    let press = start.unwrap();
    assert_eq!(exits, [press + 62, press + 90, press + 62, press + 90]);
    assert!(early[1] > early[0]);
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn opening_items_on_first_countdown_number_survive_rewind() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "DolphintubeXUN",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let mut world = prepared.world_session(roster(3), POLICY, None)?;
    world.enable_items(42, vec![[1e5; 3]])?;
    world.advance(&script(0, 3))?;
    let before = world.checkpoint()?;
    for tick in 1..200 {
        let frame = world.advance(&script(tick, 3))?[0];
        let state = world.items().unwrap();
        if frame.countdown_step < 2 && frame.phase < 2 {
            assert!(state.cars.iter().all(|car| car.slot.is_none()));
            continue;
        }
        assert_eq!((frame.phase, frame.countdown_step), (1, 2));
        use items::Item::*;
        assert_eq!(
            state.cars.iter().map(|car| car.slot).collect::<Vec<_>>(),
            [Some(Banana), Some(Booster), Some(Cloud2)]
        );
        let given = state.clone();
        let during = world.checkpoint()?;
        world.items.as_mut().unwrap().cars[0].slot = None;
        world.advance(&script(tick + 1, 3))?;
        assert!(world.items().unwrap().cars[0].slot.is_none());
        world.restore(&during)?;
        world.advance(&script(tick + 1, 3))?;
        assert_eq!(world.items().unwrap().rng, given.rng);
        world.restore(&before)?;
        for n in 1..=tick {
            world.advance(&script(n, 3))?;
        }
        assert_eq!(world.items().unwrap(), &given);
        // The standard input script presses the use button on step 205.
        for n in tick + 1..=205 {
            world.advance(&script(n, 3))?;
        }
        let state = world.items().unwrap();
        for (owner, item) in [Banana, Booster, Cloud2].into_iter().enumerate() {
            assert!(state
                .events
                .iter()
                .any(|event| usize::from(event.owner) == owner
                    && event.item == item
                    && event.outcome == items::Outcome::Cast));
            assert!(state.cars[owner].slot.is_none());
        }
        return Ok(());
    }
    Err("missing countdown".into())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn grid_slipstream_native_restart_clears_burst_and_old_trails() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut race = prepared.native_race(roster(3), POLICY)?;
    let (session, handle) = (race.session, race.race);
    for (attempt, last) in [369, 495, 369].into_iter().enumerate() {
        if attempt != 0 {
            race.restart(0.)?;
        }
        let mut start = None;
        for t in 0..=last {
            if t == 210 {
                start = Some(race.driver_frames()?[0]);
            }
            if let Some(origin) = start {
                for i in 0..3 {
                    let gap = if i == 1 && t > 210 { 10. } else { 0. };
                    let position =
                        std::array::from_fn(|k| origin.position[k] + origin.forward[k] * gap);
                    race.engine
                        .race_contact_fixture(
                            session,
                            handle,
                            i,
                            position,
                            origin.forward.map(|x| x * 35.),
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
            let inputs = [1, 2, 3].map(|id| {
                StepInput::from_edges(RACE, ParticipantId(id), t, t, Action::default(), &[])
                    .unwrap()
            });
            race.advance_batch(&inputs)?;
            let scale = race
                .engine
                .simulation_read(
                    session,
                    1,
                    0,
                    0,
                    openkart_simulation::peer_driving::DRAFT_SCALE as u32,
                    1,
                )
                .map_err(|e| e.to_string())?[0];
            assert_eq!(
                scale,
                if (368..494).contains(&t) {
                    f64::from(1.1f32)
                } else {
                    1.
                },
                "attempt {attempt} tick {t}"
            );
            if [210, 211, 368, 369, 493, 494, 495].contains(&t) {
                let audio = race.audio_frame(1, false, false);
                assert_eq!(
                    audio.slipstream_charging,
                    (211..=368).contains(&t),
                    "tick {t}"
                );
                assert_eq!(audio.draft_active, (369..=494).contains(&t), "tick {t}");
            }
        }
    }
    // A checkpoint reset is visible before another simulation step and
    // clears only the resetting driver's feedback.
    let before = race.driver_frames()?;
    assert!(before[0].draft.hud_active && before[2].draft.hud_active);
    assert!(race.last.dashboard.draft_on);
    let time = race.last.time_ms;
    assert!(race.request_reset(time)?);
    assert_eq!(race.last.time_ms, time);
    assert!(!race.last.dashboard.draft_on);
    let after = race.driver_frames()?;
    assert!(after[0].draft.is_idle());
    assert_eq!(after[2].draft, before[2].draft);
    let audio = race.audio_frame(1, false, false);
    assert!(!audio.draft_active && !audio.slipstream_charging);
    Ok(())
}

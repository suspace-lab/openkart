use super::{m1_world::*, *};
use crate::{session::Action, InputEdge};

pub(super) fn pilot(
    world: &mut WorldSession,
    prior: &mut [Action],
    tick: u64,
) -> Result<Vec<StepInput>, String> {
    let mut batch = vec![];
    let mut storage = [InputEdge::default(); 8];
    for (i, previous) in prior.iter_mut().enumerate() {
        let participant = ParticipantId(i as u64 + 1);
        let x = if tick == 0 {
            0.
        } else {
            let obs = world.observe(participant)?;
            obs.ahead[1]
                .or(obs.ahead[0])
                .or(obs.ahead[2])
                .unwrap_or_default()[0]
        };
        let action = Action {
            forward: tick > i as u64 * 350,
            left: x > 2.,
            right: x < -2.,
            ..Default::default()
        };
        batch.push(StepInput::from_edges(
            world.roster().race(),
            participant,
            tick,
            tick,
            action,
            action.edges(*previous, &mut storage),
        )?);
        *previous = action;
    }
    Ok(batch)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn branch_countdown_racing_reset_and_first_finish() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut world = prepared.world_session(roster(2), POLICY, None)?;
    let mut checkpoints = vec![];
    let mut steps = vec![];
    let mut prior = [Action::default(); 2];
    for tick in 0..12000 {
        if tick == 420 {
            assert!(world.request_reset(ParticipantId(2))?);
        }
        let batch = pilot(&mut world, &mut prior, tick)?;
        let frames = world.advance(&batch)?.to_vec();
        let bits: Vec<_> = frames
            .iter()
            .flat_map(|f| f.position.into_iter().chain(f.velocity).map(f64::to_bits))
            .collect();
        steps.push((
            batch,
            frames,
            bits,
            world.gate_events().to_vec(),
            world.finishers().to_vec(),
        ));
        if matches!(tick, 80 | 350 | 425)
            || (world.finishers().len() == 1 && checkpoints.len() == 3)
        {
            checkpoints.push((world.steps() as usize, world.checkpoint()?));
        }
        if world.all_finished() {
            break;
        }
    }
    assert!(world.all_finished());
    assert_eq!(checkpoints.len(), 4);
    assert_eq!(steps[79].1[0].phase, 1);
    assert_eq!(steps[349].1[0].phase, 2);
    assert!(steps.iter().any(|s| !s.3.is_empty()));
    for (start, saved) in checkpoints {
        world.restore(&saved)?;
        assert_eq!(world.steps() as usize, start);
        assert_eq!(world.finishers(), steps[start - 1].4);
        assert_eq!(world.gate_events(), steps[start - 1].3);
        for (tick, (batch, frames, bits, events, finishers)) in steps.iter().enumerate().skip(start)
        {
            if tick == 420 {
                assert!(world.request_reset(ParticipantId(2))?);
            }
            let actual = world.advance(batch)?;
            assert_eq!(actual, frames, "branch {start}, tick {tick}");
            assert!(actual
                .iter()
                .flat_map(|f| f.position.into_iter().chain(f.velocity).map(f64::to_bits))
                .eq(bits.iter().copied()));
            assert_eq!(world.gate_events(), events);
            assert_eq!(world.finishers(), finishers);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn atomic_rejections_and_future_queue() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut world = prepared.world_session(roster(8), POLICY, Some("fixture".into()))?;
    let mut control = prepared.world_session(roster(8), POLICY, Some("fixture".into()))?;
    assert!(world.checkpoint().is_err());
    for tick in 0..250 {
        let batch = script(tick, 8);
        assert_eq!(world.advance(&batch)?, control.advance(&batch)?);
    }
    let foreign = control.checkpoint()?;
    let good = world.checkpoint()?;
    let mut stale = good.clone();
    stale.grid.invalidate_generation();
    let mut other = good.clone();
    other.header.roster = roster(2);
    let mut bad = good.clone();
    bad.header.rules.physics ^= 1;
    for rejected in [&stale, &other, &bad, &foreign] {
        assert!(world.restore(rejected).is_err());
        assert_eq!(world.steps(), 250);
        assert_eq!(world.log().unwrap().1.len(), 250);
    }
    let future = script(251, 8);
    assert!(world.advance_with(&future, |_| Err("sink".into())).is_err());
    assert!(world.checkpoint().is_err());
    assert!(world.restore(&good).is_err());
    let expected = control.advance(&future)?;
    world.retry_delivery(|frames| {
        assert_eq!(frames, expected);
        Ok(())
    })?;
    let queued = world.checkpoint()?;
    let expected = control.advance(&[])?.to_vec();
    assert_eq!(world.advance(&[])?, expected);
    world.restore(&good)?;
    assert_eq!(world.log().unwrap().1.len(), 250);
    world.restore(&queued)?;
    assert!(world.advance(&future).is_err());
    assert_eq!(world.advance(&[])?, expected);
    assert_eq!(world.log().unwrap().1.len(), 252);
    world.grid.retire_last_fixture_car();
    assert!(world.restore(&good).is_err());
    assert_eq!(world.steps(), 252);
    assert_eq!(world.grid.frames(), expected);
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn m4a_dynamic_branches() -> Result<(), String> {
    for (track, capability) in [("abyss_I01", 3), ("desert_I01", 0), ("castle_I01", 1)] {
        let mut prepared = load(track)?;
        for n in [2, 8] {
            let mut world = prepared.world_session(roster(n), POLICY, None)?;
            let caps = world.grid.course_fixture();
            eprintln!("{track} {n} {caps:?}");
            assert!(caps[capability] > 0);
            for tick in 0..250 {
                world.advance(&script(tick, n))?;
            }
            if track == "castle_I01" {
                world.grid.seed_event_fixture()?;
            }
            let saved = world.checkpoint()?;
            let boundary = world.grid.geometry_fixture();
            let mut expected = vec![];
            for tick in 250..600 {
                let frames = world.advance(&script(tick, n))?.to_vec();
                expected.push((
                    frames,
                    world.gate_events().to_vec(),
                    world.finishers().to_vec(),
                    world.expired_events().to_vec(),
                    world.grid.geometry_fixture(),
                ));
            }
            if track == "castle_I01" {
                assert_eq!(
                    expected
                        .iter()
                        .flat_map(|s| s.3.clone())
                        .collect::<Vec<_>>(),
                    vec![0]
                );
            }
            let mut bad = saved.clone();
            bad.grid.invalidate_generation();
            assert!(world.restore(&bad).is_err());
            assert_eq!(world.steps(), 600);
            world.restore(&saved)?;
            assert_eq!(world.grid.geometry_fixture(), boundary);
            // Desert uses deferred road geometry even while the platform
            // remains stationary. Compare its publication clock separately.
            if track == "desert_I01" {
                assert!(expected.iter().all(|s| s.4 .0 > boundary.0));
            }
            if track == "abyss_I01" {
                assert!(expected.iter().any(|s| s.4 .1 != boundary.1));
            }
            for (tick, (frames, gates, finish, expired, geometry)) in (250..).zip(expected) {
                let mut inputs = script(tick, n);
                inputs.reverse();
                assert_eq!(world.advance(&inputs)?, frames, "{track} {n} {tick}");
                assert_eq!(world.gate_events(), gates);
                assert_eq!(world.finishers(), finish);
                assert_eq!(world.expired_events(), expired);
                assert_eq!(
                    world.grid.geometry_fixture(),
                    geometry,
                    "{track} {n} {tick}"
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn m4a_zone_fixture_on_moving_road() -> Result<(), String> {
    // The stock factory course has bananas. Do not reinterpret them as zones.
    let mut factory = load("factory_I02")?;
    assert!(factory
        .world_session(roster(2), POLICY, None)
        .err()
        .unwrap()
        .contains("personal map effect"));
    let rows = factory
        .0
        .legacy_mut()
        .unwrap()
        .preparation
        .as_mut()
        .unwrap()
        .map_fixture();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r["kind"] == "banana"));
    for n in [2, 8] {
        let mut prepared = load("desert_I01")?;
        let mut probe = prepared.world_session(roster(n), POLICY, None)?;
        for tick in 0..270 {
            probe.advance(&script(tick, n))?;
        }
        let [x, y, z] = probe.grid.frames()[n as usize - 1].position;
        let rows = prepared
            .0
            .legacy_mut()
            .unwrap()
            .preparation
            .as_mut()
            .unwrap()
            .map_fixture();
        assert!(rows.is_empty());
        rows.push(serde_json::json!({
            "kind":"forceZone",
            "name":"test-zone",
            "transform":{"position":[x,-z,y],"basis":[[1,0,0],[0,1,0],[0,0,1]]}
        }));
        let mut world = prepared.world_session(roster(n), POLICY, None)?;
        assert_eq!(world.grid.course_fixture()[2], 1);
        for tick in 0..240 {
            world.advance(&script(tick, n))?;
        }
        let before = world.checkpoint()?;
        let mut hit = None;
        let mut steps = vec![];
        for tick in 240..510 {
            let frames = world.advance(&script(tick, n))?.to_vec();
            let contact = world.grid.zone_fixture().unwrap();
            if contact.0 == 1 && hit.is_none() {
                assert_eq!(contact.1, n as usize - 1);
                hit = Some((tick + 1, world.checkpoint()?));
            }
            steps.push((frames, contact));
        }
        for (start, saved) in [(240, before), hit.expect("zone must activate")] {
            world.restore(&saved)?;
            for tick in start..510 {
                let (frames, contact) = &steps[tick as usize - 240];
                assert_eq!(world.advance(&script(tick, n))?, frames);
                assert_eq!(world.grid.zone_fixture(), Some(*contact));
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn m4a_dynamic_finish() -> Result<(), String> {
    for n in [2, 8] {
        let mut world = load("desert_I01")?.world_session(roster(n), POLICY, None)?;
        let mut prior = vec![Action::default(); n as usize];
        let mut saved = None;
        let mut history = Vec::new();
        for tick in 0..12000 {
            if tick == 420 {
                saved = Some(world.checkpoint()?);
            }
            let batch = pilot(&mut world, &mut prior, tick)?;
            let frames = world.advance(&batch)?.to_vec();
            if tick >= 420 {
                history.push((
                    batch,
                    frames,
                    world.gate_events().to_vec(),
                    world.finishers().to_vec(),
                ));
            }
            if world.all_finished() {
                break;
            }
        }
        assert!(world.all_finished(), "{:?}", world.grid.frames());
        world.restore(&saved.unwrap())?;
        for (batch, frames, events, finishers) in history {
            assert_eq!(world.advance(&batch)?, frames);
            assert_eq!(world.gate_events(), events);
            assert_eq!(world.finishers(), finishers);
        }
        assert_eq!(world.finishers().len(), n as usize);
    }
    Ok(())
}

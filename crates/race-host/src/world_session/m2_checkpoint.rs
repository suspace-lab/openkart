use super::{m1_world::*, *};
use crate::{session::Action, InputEdge};

pub(super) fn pilot(
    world: &mut WorldSession,
    prior: &mut [Action; 2],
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
    bad.header.rules[0] ^= 1;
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
fn reject_dynamic_course() -> Result<(), String> {
    let mut world = load("desert_I01")?.world_session(roster(2), POLICY, None)?;
    world.advance(&[])?;
    assert!(world.checkpoint().is_err());
    Ok(())
}

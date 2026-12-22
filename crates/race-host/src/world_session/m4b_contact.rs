use super::{m1_world::*, m2_checkpoint::pilot, *};
use crate::session::Action;

fn start(track: &str, n: u8, enabled: bool) -> Result<WorldSession, String> {
    let mut w = load(track)?.world_session(roster(n), POLICY, None)?;
    if enabled {
        w.enable_car_contact()?;
    }
    for t in 0..210 {
        w.advance(&script(t, n))?;
    }
    assert_eq!(w.grid.frames()[0].phase, 2);
    Ok(w)
}

fn arrange(w: &mut WorldSession, axis: [f64; 3], speeds: &[f64]) -> Result<(), String> {
    let origin = w.grid.frames()[0].position;
    for (i, speed) in speeds.iter().enumerate() {
        w.grid.contact_fixture(
            i,
            std::array::from_fn(|k| origin[k] + axis[k] * i as f64 * 0.1),
            axis.map(|x| x * speed),
        )?;
    }
    Ok(())
}

fn bits(w: &WorldSession) -> Vec<u64> {
    w.grid
        .frames()
        .iter()
        .flat_map(|f| f.position.into_iter().chain(f.velocity).map(f64::to_bits))
        .collect()
}

#[test]
#[ignore = "P3563"]
fn m4b_dragon_saber_x_contact_parameters_reach_the_grid() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let (mut session, _) = prepared.start_roster(&roster(2))?;
    let mut read = |offset, count| {
        session
            .engine
            .simulation_read(session.session, 1, 0, 0, offset, count)
            .unwrap()
    };
    assert_eq!(read(256, 3), [100., 0.7826187610626221, 1.2764452695846558]);
    let config = openkart_simulation::peer_driving::Parameters::decode(&read(
        openkart_simulation::peer_driving::CONFIG_OFFSET as u32,
        openkart_simulation::peer_driving::CONFIG_LEN as u32,
    ))
    .unwrap();
    assert_eq!(config.ordinary_balance, f64::from(0.9_f32));
    assert_eq!(config.charger_balance, 1.);
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_passing_centers_do_not_trigger_a_swept_hit() -> Result<(), String> {
    let mut solid = start("village_R01", 2, true)?;
    let mut ghost = start("village_R01", 2, false)?;
    let axis = solid.grid.frames()[0].right;
    for w in [&mut solid, &mut ghost] {
        // The cars start 0.1 m apart and pass each other within one step.
        arrange(w, axis, &[5., -5.])?;
        w.advance(&script(210, 2))?;
        let frames = w.grid.frames();
        let offset: f64 = (0..3)
            .map(|i| (frames[1].position[i] - frames[0].position[i]) * axis[i])
            .sum();
        assert!(offset < 0. && offset > -1.);
        assert!(w.contact_events().is_empty());
    }
    assert_eq!(bits(&solid), bits(&ghost));
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_head_on_rear_and_side() -> Result<(), String> {
    let mut ghost = start("village_R01", 2, false)?;
    let mut solid = start("village_R01", 2, true)?;
    let a = ghost.checkpoint()?;
    let b = solid.checkpoint()?;
    for (side, speeds) in [(false, [10., -10.]), (false, [15., 3.]), (true, [7., -2.])] {
        ghost.restore(&a)?;
        solid.restore(&b)?;
        let f = ghost.grid.frames()[0];
        let axis = if side { f.right } else { f.forward };
        for w in [&mut ghost, &mut solid] {
            let separation = if side { 1. } else { 2.1 };
            for (i, speed) in speeds.iter().enumerate() {
                w.grid.contact_fixture(
                    i,
                    std::array::from_fn(|k| f.position[k] + axis[k] * i as f64 * separation),
                    std::array::from_fn(|k| {
                        let along = if side { [18., 12.][i] } else { 0. };
                        axis[k] * speed + f.forward[k] * along
                    }),
                )?;
            }
            w.advance(&script(210, 2))?;
        }
        assert!(ghost.contact_events().is_empty());
        assert_eq!(solid.contact_events().len(), 1);
        for i in 0..2 {
            assert_eq!(
                ghost.grid.frames()[i].position,
                solid.grid.frames()[i].position
            );
            assert_ne!(
                ghost.grid.frames()[i].velocity,
                solid.grid.frames()[i].velocity
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_simultaneous_checkpoint() -> Result<(), String> {
    for (track, n) in [("village_R01", 3), ("village_R01", 8), ("desert_I01", 8)] {
        let mut w = start(track, n, true)?;
        let axis = w.grid.frames()[0].right;
        arrange(
            &mut w,
            axis,
            &(0..n).map(|i| 4. - i as f64).collect::<Vec<_>>(),
        )?;
        let before = w.checkpoint()?;
        let mut history = vec![];
        let mut after = None;
        for t in 210..222 {
            w.advance(&script(t, n))?;
            if t == 210 {
                let pairs: Vec<_> = (0..n)
                    .flat_map(|i| (i + 1..n).map(move |j| [i, j]))
                    .collect();
                assert_eq!(
                    w.contact_events()
                        .iter()
                        .map(|e| e.slots)
                        .collect::<Vec<_>>(),
                    pairs
                );
                for (seq, e) in w.contact_events().iter().enumerate() {
                    assert_eq!(e.id, (210u64 << 32) + (w.gate_events().len() + seq) as u64);
                }
                after = Some(w.checkpoint()?);
            }
            history.push((
                bits(&w),
                w.contact_events().to_vec(),
                w.gate_events().to_vec(),
                w.finishers().to_vec(),
            ));
        }
        let after = after.unwrap();
        let mut bad = after.clone();
        bad.grid.invalidate_contact();
        assert!(w.restore(&bad).is_err());
        assert_eq!(bits(&w), history.last().unwrap().0);
        for (offset, saved) in [(0, &before), (1, &after)] {
            w.restore(saved)?;
            if offset == 1 {
                assert_eq!(w.contact_events(), history[0].1);
            }
            for (i, (state, hits, gates, ranks)) in history.iter().enumerate().skip(offset) {
                let mut batch = script(210 + i as u64, n);
                batch.reverse();
                w.advance(&batch)?;
                assert_eq!(bits(&w), *state);
                assert_eq!(w.contact_events(), hits);
                assert_eq!(w.gate_events(), gates);
                assert_eq!(w.finishers(), ranks);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_reset_preempts_contact() -> Result<(), String> {
    let mut w = start("village_R01", 2, true)?;
    closing_pair(&mut w)?;
    let saved = w.checkpoint()?;
    w.advance(&script(210, 2))?;
    assert_eq!(w.contact_events().len(), 1);
    w.restore(&saved)?;
    let mut ghost = start("village_R01", 2, false)?;
    closing_pair(&mut ghost)?;
    for world in [&mut w, &mut ghost] {
        assert!(world.request_reset(ParticipantId(2))?);
    }
    for tick in 210..310 {
        w.advance(&script(tick, 2))?;
        ghost.advance(&script(tick, 2))?;
        assert!(w.contact_events().is_empty());
        assert_eq!(bits(&w), bits(&ghost));
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_contact_on_accepted_finish() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut reference = prepared.world_session(roster(2), POLICY, None)?;
    let mut w = prepared.world_session(roster(2), POLICY, None)?;
    w.enable_car_contact()?;
    let mut prior = [Action::default()];
    for t in 0..12000 {
        let batch = pilot(&mut reference, &mut prior, t)?;
        reference.advance(&batch)?;
        if reference.finishers().is_empty() {
            w.advance(&batch)?;
            continue;
        }
        closing_pair(&mut w)?;
        let before = w.checkpoint()?;
        w.advance(&batch)?;
        assert_eq!(w.finishers(), reference.finishers());
        assert_eq!(w.finishers().len(), 1);
        assert_eq!(w.contact_events().len(), 1);
        assert_ne!(w.contact_events()[0].id, w.finishers()[0].id);
        let expected = (
            bits(&w),
            w.contact_events().to_vec(),
            w.gate_events().to_vec(),
        );
        w.restore(&before)?;
        w.advance(&batch)?;
        assert_eq!(
            expected,
            (
                bits(&w),
                w.contact_events().to_vec(),
                w.gate_events().to_vec()
            )
        );
        assert_eq!(w.finishers(), reference.finishers());
        return Ok(());
    }
    Err("Expected an accepted finish".into())
}

use super::*;
use crate::host::{engine::DeliveryProbe, NativeSession, TimedInputEdge};
use crate::{InputEdge, TICK_MS};

const RACE: RaceId = RaceId(9);
const DRIVER: ParticipantId = ParticipantId(3);
const CAR: Entry = Entry {
    participant: DRIVER,
    vehicle: VehicleId(8),
    slot: 0,
};

fn header() -> Header {
    Header {
        format: INPUT_FORMAT,
        build: env!("CARGO_PKG_VERSION").into(),
        resources: [1; 32],
        rules: crate::match_rules::sample(Policy {
            ahead: 2,
            hold_steps: 1,
        }),
        roster: Roster::new(RACE, vec![CAR]).unwrap(),
    }
}

fn probe() -> NativeSession<DeliveryProbe> {
    let mut session = NativeSession::new(
        DeliveryProbe::default(),
        1,
        1,
        1,
        [0.; 3],
        0,
        0,
        false,
        vec![],
    );
    session.input_binding = Some(Box::new(InputBinding {
        resources: header().resources,
        rules: header().rules,
    }));
    session
}

#[test]
fn freeze_is_in_grid_order_and_timeout_releases_once() -> Result<(), String> {
    let second = Entry {
        participant: ParticipantId(4),
        vehicle: VehicleId(5),
        slot: 1,
    };
    let mut queue = InputQueue::new(Roster::new(RACE, vec![second, CAR])?, header().rules.policy);
    let first = StepInput::decode(RACE, DRIVER, 0, 1, 1, &[0., 0., 0., 2., 1.])?;
    queue.submit(first.clone())?;
    assert!(queue.submit(first).is_err());
    queue.submit(StepInput::decode(
        RACE,
        second.participant,
        1,
        1,
        0,
        &[16., 0., 0.],
    )?)?;
    let batch = queue.freeze()?;
    assert_eq!(batch[0].held, 1);
    assert_eq!(batch[1].decision, Decision::Hold);
    let batch = queue.freeze()?;
    assert_eq!(batch[1].decision, Decision::Received(1));
    assert_eq!(batch[0].held, 1);
    assert!(batch[0].frame.edges.is_empty());
    let batch = queue.freeze()?;
    assert_eq!(batch[0].decision, Decision::Release);
    assert!(batch[0].frame.cancel);
    let batch = queue.freeze()?;
    assert_eq!(batch[0].decision, Decision::Neutral);
    assert!(!batch[0].frame.cancel);
    assert_eq!(batch[0].held, 0);
    Ok(())
}

#[test]
fn failed_submit_and_delivery_retry_are_distinct() -> Result<(), String> {
    let mut session = probe();
    session.bind_inputs(header(), true)?;
    session.engine.fail = "race_engine_advance_binary";
    assert!(session.advance(0., &[]).is_err());
    session.engine.fail = "simulation_read";
    assert!(session
        .advance_timed(
            0.,
            &[
                TimedInputEdge {
                    action: action::BOOST,
                    down: true,
                    event_at_ms: 0.
                },
                TimedInputEdge {
                    action: action::BOOST,
                    down: false,
                    event_at_ms: 0.
                }
            ]
        )
        .is_err());
    assert!(session.advance(0., &[]).is_err());
    session.engine.fail = "";
    session.retry_delivery()?;
    session.toggle_menu_pause(0.)?;
    session.request_reset(0.)?;
    session.restart(0.)?;
    let mut log = session.take_input_log().unwrap();
    assert_eq!(log.records.len(), 4);
    let Operation::Drive(input) = &log.records[0].operation else {
        panic!()
    };
    assert_eq!(input.frame.edges.len(), 2);
    assert_eq!(input.held, 0);
    log.replay(&mut probe(), &header())?;
    // Supplying the old header twice cannot bypass the prepared session.
    log.header.rules.physics = 1;
    for supplied in [&header(), &log.header] {
        assert!(log
            .replay(&mut probe(), supplied)
            .unwrap_err()
            .contains("rules.physics"));
    }
    log.header.rules.physics = crate::match_rules::PHYSICS_REVISION;
    let mut wrong = header();
    wrong.build = "another client".into();
    log.replay(&mut probe(), &wrong)?;
    wrong.rules.physics += 1;
    assert!(log
        .replay(&mut probe(), &wrong)
        .unwrap_err()
        .contains("rules.physics"));
    wrong.format += 1;
    assert!(log
        .replay(&mut probe(), &wrong)
        .unwrap_err()
        .contains("input format"));
    log.records[0].reply[5] = 1.;
    assert!(log
        .replay(&mut probe(), &header())
        .unwrap_err()
        .contains("step 0 vehicle 8 field elapsed_ms (reply[5])"));
    Ok(())
}

#[test]
fn disabled_log_still_rejects_stale_input_and_bad_held_state() -> Result<(), String> {
    let mut session = probe();
    session.bind_inputs(header(), false)?;
    let mut queue = InputQueue::new(header().roster, header().rules.policy);
    let invalid = StepInput::decode(RACE, DRIVER, 0, 1, 1, &[0., 0., 0.])?;
    assert!(queue.submit(invalid).is_err());
    let valid = StepInput::decode(RACE, DRIVER, 0, 1, 1, &[0., 0., 0., 2., 1.])?;
    queue.submit(valid)?;
    let batch = queue.freeze()?;
    session.advance_frozen(&batch[0])?;
    assert!(session.advance_frozen(&batch[0]).is_err());
    assert!(session.take_input_log().is_none());
    Ok(())
}

#[test]
fn frozen_missing_inputs_replay_without_arrivals() -> Result<(), String> {
    let mut session = probe();
    session.bind_inputs(header(), true)?;
    let mut queue = InputQueue::new(header().roster, header().rules.policy);
    queue.submit(StepInput::decode(
        RACE,
        DRIVER,
        0,
        4,
        1,
        &[0., 0., 0., 2., 1.],
    )?)?;
    for _ in 0..4 {
        let batch = queue.freeze()?;
        session.advance_frozen(&batch[0])?;
        assert!(session.advance_frozen(&batch[0]).is_err());
    }
    let log = session.take_input_log().unwrap();
    assert_eq!(log.records.len(), 4);
    log.replay(&mut probe(), &header())
}

#[test]
#[ignore = "requires P3563 and isolated OPENKART_GHOST_DIR"]
fn ordinary_countdown_reset_restart_and_finish() -> Result<(), String> {
    use crate::{
        session::{Observation, DISTANCES},
        PreparedRace, RaceOptions, Region,
    };
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let mut old = prepared.session()?;
    let mut new = prepared.session()?;
    let manifest =
        prepared.input_header(header().roster, header().rules.policy, "pack-test".into())?;
    new.bind_inputs(manifest, true)?;
    let mut queue = InputQueue::new(header().roster, header().rules.policy);
    let mut previous = Action::default();
    let mut storage = [InputEdge::default(); 8];
    let mut packet = vec![];
    let mut phases = [false; 4];
    for tick in 0..12000u32 {
        let now = f64::from(tick * TICK_MS);
        if tick == 260 {
            assert!(old.request_reset(now)?);
            assert!(new.request_reset(now)?);
        }
        if tick == 350 {
            old.restart(now)?;
            new.restart(now)?;
            previous = Action::default();
        }
        let points = old
            .engine
            .sample_ahead(old.session, DISTANCES)
            .map_err(|e| e.to_string())?;
        let obs = Observation::project(&old.last.driving_frame(false, 0), points);
        let x = obs.ahead[1]
            .or(obs.ahead[0])
            .or(obs.ahead[2])
            .unwrap_or_default()[0];
        let mut next = Action {
            forward: tick > 0,
            left: x > 2.,
            right: x < -2.,
            ..Default::default()
        };
        let mut edges = next.edges(previous, &mut storage).to_vec();
        if tick == 220 {
            edges.extend([true, false].map(|down| InputEdge {
                action: action::BOOST,
                down,
            }));
        }
        if (230..=232).contains(&tick) {
            // The reference driver sees one held frame, one cancel, then neutral.
            edges.clear();
            if tick == 231 {
                old.cancel_inputs();
            }
            next = if tick == 230 {
                previous
            } else {
                Action::default()
            };
        } else {
            input_packet(
                &mut packet,
                now,
                tick == 350,
                edges.iter().map(|e| (e.action, e.down, None)),
            );
            if tick == 350 {
                old.cancel_inputs();
            }
            queue.submit(StepInput::decode(
                RACE,
                DRIVER,
                tick.into(),
                tick.into(),
                next.mask(),
                &packet,
            )?)?;
        }
        let a = old.advance(now, &edges)?;
        let b = new.advance_frozen(&queue.freeze()?[0])?;
        assert_eq!(
            a.position.map(f64::to_bits),
            b.position.map(f64::to_bits),
            "position at {tick}"
        );
        assert_eq!(
            a.velocity.map(f64::to_bits),
            b.velocity.map(f64::to_bits),
            "velocity at {tick}"
        );
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "tick {tick}");
        phases[b.phase.min(3) as usize] = true;
        previous = next;
        if b.finished {
            break;
        }
    }
    assert!(phases[1] && phases[2] && new.last.finished);
    let log = new.take_input_log().unwrap();
    old.try_end()?;
    new.try_end()?;
    let mut replay = prepared.session()?;
    let actual =
        prepared.input_header(header().roster, header().rules.policy, "pack-test".into())?;
    log.replay(&mut replay, &actual)?;
    assert!(replay.last.finished);
    replay.try_end()
}

use super::super::{m1_world::*, m2_checkpoint::pilot};
use super::*;
use crate::session::Action;

const LIMITS: Limits = Limits {
    loading_steps: 10,
    first_finish_steps: None,
    grace_steps: 4,
    finish_steps: 12,
};

pub(super) fn start(a: &mut Authority) -> Result<u64, String> {
    let manifest = a.manifest().clone();
    let race = manifest.roster.race();
    a.begin_loading(0)?;
    assert_eq!(a.loaded(1, race, ParticipantId(1), &manifest)?, None);
    let go = a.loaded(2, race, ParticipantId(2), &manifest)?.unwrap();
    assert_eq!(a.phase(), Phase::Countdown { go });
    Ok(go)
}

pub(super) fn neutral(race: RaceId, step: u64, participant: u64) -> StepInput {
    StepInput::from_edges(
        race,
        ParticipantId(participant),
        step,
        step,
        Action::default(),
        &[],
    )
    .unwrap()
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn speed_rooms_follow_a_real_start_drift_boost_and_contact_sequence() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut speed_at_750 = [0.; 2];
    for (sample, teams) in [false, true].into_iter().enumerate() {
        let mode = if teams {
            crate::RaceMode::SpeedTeam
        } else {
            crate::RaceMode::SpeedSolo
        };
        let mut pack = PreparedRace::load(
            data.as_ref(),
            "desert_I01",
            "dragonSaberX",
            "bazzi",
            crate::RaceOptions {
                mode,
                ..crate::RaceOptions::new(3)
            },
            crate::Region::Cn,
        )?;
        let roster = if teams {
            roster(3).with_teams(vec![1, 1, 2])?
        } else {
            roster(3)
        };
        let mut race = pack.authority(roster, POLICY, LIMITS)?;
        race.enable_car_contact()?;
        let manifest = race.manifest().clone();
        race.begin_loading(0)?;
        for seat in &manifest.roster.entries()[..2] {
            assert!(race.loaded(0, RACE, seat.participant, &manifest)?.is_none());
        }
        let go = race.loaded(0, RACE, ParticipantId(3), &manifest)?.unwrap();
        let first_step = go - 1;
        let (wanted_slot, wanted_state) = if teams { (14., 4) } else { (6., 3) };
        let mut prior = [Action::default(); 3];
        let (mut draft, mut first_contact, mut used) = (None, None, None);
        let (mut earned, mut team_lock, mut dual) = (None, None, false);
        let mut drifted = false;
        for step in 0..=1650 {
            let front = race.frames()[0];
            let mut batch = Vec::with_capacity(prior.len());
            for (slot, previous) in prior.iter_mut().enumerate() {
                let participant = ParticipantId(slot as u64 + 1);
                let (x, turn, speed) = if step == 0 {
                    (0., 0., 0.)
                } else {
                    let o = race.observe(participant)?;
                    (
                        o.ahead[1].or(o.ahead[0]).map_or(0., |p| p[0]),
                        o.ahead[2].map_or(0., |p| p[0]),
                        o.speed_kmh,
                    )
                };
                // Follow the actual route samples. Delayed starts let the
                // other karts naturally meet and briefly follow one another.
                let action = Action {
                    forward: step >= first_step + 22 * slot as u64,
                    left: x > 1.6,
                    right: x < -1.6,
                    drift: slot == 0
                        && speed > 100.
                        && turn.abs() > 7.
                        && x.abs() > 1.5
                        && step % 50 > 12,
                    boost: slot == 0
                        && used.is_none()
                        && front.slots[0] == wanted_slot
                        && !front.slot_disabled[0]
                        && step % 8 == 0,
                    ..Action::default()
                };
                let mut edges = [crate::InputEdge::default(); 8];
                batch.push(StepInput::from_edges(
                    RACE,
                    participant,
                    step,
                    step,
                    action,
                    action.edges(*previous, &mut edges),
                )?);
                *previous = action;
            }
            race.advance(RACE, step + 1, &batch)?;
            let front_after = race.frames()[0];
            let trailing = race.frames()[2];
            if step < first_step {
                assert!(race
                    .frames()
                    .iter()
                    .all(|f| f.phase == 1 && f.speed_kmh.abs() < 0.01));
            }
            if step == first_step + 7 {
                assert_eq!((front_after.phase, front_after.booster_state), (2, 1));
                assert!((27. ..29.).contains(&front_after.speed_kmh));
            }
            if step == first_step + 22 {
                assert_eq!(race.frames()[1].booster_state, 0);
            }
            if step == 300 {
                assert_eq!(race.world.grid.catch_up_fixture(0)?, [1.; 2]);
                assert_eq!(
                    race.world.grid.catch_up_fixture(1)?,
                    [f64::from(0.9_f32), f64::from(0.95_f32)],
                );
            }
            if trailing.draft.scale > 1. {
                draft.get_or_insert((step, trailing.speed_kmh, trailing.draft.scale));
            }
            if let Some(contact) = race.contact_events().first() {
                first_contact.get_or_insert((step, contact.slots));
            }
            drifted |= front_after.drifting;
            if front_after.slots[0] == 6. {
                assert!(drifted);
                earned.get_or_insert(step);
            }
            if teams && front_after.slots[0] == 14. && front_after.slot_disabled[0] {
                let full = front_after.team_nitro.unwrap().settled_at_ms;
                assert!(full > 0);
                assert_eq!(race.frames()[1].team_nitro.unwrap().settled_at_ms, full);
                assert_eq!(trailing.team_nitro.unwrap().settled_at_ms, 0);
                team_lock.get_or_insert(full);
            }
            if front_after.booster_state == wanted_state && used.is_none() {
                assert_eq!(front.slots[0], wanted_slot);
                let count = |f: crate::RolloutFrame| {
                    f.slots.iter().filter(|&&item| item == wanted_slot).count()
                };
                assert_eq!(count(front), count(front_after) + 1);
                used = Some(step);
            }
            dual |= !teams && front_after.booster_state == 10;
            if step == 750 {
                speed_at_750[sample] = front_after.speed_kmh;
            }
            if step > 750 && first_contact.is_some() && used.is_some() && (teams || dual) {
                break;
            }
        }
        let (draft_step, draft_speed, scale) = draft.ok_or("No natural slipstream burst")?;
        assert_eq!(scale, 1.10_f32);
        assert!(draft_speed > 100.);
        assert!(earned.zip(used).is_some_and(|(gain, press)| gain < press));
        assert!(first_contact.is_some());
        if teams {
            assert!(team_lock.is_some());
        } else {
            assert!(dual);
        }
        eprintln!(
            "{mode:?} slipstream at {draft_step} ({draft_speed:.2} km/h), earned {earned:?}, used {used:?}, contact {first_contact:?}",
        );
    }
    // Solo uses its first earned nitro immediately. Team saves the same
    // ordinary slot for conversion, so this sample compares the tap to a hold.
    assert!(speed_at_750[0] > speed_at_750[1] + 15., "{speed_at_750:?}");
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn team_nitro_shares_real_kart_slots_and_restores_committed_gauge() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut p = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "dragonSaberX",
        "bazzi",
        crate::RaceOptions {
            mode: crate::RaceMode::SpeedTeam,
            ..crate::RaceOptions::new(1)
        },
        crate::Region::Cn,
    )?;
    let mut race = p.authority(roster(3).with_teams(vec![1, 2, 1])?, POLICY, LIMITS)?;
    let manifest = race.manifest().clone();
    race.begin_loading(0)?;
    for id in 1..=3 {
        race.loaded(1, RACE, ParticipantId(id), &manifest)?;
    }
    for tick in 0..210 {
        race.advance(RACE, tick + 2, &[1, 2, 3].map(|id| neutral(RACE, tick, id)))?;
    }
    assert!(race
        .frames()
        .iter()
        .all(|f| f.phase == 2 && f.team_nitro.is_some()));
    let batch = |tick: u64, boost: Option<bool>| -> Result<Vec<StepInput>, String> {
        (1..=3)
            .map(|id| {
                let mut edges = Vec::new();
                if tick == 210 {
                    edges.push(crate::InputEdge {
                        action: crate::action::FORWARD,
                        down: true,
                    });
                }
                if id == 3 {
                    if let Some(down) = boost {
                        edges.push(crate::InputEdge {
                            action: crate::action::BOOST,
                            down,
                        });
                    }
                }
                StepInput::from_edges(
                    RACE,
                    ParticipantId(id),
                    tick,
                    tick,
                    Action {
                        forward: true,
                        boost: id == 3 && boost == Some(true),
                        ..Action::default()
                    },
                    &edges,
                )
                .map_err(String::from)
            })
            .collect()
    };

    // Exercise raw drift settlements on both sides of an opposing grid slot.
    // The post-physics field write must be part of forecast rollback.
    for (index, pending) in [1000., 0., 1000.].into_iter().enumerate() {
        race.world
            .grid
            .team_drift_fixture(index, pending, Some(6.))?;
    }
    let inputs = batch(210, None)?;
    let saved = race.checkpoint()?;
    let original = race.frames().to_vec();
    let predicted = race.forecast(&[inputs.clone()], ParticipantId(3))?.0;
    assert_eq!(race.frames(), original);
    assert_eq!(race.team_nitro_pools(), Some(&[0.; 8]));
    race.advance(RACE, 212, &inputs)?;
    assert_eq!(race.frames()[2], predicted[0]);
    assert_eq!(race.team_nitro_pools().unwrap()[..2], [0.25, 0.]);
    let committed = race.frames().to_vec();
    race.restore(&saved)?;
    race.advance(RACE, 212, &inputs)?;
    assert_eq!(race.frames(), committed);
    assert_eq!(race.team_nitro_pools().unwrap()[0], 0.25);

    // A single teammate can finish the charge. The other receives the same
    // target even though they contributed nothing during this step.
    race.world.grid.team_drift_fixture(0, 6800., None)?;
    race.advance(RACE, 213, &batch(211, None)?)?;
    assert_eq!(race.team_nitro_pools(), Some(&[0.; 8]));
    let mut tick = 212;
    while race.frames()[2].slots[0] != 14. && tick < 350 {
        race.advance(RACE, tick + 2, &batch(tick, None)?)?;
        tick += 1;
    }
    assert_eq!(race.frames()[0].slots[0], 14.);
    assert_eq!(race.frames()[1].slots[0], 6.);
    assert_eq!(race.frames()[2].slots[0], 14.);
    assert_eq!(race.frames()[2].team_nitro, race.frames()[0].team_nitro);
    assert_eq!(race.frames()[1].team_nitro, Some(Default::default()));
    let full_at = race.frames()[2].team_nitro.unwrap().settled_at_ms;
    assert!(full_at > 0 && race.frames()[2].slot_disabled[0]);
    race.advance(RACE, tick + 2, &batch(tick, Some(true))?)?;
    assert_eq!(race.frames()[2].slots[0], 14.);
    assert_ne!(race.frames()[2].booster_state, 4);
    tick += 1;
    race.advance(RACE, tick + 2, &batch(tick, Some(false))?)?;
    tick += 1;
    while race.frames()[2].slot_disabled[0] && tick < 450 {
        race.advance(RACE, tick + 2, &batch(tick, None)?)?;
        tick += 1;
    }
    let time = race.frames()[2].time_ms as u32;
    assert!((full_at + 1000..full_at + 1000 + crate::TICK_MS).contains(&time));
    assert!(!race.frames()[2].slot_disabled[0]);
    race.advance(RACE, tick + 2, &batch(tick, Some(true))?)?;
    assert_ne!(race.frames()[2].slots[0], 14.);
    assert_eq!(race.frames()[2].booster_state, 4);
    let (time, event) = race.world.grid.team_duration_fixture(2)?;
    assert!(time > 0.);
    assert_eq!(event, Some(time as u32));
    assert_eq!(race.frames()[0].slots[0], 14.);
    Ok(())
}

#[test]
fn receipts_are_unique_and_reject_conflicts() {
    let manifest = Manifest {
        roster: roster(2),
        rules: crate::match_rules::sample(POLICY),
        track: "test".into(),
        dynamic: false,
        collision: [1; 32],
        checkpoints: [2; 32],
        vehicle: [3; 32],
        limits: LIMITS,
    };
    let results = Results {
        teams: vec![],
        manifest,
        steps: 10,
        finishers: vec![],
        dnf: vec![ParticipantId(1), ParticipantId(2)],
    };
    let mut store = MemoryResults::default();
    let first = store.commit(Arc::new(results.clone())).unwrap();
    let duplicate = store.commit(Arc::new(results.clone())).unwrap();
    assert!(Arc::ptr_eq(&first.0, &duplicate.0));
    assert!(store
        .commit(Arc::new(Results {
            steps: 11,
            ..results
        }))
        .is_err());
    assert_eq!(store.0.len(), 1);
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn mismatch_timeout_revalidation_and_common_go() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut a = prepared.authority(roster(2), POLICY, LIMITS)?;
    let m = a.manifest().clone();
    assert_eq!(m.track, "village_R01");
    assert_eq!(a.phase(), Phase::Preparing);
    a.begin_loading(0)?;
    macro_rules! mismatch {
        ($field:ident,$value:expr) => {{
            let mut bad = m.clone();
            bad.$field = $value;
            assert!(a
                .loaded(1, RACE, ParticipantId(1), &bad)
                .unwrap_err()
                .contains(stringify!($field)));
        }};
    }
    mismatch!(roster, roster(1));
    let mut changed = m.rules.clone();
    changed.tick_ms = 0;
    mismatch!(rules, changed);
    mismatch!(track, String::new());
    mismatch!(collision, [0; 32]);
    mismatch!(checkpoints, [0; 32]);
    mismatch!(vehicle, [0; 32]);
    mismatch!(
        limits,
        Limits {
            finish_steps: 0,
            ..LIMITS
        }
    );
    assert_eq!(a.loaded(2, RACE, ParticipantId(2), &m)?, None);
    assert!(a.advance(RACE, 3, &[]).is_err());
    assert!(a.loading_timeout(10)?);
    assert_eq!(a.phase(), Phase::Preparing);
    a.begin_loading(11)?;
    assert_eq!(a.loaded(12, RACE, ParticipantId(1), &m)?, None);
    let go = a.loaded(13, RACE, ParticipantId(2), &m)?.unwrap();
    assert!(a.advance(RACE, 15, &[]).is_err());
    for now in 14..=go {
        a.advance(RACE, now, &[])?;
        if now < go {
            assert!(a.frames().iter().all(|f| f.phase == 1));
        }
    }
    assert_eq!(a.phase(), Phase::Racing);
    assert!(a.frames().iter().all(|f| f.phase == 2));
    assert!(!a.is_dnf(ParticipantId(1))?);
    assert!(load("factory_I02")?
        .authority(roster(2), POLICY, LIMITS)
        .err()
        .unwrap()
        .contains("personal map effect"));
    assert!(
        load("desert_I01")?
            .authority(roster(2), POLICY, LIMITS)?
            .manifest()
            .dynamic
    );
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn independent_worlds_delay_loss_reconnect_dnf_and_receipt_retry() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut a = prepared.authority(roster(2), POLICY, LIMITS)?;
    let mut b = prepared.authority(roster(2), POLICY, LIMITS)?;
    let go = start(&mut a)?;
    assert_eq!(start(&mut b)?, go);
    for now in 3..=go + 17 {
        let tick = now - 3;
        let mut packets = vec![];
        if now == go + 1 {
            packets.push(neutral(RACE, tick + 2, 1));
        } else if now <= go || now == go + 7 {
            packets.push(neutral(RACE, tick, 1));
        }
        if now <= go + 12 {
            packets.push(neutral(RACE, tick, 2));
        }
        if now == go + 2 {
            // The later packet arrived first. Reject reordering and duplicates
            // before consuming a step or advancing the other participant.
            for late in [tick, tick + 1] {
                assert!(a.advance(RACE, now, &[neutral(RACE, late, 1)]).is_err());
            }
            assert!(a.advance(RaceId(1), now, &[]).is_err());
            assert_eq!(a.steps() as u64, tick);
        }
        if now == go + 13 {
            assert!(a.advance(RACE, now, &[neutral(RACE, tick, 1)]).is_err());
        }
        let branch = (now == go || now == go + 12 || now == go + 13)
            .then(|| a.checkpoint())
            .transpose()?;
        a.advance(RACE, now, &packets)?;
        if let Some(saved) = branch {
            a.restore(&saved)?;
            a.advance(RACE, now, &packets)?;
        }
        packets.reverse();
        b.advance(RACE, now, &packets)?;
        assert_eq!(a.frames(), b.frames());
        assert_eq!(a.events(), b.events());
        assert_eq!(a.phase(), b.phase());
        assert_eq!(a.is_dnf(ParticipantId(1))?, now >= go + 12);
        if now == go + 15 {
            assert!(a.frames()[1].elapsed_ms > a.frames()[0].elapsed_ms);
        }
    }
    assert_eq!(a.phase(), Phase::Settling);
    assert_eq!(a.pending(), b.pending());
    assert!(a.receipt().is_none());
    assert!(a.advance(RACE, go + 18, &[]).is_err());
    let first = a.pending().unwrap();
    assert_eq!(first.dnf.len(), 2);
    // A failed or delayed writer owns only an Arc, never an authority borrow.
    let failed_writer = |_value: Arc<Results>| Err::<Receipt, _>("unavailable");
    assert!(failed_writer(first.clone()).is_err());
    assert!(Arc::ptr_eq(&first, &a.pending().unwrap()));
    let mut store = MemoryResults::default();
    let receipt = store.commit(b.pending().unwrap())?;
    b.acknowledge(receipt.clone())?;
    assert!(b.rematch(&mut prepared, RACE).is_err());
    let next = RaceId(43);
    b.rematch(&mut prepared, next)?;
    start(&mut b)?;
    assert!(b.advance(next, 3, &[neutral(RACE, 0, 1)]).is_err());
    b.advance(next, 3, &[])?;
    assert_eq!(b.steps(), 1);
    assert!(b.acknowledge(receipt.clone()).is_err());
    assert!(a.pending().is_some());
    let retry = store.commit(first)?;
    assert!(Arc::ptr_eq(&retry.0, &receipt.0));
    assert_eq!(a.acknowledge(retry.clone())?, &receipt);
    assert_eq!(a.acknowledge(retry)?, &receipt);
    assert_eq!(a.phase(), Phase::Settled);
    assert_eq!(store.0.len(), 1);
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn deadline_freezes_order_and_preserves_unverified_finish_diagnostic() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut a = prepared.authority(roster(2), POLICY, LIMITS)?;
    start(&mut a)?;
    let mut prior = [Action::default(); 2];
    for tick in 0..12000 {
        let batch = pilot(&mut a.world, &mut prior, tick)?;
        let branch = (!a.world.finishers().is_empty()
            && a.world.finishers()[0].step + 1 == a.steps())
        .then(|| a.checkpoint())
        .transpose()?;
        a.advance(RACE, tick + 3, &batch)?;
        if let Some(saved) = branch {
            a.restore(&saved)?;
            a.advance(RACE, tick + 3, &batch)?;
        }
        if a.phase() == Phase::Settling {
            break;
        }
    }
    let result = a.pending().ok_or("No settlement")?;
    assert_eq!(result.finishers.len(), 1);
    let winner = result.finishers[0];
    assert_eq!(winner.rank, Some(1));
    assert_eq!(winner.step + 1 + LIMITS.finish_steps, result.steps);
    assert_eq!(result.dnf.len(), 1);
    assert!(!a.world.all_finished());
    // Replay the same race with its first accepted finish exactly on the
    // inclusive deadline. The trailing car still gets every remaining step.
    let limits = Limits {
        first_finish_steps: Some(winner.step + 1),
        ..LIMITS
    };
    let mut late = prepared.authority(roster(2), POLICY, limits)?;
    start(&mut late)?;
    let mut prior = [Action::default(); 2];
    for tick in 0..u64::from(result.steps) {
        assert!(late.pending().is_none());
        let batch = pilot(&mut late.world, &mut prior, tick)?;
        late.advance(RACE, tick + 3, &batch)?;
    }
    let replayed = late.pending().ok_or("Missing late winner settlement")?;
    assert_eq!(replayed.finishers, result.finishers);
    assert_eq!(replayed.dnf, result.dnf);
    assert_eq!(replayed.steps, result.steps);
    let mut invalid = prepared.authority(roster(2), POLICY, LIMITS)?;
    let go = start(&mut invalid)?;
    for now in 3..=go {
        invalid.advance(RACE, now, &[])?;
    }
    invalid.world.grid.fixture_unverified_finish()?;
    assert!(invalid.advance(RACE, go + 1, &[]).is_err());
    assert_eq!(invalid.phase(), Phase::Failed);
    let diagnostic = invalid.diagnostic().unwrap();
    assert!(diagnostic.contains("Race 42 step") && diagnostic.contains("accepted gate"));
    assert!(invalid.pending().is_none());
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_dnf_on_contact_step() -> Result<(), String> {
    let mut a = load("village_R01")?.authority(roster(2), POLICY, LIMITS)?;
    let ghost = a.manifest().clone();
    a.enable_car_contact()?;
    assert!(a.manifest().validate(&ghost).is_err());
    let mut old = a.manifest().clone();
    old.rules.contact = Some(1);
    assert!(a.manifest().validate(&old).is_err());
    let go = start(&mut a)?;
    assert!(a.enable_car_contact().is_err());
    for now in 3..=go + 4 {
        let mut batch = vec![neutral(RACE, now - 3, 1)];
        if now <= go {
            batch.push(neutral(RACE, now - 3, 2));
        }
        a.advance(RACE, now, &batch)?;
    }
    closing_pair(&mut a.world)?;
    let saved = a.checkpoint()?;
    a.advance(
        RACE,
        go + 5,
        &[neutral(RACE, go + 2, 1), neutral(RACE, go + 2, 2)],
    )?;
    assert_eq!(a.contact_events().len(), 1);
    a.restore(&saved)?;
    for now in go + 5..=go + 6 {
        a.advance(RACE, now, &[neutral(RACE, now - 3, 1)])?;
        assert!(a.is_dnf(ParticipantId(2))?);
        assert!(a.contact_events().is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn dynamic_course_continues_after_owner_times_out() -> Result<(), String> {
    let mut a = load("desert_I01")?.authority(roster(2), POLICY, LIMITS)?;
    assert!(a.manifest().dynamic);
    a.enable_car_contact()?;
    let go = start(&mut a)?;
    for now in 3..=go + 5 {
        a.advance(RACE, now, &[neutral(RACE, now - 3, 2)])?;
    }
    assert!(a.is_dnf(ParticipantId(1))?);
    let frozen = a.frames()[0].position;
    for now in go + 6..=go + 10 {
        a.advance(RACE, now, &[neutral(RACE, now - 3, 2)])?;
        assert_eq!(a.frames()[0].position, frozen);
        assert!(a.contact_events().is_empty());
        assert!(!a.is_dnf(ParticipantId(2))?);
    }
    for now in go + 11..=go + 15 {
        a.advance(RACE, now, &[])?;
    }
    assert_eq!(a.phase(), Phase::Settling);
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn typed_rules_are_order_independent_and_survive_rematch() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let boxes = vec![[1000., 1., 2.], [2000., 3., 4.]];
    for teams in [false, true] {
        let roster = if teams {
            roster(2).with_teams(vec![1, 2])?
        } else {
            roster(2)
        };
        let mut a = prepared.authority(roster.clone(), POLICY, LIMITS)?;
        let mut b = prepared.authority(roster, POLICY, LIMITS)?;
        assert!(a.manifest().requires_baselines());
        a.enable_car_contact()?;
        assert!(a.manifest().requires_baselines() && a.manifest().rules.items.is_none());
        b.enable_items(0, boxes.clone())?;
        assert!(b.manifest().requires_baselines() && b.manifest().rules.contact.is_none());
        a.enable_items(0, boxes.clone())?;
        b.enable_car_contact()?;
        assert_eq!(a.manifest(), b.manifest());
        let mut expected = a.manifest().clone();
        assert_eq!(expected.rules.items.as_ref().unwrap().seed, 0);
        assert_eq!(expected.rules.contact, Some(3));
        assert_eq!(expected.rules.teams.is_some(), teams);
        let go = start(&mut a)?;
        for now in 3..=go + LIMITS.grace_steps as u64 + 1 {
            if a.phase() == Phase::Settling {
                break;
            }
            a.advance(RACE, now, &[])?;
        }
        let receipt = MemoryResults::default().commit(a.pending().ok_or("missing result")?)?;
        a.acknowledge(receipt)?;
        a.rematch(&mut prepared, RaceId(43))?;
        expected.roster = a.manifest().roster.clone();
        assert_eq!(a.manifest(), &expected);
        assert_eq!(a.items().unwrap().rng, 0);
        assert_eq!(a.world.item_field.as_ref().unwrap().bank.cubes, boxes);
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn item_launch_mismatch_blocks_both_peers_before_go() -> Result<(), String> {
    let mut host = load("village_R01")?;
    let mut peer = load("village_R01")?;
    let boxes = vec![[20., 30., 40.], [50., 60., 70.]];
    let mut a = host.authority(roster(2), POLICY, LIMITS)?;
    let plain = a.manifest().clone();
    a.enable_items(42, boxes.clone())?;
    let agreed = a.manifest().clone();
    a.begin_loading(0)?;
    for field in 0..=2 {
        let mut b = peer.authority(roster(2), POLICY, LIMITS)?;
        let start = &mut b.world.item_source.as_mut().unwrap().start;
        match field {
            0 => start.duration_ms += 1.,
            1 => start.forward_accel += 1.,
            _ => (),
        }
        plain.validate(b.manifest())?;
        b.enable_items(42, boxes.clone())?;
        let other = b.manifest().clone();
        b.begin_loading(0)?;
        if field == 2 {
            agreed.validate(&other)?;
            assert!(a.loaded(1, RACE, ParticipantId(1), &other)?.is_none());
            continue;
        }
        assert_eq!(agreed.vehicle, other.vehicle);
        assert_ne!(agreed.rules.digest(), other.rules.digest());
        for (authority, remote) in [(&mut a, &other), (&mut b, &agreed)] {
            let error = authority
                .loaded(1, RACE, ParticipantId(1), remote)
                .unwrap_err();
            assert!(error.contains("rules.items.digest"), "{error}");
            assert_eq!(authority.steps(), 0);
        }
    }
    let layout = |points: &[[f64; 3]]| Some(items::layout_digest(points.iter().copied()));
    agreed.validate_presentation("village_R01", &plain.rules, layout(&boxes))?;
    assert!(agreed
        .validate_presentation("desert_I01", &plain.rules, layout(&boxes))
        .is_err());
    let mut changed = boxes.clone();
    changed[0][1] += 0.125;
    assert!(agreed
        .validate_presentation("village_R01", &plain.rules, layout(&changed))
        .is_err());
    changed = boxes;
    changed.reverse();
    assert!(agreed
        .validate_presentation("village_R01", &plain.rules, layout(&changed))
        .is_err());
    let mut wrong = plain.rules;
    wrong.kart.push('x');
    assert!(agreed
        .validate_presentation(
            "village_R01",
            &wrong,
            Some(agreed.rules.items.as_ref().unwrap().layout)
        )
        .is_err());
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn empty_log_requires_the_actual_track_and_rules() -> Result<(), String> {
    let mut source = load("village_R01")?;
    let mut session = source.session()?;
    let header = source.input_header(roster(1), POLICY, "test".into())?;
    session.bind_inputs(header.clone(), true)?;
    let log = session.take_input_log().unwrap();
    let mut destination = load("desert_I01")?.session()?;
    assert!(log
        .replay(&mut destination, &header)
        .unwrap_err()
        .contains("session resources"));
    let mut different = header.clone();
    different.rules.laps += 1;
    let mut correct = source.session()?;
    assert!(correct
        .bind_inputs(different, true)
        .unwrap_err()
        .contains("rules.laps"));
    log.replay(&mut correct, &header)?;
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "P3563"]
fn display_resolves_course_markers_before_comparing_layout() -> Result<(), String> {
    use crate::{
        assets::Client,
        item_media::{Purpose, RaceItems},
        Region,
    };
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut prepared = load("desert_I01")?;
    let mut a = prepared.authority(roster(2), POLICY, LIMITS)?;
    a.enable_items(9, vec![])?;
    let mut display = RaceItems::field_for_kart(
        &mut client,
        "desert_I01",
        prepared.0.loadout.kart_item_id.unwrap(),
        2,
        &[],
        false,
        Purpose::Display,
    )?
    .media;
    let check = |media: &crate::item_media::ItemMedia| {
        let layout = items::layout_digest(media.cubes.iter().map(|cube| cube.pos));
        a.manifest().validate_presentation(
            &prepared.0.ids[0],
            &MatchRules::solo(&prepared.0),
            Some(layout),
        )
    };
    check(&display)?;
    display.cubes[0].pos[2] += 0.25;
    assert!(check(&display).unwrap_err().contains("item layout"));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated ghost storage"]
fn mixed_grid_matches_each_vehicle_and_restores() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let load_peer = |flight: bool| {
        PreparedRace::load_with_equipment(
            data.as_ref(),
            "village_R01",
            "waveX",
            "brodi",
            crate::RaceOptions::new(1),
            crate::Region::Cn,
            Some(crate::RaceEquipmentSelection {
                pet_id: Some(crate::EquipmentItem::Id(178)),
                flying_pet_id: flight.then_some(crate::EquipmentItem::Id(1)),
                balloon_id: Some(crate::EquipmentItem::Id(1)),
                ..Default::default()
            }),
        )
    };
    let mut primary = load("village_R01")?;
    let mut secondary = load_peer(true)?;
    for items in [false, true] {
        let mut mixed = primary.authority_with_peers(
            roster(2),
            POLICY,
            LIMITS,
            std::iter::once(load_peer(true)),
        )?;
        let mut first = primary.authority(roster(2), POLICY, LIMITS)?;
        let mut second = secondary.authority(roster(2), POLICY, LIMITS)?;
        let mut plain = load_peer(false)?.authority(roster(2), POLICY, LIMITS)?;
        let mut binding = primary.0.frozen_grid()?;
        binding.push(secondary.0.frozen_grid()?)?;
        binding.validate(mixed.manifest())?;
        let mut drift = mixed.manifest().clone();
        drift.rules.peers[0].vehicle[0] ^= 1;
        assert!(binding.validate(&drift).is_err());
        let mut drift = mixed.manifest().clone();
        drift.checkpoints[0] ^= 1;
        assert!(binding.validate(&drift).is_err());
        for a in [&mut mixed, &mut first, &mut second, &mut plain] {
            if items {
                a.enable_items(938, vec![[1e5; 3]])?;
            }
            start(a)?;
        }
        if items {
            let field = mixed.world.item_field.as_ref().unwrap();
            assert_eq!(field.bank.gear[0].pet_snow_bomb, None);
            assert_eq!(field.bank.gear[1].pet_snow_bomb, Some(30));
            assert!(field.balloons[0].is_none() && field.balloons[1].is_some());
        }
        let mut different = false;
        let mut flight_effect = false;
        for tick in 0u64..330 {
            let held = |t: u64| Action {
                forward: t >= 190,
                ..Default::default()
            };
            let batch = [1u64, 2].map(|id| {
                let mut storage = [crate::InputEdge::default(); 8];
                StepInput::from_edges(
                    RACE,
                    ParticipantId(id),
                    tick,
                    tick,
                    held(tick),
                    &held(tick).edges(held(tick.saturating_sub(1)), &mut storage),
                )
                .unwrap()
            });
            let saved = (tick == 240).then(|| mixed.checkpoint()).transpose()?;
            for a in [&mut mixed, &mut first, &mut second, &mut plain] {
                a.advance(RACE, tick + 3, &batch)?;
            }
            if let Some(saved) = saved {
                assert!(first.restore(&saved).is_err());
                let expected = mixed.frames().to_vec();
                mixed.restore(&saved)?;
                mixed.advance(RACE, tick + 3, &batch)?;
                assert_eq!(mixed.frames(), expected, "replayed mixed grid at {tick}");
            }
            // The same kart can be in a different trail when the other
            // driver's vehicle changes. Only charge detection differs during
            // this short launch. Compare the actual multiplier and HUD too.
            if tick == 220 && !items {
                assert!(!mixed.frames()[0].draft.charging);
                assert!(first.frames()[0].draft.charging);
            }
            for (slot, reference) in [(0, &first), (1, &second)] {
                let actual = mixed.frames()[slot];
                let mut expected = reference.frames()[slot];
                expected.draft.charging = actual.draft.charging;
                assert_eq!(actual, expected, "slot {slot} at {tick}");
            }
            different |= mixed.frames()[1].velocity != first.frames()[1].velocity;
            flight_effect |= mixed.frames()[1].velocity != plain.frames()[1].velocity;
        }
        assert!(different);
        assert!(flight_effect, "flight start, items={items}");
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn grid_slipstream_in_speed_and_item_rooms_with_and_without_teams() -> Result<(), String> {
    use crate::{action, InputEdge};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (items, teams) in [(false, false), (false, true), (true, false), (true, true)] {
        let options = crate::RaceOptions {
            mode: crate::RaceMode::grid(items, teams),
            ..crate::RaceOptions::new(1)
        };
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            options.clone(),
            crate::Region::Cn,
        )?;
        // Slot 1 leads both its teammate and an opponent. The two followers
        // execute on opposite sides of the leader in grid order.
        let roster = if teams {
            roster(3).with_teams(vec![1, 1, 2])?
        } else {
            roster(3)
        };
        // Exercise independent vehicle parameters as well as cloned cars.
        let peer_scale = if teams { 1.15_f32 } else { 1.10_f32 };
        let mut a = if teams {
            let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
            let peers = ["cotton5", "whiteKnight9"].into_iter().map(|kart| {
                PreparedRace::load(
                    data.as_ref(),
                    "village_R01",
                    kart,
                    "bazzi",
                    options.clone(),
                    crate::Region::Cn,
                )
            });
            prepared.authority_with_peers(roster, POLICY, LIMITS, peers)?
        } else {
            prepared.authority(roster, POLICY, LIMITS)?
        };
        if items {
            a.enable_items(23, vec![[1e5; 3]])?;
        }
        let manifest = a.manifest().clone();
        assert_eq!(manifest.rules.mode, options.mode);
        assert!(manifest.rules.kart_draft && manifest.requires_baselines());
        assert_eq!(manifest.rules.teams.is_some(), teams);
        assert_eq!(manifest.rules.items.is_some(), items);
        a.begin_loading(0)?;
        for id in 1..=3 {
            a.loaded(1, RACE, ParticipantId(id), &manifest)?;
        }
        for t in 0..210 {
            a.advance(RACE, 2 + t, &[1, 2, 3].map(|id| neutral(RACE, t, id)))?;
        }
        let start = a.frames()[1];
        assert_eq!(start.phase, 2);
        let forward = start.forward;
        let speed = forward.map(|x| x * 35.);
        // First sample at 210, second at 211. Strictly over 2500 ms
        // requires 157 steps. A 2000 ms burst includes step 125.
        let first = 211 + 157;
        let expiry = first + 126;
        let second = expiry + 188 + 157;
        let batch = |tick| {
            let mut inputs = Vec::new();
            for i in 0..3 {
                let edges = [InputEdge {
                    action: action::FORWARD,
                    down: true,
                }];
                inputs.push(StepInput::from_edges(
                    RACE,
                    ParticipantId(i as u64 + 1),
                    tick,
                    tick,
                    Action {
                        forward: true,
                        ..Default::default()
                    },
                    if tick == 210 { &edges } else { &[] },
                )?);
            }
            Ok::<_, String>(inputs)
        };
        let step = |a: &mut Authority, tick: u64, gap: f64| -> Result<(), String> {
            let distances = [0, 1, 2].map(|i| a.frames()[i].continuous_distance);
            let inputs = batch(tick)?;
            for i in 0..3 {
                let position = std::array::from_fn(|k| {
                    start.position[k] + forward[k] * if i == 1 { gap } else { 0. }
                });
                a.world.grid.contact_fixture(i, position, speed)?;
            }
            // Cross both edges speculatively, then commit only the first step.
            // Neither the timer nor the trail may leak from the forecast.
            let predicted = if [first - 1, first, expiry - 1, expiry, second].contains(&tick) {
                let before = a.frames().to_vec();
                let ahead = (tick..=tick + 4)
                    .map(batch)
                    .collect::<Result<Vec<_>, _>>()?;
                let (frames, _) = a.forecast(&ahead, ParticipantId(1))?;
                assert_eq!(a.frames(), before);
                Some(frames[0])
            } else {
                None
            };
            a.advance(RACE, 2 + tick, &inputs)?;
            for (i, distance) in distances.into_iter().enumerate() {
                let scales = a.world.grid.catch_up_fixture(i)?;
                if items {
                    assert_eq!(scales, [1.; 2]);
                } else {
                    let expected = openkart_rules::catch_up::catch_up(distance, distances);
                    assert_eq!(scales, [expected.drag, expected.steering].map(f64::from));
                }
            }
            if let Some(predicted) = predicted {
                assert_eq!(a.frames()[0], predicted, "tick={tick} gap={gap}");
            }
            Ok(())
        };
        for tick in 210..=second {
            if tick == first {
                let saved = a.checkpoint()?;
                step(&mut a, tick, 60.)?;
                let unboosted = a.frames()[0].speed_kmh;
                assert_eq!(a.world.grid.draft_scale_fixture(0)?, 1.);
                a.restore(&saved)?;
                step(&mut a, tick, 10.)?;
                assert!(
                    a.frames()[0].speed_kmh > unboosted,
                    "{items} {teams} {unboosted} vs {}",
                    a.frames()[0].speed_kmh
                );
            } else {
                step(&mut a, tick, if tick == 210 { 0. } else { 10. })?;
            }
            for i in 0..3 {
                let boosted = i != 1 && ((first..expiry).contains(&tick) || tick == second);
                let scale = a.world.grid.draft_scale_fixture(i)?;
                let draft = a.frames()[i].draft;
                assert_eq!(f64::from(draft.scale), scale);
                assert_eq!(
                    draft.hud_active,
                    i != 1 && (first + 1..=expiry).contains(&tick)
                );
                assert_eq!(
                    draft.charging,
                    i != 1
                        && ((211..=first).contains(&tick)
                            || (expiry + 188..=second).contains(&tick)),
                    "tick={tick} slot={i}"
                );
                assert_eq!(
                    scale,
                    if boosted {
                        f64::from(if i == 2 { peer_scale } else { 1.1f32 })
                    } else {
                        1.
                    },
                    "items={items} teams={teams} tick={tick} slot={i}"
                );
            }
        }
        if !items {
            assert!(a.world.grid.catch_up_fixture(0)?[0] < 1.);
            assert_eq!(a.world.grid.catch_up_fixture(1)?, [1.; 2]);
        }
        assert!(a.world.request_reset(ParticipantId(1))?);
        assert_eq!(a.world.grid.draft_scale_fixture(0)?, 1.);
        assert!(a.frames()[0].draft.is_idle());
        assert_eq!(a.frames()[2].draft.scale, peer_scale);
        assert_eq!(a.world.grid.draft_scale_fixture(2)?, f64::from(peer_scale));
    }
    Ok(())
}

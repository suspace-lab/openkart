use super::*;

#[test]
fn m6_event_cursor_across_baseline() -> Outcome<()> {
    let race = RaceId(9);
    let mut cursor = EventCursor::default();
    let base = 23 << 32;
    assert!(cursor.admit(base));
    for (id, event) in [
        (
            base + 1,
            Reliable::Contact {
                id: base + 1,
                slots: [0, 1],
            },
        ),
        (
            base + 2,
            Reliable::Item {
                id: base + 2,
                owner: 0,
                target: 1,
                item: Prize::Rocket,
                outcome: Effect::Hit,
                cast: Some(7 << 32),
            },
        ),
    ] {
        let bytes = encode(race, &event)?;
        assert!(decode::<Reliable>(RaceId(10), &bytes).is_err());
        for first in [true, false] {
            let received = decode::<Reliable>(race, &bytes)?;
            assert_eq!(event, received);
            let (Reliable::Item { id: got, .. } | Reliable::Contact { id: got, .. }) = received
            else {
                unreachable!()
            };
            assert_eq!(got, id);
            assert_eq!(cursor.admit(got), first);
        }
    }
    assert!(!cursor.admit(base));
    Ok(())
}

#[test]
fn authoritative_item_variants_are_preserved_on_the_reliable_stream() -> Outcome<()> {
    let race = RaceId(9);
    for item in [
        Prize::WaterFly,
        Prize::WaterBomb,
        Prize::Siren,
        Prize::DinoEggRocket,
        Prize::Magnet,
    ] {
        let event = Reliable::Item {
            id: 7 << 32,
            owner: 1,
            target: 0,
            item,
            outcome: Effect::Cast,
            cast: None,
        };
        assert_eq!(decode::<Reliable>(race, &encode(race, &event)?)?, event);
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn m6_agreement_and_team_journal() -> Outcome<()> {
    let mut p = crate::m3::load()?;
    let race = RaceId(19);
    let mut rules = Rules {
        contact: true,
        teams: Some(vec![1, 2]),
        items: Some(ItemRules {
            seed: 683,
            boxes: vec![[1., 2., 3.]],
        }),
        ..Rules::default()
    };
    let mut a = configured(&mut p, 2, race, &rules)?;
    let m = a.manifest().clone();
    assert!(Prediction::new(&mut p, &m, ParticipantId(1)).is_err());
    let wire = Agreement::from(&m);
    decode::<Agreement>(race, &encode(race, &wire)?)?.check(&m)?;
    let mut other = Agreement::from(&m);
    other.dynamic = true;
    assert!(other.check(&m).is_err());
    other.dynamic = false;
    other.rules.teams.as_mut().unwrap().ids = vec![2, 1];
    assert!(other.check(&m).is_err());
    for i in 0..3 {
        match i {
            0 => rules.contact = false,
            1 => {
                rules.contact = true;
                rules.items.as_mut().unwrap().seed += 1;
            }
            _ => {
                let items = rules.items.as_mut().unwrap();
                items.seed -= 1;
                items.boxes[0][0] += 0.01;
            }
        }
        assert!(wire
            .check(configured(&mut p, 2, race, &rules)?.manifest())
            .is_err());
    }
    a.begin_loading(0)?;
    for e in m.roster.entries() {
        a.loaded(0, race, e.participant, &m)?;
    }
    for t in 1..=500 {
        a.advance(race, t, &[])?;
        if a.pending().is_some() {
            break;
        }
    }
    let r = a.pending().unwrap();
    assert!(r.finishers.is_empty());
    assert_eq!(r.winning_team(), None);
    assert_eq!(Finish::from(r.as_ref()).winning_team, None);
    let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let mut wal = wal::Wal::open(&path)?;
    let mut bad = (*r).clone();
    bad.teams[0].points += 1;
    assert!(wal.commit(bad.clone().into()).is_err());
    assert_eq!(std::fs::metadata(&path)?.len(), 0);
    wal.commit(r.clone())?;
    drop(wal);
    let mut recovered = wal::Wal::open(&path)?;
    assert_eq!(
        recovered.receipts().next(),
        Some((race, &Finish::from(r.as_ref())))
    );
    assert!(recovered.commit(bad.into()).is_err());
    drop(recovered);
    let contents = std::fs::read_to_string(&path)?;
    let corrupt = contents.replacen("\"points\":0", "\"points\":1", 1);
    assert_ne!(corrupt, contents);
    std::fs::write(&path, &corrupt)?;
    assert!(wal::Wal::open(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path)?, corrupt);
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
#[ignore = "P3563 TCP/UDP loopback and isolated ghost storage"]
fn m7_m6_faults() -> Outcome<()> {
    for rtt in [50, 100, 200] {
        for loss in [0, 5] {
            faults(rtt, loss)?;
        }
    }
    Ok(())
}

fn faults(rtt: u32, loss: u32) -> Outcome<()> {
    use crate::m3::{
        loopback::{pair, Delay},
        RACE,
    };
    use openkart_race_host::authority::MemoryResults;
    let rules = Rules {
        contact: true,
        teams: Some(vec![1, 2]),
        items: Some(ItemRules {
            seed: 1750, // A team scan from the leading kart.
            boxes: vec![[535.3, 30.2, -638.59]],
        }),
        ..Rules::default()
    };
    let (_p, mut a) = prepare(
        &rules,
        Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?),
        "desert_I01",
        2,
        RACE,
    )?;
    let m = a.manifest().clone();
    a.begin_loading(0)?;
    let mut seats = vec![];
    let mut peers = vec![];
    for e in m.roster.entries() {
        let id = e.participant;
        a.loaded(0, RACE, id, &m)?;
        seats.push(Seat::new(&m.roster, id, POLICY)?);
        peers.push((
            Some(pair(id)?),
            Delay::default(),
            Action::default(),
            InputSender::default(),
            EventCursor::default(),
        ));
    }
    let mut routes = [VecDeque::new(), VecDeque::new()];
    let mut steering = [0.; 2];
    let mut drift = false;
    let mut taps = 0;
    let mut contacts = 0;
    let mut casts = 0;
    let mut hits = 0;
    let mut scanned = false;
    let mut cursor = 0;
    for t in 0..6000u32 {
        let mut inputs = vec![];
        for (i, (link, delay, prior, history, played)) in peers.iter_mut().enumerate() {
            if i == 0 && t == 380 {
                *link = None;
                history.rows.clear();
                routes[i].clear();
                *delay = Delay::default();
            }
            if i == 0 && t == 408 {
                let seat = &seats[i];
                assert_eq!(seat.held, 0);
                let (mut c, mut s) = pair(seat.id)?;
                let base = NetworkSnapshot::capture(&a, &seats, i, cursor, true);
                s.send(&Reliable::Baseline(Box::new(base)))?;
                let Reliable::Baseline(snap) = c.read()? else {
                    panic!()
                };
                assert_eq!(snap.end, t);
                played.admit(snap.cursor);
                steering[i] = 0.;
                *prior = Action::from_mask(snap.held);
                *link = Some((c, s));
            }
            let seat = &mut seats[i];
            if let Some((c, s)) = link {
                let step = t + rtt.div_ceil(32) + 3;
                // Apply reliable route samples in order after the return leg.
                while routes[i].front().is_some_and(|&(due, _)| due <= t) {
                    steering[i] = routes[i].pop_front().unwrap().1;
                }
                // Resume route following after the initial side impact so
                // both drivers can finish within the 600-step window at high RTT.
                let x = if (195..218).contains(&step) {
                    if i == 0 {
                        -3.
                    } else {
                        3.
                    }
                } else {
                    steering[i]
                };
                let drifting = i == 1 && (460..482).contains(&step);
                let held = Action {
                    forward: step != 510,
                    left: x > 2. || drifting,
                    right: x < -2. && !drifting,
                    drift: drifting,
                    swap: i == 0 && step == 300,
                    ..Default::default()
                };
                let mut buf = [InputEdge::default(); 8];
                let controls = Controls::from_edges(held, held.edges(*prior, &mut buf))?;
                *prior = held;
                history.push(step, controls);
                let packet = history.packet(RACE, seat.id.0)?;
                // Lose the original tap deliberately. Only a later datagram
                // can recover it, even in the zero random loss case.
                if i != 0 || step != 300 {
                    c.datagram(&packet)?;
                    if step % 31 == 0 {
                        c.datagram(&packet)?;
                    }
                }
                for bytes in delay.poll(s, t, rtt, loss, i as u32 + 77)? {
                    s.accept(seat, &bytes);
                }
            }
            if let Some(input) = seat.due()? {
                taps += input
                    .frame()
                    .edges
                    .iter()
                    .filter(|e| e.action as u32 == action::SWAP_SLOT && e.down != 0.)
                    .count();
                inputs.push(input);
            }
        }
        a.advance(RACE, u64::from(t) + 1, &inputs)?;
        for seat in &mut seats {
            seat.commit();
        }
        drift |= a.frames()[1].drifting;
        if t == 510 {
            assert!(seats.iter().all(|s| !Action::from_mask(s.held).forward));
        }
        if t == 700 {
            assert!(drift && !a.frames()[1].drifting);
        }
        let events = a
            .contact_events()
            .iter()
            .map(|e| Reliable::Contact {
                id: e.id,
                slots: e.slots,
            })
            .chain(a.items().unwrap().events.iter().map(Reliable::from));
        for event in events {
            cursor = match event {
                Reliable::Contact { id, .. } => {
                    contacts += 1;
                    id
                }
                Reliable::Item {
                    id, ref outcome, ..
                } => {
                    casts += usize::from(*outcome == Effect::Cast);
                    hits += usize::from(*outcome == Effect::Hit);
                    id
                }
                _ => unreachable!(),
            };
            for (link, _, _, _, played) in &mut peers {
                if let Some((c, s)) = link {
                    for first in [true, false] {
                        s.send(&event)?;
                        assert_eq!(c.read()?, event);
                        assert_eq!(played.admit(cursor), first);
                    }
                }
            }
        }
        if a.steps() % 3 == 0 {
            let update = Broadcast::new(&a, &seats, cursor, World::capture(&a));
            for (i, (link, ..)) in peers.iter_mut().enumerate() {
                if let Some((c, s)) = link {
                    let mut snap = update.snapshot(&a, Some(i), true, true);
                    assert_eq!(snap, NetworkSnapshot::capture(&a, &seats, i, cursor, true));
                    let obs = a.observe(seats[i].id)?;
                    snap.ahead = Some(std::array::from_fn(|j| obs.ahead[j].map(|p| p[0])));
                    s.send(&Reliable::Baseline(Box::new(snap)))?;
                    let Reliable::Baseline(snap) = c.read()? else {
                        panic!()
                    };
                    let view = &snap.world.as_ref().unwrap().items.as_ref().unwrap().view;
                    if let Some(slots) = view.scanned(0) {
                        assert_eq!(slots.len(), 2);
                        assert!(view.scanned(1).is_none());
                        scanned = true;
                    }
                    let [a, b, c] = snap.ahead.unwrap();
                    let delay = (rtt / 2 + (t * 17 % 49) - 24 + 8) / 16;
                    routes[i].push_back((snap.end + delay, b.or(a).or(c).unwrap_or_default()));
                }
            }
        }
        if a.phase() == Phase::Settling {
            break;
        }
    }
    let results = a.pending().ok_or("timeout")?;
    let expected = Finish::from(results.as_ref());
    println!(
        "M6 rtt={rtt} loss={loss} contacts={contacts} casts={casts} taps={taps} drift={drift} ranked={} teams={:?}",
        expected.ranked.len(), expected.teams
    );
    assert!(drift && contacts > 0);
    assert_eq!((taps, casts, hits, scanned), (1, 1, 1, true));
    assert_eq!((expected.ranked.len(), expected.teams.len()), (2, 2));
    let receipt = MemoryResults::default().commit(results)?;
    a.acknowledge(receipt.clone())?;
    for (link, delay, _, _, _) in peers {
        assert!(delay.reorders > 0);
        assert_eq!(delay.dropped > 0, loss > 0);
        let (mut c, mut s) = link.unwrap();
        s.send(&Reliable::Result(expected.clone()))?;
        assert_eq!(c.read()?, Reliable::Result(expected.clone()));
        s.send(&Reliable::Receipt(Finish::from(receipt.results())))?;
        assert_eq!(c.read()?, Reliable::Receipt(expected.clone()));
    }
    Ok(())
}

#[test]
fn r0_follow_recovers_lost_swap_across_baselines() -> Outcome<()> {
    let race = RaceId(42);
    let id = ParticipantId(1);
    let roster = Roster::new(
        race,
        vec![Entry {
            participant: id,
            vehicle: VehicleId(1),
            slot: 0,
        }],
    )?;
    let mut seat = Seat::new(&roster, id, POLICY)?;
    let mut driver = FollowDriver::default();
    // Lead four, two ticks since baseline 3. Lose the datagram with
    // step 8 pressed. Baseline 6 generates the release at step 9.
    assert!(driver.update(3, 0, 9, 0., true, None)?);
    let lost = driver.commands.packet(race, id.0)?;
    assert!(driver.update(6, 0, 10, 0., true, None)?);
    let retry = driver.commands.packet(race, id.0)?;
    assert!(driver.update(6, 0, 11, 0., true, None)?);
    let newer = driver.commands.packet(race, id.0)?;
    for _ in 0..6 {
        seat.commit();
    }
    assert!(seat.receive(&newer));
    assert!(seat.receive(&retry));
    assert!(!seat.receive(&retry));
    let mut edges = vec![];
    for step in 6..11 {
        let input = seat.due()?.unwrap();
        for e in input.frame().edges.iter() {
            if e.action as u32 == action::SWAP_SLOT {
                edges.push((step, e.down != 0.));
            }
        }
        seat.commit();
    }
    assert_eq!(edges, [(8, true), (9, false)]);
    assert!(!seat.receive(&lost));
    assert!(driver.update(20, 0, 24, 0., true, None)?);
    assert!(driver.commands.rows.iter().all(|row| row.0 >= 20));
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn r0_no_winner_settles_once_at_room_limit() -> Outcome<()> {
    let race = RaceId(45);
    let mut a = configured(&mut crate::m3::load()?, 2, race, &Rules::default())?;
    let m = a.manifest().clone();
    assert_eq!(m.limits.first_finish_steps, Some(12_000));
    let mut legacy = Agreement::from(&m);
    legacy.limits.first_finish_steps = None;
    assert!(legacy.check(&m).is_err());
    a.begin_loading(0)?;
    for e in m.roster.entries() {
        a.loaded(0, race, e.participant, &m)?;
    }
    for step in 0..12_000u64 {
        assert!(a.pending().is_none());
        let inputs = m
            .roster
            .entries()
            .iter()
            .map(|e| {
                StepInput::from_edges(race, e.participant, step, step + 1, Action::default(), &[])
            })
            .collect::<Result<Vec<_>, _>>()?;
        a.advance(race, step + 1, &inputs)?;
    }
    let result = a.pending().ok_or("missing timeout result")?;
    assert_eq!(result.steps, 12_000);
    assert_eq!(result.dnf, [ParticipantId(1), ParticipantId(2)]);
    assert!(result.finishers.is_empty());
    let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let mut store = wal::Wal::open(&path)?;
    let receipt = store.commit(result.clone())?;
    assert_eq!(receipt, store.commit(a.pending().unwrap())?);
    a.acknowledge(receipt.clone())?;
    assert_eq!(a.phase(), Phase::Settled);
    drop(store);
    let mut recovered = wal::Wal::open(&path)?;
    assert_eq!(receipt, recovered.commit(result)?);
    assert_eq!(recovered.receipts().count(), 1);
    drop(recovered);
    std::fs::remove_file(path)?;
    Ok(())
}

// Two independent driving clients, real loopback sockets and a virtual clock.
// Run identical steering tapes twice to isolate publication cadence from driving.
use super::*;
use crate::m3::{
    loopback::{pair, Delay},
    RACE,
};
use tokio::sync::watch;

#[derive(Default)]
struct Report {
    hits: Vec<(u64, [u8; 2])>,
    first_state_ms: [Option<u32>; 2],
    bytes: u64,
    drops: u64,
    retries: u32,
    impact: Vec<State>,
}

#[test]
#[ignore = "P3563 and isolated ghost storage, TCP/UDP loopback"]
fn two_driver_contact_delivery() -> Outcome<()> {
    for rtt in [50, 100, 200] {
        for (loss, lose_impact) in [(0, false), (5, false), (5, true)] {
            let old = race(rtt, loss, lose_impact, false)?;
            let new = race(rtt, loss, lose_impact, true)?;
            assert_eq!(old.hits, new.hits);
            assert_eq!(old.impact, new.impact);
            assert_eq!(old.drops, new.drops);
            assert_eq!(new.drops > 0, loss > 0);
            assert_eq!(new.retries > 0, loss > 0);
            let before = old.first_state_ms.map(Option::unwrap);
            let after = new.first_state_ms.map(Option::unwrap);
            println!("contact rtt={rtt} loss={loss}% lose_impact={lose_impact} hits={} input_drops={} reliable_retries={} first_ms={before:?}->{after:?} bytes={}->{}", new.hits.len(), new.drops, new.retries, old.bytes, new.bytes);
            for i in 0..2 {
                assert!(after[i] <= before[i]);
            }
            if lose_impact {
                // The second driver must wait for the lost first impact.
                assert_eq!(after[1], rtt / 2 + rtt);
                assert_eq!(before[1], after[1]);
            }
            if loss == 0 {
                let end = (new.hits[0].0 >> 32) as u32 + 1;
                assert_eq!(after, [rtt / 2; 2]);
                assert_eq!(before, [rtt / 2 + (3 - end % 3) % 3 * 16; 2]);
            }
        }
    }
    Ok(())
}

fn race(rtt: u32, loss: u32, lose_impact: bool, immediate: bool) -> Outcome<Report> {
    let rules = Rules {
        contact: true,
        ..Rules::default()
    };
    let (_prepared, mut host) = prepare(
        &rules,
        Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?),
        "desert_I01",
        2,
        RACE,
    )?;
    let manifest = host.manifest().clone();
    host.begin_loading(0)?;
    let mut seats = vec![];
    let mut links = vec![];
    for entry in manifest.roster.entries() {
        let id = entry.participant;
        host.loaded(0, RACE, id, &manifest)?;
        seats.push(Seat::new(&manifest.roster, id, POLICY)?);
        links.push((
            pair(id)?,
            Delay::default(),
            InputSender::default(),
            Action::default(),
        ));
    }
    let mut report = Report::default();
    let mut cadence = cadence::Cadence::default();
    let mut streams: [VecDeque<(u32, Reliable)>; 2] = Default::default();
    let mut cursor = 0;
    for t in 0..270 {
        let step = t + rtt.div_ceil(32) + 3;
        let mut inputs = vec![];
        for (i, ((client, server), delay, sender, prior)) in links.iter_mut().enumerate() {
            let turning = (195..218).contains(&step);
            let held = Action {
                forward: true,
                left: i == 1 && turning,
                right: i == 0 && turning,
                ..Default::default()
            };
            let mut edges = [InputEdge::default(); 8];
            sender.push(
                step,
                Controls::from_edges(held, held.edges(*prior, &mut edges))?,
            );
            *prior = held;
            client.datagram(&sender.packet(RACE, seats[i].id.0)?)?;
            for packet in delay.poll(server, t, rtt, loss, i as u32 + 77)? {
                server.accept(&mut seats[i], &packet);
            }
            inputs.extend(seats[i].due()?);
        }
        host.advance(RACE, u64::from(t) + 1, &inputs)?;
        for seat in &mut seats {
            seat.commit();
        }
        let world = World::capture(&host);
        let end = host.steps();
        let due = if immediate {
            cadence.due(end, &world.contacts)
        } else {
            end == 1 || end % 3 == 0
        };
        for &(id, slots) in &world.contacts {
            if report.hits.is_empty() {
                report.impact = host.frames().iter().map(State::from).collect();
                assert!(!immediate || due);
            }
            report.hits.push((id, slots));
            cursor = id;
        }
        let update = due.then(|| Broadcast::new(&host, &seats, cursor, world.clone()));
        for (i, ((client, server), ..)) in links.iter_mut().enumerate() {
            // Ordered return stream. A lost batch delays all following messages
            // until a simulated one-RTT retry. Loss is keyed by time, not cadence.
            if !due && world.contacts.is_empty() {
                continue;
            }
            let first_hit = report.hits.len() == 1 && !world.contacts.is_empty();
            let retry =
                (lose_impact && i == 1 && first_hit) || (end * 37 + i as u32 * 19) % 100 < loss;
            report.retries += u32::from(retry);
            let arrival = end * 16 + rtt / 2 + u32::from(retry) * rtt;
            let queue = &mut streams[i];
            let arrival = arrival.max(queue.back().map_or(0, |row| row.0));
            for &(id, slots) in &world.contacts {
                server.send(&Reliable::Contact { id, slots })?;
                queue.push_back((arrival, client.read()?));
            }
            if let Some(update) = &update {
                server.send(&update.baseline_message(&mut host, Some(i), true)?)?;
                queue.push_back((arrival, client.read()?));
            }
        }
    }
    let first = report.hits.first().expect("scripted side impact").0;
    let end = (first >> 32) as u32 + 1;
    for (i, queue) in streams.into_iter().enumerate() {
        report.drops += links[i].1.dropped;
        let (_, server) = &links[i].0;
        report.bytes += server.bytes;
        let mut seen = vec![];
        let mut played = EventCursor::default();
        let (tx, rx) = watch::channel(None);
        let mut sink = native::FrameSink::new(tx, 2, None, None);
        for (arrival, message) in queue {
            match message {
                Reliable::Contact { id, slots } => {
                    assert!(played.admit(id));
                    seen.push((id, slots));
                }
                Reliable::Baseline(snap) => {
                    played.admit(snap.cursor);
                    sink.baseline(&snap, i as u8 + 1)?;
                    sink.flush()?;
                    if snap.end >= end && report.first_state_ms[i].is_none() {
                        report.first_state_ms[i] = Some(arrival - end * 16);
                        assert!(snap.cursor >= first);
                        if immediate {
                            assert_eq!(snap.end, end);
                            assert_eq!(snap.state, report.impact[i]);
                            let received = rx.borrow();
                            let shown = received.as_ref().unwrap().as_ref().unwrap();
                            assert_eq!(
                                shown.frames.iter().map(State::from).collect::<Vec<_>>(),
                                report.impact
                            );
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        assert_eq!(seen, report.hits);
    }
    Ok(report)
}

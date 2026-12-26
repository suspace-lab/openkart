use super::fixture::Link;
use super::*;
use openkart_race_host::authority::{MemoryResults, Phase};
use std::{
    collections::VecDeque,
    io,
    net::{TcpListener, TcpStream, UdpSocket},
    time::{Duration, Instant},
};

pub(crate) fn pair(id: ParticipantId) -> io::Result<(Link, Link)> {
    let addr = "127.0.0.1:0";
    let listener = TcpListener::bind(addr)?;
    let c = TcpStream::connect(listener.local_addr()?)?;
    let (s, _) = listener.accept()?;
    for stream in [&c, &s] {
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    }
    let u = UdpSocket::bind(addr)?;
    let v = UdpSocket::bind(addr)?;
    u.connect(v.local_addr()?)?;
    v.connect(u.local_addr()?)?;
    Ok((Link::new(c, u, RACE, id)?, Link::new(s, v, RACE, id)?))
}

// Real UDP traverses loopback first. Then a reproducible delivery queue
// imposes one-way latency and jitter on the simulation clock, never sleep.
#[derive(Default)]
pub(crate) struct Delay {
    queue: BTreeMap<u32, Vec<Vec<u8>>>,
    sent: u64,
    pub(crate) dropped: u64,
    peak: usize,
    latency: Vec<u32>,
    last: u32,
    pub(crate) reorders: u32,
}
impl Delay {
    pub(crate) fn poll(
        &mut self,
        link: &Link,
        t: u32,
        rtt: u32,
        loss: u32,
        seed: u32,
    ) -> Result<Vec<Vec<u8>>, String> {
        for _ in 0..8 {
            let Some(buf) = link.poll().map_err(|e| e.to_string())? else {
                break;
            };
            self.sent += 1;
            let mut x = (self.sent as u32)
                .wrapping_mul(2654435761)
                .wrapping_add(seed);
            x ^= x >> 16;
            x = x.wrapping_mul(2246822519);
            x ^= x >> 13;
            if x % 100 < loss {
                self.dropped += 1;
                continue;
            }
            let delay = ((rtt / 2 + ((x >> 8) % 49)).saturating_sub(24) + 8) / 16;
            let due = t + delay;
            self.latency.push(delay * 16);
            if due < self.last {
                self.reorders += 1;
            }
            self.last = due;
            self.queue.entry(due).or_default().push(buf);
            self.peak = self.peak.max(self.queue.values().map(Vec::len).sum());
        }
        Ok(self.queue.remove(&t).unwrap_or_default())
    }
}

struct Client {
    id: ParticipantId,
    link: Option<(Link, Link)>,
    traffic: [u64; 4],
    up: Delay,
    down: Delay,
    pred: Prediction,
    commands: VecDeque<(u32, u64, Controls)>,
    last: Option<NetworkSnapshot>,
    played: EventCursor,
    prior: Action,
    corrections: Vec<f64>,
    peak: usize,
    rejected: usize,
    baselines: usize,
}
impl Client {
    fn close(&mut self) {
        if let Some((c, s)) = self.link.take() {
            for (total, n) in self
                .traffic
                .iter_mut()
                .zip([c.bytes, c.packets, s.bytes, s.packets])
            {
                *total += n;
            }
        }
        self.up.queue.clear();
        self.down.queue.clear();
    }
    fn send(&mut self, t: u32, coast: bool) -> Result<(), String> {
        let x = if t == 0 {
            0.
        } else {
            let obs = self.pred.observe()?;
            obs.ahead[1]
                .or(obs.ahead[0])
                .or(obs.ahead[2])
                .unwrap_or_default()[0]
        };
        let drift = self.id.0 == 2 && (260..282).contains(&t);
        let held = Action {
            forward: t != 310 && !coast,
            left: x > 2. || drift,
            right: x < -2. && !drift,
            drift,
            ..Default::default()
        };
        let mut buf = [InputEdge::default(); 8];
        let mut edges = held.edges(self.prior, &mut buf).to_vec();
        self.prior = held;
        if t == 230 {
            edges.extend([true, false].map(|down| InputEdge {
                action: action::BOOST,
                down,
            }));
        }
        let c = Controls::from_edges(held, &edges)?;
        self.pred.predict(Some(c.clone()))?;
        self.peak = self.peak.max(self.pred.depth());
        self.commands.push_back((t, u64::from(t) + 1, c));
        if self.commands.len() > REDUNDANCY {
            self.commands.pop_front();
        }
        let Some((link, _)) = &mut self.link else {
            return Ok(());
        };
        let mut packet = Inputs {
            participant: self.id.0,
            rows: self.commands.iter().cloned().collect(),
        };
        let bytes = encode(RACE, &packet)?;
        link.datagram(&bytes)?;
        if t % 31 == 0 || t == 230 {
            link.datagram(&bytes)?;
        }
        if t == 100 {
            link.datagram(b"broken")?;
            link.datagram(&encode(RaceId(41), &packet)?)?;
            packet
                .rows
                .push((t + 1, u64::from(t) + 2, Controls::default()));
            link.datagram(&encode(RACE, &packet)?)?;
            packet.rows = vec![(t + 1, u64::from(t) + 2, Controls(255, vec![]))];
            packet.participant = if self.id.0 == 1 { 2 } else { 1 };
            link.datagram(&encode(RACE, &packet)?)?;
        }
        Ok(())
    }
    fn base(
        &mut self,
        p: &mut PreparedRace,
        a: &Authority,
        seats: &[Seat],
        i: usize,
        cursor: u64,
    ) -> Result<(), String> {
        let (c, s) = self.link.as_mut().unwrap();
        c.send(&Reliable::Resync)?;
        assert_eq!(s.read()?, Reliable::Resync);
        s.send(&Reliable::Baseline(Box::new(NetworkSnapshot::capture(
            a, seats, i, cursor, true,
        ))))?;
        let Reliable::Baseline(full) = c.read()? else {
            panic!()
        };
        self.pred.baseline(p, a.manifest(), &full)?;
        self.played.admit(full.cursor);
        self.last = Some(*full);
        self.baselines += 1;
        Ok(())
    }
}
fn percentiles<T: Copy + PartialOrd + Default>(v: &mut [T]) -> [T; 4] {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    [50, 95, 99, 100].map(|pct| {
        v.get((v.len() * pct).div_ceil(100).saturating_sub(1))
            .copied()
            .unwrap_or_default()
    })
}
fn run(n: u8, rtt: u32, loss: u32) -> Result<(), String> {
    let mut p = load_kart(STATIC_KART)?;
    let mut a = authority(&mut p, n)?;
    let m = a.manifest().clone();
    let mut clients = vec![];
    let mut seats = vec![];
    a.begin_loading(0)?;
    let mut go = None;
    for entry in m.roster.entries() {
        let id = entry.participant;
        let (mut c, mut s) = pair(id).map_err(|e| e.to_string())?;
        let local = authority(&mut p, n)?;
        let mut agreement = Agreement::from(local.manifest());
        agreement.collision[0] ^= 1;
        c.send(&Reliable::Loaded(Box::new(agreement)))?;
        let Reliable::Loaded(bad) = s.read()? else {
            panic!()
        };
        assert!(bad.check(&m).unwrap_err().contains("collision"));
        assert!(matches!(a.phase(), Phase::Loading { .. }));
        c.send(&Reliable::Loaded(Box::new(Agreement::from(
            local.manifest(),
        ))))?;
        let Reliable::Loaded(actual) = s.read()? else {
            panic!()
        };
        actual.check(&m)?;
        go = a.loaded(1, RACE, id, &m)?;
        seats.push(Seat::new(&m.roster, id, POLICY)?);
        clients.push(Client {
            id,
            link: Some((c, s)),
            traffic: [0; 4],
            up: Delay::default(),
            down: Delay::default(),
            pred: Prediction::new(&mut p, &m, id)?,
            commands: VecDeque::new(),
            last: None,
            played: EventCursor::default(),
            prior: Action::default(),
            corrections: vec![],
            peak: 0,
            rejected: 0,
            baselines: 0,
        });
    }
    let first = 2;
    let start = Reliable::Start {
        first,
        go: go.unwrap(),
    };
    let mut ping = vec![];
    for client in &mut clients {
        let (c, s) = client.link.as_mut().unwrap();
        for _ in 0..20 {
            let now = Instant::now();
            s.send(&start)?;
            assert_eq!(c.read()?, start);
            c.send(&Reliable::Resync)?;
            assert_eq!(s.read()?, Reliable::Resync);
            ping.push(now.elapsed().as_nanos() / 1000);
        }
    }
    let mut timing = vec![];
    let mut cursor = 0;
    let mut drifting = false;
    let mut saw_go = false;
    let mut released = false;
    let mut taps = 0;
    let mut max_queue = 0;
    let mut played = 0;
    let lead = rtt.div_ceil(32) + 5;
    let deadline = n == 8 && loss == 5;
    for t in 0..12000u32 {
        for (i, client) in clients.iter_mut().enumerate() {
            let retire = deadline && i == 7;
            if (i == 0 || retire) && t == 380 {
                client.close();
            }
            if (i == 0 && t == 408) || (retire && t == 455) {
                client.link = Some(pair(client.id).map_err(|e| e.to_string())?);
                assert_eq!(a.is_dnf(client.id)?, retire);
                if !retire {
                    client.base(&mut p, &a, &seats, i, cursor)?;
                }
            }
            if a.is_dnf(client.id)? {
                continue;
            }
            if t == 0 {
                for _ in 0..lead {
                    client.pred.predict(None)?;
                }
            }
            client.send(t + lead, deadline && i == 6 && t > 450)?;
            if let Some((_, s)) = &client.link {
                for bytes in client.up.poll(s, t, rtt, loss, i as u32 + 77)? {
                    if !s.accept(&mut seats[i], &bytes) {
                        client.rejected += 1;
                    }
                }
            }
            max_queue = max_queue.max(seats[i].depth());
        }
        let begin = Instant::now();
        let mut inputs = vec![];
        for seat in &seats {
            if !a.is_dnf(seat.id)? {
                if let Some(input) = seat.due()? {
                    taps += input
                        .frame()
                        .edges
                        .iter()
                        .filter(|e| e.action as u32 == action::BOOST && e.down != 0.)
                        .count();
                    if t == 310 && seat.id == ParticipantId(1) {
                        released = !Action::from_mask(input.held).forward;
                    }
                    inputs.push(input);
                }
            }
        }
        a.advance(RACE, first + u64::from(t), &inputs)?;
        for seat in &mut seats {
            seat.commit();
        }
        timing.push(begin.elapsed().as_nanos() / 1000);
        if first + u64::from(t) == go.unwrap() {
            assert_eq!(a.phase(), Phase::Racing);
            saw_go = true;
        }
        drifting |= a.frames()[1].drifting;
        if t == 300 {
            assert!(!a.frames()[1].drifting);
        }
        for event in a.events() {
            cursor = event.id;
            for client in &mut clients {
                let Some((c, s)) = &mut client.link else {
                    continue;
                };
                for copy in 0..2 {
                    s.send(&Reliable::Gate(Event::from(event)))?;
                    let Reliable::Gate(gate) = c.read()? else {
                        panic!()
                    };
                    let admitted = client.played.admit(gate.id);
                    assert_eq!(admitted, copy == 0);
                    if admitted {
                        played += 1;
                    }
                }
            }
        }
        for (i, client) in clients.iter_mut().enumerate() {
            let Some((c, s)) = &mut client.link else {
                continue;
            };
            if a.is_dnf(client.id)? {
                continue;
            }
            if a.steps() % 3 == 0 {
                let state = NetworkSnapshot::capture(&a, &seats, i, cursor, false);
                s.datagram(&state.datagram(RACE)?)?;
            }
            let pending = client.down.poll(c, t, rtt, loss, i as u32 + 177)?;
            for bytes in pending {
                let snap: NetworkSnapshot = decode(RACE, &bytes)?;
                match client.pred.reconcile(&snap)? {
                    Correction::NeedBaseline => {
                        client.base(&mut p, &a, &seats, i, cursor)?;
                        break;
                    }
                    Correction::Stale => continue,
                    Correction::Replayed(d) => client.corrections.push(d),
                    Correction::Verified => (),
                }
                let ack = snap.cars[i].2;
                client.commands.retain(|(_, seq, _)| *seq > ack);
                if let Some(last) = &client.last {
                    let remote = (i + 1) % n as usize;
                    let pos =
                        prediction::interpolate(last, &snap, remote, f64::from(t) - 8.).unwrap();
                    assert!(pos.iter().all(|x| x.is_finite()));
                    assert_eq!(
                        prediction::interpolate(last, &snap, remote, f64::from(snap.end) + 2.),
                        prediction::interpolate(last, &snap, remote, f64::from(snap.end) + 50.)
                    );
                }
                client.last = Some(snap);
            }
            client.pred.display();
        }
        if a.phase() == Phase::Settling {
            break;
        }
    }
    let results = a.pending().ok_or("Pilot timeout")?;
    if deadline {
        assert_eq!(results.dnf, vec![ParticipantId(7), ParticipantId(8)]);
        assert_eq!(
            results.steps,
            results.finishers[0].step + 1 + m.limits.finish_steps
        );
    } else {
        assert!(results.dnf.is_empty());
    }
    assert!(clients[0].corrections.iter().any(|&v| v > 0.));
    assert_eq!(results.finishers.len() + results.dnf.len(), n as usize);
    assert!(saw_go && drifting && released);
    assert_eq!(taps, n as usize);
    assert!(played > 0);
    let mut store = MemoryResults::default();
    let expected = Finish::from(results.as_ref());
    let receipt = store.commit(results.clone())?;
    assert_eq!(receipt, store.commit(results)?);
    a.acknowledge(receipt.clone())?;
    let dt = f64::from(a.steps()) * 0.016;
    println!("race {n} RTT {rtt} loss {loss} ticks {} ranked {:?} DNF {:?} host_us {:?} TCP_echo_us {:?} queue {max_queue} events {played}",a.steps(),expected.ranked.iter().map(|e|(e.slot,e.rank,e.step)).collect::<Vec<_>>(),expected.dnf,percentiles(&mut timing),percentiles(&mut ping));
    for client in &mut clients {
        let (c, s) = client.link.as_mut().unwrap();
        s.send(&Reliable::Result(expected.clone()))?;
        assert_eq!(c.read()?, Reliable::Result(expected.clone()));
        for _ in 0..2 {
            s.send(&Reliable::Receipt(Finish::from(receipt.results())))?;
            assert_eq!(c.read()?, Reliable::Receipt(expected.clone()));
        }
        client.close();
        let [up, _, down, _] = client.traffic;
        assert!(client.rejected > 0 && client.up.reorders > 0);
        println!("seat {} traffic {:?} Bps {:.0}/{:.0} drops {}/{}+{}/{} OOO {} delay_ms {:?}/{:?} depth {}/{}/{} replay {} {:?} bases {}",client.id.0,client.traffic,up as f64/dt,down as f64/dt,client.up.dropped,client.up.sent,client.down.dropped,client.down.sent,client.up.reorders,percentiles(&mut client.up.latency),percentiles(&mut client.down.latency),client.up.peak,client.down.peak,client.peak,client.corrections.len(),percentiles(&mut client.corrections),client.baselines);
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost directory"]
fn m3_two() -> Result<(), String> {
    matrix(2)
}
#[test]
#[ignore = "P3563 and isolated ghost directory"]
fn m3_eight() -> Result<(), String> {
    matrix(8)
}
fn matrix(n: u8) -> Result<(), String> {
    for rtt in [50, 100, 200] {
        for loss in [0, 5] {
            run(n, rtt, loss)?;
        }
    }
    Ok(())
}

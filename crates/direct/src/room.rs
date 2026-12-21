//! Isolated static LAN rooms. Invite files are bearer secrets.
use super::*;
use openkart_race_host::{
    authority::{Limits, Phase},
    PreparedRace, RaceOptions, Region,
};
use prediction::{Correction, Prediction};
use std::{
    collections::VecDeque,
    io::Write,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};
use transport::{Hello, Link, Outcome, Ticket, Token};

const POLICY: Policy = Policy {
    ahead: 20,
    hold_steps: 3,
};
const TICK: Duration = Duration::from_millis(16);
#[derive(Serialize, Deserialize)]
struct Invite {
    race: u64,
    count: u8,
    seat: u8,
    cert: Vec<u8>,
    token: Token,
}
impl Invite {
    fn save(&self, path: &Path) -> Outcome<()> {
        let tmp = path.with_extension(format!(
            "{}.tmp",
            transport::fingerprint(&transport::random()?)
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}
fn prepare(data: &str, track: &str, count: u8, race: RaceId) -> Outcome<(PreparedRace, Authority)> {
    if !(2..=8).contains(&count) {
        return Err("expected 2..8 racers".into());
    }
    let mut p = PreparedRace::load(
        data.as_ref(),
        track,
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let a = build(&mut p, count, race)?;
    Ok((p, a))
}
fn build(p: &mut PreparedRace, count: u8, race: RaceId) -> Outcome<Authority> {
    let entries = (0..count)
        .map(|slot| Entry {
            slot,
            participant: ParticipantId(slot as u64 + 1),
            vehicle: VehicleId(slot as u64 + 21),
        })
        .collect();
    let a = p.authority(
        Roster::new(race, entries)?,
        POLICY,
        Limits {
            loading_steps: 7500,
            grace_steps: 250,
            finish_steps: 600,
        },
    )?;
    Ok(a)
}
fn runtime() -> Outcome<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}
fn stats(link: &Link, seat: usize) {
    let s = link.conn.stats();
    println!(
        "seat={} tx_B_pkt={}/{} rx_B_pkt={}/{} rtt_us={} ahead={}",
        seat,
        s.udp_tx.bytes,
        s.udp_tx.datagrams,
        s.udp_rx.bytes,
        s.udp_rx.datagrams,
        link.conn.rtt().as_micros(),
        link.ahead()
    );
}
fn closed(link: &Option<Link>) -> bool {
    link.as_ref()
        .is_none_or(|l| l.conn.close_reason().is_some())
}
fn baseline(l: &Link, a: &Authority, seats: &[Seat], cursor: u64) {
    l.send(Reliable::Baseline(Box::new(NetworkSnapshot::capture(
        a, seats, 0, cursor, true,
    ))));
}
pub fn server() -> Outcome<()> {
    let args = std::env::args().collect::<Vec<_>>();
    if let [_, flag, path] = args.as_slice() {
        if flag == "--recover" && Path::new(path).is_file() {
            for (race, r) in wal::Wal::open(Path::new(path))?.receipts() {
                println!("race={} result={}", race.0, serde_json::to_string(r)?);
            }
            return Ok(());
        }
    }
    if args.len() == 1 || (args.len() - 1) % 5 != 0 {
        return Err("direct-server (IP:PORT COUNT TRACK DATA NEW_INVITE_DIR)...".into());
    }
    run_rooms(args[1..].chunks_exact(5), |args| {
        let [bind, n, track, data, dir] = args else {
            unreachable!()
        };
        serve(bind, n.parse()?, track, data, dir, |_| {}).map(drop)
    })
}

// The room thread owns all state including its runtime and journal. Join
// every room even after another fails or unwinds.
fn run_rooms<T: Send>(
    rooms: impl Iterator<Item = T>,
    run: impl Fn(T) -> Outcome<()> + Sync,
) -> Outcome<()> {
    std::thread::scope(|scope| {
        let jobs = rooms
            .map(|room| {
                let run = &run;
                scope.spawn(move || run(room))
            })
            .collect::<Vec<_>>();
        let mut result = Ok(());
        for job in jobs {
            if let Err(e) = job.join().unwrap_or_else(|_| Err("room panicked".into())) {
                eprintln!("room failed: {e}");
                result = Err(e)
            }
        }
        result
    })
}

fn serve(
    bind: &str,
    n: u8,
    track: &str,
    data: &str,
    dir: &str,
    ready: impl FnOnce(std::net::SocketAddr),
) -> Outcome<Vec<(u128, u128)>> {
    let race = RaceId(u64::from_be_bytes(transport::random()?[..8].try_into()?));
    let (_p, mut a) = prepare(data, track, n, race)?;
    let rt = runtime()?;
    let _guard = rt.enter();
    let (ep, cert) = transport::server(bind.parse()?)?;
    let addr = ep.local_addr()?;
    let mut pending = transport::listen(ep, race);
    let m = a.manifest().clone();
    let mut tickets = vec![];
    let mut seats = vec![];
    let mut links: Vec<Option<Link>> = vec![];
    std::fs::create_dir(dir)?;
    let mut store = wal::Wal::open(&Path::new(dir).join("results.wal"))?;
    let mut viewer = Ticket::new(0)?;
    Invite {
        race: race.0,
        count: n,
        seat: 0,
        cert: cert.clone(),
        token: viewer.initial(),
    }
    .save(&Path::new(dir).join("watch.json"))?;
    let mut watch: Option<Link> = None;
    for e in m.roster.entries() {
        let seat = e.slot + 1;
        let ticket = Ticket::new(seat)?;
        Invite {
            race: race.0,
            count: n,
            seat,
            cert: cert.clone(),
            token: ticket.initial(),
        }
        .save(&Path::new(dir).join(format!("{seat}.json")))?;
        tickets.push(ticket);
        seats.push(Seat::new(&m.roster, e.participant, POLICY)?);
        links.push(None);
    }
    println!("listen={addr} pin={}", transport::fingerprint(&cert));
    ready(addr);
    let lobby = Instant::now();
    a.begin_loading(0)?;
    let mut start = None;
    let mut cursor = 0;
    let mut times = Vec::with_capacity(12001);
    let mut resync_after = [0; 8];
    let mut next = Instant::now();
    loop {
        let begin = Instant::now();
        let t = a.steps();
        for _ in 0..4 {
            let Ok((h, p)) = pending.try_recv() else {
                break;
            };
            if h.seat == 0 {
                if h.loaded.check(&m).is_err() {
                    continue;
                }
                let Ok(token) = viewer.reclaim(0, &h.token, false, closed(&watch)) else {
                    continue;
                };
                let l = p.start(race, Some(token));
                if let Some((first, go)) = start {
                    l.send(Reliable::Start { first, go });
                    if t > 0 {
                        baseline(&l, &a, &seats, cursor);
                    }
                }
                watch = Some(l);
                continue;
            }
            let i = usize::from(h.seat - 1);
            let Some(ticket) = tickets.get_mut(i) else {
                continue;
            };
            if h.loaded.check(&m).is_err() {
                eprintln!("manifest rejected");
                continue;
            }
            let Ok(token) =
                ticket.reclaim(h.seat, &h.token, a.is_dnf(seats[i].id)?, closed(&links[i]))
            else {
                eprintln!("ticket rejected");
                continue;
            };
            let link = p.start(race, Some(token));
            if let Some(old) = links[i].take() {
                stats(&old, i + 1)
            }
            if let Some((first, go)) = start {
                link.send(Reliable::Start { first, go });
                if t > 0 {
                    link.send(Reliable::Baseline(Box::new(NetworkSnapshot::capture(
                        &a, &seats, i, cursor, true,
                    ))));
                }
            }
            links[i] = Some(link);
        }
        if let Some(l) = watch.as_mut() {
            if matches!(l.poll(), Some(Reliable::Saved)) {
                viewer.saved()
            }
        }
        if start.is_none() {
            for (link, ticket) in links.iter_mut().zip(&mut tickets) {
                if matches!(link.as_mut().and_then(Link::poll), Some(Reliable::Saved)) {
                    ticket.saved()
                }
            }
            let now = lobby.elapsed().as_millis() as u64 / 16;
            if a.loading_timeout(now)? {
                return Err("loading timeout".into());
            }
            if links
                .iter()
                .any(|v| v.as_ref().is_none_or(|l| l.conn.close_reason().is_some()))
            {
                sleep(TICK);
                continue;
            }
            for seat in &seats {
                if let Some(go) = a.loaded(now, race, seat.id, &m)? {
                    let first = now + 1;
                    start = Some((first, go));
                    for l in links.iter().flatten().chain(&watch) {
                        l.send(Reliable::Start { first, go });
                    }
                    println!("start first={first} go={go}");
                    next = Instant::now();
                }
            }
        }
        let mut inputs = vec![];
        for (i, l) in links.iter_mut().enumerate() {
            let Some(l) = l else { continue };
            if a.is_dnf(seats[i].id)? {
                continue;
            }
            let msg = l.poll();
            if matches!(msg, Some(Reliable::Saved)) {
                tickets[i].saved()
            }
            if t >= resync_after[i] && matches!(msg, Some(Reliable::Resync)) {
                resync_after[i] = t + 16;
                if t > 0 {
                    l.send(Reliable::Baseline(Box::new(NetworkSnapshot::capture(
                        &a, &seats, i, cursor, true,
                    ))));
                }
            }
            for _ in 0..8 {
                let Some(b) = l.packet() else { break };
                seats[i].receive(&b);
            }
            inputs.extend(seats[i].due()?);
        }
        a.advance(race, start.unwrap().0 + u64::from(t), &inputs)?;
        for seat in &mut seats {
            seat.commit()
        }
        for e in a.events() {
            cursor = e.id;
            for l in links.iter().flatten().chain(&watch) {
                l.send(Reliable::Gate(Event::from(e)));
            }
        }
        if let Some(l) = &watch {
            if t == 0 {
                baseline(l, &a, &seats, cursor);
            } else if a.steps() % 3 == 0 {
                let s = NetworkSnapshot::capture(&a, &seats, 0, cursor, false);
                if let Ok(bytes) = s.fit(race, l.conn.max_datagram_size().unwrap_or(0).min(MTU)) {
                    l.datagram(bytes)
                }
            }
        }
        if a.steps() % 3 == 0 {
            for (i, l) in links.iter().enumerate() {
                if let Some(l) = l {
                    if !a.is_dnf(seats[i].id)? {
                        // Leave room for QUIC headers even before path MTU discovery.
                        let budget = l.conn.max_datagram_size().unwrap_or(0).min(MTU);
                        let snap = NetworkSnapshot::capture(&a, &seats, i, cursor, false);
                        if let Ok(bytes) = snap.fit(race, budget) {
                            l.datagram(bytes);
                        }
                    }
                }
            }
        }
        times.push((begin.elapsed().as_micros(), next.elapsed().as_micros()));
        if a.phase() == Phase::Settling {
            break;
        }
        if t >= 12000 {
            return Err("race timeout".into());
        }
        next += TICK;
        sleep(next.saturating_duration_since(Instant::now()));
    }
    times.sort_unstable();
    let pct = [50, 95, 99, 100].map(|p| times[(times.len() * p).div_ceil(100) - 1].0);
    println!(
        "host_us={pct:?} over16={}",
        times.iter().filter(|v| v.0 > 16000).count()
    );
    let results = a.pending().ok_or("missing result")?;

    let receipt = store.commit(results.clone())?;
    if receipt != store.commit(results)? {
        return Err("duplicate settlement".into());
    }
    let result = Finish::from(a.acknowledge(receipt)?.results());
    println!("result={}", serde_json::to_string(&result)?);
    for l in links.iter().flatten().chain(&watch) {
        l.send(Reliable::Result(result.clone()));
        l.send(Reliable::Receipt(result.clone()));
    }
    links.push(watch);
    let limit = Instant::now() + Duration::from_secs(5);
    while Instant::now() < limit && links.iter().any(Option::is_some) {
        for (i, slot) in links.iter_mut().enumerate() {
            if let Some(l) = slot {
                if matches!(l.poll(), Some(Reliable::Receipt(r)) if r == result)
                    || l.conn.close_reason().is_some()
                {
                    stats(l, if i == seats.len() { 0 } else { i + 1 });
                    *slot = None;
                }
            }
        }
        sleep(Duration::from_millis(5));
    }
    Ok(times)
}
pub fn client() -> Outcome<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let [_, addr, track, data, file, pin] = args.as_slice() else {
        return Err("direct-client IP:PORT TRACK DATA INVITE_JSON SHA256".into());
    };
    let mut invite: Invite = serde_json::from_slice(&std::fs::read(file)?)?;
    let race = RaceId(invite.race);
    let (mut p, a) = prepare(data, track, invite.count, race)?;
    let m = a.manifest();
    let watching = invite.seat == 0;
    let id = ParticipantId(invite.seat as u64);
    let rt = runtime()?;
    let hello = Hello {
        seat: invite.seat,
        token: invite.token,
        loaded: Agreement::from(m),
    };
    let (_ep, mut l, token) = rt.block_on(transport::connect(
        addr.parse()?,
        &invite.cert,
        pin,
        race,
        hello,
    ))?;
    invite.token = token;
    invite.save(Path::new(file))?;
    l.send(Reliable::Saved);
    if watching {
        return spectate(&rt, l, race);
    }
    let mut pred = Prediction::new(&mut p, m, id)?;
    let mut clock = None;
    let mut commands = VecDeque::new();
    let mut prior = Action::default();
    let mut cursor = EventCursor::default();
    let mut corrections = vec![];
    let mut bases = 0;
    let mut result = None;
    let mut waiting = false;
    let mut latest = 0;
    let mut retired = false;
    loop {
        while let Some(msg) = l.poll() {
            match msg {
                Reliable::Start { first, go } => {
                    println!("start first={first} go={go}");
                    clock = Some(Instant::now())
                }
                Reliable::Gate(e) => {
                    cursor.admit(e.id);
                }
                Reliable::Baseline(s) => {
                    pred.baseline(&mut p, m, &s)?;
                    prior = Action::from_mask(s.held);
                    cursor.admit(s.cursor);
                    commands.clear();
                    latest = s.end;
                    clock = Some(Instant::now());
                    waiting = false;
                    bases += 1;
                    println!("baseline={latest}");
                }
                Reliable::Result(r) => result = Some(r),
                Reliable::Receipt(r) if result.as_ref() == Some(&r) => {
                    stats(&l, invite.seat.into());
                    println!(
                        "corrections={} sum_m={} max_m={} bases={bases}",
                        corrections.len(),
                        corrections.iter().sum::<f64>(),
                        corrections.iter().copied().fold(0., f64::max)
                    );
                    println!("result={}", serde_json::to_string(&r)?);
                    l.send(Reliable::Receipt(r));
                    rt.block_on(async {
                        let _ = tokio::time::timeout(Duration::from_secs(5), l.conn.closed()).await;
                    });
                    return Ok(());
                }
                _ => return Err("unexpected server message".into()),
            }
        }
        if let Some(e) = l.conn.close_reason() {
            return Err(e.into());
        }
        while let Some(b) = l.packet() {
            if waiting || clock.is_none() {
                continue;
            }
            let s: NetworkSnapshot = decode(race, &b)?;
            let me = s.cars.get(id.0 as usize - 1).ok_or("missing car")?;
            retired = me.3;
            // A late wake-up may leave the authority a few steps ahead.
            // Fill the gap before reconciliation so queued packets can
            // catch up without recursively replaying full baselines.
            if s.end > pred.steps() && s.end - pred.steps() <= 18 {
                while pred.steps() < s.end {
                    pred.predict(None)?;
                }
            }
            match pred.reconcile(&s)? {
                Correction::NeedBaseline => {
                    l.send(Reliable::Resync);
                    waiting = true;
                    continue;
                }
                Correction::Stale => continue,
                Correction::Replayed(d) => corrections.push(d),
                Correction::Verified => (),
            }
            commands.retain(|&(_, seq, _)| seq > me.2);
            latest = s.end;
            clock = Some(Instant::now());
        }
        if let Some(at) = clock {
            let target = latest + l.ahead() + (at.elapsed().as_millis() / 16).min(32) as u32;
            while !waiting && !retired && pred.steps() < target {
                let t = pred.steps();
                let x = if t == 0 {
                    0.
                } else {
                    let obs = pred.observe()?;
                    obs.ahead[1]
                        .or(obs.ahead[0])
                        .or(obs.ahead[2])
                        .unwrap_or_default()[0]
                };
                let held = Action {
                    forward: true,
                    left: x > 2.,
                    right: x < -2.,
                    ..Default::default()
                };
                let mut buf = [InputEdge::default(); 8];
                let c = Controls::from_edges(held, held.edges(prior, &mut buf))?;
                prior = held;
                pred.predict(Some(c.clone()))?;
                commands.push_back((t, u64::from(t) + 1, c));
                if commands.len() > REDUNDANCY {
                    commands.pop_front();
                }
                l.datagram(encode(
                    race,
                    &Inputs {
                        participant: id.0,
                        rows: commands.iter().cloned().collect(),
                    },
                )?);
            }
        }
        sleep(Duration::from_millis(2));
    }
}

// Start and Baseline are ordered together. The last completed authority tick
// is first + end - 1, so GO determines phase even on a late join.
fn spectate(rt: &tokio::runtime::Runtime, mut l: Link, race: RaceId) -> Outcome<()> {
    let mut start = None;
    let mut end = 0;
    let mut cursor = EventCursor::default();
    let mut result = None;
    loop {
        while let Some(msg) = l.poll() {
            match msg {
                Reliable::Start { first, go } => start = Some((first, go)),
                Reliable::Baseline(s) => {
                    let (first, go) = start.ok_or("missing start")?;
                    end = s.end;
                    cursor.admit(s.cursor);
                    println!(
                        "baseline={end} racing={} cursor={} cars={:?}",
                        first + u64::from(end) > go,
                        s.cursor,
                        s.cars
                    );
                }
                Reliable::Gate(e) => {
                    if cursor.admit(e.id) {
                        println!("gate={e:?}")
                    }
                }
                Reliable::Result(r) => result = Some(r),
                Reliable::Receipt(r) if result.as_ref() == Some(&r) => {
                    println!("result={}", serde_json::to_string(&r)?);
                    l.send(Reliable::Receipt(r));
                    rt.block_on(async {
                        let _ = tokio::time::timeout(Duration::from_secs(5), l.conn.closed()).await;
                    });
                    return Ok(());
                }
                _ => return Err("unexpected spectator message".into()),
            }
        }
        if let Some(e) = l.conn.close_reason() {
            return Err(e.into());
        }
        while let Some(b) = l.packet() {
            let s: NetworkSnapshot = decode(race, &b)?;
            if end != 0 && s.end > end {
                end = s.end;
                println!("snapshot={end} cars={:?}", s.cars);
            }
        }
        sleep(Duration::from_millis(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "P3563 and QUIC loopback"]
    fn m5_spectator_cannot_drive() -> Outcome<()> {
        let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
        let dir = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
        let path = dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            serve(
                "127.0.0.1:0",
                2,
                "village_R01",
                &data,
                path.to_str().unwrap(),
                |addr| tx.send(addr).unwrap(),
            )
        });
        let addr = rx.recv_timeout(Duration::from_secs(60))?;
        let rt = runtime()?;
        let mut p = crate::m3::load()?;
        let mut peers = vec![];
        for name in ["1", "2", "watch"] {
            let inv: Invite =
                serde_json::from_slice(&std::fs::read(dir.join(format!("{name}.json")))?)?;
            let race = RaceId(inv.race);
            let a = build(&mut p, 2, race)?;
            let h = Hello {
                seat: inv.seat,
                token: inv.token,
                loaded: Agreement::from(a.manifest()),
            };
            peers.push(rt.block_on(transport::connect(
                addr,
                &inv.cert,
                &transport::fingerprint(&inv.cert),
                race,
                h,
            ))?);
        }
        let race =
            RaceId(serde_json::from_slice::<Invite>(&std::fs::read(dir.join("watch.json"))?)?.race);
        let mut baseline = false;
        let mut attacked = false;
        let mut results = vec![None; 3];
        let until = Instant::now() + Duration::from_secs(20);
        while results.iter().any(Option::is_none) {
            assert!(Instant::now() < until);
            for (i, (_, link, _)) in peers.iter_mut().enumerate() {
                while let Some(m) = link.poll() {
                    match m {
                        Reliable::Baseline(s) if i == 2 => {
                            assert_eq!(s.cars.len(), 2);
                            assert_eq!(s.history.len(), s.end as usize);
                            baseline = true;
                        }
                        Reliable::Result(r) => results[i] = Some(r),
                        _ => (),
                    }
                }
                while let Some(b) = link.packet() {
                    let s: NetworkSnapshot = decode(race, &b)?;
                    assert!(s.cars.iter().all(|c| c.2 == 0));
                    if i == 2 && baseline {
                        let t = s.end + 5;
                        link.datagram(encode(
                            race,
                            &Inputs {
                                participant: 1,
                                rows: vec![(t, u64::from(t) + 1, Controls::default())],
                            },
                        )?);
                        attacked = true;
                    }
                }
            }
            sleep(Duration::from_millis(2));
        }
        assert!(attacked);
        assert!(results.iter().all(|r| r == &results[0]));
        assert_eq!(results[0].as_ref().unwrap().dnf, [1, 2]);
        drop(peers);
        server.join().unwrap()?;
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "soak.rs"]
mod soak;

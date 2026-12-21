use super::*;
use std::{
    process::Command,
    sync::{mpsc, Mutex},
    thread,
};

fn usage() -> (u64, f64) {
    let out = Command::new("ps")
        .args(["-p", &std::process::id().to_string(), "-o", "rss=,time="])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let mut fields = text.split_whitespace();
    let rss = fields.next().unwrap().parse().unwrap();
    let cpu = fields
        .next()
        .unwrap()
        .split(':')
        .fold(0., |v, s| v * 60. + s.parse::<f64>().unwrap());
    (rss, cpu)
}

#[test]
#[ignore = "release P3563 loopback load, ps"]
fn m5_capacity() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    std::fs::create_dir(&root)?;
    let mut p = crate::m3::load()?;
    let rt = runtime()?;
    // Include one tier beyond the 1 GiB planning budget in release.
    let tiers = if cfg!(debug_assertions) {
        &[1, 2, 4, 8, 16][..]
    } else {
        &[1, 2, 4, 8, 16, 32][..]
    };
    for &n in tiers {
        let (tx, rx) = mpsc::channel();
        let samples = Mutex::new(vec![]);
        let mut clients = vec![];
        let mut rooms = vec![];
        let (rss, cpu) = thread::scope(|scope| -> Outcome<_> {
            let job = scope.spawn(|| {
                run_rooms(0..n, |i| {
                    let path = root.join(format!("{n}-{i}"));
                    let times = serve(
                        &Rules::default(),
                        "127.0.0.1:0",
                        8,
                        "village_R01",
                        &data,
                        path.to_str().unwrap(),
                        |addr| tx.send((addr, path.clone())).unwrap(),
                    )?;
                    samples.lock().unwrap().extend(times);
                    Ok(())
                })
            });
            for _ in 0..n {
                let (addr, path) = rx.recv_timeout(Duration::from_secs(60))?;
                let inv: Invite = serde_json::from_slice(&std::fs::read(path.join("1.json"))?)?;
                let race = RaceId(inv.race);
                let m = build(&mut p, 8, race)?.manifest().clone();
                rooms.push((addr, path, race, m));
            }
            // Admit the last seat across all rooms in one round.
            for i in 1..=8 {
                for (addr, path, race, m) in &rooms {
                    let inv: Invite =
                        serde_json::from_slice(&std::fs::read(path.join(format!("{i}.json")))?)?;
                    let hello = Hello {
                        seat: i,
                        token: inv.token,
                        loaded: Agreement::from(m),
                    };
                    let (ep, l, _) = rt.block_on(transport::connect(
                        *addr,
                        &inv.cert,
                        &transport::fingerprint(&inv.cert),
                        *race,
                        hello,
                    ))?;
                    l.send(Reliable::Saved);
                    clients.push((ep, l, *race, i, None, 0, false));
                }
            }
            let mut next = Instant::now();
            let mut start = None;
            let mut usage_sample = None;
            let mut acked = 0;
            for t in 0..1300 {
                if t == 60 {
                    start = Some((Instant::now(), usage().1));
                }
                if t == 340 {
                    let (at, c) = start.unwrap();
                    let (rss, cpu) = usage();
                    usage_sample = Some((rss, (cpu - c) * 100. / at.elapsed().as_secs_f64()));
                }
                for (_, l, race, i, clock, ack, done) in &mut clients {
                    while let Some(msg) = l.poll() {
                        match msg {
                            Reliable::Start { .. } => *clock = Some((t, 0)),
                            Reliable::Receipt(r) => {
                                assert_eq!(r.dnf.len(), 8);
                                l.send(Reliable::Receipt(r));
                                *done = true;
                                acked += 1;
                            }
                            _ => (),
                        }
                    }
                    while let Some(b) = l.packet() {
                        let s: NetworkSnapshot = decode(*race, &b)?;
                        *ack = (*ack).max(s.cars[*i as usize - 1].2);
                        *clock = Some((t, s.end));
                    }
                    if let Some((first, base)) = *clock {
                        let step = base + t - first + 6u32;
                        if step < 400 {
                            let c = Controls(
                                Action {
                                    forward: true,
                                    ..Default::default()
                                }
                                .mask(),
                                vec![],
                            );
                            l.datagram(encode(
                                *race,
                                &Inputs {
                                    participant: u64::from(*i),
                                    rows: (step - 3..=step)
                                        .map(|s| (s, u64::from(s) + 1, c.clone()))
                                        .collect(),
                                },
                            )?);
                        }
                    }
                }
                if acked == clients.len() {
                    break;
                }
                next += TICK;
                sleep(next.saturating_duration_since(Instant::now()));
            }
            assert!(clients.iter().all(|c| c.5 > 300 && c.6));
            job.join().unwrap()?;
            Ok(usage_sample.unwrap())
        })?;
        let mut times = samples.into_inner().unwrap();
        times.sort_unstable();
        let pct = [50, 95, 99, 100].map(|p| times[(times.len() * p).div_ceil(100) - 1].0);
        let over = times.iter().filter(|v| v.0 > 16000).count();
        let late = times.iter().filter(|v| v.1 > 16000).count();
        println!("CAP rooms={n} samples={} us={pct:?} over={over} late={late} rss_kib={rss} cpu={cpu:.1}",times.len());
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
#[ignore = "P3563 fixed-step lifecycle, ps"]
fn m5_100_races() -> Outcome<()> {
    let mut p = crate::m3::load()?;
    let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let mut wal = wal::Wal::open(&path)?;
    let mut rooms = BTreeMap::new();
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let mut rss = vec![];
    for id in 1..=100 {
        let race = RaceId(id);
        let count = 2 + (id % 7) as u8;
        let mut a = build(&mut p, count, race)?;
        let m = a.manifest().clone();
        let mut seats = vec![];
        a.begin_loading(0)?;
        for e in m.roster.entries() {
            seats.push(Seat::new(&m.roster, e.participant, POLICY)?);
            a.loaded(0, race, e.participant, &m)?;
        }
        rooms.insert(id, (a, seats));
        let (a, seats) = rooms.get_mut(&id).unwrap();
        let mut cursor = 0;
        for t in 0..600u32 {
            let mut inputs = vec![];
            for s in seats.iter_mut() {
                if t < 210 {
                    let c = Controls(
                        Action {
                            forward: true,
                            ..Default::default()
                        }
                        .mask(),
                        vec![],
                    );
                    assert!(s.receive(&encode(
                        race,
                        &Inputs {
                            participant: s.id.0,
                            rows: vec![(t, u64::from(t) + 1, c)]
                        }
                    )?));
                }
                inputs.extend(s.due()?);
            }
            a.advance(race, u64::from(t) + 1, &inputs)?;
            for s in seats.iter_mut() {
                s.commit()
            }
            for e in a.events() {
                cursor = e.id;
            }
            if t % 3 == 0 {
                for i in 0..seats.len() {
                    tx.try_send(
                        NetworkSnapshot::capture(a, seats, i, cursor, false).datagram(race)?,
                    )?;
                }
                for _ in 0..count {
                    std::hint::black_box(rx.try_recv()?);
                }
            }
            if a.phase() == Phase::Settling {
                break;
            }
        }
        let r = wal.commit(a.pending().ok_or("missing settlement")?)?;
        assert_eq!(a.acknowledge(r)?.results().dnf.len(), count as usize);
        assert_eq!(a.phase(), Phase::Settled);
        rooms.remove(&id);
        assert!(rooms.is_empty() && rx.is_empty());
        if id % 10 == 0 {
            let mem = usage().0;
            let receipts = wal.receipts().count();
            let cars: usize = rooms.values().map(|(a, _)| a.frames().len()).sum();
            println!(
                "SOAK races={id} rss_kib={mem} rooms={} cars={cars} queued={} receipts={receipts}",
                rooms.len(),
                rx.len()
            );
            assert_eq!(receipts, id as usize);
            rss.push(mem);
        }
    }
    assert!(rss[9] < rss[1] + 32 * 1024, "idle RSS grew by 32 MiB");
    drop(wal);
    assert_eq!(wal::Wal::open(&path)?.receipts().count(), 100);
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
#[ignore = "P3563 isolated room clocks"]
fn m5_room_isolation() -> Outcome<()> {
    let (notify, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let result = run_rooms(0..2, |i| {
        if i == 0 {
            // Stall the writer until the other room advances, then fail.
            wait.lock().unwrap().recv_timeout(Duration::from_secs(30))?;
            return Err("disk unavailable".into());
        }
        let mut a = build(&mut crate::m3::load()?, 2, RaceId(42))?;
        let m = a.manifest().clone();
        a.begin_loading(0)?;
        for e in m.roster.entries() {
            a.loaded(0, RaceId(42), e.participant, &m)?;
        }
        let mut seat = Seat::new(&m.roster, ParticipantId(1), POLICY)?;
        assert!(!seat.receive(&encode(
            RaceId(41),
            &Inputs {
                participant: 1,
                rows: vec![(0, 1, Controls::default())]
            }
        )?));
        for t in 1..=50 {
            a.advance(RaceId(42), t, &[])?;
        }
        assert_eq!(a.steps(), 50);
        notify.send(())?;
        Ok(())
    });
    assert_eq!(result.unwrap_err().to_string(), "disk unavailable");
    Ok(())
}

// Count authorities and their rosters over the room thread lifetime.
static ACTIVE: Mutex<(usize, usize)> = Mutex::new((0, 0));
pub(super) struct ActiveRoom(usize);
impl ActiveRoom {
    pub(super) fn enter(cars: usize) -> Self {
        let mut counts = ACTIVE.lock().unwrap();
        counts.0 += 1;
        counts.1 += cars;
        Self(cars)
    }
}
impl Drop for ActiveRoom {
    fn drop(&mut self) {
        let mut counts = ACTIVE.lock().unwrap();
        counts.0 -= 1;
        counts.1 -= self.0;
    }
}

// Process-wide samples require --test-threads=1, as for m5_100_races.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "P3563 real-time QUIC room lifecycle, macOS ps and /dev/fd"]
fn m7_quic_lifecycle() -> Outcome<()> {
    let mut receipts = std::collections::BTreeSet::new();
    let mut samples = vec![];
    for round in 1..=50 {
        // The helper joins the room (dropping the authority and all cars),
        // checks drained peer queues and reopens the single-receipt WAL.
        let (race, queued) = tests::spectator_room()?;
        assert!(receipts.insert(race));
        let (rooms, cars) = *ACTIVE.lock().unwrap();
        assert_eq!((rooms, cars, queued), (0, 0, 0));
        if round % 10 == 0 {
            let out = Command::new("ps")
                .args(["-M", "-p", &std::process::id().to_string()])
                .output()?;
            assert!(out.status.success());
            let threads = std::str::from_utf8(&out.stdout)?.lines().skip(1).count();
            let fds = std::fs::read_dir("/dev/fd")?.count();
            let rss = usage().0;
            println!("QUIC races={round} rss_kib={rss} fds={fds} threads={threads} rooms={rooms} cars={cars} queued={queued} receipts={}",receipts.len());
            samples.push((rss, fds, threads));
        }
    }
    let (rss, fds, threads) = samples[1];
    for &(mem, files, workers) in &samples[2..] {
        assert!(mem < rss + 32 * 1024 && files <= fds + 2 && workers <= threads + 2);
    }
    Ok(())
}

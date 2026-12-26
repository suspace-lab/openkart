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

// Linux reports the process high-water mark across tiers, including room
// preparation and settlement. Run this test in its own process.
#[cfg(target_os = "linux")]
fn memory_kib(path: &str, key: &str) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix(key))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

impl Deadlines {
    fn check_rooms(rooms: &[Vec<(u128, u128)>]) -> (Self, bool) {
        let mut worst = Self::default();
        let mut passed = !rooms.is_empty();
        for room in rooms {
            let deadlines = Self::measure(room);
            passed &= deadlines.meets_budget(room.len());
            worst.work = worst.work.max(deadlines.work);
            worst.late = worst.late.max(deadlines.late);
        }
        (worst, passed)
    }
}

#[test]
fn room_deadlines_do_not_average_away_a_slow_room() {
    let limit = TICK.as_micros();
    let mut samples = vec![(limit, limit); 651];
    samples[..6].fill((limit, limit + 1));
    assert!(Deadlines::measure(&samples).meets_budget(samples.len()));
    samples[6].1 += 1;
    assert!(!Deadlines::measure(&samples).meets_budget(samples.len()));
    samples[6] = (limit, limit);
    samples[0].0 += 1;
    assert!(!Deadlines::measure(&samples).meets_budget(samples.len()));
    // A second healthy room would hide the first room's slow step.
    let rooms = [samples, vec![(limit, limit); 651]];
    let (worst, passed) = Deadlines::check_rooms(&rooms);
    assert_eq!((worst.work, worst.late), (1, 6));
    assert!(!passed);
    let all = rooms.concat();
    assert!(Deadlines::measure(&all).meets_budget(all.len()));
    assert!(!Deadlines::check_rooms(&[vec![]]).1);
}

#[test]
#[ignore = "release P3563 loopback load, ps"]
fn m5_capacity() -> Outcome<()> {
    capacity("village_R01", false, Rules::default())
}

#[test]
#[ignore = "release P3563 dynamic loopback load, ps"]
fn m5_dynamic_capacity() -> Outcome<()> {
    // Match the eight-driver process test, including the fourth grid slot.
    let rules = Rules {
        contact: true,
        teams: Some([1, 2].repeat(4)),
        items: Some(ItemRules {
            seed: 683,
            boxes: vec![[539.3, 30.2, -638.59]],
        }),
        ..Rules::default()
    };
    capacity("desert_I01", true, rules)
}

#[derive(Default)]
struct LoadDriver {
    clock: Option<(u32, u32)>,
    baselines: u32,
    ack: u64,
    world: Option<World>,
    result: Option<Finish>,
    done: bool,
}

impl LoadDriver {
    fn snapshot(&mut self, t: u32, seat: u8, snapshot: NetworkSnapshot) {
        assert_eq!(snapshot.owner, u64::from(seat));
        assert_eq!(snapshot.cars.len(), 8);
        self.ack = self.ack.max(snapshot.cars[usize::from(seat - 1)].2);
        self.clock = Some((t, snapshot.end));
        self.world = snapshot.world;
    }
}

fn capacity(track: &str, dynamic: bool, rules: Rules) -> Outcome<()> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let kart = if dynamic {
        KART
    } else {
        crate::m3::STATIC_KART
    };
    let rules = rules.with_defaults(kart, CHARACTER);
    let mut p = PreparedRace::load(
        data.as_ref(),
        track,
        kart,
        CHARACTER,
        RaceOptions::new(LAPS),
        REGION,
    )?;
    println!("capacity track={track} dynamic={dynamic}");
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    std::fs::create_dir(&root)?;
    let rt = runtime()?;
    // Include one tier beyond the 1 GiB planning budget in release.
    let tiers = if cfg!(debug_assertions) {
        &[1, 2, 4, 8, 16][..]
    } else {
        &[1, 2, 4, 8, 16, 32][..]
    };
    let mut safe_rooms = 0;
    let mut within_budget = true;
    for &n in tiers {
        let (tx, rx) = mpsc::channel();
        let samples = Mutex::new(vec![]);
        let mut clients = vec![];
        let mut rooms = vec![];
        let (sample_kib, cpu) = thread::scope(|scope| -> Outcome<_> {
            let job = scope.spawn(|| {
                run_rooms(0..n, |i| {
                    let path = root.join(format!("{n}-{i}"));
                    let times = serve(
                        &rules,
                        "127.0.0.1:0",
                        8,
                        track,
                        Source::legacy(&data),
                        path.to_str().unwrap(),
                        &|addr| tx.send((addr, path.clone())).unwrap(),
                    )?;
                    samples.lock().unwrap().push(times);
                    Ok(())
                })
            });
            for _ in 0..n {
                let (addr, path) = rx.recv_timeout(Duration::from_secs(60))?;
                let inv: Invite = serde_json::from_slice(&std::fs::read(path.join("1.json"))?)?;
                let race = RaceId(inv.race);
                let m = configured(&mut p, 8, race, &rules)?.manifest().clone();
                assert_eq!(m.dynamic, dynamic);
                assert_eq!(requires_baselines(&m), dynamic);
                rooms.push((addr, path, race, m));
            }
            // Admit the last seat across all rooms in one round.
            for i in 1..=8 {
                for (addr, path, race, m) in &rooms {
                    let inv: Invite =
                        serde_json::from_slice(&std::fs::read(path.join(format!("{i}.json")))?)?;
                    let hello = Hello {
                        predict_grid: false,
                        render_grid: false,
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
                    clients.push((ep, l, *race, i, LoadDriver::default()));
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
                    #[cfg(target_os = "linux")]
                    if let Some(kib) = memory_kib("/proc/self/smaps_rollup", "AnonHugePages:") {
                        println!("MEM rooms={n} anon_huge_kib={kib}");
                    }
                }
                for (_, l, race, i, driver) in &mut clients {
                    while let Some(msg) = l.poll() {
                        match msg {
                            Reliable::Start { .. } => driver.clock = Some((t, 0)),
                            Reliable::Baseline(s) => {
                                assert!(dynamic && s.world.is_some() && s.ahead.is_some());
                                // No reconnects or resyncs. Expect step 1, every third
                                // step and the settlement frame, in reliable order.
                                let previous = driver.clock.unwrap().1;
                                assert_eq!(
                                    previous,
                                    match driver.baselines {
                                        0 => 0,
                                        1 => 1,
                                        n => (n - 1) * 3,
                                    }
                                );
                                assert!(s.end > previous);
                                driver.baselines += 1;
                                driver.snapshot(t, *i, *s);
                            }
                            Reliable::Result(r) => {
                                if dynamic {
                                    let world =
                                        driver.world.as_ref().ok_or("missing final world")?;
                                    assert_eq!(driver.clock.map(|(_, end)| end), Some(r.steps));
                                    assert_eq!(driver.baselines, 1 + r.steps.div_ceil(3));
                                    assert_eq!(world.ranked, r.ranked);
                                    assert_eq!(world.scores, r.teams);
                                    assert_eq!(world.teams, rules.teams);
                                    assert!(world.items.is_some());
                                }
                                driver.result = Some(r);
                            }
                            Reliable::Receipt(r) => {
                                assert_eq!(driver.result.as_ref(), Some(&r));
                                assert_eq!(r.dnf.len(), 8);
                                l.send(Reliable::Receipt(r));
                                driver.done = true;
                                acked += 1;
                            }
                            _ => (),
                        }
                    }
                    while let Some(b) = l.packet() {
                        assert!(!dynamic, "unexpected dynamic datagram");
                        driver.snapshot(t, *i, decode(*race, &b)?);
                    }
                    if let Some((first, base)) = driver.clock {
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
            assert!(clients
                .iter()
                .all(|(_, _, _, _, driver)| driver.ack > 300 && driver.done));
            job.join().unwrap()?;
            Ok(usage_sample.unwrap())
        })?;
        let rooms = samples.into_inner().unwrap();
        assert_eq!(rooms.len(), n);
        let (worst, all_passed) = Deadlines::check_rooms(&rooms);
        #[cfg(target_os = "linux")]
        let rss = memory_kib("/proc/self/status", "VmHWM:")
            .ok_or("missing peak RSS")?
            .max(sample_kib);
        #[cfg(not(target_os = "linux"))]
        let rss = sample_kib;
        let mut times: Vec<_> = rooms.into_iter().flatten().collect();
        times.sort_unstable();
        let pct = [50, 95, 99, 100].map(|p| times[(times.len() * p).div_ceil(100) - 1].0);
        let total = Deadlines::measure(&times);
        println!(
            "CAP rooms={n} samples={} us={pct:?} over={} late={} rss_kib={rss} cpu={cpu:.1} \
             max_room_over={} max_room_late={} sample_kib={sample_kib}",
            times.len(),
            total.work,
            total.late,
            worst.work,
            worst.late
        );
        // Measure at least two tiers. A faster later sample cannot erase
        // a failed lower tier. Stop before doubling past the memory budget.
        within_budget &= all_passed && rss <= 1024 * 1024 && total.meets_budget(times.len());
        if within_budget {
            safe_rooms = n;
        }
        if rss > 512 * 1024 || (!within_budget && n >= 2) {
            break;
        }
    }
    println!("CAP accepted_rooms={safe_rooms} rss_budget_mib=1024 late_pct=1 over_pct=0.1");
    std::fs::remove_dir_all(root)?;
    // The measurement is valid even on an undersized host. Deployment jobs
    // can supply their required capacity explicitly.
    if let Ok(minimum) = std::env::var("OPENKART_MIN_ROOMS") {
        assert!(
            safe_rooms >= minimum.parse::<usize>()?,
            "room budget not met"
        );
    }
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
    let mut physics = Vec::new();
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
            if count == 8 {
                physics.push(a.physics_time().as_micros());
            }
            for s in seats.iter_mut() {
                s.commit()
            }
            for e in a.events() {
                cursor = e.id;
            }
            if t % 3 == 0 {
                let update = Broadcast::new(a, seats, cursor, World::capture(a));
                for i in 0..seats.len() {
                    let snapshot = update.snapshot(a, Some(i), false, false);
                    if t == 0 || t == 21 {
                        assert_eq!(
                            snapshot,
                            NetworkSnapshot::capture(a, seats, i, cursor, false)
                        );
                    }
                    tx.try_send(snapshot.datagram(race)?)?;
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
    physics.sort_unstable();
    let p99 = physics[(physics.len() * 99).div_ceil(100) - 1];
    println!("PHYSICS cars=8 samples={} p99_us={p99}", physics.len());
    if !cfg!(debug_assertions) {
        assert!(p99 < 8000);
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

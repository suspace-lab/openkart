// Compile against each revision separately. See docs/p0-results.zh-CN.md.
use openkart_race_host::{action, InputEdge};
use openkart_rl::{Action, Env, PreparedRace, RaceOptions, Region, VecEnv, TICK_MS};
use std::{env, hint::black_box, time::Instant};
fn report(label: &str, mut v: Vec<u128>) {
    v.sort_unstable();
    let q = |p| v[(v.len() * p + 99usize) / 100 - 1] as f64 / 1000.;
    println!(
        "{label} n={} mean_us={:.2} p50_us={:.2} p95_us={:.2} p99_us={:.2}",
        v.len(),
        v.iter().sum::<u128>() as f64 / v.len() as f64 / 1000.,
        q(50usize),
        q(95),
        q(99)
    );
}
fn main() -> Result<(), String> {
    let args: Vec<_> = env::args().collect();
    let start = Instant::now();
    let mut race = PreparedRace::load(
        env::var("OPENKART_TEST_P3563_DATA").unwrap().as_ref(),
        &args[1],
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    println!(
        "track={} load_ms={:.2}",
        args[1],
        start.elapsed().as_secs_f64() * 1000.
    );
    let drive = Action::from_axes(0., 1.);
    let t = Instant::now();
    if args.len() > 2 {
        let n: usize = args[2].parse().unwrap();
        let mut batch = VecEnv::new(race, 4, 5000, n)?;
        println!(
            "threads={n} build_ms={:.2}",
            t.elapsed().as_secs_f64() * 1000.
        );
        batch.step_repeat(&[Action::default(); 4], 187)?;
        let mut samples = Vec::new();
        for _ in 0..10 {
            batch.reset_with_preroll(187)?;
            for _ in 0..100 {
                let a = Instant::now();
                let state = batch.step_repeat(&[drive; 4], 8)?;
                let ns = a.elapsed().as_nanos();
                assert!(state.statuses.iter().all(|s| s.advanced == 8));
                samples.push(ns);
            }
        }
        println!(
            "ticks_s={:.0}",
            3.2e13 / samples.iter().sum::<u128>() as f64
        );
        report("batch32", samples);
        return Ok(());
    }
    let mut full = race.session()?;
    println!(
        "session_ms={:.2} nodes={}",
        t.elapsed().as_secs_f64() * 1000.,
        full.track_scene_nodes
    );
    let t = Instant::now();
    let mut raw = race.rollout()?;
    println!("rollout_ms={:.2}", t.elapsed().as_secs_f64() * 1000.);
    let dynamic = match raw.snapshot() {
        Ok(_) => false,
        Err(e) if e == "Dynamic scenes cannot be checkpointed" => true,
        Err(e) => return Err(e),
    };
    let mut scene = if dynamic { Some(race.session()?) } else { None };
    let mut rl = Env::new(race, 5000)?;
    let (mut f, mut r, mut s, mut e) = (vec![], vec![], vec![], vec![]);
    let go = [InputEdge {
        action: action::FORWARD,
        down: true,
    }];
    for tick in 0..=987u32 {
        let now = f64::from(tick * TICK_MS);
        let input: &[_] = if tick == 188 { &go } else { &[] };
        // Replay the host's exact op 8 payload on an independent scene.
        if let Some(b) = &mut scene {
            let mut v = [0.; 36];
            v[..4].copy_from_slice(&[b.track_scene_nodes as f64, 0., now, 1.]);
            v[4..20].copy_from_slice(&[
                1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
            ]);
            for i in [20, 25, 30, 35] {
                v[i] = 1.;
            }
            v[32..35].copy_from_slice(&full.last.position);
            let t = Instant::now();
            b.engine
                .simulation_scene_resource(b.session, b.track_scene, 8, &v)
                .map_err(|err| err.to_string())?;
            if tick >= 188 {
                s.push(t.elapsed().as_nanos());
            }
        }
        let t = Instant::now();
        let obs = full.advance(now, input)?;
        let fd = t.elapsed().as_nanos();
        let t = Instant::now();
        let a = raw.advance(now, input)?;
        let rd = t.elapsed().as_nanos();
        assert_eq!(obs.position.map(f64::to_bits), a.position.map(f64::to_bits));
        assert_eq!(obs.velocity.map(f64::to_bits), a.velocity.map(f64::to_bits));
        if tick == 0 {
            continue;
        }
        let t = Instant::now();
        let step = rl.step(if tick >= 188 {
            drive
        } else {
            Action::default()
        })?;
        black_box(step.observation.row());
        let ed = t.elapsed().as_nanos();
        assert_eq!(
            step.observation.distance.to_bits(),
            (a.continuous_distance as f32).to_bits()
        );
        if tick >= 188 {
            f.push(fd);
            r.push(rd);
            e.push(ed);
        }
    }
    report("full", f);
    report("raw", r);
    report("env", e);
    if dynamic {
        report("scene", s);
    }
    let mut resets = Vec::new();
    let first = rl.reset_with_preroll(187)?;
    for _ in 0..15 {
        rl.step_repeat(drive, 8)?;
        let t = Instant::now();
        let step = rl.reset_with_preroll(187)?;
        resets.push(t.elapsed().as_nanos());
        assert_eq!(first, step);
    }
    report("preroll187", resets);
    Ok(())
}

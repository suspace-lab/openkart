use openkart_renderer::HeadlessRaceHost;
use openkart_runtime::host::{action, InputEdge, NativeSession};
use openkart_runtime::{GhostMode, Race, RaceMode, RaceOptions, SpeedGrade};
use std::path::{Path, PathBuf};

const P3563_ENV: &str = "OPENKART_TEST_P3563_DATA";
const P872_ENV: &str = "OPENKART_TEST_P872_DATA";

const TICK_MS: f64 = 1000.0 / 60.0;

fn pack_dir(env: &str) -> PathBuf {
    let path = std::env::var_os(env)
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("set {env} to the local Data directory before running this test"));
    assert!(
        path.is_dir(),
        "missing local pack for {env}: {}. Set {env} to the pack Data directory and rerun with --ignored.",
        path.display()
    );
    path
}

fn cross_y(a: [f64; 3], b: [f64; 3]) -> f64 {
    // Right-handed Y-up: (a x b).y = a.z * b.x - a.x * b.z.
    // Positive => counter-clockwise viewed from +Y => turning LEFT.
    // Negative => clockwise viewed from +Y => turning RIGHT.
    a[2] * b[0] - a[0] * b[2]
}

fn make_opts(speed: SpeedGrade) -> RaceOptions {
    let mut opts = RaceOptions::new(2);
    opts.speed = speed;
    opts.mode = RaceMode::TimeAttack;
    opts
}

fn read_words(
    session: &mut NativeSession<HeadlessRaceHost>,
    domain: u32,
    kind: u32,
    id: u32,
    offset: u32,
    count: u32,
) -> Vec<f64> {
    session
        .engine
        .simulation_read(session.session, domain, kind, id, offset, count)
        .expect("simulation buffer read")
}

fn verify_initial_io(
    session: &mut NativeSession<HeadlessRaceHost>,
    laps: u32,
    expected_camera_profile: f64,
    expected_p872_physics: f64,
    expected_start_offset: f64,
    expected_draft_tick: bool,
    expected_footprint: [f64; 2],
) -> ([f64; 3], f64) {
    // Step IO words from native-race-bootstrap: exact initial defaults.
    let step_io = read_words(session, 2, 0, 0, 0, 64);
    assert_eq!(step_io.len(), 64);
    assert_eq!(step_io[14], -1.0, "OBSTACLE_SNAPSHOT default");
    assert_eq!(step_io[15], -1.0, "MOVING_ROAD default");
    assert_eq!(step_io[16], -1.0, "PRIMARY_WHEEL_TRIANGLE default");
    assert_eq!(step_io[17], 0.0, "OBSTACLE_WHEEL_HIT default");
    assert_eq!(step_io[18], 0.0, "WHEEL_AUXILIARY default");
    assert_eq!(step_io[32], 0.0, "ROUTE_ACTOR default");
    assert!(step_io[40] > 100.0, "STATIC_TRIANGLE_COUNT populated");
    assert_eq!(step_io[41], 0.0, "PREVIOUS_ROAD_SURFACE default descriptor");
    assert_eq!(step_io[42], 0.0, "EVENT_COUNT default");
    assert_eq!(step_io[43], -1.0, "RAIL_WHEEL_TRIANGLE default");
    // Packet-configured collision scale words and raw height 1.0.
    assert_eq!(step_io[1], 1.0, "COLLISION_SCALE_X");
    assert_eq!(step_io[2], 1.0, "COLLISION_SCALE_Y");
    assert_eq!(step_io[3], 1.0, "COLLISION_HEIGHT rawHeight");
    for index in (4..14).chain(17..32).chain(33..40).chain([42usize].into_iter()).chain(44..64) {
        assert_eq!(
            step_io[index], 0.0,
            "unexpected step IO word {index}={}",
            step_io[index]
        );
    }

    // routeIO FINISH/START sections and lap target.
    let route_io = read_words(session, 3, 5, 0, 120, 5);
    assert_eq!(route_io[0], 0.0, "FINISH_SECTION = firstSection");
    assert_eq!(route_io[1], 60.0, "START_SECTION = lastSection");
    assert_eq!(route_io[2], f64::from(laps), "LAP_TARGET");
    assert_eq!(route_io[3], 0.0, "RULE_FLAGS");
    assert_eq!(route_io[4], 1.0, "ENABLE_FINAL_GATE");

    // Initial actor route state: seeded in lastSection with negative distance.
    let actor = read_words(session, 3, 6, 0, 0, 9);
    assert_eq!(actor[0], route_io[1], "actor section starts at START_SECTION");
    assert_eq!(actor[1], 0.0, "initial lap");
    assert!(actor[2] > 0.0, "initial local distance {}", actor[2]);
    assert!(actor[3] < 0.0, "completed distance starts negative {}", actor[3]);
    assert!(
        actor[4] < 0.0,
        "initial continuous distance must be negative, got {}",
        actor[4]
    );
    assert!(
        (actor[4] - ((actor[3] + actor[2]) as f32) as f64).abs() < 1e-5,
        "distance = completed + local"
    );

    // Kart tuning slots read back from buffer (1,0), including exact golden
    // footprint half extents from the kart model bounds (or overrides).
    let half_width = read_words(session, 1, 0, 0, 257, 2);
    assert!(
        half_width[0] > 0.0 && half_width[0] <= 0.98 + 1e-6,
        "rawHalfWidth clamps to 0.98, got {}",
        half_width[0]
    );
    assert_eq!(
        half_width[0], expected_footprint[0],
        "rawHalfWidth golden footprint"
    );
    assert_eq!(
        half_width[1], expected_footprint[1],
        "rawHalfLength golden footprint"
    );
    let camera_profile = read_words(session, 1, 0, 0, 348, 1)[0];
    assert_eq!(
        camera_profile, expected_camera_profile,
        "drivingCameraProfile slot 348"
    );
    let p872_physics = read_words(session, 1, 0, 0, 340, 1)[0];
    assert_eq!(p872_physics, expected_p872_physics, "p872Physics slot 340");
    let transform_force = read_words(session, 1, 0, 0, 265, 1)[0];
    assert_eq!(
        transform_force, expected_p872_physics,
        "p872Transform slot 265 follows the per-kart grade"
    );
    let camera_policy = read_words(session, 1, 0, 0, 270, 1)[0];
    assert_eq!(camera_policy, 0.0, "GRIP_MODE ordinary");
    let animal_time = read_words(session, 1, 0, 0, 334, 1)[0];
    assert!(animal_time >= 0.0, "ANIMAL_BOOSTER_TIME populated");
    // Resource-version contract: modern packs author draft-tick policy slots,
    // classic packs keep them disabled.
    let gauge_uses_draft = read_words(session, 1, 0, 0, 344, 1)[0];
    let draft_tick = read_words(session, 1, 0, 0, 345, 1)[0];
    if expected_draft_tick {
        assert_eq!(gauge_uses_draft, 1.0, "SPEED_GAUGE_USES_DRAFT_TICK");
        assert!(draft_tick > 0.0, "DRAFT_TICK populated from pack body");
    } else {
        assert_eq!(gauge_uses_draft, 0.0, "legacy pack has no draft-tick gate");
        assert_eq!(draft_tick, 0.0, "legacy pack has no draft tick");
    }
    assert!(
        (actor[4] - expected_start_offset).abs() < 0.05,
        "initial distance {:.3} should reflect {:.2} m start offset",
        actor[4],
        expected_start_offset
    );

    (actor[0..3].try_into().unwrap(), actor[4])
}

fn run_scripted_drive(
    client_dir: &Path,
    track: &str,
    kart: &str,
    character: &str,
    speed: SpeedGrade,
    expected_camera_profile: f64,
    expected_p872_physics: f64,
    expected_start_offset: f64,
    expected_draft_tick: bool,
    expected_footprint: [f64; 2],
) {
    let opts = make_opts(speed);

    // 1. Straight acceleration + ground contact + uprightness
    let race = Race::load_with_options(client_dir, track, kart, character, opts.clone())
        .expect("load race");
    let mut session = race.into_headless_session().expect("headless session");
    session.begin().expect("begin race");
    let spawn = session.advance(TICK_MS, &[]).expect("spawn tick").clone();
    let spawn_y = spawn.position[1];
    let spawn_fwd = spawn.forward;
    let (initial_section, initial_distance) = verify_initial_io(
        &mut session,
        opts.laps,
        expected_camera_profile,
        expected_p872_physics,
        expected_start_offset,
        expected_draft_tick,
        expected_footprint,
    );
    assert_eq!(spawn.section as f64, initial_section[0]);
    assert_eq!(spawn.lap, 1, "route lap observation is one-based");

    // Hold forward through the ~3s countdown (180 ticks) + ~2.3s racing.
    session
        .advance(
            2.0 * TICK_MS,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )
        .expect("start forward");
    for tick in 3..=320 {
        session
            .advance(tick as f64 * TICK_MS, &[])
            .expect("straight tick");
    }
    let straight = session.last.clone();
    let straight_wheels = session.wheel_hits();
    assert!(
        straight.elapsed_ms > 1500.0,
        "race timer should advance after countdown, got {} ms",
        straight.elapsed_ms
    );
    assert!(
        straight.speed_kmh > 100.0,
        "straight speed should exceed 100 km/h, got {:.1}",
        straight.speed_kmh
    );
    assert!(
        straight.continuous_distance > 35.0,
        "straight distance should exceed 35 m, got {:.2}",
        straight.continuous_distance
    );
    assert!(
        straight.continuous_distance > initial_distance + 30.0,
        "distance progresses from negative initial state ({initial_distance:.2} -> {:.2})",
        straight.continuous_distance
    );
    // Lap/checkpoint progression: the seeded last section must cross the finish
    // gate into section 0/1 and advance the route lap.
    let after_route = read_words(&mut session, 3, 6, 0, 0, 5);
    assert!(
        after_route[0] != initial_section[0],
        "route section must progress past the finish gate (was {}, now {})",
        initial_section[0],
        after_route[0]
    );
    assert!(
        after_route[1] >= 1.0,
        "route lap must advance across the start gate, got {}",
        after_route[1]
    );
    assert!(
        after_route[0] != initial_section[0],
        "route section must progress past the finish gate (was {}, now {})",
        initial_section[0],
        after_route[0]
    );
    assert!(
        straight.section > 0,
        "observation section should advance to a course section, got {}",
        straight.section
    );
    assert!(
        straight.lap >= 1 && after_route[1] >= 0.0,
        "lap/checkpoint state should advance"
    );
    assert!(
        straight.up[1] > 0.99,
        "kart must remain upright on straight road, up={:?}",
        straight.up
    );
    assert!(
        (straight.position[1] - spawn_y).abs() < 0.25,
        "tires must rest on asphalt without sinking: spawn_y={spawn_y:.4}, now_y={:.4}",
        straight.position[1]
    );
    assert!(
        straight.wheel_contact && straight_wheels.iter().all(|&h| h),
        "all 4 wheels should be grounded on asphalt, hits={straight_wheels:?}"
    );

    // 2. Turn LEFT from straight driving
    let before_left = straight.forward;
    session
        .advance(
            321.0 * TICK_MS,
            &[InputEdge {
                action: action::LEFT,
                down: true,
            }],
        )
        .expect("press left");
    for tick in 322..=355 {
        session
            .advance(tick as f64 * TICK_MS, &[])
            .expect("left tick");
    }
    let after_left = session.last.clone();
    let left_turn = cross_y(before_left, after_left.forward);
    assert!(
        left_turn > 0.05,
        "holding LEFT must turn kart LEFT (positive cross_y), got {left_turn:.4}"
    );
    assert!(
        after_left.up[1] > 0.98,
        "kart must stay upright turning left, up={:?}",
        after_left.up
    );

    // 3. Turn RIGHT from fresh straight driving (same starting state)
    let race_r =
        Race::load_with_options(client_dir, track, kart, character, opts.clone())
            .expect("load race right");
    let mut session_r = race_r.into_headless_session().expect("headless right");
    session_r.begin().expect("begin right");
    session_r.advance(TICK_MS, &[]).expect("spawn right");
    session_r
        .advance(
            2.0 * TICK_MS,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )
        .expect("start forward right");
    for tick in 3..=320 {
        session_r
            .advance(tick as f64 * TICK_MS, &[])
            .expect("straight right");
    }
    let before_right = session_r.last.forward;
    session_r
        .advance(
            321.0 * TICK_MS,
            &[InputEdge {
                action: action::RIGHT,
                down: true,
            }],
        )
        .expect("press right");
    for tick in 322..=355 {
        session_r
            .advance(tick as f64 * TICK_MS, &[])
            .expect("right tick");
    }
    let after_right = session_r.last.clone();
    let right_turn = cross_y(before_right, after_right.forward);
    assert!(
        right_turn < -0.05,
        "holding RIGHT must turn kart RIGHT (negative cross_y), got {right_turn:.4}"
    );
    assert!(
        after_right.up[1] > 0.98,
        "kart must stay upright turning right, up={:?}",
        after_right.up
    );

    // 4. Drift test (LEFT + DRIFT chord at speed)
    let race_d = Race::load_with_options(client_dir, track, kart, character, opts)
        .expect("load race drift");
    let mut session_d = race_d.into_headless_session().expect("headless drift");
    session_d.begin().expect("begin drift");
    session_d.advance(TICK_MS, &[]).expect("spawn drift");
    session_d
        .advance(
            2.0 * TICK_MS,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )
        .expect("start forward drift");
    for tick in 3..=320 {
        session_d
            .advance(tick as f64 * TICK_MS, &[])
            .expect("straight drift");
    }
    session_d
        .advance(
            321.0 * TICK_MS,
            &[
                InputEdge {
                    action: action::LEFT,
                    down: true,
                },
                InputEdge {
                    action: action::DRIFT,
                    down: true,
                },
            ],
        )
        .expect("start drift");
    let mut peak_gauge = 0.0_f64;
    for tick in 322..=365 {
        let obs = session_d
            .advance(tick as f64 * TICK_MS, &[])
            .expect("drift tick");
        peak_gauge = peak_gauge.max(obs.gauge_ratio);
    }
    let after_drift = session_d.last.clone();
    let drift_turn = cross_y(spawn_fwd, after_drift.forward);
    assert!(
        peak_gauge > 0.01,
        "LEFT+DRIFT chord at speed must charge boost gauge, got peak_gauge={peak_gauge:.4}"
    );
    assert!(
        after_drift.up[1] > 0.95,
        "kart must stay upright during drift, up={:?}",
        after_drift.up
    );
    assert!(
        drift_turn > 0.1,
        "drifting left must rotate heading left, got {drift_turn:.4}"
    );

    eprintln!(
        "VERIFIED [{track}/{kart}/{character}/{speed:?}]: straight={:.1} km/h dist={:.2}m y={:.4} (spawn={:.4}) wheels={:?} left_cross_y={:.4} right_cross_y={:.4} peak_gauge={:.3} drift_cross_y={:.4} elapsed={:.0}ms camera_profile={expected_camera_profile}",
        straight.speed_kmh,
        straight.continuous_distance,
        straight.position[1],
        spawn_y,
        straight_wheels,
        left_turn,
        right_turn,
        peak_gauge,
        drift_turn,
        after_drift.elapsed_ms,
    );
}

fn run_speed_tier(client_dir: &Path, kart: &str, character: &str, grade: SpeedGrade) -> f64 {
    let race = Race::load_with_options(client_dir, "village_R01", kart, character, make_opts(grade))
        .expect("load speed tier");
    let mut s = race.into_headless_session().expect("session");
    s.begin().unwrap();
    s.advance(TICK_MS, &[]).unwrap();
    s.advance(
        2.0 * TICK_MS,
        &[InputEdge {
            action: action::FORWARD,
            down: true,
        }],
    )
    .unwrap();
    for tick in 3..=360 {
        s.advance(tick as f64 * TICK_MS, &[]).unwrap();
    }
    s.last.speed_kmh
}

#[test]
fn speed_grade_baselines_match_clean_room_golden_rows() {
    let golden = [
        (SpeedGrade::Standard, "cn", 7, 2150.0, 0.75, 4300.0),
        (SpeedGrade::S0, "cn", 3, 1620.0, 0.7, 5050.0),
        (SpeedGrade::S1, "cn", 0, 1950.0, 0.735, 3970.0),
        (SpeedGrade::S2, "cn", 1, 2350.0, 0.7621, 4880.0),
        (SpeedGrade::S3, "cn", 2, 2900.0, 0.79, 6000.0),
        (SpeedGrade::S4, "cn", 4, 2150.0, 0.75, 1.0),
        (SpeedGrade::S5, "cn", 5, 1700.0, 0.15, 3970.0),
        (SpeedGrade::Infinite, "cn", 6, 1950.0, 0.735, 1.0),
        (SpeedGrade::S8, "cn", 8, 2150.0, 0.74, 4300.0),
        (SpeedGrade::Rookie, "cn-retro", 0, 2000.0, 0.74, 4000.0),
        (SpeedGrade::Beginner, "cn-retro", 1, 2000.0, 0.74, 4000.0),
        (SpeedGrade::L3, "cn-retro", 2, 2400.0, 0.763, 5000.0),
        (SpeedGrade::L2, "cn-retro", 3, 2500.0, 0.743, 5100.0),
        (SpeedGrade::L1, "cn-retro", 4, 2700.0, 0.772, 5550.0),
        (SpeedGrade::Pro, "cn-retro", 5, 3800.0, 0.81, 8000.0),
    ];
    for (grade, channel, speed, accel, drag, gauge) in golden {
        assert_eq!(grade.baseline_channel(), (channel, speed), "{grade:?}");
        let row = grade.baseline_json();
        assert_eq!(row["forwardAccel"], serde_json::json!(accel), "{grade:?}");
        assert_eq!(row["dragFactor"], serde_json::json!(drag), "{grade:?}");
        assert_eq!(row["driftMaxGauge"], serde_json::json!(gauge), "{grade:?}");
        assert_eq!(row["mass"], serde_json::json!(100.0), "{grade:?}");
    }
    // Expanded reference channel set resolves through the resource contract too.
    for (channel, max_speed) in [("cn", 8u8), ("cn-retro", 5u8), ("kr-retro", 5u8)] {
        for speed in 0..=max_speed {
            let row =
                openkart_resources::static_tables::speed_baselines::require_json(channel, speed)
                    .expect("channel row");
            assert!(row["fields"]["forwardAccel"].as_f64().unwrap() > 1000.0);
        }
    }
}

#[test]
#[ignore = "requires a local p3563 Data pack; set OPENKART_TEST_P3563_DATA and run with --ignored"]
fn p3563_scripted_driving_and_speed_tiers() {
    let dir = pack_dir(P3563_ENV);
    run_scripted_drive(
        &dir,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        3.0, // Standard uses the extended camera.
        0.0, // later engine grade keeps per-kart physics policy
        -0.05, // modern grid offset
        true,  // p3553 parameter contract
        [0.7826187610626221, 1.2764452695846558], // golden p3563 footprint
    );

    let slow = run_speed_tier(&dir, "dragonSaberX", "bazzi", SpeedGrade::S0);
    let fast = run_speed_tier(&dir, "dragonSaberX", "bazzi", SpeedGrade::S3);
    assert!(
        fast > slow + 15.0,
        "S3 ({fast:.1} km/h) must be significantly faster than S0 ({slow:.1} km/h)"
    );
    eprintln!("VERIFIED [P3563 speed tiers]: S0={slow:.1} km/h < S3={fast:.1} km/h");
}

#[test]
#[ignore = "requires a local p872 Data pack; set OPENKART_TEST_P872_DATA and run with --ignored"]
fn p872_scripted_driving_and_speed_tiers() {
    let dir = pack_dir(P872_ENV);
    run_scripted_drive(
        &dir,
        "village_R01",
        "practiceR4",
        "dao",
        SpeedGrade::L1,
        0.0,  // legacy BodyParam cars use policy grade 0
        1.0,  // classic p872 physics policy
        -0.5, // original start grid offset
        false, // p872/se2009 parameter contract
        [0.8075599670410156, 0.9008226990699768], // golden p872 footprint
    );

    let mut options = make_opts(SpeedGrade::L1);
    options.ghost = GhostMode::Best;
    // The embedded stock table includes practiceR4, but not practice4.
    let stock = Race::load_with_options(&dir, "village_R01", "practiceR4", "dao", options.clone())
        .expect("load P872 stock race");
    assert!(stock.physics_warning().is_none());
    let summary = stock.run_headless(300).expect("run P872 stock race");
    assert_eq!(summary.physics_source, Some("legacy_local_stock"));
    assert_eq!(summary.ghost, "best");

    let race = Race::load_with_options(&dir, "village_R01", "practice4", "dao", options)
        .expect("load P872 baseline race");
    assert!(race.physics_warning().is_some());
    let summary = race.run_headless(300).expect("run P872 baseline race");
    assert!(summary.elapsed_ms > 0 && summary.distance > 0.);
    assert_eq!(summary.physics_source, Some("legacy_client_baseline"));
    assert_eq!(summary.ghost, "off");
    assert_eq!(summary.ghost_status, "disabled for P872 client baseline");

    let slow = run_speed_tier(&dir, "practiceR4", "dao", SpeedGrade::Rookie);
    let fast = run_speed_tier(&dir, "practiceR4", "dao", SpeedGrade::L1);
    assert!(
        fast > slow + 10.0,
        "L1 ({fast:.1} km/h) must be significantly faster than Rookie ({slow:.1} km/h)"
    );
    eprintln!("VERIFIED [P872 speed tiers]: Rookie={slow:.1} km/h < L1={fast:.1} km/h");
}

fn load_session(
    client_dir: &Path,
    track: &str,
    kart: &str,
    character: &str,
    speed: SpeedGrade,
    mode: RaceMode,
    ghost: GhostMode,
) -> NativeSession<HeadlessRaceHost> {
    let mut opts = make_opts(speed);
    opts.mode = mode;
    opts.ghost = ghost;
    let race = Race::load_with_options(client_dir, track, kart, character, opts)
        .expect("load race session");
    let mut session = race.into_headless_session().expect("headless session");
    session.begin().expect("begin race");
    session
}

#[test]
fn runtime_race_api_rejects_unwired_modes_and_invalid_ghost_before_loading_pack() {
    let missing = Path::new("/tmp/openkart-runtime-missing-pack-data");
    for mode in [
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
        RaceMode::ItemSolo,
        RaceMode::ItemTeam,
    ] {
        let mut opts = make_opts(SpeedGrade::Standard);
        opts.mode = mode;
        let error = match Race::load_with_options(missing, "village_R01", "practiceR4", "dao", opts)
        {
            Ok(_) => panic!("unsupported mode must be rejected by the Race API"),
            Err(error) => error,
        };
        assert!(error.contains(mode.as_str()), "{error}");
        assert!(error.contains("supported modes: time-attack, infinite-boost"), "{error}");
    }
    // Explicit KSV playback fails loudly on a missing file before pack loading.
    let mut opts = make_opts(SpeedGrade::Standard);
    opts.ghost = GhostMode::Path(PathBuf::from("/tmp/openkart-missing-demo.ksv"));
    let error = match Race::load_with_options(missing, "village_R01", "practiceR4", "dao", opts) {
        Ok(_) => panic!("missing ghost file must fail loudly"),
        Err(error) => error,
    };
    assert!(error.contains("openkart-missing-demo.ksv"), "{error}");
    // `--ghost best` is now a real mode: it proceeds to pack loading and only
    // fails because this test's pack directory does not exist.
    let mut opts = make_opts(SpeedGrade::Standard);
    opts.ghost = GhostMode::Best;
    let error = match Race::load_with_options(missing, "village_R01", "practiceR4", "dao", opts) {
        Ok(_) => panic!("missing pack must fail"),
        Err(error) => error,
    };
    assert!(
        error.contains("openkart-runtime-missing-pack-data"),
        "{error}"
    );
    assert!(!error.contains("not supported"), "{error}");
    // Audio configuration is entirely absent from the runtime race options;
    // the CLI/config owner rejects any enabled audio flag before loading.
    let defaults = RaceOptions::new(3);
    assert_eq!(defaults.era, openkart_runtime::Era::Auto);
    assert_eq!(defaults.mode, RaceMode::TimeAttack);
    assert_eq!(defaults.ghost, GhostMode::Off);
}

#[test]
#[ignore = "requires a local p3563 Data pack; set OPENKART_TEST_P3563_DATA and run with --ignored"]
fn start_booster_countdown_and_infinite_boost_slot_readbacks() {
    let dir = pack_dir(P3563_ENV);
    // Start booster during countdown: holding throttle through the countdown
    // arms the start boost so boost seconds become positive after launch.
    let mut session = load_session(
        &dir,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        RaceMode::TimeAttack,
        GhostMode::Off,
    );
    session.advance(TICK_MS, &[]).expect("spawn tick");
    let mut peak_start_boost = 0.0_f64;
    let mut forward_held = false;
    for tick in 2..=230 {
        // Toggle throttle presses through the countdown so one forward edge
        // lands inside the authored start-booster window (+/-100 ms around GO),
        // then hold throttle for the launch.
        let mut edges = Vec::new();
        let want_forward = if tick < 110 {
            false
        } else if tick <= 210 {
            tick % 2 == 0
        } else {
            true
        };
        if want_forward != forward_held {
            forward_held = want_forward;
            edges.push(InputEdge {
                action: action::FORWARD,
                down: forward_held,
            });
        }
        let elapsed = session
            .advance(tick as f64 * TICK_MS, &edges)
            .expect("countdown tick")
            .elapsed_ms;
        let boost_seconds = read_words(&mut session, 1, 0, 0, 225, 1)[0];
        peak_start_boost = peak_start_boost.max(boost_seconds);
        if tick == 230 {
            assert!(elapsed > 100.0, "race should have launched, {elapsed}");
        }
    }
    assert!(
        peak_start_boost >= 0.5,
        "start booster must activate from throttle inside the countdown window, peak={peak_start_boost}"
    );
    session.end();

    // TimeAttack keeps the authored drift gauge and body booster duration.
    let mut time_attack = load_session(
        &dir,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        RaceMode::TimeAttack,
        GhostMode::Off,
    );
    time_attack.advance(TICK_MS, &[]).expect("time attack tick");
    let ta_slots = read_words(&mut time_attack, 1, 0, 0, 292, 18);
    let ta_gauge = ta_slots[0];
    let ta_drift_infinite = ta_slots[15];
    let ta_booster_time = read_words(&mut time_attack, 1, 0, 0, 309, 1)[0];
    assert!(ta_gauge > 1.0, "TimeAttack drift gauge authored value, got {ta_gauge}");
    assert_eq!(ta_drift_infinite, 0.0, "TimeAttack has no infinite drift charge");
    assert!(ta_booster_time > 0.0 && ta_booster_time < 2_000_000.0);
    time_attack.end();

    // Reference single-player InfiniteBoost sets only driftMaxGauge = 1 (slot
    // 292); normalBoosterTime (309) and drift charge (307) remain authored.
    let mut infinite = load_session(
        &dir,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        RaceMode::InfiniteBoost,
        GhostMode::Off,
    );
    infinite.advance(TICK_MS, &[]).expect("infinite boost tick");
    assert_eq!(read_words(&mut infinite, 1, 0, 0, 292, 1)[0], 1.0, "a[292] driftMaxGauge");
    assert_eq!(read_words(&mut infinite, 1, 0, 0, 307, 1)[0], 0.0, "a[307] drift infinite charge");
    assert_eq!(
        read_words(&mut infinite, 1, 0, 0, 309, 1)[0],
        ta_booster_time,
        "a[309] normalBoosterTime stays authored for InfiniteBoost"
    );
    // The race remains drivable in InfiniteBoost mode.
    infinite
        .advance(
            2.0 * TICK_MS,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )
        .expect("infinite boost forward");
    for tick in 3..=320 {
        infinite.advance(tick as f64 * TICK_MS, &[]).expect("infinite boost tick");
    }
    assert!(infinite.last.speed_kmh > 100.0, "InfiniteBoost drives normally");
    infinite.end();

    // N-1: Single-player S4 and Infinite speed grades never set a[307]
    // (DRIFT_INFINITE_CHARGE); they are authored via driftMaxGauge = 1
    // (and normalBoosterTime = 2_000_000 for Infinite).
    for (speed, mode, expected_booster_time) in [
        (SpeedGrade::S4, RaceMode::TimeAttack, None),
        (SpeedGrade::S4, RaceMode::InfiniteBoost, None),
        (SpeedGrade::Infinite, RaceMode::TimeAttack, Some(2_000_000.0)),
    ] {
        let mut grade_session = load_session(
            &dir,
            "village_R01",
            "dragonSaberX",
            "bazzi",
            speed,
            mode,
            GhostMode::Off,
        );
        grade_session.advance(TICK_MS, &[]).expect("grade tick");
        assert_eq!(
            read_words(&mut grade_session, 1, 0, 0, 292, 1)[0],
            1.0,
            "{speed:?}/{mode:?} driftMaxGauge must be 1.0"
        );
        assert_eq!(
            read_words(&mut grade_session, 1, 0, 0, 307, 1)[0],
            0.0,
            "{speed:?}/{mode:?} must leave a[307] (DRIFT_INFINITE_CHARGE) at 0.0"
        );
        if let Some(expected_time) = expected_booster_time {
            assert_eq!(
                read_words(&mut grade_session, 1, 0, 0, 309, 1)[0],
                expected_time,
                "{speed:?}/{mode:?} normalBoosterTime"
            );
        }
        grade_session.end();
    }
}

fn triangle_area_sq(a: &[f64], b: &[f64], c: &[f64]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let cx = ab[1] * ac[2] - ab[2] * ac[1];
    let cy = ab[2] * ac[0] - ab[0] * ac[2];
    let cz = ab[0] * ac[1] - ab[1] * ac[0];
    cx * cx + cy * cy + cz * cz
}

#[test]
#[ignore = "requires a local p3563 Data pack; set OPENKART_TEST_P3563_DATA and run with --ignored"]
fn dynamic_moving_road_and_event_tracks_load_and_step() {
    let dir = pack_dir(P3563_ENV);

    // 1. beach_R01: real authored track scene + 24 moving-road triangles +
    //    3 animated obstacles (36 triangles total).
    let mut beach = load_session(
        &dir,
        "beach_R01",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        RaceMode::TimeAttack,
        GhostMode::Off,
    );
    assert!(
        beach.track_scene_nodes > 10,
        "beach_R01 must bind a real authored track scene, not a 1-node stub (got {} nodes)",
        beach.track_scene_nodes
    );
    beach.advance(TICK_MS, &[]).expect("beach spawn");
    let dynamic_capacities = read_words(&mut beach, 7, 0, 0, 0, 5);
    assert_eq!(dynamic_capacities[0], 36.0, "obstacle snapshot capacity");
    assert_eq!(dynamic_capacities[1], 24.0, "moving road capacity");
    let obstacle_counts: Vec<usize> = dynamic_capacities[2..5]
        .iter()
        .map(|&v| v as usize)
        .collect();
    assert_eq!(
        obstacle_counts.iter().sum::<usize>(),
        36,
        "beach_R01 3 obstacles total 36 triangles: {obstacle_counts:?}"
    );
    assert!(obstacle_counts.iter().all(|&c| c > 0));

    // Moving road: real authored per-triangle matrix IDs and compact 9-stride locals.
    let moving_matrix_ids = read_words(&mut beach, 5, 5, 1, 0, 24);
    assert!(
        moving_matrix_ids
            .iter()
            .all(|&id| id > 0.0 && (id as usize) < beach.track_scene_nodes),
        "moving road matrixIds must be real authored scene node IDs: {moving_matrix_ids:?}"
    );
    let moving_locals = read_words(&mut beach, 5, 0, 1, 0, 24 * 9);
    for tri in 0..24 {
        let base = tri * 9;
        let area_sq = triangle_area_sq(
            &moving_locals[base..base + 3],
            &moving_locals[base + 3..base + 6],
            &moving_locals[base + 6..base + 9],
        );
        assert!(
            area_sq > 1e-6,
            "moving road triangle {tri} compact 9-stride local vertices are degenerate (area_sq={area_sq})"
        );
    }
    let moving_geom_initial = read_words(&mut beach, 5, 1, 1, 0, 24 * 18);
    for tri in 0..24 {
        let base = tri * 18;
        let area_sq = triangle_area_sq(
            &moving_geom_initial[base..base + 3],
            &moving_geom_initial[base + 3..base + 6],
            &moving_geom_initial[base + 6..base + 9],
        );
        assert!(
            area_sq > 1e-6,
            "moving road triangle {tri} initial world geometry is degenerate"
        );
    }

    // Obstacles: real authored matrix IDs, non-zero world-placed geometry,
    // real normals, radius, and center for all 3 obstacles (36 triangles).
    for (offset, &count) in obstacle_counts.iter().enumerate() {
        let owner_id = 2 + offset as u32;
        let obs_matrix_ids = read_words(&mut beach, 5, 5, owner_id, 0, count as u32);
        assert!(
            obs_matrix_ids
                .iter()
                .all(|&id| id > 0.0 && (id as usize) < beach.track_scene_nodes),
            "obstacle {owner_id} matrixIds must be real authored scene nodes: {obs_matrix_ids:?}"
        );
        let obs_locals = read_words(&mut beach, 5, 0, owner_id, 0, (count * 9) as u32);
        let obs_geom = read_words(&mut beach, 5, 1, owner_id, 0, (count * 18) as u32);
        let obs_state = read_words(&mut beach, 5, 4, owner_id, 0, 10);
        assert!(
            obs_state[1].is_finite() && obs_state[1] > 0.0,
            "obstacle {owner_id} radius must be positive: {}",
            obs_state[1]
        );
        let center_mag = obs_state[2].hypot(obs_state[4]).hypot(obs_state[3]);
        assert!(
            center_mag > 1.0,
            "obstacle {owner_id} center must be world-placed (not origin): {:?}",
            &obs_state[2..5]
        );
        assert_eq!(obs_state[6], 1.0, "obstacle {owner_id} prepared flag");
        for tri in 0..count {
            let lbase = tri * 9;
            assert!(
                triangle_area_sq(
                    &obs_locals[lbase..lbase + 3],
                    &obs_locals[lbase + 3..lbase + 6],
                    &obs_locals[lbase + 6..lbase + 9],
                ) > 1e-6,
                "obstacle {owner_id} tri {tri} local vertices degenerate"
            );
            let gbase = tri * 18;
            assert!(
                triangle_area_sq(
                    &obs_geom[gbase..gbase + 3],
                    &obs_geom[gbase + 3..gbase + 6],
                    &obs_geom[gbase + 6..gbase + 9],
                ) > 1e-6,
                "obstacle {owner_id} tri {tri} world geometry degenerate"
            );
            let normal_len = (obs_geom[gbase + 9].powi(2)
                + obs_geom[gbase + 10].powi(2)
                + obs_geom[gbase + 11].powi(2))
            .sqrt();
            assert!(
                (normal_len - 1.0).abs() < 1e-2,
                "obstacle {owner_id} tri {tri} normal must be unit length: {normal_len}"
            );
        }
    }

    beach
        .advance(
            2.0 * TICK_MS,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )
        .expect("beach forward");
    for tick in 3..=320 {
        beach.advance(tick as f64 * TICK_MS, &[]).expect("beach tick");
    }
    let moving_geom_after = read_words(&mut beach, 5, 1, 1, 0, 24 * 18);
    // Verify beach_R01's 24 moving-road triangles remain valid non-degenerate
    // world triangles across 6 distinct authored nodes, and all 3 obstacles
    // (36 triangles) actually move with non-zero velocity under their live PRS controllers!
    let unique_moving_nodes: std::collections::BTreeSet<u32> =
        moving_matrix_ids.iter().map(|&v| v as u32).collect();
    assert!(
        unique_moving_nodes.len() > 1,
        "beach_R01 moving road spans multiple real authored scene nodes: {unique_moving_nodes:?}"
    );
    for tri in 0..24 {
        let base = tri * 18;
        assert!(
            triangle_area_sq(
                &moving_geom_after[base..base + 3],
                &moving_geom_after[base + 3..base + 6],
                &moving_geom_after[base + 6..base + 9],
            ) > 1e-6,
            "beach_R01 moving road tri {tri} degenerate after stepping"
        );
    }
    for (offset, &count) in obstacle_counts.iter().enumerate() {
        let owner_id = 2 + offset as u32;
        let obs_geom_after = read_words(&mut beach, 5, 1, owner_id, 0, (count * 18) as u32);
        let max_motion = (0..count)
            .map(|tri| {
                let base = tri * 18 + 12;
                obs_geom_after[base]
                    .hypot(obs_geom_after[base + 1])
                    .hypot(obs_geom_after[base + 2])
            })
            .fold(0.0_f64, f64::max);
        assert!(
            max_motion > 0.1,
            "beach_R01 obstacle {owner_id} must move under its live PRS controller (max_motion={max_motion})"
        );
    }
    assert!(beach.last.elapsed_ms > 1500.0, "beach race timer advances");
    assert!(beach.last.speed_kmh > 80.0, "beach race drives over moving road");
    beach.end();

    // Verify beach_R02's PRS-animated moving road actually moves across ticks
    // and computes non-zero surfaceVelocity (geometry words 12..15).
    let mut beach2 = load_session(
        &dir,
        "beach_R02",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        RaceMode::TimeAttack,
        GhostMode::Off,
    );
    beach2.advance(TICK_MS, &[]).expect("beach_R02 spawn");
    let moving_id = read_words(&mut beach2, 2, 0, 0, 15, 1)[0];
    assert!(moving_id >= 0.0, "beach_R02 must register a moving road owner");
    let moving_owner = moving_id as u32;
    let moving_cap = read_words(&mut beach2, 7, 0, 0, moving_owner, 1)[0] as usize;
    assert!(moving_cap > 0, "beach_R02 moving road triangle count");
    let beach2_matrix_ids = read_words(&mut beach2, 5, 5, moving_owner, 0, moving_cap as u32);
    assert!(
        beach2_matrix_ids
            .iter()
            .all(|&id| id > 0.0 && (id as usize) < beach2.track_scene_nodes),
        "beach_R02 moving road matrixIds must be real authored scene nodes: {beach2_matrix_ids:?}"
    );
    let before = read_words(&mut beach2, 5, 1, moving_owner, 0, (moving_cap * 18) as u32);
    for tick in 2..=80 {
        beach2
            .advance(tick as f64 * TICK_MS, &[])
            .expect("beach_R02 tick");
    }
    let after = read_words(&mut beach2, 5, 1, moving_owner, 0, (moving_cap * 18) as u32);
    let max_pos_delta = (0..moving_cap)
        .map(|tri| {
            let base = tri * 18;
            (0..9)
                .map(|w| (after[base + w] - before[base + w]).abs())
                .fold(0.0_f64, f64::max)
        })
        .fold(0.0_f64, f64::max);
    let max_surface_vel = (0..moving_cap)
        .map(|tri| {
            let base = tri * 18 + 12;
            after[base]
                .hypot(after[base + 1])
                .hypot(after[base + 2])
        })
        .fold(0.0_f64, f64::max);
    assert!(
        max_pos_delta > 1.0 && max_surface_vel > 1.0,
        "beach_R02 moving road must move and compute surfaceVelocity (delta={max_pos_delta}, vel={max_surface_vel})"
    );
    eprintln!(
        "VERIFIED [beach_R02 moving road]: owner={moving_owner} tris={moving_cap} max_pos_delta={max_pos_delta:.4} max_surface_vel={max_surface_vel:.4}"
    );
    beach2.end();

    // 2. castle_I01: 4 authored event objects with real authored world
    //    placements, uploaded event state (domain 3 kind 7), and uploaded
    //    event geometry (domain 3 kind 8).
    let mut castle = load_session(
        &dir,
        "castle_I01",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        RaceMode::TimeAttack,
        GhostMode::Off,
    );
    assert!(
        castle.track_scene_nodes > 10,
        "castle_I01 must bind a real authored track scene"
    );
    let event_capacities = read_words(&mut castle, 8, 0, 0, 0, 4);
    assert_eq!(event_capacities.len(), 4, "four admitted event owners");
    for (event_id, &cap) in event_capacities.iter().enumerate() {
        let tri_count = cap as usize;
        assert!(tri_count > 0, "event {event_id} must have triangles");
        let state = read_words(&mut castle, 3, 7, event_id as u32, 0, 6);
        assert_eq!(
            state[0], 1.0,
            "event {event_id} initial armed state must be uploaded to domain 3 kind 7"
        );
        let geom = read_words(&mut castle, 3, 8, event_id as u32, 0, (tri_count * 9) as u32);
        let mut max_world_mag = 0.0_f64;
        for tri in 0..tri_count {
            let base = tri * 9;
            let area_sq = triangle_area_sq(
                &geom[base..base + 3],
                &geom[base + 3..base + 6],
                &geom[base + 6..base + 9],
            );
            assert!(
                area_sq > 1e-6,
                "castle_I01 event {event_id} tri {tri} uploaded world geometry degenerate"
            );
            for corner in 0..3 {
                let p = &geom[base + corner * 3..base + corner * 3 + 3];
                max_world_mag = max_world_mag.max(p[0].hypot(p[2]).hypot(p[1]));
            }
        }
        assert!(
            max_world_mag > 10.0,
            "castle_I01 event {event_id} must be placed at real authored track world coordinates, got max_mag={max_world_mag}"
        );
    }
    castle.advance(TICK_MS, &[]).expect("castle spawn");
    castle
        .advance(
            2.0 * TICK_MS,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )
        .expect("castle forward");
    for tick in 3..=320 {
        castle.advance(tick as f64 * TICK_MS, &[]).expect("castle tick");
    }
    assert!(castle.last.elapsed_ms > 1500.0, "castle race timer advances");
    assert!(castle.last.speed_kmh > 80.0, "castle race drives with events");
    castle.end();

    // 3. N-2: mine_I08 uses unknown rail descriptor "donarispeed", which must
    //    fall back to rail.bml's authored defaultConfig and step cleanly.
    let mut mine = load_session(
        &dir,
        "mine_I08",
        "dragonSaberX",
        "bazzi",
        SpeedGrade::Standard,
        RaceMode::TimeAttack,
        GhostMode::Off,
    );
    mine.advance(TICK_MS, &[]).expect("mine_I08 spawn");
    mine.advance(
        2.0 * TICK_MS,
        &[InputEdge {
            action: action::FORWARD,
            down: true,
        }],
    )
    .expect("mine_I08 forward");
    for tick in 3..=240 {
        mine.advance(tick as f64 * TICK_MS, &[])
            .expect("mine_I08 tick");
    }
    assert!(mine.last.elapsed_ms > 500.0, "mine_I08 race timer advances");
    assert!(mine.last.speed_kmh > 50.0, "mine_I08 drives cleanly on rail defaultConfig");
    mine.end();
}

#[test]
#[ignore = "requires a local p3563 Data pack; set OPENKART_TEST_P3563_DATA and run with --ignored"]
fn p3563_headless_best_ghost_requires_finish_and_loads_from_local_store() {
    let dir = pack_dir(P3563_ENV);
    let temp = std::env::temp_dir().join(format!(
        "openkart-best-ghost-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let previous = std::env::var_os(openkart_runtime::host::ghost::GHOST_DIR_ENV);
    std::env::set_var(openkart_runtime::host::ghost::GHOST_DIR_ENV, &temp);
    let mut opts = make_opts(SpeedGrade::Standard);
    opts.laps = 1;
    opts.ghost = GhostMode::Best;
    let race = Race::load_with_options(&dir, "village_R01", "dragonSaberX", "bazzi", opts.clone())
        .expect("load race with best ghost");
    let mut session = race.into_headless_session().expect("headless session");
    session.begin().expect("begin race");
    let legacy = openkart_runtime::host::ghost::CompetitionIdentity::new(
        "p3553",
        "village_R01",
        SpeedGrade::Standard,
        1,
        RaceMode::TimeAttack,
    );
    let identity = legacy.clone().with_driving_rules(opts.era);
    let peak = legacy.clone().with_driving_rules(openkart_runtime::Era::Peak);
    let modern = legacy
        .clone()
        .with_driving_rules(openkart_runtime::Era::Modern);
    assert_eq!(identity.path().unwrap(), modern.path().unwrap());
    assert_ne!(identity.path().unwrap(), peak.path().unwrap());
    let mut recorder =
        openkart_runtime::host::ghost::BestRecorder::new(identity.clone(), "village_R01");
    let mut forward = false;
    for tick in 1..=420 {
        let mut edges = Vec::new();
        if !forward {
            forward = true;
            edges.push(InputEdge {
                action: action::FORWARD,
                down: true,
            });
        }
        let obs = session
            .advance(f64::from(tick) * TICK_MS, &edges)
            .expect("drive tick")
            .clone();
        recorder
            .arm_before_start(&mut session, &obs)
            .expect("arm ghost recorder");
        if recorder.is_recording() && tick >= 320 {
            break;
        }
    }
    assert!(
        recorder.is_recording(),
        "recorder must bind during the countdown"
    );
    for tick in 321..=520 {
        session
            .advance(f64::from(tick) * TICK_MS, &[])
            .expect("recorded tick");
    }
    assert!(
        !session.last.finished,
        "straight drive does not finish a lap"
    );
    assert!(recorder
        .finish_and_save(&mut session)
        .expect("reject incomplete ghost")
        .is_none());
    assert!(identity.load_best().unwrap().is_none());

    session.end();
    let race = Race::load_with_options(&dir, "village_R01", "dragonSaberX", "bazzi", opts.clone())
        .expect("load a fresh race");
    let mut session = race.into_headless_session().expect("headless session");
    session.begin().expect("begin race");
    let mut recorder =
        openkart_runtime::host::ghost::BestRecorder::new(identity.clone(), "village_R01");
    for tick in 1..=540 {
        let edges = [InputEdge { action: action::FORWARD, down: true }];
        let edges = if tick == 1 { &edges[..] } else { &[] };
        let obs = session.advance(f64::from(tick) * TICK_MS, edges)
            .expect("recorded tick").clone();
        recorder.arm_before_start(&mut session, &obs).expect("arm before GO");
    }
    // Seed the route state after the final gate, then let the native race
    // lifecycle publish its actual finish action and terminal recorder pose.
    session
        .engine
        .simulation_write(session.session, 3, 6, 0, 1, &[2.])
        .unwrap();
    let finish = session.advance(541. * TICK_MS, &[]).unwrap().clone();
    assert!(finish.finished && finish.elapsed_ms > 0.);
    let saved = recorder
        .finish_and_save(&mut session)
        .unwrap()
        .expect("persist completed ghost");
    assert_eq!(saved.best_time_ms, finish.elapsed_ms.round() as i64);
    let playback = identity.load_best().unwrap().expect("reload complete best");
    assert!(legacy.load_best().unwrap().is_none());
    assert!(peak.load_best().unwrap().is_none());
    assert!(peak.import(&identity.path().unwrap()).is_err());
    assert!(modern.load_best().unwrap().is_some());
    assert_eq!(playback.best_time_ms(), saved.best_time_ms);
    assert!(playback.samples() > 2);
    session.end();

    let second = Race::load_with_options(&dir, "village_R01", "dragonSaberX", "bazzi", opts)
        .expect("load race with saved best ghost");
    let summary = second.run_headless(10).expect("short second run");
    assert!(summary.ghost_status.contains("loaded local best ghost"));
    std::env::remove_var(openkart_runtime::host::ghost::GHOST_DIR_ENV);
    if let Some(previous) = previous {
        std::env::set_var(openkart_runtime::host::ghost::GHOST_DIR_ENV, previous);
    }
    let _ = std::fs::remove_dir_all(temp);
}

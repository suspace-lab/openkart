use super::*;
use crate::{
    session::{trace_action, Action, Observation},
    world_session::content::fixture,
    InputEdge, PreparedRace, TICK_MS,
};
use openkart_content::Collection;

// Two ramps beyond the ring. Their normalized Y values are exactly the
// inclusive road threshold in f32 and the next smaller float, respectively.
pub(crate) const EDGE: f64 = 3.5073885917663574;
pub(crate) const STEEP: f64 = 3.5073893070220947;
pub(crate) fn ramps(road: f64, wall: f64) -> (tempfile::TempDir, PathBuf) {
    crate::world_session::content::fixture_with(&format!(
        r#"
def ramp(x, h):
    return ((x,0,0), (x,h,3), (x+1,h,3), (x+1,0,0))
road.append(ramp(100, {road}))
walls.append(ramp(200, {wall}))
glb(track / "collision.glb", [("wall", walls, None), ("road", road, None)])
"#
    ))
}

fn prepare(path: &Path) -> Race {
    let source = Collection::open(path).unwrap();
    Race::prepare_content(&source, None, None, None, None)
        .unwrap()
        .with_content_scene(&source)
        .unwrap()
}
fn stats(g: &Gpu) -> serde_json::Value {
    serde_json::from_str(&g.scene_resource_stats().unwrap()).unwrap()
}
fn clean(g: &mut Gpu, baseline: &[u32]) {
    // stats() also prepares the fixed root records. Compare the idle domains
    // and owned roots, excluding the monotonic generation and all-app entities.
    let sim = g.simulation_stats(0).unwrap();
    assert_eq!(sim[13], 0);
    assert_eq!(&sim[2..12], &baseline[2..12]);
    assert_eq!(&sim[14..], &baseline[14..]);
    let v = stats(g);
    assert_eq!(v["residentViews"], 0);
    assert_eq!(v["assets"]["liveGeometries"], 0);
    assert_eq!(v["assets"]["standardMeshes"]["live"], 0);
    assert_eq!(v["deviceAssets"]["standardImages"]["liveLeases"], 0);
    assert_eq!(v["sceneCapacity"], serde_json::json!([]));
}
fn snapshot(world: &mut Scene, s: &mut NativeSession<Gpu>, name: &str) {
    let encoded = |g: &Gpu| {
        stats(g)["preparedViews"][0]["standardFacilityConsumption"]["encodedMeshes"]
            .as_u64()
            .unwrap_or_default()
    };
    let before = encoded(&s.engine);
    let size = s.engine.surface_size();
    world
        .draw(
            &mut s.engine,
            None,
            &s.last,
            0.,
            1,
            ViewportMetrics::from_physical(size, 1.),
            (false, None),
        )
        .unwrap();
    let v = stats(&s.engine);
    assert_eq!(v["assets"]["standardMeshes"]["live"], 4);
    let Scene::Content(ref scene) = world else {
        unreachable!()
    };
    assert_eq!(
        encoded(&s.engine) - before,
        2 + 2 * scene.drivers.len() as u64
    );
    if let Some(dir) = std::env::var_os("OPENKART_C2_CAPTURE_DIR") {
        let path = PathBuf::from(dir).join(format!("{name}.png"));
        world.save_png(&mut s.engine, &path).unwrap();
        eprintln!(
            "{} {} tick={} phase={} elapsed={} results={:?}",
            s.engine.backend(),
            path.display(),
            s.last.time_ms,
            s.last.phase,
            s.last.elapsed_ms,
            s.last.results
        );
    }
}

#[test]
fn occluded_capture_wakes_to_fail_but_a_live_race_can_wait() -> Result<(), String> {
    let (_tmp, path) = fixture();
    let mut app = Desktop::new(
        None,
        DesktopOptions::new(640, 360),
        Some(path.join("capture.png")),
        None,
    )?;
    let start = Instant::now();
    app.occluded = true;
    assert_eq!(app.capture_wait(start)?, None);
    app.race = Some(prepare(&path));
    let deadline = app.capture_wait(start)?.unwrap();
    assert!(deadline > start);
    assert_eq!(
        app.capture_wait(deadline - Duration::from_millis(1))?,
        Some(deadline)
    );
    assert!(app.capture_wait(deadline).unwrap_err().contains("occluded"));
    app.screenshot = None;
    assert_eq!(app.capture_wait(deadline)?, None);
    Ok(())
}

#[test]
fn shared_and_independent_grids_require_every_slot_before_display() -> Result<(), String> {
    let (_tmp, path) = crate::world_session::content::mixed_fixture();
    let grid = crate::world_session::content::mixed_grid(&path)?;
    let feed = || room_pets::Feed {
        manifest: grid.manifest().clone(),
        updates: Vec::new().into_iter(),
    };
    let mut shared = Race::load_content(&path, "ring", "box", "pilot", None)?;
    shared.follow_field(2, Some(1), feed())?;
    assert_eq!(shared.desktop_slots()?, [(1, [0.; 3])]);

    let route = path.join("tracks/ring/route.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&route).unwrap()).unwrap();
    data["spawns"].as_array_mut().unwrap().truncate(1);
    std::fs::write(route, data.to_string()).unwrap();
    let source = Collection::open(&path).unwrap();
    for seat in [Some(0), Some(1), None] {
        let mut race = Race::prepare_content(&source, None, Some("box"), None, None)?
            .with_content_scene(&source)?;
        let err = race.follow_field(2, seat, feed()).unwrap_err();
        assert!(err.contains("Missing grid slot 1"), "{err}");
        assert!(race.feed.is_none());
        let peer = PreparedRace::load_static_driver(&path, "ring", "sprint", "pilot", true);
        let err = race
            .follow_field_with_peers(2, seat, feed(), std::iter::once(peer))
            .unwrap_err();
        assert!(err.contains("Missing grid slot 1"), "{err}");
        assert!(race.feed.is_none());
        race.check_content()?;
    }
    Ok(())
}

#[test]
fn content_same_snapshot_required() {
    let (_tmp, path) = fixture();
    let a = Collection::open(&path).unwrap();
    let b = Collection::open(&path).unwrap();
    let mut race = Race::prepare_content(&a, None, None, None, None).unwrap();
    assert!(race.set_rider_color_id(1).is_err());
    assert!(race
        .set_rider_paint(crate::ActorPaint {
            primary: 0,
            highlight: 0,
            rank: 0
        })
        .is_err());
    assert_eq!(
        race.competition
            .record_metadata()
            .unwrap()
            .character_color_id,
        None
    );
    assert!(race
        .with_content_scene(&b)
        .err()
        .unwrap()
        .contains("stale_revision"));
}

// Explicitly exercise real allocation, device replacement and presentation.
// A machine without a GPU can still run the CPU suite.
#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "requires a graphics adapter")]
fn content_gpu_trace_and_teardown() -> Result<(), String> {
    let (tmp, path) = ramps(EDGE, STEEP);
    let packed = tmp.path().join("packed");
    openkart_content_tools::pack(&path, &packed).unwrap();
    let mut headless = PreparedRace::load_content(&path, "ring", "box", "pilot", None)?;
    let mut pilot = headless.rollout()?;
    let mut cpu = headless.session()?;
    let size = [960, 540];
    let gpu = || pollster::block_on(Gpu::offscreen(size, true)).unwrap();
    let mut app = Desktop::new(
        Some(prepare(&packed)),
        DesktopOptions::new(size[0], size[1]),
        None,
        None,
    )?;
    let mut gpu = gpu();
    let baseline = gpu.simulation_stats(0).unwrap();
    app.mount_candidate(gpu, None)?;
    // A broken reference after CPU preparation must leave the live selection intact.
    let generation = app.session.as_ref().unwrap().session;
    let before = stats(&app.session.as_ref().unwrap().engine);
    let mounted = |app: &Desktop| {
        let Scene::Content(s) = app.world.as_ref().unwrap() else {
            unreachable!()
        };
        (s.view, s.hud.handles(s.target))
    };
    let (view, handles) = mounted(&app);
    let texture = |app: &mut Desktop, image| {
        let crate::RaceSource::Content(candidate) = &mut app.race.as_mut().unwrap().source else {
            unreachable!()
        };
        candidate.scene.as_mut().unwrap().character.nodes[0].primitives[0]
            .material
            .image = image;
    };
    texture(&mut app, Some(999));
    let error = app.refresh_content_scene().unwrap_err();
    texture(&mut app, None);
    assert!(error.contains("Missing content texture"));
    assert_eq!(
        stats(&app.session.as_ref().unwrap().engine)["sceneCapacity"],
        before["sceneCapacity"]
    );
    assert_eq!(mounted(&app).0, view);
    assert_eq!(app.session.as_ref().unwrap().session, generation);
    assert!(!app
        .session
        .as_mut()
        .unwrap()
        .engine
        .port_images_released(&handles)
        .unwrap());
    // The retained renderer must still complete the entire trace below.
    std::fs::remove_dir_all(&packed).unwrap();
    assert!(app.client.is_none() && app.ghost_recorder.is_none() && app.assets.is_none());
    let s = app.session.as_mut().unwrap();
    s.fail_finish_delivery = true;
    let world = app.world.as_mut().unwrap();
    let Scene::Content(scene) = world else {
        unreachable!()
    };
    scene.flags = 4;
    let mut held = Action::default();
    let mut settlements = 0;
    let mut edges = [InputEdge::default(); 8];
    for tick in 0..12000 {
        let next = trace_action(Observation::read(&mut pilot)?, tick);
        let input = next.edges(held, &mut edges);
        let time = f64::from(tick * TICK_MS);
        let expected = cpu.advance(time, input)?;
        pilot.advance(time, input)?;
        let finished = s.last.finished;
        let actual = s.advance(time, input)?;
        assert_eq!(
            expected.position.map(f64::to_bits),
            actual.position.map(f64::to_bits)
        );
        assert_eq!(
            format!("{expected:?}"),
            format!("{actual:?}"),
            "tick {tick}"
        );
        if !finished && actual.finished {
            assert!(!s.fail_finish_delivery);
            settlements += 1;
            snapshot(world, s, "crossing");
            live::settle(s, app.race.as_mut().unwrap(), None, &mut None);
        }
        if tick == 0 {
            assert!(s.last.countdown_seconds > 0);
            snapshot(world, s, "packed");
            let resized = [1280, 720];
            world.resize(&mut s.engine, resized).unwrap();
            snapshot(world, s, "resized");
            let before = format!("{:?}", s.last);
            s.engine.force_device_loss().unwrap();
            s.engine.gpu_retire_lost().unwrap();
            s.engine
                .restore_gpu(
                    pollster::block_on(BevyGpuReplacement::offscreen(resized, true)).unwrap(),
                )
                .unwrap();
            snapshot(world, s, "restored");
            assert_eq!(before, format!("{:?}", s.last));
        }
        if tick == 500 {
            snapshot(world, s, "racing")
        }
        if s.last.results_complete {
            assert!(s.last.results.is_some());
            snapshot(world, s, "finish");
            break;
        }
        held = next;
    }
    assert!(s.last.results_complete);
    assert_eq!(settlements, 1);
    app.refresh_content_scene()?;
    assert_ne!(mounted(&app).0, view);
    assert_eq!(app.session.as_ref().unwrap().session, generation);
    assert!(app
        .session
        .as_mut()
        .unwrap()
        .engine
        .port_images_released(&handles)
        .unwrap());
    app.release_candidate();
    let mut renderer = app.entry_renderer.take().unwrap();
    clean(&mut renderer, &baseline);
    app.race
        .as_mut()
        .unwrap()
        .add_local_driver(crate::ControlBindings::numeric_keypad())?;
    app.mount_candidate(renderer, None)?;
    let world = app.world.as_mut().unwrap();
    let Scene::Content(scene) = world else {
        unreachable!()
    };
    scene.flags = 4;
    let s = app.session.as_mut().unwrap();
    s.advance(0., &[])?;
    let mut frames = s.driver_frames()?;
    assert_ne!(frames[0].position, frames[1].position);
    snapshot(world, s, "pair");
    let original = s.engine.surface_size();
    for size in [[1279, 721], original] {
        let Scene::Content(scene) = world else {
            unreachable!()
        };
        let retired = scene.split.as_ref().unwrap().targets();
        world.resize(&mut s.engine, size).unwrap();
        snapshot(
            world,
            s,
            if size == original {
                "pair-restored"
            } else {
                "pair-odd"
            },
        );
        assert!(s.engine.port_images_released(&retired).unwrap());
        assert_eq!(s.driver_frames()?, frames);
    }
    world.project_drivers(&mut s.engine, &frames, 1, 0, None, [false; 8])?;
    snapshot(world, s, "projected");
    // The second grid slot is now first on camera. A DNF has no personal
    // clock, even if the field elapsed time changes. Compare actual pixels.
    frames[0].phase = 4;
    frames[1].finish_ms = Some(43210.);
    let mut result = |step, elapsed, finish, rank, name| -> Result<Vec<u8>, String> {
        frames[0].elapsed_ms = elapsed;
        frames[0].finish_ms = finish;
        let ranks = [Some(1), rank];
        world.project_drivers(&mut s.engine, &frames, step, 1, Some(&ranks), [false; 8])?;
        s.last.project(&frames[0], step, true);
        snapshot(world, s, name);
        let Scene::Content(scene) = world else {
            unreachable!()
        };
        assert_eq!(scene.standing, hud::Standing::Projected(rank));
        assert_eq!(scene.hud.ranks, ranks.map(|v| v.map(u32::from)));
        Ok(s.engine.read_presented_rgba(scene.target).unwrap().1)
    };
    let dnf = result(2, 45678., None, None, "dnf")?;
    assert!(dnf == result(3, 56789., None, None, "dnf-later")?);
    let ranked = result(4, 56789., Some(45000.), Some(2), "ranked")?;
    assert!(dnf != ranked);
    assert!(ranked != result(5, 56789., Some(45123.), Some(2), "ranked-later")?);
    app.release_candidate();
    renderer = app.entry_renderer.take().unwrap();
    clean(&mut renderer, &baseline);
    app.race.as_mut().unwrap().local_drivers.clear();
    let crate::RaceSource::Content(c) = &mut app.race.as_mut().unwrap().source else {
        unreachable!()
    };
    let media = c.scene.as_mut().unwrap();
    let image = || openkart_content::Image {
        width: 1,
        height: 1,
        rgba: vec![128, 192, 255, 0],
    };
    media.preview = Some(image());
    media.minimap = Some(image());
    media.character.images.insert(0, image());
    let primitive = &mut media.character.nodes[0].primitives[0];
    primitive.uv = Some(vec![[0.5; 2]; primitive.positions.len()]);
    primitive.material.image = Some(0);

    let race = app.race.as_ref().unwrap();
    let c = race.content().unwrap();
    for cycle in 0..20 {
        let mut s = c.start_on(renderer, race, 0, &mut [])?;
        let mut scene = StaticScene::load(&mut s, c, 1, false, None, || Ok(())).unwrap();
        scene.flags = 4;
        if cycle == 0 {
            s.advance(0., &[])?;
            scene
                .draw(&mut s.engine, &s.last, 0., 1, (false, None))
                .unwrap();
            let (_, pixels) = s.engine.read_presented_rgba(scene.target).unwrap();
            // sRGB 128 * 0.9 linear, sRGB 192 * 0.8 linear and 255 * 0.1.
            assert!(pixels.chunks_exact(4).any(|p| p[0].abs_diff(122) <= 2
                && p[1].abs_diff(174) <= 2
                && p[2].abs_diff(89) <= 2
                && p[3] == 255));
        }
        for step in (if cycle == 0 { 1 } else { 0 })..=250 {
            s.advance((step * 20) as f64, &[])?;
        }
        s.toggle_menu_pause(5000.)?;
        assert_eq!(s.last.phase, 5);
        scene
            .draw(&mut s.engine, &s.last, 0., 1, (false, None))
            .unwrap();
        s.toggle_menu_pause(5000.)?;
        assert!(s.request_reset(5000.)?);
        s.restart(5000.)?;
        s.engine.map_command(scene.view, 0, 0., 0.).unwrap();
        s.advance(5020., &[])?;
        scene
            .draw(&mut s.engine, &s.last, 0., 1, (false, None))
            .unwrap();
        let view = scene.view;
        let handles = scene.hud.handles(scene.target);
        let (sources, effects) = s.engine.view_owned_race_resources(view).unwrap();
        scene.dispose(&mut s.engine);
        s.try_end()?;
        renderer = s.engine;
        clean(&mut renderer, &baseline);
        assert!(renderer.port_images_released(&handles).unwrap());
        assert!(renderer
            .view_release_verified(view, &sources, &effects)
            .unwrap());
    }
    // Discover all mount stages with the extra pair of instances, child
    // view and both pane targets. Fail each acquisition in turn.
    let mut stages = 0;
    let mut s = c.start_on(renderer, race, 0, &mut [])?;
    let mut scene = StaticScene::load(&mut s, c, 2, false, None, || {
        stages += 1;
        Ok(())
    })
    .unwrap();
    scene.dispose(&mut s.engine);
    s.try_end()?;
    renderer = s.engine;
    clean(&mut renderer, &baseline);
    for failure in 1..=stages {
        let mut s = c.start_on(renderer, race, 0, &mut [])?;
        let mut step = 0;
        assert!(StaticScene::load(&mut s, c, 2, false, None, || {
            step += 1;
            if step == failure {
                Err("injected allocation".into())
            } else {
                Ok(())
            }
        })
        .is_err());
        assert_eq!(step, failure);
        s.try_end()?;
        renderer = s.engine;
        clean(&mut renderer, &baseline);
    }
    eprintln!("20 cycles and {stages} allocation failures released");
    check_live_feedback(local::race(room_views(mixed_views(replay_view(
        renderer,
    )?)?)?)?)
}

// Keep one graphics owner for the whole test process. Feed the same timed
// key transitions as a window and vary only one HUD value on a repeated draw.
fn check_live_feedback(gpu: Gpu) -> Result<(), String> {
    use KeyCode::*;
    let (_tmp, src) = crate::world_session::content::suncoast();
    let [w, h] = gpu.surface_size();
    let mut app = Desktop::new(Some(prepare(&src)), DesktopOptions::new(w, h), None, None)?;
    app.send_display(RaceDisplayEvent::BeginEntry {
        previous_owns_simulation: false,
    });
    app.mount_candidate(gpu, None)?;
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    app.send_display(RaceDisplayEvent::FramePresented);
    let s = app.session.as_mut().unwrap();
    let Scene::Content(scene) = app.world.as_mut().unwrap() else {
        unreachable!()
    };
    scene.flags = 4;
    s.advance(0., &[])?;
    for tick in 1..=440 {
        let now = f64::from(tick * TICK_MS);
        if tick == 440 {
            s.engine
                .simulation_write(s.session, 1, 0, 0, 240, &[6.])
                .unwrap();
        }
        for (key, press, release) in [
            (ArrowUp, 1, 309),
            (ArrowLeft, 250, 290),
            (ShiftLeft, 250, 275),
            (ArrowRight, 290, 314),
            (ArrowUp, 310, 441),
        ] {
            if tick == press {
                app.input.press(key, false, now);
            } else if tick == release {
                app.input.release(key, now);
            }
        }
        live::drive(
            s,
            &mut None,
            &mut app.clock,
            &mut app.input,
            &mut app.ticks,
            TICK_MS.into(),
        )?;
        if tick == 350 {
            // Face backwards on the start straight. Leave detection, its
            // delay and warning delivery entirely to the running driver.
            s.engine
                .simulation_write(
                    s.session,
                    1,
                    0,
                    0,
                    0,
                    &[
                        50., 0., -190., 0., 0., -15., 0., 0., 0., -1., 0., 0., 0., 0., -1., 0., 1.,
                        0.,
                    ],
                )
                .unwrap();
            assert!(s.last.wrong_way_since.is_none());
        }
        // Sample the chase camera on approach, mid-drift and just before
        // the throttle lift so the captures follow the actual turn.
        if matches!(tick, 249 | 274 | 308) {
            scene
                .draw(&mut s.engine, &s.last, 0., 1, (false, None))
                .unwrap();
        }
        if !matches!(tick, 309 | 314 | 440) {
            continue;
        }
        let frame = &s.last;
        let mut draw = |sample: &FrameObservation, capture: bool| {
            scene
                .draw(&mut s.engine, sample, 0., 1, (false, None))
                .unwrap();
            if capture {
                if let Some(dir) = std::env::var_os("OPENKART_C2_CAPTURE_DIR") {
                    let path = PathBuf::from(dir).join(format!("live-{tick}.png"));
                    s.engine.save_presented_png(scene.target, &path).unwrap();
                }
            }
            s.engine.read_presented_rgba(scene.target).unwrap().1
        };
        let pixels = draw(frame, true);
        assert!(pixels == draw(frame, false), "unstable redraw");
        let mut control = frame.clone();
        match tick {
            309 => {
                assert!((93.5..94.).contains(&frame.speed_kmh));
                assert!((0.07..0.08).contains(&frame.gauge_ratio));
                assert_eq!(frame.small_boost_ready, Some(true));
                control.speed_kmh = frame.speed_kmh.trunc();
                assert!(pixels == draw(&control, false), "speed must truncate");
                control.speed_kmh += 1.;
                assert!(pixels != draw(&control, false), "missing speed digits");
                control = frame.clone();
                control.gauge_ratio = 0.;
                assert!(pixels != draw(&control, false), "missing drift gauge");
                control = frame.clone();
                control.small_boost_ready = Some(false);
            }
            314 => {
                assert_eq!(frame.small_boost_ready, Some(false));
                assert_eq!(frame.booster_state, 2);
                control.booster_state = 0;
            }
            _ => {
                assert!(frame.wrong_way_since.is_some());
                assert_eq!(frame.slots[0], 6.);
                assert!(!frame.slot_disabled[0]);
                control.slot_disabled[0] = true;
                let disabled = draw(&control, false);
                assert!(pixels != disabled, "missing nitro slot");
                control.slot_disabled[0] = false;
                control.slots[0] = -1.;
                assert!(
                    disabled == draw(&control, false),
                    "disabled nitro must look empty"
                );
                control = frame.clone();
                control.wrong_way_since = None;
            }
        }
        assert!(
            pixels != draw(&control, false),
            "missing cue at tick {tick}"
        );
    }
    assert_eq!(app.escape_pressed(false)?, None);
    assert!(app.pause_menu_open());
    app.pause_menu_key(ArrowDown, ElementState::Pressed, false)?;
    let Scene::Content(scene) = app.world.as_mut().unwrap() else {
        unreachable!()
    };
    let s = app.session.as_mut().unwrap();
    assert_eq!(scene.hud.focus, Some(PauseIntent::Resume));
    scene
        .draw(&mut s.engine, &s.last, 0., 1, (false, None))
        .unwrap();
    if let Some(dir) = std::env::var_os("OPENKART_C2_CAPTURE_DIR") {
        s.engine
            .save_presented_png(scene.target, &PathBuf::from(dir).join("pause.png"))
            .unwrap();
    }
    app.pause_menu_key(Enter, ElementState::Pressed, false)?;
    app.pause_menu_key(Enter, ElementState::Released, false)?;
    assert!(!app.pause_menu_open());
    app.release_candidate();
    Ok(())
}

mod local;

// Record one lap and render the stored path beside a fresh driver.
fn replay_view(gpu: Gpu) -> Result<Gpu, String> {
    let (tmp, path) = crate::world_session::content::fixture_with(
        r#"
second=root/"characters/guest"
shutil.copytree(root/"characters/pilot",second)
for path,key,value in [(root/"meta/package.json","characters",["pilot","guest"]),(second/"character.json","id","guest")]:
    doc=json.loads(path.read_text())
    doc[key]=value
    path.write_text(json.dumps(doc))
glb(second/"model.glb",[("body",box(0.45,0.5,0.4),[0.9,0.1,0.1])])
"#,
    );
    let source = Collection::open(&path).unwrap();
    let load = |character| {
        Race::prepare_static(
            &source,
            None,
            None,
            Some(character),
            None,
            crate::RaceOptions {
                ghost: crate::GhostMode::Best,
                ..crate::RaceOptions::new(1)
            },
            crate::Records::ReadWrite(Some(tmp.path().join("isolated"))),
        )
    };
    let mut race = load("pilot")?;
    let mut recorder = race.desktop_recorder(false).unwrap();
    let mut native = race.start_headless(0)?;
    crate::tests::drive_lap(&mut native, Some(&mut recorder))?;
    assert!(recorder.finish_and_save(&mut native)?.unwrap().ghost_saved);
    let race = load("guest")?.with_content_scene(&source)?;
    let selected = race.content().unwrap();
    let (id, recorded) = selected.ghost_character.as_ref().unwrap();
    assert_eq!(id, "example.ring/pilot");
    assert_ne!(&selected.scene.as_ref().unwrap().character, recorded);
    let file = race.competition.path()?;
    assert_eq!(race.start_slot(), 1);
    let [w, h] = gpu.surface_size();
    let mut app = Desktop::new(Some(race), DesktopOptions::new(w, h), None, None)?;
    app.mount_candidate(gpu, None)?;
    assert!(app.ghost_recorder.is_some());
    let s = app.session.as_mut().unwrap();
    let Scene::Content(scene) = app.world.as_mut().unwrap() else {
        unreachable!()
    };
    scene.flags = 4;
    for tick in 0..=300 {
        s.advance(f64::from(tick * TICK_MS), &[])?;
    }
    scene
        .draw(&mut s.engine, &s.last, 0., 1, (false, None))
        .unwrap();
    let previous = scene.hud.room_peers.clone();
    for tick in 301..=450 {
        s.advance(f64::from(tick * TICK_MS), &[])?;
    }
    scene
        .draw(&mut s.engine, &s.last, 0., 1, (false, None))
        .unwrap();
    assert_ne!(previous, scene.hud.room_peers);
    assert_eq!(scene.hud.ranks.len(), 2);
    assert!(scene.hud.replay);
    assert_eq!(scene.hud.room_peers.len(), 1);
    assert_ne!(scene.hud.room_peers[0], s.last.position);
    if let Some(dir) = std::env::var_os("OPENKART_C2_CAPTURE_DIR") {
        s.engine
            .save_presented_png(scene.target, &PathBuf::from(dir).join("ghost.png"))
            .unwrap();
    }
    crate::viewer::tests::recorded_frames(&mut s.engine, s.session, &path, &file)?;
    app.release_candidate();
    Ok(app.entry_renderer.take().unwrap())
}

// Check both a nonzero focus and a spectator against real authority commits.
fn mixed_views(mut gpu: Gpu) -> Result<Gpu, String> {
    let (_tmp, path) = crate::world_session::content::mixed_fixture();
    let grid = crate::world_session::content::mixed_grid(&path)?;
    let source = Collection::open(&path).unwrap();
    for (seat, kart, other) in [(Some(1), "sprint", "box"), (None, "box", "sprint")] {
        let focus = seat.unwrap_or(0);
        let mut race = Race::prepare_content(&source, None, Some(kart), None, None)?
            .with_content_scene(&source)?;
        let update = crate::session::feed::FieldUpdate {
            step: grid.steps(),
            frames: grid.frames().to_vec(),
            receipt: None,
            status: crate::session::FieldStatus {
                team: Some(focus as u8 + 1),
                ..Default::default()
            },
        };
        race.follow_field_with_peers(
            2,
            seat,
            room_pets::Feed {
                manifest: grid.manifest().clone(),
                updates: vec![update].into_iter(),
            },
            std::iter::once(PreparedRace::load_static_driver(
                &path, "ring", other, "pilot", true,
            )),
        )?;
        let [w, h] = gpu.surface_size();
        let mut app = Desktop::new(Some(race), DesktopOptions::new(w, h), None, None)?;
        app.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        app.mount_candidate(gpu, None)?;
        app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
        let Scene::Content(scene) = app.world.as_mut().unwrap() else {
            unreachable!()
        };
        scene.flags = 4;
        assert_eq!(scene.seat[3][1], if focus == 1 { 0.75 } else { 0.5 });
        for _ in 0..5 {
            let now = Instant::now();
            app.pacing = FramePacing::new(now - Duration::from_millis(TICK_MS.into()));
            app.draw_candidate(|| now)?;
            if app.ticks == grid.steps() {
                break;
            }
        }
        let mounted = app.session.as_ref().unwrap();
        assert_eq!(mounted.last.position, grid.frames()[focus].position);
        assert_eq!(
            app.race
                .as_ref()
                .unwrap()
                .feed
                .as_ref()
                .unwrap()
                .status
                .team,
            Some(focus as u8 + 1)
        );
        app.release_candidate();
        gpu = app.entry_renderer.take().unwrap();
    }
    Ok(gpu)
}

fn room_views(mut gpu: Gpu) -> Result<Gpu, String> {
    use crate::session::feed::FieldUpdate;
    let (tmp, path) = fixture();
    let packed = tmp.path().join("packed");
    openkart_content_tools::pack(&path, &packed).unwrap();
    let mut updates = Vec::new();
    let mut manifest = None;
    crate::world_session::content::pair_trace(&path, &packed, |a| {
        if a.steps() == 300 || a.pending().is_some() {
            manifest = Some(a.manifest().clone());
            let receipt = a.pending().map(|result| {
                let mut ranks = vec![None; 2];
                for event in &result.finishers {
                    ranks[usize::from(event.slot)] = event.rank;
                }
                ranks
            });
            updates.push(FieldUpdate {
                step: a.steps(),
                frames: a.frames().to_vec(),
                receipt,
                status: Default::default(),
            });
        }
    })?;
    let manifest = manifest.unwrap();
    assert_eq!(updates.len(), 2);
    for (seat, name) in [(Some(1), "driver2"), (None, "watch")] {
        let mut race = prepare(&packed);
        race.follow_field(
            2,
            seat,
            room_pets::Feed {
                manifest: manifest.clone(),
                updates: updates.clone().into_iter(),
            },
        )?;
        assert!(race.desktop_recorder(false).is_none());
        let focus = seat.unwrap_or(0);
        let [w, h] = gpu.surface_size();
        let mut app = Desktop::new(Some(race), DesktopOptions::new(w, h), None, None)?;
        app.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        app.mount_candidate(gpu, None)?;
        app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
        let Scene::Content(scene) = app.world.as_mut().unwrap() else {
            unreachable!()
        };
        assert!(scene.split.is_none());
        scene.flags = 4;
        for (update, stage) in updates.iter().zip(["live", "receipt"]) {
            for _ in 0..5 {
                let now = Instant::now();
                app.pacing = FramePacing::new(now - Duration::from_millis(TICK_MS.into()));
                app.draw_candidate(|| now)?;
                if app.ticks == update.step {
                    break;
                }
            }
            assert_eq!(app.ticks, update.step);
            let session = app.session.as_mut().unwrap();
            assert_eq!(session.last.position, update.frames[focus].position);
            assert_eq!(app.race.as_ref().unwrap().ranks, update.receipt);
            let world = app.world.as_mut().unwrap();
            let Scene::Content(scene) = world else {
                unreachable!()
            };
            let rank = update.receipt.as_ref().and_then(|ranks| ranks[focus]);
            assert_eq!(scene.standing, hud::Standing::Projected(rank));
            assert_eq!(scene.hud.room_peers, [update.frames[1 - focus].position]);
            assert_eq!(scene.hud.focus_slot, focus);
            assert_eq!(
                scene.hud.ranks,
                if stage == "live" {
                    [Some(2), Some(1)]
                } else {
                    [Some(1), Some(2)]
                }
            );
            snapshot(world, session, &format!("room-{name}-{stage}"));
        }
        app.release_candidate();
        gpu = app.entry_renderer.take().unwrap();
    }
    Ok(gpu)
}

// Drive the CPU once. Every presentation schedule reuses its accepted edges
// and reset at the same simulation times, including the first wall impact.
#[test]
#[ignore = "requires a graphics adapter"]
fn presentation_keeps_committed_drive() -> Result<(), String> {
    // RuntimeField::word adds 32 to CollisionAudioStrength (60).
    // Reading the snapshot does not acknowledge the edge as audio_frame does.
    let impact = |app: &mut Desktop| {
        let s = app.session.as_mut().unwrap();
        s.engine
            .simulation_read(s.session, 1, 0, 0, 32 + 60, 1)
            .unwrap()[0]
    };
    let (_tmp, path) = fixture();
    let mut cpu = PreparedRace::load_content(&path, "ring", "box", "pilot", None)?.session()?;
    let mut trace = Vec::new();
    let mut held = Action::default();
    let mut reset = None;
    for tick in 0..12000 {
        let (drift, crashes) = cpu.engine.driving_events(cpu.session).unwrap();
        let next = if tick == 0 || cpu.last.finished {
            held
        } else if reset.is_none() {
            Action {
                forward: true,
                ..Default::default()
            }
        } else {
            let points = cpu
                .engine
                .sample_ahead(cpu.session, crate::session::DISTANCES)
                .unwrap();
            trace_action(
                Observation::project(&cpu.last.driving_frame(drift, crashes), points),
                tick,
            )
        };
        let mut edges = [InputEdge::default(); 8];
        let input = next.edges(held, &mut edges);
        let time = f64::from(tick * TICK_MS);
        cpu.advance(time, input)?;
        let (drift, crashes) = cpu.engine.driving_events(cpu.session).unwrap();
        if crashes > 0 && reset.is_none() {
            assert!(cpu.request_reset(time)?);
            reset = Some(tick);
        }
        trace.push((input.to_vec(), cpu.last.driving_frame(drift, crashes)));
        held = next;
        if cpu.last.results_complete {
            break;
        }
    }
    let reset = reset.expect("must hit the wall and reset");
    assert!(cpu.last.results_complete && cpu.last.results.is_some());
    let size = [320, 180];
    let mut gpu = pollster::block_on(Gpu::offscreen(size, true)).unwrap();
    let device = std::env::var_os("OPENKART_C2_AUDIO_DEVICE").is_some();
    if !device {
        eprintln!("Only running without audio output. Set OPENKART_C2_AUDIO_DEVICE for volume comparisons.");
    }
    for (volume, stride, retry) in [
        (None, 1, false),
        (None, 2, true),
        (Some((1., 1.)), 1, false),
        (Some((1., 0.)), 1, false),
        (Some((0., 0.)), 1, false),
        (Some((1., 1.)), 2, false),
        (Some((0., 0.)), 2, true),
    ] {
        if volume.is_some() && !device {
            continue;
        }
        let mut race = prepare(&path);
        let mut options = DesktopOptions::new(size[0], size[1]);
        if let Some((music, fx)) = volume {
            options.audio.bgm_volume *= music;
            options.audio.fx_volume *= fx;
            let crate::RaceSource::Content(c) = &mut race.source else {
                unreachable!()
            };
            let data = c.scene.as_mut().unwrap();
            let pcm = || openkart_content::Pcm {
                rate: 44100,
                channels: 1,
                samples: vec![0; 4410],
            };
            data.music = Some(pcm());
            data.engine_sound = Some(pcm());
        }
        let mut app = Desktop::new(Some(race), options, None, None)?;
        app.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        app.mount_candidate(gpu, None)?;
        let Scene::Content(scene) = app.world.as_mut().unwrap() else {
            unreachable!()
        };
        scene.flags = 4;
        app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
        assert_eq!(
            app.audio.as_ref().is_some_and(Sound::has_output),
            volume.is_some()
        );
        let draw = |app: &mut Desktop, elapsed| {
            let now = Instant::now();
            app.pacing = FramePacing::new(now - Duration::from_millis(elapsed));
            app.draw_candidate(|| now)
        };
        let mut settlements = 0;
        eprintln!(
            "schedule {volume:?} {stride} {retry} reset={reset} frames={}",
            trace.len()
        );
        for (tick, (input, expected)) in trace.iter().enumerate() {
            let tick = tick as u32;
            let settled = app.personal_settled;
            // Prime and post-finish observations belong to the display clock.
            if tick == 0 || settled {
                assert!(input.is_empty());
                draw(&mut app, if settled { TICK_MS.into() } else { 0 })?;
            } else {
                let time = app.clock.step_fixed(f64::from(TICK_MS));
                let s = app.session.as_mut().unwrap();
                if s.advance(time, input)?.finished {
                    app.display.stage_finish_event();
                }
                if tick == reset {
                    assert!(app.manual_reset()?);
                }
            }
            // Compare at commit, before desktop consumes the one-shot reset flag.
            let s = app.session.as_ref().unwrap();
            let (drift, crashes) = s.engine.driving_events(s.session).unwrap();
            assert_eq!(
                s.last.driving_frame(drift, crashes),
                *expected,
                "tick {tick}"
            );
            if tick == 0 || settled {
                continue;
            }
            let revision = s.last.revision.simulation;
            let crossing = s.last.finished;
            let epoch = s.engine.gpu_epoch();
            let recover = retry && (tick == 1 || tick == reset || crossing);
            if recover {
                app.occluded = true;
                app.update_surface_availability();
                draw(&mut app, 100)?;
                app.occluded = false;
                app.update_surface_availability();
                app.send_display(RaceDisplayEvent::SurfaceRetry);
                app.session
                    .as_ref()
                    .unwrap()
                    .engine
                    .force_device_loss()
                    .unwrap();
            }
            if retry && tick == reset {
                let strength = impact(&mut app);
                assert!(strength > 0., "missing collision before draw");
                if volume.is_none() {
                    app.session
                        .as_mut()
                        .unwrap()
                        .last
                        .map_audio_cues
                        .push((2, 0));
                }
                let Scene::Content(scene) = app.world.as_mut().unwrap() else {
                    unreachable!()
                };
                let target = std::mem::replace(&mut scene.target, u32::MAX);
                let err = draw(&mut app, 0).unwrap_err();
                assert!(err.contains("Stale M4 target"), "{err}");
                assert_eq!(impact(&mut app), strength);
                if volume.is_none() {
                    assert_eq!(app.session.as_ref().unwrap().last.map_audio_cues, [(2, 0)]);
                }
                assert!(app.audio_reset_pending);
                let Scene::Content(scene) = app.world.as_mut().unwrap() else {
                    unreachable!()
                };
                scene.target = target;
            }
            if recover
                || tick == reset
                || crossing
                || (tick % stride == 0 && !(retry && (500..510).contains(&tick)))
            {
                draw(&mut app, 0)?;
                if retry && tick == reset {
                    assert!(!app.audio_reset_pending);
                    assert!(app.session.as_ref().unwrap().last.map_audio_cues.is_empty());
                    let remaining = impact(&mut app);
                    assert_eq!(remaining == 0., volume.is_some());
                    draw(&mut app, 0)?;
                    assert!(!app.audio_reset_pending);
                    assert_eq!(impact(&mut app), remaining);
                }
            }
            settlements += usize::from(app.personal_settled);
            let s = app.session.as_ref().unwrap();
            if recover {
                assert_ne!(s.engine.gpu_epoch(), epoch);
            }
            let obs = &s.last;
            assert_eq!(obs.revision.simulation, revision);
            assert_eq!(obs.position, expected.position);
            assert_eq!(obs.velocity, expected.velocity);
        }
        assert_eq!(settlements, 1);
        assert!(app.settlement_complete && app.results_ready());
        app.release_candidate();
        gpu = app.entry_renderer.take().unwrap();
    }
    Ok(())
}

// Each subscription is a fresh spectator. The test feed rejects any drive
// or reset call. Only the control field chooses the two drivers' inputs.
#[test]
fn mixed_spectator_rejoin_preserves_team_receipt() -> Result<(), String> {
    use crate::{
        authority::MemoryResults,
        host::inputs::{ParticipantId, StepInput},
        session::feed::FieldUpdate,
        world_session::content::{mixed_fixture, mixed_grid},
    };
    let (_tmp, path) = mixed_fixture();
    let mut control = mixed_grid(&path)?;
    let mut watched = mixed_grid(&path)?;
    let race = control.manifest().roster.race();
    assert_eq!(control.manifest(), watched.manifest());
    let mut held = [Action::default(); 2];
    let mut input = DesktopInput::new(Default::default());
    let mut joins = 0;
    for step in control.steps()..12000 {
        let mut batch = Vec::new();
        for (slot, prior) in held.iter_mut().enumerate() {
            let id = ParticipantId(slot as u64 + 1);
            let obs = control.observe(id)?;
            let next = if obs.finished {
                *prior
            } else {
                trace_action(obs, step)
            };
            let mut edges = [InputEdge::default(); 8];
            batch.push(StepInput::from_edges(
                race,
                id,
                step.into(),
                step.into(),
                next,
                next.edges(*prior, &mut edges),
            )?);
            *prior = next;
        }
        for grid in [&mut control, &mut watched] {
            grid.advance(race, u64::from(step) + 1, &batch)?;
        }
        assert_eq!(control.frames(), watched.frames());
        assert_eq!(control.events(), watched.events());
        assert_eq!(control.contact_events(), watched.contact_events());
        assert_eq!(control.pending(), watched.pending());
        let result = watched.pending();
        if step != 300 && step != 500 && result.is_none() {
            continue;
        }
        let ranks = result.as_ref().map(|r| {
            let mut ranks = vec![None; 2];
            for event in &r.finishers {
                ranks[event.slot as usize] = event.rank;
            }
            ranks
        });
        let update = FieldUpdate {
            step: watched.steps(),
            frames: watched.frames().to_vec(),
            receipt: ranks.clone(),
            status: crate::session::FieldStatus {
                team: Some(1),
                scores: watched.team_scores()?,
                ..Default::default()
            },
        };
        let copies = if result.is_some() { 1 } else { 2 };
        let mut viewer = prepare(&path);
        let feed = room_pets::Feed {
            manifest: watched.manifest().clone(),
            updates: vec![update; copies].into_iter(),
        };
        viewer.follow_field_with_peers(
            2,
            None,
            feed,
            std::iter::once(PreparedRace::load_static_driver(
                &path, "ring", "sprint", "pilot", true,
            )),
        )?;
        let sub = viewer.feed.as_mut().unwrap();
        sub.start()?;
        joins += 1;
        assert!(input.logical("forward", true, 0.));
        assert!(input.logical("forward", false, 0.));
        assert!(!sub.request_reset(&mut input)?);
        for _ in 0..copies {
            let projected = sub.poll(&mut input)?.unwrap();
            assert_eq!(projected.step, control.steps());
            if ranks.is_none() {
                assert_eq!(projected.frames, control.frames());
            }
            assert_eq!(projected.receipt, ranks);
            assert_eq!(sub.status.scores, control.team_scores()?);
        }
        assert!(sub.poll(&mut input)?.is_none());
        if let Some(result) = result {
            assert_eq!(joins, 3);
            assert_eq!(result.teams.len(), 2);
            assert!(result.dnf.is_empty());
            assert_eq!(result.finishers.len(), 2);
            for grid in [&mut control, &mut watched] {
                let receipt = MemoryResults::default().commit(grid.pending().unwrap())?;
                grid.acknowledge(receipt)?;
            }
            assert_eq!(control.receipt(), watched.receipt());
            return Ok(());
        }
    }
    Err("missing team receipt".into())
}

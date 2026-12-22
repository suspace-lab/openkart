use super::*;
use crate::{
    session::{Action, Observation},
    world_session::content::{fixture, trace_action},
    InputEdge, PreparedRace, TICK_MS,
};
use openkart_content::Collection;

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
fn content_same_snapshot_required() {
    let (_tmp, path) = fixture();
    let a = Collection::open(&path).unwrap();
    let b = Collection::open(&path).unwrap();
    let race = Race::prepare_content(&a, None, None, None, None).unwrap();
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
    let (tmp, path) = fixture();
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
    app.load_content_candidate(gpu)?;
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
    // Exercise roster mounting without enabling any C4 player option.
    app.race
        .as_mut()
        .unwrap()
        .local_drivers
        .push(crate::ControlBindings::default());
    app.load_content_candidate(renderer)?;
    let world = app.world.as_mut().unwrap();
    let Scene::Content(scene) = world else {
        unreachable!()
    };
    scene.flags = 4;
    let s = app.session.as_mut().unwrap();
    s.advance(0., &[])?;
    let frames = s.driver_frames()?;
    assert_ne!(frames[0].position, frames[1].position);
    snapshot(world, s, "pair");
    world.project_drivers(&mut s.engine, &frames, 1, None)?;
    snapshot(world, s, "projected");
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

    let mut stages = 0;
    for cycle in 0..20 {
        let mut s = c.start_on(renderer, 0, &mut [])?;
        stages = 0;
        let mut scene = StaticScene::load(&mut s, c, 1, || {
            stages += 1;
            Ok(())
        })
        .unwrap();
        scene.flags = 4;
        if cycle == 0 {
            s.advance(0., &[])?;
            scene.draw(&mut s.engine, &s.last, 0., 1).unwrap();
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
        scene.draw(&mut s.engine, &s.last, 0., 1).unwrap();
        s.toggle_menu_pause(5000.)?;
        assert!(s.request_reset(5000.)?);
        s.restart(5000.)?;
        s.engine.map_command(scene.view, 0, 0., 0.).unwrap();
        s.advance(5020., &[])?;
        scene.draw(&mut s.engine, &s.last, 0., 1).unwrap();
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
    for failure in 1..=stages {
        let mut s = c.start_on(renderer, 0, &mut [])?;
        let mut step = 0;
        assert!(StaticScene::load(&mut s, c, 1, || {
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
    Ok(())
}

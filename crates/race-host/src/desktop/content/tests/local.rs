use super::*;
use crate::{
    host::inputs::{ParticipantId, StepInput},
    world_session::content::{fixture_with, local_pair},
    ControlBindings,
};

#[test]
fn content_local_grid_must_fit_before_mounting() {
    for (spawns, error) in [
        ("[[-4,0,-57]]", "Missing grid slot 1"),
        ("[[-4,0,-57],[-4,0,-58]]", "Grid footprints overlap"),
    ] {
        let (_dir, path) = fixture_with(&format!(
            r#"
route = track / "route.json"
data = json.loads(route.read_text())
data["spawns"] = {spawns}
route.write_text(json.dumps(data))
"#
        ));
        let mut race = prepare(&path);
        let e = race
            .add_local_driver(ControlBindings::numeric_keypad())
            .unwrap_err();
        assert!(e.contains(error), "{e}");
        assert_eq!(race.other_drivers(), 0);
        race.check_content().unwrap();
    }
}

fn key(app: &mut Desktop, key: KeyCode, down: bool) {
    let now = app.clock.sim_ms();
    let peer = &mut app.session.as_mut().unwrap().local_drivers[0];
    if down {
        peer.press_peer(key, false, now);
        assert!(!app.input.press(key, false, now));
    } else {
        peer.release(key, now);
        app.input.release(key, now);
    }
}

fn draw(app: &mut Desktop) -> Result<(), String> {
    let now = Instant::now();
    app.pacing = FramePacing::new(now - Duration::from_millis(TICK_MS.into()));
    assert!(app.draw_candidate(|| now)?.is_none());
    Ok(())
}

pub(super) fn race(gpu: Gpu) -> Result<Gpu, String> {
    run(run(peer_feedback(gpu)?, 0)?, 1)
}

// Check the actual pixels in the road area, away from maps and labels.
// Each viewport must keep the blue kart and yellow rider in frame even
// when the other kart is on the opposite side of the circuit.
fn check_views(world: &Scene, gpu: &mut Gpu) {
    let Scene::Content(scene) = world else {
        unreachable!()
    };
    let ([width, height], pixels) = gpu.read_presented_rgba(scene.target).unwrap();
    let mut different = 0;
    for center in [width / 4, 3 * width / 4] {
        let mut kart = 0;
        let mut rider = 0;
        for y in height / 3..height * 4 / 5 {
            for x in center - width / 8..center + width / 8 {
                let p = ((y * width + x) * 4) as usize;
                if center == width / 4 {
                    let right = p + 2 * width as usize;
                    different += usize::from(pixels[p..p + 3] != pixels[right..right + 3]);
                }
                let [r, g, b] = pixels[p..p + 3] else {
                    unreachable!()
                };
                kart += usize::from(r < 110 && g > 160 && b > 220);
                rider += usize::from(r > 220 && g > 210 && b < 110);
            }
        }
        assert!(
            kart > 500 && rider > 100,
            "center {center}, kart {kart}, rider {rider}"
        );
    }
    assert!(different > 1000, "duplicated the same camera on both sides");
    // Across the middle of this ring there is lit road, shoulder or a
    // kart in either view. Only the thin separator should obscure it.
    let offset = (height / 2 * width + width * 2 / 5) as usize * 4;
    let dark = pixels[offset..]
        .chunks_exact(4)
        .take(width as usize / 5)
        .filter(|p| p[..3].iter().all(|&c| c < 90))
        .count();
    assert!(dark < 12, "a shared overlay obscures the race");
}

fn handles(scene: &StaticScene) -> Vec<u32> {
    let mut ids = scene.hud.handles(scene.target);
    ids.extend(scene.split.as_ref().unwrap().targets());
    ids
}

fn pair_app(gpu: Gpu, source: &Path) -> Result<Desktop, String> {
    let mut race = prepare(source);
    race.add_local_driver(ControlBindings::numeric_keypad())?;
    assert!(race.desktop_recorder(false).is_none());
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
    Ok(app)
}

// Mirror the Suncoast drift and throttle lift as the solo HUD
// regression, this time with P1 idle and P2 using the keypad.
fn peer_feedback(gpu: Gpu) -> Result<Gpu, String> {
    use KeyCode::*;
    let (_tmp, src) = crate::world_session::content::suncoast();
    let mut app = pair_app(gpu, &src)?;
    for tick in 0..=314 {
        for (button, start, end) in [
            (Numpad8, 1, 309),
            (Numpad6, 250, 290),
            (Numpad7, 250, 275),
            (Numpad4, 290, 314),
            (Numpad8, 310, 441),
        ] {
            if tick == start || tick == end {
                key(&mut app, button, tick == start);
            }
        }
        draw(&mut app)?;
        if !matches!(tick, 0 | 249 | 274 | 308 | 309 | 314) {
            continue;
        }
        let s = app.session.as_mut().unwrap();
        let Scene::Content(scene) = app.world.as_mut().unwrap() else {
            unreachable!()
        };
        scene
            .draw(&mut s.engine, &s.last, 0., 1, (false, None))
            .unwrap();
        if tick < 309 {
            continue;
        }
        let field = s.driver_frames()?;
        let p2 = &field[1];
        assert!(field[0].speed_kmh < 1. && field[0].gauge_ratio == 0.);
        assert!(p2.speed_kmh > 50. && p2.gauge_ratio > 0.);
        assert_eq!(p2.small_boost_ready, tick == 309);
        if tick == 314 {
            assert_eq!(p2.booster_state, 2);
        }
        if let Some(dir) = std::env::var_os("OPENKART_C2_CAPTURE_DIR") {
            let path = PathBuf::from(dir).join(format!("suncoast-p2-{tick}.png"));
            s.engine.save_presented_png(scene.target, &path).unwrap();
        }
        let ([width, _], pixels) = s.engine.read_presented_rgba(scene.target).unwrap();
        // Between the timer and map, MINI READY is cyan and BOOST is gold.
        let cue = |center: u32| {
            (76..98)
                .map(|y| {
                    let offset = ((y * width + center - 70) * 4) as usize;
                    pixels[offset..]
                        .chunks_exact(4)
                        .take(140)
                        .filter(|p| {
                            if tick == 309 {
                                p[0] < 100 && p[1] > 220 && p[2] > 240
                            } else {
                                p[0] > 240 && p[1] > 190 && p[2] < 80
                            }
                        })
                        .count()
                })
                .sum::<usize>()
        };
        assert_eq!(cue(width / 4), 0);
        assert!(cue(width * 3 / 4) > 80);
        scene
            .draw(&mut s.engine, &s.last, 0., 1, (false, None))
            .unwrap();
        assert!(
            pixels == s.engine.read_presented_rgba(scene.target).unwrap().1,
            "unstable split redraw"
        );
    }
    app.release_candidate();
    Ok(app.entry_renderer.take().unwrap())
}

fn run(mut gpu: Gpu, leader: usize) -> Result<Gpu, String> {
    let name = |stage: &str| format!("p{}-{stage}", leader + 1);
    use KeyCode::*;
    let baseline = gpu.simulation_stats(0).unwrap();
    // Stagger the grid so P1 catches the stationary P2 before the first
    // corner. No transform injection or test-only physics on either side.
    let (tmp, path) = fixture_with(
        r#"
route = track / "route.json"
doc = json.loads(route.read_text())
doc["spawns"] = [[-10,0,-57],[-4,0,-58]]
route.write_text(json.dumps(doc))
"#,
    );
    let packed = tmp.path().join("release");
    openkart_content_tools::pack(&path, &packed).unwrap();
    let mut cpu = local_pair(&path)?;
    let race_id = cpu.roster().race();
    let mut app = pair_app(gpu, &packed)?;
    let Scene::Content(scene) = app.world.as_mut().unwrap() else {
        unreachable!()
    };
    let images = handles(scene);
    let mut held = [Action::default(); 2];
    let mut keys = Vec::new();
    let mut contacts = 0;
    let mut waiting = false;
    let mut separated = false;
    for tick in 0..12000u64 {
        let mut inputs = vec![];
        for (i, previous) in held.iter_mut().enumerate() {
            let id = ParticipantId(i as u64 + 1);
            // Let either kart get a clear lead before starting the other.
            let next = if tick == 0 || i != leader && tick < 850 {
                Action::default()
            } else {
                let obs = cpu.observe(id)?;
                if obs.finished {
                    *previous
                } else {
                    trace_action(obs, tick as u32)
                }
            };
            let mut edges = [InputEdge::default(); 8];
            let changes = next.edges(*previous, &mut edges);
            inputs.push(StepInput::from_edges(
                race_id, id, tick, tick, next, changes,
            )?);
            for edge in changes {
                let button = match edge.action {
                    action::FORWARD => [ArrowUp, Numpad8],
                    action::LEFT => [ArrowLeft, Numpad4],
                    action::RIGHT => [ArrowRight, Numpad6],
                    _ => unreachable!(),
                }[i];
                keys.push((tick, button, edge.down));
                key(&mut app, button, edge.down);
            }
            *previous = next;
        }
        let expected = cpu.advance(&inputs)?;
        draw(&mut app)?;
        let s = app.session.as_mut().unwrap();
        let actual = s.driver_frames()?;
        assert_eq!(actual, expected, "tick {tick}");
        contacts += cpu.contact_events().len();
        if tick == 0 {
            assert_eq!(actual[0].position, [-10., 0., -57.]);
            assert_eq!(actual[1].position, [-4., 0., -58.]);
            snapshot(app.world.as_mut().unwrap(), s, &name("grid"));
        }
        if tick == 205 {
            assert!(actual[leader].speed_kmh > 1. && actual[1 - leader].speed_kmh < 1.);
        }
        if tick % 24 == 0 {
            let Scene::Content(scene) = app.world.as_mut().unwrap() else {
                unreachable!()
            };
            scene
                .draw(&mut s.engine, &s.last, 0., 1, (false, None))
                .unwrap();
        }
        let distance = (actual[0].position[0] - actual[1].position[0])
            .hypot(actual[0].position[2] - actual[1].position[2]);
        if !separated && distance > 100. && actual[leader].finish_ms.is_none() {
            let world = app.world.as_mut().unwrap();
            snapshot(world, s, &name("away"));
            check_views(world, &mut s.engine);
            separated = true;
        }
        if actual[leader].finish_ms.is_some() && !cpu.all_finished() {
            assert!(!app.settlement_complete && app.race.as_ref().unwrap().ranks.is_none());
            if !waiting && tick > 940 && (leader == 1 || s.last.results_complete) {
                assert!(actual[1 - leader].speed_kmh > 1.);

                snapshot(app.world.as_mut().unwrap(), s, &name("wait"));
                check_views(app.world.as_ref().unwrap(), &mut s.engine);
                waiting = true;
            }
        }
        if cpu.all_finished() {
            break;
        }
    }
    eprintln!("pair {contacts} contacts {:?}", cpu.finishers());
    assert!(separated);
    if leader == 0 {
        assert!(contacts > 0);
    }
    assert!(cpu.all_finished() && waiting && app.settlement_complete);
    for _ in 0..550 {
        if app.results_ready() {
            break;
        }
        draw(&mut app)?;
    }
    assert!(app.results_ready());
    assert_eq!(app.escape_pressed(false)?, Some(Outcome::Finished));
    let s = app.session.as_mut().unwrap();
    let summary =
        app.race
            .as_ref()
            .unwrap()
            .summary_from_observation(Outcome::Finished, &s.last, app.ticks);
    assert_eq!(
        summary.ranks,
        Some(if leader == 0 {
            vec![Some(1), Some(2)]
        } else {
            vec![Some(2), Some(1)]
        })
    );
    assert!(!summary.new_record && summary.best_ms.is_none());
    snapshot(app.world.as_mut().unwrap(), s, &name("results"));
    app.refresh_content_scene()?;
    let Scene::Content(scene) = app.world.as_mut().unwrap() else {
        unreachable!()
    };
    assert_eq!(
        scene.standing,
        hud::Standing::Local(summary.ranks.clone().unwrap())
    );
    scene.flags = 4;
    let s = app.session.as_mut().unwrap();
    assert!(s.engine.port_images_released(&images).unwrap());
    let images = handles(scene);
    app.replay_after_results()?;
    draw(&mut app)?;
    assert!(
        !app.personal_settled
            && !app.settlement_complete
            && app.race.as_ref().unwrap().ranks.is_none()
    );
    let s = app.session.as_mut().unwrap();
    assert!(s.local_drivers[0].keys.is_empty() && app.input.keys.is_empty());
    assert_eq!(s.driver_frames()?[1].position, [-4., 0., -58.]);
    snapshot(app.world.as_mut().unwrap(), s, &name("retry"));
    key(&mut app, Numpad8, true);
    for _ in 0..245 {
        draw(&mut app)?;
    }
    let before = app.session.as_mut().unwrap().driver_frames()?;
    assert!(before[0].speed_kmh < 1. && before[1].speed_kmh > 1.);
    key(&mut app, Numpad0, true);
    key(&mut app, Numpad0, false);
    draw(&mut app)?;
    let after = app.session.as_mut().unwrap().driver_frames()?;
    assert!(
        after[1].reset_kart_action && !after[0].reset_kart_action,
        "{after:?}"
    );
    assert_eq!(after[0].position, before[0].position);
    assert!(app.manual_reset()?);
    assert_eq!(app.session.as_mut().unwrap().driver_frames()?[1], after[1]);
    app.pause_input(PauseIntent::Escape)?;
    assert!(app.pause_menu_open());
    snapshot(
        app.world.as_mut().unwrap(),
        app.session.as_mut().unwrap(),
        &name("pause"),
    );
    assert!(app.session.as_ref().unwrap().local_drivers[0]
        .keys
        .is_empty());
    app.pause_input(PauseIntent::Resume)?;
    app.pause_input(PauseIntent::Escape)?;
    app.pause_input(PauseIntent::Retry)?;
    // Replay real keyboard edges on fresh grids. Check both the finish
    // animation and the later personal result while the other car is moving.
    for (tick, choice) in [
        (1312, PauseIntent::Retry),
        (1500, PauseIntent::Resume),
        (941, PauseIntent::Leave),
    ] {
        draw(&mut app)?;
        assert!(!app.personal_settled && !app.settlement_complete);
        let grid = app.session.as_mut().unwrap().driver_frames()?;
        assert_eq!(grid[0].position, [-10., 0., -57.]);
        assert_eq!(grid[1].position, [-4., 0., -58.]);
        assert!(grid.iter().all(|f| f.finish_ms.is_none()));
        let mut events = keys.iter().copied().peekable();
        for step in 1..=tick {
            while events.peek().is_some_and(|e| e.0 == step) {
                let (_, button, down) = events.next().unwrap();
                key(&mut app, button, down);
            }
            draw(&mut app)?;
            if choice == PauseIntent::Resume && step == 825 {
                // The first driver is done. Resume from the menu before the
                // second driver presses the accelerator at step 850.
                assert_eq!(app.escape_pressed(false)?, None);
                assert!(app.pause_menu_open());
                draw(&mut app)?;
                assert_eq!(choose(&mut app, choice, &name("resume-selected"))?, None);
                assert!(!app.pause_menu_open());
            }
        }
        if choice == PauseIntent::Resume {
            assert!(app.settlement_complete);
            assert_eq!(app.race.as_ref().unwrap().ranks, summary.ranks);
            for _ in 0..550 {
                if app.results_ready() {
                    break;
                }
                draw(&mut app)?;
            }
            assert!(app.results_ready());
            // Key repeats can span the transition from racing to results.
            assert_eq!(app.escape_pressed(true)?, None);
            assert_eq!(app.escape_pressed(false)?, Some(Outcome::Finished));
            snapshot(
                app.world.as_mut().unwrap(),
                app.session.as_mut().unwrap(),
                &name("resumed-results"),
            );
            app.replay_after_results()?;
        } else {
            pause_after_finish(&mut app, leader, choice)?;
        }
    }
    app.release_candidate();
    let mut gpu = app.entry_renderer.take().unwrap();
    assert!(gpu.port_images_released(&images).unwrap());
    clean(&mut gpu, &baseline);
    Ok(gpu)
}

fn pause_after_finish(app: &mut Desktop, leader: usize, choice: PauseIntent) -> Result<(), String> {
    use KeyCode::*;
    let tag = |stage: &str| format!("p{}-{choice:?}-{stage}", leader + 1);
    let live = 1 - leader;
    let s = app.session.as_mut().unwrap();
    let before = s.driver_frames()?;
    let result = s.last.results;
    assert!(before[leader].finish_ms.is_some());
    assert!(before[live].finish_ms.is_none() && before[live].speed_kmh > 1.);
    assert_eq!(app.escape_pressed(false)?, None);
    assert!(app.pause_menu_open());
    assert_eq!(app.escape_pressed(true)?, None);
    for _ in 0..16 {
        draw(app)?;
    }
    let s = app.session.as_mut().unwrap();
    let paused = s.driver_frames()?;
    assert!(app.input.keys.is_empty() && s.local_drivers[0].keys.is_empty());
    for i in 0..2 {
        assert_eq!(paused[i].phase, 5);
        assert_eq!(paused[i].position, before[i].position);
        assert_eq!(paused[i].elapsed_ms, before[i].elapsed_ms);
        assert_eq!(paused[i].finish_ms, before[i].finish_ms);
    }
    assert_eq!(s.last.results, result);
    snapshot(app.world.as_mut().unwrap(), s, &tag("paused"));
    assert_eq!(app.escape_pressed(false)?, None);
    assert!(!app.pause_menu_open());
    // No new simulation frame between these two key presses.
    assert_eq!(app.escape_pressed(false)?, None);
    assert!(app.pause_menu_open());
    assert_eq!(app.escape_pressed(false)?, None);
    assert!(!app.pause_menu_open());
    key(app, [ArrowUp, Numpad8][live], true);
    for _ in 0..5 {
        draw(app)?;
    }
    let s = app.session.as_mut().unwrap();
    let after = s.driver_frames()?;
    assert_eq!(after[leader].finish_ms, before[leader].finish_ms);
    assert_eq!(
        after[live].elapsed_ms,
        before[live].elapsed_ms + 5. * f64::from(TICK_MS)
    );
    assert_ne!(after[live].position, before[live].position);
    assert!(app.race.as_ref().unwrap().ranks.is_none());
    snapshot(app.world.as_mut().unwrap(), s, &tag("resumed"));
    assert_eq!(app.escape_pressed(false)?, None);
    assert!(app.pause_menu_open());
    assert_eq!(
        choose(app, choice, &tag("selected"))?,
        (choice == PauseIntent::Leave).then_some(Outcome::Quit)
    );
    Ok(())
}

fn choose(
    app: &mut Desktop,
    choice: PauseIntent,
    capture: &str,
) -> Result<Option<Outcome>, String> {
    use KeyCode::*;
    for _ in 0..hud::MENU.len() {
        if app.pause_keyboard.focused() == Some(choice) {
            break;
        }
        app.pause_menu_key(ArrowDown, ElementState::Pressed, false)?;
    }
    assert_eq!(app.pause_keyboard.focused(), Some(choice));
    assert_eq!(
        app.pause_menu_key(Enter, ElementState::Pressed, false)?,
        None
    );
    snapshot(
        app.world.as_mut().unwrap(),
        app.session.as_mut().unwrap(),
        capture,
    );
    app.pause_menu_key(Enter, ElementState::Released, false)
}

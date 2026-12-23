use super::*;
use crate::{
    session::{trace_action, Action, Observation, DISTANCES},
    ControlBindings, InputEdge, RaceOptions, RacePack, Records, Region, TICK_MS,
};

#[test]
#[ignore = "requires desktop GPU, OPENKART_TEST_P3563_DATA and isolated OPENKART_GHOST_DIR"]
fn local_pause_after_primary_finish() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let (track, kart, character) = ("village_R01", "dragonSaberX", "bazzi");
    let (pack, _) = RacePack::discover_for_race(
        &data,
        Region::Cn,
        Some([track, kart, character]),
        &mut |_| {},
    )?;
    let mut race = Race::load_from_pack(
        pack.with_records(Records::Disabled),
        track,
        kart,
        character,
        RaceOptions::new(1),
        None,
        None,
        &mut |_| {},
    )?;
    race.add_local_driver(ControlBindings::numeric_keypad())?;
    let client = race.legacy_mut()?.pack.take_client()?;
    let size = [960, 540];
    let gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    let mut app = Desktop::new(
        Some(race),
        DesktopOptions::new(size[0], size[1]),
        None,
        None,
    )?;
    app.send_display(RaceDisplayEvent::BeginEntry {
        previous_owns_simulation: false,
    });
    app.mount_candidate(gpu, Some(client))?;
    app.audio = None;
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    app.world.as_mut().unwrap().legacy()?.offscreen = true;
    app.draw_candidate(Instant::now)?;
    // Drive only P1 around the real course. Render the two pause states
    // directly without submitting every intermediate simulation tick.
    let s = app.session.as_mut().unwrap();
    let mut held = Action::default();
    let mut edges = [InputEdge::default(); 8];
    for tick in 1..12000 {
        let points = s
            .engine
            .sample_ahead(s.session, DISTANCES)
            .map_err(|e| e.to_string())?;
        let obs = Observation::project(&s.last.driving_frame(false, 0), points);
        let next = trace_action(obs, tick);
        s.advance(
            app.clock.step_fixed(f64::from(TICK_MS)),
            next.edges(held, &mut edges),
        )?;
        held = next;
        if tick == 360 {
            let scene = app.world.as_mut().unwrap();
            scene
                .draw(
                    &mut s.engine,
                    app.client.as_mut(),
                    &s.last,
                    0.,
                    1,
                    ViewportMetrics::from_physical(size, 1.),
                    (false, None),
                )
                .map_err(|e| e.to_string())?;
            let target = scene.notice_backdrop(size).unwrap();
            let ([width, height], pixels) = s
                .engine
                .read_presented_rgba(target)
                .map_err(|e| e.to_string())?;
            let mut different = 0;
            for y in height / 3..2 * height / 3 {
                for x in width / 8..3 * width / 8 {
                    let a = ((y * width + x) * 4) as usize;
                    let b = a + 2 * width as usize;
                    different += usize::from(pixels[a..a + 3] != pixels[b..b + 3]);
                }
            }
            assert!(
                different > 1000,
                "identical chase views after P1 moved away"
            );
            if let Some(dir) = std::env::var_os("OPENKART_C2_CAPTURE_DIR") {
                scene
                    .save_png(&mut s.engine, &PathBuf::from(dir).join("pair-moving.png"))
                    .map_err(|e| e.to_string())?;
            }
        }
        if s.last.finished {
            break;
        }
    }
    assert!(s.last.finished);
    let time = s.driver_frames()?[0].finish_ms.unwrap();
    for phase in [3, 4] {
        for _ in 0..500 {
            let s = app.session.as_mut().unwrap();
            if s.last.phase == phase {
                break;
            }
            s.advance(app.clock.step_fixed(f64::from(TICK_MS)), &[])?;
        }
        assert_eq!(app.session.as_ref().unwrap().last.phase, phase);
        assert_eq!(app.escape_pressed(false)?, None);
        assert!(app.pause_menu_open());
        let s = app.session.as_mut().unwrap();
        s.advance(app.clock.step_fixed(f64::from(TICK_MS)), &[])?;
        let frames = s.driver_frames()?;
        assert!(frames.iter().all(|f| f.phase == 5));
        assert_eq!(frames[0].finish_ms, Some(time));
        assert_eq!(frames[1].finish_ms, None);
        let scene = app.world.as_mut().unwrap();
        let finish = scene
            .draw(
                &mut s.engine,
                app.client.as_mut(),
                &s.last,
                0.,
                1,
                ViewportMetrics::from_physical(size, 1.),
                (false, None),
            )
            .map_err(|e| e.to_string())?;
        assert!(finish.is_some_and(|f| f.finish_at_ms.is_some() && f.results.is_none()));
        assert!(scene.next_pause_focus(None, 1).is_some());
        assert_eq!(app.escape_pressed(false)?, None);
        assert_eq!(app.session.as_ref().unwrap().last.phase, phase);
    }
    app.release_candidate();
    Ok(())
}

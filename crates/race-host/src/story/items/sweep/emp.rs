use super::*;

#[test]
#[ignore = "requires P1141 and P1616"]
fn concurrent_pickups_ignore_seat_order() -> Result<(), String> {
    for (version, seed, teams, shot) in [
        (1141, 1874, false, Item::AreaUfo),
        (1616, 1929, false, Item::AreaUfo),
        (1616, 1170, true, Item::Ufo),
    ] {
        let path =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing package")?;
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1; 2],
            &[[0.; 3], [0., 0., 350.]],
            teams,
            Purpose::Grid,
        )?;
        let mut results = vec![];
        for owner in 0..2 {
            let target = 1 - owner;
            let mut cars = [racer(0, 0.), racer(1, 0.)];
            cars[target] = racer(target as u8, 350.);
            if teams {
                cars[owner].team = Some(1);
                cars[target].team = Some(2);
            }
            let mut state = ItemState::new(2, 2, seed);
            state.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[owner].slot, Some(shot));
            assert_eq!(state.cars[target].slot, Some(Item::Emp));
            for step in 1..=32 {
                cars.iter_mut().for_each(|p| p.pressed = step == 1);
                state.release_finished(step * 16);
                state.tick(
                    &bank.rules,
                    &cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )?;
            }
            assert!(state.casts.iter().all(|c| !c.hit));
            let mut replay = state.clone();
            for run in [&mut state, &mut replay] {
                let mut after_emp = 0;
                for step in 33..=95 {
                    run.release_finished(step * 16);
                    run.tick(
                        &bank.rules,
                        &cars,
                        step * 16,
                        step.into(),
                        0,
                        fixed_destination,
                    )?;
                    if step == 33 {
                        assert!(run
                            .casts
                            .iter()
                            .any(|c| c.name == "emp" && c.hit && c.end == 2028));
                        assert_eq!(
                            run.casts.iter().any(|c| c.name == shot.name() && !c.hit),
                            shot == Item::AreaUfo
                        );
                        after_emp = run.rng;
                    }
                }
                if shot == Item::AreaUfo {
                    assert_eq!(run.events.len(), 1);
                    let event = &run.events[0];
                    assert_eq!(
                        (event.item, event.target as usize, event.outcome),
                        (shot, target, Outcome::Hit)
                    );
                    assert!(run
                        .casts
                        .iter()
                        .any(|c| c.name == shot.name() && c.hit && c.end == 4520));
                    assert_eq!(
                        run.rng,
                        after_emp.wrapping_mul(1664525).wrapping_add(1013904223)
                    );
                } else {
                    assert!(run.events.is_empty());
                    assert_eq!(run.rng, after_emp);
                }
            }
            assert_eq!(state, replay);
            let mut next = state.rng;
            results.push((
                state.rng,
                state.awards,
                bank.rules.draws.choose(&mut next, &cars, &cars[owner]),
            ));
        }
        assert_eq!(results[0], results[1]);
    }
    Ok(())
}

// Explicitly load both items, including when they are absent from a draw table.
#[test]
#[ignore = "requires P1243 and P3563"]
fn emp_distinguishes_ordinary_and_area_drag() -> Result<(), String> {
    for version in [1243, 3563] {
        let path =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing package")?;
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        for teams in [false, true] {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1; 3],
                &[[1000.; 3]],
                teams,
                Purpose::Grid,
            )?;
            bank.load_items(
                &mut client,
                vec!["areaUfo".into(), "ufo".into(), "emp".into()],
            )?;
            // The pulse can resolve in flight, on the very same tick as
            // the impacts, or while both slowdowns are already active.
            for step in [1, 63, 96] {
                let mut cars = field();
                if teams {
                    cars[0].team = Some(1);
                    cars[1].team = Some(1);
                    cars[2].team = Some(2);
                }
                let mut state = ItemState::new(3, 1, 42);
                state.cars[0].slot = Some(Item::Ufo);
                state.cars[1].slot = Some(Item::AreaUfo);
                state.cars[2].slot = Some(Item::Emp);
                for tick in 1..=129 {
                    cars[0].pressed = tick == 1;
                    cars[1].pressed = tick == 1;
                    cars[2].pressed = tick == step;
                    state.tick(
                        &bank.rules,
                        &cars,
                        tick * 16,
                        tick.into(),
                        0,
                        fixed_destination,
                    )?;
                    if tick == 1 {
                        assert!(state.casts.iter().any(|c| c.name == "ufo" && !c.hit));
                    }
                    if tick == step + 32 {
                        assert!(state
                            .casts
                            .iter()
                            .any(|c| c.name == "emp" && c.hit && c.end == tick * 16 + 1500));
                    }
                    if tick == 95 {
                        assert_eq!(
                            state
                                .events
                                .iter()
                                .any(|e| e.item == Item::Ufo && e.outcome == Outcome::Hit),
                            step == 96
                        );
                    }
                }
                assert!(!state.casts.iter().any(|c| c.name == "ufo"));
                assert!(state
                    .casts
                    .iter()
                    .any(|c| c.name == "areaUfo" && c.target == 2 && c.phase == "hit"));
                assert!(state
                    .casts
                    .iter()
                    .any(|c| c.name == "areaUfo" && c.target == 0 && c.phase == "area"));
            }
        }
    }
    Ok(())
}

// Script the incoming contact separately from the mission's own inventory.
// The opponent, clock offset, movement, and race-host dispatch are real.
#[test]
#[ignore = "requires P3563"]
fn npc_area_deadline_uses_race_time() -> Result<(), String> {
    let once = route_with_contact(false, false)?;
    let refreshed = route_with_contact(true, false)?;
    let with_emp = route_with_contact(true, true)?;
    assert_eq!(refreshed, with_emp);
    assert_eq!(once[0], refreshed[0]);
    assert!(once[1] > refreshed[1]);
    Ok(())
}

fn route_with_contact(refresh: bool, emp: bool) -> Result<[f64; 2], String> {
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
    let mut m = pack.story_mission("Castle_Episode1:5:0")?;
    pack.prepare_story_kart(&mut m, "solid4")?;
    let mut race = crate::Race::load_from_pack(
        pack.with_records(crate::Records::Disabled),
        &m.track,
        "solid4",
        "taki",
        crate::RaceOptions::new(m.laps),
        None,
        None,
        &mut |_| {},
    )?;
    race.attach_story(m)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    const START: u32 = 4512;
    for step in 0..=START / 16 {
        s.advance(f64::from(step * 16), &[])?;
        m.update(&mut s)?;
    }
    let id = s.story_fleet.unwrap();
    let now = s.last.elapsed_ms as u32;
    assert_eq!((s.last.time_ms as u32, now), (14512, 1512));
    let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
    let mut bank = RaceItems::field_for_grid(
        &mut client,
        "village_R01",
        vec![1; 3],
        &[[1000.; 3]],
        true,
        Purpose::Story,
    )?;
    bank.load_items(&mut client, vec!["areaUfo".into(), "emp".into()])?;
    assert!(matches!(
        bank.motion
            .command("areaUfo", "area", s.last.time_ms as u32, 1000),
        openkart_simulation::race_driver::ItemReaction::AreaUfo { until: 15512 }
    ));
    let mut cars = [racer(0, 20.), racer(1, 18.), racer(2, 0.)];
    cars[0].team = Some(1);
    cars[1].team = Some(1);
    cars[2].team = Some(2);
    let mut game = ItemState::new(3, 1, 42);
    cars[2].pressed = true;
    game.cars[2].slot = Some(Item::AreaUfo);
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[2].pressed = false;
    let mut samples = [0.; 2];
    let mut deadline = 0;
    let mut received_emp = false;
    for delta in (0..=1920).step_by(16) {
        let time = now + delta;
        if delta != 0 {
            s.advance(f64::from(START + delta), &[])?;
            assert_eq!(s.last.elapsed_ms as u32, time);
            let raw = s
                .engine
                .story_fleet_command(id, &json!({"op":"story-tick","time":time}).to_string())
                .map_err(|e| e.to_string())?;
            let reply: Value = serde_json::from_str(&raw).unwrap();
            let o = &reply["result"][0];
            if time < deadline {
                assert_eq!(o["slowUntil"], deadline);
            }
            if let Some(i) = [2504, 3432].iter().position(|&n| n == time) {
                samples[i] = o["route"]["distance"].as_f64().unwrap();
            }
        }
        if delta == 16 && emp {
            game.cars[0].slot = Some(Item::Emp);
        }
        cars[0].pressed = delta == 16 && emp;
        cars[1].pos[2] = if delta == 0 || refresh && delta == 240 {
            18.
        } else {
            0.
        };
        let actions = game.tick(
            &bank.rules,
            &cars,
            time,
            u64::from(time / 16),
            0,
            fixed_destination,
        )?;
        for action in actions {
            let Action::Impact(index) = action else {
                continue;
            };
            let c = &mut game.casts[index];
            if c.target != 1 {
                continue;
            }
            if c.name == "emp" {
                received_emp = true;
            } else {
                assert_eq!(c.phase, "area");
                deadline = time + 1000;
                assert_eq!(c.end, deadline);
            }
            bank.motion
                .0
                .get_mut(&c.name)
                .unwrap()
                .hit(&mut s, id, c, time, &[json!({})])?;
        }
    }
    assert_eq!(received_emp, emp);
    assert_eq!(deadline, if refresh { 2752 } else { 2512 });
    Ok(samples)
}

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

use super::*;
use Item::*;

fn rules() -> ItemRules {
    let mut bank = test_rules(Thunderbolt);
    let d = bank.defs.get_mut(Thunderbolt.name()).unwrap();
    d.use_ms = 500;
    d.duration
        .extend([("warn", 1000), ("pre", 600), ("special", 1000)]);
    bank.defs.extend(test_rules(Shield).defs);
    bank.defs.extend(test_rules(Angel).defs);
    bank.defs.get_mut(Angel.name()).unwrap().affect_ms = 3000;
    bank
}

#[test]
fn thunderbolt_includes_hidden_opponents_in_race_order() -> Result<(), String> {
    for distance in [-1., 22.] {
        let mut cars = field();
        cars[2].distance = distance;
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].invisible_until = 200;
        game.cars[1].slot = Some(Thunderbolt);
        let targets = if distance < 0. { vec![0] } else { vec![2, 0] };
        let bank = rules();
        let mut times: Vec<_> = (0..=3104).step_by(16).collect();
        times.extend([499, 500, 999, 1000, 1599, 3099, 3100]);
        times.sort_unstable();
        for elapsed in times {
            let now = elapsed + 16;
            game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
            cars[1].pressed = false;
            assert!(game.cars[1].slot.is_none());
            if matches!(elapsed, 0 | 1600) {
                let outcome = if elapsed == 0 {
                    Outcome::Cast
                } else {
                    Outcome::Hit
                };
                assert_eq!(
                    game.events
                        .iter()
                        .map(|e| (e.target, e.outcome))
                        .collect::<Vec<_>>(),
                    targets.iter().map(|&k| (k, outcome)).collect::<Vec<_>>()
                );
            } else {
                assert!(game.events.is_empty());
            }
            let mut casts = game.casts.iter();
            if elapsed < 500 {
                let parent = casts.next().unwrap();
                assert_eq!((parent.phase, parent.target, parent.end), ("use", 1, 516));
            }
            if elapsed < 3100 {
                let stage = match elapsed {
                    0..1000 => ("warn", 16, 1016),
                    1000..1600 => ("pre", 1016, 1616),
                    _ => ("hit", 1616, 3116),
                };
                for &k in &targets {
                    let c = casts.next().unwrap();
                    assert_eq!(c.target, usize::from(k));
                    assert_eq!((c.phase, c.impact, c.end), stage);
                }
            }
            assert!(casts.next().is_none());
        }
    }
    Ok(())
}

#[test]
fn lightning_ties_use_vehicle_ids_and_empty_cast_spends_only_front() -> Result<(), String> {
    for ids in [[12, 41, 7], [41, 12, 7]] {
        for ahead in [false, true] {
            let mut cars = field();
            cars[0].distance = if ahead { 1.0_f64.next_up() } else { 1. };
            cars[1].distance = 1.;
            cars[2].team = Some(1);
            cars[1].team = Some(1);
            cars[0].team = Some(2);
            cars[1].pressed = true;
            let mut game = ItemState::new(3, 0, 42);
            assert!(game.cars[1].insert(Thunderbolt, 2, 0));
            assert!(game.cars[1].insert(Booster, 2, 700));
            game.tick_on_course_with_ids(&rules(), &cars, 16, 1, 0, &mut NoCourse, &|i| ids[i])?;
            let fired = ahead || ids[0] > ids[1];
            assert_eq!(game.events.len(), usize::from(fired));
            if fired {
                assert_eq!(game.events[0].target, 0);
            }
            assert_eq!(game.cars[1].count(), 1);
            assert_eq!(game.cars[1].slot, Some(Booster));
            assert!(!game.cars[1].front_ready(699));
            assert!(game.cars[1].front_ready(700));
        }
    }
    Ok(())
}

#[test]
fn team_lightning_checks_angel_at_dispatch_and_again_at_impact() -> Result<(), String> {
    let bank = rules();
    for angel in [0, 2] {
        for activation in [16, 32, 48] {
            let mut cars = field();
            for (i, car) in cars.iter_mut().enumerate() {
                car.team = Some(if i == 1 { 1 } else { 2 });
            }
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(Thunderbolt);
            game.cars[angel].slot = Some(Angel);
            for now in [16, 32, 48, 1632] {
                cars[angel].pressed = now == activation;
                cars[1].pressed = now == 32;
                game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
                let events = game
                    .events
                    .iter()
                    .filter(|e| e.item == Thunderbolt)
                    .map(|e| e.outcome)
                    .collect::<Vec<_>>();
                if now == 32 {
                    assert_eq!(events, [Outcome::Cast; 2]);
                }
                if matches!(now, 32 | 48) {
                    assert_eq!(
                        game.casts.iter().filter(|c| c.phase == "warn").count(),
                        if activation > 32 { 2 } else { 0 }
                    );
                }
                if now == 1632 {
                    if activation > 32 {
                        assert_eq!(events, [Outcome::Blocked; 2]);
                    } else {
                        assert!(events.is_empty());
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn lightning_rechecks_late_shield_after_skipping_both_deadlines() -> Result<(), String> {
    let mut game = ItemState::new(3, 0, 42);
    let bank = rules();
    let mut cars = field();
    game.cars[1].slot = Some(Thunderbolt);
    cars[1].pressed = true;
    game.tick(&bank, &cars, 16, 1, 0, fixed_destination)?;
    cars[1].pressed = false;
    game.cars[0].slot = Some(Shield);
    cars[0].pressed = true;
    game.tick(&bank, &cars, 1616, 101, 0, fixed_destination)?;
    assert_eq!(
        game.casts
            .iter()
            .filter(|c| c.item == Thunderbolt)
            .map(|c| (c.target, c.phase, c.end))
            .collect::<Vec<_>>(),
        [(2, "hit", 3116), (0, "special", 2616)]
    );
    assert_eq!(game.cars[0].shield_expiry(), 0);
    Ok(())
}

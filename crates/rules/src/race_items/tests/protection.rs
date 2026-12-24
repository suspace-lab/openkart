use super::*;

#[test]
fn overlapping_shields_keep_cast_order_owner_and_expiry() -> Result<(), String> {
    use Item::*;
    let mut rules = test_rules(WaterFly);
    for (item, use_ms) in [(Shield, 2000), (SuperShield, 3000)] {
        rules.defs.insert(
            item.name().into(),
            Definition {
                use_ms,
                ..Default::default()
            },
        );
    }
    // A nearer teammate is not the target. Its own shield must stay registered.
    let mut cars = [racer(0, 0.), racer(1, 10.), racer(2, 20.)];
    for car in &mut cars {
        car.team = Some(if car.slot == 2 { 2 } else { 1 });
    }
    rules.gear[2].pet_water_fly = Some(100);
    for (first, second) in [(SuperShield, Shield), (Shield, SuperShield)] {
        let mut game = ItemState::new(3, 0, 17);
        for (step, owner, item) in [
            (0, 2, first),
            (1, 1, SuperShield),
            (2, 2, second),
            (3, 0, WaterFly),
        ] {
            game.cars[owner].slot = Some(item);
            cars[owner].pressed = true;
            game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            cars[owner].pressed = false;
        }
        let second_until = 2 + steps(rules.defs[second.name()].use_ms);
        assert_eq!(
            game.cars[2].shield_expiry(),
            second_until.max(steps(rules.defs[first.name()].use_ms))
        );
        game.tick(&rules, &cars, 97 * 16, 97, 0, fixed_destination)?;
        assert_eq!(
            (game.events[0].target, game.events[0].outcome),
            (2, Outcome::Blocked)
        );
        assert_eq!(game.cars[2].shield_expiry(), second_until);
        assert_eq!(game.cars[1].shield_expiry(), 189);
        let view = game.presentation();
        assert!(view.active.iter().any(|c| c.owner == 2 && c.item == second));
        assert!(!view.active.iter().any(|c| c.owner == 2 && c.item == first));
        game.tick(
            &rules,
            &cars,
            second_until as u32 * 16,
            second_until,
            0,
            fixed_destination,
        )?;
        assert_eq!(game.cars[2].shield_expiry(), 0);
    }
    Ok(())
}

#[test]
fn persistent_protection_starts_with_one_launch_and_parallel_recipients() -> Result<(), String> {
    for item in [Item::Angel, Item::GoldShield, Item::ProtectShield] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.use_ms = 500;
        d.affect_ms = 2400;
        for teams in [false, true] {
            let mut cars = field();
            if teams {
                for (racer, team) in cars.iter_mut().zip([1, 2, 1]) {
                    racer.team = Some(team);
                }
            }
            let targets = if teams && item == Item::Angel {
                vec![0, 2]
            } else {
                vec![2]
            };
            let mut game = ItemState::new(3, 0, 42);
            game.cars[2].slot = Some(item);
            cars[2].pressed = true;
            game.tick(&rules, &cars, 160, 10, 0, fixed_destination)?;
            cars[2].pressed = false;
            let initial = game.presentation();
            let cues: Vec<_> = initial
                .cues
                .iter()
                .map(|e| (e.phase.as_str(), e.target, e.time))
                .collect();
            let expected: Vec<_> = std::iter::once(("use", 2, 160))
                .chain(targets.iter().map(|&target| ("hit", target, 160)))
                .collect();
            assert_eq!(cues, expected, "{item:?} {teams}");
            let checkpoint = game.clone();
            for step in [10, 41, 42, 159, 160] {
                if step != 10 {
                    game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                }
                let view = game.presentation();
                assert!(view.validate(3, step + 1, 0));
                assert!(view.cues.iter().all(|c| c.time == 160));
                let rows: Vec<_> = view
                    .active
                    .iter()
                    .map(|c| (c.phase.as_str(), c.target, c.at, c.until))
                    .collect();
                let expected: Vec<_> = (step < 42)
                    .then_some(("use", 2, 160, 660))
                    .into_iter()
                    .chain(
                        targets
                            .iter()
                            .filter(|_| step < 160)
                            .map(|&target| ("hit", target, 160, 2560)),
                    )
                    .collect();
                assert_eq!(rows, expected, "{item:?} {teams} step {step}");
                if step == 42 {
                    let mut replay = checkpoint.clone();
                    replay.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                    assert_eq!(game, replay);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn parallel_protection_keeps_same_tick_launch_order() -> Result<(), String> {
    let mut rules = test_rules(Item::Shield);
    rules.defs.insert(
        Item::Angel.name().into(),
        Definition {
            use_ms: 500,
            affect_ms: 4000,
            ..Default::default()
        },
    );
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    for (slot, item) in [(0, Item::Shield), (2, Item::Angel)] {
        game.cars[slot].slot = Some(item);
        cars[slot].pressed = true;
    }
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    let view = game.presentation();
    let launches: Vec<_> = view
        .cues
        .iter()
        .filter(|c| c.phase == "use")
        .map(|c| c.owner)
        .collect();
    assert_eq!(launches, [0, 2]);
    Ok(())
}

#[test]
fn persistent_protection_respects_registration_order() -> Result<(), String> {
    use Item::*;
    let mut rules = test_rules(WaterFly);
    for item in [Shield, SirenShield, GoldShield, ProtectShield, Angel] {
        rules.defs.insert(
            item.name().into(),
            Definition {
                use_ms: if item == Shield { 2000 } else { 500 },
                affect_ms: if item == Shield { 0 } else { 2000 },
                duration: BTreeMap::from([("siren", 2000)]),
                ..Default::default()
            },
        );
    }
    for persistent in [GoldShield, ProtectShield, Angel] {
        for single in [Shield, SirenShield] {
            for single_first in [true, false] {
                let mut game = ItemState::new(3, 0, 17);
                let mut cars = [racer(0, 0.), racer(1, 10.), racer(2, 20.)];
                for car in &mut cars {
                    car.team = Some(if car.slot == 0 { 1 } else { 2 });
                }
                let source = if persistent == Angel { 2 } else { 1 };
                let mut uses = [(1, single), (source, persistent)];
                if !single_first {
                    uses.reverse();
                }
                for (t, (seat, item)) in uses
                    .into_iter()
                    .chain([(0, WaterFly), (0, WaterFly)])
                    .enumerate()
                {
                    game.cars[seat].slot = Some(item);
                    cars[seat].pressed = true;
                    game.tick(&rules, &cars, t as u32 * 16, t as u64, 0, fixed_destination)?;
                    cars[seat].pressed = false;
                }
                for t in [96, 97] {
                    game.tick(&rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
                    assert_eq!(game.events[0].outcome, Outcome::Blocked);
                }
                assert_eq!(
                    game.cars[1].shield_expiry() == 0,
                    single_first,
                    "{single:?} {persistent:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn recast_protection_survives_earlier_expiry() -> Result<(), String> {
    use Item::*;
    for (first, second) in [
        (Angel, Angel),
        (GoldShield, GoldShield),
        (ProtectShield, ProtectShield),
        (SirenShield, SirenShield),
        (Angel, GoldShield),
        (GoldShield, ProtectShield),
        (ProtectShield, Angel),
    ] {
        let mut rules = test_rules(WaterFly);
        for item in [first, second] {
            rules.defs.insert(
                item.name().into(),
                Definition {
                    use_ms: 500,
                    affect_ms: if item == SirenShield { 1500 } else { 2000 },
                    duration: BTreeMap::from([("siren", 1500)]),
                    ..Default::default()
                },
            );
        }
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 0);
        // The second protection expires at step 150. The first has gone by step 125.
        for (step, seat, kind) in [
            (0, 0, first),
            (25, 0, second),
            (31, 1, WaterFly),
            (56, 1, WaterFly),
        ] {
            cars[seat].pressed = true;
            game.cars[seat].slot = Some(kind);
            game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            cars[seat].pressed = false;
        }
        for step in [57, 125, 150] {
            game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            if step != 57 {
                let event = game.events.iter().find(|e| e.item == WaterFly).unwrap();
                assert_eq!(event.target, 0);
                assert_eq!(
                    event.outcome,
                    if step == 125 {
                        Outcome::Blocked
                    } else {
                        Outcome::Hit
                    },
                    "{first:?} then {second:?}"
                );
            }
        }
    }
    Ok(())
}

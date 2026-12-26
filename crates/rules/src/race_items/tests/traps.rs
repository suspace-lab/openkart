use super::*;

#[test]
fn scenario_traps_keep_a_single_rear_site() -> Result<(), String> {
    for item in [
        Item::Banana,
        Item::BigBanana,
        Item::Mine,
        Item::WaterMine,
        Item::DuckMine,
        Item::EggMine,
        Item::GoldEggMine,
        Item::SpringMine,
        Item::CogWheelMine,
    ] {
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&test_rules(item), &cars, 0, 0, 0, fixed_destination)?;
        assert!(game.cars[1].slot.is_none());
        assert_eq!(game.casts.len(), 1);
        assert_eq!(game.casts[0].from, [0., 0., -2.]);
        assert!(game.casts[0].mine_launch.is_none());
        // Scenario traps retain their owner exclusion even after arming.
        cars[1] = racer(1, -2.);
        let actions = game.tick(&test_rules(item), &cars, 3008, 188, 0, fixed_destination)?;
        assert!(actions.is_empty(), "{item:?}");
        assert_eq!(game.casts[0].phase, "set", "{item:?}");
    }
    Ok(())
}

#[test]
fn room_mines_match_classic_ground_contacts() -> Result<(), String> {
    use crate::item_vectors::{group, GroundContact};

    for case in group::<GroundContact>("groundContact") {
        let item = match case.item {
            17 => Item::Mine,
            45 => Item::DuckMine,
            id => panic!("unknown mine {id}"),
        };
        let mut bank = test_rules(item);
        bank.defs.get_mut(item.name()).unwrap().use_ms = 1000;
        let mut cars = [racer(0, 0.), racer(1, 0.)];
        cars[0].pos = case.local;
        cars[1].pos = case.enemy;
        let mut game = ItemState::new(2, 0, 42);
        let mut course = FixedSite([0.; 3]);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        game.tick_on_course(&bank, &cars, 0, 0, 0, &mut course)?;
        cars[0].pressed = false;
        for at in [999, 1000, 1001] {
            game.tick_on_course(&bank, &cars, at, steps(at), 0, &mut course)?;
            let hits: Vec<_> = game
                .events
                .iter()
                .filter(|event| event.outcome == Outcome::Hit)
                .map(|event| ["local", "enemy"][usize::from(event.target)])
                .collect();
            if at == 1000 {
                assert_eq!(hits, case.targets, "{}", case.id);
            } else {
                assert!(hits.is_empty(), "{} at {at}", case.id);
            }
        }
    }
    Ok(())
}

#[test]
fn team_placed_trap_can_be_triggered_by_teammate() -> Result<(), String> {
    for item in [Item::Banana, Item::Mine] {
        let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 10.)];
        for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
            car.team = Some(team);
        }
        let rules = test_rules(item);
        let mut game = ItemState::new(3, 0, 42);
        let mut course = FixedSite([0.; 3]);
        cars[0].pressed = true;
        game.cars[0].slot = Some(item);
        game.tick_on_course(&rules, &cars, 0, 0, 0, &mut course)?;
        cars[0].pressed = false;
        game.tick_on_course(&rules, &cars, 1504, 94, 0, &mut course)?;
        assert_eq!(game.events.len(), 1, "{item:?}");
        let hit = &game.events[0];
        assert_eq!((hit.owner, hit.target, hit.outcome), (0, 1, Outcome::Hit));
    }
    Ok(())
}

#[test]
fn placed_mine_requires_strict_up_alignment_at_the_same_distance() -> Result<(), String> {
    let rules = test_rules(Item::Mine);
    for dot in [-1., 0.4999, 0.5, 0.5001, 1.] {
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(Item::Mine);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        // Rotating the owner after placing the mine must not rotate its up axis.
        cars[1].anchor[10] = -1.;
        cars[0] = racer(0, -2.);
        cars[0].anchor[8] = (1_f64 - dot * dot).sqrt();
        cars[0].anchor[10] = dot;
        let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(
            matches!(actions.as_slice(), [Action::Impact(_)]),
            dot > 0.5,
            "{dot}"
        );
        if dot <= 0.5 {
            cars[0] = racer(0, -2.);
            assert!(matches!(
                game.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?
                    .as_slice(),
                [Action::Impact(_)]
            ));
        }
    }
    Ok(())
}

#[test]
fn mines_share_egg_defenses_but_only_plain_mines_can_award_lucci() -> Result<(), String> {
    for item in [
        Item::Mine,
        Item::DuckMine,
        Item::EggMine,
        Item::GoldEggMine,
        Item::SpringMine,
        Item::CogWheelMine,
        Item::WaterMine,
    ] {
        for (keys, lucci, shield) in [
            (&["mineWithEggMine"][..], 0, false),
            (&["mineWithKindOfEgg"][..], 0, false),
            (&["mine"][..], 0, false),
            (&["eatMine"][..], 0, false),
            (&["eatMine", "mine"][..], 0, false),
            (&["eatMine", "mine"][..], 100, false),
            (&["eatMine", "mineWithEggMine"][..], 100, true),
            (&["waterMine"][..], 0, false),
        ] {
            let mut rules = test_rules(item);
            rules.karts[0] = 1;
            let d = rules.defs.get_mut(item.name()).unwrap();
            d.duration.extend([
                ("eat", 800),
                ("eatBonus", 900),
                ("guard", 500),
                ("explode", 1000),
            ]);
            d.blast = 1.;
            for key in keys {
                rules
                    .bonuses
                    .entry(1)
                    .or_default()
                    .chance
                    .insert((*key).into(), 100);
            }
            rules.gear[0].lucci_mine = lucci;
            let mut cars = field();
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            cars[0] = racer(0, -2.);
            cars[0].balloon = Some((100, 1));
            if shield {
                game.cars[0].shield_until = 200;
            }
            let before = game.rng;
            let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
            let award = item == Item::Mine && lucci == 100;
            let eat = (item == Item::Mine && keys.contains(&"mine"))
                || (item != Item::WaterMine && keys.iter().any(|s| s.starts_with("mineWith")));
            let blocked = shield || eat || (item == Item::WaterMine && keys.contains(&"waterMine"));
            assert_eq!(
                game.events[0].outcome,
                if blocked {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                },
                "{item:?} {keys:?}"
            );
            assert_eq!(game.awards, u32::from(award));
            if award {
                // A qualifying mine rolls once for the kart and once for
                // the character, including when protection hides the effect.
                let expected = (0..2).fold(before, |seed, _| {
                    seed.wrapping_mul(1664525).wrapping_add(1013904223)
                });
                assert_eq!(game.rng, expected);
            }
            assert_eq!(game.cars[0].shield_until, 0);
            assert_eq!(game.cars[0].slot, None);
            assert_eq!(actions.is_empty(), blocked);
            if eat {
                let phase = game.casts.iter().find(|c| c.target == 0).map(|c| c.phase);
                assert_eq!(
                    phase,
                    if shield {
                        None
                    } else if award {
                        Some("eatBonus")
                    } else {
                        Some("eat")
                    }
                );
            }
        }
    }
    Ok(())
}

#[test]
fn room_banana_owner_and_slope_contacts() -> Result<(), String> {
    struct Course;
    impl ItemCourse for Course {
        fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
            unreachable!()
        }
        fn traps(
            &mut self,
            _: usize,
            car: &Racer,
            item: Item,
        ) -> Result<Option<Vec<TrapSite>>, &'static str> {
            Ok(Some(vec![TrapSite::banana(
                [0.; 3],
                [0.8, 0., 0.6],
                &car.anchor,
                (item == Item::BigBanana).then_some([0., 1., 0.]),
            )]))
        }
    }
    for item in [Item::Banana, Item::BigBanana] {
        let mut rules = test_rules(item);
        rules.defs.get_mut(item.name()).unwrap().use_ms = 500;
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick_on_course(&rules, &cars, 0, 0, 0, &mut Course)?;
        let pose = game.presentation().active[0].ground.unwrap();
        if item == Item::BigBanana {
            assert!((pose[8] - 0.8).abs() < 1e-6 && (pose[10] - 0.6).abs() < 1e-6);
            assert!(pose[0] < -0.59 && pose[5] < -0.99 && pose[2] > 0.79);
        }
        for (time, owner, up, expected) in [
            (499, true, 1., false),
            (500, true, 1., item == Item::Banana),
            (1499, true, 1., item == Item::Banana),
            (1500, true, 1., true),
            (500, false, -1., false),
            (500, false, 1., true),
        ] {
            let mut copy = game.clone();
            let mut field = field();
            let target = if owner { 1 } else { 0 };
            if !owner {
                field[0] = racer(0, 0.);
                field[1] = racer(1, 20.);
            }
            field[target].anchor[10] = up;
            let actions =
                copy.tick_on_course(&rules, &field, time, (time / 16).into(), 0, &mut Course)?;
            assert_eq!(
                matches!(actions.as_slice(), [Action::Impact(_)]),
                expected,
                "{item:?} {time} {target} {up}"
            );
            if expected {
                assert_eq!(copy.events.last().unwrap().target as usize, target);
            }
        }
    }
    Ok(())
}

#[test]
fn banana_contact_reward_is_not_a_generic_shield_bonus() -> Result<(), String> {
    for (resist, shield, full, awards) in [
        (true, false, false, 1),
        (true, true, false, 1),
        (true, false, true, 0),
        (false, true, false, 0),
        (false, false, false, 1),
    ] {
        let mut rules = test_rules(Item::Banana);
        rules
            .defs
            .get_mut("banana")
            .unwrap()
            .duration
            .insert("eat", 2000);
        rules.karts[0] = 1;
        let bonus = rules.bonuses.entry(1).or_default();
        bonus.fired.insert("banana".into(), ("booster".into(), 100));
        if resist {
            bonus.chance.insert("banana".into(), 100);
        }
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(Item::Banana);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        if shield {
            game.cars[0].shield_until = 200;
        }
        if full {
            cars[0].parameters.capacity = 1;
            game.cars[0].slot = Some(Item::Rocket);
        }
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        let outcome = if shield || resist {
            Outcome::Blocked
        } else {
            Outcome::Hit
        };
        assert_eq!(game.events[0].outcome, outcome);
        assert_eq!(game.cars[0].shield_expiry(), 0);
        assert_eq!(
            game.casts[0].phase,
            if shield {
                "guard"
            } else if resist {
                "eat"
            } else {
                "hit"
            }
        );
        game.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?;
        assert_eq!(game.awards, awards);
        // Contact at 1504 ms grants the item, independently of the launch at 0.
        assert_eq!(
            game.cars[0].usable_at[0],
            if awards == 1 { 2004 } else { 0 }
        );
        assert_eq!(
            game.cars[0].slot,
            if full {
                Some(Item::Rocket)
            } else {
                (awards == 1).then_some(Item::Booster)
            }
        );
        assert_eq!(
            game.cars[0].names().count(),
            usize::from(full || awards == 1)
        );
    }
    Ok(())
}

#[test]
fn ground_traps_only_roll_a_configured_hit_reward() -> Result<(), String> {
    for item in [Item::BigBanana, Item::Oil] {
        let mut rules = test_rules(item);
        let bonus = rules.bonuses.entry(0).or_default();
        bonus.chance.insert("banana".into(), 100);
        bonus
            .fired
            .insert(item.name().into(), ("booster".into(), 100));
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        let next = game.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        assert_eq!(game.awards, 1);
        assert_eq!(game.rng, next);
    }
    Ok(())
}

#[test]
fn force_zone_resistance_and_bonus_are_separate_checks() -> Result<(), String> {
    for (eat, character, resist, shield, phase, awards, draws) in [
        // After launch, seed 42 rolls 8, 57, 22. A failed first check
        // skips the character roll, leaving 57 for ordinary resistance.
        // Unblocked hits also take two impact rolls.
        (8, 100, 57, false, "hit", 0, 4),
        (8, 100, 58, false, "eat", 0, 2),
        (9, 57, 22, false, "hit", 0, 5),
        (9, 57, 23, false, "eat", 0, 3),
        (9, 58, 0, false, "eatBonus", 1, 2),
        (9, 57, 23, true, "guard", 0, 3),
        (9, 58, 0, true, "guard", 1, 2),
        (0, 100, 100, false, "eat", 0, 2),
        (100, 0, 0, false, "hit", 0, 5),
        (100, 0, 100, false, "eat", 0, 3),
        (100, 100, 0, false, "eatBonus", 1, 2),
        (100, 100, 100, true, "guard", 1, 2),
        (0, 0, 100, true, "guard", 0, 2),
    ] {
        let mut rules = test_rules(Item::ForceZone);
        rules
            .defs
            .get_mut("forceZone")
            .unwrap()
            .duration
            .extend([("eat", 3000), ("eatBonus", 3000)]);
        rules.karts[0] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .extend([("eatForceZone".into(), eat), ("forceZone".into(), resist)]);
        rules.gear[0].lucci_force_zone = character;
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        game.cars[1].slot = Some(Item::ForceZone);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        if shield {
            game.cars[0].shield_until = 200;
        }
        let expected_rng = (0..draws).fold(game.rng, |seed, _| {
            seed.wrapping_mul(1664525).wrapping_add(1013904223)
        });
        let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.casts[0].phase, phase);
        assert_eq!(actions.is_empty(), phase != "hit");
        assert_eq!(
            game.rng, expected_rng,
            "{eat} {character} {resist} {shield}"
        );
        assert_eq!(game.awards, awards);
        assert_eq!(game.cars[0].shield_expiry(), 0);
    }
    Ok(())
}

#[test]
fn ex_contacts_share_one_window_before_defense_and_trap_consumption() -> Result<(), String> {
    let items = [Item::Banana, Item::Oil, Item::Siren, Item::SirenShield];
    let mut rules = test_rules(Item::Oil);
    for item in items {
        let mut def = test_rules(item).defs.remove(item.name()).unwrap();
        def.use_ms = if item.siren() { 128 } else { 0 };
        def.affect_ms = 64;
        rules.defs.insert(item.name().into(), def);
    }
    for first in items {
        for next in items {
            let mut cars = [racer(0, 0.), racer(1, -2.), racer(2, 50.)];
            cars[1].parameters = ItemParameters::story_npc(true);
            let mut game = ItemState::new(3, 0, 42);
            for (now, launch, expected) in [
                (0, Some(first), Some(first)),
                (16, Some(next), None),
                (63, None, None),
                (64, None, Some(next)),
            ] {
                cars[0].pressed = launch.is_some();
                game.cars[0].slot = launch;
                let actions = game.tick(
                    &rules,
                    &cars,
                    now,
                    u64::from(now / 16),
                    0,
                    fixed_destination,
                )?;
                let hits: Vec<_> = game
                    .events
                    .iter()
                    .filter(|e| e.target == 1 && e.outcome == Outcome::Hit)
                    .map(|e| e.item)
                    .collect();
                assert_eq!(
                    hits,
                    expected.as_slice(),
                    "{first:?} then {next:?} at {now}"
                );
                assert_eq!(
                    actions
                        .iter()
                        .filter(|a| matches!(a, Action::Impact(_)))
                        .count(),
                    hits.len()
                );
                assert_eq!(game.cars[1].hit_until, 0);
                assert_eq!(
                    game.cars[1].contact_until,
                    Some(if now < 64 { 64 } else { 128 })
                );
                assert!(!game
                    .casts
                    .iter()
                    .any(|c| c.target == 1 && c.is_anchored_hit()));
            }
        }
    }
    Ok(())
}

#[test]
fn simultaneous_ex_traps_leave_the_second_trap_for_another_driver() -> Result<(), String> {
    let mut rules = test_rules(Item::Oil);
    rules.defs.extend(test_rules(Item::Banana).defs);
    for def in rules.defs.values_mut() {
        def.use_ms = 0;
        def.radius = 1.;
    }
    let mut cars = [racer(0, 0.), racer(1, -2.), racer(2, 0.)];
    cars[1].parameters = ItemParameters::story_npc(true);
    let mut game = ItemState::new(3, 0, 42);
    for (owner, item) in [(0, Item::Oil), (2, Item::Banana)] {
        cars[owner].pressed = true;
        game.cars[owner].slot = Some(item);
    }
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.cars[1].contact_until, Some(1500));
    assert_eq!(
        game.events
            .iter()
            .filter(|e| e.outcome == Outcome::Hit)
            .count(),
        1
    );
    cars[0] = racer(0, -2.);
    cars[2].pressed = false;
    game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
    assert!(game
        .events
        .iter()
        .any(|e| e.target == 0 && e.item == Item::Banana && e.outcome == Outcome::Hit));
    assert!(game.cars[0].hit_until > 1);
    Ok(())
}

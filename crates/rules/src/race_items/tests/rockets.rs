use super::*;

#[test]
fn ordinary_pair_checks_presence_once_and_spends_one_slot() -> Result<(), String> {
    for parameter in [None, Some(0), Some(30), Some(100)] {
        for grid in [false, true] {
            let mut bank = test_rules(Item::Rocket);
            let bonus = bank.bonuses.entry(0).or_default();
            if let Some(p) = parameter {
                bonus.chance.insert("useTwoRocket".into(), p);
            }
            // First draw with seed 42 is 25. A spurious launch roll would
            // leave 8 for this reward and put a third item in the queue.
            bonus.firing.insert("rocket".into(), ("shield".into(), 20));
            let mut cars = [racer(0, 20.), racer(1, 0.)];
            let mut state = ItemState::new(2, 0, 42);
            state.cars[1].insert(Item::Rocket, 2, 0);
            state.cars[1].insert(Item::Booster, 2, 0);
            cars[1].pressed = true;
            if grid {
                state.tick_on_course(&bank, &cars, 0, 0, 0, &mut NoCourse)?;
            } else {
                state.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
            }
            let count = 1 + usize::from(parameter.is_some());
            assert_eq!(state.casts.len(), count);
            assert_eq!(state.events.len(), count);
            assert_eq!(state.doubles, (count - 1) as u32);
            assert_eq!(state.cars[1].names().collect::<Vec<_>>(), ["booster"]);
            let mut expected = 42;
            roll(&mut expected, 100);
            assert_eq!(state.rng, expected);
            if count == 2 {
                assert_ne!(state.casts[0].id, state.casts[1].id);
                assert_eq!(state.casts[1].start - state.casts[0].start, 150);
            }
        }
    }
    Ok(())
}

#[test]
fn ordinary_pair_does_not_leak_to_converted_rockets() {
    assert!(!rocket::ordinary_pair(Some(-1.), false));
    assert!(rocket::ordinary_pair(None, true));
    let mut kart = Bonus::default();
    kart.chance.insert("useTwoRocket".into(), 100);
    for item in [
        Item::GuideRocket,
        Item::RandomRocket,
        Item::CokeRocket,
        Item::GoldRocket,
    ] {
        assert!(!rocket::double_launch(item, Some(&kart), &mut 42));
    }
    kart.chance.insert("useTwoGoldRocket".into(), 25);
    assert!(!rocket::double_launch(
        Item::GoldRocket,
        Some(&kart),
        &mut 42
    ));
    kart.chance.insert("useTwoGoldRocket".into(), 26);
    assert!(rocket::double_launch(
        Item::GoldRocket,
        Some(&kart),
        &mut 42
    ));
}

#[test]
fn shared_rocket_protection_precedes_kart_then_pet() -> Result<(), String> {
    use Item::*;
    // Impact seed 1800 gives 93, 54. A pet-first check would fail both.
    for (item, shield, kart, pet, draws) in [
        (Rocket, true, 100, 100, 0),
        (Rocket, false, 100, 100, 1),
        (Rocket, false, 40, 55, 2),
        (GuideRocket, false, 40, 55, 2),
        (GoldRocket, false, 100, 100, 1),
        (Rocket, false, 0, 100, 1),
    ] {
        let mut bank = test_rules(item);
        bank.rocket_rules = RocketRules::SharedParameter;
        bank.karts[0] = 1;
        bank.bonuses
            .entry(1)
            .or_default()
            .chance
            .insert("useTwoRocket".into(), kart);
        bank.gear[0].pet_rocket = Some(pet);
        let mut cars = [racer(0, 20.), racer(1, 0.)];
        cars[0].balloon = Some((100, 1));
        cars[1].pressed = true;
        let mut state = ItemState::new(2, 0, 42);
        state.cars[1].slot = Some(item);
        state.cars[0].shield_until = if shield { 200 } else { 0 };
        state.tick_on_course(&bank, &cars, 0, 0, 0, &mut NoCourse)?;
        state.rng = 1800;
        cars[1].pressed = false;
        state.tick_on_course(&bank, &cars, 1504, 94, 0, &mut NoCourse)?;
        assert_eq!(state.events[0].outcome, Outcome::Blocked, "{item:?}");
        assert_eq!(state.cars[0].shield_expiry(), 0);
        assert_eq!(state.cars[0].balloon_ready, 0);
        let mut expected = 1800;
        for _ in 0..draws {
            roll(&mut expected, 100);
        }
        assert_eq!(state.rng, expected, "{item:?}");
    }
    Ok(())
}

#[test]
fn gold_skips_pet_and_balloon_and_separate_kart_stat_overrides_pair() -> Result<(), String> {
    for (profile, item) in [
        (RocketRules::SharedParameter, Item::GoldRocket),
        (RocketRules::SeparateResistance, Item::Rocket),
    ] {
        let mut bank = test_rules(item);
        bank.rocket_rules = profile;
        bank.karts[0] = 1;
        let kart = bank.bonuses.entry(1).or_default();
        if item == Item::GoldRocket {
            bank.gear[0].pet_rocket = Some(100);
        } else {
            kart.chance.insert("useTwoRocket".into(), 100);
            kart.chance.insert("rocket".into(), 0);
        }
        let mut cars = [racer(0, 20.), racer(1, 0.)];
        cars[0].balloon = Some((100, 1));
        cars[1].pressed = true;
        let mut state = ItemState::new(2, 0, 42);
        state.cars[1].slot = Some(item);
        state.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        state.tick(&bank, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(state.events[0].outcome, Outcome::Hit);
        assert_eq!(state.cars[0].balloon_ready > 0, item == Item::Rocket);
    }
    Ok(())
}

#[test]
fn double_rocket_consumes_one_shield_then_hits_on_replay() -> Result<(), String> {
    let mut bank = test_rules(Item::Rocket);
    bank.karts[1] = 1;
    bank.bonuses
        .entry(1)
        .or_default()
        .chance
        .insert("useTwoRocket".into(), 30);
    let mut cars = [racer(0, 20.), racer(1, 0.)];
    cars[1].pressed = true;
    let mut game = ItemState::new(2, 0, 0);
    game.cars[1].slot = Some(Item::Rocket);
    game.cars[0].shield_until = 200;
    game.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    let mut replay = game.clone();
    for state in [&mut game, &mut replay] {
        state.tick(&bank, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(state.events[0].outcome, Outcome::Blocked);
        assert_eq!(state.cars[0].shield_expiry(), 0);
        state.tick(&bank, &cars, 1664, 104, 0, fixed_destination)?;
        assert_eq!(state.events[0].outcome, Outcome::Hit);
    }
    assert_eq!(game, replay);
    Ok(())
}

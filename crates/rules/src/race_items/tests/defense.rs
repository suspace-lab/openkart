use super::*;

#[test]
fn siren_shield_uses_body_contacts_across_launch() -> Result<(), String> {
    struct Course(bool);
    impl ItemCourse for Course {
        fn contact_sources(&self) -> Option<[u8; 8]> {
            let mut sources = [0; 8];
            if self.0 {
                sources[0] = 1 << 1;
                sources[2] = 1 << 1;
            }
            Some(sources)
        }
        fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
            unreachable!()
        }
        fn traps(
            &mut self,
            _: usize,
            _: &Racer,
            _: Item,
        ) -> Result<Option<Vec<TrapSite>>, &'static str> {
            unreachable!()
        }
    }
    let mut rules = test_rules(Item::SirenShield);
    let d = rules.defs.get_mut("sirenShield").unwrap();
    d.use_ms = 200;
    d.duration.insert("siren", 2000);
    let mut cars = field();
    cars[0].team = Some(2);
    cars[1].team = Some(1);
    cars[2].team = Some(1);
    for contact in [0, 12, 13, 14] {
        let mut run = ItemState::new(3, 0, 42);
        run.cars[1].slot = Some(Item::SirenShield);
        for step in 0..16u32 {
            cars[1].pressed = step == 0;
            run.tick_on_course(
                &rules,
                &cars,
                step * 16,
                step.into(),
                0,
                &mut Course(step >= contact),
            )?;
            let mut events = run.events.iter();
            if step == 0 {
                assert_eq!(events.next().unwrap().outcome, Outcome::Cast);
            }
            if step == contact {
                let e = events.next().unwrap();
                assert_eq!(
                    (e.owner, e.target, e.item, e.outcome),
                    (1, 0, Item::SirenShield, Outcome::Hit)
                );
            }
            assert!(events.next().is_none());
        }
    }
    Ok(())
}

#[test]
fn siren_checks_the_receiver_after_existing_defenses() -> Result<(), String> {
    use ItemMode::*;
    for item in [Item::Siren, Item::SirenShield] {
        for (mode, defense, resistant, blocked) in [
            (Ordinary, None, false, false),
            (Ordinary, None, true, true),
            (DeathMatchTeam, None, true, false),
            (Ordinary, Some(Item::Shield), true, true),
            (Ordinary, Some(Item::GoldShield), false, true),
            (Ordinary, Some(Item::Angel), false, true),
            (Ordinary, Some(Item::SirenShield), false, false),
        ] {
            let mut rules = test_rules(item);
            rules.mode = mode;
            rules.karts = vec![if resistant { 1 } else { 2 }, 1, 1];
            rules
                .bonuses
                .entry(1)
                .or_default()
                .chance
                .insert("siren".into(), 100);
            if let Some(d) = defense {
                rules.defs.extend(test_rules(d).defs);
            }
            for d in rules.defs.values_mut() {
                d.duration.insert("siren", 2000);
            }
            let mut game = ItemState::new(3, 0, 42);
            let mut cars = field();
            cars[0] = racer(0, 1.);
            cars[0].balloon = Some((100, 1));
            cars[0].pressed = defense.is_some();
            cars[1].pressed = true;
            cars[1].team = Some(1);
            cars[2] = racer(2, 1.);
            cars[2].team = Some(1);
            game.cars[0].slot = defense;
            game.cars[1].slot = Some(item);
            let actions = game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            assert!(actions.iter().any(|a| matches!(a, Action::Boost(1, _))));
            let event = game
                .events
                .iter()
                .find(|e| e.owner == 1 && e.target == 0)
                .unwrap();
            assert_eq!(
                event.outcome,
                if blocked {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                },
                "{item:?} {mode:?} {defense:?}"
            );
            assert_eq!(game.cars[0].hit_until > 0, !blocked);
            assert!(game.events.iter().all(|e| e.owner != 1 || e.target != 2));
            assert_eq!(game.presentation().balloons[0], 0);
            if defense == Some(Item::Shield) {
                assert!(game.cars[0].shield_until > game.step);
            }
        }
    }
    Ok(())
}

#[test]
fn special_shield_bypasses_siren_but_mines_still_check_the_kart() -> Result<(), String> {
    for item in [Item::Siren, Item::Mine, Item::EggMine] {
        let run = |resistant: bool| -> Result<_, String> {
            let mut rules = test_rules(item);
            rules.karts[0] = 1;
            if resistant {
                let bonus = rules.bonuses.entry(1).or_default();
                bonus.chance.insert("siren".into(), 100);
                bonus.chance.insert("mineWithEggMine".into(), 100);
            }
            let mut game = ItemState::new(3, 0, 42);
            let mut cars = field();
            cars[1].pressed = true;
            game.cars[1].slot = Some(item);
            game.cars[0].special_shield_until = 200;
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            cars[0] = racer(0, -2.);
            assert!(game
                .tick(&rules, &cars, 1504, 94, 0, fixed_destination)?
                .is_empty());
            assert_eq!(game.events[0].outcome, Outcome::Blocked);
            assert_eq!(game.cars[0].special_shield_until, 200);
            assert_eq!(game.awards, 0);
            Ok(game.rng)
        };
        assert_eq!(run(false)? == run(true)?, item == Item::Siren);
    }
    Ok(())
}

#[test]
fn siren_contact_keeps_overlapping_shields_independent() -> Result<(), String> {
    for defenses in [
        [Item::Shield, Item::SirenShield],
        [Item::SirenShield, Item::Shield],
    ] {
        let mut rules = test_rules(Item::Siren);
        rules.defs.extend(test_rules(Item::Shield).defs);
        rules.defs.extend(test_rules(Item::SirenShield).defs);
        let shield = rules.defs.get_mut("shield").unwrap();
        shield.use_ms = 200;
        shield.affect_ms = 0;
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[0].pressed = true;
        // The returning siren can spin the two attackers during launch.
        // Keep them able to fire while testing the first car's shields.
        game.cars[1].shield_until = 30;
        game.cars[2].shield_until = 30;
        for (step, item) in defenses.into_iter().enumerate() {
            game.cars[0].slot = Some(item);
            game.tick(
                &rules,
                &cars,
                step as u32 * 16,
                step as u64,
                0,
                fixed_destination,
            )?;
        }
        cars[0] = racer(0, 1.);
        cars[1].pressed = true;
        game.cars[1].slot = Some(Item::Siren);
        game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
        assert!(game
            .events
            .iter()
            .any(|e| e.owner == 1 && e.target == 0 && e.outcome == Outcome::Blocked));
        // The ordinary shield has now expired. The longer siren shield alone
        // must not block another siren, even though it still protects from mines.
        cars[1].pressed = false;
        cars[2] = racer(2, 3.);
        cars[2].pressed = true;
        game.cars[2].slot = Some(Item::Siren);
        game.tick(&rules, &cars, 240, 15, 0, fixed_destination)?;
        assert!(game
            .events
            .iter()
            .any(|e| e.owner == 2 && e.target == 0 && e.outcome == Outcome::Hit));
        assert_eq!(game.cars[0].shield_until, 0);
        assert!(game.cars[0].shield_expiry() > game.step);
        rules.defs.extend(test_rules(Item::EggMine).defs);
        cars[1].pressed = true;
        cars[2].pressed = false;
        game.cars[1].slot = Some(Item::EggMine);
        game.tick(&rules, &cars, 256, 16, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        game.tick(&rules, &cars, 1760, 110, 0, fixed_destination)?;
        assert!(game
            .events
            .iter()
            .any(|e| e.item == Item::EggMine && e.target == 0 && e.outcome == Outcome::Blocked));
        assert_eq!(game.cars[0].shield_expiry(), 0);
    }
    Ok(())
}

#[test]
fn pet_blocks_are_per_target_and_do_not_spend_a_balloon() -> Result<(), String> {
    for item in [
        Item::Rocket,
        Item::CokeRocket,
        Item::CokeRocketWorldCup,
        Item::WaterBomb,
        Item::SnowBomb,
        Item::WaterFly,
        Item::GuideRocket,
        Item::RandomRocket,
        Item::PrisonBomb,
        Item::InfectedWaterFly,
    ] {
        let mut rules = test_rules(item);
        rules.defs.get_mut(item.name()).unwrap().blast = 5.;
        let gear = &mut rules.gear[0];
        gear.pet_rocket = Some(100);
        gear.pet_water_fly = Some(100);
        // Give the other target only the opposite bomb defense.
        gear.pet_snow_bomb = (item == Item::SnowBomb).then_some(100);
        gear.pet_water_bomb = (item != Item::SnowBomb).then_some(100);
        rules.gear[2].pet_snow_bomb = (item == Item::WaterBomb).then_some(100);
        rules.gear[2].pet_water_bomb = (item == Item::SnowBomb).then_some(100);
        let mut cars = field();
        let protected = matches!(
            item,
            Item::Rocket
                | Item::CokeRocket
                | Item::CokeRocketWorldCup
                | Item::WaterBomb
                | Item::SnowBomb
                | Item::WaterFly
        );
        if protected {
            cars[0].balloon = Some((100, 1));
        }
        cars[2].active = matches!(item, Item::WaterBomb | Item::SnowBomb);
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        let mut replay = game.clone();
        let mut shield = game.clone();
        shield.cars[0].shield_until = 200;
        for state in [&mut game, &mut replay, &mut shield] {
            state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        }
        assert_eq!(game, replay);
        assert_eq!(game.cars[0].balloon_ready, 0);
        assert_eq!(game.awards, 0);
        let expected = if protected {
            Outcome::Blocked
        } else {
            Outcome::Hit
        };
        assert!(
            game.events
                .iter()
                .any(|e| e.target == 0 && e.outcome == expected),
            "{item:?} {:?}",
            game.events
        );
        if protected {
            assert_eq!(shield.cars[0].shield_until, 0);
        }
        if matches!(item, Item::WaterBomb | Item::SnowBomb) {
            // Only the water bomb skips the pet roll on a shield contact.
            assert_eq!(shield.rng == game.rng, item == Item::SnowBomb);
            assert!(game
                .events
                .iter()
                .any(|e| e.target == 2 && e.outcome == Outcome::Hit));
        }
    }
    Ok(())
}

#[test]
fn rocket_kart_resistance_gets_its_own_roll_after_the_pet_misses() -> Result<(), String> {
    for item in [Item::Rocket, Item::CokeRocket, Item::CokeRocketWorldCup] {
        let mut rules = test_rules(item);
        rules.karts[0] = 1;
        rules.gear[0].pet_rocket = Some(20);
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .insert("rocket".into(), 55);
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        game.rng = 1800; // 93 for the pet, 54 for the kart.
        let mut plain = game.clone();
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        rules.gear[0].pet_rocket = None;
        plain.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(plain.events[0].outcome, Outcome::Hit);
    }
    Ok(())
}

#[test]
fn active_shield_is_spent_even_on_a_kart_with_contact_resistance() -> Result<(), String> {
    for (item, key) in [
        (Item::Rocket, "rocket"),
        (Item::CokeRocket, "rocket"),
        (Item::CokeRocketWorldCup, "rocket"),
        (Item::WaterFly, "waterfly"),
        (Item::WaterBomb, "onlyWaterBomb"),
    ] {
        let mut rules = test_rules(item);
        rules.karts[0] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .insert(key.into(), 100);
        let mut cars = field();
        cars[2].active = false;
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        game.cars[0].shield_until = 200;
        let before = game.rng;
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[0].shield_until, 0, "{item:?}");
        assert_eq!(
            game.rng == before,
            matches!(item, Item::WaterBomb | Item::WaterFly)
        );
    }
    Ok(())
}

#[test]
fn water_mine_checks_escape_only_after_shield_and_resistance() -> Result<(), String> {
    let mut rules = test_rules(Item::WaterMine);
    let d = rules.defs.get_mut("waterMine").unwrap();
    d.blast = 1.;
    d.duration.insert("explode", 1000);
    rules.karts[0] = 1;
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    cars[1].pressed = true;
    game.cars[1].slot = Some(Item::WaterMine);
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    cars[0] = racer(0, -2.);
    for (shield, resistance, angel, phase) in [
        (true, 100, 100, "guard"),
        (false, 100, 100, "guard"),
        (false, 0, 100, "escape"),
        (false, 0, 0, "hit"),
    ] {
        let bonus = rules.bonuses.entry(1).or_default();
        bonus.chance.insert("waterMine".into(), resistance);
        bonus.chance.insert("waterAngel".into(), angel);
        let mut state = game.clone();
        if shield {
            state.cars[0].shield_until = 200;
        }
        let actions = state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(state.cars[0].shield_until, 0);
        assert_eq!(state.rng == game.rng, shield);
        assert_eq!(actions.is_empty(), phase == "guard");
        let hit = state.casts.iter().find(|c| c.target == 0).unwrap();
        assert_eq!(hit.phase, phase);
        if phase != "guard" {
            let life = if phase == "escape" { 600 } else { 1500 };
            assert_eq!(hit.end, 1504 + life);
            assert_eq!(state.cars[0].hit_until, 94 + steps(life));
        }
    }
    Ok(())
}

#[test]
fn hit_expiry_unlocks_before_input_even_within_one_step() -> Result<(), String> {
    let (mut game, rules, mut cars) = water_fly_hit()?;
    game.cars[0].slot = Some(Item::WaterFly);
    cars[0].pressed = true;
    for now in [3003, 3004] {
        game.tick(&rules, &cars, now, 187, 0, fixed_destination)?;
        assert_eq!(game.cars[0].slot.is_some(), now < 3004);
        assert_eq!(game.cars[0].hit_until != 0, now < 3004);
    }
    assert_eq!(game.events[0].outcome, Outcome::Cast);
    Ok(())
}

#[test]
fn second_hit_cannot_extend_the_first_but_can_land_after_escape() -> Result<(), String> {
    let (mut game, mut rules, mut cars) = water_fly_hit()?;
    rules.defs.get_mut("waterFly").unwrap().use_ms = 800;
    game.cars[1].slot = Some(Item::WaterFly);
    cars[1].pressed = true;
    game.tick_on_course(&rules, &cars, 1504, 94, 0, &mut NoCourse)?;
    cars[1].pressed = false;
    for escaped in [false, true] {
        let mut state = game.clone();
        if escaped {
            state.casts[0].end = 2304;
        }
        let actions = state.tick_on_course(&rules, &cars, 2304, 144, 0, &mut NoCourse)?;
        let (outcome, until) = if escaped {
            (Outcome::Hit, 238)
        } else {
            (Outcome::Miss, 188)
        };
        assert_eq!(state.events[0].outcome, outcome);
        assert_eq!(state.cars[0].hit_until, until);
        assert_eq!(actions.len(), usize::from(escaped));
    }
    Ok(())
}

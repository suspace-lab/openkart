use super::*;

#[test]
fn fly_launch_changes_height_without_shortening_the_approach() -> Result<(), String> {
    for (item, initial) in [(Item::WaterFly, 1.1808), (Item::SnowWaterFly, 0.)] {
        let rules = test_rules(item);
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 90);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        let flight = game.casts[0].flight.as_ref().unwrap();
        assert!((flight.matrix[14] - initial).abs() < 0.00001);
        cars[1].pressed = false;
        game.tick(&rules, &cars, 384, 24, 0, fixed_destination)?;
        game.tick(&rules, &cars, 400, 25, 0, fixed_destination)?;
        assert!((game.casts[0].flight.as_ref().unwrap().matrix[14] - 2.).abs() < 0.001);
        game.tick(&rules, &cars, 1488, 93, 0, fixed_destination)?;
        assert!(!game.casts[0].hit);
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Hit);
    }
    Ok(())
}

#[test]
fn magnet_force_stops_on_lost_target_and_timeout() -> Result<(), String> {
    for disconnect in [false, true] {
        let mut cars = field();
        cars[0] = racer(0, 5.);
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(Item::Magnet);
        let rules = test_rules(Item::Magnet);
        let a = game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        assert!(matches!(a.as_slice(), [Action::Pull(1, [0., 0., 4000.])]));
        cars[1].pressed = false;
        cars[0].active = !disconnect;
        let step = if disconnect { 1 } else { 94 };
        assert!(game
            .tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?
            .is_empty());
        assert!(game.casts.is_empty());
    }
    Ok(())
}

#[test]
fn rocket_balloon_replaces_countdown_and_emp() -> Result<(), String> {
    for item in [Item::CokeRocket, Item::LockdownRocket, Item::BlockRocket] {
        let rules = test_rules(item);
        check_balloon(&rules, item, 1000)?;
        for (ready, prob, effect, pop) in [(95, 100, 1, false), (94, 1, 1, true), (94, 1, 0, false)]
        {
            let mut game = ItemState::new(3, 0, 42);
            let mut cars = field();
            cars[0].balloon = Some((prob, effect));
            game.cars[0].balloon_ready = ready;
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            let a = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
            assert_eq!(
                a.iter().any(|a| matches!(a, Action::Balloon(0, false))),
                pop
            );
            assert_eq!(
                game.casts[0].phase,
                if item != Item::CokeRocket {
                    "countdown"
                } else {
                    "hit"
                }
            );
        }
    }
    Ok(())
}

#[test]
fn lockdown_launcher_feedback_precedes_defenses_and_latches_on_entry() -> Result<(), String> {
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        for teams in [false, true] {
            check_launcher_feedback(item, teams)?;
        }
    }
    Ok(())
}

fn check_launcher_feedback(item: Item, teams: bool) -> Result<(), String> {
    let mut rules = test_rules(item);
    rules.defs.get_mut(item.name()).unwrap().duration.extend([
        ("set", 1000),
        ("empIgnore", 1000),
        ("empShield", 1000),
        ("empSpecial", 2000),
    ]);
    // A recipient reward and a kart roll would both be observable if the
    // launcher accidentally went through the regular impact path.
    rules.karts[1] = 1;
    rules
        .bonuses
        .entry(1)
        .or_default()
        .fired
        .insert(item.recipient_key().into(), ("shield".into(), 100));
    for gear in &mut rules.gear {
        gear.pet_rocket = Some(100);
    }
    let mut cars = field();
    cars[0].team = teams.then_some(2);
    cars[2].team = teams.then_some(1);
    let launcher = |distance| Racer {
        team: teams.then_some(1),
        ..racer(1, distance)
    };
    cars[1] = launcher(0.);
    let mut armed = ItemState::new(3, 0, 42);
    armed.cars[1].slot = Some(item);
    cars[1].pressed = true;
    armed.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    armed.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    let id = armed.casts[0].id;
    for (shield, special) in [(0, 0), (250, 0), (250, 260)] {
        let mut state = armed.clone();
        state.cars[1].shield_until = shield;
        state.cars[1].special_shield_until = special;
        state.cars[2].shield_until = 250;
        cars[1] = launcher(17.);
        // The launcher is outside. The primary is hit and the other driver
        // spends a shield, even on the same team as the launcher.
        state.tick(&rules, &cars, 2016, 126, 0, fixed_destination)?;
        assert_eq!(
            state
                .events
                .iter()
                .map(|e| (e.target, e.outcome))
                .collect::<Vec<_>>(),
            [(0, Outcome::Hit), (2, Outcome::Blocked)]
        );
        assert_eq!(state.cars[2].shield_until, 0);
        assert!(state
            .casts
            .iter()
            .any(|c| c.target == 2 && c.phase == "empShield"));
        let rng = state.rng;
        let inventory = state.cars[1];
        cars[1] = launcher(18.);
        cars[1].active = false;
        state.tick(&rules, &cars, 2032, 127, 0, fixed_destination)?;
        assert!(state.events.is_empty());
        // At the exact radius, the first active contact shows a shield
        // regardless of held protection, without a gameplay impact.
        cars[1].active = true;
        let actions = state.tick(&rules, &cars, 2048, 128, 0, fixed_destination)?;
        assert!(actions.is_empty());
        assert_eq!(state.events.len(), 1);
        let event = &state.events[0];
        assert_eq!(event.item, item);
        assert_eq!(
            (event.owner, event.target, event.cast, event.outcome),
            (1, 1, Some(id), Outcome::Blocked)
        );
        assert!(state
            .casts
            .iter()
            .any(|c| c.target == 1 && c.phase == "empIgnore" && c.end == 3048));
        for (step, distance) in [(129, 17.), (130, 19.)] {
            cars[1] = launcher(distance);
            state.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            assert!(state.events.is_empty());
        }
        assert_eq!(state.cars[1], inventory);
        assert_eq!((state.rng, state.awards), (rng, 0));
    }
    Ok(())
}

#[test]
fn lockdown_special_stops_countdown_or_secondary_without_spending_shield() -> Result<(), String> {
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        check_special_shield(item)?;
    }
    Ok(())
}

fn check_special_shield(item: Item) -> Result<(), String> {
    let mut rules = test_rules(item);
    rules
        .defs
        .get_mut(item.name())
        .unwrap()
        .duration
        .extend([("rocketSpecial", 2000), ("empSpecial", 2000)]);
    for (slot, at, phase) in [
        (0, 1504, "rocketSpecial"),
        (0, 1600, "rocketSpecial"),
        (2, 2016, "empSpecial"),
        (2, 2112, "empSpecial"),
    ] {
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        for time in [1504, 2016].into_iter().filter(|&time| time < at) {
            game.tick(
                &rules,
                &cars,
                time,
                (time / 16).into(),
                0,
                fixed_destination,
            )?;
        }
        game.cars[slot].special_shield_until = 200;
        game.cars[slot].shield_until = 180;
        let actions = game.tick(&rules, &cars, at, (at / 16).into(), 0, fixed_destination)?;
        assert_eq!(game.cars[slot].shield_until, 180);
        assert!(game
            .events
            .iter()
            .any(|e| e.target as usize == slot && e.item == item && e.outcome == Outcome::Blocked));
        let index = game
            .casts
            .iter()
            .position(|c| c.target == slot && c.phase == phase && c.end == at + 2000)
            .unwrap();
        assert_eq!(
            actions
                .iter()
                .any(|a| matches!(a, Action::Impact(i) if *i == index)),
            at == 2112
        );
        if slot == 0 {
            assert!(!game.casts.iter().any(|c| c.phase == "set"));
        } else {
            assert!(game.casts.iter().any(|c| c.target == 0 && c.phase == "hit"));
        }
    }
    Ok(())
}

#[test]
fn lockdown_late_shield_stops_primary_without_suppressing_secondary() -> Result<(), String> {
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        check_late_shield(item)?;
    }
    Ok(())
}

fn check_late_shield(item: Item) -> Result<(), String> {
    let rules = test_rules(item);
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(item);
    cars[1].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert_eq!(
        (game.casts[0].target, game.casts[0].phase),
        (0, "countdown")
    );
    game.cars[0].shield_until = 150;
    game.tick(&rules, &cars, 2016, 126, 0, fixed_destination)?;
    assert_eq!(game.cars[0].shield_until, 0);
    let view = game.presentation();
    assert!(view
        .active
        .iter()
        .any(|c| c.target == 0 && c.phase == "empShield"));
    assert!(view
        .active
        .iter()
        .any(|c| c.target == 2 && c.phase == "sub"));
    assert!(!view
        .active
        .iter()
        .any(|c| c.phase == "countdown" || c.phase == "hit"));
    Ok(())
}

#[test]
fn lockdown_variants_keep_distinct_rewards_and_share_the_pulse() -> Result<(), String> {
    for (item, reward) in [
        (Item::LockdownRocket, Item::Shield),
        (Item::BlockRocket, Item::Booster),
    ] {
        let mut rules = test_rules(item);
        let fired = &mut rules.bonuses.entry(0).or_default().fired;
        fired.insert("lockdownRocket".into(), ("shield".into(), 100));
        fired.insert("blockRocket".into(), ("booster".into(), 100));
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        let id = game.casts[0].id;
        cars[1].pressed = false;
        for at in [1504, 2000] {
            let actions = game.tick(&rules, &cars, at, (at / 16).into(), 0, fixed_destination)?;
            assert!(actions.is_empty());
            assert_eq!(game.casts[0].phase, "countdown");
        }
        // The pulse follows the primary until deployed. The secondary is on the boundary.
        cars[0] = racer(0, 30.);
        cars[2] = racer(2, 32.);
        game.tick(&rules, &cars, 2016, 126, 0, fixed_destination)?;
        assert_eq!(game.events.len(), 2);
        for (slot, phase) in [(0, "hit"), (2, "sub")] {
            assert_eq!(game.cars[slot].slot, Some(reward));
            assert!(game
                .casts
                .iter()
                .any(|c| c.id == id && c.target == slot && c.phase == phase && c.item == item));
            assert!(game.events.iter().any(|e| e.target as usize == slot
                && e.item == item
                && e.cast == Some(id)
                && e.outcome == Outcome::Hit));
        }
        assert!(game.cars[0].hit_until > 126);
        assert_eq!(game.cars[2].hit_until, 0);
        game.tick(&rules, &cars, 2032, 127, 0, fixed_destination)?;
        assert!(game.events.is_empty());
        assert_eq!(game.awards, 2);
    }
    Ok(())
}

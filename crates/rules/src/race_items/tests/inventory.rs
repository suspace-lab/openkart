use super::*;

#[test]
fn story_npc_cast_bypasses_inventory_and_keeps_the_players_item() -> Result<(), String> {
    let rules = test_rules(Item::Booster);
    let mut cars = [racer(0, 20.), racer(1, 0.)];
    cars[1].parameters = ItemParameters::STORY_NPC;
    let mut state = ItemState::new(2, 0, 19);
    state.story_ai = Some(StoryAi::new(4, false, "Booster"));
    state.cars[0].slot = Some(Item::Shield);
    for now in [8, 3008, 3016, 3032] {
        let actions = state.tick(
            &rules,
            &cars,
            now,
            u64::from(now / 16),
            0,
            fixed_destination,
        )?;
        if now == 3016 {
            assert!(matches!(actions.as_slice(), [Action::Boost(1, 3000)]));
            assert_eq!(state.events.len(), 1);
            let event = state.events[0];
            assert_eq!(
                (event.owner, event.target, event.item, event.outcome),
                (1, 1, Item::Booster, Outcome::Cast)
            );
        } else {
            assert!(actions.is_empty());
            assert!(state.events.is_empty());
        }
        assert_eq!(state.cars[0].slot, Some(Item::Shield));
        assert_eq!(state.cars[1].slot, None);
    }
    Ok(())
}

mod slot_timing {
    use super::*;

    fn tick(
        grid: bool,
        game: &mut ItemState,
        rules: &ItemRules,
        cars: &[Racer],
        now: u32,
    ) -> Result<(), String> {
        let step = u64::from(now / 16);
        if grid {
            game.tick_on_course(rules, cars, now, step, 0, &mut NoCourse)?;
        } else {
            game.tick(rules, cars, now, step, 0, fixed_destination)?;
        }
        Ok(())
    }

    fn setup() -> (ItemRules, [Racer; 3], ItemState) {
        let mut cars = field();
        cars[2].active = false;
        let mut rules = test_rules(Item::Rocket);
        rules.draws = Draws::list(&["rocket".into()]);
        rules.cubes.push(cars[1].pos);
        rules.cube_ms = 3000;
        (rules, cars, ItemState::new(3, 1, 90))
    }

    #[test]
    fn pickup_always_draws_once_for_selection_and_once_for_conversion() -> Result<(), String> {
        for grid in [false, true] {
            let (mut rules, cars, game) = setup();
            let mut after = game.rng;
            roll(&mut after, 1);
            let chance = roll(&mut after, 100);
            for (probability, expected) in [
                (None, Item::Rocket),
                (Some(chance), Item::Rocket),
                (Some(chance + 1), Item::Booster),
            ] {
                let mut game = game.clone();
                if let Some(p) = probability {
                    let bonus = rules.bonuses.entry(rules.karts[1]).or_default();
                    bonus
                        .transforms
                        .insert("rocket".into(), ("booster".into(), p));
                    // A successful conversion cannot trigger another one.
                    bonus
                        .transforms
                        .insert("booster".into(), ("shield".into(), 100));
                }
                tick(grid, &mut game, &rules, &cars, 0)?;
                assert_eq!(game.cars[1].slot, Some(expected));
                assert_eq!(game.rng, after);
            }
        }
        Ok(())
    }

    fn press_at_box(full: bool) -> Result<(), String> {
        for grid in [false, true] {
            let (mut rules, mut cars, mut game) = setup();
            rules.draws = Draws::list(&["booster".into()]);
            if full {
                cars[1].parameters.capacity = 1;
            }
            game.cars[1].slot = Some(Item::Rocket);
            cars[1].pressed = true;
            cars[1].held = true;
            tick(grid, &mut game, &rules, &cars, 0)?;
            assert_eq!(game.events.len(), usize::from(!full));
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
            let reserve = if full { None } else { Some(Item::Booster) };
            assert_eq!(game.cars[1].slot, reserve);
            cars[1].pressed = false;
            tick(grid, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
            cars[1].held = false;
            tick(grid, &mut game, &rules, &cars, 32)?;
            assert_eq!(game.events.len(), 1);
            assert_eq!(game.events[0].outcome, Outcome::Cast);
            assert_eq!(game.events[0].item, Item::Rocket);
            assert_eq!(game.cars[1].slot, reserve);
        }
        Ok(())
    }

    #[test]
    fn full_contact() -> Result<(), String> {
        press_at_box(true)
    }

    #[test]
    fn reserve_pickup() -> Result<(), String> {
        press_at_box(false)
    }

    #[test]
    fn new_front_needs_a_fresh_press_when_ready() -> Result<(), String> {
        for grid in [false, true] {
            let (rules, mut cars, mut game) = setup();
            cars[1].pressed = true;
            cars[1].held = true;
            tick(grid, &mut game, &rules, &cars, 100)?;
            assert_eq!(game.cars[1].slot, Some(Item::Rocket));
            assert_eq!(game.presentation().aim(1), None);
            cars[1].pressed = false;
            cars[1].held = false;
            tick(grid, &mut game, &rules, &cars, 116)?;
            cars[1].pressed = true;
            cars[1].held = true;
            if grid {
                tick(grid, &mut game, &rules, &cars, 599)?;
                assert_eq!(game.presentation().aim(1), None);
                let mut held = game.clone();
                cars[1].pressed = false;
                tick(grid, &mut held, &rules, &cars, 600)?;
                assert_eq!(held.presentation().aim(1), None);
                cars[1].pressed = true;
            }
            tick(grid, &mut game, &rules, &cars, if grid { 600 } else { 132 })?;
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
        }
        Ok(())
    }

    #[test]
    fn promoted_reserve_keeps_its_pickup_time() -> Result<(), String> {
        let (rules, mut cars, mut game) = setup();
        game.cars[1].slot = Some(Item::Booster);
        tick(true, &mut game, &rules, &cars, 0)?;
        cars[1].pressed = true;
        tick(true, &mut game, &rules, &cars, 200)?;
        assert_eq!(game.cars[1].slot, Some(Item::Rocket));
        cars[1].pressed = false;
        tick(true, &mut game, &rules, &cars, 216)?;
        cars[1].pressed = true;
        cars[1].held = true;
        for (now, expected) in [(499, None), (500, Some(Some(0))), (501, Some(Some(0)))] {
            let mut attempt = game.clone();
            tick(true, &mut attempt, &rules, &cars, now)?;
            assert_eq!(attempt.presentation().aim(1), expected);
        }
        Ok(())
    }

    #[test]
    fn pickup_notice_blinks_through_the_usable_deadline_and_replays() -> Result<(), String> {
        let (rules, mut cars, mut game) = setup();
        tick(true, &mut game, &rules, &cars, 100)?;
        let mut replay = game.clone();
        let mut idle = game.clone();
        let icon = slot_icon(Item::Rocket.name());
        for (now, visible) in [
            (100, false),
            (101, true),
            (300, true),
            (301, false),
            (400, false),
            (401, true),
            (599, true),
            (600, true),
            (601, false),
        ] {
            tick(true, &mut idle, &rules, &cars, now)?;
            let view = idle.presentation();
            assert_eq!(view.pickups[1], visible.then_some(7), "at {now}");
            let normal = if now > 600 { icon } else { -1. };
            assert_eq!(view.slots[1], ([normal, -1., -1.], [false; 3]));
            assert_eq!(idle.cars[1].slot, Some(Item::Rocket));
        }
        cars[1].pressed = true;
        cars[1].held = true;
        tick(true, &mut game, &rules, &cars, 599)?;
        assert_eq!(game.presentation().aim(1), None);
        tick(true, &mut game, &rules, &cars, 600)?;
        assert_eq!(game.presentation().aim(1), Some(Some(0)));
        assert_eq!(game.presentation().pickups[1], None);
        // Rewind to the pickup and submit only the accepted press.
        tick(true, &mut replay, &rules, &cars, 600)?;
        assert_eq!(game, replay);
        Ok(())
    }

    #[test]
    fn last_pending_notice_owns_even_the_off_phase_and_scans_keep_real_items() -> Result<(), String>
    {
        let (mut rules, cars, mut game) = setup();
        game.cars[0].scan_until = 100;
        game.cars[1].slot_locks.enter(Item::SlotLock, 0, 3000);
        rules.cube_ms = 96;
        tick(true, &mut game, &rules, &cars, 0)?;
        rules.draws = Draws::list(&["cloud".into()]);
        tick(true, &mut game, &rules, &cars, 96)?;
        let view = game.presentation();
        assert_eq!(view.pickups[1], None); // The rocket alone would be visible.
        assert_eq!(view.slots[1], ([-1.; 3], [false; 3]));
        assert_eq!(view.scanned(0).unwrap()[1], [7., 0.]);
        tick(true, &mut game, &rules, &cars, 112)?;
        let view = game.presentation();
        assert_eq!(view.pickups[1], Some(0));
        let mut decoded: ItemView =
            serde_json::from_slice(&serde_json::to_vec(&view).unwrap()).unwrap();
        assert_eq!(decoded, view);
        assert!(decoded.validate(3, 8, 1));
        decoded.pickups[3] = Some(7);
        assert!(!decoded.validate(3, 8, 1));
        // Skip ahead past the first deadline. Only the visible icon is grey.
        tick(true, &mut game, &rules, &cars, 512)?;
        let view = game.presentation();
        assert_eq!(view.slots[1], ([7., -1., -1.], [true, false, false]));
        assert_eq!(view.pickups[1], Some(0));
        tick(true, &mut game, &rules, &cars, 608)?;
        let view = game.presentation();
        assert_eq!(view.slots[1], ([7., 0., -1.], [true, true, false]));
        assert_eq!(view.pickups[1], None);
        Ok(())
    }

    #[test]
    fn zero_deadline_story_pickup_shows_the_slot_immediately() -> Result<(), String> {
        let (rules, cars, mut game) = setup();
        tick(false, &mut game, &rules, &cars, 0)?;
        let view = game.presentation();
        assert_eq!(view.slots[1].0[0], 7.);
        assert_eq!(view.pickups[1], None);
        Ok(())
    }

    #[test]
    fn opening_is_immediate_and_never_refills_after_use() -> Result<(), String> {
        let (mut rules, mut cars, mut game) = setup();
        rules.karts[1] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .opening
            .push(Item::Booster);
        game.grant_opening_items(&rules);
        assert_eq!(game.presentation().slots[1].0[0], 6.);
        assert_eq!(game.presentation().pickups[1], None);
        cars[1].pressed = true;
        tick(true, &mut game, &rules, &cars, 0)?;
        assert_eq!(game.events[1].item, Item::Booster);
        assert_eq!(game.events[1].outcome, Outcome::Cast);
        assert_eq!(game.cars[1].usable_at, [500, 0, 0]);
        game.cars[1].pop();
        let rng = game.rng;
        game.grant_opening_items(&rules);
        assert_eq!(game.cars[1].slot, None);
        assert_eq!(game.rng, rng);
        Ok(())
    }

    #[test]
    fn no_target_rotates_ready_item_behind_pending_pickup() -> Result<(), String> {
        let (mut rules, mut cars, mut game) = setup();
        cars[0].active = false;
        rules.draws = Draws::list(&["ufo".into()]);
        rules.cube_ms = 600;
        tick(true, &mut game, &rules, &cars, 0)?;
        rules.draws = Draws::list(&["booster".into()]);
        cars[1].pressed = true;
        tick(true, &mut game, &rules, &cars, 608)?;
        assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["booster", "ufo"]);
        assert_eq!(game.cars[1].usable_at, [1108, 0, 0]);
        Ok(())
    }

    #[test]
    fn special_modes_block_contact_even_with_a_ready_front() -> Result<(), String> {
        for mode in [ItemMode::CrossoverIndi, ItemMode::DeathMatchTeam] {
            let (mut rules, mut cars, mut game) = setup();
            rules.mode = mode;
            game.cars[1].slot = Some(Item::Booster);
            cars[1].pressed = true;
            tick(true, &mut game, &rules, &cars, 0)?;
            assert_eq!(game.cars[1].slot, Some(Item::Booster));
            assert_eq!(game.cars[1].usable_at, [0; 3]);
            tick(true, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.cars[1].slot, Some(Item::Rocket));
        }
        Ok(())
    }

    fn magnet_race(sender: usize, chance: u32) -> (ItemRules, [Racer; 2], ItemState) {
        let mut rules = test_rules(Item::Magnet);
        let bonus = rules.bonuses.entry(0).or_default();
        bonus
            .firing
            .insert("magnet".into(), ("booster".into(), chance));
        bonus
            .fired
            .insert("magnet".into(), ("booster".into(), chance));
        let receiver = 1 - sender;
        let mut cars = [racer(0, 0.), racer(1, 0.)];
        cars[receiver] = racer(receiver as u8, 5.);
        cars[sender].pressed = true;
        cars[receiver].pressed = true;
        let mut game = ItemState::new(2, 0, 42);
        game.cars[sender].slot = Some(Item::Magnet);
        (rules, cars, game)
    }

    #[test]
    fn magnet_gifts_need_a_fresh_press_at_500_ms_in_either_order() -> Result<(), String> {
        for (grid, mode) in [
            (false, ItemMode::Ordinary),
            (true, ItemMode::Ordinary),
            (true, ItemMode::CrossoverIndi),
            (true, ItemMode::DeathMatchTeam),
        ] {
            for sender in [0, 1] {
                let (mut rules, mut cars, mut game) = magnet_race(sender, 100);
                rules.mode = mode;
                tick(grid, &mut game, &rules, &cars, 16)?;
                assert_eq!(game.awards, 2);
                for car in &game.cars {
                    assert_eq!(car.slot, Some(Item::Booster));
                    assert_eq!(car.usable_at, [516, 0, 0]);
                }
                let checkpoint = game.clone();
                tick(grid, &mut game, &rules, &cars, 515)?;
                let view = game.presentation();
                assert_eq!(view.pickups[..2], [Some(6); 2]);
                assert!(view.slots.iter().all(|s| s.0 == [-1.; 3]));
                assert!(game.cars.iter().all(|car| car.slot == Some(Item::Booster)));
                for car in &mut cars {
                    car.pressed = false;
                    car.held = true;
                }
                tick(grid, &mut game, &rules, &cars, 516)?;
                assert!(game.cars.iter().all(|car| car.slot == Some(Item::Booster)));
                for car in &mut cars {
                    car.pressed = true;
                }
                for now in [516, 517] {
                    let mut replay = checkpoint.clone();
                    tick(grid, &mut replay, &rules, &cars, now)?;
                    assert!(replay.cars.iter().all(|car| car.slot.is_none()));
                    assert_eq!(replay.awards, 2);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn magnet_checks_capacity_and_rolls_after_both_inputs() -> Result<(), String> {
        for sender in [0, 1] {
            let receiver = 1 - sender;
            // Seed 42: two cast rolls, then 57 for the sender and 22 for the recipient.
            let (rules, mut cars, mut game) = magnet_race(sender, 40);
            cars[receiver].parameters.capacity = 1;
            game.cars[receiver].slot = Some(Item::AnimalBooster);
            tick(true, &mut game, &rules, &cars, 100)?;
            assert_eq!(game.awards, 1);
            assert_eq!(game.cars[sender].slot, None);
            assert_eq!(game.cars[receiver].slot, Some(Item::Booster));
            assert_eq!(game.cars[receiver].usable_at[0], 600);
            assert!(game
                .events
                .iter()
                .any(|e| e.item == Item::AnimalBooster && e.outcome == Outcome::Cast));
        }
        Ok(())
    }

    #[test]
    fn simultaneous_magnets_share_one_free_slot_in_seat_order() -> Result<(), String> {
        let mut rules = test_rules(Item::Magnet);
        rules.defs.extend(test_rules(Item::SuperMagnet).defs);
        let bonus = rules.bonuses.entry(0).or_default();
        bonus
            .fired
            .insert(Item::Magnet.name().into(), ("booster".into(), 100));
        bonus.fired.insert(
            Item::SuperMagnet.name().into(),
            ("animalBooster".into(), 100),
        );
        for order in [[0, 1], [1, 0]] {
            let mut cars = [racer(order[0], 0.), racer(order[1], 0.), racer(2, 5.)];
            let mut game = ItemState::new(3, 0, 42);
            cars[2].parameters.capacity = 1;
            cars[2].team = Some(2);
            for (i, &seat) in order.iter().enumerate() {
                cars[i].team = Some(1);
                cars[i].pressed = true;
                game.cars[i].slot = Some(if seat == 0 {
                    Item::Magnet
                } else {
                    Item::SuperMagnet
                });
            }
            tick(true, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.awards, 1);
            assert_eq!(game.cars[2].slot, Some(Item::Booster));
            assert_eq!(game.cars[2].usable_at[0], 516);
        }
        Ok(())
    }

    #[test]
    fn firing_gift_waits_behind_a_ready_reserve_and_keeps_its_deadline() -> Result<(), String> {
        let mut rules = test_rules(Item::Rocket);
        rules
            .bonuses
            .entry(0)
            .or_default()
            .firing
            .insert("rocket".into(), ("booster".into(), 100));
        let mut cars = [racer(0, 0.)];
        let mut game = ItemState::new(1, 0, 42);
        game.cars[0].insert(Item::Rocket, 2, 0);
        game.cars[0].insert(Item::AnimalBooster, 2, 0);
        cars[0].pressed = true;
        tick(false, &mut game, &rules, &cars, 100)?;
        assert_eq!(game.events[0].outcome, Outcome::Miss);
        assert_eq!(game.cars[0].usable_at, [0, 600, 0]);
        tick(false, &mut game, &rules, &cars, 116)?;
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        assert_eq!(game.cars[0].usable_at, [600, 0, 0]);
        tick(false, &mut game, &rules, &cars, 599)?;
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        tick(false, &mut game, &rules, &cars, 600)?;
        assert_eq!(game.cars[0].slot, None);
        Ok(())
    }

    #[test]
    fn reward_roll_precedes_full_check_but_skips_zero_capacity() {
        let mut car = racer(0, 0.);
        let reward = ("booster".into(), 100);
        for capacity in [0, 1] {
            let mut game = ItemState::new(1, 0, 42);
            car.parameters.capacity = capacity;
            game.cars[0].slot = Some(Item::Shield);
            let mut expected = game.rng;
            if capacity != 0 {
                roll(&mut expected, 100);
            }
            game.reward(0, &car, Some(&reward));
            assert_eq!(game.rng, expected);
            assert_eq!(game.awards, 0);
            assert_eq!(game.cars[0].slot, Some(Item::Shield));
        }
    }

    #[test]
    fn pickup_during_aim_does_not_replace_or_delay_release() -> Result<(), String> {
        for grid in [false, true] {
            let (mut rules, mut cars, mut game) = setup();
            rules.draws = Draws::list(&["booster".into()]);
            rules.cubes[0][0] = 10.;
            game.cars[1].slot = Some(Item::Rocket);
            cars[1].pressed = true;
            cars[1].held = true;
            tick(grid, &mut game, &rules, &cars, 0)?;
            rules.cubes[0] = cars[1].pos;
            cars[1].pressed = false;
            tick(grid, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.cars[1].slot, Some(Item::Booster));
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
            cars[1].held = false;
            for cancel in [false, true] {
                let mut end = game.clone();
                cars[1].cancel = cancel;
                tick(grid, &mut end, &rules, &cars, 32)?;
                assert_eq!(end.presentation().aim(1), None);
                assert_eq!(end.cars[1].slot, Some(Item::Booster));
                assert_eq!(end.events.len(), usize::from(!cancel));
                if !cancel {
                    assert_eq!(end.events[0].item, Item::Rocket);
                    assert_eq!(end.events[0].outcome, Outcome::Cast);
                }
            }
        }
        Ok(())
    }
}

#[test]
fn aimed_slot_survives_pickups_without_rotating_or_reusing_the_shot() -> Result<(), String> {
    for item in [Item::Rocket, Item::Magnet] {
        for teams in [false, true] {
            let mut rules = test_rules(item);
            let mut cars = field();
            if teams {
                for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                    car.team = Some(team);
                }
            }
            cars[2].active = teams;
            cars[0].pos[0] = 7.;
            rules.draws = Draws::list(&["booster".into()]);
            rules.cubes.push(cars[1].pos);
            rules.cube_ms = 3000;
            let mut game = ItemState::new(3, 1, 90);
            game.cars[1].slot = Some(item);
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(
                game.cars[1].names().collect::<Vec<_>>(),
                [item.name(), "booster"]
            );
            cars[1].pressed = true;
            cars[1].held = true;
            game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
            let view = game.presentation();
            assert!(matches!(view.aims[1], Aim::Tracking(0, _)));
            assert_eq!(
                view.aiming_rockets,
                if item == Item::Rocket { 2 } else { 0 }
            );
            assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["booster"]);
            cars[1].pressed = false;
            cars[1].held = false;
            let before = game.clone();
            game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            assert_eq!(game.events.len(), 1);
            assert_eq!(game.events[0].outcome, Outcome::Miss);
            assert_eq!(game.events[0].item, item);
            assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["booster"]);
            assert!(game.casts.is_empty());
            assert_eq!(game.presentation().aiming_rockets, 0);
            let mut replay = before.clone();
            replay.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            assert_eq!(game, replay);
            cars[1].cancel = true;
            let mut cancel = before;
            cancel.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            assert!(cancel.events.is_empty());
            assert_eq!(cancel.cars[1].names().collect::<Vec<_>>(), ["booster"]);
            assert_eq!(cancel.presentation().aim(1), None);
        }
    }
    Ok(())
}

#[test]
fn full_winner_does_not_pass_box_to_another_car_in_range() -> Result<(), String> {
    let mut rules = test_rules(Item::Shield);
    rules.cubes.push([0.; 3]);
    rules.cube_ms = 2000;
    rules.draws = Draws::list(&[Item::Shield.name().into()]);
    let mut cars = field();
    cars[0] = racer(0, 0.5);
    cars[1].parameters = ItemParameters::new(1., 2400., 3600.)?;
    let mut game = ItemState::new(3, 1, 42);
    game.cars[1].slot = Some(Item::Mine);
    let rng = game.rng;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.ready, [125]);
    assert_eq!(game.rng, rng);
    assert_eq!(game.cars[1].slot, Some(Item::Mine));
    assert!(game.cars[0].slot.is_none());
    assert!(game.events.is_empty());
    let view = game.presentation();
    assert_eq!(view.pickups, [None; 8]);
    assert_eq!(view.cues.len(), 1);
    let cue = &view.cues[0];
    assert_eq!(
        (cue.owner, cue.phase.as_str(), cue.item),
        (1, "eaten", None)
    );
    cars[1].active = false;
    game.tick(&rules, &cars, 2000, 125, 0, fixed_destination)?;
    assert_eq!(game.cars[0].slot, Some(Item::Shield));
    Ok(())
}

#[test]
fn race_rewards_match_classic_gift_vectors() {
    use crate::item_vectors::{group, RULES};
    use serde_json::{json, Value};

    let rules: Value = serde_json::from_str(RULES).unwrap();
    let rows = group::<Value>("equipment");
    let item = |id: &Value| match id.as_u64().unwrap() {
        6 => Item::Booster,
        10 => Item::Shield,
        31 => Item::AnimalBooster,
        other => panic!("unknown reward {other}"),
    };
    for (id, seed) in [
        ("magnet-firing-gain", 320),
        ("magnet-firing-gain-boundary", 346),
        ("rocket-firing-gain", 759),
        ("disabled-rocket-firing-gain", 759),
        ("ufo-received-gain", 1946),
        ("devil-received-gain", 707),
        ("devil-received-gain-boundary", 733),
    ] {
        let row = rows.iter().find(|r| r["id"] == id).unwrap();
        let table = match row["operation"].as_str().unwrap() {
            "firingGift" => &rules["firingGains"]["1"],
            "firedGift" => &rules["firedGains"],
            other => panic!("unexpected operation {other}"),
        };
        let rule = &table[row["item"].to_string()][row["kart"].to_string()];
        let chance = u32::try_from(rule["probability"].as_u64().unwrap()).unwrap();
        // The host omits disabled rewards before the race starts.
        let entry = (chance > 0).then(|| (item(&rule["item"]).name().to_owned(), chance));
        let mut expected_seed = seed;
        for draw in row["draws"].as_array().unwrap() {
            assert_eq!(
                *draw,
                json!({"limit":100, "value":roll(&mut expected_seed, 100)}),
                "{id}"
            );
        }
        let mut state = ItemState::new(1, 0, seed);
        state.now = 120;
        state.reward(0, &racer(0, 0.), entry.as_ref());
        let expected = &row["expected"]["item"];
        let slot = (!expected.is_null()).then(|| item(expected));
        assert_eq!(state.cars[0].slot, slot, "{id}");
        assert_eq!(state.awards, u32::from(slot.is_some()), "{id}");
        assert_eq!(
            state.cars[0].usable_at[0],
            if slot.is_some() { 620 } else { 0 },
            "{id}"
        );
        assert_eq!(state.rng, expected_seed, "{id} draw count");
    }
}

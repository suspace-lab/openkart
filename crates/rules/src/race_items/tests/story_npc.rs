//! P3563 story scheduling. Fixed seeds exercise the production draw order.
use super::*;
use Item::*;

fn first_decision(
    level: u16,
    pool: &str,
    field: &[Racer],
    mut seed: u32,
) -> (Option<(usize, Item, usize)>, u32) {
    let mut ai = StoryAi::new(level, false, pool);
    assert!(ai.decide(8, field, &mut seed).is_none());
    let launch = ai.decide(3009, field, &mut seed);
    (launch.map(|l| (l.actor, l.item, l.target)), seed)
}

#[test]
fn only_a_live_schedule_draws_after_strictly_more_than_three_seconds() {
    let cars = [racer(0, 20.), racer(1, 0.)];
    assert_eq!(first_decision(0, "Booster", &cars, 19), (None, 19));
    assert_eq!(first_decision(1, "Booster", &cars[..1], 19), (None, 19));

    let mut ai = StoryAi::new(1, false, "Booster");
    let mut seed = 1;
    for now in [8, 3008] {
        assert!(ai.decide(now, &cars, &mut seed).is_none());
        assert_eq!(seed, 1);
    }
    // Level 1 rejects 41. Even a failed chance starts the next interval.
    for now in [3009, 3010, 6009] {
        assert!(ai.decide(now, &cars, &mut seed).is_none());
        assert_eq!(seed, 2_745_024);
    }
    seed = 123; // First draw is exactly 40, so this attempt succeeds.
    assert_eq!(ai.decide(6010, &cars, &mut seed).unwrap().item, Booster);
    assert_eq!(seed, 3_006_314_415);
}

#[test]
fn free_and_restricted_pools_keep_their_own_item_order() {
    let free = StoryAi::new(1, true, "Rocket");
    assert_eq!(
        free.items().collect::<Vec<_>>(),
        [Cloud2, Ufo, Devil, WaterFly, Rocket, Banana, WaterBomb, Shield, Mine, Booster]
    );
    let restricted = StoryAi::new(1, false, "Mine;Rocket;Cloud2;Magnet;Ufo;Rocket;Shield");
    assert_eq!(
        restricted.items().collect::<Vec<_>>(),
        [Ufo, Rocket, Shield]
    );
}

#[test]
fn actor_weight_changes_at_the_adjacent_rank_boundary() {
    let cars = [racer(0, 20.), racer(1, 10.), racer(2, 0.)];
    // At level 2, the two NPCs have weights 14 and 6. The draws are 13 and 14.
    assert_eq!(
        first_decision(2, "Booster", &cars, 5).0,
        Some((1, Booster, 1))
    );
    assert_eq!(
        first_decision(2, "Booster", &cars, 26).0,
        Some((2, Booster, 2))
    );
}

#[test]
fn target_draw_and_final_recipient_depend_on_the_item() {
    let cars = [racer(0, 20.), racer(1, 0.), racer(2, 10.)];
    // Target draw 49 picks the player. WaterFly goes to the next kart ahead.
    assert_eq!(
        first_decision(1, "Rocket", &cars, 483),
        (Some((1, Rocket, 0)), 3_795_429_783)
    );
    assert_eq!(
        first_decision(1, "WaterFly", &cars, 483).0,
        Some((1, WaterFly, 2))
    );
    // At 50 the extra peer draw picks the caster and advances to NPC 2.
    assert_eq!(
        first_decision(1, "Rocket", &cars, 234),
        (Some((1, Rocket, 2)), 1_992_406_617)
    );
    assert_eq!(first_decision(1, "Ufo", &cars, 234).0, Some((1, Ufo, 0)));
}

#[test]
fn rank_filters_and_ufo_leader_bonus_preserve_draw_consumption() {
    let ahead = [racer(0, 20.), racer(1, 0.)];
    let behind = [racer(0, 0.), racer(1, 20.)];
    // No eligible item skips the item draw. A leader's failed UFO still spends it.
    assert_eq!(first_decision(1, "Banana", &ahead, 19), (None, 13_737_300));
    assert_eq!(
        first_decision(1, "Rocket;WaterFly;WaterBomb", &behind, 19),
        (None, 13_737_300)
    );
    assert_eq!(first_decision(1, "Ufo", &behind, 19), (None, 2_205_685_447));
    // A leading player raises the UFO weight from 3 to 11. Shield weighs 7.
    for (seed, expected) in [(21, (1, Ufo, 0)), (25, (1, Shield, 1))] {
        assert_eq!(
            first_decision(1, "Ufo;Shield", &ahead, seed).0,
            Some(expected)
        );
        assert_eq!(
            first_decision(1, "Ufo;Shield", &behind, seed).0,
            Some((1, Shield, 1))
        );
    }
}

#[test]
fn tomb_pool_uses_the_same_weights_across_the_legacy_water_bomb_window() {
    let pool = "Rocket;WaterBomb;Booster;WaterFly";
    for gap in [100., 101., 120., 150., 151.] {
        let cars = [racer(0, gap), racer(1, 0.)];
        for (seed, item) in [(19, Rocket), (23, WaterFly), (22, Booster)] {
            let target = usize::from(item == Booster);
            assert_eq!(
                first_decision(1, pool, &cars, seed).0,
                Some((1, item, target)),
                "gap {gap}, seed {seed}"
            );
        }
    }
}

#[test]
fn free_pool_keeps_water_bomb_draw_boundaries_at_every_gap() {
    // With a leading player the free pool totals 68. WaterBomb occupies 35..46.
    for gap in [100., 101., 120., 150., 151.] {
        let cars = [racer(0, gap), racer(1, 0.)];
        for (mut seed, expected, after) in [
            (56, Rocket, 2_573_120_124),    // 34
            (55, WaterBomb, 3_143_590_443), // 35
            (52, WaterBomb, 560_034_104),   // 45
            (50, Shield, 1_700_974_742),    // 46
        ] {
            let mut ai = StoryAi::new(1, true, "");
            assert!(ai.decide(8, &cars, &mut seed).is_none());
            let launch = ai.decide(3009, &cars, &mut seed).unwrap();
            assert_eq!((launch.item, seed), (expected, after), "gap {gap}");
        }
    }
}

#[test]
fn direct_rocket_skips_kart_pair_and_firing_reward() -> Result<(), String> {
    let mut rules = test_rules(Rocket);
    rules.karts[1] = 1;
    let kart = rules.bonuses.entry(1).or_default();
    kart.chance.insert("useTwoRocket".into(), 100);
    kart.firing.insert("rocket".into(), ("shield".into(), 100));
    // Leave a spare slot so zero capacity cannot mask an accidental reward.
    let cars = [racer(0, 120.), racer(1, 0.)];
    let mut game = ItemState::new(2, 0, 19);
    game.story_ai = Some(StoryAi::new(1, false, "Rocket"));
    game.cars[1].slot = Some(Magnet);
    for now in [8, 3016] {
        game.tick(
            &rules,
            &cars,
            now,
            u64::from(now / 16),
            0,
            fixed_destination,
        )?;
    }
    assert_eq!(game.rng, 2_205_685_447); // Only chance, actor, target and item.
    assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["magnet"]);
    assert_eq!(game.awards, 0);
    assert_eq!(game.doubles, 0);
    assert_eq!(game.casts.len(), 1);
    let cast = &game.casts[0];
    let wire = serde_json::to_value(cast).unwrap();
    assert_eq!(wire["name"], "rocket");
    assert!(wire.get("item").is_none());
    assert_eq!(
        (cast.owner, cast.target, cast.item),
        (1, 0, Item::Rocket)
    );
    Ok(())
}

#[test]
fn npc_draws_advance_the_same_seed_before_player_pickup() -> Result<(), String> {
    let mut cars = [racer(0, 20.), racer(1, 0.)];
    cars[1].parameters = ItemParameters::STORY_NPC;
    let mut rules = test_rules(Booster);
    rules.cubes.push(cars[0].pos);
    rules.draws = Draws::list(&["shield".into(), "booster".into()]);
    let mut game = ItemState::new(2, 1, 19);
    game.story_ai = Some(StoryAi::new(1, false, "Booster"));
    game.ready[0] = 188;
    game.tick(&rules, &cars, 8, 0, 0, fixed_destination)?;
    game.tick(&rules, &cars, 3016, 188, 0, fixed_destination)?;
    // Drawing the box first would give Shield. Four NPC draws precede the two box draws.
    assert_eq!(game.cars[0].slot, Some(Booster));
    assert_eq!(game.rng, 374_257_297);
    Ok(())
}

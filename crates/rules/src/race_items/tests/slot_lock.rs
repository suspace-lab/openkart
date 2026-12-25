use super::*;
use crate::race_items::slot_lock::SlotLocks;
use Item::*;

const HIT: u32 = 1504;

fn rules() -> ItemRules {
    let mut rules = test_rules(Angel);
    rules.defs.extend(test_rules(Shield).defs);
    rules.defs.insert(
        Talisman.name().into(),
        Definition {
            use_ms: HIT,
            affect_ms: 4000,
            duration: BTreeMap::from([("waiting", 0), ("escape", 500), ("post", 500)]),
            ..Default::default()
        },
    );
    for item in [
        SlotLock,
        InfectedWaterFly,
        InfectedBomb,
        PumpkinBomb,
        TimeInfectedBomb,
    ] {
        let (hit, post) = if matches!(item, SlotLock | InfectedWaterFly) {
            (1000, 2000)
        } else {
            (2000, 5000)
        };
        rules.defs.insert(
            item.name().into(),
            Definition {
                use_ms: HIT,
                affect_ms: hit,
                radius: 2.,
                duration: BTreeMap::from([("set", 1000), ("post", post)]),
                ..Default::default()
            },
        );
    }
    rules
}

// Both entry points share the same two drivers. Seat 0 receives every attack.
fn tick(game: &mut ItemState, rules: &ItemRules, grid: bool, now: u32, press: Option<usize>) {
    let mut cars = [racer(0, 20.), racer(1, 0.)];
    if let Some(i) = press {
        cars[i].pressed = true;
    }
    let step = u64::from(now / TICK_MS);
    if grid {
        game.tick_on_course(rules, &cars, now, step, 0, &mut FixedSite([0., -20., 0.]))
            .unwrap();
    } else {
        game.tick(rules, &cars, now, step, 0, fixed_destination)
            .unwrap();
    }
}

fn attacked(rules: &ItemRules, grid: bool, attack: Item) -> ItemState {
    let mut game = ItemState::new(2, 0, 42);
    // The timed bomb explodes around its owner.
    let owner = if attack == TimeInfectedBomb { 0 } else { 1 };
    game.cars[owner].slot = Some(attack);
    tick(&mut game, rules, grid, 0, Some(owner));
    tick(&mut game, rules, grid, HIT, None);
    assert!(
        game.events
            .iter()
            .any(|e| e.target == 0 && e.item == attack && e.outcome == Outcome::Hit),
        "{attack:?}"
    );
    game
}

#[test]
fn lock_overlay_samples_the_hit_and_final_post_without_changing_use() {
    let rules = rules();
    for grid in [true, false] {
        for attack in [
            SlotLock,
            InfectedWaterFly,
            InfectedBomb,
            PumpkinBomb,
            TimeInfectedBomb,
        ] {
            let mut game = attacked(&rules, grid, attack);
            game.cars[0].slot = Some(Shield);
            game.cars[0].reserve[0] = Some(Angel);
            let release = if matches!(attack, SlotLock | InfectedWaterFly) {
                1000
            } else {
                5000
            };
            let art = if attack == PumpkinBomb {
                LockArt::Pumpkin
            } else {
                LockArt::Freeze
            };
            assert_eq!(game.presentation().slot_locks[0].unwrap().opacity, 0);
            for (age, opacity) in [
                (250, 127),
                (500, 255),
                (release - 1, 255),
                (release, 0),
                (release + 249, 0),
                (release + 250, 255),
                (release + 500, 0),
                (release + 1999, 255),
            ] {
                tick(&mut game, &rules, grid, HIT + age, None);
                let view = game.presentation();
                assert_eq!(
                    view.slot_locks[0],
                    Some(SlotLockView {
                        art,
                        covered: [true, attack != SlotLock, true],
                        opacity,
                    }),
                    "{attack:?} at {age}"
                );
                assert!(view.slots[0].1[0]);
                assert_eq!(view.slots[0].1[1], attack != SlotLock);
                if age == release {
                    let json = serde_json::to_string(&view).unwrap();
                    let decoded: ItemView = serde_json::from_str(&json).unwrap();
                    assert_eq!(decoded.slot_locks, view.slot_locks);
                }
            }
            tick(&mut game, &rules, grid, HIT + release + 2000, None);
            assert_eq!(game.presentation().slot_locks[0], None);
        }
    }
}

#[test]
fn overlay_keeps_the_last_face_but_waits_for_all_display_releases() {
    let rules = rules();
    let mut game = attacked(&rules, true, PumpkinBomb);
    game.cars[1].slot = Some(SlotLock);
    tick(&mut game, &rules, true, HIT + 512, Some(1));
    let second = HIT * 2 + 512;
    tick(&mut game, &rules, true, second, None);
    game.cars[0].slot = Some(Angel);
    game.cars[0].reserve[0] = Some(Shield);
    for age in [1000, 2000, 2983] {
        tick(&mut game, &rules, true, second + age, None);
        let lock = game.presentation().slot_locks[0].unwrap();
        assert_eq!((lock.art, lock.opacity), (LockArt::Freeze, 255));
        assert_eq!(lock.covered, [false, true, true]);
    }
    tick(&mut game, &rules, true, HIT + 5000, None);
    assert_eq!(game.presentation().slot_locks[0].unwrap().opacity, 0);
    tick(&mut game, &rules, true, HIT + 5250, Some(0));
    let lock = game.presentation().slot_locks[0].unwrap();
    assert_eq!((lock.art, lock.opacity), (LockArt::Freeze, 255));
    assert_eq!(game.cars[0].slot, Some(Shield));
    assert_eq!(lock.covered, [true; 3]);
}

#[test]
fn normal_hits_unlock_before_input_at_the_full_deadline() {
    let rules = rules();
    for grid in [true, false] {
        for attack in [
            SlotLock,
            InfectedWaterFly,
            InfectedBomb,
            PumpkinBomb,
            TimeInfectedBomb,
        ] {
            let mut game = attacked(&rules, grid, attack);
            let short = matches!(attack, SlotLock | InfectedWaterFly);
            let deadline = HIT + if short { 3000 } else { 7000 };
            game.cars[0].slot = Some(if attack == SlotLock { Shield } else { Angel });
            tick(
                &mut game,
                &rules,
                grid,
                HIT + if short { 1008 } else { 2000 },
                None,
            );
            tick(&mut game, &rules, grid, deadline - 1, Some(0));
            assert!(game.cars[0].slot.is_some(), "{attack:?}");
            tick(&mut game, &rules, grid, deadline, Some(0));
            assert_eq!(game.cars[0].slot, None, "{attack:?}");
        }
    }
}

#[test]
fn angel_bypasses_only_the_padlock_and_does_not_cure_it() {
    let rules = rules();
    let mut game = attacked(&rules, true, SlotLock);
    game.cars[0].slot = Some(Angel);
    game.cars[0].reserve[0] = Some(Shield);
    game.cars[0].usable_at[0] = HIT + 32;
    tick(&mut game, &rules, true, HIT + 16, Some(0));
    assert_eq!(game.cars[0].slot, Some(Angel));
    tick(&mut game, &rules, true, HIT + 32, Some(0));
    assert_eq!(game.cars[0].slot, Some(Shield));
    assert!(game
        .events
        .iter()
        .any(|e| e.item == Angel && e.outcome == Outcome::Cast));
    tick(&mut game, &rules, true, HIT + 48, Some(0));
    assert_eq!(game.cars[0].slot, Some(Shield));
    tick(&mut game, &rules, true, HIT + 3008, Some(0));
    assert_eq!(game.cars[0].slot, None);
}

#[test]
fn escape_moves_only_the_start_of_the_post_phase() {
    let rules = rules();
    for (attack, escape, post) in [
        (InfectedBomb, 1008, 5000),
        (PumpkinBomb, 1008, 5000),
        (TimeInfectedBomb, 1008, 5000),
        (InfectedWaterFly, 512, 2000),
    ] {
        let mut game = attacked(&rules, false, attack);
        game.cars[0].slot = Some(Angel);
        let at = HIT + escape;
        // Same feedback as a driver leaving the water animation early.
        game.casts
            .iter_mut()
            .find(|c| c.target == 0 && c.is_anchored_hit())
            .unwrap()
            .end = at;
        tick(&mut game, &rules, false, at, Some(0));
        assert_eq!(game.cars[0].hit_until, 0);
        assert_eq!(game.cars[0].slot, Some(Angel));
        tick(&mut game, &rules, false, at + post - 2000, None);
        assert_eq!(game.presentation().slot_locks[0].unwrap().opacity, 0);
        let mut replay = game.clone();
        for state in [&mut game, &mut replay] {
            tick(state, &rules, false, at + post - 1, Some(0));
            assert_eq!(state.cars[0].slot, Some(Angel));
            tick(state, &rules, false, at + post, Some(0));
            assert_eq!(state.cars[0].slot, None);
        }
        assert_eq!(game, replay);
    }
}

#[test]
fn last_hit_controls_angel_even_if_its_lock_ends_first() {
    let rules = rules();
    for (first, second, angel_allowed) in [
        (InfectedBomb, SlotLock, true),
        (SlotLock, InfectedBomb, false),
    ] {
        let mut game = attacked(&rules, true, first);
        game.cars[1].slot = Some(second);
        tick(&mut game, &rules, true, HIT + 512, Some(1));
        let second_hit = HIT * 2 + 512;
        tick(&mut game, &rules, true, second_hit, None);
        assert!(game
            .events
            .iter()
            .any(|e| e.item == second && e.outcome == Outcome::Hit));
        // Only the longer infection remains. The exception is not recomputed.
        let mut control = game.clone();
        for (state, item) in [(&mut game, Angel), (&mut control, Shield)] {
            state.cars[0].slot = Some(item);
            tick(state, &rules, true, second_hit + 3008, Some(0));
            assert_eq!(state.cars[0].slot.is_none(), angel_allowed && item == Angel);
        }
        let bomb_hit = if angel_allowed { HIT } else { second_hit };
        tick(&mut control, &rules, true, bomb_hit + 7000, Some(0));
        assert_eq!(control.cars[0].slot, None);
    }
}

#[test]
fn near_deadline_release_is_strict_and_does_not_end_a_new_lock() {
    let rules = rules();
    for gap in [49, 50] {
        let mut game = attacked(&rules, false, InfectedBomb);
        // Second attack expires just after the first bomb's normal end.
        game.cars[1].slot = Some(SlotLock);
        tick(&mut game, &rules, false, 4000 + gap, Some(1));
        tick(&mut game, &rules, false, HIT + 4000 + gap, None);
        game.cars[0].slot = Some(Shield);
        tick(&mut game, &rules, false, HIT + 7000, Some(0));
        assert_eq!(game.cars[0].slot.is_none(), gap < 50);
        if gap < 50 {
            // The tail of the old padlock must not release another attack.
            game.cars[0]
                .slot_locks
                .enter(InfectedBomb, HIT + 7001, 7000);
        }
        tick(&mut game, &rules, false, HIT + 7000 + gap, Some(0));
        assert_eq!(game.cars[0].slot_locks.active(), gap < 50);
        assert_eq!(game.cars[0].slot, None);
    }
}

#[test]
fn repeated_padlocks_wait_for_the_last_recipient_release() {
    let mut locks = SlotLocks::default();
    locks.enter(SlotLock, 0, 3000);
    locks.enter(SlotLock, 32, 3000);
    locks.release(SlotLock, 3000);
    assert!(locks.blocks(Shield));
    assert!(!locks.blocks(Angel));
    locks.release(SlotLock, 3032);
    assert!(!locks.active());
}

#[test]
fn deferred_release_waits_until_strictly_past_the_longest_deadline() {
    let mut locks = SlotLocks::default();
    locks.enter(InfectedBomb, 0, 7000);
    locks.enter(SlotLock, 2400, 3000);
    locks.release(SlotLock, 5400);
    locks.expire_deferred(7000);
    assert!(locks.blocks(Shield));
    locks.expire_deferred(7001);
    assert!(!locks.blocks(Shield));
    locks.release(InfectedBomb, 7016);
    assert!(locks.empty());
}

#[test]
fn repeated_padlocks_send_one_release_when_an_infection_was_shortened() {
    let mut locks = SlotLocks::default();
    locks.enter(InfectedBomb, 0, 7000);
    locks.enter(SlotLock, 2100, 3000);
    locks.enter(SlotLock, 2400, 3000);
    locks.release(SlotLock, 5100);
    locks.release(SlotLock, 5400);
    locks.release(InfectedBomb, 6000);
    assert!(locks.blocks(Shield));
    locks.expire_deferred(7001);
    assert!(!locks.active());
}

#[test]
fn angel_still_respects_an_independent_stun() {
    let rules = rules();
    let mut game = attacked(&rules, false, SlotLock);
    let car = &mut game.cars[0];
    car.slot = Some(Angel);
    car.hit_until = 96;
    tick(&mut game, &rules, false, HIT + 16, Some(0));
    assert_eq!(game.cars[0].slot, Some(Angel));
    tick(&mut game, &rules, false, HIT + 32, Some(0));
    assert_eq!(game.cars[0].slot, None);
}

#[test]
fn rejected_story_motion_is_not_a_steering_escape() {
    let rules = rules();
    let mut game = attacked(&rules, false, InfectedWaterFly);
    let cast = game.casts.iter_mut().find(|c| c.is_anchored_hit()).unwrap();
    cast.end = HIT;
    cast.impact_anchor = None;
    game.cars[0].slot = Some(Shield);
    tick(&mut game, &rules, false, HIT + 16, None);
    tick(&mut game, &rules, false, HIT + 2999, Some(0));
    assert_eq!(game.cars[0].slot, Some(Shield));
    tick(&mut game, &rules, false, HIT + 3000, Some(0));
    assert_eq!(game.cars[0].slot, None);
}

#[test]
fn talisman_allows_angel_without_clearing_the_arrows_or_the_lock() {
    let rules = rules();
    for grid in [false, true] {
        let mut game = attacked(&rules, grid, Talisman);
        game.cars[0].slot = Some(Angel);
        game.cars[0].reserve[0] = Some(Shield);
        game.cars[0].usable_at[0] = HIT + 32;
        let arrows = game.cars[0].talisman.unwrap();
        tick(&mut game, &rules, grid, HIT + 16, Some(0));
        assert_eq!(game.cars[0].slot, Some(Angel));
        tick(&mut game, &rules, grid, HIT + 32, Some(0));
        assert_eq!(game.cars[0].slot, Some(Shield));
        assert_eq!(game.cars[0].talisman, Some(arrows));
        assert!(game.cars[0].hit_until > game.step);
        assert!(game
            .events
            .iter()
            .any(|e| e.item == Angel && e.outcome == Outcome::Cast));
        for age in [4000, 4499] {
            tick(&mut game, &rules, grid, HIT + age, Some(0));
            assert_eq!(game.cars[0].slot, Some(Shield));
            assert!(game.cars[0].talisman.is_none());
        }
        tick(&mut game, &rules, grid, HIT + 4500, Some(0));
        assert_eq!(game.cars[0].slot, None);
        assert!(game.cars[0].slot_locks.empty());
    }
}

#[test]
fn repeated_talisman_preserves_the_panel_then_accepts_a_new_hit_in_post() {
    let rules = rules();
    let mut game = attacked(&rules, true, Talisman);
    let key = game.cars[0].talisman.unwrap().keys[0];
    game.talisman_press(0, key.into(), HIT);
    game.cars[1].slot = Some(Talisman);
    tick(&mut game, &rules, true, HIT + 112, Some(1));
    let arrows = game.cars[0].talisman.unwrap();
    assert_eq!(arrows.settled, 1);
    // Clearing only the motion must not replace an attached arrow panel.
    game.cars[0].hit_until = 0;
    tick(&mut game, &rules, true, HIT * 2 + 112, None);
    assert_eq!(game.cars[0].talisman, Some(arrows));
    assert!(game
        .events
        .iter()
        .any(|e| e.item == Talisman && e.outcome == Outcome::Miss));
    game.cars[1].slot = Some(Talisman);
    tick(&mut game, &rules, true, 4000, Some(1));
    tick(&mut game, &rules, true, HIT + 4000, None);
    let next = game.cars[0].talisman.unwrap();
    assert_eq!(next.matched, 0);
    tick(&mut game, &rules, true, HIT + 4500, None);
    assert_eq!(game.cars[0].talisman, Some(next));
    assert!(game.cars[0].slot_locks.blocks(Shield));
    tick(&mut game, &rules, true, HIT + 8500, None);
    assert!(game.cars[0].slot_locks.empty());
}

#[test]
fn talisman_escape_does_not_release_an_infection_or_revert_the_angel_flag() {
    let rules = rules();
    let mut game = attacked(&rules, false, InfectedBomb);
    let second = HIT + 2016;
    game.cars[1].slot = Some(Talisman);
    tick(&mut game, &rules, false, second - HIT, Some(1));
    tick(&mut game, &rules, false, second, None);
    let keys = game.cars[0].talisman.unwrap().keys;
    for key in keys {
        game.talisman_press(0, key.into(), second);
    }
    for i in 1..=5 {
        tick(&mut game, &rules, false, second + i * 112, None);
    }
    let mut replay = game.clone();
    for state in [&mut game, &mut replay] {
        state.cars[0].slot = Some(Angel);
        state.cars[0].reserve[0] = Some(Shield);
        tick(state, &rules, false, second + 1072, Some(0));
        assert_eq!(state.cars[0].slot, Some(Shield));
        assert!(state.cars[0].slot_locks.blocks(Shield));
        tick(state, &rules, false, HIT + 7000, Some(0));
        assert!(state.cars[0].slot_locks.empty());
        assert_eq!(state.cars[0].slot, None);
    }
    assert_eq!(game, replay);
}

#[test]
fn earlier_padlock_defers_to_talisman_registration_not_post() {
    for waiting in [0, 160] {
        let mut rules = rules();
        rules
            .defs
            .get_mut("talisman")
            .unwrap()
            .duration
            .insert("waiting", waiting);
        let mut game = attacked(&rules, true, SlotLock);
        let second = HIT + 1600;
        game.cars[1].slot = Some(Talisman);
        tick(&mut game, &rules, true, second - HIT, Some(1));
        tick(&mut game, &rules, true, second, None);
        assert!(game.cars[0].talisman.is_some());
        tick(&mut game, &rules, true, HIT + 3000, None);
        game.cars[0].slot = Some(Shield);
        let deadline = second + 4000 + waiting;
        tick(&mut game, &rules, true, deadline, Some(0));
        assert_eq!(game.cars[0].slot, Some(Shield));
        tick(&mut game, &rules, true, deadline + 1, Some(0));
        assert_eq!(game.cars[0].slot, None);
        tick(&mut game, &rules, true, second + 4500, None);
        assert!(game.cars[0].slot_locks.empty());
    }
}

#[test]
fn infection_during_talisman_post_revokes_angel_and_survives_its_release() {
    let rules = rules();
    let mut game = attacked(&rules, false, Talisman);
    let second = HIT + 4096;
    game.cars[1].slot = Some(InfectedBomb);
    tick(&mut game, &rules, false, second - HIT, Some(1));
    tick(&mut game, &rules, false, second, None);
    game.cars[0].slot = Some(Angel);
    tick(&mut game, &rules, false, HIT + 4500, None);
    tick(&mut game, &rules, false, second + 2016, Some(0));
    assert_eq!(game.cars[0].slot, Some(Angel));
    assert!(game.presentation().slot_locks[0].unwrap().covered[0]);
    tick(&mut game, &rules, false, second + 7000, Some(0));
    assert_eq!(game.cars[0].slot, None);
    assert!(game.cars[0].slot_locks.empty());
}

use super::*;

#[test]
fn area_ufo_radius_matches_classic_vectors() {
    #[derive(serde::Deserialize)]
    struct UfoRadiusVector {
        id: String,
        center: [f64; 3],
        point: [f64; 3],
        radius: f64,
        inside: bool,
    }

    for vector in crate::item_vectors::group::<UfoRadiusVector>("ufoRadius") {
        assert_eq!(
            !area_ufo::area_ufo_outside(vector.center, vector.point, vector.radius),
            vector.inside,
            "{}",
            vector.id,
        );
    }
}

#[test]
fn cloud_screen_is_a_local_segment_event_independent_of_set() -> Result<(), String> {
    for (profile, item) in [Item::Cloud2, Item::DarkCloud2, Item::RainbowCloud2]
        .into_iter()
        .enumerate()
    {
        let mut rules = test_rules(item);
        let def = rules.defs.get_mut(item.name()).unwrap();
        def.use_ms = 666;
        def.duration.insert("set", 10000);
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[0].team = Some(1);
        cars[1].team = Some(1);
        cars[2].team = Some(2);
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[2].pos[0] = 20.;
        game.tick(&rules, &cars, 672, 42, 0, fixed_destination)?;
        let center = game.casts[0].from;
        cars[0].pos[2] = center[2] - 1.;
        cars[2].pos[2] = center[2] - 1.;
        game.tick(&rules, &cars, 688, 43, 0, fixed_destination)?;
        let view = game.presentation();
        assert_eq!(view.cloud_screen(0), Some((profile, 688)));
        assert_eq!(view.cloud_screen(1), None);
        assert_eq!(view.cloud_screen(2), None);
        assert_eq!(view.active[0].until, 10672);
        for now in [2672, 2688] {
            game.tick(
                &rules,
                &cars,
                now,
                u64::from(now / 16),
                0,
                fixed_destination,
            )?;
            assert_eq!(game.presentation().cloud_screen(0).is_some(), now < 2688);
            assert_eq!(game.casts[0].phase, "set");
        }
    }
    Ok(())
}

#[test]
fn talisman_escape_releases_the_lock_before_motion_and_skips_post() -> Result<(), String> {
    let mut rules = test_rules(Item::Talisman);
    let def = rules.defs.get_mut("talisman").unwrap();
    def.affect_ms = 4000;
    def.duration.extend([("escape", 500), ("post", 500)]);
    let mut game = ItemState::new(3, 0, 42);
    let mut cars = field();
    cars[1].pressed = true;
    game.cars[1].slot = Some(Item::Talisman);
    game.cars[2].slot = Some(Item::Shield);
    let tick = |game: &mut ItemState, cars: &[Racer], now: u32| {
        game.tick(&rules, cars, now, u64::from(now / 16), 0, fixed_destination)
    };
    tick(&mut game, &cars, 0)?;
    cars[1].pressed = false;
    tick(&mut game, &cars, 1504)?;
    let mut timeout = game.clone();
    let keys = game.presentation().talismans[2].unwrap().keys;
    for (i, key) in keys.into_iter().enumerate() {
        let now = 1520 + i as u32 * 128;
        game.talisman_press(2, key.into(), now);
        tick(&mut game, &cars, now)?;
    }
    tick(&mut game, &cars, 2128)?;
    assert_eq!(game.casts[0].phase, "hit");
    assert!(matches!(
        tick(&mut game, &cars, 2144)?.as_slice(),
        [Action::Impact(0)]
    ));
    assert_eq!(game.presentation().talismans[2], None);
    assert_eq!((game.casts[0].phase, game.casts[0].end), ("escape", 2644));
    assert!(game.cars[2].slot_locks.empty());
    assert!(game.presentation().slots[2].1[0]);
    let lock = game.presentation().slot_locks[2].unwrap();
    assert_eq!((lock.art, lock.opacity), (LockArt::Talisman, 0));
    tick(&mut game, &cars, 2394)?;
    assert_eq!(game.presentation().slot_locks[2].unwrap().opacity, 255);
    assert!(game.presentation().slots[2].1[0]);
    tick(&mut game, &cars, 2644)?;
    assert!(game.casts.is_empty() && !game.presentation().slots[2].1[0]);
    assert_eq!(game.presentation().slot_locks[2], None);
    timeout.cars[2].slot = Some(Item::Angel);
    tick(&mut timeout, &cars, 5504)?;
    let view = timeout.presentation();
    assert_eq!(view.slot_locks[2].unwrap().covered, [false, true, true]);
    assert!(!view.slots[2].1[0]);
    assert!(timeout.cars[2].slot_locks.blocks(Item::Shield));
    assert_eq!(timeout.casts[0].phase, "post");
    tick(&mut timeout, &cars, 6016)?;
    assert!(timeout.casts.is_empty() && !timeout.presentation().slots[2].1[0]);
    Ok(())
}

#[test]
fn goggles_only_shorten_the_wearers_ordinary_cloud_screen() -> Result<(), String> {
    use ItemMode::*;
    for (item, mode, scale, ms) in [
        (Item::Cloud2, Ordinary, 0.35, 1400),
        (Item::Cloud2, CrossoverIndi, 0.7, 1400),
        (Item::Cloud2, CrossoverIndi, 0.35, 700),
        (Item::DarkCloud2, CrossoverIndi, 0.35, 2000),
        (Item::RainbowCloud2, Ordinary, 0.35, 2000),
    ] {
        let mut rules = test_rules(item);
        rules.mode = mode;
        rules.gear[0].goggles = Some(Goggles {
            trans: 0.85,
            cloud_time: scale,
        });
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        for i in [0, 2] {
            cars[i].pos[2] = -3.;
        }
        game.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?;
        let view = game.presentation();
        let mut remote: ItemView =
            serde_json::from_slice(&serde_json::to_vec(&view).unwrap()).unwrap();
        assert_eq!(remote, view);
        assert!(remote.validate(3, 96, 0));
        let mut invalid = remote.clone();
        invalid
            .cues
            .iter_mut()
            .find(|c| c.phase == "cloudScreen")
            .unwrap()
            .cloud_ms = Some(2001);
        assert!(!invalid.validate(3, 96, 0));
        remote.now = 1520 + ms - 1;
        assert!(remote.cloud_screen(0).is_some());
        remote.now += 1;
        assert_eq!(remote.cloud_screen(0), None);
        assert_eq!(remote.cloud_screen(2).is_some(), ms < 2000);
        // A second crossing at equality is still suppressed. One tick later
        // the same curtain can be crossed again by the same driver.
        cars[0].pos[2] = 1.;
        game.tick(
            &rules,
            &cars,
            remote.now,
            u64::from(remote.now / 16),
            0,
            fixed_destination,
        )?;
        assert_eq!(game.presentation().cloud_screen(0), None);
        cars[0].pos[2] = -3.;
        game.tick(
            &rules,
            &cars,
            remote.now + 16,
            u64::from(remote.now / 16) + 1,
            0,
            fixed_destination,
        )?;
        assert_eq!(
            game.presentation().cloud_screen(0).unwrap().1,
            remote.now + 16
        );
        assert_eq!(game.casts[0].end, 31504);
    }
    Ok(())
}

#[test]
fn emp_reaches_the_owner_and_active_teammates_only() -> Result<(), String> {
    let rules = test_rules(Item::Emp);
    for active in [true, false] {
        let mut cars = field();
        cars[0].team = Some(1);
        cars[1].team = Some(1);
        cars[2].team = Some(2);
        cars[1].active = active;
        cars[0].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].slot = Some(Item::Emp);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert!(game.cars[0].emp_until > 94);
        assert_eq!(game.cars[1].emp_until > 94, active);
        assert_eq!(game.cars[2].emp_until, 0);
    }
    Ok(())
}

#[test]
fn team_blast_can_hit_caster_and_teammate() -> Result<(), String> {
    for item in [Item::WaterBomb, Item::TimeBomb] {
        let rules = test_rules(item);
        let mut cars = [racer(0, 20.), racer(1, 20.5), racer(2, 21.)];
        for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
            car.team = Some(team);
        }
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(
            game.events
                .iter()
                .filter(|event| event.item == item && event.outcome == Outcome::Hit)
                .map(|event| event.target)
                .collect::<Vec<_>>(),
            [0, 1, 2],
            "{item:?}"
        );
    }
    Ok(())
}

#[test]
fn team_area_ufo_can_slow_a_teammate_near_the_enemy_target() -> Result<(), String> {
    let item = Item::AreaUfo;
    let mut rules = test_rules(item);
    rules
        .defs
        .get_mut(item.name())
        .unwrap()
        .duration
        .insert("area", 1000);
    let mut cars = [racer(0, 0.), racer(1, 21.), racer(2, 22.)];
    for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
        car.team = Some(team);
    }
    let mut game = ItemState::new(3, 0, 42);
    game.cars[0].slot = Some(item);
    cars[0].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.casts[0].target, 2);
    cars[0].pressed = false;
    game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert!(game
        .casts
        .iter()
        .any(|c| c.target == 1 && c.phase == "area"));
    assert!(game.casts.iter().any(|c| c.target == 2 && c.phase == "hit"));
    assert!(!game.casts.iter().any(|c| c.target == 0));
    Ok(())
}

#[test]
fn area_ufo_miss_and_secondary_emp_are_local_to_the_recipient() -> Result<(), String> {
    let item = Item::AreaUfo;
    let mut rules = test_rules(item);
    rules.defs.extend(test_rules(Item::Emp).defs);
    rules
        .defs
        .get_mut(item.name())
        .unwrap()
        .duration
        .insert("area", 1000);
    let mut cars = field();
    let mut state = ItemState::new(3, 0, 42);
    state.cars[2].slot = Some(item);
    cars[2].pressed = true;
    state.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(state.cars[2].slot, None);
    assert_eq!(state.events[0].outcome, Outcome::Miss);
    assert!(state.casts.is_empty());
    cars[2].pressed = false;
    cars[1].pressed = true;
    state.cars[1].slot = Some(item);
    state.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
    cars[1].pressed = false;
    cars[0].pressed = true;
    state.cars[0].slot = Some(Item::Emp);
    state.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
    cars[0].pressed = false;
    state.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?;
    let child = |s: &ItemState| {
        s.presentation()
            .active
            .iter()
            .any(|c| c.item == item && c.target == 0)
    };
    assert!(child(&state));
    for reverse in [false, true] {
        let mut replay = state.clone();
        if reverse {
            replay.casts.reverse();
        }
        replay.tick(&rules, &cars, 1536, 96, 0, fixed_destination)?;
        assert!(child(&replay));
        assert!(!replay.events.iter().any(|e| e.item == item));
        let after_emp = replay.rng;
        replay.tick(&rules, &cars, 1552, 97, 0, fixed_destination)?;
        assert!(child(&replay));
        assert_eq!(replay.rng, after_emp);
    }
    Ok(())
}

#[test]
fn area_ufo_tracks_the_leader_and_refreshes_one_child_per_kart() -> Result<(), String> {
    let item = Item::AreaUfo;
    let mut rules = test_rules(item);
    rules.defs.extend(test_rules(Item::Emp).defs);
    let def = rules.defs.get_mut(item.name()).unwrap();
    def.affect_ms = 3000;
    def.radius = 10.;
    def.blast = 10.;
    def.duration
        .extend([("area", 1000), ("bonus", 3000), ("post", 500)]);
    for (team, bonus) in [(false, 0), (true, 100)] {
        let mut cars = field();
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(1);
            cars[2].team = Some(2);
        }
        let mut game = ItemState::new(3, 0, 42);
        rules.gear[2].lucci_ufo = bonus;
        for i in 0..2 {
            cars[i].pressed = true;
            game.cars[i].slot = Some(item);
            game.cars[i].shield_until = 500;
            rules.gear[i].lucci_ufo = 100;
        }
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        cars[1].pressed = false;
        cars[0].pos = [6., 8., 22.];
        cars[1].pos = [6., 8.01, 22.];
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.awards, if team { 2 } else { 0 });
        let children = |s: &ItemState| {
            s.casts
                .iter()
                .filter(|c| c.phase == "area")
                .map(|c| (c.target, c.end))
                .collect::<Vec<_>>()
        };
        assert_eq!(children(&game), [(0, 2504)]);
        assert_eq!(game.cars[0].shield_until, 500);
        let rng = game.rng;
        let mut replay = game.clone();
        for s in [&mut game, &mut replay] {
            cars[2].pos = [0., 0., 22.];
            cars[1].pos = [0., 0., 22.];
            cars[1].active = false;
            assert_eq!(
                s.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?.len(),
                1
            );
            assert!(s.events.is_empty());
            assert_eq!(children(s), [(0, 2520)]);
            cars[1].active = true;
            cars[2].pos = [0., 0., 32.];
            s.tick(&rules, &cars, 1536, 96, 0, fixed_destination)?;
            assert_eq!(children(s), [(0, 2520), (1, 2536)]);
            assert_eq!(s.rng, rng);
            cars[2].pos = [0., 0., 80.];
            s.tick(&rules, &cars, 2528, 158, 0, fixed_destination)?;
            assert_eq!(children(s), [(1, 2536)]);
            s.tick(&rules, &cars, 2544, 159, 0, fixed_destination)?;
            assert!(children(s).is_empty());
        }
        assert_eq!(game, replay);
        cars[0].pos = cars[2].pos;
        game.tick(&rules, &cars, 2560, 160, 0, fixed_destination)?;
        assert_eq!(children(&game), [(0, 3560)]);
        game.cars[2].slot = Some(Item::Emp);
        cars[2].pressed = true;
        game.tick(&rules, &cars, 2576, 161, 0, fixed_destination)?;
        cars[2].pressed = false;
        game.tick(&rules, &cars, 3504, 219, 0, fixed_destination)?;
        game.tick(&rules, &cars, 4080, 255, 0, fixed_destination)?;
        assert!(game
            .presentation()
            .active
            .iter()
            .any(|c| c.item == item && c.target == 2));
        assert_eq!(children(&game), [(0, 5080)]);
        game.tick(&rules, &cars, 4512, 282, 0, fixed_destination)?;
        assert_eq!(children(&game), [(0, 5080)]);
        game.tick(&rules, &cars, 5088, 318, 0, fixed_destination)?;
        assert!(!game.casts.iter().any(|c| c.item == item));
    }
    Ok(())
}

#[test]
fn overlapping_ufos_switch_each_cast_to_headband_once() -> Result<(), String> {
    let mut rules = test_rules(Item::Ufo);
    let def = rules.defs.get_mut("ufo").unwrap();
    def.affect_ms = 3000;
    def.duration = BTreeMap::from([("bonus", 3000), ("headband", 1500), ("post", 500)]);
    let mut cars = field();
    rules.gear[2].headband = 100;
    rules.gear[2].lucci_ufo = 100;
    let mut state = ItemState::new(3, 0, 17);
    for (owner, step) in [(0, 0), (1, 25)] {
        state.cars[owner].slot = Some(Item::Ufo);
        cars[owner].pressed = true;
        state.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
        cars[owner].pressed = false;
    }
    for step in [94, 119] {
        state.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
        assert_eq!(state.events.len(), 1);
        assert_eq!(state.events[0].target, 2);
    }
    let mut replay = state.clone();
    for run in [&mut state, &mut replay] {
        for (step, phases) in [
            (200, vec![(0, "bonus"), (1, "bonus")]),
            (201, vec![(0, "headband"), (1, "bonus")]),
            (226, vec![(0, "headband"), (1, "headband")]),
            (295, vec![(1, "headband")]),
            (320, vec![]),
        ] {
            let actions = run.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            assert!(actions.is_empty() && run.events.is_empty());
            assert_eq!(
                run.casts
                    .iter()
                    .map(|c| (c.owner, c.phase))
                    .collect::<Vec<_>>(),
                phases
            );
            assert_eq!(run.awards, 2);
        }
    }
    assert_eq!(state, replay);
    Ok(())
}

#[test]
fn race_blast_windows_compare_classic_contacts() -> Result<(), String> {
    use crate::item_vectors::{group, RULES};
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Blast {
        id: String,
        item: u8,
        cast_at: u32,
        position: Point,
        due: Option<u32>,
        until: Option<u32>,
        steps: Vec<Sample>,
    }
    #[derive(Deserialize)]
    struct Sample {
        at: u32,
        local: Point,
        enemy: Point,
        hits: Vec<String>,
        shots: usize,
    }

    let rules: serde_json::Value = serde_json::from_str(RULES).unwrap();
    let mut checked = 0;
    for case in group::<Blast>("blastWindows") {
        let item = match case.item {
            9 => Item::WaterBomb,
            13 => Item::TimeBomb,
            20 => Item::CokeBomb,
            21 => Item::TimeCokeBomb,
            27 => Item::InfectedBomb,
            28 => Item::TimeInfectedBomb,
            34 => Item::SnowBomb,
            35 => Item::TimeSnowBomb,
            37 => Item::WaterMine,
            44 => Item::PumpkinBomb,
            19 | 22 | 29 => continue, // Rolling projectiles only exist in the old service.
            other => panic!("unknown blast {other}"),
        };
        let mut bank = test_rules(item);
        let d = bank.defs.get_mut(item.name()).unwrap();
        let stages = rules["definitions"][case.item.to_string()]["states"]
            .as_array()
            .unwrap();
        let stage = |name: &str| stages.iter().find(|row| row["name"] == name).unwrap();
        let life = |name: &str| stage(name)["life"].as_u64().unwrap() as u32;
        d.use_ms = case.due.map_or_else(|| life("Use"), |at| at - case.cast_at);
        d.radius = stage("Set")["size"].as_f64().unwrap();
        let set_ms = case
            .until
            .map_or_else(|| life("Set"), |until| until - case.due.unwrap());
        d.duration.insert("set", set_ms);
        let expires = case.cast_at + d.use_ms + set_ms;
        if item == Item::WaterMine {
            d.blast = stage("Explode")["size"].as_f64().unwrap();
            d.duration.insert("explode", life("Explode"));
        }

        let mut cars = [racer(0, 0.), racer(1, 0.)];
        let mut game = ItemState::new(2, 0, 42);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        let mut course = FixedSite(case.position);
        let start = case.cast_at;
        game.tick_on_course(&bank, &cars, start, steps(start), 0, &mut course)?;
        cars[0].pressed = false;
        for sample in case.steps {
            cars[0].pos = sample.local;
            cars[1].pos = sample.enemy;
            let at = sample.at;
            game.tick_on_course(&bank, &cars, at, steps(at), 0, &mut course)?;
            let hits: Vec<_> = game
                .events
                .iter()
                .filter(|e| e.outcome == Outcome::Hit)
                .map(|e| ["local", "enemy"][usize::from(e.target)])
                .collect();
            // Race blasts remain after the first contact. The service retired
            // this one at 1050, before the caster entered the blast at 1100.
            if case.id == "route-bomb-consumes-the-first-blast" && at == 1100 {
                assert!(sample.hits.is_empty());
                assert_eq!(hits, ["local"]);
            } else {
                assert_eq!(hits, sample.hits, "{} at {at}", case.id);
            }
            let live = game
                .casts
                .iter()
                .filter(|c| !c.hit || matches!(c.phase, "set" | "explode"))
                .count();
            let expected = if item.bomb() {
                usize::from(at < expires)
            } else {
                sample.shots
            };
            assert_eq!(live, expected, "{} at {at}", case.id);
        }
        checked += 1;
    }
    assert_eq!(checked, 12);
    Ok(())
}

#[test]
fn area_ufo_compares_classic_refresh_and_expiry() -> Result<(), String> {
    use crate::item_vectors::{group, AreaContact};
    for case in group::<AreaContact>("areaContact") {
        let mut bank = test_rules(Item::AreaUfo);
        let d = bank.defs.get_mut("areaUfo").unwrap();
        d.use_ms = 1000;
        d.affect_ms = case.source_until - d.use_ms;
        d.duration.insert("area", 1000);
        d.radius = 10.;
        let mut cars = field();
        cars[0].pos = [100., 0., 0.];
        cars[2].pos = [0.; 3]; // Leader and center.
        cars[0].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].slot = Some(Item::AreaUfo);
        game.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        let mut entered = false;
        for step in case.steps {
            let at = step.at;
            cars[1].pos = step.position;
            cars[1].active = step.active;
            game.tick(&bank, &cars, at, steps(at), 0, fixed_destination)?;
            let parents = game.casts.iter().filter(|c| c.phase == "hit").count();
            assert_eq!(parents, step.parents, "{} at {at}", case.id);
            let mut children = game.casts.iter().filter(|c| c.phase == "area");
            let until = children.next().map_or(0, |child| {
                assert_eq!(child.target, 1);
                child.end
            });
            assert!(children.next().is_none());
            // At 1099 the service is still inside its 100 ms throttle.
            let expected = if case.id == "area-refresh-and-parent-expiry" && at == 1099 {
                assert_eq!(step.child_until, 2000);
                2099
            } else {
                step.child_until
            };
            assert_eq!(until, expected, "{} at {at}", case.id);
            let new_hit = game
                .events
                .iter()
                .any(|event| event.target == 1 && event.outcome == Outcome::Hit);
            assert_eq!(new_hit, !entered && step.hit, "{} at {at}", case.id);
            entered = until != 0;
        }
    }
    Ok(())
}

//! Discover the union of scenario pools and the closure under both gear
//! tables from the installed pack. Never copy game data into the fixture.
use super::*;
use crate::item_digest::rules_fingerprint;
use crate::item_tables::{canonical, gains, reachable, Rider, RiderTable};
use game::Outcome;
use openkart_race_engine::resources::ResourceAsset;

fn scenario_pool(c: &mut Client<'_>) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let mut pool = BTreeSet::new();
    let mut missions = BTreeSet::new();
    let base = crate::story::root(c);
    let chapters = document(c, &format!("{base}/scenario.bml"))?;
    for chapter in rows(&chapters, "Chapter") {
        let ch = token(required(chapter, "name")?)?;
        let steps = document(c, &format!("{base}/{ch}/scenarioSteps.bml"))?;
        for step in rows(&steps, "Step").filter(|s| matches!(attr(s, "type"), Some("34" | "35"))) {
            let stage = token(required(step, "readyStage")?)?;
            let doc = document(c, &format!("{base}/{ch}/{stage}/aiKart.bml"))?;
            for mode in rows(&doc, "AiKart") {
                for level in rows(mode, "LevelContent") {
                    if attr(level, "gameType").or_else(|| attr(mode, "gameType")) != Some("item") {
                        continue;
                    }
                    let id = required(step, "id")?;
                    let difficulty = required(level, "level")?;
                    assert!(missions.insert(format!("{ch}:{id}:{difficulty}")));
                    pool.extend(
                        required(level, "item")?
                            .split(';')
                            .filter(|s| !s.is_empty())
                            .map(canonical),
                    );
                }
            }
        }
    }
    Ok((missions, pool))
}
pub(crate) fn racer(slot: u8, distance: f64) -> Racer {
    let pos = [0., 0., distance];
    let anchor = kart_pose(pos, [1., 0., 0.], [0., 0., 1.], [0., 1., 0.]);
    Racer {
        slot,
        team: None,
        pos,
        anchor,
        distance,
        active: true,
        pressed: false,
        held: false,
        cancel: false,
        parameters: crate::host::session::ItemParameters::new(2., 2400., 3600.).unwrap(),
        balloon: None,
    }
}
pub(crate) fn fixed_destination(_: usize, _: f64) -> Result<Point, &'static str> {
    Ok([0., -20., 0.])
}
fn field() -> [Racer; 3] {
    [racer(0, 20.), racer(1, 0.), racer(2, 22.)]
}
// Validate all three authored references, including optional equipment and
// defense stages that a clean hit cannot reach. A successful launch alone
// cannot prove that its impact or the opponent's attachment is wired.
fn model_columns(c: &mut Client<'_>, bank: &RaceItems, name: &str) -> Result<usize, String> {
    let (root, index) = variant(name);
    let mut count = 0;
    let mut sources: Vec<(&str, usize, &[&str])> = vec![(root, index, &[])];
    // A waterbomb fly deploys a separate timed bomb. A block rocket
    // borrows only the contact from the independent ground obstacle.
    match name {
        "waterbombFly" => sources.push(("timeFlyBomb", 0, &["Set", "Affect"])),
        "blockRocket" => sources.push(("block", 0, &["Affect"])),
        _ => (),
    }
    for (root, index, states) in sources {
        let doc = table(c, root)?;
        let mut seen = BTreeMap::new();
        for row in rows(&doc, "state") {
            let state = required(row, "name")?;
            let n = seen.entry(state).or_insert(0usize);
            *n += 1;
            if *n != index + 1 {
                continue;
            }
            if !states.is_empty() && !states.contains(&state) {
                continue;
            }
            for col in ["item", "firing", "fired"] {
                if attr(row, col).is_none_or(str::is_empty) {
                    continue;
                }
                let path = model_path(c, root, row, &[col])
                    .ok_or_else(|| format!("{name} {state} {col} unresolved"))?;
                let phase = visuals::phase(name, state)
                    .ok_or_else(|| format!("{name} {state} unhandled"))?;
                if !bank.media.visuals.iter().any(|(key, v)| {
                    v.name == name && v.phase == phase && bank.media.models[key] == path
                }) {
                    return Err(format!("{name} {state} {col} missing from scene bank"));
                }
                count += 1;
            }
        }
        for state in states {
            assert!(seen.contains_key(state), "missing {root} {state}");
        }
    }
    Ok(count)
}

fn bank(c: &mut Client<'_>) -> Result<RaceItems, String> {
    let mut bank = RaceItems::field(c, "village_R01", "cotton_9th", 3, &[[1000.; 3]], false)?;
    bank.load_all_gear(c)?;
    bank.rules.karts = vec![u16::MAX; 3];
    bank.media.focus = 0;
    Ok(bank)
}
#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn all_item_stages() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let (missions, pool) = scenario_pool(&mut client)?;
    let levels = missions.len();
    let mut bank = bank(&mut client)?;
    assert!(pool.iter().all(|s| bank.pool.contains(s)));
    assert_eq!(pool.len(), 8);
    let direct = [&bank.rules.draws, &draw::read(&mut client, "team2")?]
        .map(|d| d.names().cloned().collect::<BTreeSet<_>>());
    assert_eq!([direct[0].len(), direct[1].len()], [14, 19]);
    assert_eq!(levels, 91);
    let names = reachable(&bank.pool, bank.rules.bonuses.values());
    let supported = direct
        .each_ref()
        .map(|p| reachable(p, bank.rules.bonuses.values()));
    assert_eq!(names.len(), 68, "{names:?}");
    let mut models = BTreeSet::new();
    for path in bank.media.models.values() {
        if models.insert(path.clone()) {
            let bytes = client
                .find_exact(path)?
                .ok_or_else(|| format!("missing {path}"))?
                .bytes;
            ResourceAsset::new("track", &bytes)
                .and_then(|model| model.scene_requirements())
                .map_err(|e| format!("{path}: {e}"))?;
        }
    }
    let sounds = bank.media.sounds.values().collect::<BTreeSet<_>>().len();
    println!(
        "{levels} levels, {} base items, {} reachable, {} models, {sounds} clips",
        pool.len(),
        names.len(),
        models.len()
    );
    let mut report = vec![];
    let mut columns = 0;
    let story_names = reachable(&pool, bank.rules.bonuses.values());
    assert_eq!(story_names.len(), 46);
    for timer in ["timeBomb", "timeSnowBomb", "timeInfectedBomb"] {
        assert!(story_names.contains(timer));
    }
    assert!(story_names.is_subset(&names));
    for name in &names {
        let item = Item::parse(name).unwrap();
        assert!(slot_icon(name) >= 0., "no slot icon for {name}");
        if matches!(
            item,
            Item::HoneyBee
                | Item::TigerRocket
                | Item::LionMaskRocket
                | Item::DinoClawRocket
                | Item::DeliveryRocket
                | Item::PantherRocket
                | Item::Oil
        ) {
            assert!(bank.media.has_screen(name), "missing screen effect {name}");
        }
        let bindings = if bank.rules.defs.contains_key(name) {
            model_columns(&mut client, &bank, name)?
        } else {
            0
        };
        columns += bindings;
        let mut game = ItemState::new(3, 1, 42);
        game.cars[1].slot = Some(item);
        let mut cars = field();
        if matches!(item, Item::Siren | Item::SirenShield) {
            cars[0] = racer(0, -2.);
        }
        for (i, r) in cars.iter().enumerate() {
            bank.media.poses[i] = r.anchor;
        }
        bank.media.last_sound = None;
        let mut stages = BTreeSet::new();
        let mut event_count = 0;
        let mut sounds = vec![];
        let mut outcomes = vec![];
        let mut path = vec![];
        for tick in 0..=800 {
            if item.ground() && !item.barrier() && tick == 64 {
                cars[0] = racer(0, -2.);
                bank.media.poses[0] = cars[0].anchor;
            }
            let now = tick * 16;
            cars[1].pressed = tick == 0;
            let actions = game.tick(&bank.rules, &cars, now, tick.into(), 0, fixed_destination)?;
            outcomes.extend(game.events.iter().map(|e| e.outcome));
            for a in actions {
                if let Action::Impact(index) = a {
                    assert!(index < game.casts.len(), "{name}");
                }
                event_count += 1;
            }
            for c in &game.casts {
                if let Some(f) = &c.flight {
                    assert!(
                        f.matrix.iter().all(|v| v.is_finite()),
                        "nonfinite flight {name} at {now}"
                    );
                    path.push([f.matrix[12], f.matrix[13], f.matrix[14]]);
                }
            }
            if tick % 3 != 0 {
                continue;
            }
            let view = game.presentation();
            let wire = serde_json::to_vec(&view).unwrap();
            let incoming: ItemView = serde_json::from_slice(&wire).unwrap();
            assert!(incoming.validate(3, tick + 1, 1));
            assert_eq!(incoming, view);
            bank.media.accept_view(incoming.clone(), now);
            sounds.append(&mut bank.media.cues);
            bank.media.accept_view(incoming, now);
            assert!(
                bank.media.cues.is_empty(),
                "repeated snapshot replayed {name} cue"
            );
            for key in bank.media.models.keys().filter(|k| k.starts_with(name)) {
                if let Some((m, _)) = bank.media.placement(key, 0, now) {
                    assert!(m.iter().all(|v| v.is_finite()), "nonfinite transform {key}");
                    stages.insert(key.clone());
                }
            }
            if game.casts.is_empty() {
                break;
            }
        }
        println!("{name} {outcomes:?} actions={event_count} {stages:?} {sounds:?}");
        assert!(outcomes.contains(&Outcome::Cast), "{name} was not cast");
        if !matches!(item, Item::Booster | Item::AnimalBooster) {
            assert!(!stages.is_empty(), "no visible stage for {name}");
        }
        match item {
            Item::Booster | Item::AnimalBooster | Item::Magnet => assert!(event_count > 0),
            Item::Shield
            | Item::Angel
            | Item::SuperShield
            | Item::GoldShield
            | Item::ProtectShield
            | Item::DarkCloud
            | Item::Cloud
            | Item::RainbowCloud
            | Item::Cloud2
            | Item::DarkCloud2 => (),
            _ => assert!(outcomes.contains(&Outcome::Hit), "no impact for {name}"),
        }
        if matches!(item, Item::WaterFly | Item::Rocket | Item::WaterBomb) {
            assert!(path.windows(2).any(|p| p[0] != p[1]));
            assert!(stages.contains(name) && stages.contains(&format!("{name}-hit")));
            if item == Item::WaterBomb {
                assert!(stages.contains("waterBomb-set"));
                assert_eq!(outcomes.iter().filter(|&&x| x == Outcome::Hit).count(), 2);
            } else {
                assert_eq!(sounds.iter().filter(|s| s.ends_with("-warn")).count(), 1);
                assert!(sounds.iter().any(|s| s.contains("-hit")));
            }
        }
        if item.ground() {
            assert!(
                stages.contains(&format!("{name}-set")),
                "{name} missing stationary stage"
            );
        }
        report.push(json!({
            "item":name,
            "inStoryClosure":story_names.contains(name),
            "inIndividualClosure":supported[0].contains(name),
            "inTeamClosure":supported[1].contains(name),
            "authoredModelColumns":bindings,
            "visible":stages,
            "soundsAtSlot0":sounds,
            "actions":event_count,
            "outcomes":outcomes
        }));
    }
    assert_eq!(columns, 297, "unexpected number of authored model bindings");
    if let Some(path) = std::env::var_os("OPENKART_ITEM_REPORT") {
        let summary = json!({
            "levels":levels,"missions":missions,"storyPool":pool,"individualPool":direct[0],"teamPool":direct[1],
            "storyReachable":story_names.len(),"individualReachable":supported[0].len(),"teamReachable":supported[1].len(),
            "authoredModelColumns":columns,"models":models.len(),"soundClips":sounds,"items":report
        });
        std::fs::write(path, serde_json::to_vec_pretty(&summary).unwrap())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn unrestricted_conversions_reach_grid_pickups() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let cars = field();
    for (kart, source, chance, expected) in [
        (773, "waterBomb", 19, Item::InfectedBomb),
        (773, "waterBomb", 20, Item::WaterBomb),
        (773, "banana", 99, Item::WaterMine),
        (1030, "banana", 99, Item::Mine),
    ] {
        let slot = if source == "banana" { 2 } else { 1 };
        let bank = RaceItems::field_for_kart(
            &mut client,
            "village_R01",
            kart,
            3,
            &[cars[slot].pos],
            false,
            Purpose::Grid,
        )?;
        let seed = (0..100_000)
            .find(|&seed| {
                let mut rng = seed;
                bank.rules.draws.choose(&mut rng, &cars, &cars[slot]) == (source, chance)
            })
            .ok_or_else(|| format!("missing {source} roll {chance}"))?;
        let mut game = ItemState::new(3, 1, seed);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[slot].slot, Some(expected));
        assert!(bank.rules.defs.contains_key(expected.name()));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn snowman_shrinks_through_protection_without_spending_it() -> Result<(), String> {
    use openkart_simulation::race_driver::ItemReaction;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut cars = field();
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        cars[0].balloon = Some((100, 1));
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 1592, 1],
            &[cars[1].pos],
            teams,
            Purpose::Grid,
        )?;
        bank.rules.gear[0].pet_rocket = Some(100);
        // This rank draws a water bomb with a successful conversion in both modes.
        let mut launch = ItemState::new(3, 1, 868);
        launch.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(launch.cars[1].slot, Some(Item::Snowman));
        cars[1].pressed = true;
        launch.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
        cars[1].pressed = false;
        let step = launch.casts[0].impact.div_ceil(16);
        let at = step * 16;
        assert_eq!(launch.casts[0].target, 0);
        for protection in [Some(Item::Shield), Some(Item::Angel), None] {
            if protection == Some(Item::Angel) && !teams {
                continue;
            }
            let mut before = launch.clone();
            before.cars[0].slot = protection;
            cars[0].pressed = protection.is_some();
            before.tick(&bank.rules, &cars, 160, 10, 0, fixed_destination)?;
            cars[0].pressed = false;
            let shield = before.cars[0].shield_until;
            assert_eq!(shield > u64::from(step), protection == Some(Item::Shield));
            if let Some(item) = protection {
                assert!(before
                    .casts
                    .iter()
                    .any(|c| c.name == item.name() && c.target == 0 && c.end > at));
            }
            for (active, stunned) in [(true, false), (false, false), (true, true)] {
                cars[0].active = active;
                let eligible = active && !stunned;
                let mut state = before.clone();
                if stunned {
                    state.cars[0].hit_until = 200;
                }
                let mut replay = state.clone();
                let tick = |s: &mut ItemState| {
                    s.tick(&bank.rules, &cars, at, step.into(), 0, fixed_destination)
                };
                let actions = tick(&mut state)?;
                assert_eq!(actions.len(), tick(&mut replay)?.len());
                assert_eq!(state, replay);
                let event = state
                    .events
                    .iter()
                    .rev()
                    .find(|e| e.item == Item::Snowman)
                    .unwrap();
                let expected = if eligible {
                    Outcome::Hit
                } else {
                    Outcome::Miss
                };
                assert_eq!((event.owner, event.target, event.outcome), (1, 0, expected));
                assert!(!state.history.events.iter().any(|e| e.phase == "guard"));
                assert_eq!(state.cars[0].shield_until, shield);
                if eligible {
                    let [Action::Impact(i)] = actions.as_slice() else {
                        panic!("missing shrink")
                    };
                    let c = &state.casts[*i];
                    assert_eq!((c.phase, c.end - at), ("hit", 2000));
                    let effect = bank.motion.command(&c.name, c.phase, at, c.end - at);
                    assert!(matches!(effect, ItemReaction::Shrink { until } if until == c.end));
                } else {
                    assert!(actions.is_empty());
                }
                assert_eq!(state.cars[0].balloon_ready, 0);
                assert_eq!(state.rng, before.rng);
            }
            cars[0].active = true;
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn teams_equipment_and_late_baseline() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let mut cars = field();
    for (p, t) in cars.iter_mut().zip([1, 2, 1]) {
        p.team = Some(t);
    }
    let mut game = ItemState::new(3, 1, 90);
    game.cars[0].slot = Some(Item::Scanning);
    assert!(bank.rules.defs["waterFly"].raised_fly_launch);
    game.cars[1].slot = Some(Item::WaterFly);
    game.cars[2].slot = Some(Item::TigerGhost);
    cars[0].pressed = true;
    cars[2].pressed = true;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[0].pressed = false;
    cars[2].pressed = false;
    game.tick(&bank.rules, &cars, 512, 32, 0, fixed_destination)?;
    let view = game.presentation();
    assert_eq!(view.scanned(0), Some(vec![vec![], vec![4.], vec![]]));
    assert_eq!(view.scanned(2), view.scanned(0));
    assert!(view.scanned(1).is_none());
    assert!(!view.hidden(0, 2) && view.hidden(1, 2));
    assert!(view.validate(3, 33, 1));
    assert!(!view.validate(3, 32, 1));
    let mut wire = serde_json::to_value(&view).unwrap();
    wire["active"][0]["target"] = json!(3);
    let corrupt: ItemView = serde_json::from_value(wire).unwrap();
    assert!(!corrupt.validate(3, 33, 1));
    game.tick(&bank.rules, &cars, 9008, 563, 0, fixed_destination)?;
    assert!(game.presentation().scanned(0).is_none());
    assert!(!game.presentation().hidden(1, 2));

    // A shield used while a rocket is in flight consumes only one hit
    // regardless of the order of the driver and the attacker.
    let shield = bank.rules.defs.get_mut("shield").unwrap();
    shield.use_ms = 100;
    shield.affect_ms = 2000;
    for (attacker, victim) in [(0, 1), (1, 0)] {
        let mut cars = field();
        cars[attacker] = racer(attacker as u8, 0.);
        cars[victim] = racer(victim as u8, 20.);
        cars[attacker].pressed = true;
        let mut game = ItemState::new(3, 1, 1);
        game.cars[attacker].slot = Some(Item::Rocket);
        game.cars[victim].slot = Some(Item::Shield);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[attacker].pressed = false;
        cars[victim].pressed = true;
        game.tick(&bank.rules, &cars, 800, 50, 0, fixed_destination)?;
        cars[victim].pressed = false;
        game.tick(&bank.rules, &cars, 912, 57, 0, fixed_destination)?;
        assert!(game
            .casts
            .iter()
            .any(|c| c.name == "shield" && c.hit && c.end > 1504));
        game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[victim].shield_until, 0);
        let view = serde_json::to_value(game.presentation()).unwrap();
        assert!(view["active"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["item"] != "Shield"));
        assert_eq!(game.cars[victim].hit_until, 0);
        assert!(game.casts.iter().any(|c| c.phase == "guard"));
    }

    // Headgear does not suppress a successful character bonus.
    cars = field();
    cars[1].pressed = true;
    bank.rules.gear[2].lucci_ufo = 100;
    for chance in [0, 100] {
        bank.rules.gear[2].headband = chance;
        let mut game = ItemState::new(3, 1, 17);
        game.cars[1].slot = Some(Item::Ufo);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.casts[0].phase, "bonus");
        assert_eq!(game.awards, 1);
        #[cfg(feature = "desktop")]
        {
            let media = &mut bank.media;
            let key = media
                .models
                .keys()
                .find(|key| media.lucci_amount(key) == Some(10))
                .unwrap()
                .clone();
            let view = game.presentation();
            media.focus = 2;
            for now in [1504, 1810, 2503, 2504] {
                media.accept_view(view.clone(), now);
                let start = media.placement(&key, 0, now).and_then(|(_, t)| t);
                assert_eq!(start, (now < 2504).then_some(1504));
                assert!(media.placement(&key, 1, now).is_none());
            }
            media.spectator = true;
            assert!(media.placement(&key, 0, 1600).is_none());
            media.spectator = false;
            media.focus = 1;
            assert!(media.placement(&key, 0, 1600).is_none());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn aim_release_defense_and_repeated_traps() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let mut cars = field();
    let mut game = ItemState::new(3, 1, 90);
    game.cars[1].slot = Some(Item::Rocket);
    cars[1].pressed = true;
    cars[1].held = true;
    cars[0].active = false;
    cars[2].active = false;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), Some(None));
    cars[0].active = true;
    cars[1].pressed = false;
    game.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), Some(Some(0)));
    assert_eq!(game.cars[1].slot, None);
    assert!(game.casts.is_empty());
    cars[1].held = false;
    game.tick(&bank.rules, &cars, 32, 2, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), None);
    assert_eq!(game.events[0].outcome, Outcome::Cast);
    assert_eq!(
        game.history
            .events
            .iter()
            .map(|c| c.phase.as_str())
            .filter(|s| matches!(*s, "aiming" | "inrange"))
            .collect::<Vec<_>>(),
        ["aiming", "inrange"]
    );
    // A reset or a finish on the impact step must not spend a balloon.
    cars[0].active = false;
    cars[0].balloon = Some((100, 1));
    assert!(game
        .tick(&bank.rules, &cars, 1536, 96, 0, fixed_destination)?
        .is_empty());
    assert_eq!(game.events[0].outcome, Outcome::Miss);
    assert_eq!(game.cars[0].balloon_ready, 0);

    let mut game = ItemState::new(3, 1, 90);
    cars = field();
    for (i, r) in cars.iter().enumerate() {
        bank.media.poses[i] = r.anchor;
    }
    game.cars[1].slot = Some(Item::WaterBomb);
    game.cars[0].slot = Some(Item::Shield);
    cars[0].pressed = true;
    cars[1].pressed = true;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    game.tick(&bank.rules, &cars, 1008, 63, 0, fixed_destination)?;
    assert_eq!(game.cars[0].shield_until, 0);
    assert_eq!(game.cars[0].hit_until, 0);
    assert!(game.cars[2].hit_until > 63);
    bank.media.accept_view(game.presentation(), 1008);
    assert!(bank.media.placement("waterBomb-special", 0, 1008).is_some());
    assert!(bank
        .media
        .cues
        .iter()
        .any(|k| k.contains("guard") || k.contains("special")));

    let mut game = ItemState::new(3, 1, 90);
    for n in 0..4 {
        game.cars[1].slot = Some(Item::Banana);
        cars[1] = racer(1, -5. * n as f64);
        cars[1].pressed = true;
        game.tick(
            &bank.rules,
            &cars,
            n * 640,
            u64::from(n) * 40,
            0,
            fixed_destination,
        )?;
    }
    game.tick(&bank.rules, &cars, 2560, 160, 0, fixed_destination)?;
    bank.media.accept_view(game.presentation(), 2560);
    #[cfg(feature = "desktop")]
    assert!(bank.media.instances("banana-set") >= 4);
    assert!(bank.media.placement("banana-set", 3, 2560).is_some());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn same_step_ids_and_post_pass_destinations() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let bank = bank(&mut client)?;
    let mut cars = field();
    cars[1].pressed = true;
    let mut game = ItemState::new(3, 1, 17);
    game.cars[1].slot = Some(Item::Booster);
    game.tick(&bank.rules, &cars, 160, 10, 0, fixed_destination)?;
    assert_eq!(game.events[0].id, 10 << 32);
    // In the next revision of step 10 car 0 has passed car 2.
    cars[0] = racer(0, 24.);
    cars[2].pressed = true;
    game.cars[1].slot = Some(Item::Barricade);
    game.cars[2].slot = Some(Item::WaterBomb);
    let mut samples = vec![];
    game.tick(&bank.rules, &cars, 168, 10, 0, |index, ahead| {
        samples.push((index, ahead));
        Ok([0., -cars[index].distance - ahead, 0.])
    })?;
    assert_eq!(samples, [(0, 70.), (2, 200.)]);
    assert_eq!(
        game.events.iter().map(|e| e.id).collect::<Vec<_>>(),
        [(10 << 32) + 1, (10 << 32) + 2]
    );
    assert_eq!(game.casts[0].from, [0., 0., 94.]);
    assert_eq!(game.casts[1].from, [0., 0., 222.]);
    for item in [Item::WaterBomb, Item::Barricade] {
        game.cars[1].slot = Some(item);
        assert_eq!(
            game.tick(&bank.rules, &cars, 176, 11, 0, |_, _| Err("missing sample"))
                .unwrap_err(),
            "missing sample"
        );
        assert_eq!(game.cars[1].slot, Some(item));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn double_launch_and_optional_audio_are_deterministic() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    bank.media.focus = 1;
    bank.rules
        .bonuses
        .entry(u16::MAX)
        .or_default()
        .chance
        .insert("useTwoRocket".into(), 100);
    bank.media
        .sounds
        .insert("rocket".into(), "test-launch".into());
    let run = |bank: &RaceItems| -> Result<_, String> {
        let mut cars = field();
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 1, 23);
        game.cars[1].slot = Some(Item::Rocket);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        let ids = [game.events[0].id, game.events[1].id];
        cars[1].pressed = false;
        game.tick(&bank.rules, &cars, 144, 9, 0, fixed_destination)?;
        assert_eq!(
            game.history
                .events
                .iter()
                .filter(|c| c.phase == "use")
                .count(),
            1
        );
        let first = serde_json::to_value(game.presentation()).unwrap();
        assert_eq!(first["active"].as_array().unwrap().len(), 1);
        game.tick(&bank.rules, &cars, 160, 10, 0, fixed_destination)?;
        let view = game.presentation();
        let live = serde_json::to_value(&view).unwrap();
        for (i, at) in [0, 150].into_iter().enumerate() {
            assert_eq!(live["active"][i]["cast"], ids[i]);
            assert_eq!(live["active"][i]["at"], at);
        }
        assert_eq!(
            game.history
                .events
                .iter()
                .filter(|c| c.phase == "use")
                .map(|c| (c.cast, c.time))
                .collect::<Vec<_>>(),
            [(Some(ids[0]), 0), (Some(ids[1]), 150)]
        );
        game.tick(&bank.rules, &cars, 704, 44, 0, fixed_destination)?;
        assert!(game.history.events.iter().any(|c| c.phase == "warn"));
        Ok((view, game.presentation(), game.checksum(45)?))
    };
    let fingerprint = rules_fingerprint(&bank.rules, &bank.motion)?;
    let original = run(&bank)?;
    for _ in 0..2 {
        bank.media.accept_view(original.0.clone(), 160);
    }
    assert_eq!(bank.media.released[1], 2);
    assert_eq!(bank.media.cues.iter().filter(|k| *k == "rocket").count(), 2);
    bank.media.sounds.clear();
    assert_eq!(rules_fingerprint(&bank.rules, &bank.motion)?, fingerprint);
    assert_eq!(run(&bank)?, original);
    Ok(())
}

fn test_rules(item: Item) -> ItemRules {
    ItemRules {
        mode: Default::default(),
        siren_resistance: true,
        cubes: vec![],
        cube_ms: 0,
        radius: 1.,
        balloon: None,
        balloon_lives: [1000, 1000],
        defs: BTreeMap::from([(
            item.name().into(),
            Definition {
                use_ms: 1500,
                affect_ms: 1500,
                small_ms: Some(1000),
                radius: 2.,
                duration: BTreeMap::from([("set", 30000), ("countdown", 500), ("sub", 3000)]),
                ..Default::default()
            },
        )]),
        bonuses: Default::default(),
        karts: vec![0; 3],
        gear: vec![Default::default(); 3],
        draws: Draws::list(&[]),
    }
}

#[test]
fn fly_launch_changes_height_without_shortening_the_approach() -> Result<(), String> {
    for raised in [false, true] {
        let mut rules = test_rules(Item::WaterFly);
        rules.defs.get_mut("waterFly").unwrap().raised_fly_launch = raised;
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 90);
        game.cars[1].slot = Some(Item::WaterFly);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        let flight = game.casts[0].flight.as_ref().unwrap();
        let initial = if raised { 1.1808 } else { 0. };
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

mod slot_timing {
    use super::*;

    struct Course;
    impl game::ItemCourse for Course {
        fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
            unreachable!()
        }
        fn traps(
            &mut self,
            _: usize,
            _: &Racer,
            _: Item,
        ) -> Result<Option<Vec<game::TrapSite>>, &'static str> {
            unreachable!()
        }
    }

    fn tick(
        grid: bool,
        game: &mut ItemState,
        rules: &ItemRules,
        cars: &[Racer],
        now: u32,
    ) -> Result<(), String> {
        let step = u64::from(now / 16);
        if grid {
            game.tick_on_course(rules, cars, now, step, 0, &mut Course)?;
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
        tick(true, &mut game.clone(), &rules, &cars, 499)?;
        for (now, expected) in [(499, None), (500, Some(Some(0)))] {
            let mut attempt = game.clone();
            tick(true, &mut attempt, &rules, &cars, now)?;
            assert_eq!(attempt.presentation().aim(1), expected);
        }
        Ok(())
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
            assert!(matches!(view.aims[1], game::Aim::Tracking(0, _)));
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
fn simultaneous_bomb_blasts_share_a_sample_but_not_a_sound_event() {
    let mut media = ItemMedia::default();
    let mut view = ItemView::default();
    // These two variants share a sound bank. Merge duplicate roles within
    // one blast, even when both blasts reach the listener at the same time.
    for (serial, item) in [(1, Item::InfectedBomb), (2, Item::PumpkinBomb)] {
        for role in ["", ":owner"] {
            media
                .sounds
                .insert(format!("{}-set{role}", item.name()), "set.ogg".into());
        }
        view.cues.push(game::PhaseEvent {
            serial,
            item: Some(item),
            phase: "set".into(),
            owner: 0,
            target: 0,
            time: 0,
            cast: Some(serial),
            cloud_ms: None,
            anchor: Some([0.; 3]),
        });
    }
    media.accept_view(view.clone(), 250);
    media.accept_view(view, 250);
    assert_eq!(media.cues, ["infectedBomb-set", "pumpkinBomb-set"]);
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn prison_bomb_checks_water_angel_per_receiver_after_shields() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (teams, seed) in [(false, 698), (true, 671)] {
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![64, 341, 1],
            &[[0.; 3]],
            teams,
            Purpose::Story,
        )?;
        let mut cars = field();
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(1);
        }
        let mut game = ItemState::new(3, 1, seed);
        for step in 0..64 {
            cars[1].pressed = step == 1;
            if cars[1].pressed {
                assert_eq!(game.cars[1].slot, Some(Item::PrisonBomb));
            }
            game.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
        }
        for shield in [false, true] {
            let mut state = game.clone();
            if shield {
                state.cars[0].shield_until = 200;
            }
            let mut replay = state.clone();
            let tick =
                |s: &mut ItemState| s.tick(&bank.rules, &cars, 1024, 64, 0, fixed_destination);
            let actions = tick(&mut state)?;
            assert_eq!(actions.len(), tick(&mut replay)?.len());
            assert_eq!(state, replay);
            // Two impact draws per unprotected receiver, without the
            // ordinary water bomb resistance roll.
            let draws = if shield { 2 } else { 4 };
            let expected = (0..draws).fold(game.rng, |seed, _| {
                seed.wrapping_mul(1664525).wrapping_add(1013904223)
            });
            assert_eq!(state.rng, expected);
            assert_eq!(actions.len(), if shield { 1 } else { 2 });
            let mut media = ItemMedia {
                focus: 0,
                sounds: bank.media.sounds.clone(),
                ..Default::default()
            };
            media.accept_view(state.presentation(), state.now);
            media.accept_view(replay.presentation(), state.now);
            let key = "prisonBomb-escape:target";
            assert!(media.sounds[key].ends_with("/trapped.ogg"));
            assert_eq!(
                media.cues.iter().filter(|k| *k == key).count(),
                usize::from(!shield)
            );
            let phase = if shield { "special" } else { "escape" };
            let contact = state.casts.iter().find(|c| c.target == 0).unwrap();
            assert_eq!(contact.phase, phase);
            if !shield {
                assert!(matches!(
                    bank.motion
                        .command(&contact.name, phase, state.now, contact.end - state.now),
                    openkart_simulation::race_driver::ItemReaction::Hit {
                        escape: None,
                        life_ms: 600,
                        ..
                    }
                ));
            }
            assert!(state
                .casts
                .iter()
                .any(|c| c.target == 2 && c.phase == "hit"));
            assert_eq!(state.cars[0].shield_until, 0);
            assert_eq!(state.cars[0].hit_until == 0, shield);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn paired_bomb_blasts_survive_display_gaps() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let boxes = [[0.; 3], [0., 0., 8.]];
    for (teams, water, fly) in [(false, 698, 1217), (true, 671, 1053)] {
        // The two boxes give the same item. A receiver can convert incoming
        // flies to self-cast timers, or carry the fly's own payload.
        for (karts, seed, pickup, bomb, first, sender) in [
            ([1, 1], water, WaterBomb, WaterBomb, 64, 1),
            ([1, 1173], fly, WaterbombFly, WaterbombFly, 220, 1),
            ([1173, 1], fly, WaterbombFly, WaterbombFly, 220, 0),
            ([1174, 1], fly, WaterFly, TimeBomb, 314, 1),
            (
                [1424, 1149],
                fly,
                InfectedWaterFly,
                TimeInfectedBomb,
                314,
                1,
            ),
            ([1627, 1089], fly, SnowWaterFly, TimeSnowBomb, 314, 1),
            ([1, 1], 1900, TimeBomb, TimeBomb, 189, 1),
        ] {
            if pickup == TimeBomb && !teams {
                continue;
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![karts[0], karts[1], 1],
                &boxes,
                teams,
                Purpose::Story,
            )?;
            let mut state = ItemState::new(3, boxes.len(), seed);
            let receiver = 1 - sender;
            let mut cars = [racer(0, 0.), racer(1, 0.), racer(2, -15.)];
            cars[receiver] = racer(receiver as u8, 20.);
            if teams {
                cars[receiver].team = Some(1);
                cars[sender].team = Some(2);
                cars[2].team = Some(2);
            }
            let tick = |s: &mut ItemState, cars: &[Racer], step: u32| {
                s.tick(
                    &bank.rules,
                    cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )
            };
            for step in 0..first {
                if step == 5 {
                    let team = cars[sender].team;
                    cars[sender] = racer(sender as u8, 8.);
                    cars[sender].team = team;
                }
                cars[sender].pressed = matches!(step, 1 | 6);
                if cars[sender].pressed {
                    assert_eq!(state.cars[sender].slot, Some(pickup));
                }
                tick(&mut state, &cars, step)?;
            }
            let mut replay = state.clone();
            let mut views = vec![state.presentation()];
            for step in first..=first + 5 {
                tick(&mut state, &cars, step)?;
                tick(&mut replay, &cars, step)?;
                assert_eq!(state, replay);
                let view = state.presentation();
                assert!(view.validate(3, step + 1, boxes.len()));
                views.push(view);
            }
            let last = views.last().unwrap();
            let times = last
                .cues
                .iter()
                .filter(|c| c.item == Some(bomb) && c.phase == "set")
                .map(|c| c.time)
                .collect::<Vec<_>>();
            assert_eq!(times, [first * 16, (first + 5) * 16]);
            let (key, listener) = if bomb == WaterbombFly {
                assert!(!bank.media.sounds.contains_key("waterbombFly-set"));
                ("waterbombFly-set:target".to_owned(), receiver)
            } else {
                (
                    format!("{}-set", bomb.name()),
                    if pickup == bomb { sender } else { receiver },
                )
            };
            assert!(bank.media.sounds[&key].ends_with("/set.ogg"));
            for focus in 0..3 {
                let fresh = || ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                for (skip, drain) in [(false, true), (false, false), (true, true)] {
                    let mut media = fresh();
                    let mut cues = vec![];
                    for view in &views {
                        if skip && view.now != views[0].now && view.now != last.now {
                            continue;
                        }
                        media.accept_view(view.clone(), view.now);
                        if drain {
                            cues.append(&mut media.cues);
                        }
                    }
                    cues.append(&mut media.cues);
                    let count = cues.iter().filter(|k| **k == key).count();
                    assert_eq!(
                        count,
                        if focus == listener { 2 } else { 0 },
                        "{teams} {pickup:?} {focus} {skip} {drain}"
                    );
                    for view in &views {
                        media.accept_view(view.clone(), view.now);
                    }
                    assert!(media.cues.is_empty());
                    assert_eq!(media.released, [0; 8]);
                }
                for (age, expected) in [(170, 2), (171, 1), (250, 1), (251, 0)] {
                    let mut media = fresh();
                    media.accept_view(last.clone(), last.now + age);
                    assert_eq!(
                        media.cues.iter().filter(|k| **k == key).count(),
                        if focus == listener { expected } else { 0 }
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn fly_payloads_deduplicate_roles_per_timer_even_in_one_tick() -> Result<(), String> {
    let item = Item::WaterbombFly;
    let rules = test_rules(item);
    let mut cars = field();
    // Two independent carriers can reach the same kart on the same tick.
    cars[2] = racer(2, 0.);
    let mut state = ItemState::new(3, 0, 42);
    for i in [1, 2] {
        cars[i].pressed = true;
        state.cars[i].slot = Some(item);
    }
    state.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    for car in &mut cars {
        car.pressed = false;
    }
    state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    let view = state.presentation();
    assert_eq!(
        view.cues
            .iter()
            .map(|c| (c.phase.as_str(), c.target, c.time))
            .collect::<Vec<_>>(),
        [("countdown", 0, 1504); 2]
    );
    let mut media = ItemMedia::default();
    // The same clip on two roles must still play just once per event.
    for key in ["waterbombFly-countdown", "waterbombFly-countdown:target"] {
        media.sounds.insert(key.into(), "timer.ogg".into());
    }
    media.accept_view(view.clone(), view.now + 250);
    assert_eq!(media.cues.len(), 2);
    assert_eq!(media.released, [0; 8]);
    media.cues.clear();
    media.accept_view(view.clone(), view.now + 250);
    assert!(media.cues.is_empty());
    media.last_sound = None;
    media.accept_view(view.clone(), view.now + 251);
    assert!(media.cues.is_empty());
    Ok(())
}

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

fn check_balloon(rules: &ItemRules, item: Item, life: u32) -> Result<(), String> {
    let mut game = ItemState::new(3, rules.cubes.len(), 42);
    let mut cars = field();
    cars[2] = racer(2, 19.);
    cars[0].balloon = Some((100, 1));
    cars[2].balloon = Some((100, 1));
    game.cars[1].slot = Some(item);
    cars[1].pressed = true;
    game.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    let j = game.casts[0].target;
    let actions = game.tick(rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert!(
        matches!(actions.as_slice(), [Action::Balloon(i, true), Action::Impact(0)] if *i == j),
        "{item:?} {actions:?}"
    );
    assert_eq!(game.casts[0].phase, "small");
    assert_eq!(game.casts[0].end, 1504 + life);
    assert_eq!(game.cars[j].pop_until, 94 + game::steps(1000));
    assert_eq!(game.cars[j].balloon_ready, 94 + game::steps(2000));
    for step in 95..=270 {
        let now = step * 16;
        game.release_finished(now);
        assert!(game
            .tick(rules, &cars, now, step.into(), 0, fixed_destination)?
            .is_empty());
        assert!(game.casts.iter().all(|c| c.phase == "small"));
    }
    assert!(game.casts.is_empty());
    Ok(())
}

#[test]
fn rocket_balloon_replaces_countdown_and_emp() -> Result<(), String> {
    for item in [Item::CokeRocket, Item::LockdownRocket] {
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
                if item == Item::LockdownRocket {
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
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_balloon_and_mode_rewards() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut c = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut c)?;
    let shield = &bank.media.models["waterBomb-escape"];
    assert_eq!(shield, &bank.media.models["waterFly-escape"]);
    assert_eq!(shield, &bank.media.models["waterMine-escape"]);
    let graph = openkart_resources::parse_track(&c.find_exact(shield)?.unwrap().bytes)?;
    let shell = graph
        .object_ids()
        .into_iter()
        .filter_map(|id| graph.track_node_view(id))
        .find(|node| node.name() == "Box01")
        .unwrap()
        .children()
        .nth(1)
        .unwrap();
    assert_eq!(graph.track_node_view(shell).unwrap().class(), "ReToonRigid");
    for item in [
        Item::Rocket,
        Item::GuideRocket,
        Item::CokeRocket,
        Item::CokeRocketWorldCup,
        Item::LockdownRocket,
        Item::BlockRocket,
        Item::RandomRocket,
    ] {
        let life = if item == Item::BlockRocket { 200 } else { 1000 };
        assert_eq!(bank.rules.defs[item.name()].small_ms, Some(life));
        check_balloon(&bank.rules, item, life)?;
    }
    let lockdown = &bank.rules.defs["lockdownRocket"];
    assert_eq!(lockdown.life("rocketSpecial"), 2000);
    assert_eq!(lockdown.life("empSpecial"), 2000);
    let mut docs = vec![];
    for suffix in ["", "@cn"] {
        let file = c
            .find_exact(&format!("item/slot/firing2Gain{suffix}.bml"))?
            .unwrap();
        docs.push(("firing", read_pack_document(&file.bytes)?));
    }
    let expected = [(898, 33), (899, 33), (1450, 100), (1467, 45), (1496, 60)];
    for _ in 0..2 {
        for mode in ["ItemIndi", "ItemTeam", "FlagTeam", "FlagIndi"] {
            let mut bonuses = BTreeMap::new();
            gains(&docs, mode, &mut bonuses)?;
            let enabled = !mode.starts_with("Flag");
            for (id, p) in expected {
                assert_eq!(
                    bonuses[&id].firing.get("magnet").cloned(),
                    enabled.then(|| ("siren".into(), p))
                );
            }
            bank.rules.bonuses = bonuses;
            bank.rules.karts[1] = 1450;
            let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
            game.cars[1].slot = Some(Item::Magnet);
            let mut cars = field();
            cars[1].pressed = true;
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(game.cars[1].slot, enabled.then_some(Item::Siren));
        }
        for (_, doc) in &mut docs {
            doc["children"].as_array_mut().unwrap().reverse();
        }
    }
    Ok(())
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
fn talisman_releases_hit_then_slot_on_independent_clocks() -> Result<(), String> {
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
    tick(&mut game, &cars, 2656)?;
    assert_eq!((game.casts[0].phase, game.casts[0].end), ("post", 3156));
    assert!(game.presentation().slots[2].1[0]);
    tick(&mut game, &cars, 3168)?;
    assert!(game.casts.is_empty() && !game.presentation().slots[2].1[0]);
    tick(&mut timeout, &cars, 5504)?;
    assert_eq!(timeout.casts[0].phase, "post");
    assert!(timeout.presentation().slots[2].1[0]);
    tick(&mut timeout, &cars, 6016)?;
    assert!(timeout.casts.is_empty() && !timeout.presentation().slots[2].1[0]);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn double_lockdown_timers_survive_display_gaps() -> Result<(), String> {
    use openkart_simulation::race_driver::ItemReaction;
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (teams, seed) in [(false, 98), (true, 398)] {
        let boxes = [[0.; 3], [0., 0., 8.]];
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 843, 1],
            &boxes,
            teams,
            Purpose::Story,
        )?;
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, -15.)];
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        // Two pickups transform into shots at the same driver, 80 ms apart.
        let mut state = ItemState::new(3, boxes.len(), seed);
        for step in 0..=94 {
            if step == 5 {
                let team = cars[1].team;
                cars[1] = racer(1, 8.);
                cars[1].team = team;
            }
            cars[1].pressed = step == 1 || step == 6;
            if cars[1].pressed {
                assert_eq!(state.cars[1].slot, Some(Item::LockdownRocket));
            }
            state.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
        }
        // Move a third driver into both pulses after the shots have locked.
        // In team mode this driver is on the launcher's team.
        cars[2] = racer(2, 25.);
        cars[2].team = cars[1].team;
        let saved = state.clone();
        let mut views = vec![];
        let mut impacts = vec![];
        for step in 95..=132 {
            let actions = state.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
            for action in actions {
                if let Action::Impact(i) = action {
                    let c = &state.casts[i];
                    impacts.push((step, c.target, c.phase));
                    if c.phase == "sub" {
                        assert!(matches!(
                            bank.motion.command(&c.name, c.phase, state.now, c.end - state.now),
                            ItemReaction::LockdownDrag(Some(end)) if end == state.now + 3000
                        ));
                    }
                }
            }
            views.push(state.presentation());
        }
        assert_eq!(impacts, [(127, 0, "hit"), (127, 2, "sub"), (132, 2, "sub")]);
        let timers: Vec<_> = views[5]
            .active
            .iter()
            .filter(|c| c.item == Item::LockdownRocket && c.phase == "countdown")
            .map(|c| (c.cast, c.target, c.at))
            .collect();
        assert_eq!(timers.len(), 2);
        assert_ne!(timers[0].0, timers[1].0);
        assert_eq!((timers[0].1, timers[1].1), (0, 0));
        assert_eq!(timers[1].2 - timers[0].2, 80);
        let last = views.last().unwrap();
        let shield = "lockdownRocket-empIgnore";
        let media = &mut bank.media;
        media.poses = cars.iter().map(|car| car.anchor).collect();
        media.accept_view(last.clone(), last.now);
        assert_eq!(media.models[shield], media.models["lockdownRocket-guard"]);
        assert_eq!(
            media.sounds["lockdownRocket-empIgnore:target"],
            "sound_/fx/item/lockdownRocket/shield.ogg"
        );
        assert_eq!(
            media.sounds["lockdownRocket-sub:target"],
            "sound_/fx/item/lockdownRocket/shock.ogg"
        );
        for (i, at) in [2032, 2112].into_iter().enumerate() {
            assert_eq!(
                media.placement(shield, i, last.now),
                Some((place_world_matrix(cars[1].anchor), Some(at)))
            );
        }

        let mut replay = saved;
        for (step, view) in (95..=132).zip(&views) {
            replay.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
            assert_eq!(&replay.presentation(), view);
        }
        assert_eq!(state, replay);
        for (focus, expected) in [(0, [2, 2, 0, 0]), (1, [2, 2, 0, 2]), (2, [0, 0, 2, 0])] {
            // Compare drained, accumulated and skipped display frames.
            for (skip, drain) in [(false, true), (false, false), (true, true)] {
                let mut media = ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                let mut cues = vec![];
                for (step, view) in (95..=132).zip(&views) {
                    if skip && !matches!(step, 100 | 132) {
                        continue;
                    }
                    media.accept_view(view.clone(), view.now);
                    if drain {
                        cues.append(&mut media.cues);
                    }
                }
                cues.append(&mut media.cues);
                let counts = [
                    "lockdownRocket-countdown",
                    "lockdownRocket-set",
                    "lockdownRocket-sub:target",
                    "lockdownRocket-empIgnore:target",
                ]
                .map(|key| cues.iter().filter(|k| *k == key).count());
                assert_eq!(counts, expected, "{teams} {focus} {skip} {drain}");
                for view in &views {
                    media.accept_view(view.clone(), view.now);
                }
                assert!(media.cues.is_empty());
                assert_eq!(media.released, [0; 8]);
            }
        }
    }
    Ok(())
}

#[test]
fn lockdown_shields_merge_roles_only_within_one_contact() {
    let mut view = ItemView::default();
    let mut media = ItemMedia::default();
    // Different launchers, one listener. Even a non-launcher can receive
    // empIgnore. Duplicate role bindings should still yield one key per cue.
    for (i, phase) in ["empShield", "empIgnore", "guard"].into_iter().enumerate() {
        for role in ["", ":target"] {
            media
                .sounds
                .insert(format!("lockdownRocket-{phase}{role}"), "shield.ogg".into());
        }
        view.cues.push(game::PhaseEvent {
            serial: i as u64 + 1,
            item: Some(Item::LockdownRocket),
            phase: phase.into(),
            owner: i + 1,
            target: 0,
            time: 0,
            cast: None,
            cloud_ms: None,
            anchor: None,
        });
    }
    media.accept_view(view.clone(), 250);
    media.accept_view(view.clone(), 250);
    assert_eq!(
        media.cues,
        [
            "lockdownRocket-empShield",
            "lockdownRocket-empIgnore",
            "lockdownRocket-guard"
        ]
    );
    media.cues.clear();
    media.last_sound = None;
    media.accept_view(view, 251);
    assert!(media.cues.is_empty());
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn lockdown_crossfire_keeps_both_shield_contacts() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let boxes = [[-3., 0., 0.], [3., 0., 0.], [-3., 0., 8.], [3., 0., 8.]];
    let path = "sound_/fx/item/lockdownRocket/shield.ogg";
    let own = "lockdownRocket-empIgnore:target";
    let other = "lockdownRocket-empShield:target";
    for (teams, seed) in [(false, 239), (true, 404)] {
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 843, 843],
            &boxes,
            teams,
            Purpose::Story,
        )?;
        for key in [own, other, "lockdownRocket-guard:target"] {
            assert_eq!(bank.media.sounds[key], path);
        }
        let at = |slot, pos: [f64; 3]| {
            let mut car = racer(slot, pos[2]);
            car.pos = pos;
            car.anchor = kart_pose(pos, [1., 0., 0.], [0., 0., 1.], [0., 1., 0.]);
            car.team = teams.then_some(if slot == 0 { 1 } else { 2 });
            car
        };
        for fire in [[1, 1], [1, 6], [6, 1]] {
            let first = if fire[0] <= fire[1] { 1 } else { 2 };
            let last = if fire[0] == fire[1] { 127 } else { 132 };
            let pickup = last - 31;
            let mut cars = [at(0, [0., 0., 20.]), at(1, boxes[0]), at(2, boxes[1])];
            let mut state = ItemState::new(3, boxes.len(), seed);
            let tick = |s: &mut ItemState, cars: &[Racer], step: u32| {
                s.tick(
                    &bank.rules,
                    cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )
            };
            // Each launcher picks up a second box and shields after both locks.
            for step in 0..=126 {
                for i in 1..=2 {
                    if step == pickup {
                        cars[i] = at(i as u8, boxes[i + 1]);
                    }
                    cars[i].pressed = step == fire[i - 1] || step == pickup + 1;
                    if cars[i].pressed {
                        let item = if step == pickup + 1 {
                            Item::Shield
                        } else {
                            Item::LockdownRocket
                        };
                        assert_eq!(state.cars[i].slot, Some(item));
                    }
                }
                tick(&mut state, &cars, step)?;
            }
            assert!(state.cars[1..].iter().all(|c| c.shield_until > 126));
            let mut replay = state.clone();
            let mut views = vec![state.presentation()];
            for step in 127..=last {
                tick(&mut state, &cars, step)?;
                tick(&mut replay, &cars, step)?;
                assert_eq!(state, replay);
                let view: ItemView =
                    serde_json::from_slice(&serde_json::to_vec(&state.presentation()).unwrap())
                        .unwrap();
                assert!(view.validate(3, step + 1, boxes.len()));
                // Only the other driver's pulse consumes a shield.
                assert_eq!(state.cars[first].shield_until == 0, step == last);
                assert_eq!(state.cars[3 - first].shield_until, 0);
                views.push(view);
            }
            for focus in 0..3 {
                let fresh = || ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                let expected = match focus {
                    0 => vec![],
                    i if i == first => vec![own, other],
                    _ => vec![other, own],
                };
                for (skip, drain) in [(false, true), (false, false), (true, true)] {
                    let mut media = fresh();
                    let mut cues = vec![];
                    for view in &views {
                        if skip && view.now != views[0].now && view.now != last * 16 {
                            continue;
                        }
                        media.accept_view(view.clone(), view.now);
                        if drain {
                            cues.append(&mut media.cues);
                        }
                    }
                    cues.append(&mut media.cues);
                    cues.retain(|k| media.sounds[k] == path);
                    assert_eq!(cues, expected, "{teams} {fire:?} {focus} {skip} {drain}");
                    for view in &views {
                        media.accept_view(view.clone(), view.now);
                    }
                    assert!(media.cues.is_empty());
                    assert_eq!(media.released, [0; 8]);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn lockdown_launcher_feedback_precedes_defenses_and_latches_on_entry() -> Result<(), String> {
    let item = Item::LockdownRocket;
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
        cars[1] = racer(1, 17.);
        // The launcher is outside. The primary is hit and the other driver
        // spends a shield, despite all three having ordinary rocket pets.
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
        cars[1] = racer(1, 18.);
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
        assert_eq!(
            (event.owner, event.target, event.cast, event.outcome),
            (1, 1, Some(id), Outcome::Blocked)
        );
        assert!(state
            .casts
            .iter()
            .any(|c| c.target == 1 && c.phase == "empIgnore" && c.end == 3048));
        for (step, distance) in [(129, 17.), (130, 19.)] {
            cars[1] = racer(1, distance);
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
    let mut rules = test_rules(Item::LockdownRocket);
    rules
        .defs
        .get_mut("lockdownRocket")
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
        game.cars[1].slot = Some(Item::LockdownRocket);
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
    let rules = test_rules(Item::LockdownRocket);
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(Item::LockdownRocket);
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
fn goggles_only_shorten_the_wearers_ordinary_cloud_screen() -> Result<(), String> {
    use game::{Goggles, ItemMode::*};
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
fn siren_shield_uses_body_contacts_across_launch() -> Result<(), String> {
    use openkart_rules::race_items::{ItemCourse, TrapSite};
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
#[ignore = "requires P2626 and P3563"]
fn magnet_rewards_can_strike_during_launch() -> Result<(), String> {
    for version in [2626, 3563] {
        let path =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing package")?;
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        for team in [false, true] {
            for (kart, reward) in [(856, Item::SirenShield), (1008, Item::Siren)] {
                for receiver in [1, 1457] {
                    if receiver == 1457 && version != 3563 {
                        continue;
                    }
                    let mut cars = field();
                    if team {
                        cars[0].team = Some(1);
                        cars[1].team = Some(2);
                        cars[2].team = Some(2);
                    }
                    let mut bank = RaceItems::field_for_grid(
                        &mut client,
                        "village_R01",
                        vec![receiver, kart, 1],
                        &[cars[1].pos],
                        team,
                        Purpose::Grid,
                    )?;
                    if receiver == 1 && kart == 856 {
                        let original = rules_fingerprint(&bank.rules, &bank.motion)?;
                        bank.rules.siren_resistance = !bank.rules.siren_resistance;
                        assert_ne!(original, rules_fingerprint(&bank.rules, &bank.motion)?);
                        bank.rules.siren_resistance = !bank.rules.siren_resistance;
                    }
                    let rules = &bank.rules;
                    let seed = (1..10000)
                        .find(|&seed| {
                            let mut rng = seed;
                            rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "magnet"
                        })
                        .ok_or("missing magnet draw")?;
                    let mut earned = ItemState::new(3, 1, seed);
                    earned.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
                    assert_eq!(earned.cars[1].slot, Some(Item::Magnet));
                    cars[1].pressed = true;
                    earned.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                    assert_eq!(earned.cars[1].slot, Some(reward));
                    cars[1].pressed = false;
                    cars[1].pos[2] = -10.;
                    let end = 1 + rules.defs["magnet"].use_ms.div_ceil(16);
                    earned.tick(rules, &cars, end * 16, end.into(), 0, fixed_destination)?;
                    let step = end + 1;
                    cars[1].pressed = true;
                    earned.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                    cars[1].pressed = false;
                    assert!(earned.cars[1].slot.is_none());
                    assert_eq!(
                        earned.cars[1].shield_expiry() > u64::from(step),
                        reward == Item::SirenShield
                    );
                    // A brief encounter during launch or after the shield transition.
                    for (guard, contact) in [(false, 1), (true, 1), (false, 14)] {
                        let mut run = earned.clone();
                        if guard {
                            run.cars[0].shield_until = u64::from(step) + 30;
                        }
                        let mut replay = run.clone();
                        for game in [&mut run, &mut replay] {
                            for offset in 1..=15 {
                                let t = step + offset;
                                cars[0].pos[2] = if offset == contact { -9. } else { 20. };
                                game.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
                                if offset == contact {
                                    let outcome = if guard || receiver == 1457 {
                                        Outcome::Blocked
                                    } else {
                                        Outcome::Hit
                                    };
                                    assert_eq!(
                                        game.events
                                            .iter()
                                            .map(|e| (e.owner, e.target, e.item, e.outcome))
                                            .collect::<Vec<_>>(),
                                        [(1, 0, reward, outcome)]
                                    );
                                    assert_eq!(game.cars[0].hit_until > 0, outcome == Outcome::Hit);
                                } else {
                                    assert!(game.events.is_empty());
                                }
                            }
                            let expected = if guard || version == 2626 {
                                earned.rng
                            } else {
                                earned.rng.wrapping_mul(1664525).wrapping_add(1013904223)
                            };
                            assert_eq!(game.rng, expected);
                            assert_eq!(game.cars[0].shield_until > 0, guard);
                            assert_eq!(game.awards, earned.awards);
                        }
                        assert_eq!(run, replay);
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn siren_checks_the_receiver_after_existing_defenses() -> Result<(), String> {
    use game::ItemMode::*;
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
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_goggles_and_kart_contact_columns() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let bonuses = &bank.rules.bonuses;
    for (key, count) in [
        ("siren", 2),
        ("mine", 32),
        ("eatMine", 4),
        ("eatForceZone", 2),
        ("forceZone", 2),
        ("mineWithKindOfEgg", 2),
        ("mineWithEggMine", 8),
    ] {
        assert_eq!(
            bonuses
                .values()
                .filter(|b| b.chance.contains_key(key))
                .count(),
            count,
            "{key}"
        );
    }
    for id in [1457, 1482] {
        assert!(bonuses[&id].applies("siren", 99));
    }
    let cup = &bonuses[&1457];
    for id in [153, 154] {
        assert!(bonuses[&id].applies("eatForceZone", 99));
        assert!(bonuses[&id].applies("forceZone", 99));
    }
    assert!(cup.applies("banana", 99));
    assert_eq!(cup.fired["banana"], ("guideRocket".into(), 100));
    assert_eq!(bonuses[&62].chance["mine"], 70);
    assert!(bonuses[&610].applies("mineWithEggMine", 99));
    assert!(!bonuses[&610].applies("mine", 0));
    for key in ["mine", "eatMine", "mineWithEggMine", "mineWithKindOfEgg"] {
        assert!(bonuses[&799].applies(key, 99));
    }
    let mut gear = RiderTable::default();
    for local in [false, true] {
        gear.merge(&crate::host::race_equipment::item_table(&mut client, local)?.unwrap());
    }
    for name in ["cloud", "darkCloud", "rainbowCloud", "cloud2"] {
        bank.load_items(&mut client, vec![name.into()])?;
        assert!(model_columns(&mut client, &bank, name)? > 0);
    }
    for (kart, id, alpha, time) in [
        (19, 0, None, None),
        (61, 0, Some(0.7), None),
        (182, 3, Some(0.7), Some(0.7)),
        (61, 115, Some(0.5), Some(0.7)),
        (19, 3, Some(0.85), Some(0.7)),
        (19, 251, Some(0.7), Some(0.35)),
        (19, 252, Some(0.7), Some(0.35)),
    ] {
        let actor = json!({"attributes":[{"name":"goggleId","value":id.to_string()}]});
        let outfit = gear.opponent(&actor);
        assert_eq!(outfit.goggles.map(|g| g.cloud_time), time);
        bank.rules.karts[0] = kart;
        bank.equip(
            Rider {
                character: Some(1),
                gear: outfit,
                ..Default::default()
            },
            3,
        )?;
        assert_eq!(bank.rules.gear[2], outfit);
        for key in ["cloud", "cloud-set", "cloud-disappear"] {
            assert_eq!(bank.media.texture_alpha(key), alpha, "{key} {kart} {id}");
        }
        for key in ["darkCloud-set", "rainbowCloud-set", "cloud2-set"] {
            assert_eq!(bank.media.texture_alpha(key), None);
        }
    }
    bank.media.spectator = true;
    assert_eq!(bank.media.texture_alpha("cloud-set"), Some(0.5));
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
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_reward_sources_keep_normal_grid_pickups() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let table = crate::host::race_equipment::item_table(&mut client, true)?
        .ok_or("missing local equipment table")?;
    // A raw reward field alone does not establish a payout or a roll.
    let mut karts = BTreeSet::new();
    for row in rows(&table, "kart").filter(|r| attr(r, "lucciItemCube").is_some()) {
        assert_eq!(number(row, "lucciItemCube"), Some(10));
        karts.insert(
            required(row, "id")?
                .parse::<u16>()
                .map_err(|e| e.to_string())?,
        );
    }
    assert_eq!(karts, BTreeSet::from([273, 430, 784, 983, 1128, 1230]));
    let cars = field();
    for kart in karts {
        let bank = RaceItems::field_for_kart(
            &mut client,
            "village_R01",
            kart,
            3,
            &[cars[1].pos],
            false,
            Purpose::Grid,
        )?;
        let mut game = ItemState::new(3, 1, 90);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        let [event] = game.events.as_slice() else {
            return Err(format!("expected one grid pickup for kart {kart}"));
        };
        assert_eq!(event.outcome, Outcome::Pickup(0));
        assert_eq!(game.cars[1].slot, Some(event.item));
        let rng = game.rng;
        game.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
        assert!(game.events.is_empty(), "{kart}");
        assert_eq!(game.rng, rng);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_reward_sources_reference_existing_coin_placements() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for id in [
        "village_B01",
        "village_B02",
        "village_B03",
        "village_B04",
        "ice_B01",
        "forest_B01",
    ] {
        let read = client.read_track(id)?;
        let graph = openkart_resources::parse_track(&read.bytes)?;
        assert!(
            openkart_resources::track_admission::story_cubes(&graph)?.is_empty(),
            "{id}"
        );
        let coins =
            openkart_resources::track_summary::run(&graph, "coinPositions", None, false, true)?;
        let coins = coins.as_array().ok_or("missing coin list")?;
        assert_eq!(coins.len(), 164, "{id}");
        let doc = document(&mut client, &format!("track_/{id}/track.bml"))?;
        let mut seen = BTreeSet::new();
        let mut ranks = BTreeSet::new();
        for row in rows(&doc, "bonusItem") {
            let ordinal = number(row, "id").ok_or("missing bonus ordinal")?;
            assert!(seen.insert(ordinal), "{id} {ordinal}");
            assert_eq!(number(row, "netId"), Some(0xf000_0000 | ordinal));
            let coin = coins
                .iter()
                .find(|c| c["ordinal"] == ordinal)
                .ok_or("missing placement")?;
            assert_eq!(coin["name"], required(row, "name")?);
            if attr(row, "isForce") == Some("true") {
                assert_eq!(attr(row, "alwaysJewel"), Some("false"));
                assert!(ranks.insert(number(row, "riderRank").ok_or("missing rider rank")?));
            } else {
                assert_eq!(attr(row, "alwaysJewel"), Some("true"));
            }
        }
        assert_eq!(seen.len() - ranks.len(), 14, "{id}");
        let seats = if id == "village_B04" { 8 } else { 0 };
        assert!(ranks.into_iter().eq(0..seats), "{id}");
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
    cars[1].parameters = crate::host::session::ItemParameters::new(1., 2400., 3600.)?;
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
fn room_banana_owner_and_slope_contacts() -> Result<(), String> {
    use openkart_rules::race_items::{ItemCourse, TrapSite};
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
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_ground_traps_skip_unrelated_defense_rolls() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        for (kart, item) in [(548, Item::BigBanana), (336, Item::Oil)] {
            let mut cars = field();
            cars[1].distance = 24.;
            if teams {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                cars[2].team = Some(2);
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1457, kart, 1],
                &[cars[1].pos],
                teams,
                Purpose::Grid,
            )?;
            let rules = &bank.rules;
            assert_eq!(rules.bonuses[&1457].chance["banana"], 100);
            let mut start = ItemState::new(3, 1, 8);
            start.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(start.cars[1].slot, Some(item));
            for shield in [false, true] {
                let mut game = start.clone();
                cars[0] = racer(0, 20.);
                cars[0].team = teams.then_some(1);
                if shield {
                    game.cars[0].slot = Some(Item::Shield);
                    cars[0].pressed = true;
                }
                cars[1].pressed = true;
                game.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(game.cars[0].shield_expiry() > 1, shield);
                cars[1].pressed = false;
                cars[0] = racer(0, -2.);
                cars[0].team = teams.then_some(1);
                game.tick(rules, &cars, 512, 32, 0, fixed_destination)?;
                let mut replay = game.clone();
                let rng = game.rng;
                for state in [&mut game, &mut replay] {
                    let actions = state.tick(rules, &cars, 528, 33, 0, fixed_destination)?;
                    assert_eq!(actions.len(), usize::from(!shield));
                }
                assert_eq!(game, replay);
                let expected = if shield {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                };
                assert_eq!(game.events.len(), 1);
                let e = &game.events[0];
                assert_eq!((e.item, e.target, e.outcome), (item, 0, expected));
                assert_eq!(game.cars[0].shield_expiry(), 0);
                assert_eq!(game.cars[0].slot, None);
                assert_eq!(game.awards, 0);
                assert_eq!(game.rng, rng, "{item:?} {teams} {shield}");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn banana_resistance_uses_the_receivers_eat_effect_unless_protected() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for shield in [false, true] {
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1457, 1, 1],
            &[[1000.; 3]],
            false,
            Purpose::Story,
        )?;
        let mut game = ItemState::new(3, 1, 42);
        let mut cars = field();
        game.cars[1].slot = Some(Item::Banana);
        cars[1].pressed = true;
        if shield {
            game.cars[0].slot = Some(Item::Shield);
            cars[0].pressed = true;
        }
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[0].shield_expiry() > 0, shield);
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        assert!(game
            .tick(&bank.rules, &cars, 512, 32, 0, fixed_destination)?
            .is_empty());
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[0].slot, Some(Item::GuideRocket));
        assert_eq!(game.cars[0].shield_expiry(), 0);
        let media = &mut bank.media;
        media.poses[0] = cars[0].anchor;
        media.accept_view(game.presentation(), 512);
        let cue = if shield {
            "banana-guard:target"
        } else {
            "banana-eat:target"
        };
        assert!(media.cues.iter().any(|key| key == cue), "{:?}", media.cues);
        assert_eq!(
            media.placement("banana-eat", 0, 2511),
            (!shield).then_some((place_world_matrix(cars[0].anchor), Some(512)))
        );
        assert!(media.placement("banana-eat", 0, 2512).is_none());
        media.cues.clear();
        media.accept_view(game.presentation(), 528);
        assert!(media.cues.is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_force_zone_respects_protection_and_character_bonus() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut gear = RiderTable::default();
    for local in [false, true] {
        gear.merge(&crate::host::race_equipment::item_table(&mut client, local)?.unwrap());
    }
    for (sender, receiver) in [(1407, 153), (1551, 154)] {
        let mut cars = field();
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![receiver, 1, sender],
            &[cars[2].pos],
            false,
            Purpose::Grid,
        )?;
        let rules = &mut bank.rules;
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[2]).0 == "banana"
            })
            .ok_or("missing banana draw")?;
        let mut game = ItemState::new(3, 1, seed);
        game.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[2].slot, Some(Item::ForceZone));
        cars[2].pressed = true;
        game.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
        cars[2].pressed = false;
        for (character, shield, phase) in [
            (1, false, "eat"),
            (1, true, "guard"),
            (16, false, "eatBonus"),
            (16, true, "guard"),
        ] {
            rules.gear[0] = gear.opponent(
                &json!({"attributes":[{"name":"characterId","value":character.to_string()}]}),
            );
            let mut contact = game.clone();
            if shield {
                contact.cars[0].shield_until = 100;
            }
            assert!(contact
                .tick(rules, &cars, 528, 33, 0, fixed_destination)?
                .is_empty());
            assert_eq!(contact.casts[0].target, 0);
            assert_eq!(contact.casts[0].phase, phase);
            assert_eq!(contact.cars[0].shield_expiry(), 0);
            assert_eq!(contact.awards, u32::from(character == 16));
        }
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
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_pet_contact_defenses() -> Result<(), String> {
    use crate::host::cosmetics::{equipment_catalog, resolve_rows};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let catalog = equipment_catalog(&mut client)?;
    for (pet, kart, item, chance) in [
        (3, 1, Item::Rocket, 20),
        (3, 69, Item::CokeRocket, 20),
        (3, 77, Item::CokeRocketWorldCup, 20),
        (35, 1, Item::WaterBomb, 40),
        (178, 113, Item::SnowBomb, 30),
        (5, 1, Item::WaterFly, 20),
    ] {
        let selection = crate::RaceEquipmentSelection {
            pet_id: Some(crate::EquipmentItem::Id(pet)),
            ..Default::default()
        };
        for team in [false, true] {
            let mut bank = RaceItems::field_for_kart(
                &mut client,
                "village_R01",
                kart,
                3,
                &[[1000.; 3]],
                team,
                Purpose::Grid,
            )?;
            let (rider, _) = resolve_rows(&catalog, "bazzi", &selection, Some(1), |_| Ok(false))?;
            bank.equip(rider, 3)?;
            let mut cars = field();
            cars[2].active = false;
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
            }
            let mut game = ItemState::new(3, 1, 42);
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            let step = bank.rules.defs[item.name()].use_ms.div_ceil(16);
            for t in 1..step {
                game.tick(&bank.rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
            }
            // Rewind to the instant before contact and bracket the exact threshold.
            for (roll, expected) in [(chance - 1, Outcome::Blocked), (chance, Outcome::Hit)] {
                let mut copy = game.clone();
                copy.rng = (0..3000u32)
                    .find(|s| {
                        (u64::from(s.wrapping_mul(1664525).wrapping_add(1013904223)) * 100 >> 32)
                            == roll
                    })
                    .unwrap();
                let actions = copy.tick(
                    &bank.rules,
                    &cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )?;
                assert!(
                    copy.events
                        .iter()
                        .any(|e| e.target == 0 && e.outcome == expected),
                    "{pet} {item:?} {team} {roll} {:?}",
                    copy.events
                );
                assert_eq!(actions.is_empty(), expected == Outcome::Blocked);
            }
        }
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
            assert_eq!(state.cars[0].hit_until, 94 + game::steps(life));
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn flies_arm_the_receivers_timer_after_defenses() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (sender, receiver, fly, timer) in [
            (1, 1174, WaterFly, Some(TimeBomb)),
            (1, 1422, WaterFly, Some(TimeBomb)),
            (1174, 1, WaterFly, None),
            (1, 1189, WaterFly, Some(TimeBomb)),
            (1173, 1423, WaterbombFly, Some(TimeBomb)),
            (1173, 1, WaterbombFly, None),
            (1505, 1, WaterbombFly, None),
            (1149, 1424, InfectedWaterFly, Some(TimeInfectedBomb)),
            (1089, 1627, SnowWaterFly, Some(TimeSnowBomb)),
            (1089, 1174, SnowWaterFly, None),
        ] {
            let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 30.)];
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                // A nearer teammate must not intercept the fly.
                cars[2] = racer(2, 5.);
                cars[2].team = Some(2);
            }
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![receiver, sender, 1],
                &[cars[1].pos],
                team,
                Purpose::Grid,
            )?;
            let rules = &mut bank.rules;
            if fly == WaterbombFly {
                // Ordinary fly and thrown bomb protections are distinct.
                rules.gear[0].pet_water_fly = Some(100);
                rules.gear[0].pet_water_bomb = Some(100);
            }
            let seed = (1..10000)
                .find(|&seed| {
                    let mut rng = seed;
                    rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "waterFly"
                })
                .ok_or("missing water fly draw")?;
            let mut state = ItemState::new(3, 1, seed);
            state.cars[0].slot = Some(Shield);
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[1].slot, Some(fly));
            cars[1] = racer(1, -10.);
            cars[1].team = team.then_some(2);
            cars[1].pressed = true;
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            let step = 1 + rules.defs[fly.name()].use_ms.div_ceil(16);
            let before = state.clone();
            let contact = |state: &mut ItemState, rules: &ItemRules| {
                state.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)
            };
            contact(&mut state, rules)?;
            assert_eq!(state.cars[0].slot, Some(Shield));
            if fly == WaterbombFly {
                let mut blocked = before.clone();
                blocked.cars[0].shield_until = u64::from(step) + 1;
                contact(&mut blocked, rules)?;
                assert_eq!(blocked.events[0].outcome, Outcome::Blocked);
                assert!(!blocked.casts.iter().any(|c| c.phase == "countdown"));
                let mut media = RaceItems::field_for_grid(
                    &mut client,
                    "village_R01",
                    vec![receiver, sender, 1],
                    &[cars[1].pos],
                    team,
                    Purpose::Story,
                )?
                .media;
                assert_eq!(
                    media.sounds["waterbombFly"],
                    "sound_/fx/item/waterbombFly/firing.ogg"
                );
                assert_eq!(
                    media.sounds["waterbombFly-set:target"],
                    "sound_/fx/item/timeFlyBomb/set.ogg"
                );
                // The carrier warns during flight. Only the receiving driver
                // hears the attached payload arm, and only on a real countdown.
                let key = "waterbombFly-countdown:target";
                for (candidate, armed) in [(&state, timer.is_none()), (&blocked, false)] {
                    let view = candidate.presentation();
                    for focus in 0..3 {
                        media.focus = focus;
                        media.last_sound = None;
                        media.cues.clear();
                        media.accept_view(view.clone(), view.now);
                        assert_eq!(
                            media.cues.iter().filter(|c| c.as_str() == key).count(),
                            usize::from(armed && focus == 0),
                        );
                        if armed {
                            assert_eq!(media.cues.len(), usize::from(focus == 0));
                        }
                        media.cues.clear();
                        media.accept_view(view.clone(), view.now);
                        assert!(media.cues.is_empty());
                    }
                }
                // A blocked or converted fly never reaches its own payload blast.
                for mut candidate in [Some(blocked), timer.map(|_| state.clone())]
                    .into_iter()
                    .flatten()
                {
                    let end = step + 1500u32.div_ceil(16);
                    candidate.tick(rules, &cars, end * 16, end.into(), 0, fixed_destination)?;
                    assert!(!candidate
                        .presentation()
                        .cues
                        .iter()
                        .any(|c| { c.item == Some(WaterbombFly) && c.phase == "set" }));
                }
                if timer.is_none() {
                    assert_eq!(media.sounds[key], "sound_/fx/item/timeFlyBomb/firing.ogg");
                }
            }
            if fly == WaterbombFly && timer.is_none() {
                let def = &rules.defs[fly.name()];
                assert_eq!(def.use_ms, 2000);
                let fuse = state.casts.iter().find(|c| c.phase == "countdown").unwrap();
                assert_eq!(fuse.end, step * 16 + 1500);
                let end = step + 1500u32.div_ceil(16);
                let mut moved = [racer(0, 80.), racer(1, -10.), racer(2, 30.)];
                moved[1].team = cars[1].team;
                moved[2].team = cars[2].team;
                moved[0].team = cars[0].team;
                let mut replay = state.clone();
                for run in [&mut state, &mut replay] {
                    for t in [end - 1, end] {
                        run.tick(rules, &moved, t * 16, t.into(), 0, fixed_destination)?;
                        assert_eq!(
                            run.casts
                                .iter()
                                .any(|c| c.phase == "set" && c.from == moved[0].pos),
                            t == end
                        );
                    }
                    assert_eq!(run.events.len(), 1);
                    assert_eq!(
                        (run.events[0].outcome, run.events[0].target),
                        (Outcome::Hit, 0)
                    );
                }
                assert_eq!(state, replay);
                continue;
            }
            let Some(timer) = timer else {
                assert!(state
                    .events
                    .iter()
                    .any(|e| e.item == fly && e.outcome == Outcome::Hit));
                continue;
            };
            assert_eq!(state.events.len(), 1, "{:?}", state.events);
            let event = state.events[0];
            assert_eq!(
                (event.item, event.owner, event.target, event.outcome),
                (timer, 0, 0, Outcome::Cast)
            );
            let mut replay = before.clone();
            contact(&mut replay, rules)?;
            assert_eq!(state, replay);
            let end = step + rules.defs[timer.name()].use_ms.div_ceil(16);
            // The timer travels with the receiver until the fuse expires.
            let mut moved = [racer(0, 80.), racer(1, -10.), racer(2, 30.)];
            moved[1].team = cars[1].team;
            moved[2].team = cars[2].team;
            moved[0].team = cars[0].team;
            state.tick(rules, &moved, end * 16, end.into(), 0, fixed_destination)?;
            assert_eq!(
                state.casts.iter().find(|c| c.phase == "set").unwrap().from,
                moved[0].pos
            );
            assert!(state
                .events
                .iter()
                .any(|e| e.item == timer && e.target == 0 && e.outcome == Outcome::Hit));
            let mut shield = before.clone();
            shield.cars[0].shield_until = u64::from(step) + 1;
            contact(&mut shield, rules)?;
            assert_eq!(shield.cars[0].shield_until, 0);
            assert_eq!(shield.events[0].outcome, Outcome::Blocked);
            if fly == WaterFly {
                rules.gear[0].pet_water_fly = Some(100);
                let mut both = before.clone();
                both.cars[0].shield_until = u64::from(step) + 1;
                contact(&mut both, rules)?;
                assert_eq!(both.cars[0].shield_until, 0);
                assert_eq!(both.events[0].outcome, Outcome::Blocked);
                assert!(!both.casts.iter().any(|c| c.name == timer.name()));

                let mut pet = before;
                contact(&mut pet, rules)?;
                assert_eq!(pet.events[0].outcome, Outcome::Blocked);
                assert!(!pet.casts.iter().any(|c| c.name == timer.name()));
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn magnet_recipient_gets_one_reward_per_attack() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (sender, item) in [(799, SuperMagnet), (1, Magnet), (856, Magnet)] {
            let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 15.)];
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                cars[2] = racer(2, 5.);
                cars[2].team = Some(2);
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1432, sender, 1432],
                &[cars[1].pos],
                team,
                Purpose::Grid,
            )?;
            let rules = &bank.rules;
            let seed = (1..10000)
                .find(|&seed| {
                    let mut rng = seed;
                    rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "magnet"
                })
                .ok_or("missing magnet draw")?;
            let mut state = ItemState::new(3, 1, seed);
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[1].slot, Some(item));
            cars[1].pressed = true;
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            // Kart 856 gains a siren shield for firing a magnet. This is
            // separate from the ordinary siren awarded to the target.
            let reward = (sender == 856).then_some(SirenShield);
            if reward.is_some() {
                // Leave the cube before it respawns during the magnet pull.
                cars[1].pos = racer(1, -10.).pos;
            }
            assert_eq!(state.cars[1].slot, reward);
            assert_eq!(state.cars[0].slot, Some(Siren));
            assert_eq!(state.cars[2].slot, None);
            let def = &rules.defs[item.name()];
            let set = 1 + def.use_ms.div_ceil(16);
            state.tick(rules, &cars, set * 16, set.into(), 0, fixed_destination)?;
            assert_eq!(state.awards, if reward.is_some() { 2 } else { 1 });
            if reward.is_some() {
                cars[1].pressed = true;
                let next = set + 1;
                state.tick(rules, &cars, next * 16, next.into(), 0, fixed_destination)?;
                assert_eq!(state.cars[1].slot, None);
                assert!(state.cars[1].shield_expiry() > u64::from(next));
                assert_eq!(state.cars[0].slot, Some(Siren));
            }
            if item == Magnet {
                continue;
            }
            let step = set + def.life("set").div_ceil(16);
            // Spending the siren before impact cannot qualify the same attack again.
            let mut spent = state.clone();
            cars[0].pressed = true;
            spent.tick(
                rules,
                &cars,
                (set + 1) * 16,
                (set + 1).into(),
                0,
                fixed_destination,
            )?;
            cars[0].pressed = false;
            assert_eq!(spent.cars[0].slot, None);
            spent.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            assert_eq!(spent.cars[0].slot, None);
            assert_eq!(spent.awards, 1);

            for special in [false, true] {
                let mut hit = state.clone();
                let until = u64::from(step) + 1;
                hit.cars[0].shield_until = until;
                if special {
                    hit.cars[0].special_shield_until = until;
                }
                hit.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                assert_eq!(
                    hit.events[0].outcome,
                    if special {
                        Outcome::Blocked
                    } else {
                        Outcome::Hit
                    }
                );
                assert_eq!(hit.cars[0].shield_until, until);
                assert!(hit
                    .casts
                    .iter()
                    .any(|c| c.name == item.name()
                        && c.phase == if special { "special" } else { "hit" }));
                assert_eq!(hit.awards, 1);
                assert_eq!(hit.cars[0].names().collect::<Vec<_>>(), ["siren"]);
                assert_eq!(hit.cars[2].slot, None);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn full_magnet_recipient_cannot_defer_the_reward_to_impact() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        let mut cars = [racer(0, 10.), racer(1, 0.)];
        cars[0].parameters.capacity = 3;
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
        }
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1432, 799],
            &[cars[0].pos; 2],
            team,
            Purpose::Grid,
        )?;
        let rules = &bank.rules;
        let mut state = ItemState::new(2, 2, 42);
        state.cars[0].slot = Some(Item::Siren);
        // Each step can claim one box. Fill both reserve slots before launch.
        for t in 0..2 {
            state.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
        }
        let full = state.cars[0].names().collect::<Vec<_>>();
        assert_eq!(full.len(), 3);
        // Drive off the boxes before they respawn during the delayed hit.
        for car in &mut cars {
            car.pos[0] += 50.;
            car.anchor = matrix(car.pos);
        }
        state.cars[1].slot = Some(Item::SuperMagnet);
        cars[1].pressed = true;
        state.tick(rules, &cars, 32, 2, 0, fixed_destination)?;
        assert_eq!(state.cars[0].names().collect::<Vec<_>>(), full);
        cars[1].pressed = false;
        cars[0].pressed = true;
        state.tick(rules, &cars, 48, 3, 0, fixed_destination)?;
        cars[0].pressed = false;
        let def = &rules.defs[Item::SuperMagnet.name()];
        let set = 2 + def.use_ms.div_ceil(16);
        for t in [set, set + def.life("set").div_ceil(16)] {
            state.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
        }
        assert!(state
            .events
            .iter()
            .any(|e| e.item == Item::SuperMagnet && e.outcome == Outcome::Hit));
        assert_eq!(state.cars[0].names().collect::<Vec<_>>(), full[1..]);
        assert_eq!(state.awards, 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn coke_hits_use_the_recipients_rocket_reward() -> Result<(), String> {
    use Item::*;
    #[derive(Clone, Copy, PartialEq)]
    enum Contact {
        Normal,
        Reduced,
        Protected,
        Pet,
        Full,
    }
    use Contact::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (sender, shot, receiver, reward) in [
            (69, CokeRocket, 1220, Some(GoldRocket)),
            (77, CokeRocketWorldCup, 1115, Some(Oil)),
            (96, CokeRocket, 1417, Some(Magnet)),
            (69, CokeRocket, 1, None),
            (1, Rocket, 1220, Some(GoldRocket)),
            (419, GoldRocket, 1220, None),
        ] {
            let mut cars = [
                racer(0, 10.),
                racer(1, 0.),
                racer(2, if team { 5. } else { 15. }),
            ];
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                cars[2].team = Some(2);
            }
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![receiver, sender, 1220],
                &[cars[1].pos],
                team,
                Purpose::Grid,
            )?;
            let rules = &mut bank.rules;
            let seed = (1..10000)
                .find(|&seed| {
                    let mut rng = seed;
                    rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "rocket"
                })
                .ok_or("missing rocket draw")?;
            let mut state = ItemState::new(3, 1, seed);
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[1].slot, Some(shot));
            cars[1].pressed = true;
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            assert_eq!(state.cars[1].slot, None);
            assert_eq!(state.awards, 0);
            let step = 1 + rules.defs[shot.name()].use_ms.div_ceil(16);
            if let Some(gain) = reward {
                let pool = [shot.name().to_owned()];
                assert!(reachable(&pool, rules.bonuses.values()).contains(gain.name()));
            }
            let parameters = cars[0].parameters;
            for contact in [Normal, Reduced, Protected, Pet, Full] {
                if shot == GoldRocket && matches!(contact, Reduced | Pet) {
                    continue;
                }
                let mut hit = state.clone();
                cars[0].balloon = None;
                cars[0].parameters = parameters;
                rules.gear[0].pet_rocket = (contact == Pet).then_some(100);
                match contact {
                    Reduced => cars[0].balloon = Some((100, 1)),
                    Protected => hit.cars[0].shield_until = u64::from(step) + 1,
                    Full => {
                        cars[0].parameters =
                            crate::host::session::ItemParameters::new(1., 2400., 3600.)?;
                        hit.cars[0].slot = Some(Shield);
                    }
                    _ => {}
                }
                hit.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                assert_eq!(hit.cars[0].balloon_ready > 0, contact == Reduced);
                let blocked = matches!(contact, Protected | Pet);
                let full = contact == Full;
                assert_eq!(
                    hit.events[0].outcome,
                    if blocked {
                        Outcome::Blocked
                    } else {
                        Outcome::Hit
                    }
                );
                assert_eq!(hit.events[0].target, 0);
                assert_eq!(hit.cars[0].shield_until, 0);
                let gain = reward.filter(|_| !blocked && !full);
                assert_eq!(hit.cars[0].slot, if full { Some(Shield) } else { gain });
                assert_eq!(hit.awards, u32::from(gain.is_some()));
                assert_eq!(hit.cars[2].slot, None);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn automatic_rockets_reward_the_actual_recipient() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (team, sender, source, shot) in [
        (true, 1, "randomRocket", RandomRocket),
        (true, 1439, "randomRocket", GuideRocket),
        (false, 1390, "rocket", GuideRocket),
    ] {
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, 10.)];
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![873, sender, 1220],
            &[cars[1].pos],
            team,
            Purpose::Grid,
        )?;
        // Supply the visibility fixture from the pack without changing draws.
        bank.load_items(&mut client, vec![TigerGhost.name().into()])?;
        let rules = &mut bank.rules;
        // Rocket resistance is specific to direct shots. It must not
        // follow the recipient reward alias.
        rules.gear[0].pet_rocket = Some(100);
        assert_eq!(rules.bonuses[&873].chance["rocket"], 40);
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[1]).0 == source
            })
            .ok_or("missing rocket draw")?;
        if team {
            // A queued automatic shot must survive use of the shield in front.
            let mut queued = ItemState::new(3, 1, seed);
            queued.cars[1].slot = Some(Shield);
            queued.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert!(queued.cars[1].names().eq([Shield.name(), shot.name()]));
            cars[1].pressed = true;
            queued.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            assert!(queued.cars[1].names().eq([shot.name()]));
            cars[1].pressed = false;
        }
        let mut state = ItemState::new(3, 1, seed);
        state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = true;
        let start = if team {
            1
        } else {
            // The nearer kart takes the aimed shot. Firing it grants
            // a guided shot which targets the leader instead.
            assert_eq!(state.cars[1].slot, Some(LockdownRocket));
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            assert_eq!(state.events[0].target, 2);
            cars[1].pressed = false;
            state.tick(rules, &cars, 32, 2, 0, fixed_destination)?;
            cars[1].pressed = true;
            3
        };
        assert_eq!(state.cars[1].slot, Some(shot));
        // Exercise the room's existing visibility filter with the only
        // opponent ahead hidden. The same shot works after visibility returns.
        let mut hidden = state.clone();
        hidden.ready[0] = u64::MAX; // Keep the respawning box out of both shots.
        hidden.cars[0].slot = Some(TigerGhost);
        cars[0].pressed = true;
        cars[1].pressed = false;
        cars[2].distance = -5.;
        hidden.tick(rules, &cars, start * 16, start.into(), 0, fixed_destination)?;
        cars[0].pressed = false;
        let hide = start + rules.defs[TigerGhost.name()].use_ms.div_ceil(16);
        hidden.tick(rules, &cars, hide * 16, hide.into(), 0, fixed_destination)?;
        assert!(hidden.presentation().hidden(1, 0));
        let mut visible = hidden.clone();
        cars[1].pressed = true;
        hidden.tick(
            rules,
            &cars,
            (hide + 1) * 16,
            (hide + 1).into(),
            0,
            fixed_destination,
        )?;
        assert!(hidden.cars[1].slot.is_none());
        assert!(hidden
            .events
            .iter()
            .any(|e| e.item == shot && e.outcome == Outcome::Miss));
        visible.tick(rules, &cars, 9008, 563, 0, fixed_destination)?;
        assert!(!visible.presentation().hidden(1, 0));
        assert!(visible
            .events
            .iter()
            .any(|e| e.item == shot && e.target == 0 && e.outcome == Outcome::Cast));
        cars[2].distance = 10.;
        for ally_leads in [false, true] {
            if ally_leads && !team {
                continue;
            }
            let mut field = cars.each_ref().map(|c| Racer {
                team: c.team,
                pressed: c.pressed,
                ..racer(c.slot, c.distance)
            });
            if ally_leads {
                field[2].distance = 50.;
                // Guided shots cannot substitute the runner-up. Random
                // shots need every opponent behind the shooter to miss.
                if shot == RandomRocket {
                    field[0].distance = -5.;
                }
            } else {
                field[1].distance = 50.;
            }
            let mut miss = state.clone();
            miss.cars[0].shield_until = 100;
            let mut fire = start;
            if ally_leads {
                // Collect a reserve item before firing to check slot order.
                field[1].pressed = false;
                miss.ready[0] = 0;
                miss.tick(
                    rules,
                    &field,
                    start * 16,
                    start.into(),
                    0,
                    fixed_destination,
                )?;
                field[1].pressed = true;
                fire += 1;
            }
            let reserve = miss.cars[1].names().nth(1);
            assert_eq!(reserve.is_some(), ally_leads);
            let before = (miss.casts.len(), miss.awards, miss.rng);
            miss.tick(rules, &field, fire * 16, fire.into(), 0, fixed_destination)?;
            assert!(miss.cars[1].names().eq(reserve));
            assert_eq!(miss.cars[0].shield_until, 100);
            assert_eq!((miss.casts.len(), miss.awards, miss.rng), before);
            assert_eq!(miss.events.len(), 1);
            let e = &miss.events[0];
            assert_eq!((e.item, e.outcome, e.cast), (shot, Outcome::Miss, None));
            assert_eq!((e.owner, e.target), (1, 1));
        }
        state.tick(rules, &cars, start * 16, start.into(), 0, fixed_destination)?;
        cars[1].pressed = false;
        assert_eq!(state.cars[1].slot, None);
        assert_eq!(state.cars[0].slot, None);
        let step = start + rules.defs[shot.name()].use_ms.div_ceil(16);
        for (shield, balloon) in [(false, false), (false, true), (true, true)] {
            let mut hit = state.clone();
            if shield {
                hit.cars[0].shield_until = u64::from(step) + 1;
            }
            cars[0].balloon = balloon.then_some((100, 1));
            hit.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            let outcome = if shield {
                Outcome::Blocked
            } else {
                Outcome::Hit
            };
            assert!(hit
                .events
                .iter()
                .any(|e| e.item == shot && e.target == 0 && e.outcome == outcome));
            assert_eq!(hit.cars[0].shield_until, 0);
            assert_eq!(hit.cars[0].balloon_ready > 0, balloon && !shield);
            assert_eq!(hit.cars[0].slot, (!shield).then_some(Booster));
            assert_eq!(hit.cars[2].slot, None);
            assert_eq!(hit.awards, state.awards + u32::from(!shield));
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA, P1141, P1243, P1616 and P2626"]
fn area_ufo_uses_the_rank_pool_and_the_recipients_bonus() -> Result<(), String> {
    for (v, weight) in [(872, 0), (1141, 4), (1243, 5), (1616, 2), (2626, 0)] {
        check_area_ufo(v, weight)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn area_ufo_can_be_loaded_without_adding_a_normal_pickup() -> Result<(), String> {
    check_area_ufo(3563, 0)
}

fn check_area_ufo(v: u32, weight: usize) -> Result<(), String> {
    let data = std::env::var_os(format!("OPENKART_TEST_P{v}_DATA")).ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut cars = [racer(0, 0.), racer(1, 350.), racer(2, 380.)];
    cars[2].distance = 100.;
    let mut bank = RaceItems::field_for_grid(
        &mut client,
        "village_R01",
        vec![1; 3],
        &[cars[0].pos],
        false,
        Purpose::Story,
    )?;
    let item = Item::AreaUfo;
    assert_eq!(
        bank.rules.draws.tiers[2]
            .iter()
            .filter(|k| *k == item.name())
            .count(),
        weight
    );
    let mut start = ItemState::new(3, 1, 42);
    if weight == 0 {
        assert!(!bank.rules.draws.names().any(|name| name == item.name()));
        bank.load_items(&mut client, vec![item.name().into()])?;
        start.cars[0].slot = Some(item);
        start.ready[0] = 1000;
    } else {
        start.rng = (0..10000)
            .find(|&seed| bank.rules.draws.choose(&mut { seed }, &cars, &cars[0]).0 == item.name())
            .ok_or("unreachable midrank item")?;
        start.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    }
    assert_eq!(start.cars[0].slot, Some(item));
    let rules = &mut bank.rules;
    let d = &rules.defs[item.name()];
    assert_eq!(
        (
            d.use_ms,
            d.affect_ms,
            d.life("bonus"),
            d.life("post"),
            d.life("area"),
            d.life("guard")
        ),
        (1500, 3000, 3000, 500, 1000, 100)
    );
    assert_eq!((d.radius, d.blast), (10., 10.));
    cars[0].pressed = true;
    start.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
    assert_eq!(start.cars[0].slot, None);
    assert_eq!(start.casts[0].target, 1);
    cars[0].pressed = false;
    for focus in 0..3 {
        bank.media.focus = focus;
        bank.media.last_sound = None;
        bank.media.cues.clear();
        bank.media.accept_view(start.presentation(), 16);
        let expected = ["areaUfo:owner", "areaUfo:target", ""][focus];
        assert_eq!(
            bank.media
                .cues
                .iter()
                .filter(|k| k.starts_with("areaUfo"))
                .count(),
            usize::from(focus != 2)
        );
        if focus != 2 {
            assert!(bank.media.cues.iter().any(|k| k == expected));
        }
        bank.media.cues.clear();
        bank.media.accept_view(start.presentation(), 16);
        assert!(bank.media.cues.is_empty());
    }
    let mut nearby = field();
    nearby[0].pos = nearby[1].pos;
    nearby[2].pos = [100.; 3];
    let mut area = start.clone();
    area.tick(rules, &nearby, 1520, 95, 0, fixed_destination)?;
    assert!(area
        .casts
        .iter()
        .any(|c| c.phase == "area" && c.target == 0 && c.end == 2520));
    rules.gear[1].headband = 100;
    rules.gear[1].pet_rocket = Some(100);
    start.cars[1].shield_until = 500;
    for (bonus, protected, phase) in [
        (0, false, "hit"),
        (100, false, "bonus"),
        (100, true, "guard"),
    ] {
        let mut state = start.clone();
        rules.gear[1].lucci_ufo = bonus;
        if protected {
            state.cars[1].special_shield_until = 500;
        }
        let rng = state.rng;
        state.tick(rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert!(!state.casts[0].hit);
        let actions = state.tick(rules, &cars, 1520, 95, 0, fixed_destination)?;
        assert_eq!(state.casts[0].phase, phase);
        assert_eq!(state.awards, u32::from(phase == "bonus"));
        assert_eq!(state.cars[1].shield_until, 500);
        assert_eq!(
            state.rng,
            if protected {
                rng
            } else {
                rng.wrapping_mul(1664525).wrapping_add(1013904223)
            }
        );
        if protected {
            assert!(actions.is_empty());
            assert_eq!(state.casts[0].end, 1620);
            continue;
        }
        assert_eq!(actions.len(), 1);
        assert_eq!(state.casts[0].end, 4520);
        state.tick(rules, &cars, 4528, 283, 0, fixed_destination)?;
        assert_eq!(state.casts[0].phase, "post");
        state.tick(rules, &cars, 5040, 315, 0, fixed_destination)?;
        assert!(state.casts.is_empty());
    }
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
        assert!(!game.casts.iter().any(|c| c.name == item.name()));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ufo_headband_shortens_drag_then_plays_once() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        let mut cars = [racer(0, 0.), racer(1, 350.), racer(2, 300.)];
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(1);
        }
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 724, 1],
            &[cars[0].pos],
            team,
            Purpose::Grid,
        )?;
        bank.load_items(&mut client, vec!["emp".into()])?;
        let rules = &mut bank.rules;
        let seed = (1..10000)
            .find(|&seed| rules.draws.choose(&mut { seed }, &cars, &cars[0]).0 == "ufo")
            .unwrap();
        for (band, bonus) in [(100, 0), (100, 100), (0, 0), (0, 100)] {
            rules.gear[0].headband = 100 - band;
            rules.gear[1].headband = band;
            rules.gear[1].lucci_ufo = bonus;
            rules.gear[1].pet_water_fly = Some(100);
            let mut state = ItemState::new(3, 1, seed);
            cars[0].pressed = false;
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[0].slot, Some(Item::Ufo));
            cars[0].pressed = true;
            if team {
                let mut ally_first = state.clone();
                cars[2].distance = 400.;
                ally_first.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert!(ally_first.casts.is_empty());
                assert_eq!(ally_first.cars[0].slot, Some(Item::Ufo));
                cars[2].distance = 300.;
            }
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[0].pressed = false;
            state.cars[1].shield_until = 500;
            let mut special = state.clone();
            special.cars[1].special_shield_until = 500;
            special.tick(rules, &cars, 1520, 95, 0, fixed_destination)?;
            assert_eq!(special.events[0].outcome, Outcome::Blocked);
            assert_eq!(special.cars[1].shield_until, 500);
            assert_eq!(special.awards, 0);
            state.tick(rules, &cars, 1520, 95, 0, fixed_destination)?;
            let phase = if bonus == 100 { "bonus" } else { "hit" };
            let c = &state.casts[0];
            assert_eq!((c.phase, c.target), (phase, 1));
            assert_eq!(c.end - c.impact, if band == 100 { 1701 } else { 3000 });
            assert_eq!(state.cars[1].shield_until, 500);
            assert_eq!(state.cars[1].slot, Some(Item::Shield));
            // Dispel the UFO during drag. No scheduled headgear effect
            // should reappear after the EMP clears it.
            let mut dispelled = state.clone();
            dispelled.cars[1].slot = Some(Item::Emp);
            cars[1].pressed = true;
            dispelled.tick(rules, &cars, 1536, 96, 0, fixed_destination)?;
            cars[1].pressed = false;
            for t in [128, 202] {
                dispelled.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
                assert!(
                    !dispelled
                        .presentation()
                        .active
                        .iter()
                        .any(|v| v.item == Item::Ufo && v.phase != "post"),
                    "{t} {:?}",
                    dispelled.presentation().active
                );
            }
            let mut replay = state.clone();
            for run in [&mut state, &mut replay] {
                run.tick(rules, &cars, 3216, 201, 0, fixed_destination)?;
                assert_eq!(run.casts[0].phase, phase);
                run.tick(rules, &cars, 3232, 202, 0, fixed_destination)?;
                assert_eq!(
                    run.casts[0].phase,
                    if band == 100 { "headband" } else { phase }
                );
                assert!(run.events.is_empty());
                // One shield from the receiving kart, plus any character bonus.
                assert_eq!(run.awards, 1 + bonus / 100);
                if band == 100 {
                    run.tick(rules, &cars, 4736, 296, 0, fixed_destination)?;
                    assert!(run.casts.is_empty());
                    assert_eq!(run.cars[1].names().count(), 1);
                }
            }
            assert_eq!(state, replay);
        }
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
        let second_until = 2 + game::steps(rules.defs[second.name()].use_ms);
        assert_eq!(
            game.cars[2].shield_expiry(),
            second_until.max(game::steps(rules.defs[first.name()].use_ms))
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
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_persistent_protection_keeps_the_original_recipient_clock() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    for (item, life) in [
        (Item::Angel, 4000u32),
        (Item::GoldShield, 2500),
        (Item::ProtectShield, 4000),
    ] {
        let mut cars = field();
        let mut game = ItemState::new(3, 1, 42);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        let media = &mut bank.media;
        media.last_sound = None;
        media.poses[0] = cars[0].anchor;
        let key = format!("{}-hit", item.name());
        for now in [0, 496, 512, life.div_ceil(16) * 16] {
            game.tick(
                &bank.rules,
                &cars,
                now,
                (now / 16).into(),
                0,
                fixed_destination,
            )?;
            cars[0].pressed = false;
            let view = game.presentation();
            media.accept_view(view.clone(), now);
            if now == 0 {
                assert_eq!(
                    media.cues,
                    [item.name().to_owned(), format!("{key}:target")]
                );
                media.cues.clear();
            }
            media.accept_view(view, now);
            assert!(media.cues.is_empty());
            let start = media.placement(&key, 0, now).and_then(|(_, at)| at);
            assert_eq!(start, (now < life).then_some(0), "{item:?} {now}");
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

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_team_angel_filters_converted_devil_at_launch() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut cars = field();
    for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
        car.team = Some(team);
    }
    // Both pursuers collect boxes. Only the first kart converts its Devil.
    let bank = RaceItems::field_for_grid(
        &mut client,
        "village_R01",
        vec![1511, 1, 1],
        &[cars[1].pos, cars[0].pos],
        true,
        Purpose::Grid,
    )?;
    let mut picked = ItemState::new(3, 2, 1870);
    picked.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(picked.cars[0].slot, Some(Item::NewDevil));
    assert_eq!(picked.cars[1].slot, Some(Item::Angel));
    for order in [[1, 0], [0, 1]] {
        let mut game = picked.clone();
        for (step, owner) in [1, 16].into_iter().zip(order) {
            cars[owner].pressed = true;
            game.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
            cars[owner].pressed = false;
        }
        let recipients: Vec<_> = game
            .casts
            .iter()
            .filter(|c| c.name == "newDevil" && c.phase == "pre")
            .map(|c| c.target)
            .collect();
        let expected: &[usize] = if order[0] == 1 { &[] } else { &[1, 2] };
        assert_eq!(recipients, expected);
    }
    Ok(())
}

mod emp;

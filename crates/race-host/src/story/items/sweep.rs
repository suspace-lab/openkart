//! Discover the union of scenario pools and the closure under both gear
//! tables from the installed pack. Never copy game data into the fixture.
use super::*;
use game::Outcome;
use openkart_race_engine::resources::ResourceAsset;

fn scenario_pool(c: &mut Client<'_>) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let mut pool = BTreeSet::new();
    let mut missions = BTreeSet::new();
    let base = root(c);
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
fn racer(slot: u8, distance: f64) -> Racer {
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
fn fixed_destination(_: usize, _: f64) -> Result<Point, &'static str> {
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
    bank.pool.extend(draw::read(c, "team2")?.names().cloned());
    bank.rules.karts = bank.rules.bonuses.keys().copied().collect();
    bank.load_gear(c)?;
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
    let names = RaceItems::reachable(&bank.pool, bank.rules.bonuses.values());
    let supported = direct
        .each_ref()
        .map(|p| RaceItems::reachable(p, bank.rules.bonuses.values()));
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
    let story_names = RaceItems::reachable(&pool, bank.rules.bonuses.values());
    assert_eq!(story_names.len(), 43);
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

    // Headgear takes precedence over the character's UFO bonus.
    cars = field();
    cars[1].pressed = true;
    bank.rules.gear[2].lucci_ufo = 100;
    for (chance, expected, awards) in [(0, "bonus", 1), (100, "headband", 0)] {
        bank.rules.gear[2].headband = chance;
        let mut game = ItemState::new(3, 1, 17);
        game.cars[1].slot = Some(Item::Ufo);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.casts[0].phase, expected);
        assert_eq!(game.awards, awards);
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
    assert_eq!(game.cars[1].slot, Some(Item::Rocket));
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
    let fingerprint = bank.rules_fingerprint()?;
    let original = run(&bank)?;
    for _ in 0..2 {
        bank.media.accept_view(original.0.clone(), 160);
    }
    assert_eq!(bank.media.released[1], 2);
    assert_eq!(bank.media.cues.iter().filter(|k| *k == "rocket").count(), 2);
    bank.media.sounds.clear();
    assert_eq!(bank.rules_fingerprint()?, fingerprint);
    assert_eq!(run(&bank)?, original);
    Ok(())
}

fn test_rules(item: Item) -> ItemRules {
    ItemRules {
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

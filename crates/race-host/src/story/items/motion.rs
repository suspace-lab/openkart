//! Apply shared item reactions to the mission's local driver or scripted fleet.
use super::*;
use crate::item_motion::Reactions;
use openkart_race_engine::resources::ResourceAsset;
use openkart_simulation::race_driver::{Driver, ItemReaction, WaterEscape};

fn install<E: RaceEngine>(
    s: &mut NativeSession<E>,
    path: &str,
    bytes: &[u8],
) -> Result<u32, String> {
    // Different item variants often use the same motion. Only the current
    // simulation may supply its handle, including after a session rebuild.
    Ok(if let Some(&scene) = s.story_item_scenes.get(path) {
        scene
    } else {
        let asset = ResourceAsset::new("track", bytes).map_err(|e| e.to_string())?;
        let manifest = s
            .engine
            .simulation_raw_scene(s.session, &asset, &[])
            .map_err(|e| format!("{path}: {e}"))?;
        let value: Value = serde_json::from_str(&manifest).map_err(|e| e.to_string())?;
        let scene = value["scene"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or("Missing item motion scene")?;
        s.story_item_scenes.insert(path.to_owned(), scene);
        scene
    })
}

impl Reactions {
    pub(super) fn hit<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        fleet: u32,
        c: &mut Cast,
        now: u32,
        others: &[Value],
    ) -> Result<(), String> {
        let life = c.end.saturating_sub(now);
        if life == 0 {
            return Ok(());
        }
        if c.target != 0 && c.phase == "hit" {
            let index = c.target - 1;
            let actor = others.get(index).ok_or("Unknown story item recipient")?;
            let params = npc_parameters(actor);
            if params.contact_drag(c.item) {
                // Ex drivers continue along their path. Keep the item cue but
                // never install the player's stationary spin on the kart.
                let op = json!({"op":"contact-drag","index":index,"until":c.end});
                return s
                    .engine
                    .story_fleet_command(fleet, &op.to_string())
                    .map(|_| ())
                    .map_err(|e| e.to_string());
            }
        }
        if c.impact_anchor.is_some() {
            self.install_phase(c.phase, |path, bytes| install(s, path, bytes))?;
        }
        let command = self.command(c.item, c.phase, s.last.time_ms as u32, life);
        if matches!(command, ItemReaction::Observe) {
            return Ok(());
        }
        if c.target == 0 {
            let anchor = s
                .engine
                .story_item_reaction(s.session, s.race, command)
                .map_err(|e| e.to_string())?;
            if matches!(command, ItemReaction::Hit { .. }) {
                // A rejected action ends here. Dropping its anchor leaves
                // the existing item lock to expire on the rules clock.
                if anchor.is_none() {
                    c.end = now;
                }
                c.impact_anchor = anchor;
            }
        } else {
            let index = c.target - 1;
            let actor = others.get(index).ok_or("Unknown story item recipient")?;
            // NPCs use race time. Only the local driver needs its deadline
            // translated to the simulation clock (including the countdown).
            let op = match command {
                ItemReaction::LockdownDrag(None) => {
                    json!({"op":"clear-item","index":index,"item":u32::from(c.item.slot_id())})
                }
                ItemReaction::ClearUfo => json!({"op":"clear-item","index":index,"item":3}),
                ItemReaction::ForceZone { life_ms, .. } => {
                    json!({"op":"force-zone","index":index,"life":life_ms,"at":now})
                }
                // Reverse only changes player input. Route drivers have none.
                ItemReaction::Reverse { .. } => return Ok(()),
                ItemReaction::AreaUfo { .. }
                | ItemReaction::LockdownDrag(Some(_))
                | ItemReaction::Drag { .. }
                | ItemReaction::Shrink { .. } => {
                    json!({"op":"item","index":index, "item":u32::from(c.item.slot_id()),"at":now,"until":c.end,
                    "phase":c.phase,"eventId": c.id })
                }
                ItemReaction::Hit {
                    motion: Some((scene, node)),
                    spin,
                    ..
                } => {
                    if actor["itemActive"] == false {
                        c.end = now;
                        return Ok(());
                    }
                    let basis = std::array::from_fn(|i| vec3(&actor["rotation"][i]));
                    let anchor =
                        Driver::kart_anchor_from_client(vec3(&actor["position"]), basis, !spin);
                    c.impact_anchor = Some(anchor);
                    json!({"op":"affect","index":index,"effect":{
                        "at":c.impact,"until":c.end,"scene":scene,"node":node,
                        "banana":spin,"anchor":anchor,"fall":true
                    }})
                }
                ItemReaction::Hit { motion: None, .. } => {
                    json!({"op":"stop","index":index,"item":u32::from(c.item.slot_id()),"at":now,"until":c.end})
                }
                _ => return Err("Invalid story hit reaction".into()),
            };
            s.engine
                .story_fleet_command(fleet, &op.to_string())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// An accepted steering escape can release the physical effect between host
/// ticks. Retire only the local hit; the area blast and remote hits keep running.
pub(crate) fn update<E: RaceEngine>(
    s: &mut NativeSession<E>,
    casts: &mut [Cast],
    now: u32,
) -> Result<(), String> {
    for c in casts.iter_mut().filter(|c| {
        c.target == 0
            && c.is_anchored_hit()
            && c.end > now
            && c.phase == "hit"
            && WaterEscape::for_item(c.item.hit_id()).is_some()
    }) {
        if s.engine
            .story_item_reaction(s.session, s.race, ItemReaction::Observe)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            c.end = now;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use game::test_fixtures::{fixed_destination, racer};
    use game::{stuns, Item};
    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn pack_target_tracks_cover_all_lifting_and_spinning_hits() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        let mut bank = RaceItems::field(
            &mut client,
            "village_R01",
            "dragonSaberX",
            1,
            &[[1e5; 3]],
            false,
        )?;
        bank.load_all_gear(&mut client)?;
        let mut checked = BTreeSet::new();
        for name in bank.rules.defs.keys() {
            if !Item::parse(name).is_some_and(stuns) {
                continue;
            }
            let has_motion = bank.motion.0.get(name).is_some_and(|m| m.has_track("hit"));
            assert_eq!(
                has_motion,
                !matches!(name.as_str(), "barricade" | "talisman" | "thunderbolt"),
                "unexpected firedkart coverage for {name}"
            );
            checked.insert(name.as_str());
        }
        for name in [
            "rocket",
            "banana",
            "mine",
            "waterBomb",
            "waterFly",
            "barricade",
            "talisman",
            "thunderbolt",
        ] {
            assert!(checked.contains(name), "{name} was never covered");
        }
        for name in [
            "rocket",
            "guideRocket",
            "cokeRocket",
            "cokeRocketWorldCup",
            "blockRocket",
            "randomRocket",
            "lockdownRocket",
        ] {
            assert!(
                bank.motion.0[name].has_track("small"),
                "{name} missing balloon reaction"
            );
        }
        Ok(())
    }

    // Script the incoming contact separately from the mission's own inventory.
    // The opponent, clock offset, movement, and race-host dispatch are real.
    #[test]
    #[ignore = "requires P3563"]
    fn npc_area_deadline_uses_race_time() -> Result<(), String> {
        let once = ex_route_with_contact(false, false)?;
        let refreshed = ex_route_with_contact(true, false)?;
        let with_emp = ex_route_with_contact(true, true)?;
        assert_eq!(refreshed, with_emp);
        assert_eq!(once[0], refreshed[0]);
        assert!(once[1] > refreshed[1]);
        Ok(())
    }

    const START: u32 = 4512;

    fn running_mission(level: &str) -> Result<crate::HeadlessSession, String> {
        running_mission_at(level, START)
    }

    fn running_mission_at(level: &str, start: u32) -> Result<crate::HeadlessSession, String> {
        let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        let mut m = pack.story_mission(level)?;
        pack.prepare_story_kart(&mut m, "solid4")?;
        let mut race = crate::Race::load_from_pack(
            pack.with_records(crate::Records::Disabled),
            &m.track,
            "solid4",
            "taki",
            crate::RaceOptions::new(m.laps),
            None,
            None,
            &mut |_| {},
        )?;
        race.attach_story(m)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for step in 0..=start / 16 {
            s.advance(f64::from(step * 16), &[])?;
            m.update(&mut s)?;
        }
        assert_eq!(
            (s.last.time_ms as u32, s.last.elapsed_ms as u32),
            (10000 + start, start - 3000)
        );
        Ok(s)
    }

    #[test]
    #[ignore = "requires P3563"]
    fn local_water_hit_rejects_overlap_and_releases_only_after_escape() -> Result<(), String> {
        let mut s = running_mission("Castle_Episode1:5:0")?;
        let now = s.last.elapsed_ms as u32;
        let (mut game, rules, cars) = game::test_fixtures::water_fly_hit()?;
        let mut rejected = game.clone();
        let mut motion = Reactions::default();
        let id = s.story_fleet.unwrap();
        motion.hit(&mut s, id, &mut game.casts[0], now, &[])?;
        assert!(game.casts[0].impact_anchor.is_some());
        motion.hit(&mut s, id, &mut rejected.casts[0], now, &[])?;
        assert_eq!(rejected.casts[0].end, now);
        assert!(rejected.casts[0].impact_anchor.is_none());
        rejected.tick(&rules, &cars, now, 94, 0, fixed_destination)?;
        assert_eq!(rejected.cars[0].hit_until, 188);

        // Seven presses alone cannot release a fly before half its remaining life.
        for step in 1..=47 {
            let edges = [true, false].map(|down| crate::InputEdge {
                action: step % 2,
                down,
            });
            s.advance(
                f64::from(START + step * 16),
                if step <= 7 { &edges } else { &[] },
            )?;
            let time = s.last.elapsed_ms as u32;
            update(&mut s, &mut game.casts, time)?;
            game.tick(
                &rules,
                &cars,
                time,
                u64::from(time / 16),
                0,
                fixed_destination,
            )?;
            assert_eq!(game.cars[0].hit_until != 0, step < 47);
        }
        assert!(game.casts.is_empty());
        Ok(())
    }

    // Load real definitions, with pickups placed outside the scripted field.
    fn scripted_items(count: usize, teams: bool, items: &[Item]) -> Result<RaceItems, String> {
        let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1; count],
            &[[1000.; 3]],
            teams,
            Purpose::Story,
        )?;
        bank.load_items(
            &mut client,
            items.iter().map(|item| item.name().into()).collect(),
        )?;
        Ok(bank)
    }

    fn devil_hit(rules: &game::ItemRules, item: Item, now: u32) -> Result<Cast, String> {
        let mut cars = [racer(0, 0.), racer(1, 20.)];
        let mut game = ItemState::new(2, rules.cubes.len(), 42);
        game.cars[0].slot = Some(item);
        let mut tick = |at: u32, pressed| {
            cars[0].pressed = pressed;
            game.tick(rules, &cars, at, u64::from(at / 16), 0, fixed_destination)
        };
        tick(now - rules.defs[item.name()].life("pre"), true)?;
        let actions = tick(now, false)?;
        let [Action::Impact(index)] = actions.as_slice() else {
            panic!("missing {item:?} impact")
        };
        let c = game.casts.swap_remove(*index);
        assert_eq!(
            (c.item, c.target, c.phase),
            (item, 1, "hit")
        );
        assert!(c.end > now);
        Ok(c)
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn npc_devil_hits_preserve_route_and_ex_driving() -> Result<(), String> {
        let mut bank = scripted_items(2, false, &[Item::Devil, Item::NewDevil])?;
        let duration = |item: Item| bank.rules.defs[item.name()].affect_ms;
        let window = duration(Item::Devil).max(duration(Item::NewDevil)) + 32;
        for level in ["Castle_Episode1:5:0", "chapter_tomb:10:0"] {
            let mut baseline = Vec::new();
            for attack in [None, Some(Item::Devil), Some(Item::NewDevil)] {
                let mut s = running_mission(level)?;
                let id = s.story_fleet.unwrap();
                let now = s.last.elapsed_ms as u32;
                if let Some(item) = attack {
                    let mut c = devil_hit(&bank.rules, item, now)?;
                    bank.motion.0.get_mut(c.item.name()).unwrap().hit(
                        &mut s,
                        id,
                        &mut c,
                        now,
                        &[json!({})],
                    )?;
                }
                for (step, delta) in (16..=window).step_by(16).enumerate() {
                    let raw = s
                        .engine
                        .story_fleet_command(
                            id,
                            &json!({"op":"story-tick","time":now+delta}).to_string(),
                        )
                        .map_err(|e| e.to_string())?;
                    let reply: Value = serde_json::from_str(&raw).unwrap();
                    let npc = &reply["result"][0];
                    let sample = (
                        npc["route"]["distance"].as_f64().unwrap(),
                        npc["position"].clone(),
                        npc["rotation"].clone(),
                        npc["speed"].as_f64().unwrap(),
                    );
                    if attack.is_none() {
                        baseline.push(sample);
                    } else {
                        assert_eq!(sample, baseline[step], "{level} {attack:?} +{delta}ms");
                    }
                }
            }
            assert_ne!(baseline.first().unwrap().0, baseline.last().unwrap().0);
        }
        Ok(())
    }

    fn first_npc(s: &mut crate::HeadlessSession, cmd: Value) -> Result<Value, String> {
        let raw = s
            .engine
            .story_fleet_command(s.story_fleet.unwrap(), &cmd.to_string())
            .map_err(|e| e.to_string())?;
        let reply: Value = serde_json::from_str(&raw).unwrap();
        Ok(reply["result"][0].clone())
    }

    // Script contacts using real definitions, then translate them to mission time.
    fn scripted_hit(
        bank: &mut RaceItems,
        s: &mut crate::HeadlessSession,
        item: Item,
        now: u32,
        npc: &Value,
    ) -> Result<Value, String> {
        let mut cars = [racer(0, 0.), racer(1, 20.), racer(2, 40.)];
        cars[1].parameters = npc_parameters(npc);
        if item == Item::Ufo {
            cars[2] = racer(2, -20.);
        }
        let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
        cars[0].pressed = true;
        game.cars[0].slot = Some(item);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        if matches!(
            item,
            Item::Oil | Item::Banana | Item::Siren | Item::SirenShield
        ) {
            cars[1] = Racer {
                parameters: cars[1].parameters,
                ..racer(1, -2.)
            };
        }
        let at = match item {
            Item::Snowman
            | Item::Ufo
            | Item::TigerRocket
            | Item::DinoClawRocket
            | Item::DeliveryRocket
            | Item::PantherRocket
            | Item::HoneyBee => game.casts[0].impact.div_ceil(16) * 16,
            Item::Siren | Item::SirenShield => 16,
            Item::Oil | Item::Banana => {
                game.tick(&bank.rules, &cars, 496, 31, 0, fixed_destination)?;
                512
            }
            _ => unreachable!(),
        };
        let actions = game.tick(
            &bank.rules,
            &cars,
            at,
            u64::from(at / 16),
            0,
            fixed_destination,
        )?;
        let [Action::Impact(index)] = actions.as_slice() else {
            panic!("missing {item:?} impact")
        };
        let c = &mut game.casts[*index];
        assert_eq!((c.target, c.phase), (1, "hit"));
        c.end = now + (c.end - at);
        bank.motion.0.get_mut(c.item.name()).unwrap().hit(
            s,
            s.story_fleet.unwrap(),
            c,
            now,
            std::slice::from_ref(npc),
        )?;
        first_npc(s, json!({"op":"story-tick","time":now+16}))
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn npc_route_ufo_and_rockets_limit_speed_without_stopping() -> Result<(), String> {
        let items = [
            Item::Ufo,
            Item::TigerRocket,
            Item::DinoClawRocket,
            Item::DeliveryRocket,
            Item::PantherRocket,
            Item::HoneyBee,
        ];
        let mut bank = scripted_items(3, false, &items)?;
        for item in items {
            let mut s = running_mission("Castle_Episode1:5:0")?;
            let mut now = s.last.elapsed_ms as u32;
            // Reach the authored cruise speed before applying the hit.
            let mut npc = first_npc(&mut s, json!({"op":"observe"}))?;
            let mut cruising = false;
            for _ in 0..320 {
                now += 16;
                let next = first_npc(&mut s, json!({"op":"story-tick","time":now}))?;
                cruising = next["speed"] == npc["speed"] && next["speed"].as_f64().unwrap() > 0.;
                npc = next;
                if cruising {
                    break;
                }
            }
            assert!(cruising, "NPC did not reach cruise speed");
            let after = scripted_hit(&mut bank, &mut s, item, now, &npc)?;
            assert_eq!(after["itemActive"], true);
            assert_ne!(after["position"], npc["position"]);
            assert_eq!(
                after["speed"].as_f64().unwrap(),
                npc["speed"].as_f64().unwrap() * 0.5,
                "{item:?}"
            );
        }
        Ok(())
    }

    // Dispatch the first NPC's real impact without changing the scripted item's clock.
    fn npc_impact(game: &ItemState, actions: &[Action], phase: &str, at: u32, now: u32) -> Cast {
        let mut c = actions
            .iter()
            .find_map(|action| match action {
                Action::Impact(i) if game.casts[*i].target == 1 => Some(game.casts[*i].clone()),
                _ => None,
            })
            .expect("missing impact on first NPC");
        assert_eq!(c.phase, phase);
        assert!(c.end > at);
        c.end = now + (c.end - at);
        c
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn npc_route_area_and_lockdown_preserve_ordinary_driving() -> Result<(), String> {
        use Item::{AreaUfo, BlockRocket, LockdownRocket};
        let mut bank = scripted_items(3, false, &[AreaUfo, BlockRocket, LockdownRocket])?;
        let mut baseline = Vec::new();
        for attack in [
            None,
            Some((AreaUfo, "hit")),
            Some((AreaUfo, "bonus")),
            Some((AreaUfo, "area")),
            Some((LockdownRocket, "sub")),
            Some((BlockRocket, "sub")),
        ] {
            let mut s = running_mission("Castle_Episode1:5:0")?;
            let now = s.last.elapsed_ms as u32;
            let npc = first_npc(&mut s, json!({"op":"observe"}))?;
            assert_ne!(npc["ex"], true);
            if let Some((item, phase)) = attack {
                // The area UFO follows the leader. Rockets aim at the nearer kart.
                let mut cars = [
                    racer(0, 0.),
                    racer(1, 22.),
                    racer(2, if phase == "area" { 24. } else { 20. }),
                ];
                cars[1].parameters = npc_parameters(&npc);
                bank.rules.gear[1].lucci_ufo = if phase == "bonus" { 100 } else { 0 };
                let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
                game.cars[0].slot = Some(item);
                cars[0].pressed = true;
                game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
                cars[0].pressed = false;
                let mut tick = |at: u32| {
                    game.tick(
                        &bank.rules,
                        &cars,
                        at,
                        u64::from(at / 16),
                        0,
                        fixed_destination,
                    )
                };
                let mut actions = tick(1504)?;
                let at = if phase == "sub" {
                    actions = tick(2016)?;
                    2016
                } else {
                    1504
                };
                let mut c = npc_impact(&game, &actions, phase, at, now);
                assert_eq!(c.item, item);
                let fleet = s.story_fleet.unwrap();
                bank.motion
                    .0
                    .get_mut(c.item.name())
                    .unwrap()
                    .hit(&mut s, fleet, &mut c, now, &[npc])?;
            }
            for (step, delta) in (16..=3040).step_by(16).enumerate() {
                let o = first_npc(&mut s, json!({"op":"story-tick","time":now+delta}))?;
                let sample = (
                    o["position"].clone(),
                    o["velocity"].clone(),
                    o["speed"].clone(),
                    o["route"]["distance"].clone(),
                );
                if attack.is_none() {
                    baseline.push(sample);
                } else {
                    assert_eq!(sample, baseline[step], "{attack:?} +{delta}ms");
                }
            }
        }
        assert_ne!(baseline.first(), baseline.last());
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn npc_ex_lockdown_coasts_until_special_shield_releases_it() -> Result<(), String> {
        let items = [Item::LockdownRocket, Item::BlockRocket];
        let mut bank = scripted_items(3, false, &items)?;
        // Sample both sides of the booster cap. This mission has base speed 45 and
        // acceleration 32, so a full launch reaches 81 before the booster takes over.
        for (start, item) in [3504, START]
            .into_iter()
            .flat_map(|start| items.map(|item| (start, item)))
        {
            let mut s = running_mission_at("chapter_tomb:10:0", start)?;
            let now = s.last.elapsed_ms as u32;
            let mut npc = first_npc(&mut s, json!({"op":"observe"}))?;
            assert_eq!(npc["ex"], true);
            let speed = npc["speed"].as_f64().unwrap();
            assert!(speed > 0.);
            let mut cars = [racer(0, 0.), racer(1, 22.), racer(2, 20.)];
            cars[1].parameters = npc_parameters(&npc);
            let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
            game.cars[0].slot = Some(item);
            cars[0].pressed = true;
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[0].pressed = false;
            game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
            assert_eq!(
                (game.casts[0].target, game.casts[0].phase),
                (2, "countdown")
            );
            for (delta, phase) in [(0, "sub"), (32, "empSpecial")] {
                if delta != 0 {
                    game.cars[1].special_shield_until = 200;
                }
                let at = 2016 + delta;
                let actions = game.tick(
                    &bank.rules,
                    &cars,
                    at,
                    u64::from(at / 16),
                    0,
                    fixed_destination,
                )?;
                let mut c = npc_impact(&game, &actions, phase, at, now + delta);
                let fleet = s.story_fleet.unwrap();
                bank.motion.0.get_mut(c.item.name()).unwrap().hit(
                    &mut s,
                    fleet,
                    &mut c,
                    now + delta,
                    std::slice::from_ref(&npc),
                )?;
                let before = npc["position"].clone();
                npc = first_npc(&mut s, json!({"op":"story-tick","time":now+delta+16}))?;
                assert_ne!(npc["position"], before);
                assert_eq!(npc["state"]["accelerationEasedFactor"], 1.);
                if delta == 0 {
                    assert_eq!(npc["speed"], speed);
                    first_npc(
                        &mut s,
                        json!({"op":"boost","index":0,"time":now+16,"life":500}),
                    )?;
                    npc = first_npc(&mut s, json!({"op":"story-tick","time":now+32}))?;
                    assert_eq!(npc["speed"], speed);
                } else {
                    assert_eq!(npc["state"]["boosting"], true);
                    let after = npc["speed"].as_f64().unwrap();
                    if start == START {
                        assert_eq!(speed, 81.);
                        assert_eq!(after, speed);
                    } else {
                        assert!(speed < 67.5);
                        assert!(
                            (after - speed - 32. * 1.3 * 0.016).abs() < 1e-5,
                            "{speed} -> {after}"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn npc_ex_oil_and_snowman_hits_reach_the_driver() -> Result<(), String> {
        let mut s = running_mission("chapter_tomb:10:0")?;
        let mut bank = scripted_items(3, false, &[Item::Oil, Item::Snowman])?;
        let now = s.last.elapsed_ms as u32;
        let npc = first_npc(&mut s, json!({"op":"observe"}))?;
        let slowed = scripted_hit(&mut bank, &mut s, Item::Oil, now, &npc)?;
        assert_eq!(slowed["state"]["accelerationEasedFactor"], 0.5);
        let shrunk = scripted_hit(&mut bank, &mut s, Item::Snowman, now + 16, &slowed)?;
        assert_eq!(shrunk["state"]["accelerationEasedFactor"], 0.25);
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn npc_contact_drag_keeps_ex_moving_but_ordinary_spins_stop() -> Result<(), String> {
        let items = [Item::Banana, Item::Siren, Item::SirenShield, Item::Oil];
        let mut bank = scripted_items(3, false, &items)?;
        for (level, ex) in [("chapter_tomb:10:0", true), ("Castle_Episode1:5:0", false)] {
            for item in items {
                let mut s = running_mission(level)?;
                let now = s.last.elapsed_ms as u32;
                let npc = first_npc(&mut s, json!({"op":"observe"}))?;
                assert_eq!(npc["ex"] == true, ex);
                let after = scripted_hit(&mut bank, &mut s, item, now, &npc)?;
                let moving = ex || item == Item::Oil;
                assert_eq!(after["itemActive"], moving, "{level} {item:?}");
                assert_eq!(
                    after["speed"].as_f64().unwrap() > 0.,
                    moving,
                    "{level} {item:?}"
                );
                if ex {
                    assert_eq!(after["state"]["accelerationEasedFactor"], 0.5, "{item:?}");
                    assert_ne!(after["position"], npc["position"]);
                }
            }
        }
        Ok(())
    }

    fn ex_route_with_contact(refresh: bool, emp: bool) -> Result<[f64; 2], String> {
        let mut s = running_mission("chapter_tomb:10:0")?;
        let id = s.story_fleet.unwrap();
        let now = s.last.elapsed_ms as u32;
        let mut bank = scripted_items(3, true, &[Item::AreaUfo, Item::Emp])?;
        assert!(matches!(
            bank.motion
                .command(Item::AreaUfo, "area", s.last.time_ms as u32, 1000),
            openkart_simulation::race_driver::ItemReaction::AreaUfo { until: 15512 }
        ));
        let mut cars = [racer(0, 20.), racer(1, 18.), racer(2, 0.)];
        cars[0].team = Some(1);
        cars[1].team = Some(1);
        cars[2].team = Some(2);
        let mut game = ItemState::new(3, 1, 42);
        cars[2].pressed = true;
        game.cars[2].slot = Some(Item::AreaUfo);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[2].pressed = false;
        let mut samples = [0.; 2];
        let mut deadline = 0;
        let mut received_emp = false;
        for delta in (0..=1920).step_by(16) {
            let time = now + delta;
            if delta != 0 {
                s.advance(f64::from(START + delta), &[])?;
                assert_eq!(s.last.elapsed_ms as u32, time);
                let raw = s
                    .engine
                    .story_fleet_command(id, &json!({"op":"story-tick","time":time}).to_string())
                    .map_err(|e| e.to_string())?;
                let reply: Value = serde_json::from_str(&raw).unwrap();
                let o = &reply["result"][0];
                if time < deadline {
                    assert_eq!(o["ex"], true);
                    assert_eq!(o["state"]["accelerationEasedFactor"], 0.5);
                } else if deadline != 0 {
                    assert!(o["state"]["accelerationEasedFactor"].as_f64().unwrap() > 0.5);
                }
                if let Some(i) = [2504, 3432].iter().position(|&n| n == time) {
                    samples[i] = o["route"]["distance"].as_f64().unwrap();
                }
            }
            if delta == 16 && emp {
                game.cars[0].slot = Some(Item::Emp);
            }
            cars[0].pressed = delta == 16 && emp;
            cars[1].pos[2] = if delta == 0 || refresh && delta == 240 {
                18.
            } else {
                0.
            };
            let actions = game.tick(
                &bank.rules,
                &cars,
                time,
                u64::from(time / 16),
                0,
                fixed_destination,
            )?;
            for action in actions {
                let Action::Impact(index) = action else {
                    continue;
                };
                let c = &mut game.casts[index];
                if c.target != 1 {
                    continue;
                }
                if c.item == Item::Emp {
                    received_emp = true;
                } else {
                    assert_eq!(c.phase, "area");
                    deadline = time + 1000;
                    assert_eq!(c.end, deadline);
                }
                bank.motion
                    .0
                    .get_mut(c.item.name())
                    .unwrap()
                    .hit(&mut s, id, c, time, &[json!({})])?;
            }
        }
        assert_eq!(received_emp, emp);
        assert_eq!(deadline, if refresh { 2752 } else { 2512 });
        Ok(samples)
    }
}

use super::*;
use game::{Item::*, Outcome};

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn story_npc_schedule_keeps_the_players_pool_separate_in_both_packs() -> Result<(), String> {
    for version in [872, 3563] {
        let path = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        // Both packs spell Shield as Shild here. Only the player pool normalizes it.
        let items = pack.story_mission("chapter_nymph:17:0")?.items.unwrap();
        assert!(items.bank.rules.draws.names().any(|name| name == "shield"));
        let ai = items.game.story_ai.unwrap();
        assert_eq!(
            ai.items().collect::<Vec<_>>(),
            [Ufo, WaterFly, Rocket, WaterBomb]
        );

        if version == 872 {
            continue;
        }
        // Omitted isAiItemFree defaults to true, even for a shorter player list.
        let free = pack.story_mission("mecha_3:9:0")?.items.unwrap();
        assert_eq!(free.game.story_ai, Some(game::StoryAi::new(4, true, "")));
        assert!(!free.bank.rules.draws.names().any(|name| name == "mine"));
        // A disabled schedule still selects the zero-capacity NPC path.
        let disabled = pack.story_mission("chapter3:5:0")?.items.unwrap();
        assert_eq!(disabled.game.story_ai.unwrap().items().count(), 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_stage_items() -> Result<(), String> {
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (level, cases) in [
        ("chapter3:5:0", &[(19, true, None)][..]),
        (
            "chapter_tomb:10:0",
            &[
                (19, false, Some(Rocket)),
                (23, false, Some(WaterFly)),
                (22, false, Some(Booster)),
                (19, true, Some(Booster)),
                (1, false, None),
            ][..],
        ),
        (
            "chapter_fengshen2:13:0",
            &[(19, false, Some(Rocket)), (115, false, Some(WaterFly))][..],
        ),
        ("mecha_3:9:0", &[(26, true, Some(Shield))][..]),
    ] {
        let (mut pack, catalog) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        let mut m = pack.story_mission(level)?;
        let model = catalog.resolve_item(
            crate::AssetKind::Kart,
            &crate::EquipmentItem::Id(m.kart.unwrap()),
        )?;
        pack.prepare_story_kart(&mut m, &model)?;
        let mut race = crate::Race::load_from_pack(
            pack.with_records(crate::Records::Disabled),
            &m.track,
            &model,
            "taki",
            crate::RaceOptions::new(m.laps),
            None,
            None,
            &mut |_| {},
        )?;
        race.attach_story(m)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for tick in 0..=188 {
            s.advance(f64::from(tick * 16), &[])?;
            m.update(&mut s)?;
        }
        assert_eq!(s.last.elapsed_ms, 8.);
        let id = s.story_fleet.unwrap();
        let raw = s
            .engine
            .story_fleet_command(id, r#"{"op":"story-tick","time":24}"#)
            .map_err(|e| e.to_string())?;
        let mut reply: Value = serde_json::from_str(&raw).unwrap();
        let others = reply["result"].as_array_mut().unwrap();
        let items = m.items.as_mut().unwrap();
        // Preserve the loaded fleet poses and definitions. Force one box
        // contact outside the player's aim cone and control only race order.
        if others.len() == 2 {
            others[1]["route"]["distance"] = json!(s.last.continuous_distance - 60.);
        }
        let [x, y, z] = vec3(&others[0]["position"]);
        items.bank.rules.cubes.fill([1e6; 3]);
        items.bank.rules.cubes[0] = [x, z, -y];
        s.last.position = [1e4; 3];
        for &(seed, leading, expected) in cases {
            items.reset();
            let mut stats = Stats::default();
            let inventory = (!level.starts_with("chapter3")).then_some(Magnet);
            s.item_parameters = Ok(game::ItemParameters::new(
                if leading { 1. } else { 3. },
                640.,
                960.,
            )?);
            others[0]["route"]["distance"] =
                json!(s.last.continuous_distance + if leading { 120. } else { -120. });
            for now in [8, 24, 40, 3008, 3016, 3032] {
                s.last.elapsed_ms = f64::from(now);
                if now == 40 {
                    items.game.cars[1].slot = inventory;
                    items.game.cars[0].slot = Some(Rocket);
                    s.story_use = true;
                }
                if now == 3008 {
                    items.game.rng = seed;
                }
                items.step(&mut s, id, others, true, &mut stats)?;
                if now == 3008 || (now == 3016 && level.starts_with("chapter3")) {
                    assert_eq!(items.game.rng, seed);
                }
                assert_eq!(stats.input_masks, (u8::from(now == 40), 0));
                assert!(items.game.ready[0] > items.game.step);
                assert_eq!(items.game.capacity[1], 0);
                assert_eq!(items.game.capacity[0], if leading { 1 } else { 3 });
                assert_eq!(
                    items.game.cars[1].slot,
                    if now < 40 { None } else { inventory }
                );
                assert_eq!(items.game.cars[0].slot, None);
                let cast = expected.filter(|_| now == 3016);
                assert_eq!(
                    stats.npc_boost,
                    cast.filter(|&i| i == Booster).map(|_| (1, 3000))
                );
                let events = items
                    .game
                    .events
                    .iter()
                    .map(|e| (e.owner, e.target, e.item, e.outcome))
                    .collect::<Vec<_>>();
                if now == 40 {
                    assert_eq!(events, [(0, 0, Rocket, Outcome::Miss)]);
                } else if let Some(item) = cast {
                    let target = match item {
                        Rocket => 0,
                        WaterFly if others.len() == 2 => 2,
                        WaterFly => 0,
                        _ => 1,
                    };
                    assert_eq!(
                        events,
                        [(1, target, item, Outcome::Cast)],
                        "{level} seed {seed}"
                    );
                    eprintln!("{level} seed {seed} leading {leading} at {now} {events:?}");
                } else {
                    assert!(events.is_empty(), "{level} at {now}: {events:?}");
                }
            }
            assert_eq!(stats.ai_used, u32::from(expected.is_some()));
            if matches!(expected, Some(Rocket | WaterFly)) {
                let impact = items
                    .game
                    .casts
                    .iter()
                    .find(|c| c.owner == 1)
                    .unwrap()
                    .impact;
                s.last.elapsed_ms = f64::from(impact);
                items.step(&mut s, id, others, true, &mut stats)?;
                let target = if expected == Some(WaterFly) && others.len() == 2 {
                    2
                } else {
                    0
                };
                assert_eq!(
                    impact,
                    if expected == Some(WaterFly) {
                        5016
                    } else {
                        4516
                    }
                );
                assert!(items.game.events.iter().any(|e| e.owner == 1
                    && e.target == target
                    && Some(e.item) == expected
                    && e.outcome == Outcome::Hit));
                eprintln!("{level} impact {impact} {:?}", items.game.events);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_cubes_keep_their_own_prize_across_ranks_and_respawns() -> Result<(), String> {
    use game::test_fixtures::{fixed_destination, racer};
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
    for team in [false, true] {
        let (_, draws) = crate::item_tables::field_pool(pack.prepared.as_mut().unwrap(), team)?;
        assert_eq!(draws.names().any(|s| s == Angel.name()), team);
        assert!(!draws.tiers[0].iter().any(|s| s == Booster.name()));
        assert!(draws.tiers[3].iter().any(|s| s == Booster.name()));
    }

    let mut items = pack.story_mission("chapter2:19")?.items.unwrap();
    assert_eq!(items.cube_pool.len(), 8);
    assert_eq!(items.bank.rules.karts.len(), 4);
    items.bank.rules.cubes = vec![[1e6; 3]; 10];
    for (cube, expected) in [(3, Angel), (8, Booster)] {
        items.bank.rules.cubes[cube] = [0.; 3];
        items.reset();
        let mut step = 1;
        for rank in 1..=4 {
            let cars: [_; 4] = std::array::from_fn(|i| {
                racer(
                    i as u8,
                    if i < rank {
                        600. * i as f64
                    } else {
                        -600. * i as f64
                    },
                )
            });
            items.game.cars[0] = Default::default();
            items.game.rng = rank as u32 * 103;
            items.game.tick(
                &items.bank.rules,
                &cars,
                16 * step as u32,
                step,
                0,
                fixed_destination,
            )?;
            assert_eq!(items.game.cars[0].slot, Some(expected));
            assert!(items.game.ready[cube] > step);
            step = items.game.ready[cube];
        }
        items.bank.rules.cubes[cube] = [1e6; 3];
    }
    Ok(())
}

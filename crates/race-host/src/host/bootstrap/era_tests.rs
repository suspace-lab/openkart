use super::*;
use crate::{EquipmentItem, EquipmentSlot, Race, RaceEquipmentSelection, RaceOptions, Region};
use openkart_race_engine::HeadlessRaceHost;
use std::path::PathBuf;

#[test]
fn graded_identity_is_not_rebound_by_a_display_overlay() {
    let row = |id: &str, grade: &str| {
        std::sync::Arc::new(json!({
            "children":[{"name":"kart","attributes":[
                {"name":"name","value":"sample"},
                {"name":"id","value":id},
                {"name":"engineGrade","value":grade}
            ]}]
        }))
    };
    for overlay in [row("10", "3"), row("20", "3")] {
        let tables = [row("10", "4"), overlay];
        assert_eq!(
            crate::assets::registered_kart(tables.iter().map(AsRef::as_ref), "Sample"),
            Some((10, "sample", 4))
        );
        assert_eq!(
            item_identity_from_tables(&tables, "kart", "sample").unwrap(),
            Some((10, "sample".into()))
        );
    }
}

fn pack() -> PathBuf {
    PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_cn_displaced_registrations_accept_matching_catalog_ids() -> Result<(), String> {
    let data = pack();
    let (mut pack, _) = crate::RacePack::discover_for_race(
        &data,
        Region::Cn,
        Some(["village_R01", "tank1", "bazzi"]),
        &mut |_| {},
    )?;
    for (model, id, grade) in [
        ("bike41", 687, Some(4)),
        ("blackShark3", 585, None),
        ("flubber8", 622, Some(4)),
        ("league3", 861, Some(4)),
        ("sheffer4", 641, Some(4)),
        ("sheffer4", 676, Some(4)),
        ("tank1", 571, Some(3)),
    ] {
        let tuning = pack
            .tuning(model, id)
            .unwrap_or_else(|e| panic!("{model}/{id}: {e}"));
        assert_eq!((tuning.kart_item_id, tuning.grade), (id, grade), "{model}");
        let selection = RaceEquipmentSelection {
            kart_item_id: Some(id),
            ..Default::default()
        };
        let equipment = crate::host::race_equipment::resolve(
            pack.prepared.as_mut().unwrap(),
            model,
            crate::RaceMode::TimeAttack,
            selection.clone(),
        )
        .unwrap_or_else(|e| panic!("{model}/{id}: {e}"));
        assert_eq!(
            (equipment.item_id, equipment.engine_grade),
            (id, grade),
            "{model}"
        );
        let track = "village_R01";
        let character = "bazzi";
        let (race_pack, _) = crate::RacePack::discover_for_race(
            &data,
            Region::Cn,
            Some([track, model, character]),
            &mut |_| {},
        )?;
        let mut race = Race::load_from_pack(
            race_pack.with_records(crate::Records::Disabled),
            track,
            model,
            character,
            RaceOptions::new(1),
            Some(selection),
            None,
            &mut |_| {},
        )
        .unwrap_or_else(|e| panic!("loading {model}/{id}: {e}"));
        assert_eq!(race.effective_kart_item_id(), Some(id), "{model}");
        let client = &mut race.legacy_mut()?.pack.take_client()?;
        let boot = race
            .bootstrap(
                &mut HeadlessRaceHost::new(),
                client,
                race.legacy()?.visuals.as_ref().unwrap(),
                0,
                true,
                None,
                &mut [],
            )
            .unwrap_or_else(|e| panic!("assembling {model}/{id}: {e}"));
        // Black Shark's CN row omits the grade. The model's base row supplies grade 4.
        assert_eq!(boot.engine_grade, grade.unwrap_or(4), "{model}");
    }
    assert!(pack
        .validate_garage(
            "tank1",
            RaceEquipmentSelection {
                kart_item_id: Some(572),
                ..Default::default()
            }
        )
        .is_err());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_cn_cosmetics_keep_selected_kart_with_conflicting_registration() -> Result<(), String> {
    let track = "village_R01";
    let model = "sheffer4";
    let character = "bazzi";
    let (pack, _) = crate::RacePack::discover_for_race(
        &pack(),
        Region::Cn,
        Some([track, model, character]),
        &mut |_| {},
    )?;
    let race = Race::load_from_pack(
        pack.with_records(crate::Records::Disabled),
        track,
        model,
        character,
        RaceOptions::new(1),
        Some(RaceEquipmentSelection {
            kart_item_id: Some(676),
            head_band_id: Some(EquipmentItem::Id(7)),
            ..Default::default()
        }),
        None,
        &mut |_| {},
    )?;
    assert_eq!(race.effective_kart_item_id(), Some(676));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_cn_headbands_without_authored_chance_load_decorations() -> Result<(), String> {
    let mut client = Client::open_race(pack(), Region::Cn)?;
    for id in [1, 2, 5, 6, 7] {
        let selection = RaceEquipmentSelection {
            head_band_id: Some(EquipmentItem::Id(id)),
            ..Default::default()
        };
        let (rider, decorations) =
            crate::host::cosmetics::resolve_rider(&mut client, "bazzi", &selection)
                .unwrap_or_else(|e| panic!("headband {id}: {e}"));
        assert_eq!(rider.gear.headband, 0, "headband {id}");
        assert_eq!(decorations.len(), 1, "headband {id}");
        assert_eq!(decorations[0].paths.len(), 4, "headband {id}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
#[cfg(feature = "desktop")]
fn p3563_cn_pets_with_authored_key_order_load_animations() -> Result<(), String> {
    let mut client = Client::open_race(pack(), Region::Cn)?;
    let mut failures = Vec::new();
    for (id, water_bomb, rocket) in [
        (56, Some(40), None),
        (103, None, Some(40)),
        (158, None, Some(20)),
    ] {
        let selection = RaceEquipmentSelection {
            kart_item_id: Some(1170),
            pet_id: Some(EquipmentItem::Id(id)),
            ..Default::default()
        };
        let (rider, _) = crate::host::cosmetics::resolve_rider(&mut client, "bazzi", &selection)?;
        assert_eq!(
            (rider.gear.pet_water_bomb, rider.gear.pet_rocket),
            (water_bomb, rocket)
        );
        let equipment = crate::host::race_equipment::resolve(
            &mut client,
            "dragonSaberX",
            crate::RaceMode::TimeAttack,
            selection,
        )?;
        if let Err(error) = crate::host::race_pet::OrdinaryPetAssets::prepare(
            &mut client,
            &equipment.pet.unwrap(),
            &mut |_, _| Ok(1),
        ) {
            failures.push(format!("pet {id}: {error}"));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}

fn assembled(
    kart: &str,
    era: Era,
    selection: Option<RaceEquipmentSelection>,
) -> Result<(u16, BootstrappedRace, Vec<f64>, PathBuf), String> {
    assembled_at(kart, SpeedGrade::S1, era, selection)
}

fn assembled_at(
    kart: &str,
    speed: SpeedGrade,
    era: Era,
    selection: Option<RaceEquipmentSelection>,
) -> Result<(u16, BootstrappedRace, Vec<f64>, PathBuf), String> {
    let mut options = RaceOptions::new(1);
    options.era = era;
    options.speed = speed;
    let mut race = Race::load_with_equipment(
        &pack(),
        "pirate_I04",
        kart,
        "bazzi",
        options,
        Region::Cn,
        selection,
    )?;
    let identity = race
        .competition
        .record_metadata()
        .unwrap()
        .kart_item_id
        .unwrap();
    assert_eq!(
        race.summary_from_observation(crate::Outcome::TickLimit, &Default::default(), 0)
            .kart_item_id,
        Some(identity)
    );
    assert_eq!(
        race.summary_from_observation(crate::Outcome::TickLimit, &Default::default(), 0)
            .era,
        speed.driving_era(era)
    );
    let client = &mut race.legacy_mut()?.pack.take_client()?;
    let mut host = HeadlessRaceHost::new();
    let boot = race.bootstrap(
        &mut host,
        client,
        race.legacy()?.visuals.as_ref().unwrap(),
        0,
        true,
        None,
        &mut [],
    )?;
    let words = host
        .simulation_read(boot.session, 1, 0, 0, 0, 512)
        .map_err(|e| e.to_string())?;
    Ok((identity, boot, words, race.competition.path()?))
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn era_pack_stock_controls_camera_and_records() -> Result<(), String> {
    let (id, _, modern, modern_path) = assembled("paragon3", Era::Modern, None)?;
    let (_, _, classic, classic_path) = assembled("paragon3", Era::Classic, None)?;
    let (_, _, peak, peak_path) = assembled("paragon3", Era::Peak, None)?;
    let (_, _, auto, auto_path) = assembled("paragon3", Era::Auto, None)?;
    assert_eq!(auto_path, peak_path);
    assert_eq!(auto, peak);
    assert_ne!(auto, modern);
    for speed in [SpeedGrade::Standard, SpeedGrade::Infinite] {
        let (_, _, auto, auto_path) = assembled_at("paragon3", speed, Era::Auto, None)?;
        let (_, _, current, current_path) = assembled_at("paragon3", speed, Era::Modern, None)?;
        let (_, _, _, historical_path) = assembled_at("paragon3", speed, Era::Peak, None)?;
        assert_eq!(auto, current, "{speed:?}");
        assert_eq!(auto_path, current_path);
        assert_ne!(auto_path, historical_path);
    }
    assert_ne!(peak_path, modern_path);
    assert_ne!(peak_path, classic_path);
    assert_ne!(modern_path, classic_path);
    assert_eq!(peak, classic);
    let historical =
        parameters::legacy_stock::stock_fields(Era::Classic, id, "paragon3", 0)?.unwrap();
    let mut client = Client::open_race(pack(), Region::Cn)?;
    let body = load_kart_parameter_tree(&mut client, "kart_/paragon3")?;
    let current = parameters::apply(
        "staticDriverParameters",
        &json!({
            "parameters":body, "engineGrade":3, "version":"cn", "speedType":0, "p3563Launcher":true
        }),
    )?;
    for (index, field) in [
        (72, "forwardAccel"),
        (73, "dragFactor"),
        (312, "startBoosterTimeSpeed"),
    ] {
        assert_eq!(
            modern[index] as f32,
            current["spec"][field].as_f64().unwrap() as f32,
            "{field}"
        );
        assert_eq!(
            classic[index] as f32,
            historical[field].as_f64().unwrap() as f32,
            "{field}"
        );
        assert_ne!(modern[index], classic[index]);
    }
    assert_eq!((classic[340], classic[342], classic[348]), (1., 1., 0.));
    assert_eq!((modern[340], modern[342], modern[348]), (0., 0., 3.));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn era_pack_equipment_preserves_identity_and_grid() -> Result<(), String> {
    let mut client = Client::open_race(pack(), Region::Cn)?;
    let catalog = crate::host::cosmetics::equipment_catalog(&mut client)?;
    let paint = catalog.items(EquipmentSlot::Color)?[0].id;
    for (kart, alias) in [("g3700", 567), ("vulture", 639)] {
        let (id, stock, words, _) = assembled(kart, Era::Peak, None)?;
        let base = client.race_equipment_table(false)?.unwrap();
        let row = crate::assets::kart_in_table(&base, kart).unwrap();
        assert_eq!(id, table_attr(row, "id").unwrap().parse::<u16>().unwrap());
        assert_eq!(
            stock.engine_grade,
            table_attr(row, "engineGrade")
                .unwrap()
                .parse::<u16>()
                .unwrap()
        );
        for color_id in [None, Some(EquipmentItem::Id(paint))] {
            let selection = RaceEquipmentSelection {
                kart_item_id: Some(alias),
                color_id,
                ..Default::default()
            };
            let (actual_id, boot, actual, _) = assembled(kart, Era::Peak, Some(selection))?;
            assert_eq!(actual_id, id);
            assert_eq!(boot.engine_grade, stock.engine_grade);
            assert_eq!(boot.driving_grade, stock.driving_grade);
            assert_eq!(boot.spawn_position, stock.spawn_position);
            assert_eq!(actual, words, "{kart}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn era_pack_placement_sound_is_bound_to_obstacle_handle() -> Result<(), String> {
    let mut client = Client::open_race(pack(), Region::Cn)?;
    let graph = openkart_resources::parse_track(&client.read_track("pirate_I04")?.bytes)?;
    let features =
        track_admission::runtime_features_for_track(&graph, "time-attack", "track_/pirate_I04")?;
    let rows = features["obstacles"].as_array().unwrap();
    let (index, row) = rows
        .iter()
        .enumerate()
        .find(|(_, row)| row["roadSound"].is_string())
        .unwrap();
    assert!(!row["admission"]["bindings"].as_array().unwrap().is_empty());
    let (_, boot, _, _) = assembled("paragon3", Era::Peak, None)?;
    let sounds = &boot.road_sounds[boot.road_sounds.len() - rows.len()..];
    assert_eq!(sounds[index].as_deref(), row["roadSound"].as_str());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn era_pack_stock_rows_are_scoped_to_the_selected_channels() -> Result<(), String> {
    let mut client = Client::open_race(pack(), Region::Cn)?;
    let version = client.resource_version()?;
    let mut configure = |kart: &str, speed, era, mode| {
        let (meta, identity, grade, driving) =
            race_kart_identity(&mut client, kart, version, None, None)?;
        let config = configure_race_kart(
            &mut client,
            &format!("kart_/{kart}"),
            speed,
            era,
            mode,
            version,
            true,
            grade,
            &driving,
            identity.as_ref(),
            None,
            None,
            &Default::default(),
            &meta,
        )?;
        Ok::<_, String>((identity.unwrap().0, config.spec))
    };
    for (kart, era) in [
        ("paragon3", Era::Classic),
        ("monster10", Era::Classic),
        ("volt_ht", Era::Wide),
    ] {
        for speed in [
            SpeedGrade::S1,
            SpeedGrade::S2,
            SpeedGrade::S3,
            SpeedGrade::Standard,
        ] {
            let (id, historical) = configure(kart, speed, era, RaceMode::TimeAttack)?;
            let (_, current) = configure(kart, speed, Era::Modern, RaceMode::TimeAttack)?;
            let (_, peak) = configure(kart, speed, Era::Peak, RaceMode::TimeAttack)?;
            assert_eq!(peak, historical, "{kart} {speed:?}");
            if speed == SpeedGrade::Standard {
                assert_eq!(historical, current);
            } else {
                let row =
                    parameters::legacy_stock::stock_fields(era, id, kart, speed.speed_type())?
                        .unwrap();
                assert_eq!(historical["dragFactor"], row["dragFactor"]);
                assert_ne!(historical["dragFactor"], current["dragFactor"]);
            }
        }
    }
    let (_, timed) = configure(
        "keraunosXUN",
        SpeedGrade::Standard,
        Era::Modern,
        RaceMode::TimeAttack,
    )?;
    let (_, infinite) = configure(
        "keraunosXUN",
        SpeedGrade::Infinite,
        Era::Modern,
        RaceMode::InfiniteBoost,
    )?;
    assert_eq!(timed["useExtendedAfterBoosterMore"], 0.);
    assert_eq!(infinite["useExtendedAfterBoosterMore"], 1.);
    assert!(
        timed["wallCollGaugeMinVelBound"].as_f64().unwrap()
            > infinite["wallCollGaugeMinVelBound"].as_f64().unwrap()
    );
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn pack_recovery_grade_reaches_driver() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for (kart, grade) in [("888Item9", 1.), ("DolphintubeXUN", 2.)] {
        let (_, _, words, _) = assembled_at(kart, SpeedGrade::Standard, Era::Modern, None)?;
        assert_eq!(
            words[openkart_simulation::race_driver::EXTENDED_RECOVERY],
            grade,
            "{kart}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P1141_DATA and OPENKART_TEST_P1616_DATA"]
fn legacy_series_stock_controls_camera_and_record_binding() -> Result<(), String> {
    for (version, model, id, policy, controller, lens, fields) in [
        ("1141", "monster10", 544, Era::Classic, "p1141", 0., 30),
        ("1616", "r8_3", 758, Era::Wide, "p1141-later", 1., 32),
    ] {
        let dir =
            PathBuf::from(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap());
        let catalog = crate::Catalog::load(&dir)?;
        assert!(!catalog.modern_pack());
        assert_eq!(catalog.default_speed(), SpeedGrade::L1);
        let other = crate::Catalog::load_with_region(&dir, Region::Kr)?;
        assert!(other.resolve_speed(Some("s1")).is_err());
        let mut peak = None;
        for (channel, speed, era) in [
            (0, "s1", Era::Auto),
            (0, "s1", Era::Peak),
            (0, "s1", policy),
            (1, "s2", Era::Auto),
            (2, "s3", Era::Auto),
        ] {
            let mut options = RaceOptions::new(1);
            options.speed = catalog.resolve_speed(Some(speed))?;
            options.era = era;
            let selection = (era != Era::Auto).then_some(RaceEquipmentSelection {
                kart_item_id: Some(id),
                ..Default::default()
            });
            let mut prepared = crate::PreparedRace::load_with_equipment(
                &dir,
                "village_R01",
                model,
                "dao",
                options,
                Region::Auto,
                selection,
            )?;
            drop(prepared.rollout()?);
            let race = &prepared.0;
            assert_eq!(race.effective_kart_item_id(), Some(id));
            assert_eq!(
                race.competition.record_metadata().unwrap().kart_item_id,
                Some(id)
            );
            assert_eq!(race.stock_source(), "legacy");
            let path = race.competition.path_in(std::path::Path::new("records"))?;
            assert!(path.to_string_lossy().contains(&format!("p{version}-cn")));
            let legacy = race.legacy()?;
            assert_eq!(legacy.driving_era, policy);
            let (spec, mapped) = legacy
                .preparation
                .as_ref()
                .unwrap()
                .driving_parameters()
                .unwrap();
            let expected =
                parameters::legacy_stock::stock_fields(policy, id, model, channel)?.unwrap();
            assert_eq!(expected.len(), fields);
            for (key, value) in expected {
                assert_eq!(
                    spec[&key].as_f64().unwrap() as f32,
                    value.as_f64().unwrap() as f32,
                    "P{version} {model} {speed} {key}"
                );
            }
            assert_eq!(mapped["inputProfile"], controller);
            assert_eq!(mapped["drivingCameraProfile"], lens);
            if version == "1616" {
                assert_eq!(
                    spec["antiCollideBalance"].as_f64().unwrap() as f32,
                    0.87_f32
                );
            }
            if channel == 0 && era == Era::Auto {
                peak = Some((path, spec.clone(), mapped.clone()));
            } else if let Some((auto_path, auto_spec, auto_mapped)) = &peak {
                assert_eq!(auto_path == &path, era == Era::Peak);
                if channel == 0 {
                    assert_eq!(spec, auto_spec);
                    assert_eq!(mapped, auto_mapped);
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P1141_DATA"]
fn legacy_series_early_karts_keep_controls_and_pack_stock() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_TEST_P1141_DATA").unwrap());
    let catalog = crate::Catalog::load(&dir)?;
    for (id, model, track) in [
        (5, "burst5", "forest_S03"),
        (15, "cotton5", "village_R03"),
        (20, "solid5", "village_I04"),
    ] {
        for (channel, speed, era) in [
            (0, "s1", Era::Auto),
            (1, "s2", Era::Auto),
            (2, "s3", Era::Peak),
            (1, "s2", Era::Classic),
        ] {
            let mut options = RaceOptions::new(1);
            options.speed = catalog.resolve_speed(Some(speed))?;
            options.era = era;
            let mut prepared = crate::PreparedRace::load_with_equipment(
                &dir,
                track,
                model,
                "dao",
                options,
                Region::Cn,
                Some(RaceEquipmentSelection {
                    kart_item_id: Some(id),
                    ..Default::default()
                }),
            )?;
            drop(prepared.rollout()?);
            let race = &prepared.0;
            assert_eq!(race.effective_kart_item_id(), Some(id));
            assert_eq!(race.stock_source(), "legacy");
            let legacy = race.legacy()?;
            let (spec, mapped) = legacy
                .preparation
                .as_ref()
                .unwrap()
                .driving_parameters()
                .unwrap();
            let expected =
                parameters::legacy_stock::legacy_time_attack_fields("p1141", id, model, channel)?
                    .unwrap();
            for (key, value) in expected {
                assert_eq!(
                    spec[&key].as_f64().unwrap() as f32,
                    value.as_f64().unwrap() as f32,
                    "{model} {speed} {key}"
                );
            }
            assert_eq!(mapped["drivingCameraProfile"], 0.);
            assert_eq!(
                mapped["inputProfile"],
                if era == Era::Classic {
                    "p1141"
                } else {
                    "default"
                }
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P1616_DATA"]
fn legacy_series_requires_an_exact_ungraded_registration() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_TEST_P1616_DATA").unwrap());
    let mut options = RaceOptions::new(1);
    options.speed = SpeedGrade::S1;
    let load = |model, id, color_id| {
        crate::PreparedRace::load_with_equipment(
            &dir,
            "village_R01",
            model,
            "dao",
            options.clone(),
            Region::Cn,
            Some(RaceEquipmentSelection {
                kart_item_id: id,
                color_id,
                ..Default::default()
            }),
        )
    };
    let error = load("cotton15", None, None).err().unwrap();
    assert!(error.contains("473") && error.contains("496"), "{error}");
    assert!(load("r8_3", Some(473), None).is_err());
    assert!(load("monster10", Some(544), None)
        .err()
        .unwrap()
        .contains("no p1616-cn"));
    for model in ["r8_3 S", "r8_3  S", "r8_3/S", "r8_3 .."] {
        assert!(load(model, Some(758), None).is_err());
    }
    for (id, model) in [
        (759, "r8_3 S"),
        (760, "r8_3 B"),
        (761, "r8_3 H"),
        (762, "r8_3 C"),
    ] {
        let mut prepared = load(model, Some(id), None)?;
        drop(prepared.rollout()?);
        assert_eq!(prepared.0.effective_kart_item_id(), Some(id));
    }
    for id in [473, 496] {
        for color in [None, Some(EquipmentItem::Id(4))] {
            let mut prepared = load("cotton15", Some(id), color)?;
            drop(prepared.rollout()?);
            let race = &prepared.0;
            assert_eq!(race.effective_kart_item_id(), Some(id));
            assert_eq!(
                race.competition.record_metadata().unwrap().kart_item_id,
                Some(id)
            );
            let legacy = race.legacy()?;
            assert_eq!(legacy.kart_identity, Some((id, "cotton15".into())));
            let (spec, _) = legacy
                .preparation
                .as_ref()
                .unwrap()
                .driving_parameters()
                .unwrap();
            let expected =
                parameters::legacy_stock::stock_fields(Era::Wide, id, "cotton15", 0)?.unwrap();
            for (key, value) in expected {
                assert_eq!(
                    spec[&key].as_f64().unwrap() as f32,
                    value.as_f64().unwrap() as f32,
                    "{id} {key}"
                );
            }
        }
    }
    Ok(())
}

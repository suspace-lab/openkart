use super::*;
use crate::{EquipmentItem, EquipmentSlot, Race, RaceEquipmentSelection, RaceOptions, Region};
use openkart_renderer::HeadlessRaceHost;
use std::path::PathBuf;

fn pack() -> PathBuf {
    PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap())
}

fn assembled(
    kart: &str,
    era: Era,
    selection: Option<RaceEquipmentSelection>,
) -> Result<(u16, BootstrappedRace, Vec<f64>, PathBuf), String> {
    let mut options = RaceOptions::new(1);
    options.era = era;
    options.speed = SpeedGrade::S1;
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
    let client = &mut race.pack.take_client()?;
    let mut host = HeadlessRaceHost::new();
    let boot = race.bootstrap(
        &mut host,
        client,
        race.visuals.as_ref().unwrap(),
        0,
        true,
        None,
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
        eprintln!(
            "{field} modern={} classic={}",
            modern[index] as f32, classic[index] as f32
        );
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
        let base = crate::host::race_equipment::item_table(&mut client, false)?.unwrap();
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

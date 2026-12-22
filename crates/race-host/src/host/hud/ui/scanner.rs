//! Show the other racers' held items by current place. The network keeps
//! inventories in grid order, while the HUD puts the camera driver first.
use super::*;
use openkart_race_hud::document::row_attr;

pub(crate) struct ScanRow {
    group: u32,
    cells: [u32; 3],
}

pub(super) fn bind(source: &Value) -> Result<Vec<ScanRow>, String> {
    let nodes = source["nodes"].as_array().ok_or("Missing HUD nodes")?;
    let mut ids = BTreeMap::new();
    for row in nodes {
        if let Some(name) = row_attr(row, "name").filter(|n| n.starts_with("openkartScan")) {
            ids.insert(
                name,
                row["id"].as_u64().ok_or("Invalid scanner node")? as u32,
            );
        }
    }
    let mut rows = Vec::new();
    for place in 1..=8 {
        let name = format!("openkartScan{place}");
        let Some(&group) = ids.get(name.as_str()) else {
            break;
        };
        let mut cells = [0; 3];
        for (i, id) in cells.iter_mut().enumerate() {
            *id = *ids
                .get(format!("{name}Item{i}").as_str())
                .ok_or("Missing scanner cell")?;
        }
        rows.push(ScanRow { group, cells });
    }
    Ok(rows)
}

pub(super) fn patch(
    rows: &[ScanRow],
    field: &ParticipantProgress,
    progress: &[(ProgressRow, u32)],
    visible: bool,
    pending: &mut HashMap<(u32, &'static str), String>,
) {
    if rows.is_empty() {
        return;
    }
    let mut places: [&[f64]; 8] = [&[]; 8];
    if visible {
        let recordings = field.rows.len() - field.markers.len();
        for (slot, items) in field.scanned.iter().enumerate() {
            if slot == field.primary_slot {
                continue;
            }
            let index = recordings + slot + usize::from(slot < field.primary_slot);
            if let Some((driver, place @ 1..=8)) = progress.get(index) {
                if !driver.out {
                    places[*place as usize - 1] = items;
                }
            }
        }
    }
    for (row, items) in rows.iter().zip(places) {
        pending.insert((row.group, "visible"), (!items.is_empty()).to_string());
        if items.is_empty() {
            continue;
        }
        for (i, &id) in row.cells.iter().enumerate() {
            let icon = items.get(i).filter(|&&n| n >= 0. && n.fract() == 0.);
            pending.insert((id, "visible"), icon.is_some().to_string());
            if let Some(icon) = icon {
                pending.insert((id, "texture"), format!("openkart_item{icon}"));
            }
        }
    }
}

#[test]
fn scanner_follows_the_grid_through_overtakes_and_clears_on_expiry() {
    let rows = [
        ScanRow {
            group: 0,
            cells: [1, 2, 3],
        },
        ScanRow {
            group: 4,
            cells: [5, 6, 7],
        },
    ];
    let mut field = ParticipantProgress::new(1, 1);
    field.scanned = vec![vec![24., 4., 112.], vec![7.]];
    let driver = ProgressRow {
        distance: 10.,
        finish: None,
        out: false,
    };
    let mut patches = HashMap::new();
    patch(
        &rows,
        &field,
        &[(driver, 2), (driver, 1)],
        true,
        &mut patches,
    );
    assert_eq!(patches[&(1, "texture")], "openkart_item24");
    assert_eq!(patches[&(2, "texture")], "openkart_item4");
    assert_eq!(patches[&(3, "texture")], "openkart_item112");
    assert_eq!(patches[&(4, "visible")], "false");
    field.scanned[0].truncate(1);
    patch(
        &rows,
        &field,
        &[(driver, 1), (driver, 2)],
        true,
        &mut patches,
    );
    assert_eq!(patches[&(0, "visible")], "false");
    assert_eq!(patches[&(5, "texture")], "openkart_item24");
    assert_eq!(patches[&(6, "visible")], "false");
    field.scanned.clear();
    patch(
        &rows,
        &field,
        &[(driver, 1), (driver, 2)],
        true,
        &mut patches,
    );
    assert_eq!(patches[&(4, "visible")], "false");
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_scanner_reuses_live_slot_textures() -> Result<(), String> {
    use openkart_native_ui::tree;
    let data = std::env::var("OPENKART_TEST_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open(std::path::Path::new(&data))?;
    let pack = client.resource_version()?.to_owned();
    let icons = available_slot_items(&mut client)?;
    let doc = vehicle_document(
        &[],
        &mut client,
        &pack,
        true,
        Some("gui_/tachometer/nine/tacho.bml"),
        7,
        None,
        VehicleHudArt::default(),
        &icons,
    )?;
    let rows = bind(&doc.source)?;
    assert_eq!(rows.len(), 8);
    let mut world = bevy_ecs::world::World::new();
    let handle = tree::create(&mut world, &doc.source.to_string()).map_err(|e| e.to_string())?;
    let row = &rows[7];
    let patch = json!({"nodes":[
        {"id":row.group,"attrsPatch":{"visible":"true"}},
        {"id":row.cells[2],"attrsPatch":{"visible":"true","texture":"openkart_item4"}}
    ]});
    tree::patch(&mut world, handle, &patch.to_string()).map_err(|e| e.to_string())?;
    let tree = tree::get(&world, handle).map_err(|e| e.to_string())?;
    let panel = &tree.nodes[&row.cells[2]];
    assert!(panel.is("visible"));
    assert_eq!(panel.a("texture"), Some("openkart_item4"));
    Ok(())
}

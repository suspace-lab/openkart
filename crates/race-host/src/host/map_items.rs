//! Authored shared-track item bindings. The race driver owns phase and contact.
use super::engine::RaceEngine;
use crate::assets::{parse_pack_document, table_attr, Client};
use openkart_race_engine::resources::ResourceAsset;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) struct MapItemModel {
    pub asset: ResourceAsset,
    pub path: String,
    pub scene: u32,
}

#[derive(Default)]
pub(crate) struct MapItemPresentation {
    pub models: Vec<(u32, MapItemModel)>,
    pub affect: Option<(MapItemModel, u32)>,
    pub phase_sounds: HashMap<u32, String>,
    pub fired_sound: Option<String>,
    pub radius: Option<f64>,
    pub water_radius: Option<f64>,
    pub life: [f64; 32],
}

fn stem(value: &str) -> bool {
    !value.is_empty() && !value.contains(['/', '\\', '.', '\0'])
}

fn positive(value: &str) -> Option<f64> {
    value
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
        .map(f64::from)
}

fn state_rows(bytes: &[u8], kind: &str) -> Option<Vec<Value>> {
    let document = parse_pack_document(bytes)?;
    let hidden_mine = kind == "mineHidden";
    let resource_kind = if hidden_mine { "mine" } else { kind };
    if document["name"] != "item" || table_attr(&document, "name") != Some(resource_kind) {
        return None;
    }
    let rows: Vec<Value> = document["children"]
        .as_array()?
        .iter()
        .filter(|row| row["name"] == "state")
        // The hidden mine uses profile 6 of the stock mine bank.
        .skip(if hidden_mine { 6 * 8 } else { 0 })
        .take(if hidden_mine { 8 } else { 32 })
        .cloned()
        .collect();
    let required = if kind == "waterMine" {
        &[(1, "Set"), (2, "Explode"), (3, "Affect"), (5, "Disappear")][..]
    } else {
        &[(1, "Set"), (2, "Affect")][..]
    };
    required
        .iter()
        .all(|&(index, name)| {
            rows.get(index).is_some_and(|row| {
                table_attr(row, "name") == Some(name)
                    && table_attr(row, "life")
                        .and_then(|v| v.parse::<u32>().ok())
                        .is_some_and(|v| v > 0)
            })
        })
        .then_some(rows)
}

fn model<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    client: &mut Client<'_>,
    kind: &str,
    name: &str,
    fired: bool,
) -> Result<(MapItemModel, u32), String> {
    if !stem(name) {
        return Err(format!("invalid map item model stem {name:?}"));
    }
    for root in [kind, "common"] {
        let path = format!("item/{root}/{name}.1s");
        let Some(file) = client.find_exact(&path)? else {
            continue;
        };
        let asset =
            ResourceAsset::new("track", &file.bytes).map_err(|err| format!("{path}: {err}"))?;
        // Validate before installing so an incomplete fired asset leaves no live binding.
        let requirements: Value =
            serde_json::from_str(&asset.scene_requirements().map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let fired_node = if fired {
            requirements["nodes"]
                .as_array()
                .and_then(|nodes| nodes.iter().find(|node| node["name"] == "firedkart"))
                .and_then(|node| node["node"].as_u64())
                .and_then(|node| u32::try_from(node).ok())
                .ok_or_else(|| format!("{path}: missing firedkart node"))?
        } else {
            0
        };
        let manifest: Value = serde_json::from_str(
            &engine
                .simulation_raw_scene(session, &asset, &[])
                .map_err(|e| format!("{path}: {e}"))?,
        )
        .map_err(|e| e.to_string())?;
        let scene = manifest["scene"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .ok_or_else(|| format!("{path}: missing resident scene ID"))?;
        return Ok((MapItemModel { asset, path, scene }, fired_node));
    }
    Err(format!("item/{kind}/{name}.1s: model unavailable"))
}

pub(crate) fn sound(client: &mut Client<'_>, kind: &str, name: &str) -> Result<String, String> {
    if !stem(name) {
        return Err(format!("invalid map item sound stem {name:?}"));
    }
    for root in [format!("sound_/fx/item/{kind}"), "sound_/fx/item".into()] {
        for ext in ["ogg", "flac"] {
            let path = format!("{root}/{name}.{ext}");
            if client.find_exact(&path)?.is_some() {
                return Ok(path);
            }
        }
    }
    Err(format!("sound_/fx/item/{kind}/{name}: cue unavailable"))
}

pub(super) fn load<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    client: &mut Client<'_>,
    descriptor: &Value,
) -> MapItemPresentation {
    let kind = descriptor["kind"].as_str().expect("admitted map item kind");
    let resource_kind = if kind == "mineHidden" { "mine" } else { kind };
    let name = descriptor["name"].as_str().unwrap_or("<unnamed>");
    let warn = |error: &str| eprintln!("map item {name} ({kind}) degraded: {error}");
    let mut item = MapItemPresentation::default();
    // Preserve shared-track collisions when a pack lacks the item resource bank.
    item.life[2] = if kind == "forceZone" { 500. } else { 3000. };
    item.life[3] = 3000.;
    item.life[4] = 3000.;
    item.life[5] = 3000.;
    item.life[7] = 3000.;
    let placed = descriptor["model"].as_str().filter(|name| !name.is_empty());
    item.radius = placed.and_then(|_| descriptor["size"].as_str().and_then(positive));
    let path = format!("item/{resource_kind}/item.bml");
    let rows = match client.find_exact(&path) {
        Ok(Some(file)) => state_rows(&file.bytes, kind),
        Ok(None) => None,
        Err(error) => {
            warn(&error);
            None
        }
    };
    if rows.is_none() {
        warn(&format!(
            "{path} missing or invalid, using fallback lifetimes"
        ));
    }
    let rows = rows.unwrap_or_default();
    for (phase, row) in rows.iter().enumerate() {
        if let Some(life) = table_attr(row, "life").and_then(|v| v.parse::<u32>().ok()) {
            item.life[phase] = f64::from(life);
        }
        if let Some(cue) = table_attr(row, "itemFx").filter(|v| !v.is_empty()) {
            match sound(client, resource_kind, cue) {
                Ok(path) => {
                    item.phase_sounds.insert(phase as u32, path);
                }
                Err(error) => warn(&error),
            }
        }
    }
    let attr = |phase, key| {
        rows.get(phase)
            .and_then(|row| table_attr(row, key))
            .filter(|v| !v.is_empty())
    };
    item.radius = item.radius.or_else(|| attr(1, "size").and_then(positive));
    item.water_radius = attr(2, "size").and_then(positive);
    for &phase in if kind == "forceZone" {
        &[1][..]
    } else {
        &[1, 2, 5, 7][..]
    } {
        let override_model = if phase == 1 { placed } else { None };
        if let Some(stem) = override_model.or_else(|| attr(phase, "item")) {
            match model(engine, session, client, resource_kind, stem, false) {
                Ok((model, _)) => item.models.push((phase as u32, model)),
                Err(error) => warn(&error),
            }
        }
    }

    if !rows.is_empty() && !item.models.iter().any(|(phase, _)| *phase == 1) {
        warn("placed model unavailable, keeping the track placement");
    }

    let effect_phase = if kind == "waterMine" { 3 } else { 2 };
    let effect_field = if kind == "forceZone" { "item" } else { "fired" };
    if let Some(stem) = attr(effect_phase, effect_field) {
        match model(
            engine,
            session,
            client,
            resource_kind,
            stem,
            kind != "forceZone",
        ) {
            Ok(binding) => item.affect = Some(binding),
            Err(error) => warn(&error),
        }
    } else if !rows.is_empty() {
        warn("no authored affect model");
    }
    if let Some(cue) = attr(effect_phase, "firedFx") {
        match sound(client, resource_kind, cue) {
            Ok(path) => item.fired_sound = Some(path),
            Err(error) => warn(&error),
        }
    }
    item
}

pub(super) fn placement_matrix(descriptor: &Value) -> Option<[f64; 16]> {
    let transform = &descriptor["transform"];
    let mut matrix = [0.; 16];
    for column in 0..4 {
        let vector = if column < 3 {
            &transform["basis"][column]
        } else {
            &transform["position"]
        };
        for axis in 0..3 {
            matrix[4 * column + axis] = vector[axis].as_f64()?;
        }
    }
    matrix[15] = 1.;
    Some(matrix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_mine_reads_separate_placed_explosion_and_fired_states() {
        let rows = state_rows(
            br#"<?xml version='1.0' encoding='UTF-16'?><item name="waterMine">
            <state life="0"/>
            <state name="Set" life="1000" size="2.5" item="placed"/>
            <state name="Explode" life="300" size="4" item="splash" itemFx="explode"/>
            <state name="Affect" life="700" fired="hit" firedFx="bubble"/>
            <state life="0"/>
            <state name="Disappear" life="5000"/>
        </item>"#,
            "waterMine",
        )
        .unwrap();
        assert_eq!(table_attr(&rows[2], "itemFx"), Some("explode"));
        assert_eq!(table_attr(&rows[3], "fired"), Some("hit"));
        assert_eq!(table_attr(&rows[3], "firedFx"), Some("bubble"));
        assert_eq!(positive(table_attr(&rows[1], "size").unwrap()), Some(2.5));
        assert_eq!(positive(table_attr(&rows[2], "size").unwrap()), Some(4.));
    }

    #[test]
    fn node_less_placement_keeps_track_transform() {
        let descriptor = serde_json::json!({
            "transform": { "basis": [[0.,1.,0.],[-1.,0.,0.],[0.,0.,1.]], "position": [3.,4.,5.] },
            "renderRootObjectId": null
        });
        assert_eq!(
            placement_matrix(&descriptor).unwrap(),
            [0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1., 0., 3., 4., 5., 1.,]
        );
    }
}

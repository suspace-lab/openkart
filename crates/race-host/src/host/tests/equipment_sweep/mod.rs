use super::{
    bootstrap::{equipment_configuration, parse_pack_table_root, race_pet_models},
    cosmetics,
    race_equipment::resolve_with_tables,
    race_pet::{FlyingPetAssets, OrdinaryPetAssets},
    textures::{compose_layered_actor, scene_texture_candidates},
    world::{read_vehicle_texture, vehicle_effects},
};
use crate::{assets::Client, discovery::PaintTable, AssetKind, RaceEquipmentSelection, RaceMode};
use openkart_race_engine::{race_vehicle::SurfaceEffect, resources::ResourceAsset};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::PathBuf,
};

mod inventory;
mod triggers;
mod tuning;
#[path = "../vehicle_sweep/mod.rs"]
mod vehicle_sweep;
use inventory::{children, disposition, ignored, part_slot, Inventory, Item, Key, PARAMS, PARTS};

type Words = ([f64; 512], [f64; 36]);
const MODES: [RaceMode; 6] = [
    RaceMode::TimeAttack,
    RaceMode::InfiniteBoost,
    RaceMode::SpeedSolo,
    RaceMode::SpeedTeam,
    RaceMode::ItemSolo,
    RaceMode::ItemTeam,
];
const PACKS: [&str; 6] = ["P3563", "P872", "P1141", "P1243", "P1616", "P2626"];

#[derive(Default, PartialEq)]
struct Assembly {
    words: Vec<Words>,
    stock_parts: [u16; 4],
    actor: Value,
    hud: Option<String>,
    audio: String,
    nodes: Vec<String>,
    textures: Vec<Vec<u8>>,
    cosmetics: Value,
    handlers: BTreeSet<&'static str>,
}

struct Rig {
    id: u16,
    name: String,
    root: String,
    model: ResourceAsset,
    graph: openkart_resources::AssetGraph,
}

fn read_rig(client: &mut Client<'_>, id: u16, name: &str) -> Result<Rig, String> {
    let (path, bytes) = client.read_kart(name)?;
    let graph = openkart_resources::parse_model(&bytes, "model")
        .map_err(|error| format!("{path}: {error}"))?;
    let model =
        ResourceAsset::from_graph(graph.clone(), bytes.len()).map_err(|error| error.to_string())?;
    Ok(Rig {
        id,
        name: name.into(),
        root: parent(&path).into(),
        model,
        graph,
    })
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn choose_rig(
    client: &mut Client<'_>,
    inventory: &Inventory,
    role: &str,
) -> Result<Option<Rig>, String> {
    choose_rig_with(client, inventory, role, |_, _| true)
}

fn choose_rig_with(
    client: &mut Client<'_>,
    inventory: &Inventory,
    role: &str,
    mut compatible: impl FnMut(&mut Client<'_>, &Rig) -> bool,
) -> Result<Option<Rig>, String> {
    let preferred: &[&str] = match role {
        "classic" => &["practiceR4", "practiceC1"],
        "any" => &["dragonSaberX", "practiceR4", "practiceC1", "cotton15"],
        "factory" => &["cotton15", "peira"],
        "x" => &["dragonSaberX", "cottonX"],
        "v1" => &["cottonV1", "burstV1"],
        "xun" => &["whiteKnightXUN", "cottonXUN"],
        "xun-secondary" => &["cottonXUN", "protoXUN_speedS", "whiteKnightXUN"],
        _ => &[],
    };
    let mut candidates = inventory
        .items
        .iter()
        .filter(|((category, _), item)| {
            category == "kart"
                && !item.ambiguous
                && !item.name.is_empty()
                && item.attr("kartType") != Some("1")
                && item.attr("hideChar") != Some("true")
                && match role {
                    "factory" => {
                        matches!(item.attr("enchant"), Some("true" | "1"))
                            && item.attr("defaultEnchant").is_none()
                    }
                    "classic" => item
                        .attr("engineGrade")
                        .and_then(|grade| grade.parse::<u8>().ok())
                        .is_some_and(|grade| grade <= 6),
                    "x" => item.attr("engineGrade") == Some("7"),
                    "v1" => item.attr("engineGrade") == Some("8"),
                    "xun" | "xun-secondary" => item.attr("engineGrade") == Some("9"),
                    role if role.starts_with("classic-") => {
                        item.attr("engineGrade") == role.strip_prefix("classic-")
                    }
                    _ => true,
                }
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|(_, item)| {
        preferred
            .iter()
            .position(|name| *name == item.name)
            .unwrap_or(usize::MAX)
    });
    for ((_, id), item) in candidates {
        if let Ok(rig) = read_rig(client, id.parse().unwrap(), &item.name) {
            if compatible(client, &rig) {
                return Ok(Some(rig));
            }
        }
    }
    Ok(None)
}

fn read_actor_texture(
    client: &mut Client<'_>,
    root: &str,
    paint: Option<crate::ActorPaint>,
    kart: bool,
) -> Result<Vec<u8>, String> {
    let shared = if kart {
        client.shared_model_folder(root)?
    } else {
        None
    };
    let (mask, details, overlay) = super::world::kart_layers(client, root, shared.as_deref())?;
    let (_, rgba, _) = compose_layered_actor(
        client,
        &mask,
        &details,
        kart.then_some(overlay.as_str()),
        paint,
        None,
        None,
    )?;
    Ok(rgba)
}

fn sweep_modes(client: &Client<'_>) -> &'static [RaceMode] {
    if client.is_p3563() {
        &MODES
    } else if client.is_p2626() {
        &MODES[..1]
    } else {
        &MODES[..2]
    }
}

fn resolved_assembly(
    client: &mut Client<'_>,
    inventory: &Inventory,
    rig: &Rig,
    selection: Value,
    rider: Option<(&ResourceAsset, &str)>,
) -> Result<Assembly, String> {
    let selection: RaceEquipmentSelection =
        serde_json::from_value(selection).map_err(|error| error.to_string())?;
    let gear = if selection.has_cosmetics() {
        let grade = crate::assets::kart_presentation_from_tables(
            &rig.name,
            [&inventory.base, &inventory.local].map(|table| Ok(Some(table))),
        )?
        .grade
        .unwrap_or_default();
        cosmetics::resolve(client, &rig.root, &rig.graph, &selection, grade)?
    } else {
        cosmetics::RaceCosmetics::default()
    };
    let has_exceed_selection = selection.exceed.is_some();
    let mut result = Assembly::default();
    for &mode in sweep_modes(client) {
        let resolved = if !client.is_p2626() && selection.uses_explicit_build() {
            let mut request = selection.clone();
            // The production resolver rejects a part with no effects for this
            // race. Compare against stock in those modes, keeping rows aligned.
            if let Some(parts) = &mut request.plant_parts {
                for (slot, part) in [
                    ("engine", &mut parts.engine),
                    ("handle", &mut parts.handle),
                    ("wheel", &mut parts.wheel),
                    ("booster", &mut parts.booster),
                ] {
                    if let Some(crate::EquipmentItem::Id(id)) = part {
                        if inventory
                            .plant_modes
                            .get(&(slot, *id))
                            .is_some_and(|allowed| !allowed.is_empty() && !allowed.contains(&mode))
                        {
                            *part = None;
                        }
                    }
                }
            }
            Some(resolve_with_tables(
                client,
                &rig.name,
                mode,
                request,
                &inventory.base,
                &inventory.local,
            )?)
        } else {
            None
        };
        let (words, flags, presentation, grade, single_rear_wheel, options, stock_parts) =
            equipment_configuration(
                client,
                &rig.root,
                &rig.graph,
                mode,
                [&inventory.base, &inventory.local],
                &gear,
                resolved.as_ref(),
            )?;
        result.words.push((words, flags));
        if mode == RaceMode::TimeAttack {
            result.stock_parts = stock_parts;
            result.cosmetics = json!({
                "exhaust": presentation["partsBoosterEffect12"],
                "tailLight": presentation["tailLampColorSource"],
                "wrap": gear.wrap,
                "plate": gear.plate_path,
                "decal": gear.decal_path,
            });
            if let Some(index) = gear.wrap {
                let (_, _, rgba) = cosmetics::read_coating_texture(client, index)?;
                result.textures.push(rgba);
            }
            result.hud = openkart_race_hud::tachometer::template(
                presentation["tachometerType"].as_str().unwrap_or(""),
                presentation["tachometerName"].as_str().unwrap_or(""),
                grade,
            );
            result.audio = presentation["engineSound"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            if let Some(plate) = presentation["fixedPlateModel"].as_str() {
                super::textures::load_fixed_plate(client, plate)?;
            }
            let effects = vehicle_effects(
                &rig.model,
                &rig.root,
                &presentation,
                grade,
                single_rear_wheel,
                gear.skid_mark.as_deref(),
            )?;
            if has_exceed_selection {
                let wave = effects
                    .boosters
                    .iter()
                    .find(|booster| effects.drift.is_some() && booster.kind == 7)
                    .ok_or("no Exceed wave in the race vehicle plan")?;
                let (path, bytes) = client
                    .find_first(&wave.paths)?
                    .ok_or("missing Exceed wave scene")?;
                let scene =
                    ResourceAsset::new("scene", &bytes).map_err(|error| error.to_string())?;
                let variant = wave
                    .scene_variant(&scene)
                    .map_err(|error| error.to_string())?;
                let manifest: Value = serde_json::from_str(
                    &variant
                        .scene_requirements()
                        .map_err(|error| error.to_string())?,
                )
                .map_err(|error| error.to_string())?;
                let dirs = wave.texture_directories(&path);
                result.nodes.push(path);
                for texture in manifest["textures"].as_array().into_iter().flatten() {
                    let Some(name) = texture["name"].as_str().filter(|name| !name.is_empty())
                    else {
                        continue;
                    };
                    let candidates = scene_texture_candidates(name, &dirs, true);
                    let (path, bytes) = client
                        .find_first(&candidates)?
                        .ok_or_else(|| format!("missing Exceed wave texture {name}"))?;
                    super::textures::decode_texture(&path, &bytes)?;
                }
            }
            if let Some(exhaust) = &gear.exhaust {
                let selected = format!("effect/booster/{exhaust}/booster.1s");
                for booster in &effects.boosters {
                    if booster.paths.contains(&selected) {
                        read_decoration_scene(client, &selected)?;
                        result.handlers.insert("boost");
                        break;
                    }
                }
            }
            if let Some(skid) = effects
                .surfaces()
                .find(|request| request.effect == SurfaceEffect::Skid)
            {
                let (path, _, rgba) = read_vehicle_texture(client, skid)?;
                result.nodes.push(path);
                result.textures.push(rgba);
                result.handlers.insert("drift");
            }
            let (pet, flying) = race_pet_models(resolved.as_ref());
            let mut slots = 0;
            let mut upload = |_: &[u32], rgba: &[u8]| {
                result.textures.push(rgba.to_owned());
                slots += 1;
                Ok(slots)
            };
            if let Some((character, root)) = rider {
                let pet = pet
                    .filter(|_| !options.hide_character)
                    .map(|pet| OrdinaryPetAssets::prepare(client, &pet, &mut upload))
                    .transpose()?;
                let flying = flying
                    .filter(|_| !options.hide_character)
                    .map(|pet| FlyingPetAssets::prepare(client, &pet, &mut upload))
                    .transpose()?;
                let (clips, motions, award, _) =
                    openkart_race_hud::character_motion::bind_character(
                        root,
                        options.character_animation_type,
                        |path| {
                            client
                                .find(path)?
                                .map(|bytes| {
                                    ResourceAsset::new("characterAnimation", &bytes)
                                        .map_err(|error| error.to_string())
                                })
                                .transpose()
                        },
                    )?;
                let mut options = options;
                options.award_motions = award;
                result.actor = openkart_race_engine::driver_assembly_snapshot(
                    &rig.model,
                    character,
                    &clips.iter().collect::<Vec<_>>(),
                    &motions,
                    &options,
                    pet.as_ref().map(OrdinaryPetAssets::models).as_ref(),
                    flying.as_ref().map(FlyingPetAssets::models).as_ref(),
                )
                .map_err(|error| error.to_string())?;
                let models = result.actor["models"]
                    .as_array()
                    .ok_or("missing driver models")?;
                if pet.is_some() && models.len() > 2 {
                    result.handlers.insert("start");
                }
                if models.iter().any(|model| model["flyingFollower"] == true) {
                    result.handlers.insert("follow");
                }
            }
        }
    }
    Ok(result)
}

fn x_score(inventory: &Inventory, slot: usize, grade: u8) -> Option<u16> {
    let grid = children(&inventory.x_scores).find(|node| node["name"] == "gradeSection")?;
    let mut generations = children(grid)
        .filter(|node| node["name"] == "grade")
        .peekable();
    let section = if grade == 7 && generations.peek().is_none() {
        children(grid).find(|node| node["name"] == "defaultSection")?
    } else {
        let generation = generations.find(|node| {
            crate::assets::table_attr(node, "engineGrade") == Some(&grade.to_string())
        })?;
        children(generation)
            .find(|node| crate::assets::table_attr(node, "param") == Some(PARAMS[slot]))?
    };
    let normal = children(section).find(|node| node["name"] == "normal")?;
    crate::assets::table_attr(normal, "min")?.parse().ok()
}

fn classic_tier(id: &str) -> Option<(usize, u8)> {
    let (group, tier) = id.split_once('.')?;
    let slot = group.parse::<usize>().ok()?.checked_sub(301)?;
    let tier = tier.parse().ok()?;
    (slot < 4 && (1..=10).contains(&tier)).then_some((slot, tier))
}

fn selection(
    category: &str,
    id: &str,
    rig: &Rig,
    inventory: &Inventory,
    item: &Item,
) -> Option<Value> {
    let mut selection = json!({"kartItemId": rig.id});
    match category {
        "pet" => selection["petId"] = json!(id.parse::<u16>().ok()?),
        "flyingPet" => selection["flyingPetId"] = json!(id.parse::<u16>().ok()?),
        "skidMark"
        | "partsBoosterEffect12"
        | "partsTailLamp"
        | "partsTailLamp12"
        | "partsCoating"
        | "partsCoating12"
        | "plate"
        | "decal" => {
            selection[format!("{category}Id")] = json!(id.parse::<u16>().ok()?);
        }
        "tuneEnginePatch" | "tuneHandle" | "tuneWheel" | "tuneSupportKit" => {
            let slot = inventory::plant_slot(category)?;
            selection["plantParts"] = json!({slot: id.parse::<u16>().ok()?});
        }
        "enchant" => {
            if let Some((slot, tier)) = classic_tier(id) {
                let mut points = [0; 4];
                points[slot] = tier;
                selection["classicProgression"] = json!({"level": 5, "points": points});
                return Some(selection);
            }
            let (group, tier) = id.split_once('.')?;
            let group = group.parse::<u16>().ok()?;
            let tier = tier.parse::<u16>().ok()?;
            if !(1..=9).contains(&group) {
                return None;
            }
            selection["factoryAbilities"] = json!([group * 100 + tier]);
        }
        "exceedType" => {
            use openkart_resources::parameters::{
                prepare_speed_equipment, EquipmentRaceMode, RaceStockSource,
            };
            let type_id = id.parse::<u8>().ok()?;
            let stock = prepare_speed_equipment(
                json!({
                    "defaultExceedType": type_id, "defaultEngineType": 1, "defaultHandleType": 1,
                    "defaultWheelType": 1, "defaultBoosterType": 1, "transAccelFactor": 0.,
                    "steerConstraint": 0., "driftEscapeForce": 0., "normalBoosterTime": 0.,
                }),
                &json!([]),
                None,
                RaceStockSource::P3563XunBody,
                EquipmentRaceMode::TimeAttack,
            )
            .ok()?;
            let fields: serde_json::Map<_, _> = [
                "chargeInstAccelGaugeByBoost",
                "chargeInstAccelGaugeByGrip",
                "chargeInstAccelGaugeByWall",
                "instAccelFactor",
                "instAccelGaugeCooldownTime",
                "instAccelGaugeLength",
                "instAccelGaugeMinUsable",
                "instAccelGaugeMinVelBound",
                "instAccelGaugeMinVelLoss",
                "useExtendedAfterBoosterMore",
                "wallCollGaugeCooldownTime",
                "wallCollGaugeMaxVelLoss",
                "wallCollGaugeMinVelBound",
                "wallCollGaugeMinVelLoss",
                "chargeInstAccelGaugeByWallAdded",
                "chargeInstAccelGaugeByBoostAdded",
                "chargerSystemBoosterUseCount",
                "chargerSystemUseTime",
                "chargeBoostBySpeedAdded",
                "driftGaugeFactor",
                "chargeAntiCollideBalance",
            ]
            .into_iter()
            .filter_map(|field| {
                stock
                    .get(field)
                    .map(|value| (field.to_owned(), value.clone()))
            })
            .collect();
            selection["exceed"] =
                json!({"upgradeLevel": 5, "change": {"typeId": type_id, "fields": fields}});
        }
        "xunSkill" => {
            let (_, points) = id.split_once('.')?;
            let skill = item
                .props
                .get(&("tune".into(), "idx".into()))?
                .parse::<u8>()
                .ok()?;
            selection["xunProgression"] = json!({
                "level": 5, "research": 4,
                "skills": std::array::from_fn::<_, 3, _>(|index| {
                    let id = (skill - 1 + index as u8) % 9 + 1;
                    json!({"id": id, "points": if id == skill { points.parse::<u8>().unwrap() } else { 0 }})
                })
            });
        }
        _ => {
            let slot = part_slot(category)?;
            let id = id.parse::<u16>().ok()?;
            if category.ends_with("12") {
                selection["xunParts"] = json!({PARTS[slot]: id});
            } else {
                let grade = if id == 1 { 7 } else { 8 };
                let score = x_score(inventory, slot, grade)?;
                let family = if grade == 7 { "x" } else { "v1" };
                selection["xV1Parts"] = json!({PARTS[slot]: {
                    "family": family, "slot": PARTS[slot], "itemId": id, "value": score, "grade": 4
                }});
            }
        }
    }
    Some(selection)
}

fn read_decoration_scene(client: &mut Client<'_>, path: &str) -> Result<(), String> {
    let bytes = client
        .find(path)?
        .ok_or_else(|| format!("missing scene {path}"))?;
    let scene = ResourceAsset::new("scene", &bytes).map_err(|error| error.to_string())?;
    let manifest: Value = serde_json::from_str(
        &scene
            .scene_requirements()
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    for row in manifest["textures"].as_array().into_iter().flatten() {
        if let Some(name) = row["name"].as_str().filter(|name| !name.is_empty()) {
            client.find_first(&scene_texture_candidates(
                name,
                &[parent(path).into()],
                true,
            ))?;
        }
    }
    Ok(())
}

fn references(client: &mut Client<'_>, category: &str, item: &mut Item) -> Result<(), String> {
    let name = item.name.clone();
    let both = |suffix: &str| ["stuff2_", "stuff"].map(|root| format!("{root}/{suffix}"));
    match category {
        "kart" | "character" if !name.is_empty() => {
            let model = if category == "kart" {
                client.read_kart(&name)
            } else {
                client.read_character(&name)
            };
            match model {
                Ok((path, _)) => item.reference("model", [path]),
                Err(_) => item.reference("model", [format!("{category}[_]/{name}/model.1s")]),
            }
        }
        "exceedType" => {
            if let Some(wave) = item
                .props
                .get(&("exceed".into(), "exceedWaveType".into()))
                .cloned()
            {
                item.reference(
                    "exceed-boost-scene",
                    [format!("effect/boosterWave/{wave}.1s")],
                );
            }
        }
        "pet" | "flyingPet" if !name.is_empty() => {
            let root = format!("{category}_/{name}");
            let definition = format!("{root}/param.bml");
            let mut roots = vec![root.clone()];
            item.reference("pet-definition", [definition.clone()]);
            for path in [definition, format!("{root}/param@{}.bml", client.region())] {
                if let Some(bytes) = client.find(&path)? {
                    let definition = parse_pack_table_root(&path, &bytes)?;
                    if path.contains('@') && category == "flyingPet" {
                        item.reference("pet-physics", [path]);
                    }
                    if let Some(folders) = crate::assets::table_attr(&definition, "addModelFolder")
                    {
                        roots.extend(
                            folders
                                .split(',')
                                .map(str::trim)
                                .filter(|folder| !folder.is_empty())
                                .map(|folder| format!("{category}_/{folder}")),
                        );
                    }
                    item.read("pet", &definition);
                }
            }
            for file in if category == "pet" {
                vec![
                    "model.1s",
                    "model2.1s",
                    "1.png",
                    "unequipped/f00.1s",
                    "unequipped/f30.1s",
                    "equipped/f40.1s",
                ]
            } else {
                vec![
                    "model.1s",
                    "model2.1s",
                    "1.png",
                    "unequipped/f00.1s",
                    "equipped/f40.1s",
                ]
            } {
                item.reference(
                    format!("pet/{file}"),
                    roots.iter().map(|root| format!("{root}/{file}")),
                );
            }
        }
        "skidMark" if !name.is_empty() => {
            item.reference(
                "skid",
                ["png", "tga", "kng"]
                    .into_iter()
                    .flat_map(|ext| both(&format!("skidMark/texture/{name}.{ext}"))),
            );
        }
        "plate" if !name.is_empty() => {
            item.reference("plate-texture", both(&format!("plate/texture/{name}.png")));
            if let Some(font) = item.attr("fontName").map(str::to_owned) {
                for ext in ["bmh", "bmx"] {
                    item.reference(
                        format!("plate-font-{ext}"),
                        both(&format!("plate/font/{font}.{ext}")),
                    );
                }
            }
        }
        "goggle" if !name.is_empty() => {
            item.reference(
                "goggle-scene",
                ["", "_a", "_b", "_c", "_d"]
                    .into_iter()
                    .flat_map(|suffix| both(&format!("goggle/{name}{suffix}.1s"))),
            );
        }
        "headBand" | "aura" if !name.is_empty() => {
            for (index, phase) in ["_0", "_1", "_2", "_3"].into_iter().enumerate() {
                let paths = both(&format!("{category}/{name}{phase}.1s"));
                if client.find_first(&paths)?.is_some()
                    || (index == 1 && category == "aura")
                    || (index == 0 && category == "headBand")
                {
                    item.reference(format!("scene-{index}"), paths);
                }
            }
        }
        "balloon" if !name.is_empty() => {
            item.reference("balloon-scene", both(&format!("balloon/{name}/balloon.1s")))
        }
        "headPhone" | "handGearL" if !name.is_empty() => {
            item.reference("accessory-scene", both(&format!("{category}/{name}.1s")))
        }
        "partsBoosterEffect12" if !name.is_empty() => {
            item.reference("boost-scene", [format!("effect/booster/{name}/booster.1s")])
        }
        "partsCoating" | "partsCoating12" => {
            if let Some(index) = item
                .attr("resIdx")
                .and_then(|index| index.parse::<u8>().ok())
                .filter(|index| *index != 0)
            {
                item.reference(
                    "environment-texture",
                    [format!("effect/envMap/env{index}.png")],
                );
            }
        }
        _ => {}
    }
    // Decoded scene texture references are independent of the loader's observed reads.
    for (slot, paths) in item.resources.clone() {
        if !slot.contains("scene") {
            continue;
        }
        let Some((path, bytes)) = client.find_first(&paths)? else {
            continue;
        };
        if let Ok(scene) = ResourceAsset::new("scene", &bytes) {
            let manifest: Value =
                serde_json::from_str(&scene.scene_requirements().map_err(|err| err.to_string())?)
                    .map_err(|err| err.to_string())?;
            let textures: BTreeSet<_> = manifest["textures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row["name"].as_str().filter(|name| !name.is_empty()))
                .collect();
            for (index, texture) in textures.into_iter().enumerate() {
                item.reference(
                    format!("{slot}/texture-{index}"),
                    scene_texture_candidates(texture, &[parent(&path).into()], true),
                );
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct ResultRow {
    issues: BTreeMap<String, String>,
    changed: bool,
    ignored: bool,
    checked: usize,
    opened: usize,
}

impl ResultRow {
    fn issue(&mut self, key: impl Into<String>, reason: impl Into<String>) {
        self.issues.insert(key.into(), reason.into());
    }
}

fn active(value: &str) -> bool {
    !matches!(value, "" | "false" | "none") && value.parse::<f64>().ok() != Some(0.)
}

fn field_index(field: &str) -> Option<usize> {
    Some(match field {
        "DragFactor" | "dragFactor" => 73,
        "ForwardAccelForce" | "forwardAccel" => 72,
        "StartForwardAccelSpeed" | "startForwardAccelSpeed" => 267,
        "TransAccelFactor" | "transAccelFactor" => 268,
        "DriftEscapeForce" | "driftEscapeForce" => 277,
        "SteerConstraint" | "steerConstraint" => 283,
        "CornerDrawFactor" | "cornerDrawFactor" => 291,
        "driftMaxGauge" => 292,
        "NormalBoosterTime" | "normalBoosterTime" => 309,
        "startBoosterTimeSpeed" => 312,
        _ => return None,
    })
}

fn compare(
    category: &str,
    item: &Item,
    baseline: &Assembly,
    actual: &Assembly,
    result: &mut ResultRow,
) {
    result.changed = baseline != actual;
    for ((source, key), value) in &item.props {
        if !active(value) {
            continue;
        }
        if source == "part"
            && category.ends_with("12")
            && part_slot(category).is_some()
            && item.attr("id") == Some("1")
        {
            // Stock Xun selections leave BodyParam's part in place. The tuning
            // sweep checks all driving words against that stock build.
            continue;
        }
        if matches!(source.as_str(), "part" | "tune" | "pet")
            && disposition(source, key) == Some(Key::Bound)
        {
            let index = match key.as_str() {
                "boostAccelFactorOnlyItem" => Some(269),
                "startBoosterTimeItem" => Some(312),
                "animalBoosterTime" => Some(334),
                "speedSlotCapacity" => Some(308),
                _ => field_index(key),
            };
            if let Some(index) = index {
                let changed = baseline.words.iter().zip(&actual.words).zip(MODES).any(
                    |(((a, _), (b, _)), mode)| {
                        let applies = match key.as_str() {
                            "boostAccelFactorOnlyItem" | "startBoosterTimeItem" => mode.is_item(),
                            "speedSlotCapacity"
                            | "startBoosterTimeSpeed"
                            | "startForwardAccelSpeed"
                            | "StartForwardAccelSpeed" => !mode.is_item(),
                            _ => true,
                        };
                        applies && a[index] != b[index]
                    },
                );
                if !changed {
                    result.issue(
                        format!("physical:{source}.{key}"),
                        format!("驾驶槽 {index} 无变化"),
                    );
                }
            }
        }
    }
    for trigger in match category {
        "skidMark" => &["drift"][..],
        "partsBoosterEffect12" => &["boost"],
        "pet" => &["start"],
        "flyingPet" => &["follow"],
        _ => &[],
    } {
        if !actual.handlers.contains(trigger) {
            result.issue(
                format!("trigger:{trigger}"),
                format!("未装配 {trigger} 处理器"),
            );
        }
    }
}

fn close_resources(item: &Item, reads: &BTreeSet<String>, result: &mut ResultRow) {
    for (slot, paths) in &item.resources {
        result.checked += 1;
        if paths.iter().any(|path| reads.contains(path)) {
            result.opened += 1;
        } else {
            result.issue(
                format!("resource:{slot}"),
                format!("未打开 {}", paths.join(" / ")),
            );
        }
    }
}

type Issue = (String, String, String, String);

fn known_issues() -> Result<BTreeSet<Issue>, String> {
    let mut known = BTreeSet::new();
    for line in include_str!("known.tsv").lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let [pack, category, issue, ids] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| format!("invalid known finding: {line}"))?;
        for id in ids.split(',') {
            let ids = match id.split_once("..") {
                Some((first, last)) => {
                    let first: u16 = first.parse().map_err(|_| format!("bad first ID: {line}"))?;
                    let last: u16 = last.parse().map_err(|_| format!("bad last ID: {line}"))?;
                    if first > last {
                        return Err(format!("inverted range: {line}"));
                    }
                    (first..=last).map(|id| id.to_string()).collect()
                }
                None => vec![id.to_owned()],
            };
            for id in ids {
                if !known.insert((pack.into(), category.into(), id, issue.into())) {
                    return Err(format!("duplicate known finding: {line}"));
                }
            }
        }
    }
    Ok(known)
}

#[test]
#[ignore = "requires at least one OPENKART_TEST_P*_DATA pack"]
fn original_pack_equipment_sweep() -> Result<(), String> {
    if !PACKS
        .iter()
        .any(|pack| std::env::var_os(format!("OPENKART_TEST_{pack}_DATA")).is_some())
    {
        return Ok(());
    }
    let categories = std::env::var("OPENKART_TEST_EQUIPMENT_CATEGORIES").ok();
    let mut report = String::from("# OpenKart 装备全量扫描\n\n");
    report.push_str("P3563 驾驶参数覆盖计时、无限氮气、个人与组队竞速、个人与组队道具。旧版沿用原扫描范围。道具赛必杀、队伍配色、联机房间、车手奖励和限时驾照按有意忽略处理。\n\n");
    report.push_str("同一物品在不同原版包分别计数。分类表独有条目按表内 ID 计数。未接入的分类仍枚举全量物品、属性和可定位资源。\n\n");
    let mut listed =
        String::from("| 版本 | 分类 | ID | 名称 | 疑似漏接 |\n| --- | --- | --- | --- | --- |\n");
    let mut ledger = BTreeSet::<Issue>::new();
    let mut all_fields = BTreeMap::new();
    let mut unknown = BTreeSet::new();
    let mut totals = [0usize; 6];
    let mut issue_counts = BTreeMap::<(String, String), usize>::new();
    for pack in PACKS {
        let env = format!("OPENKART_TEST_{pack}_DATA");
        let Some(path) = std::env::var_os(&env) else {
            continue;
        };
        let path = PathBuf::from(path);
        let mut client = Client::open(&path)?;
        client.omit_asset_suggestions();
        let Some(mut inventory) = Inventory::load(&mut client)? else {
            writeln!(report, "- {pack} 没有可读取的 ItemTable。").unwrap();
            continue;
        };
        eprintln!("{pack}: scanning {} equipment rows", inventory.items.len());
        let paints = PaintTable::load(&mut client);
        let audio_entries = client.entries_with_prefix("sound_/fx/kart")?;
        let voices = client.entries_with_prefix("sound_/character")?;
        let mut decals = BTreeMap::<String, Vec<String>>::new();
        if inventory
            .items
            .keys()
            .any(|(category, _)| category == "decal")
        {
            let decal_names: BTreeSet<_> = inventory
                .items
                .iter()
                .filter_map(|((category, _), item)| {
                    (category == "decal").then(|| format!("{}.png", item.name.to_lowercase()))
                })
                .collect();
            for root in ["kart_", "kart"] {
                for path in client.entries_with_prefix(root)? {
                    let file = path.rsplit('/').next().unwrap_or("").to_lowercase();
                    if decal_names.contains(&file) {
                        decals.entry(file).or_default().push(path);
                    }
                }
            }
        }
        let plates = inventory
            .items
            .iter()
            .filter_map(|((category, id), item)| {
                (category == "plate").then(|| (id.clone(), item.name.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        let mut checked_engines = BTreeMap::new();
        let (rider_path, rider_bytes) = client.read_character("bazzi")?;
        let rider_root = parent(&rider_path);
        let rider = ResourceAsset::new("model", &rider_bytes).map_err(|error| error.to_string())?;
        let companion = (&rider, rider_root);
        let mut rigs = BTreeMap::new();
        let mut baselines = BTreeMap::new();
        for role in [
            "any",
            "classic",
            "factory",
            "x",
            "v1",
            "xun",
            "xun-secondary",
        ] {
            if let Some(rig) = choose_rig(&mut client, &inventory, role)? {
                if let Ok(baseline) = resolved_assembly(
                    &mut client,
                    &inventory,
                    &rig,
                    json!({"kartItemId": rig.id}),
                    None,
                ) {
                    baselines.insert(role, baseline);
                    rigs.insert(role, rig);
                }
            }
        }
        let pet_baseline = rigs.get("any").and_then(|rig| {
            resolved_assembly(
                &mut client,
                &inventory,
                rig,
                json!({"kartItemId": rig.id}),
                Some(companion),
            )
            .ok()
        });
        let stock_paint = paints.paint(AssetKind::Character, "bazzi");
        let stock_rider = read_actor_texture(&mut client, rider_root, stock_paint, false)?;
        let mut counts = [0usize; 6];
        for ((category, id), mut item) in std::mem::take(&mut inventory.items) {
            if categories
                .as_ref()
                .is_some_and(|list| !list.split(',').any(|name| name.trim() == category))
            {
                continue;
            }
            // Linked records in the resolver must see the full ItemTable; the
            // inventory map holds expectations only.
            let mut result = ResultRow::default();
            let outside = ignored(&category).is_some()
                || (pack == "P3563" && category == "enchant" && flying_pet_promotion(&id))
                || p3563_value_only_xun_part(&category, &id, &item) && pack == "P3563"
                || (matches!(category.as_str(), "enchant" | "xunSkill")
                    && item.props.keys().all(|(source, key)| {
                        source != "tune"
                            || !matches!(disposition(source, key), Some(Key::Bound | Key::Missing))
                    }));
            if !outside {
                references(&mut client, &category, &mut item)?;
                if category == "decal" {
                    if let Some(paths) = decals.get(&format!("{}.png", item.name.to_lowercase())) {
                        for (index, path) in paths.iter().enumerate() {
                            item.reference(format!("decal-{index}"), [path.clone()]);
                        }
                    }
                }
                if let Some(name) = item.attr("fixedPlateId").and_then(|id| plates.get(id)) {
                    item.reference(
                        "fixed-plate",
                        ["stuff2_", "stuff"].map(|root| format!("{root}/plate/texture/{name}.png")),
                    );
                }
                if let Some(sound) = item.attr("sound").map(str::to_lowercase) {
                    let prefix = format!("sound_/character/{sound}/");
                    for (index, path) in voices
                        .iter()
                        .filter(|path| path.to_lowercase().starts_with(&prefix))
                        .enumerate()
                    {
                        item.reference(format!("voice-{index}"), [path.clone()]);
                    }
                }
            }
            for (source, key) in item.props.keys() {
                let disposition = disposition(source, key);
                let qualified = format!("{source}.{key}");
                all_fields.insert(qualified.clone(), disposition);
                if disposition.is_none() {
                    unknown.insert(format!("{pack}/{category}:{id} {qualified}"));
                }
            }
            if outside {
                result.ignored = true;
            } else {
                let mut role = match category.as_str() {
                    "enchant" => "factory",
                    "tuneEnginePatch" | "tuneHandle" | "tuneWheel" | "tuneSupportKit" => "classic",
                    "partsBoosterEffect12" | "partsCoating12" | "partsTailLamp12" => "xun",
                    "partsCoating" | "partsTailLamp" => "v1",
                    "xunSkill" | "exceedType" => "xun",
                    category if part_slot(category).is_some() => {
                        if category.ends_with("12") {
                            "xun"
                        } else if id == "1" {
                            "x"
                        } else {
                            "v1"
                        }
                    }
                    _ => "any",
                };
                // A replacement of an identical stock part cannot expose a
                // disconnected effect. Use a compatible body with a different
                // stock ID for that slot when the pack supplies one.
                if category.ends_with("12") {
                    if let Some((slot, id)) = part_slot(&category).zip(id.parse::<u16>().ok()) {
                        if baselines
                            .get("xun")
                            .is_some_and(|stock| stock.stock_parts[slot] == id)
                            && baselines
                                .get("xun-secondary")
                                .is_some_and(|stock| stock.stock_parts[slot] != id)
                        {
                            role = "xun-secondary";
                        }
                    }
                }
                client.begin_equipment_reads();
                match category.as_str() {
                    _ if item.ambiguous => result.issue("ambiguous", "原表同分类 ID 重复"),
                    "character" => {
                        match client.read_character(&item.name).and_then(|(path, bytes)| {
                            ResourceAsset::new("model", &bytes)
                                .map_err(|error| error.to_string())?;
                            let paint = paints.paint(AssetKind::Character, &item.name);
                            read_actor_texture(&mut client, parent(&path), paint, false)
                                .map(|rgba| (path, rgba))
                        }) {
                            Ok((path, rgba)) => {
                                result.changed = path != rider_path || rgba != stock_rider
                            }
                            Err(err) => result.issue("load", err),
                        }
                    }
                    "color" => {
                        let paint = id.parse().ok().and_then(|id| paints.by_color_id(id));
                        match paint {
                            Some(paint) => {
                                let rgba = read_actor_texture(
                                    &mut client,
                                    rider_root,
                                    Some(paint),
                                    false,
                                )?;
                                result.changed = rgba != stock_rider
                                    || Some(paint.rank) != stock_paint.map(|paint| paint.rank);
                            }
                            None => result.issue("load", "色板中无可用配色"),
                        }
                    }
                    "kart" => {
                        let outcome = read_rig(&mut client, id.parse().unwrap(), &item.name)
                            .and_then(|rig| {
                                let assembly = resolved_assembly(
                                    &mut client,
                                    &inventory,
                                    &rig,
                                    json!({"kartItemId": rig.id}),
                                    None,
                                )?;
                                let paint = paints.paint(AssetKind::Kart, &item.name);
                                read_actor_texture(&mut client, &rig.root, paint, true)?;
                                Ok((rig, assembly))
                            });
                        match outcome {
                            Ok((rig, assembly)) => {
                                if !assembly.audio.is_empty() {
                                    let engine = assembly.audio.to_lowercase();
                                    let expected =
                                        format!("sound_/fx/kart/engine_{engine}/motor.ogg");
                                    if audio_entries
                                        .iter()
                                        .any(|path| path.eq_ignore_ascii_case(&expected))
                                    {
                                        let path = checked_engines
                                            .entry(engine.clone())
                                            .or_insert_with(|| {
                                                super::audio::equipment_motor(
                                                    &mut client,
                                                    &audio_entries,
                                                    &engine,
                                                )
                                            });
                                        if path.as_ref().is_none_or(|path| {
                                            !path.eq_ignore_ascii_case(&expected)
                                        }) {
                                            result.issue(
                                                "audio:motor",
                                                format!("引擎处理器未装配 {expected}"),
                                            );
                                        }
                                    }
                                }
                                result.changed = rigs.get("any").is_none_or(|stock| {
                                    stock.root != rig.root
                                        || baselines.get("any") != Some(&assembly)
                                });
                            }
                            Err(err) => result.issue("load", err),
                        }
                    }
                    "goggle" | "headBand" | "headPhone" | "handGearL" | "balloon" | "aura" => {
                        let request = json!({format!("{category}Id"): id.parse::<u16>().ok()});
                        let selection =
                            serde_json::from_value(request).map_err(|error| error.to_string())?;
                        match cosmetics::resolve_decorations(&mut client, "bazzi", &selection) {
                            Ok(mounts) => {
                                result.changed = !mounts.is_empty();
                                for mount in mounts {
                                    for path in mount.paths {
                                        if let Err(error) =
                                            read_decoration_scene(&mut client, &path)
                                        {
                                            result.issue("load-scene", error);
                                        }
                                    }
                                }
                            }
                            Err(error) => result.issue("load", error),
                        }
                    }
                    "uniform" => {
                        let selector = id.parse::<u16>().ok().map(crate::EquipmentItem::Id);
                        let compatible = item
                            .resources
                            .values()
                            .flatten()
                            .filter_map(|path| path.split("/").nth(1))
                            .collect::<BTreeSet<_>>();
                        if let Some(selector) = selector {
                            let mut first_error = None;
                            for name in compatible {
                                let outcome = (|| {
                                    let (path, _) = client.read_character(name)?;
                                    let Some(costume) = cosmetics::resolve_uniform(
                                        &mut client,
                                        name,
                                        &path,
                                        &selector,
                                    )?
                                    else {
                                        return Ok::<_, String>(false);
                                    };
                                    for path in [&costume.model, &costume.body, &costume.mask] {
                                        client.find(path)?.ok_or_else(|| {
                                            format!("missing uniform asset {path}")
                                        })?;
                                    }
                                    for name in ["f01.png", "f01_0.png"] {
                                        if client
                                            .find(&format!("{}/{name}", costume.face_root))?
                                            .is_some()
                                        {
                                            break;
                                        }
                                    }
                                    Ok(true)
                                })();
                                match outcome {
                                    Ok(changed) => result.changed |= changed,
                                    Err(error) => {
                                        first_error.get_or_insert(error);
                                    }
                                }
                            }
                            if !result.changed {
                                result.issue(
                                    "load",
                                    first_error.unwrap_or_else(|| {
                                        "no compatible uniform descriptor".into()
                                    }),
                                );
                            }
                        } else {
                            result.issue("entry", "uniform descriptor has no catalog row");
                        }
                    }
                    _ => {
                        let selected = rigs.get(role).and_then(|rig| {
                            selection(&category, &id, rig, &inventory, &item)
                                .map(|request| (rig, request))
                        });
                        if let Some((rig, request)) = selected.filter(|_| !client.is_p2626()) {
                            match resolved_assembly(
                                &mut client,
                                &inventory,
                                rig,
                                request,
                                matches!(category.as_str(), "pet" | "flyingPet")
                                    .then_some(companion),
                            ) {
                                Ok(actual) => compare(
                                    &category,
                                    &item,
                                    pet_baseline
                                        .as_ref()
                                        .filter(|_| {
                                            matches!(category.as_str(), "pet" | "flyingPet")
                                        })
                                        .unwrap_or(&baselines[role]),
                                    &actual,
                                    &mut result,
                                ),
                                Err(err) => result.issue("load", err),
                            }
                        } else {
                            result.issue("entry", "无可用单机装备装配入口");
                        }
                    }
                }
                for ((source, key), value) in &item.props {
                    let classic_steering = category == "enchant"
                        && classic_tier(&id).is_some()
                        && source == "tune"
                        && key == "steerConstraint";
                    if active(value)
                        && !classic_steering
                        && disposition(source, key) == Some(Key::Missing)
                    {
                        result.issue(
                            format!("property:{source}.{key}"),
                            format!("{source}.{key} = {value}"),
                        );
                    }
                }
                let reads = client.end_equipment_reads();
                close_resources(&item, &reads, &mut result);
                let stock = (category == "character" && item.name.eq_ignore_ascii_case("bazzi"))
                    || (category == "kart"
                        && rigs.get("any").is_some_and(|rig| rig.id.to_string() == id))
                    || (category == "color" && id == "1")
                    || (part_slot(&category).is_some() && category.ends_with("12") && id == "1");
                if !result.changed && !stock && result.issues.is_empty() {
                    result.issue("unchanged", "装配结果与原配一致");
                }
            }
            counts[0] += 1;
            counts[1] += usize::from(!result.ignored && result.issues.is_empty());
            counts[2] += usize::from(result.ignored);
            counts[3] += usize::from(!result.issues.is_empty());
            counts[4] += result.checked;
            counts[5] += result.opened;
            if !result.issues.is_empty() {
                *issue_counts
                    .entry((pack.to_owned(), category.clone()))
                    .or_default() += 1;
                let name = if item.title.is_empty() {
                    &item.name
                } else {
                    &item.title
                };
                let details = result
                    .issues
                    .values()
                    .map(|value| value.replace('|', "&#124;").replace('\n', " "))
                    .collect::<Vec<_>>()
                    .join("<br>");
                writeln!(
                    listed,
                    "| {pack} | {category} | {id} | {} | {details} |",
                    name.replace('|', "&#124;")
                )
                .unwrap();
                ledger.extend(
                    result
                        .issues
                        .into_keys()
                        .map(|key| (pack.into(), category.clone(), id.clone(), key)),
                );
            }
        }
        for (total, count) in totals.iter_mut().zip(counts) {
            *total += count;
        }
        writeln!(report, "- {pack} 共 {} 项，通过 {}，有意忽略 {}，疑似漏接 {}。资源引用核对 {} 组，实际打开 {} 组。", counts[0], counts[1], counts[2], counts[3], counts[4], counts[5]).unwrap();
    }
    writeln!(
        report,
        "\n合计 {} 项，属性键 {} 个，通过 {}，有意忽略 {}，疑似漏接 {}。",
        totals[0],
        all_fields.len(),
        totals[1],
        totals[2],
        totals[3]
    )
    .unwrap();
    let metadata = all_fields
        .values()
        .filter(|kind| **kind == Some(Key::Metadata))
        .count();
    let ignored_keys = all_fields
        .values()
        .filter(|kind| **kind == Some(Key::Ignored))
        .count();
    writeln!(
        report,
        "其中目录元数据 {metadata} 个，有意忽略 {ignored_keys} 个。"
    )
    .unwrap();
    writeln!(report, "\n## 属性键\n\n| 键 | 状态 |\n| --- | --- |").unwrap();
    for (key, kind) in all_fields {
        let label = match kind {
            Some(Key::Metadata) => "目录元数据",
            Some(Key::Ignored) => "有意忽略",
            Some(Key::Bound) => "有装配路径",
            Some(Key::Missing) => "已知未接",
            None => "未分类",
        };
        writeln!(report, "| `{key}` | {label} |").unwrap();
    }
    writeln!(
        report,
        "\n## 疑似漏接分类\n\n| 版本 | 分类 | 物品数 |\n| --- | --- | --- |"
    )
    .unwrap();
    for ((pack, category), count) in issue_counts {
        writeln!(report, "| {pack} | {category} | {count} |").unwrap();
    }
    writeln!(report, "\n## 疑似漏接\n\n{listed}").unwrap();
    let destination = std::env::var_os("OPENKART_TEST_EQUIPMENT_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("openkart-equipment-sweep.md"));
    std::fs::write(&destination, report)
        .map_err(|error| format!("{}: {error}", destination.display()))?;
    let known = known_issues()?;
    let added: Vec<_> = ledger.difference(&known).collect();
    if let Some(path) = std::env::var_os("OPENKART_TEST_EQUIPMENT_LEDGER") {
        let contents = ledger
            .iter()
            .map(|(pack, category, id, issue)| format!("{pack}\t{category}\t{id}\t{issue}\n"))
            .collect::<String>();
        std::fs::write(path, contents).map_err(|error| error.to_string())?;
    }
    assert!(
        unknown.is_empty(),
        "{} unclassified keys: {:?}",
        unknown.len(),
        unknown.iter().take(25).collect::<Vec<_>>()
    );
    assert!(
        added.is_empty(),
        "{} unlisted findings: {:?}. See {}",
        added.len(),
        &added[..added.len().min(20)],
        destination.display()
    );
    assert!(totals[0] > 0, "no equipment scanned");
    Ok(())
}

fn flying_pet_promotion(id: &str) -> bool {
    // P3563 enchant.xml groups these under flying-pet job changes. No TuneItem
    // in enchantProb.xml grants them through a vehicle factory socket.
    matches!(
        id,
        "201.1" | "202.1" | "203.1" | "204.1" | "205.1" | "206.1"
    )
}

fn p3563_value_only_xun_part(category: &str, id: &str, item: &Item) -> bool {
    category.ends_with("12")
        && part_slot(category).is_some()
        && id.parse::<u16>().is_ok_and(|id| (31..=40).contains(&id))
        && item.attr("id").is_none()
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_skid_mounts_the_authored_texture() -> Result<(), String> {
    let path = PathBuf::from(
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
    );
    let mut client = Client::open(&path)?;
    let mut inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    let mut item = inventory
        .items
        .remove(&("skidMark".into(), "3".into()))
        .ok_or("P3563 skid mark 3 missing")?;
    references(&mut client, "skidMark", &mut item)?;
    let rig = choose_rig(&mut client, &inventory, "any")?.ok_or("no kart for skid fixture")?;
    let stock = resolved_assembly(
        &mut client,
        &inventory,
        &rig,
        json!({"kartItemId": rig.id}),
        None,
    )?;
    client.begin_equipment_reads();
    let equipped = resolved_assembly(
        &mut client,
        &inventory,
        &rig,
        json!({"kartItemId": rig.id, "skidMarkId": 3}),
        None,
    )?;
    let reads = client.end_equipment_reads();
    let mut result = ResultRow::default();
    compare("skidMark", &item, &stock, &equipped, &mut result);
    close_resources(&item, &reads, &mut result);
    assert!(
        result.issues.is_empty(),
        "P3563 skidMark:3 {:?}",
        result.issues
    );
    assert!(
        result.changed,
        "P3563 skidMark:3 left the stock assembly unchanged"
    );
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn equipment_mode_resolves_plant_parts_for_each_race() -> Result<(), String> {
    let path = PathBuf::from(
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
    );
    let mut client = Client::open(&path)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    let rig = choose_rig(&mut client, &inventory, "classic")?.ok_or("missing classic kart")?;
    let assemble = |client: &mut Client<'_>, parts: Value| {
        resolved_assembly(
            client,
            &inventory,
            &rig,
            json!({"kartItemId": rig.id, "plantParts": parts}),
            None,
        )
    };
    let stock = assemble(&mut client, json!({}))?;
    let wheel = assemble(&mut client, json!({"wheel": 14}))?;
    let animal = assemble(&mut client, json!({"booster": 3}))?;
    let pump = assemble(&mut client, json!({"booster": 12}))?;
    let tuned = resolved_assembly(
        &mut client,
        &inventory,
        &rig,
        json!({"kartItemId": rig.id, "classicProgression": {"level": 5, "points": [0,0,0,10]}}),
        None,
    )?;
    assert_eq!(stock.words.len(), 6);
    for (i, mode) in MODES.into_iter().enumerate() {
        assert_eq!(stock.words[i].0[293] != 0., mode == RaceMode::SpeedTeam);
        let base = stock.words[i].0[269] as f32;
        assert_eq!(
            tuned.words[i].0[269],
            if mode.is_item() {
                (base + 0.05) as f64
            } else {
                base as f64
            },
            "{mode:?}"
        );
        assert_eq!(
            wheel.words[i].0[277] - stock.words[i].0[277],
            if mode.is_item() { 50. } else { 0. },
            "{mode:?}"
        );
        assert_eq!(
            animal.words[i].0[334] - stock.words[i].0[334],
            if mode.is_item() { 200. } else { 0. },
            "{mode:?}"
        );
        let expected = if matches!(mode, RaceMode::TimeAttack | RaceMode::InfiniteBoost) {
            3.
        } else {
            stock.words[i].0[308]
        };
        assert_eq!(pump.words[i].0[308], expected, "{mode:?}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_shared_kart_layers() -> Result<(), String> {
    let path = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut client = Client::open(&path)?;
    for (id, name) in [
        (645, "plasma13"),
        (1210, "tank2R"),
        (1218, "bike58"),
        (1170, "dragonSaberX"),
    ] {
        let rig = read_rig(&mut client, id, name)?;
        assert!(!read_actor_texture(&mut client, &rig.root, None, true)?.is_empty());
    }
    let local = "kart_/dragonSaberX";
    let (mask, details, _) = super::world::kart_layers(&mut client, local, Some("kart_/tank2"))?;
    assert_eq!(mask, format!("{local}/0.png"));
    assert_eq!(
        client.find_first(&details)?.unwrap().0,
        format!("{local}/1.png")
    );
    let (mask, details, overlay) = super::world::kart_layers(
        &mut client,
        "kart_/absent_fixture",
        Some("kart_/absent_shared"),
    )?;
    assert!(compose_layered_actor(
        &mut client,
        &mask,
        &details,
        Some(&overlay),
        None,
        None,
        None
    )
    .unwrap_err()
    .contains("Missing actor texture"));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_table_plate_paths() -> Result<(), String> {
    let path = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut client = Client::open(&path)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    let rig = choose_rig(&mut client, &inventory, "any")?.ok_or("missing kart")?;
    let mut decoded = 0;
    for ((category, key), item) in &inventory.items {
        if category != "plate" || !item.name.contains(['@', '.']) {
            continue;
        }
        let id = key.parse::<u16>().unwrap();
        let assembly = resolved_assembly(
            &mut client,
            &inventory,
            &rig,
            json!({"kartItemId": rig.id, "plateId": id}),
            None,
        )?;
        if matches!(id, 131 | 192 | 198) {
            assert!(assembly.cosmetics["plate"].is_null());
            continue;
        }
        let path = assembly.cosmetics["plate"]
            .as_str()
            .ok_or_else(|| format!("missing plate {id}"))?;
        assert!(path.ends_with(&format!("/plate/texture/{}.png", item.name)));
        let bytes = client.find(path)?.ok_or("missing selected plate")?;
        super::textures::decode_image(path, &bytes)?;
        decoded += 1;
    }
    assert_eq!(decoded, 48);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_uniform_model_case() -> Result<(), String> {
    let path = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut client = Client::open(&path)?;
    for (id, character) in [
        (34, "devilKim"),
        (44, "devilKim"),
        (109, "Lingling"),
        (118, "Lingling"),
        (129, "renewalRick"),
        (139, "Reto_Raincoat"),
        (140, "renewalRick"),
    ] {
        let name = character.to_ascii_lowercase();
        let (model, _) = client.read_character(&name)?;
        let costume =
            cosmetics::resolve_uniform(&mut client, &name, &model, &crate::EquipmentItem::Id(id))?
                .ok_or("missing costume")?;
        assert_eq!(costume.fixed_face, id == 34 || id == 44);
        for asset in [costume.model, costume.body, costume.mask] {
            assert!(client.find_exact(&asset)?.is_some(), "{asset}");
        }
    }
    let (model, _) = client.read_character("dao")?;
    assert!(
        cosmetics::resolve_uniform(&mut client, "dao", &model, &crate::EquipmentItem::Id(88))
            .is_err()
    );
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P219_DATA"]
fn p219_stock_actor_textures() -> Result<(), String> {
    let path = PathBuf::from(std::env::var_os("OPENKART_TEST_P219_DATA").unwrap());
    let mut client = Client::open(&path)?;
    let (kart, _) = client.read_kart("practice0")?;
    let (rider, _) = client.read_character("dao")?;
    read_actor_texture(&mut client, parent(&kart), None, true)?;
    read_actor_texture(&mut client, parent(&rider), None, false)?;
    Ok(())
}

use crate::assets::Client;
use crate::host::bootstrap::{parse_pack_table_root, table_attr};
use openkart_resources::parameters::{
    flying_pet_stats, RaceEquipment, RaceStockSource, XunParts, XunProgression,
    XunProgressionSelection, Xv1PartSelection, Xv1Parts, P3563_EXCEED_RULES_SHA256,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use openkart_resources::equipment::{
    catalog::{row_in, EquipmentSlot, ItemRow},
    ExceedSelection, PerformancePartSelection, RaceEquipmentSelection,
};

pub(crate) struct ResolvedRaceEquipment {
    pub item_id: u16,
    pub internal_id: String,
    pub engine_grade: Option<u16>,
    pub player_enchant_count: usize,
    pub fixed_plate_id: Option<u16>,
    pub build: RaceEquipment,
    pub player_enchant: bool,
    pub pet: Option<RacePetModel>,
    pub flying_pet: Option<RacePetModel>,
    pub exceed_wave: Option<String>,
    pub plant_tail_light: Option<String>,
}

pub(crate) fn modifies_physics(build: &RaceEquipment, player_enchant: bool) -> bool {
    player_enchant
        || build
            .classic_progression
            .as_ref()
            .is_some_and(|build| build.points.iter().any(|&points| points != 0))
        || build
            .xun_progression
            .as_ref()
            .is_some_and(XunProgression::has_allocated_points)
        || build.x_v1_parts.is_some()
        || build
            .xun_parts
            .as_ref()
            .is_some_and(|parts| parts.installed().next().is_some())
        || build
            .plant_parts
            .as_ref()
            .is_some_and(|parts| !parts.is_empty())
        || build.exceed.is_some()
        || build.flying_pet_stats.is_some()
}

#[derive(Debug, Clone)]
pub(crate) struct RacePetModel {
    pub id: u16,
    pub folders: Vec<String>,
    pub sound_folder: Option<String>,
}

pub(super) fn model_token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
}

fn pet_model(
    client: &mut Client<'_>,
    row: ItemRow<'_>,
    kind: &str,
    id: u16,
) -> Result<RacePetModel, String> {
    let name = row
        .attr("name")
        .filter(|name| model_token(name))
        .filter(|_| id != 0)
        .ok_or_else(|| format!("{kind} item {id} is unavailable in this pack"))?;
    let path = format!("{kind}_/{name}/param.bml");
    let bytes = client
        .find(&path)?
        .ok_or_else(|| format!("missing {kind} model definition {path}"))?;
    let definition = parse_pack_table_root(&path, &bytes)?;
    let mut folders = vec![format!("{kind}_/{name}")];
    for folder in table_attr(&definition, "addModelFolder")
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
    {
        if !model_token(folder) {
            return Err(format!("invalid {kind} model folder {folder}"));
        }
        folders.push(format!("{kind}_/{folder}"));
    }
    let sound_folder = table_attr(&definition, "petSound")
        .filter(|folder| model_token(folder))
        .map(str::to_owned);
    Ok(RacePetModel {
        id,
        folders,
        sound_folder,
    })
}

pub(super) fn optional_tables(
    client: &mut Client<'_>,
) -> Result<[std::sync::Arc<Value>; 2], String> {
    Ok([
        client.race_equipment_table(false)?.unwrap_or_default(),
        client.race_equipment_table(true)?.unwrap_or_default(),
    ])
}

fn equipment_row<'a>(
    base: &'a Value,
    local: &'a Value,
    kind: &str,
    id: u16,
) -> Result<ItemRow<'a>, String> {
    Ok(ItemRow {
        base: row_in(base, kind, id)?,
        localized: row_in(local, kind, id)?,
    })
}

/// Automatic arm policy follows the admitted speed race and vehicle identity.
/// The X prototype with manual arming is identified by both its grade-7
/// catalog row and its authored model in the P3563 pack.
pub(super) fn dual_boost_policy(
    mode: crate::RaceMode,
    grade: f64,
    modern: bool,
    model: &str,
    item_id: Option<u16>,
    body_auto: bool,
    option_auto: bool,
) -> (bool, bool) {
    let enabled = modern
        && grade >= 7.
        && matches!(
            mode,
            crate::RaceMode::TimeAttack
                | crate::RaceMode::InfiniteBoost
                | crate::RaceMode::SpeedSolo
                | crate::RaceMode::SpeedTeam
        );
    let manual =
        grade == 7. && model.eq_ignore_ascii_case("protoXM") && item_id.is_none_or(|id| id == 1097);
    let forced = grade == 7. && matches!(item_id, Some(1096 | 1106));
    // The stage consumes both the classifier state and the eligibility to arm.
    // A true P3563 body bit can arm with the player option off.
    let automatic = option_auto || body_auto;
    (
        enabled && automatic,
        enabled && (forced || body_auto || option_auto && !manual),
    )
}

fn exceed_wave(
    client: &mut Client<'_>,
    row: &ItemRow<'_>,
    kart_id: u16,
    grade: Option<u16>,
    selection: &ExceedSelection,
) -> Result<String, String> {
    let rarity = row
        .attr("uniqueLevel")
        .and_then(|level| level.parse::<usize>().ok())
        .and_then(|level| {
            [
                "Unique", "Legend", "Rare", "Normal", "Special", "Ultimate", "Epic",
            ]
            .get(level.checked_sub(1)?)
        })
        .ok_or("Exceed requires a catalog kart rarity")?;
    if grade != Some(9) || selection.upgrade_level != 5 || row.attr("kartType") == Some("1") {
        return Err("Exceed change requires an eligible level-5 grade-9 speed kart".into());
    }
    let path = "zeta_/cn/engine/exceedTypeChange.xml";
    let bytes = client
        .find(path)?
        .ok_or("this pack does not contain Exceed change rules")?;
    let root = parse_pack_table_root(path, &bytes)?;
    let group = |name: &str| {
        root["children"]
            .as_array()
            .and_then(|children| children.iter().find(|node| node["name"] == name))
            .and_then(|node| node["children"].as_array())
            .ok_or_else(|| format!("Exceed rules missing {name}"))
    };
    if !group("exceedTypeChangeFee")?
        .iter()
        .any(|node| node["name"] == *rarity)
        || group("unableExceedTypeChange")?
            .iter()
            .any(|node| table_attr(node, "id").and_then(|id| id.parse().ok()) == Some(kart_id))
    {
        return Err(format!(
            "Exceed change is prohibited for kart item {kart_id}"
        ));
    }
    let row = group("exceedTypeList")?
        .iter()
        .find(|node| {
            table_attr(node, "id").and_then(|id| id.parse().ok()) == Some(selection.change.type_id)
        })
        .ok_or("unknown Exceed type in the local pack")?;
    let number =
        |name: &str| table_attr(row, name).and_then(openkart_resources::parse_decimal_number);
    let stat = |name: &str| selection.change.fields.get(name).and_then(Value::as_f64);
    if !number("chargeInstAccelGaugeByWall")
        .zip(stat("chargeInstAccelGaugeByWall"))
        .is_some_and(|(a, b)| a as f32 == b as f32)
        || !number("chargerSystemboosterUseCount")
            .zip(stat("chargerSystemBoosterUseCount"))
            .is_some_and(|(a, b)| a == b)
        || !number("accelGaugeMinUsable")
            .zip(stat("instAccelGaugeLength"))
            .zip(stat("instAccelGaugeMinUsable"))
            .is_some_and(|((percent, total), minimum)| {
                total > 0. && (total * percent / 100. - minimum).abs() < 0.001
            })
    {
        return Err("Exceed driving profile disagrees with the local pack".into());
    }
    table_attr(row, "exceedWaveType")
        .filter(|name| model_token(name))
        .map(str::to_owned)
        .ok_or_else(|| "Exceed type has no authored effect identity".into())
}

fn x_v1_parts(
    client: &mut Client<'_>,
    engine_grade: Option<u16>,
    slots: Xv1PartSelection,
) -> Result<Xv1Parts, String> {
    let engine_grade = engine_grade
        .filter(|grade| matches!(grade, 7 | 8))
        .ok_or("only a grade-7 or grade-8 catalog item can equip X/V1 parts")?;
    let rules_directory = format!("zeta_/{}/parts", client.pack_region());
    let mut load = |file| {
        let path = format!("{rules_directory}/{file}");
        let file = client
            .find_exact(&path)?
            .ok_or_else(|| format!("missing authored X/V1 parts table {path}"))?;
        parse_pack_table_root(&path, &file.bytes)
    };
    Ok(Xv1Parts {
        engine_grade,
        slots,
        parts_const: load("partsConst.xml")?,
        parts_params: load("partsParams.xml")?,
    })
}

pub(super) fn xun_body_source(
    client: &mut Client<'_>,
    stock_type: f64,
) -> Result<(RaceStockSource, Option<String>), String> {
    if client.pack_region() == "cn" && (1. ..=10.).contains(&stock_type) && stock_type.fract() == 0.
    {
        let path = "zeta_/cn/engine/exceedTypeChange.xml";
        let rules = client.find_exact(path)?.filter(|file| {
            format!("{:x}", Sha256::digest(&file.bytes)) == P3563_EXCEED_RULES_SHA256
        });
        if let Some(rules) = rules {
            let root = parse_pack_table_root(path, &rules.bytes)?;
            let list = root["children"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|node| node["name"] == "exceedTypeList")
                .ok_or("audited Exceed rules have no type list")?;
            let wave = row_in(list, "exceedType", stock_type as u16)?
                .and_then(|row| table_attr(row, "exceedWaveType"))
                .filter(|name| model_token(name))
                .map(str::to_owned);
            return Ok((RaceStockSource::P3563XunBody, wave));
        }
    }
    Ok((RaceStockSource::XunBody, None))
}

fn xun_progression(
    client: &mut Client<'_>,
    selection: XunProgressionSelection,
) -> Result<XunProgression, String> {
    let region = client.pack_region().to_owned();
    let mut load = |suffix| {
        let path = format!("zeta_/{region}/{suffix}");
        let file = client
            .find_exact(&path)?
            .ok_or_else(|| format!("missing authored Xun progression table {path}"))?;
        parse_pack_table_root(&path, &file.bytes)
    };
    Ok(XunProgression {
        selection,
        tuning: load("engine/kart12TuningData.xml")?,
        abilities: load("enchant/enchant.xml")?,
    })
}

fn default_factory_abilities(row: &ItemRow<'_>) -> Result<Vec<u16>, String> {
    let mut default_abilities = Vec::new();
    if let Some(text) = row
        .attr("defaultEnchant")
        .filter(|text| !text.trim().is_empty())
    {
        for value in text.split(',') {
            let id = value
                .trim()
                .parse::<u16>()
                .map_err(|_| "invalid authored default enchant")?;
            if id != 0 {
                default_abilities.push(id);
            }
        }
    }
    Ok(default_abilities)
}

// Fixed plates use localized names and region suffixes. Accept only a
// single texture stem, independently of the stricter vehicle model grammar.
fn plate_stem(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '@'))
}

pub(super) fn fixed_plate_model(
    client: &mut Client<'_>,
    id: u16,
) -> Result<Option<String>, String> {
    let [base, local] = optional_tables(client)?;
    let row = equipment_row(&base, &local, "plate", id)?;
    Ok(row
        .attr("name")
        .filter(|name| plate_stem(name))
        .map(str::to_owned))
}

pub(super) fn stock_factory_abilities(
    client: &mut Client<'_>,
    item_id: u16,
    model: &str,
) -> Result<Vec<u16>, String> {
    let [base, local] = optional_tables(client)?;
    let row = equipment_row(&base, &local, "kart", item_id)?;
    if row
        .attr("name")
        .is_some_and(|name| name.trim().eq_ignore_ascii_case(model))
    {
        default_factory_abilities(&row)
    } else {
        Ok(Vec::new())
    }
}

pub(super) fn enchant_socket_count(authored: Option<&str>) -> Result<usize, String> {
    match authored.map(str::trim) {
        None | Some("" | "0" | "3") => Ok(3),
        Some("2") => Ok(2),
        Some(value) => Err(format!("invalid BodyParam defaultSocket {value}")),
    }
}

pub(super) fn enchant_table(client: &mut Client<'_>) -> Result<Option<Value>, String> {
    let candidates = ["bml", "xml"]
        .map(|extension| format!("zeta_/{}/enchant/enchant.{extension}", client.pack_region()));
    client
        .find_first(&candidates)?
        .map(|(path, bytes)| parse_pack_table_root(&path, &bytes))
        .transpose()
}

pub(crate) fn validate_kart_id(client: &mut Client<'_>, kart: &str, id: u16) -> Result<(), String> {
    let [base, local] = optional_tables(client)?;
    let row = equipment_row(&base, &local, "kart", id)?;
    kart_identity(&row, kart, id).map(|_| ())
}

pub(crate) fn selected_kart_identity(
    client: &mut Client<'_>,
    kart: &str,
    id: u16,
) -> Result<(u16, String), String> {
    let [base, local] = optional_tables(client)?;
    let registered = crate::assets::registered_kart([base.as_ref(), local.as_ref()], kart)
        .map(|(id, _, grade)| (id, grade));
    let selected = select_kart(&base, &local, kart, id, registered)?;
    Ok((selected.id, selected.name.to_owned()))
}

fn kart_identity<'a>(row: &ItemRow<'a>, kart: &str, id: u16) -> Result<&'a str, String> {
    row.attr("name")
        .map(str::trim)
        .filter(|name| name.eq_ignore_ascii_case(kart))
        .ok_or_else(|| format!("kart item {id} does not resolve to model {kart}"))
}

pub(super) struct SelectedKart<'a> {
    pub id: u16,
    pub name: &'a str,
    pub row: ItemRow<'a>,
    pub registered_grade: Option<u16>,
}

pub(super) fn select_kart<'a>(
    base: &'a Value,
    local: &'a Value,
    kart: &str,
    id: u16,
    registered: Option<(u16, u16)>,
) -> Result<SelectedKart<'a>, String> {
    let row = equipment_row(base, local, "kart", id)?;
    let name = kart_identity(&row, kart, id)?;
    let mut selected = SelectedKart {
        id,
        name,
        row,
        registered_grade: None,
    };
    if let Some((canonical, grade)) = registered {
        if canonical == id {
            selected.registered_grade = Some(grade);
        } else {
            let row = equipment_row(base, local, "kart", canonical)?;
            // A regional overlay can reuse the preferred base ID for a different model.
            // In that case the validated selection owns both identity and equipment fields.
            if let Ok(name) = kart_identity(&row, kart, canonical) {
                selected = SelectedKart {
                    id: canonical,
                    name,
                    row,
                    registered_grade: Some(grade),
                };
            }
        }
    }
    Ok(selected)
}

fn plant_effect_matches_mode(node: &Value, mode: crate::RaceMode) -> bool {
    use crate::RaceMode;

    let game_type = match mode {
        // Retain the existing Infinite Boost policy until its gameType is known.
        RaceMode::TimeAttack | RaceMode::InfiniteBoost => "TimeAttack",
        RaceMode::SpeedSolo => "SpeedIndi",
        RaceMode::SpeedTeam => "SpeedTeam",
        RaceMode::ItemSolo => "ItemIndi",
        RaceMode::ItemTeam => "ItemTeam",
    };
    table_attr(node, "gameType")
        .filter(|modes| !modes.trim().is_empty())
        .is_none_or(|modes| modes.split(';').any(|token| token.trim() == game_type))
}

fn plant_parts(
    client: &mut Client<'_>,
    kart: &str,
    mode: crate::RaceMode,
    parts: &PerformancePartSelection,
) -> Result<(serde_json::Map<String, Value>, Option<String>), String> {
    let locale = client.pack_region();
    let candidates =
        ["bml", "xml"].map(|ext| format!("zeta_/{locale}/enchant/enchantMaterials.{ext}"));
    let (path, bytes) = client
        .find_first(&candidates)?
        .ok_or("pack has no authored plant part definitions")?;
    let definitions = parse_pack_table_root(&path, &bytes)?;
    if definitions["name"] != "CompatibilityList" {
        return Err(format!("{path}: invalid plant part definition root"));
    }
    let catalog = super::cosmetics::equipment_catalog(client)?;
    let mut build = serde_json::Map::new();
    let mut tail_light = None;
    for (slot, category, selector) in [
        ("engine", EquipmentSlot::PlantEngine, &parts.engine),
        ("handle", EquipmentSlot::PlantHandle, &parts.handle),
        ("wheel", EquipmentSlot::PlantWheel, &parts.wheel),
        ("booster", EquipmentSlot::PlantBooster, &parts.booster),
    ] {
        let Some(selector) = selector else { continue };
        let part = catalog.select(category, selector, 0., kart)?;
        let category = category.categories()[0].1;
        let group = row_in(&definitions, "ItemCat", category.parse().unwrap())?
            .ok_or_else(|| format!("plant category {category} has no definitions"))?;
        let definition = row_in(group, "Item", part.id)?.ok_or_else(|| {
            format!(
                "plant part {category}:{} has no authored definition",
                part.id
            )
        })?;
        let mut build_row =
            serde_json::json!({"family": "legacy", "slot": slot, "itemId": part.id});
        for (name, field, additive) in [
            ("EnchanterAddSpec", "legacySpec", true),
            ("EnchanterSetSpec", "legacySetSpec", false),
        ] {
            let mut children = definition["children"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|node| node["name"] == name);
            let Some(node) = children.next() else {
                continue;
            };
            if children.next().is_some() {
                return Err(format!(
                    "plant part {category}:{} duplicates {name}",
                    part.id
                ));
            }
            if !plant_effect_matches_mode(node, mode) {
                continue;
            }
            let mut fields = serde_json::Map::new();
            for attribute in node["attributes"].as_array().into_iter().flatten() {
                let (Some(key), Some(value)) =
                    (attribute["name"].as_str(), attribute["value"].as_str())
                else {
                    continue;
                };
                match key {
                    "gameType"
                    | "TransAccelFactor"
                    | "BoostAccelFactor"
                    | "startForwardAccelFactorItem"
                    | "envmap" => {}
                    "tailLampColor" if !additive && tail_light.is_none() => {
                        let words = value
                            .split_whitespace()
                            .map(str::parse::<u8>)
                            .collect::<Result<Vec<_>, _>>();
                        if words.as_ref().map_or(true, |words| words.len() != 4) {
                            return Err(format!(
                                "plant part {category}:{} has invalid tail-lamp color",
                                part.id
                            ));
                        }
                        tail_light = Some(value.to_owned());
                    }
                    "tailLampColor" => {}
                    _ => {
                        let numeric = openkart_resources::parse_decimal_number(value)
                            .filter(|value| value.is_finite())
                            .ok_or_else(|| {
                                format!("plant part {category}:{} has invalid {key}", part.id)
                            })?;
                        if additive || numeric > 0. {
                            fields.insert(key.to_owned(), (numeric as f32 as f64).into());
                        }
                    }
                }
            }
            build_row[field] = Value::Object(fields);
        }
        if build_row.get("legacySpec").is_none() && build_row.get("legacySetSpec").is_none() {
            let effect_mode = match mode {
                crate::RaceMode::TimeAttack | crate::RaceMode::InfiniteBoost => "Time Attack",
                _ => mode.as_str(),
            };
            return Err(format!(
                "plant part {category}:{} has no {effect_mode} effects",
                part.id
            ));
        }
        build.insert(slot.to_owned(), build_row);
    }
    Ok((build, tail_light))
}

pub(crate) fn resolve(
    client: &mut Client<'_>,
    kart: &str,
    mode: crate::RaceMode,
    selection: RaceEquipmentSelection,
) -> Result<ResolvedRaceEquipment, String> {
    let base = client
        .race_equipment_table(false)?
        .ok_or("pack has no item table for race equipment")?;
    let local = client.race_equipment_table(true)?.unwrap_or_default();
    resolve_with_tables(client, kart, mode, selection, &base, &local)
}

pub(super) fn resolve_with_tables(
    client: &mut Client<'_>,
    kart: &str,
    mode: crate::RaceMode,
    selection: RaceEquipmentSelection,
    base: &Value,
    local: &Value,
) -> Result<ResolvedRaceEquipment, String> {
    let kart_item_id = selection
        .kart_item_id
        .ok_or("race equipment with garage or pet options requires kartItemId")?;
    let factory_abilities = selection.factory_abilities.unwrap_or_default();
    let registered =
        crate::assets::registered_kart([base, local], kart).map(|(id, _, grade)| (id, grade));
    let selected = select_kart(base, local, kart, kart_item_id, registered)?;
    let kart_item_id = selected.id;
    let internal_id = selected.name.to_owned();
    let row = selected.row;
    let engine_grade = match selected.registered_grade {
        Some(grade) => Some(grade),
        None => row
            .attr("engineGrade")
            .map(|grade| grade.trim().parse())
            .transpose()
            .map_err(|_| "invalid kart engine grade")?,
    };
    let default_abilities = default_factory_abilities(&row)?;
    if !factory_abilities.is_empty()
        && (!default_abilities.is_empty() || !matches!(row.attr("enchant"), Some("true" | "1")))
    {
        return Err(format!(
            "kart item {} does not support a player enchant socket",
            kart_item_id
        ));
    }
    if selection.classic_progression.is_some() && !engine_grade.is_some_and(|grade| grade <= 6) {
        return Err("this catalog item has no supported classic progression".into());
    }
    if let Some(progression) = &selection.xun_progression {
        if engine_grade != Some(9) || row.attr("kartType") == Some("1") {
            return Err("Xun speed skills require an eligible grade-9 speed kart".into());
        }
        if selection
            .exceed
            .as_ref()
            .is_some_and(|change| change.upgrade_level != progression.level)
        {
            return Err("Exceed change does not match the selected Xun progression level".into());
        }
    }

    let (plant_parts, plant_tail_light) = if let Some(parts) = &selection.plant_parts {
        if !engine_grade.is_some_and(|grade| grade <= 6) {
            return Err(format!("plant parts are incompatible with kart {kart}"));
        }
        let (build, tail_light) = plant_parts(client, kart, mode, parts)?;
        (Some(build), tail_light)
    } else {
        (None, None)
    };
    let xun_parts = selection
        .xun_parts
        .as_ref()
        .map(|parts| {
            if engine_grade != Some(9) {
                return Err("only a grade-9 catalog item can equip Xun parts".into());
            }
            let catalog = super::cosmetics::equipment_catalog(client)?;
            let select = |slot, selector: &Option<_>| {
                selector
                    .as_ref()
                    .map(|selector| {
                        let part = catalog.select_grade(slot, selector, 9, kart)?;
                        if !matches!(part.row.attr("uniqueLevel"), Some("1" | "2" | "3" | "4")) {
                            return Err(format!(
                                "Xun {} item {} has no authored part rarity",
                                part.tag, part.id
                            ));
                        }
                        u8::try_from(part.id).map_err(|_| {
                            format!("Xun {} item {} is out of range", part.tag, part.id)
                        })
                    })
                    .transpose()
            };
            Ok::<_, String>(XunParts {
                engine: select(EquipmentSlot::PartsEngine, &parts.engine)?,
                handle: select(EquipmentSlot::PartsHandle, &parts.handle)?,
                wheel: select(EquipmentSlot::PartsWheel, &parts.wheel)?,
                booster: select(EquipmentSlot::PartsBooster, &parts.booster)?,
            })
        })
        .transpose()?;

    let exceed_wave = selection
        .exceed
        .as_ref()
        .map(|exceed| exceed_wave(client, &row, kart_item_id, engine_grade, exceed))
        .transpose()?;
    let (pet, flying_pet) = if selection.pet_id.is_some() || selection.flying_pet_id.is_some() {
        let catalog = super::cosmetics::equipment_catalog(client)?;
        let mut load = |slot, kind, selector: Option<_>| {
            selector
                .map(|value| {
                    let item = catalog.select(slot, &value, 0., kart)?;
                    pet_model(client, item.row, kind, item.id)
                })
                .transpose()
        };
        (
            load(EquipmentSlot::Pet, "pet", selection.pet_id)?,
            load(
                EquipmentSlot::FlyingPet,
                "flyingPet",
                selection.flying_pet_id,
            )?,
        )
    } else {
        (None, None)
    };
    let flying_pet_stats = if let Some(pet) = &flying_pet {
        let path = format!(
            "{}/param@{}.bml",
            pet.folders[0],
            client.region().to_ascii_lowercase()
        );
        let bytes = client.find(&path)?.ok_or_else(|| {
            format!(
                "flying-pet item {} has no localized physics definition at {path}",
                pet.id
            )
        })?;
        Some(flying_pet_stats(&parse_pack_table_root(&path, &bytes)?)?)
    } else {
        None
    };
    let xun_part_table = if xun_parts
        .as_ref()
        .is_some_and(|parts| parts.installed().next().is_some())
    {
        let path = format!("zeta_/{}/engine/partsConst.xml", client.pack_region());
        let bytes = client
            .find(&path)?
            .ok_or_else(|| format!("missing Xun kart parts table {path}"))?;
        Some(parse_pack_table_root(&path, &bytes)?)
    } else {
        None
    };
    Ok(ResolvedRaceEquipment {
        item_id: kart_item_id,
        internal_id,
        engine_grade,
        player_enchant_count: factory_abilities.len(),
        fixed_plate_id: row
            .attr("fixedPlateId")
            .and_then(|value| value.trim().parse().ok()),
        pet,
        flying_pet,
        exceed_wave,
        player_enchant: factory_abilities.iter().any(|&ability| ability != 0),
        plant_tail_light,
        build: RaceEquipment {
            factory_abilities: if factory_abilities.is_empty() {
                default_abilities
            } else {
                factory_abilities
            },
            classic_progression: selection.classic_progression,
            xun_progression: selection
                .xun_progression
                .map(|selection| xun_progression(client, selection))
                .transpose()?,
            x_v1_parts: selection
                .x_v1_parts
                .filter(|slots| !slots.is_empty())
                .map(|slots| x_v1_parts(client, engine_grade, slots))
                .transpose()?,
            xun_part_table,
            xun_parts,
            plant_parts,
            exceed: selection.exceed.map(|exceed| exceed.change),
            flying_pet_stats,
            ..RaceEquipment::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RaceMode;
    use openkart_resources::parameters::ClassicProgression;
    use serde_json::json;

    #[test]
    fn plant_effects_match_only_the_authored_race_modes() {
        let definitions = parse_pack_table_root(
            "enchantMaterials.xml",
            br#"<?xml version="1.0" encoding="UTF-16"?>
            <CompatibilityList>
                <ItemCat id="43"><Item id="6">
                    <EnchanterAddSpec gameType="SpeedIndi;SpeedIndiShadow;SpeedTeam;SpeedTeamShadow;F1SpeedGame;SpeedMatch;TimeAttack;VersusModeIndi;RoadBlockSpeed;StealthSpeedIndi;VersusModePursuit" dragFactor="-0.0021"/>
                </Item></ItemCat>
                <ItemCat id="45"><Item id="14">
                    <EnchanterAddSpec gameType="ItemIndi;ItemIndiSpecia;ItemIndiRandom;ItemTeam;ItemTeamSpecia;BattleTeam;ItemMatch;StealthItemIndi" driftEscapeForce="50" driftMaxGauge="40"/>
                </Item></ItemCat>
                <ItemCat id="46">
                    <Item id="3"><EnchanterAddSpec gameType="ItemIndi;ItemIndiSpecia;ItemIndiRandom;ItemTeam;ItemTeamSpecia;BattleTeam;ItemMatch;StealthItemIndi" animalBoosterTime="200"/></Item>
                    <Item id="11"><EnchanterSetSpec gameType="BattleTeam" itemSlotCapacity="3"/></Item>
                    <Item id="12"><EnchanterSetSpec gameType="TimeAttack" speedSlotCapacity="3"/></Item>
                </ItemCat>
            </CompatibilityList>"#,
        )
        .unwrap();
        use RaceMode::{InfiniteBoost, ItemSolo, ItemTeam, SpeedSolo, SpeedTeam, TimeAttack};
        let item_modes = [ItemSolo, ItemTeam].as_slice();
        for (category, id, allowed) in [
            (45, 14, item_modes),
            (46, 3, item_modes),
            (46, 11, &[]),
            (46, 12, &[TimeAttack, InfiniteBoost]),
            (43, 6, &[SpeedSolo, SpeedTeam, TimeAttack, InfiniteBoost]),
        ] {
            let group = row_in(&definitions, "ItemCat", category).unwrap().unwrap();
            let part = row_in(group, "Item", id).unwrap().unwrap();
            let effect = &part["children"][0];
            for mode in RaceMode::ALL {
                assert_eq!(
                    plant_effect_matches_mode(effect, mode),
                    allowed.contains(&mode),
                    "plant part {category}:{id}, {mode:?}"
                );
            }
        }
    }

    #[test]
    fn plant_effect_modes_use_exact_tokens() {
        let effect = |value: &str| json!({"attributes": [{"name": "gameType", "value": value}]});
        for (mode, token, lookalike) in [
            (RaceMode::SpeedSolo, "SpeedIndi", "SpeedIndiShadow"),
            (RaceMode::SpeedTeam, "SpeedTeam", "SpeedTeamShadow"),
            (RaceMode::ItemSolo, "ItemIndi", "ItemIndiRandom"),
            (RaceMode::ItemTeam, "ItemTeam", "ItemTeamSpecia"),
        ] {
            let allowed = effect(&format!("{lookalike}; {token} "));
            let denied = effect(lookalike);
            for candidate in RaceMode::ALL {
                assert_eq!(
                    plant_effect_matches_mode(&allowed, candidate),
                    candidate == mode,
                    "{token}, {candidate:?}"
                );
                assert!(!plant_effect_matches_mode(&denied, candidate));
            }
        }
        for mode in RaceMode::ALL {
            assert!(plant_effect_matches_mode(&effect(" "), mode));
            assert!(plant_effect_matches_mode(&json!({}), mode));
        }
    }

    #[test]
    fn localized_plate_stems_are_not_paths_or_model_ids() {
        assert!(plate_stem("번호_1@zz"));
        assert!(!model_token("번호_1@zz"));
        for invalid in ["", "../plate", "a/b", "a\\b", "a.png", "a:b", "a\0"] {
            assert!(!plate_stem(invalid));
        }
    }

    #[test]
    fn performance_flag_distinguishes_physics_from_cosmetics() {
        let mut build = RaceEquipment {
            factory_abilities: vec![201],
            classic_progression: Some(ClassicProgression {
                level: 1,
                points: [0; 4],
            }),
            xun_parts: Some(XunParts::default()),
            ..RaceEquipment::default()
        };
        assert!(!modifies_physics(&build, false));
        assert!(modifies_physics(&build, true));
        build.classic_progression.as_mut().unwrap().points[1] = 1;
        assert!(modifies_physics(&build, false));
        build.classic_progression = None;
        build.xun_parts.as_mut().unwrap().booster = Some(130);
        assert!(modifies_physics(&build, false));
        build.xun_parts = None;
        build.flying_pet_stats = Some(Default::default());
        assert!(modifies_physics(&build, false));
        build.flying_pet_stats = None;
        assert!(!modifies_physics(&build, false));
    }

    #[test]
    fn localized_rebinding_cannot_inherit_a_different_model_grade_or_equipment() {
        let kart = json!({"name":"kart","attributes": [
            {"name":"id", "value":"7"},
            {"name": "name", "value": "tank1"},
            {"name": "engineGrade", "value": "5"},
            {"name": "enchant", "value": "true"},
        ]});
        let base = json!({"children":[kart]});
        let local = json!({"children":[{"name":"kart","attributes": [
            {"name":"id", "value":"7"}, {"name":"name", "value":"formula15"}
        ]}]});
        let duplicates = json!({"children":[kart, kart]});
        assert!(equipment_row(&base, &duplicates, "kart", 7).is_err());
        assert!(equipment_row(&duplicates, &local, "kart", 7).is_err());
        let rebound = equipment_row(&base, &local, "kart", 7).unwrap();
        assert_eq!(rebound.attr("name"), Some("formula15"));
        assert_eq!(rebound.attr("engineGrade"), None);
        assert_eq!(rebound.attr("enchant"), None);
    }

    #[test]
    fn equipment_uses_authored_factory_abilities_and_socket_count() {
        let base = json!({"attributes":[{"name":"defaultEnchant","value":"703, 0,603"}]});
        let row = ItemRow {
            base: Some(&base),
            localized: None,
        };
        assert_eq!(default_factory_abilities(&row).unwrap(), [703, 603]);
        assert_eq!(enchant_socket_count(Some("2")).unwrap(), 2);
        assert_eq!(enchant_socket_count(None).unwrap(), 3);
    }

    #[test]
    fn p3563_dual_eligibility_matches_stage_ready_cases() {
        // Native stage at the start of the ready window, at 200 km/h.
        // See P3563_DRIVING_ALIGNMENT.md and native-dual.json.
        for mode in [RaceMode::TimeAttack, RaceMode::InfiniteBoost] {
            assert_eq!(
                dual_boost_policy(mode, 8., true, "v1", Some(1305), false, true),
                (true, true)
            );
            assert_eq!(
                dual_boost_policy(mode, 8., true, "v1", Some(1305), false, false),
                (false, false)
            );
            assert_eq!(
                dual_boost_policy(mode, 8., true, "v1", Some(1305), true, false),
                (true, true)
            );
        }
        assert_eq!(
            dual_boost_policy(RaceMode::ItemSolo, 8., true, "v1", Some(1305), true, true),
            (false, false)
        );
        // Standard P2626 1204 records a false body bit and a true global option.
        assert_eq!(
            dual_boost_policy(
                RaceMode::TimeAttack,
                7.,
                true,
                "standard",
                Some(1204),
                false,
                true
            ),
            (true, true)
        );
    }

    #[test]
    fn automatic_dual_boost_arms_only_for_eligible_models() {
        assert_eq!(
            dual_boost_policy(
                RaceMode::TimeAttack,
                7.,
                true,
                "protoXA",
                Some(1096),
                false,
                true
            ),
            (true, true)
        );
        assert_eq!(
            dual_boost_policy(
                RaceMode::TimeAttack,
                7.,
                true,
                "protoXA",
                Some(1106),
                false,
                true
            ),
            (true, true)
        );
        assert_eq!(
            dual_boost_policy(
                RaceMode::InfiniteBoost,
                7.,
                true,
                "protoXM",
                Some(1097),
                false,
                true
            ),
            (true, false)
        );
        assert_eq!(
            dual_boost_policy(RaceMode::TimeAttack, 6., true, "unknown", None, false, true),
            (false, false)
        );
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_item_enchant_groups_are_separate_from_kart_defaults() -> Result<(), String> {
        use std::collections::{BTreeMap, BTreeSet};
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").expect("P3563 Data directory");
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        let table = enchant_table(&mut client)?.expect("P3563 enchant table");
        let path = "zeta_/cn/engine/kart12TuningData.xml";
        let file = client.find_exact(path)?.ok_or("missing Xun skill table")?;
        let tuning = parse_pack_table_root(path, &file.bytes)?;
        let skills = tuning["children"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "tuningSkillSet")
            .unwrap();
        let mut groups = BTreeMap::new();
        for skill in skills["children"].as_array().unwrap() {
            let id = table_attr(skill, "idx").unwrap().parse::<u16>().unwrap();
            let group = table_attr(skill, "tuneGroupId")
                .unwrap()
                .parse::<u16>()
                .unwrap();
            if id >= 10 {
                assert!(groups.insert(id, group).is_none());
            }
        }
        assert_eq!(
            groups,
            (10..=21)
                .zip([511, 512, 513, 514, 521, 522, 523, 524, 531, 532, 533, 534])
                .collect()
        );
        let mut tiers = BTreeSet::new();
        let mut counts = [BTreeMap::new(), BTreeMap::new()];
        for group in table["children"].as_array().unwrap() {
            let id = table_attr(group, "id").unwrap().parse::<u16>().unwrap();
            let xun = groups.values().any(|&group| group == id);
            if !xun && !(101..=120).contains(&id) {
                continue;
            }
            let levels = group["children"].as_array().unwrap();
            if xun {
                assert_eq!(levels.len(), 5, "group {id}");
            }
            for tier in levels {
                let level = table_attr(tier, "id").unwrap().parse::<u16>().unwrap();
                assert!(tiers.insert((id, level)));
                for effect in tier["children"].as_array().unwrap() {
                    *counts[usize::from(xun)]
                        .entry(effect["name"].as_str().unwrap())
                        .or_insert(0) += 1;
                }
            }
        }
        assert_eq!(
            counts[0],
            BTreeMap::from([
                ("EnchanterShield", 49),
                ("EnchanterGain", 20),
                ("EnchanterFiredGain", 4),
                ("EnchanterFiringGain", 3),
                ("EnchanterGetLucci", 3),
                ("EnchanterWaterEscape", 1),
                ("EnchanterTwoRocket", 1),
            ])
        );
        assert_eq!(
            counts[1],
            BTreeMap::from([
                ("EnchanterShield", 75),
                ("EnchanterGain", 30),
                ("EnchanterFiredGain", 5),
                ("EnchanterFiringGain", 5),
                ("EnchanterWaterEscape", 5),
            ])
        );
        let expected = (101..=120).flat_map(|id| {
            let max = match id {
                104 | 109 | 110 | 112 | 113 | 115 | 116 | 117 => 1,
                _ => 3,
            };
            (1..=max).map(move |tier| (id, tier))
        });
        let xun = groups
            .values()
            .flat_map(|&id| (1..=5).map(move |tier| (id, tier)));
        assert_eq!(tiers, expected.chain(xun).collect());

        // Check both source tables, including defaults hidden by localized rows.
        let mut defaults = BTreeSet::new();
        for table in optional_tables(&mut client)? {
            for kart in table["children"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["name"] == "kart")
            {
                defaults.extend(default_factory_abilities(&ItemRow {
                    base: Some(kart),
                    localized: None,
                })?);
            }
        }
        // Code 101 encodes group 1, tier 1. It cannot equip item group 101.
        assert!(defaults.contains(&101));
        assert!(defaults
            .iter()
            .all(|id| (1..=9).contains(&(id / 100)) && (1..=3).contains(&(id % 100))));
        Ok(())
    }
}

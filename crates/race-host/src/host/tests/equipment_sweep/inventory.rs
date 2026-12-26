//! Read the expectations independently of the desktop equipment resolver.
use super::super::bootstrap::parse_pack_table_root;
use super::{sweep_modes, RaceMode};
use crate::assets::{table_attr, Client};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) const PARTS: [&str; 4] = ["engine", "handle", "wheel", "booster"];
pub(super) const PARAMS: [&str; 4] = [
    "TransAccelFactor",
    "SteerConstraint",
    "DriftEscapeForce",
    "NormalBoosterTime",
];

// These are equipable ItemTable categories. The remaining ItemTable categories
// are shop, inventory, quest or consumable entries rather than race equipment.
const SLOTS: &[(&str, &str)] = &[
    ("character", "1"),
    ("color", "2"),
    ("kart", "3"),
    ("plate", "4"),
    ("goggle", "8"),
    ("balloon", "9"),
    ("headBand", "11"),
    ("headPhone", "12"),
    ("handGearL", "16"),
    ("uniform", "18"),
    ("decal", "20"),
    ("pet", "21"),
    ("aura", "26"),
    ("skidMark", "27"),
    ("specialKit", "30"),
    ("ridColor", "31"),
    ("rpLucciBonus", "32"),
    ("tuneEnginePatch", "43"),
    ("tuneHandle", "44"),
    ("tuneWheel", "45"),
    ("tuneSupportKit", "46"),
    ("flyingPet", "52"),
    ("partsEngine", "63"),
    ("partsHandle", "64"),
    ("partsWheel", "65"),
    ("partsBooster", "66"),
    ("partsCoating", "68"),
    ("partsTailLamp", "69"),
    ("dye", "70"),
    ("partsEngine12", "72"),
    ("partsHandle12", "73"),
    ("partsWheel12", "74"),
    ("partsBooster12", "75"),
    ("partsCoating12", "76"),
    ("partsTailLamp12", "77"),
    ("partsBoosterEffect12", "78"),
    ("tempLicense", "10"),
    ("tachometer", "60"),
];

pub(super) fn children(node: &Value) -> impl Iterator<Item = &Value> {
    node["children"].as_array().into_iter().flatten()
}

fn attrs(node: &Value) -> impl Iterator<Item = (&str, &str)> {
    node["attributes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|attr| Some((attr["name"].as_str()?, attr["value"].as_str()?.trim())))
}

fn find<'a>(node: &'a Value, tag: &str) -> Option<&'a Value> {
    children(node).find(|row| row["name"] == tag)
}

fn document(client: &mut Client<'_>, stem: &str) -> Result<Option<Value>, String> {
    for extension in ["xml", "bml"] {
        let path = format!("{stem}.{extension}");
        if let Some(bytes) = client.find(&path)? {
            return Ok(Some(parse_pack_table_root(&path, &bytes)?));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Key {
    Metadata,
    Ignored,
    Bound,
    Missing,
}

pub(super) fn disposition(source: &str, key: &str) -> Option<Key> {
    use Key::*;
    Some(match (source, key) {
        (
            "item",
            "id" | "name" | "uniqueLevel" | "grade" | "baseKart" | "addonId" | "subCat"
            | "removable" | "disassemble" | "t1ImageName" | "hideInGarage" | "hideItem"
            | "shopModel" | "kartType" | "notUseForOther" | "tuneGroupId" | "isAdditional",
        ) => Metadata,
        (
            "item",
            "lucciForceZone"
            | "lucciMine"
            | "lucciUfo"
            | "lucciForceZoneBonusCard"
            | "lucciMineBonusCard"
            | "lucciUfoBonusCard"
            | "lucciItemCube"
            | "allflyToAllBomb"
            | "banana"
            | "devil"
            | "eatForceZone"
            | "eatMine"
            | "forceZone"
            | "iceBanana"
            | "mine"
            | "mineWithEggMine"
            | "mineWithKindOfEgg"
            | "onlyWaterBomb"
            | "rocket"
            | "siren"
            | "useTwoGoldRocket"
            | "useTwoRocket"
            | "waterAngel"
            | "waterMine"
            | "waterfly"
            | "waterflyToWaterBomb"
            | "waterBomb"
            | "snowBomb"
            | "npcSpecialAttackUse"
            | "special"
            | "specialID"
            | "cloudTime"
            | "prob"
            | "probability"
            | "color1"
            | "color2",
        ) => Ignored,
        (
            "item",
            "engineGrade"
            | "orgColorId"
            | "characterAniType"
            | "hideChar"
            | "linkCharacterId"
            | "alwaysLinkCharacter"
            | "defaultEnchant"
            | "enchant"
            | "base"
            | "high"
            | "rank"
            | "llevel"
            | "goggleType"
            | "fixedPlateId"
            | "resIdx"
            | "color",
        ) => Bound,
        (
            "item",
            "sound" | "fontColor" | "fontName" | "customView" | "effect" | "floatingForce" | "pos"
            | "viscousDrag" | "wireLengthLimit" | "visible" | "trans",
        ) => Missing,
        ("pet", "addModelFolder") => Bound,
        ("pet", "petSound" | "isFly") => Missing,
        ("pet", "name" | "id") => Metadata,
        (
            "pet",
            "DragFactor"
            | "ForwardAccelForce"
            | "DriftEscapeForce"
            | "CornerDrawFactor"
            | "NormalBoosterTime"
            | "StartForwardAccelSpeed",
        ) => Bound,
        ("pet", "ItemBoosterTime" | "TeamBoosterTime" | "StartForwardAccelItem") => Ignored,
        ("costume", "model" | "tex" | "face" | "set") => Bound,
        ("part", "id" | "itemId" | "partsCatId" | "partsItemId" | "min" | "max" | "unit") => {
            Metadata
        }
        (
            "part",
            "TransAccelFactor" | "SteerConstraint" | "DriftEscapeForce" | "NormalBoosterTime",
        ) => Bound,
        (
            "tune",
            "gameType" | "id" | "name" | "level" | "restrictGroupId" | "idx" | "tuneGroupId"
            | "skillName" | "skillDesc",
        ) => Metadata,
        (
            "tune",
            "ItemBoosterTime"
            | "itemBoosterTime"
            | "itemSlotCapacity"
            | "startForwardAccelItem"
            | "startForwardAccelFactorItem"
            | "teamBoosterTime"
            | "ability"
            | "fired"
            | "firing"
            | "transform",
        ) => Ignored,
        (
            "tune",
            "startBoosterTimeSpeed"
            | "speedSlotCapacity"
            | "startBoosterTimeItem"
            | "animalBoosterTime"
            | "boostAccelFactorOnlyItem"
            | "transAccelFactor"
            | "cornerDrawFactor"
            | "driftEscapeForce"
            | "forwardAccel"
            | "dragFactor"
            | "driftMaxGauge"
            | "normalBoosterTime",
        ) => Bound,
        (
            "tune",
            "slipBrake"
            | "rearGripFactor"
            | "frontGripFactor"
            | "driftSlipFactor"
            | "gripBrake"
            | "startForwardAccelSpeed"
            | "antiCollideBalance"
            | "steerConstraint"
            | "tailLampColor"
            | "startForwardAccelFactor"
            | "backwardAccel"
            | "BoostAccelFactor"
            | "TransAccelFactor",
        ) => Missing,
        (
            "itemMode",
            "id"
            | "itemId"
            | "prob"
            | "gameType"
            | "gainItemId"
            | "class"
            | "transAccelFactor"
            | "cornerDrawFactor"
            | "dragFactor"
            | "driftMaxGauge"
            | "BoostAccelFactor"
            | "TransAccelFactor"
            | "animalBoosterTime"
            | "boostAccelFactorOnlyItem"
            | "driftEscapeForce"
            | "forwardAccel"
            | "frontGripFactor"
            | "gripBrake"
            | "itemSlotCapacity"
            | "rearGripFactor"
            | "slipBrake"
            | "startBoosterTimeSpeed"
            | "startForwardAccelItem"
            | "steerConstraint",
        ) => Ignored,
        ("exceed", "id" | "name") => Metadata,
        (
            "exceed",
            "accelGaugeMinUsable"
            | "chargeInstAccelGaugeByWall"
            | "chargerSystemboosterUseCount"
            | "exceedWaveType",
        ) => Bound,
        // Kartune uses these for its type icon and acceleration/time rating
        // bars. Actual race parameters come from the resolved driving profile.
        ("exceed", "textureType" | "exceedAccel" | "exceedTime") => Ignored,
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct Item {
    pub name: String,
    pub title: String,
    pub props: BTreeMap<(String, String), String>,
    pub resources: BTreeMap<String, Vec<String>>,
    pub ambiguous: bool,
}

fn matches_mode(node: &Value, mode: RaceMode) -> bool {
    let token = match mode {
        RaceMode::TimeAttack | RaceMode::InfiniteBoost => "TimeAttack",
        RaceMode::SpeedSolo => "SpeedIndi",
        RaceMode::SpeedTeam => "SpeedTeam",
        RaceMode::ItemSolo => "ItemIndi",
        RaceMode::ItemTeam => "ItemTeam",
    };
    table_attr(node, "gameType")
        .is_none_or(|list| list.trim().is_empty() || list.split(';').any(|s| s.trim() == token))
}

impl Item {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.props
            .get(&("item".to_owned(), name.to_owned()))
            .map(String::as_str)
    }

    pub fn read(&mut self, source: &str, row: &Value) {
        self.props.extend(
            attrs(row).map(|(key, value)| ((source.to_owned(), key.to_owned()), value.to_owned())),
        );
    }

    fn effects(&mut self, row: &Value, modes: &[RaceMode]) {
        for effect in children(row) {
            let source = match effect["name"].as_str().unwrap_or("") {
                "UiValue" | "UiKartSpec" => continue,
                "EnchanterAddSpec" | "EnchanterAddExistSpec" | "EnchanterSetSpec"
                    if modes.iter().any(|&mode| matches_mode(effect, mode)) =>
                {
                    "tune"
                }
                "EnchanterAddSpec"
                | "EnchanterAddExistSpec"
                | "EnchanterSetSpec"
                | "EnchanterGain"
                | "EnchanterFiredGain"
                | "EnchanterFiringGain"
                | "EnchanterGetLucci"
                | "EnchanterShield"
                | "EnchanterTwoRocket"
                | "EnchanterWaterEscape"
                | "SuppressEnchanter" => "itemMode",
                other => other,
            };
            self.read(source, effect);
        }
    }

    pub fn reference(&mut self, slot: impl Into<String>, paths: impl IntoIterator<Item = String>) {
        let paths = paths
            .into_iter()
            .map(|path| path.replace('\\', "/").to_lowercase())
            .collect();
        self.resources.insert(slot.into(), paths);
    }
}

pub(super) fn plant_slot(kind: &str) -> Option<&'static str> {
    match kind {
        "tuneEnginePatch" => Some("engine"),
        "tuneHandle" => Some("handle"),
        "tuneWheel" => Some("wheel"),
        "tuneSupportKit" => Some("booster"),
        _ => None,
    }
}

pub(super) fn part_slot(category: &str) -> Option<usize> {
    PARTS.iter().position(|slot| {
        category
            .strip_prefix("parts")
            .is_some_and(|kind| kind.trim_end_matches("12").eq_ignore_ascii_case(slot))
    })
}

pub(super) fn ignored(category: &str) -> Option<&'static str> {
    match category {
        "specialKit" => Some("道具赛必杀"),
        "ridColor" | "dye" => Some("房间／队伍"),
        "rpLucciBonus" => Some("奖励账本"),
        "tempLicense" => Some("独立限时驾照，单机入口直接选速度级别"),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Inventory {
    pub base: Value,
    pub local: Value,
    pub items: BTreeMap<(String, String), Item>,
    pub x_scores: Value,
    // Keep the per-node admission rules even after the sweep takes the item map.
    pub plant_modes: BTreeMap<(&'static str, u16), Vec<RaceMode>>,
}

impl Inventory {
    pub fn load(client: &mut Client<'_>) -> Result<Option<Self>, String> {
        let Some(base) = client.race_equipment_table(false)? else {
            return Ok(None);
        };
        let local = client.race_equipment_table(true)?.unwrap_or_default();
        let locales =
            crate::discovery::region_order(client.region(), client.region_override().is_some());
        let titles = crate::discovery::load_item_names(client, &locales);
        let mut items = BTreeMap::<(String, String), Item>::new();
        let categories: BTreeMap<_, _> = SLOTS.iter().copied().collect();
        for table in [&base, &local] {
            let mut seen = BTreeMap::<(&str, &str), usize>::new();
            for row in children(table) {
                let category = row["name"].as_str().ok_or("ItemTable entry missing tag")?;
                let Some(&class) = categories.get(category) else {
                    continue;
                };
                let id = table_attr(row, "id").ok_or_else(|| format!("{category} has no ID"))?;
                id.parse::<u16>()
                    .map_err(|_| format!("invalid {category} ID {id}"))?;
                let occurrence = seen.entry((category, id)).or_default();
                *occurrence += 1;
                let key = if *occurrence == 1 {
                    id.to_owned()
                } else {
                    items
                        .get_mut(&(category.into(), id.into()))
                        .unwrap()
                        .ambiguous = true;
                    format!("{id}#{occurrence}")
                };
                let item = items.entry((category.into(), key)).or_default();
                item.ambiguous |= *occurrence > 1;
                if let Some(name) = table_attr(row, "name").filter(|name| !name.trim().is_empty()) {
                    if !item.name.eq_ignore_ascii_case(name) {
                        item.props.clear();
                    }
                    item.name = name.trim().into();
                }
                item.read("item", row);
                item.title = titles
                    .get(&(class.into(), id.into()))
                    .cloned()
                    .unwrap_or_default();
            }
        }
        let region = format!("zeta_/{}", client.pack_region());
        let supported = sweep_modes(client);
        let mut catalog = Self {
            base: std::sync::Arc::unwrap_or_clone(base),
            local: std::sync::Arc::unwrap_or_clone(local),
            items,
            ..Default::default()
        };
        catalog.x_scores =
            document(client, &format!("{region}/parts/partsConst"))?.unwrap_or_default();
        for directory in ["parts", "engine"] {
            let Some(params) = document(client, &format!("{region}/{directory}/partsParams"))?
            else {
                continue;
            };
            for group in children(&params) {
                let Some(class) = table_attr(group, "id") else {
                    return Err("part group missing ID".into());
                };
                let Some((tag, _)) = SLOTS.iter().find(|(_, id)| *id == class) else {
                    return Err(format!("unknown part table category {class}"));
                };
                for row in children(group) {
                    if let Some(id) = table_attr(row, "itemId") {
                        let item = catalog.items.entry(((*tag).into(), id.into())).or_default();
                        for param in children(row) {
                            item.read_part_parameter(param)?;
                        }
                    } else {
                        for ((kind, _), item) in &mut catalog.items {
                            if kind == tag {
                                item.read_part_parameter(row)?;
                            }
                        }
                    }
                }
            }
        }
        if let Some(constants) = document(client, &format!("{region}/engine/partsConst"))? {
            for part in find(&constants, "partsValue")
                .into_iter()
                .flat_map(children)
            {
                let class = table_attr(part, "partsCatId").ok_or("partsValue missing category")?;
                let id = table_attr(part, "partsItemId").ok_or("partsValue missing ID")?;
                let (tag, _) = SLOTS
                    .iter()
                    .find(|(_, key)| *key == class)
                    .ok_or("unknown partsValue category")?;
                let item = catalog.items.entry(((*tag).into(), id.into())).or_default();
                let field = PARAMS[part_slot(tag).ok_or("unknown partsValue slot")?];
                item.read("part", part);
                if let Some(value) = item.props.remove(&("part".into(), "value".into())) {
                    item.props.insert(("part".into(), field.into()), value);
                }
            }
        }
        if let Some(materials) = document(client, &format!("{region}/enchant/enchantMaterials"))? {
            for group in children(&materials) {
                let class = table_attr(group, "id").unwrap_or("");
                let Some((kind, _)) = SLOTS.iter().find(|(_, id)| *id == class) else {
                    continue;
                };
                for definition in children(group) {
                    let id = table_attr(definition, "id").ok_or("plant part missing ID")?;
                    let item = catalog
                        .items
                        .entry(((*kind).into(), id.into()))
                        .or_default();
                    item.effects(definition, supported);
                    let Some(slot) = plant_slot(kind) else {
                        continue;
                    };
                    let modes = supported
                        .iter()
                        .copied()
                        .filter(|mode| {
                            children(definition).any(|node| {
                                matches!(
                                    node["name"].as_str(),
                                    Some("EnchanterAddSpec" | "EnchanterSetSpec")
                                ) && matches_mode(node, *mode)
                            })
                        })
                        .collect();
                    catalog
                        .plant_modes
                        .insert((slot, id.parse().map_err(|_| "invalid plant ID")?), modes);
                    if let Some(name) =
                        table_attr(definition, "name").filter(|_| item.title.is_empty())
                    {
                        item.title = name.into();
                    }
                }
            }
        }
        let mut skills = BTreeMap::new();
        if let Some(tuning) = document(client, &format!("{region}/engine/kart12TuningData"))? {
            for row in find(&tuning, "tuningSkillSet")
                .into_iter()
                .flat_map(children)
            {
                let group =
                    table_attr(row, "tuneGroupId").ok_or("research skill missing effect group")?;
                skills.insert(group.to_owned(), row.clone());
            }
        }
        if let Some(abilities) = document(client, &format!("{region}/enchant/enchant"))? {
            for group in children(&abilities) {
                let group_id = table_attr(group, "id").ok_or("ability group missing ID")?;
                for row in children(group) {
                    let tier = table_attr(row, "id").ok_or("ability tier missing ID")?;
                    let category = if skills.contains_key(group_id) {
                        "xunSkill"
                    } else {
                        "enchant"
                    };
                    let item = catalog
                        .items
                        .entry((category.into(), format!("{group_id}.{tier}")))
                        .or_default();
                    item.read("tune", group);
                    item.read("tune", row);
                    item.effects(row, supported);
                    if let Some(skill) = skills.get(group_id) {
                        item.read("tune", skill);
                        item.title = table_attr(skill, "skillName").unwrap_or("").into();
                    }
                }
            }
        }
        if let Some(rules) = document(client, &format!("{region}/engine/exceedTypeChange"))? {
            for row in find(&rules, "exceedTypeList")
                .into_iter()
                .flat_map(children)
            {
                let id = table_attr(row, "id").ok_or("Exceed type missing ID")?;
                let mut item = Item {
                    name: table_attr(row, "name").unwrap_or("").into(),
                    ..Default::default()
                };
                item.read("exceed", row);
                catalog.items.insert(("exceedType".into(), id.into()), item);
            }
        }
        for table in ["costume", "costumeSet"] {
            for root in ["character_", "character"] {
                let Some(definitions) = document(client, &format!("{root}/{table}"))? else {
                    continue;
                };
                for rider in children(&definitions) {
                    let rider = rider["name"]
                        .as_str()
                        .map(|name| (name, rider))
                        .ok_or("bad costume rider")?;
                    for row in children(rider.1) {
                        let uniform = row["name"].as_str().ok_or("bad costume name")?;
                        let mut ids = catalog
                            .items
                            .iter()
                            .filter_map(|((kind, id), item)| {
                                (kind == "uniform" && item.name.eq_ignore_ascii_case(uniform))
                                    .then_some(id.clone())
                            })
                            .collect::<Vec<_>>();
                        if ids.is_empty() {
                            ids.push(format!("table:{uniform}"));
                        }
                        for id in ids {
                            let item = catalog.items.entry(("uniform".into(), id)).or_default();
                            item.name = uniform.into();
                            item.read("costume", row);
                            let prefix = format!("{root}/{}", rider.0);
                            for (key, paths) in [
                                (
                                    "model",
                                    table_attr(row, "model").map(|model| {
                                        vec![format!("{prefix}/costume/model/{model}.1s")]
                                    }),
                                ),
                                (
                                    "tex",
                                    table_attr(row, "tex").map(|tex| {
                                        vec![format!("{prefix}/costume/texture/{tex}.png")]
                                    }),
                                ),
                                (
                                    "face",
                                    table_attr(row, "face").map(|face| {
                                        vec![
                                            format!("{prefix}/costume/face/{face}/f01.png"),
                                            format!("{prefix}/costume/face/{face}/f01_0.png"),
                                        ]
                                    }),
                                ),
                                (
                                    "set",
                                    table_attr(row, "set").map(|set| {
                                        vec![format!("{prefix}/costume/set/{set}/model.1s")]
                                    }),
                                ),
                                (
                                    "setBody",
                                    table_attr(row, "set").map(|set| {
                                        vec![format!("{prefix}/costume/set/{set}/1.png")]
                                    }),
                                ),
                            ] {
                                if let Some(paths) = paths {
                                    item.reference(format!("costume.{key}.{}", rider.0), paths);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(Some(catalog))
    }
}

impl Item {
    fn read_part_parameter(&mut self, param: &Value) -> Result<(), String> {
        let name = table_attr(param, "name").ok_or("part has no authored parameter name")?;
        self.props
            .insert(("part".into(), name.into()), "authored".into());
        for (key, value) in attrs(param).filter(|(key, _)| *key != "name") {
            self.props.insert(("part".into(), key.into()), value.into());
        }
        Ok(())
    }
}

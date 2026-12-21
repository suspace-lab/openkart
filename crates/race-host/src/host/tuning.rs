//! Read-only view of the active pack, intersected with the solo race protocol.
use super::{
    bootstrap::{load_kart_parameter_tree, parse_pack_table_root, table_attr as attr},
    race_equipment,
};
use crate::{EquipmentSlot, RacePack};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct Ability {
    pub id: u16,
    pub key: String,
    pub title: Option<String>,
    pub tiers: BTreeMap<u16, f64>,
}
#[derive(Debug, Serialize)]
pub struct Part {
    pub id: u16,
    pub title: Option<String>,
    pub rarity: u16,
    pub tier: u16,
    pub value: f64,
}
#[derive(Default, Debug, Serialize)]
pub struct Slot {
    pub locked: bool,
    pub stock: Option<u16>,
    pub options: Vec<Part>,
}

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tuning {
    pub kart_item_id: u16,
    pub grade: Option<u16>,
    pub sockets: usize,
    pub fixed: Option<String>,
    pub tunes: Vec<Ability>,
    pub budgets: Vec<u16>,
    pub skills: Vec<Ability>,
    pub parts: BTreeMap<&'static str, Slot>,
    pub stock_exceed: Option<u16>,
    pub exceed_types: BTreeMap<u16, String>,
    pub exceed_prohibited: bool,
    /// Keep the legacy tuning JSON unchanged.
    #[serde(skip)]
    pub locked_cosmetics: Vec<EquipmentSlot>,
}

fn nodes<'a>(root: &'a Value, name: &'a str) -> impl Iterator<Item = &'a Value> {
    root["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |n| n["name"] == name)
}
fn number(row: &Value, key: &str) -> Option<u16> {
    attr(row, key)?.parse().ok()
}
fn ability(group: &Value, id: u16, title: Option<String>, limit: u16) -> Result<Ability, String> {
    let mut key = None;
    let mut tiers = BTreeMap::new();
    for row in nodes(group, "Tune") {
        let Some(tier) = number(row, "id").filter(|n| (1..=limit).contains(n)) else {
            continue;
        };
        let spec = nodes(row, "EnchanterAddSpec")
            .next()
            .ok_or("missing tune effect")?;
        let effect = &spec["attributes"][0];
        let field = effect["name"].as_str().ok_or("missing effect key")?;
        let value = effect["value"]
            .as_str()
            .and_then(openkart_resources::parse_decimal_number)
            .filter(|v| v.is_finite())
            .ok_or("missing effect value")?;
        if key.replace(field).is_some_and(|prev| prev != field)
            || tiers.insert(tier, value).is_some()
        {
            return Err(format!("ambiguous tiers for effect {id}"));
        }
    }
    Ok(Ability {
        id,
        key: key.ok_or("no supported tiers")?.into(),
        title,
        tiers,
    })
}

impl RacePack {
    /// Validate the selected garage build without loading a course or records.
    pub fn validate_garage(
        &mut self,
        kart: &str,
        build: crate::RaceEquipmentSelection,
    ) -> Result<(), String> {
        let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
        race_equipment::resolve(client, kart, build).map(|_| ())
    }

    pub fn tuning(&mut self, kart: &str, id: u16) -> Result<Tuning, String> {
        let catalog = self.equipment_catalog()?;
        let rows = catalog.items(EquipmentSlot::Kart)?;
        let matching = |id| {
            rows.iter().find(|r| {
                r.id == id
                    && r.internal
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(kart))
            })
        };
        matching(id).ok_or("selected kart row does not match model")?;
        let registered = self.registered_kart(kart)?;
        let id = registered.map_or(id, |(id, _)| id);
        let item = matching(id).ok_or("registered kart row does not match model")?;
        let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
        let (path, _) = client.read_kart(kart)?;
        let root = path.rsplit_once('/').ok_or("invalid model path")?.0;
        let tree = load_kart_parameter_tree(client, root)?;
        let body = &tree["body"];
        let grade = registered
            .map(|(_, grade)| grade)
            .or_else(|| item.row.attr("engineGrade").and_then(|s| s.parse().ok()));
        let fixed = item
            .row
            .attr("defaultEnchant")
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        let mut result = Tuning {
            grade,
            fixed,
            kart_item_id: id,
            stock_exceed: number(body, "defaultExceedType"),
            locked_cosmetics: [
                (EquipmentSlot::Exhaust, "PartsBoosterEffectLock"),
                (EquipmentSlot::TailLight, "PartsTailLampLock"),
                (EquipmentSlot::Wrap, "PartsCoatingLock"),
            ]
            .into_iter()
            .filter_map(|(slot, field)| {
                matches!(attr(body, field), Some("1" | "true")).then_some(slot)
            })
            .collect(),
            ..Default::default()
        };
        if client.is_p2626() {
            return Ok(result);
        }
        let enchant = race_equipment::enchant_table(client)?.unwrap_or_default();
        let region = client.pack_region().to_owned();
        if matches!(item.row.attr("enchant"), Some("true" | "1")) && result.fixed.is_none() {
            result.sockets = race_equipment::enchant_socket_count(attr(body, "defaultSocket"))?;
            let paths = ["bml", "xml"].map(|ext| format!("zeta_/{region}/enchant/desc.{ext}"));
            let desc = client
                .find_first(&paths)?
                .map(|(p, b)| parse_pack_table_root(&p, &b))
                .transpose()?
                .unwrap_or_default();
            for group in nodes(&enchant, "TuneGroup") {
                let Some(id) = number(group, "id").filter(|n| (1..=9).contains(n)) else {
                    continue;
                };
                let title = nodes(&desc, "Tune")
                    .find(|r| number(r, "groupId") == Some(id))
                    .and_then(|r| attr(r, "name"))
                    .map(str::to_owned);
                result.tunes.push(ability(group, id, title, 3)?);
            }
        }
        if grade != Some(9) {
            return Ok(result);
        }
        let mut load = |name: &str| -> Result<Value, String> {
            let path = format!("zeta_/{region}/engine/{name}.xml");
            client
                .find_exact(&path)?
                .map(|file| parse_pack_table_root(&path, &file.bytes))
                .transpose()
                .map(Option::unwrap_or_default)
        };
        let parts = load("partsConst")?;
        for (name, slot, lock, stock) in [
            (
                "engine",
                EquipmentSlot::PartsEngine,
                "PartsEngineLock",
                "defaultEngineType",
            ),
            (
                "handle",
                EquipmentSlot::PartsHandle,
                "PartsSteeringLock",
                "defaultHandleType",
            ),
            (
                "wheel",
                EquipmentSlot::PartsWheel,
                "PartsWheelLock",
                "defaultWheelType",
            ),
            (
                "booster",
                EquipmentSlot::PartsBooster,
                "PartsBoosterLock",
                "defaultBoosterType",
            ),
        ] {
            let target = result.parts.entry(name).or_default();
            target.locked = matches!(attr(body, lock), Some("true" | "1"));
            target.stock = number(body, stock);
            if target.locked {
                continue;
            }
            for row in catalog.items(slot)?.into_iter().filter(|r| r.grade == 9) {
                let Some(rarity) = row
                    .row
                    .attr("uniqueLevel")
                    .and_then(|n| n.parse::<u16>().ok())
                    .filter(|n| (1..=4).contains(n))
                else {
                    continue;
                };
                let Some((_, cat, _)) =
                    slot.categories().iter().find(|(tag, _, _)| *tag == row.tag)
                else {
                    continue;
                };
                let mut matches = nodes(&parts, "partsValue")
                    .flat_map(|g| nodes(g, "parts"))
                    .filter(|v| {
                        attr(v, "partsCatId") == Some(*cat)
                            && number(v, "partsItemId") == Some(row.id)
                    });
                let Some(value) = matches
                    .next()
                    .and_then(|v| attr(v, "value"))
                    .and_then(openkart_resources::parse_decimal_number)
                    .filter(|v| v.is_finite())
                else {
                    continue;
                };
                // The shared part_value protocol encodes ten tiers per rarity.
                // Reject unknown encodings rather than ordering by ID or translated title.
                if matches.next().is_some()
                    || !(1..=30).contains(&row.id)
                    || (row.id - 1) / 10 != 4 - rarity
                {
                    continue;
                }
                target.options.push(Part {
                    id: row.id,
                    title: row.title,
                    rarity,
                    tier: (row.id - 1) % 10 + 1,
                    value,
                });
            }
        }
        if item.row.attr("kartType") == Some("1") {
            return Ok(result);
        }
        let tuning = load("kart12TuningData")?;
        result.budgets.push(0);
        for row in nodes(&tuning, "KartLevelUpProb").flat_map(|g| nodes(g, "LevelUp")) {
            let points = number(row, "tuningPoint").ok_or("missing tuningPoint")?;
            let total = result
                .budgets
                .last()
                .unwrap()
                .checked_add(points)
                .ok_or("invalid skill budget")?;
            result.budgets.push(total);
        }
        for row in nodes(&tuning, "tuningSkillSet").flat_map(|g| nodes(g, "Skill")) {
            let Some(id) = number(row, "idx").filter(|n| (1..=9).contains(n)) else {
                continue;
            };
            let group_id = number(row, "tuneGroupId").ok_or("missing skill group")?;
            let group = nodes(&enchant, "TuneGroup")
                .find(|r| number(r, "id") == Some(group_id))
                .ok_or("missing skill effect")?;
            let skill = ability(group, id, attr(row, "skillName").map(str::to_owned), 5)?;
            if Some(skill.key.as_str()) != attr(row, "name") {
                return Err(format!("mismatched skill {id}"));
            }
            result.skills.push(skill);
        }
        let exceed = load("exceedTypeChange")?;
        result.exceed_prohibited = nodes(&exceed, "unableExceedTypeChange")
            .flat_map(|g| nodes(g, "kart"))
            .any(|r| number(r, "id") == Some(id));
        for row in nodes(&exceed, "exceedTypeList").flat_map(|g| nodes(g, "exceedType")) {
            if let (Some(id), Some(name)) = (number(row, "id"), attr(row, "name")) {
                result.exceed_types.insert(id, name.to_owned());
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_ambiguous_pack_tiers() {
        let row = json!({"name":"Tune","attributes":[{"name":"id","value":"2"}],
            "children":[{"name":"EnchanterAddSpec","attributes":[{"name":"sample","value":"0.125"}]}]});
        let group = json!({"children":[row]});
        let parsed = ability(&group, 24, None, 3).unwrap();
        assert_eq!(parsed.key, "sample");
        assert_eq!(parsed.tiers[&2], 0.125);
        assert!(ability(&json!({"children":[row,row]}), 24, None, 3).is_err());
        assert!(ability(&group, 24, None, 1).is_err());
    }
}

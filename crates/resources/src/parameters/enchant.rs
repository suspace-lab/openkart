//! Enchant/itemTable interpretation. Inputs are the already-decoded
//! XmlNode projections of `etc/itemTable*`, `zeta_/cn/enchant/*`,
//! `zeta_/cn/content/config*` and `mixTable`; no bytes or external I/O here.

use crate::Result;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const WEIGHT_NAMES: [&str; 9] = [
    "DragFactor",
    "ForwardAccelForce",
    "TransAccelFactor",
    "TeamBoosterTime",
    "NormalBoosterTime",
    "StartBoosterTimeSpeed",
    "DriftMaxGauge",
    "DriftEscapeForce",
    "CornerDrawFactor",
];

fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|row| row["name"].as_str() == Some(name))?
        .get("value")?
        .as_str()
}

fn children<'a>(node: &'a Value, name: &str) -> Vec<&'a Value> {
    node["children"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| row["name"].as_str() == Some(name))
                .collect()
        })
        .unwrap_or_default()
}

fn root_name(node: &Value) -> Result<&str> {
    node["name"]
        .as_str()
        .ok_or_else(|| "enchant resource root is missing".into())
}

fn uint(node: &Value, name: &str) -> Result<u64> {
    let text = attr(node, name)
        .ok_or_else(|| format!("enchant resource is missing {name}"))?
        .trim();
    text.parse::<u64>()
        .map_err(|_| format!("enchant resource {name} is invalid"))
}

fn optional_uint(node: &Value, name: &str) -> Result<Option<u64>> {
    match attr(node, name) {
        None => Ok(None),
        Some(text) => text
            .trim()
            .parse::<u64>()
            .map(Some)
            .map_err(|_| format!("enchant resource {name} is invalid")),
    }
}

fn number(node: &Value, name: &str) -> Result<f64> {
    let value = attr(node, name)
        .ok_or_else(|| format!("enchant resource is missing {name}"))?
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("enchant resource {name} is invalid"))?;
    if !value.is_finite() {
        return Err(format!("enchant resource {name} is not finite"));
    }
    Ok(value)
}

fn optional_number(node: &Value, name: &str) -> Result<Option<f64>> {
    match attr(node, name) {
        None => Ok(None),
        Some(_) => number(node, name).map(Some),
    }
}

fn int_list(text: &str) -> Result<Vec<u64>> {
    let mut out = Vec::new();
    for part in text.split(|c| c == ';' || c == ',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        out.push(
            part.parse::<u64>()
                .map_err(|_| "enchant resource list is invalid")?,
        );
    }
    Ok(out)
}

fn tier_id(node: &Value) -> Result<u64> {
    let id = uint(node, "id")?;
    if !(1..=3).contains(&id) {
        return Err("enchant tier is outside 1..3".into());
    }
    Ok(id)
}

fn add_spec(tune: &Value) -> Result<Value> {
    let mut out = Map::new();
    for spec in children(tune, "EnchanterAddSpec") {
        for row in spec["attributes"].as_array().into_iter().flatten() {
            let name = row["name"]
                .as_str()
                .ok_or("enchant EnchanterAddSpec name is invalid")?;
            let value = row["value"]
                .as_str()
                .ok_or("enchant EnchanterAddSpec value is invalid")?
                .trim()
                .parse::<f64>()
                .map_err(|_| "enchant EnchanterAddSpec value is invalid")?;
            if !value.is_finite() {
                return Err("enchant EnchanterAddSpec value is not finite".into());
            }
            out.insert(name.into(), json!(value));
        }
    }
    Ok(Value::Object(out))
}

fn merge_attributes(existing: &mut Value, incoming: &Value) {
    let mut rows: Vec<Value> = existing["attributes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(updates) = incoming["attributes"].as_array() {
        for update in updates {
            let Some(name) = update["name"].as_str() else {
                continue;
            };
            match rows
                .iter()
                .position(|row| row["name"].as_str() == Some(name))
            {
                Some(index) => rows[index] = update.clone(),
                None => rows.push(update.clone()),
            }
        }
    }
    existing["attributes"] = Value::Array(rows);
}

/// itemTable@cn overrides attributes by `name:id`; regional-only rows append.
fn merged_item_rows(base: &Value, regional: Option<&Value>) -> Result<Vec<Value>> {
    if root_name(base)? != "itemtable" {
        return Err("enchant itemTable root is invalid".into());
    }
    let mut order: Vec<String> = Vec::new();
    let mut rows: BTreeMap<String, Value> = BTreeMap::new();
    for row in base["children"].as_array().into_iter().flatten() {
        let Some(name) = row["name"].as_str() else {
            continue;
        };
        let Some(id) = attr(row, "id") else {
            continue;
        };
        let key = format!("{name}:{id}");
        if !rows.contains_key(&key) {
            order.push(key.clone());
        }
        rows.insert(key, row.clone());
    }
    if let Some(regional) = regional {
        if root_name(regional)? != "itemtable" {
            return Err("enchant regional itemTable root is invalid".into());
        }
        for row in regional["children"].as_array().into_iter().flatten() {
            let Some(name) = row["name"].as_str() else {
                continue;
            };
            let Some(id) = attr(row, "id") else {
                continue;
            };
            let key = format!("{name}:{id}");
            match rows.get_mut(&key) {
                Some(existing) => merge_attributes(existing, row),
                None => {
                    order.push(key.clone());
                    rows.insert(key, row.clone());
                }
            }
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|key| rows.get(&key).cloned())
        .collect())
}

fn parse_karts(rows: &[Value]) -> Result<Value> {
    let mut karts = Map::new();
    for row in rows {
        if row["name"].as_str() != Some("kart") {
            continue;
        }
        let id = uint(row, "id")?;
        if id == 0 || id > 65535 {
            continue;
        }
        let mut kart = json!({ "enchant": attr(row, "enchant") == Some("true") });
        if let Some(text) = attr(row, "defaultEnchant") {
            let ids = int_list(text)?;
            if ids.len() > 3 {
                return Err("defaultEnchant has more than 3 abilities".into());
            }
            if !ids.is_empty() {
                kart["defaultEnchant"] = json!(ids);
            }
        }
        karts.insert(id.to_string(), kart);
    }
    Ok(Value::Object(karts))
}

pub(super) fn race_ability_deltas(table: &Value, group_id: u16, tier: u16) -> Result<Value> {
    if root_name(table)? != "TuneAbilityList" {
        return Err("enchant ability root is invalid".into());
    }
    let group = children(table, "TuneGroup")
        .into_iter()
        .find(|group| uint(group, "id").ok() == Some(u64::from(group_id)))
        .ok_or_else(|| format!("missing race enchant group {group_id}"))?;
    let tune = children(group, "Tune")
        .into_iter()
        .find(|tune| tier_id(tune).ok() == Some(u64::from(tier)))
        .ok_or_else(|| format!("missing race enchant tier {group_id}/{tier}"))?;
    add_spec(tune)
}

fn group_tiers(group: &Value) -> Result<Vec<Value>> {
    let mut tiers = Vec::new();
    for tune in children(group, "Tune") {
        let id = tier_id(tune)?;
        let mut tier = json!({ "id": id, "prob": 0.0, "addSpec": add_spec(tune)? });
        if let Some(level) = optional_uint(tune, "level")? {
            tier["level"] = json!(level);
        }
        tiers.push(tier);
    }
    Ok(tiers)
}

fn parse_groups(enchant: &Value) -> Result<(BTreeMap<u64, Value>, Vec<Value>)> {
    if root_name(enchant)? != "TuneAbilityList" {
        return Err("enchant ability root is invalid".into());
    }
    let mut map = BTreeMap::new();
    for node in children(enchant, "TuneGroup") {
        let id = uint(node, "id")?;
        let restrict = match attr(node, "restrictGroupId") {
            Some(text) => int_list(text)?,
            None => Vec::new(),
        };
        let mut group = json!({ "id": id, "restrictGroupId": restrict });
        if let Some(value) = optional_uint(node, "ability")? {
            group["ability"] = json!(value);
        }
        for field in ["transform", "fired", "firing"] {
            if let Some(text) = attr(node, field) {
                group[field] = json!(int_list(text)?);
            }
        }
        group["tiers"] = Value::Array(group_tiers(node)?);
        if map.insert(id, group).is_some() {
            return Err("duplicate enchant TuneGroup".into());
        }
    }
    if map.is_empty() {
        return Err("enchant ability table is empty".into());
    }
    let groups = map.values().cloned().collect();
    Ok((map, groups))
}

fn parse_activators(prob: &Value, base: &BTreeMap<u64, Value>) -> Result<Value> {
    if root_name(prob)? != "TuneItemList" {
        return Err("enchant probability root is invalid".into());
    }
    let mut activators = Map::new();
    for node in prob["children"].as_array().into_iter().flatten() {
        let entry = node["name"].as_str().unwrap_or("");
        if entry != "TuneItem" && entry != "TuneItemD" {
            continue;
        }
        let item_id = uint(node, "itemId")?;
        let adjust_rate = optional_number(node, "adjustRate")?.unwrap_or(1.0);
        if adjust_rate < 1.0 || adjust_rate > 16.0 {
            return Err("enchant adjustRate is outside its implemented range".into());
        }
        let mut groups = Vec::new();
        for prob_group in children(node, "TuneGroup") {
            let group_id = uint(prob_group, "id")?;
            let Some(base_group) = base.get(&group_id) else {
                return Err(format!(
                    "enchantProb references undeclared TuneGroup {group_id}"
                ));
            };
            let base_tiers: BTreeMap<u64, &Value> = base_group["tiers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tier| Some((tier["id"].as_u64()?, tier)))
                .collect();
            let mut merged = base_group.clone();
            let mut tiers = Vec::new();
            for node in children(prob_group, "Tune") {
                let id = tier_id(node)?;
                let prob = number(node, "prob")?;
                let mut tier = json!({ "id": id, "prob": prob });
                if let Some(except) = optional_uint(node, "exceptSocket")? {
                    tier["exceptSocket"] = json!(except);
                }
                if let Some(source) = base_tiers.get(&id) {
                    if let Some(spec) = source.get("addSpec") {
                        tier["addSpec"] = spec.clone();
                    }
                }
                tiers.push(tier);
            }
            if tiers.is_empty() {
                return Err("enchantProb TuneGroup has no tiers".into());
            }
            merged["tiers"] = Value::Array(tiers);
            groups.push(merged);
        }
        if groups.is_empty() {
            return Err("enchantProb entry has no groups".into());
        }
        activators.insert(
            item_id.to_string(),
            json!({ "itemId": item_id, "adjustRate": adjust_rate, "groups": groups }),
        );
    }
    if activators.is_empty() {
        return Err("enchant probability table is empty".into());
    }
    Ok(Value::Object(activators))
}

fn parse_weights(node: &Value) -> Result<Vec<Value>> {
    if root_name(node)? != "weightConst" {
        return Err("enchant weight root is invalid".into());
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for weight in children(node, "weight") {
        let name = attr(weight, "name")
            .ok_or("enchant weight has no name")?
            .to_owned();
        if !WEIGHT_NAMES.contains(&name.as_str()) || !seen.insert(name.clone()) {
            return Err(format!("unexpected enchant weight {}", name));
        }
        rows.push(json!({
            "name": name,
            "enchantVariable": number(weight, "enchantVariable")?,
            "generalWeight": number(weight, "generalWeight")?,
            "enchantWeight": number(weight, "enchantWeight")?,
            "publicCutDown": number(weight, "publicCutDown")?,
        }));
    }
    if seen.len() != WEIGHT_NAMES.len() {
        return Err("enchant weight table is incomplete".into());
    }
    Ok(rows)
}

fn parse_reset(rows: &[Value]) -> Result<Value> {
    let reset = rows
        .iter()
        .find(|row| row["name"].as_str() == Some("resetSocket") && attr(row, "id") == Some("1"))
        .ok_or("itemTable resetSocket id=1 is missing")?;
    let reward_count = optional_uint(reset, "rewardItemCount")?.unwrap_or(1);
    if reward_count == 0 {
        return Err("resetSocket rewardItemCount must be positive".into());
    }
    let add_prob = number(reset, "addProb")?;
    if !(0.0..=100.0).contains(&add_prob) {
        return Err("resetSocket addProb is outside 0..100".into());
    }
    Ok(json!({
        "addProb": add_prob,
        "rewardItemCat": uint(reset, "rewardItemCat")?,
        "rewardItemId": uint(reset, "rewardItemId")?,
        "rewardItemCount": reward_count,
    }))
}

fn parse_base_slot(rows: &[Value]) -> Result<u64> {
    let socket = rows
        .iter()
        .find(|row| row["name"].as_str() == Some("socket") && attr(row, "id") == Some("1"))
        .ok_or("itemTable socket id=1 is missing")?;
    let slot_count = optional_uint(socket, "socket")?.unwrap_or(2);
    if slot_count != 2 && slot_count != 3 {
        return Err("itemTable socket count is outside 2..3".into());
    }
    Ok(slot_count)
}

fn parse_content(config: &Value) -> Result<Value> {
    let content = children(config, "content")
        .into_iter()
        .find(|row| attr(row, "name") == Some("enchant"))
        .ok_or("content config has no enchant switch")?;
    Ok(json!({
        "enchant": attr(content, "enable") == Some("true"),
        "visible": attr(content, "visible") == Some("true"),
    }))
}

fn parse_mixes(mixes: &Value) -> Result<Value> {
    let mut out = Map::new();
    for node in children(mixes, "mixEntity") {
        let Some(id) = optional_uint(node, "id")? else {
            continue;
        };
        let Some(result_stock_id) = optional_uint(node, "resultStockId")? else {
            continue;
        };
        let mut requirements = Vec::new();
        for item in children(node, "requireItem") {
            requirements.push(json!({
                "category": uint(item, "itemCatId")?,
                "itemId": uint(item, "itemId")?,
                "count": uint(item, "itemCount")?,
            }));
        }
        out.insert(
            id.to_string(),
            json!({ "id": id, "resultStockId": result_stock_id, "requirements": requirements }),
        );
    }
    Ok(Value::Object(out))
}

fn parse_descriptions(desc: &Value) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for node in children(desc, "Tune") {
        rows.push(json!({
            "groupId": uint(node, "groupId")?,
            "id": uint(node, "id")?,
            "name": attr(node, "name").unwrap_or(""),
            "desc": attr(node, "desc").unwrap_or(""),
        }));
    }
    Ok(rows)
}

fn parse_tune_rows(rows: &[Value]) -> Result<Value> {
    let mut out = Map::new();
    for row in rows {
        if row["name"].as_str() != Some("tune") {
            continue;
        }
        let id = uint(row, "id")?;
        out.insert(
            id.to_string(),
            json!({ "id": id, "name": attr(row, "name").unwrap_or("") }),
        );
    }
    Ok(Value::Object(out))
}

fn effect_attributes(node: &Value) -> Result<Value> {
    let mut out = Map::new();
    for row in node["attributes"].as_array().into_iter().flatten() {
        let name = row["name"]
            .as_str()
            .ok_or("enchantCatalog effect attribute is invalid")?;
        let text = row["value"]
            .as_str()
            .ok_or("enchantCatalog effect value is invalid")?
            .trim();
        let value = match text.parse::<f64>() {
            Ok(number) if number.is_finite() => json!(number),
            _ => json!(text),
        };
        out.insert(name.into(), value);
    }
    Ok(Value::Object(out))
}

fn parse_compatibility(node: &Value) -> Result<Value> {
    if root_name(node)? != "CompatibilityList" {
        return Err("enchantCatalog root is invalid".into());
    }
    let mut groups = Vec::new();
    for group in children(node, "TuneGroup") {
        let id = uint(group, "id")?;
        let restrict = match attr(group, "restrictGroupId") {
            Some(text) => int_list(text)?,
            None => Vec::new(),
        };
        let mut tunes = Vec::new();
        for tune in children(group, "Tune") {
            let mut effects = Vec::new();
            for effect in tune["children"].as_array().into_iter().flatten() {
                let kind = effect["name"]
                    .as_str()
                    .ok_or("enchantCatalog effect kind is invalid")?;
                effects.push(json!({
                    "kind": kind,
                    "attributes": effect_attributes(effect)?,
                }));
            }
            let mut row = json!({
                "id": uint(tune, "id")?,
                "name": attr(tune, "name").unwrap_or(""),
                "effects": effects,
            });
            if let Some(key) = attr(tune, "key") {
                row["key"] = json!(key);
            }
            tunes.push(row);
        }
        groups.push(json!({
            "id": id,
            "restrictGroupId": restrict,
            "managed": attr(group, "managed").unwrap_or(""),
            "tunes": tunes,
        }));
    }
    if groups.is_empty() {
        return Err("enchantCatalog has no TuneGroup".into());
    }
    Ok(json!({ "groups": groups }))
}

pub(super) fn catalog(input: &Value) -> Result<Value> {
    let base = input
        .get("itemTable")
        .ok_or("enchant catalog is missing itemTable")?;
    let rows = merged_item_rows(base, input.get("itemTableRegional"))?;
    let enchant = input
        .get("enchant")
        .ok_or("enchant catalog is missing enchant")?;
    let (groups_map, groups) = parse_groups(enchant)?;
    let activators = parse_activators(
        input
            .get("probabilities")
            .ok_or("enchant catalog is missing probabilities")?,
        &groups_map,
    )?;
    let weights = parse_weights(
        input
            .get("weights")
            .ok_or("enchant catalog is missing weights")?,
    )?;
    let reset = parse_reset(&rows)?;
    let base_slot = parse_base_slot(&rows)?;
    let content = match input.get("content") {
        None | Some(Value::Null) => None,
        Some(node) => Some(parse_content(node)?),
    };
    let mixes = match input.get("mixes") {
        None | Some(Value::Null) => json!({}),
        Some(node) => parse_mixes(node)?,
    };
    let descriptions = match input.get("descriptions") {
        None | Some(Value::Null) => None,
        Some(node) => Some(parse_descriptions(node)?),
    };
    let compatibility = match input.get("compatibility") {
        None | Some(Value::Null) => None,
        Some(node) => Some(parse_compatibility(node)?),
    };
    let era = input["era"].as_str().unwrap_or("");
    let mut out = json!({
        "version": 1,
        "era": era,
        "karts": parse_karts(&rows)?,
        "activators": activators,
        "groups": groups,
        "weights": weights,
        "reset": reset,
        "baseSlotCount": base_slot,
        "mixes": mixes,
        "tunes": parse_tune_rows(&rows)?,
    });
    if let Some(content) = content {
        let enchant = content["enchant"] == true;
        out["contentSwitches"] = json!({ "enchant": enchant });
        out["content"] = content;
    }
    if let Some(descriptions) = descriptions {
        out["descriptions"] = Value::Array(descriptions);
    }
    if let Some(compatibility) = compatibility {
        out["compatibility"] = compatibility;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(name: &str, attrs: &[(&str, &str)], children: Vec<Value>) -> Value {
        json!({
            "name": name,
            "text": "",
            "attributes": attrs.iter().map(|(name, value)| json!({"name": name, "value": value})).collect::<Vec<_>>(),
            "children": children,
        })
    }

    fn item_table(rows: Vec<Value>) -> Value {
        node("itemtable", &[], rows)
    }

    fn fixture() -> Value {
        let kart = |id: &str, attrs: &[(&str, &str)]| {
            let mut all = vec![("id", id)];
            all.extend_from_slice(attrs);
            node("kart", &all, vec![])
        };
        let tune = |id: &str, field: &str, value: &str| {
            node(
                "Tune",
                &[("id", id)],
                vec![node("EnchanterAddSpec", &[(field, value)], vec![])],
            )
        };
        let group = |id: &str, restrict: &str, tiers: Vec<Value>| {
            node(
                "TuneGroup",
                &[("id", id), ("restrictGroupId", restrict)],
                tiers,
            )
        };
        let prob_group = |id: &str, tiers: Vec<Value>| node("TuneGroup", &[("id", id)], tiers);
        let prob_tier = |id: &str, prob: &str| node("Tune", &[("id", id), ("prob", prob)], vec![]);
        let weights = node(
            "weightConst",
            &[],
            WEIGHT_NAMES
                .iter()
                .map(|name| {
                    node(
                        "weight",
                        &[
                            ("name", name),
                            ("enchantVariable", "1"),
                            ("generalWeight", "1"),
                            ("enchantWeight", "1"),
                            ("publicCutDown", "0"),
                        ],
                        vec![],
                    )
                })
                .collect(),
        );
        json!({
            "era": "legacy",
            "itemTable": item_table(vec![
                kart("1", &[("enchant", "true")]),
                kart("2", &[("enchant", "false"), ("defaultEnchant", "703,603")]),
                node("socket", &[("id", "1"), ("socket", "2")], vec![]),
                node("resetSocket", &[("id", "1"), ("addProb", "20"), ("rewardItemCat", "34"), ("rewardItemId", "76")], vec![]),
                node("tune", &[("id", "4"), ("name", "shop_speed_kit")], vec![]),
            ]),
            "itemTableRegional": item_table(vec![
                kart("1", &[("enchant", "false")]),
                kart("3", &[("enchant", "true")]),
            ]),
            "enchant": node("TuneAbilityList", &[], vec![
                group("1", "0", vec![tune("1", "dragFactor", "-0.0008"), tune("2", "dragFactor", "-0.0015")]),
                group("2", "7;3", vec![tune("1", "forwardAccel", "1.5"), tune("2", "forwardAccel", "2.5")]),
                node("TuneGroup", &[("id", "101"), ("restrictGroupId", "26;30"), ("ability", "1")], vec![
                    node("Tune", &[("id", "1")], vec![node("EnchanterShield", &[("itemId", "waterBomb"), ("prob", "10")], vec![])]),
                ]),
            ]),
            "probabilities": node("TuneItemList", &[], vec![
                node("TuneItem", &[("itemId", "4")], vec![
                    prob_group("1", vec![prob_tier("1", "55"), prob_tier("2", "15")]),
                    prob_group("2", vec![prob_tier("1", "60"), prob_tier("2", "20")]),
                    prob_group("101", vec![node("Tune", &[("id", "1"), ("prob", "55"), ("exceptSocket", "1")], vec![])]),
                ]),
                node("TuneItemD", &[("itemId", "5"), ("adjustRate", "1.5")], vec![
                    prob_group("1", vec![prob_tier("1", "55"), prob_tier("2", "25")]),
                ]),
            ]),
            "weights": weights,
            "content": node("contentList", &[], vec![node("content", &[("name", "enchant"), ("enable", "true"), ("visible", "true")], vec![])]),
            "mixes": node("mixList", &[], vec![node("mixEntity", &[("id", "221"), ("resultStockId", "3289")], vec![node("requireItem", &[("itemCatId", "34"), ("itemId", "76"), ("itemCount", "10")], vec![])])]),
            "descriptions": node("TuneAbility", &[], vec![node("Tune", &[("groupId", "1"), ("id", "1"), ("name", "max speed + 10"), ("desc", "x")], vec![])]),
            "compatibility": node("CompatibilityList", &[], vec![
                node("TuneGroup", &[("id", "1"), ("restrictGroupId", "0"), ("managed", "kManagedOrigin")], vec![
                    node("Tune", &[("id", "1"), ("key", "iceBanana"), ("name", "ice")], vec![
                        node("EnchanterShield", &[("itemId", "banana"), ("prob", "100")], vec![]),
                    ]),
                ]),
            ]),
        })
    }

    #[test]
    fn merges_regional_item_table_and_keeps_adjust_rate_on_tiers() {
        let out = catalog(&fixture()).unwrap();
        assert_eq!(out["karts"]["1"]["enchant"], json!(false));
        assert_eq!(out["karts"]["2"]["defaultEnchant"], json!([703, 603]));
        assert_eq!(out["karts"]["3"]["enchant"], json!(true));
        assert_eq!(out["baseSlotCount"], json!(2));
        assert_eq!(out["reset"]["addProb"], json!(20.0));
        assert_eq!(out["reset"]["rewardItemCount"], json!(1));
        assert_eq!(out["content"]["enchant"], json!(true));
        assert_eq!(out["mixes"]["221"]["requirements"][0]["count"], json!(10));
        assert_eq!(out["activators"]["5"]["adjustRate"], json!(1.5));
        let w_group = &out["activators"]["4"]["groups"][0];
        assert_eq!(w_group["tiers"][0]["addSpec"]["dragFactor"], json!(-0.0008));
        let rare = &out["activators"]["4"]["groups"][2];
        assert_eq!(rare["tiers"][0]["exceptSocket"], json!(1));
        assert_eq!(out["groups"][1]["restrictGroupId"], json!([7, 3]));
        assert_eq!(out["descriptions"][0]["name"], json!("max speed + 10"));
        assert_eq!(out["tunes"]["4"]["name"], json!("shop_speed_kit"));
        assert_eq!(
            out["compatibility"]["groups"][0]["managed"],
            json!("kManagedOrigin")
        );
        assert_eq!(
            out["compatibility"]["groups"][0]["tunes"][0]["effects"][0]["attributes"]["prob"],
            json!(100.0)
        );
    }

    #[test]
    fn rejects_probability_groups_outside_the_ability_table() {
        let mut input = fixture();
        input["probabilities"]["children"]
            .as_array_mut()
            .unwrap()
            .push(node(
                "TuneItem",
                &[("itemId", "3")],
                vec![prob_group_fixture("999")],
            ));
        assert!(catalog(&input).unwrap_err().contains("undeclared"));
    }

    fn prob_group_fixture(id: &str) -> Value {
        node(
            "TuneGroup",
            &[("id", id)],
            vec![node("Tune", &[("id", "1"), ("prob", "1")], vec![])],
        )
    }
}

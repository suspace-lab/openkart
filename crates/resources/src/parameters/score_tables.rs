//! Parameter table interpretation for the XML/BML tree contract.
use super::{bounded, is_unicode_space, parse_decimal_number, rounded, Result, SCORE_FIELDS};
use serde_json::{json, Value};
use std::collections::BTreeSet;
fn children<'a>(node: &'a Value, name: &str) -> Vec<&'a Value> {
    node["children"]
        .as_array()
        .map(|a| a.iter().filter(|v| v["name"] == name).collect())
        .unwrap_or_default()
}
fn unique<'a>(nodes: Vec<&'a Value>, label: &str) -> Result<&'a Value> {
    if nodes.len() != 1 {
        Err(format!("missing/duplicate {label}"))
    } else {
        Ok(nodes[0])
    }
}
fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["name"] == name))
        .and_then(|v| v["value"].as_str())
}
pub(super) fn xun_part_delta(root: &Value, category: u16, item: u8) -> Result<f64> {
    let group = unique(children(root, "partsValue"), "xun parts values")?;
    let rows = children(group, "parts")
        .into_iter()
        .filter(|node| {
            attr(node, "partsCatId").and_then(|text| text.parse().ok()) == Some(category)
                && attr(node, "partsItemId").and_then(|text| text.parse().ok()) == Some(item)
        })
        .collect();
    value(unique(rows, "xun part value")?, "value", "", false)
}

fn text_number(text: &str, integer: bool) -> Result<f64> {
    if text.trim_matches(is_unicode_space).is_empty() {
        return Err("empty parameter table number".into());
    }
    let value = parse_decimal_number(text)
        .filter(|n| n.is_finite())
        .ok_or("invalid parameter table number")?;
    if integer {
        if !bounded(value, -9_007_199_254_740_991., 9_007_199_254_740_991.) {
            return Err("invalid safe table integer".into());
        }
        Ok(value)
    } else {
        let n = rounded(value);
        if n.is_finite() {
            Ok(n)
        } else {
            Err("table f32 overflow".into())
        }
    }
}
fn value(node: &Value, name: &str, fallback: &str, integer: bool) -> Result<f64> {
    text_number(attr(node, name).unwrap_or(fallback), integer)
}
fn matching<'a>(node: &'a Value, name: &str, key: &str, wanted: &str) -> Vec<&'a Value> {
    children(node, name)
        .into_iter()
        .filter(|v| attr(v, key) == Some(wanted))
        .collect()
}

const SCORE_RARITIES: [&str; 4] = ["normal", "rare", "legend", "unique"];

fn score_range(section: &Value, rarity: &str) -> Result<[f64; 3]> {
    let range = unique(children(section, rarity), "score rarity range")?;
    let min = value(range, "min", "", false)?;
    let max = value(range, "max", "", false)?;
    let unit = value(range, "unit", "", false)?;
    if [min, max, unit].iter().any(|n| n.fract() != 0.)
        || min < 0.
        || max > 65535.
        || min > max
        || unit <= 0.
        || (max - min) / unit != 9.
    {
        return Err("invalid score range".into());
    }
    Ok([min, max, unit])
}

pub(super) fn x_v1_part_score(
    constants: &Value,
    parameters: &Value,
    engine_grade: u16,
    slot: usize,
    sku: u16,
    rarity: u8,
    score: u16,
) -> Result<()> {
    if constants["name"] != "partsConst" || parameters["name"] != "PartsParamList" {
        return Err("invalid X/V1 part table roots".into());
    }
    let rarity = 4u8
        .checked_sub(rarity)
        .and_then(|index| SCORE_RARITIES.get(index as usize))
        .ok_or("invalid X/V1 part rarity")?;
    // Item categories list the handle before the wheel. The display score
    // grid lists the wheel first.
    let field = [
        SCORE_FIELDS[0],
        SCORE_FIELDS[2],
        SCORE_FIELDS[1],
        SCORE_FIELDS[3],
    ][slot];
    let category = (63 + slot).to_string();
    let category = unique(
        matching(parameters, "itemCategory", "id", &category),
        "part category",
    )?;
    let rows = category["children"]
        .as_array()
        .ok_or("missing part SKU rows")?;
    let row = unique(
        rows.iter()
            .filter(|row| attr(row, "itemId").and_then(|id| id.parse().ok()) == Some(sku))
            .collect(),
        "part SKU",
    )?;
    let param = unique(children(row, "Param"), "part parameter")?;
    if attr(param, "name") != Some(field) {
        return Err("X/V1 part SKU does not define the expected slot parameter".into());
    }
    let grid = unique(children(constants, "gradeSection"), "score grade section")?;
    let section = if engine_grade == 7 && children(grid, "grade").is_empty() {
        // P2626 X has one range table shared by all four slots.
        unique(children(grid, "defaultSection"), "X score default section")?
    } else {
        let grade = unique(
            matching(grid, "grade", "engineGrade", &engine_grade.to_string()),
            "part generation",
        )?;
        unique(matching(grade, "section", "param", field), "score section")?
    };
    let [min, max, unit] = score_range(section, rarity)?;
    let score = f64::from(score);
    if score < min || score > max || (score - min) % unit != 0. {
        return Err(format!(
            "X/V1 {field} part score does not match the authored rarity band"
        ));
    }
    Ok(())
}

pub(super) fn xun_skill(tuning: &Value, id: usize) -> Result<(&Value, &str)> {
    let skills = unique(children(tuning, "tuningSkillSet"), "Xun skill set")?;
    let skill = unique(
        matching(skills, "Skill", "idx", &id.to_string()),
        "Xun skill",
    )?;
    let group = attr(skill, "tuneGroupId").ok_or("missing Xun skill effect group")?;
    Ok((skill, group))
}

pub(super) fn xun_skill_attributes(tuning: &Value, abilities: &Value) -> Result<Vec<Value>> {
    if tuning["name"] != "kart12TuningData" || abilities["name"] != "TuneAbilityList" {
        return Err("invalid Xun skill table roots".into());
    }
    let levels = unique(children(tuning, "KartLevelUpProb"), "Xun level table")?;
    let levels = children(levels, "LevelUp");
    if levels.len() != 5
        || levels.iter().enumerate().any(|(i, row)| {
            attr(row, "tuningPoint").and_then(|n| n.parse::<usize>().ok()) != Some(i + 1)
        })
    {
        return Err("unsupported Xun progression point budget".into());
    }
    [
        "forwardAccel",
        "cornerDrawFactor",
        "dragFactor",
        "normalBoosterTime",
        "teamBoosterTime",
        "startBoosterTimeSpeed",
        "transAccelFactor",
        "driftEscapeForce",
        "driftMaxGauge",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, field)| {
        let id = index + 1;
        let (skill, group_id) = xun_skill(tuning, id)?;
        if attr(skill, "name") != Some(field) {
            return Err(format!("unsupported Xun skill {id} parameter"));
        }
        let group = unique(
            matching(abilities, "TuneGroup", "id", group_id),
            "Xun skill effect group",
        )?;
        let values = (1..=5)
            .map(|points| {
                let level = unique(
                    matching(group, "Tune", "id", &points.to_string()),
                    "Xun skill level",
                )?;
                let effect = unique(
                    level["children"]
                        .as_array()
                        .ok_or("missing Xun skill effects")?
                        .iter()
                        .collect(),
                    "Xun skill effect",
                )?;
                if effect["name"] != "EnchanterAddSpec"
                    || effect["attributes"].as_array().map(Vec::len) != Some(1)
                {
                    return Err(format!("unsupported Xun skill {id} effect"));
                }
                value(effect, field, "", false)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"xunSkill": id, "field": field, "xunValues": values}))
    })
    .collect()
}
fn zeros(fields: &Value) -> Result<Value> {
    let mut out = json!({});
    for field in fields
        .as_object()
        .ok_or("invalid table field mappings")?
        .keys()
    {
        out[field] = 0.into()
    }
    Ok(out)
}
pub(super) fn parse(operation: &str, input: &Value) -> Result<Value> {
    let root = &input["root"];
    match operation {
        "readScoreInput" => {
            let mut out = json!({});
            for field in SCORE_FIELDS {
                if let Some(text) = attr(root, field) {
                    let n = text_number(text, false)?;
                    if n != -100000. {
                        out[field] = n.into()
                    }
                }
            }
            Ok(out)
        }
        "readScoreWeights" => {
            if root["name"] != "partsConst" {
                return Err("invalid score weight root".into());
            }
            let group = unique(children(root, "weightConst"), "score weight group")?;
            let kind = input["kind"].as_str().ok_or("invalid score kind")?;
            let name = match kind {
                "x-v1" => "weight",
                "xun-body" => "weightKart",
                "xun-parts" => "weightParts",
                _ => return Err("invalid score kind".into()),
            };
            let mut rows = Vec::new();
            for (i, field) in SCORE_FIELDS.into_iter().enumerate() {
                let node = unique(matching(group, name, "name", field), "score weight")?;
                let values = attr(node, "value")
                    .unwrap_or("")
                    .split(',')
                    .map(|t| text_number(t, false))
                    .collect::<Result<Vec<_>>>()?;
                let count = if kind == "x-v1" {
                    [4, 1, 3, 2, 1][i]
                } else {
                    [3, 1, 2, 2, 1][i]
                };
                if values.len() != count || field == "DriftEscapeForce" && values[0] == 0. {
                    return Err("invalid score weight count/divisor".into());
                }
                rows.push(
                    json!([field,{"values":values,"fallback":value(node,"default","0",false)?}]),
                )
            }
            Ok(json!({"kind":kind,"rows":rows}))
        }
        "readScoreGrid" => {
            let group = unique(children(root, "gradeSection"), "score grade section")?;
            let mut seen = BTreeSet::new();
            let mut grades = Vec::new();
            for grade in children(group, "grade") {
                let generation = value(grade, "engineGrade", "", false)?;
                if generation.fract() != 0. || !seen.insert(format!("{generation:.0}")) {
                    return Err("invalid/duplicate score generation".into());
                }
                let mut fields = Vec::new();
                for field in &SCORE_FIELDS[..4] {
                    let section =
                        unique(matching(grade, "section", "param", field), "score section")?;
                    let mut ranges = Vec::new();
                    for rarity in SCORE_RARITIES {
                        let [min, max, unit] = score_range(section, rarity)?;
                        ranges.push(json!({"min":min,"max":max,"unit":unit}))
                    }
                    fields.push(json!([field, ranges]))
                }
                grades.push(json!([generation, fields]))
            }
            Ok(json!(grades))
        }
        "readSkillScores" => {
            let skills = &input["skills"];
            let abilities = &input["abilities"];
            if skills["name"] != "kart12TuningData" || abilities["name"] != "TuneAbilityList" {
                return Err("invalid skill table roots".into());
            }
            let group = unique(children(skills, "tuningSkillSet"), "skill set")?;
            let mut result = Vec::new();
            for id in 1..=9 {
                let skill = unique(matching(group, "Skill", "idx", &id.to_string()), "skill")?;
                let group_id = value(skill, "tuneGroupId", "", true)?;
                let ability = unique(
                    matching(abilities, "TuneGroup", "id", &format!("{group_id:.0}")),
                    "skill effect group",
                )?;
                let mut levels = vec![zeros(&input["fields"])?];
                for level in 1..=5 {
                    let tune = unique(
                        matching(ability, "Tune", "id", &level.to_string()),
                        "skill level",
                    )?;
                    let mut values = zeros(&input["fields"])?;
                    for effect in tune["children"].as_array().ok_or("missing skill effects")? {
                        if effect["name"] != "EnchanterAddSpec" {
                            return Err("unsupported skill effect".into());
                        }
                        let ui = children(effect, "UiValue");
                        if ui.len() > 1 {
                            return Err("duplicate skill UiValue".into());
                        }
                        for (field, spec_field) in input["fields"].as_object().unwrap() {
                            let n = values[field].as_f64().unwrap()
                                + if let Some(ui) = ui.first() {
                                    value(
                                        ui,
                                        spec_field.as_str().ok_or("invalid field map")?,
                                        "0",
                                        true,
                                    )?
                                } else {
                                    0.
                                };
                            if !bounded(n, -9_007_199_254_740_991., 9_007_199_254_740_991.) {
                                return Err("skill score overflow".into());
                            }
                            values[field] = n.into()
                        }
                    }
                    levels.push(values)
                }
                result.push(json!([id, levels]))
            }
            Ok(json!(result))
        }
        "readFactoryScores" => {
            if root["name"] != "TuneAbilityList" {
                return Err("invalid factory score root".into());
            }
            let mut result = Vec::new();
            for id in input["ids"].as_array().ok_or("missing factory ids")? {
                let id = id.as_u64().ok_or("invalid factory id")?;
                let group = unique(
                    matching(root, "TuneGroup", "id", &(id / 100).to_string()),
                    "factory score group",
                )?;
                let tune = unique(
                    matching(group, "Tune", "id", &(id % 100).to_string()),
                    "factory score effect",
                )?;
                let effects = tune["children"]
                    .as_array()
                    .ok_or("missing factory effects")?;
                if effects.len() != 1
                    || effects[0]["name"] != "EnchanterAddSpec"
                    || effects[0]["children"]
                        .as_array()
                        .map(|a| a.iter().any(|n| n["name"] != "UiValue"))
                        .unwrap_or(false)
                {
                    return Err("unsupported factory score effect".into());
                }
                let mut values = json!({});
                for (field, spec_field) in input["fields"]
                    .as_object()
                    .ok_or("invalid score mappings")?
                {
                    values[field] = value(
                        &effects[0],
                        spec_field.as_str().ok_or("invalid field map")?,
                        "0",
                        false,
                    )?
                    .into()
                }
                result.push(json!([id, values]))
            }
            Ok(json!(result))
        }
        "readXunScores" => {
            let table = &input["table"];
            if table["kind"] != "xun-parts" {
                return Err("xun parts require parts weights".into());
            }
            let group = unique(children(root, "partsValue"), "xun parts values")?;
            let mut seen = BTreeSet::new();
            let mut out = Vec::new();
            for node in children(group, "parts") {
                let category = value(node, "partsCatId", "", false)?;
                let item = value(node, "partsItemId", "", false)?;
                let field = match category as i32 {
                    72 if category == 72. => "TransAccelFactor",
                    73 if category == 73. => "SteerConstraint",
                    74 if category == 74. => "DriftEscapeForce",
                    75 if category == 75. => "NormalBoosterTime",
                    _ => return Err("invalid part score category".into()),
                };
                let key = format!("{category:.0}:{item:.0}");
                if !bounded(item, 0., 65535.) || !seen.insert(key) {
                    return Err("invalid/duplicate xun part id".into());
                }
                let score = super::score_u16(super::score(
                    field,
                    Some(value(node, "value", "", false)?),
                    table,
                    false,
                )?)?;
                out.push(json!({"category":category,"itemId":item,"field":field,"score":score}))
            }
            Ok(json!(out))
        }
        _ => Err("unsupported parameter table operation".into()),
    }
}

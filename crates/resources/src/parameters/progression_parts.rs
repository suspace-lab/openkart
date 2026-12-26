use super::{bounded, numeric, set};
use crate::{parse_decimal_number, rounded, Result};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

pub(super) fn part_value(level: f64) -> Result<f64> {
    if !bounded(level, 1., 30.) {
        return Err("part level must be 1..30".into());
    }
    let level = level as usize - 1;
    Ok((201 + (level / 10) * 23 + [0, 2, 4, 7, 10, 13, 17, 21, 25, 30][level % 10]) as f64)
}

pub(super) fn part_delta(slot: &str, value: f64) -> f64 {
    rounded(match slot {
        "engine" => (value - 800.) / 25000. + 0.4765,
        "handle" => (value - 800.) / 250. + 2.7,
        "wheel" => value * 2.,
        _ => value - 260.,
    })
}

fn progression_budget(p: &Value) -> Result<f64> {
    let level = numeric(p, "level")?;
    if !bounded(level, 0., 5.) {
        return Err("invalid progression level".into());
    }
    let xun = p["kind"] == "xun";
    Ok(if xun {
        level * (level + 1.) / 2.
    } else {
        [0., 2., 5., 10., 20., 35.][level as usize]
    })
}

pub(super) fn progression_points(p: &Value) -> Result<f64> {
    remaining_points(p, progression_budget(p)?)
}

fn remaining_points(p: &Value, max: f64) -> Result<f64> {
    let points = if p["kind"] == "xun" {
        p["skills"]
            .as_array()
            .ok_or("invalid xun skills")?
            .iter()
            .map(|s| numeric(s, "points"))
            .collect::<Result<Vec<_>>>()?
    } else {
        p["points"]
            .as_array()
            .ok_or("invalid classic points")?
            .iter()
            .map(|n| n.as_f64().ok_or("invalid progression point".into()))
            .collect::<Result<Vec<_>>>()?
    };
    Ok(max - points.iter().sum::<f64>())
}

fn validate_allocation(p: &Value) -> Result<()> {
    let xun = p["kind"] == "xun";
    if xun {
        let skills = p["skills"].as_array().ok_or("invalid skills")?;
        if skills.len() != 3 {
            return Err("xun requires 3 skills".into());
        }
        let mut ids = BTreeSet::new();
        for s in skills {
            let id = numeric(s, "id")?;
            let points = numeric(s, "points")?;
            if !bounded(id, 0., 9.)
                || !bounded(points, 0., 5.)
                || (id == 0. && points != 0.)
                || (id != 0. && !ids.insert(id as u8))
            {
                return Err("invalid/duplicate xun skill".into());
            }
        }
    } else if p["kind"] == "classic" {
        let points = p["points"].as_array().ok_or("invalid classic points")?;
        if points.len() != 4
            || points
                .iter()
                .any(|n| !n.as_f64().map(|v| bounded(v, 0., 10.)).unwrap_or(false))
        {
            return Err("invalid classic points".into());
        }
    } else {
        return Err("invalid progression family".into());
    }
    Ok(())
}

pub(super) fn validate_progression_fields(
    p: &Value,
) -> std::result::Result<(), (&'static str, String)> {
    let allocation = if p["kind"] == "xun" {
        "skills"
    } else {
        "points"
    };
    validate_allocation(p).map_err(|e| (allocation, e))?;
    let max = progression_budget(p).map_err(|e| ("level", e))?;
    if remaining_points(p, max).map_err(|e| (allocation, e))? < 0. {
        return Err((allocation, "progression point budget exceeded".into()));
    }
    Ok(())
}

pub(super) fn validate_progression(p: &Value) -> Result<()> {
    validate_progression_fields(p).map_err(|(_, e)| e)
}

pub(super) fn add(out: &mut Value, field: &str, delta: f64) -> Result<()> {
    if delta != 0. {
        let base = numeric(out, field)?;
        // The selected profile already carries the infinite-gauge sentinel.
        if field != "driftMaxGauge" || base != 1. {
            set(out, field, rounded(base + rounded(delta)))?;
        }
    }
    Ok(())
}

pub(super) fn apply_progression(input: &Value) -> Result<Value> {
    let p = &input["progression"];
    let mut out = input["spec"].clone();
    if p.is_null() {
        return Ok(out);
    }
    validate_progression(p)?;
    let xun = p["kind"] == "xun";
    let expected = if input["grade"].is_null() {
        numeric(&out, "defaultExceedType")? > 0.
    } else {
        input["grade"] == 9
    };
    if expected != xun {
        return Err("progression family mismatch".into());
    }
    if xun {
        for s in p["skills"].as_array().unwrap() {
            if numeric(s, "id")? == 0. {
                continue;
            }
            let attribute = input["attributes"]
                .as_array()
                .ok_or("missing tuning attributes")?
                .iter()
                .find(|a| a["xunSkill"] == s["id"])
                .ok_or("missing skill mapping")?;
            let n = numeric(s, "points")? as usize;
            if n > 0 {
                add(
                    &mut out,
                    attribute["field"].as_str().ok_or("invalid skill field")?,
                    attribute["xunValues"][n - 1]
                        .as_f64()
                        .ok_or("missing skill delta")?,
                )?
            }
        }
    } else {
        const START_BOOSTER_TIME: [f64; 11] =
            [0., 5., 10., 15., 20., 30., 40., 50., 65., 80., 100.];
        let points = p["points"].as_array().unwrap();
        for (field, slot, values) in [
            (
                "dragFactor",
                0,
                [
                    0., -0.0001, -0.0002, -0.0003, -0.0004, -0.0005, -0.0006, -0.0007, -0.0008,
                    -0.001, -0.0012,
                ],
            ),
            (
                "forwardAccel",
                0,
                [0., 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 1., 1.5],
            ),
            (
                "cornerDrawFactor",
                1,
                [
                    0., 0.0001, 0.0002, 0.0003, 0.0004, 0.0005, 0.0006, 0.0007, 0.0008, 0.0009,
                    0.001,
                ],
            ),
            (
                "steerConstraint",
                1,
                [
                    0., 0.01, 0.02, 0.03, 0.04, 0.05, 0.06, 0.08, 0.11, 0.15, 0.2,
                ],
            ),
            (
                "driftEscapeForce",
                2,
                [0., 1., 3., 6., 10., 15., 20., 26., 33., 40., 50.],
            ),
            (
                "transAccelFactor",
                3,
                [
                    0., 0.0001, 0.0003, 0.0006, 0.001, 0.0014, 0.0019, 0.0025, 0.0032, 0.004, 0.005,
                ],
            ),
            ("startBoosterTimeSpeed", 3, START_BOOSTER_TIME),
        ] {
            add(
                &mut out,
                field,
                values[points[slot].as_u64().ok_or("invalid point")? as usize],
            )?
        }
        let tier = points[3].as_u64().ok_or("invalid point")? as usize;
        let item_boost = [
            0., 0.001, 0.003, 0.005, 0.009, 0.013, 0.019, 0.025, 0.033, 0.041, 0.05,
        ];
        // Materialize the item override only when a tune changes it.
        if item_boost[tier] != 0. && out.get("boostAccelFactorOnlyItem").is_none() {
            if let Some(base) = out.get("boostAccelFactor").cloned() {
                out["boostAccelFactorOnlyItem"] = base;
            }
        }
        for (field, delta) in [
            ("startBoosterTimeItem", START_BOOSTER_TIME[tier]),
            ("boostAccelFactorOnlyItem", item_boost[tier]),
        ] {
            // Older sparse specs may omit either item-mode base value.
            if out.get(field).is_some() {
                add(&mut out, field, delta)?;
            }
        }
    }
    Ok(out)
}

pub(super) fn garage_parts(input: &Value) -> Result<Value> {
    let spec = &input["spec"];
    let build = &input["build"];
    let mut out = spec.clone();
    let grade = input["grade"].as_f64();
    let family = input["family"].as_str();
    if let Some(kind) = build.get("exceedType") {
        let kind = kind.as_f64().ok_or("invalid exceed type")?;
        let same = kind == 100. && spec["defaultExceedType"] == 100;
        if grade != Some(9.) || kind.fract() != 0. || kind < 1. || (kind > 10. && !same) {
            return Err("invalid exceed type for generation".into());
        }
        if Some(kind) != spec["defaultExceedType"].as_f64() {
            let fields = &input["exceedTypes"][format!("{kind:.0}")];
            for (field, value) in fields.as_object().ok_or("unknown exceed type")? {
                out[field] = value.clone()
            }
            out["defaultExceedType"] = kind.into();
        }
    }
    for (slot, field, level, lock) in [
        ("engine", "transAccelFactor", "defaultEngineType", 0),
        ("handle", "steerConstraint", "defaultHandleType", 2),
        ("wheel", "driftEscapeForce", "defaultWheelType", 1),
        ("booster", "normalBoosterTime", "defaultBoosterType", 3),
    ] {
        let part = &build[slot];
        if part.is_null() || family.is_none() {
            continue;
        }
        let family = family.unwrap();
        if family == "legacy" {
            if part["family"] != "legacy" {
                continue;
            }
            if part["slot"] != slot {
                return Err("legacy part slot mismatch".into());
            }
        } else if part["family"] != family || part["slot"] != slot {
            return Err("part generation mismatch".into());
        }
        if spec["partsLocks"][lock].as_f64() != Some(0.) {
            return Err("performance slot locked".into());
        }
        if family == "legacy" {
            if let Some(fields) = part["legacySpec"].as_object() {
                for (field, value) in fields {
                    let Some(delta) = value.as_f64().filter(|n| n.is_finite()) else {
                        continue;
                    };
                    let Some(base) = out[field].as_f64() else {
                        continue;
                    };
                    if field == "driftMaxGauge" && base == 1. {
                        continue;
                    }
                    set(&mut out, field, rounded(base + delta))?
                }
            }
            if let Some(fields) = part["legacySetSpec"].as_object() {
                for (field, value) in fields {
                    if !out[field].is_number() {
                        continue;
                    }
                    let n = value
                        .as_f64()
                        .or_else(|| value.as_str().and_then(parse_decimal_number));
                    if let Some(n) = n.filter(|n| n.is_finite()) {
                        out[field] = n.into()
                    }
                }
            }
            continue;
        }
        if family == "xun" {
            let old = numeric(spec, level)?;
            let id = numeric(part, "itemId")?;
            if id == 1. || id == old {
                continue;
            }
            let replacement = if part["xunPartDelta"].is_number() {
                numeric(part, "xunPartDelta")?
            } else {
                part_delta(slot, part_value(id)?)
            };
            set(
                &mut out,
                field,
                rounded(
                    rounded(numeric(spec, field)? - part_delta(slot, part_value(old)?))
                        + replacement,
                ),
            )?
        } else {
            let value = numeric(part, "value")?;
            let value = match slot {
                "engine" => rounded(rounded((value - 800.) / 25000. + 1.645) + rounded(0.2005)),
                "handle" => rounded(rounded((value - 800.) / 250. + 22.4) + rounded(1.95)),
                "wheel" => rounded(value * 2. + 2200. + 400.),
                _ => rounded(value - 940. + 3000.),
            };
            set(&mut out, field, value)?
        }
    }
    Ok(out)
}

pub(super) fn change_progression(input: &Value) -> Result<Value> {
    let mut p = input["progression"].clone();
    validate_progression(&p)?;
    let index = numeric(input, "index")?;
    let delta = numeric(input, "delta")?;
    let xun = p["kind"] == "xun";
    if !bounded(index, 0., if xun { 2. } else { 3. }) || !(delta == -1. || delta == 1.) {
        return Err("Invalid progression edit".into());
    }
    let index = index as usize;
    if xun {
        p["skills"][index]["points"] = (numeric(&p["skills"][index], "points")? + delta).into()
    } else {
        p["points"][index] = (p["points"][index]
            .as_f64()
            .ok_or("Invalid progression point")?
            + delta)
            .into()
    }
    validate_progression(&p)?;
    Ok(p)
}

pub(super) fn upgrade_progression(input: &Value) -> Result<Value> {
    let mut p = input["progression"].clone();
    validate_progression(&p)?;
    let level = numeric(&p, "level")?;
    if level == 5. {
        return Err("Progression already maximum".into());
    }
    let grade = input["engineGrade"].as_f64();
    let next = if input["method"] == "max" {
        5.
    } else if p["kind"] == "xun" || grade.is_some_and(|g| bounded(g, 3., 6.)) {
        level + 1.
    } else {
        5.
    };
    p["level"] = next.into();
    Ok(p)
}

pub(crate) fn stock_part_fields(spec: &Map<String, Value>) -> Result<[(&'static str, f64); 4]> {
    let fields = [
        ("engine", "defaultEngineType", "transAccelFactor"),
        ("handle", "defaultHandleType", "steerConstraint"),
        ("wheel", "defaultWheelType", "driftEscapeForce"),
        ("booster", "defaultBoosterType", "normalBoosterTime"),
    ];
    let read = |name| {
        spec.get(name)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("invalid parameter {name}"))
    };
    let mut result = [("", 0.); 4];
    for ((slot, level, field), entry) in fields.into_iter().zip(&mut result) {
        let value = rounded(read(field)? + part_delta(slot, part_value(read(level)?)?));
        if !value.is_finite() {
            return Err(format!("parameter {field} overflow"));
        }
        *entry = (field, value);
    }
    Ok(result)
}

pub(super) fn native_parts(input: &Value) -> Result<Value> {
    let mut out = input["target"].clone();
    let spec = input["spec"]
        .as_object()
        .ok_or("invalid stock part parameters")?;
    for (name, value) in stock_part_fields(spec)? {
        out[name] = value.into();
    }
    Ok(out)
}

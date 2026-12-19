use super::progression_parts::validate_progression;
use super::{bounded, numeric, set};
use crate::body_spec::start_acceleration;
use crate::{parse_decimal_number, rounded, Result};
use serde_json::{json, Value};

pub(super) const SCORE_FIELDS: [&str; 5] = [
    "TransAccelFactor",
    "DriftEscapeForce",
    "SteerConstraint",
    "NormalBoosterTime",
    "DriftMaxGauge",
];

pub(super) fn score_round(value: f64) -> f64 {
    rounded(rounded(value + if value < 0. { -0.5 } else { 0.5 }).floor())
}

pub(super) fn score_u16(value: f64) -> Result<u16> {
    if !value.is_finite() || value < -2147483648. || value >= 2147483648. {
        return Err("garage score integer overflow".into());
    }
    Ok((value.trunc() as i32) as u16)
}

pub(super) fn score(field: &str, value: Option<f64>, table: &Value, reverse: bool) -> Result<f64> {
    let row = &table["rows"][field];
    let weights = row["values"]
        .as_array()
        .ok_or("missing garage score weights")?
        .iter()
        .map(|n| {
            n.as_f64()
                .map(rounded)
                .filter(|n| n.is_finite())
                .ok_or("invalid score weight".into())
        })
        .collect::<Result<Vec<_>>>()?;
    let index = SCORE_FIELDS
        .iter()
        .position(|x| *x == field)
        .ok_or("unknown score field")?;
    let xv1 = table["kind"] == "x-v1";
    let count = if xv1 {
        [4, 1, 3, 2, 1][index]
    } else {
        [3, 1, 2, 2, 1][index]
    };
    if weights.len() != count {
        return Err("score weight length mismatch".into());
    }
    let value = rounded(
        value
            .or_else(|| row["fallback"].as_f64())
            .ok_or("missing score value")?,
    );
    if !value.is_finite() {
        return Err("nonfinite garage score".into());
    }
    let w = &weights;
    let result = if reverse {
        if !xv1 || !bounded(value, 0., 65535.) {
            return Err("invalid reverse garage score".into());
        }
        rounded(match field {
            "TransAccelFactor" | "SteerConstraint" => rounded(rounded(value - w[0]) / w[2]) + w[1],
            "DriftEscapeForce" => value * w[0],
            _ => rounded(value - w[0]) + w[1],
        })
    } else {
        match field {
            "TransAccelFactor" => score_round(rounded(
                rounded(
                    rounded(value - w[1])
                        * if xv1 && value <= rounded(1.85) {
                            w[3]
                        } else {
                            w[2]
                        },
                ) + w[0],
            )),
            "DriftEscapeForce" => rounded(value / w[0]),
            "SteerConstraint" => score_round(if xv1 {
                rounded(rounded(rounded(value - w[1]) * w[2]) + w[0])
            } else {
                rounded(rounded(value + w[0]) * w[1])
            }),
            "NormalBoosterTime" => {
                if xv1 {
                    rounded(rounded(value - w[1]) + w[0])
                } else {
                    rounded(rounded(value - rounded(-w[0])) - rounded(-w[1]))
                }
            }
            _ => rounded(value * w[0]),
        }
    };
    if result.is_finite() {
        Ok(result)
    } else {
        Err("garage score result overflow".into())
    }
}

pub(super) fn body_scores(input: &Value, table: &Value) -> Result<Value> {
    if table["kind"] == "xun-parts" {
        return Err("body score requires body weights".into());
    }
    let mut out = json!({});
    for field in SCORE_FIELDS {
        out[field] = (score_u16(score(field, input[field].as_f64(), table, false)?)? as i16).into()
    }
    Ok(out)
}

pub(super) fn ability_number(spec: &Value, name: &str) -> f64 {
    spec[name].as_f64().unwrap_or(f64::NAN)
}

fn positive(n: f64) -> bool {
    n.is_finite() && n > 0.
}

fn nonnegative(n: f64) -> bool {
    n.is_finite() && n >= 0.
}

pub(super) fn draft_eligible(spec: &Value) -> bool {
    positive(ability_number(spec, "draftTick"))
        && ability_number(spec, "draftMulAccelFactor") > 1.
        && ability_number(spec, "draftMulAccelFactor") <= 4.
}

pub(super) fn enhanced_draft(spec: &Value, effects: &Value) -> Option<f64> {
    if !draft_eligible(spec) {
        return None;
    }
    let n = rounded(
        1. + (ability_number(spec, "draftMulAccelFactor") - 1.)
            * ability_number(effects, "draftExtraAcceleration"),
    );
    if n.is_finite() && n > 1. && n <= 4. {
        Some(n)
    } else {
        None
    }
}

pub(super) fn charger_eligible(spec: &Value, grade: f64, effects: &Value) -> bool {
    let count = ability_number(spec, "chargerSystemBoosterUseCount");
    let duration = ability_number(spec, "chargerSystemUseTime");
    grade == 9.
        && bounded(count, 1., 9_007_199_254_740_991.)
        && positive(duration)
        && duration * 1.8 * ability_number(effects, "chargerDurationMultiplier") <= 2147483647.
}

pub(super) fn random_ability(input: &Value) -> Result<Value> {
    let spec = &input["spec"];
    let e = &input["effects"];
    let ability = input["ability"].as_str().ok_or("invalid random ability")?;
    let grade = numeric(input, "grade")?;
    if grade < 0.
        || grade.fract() != 0.
        || !input["ids"]
            .as_array()
            .ok_or("missing ability catalog")?
            .iter()
            .any(|id| id == ability)
    {
        return Err("invalid random ability/generation".into());
    }
    let mut out = spec.clone();
    let v = |field| ability_number(spec, field);
    let effect = |name| numeric(e, name);
    match ability {
        "nitro-storage" => {
            let n = v("speedSlotCapacity");
            if !bounded(n, 0., 255.) {
                return Err("invalid nitro capacity".into());
            }
            set(
                &mut out,
                "speedSlotCapacity",
                n + effect("extraNitroSlots")?,
            )?
        }
        "giant" => {
            for field in ["antiCollideBalance", "chargeAntiCollideBalance"] {
                if !nonnegative(v(field)) {
                    return Err("invalid collision parameter".into());
                }
                set(
                    &mut out,
                    field,
                    rounded(v(field) * effect("giantCollisionMultiplier")?),
                )?
            }
        }
        "super-charger" => {
            if !charger_eligible(spec, grade, e) {
                return Err("super charger unavailable".into());
            }
        }
        "instant-draft" => {
            if !draft_eligible(spec) {
                return Err("draft unavailable".into());
            }
        }
        "enhanced-draft" => set(
            &mut out,
            "draftMulAccelFactor",
            enhanced_draft(spec, e).ok_or("enhanced draft unavailable")?,
        )?,
        "micro-speed" => {
            if !positive(v("forwardAccel")) {
                return Err("invalid acceleration".into());
            }
            let n = rounded(v("forwardAccel") * effect("accelerationMultiplier")?);
            if !positive(n) {
                return Err("acceleration overflow".into());
            }
            set(&mut out, "forwardAccel", n)?
        }
        "progressive-nitro" => {
            let transform = v("useTransformBooster") != 0.;
            if !positive(v("normalBoosterTime"))
                || !v("boostAccelFactor").is_finite()
                || v("boostAccelFactor") < 1.
                || (transform && (!v("transAccelFactor").is_finite() || v("transAccelFactor") < 1.))
                || !(v("boostAccelFactor") > 1. || transform && v("transAccelFactor") > 1.)
            {
                return Err("progressive nitro unavailable".into());
            }
            let n = rounded(v("normalBoosterTime") * effect("progressiveNitroDuration")?);
            if !positive(n) || n > 2147483647. {
                return Err("progressive nitro overflow".into());
            }
            set(&mut out, "normalBoosterTime", n)?
        }
        "exceed-efficiency" => {
            let fields = [
                "chargeInstAccelGaugeByGrip",
                "chargeInstAccelGaugeByBoost",
                "chargeInstAccelGaugeByWall",
                "chargeInstAccelGaugeByBoostAdded",
                "chargeInstAccelGaugeByWallAdded",
            ];
            if !positive(v("instAccelGaugeLength"))
                || !nonnegative(v("instAccelGaugeMinUsable"))
                || v("instAccelGaugeMinUsable") > v("instAccelGaugeLength")
                || !fields.iter().all(|f| nonnegative(v(f)))
                || !fields[..3].iter().any(|f| positive(v(f)))
            {
                return Err("exceed efficiency unavailable".into());
            }
            for field in fields {
                let n = rounded(v(field) * effect("exceedMultiplier")?);
                if !nonnegative(n) {
                    return Err("exceed gain overflow".into());
                }
                set(&mut out, field, n)?
            }
        }
        "fewer-charges" => {
            let count = v("chargerSystemBoosterUseCount");
            if grade != 9.
                || !bounded(count, 2., 9_007_199_254_740_991.)
                || !positive(v("chargerSystemUseTime"))
            {
                return Err("charger count unavailable".into());
            }
            set(
                &mut out,
                "chargerSystemBoosterUseCount",
                (count / effect("chargerDivisor")?).ceil().max(1.),
            )?
        }
        _ => (),
    };
    Ok(out)
}

// Seven-significant-digit f32 formatting: Rust's formatter is nearest-even;
// this compatibility path chooses the larger decimal integer at an exact tie.
// Detect those ties from the f32's dyadic significand, without approximate
// logarithms or a callback.
fn precision7(value: f64) -> f64 {
    let value = rounded(value);
    if value == 0. || !value.is_finite() {
        return value;
    }
    let abs = value.abs();
    let mut decade = 0i32;
    let mut power = 1f64;
    if abs >= 1. {
        while abs >= power * 10. {
            power *= 10.;
            decade += 1
        }
    } else {
        while abs < power {
            power /= 10.;
            decade -= 1
        }
    }
    let raw = (abs as f32).to_bits();
    let exponent = ((raw >> 23) & 255) as i32;
    let mantissa = if exponent == 0 {
        raw & 0x7fffff
    } else {
        (raw & 0x7fffff) | 0x800000
    };
    let binary = if exponent == 0 {
        -149
    } else {
        exponent - 127 - 23
    };
    let scale = 6 - decade;
    let mut quotient = mantissa;
    let mut divisible = true;
    if scale < 0 {
        for _ in 0..-scale {
            if quotient % 5 != 0 {
                divisible = false;
                break;
            }
            quotient /= 5
        }
    }
    let tie = divisible && binary + scale + mantissa.trailing_zeros() as i32 == -1;
    let formatted = format!("{abs:.6e}");
    let mut out = formatted.parse::<f64>().unwrap();
    if tie && out < abs {
        let integer = (abs * 10f64.powi(scale)).floor() as u64 + 1;
        out = format!("{integer}e{}", -scale).parse::<f64>().unwrap()
    }
    if value.is_sign_negative() {
        -out
    } else {
        out
    }
}

pub(super) fn pet_start_acceleration(factor: f64, acceleration: f64) -> f64 {
    let factor = precision7(factor);
    let acceleration7 = precision7(acceleration);
    if factor == 0. {
        return rounded(acceleration);
    }
    start_acceleration(factor, acceleration7)
}

pub(super) fn pet_start(input: &Value) -> Result<Value> {
    let mut out = input["spec"].clone();
    let attrs = input["attributes"]
        .as_array()
        .ok_or("invalid pet BodyParam")?;
    for (field, name, index) in [
        ("startForwardAccelItem", "StartForwardAccelFactorItem", 0),
        ("startForwardAccelSpeed", "StartForwardAccelFactorSpeed", 1),
    ] {
        let text = attrs
            .iter()
            .find(|a| a["name"] == name)
            .and_then(|a| a["value"].as_str())
            .unwrap_or("0");
        let factor = parse_decimal_number(text)
            .filter(|n| n.is_finite())
            .ok_or("invalid pet start factor")?;
        let n = rounded(
            rounded(
                pet_start_acceleration(factor, numeric(&out, "forwardAccel")?)
                    + numeric(&input["stats"], field)?,
            ) + input["added"][index]
                .as_f64()
                .ok_or("invalid pet start addition")?,
        );
        set(&mut out, field, n)?
    }
    Ok(out)
}

pub(super) fn grid_allowed(input: &Value) -> Result<Value> {
    let value = ability_number(input, "value");
    let result = value.fract() == 0.
        && input["ranges"]
            .as_array()
            .map(|ranges| {
                ranges.iter().any(|range| {
                    let min = ability_number(range, "min");
                    let max = ability_number(range, "max");
                    let unit = ability_number(range, "unit");
                    value >= min && value <= max && (value - min) % unit == 0.
                })
            })
            .unwrap_or(false);
    Ok(result.into())
}

pub(super) fn grid_rarity(input: &Value) -> Result<Value> {
    let value = ability_number(input, "value");
    let result = if value.fract() == 0. {
        input["ranges"].as_array().map(|ranges| {
            let mut rarity = 4;
            for i in (0..ranges.len()).rev() {
                if value >= ability_number(&ranges[i], "min") {
                    rarity = 4 - i;
                    break;
                }
            }
            rarity
        })
    } else {
        None
    };
    Ok(json!({"value":result}))
}

pub(super) fn legacy_scores(input: &Value) -> Result<Value> {
    let mut out = input["values"].clone();
    for slot in ["engine", "handle", "wheel", "booster"] {
        let part = &input["build"][slot];
        if part["family"] != "legacy" {
            continue;
        }
        for (field, spec_field) in input["fields"]
            .as_object()
            .ok_or("missing score field mappings")?
        {
            let Some(base) = out[field].as_f64() else {
                continue;
            };
            let Some(delta) = part["legacySpec"]
                [spec_field.as_str().ok_or("invalid field mapping")?]
            .as_f64()
            .filter(|n| n.is_finite()) else {
                continue;
            };
            set(&mut out, field, rounded(base + delta))?
        }
    }
    Ok(out)
}

pub(super) fn combine_scores(input: &Value) -> Result<Value> {
    let mut out = input["values"].clone();
    for field in SCORE_FIELDS {
        let matches = input["parts"]
            .as_array()
            .ok_or("missing part scores")?
            .iter()
            .filter(|p| p["field"] == field)
            .collect::<Vec<_>>();
        if matches.len() > 1
            || matches
                .iter()
                .any(|p| input["partFields"][p["category"].to_string()].as_str() != Some(field))
        {
            return Err("duplicate/mismatched part score slot".into());
        }
        let base = numeric(&out, field)?;
        let part = matches
            .first()
            .map(|p| numeric(p, "score"))
            .transpose()?
            .unwrap_or(0.);
        let bonus = if field == "SteerConstraint" {
            0.
        } else {
            input["skills"][field].as_f64().unwrap_or(0.)
        };
        if [base, part, bonus]
            .iter()
            .any(|n| !bounded(*n, -9_007_199_254_740_991., 9_007_199_254_740_991.))
        {
            return Err("invalid score integer".into());
        }
        out[field] = score_u16(base + part + bonus)?.into()
    }
    Ok(out)
}

pub(super) fn skill_scores(input: &Value) -> Result<Value> {
    let mut out =
        json!({"TransAccelFactor":0,"DriftEscapeForce":0,"NormalBoosterTime":0,"DriftMaxGauge":0});
    let p = &input["progression"];
    if p.is_null() {
        return Ok(out);
    }
    validate_progression(p)?;
    for s in p["skills"].as_array().ok_or("missing skills")? {
        if s["points"] == 0 {
            continue;
        }
        let values = &input["table"][s["id"].to_string()]
            [s["points"].as_u64().ok_or("invalid skill level")? as usize];
        for field in [
            "TransAccelFactor",
            "DriftEscapeForce",
            "NormalBoosterTime",
            "DriftMaxGauge",
        ] {
            let value = numeric(&out, field)? + numeric(values, field)?;
            set(&mut out, field, value)?
        }
    }
    Ok(out)
}

pub(super) fn factory_scores(input: &Value) -> Result<Value> {
    let mut out = input["values"].clone();
    let factory = &input["factory"];
    if factory.is_null() || (factory["active"] != true && input["force"] != true) {
        return Ok(out);
    }
    let mut additions = json!({"TransAccelFactor":0,"DriftEscapeForce":0,"SteerConstraint":0,"NormalBoosterTime":0,"DriftMaxGauge":0});
    for id in factory["abilities"]
        .as_array()
        .ok_or("invalid factory scores")?
    {
        if *id == 0 {
            continue;
        }
        let values = &input["table"][id.to_string()];
        for field in SCORE_FIELDS {
            let value = rounded(numeric(&additions, field)? + numeric(values, field)?);
            set(&mut additions, field, value)?
        }
    }
    for field in SCORE_FIELDS {
        if let Some(base) = out[field].as_f64() {
            set(&mut out, field, rounded(base + numeric(&additions, field)?))?
        }
    }
    Ok(out)
}

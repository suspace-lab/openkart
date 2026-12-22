//! Parameter-driven vehicle presentation and collision footprint arithmetic.
use crate::{is_unicode_space, parse_decimal_number, rounded, ResourceFloat, Result};
use serde_json::{json, Value};

fn attr<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["name"] == key))
        .and_then(|a| a["value"].as_str())
}
fn decimal(text: &str) -> bool {
    let bytes = text.trim_matches(is_unicode_space).as_bytes();
    let mut at = 0;
    if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        at += 1
    }
    let start = at;
    while bytes.get(at).is_some_and(u8::is_ascii_digit) {
        at += 1
    }
    let mut digits = at - start;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1
        }
        digits += at - start
    }
    if digits == 0 {
        return false;
    }
    if matches!(bytes.get(at), Some(b'e') | Some(b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+') | Some(b'-')) {
            at += 1
        }
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1
        }
        if at == start {
            return false;
        }
    }
    at == bytes.len()
}
fn number(node: &Value, key: &str, fallback: f64) -> f64 {
    attr(node, key)
        .filter(|s| decimal(s))
        .and_then(parse_decimal_number)
        .filter(|n| n.is_finite())
        .unwrap_or(fallback)
}
fn boolean(node: &Value, key: &str, fallback: bool) -> bool {
    match attr(node, key) {
        Some("true" | "1") => true,
        Some("false" | "0") => false,
        _ => fallback,
    }
}
fn text(node: &Value, key: &str, fallback: &str) -> Value {
    Value::from(attr(node, key).unwrap_or(fallback))
}
fn optional(node: &Value, key: &str) -> Value {
    attr(node, key).map(Value::from).unwrap_or(Value::Null)
}
fn float(node: &Value, key: &str, fallback: f64) -> Value {
    Value::from(ResourceFloat(
        (number(node, key, fallback) as f32).to_bits(),
    ))
}

pub fn presentation(parameters: &Value) -> Result<Value> {
    let body = &parameters["body"];
    let trail = &parameters["shortTrail"];
    let team = &parameters["tailLampTeam"];
    let default = attr(body, "BoosterType").unwrap_or("default");
    let mut attachments = Vec::new();
    for (key, fallback) in [
        ("Port0", "port0"),
        ("Port1", "port1"),
        ("FirePort0", "fire0"),
        ("FirePort1", "fire1"),
        ("FirePort2", "fire2"),
        ("FirePort3", "fire3"),
        ("FirePort4", "fire4"),
        ("FirePort5", "fire5"),
        ("ExtWheel0", "extwheel0"),
        ("ExtWheel1", "extwheel1"),
        ("ExtSteer0", "extsteer0"),
        ("ExtSteer1", "extsteer1"),
        ("Lamp0", "lamp0"),
        ("Lamp1", "lamp1"),
        ("Lamp2", "lamp2"),
        ("Lamp3", "lamp3"),
        ("BalloonPort", "balloon"),
    ] {
        attachments.push(
            attr(body, key)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback)
                .to_string(),
        )
    }
    let mut slots = Vec::new();
    for i in 0..17 {
        if let Some(port) = attr(trail, &format!("trailPort{i}")) {
            for (slot, name) in attachments.iter().enumerate() {
                if name == port {
                    slots.push(slot)
                }
            }
        }
    }
    let mut out = json!({"attachments":attachments,"boosterTypes":(0..8).map(|i|attr(body,&format!("BoosterType{i}")).unwrap_or(default).to_owned()).collect::<Vec<_>>(),"shortTrailAttachmentSlots":slots});
    for (field, key, fallback) in [
        ("engineSound", "EngineSound", ""),
        ("addModelFolder", "addModelFolder", ""),
        ("boosterWaveType", "BoosterWaveType", ""),
        ("driftBoostEffectType", "driftBoostEffectType", ""),
        ("dualBoosterWaveType", "dualBoosterWaveType", ""),
        ("exceedWaveType", "ExceedWaveType", ""),
        ("lampFlareType", "LampFlareType", "default"),
        ("tachometerType", "TachometerType", ""),
        ("tachometerName", "TachometerName", ""),
        ("itemSlotName", "itemSlotName", ""),
        ("boostGaugeName", "boostGaugeName", ""),
    ] {
        out[field] = text(body, key, fallback)
    }
    // These flags are parsed for presentation audits.
    for (field, key, fallback) in [
        ("boosterBlur", "BoosterBlur", false),
        ("waveEffect", "WaveEffect", false),
        ("partsCoatingLock", "PartsCoatingLock", false),
        ("wheelFixed", "WheelFixed", false),
        ("ignoreWheelSteer", "ignoreWheelSteer", false),
        ("reverse", "Reverse", false),
        ("driftGaugeReset", "DriftGaugeReset", true),
        ("isTransformAutoCharge", "isTransformAutoCharge", true),
        ("isWheelOutline", "isWheelOutline", false),
    ] {
        out[field] = boolean(body, key, fallback).into()
    }
    for (field, key, fallback) in [
        ("extWheelSpeed", "ExtWheelSpeed", 0.),
        ("wheelPosition", "WheelPosition", 0.8),
        ("tailLampSize", "TailLampSize", 0.),
        ("onCharacterSize", "OnCharacterSize", 1.),
        ("autoChargeLowSpeed", "autoChargeLowSpeed", 999999.),
    ] {
        out[field] = float(body, key, fallback)
    }
    for (field, key) in [
        ("defaultExceedType", "defaultExceedType"),
        ("extWheelType", "ExtWheelType"),
        ("transformTime", "TransformTime"),
    ] {
        let n = number(body, key, 0.);
        if n.fract() != 0. {
            return Err(format!(
                "Vehicle presentation {key} non-integer conversion is unverified"
            ));
        }
        out[field] = n.into()
    }
    // The classic environment mapping is consumed by the P872 actor.
    let env = attr(body, "EnvMap").unwrap_or("false");
    out["envMapSource"] = env.into();
    out["envMap"] = match env {
        "prism" => -1,
        "true" | "1" => 1,
        _ => 0,
    }
    .into();
    for (field, key) in [
        ("boostBlurColorSource", "BoostBlurColor"),
        ("tailLampColorSource", "TailLampColor"),
        ("secondColorSource", "secondColor"),
        ("secondHighColorSource", "secondHighColor"),
    ] {
        out[field] = optional(body, key)
    }
    let tail = rounded(number(body, "TailLampSize", 0.));
    out["teamTailLampSize"] = float(team, "TailLampSize", tail);
    out["teamTailLampColorSource"] = attr(team, "TailLampColor")
        .or_else(|| attr(body, "TailLampColor"))
        .map(Value::from)
        .unwrap_or(Value::Null);
    out["shortTrailTailLampSize"] = float(trail, "TailLampSize", 0.);
    out["shortTrailTailLampColorSource"] = optional(trail, "TailLampColor");
    Ok(out)
}

// In customVehiclePresentation the body names slots in the second kart's
// boosterTypes. The dual booster also needs slot 7 even without an alias.
const DUAL_SLOT: usize = 7;
const CUSTOM_BOOSTER_ALIASES: [(&str, usize); 2] = [("default", 0), ("cotton6", DUAL_SLOT)];

pub fn custom(input: &Value) -> Result<Value> {
    let mut out = input["body"].clone();
    let first = &input["first"];
    let second = &input["second"];
    let boosters = second["boosterTypes"]
        .as_array()
        .filter(|types| types.len() > DUAL_SLOT)
        .ok_or("Invalid second custom booster types")?;
    out["customTransformOnDual"] = true.into();
    out["customDualBooster"] =
        json!({"type":boosters[DUAL_SLOT],"attachments":["mod1a1","mod1a2","mod2a","mod2b"]});
    out["transformTime"] = 100.into();
    let a = first["autoChargeLowSpeed"]
        .as_f64()
        .ok_or("Invalid custom speed")?;
    let b = second["autoChargeLowSpeed"]
        .as_f64()
        .ok_or("Invalid custom speed")?;
    out["autoChargeLowSpeed"] = rounded((a + b) / 2.).into();
    out["isTransformAutoCharge"] = false.into();
    for field in [
        "engineSound",
        "defaultExceedType",
        "tachometerType",
        "tachometerName",
        "boosterWaveType",
        "driftBoostEffectType",
        "dualBoosterWaveType",
        "exceedWaveType",
    ] {
        out[field] = second[field].clone()
    }
    out["boosterTypes"] = Value::Array(
        out["boosterTypes"]
            .as_array()
            .ok_or("Invalid custom booster types")?
            .iter()
            .map(|value| {
                CUSTOM_BOOSTER_ALIASES
                    .iter()
                    .find(|(alias, _)| value == *alias)
                    .map_or(value, |&(_, index)| &boosters[index])
                    .clone()
            })
            .collect(),
    );
    Ok(out)
}

pub fn vehicle_footprint(values: &[f64]) -> Result<Vec<f64>> {
    if values.len() != 6 {
        return Err("Vehicle footprint input layout".into());
    }
    let half_x = rounded(0.5 * rounded(values[2] - values[0]));
    let half_y = rounded(0.5 * rounded(values[3] - values[1]));
    let x = rounded(values[4]);
    let y = rounded(values[5]);
    let x = if x == 0. { half_x } else { x };
    let raw_x = if x.is_nan() { x } else { x.min(rounded(0.98)) };
    Ok(vec![raw_x, if y == 0. { half_y } else { y }])
}
// Vehicle presentation reads decimal-only authored values, refuses non-integer
// fields where required, keeps attachment order and duplicates, and rounds each
// assignment to f32. Generic number parsing or default merging can alter the
// presented parameters.

#[cfg(test)]
mod hud_field_tests {
    use super::*;
    #[test]
    fn boost_and_item_slot_names_are_independent_authored_fields() {
        for (boost, slot) in [("ht", ""), ("", "ht"), ("ht", "ht"), ("", "")] {
            let source = json!({"body":{"attributes":[{"name":"boostGaugeName","value":boost},{"name":"itemSlotName","value":slot}]}});
            let value = presentation(&source).unwrap();
            assert_eq!(value["boostGaugeName"], boost);
            assert_eq!(value["itemSlotName"], slot);
        }
        assert_eq!(
            presentation(&json!({"body":{"attributes":[]}})).unwrap()["boostGaugeName"],
            ""
        );
    }
}

#[test]
fn custom_boosters_require_the_dual_slot_and_exact_aliases() {
    let mut input = json!({
        "body":{"boosterTypes":["cotton6","default","cotton6R","Cotton6"]},
        "first":{"autoChargeLowSpeed":1},
        "second":{"autoChargeLowSpeed":3,"boosterTypes":["a",1,2,3,4,5,6,"h"]}
    });
    let out = custom(&input).unwrap();
    assert_eq!(out["customDualBooster"]["type"], "h");
    assert_eq!(
        out["boosterTypes"],
        json!(["h", "a", "cotton6R", "Cotton6"])
    );
    input["body"]["boosterTypes"] = json!([]);
    for invalid in [
        json!([0, 1, 2, 3, 4, 5, 6]),
        json!([]),
        json!(null),
        json!("cotton6"),
    ] {
        input["second"]["boosterTypes"] = invalid;
        assert!(custom(&input).is_err());
    }
}

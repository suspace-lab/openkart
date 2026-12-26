use crate::{is_unicode_space, parse_decimal_number, rounded, Result};
use serde_json::{json, Map, Value};

pub fn start_acceleration(factor: f64, accel: f64) -> f64 {
    if factor == 0. {
        return accel;
    }
    let offset = if factor == 1.65 {
        -158.679
    } else if factor == 1.7 {
        -171.212
    } else if factor == 1.8 {
        -191.644
    } else if factor == 1.85 {
        -204.276
    } else if factor == 1.9 {
        -211.547
    } else if factor == 2.1 {
        -240.324
    } else {
        -58.8 * factor * factor
    };
    rounded(accel * factor + offset)
}

pub fn body_spec(
    attributes: &Value,
    fields: &Value,
    speed_only: bool,
    shared_start_time: bool,
) -> Result<Value> {
    assemble_body_spec(attributes, fields, speed_only, shared_start_time, None)
}

/// Launcher composes its authored f32 body and channel values separately.
/// A missing BodyParam uses the KartSpec constructor, while missing attributes
/// in a present BodyParam use the per-attribute defaults.
pub(crate) fn launcher_body_spec(
    attributes: &Value,
    fields: &Value,
    speed_only: bool,
    body_missing: bool,
) -> Result<Value> {
    assemble_body_spec(attributes, fields, speed_only, false, Some(body_missing))
}

fn assemble_body_spec(
    attributes: &Value,
    fields: &Value,
    speed_only: bool,
    shared_start_time: bool,
    launcher: Option<bool>,
) -> Result<Value> {
    let attrs = attributes
        .as_array()
        .ok_or("invalid BodyParam attributes")?;
    let attr = |name: &str| {
        attrs
            .iter()
            .find(|a| {
                a["name"]
                    .as_str()
                    .is_some_and(|key| key.eq_ignore_ascii_case(name))
            })
            .and_then(|a| a["value"].as_str())
    };
    let constructor = launcher == Some(true);
    let default = |name: &str, regular| {
        if constructor {
            launcher_constructor_default(name).unwrap_or(regular)
        } else {
            regular
        }
    };
    let add = |base, body| {
        if launcher.is_some() {
            rounded(rounded(base) + rounded(body))
        } else {
            rounded(base + body)
        }
    };
    let number = |name: &str, fallback: f64| -> Result<f64> {
        let fallback = default(name, fallback);
        let Some(text) = attr(name) else {
            return Ok(fallback);
        };
        if text.trim_matches(is_unicode_space).is_empty() {
            return Ok(fallback);
        }
        let n = parse_decimal_number(text)
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("BodyParam {name} is not finite"))?;
        Ok(n)
    };
    let boolean = |name: &str, fallback: f64| match attr(name)
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("true") => 1.,
        Some("false") => 0.,
        _ => default(name, fallback),
    };
    let boolean_or_number = |name: &str, fallback: f64| -> Result<f64> {
        let fallback = default(name, fallback);
        let Some(value) = attr(name) else {
            return Ok(fallback);
        };
        let value = value.trim_matches(is_unicode_space);
        if value.is_empty() {
            return Ok(fallback);
        }
        match value.to_ascii_lowercase().as_str() {
            "true" => Ok(1.),
            "false" => Ok(0.),
            _ => parse_decimal_number(value)
                .filter(|number| number.is_finite())
                .ok_or_else(|| format!("BodyParam {name} is not finite")),
        }
    };
    // These three additive fields have no verified consumer in the solo launcher.
    let field = |name: &str| {
        fields[name]
            .as_f64()
            .ok_or_else(|| format!("missing speed baseline {name}"))
    };
    let mut out = Map::new();
    // Evaluate authored numbers in f64 and round each assignment to f32 at its
    // authored step so driving specifications stay stable across platforms.
    for (name, fallback) in [
        ("draftMulAccelFactor", 1.),
        ("driftBoostMulAccelFactor", 1.),
        ("chargeBoostBySpeed", 0.),
        ("antiCollideBalance", 1.),
        ("dualMulAccelFactor", 1.1),
        ("dualTransLowSpeed", 100.),
        ("chargeInstAccelGaugeByBoost", 0.02),
        ("chargeInstAccelGaugeByGrip", 0.02),
        ("chargeInstAccelGaugeByWall", 0.2),
        ("instAccelFactor", 1.25),
        ("instAccelGaugeMinVelBound", 200.),
        ("instAccelGaugeMinVelLoss", 50.),
        ("wallCollGaugeMaxVelLoss", 200.),
        ("wallCollGaugeMinVelBound", 200.),
        ("wallCollGaugeMinVelLoss", 50.),
        ("chargeInstAccelGaugeByWallAdded", 0.),
        ("chargeInstAccelGaugeByBoostAdded", 0.),
        ("chargeBoostBySpeedAdded", 0.),
        ("driftGaugeFactor", 0.),
        ("chargeAntiCollideBalance", 1.),
    ] {
        // The authored BodyParam spells the first letter of this field in
        // uppercase, while the checked-in stock tables use the normalized
        // lower-case JSON key. Accept both forms and prefer the authored name.
        let value =
            if name == "driftGaguePreservePercent" && attr("DriftGaguePreservePercent").is_some() {
                number("DriftGaguePreservePercent", fallback)?
            } else {
                number(name, fallback)?
            };
        out.insert(name.into(), rounded(value).into());
    }
    // Keep an absent override distinct from an authored 1.5. The normal
    // multiplier still has to be composed with the selected channel.
    if attr("BoostAccelFactorOnlyItem")
        .is_some_and(|v| !v.trim_matches(is_unicode_space).is_empty())
    {
        out.insert(
            "boostAccelFactorOnlyItem".into(),
            rounded(number("BoostAccelFactorOnlyItem", 0.)?).into(),
        );
    }
    out.insert(
        "driftGaguePreservePercent".into(),
        rounded(number("DriftGaguePreservePercent", 0.)?).into(),
    );
    for (name, fallback) in [
        ("draftTick", 0.),
        ("driftBoostTick", 0.),
        ("speedSlotCapacity", 2.),
        ("itemSlotCapacity", 2.),
        ("specialSlotCapacity", 1.),
        ("dualBoosterTickMin", 40.),
        ("dualBoosterTickMax", 60.),
        ("defaultExceedType", 0.),
        ("defaultEngineType", 0.),
        ("defaultHandleType", 0.),
        ("defaultWheelType", 0.),
        ("defaultBoosterType", 0.),
    ] {
        let input = match name {
            "speedSlotCapacity" => "SpeedSlotCapacity",
            "itemSlotCapacity" => "ItemSlotCapacity",
            "specialSlotCapacity" => "SpecialSlotCapacity",
            _ => name,
        };
        out.insert(name.into(), number(input, fallback)?.into());
    }
    // BikeRearWheel is a numeric effect selector; older source data may spell
    // its 0/1 states as booleans, so preserve those aliases too.
    out.insert(
        "effectSetupSelectorByte".into(),
        boolean_or_number("BikeRearWheel", 1.)?.into(),
    );
    for (name, input, fallback) in [
        ("useTransformBooster", "UseTransformBooster", 0.),
        ("motorcycleType", "motorcycleType", 0.),
        ("useExtendedAfterBooster", "UseExtendedAfterBooster", 0.),
        ("dualBoosterSetAuto", "dualBoosterSetAuto", 0.),
        (
            "useExtendedAfterBoosterMore",
            "useExtendedAfterBoosterMore",
            0.,
        ),
    ] {
        out.insert(name.into(), boolean(input, fallback).into());
    }
    for (name, input) in [
        ("mass", "Mass"),
        ("airFriction", "AirFriction"),
        ("dragFactor", "DragFactor"),
        ("forwardAccel", "ForwardAccelForce"),
        ("backwardAccel", "BackwardAccelForce"),
        ("gripBrake", "GripBrakeForce"),
        ("slipBrake", "SlipBrakeForce"),
        ("maxSteerDeg", "MaxSteerAngle"),
        ("steerConstraint", "SteerConstraint"),
        ("frontGripFactor", "FrontGripFactor"),
        ("rearGripFactor", "RearGripFactor"),
        ("driftTrigFactor", "DriftTriggerFactor"),
        ("driftTrigTime", "DriftTriggerTime"),
        ("driftSlipFactor", "DriftSlipFactor"),
        ("driftEscapeForce", "DriftEscapeForce"),
        ("cornerDrawFactor", "CornerDrawFactor"),
    ] {
        out.insert(name.into(), add(field(name)?, number(input, 0.)?).into());
    }
    for (name, input, base, fallback) in [
        ("driftLeanFactor", "DriftLeanFactor", 0., 0.07),
        (
            "steerLeanFactor",
            "SteerLeanFactor",
            field("steerLeanFactor")?,
            0.01,
        ),
        (
            "transAccelFactor",
            "TransAccelFactor",
            field("transAccelFactor")?,
            1.5,
        ),
        (
            "boostAccelFactor",
            "BoostAccelFactor",
            field("boostAccelFactor")?,
            1.5,
        ),
    ] {
        let body = if !constructor && matches!(name, "driftLeanFactor" | "steerLeanFactor") {
            fallback + number(input, 0.)?
        } else {
            number(input, fallback)?
        };
        out.insert(name.into(), add(base, body).into());
    }
    out.insert(
        "driftMaxGauge".into(),
        add(
            field("driftMaxGauge")?,
            if speed_only {
                0.
            } else {
                number("DriftMaxGauge", 0.)?
            },
        )
        .into(),
    );
    for (name, input, base) in [
        ("normalBoosterTime", "NormalBoosterTime", 3000.),
        ("teamBoosterTime", "TeamBoosterTime", 4500.),
    ] {
        let time = if field(name)? == 2_000_000. {
            2_000_000.
        } else if constructor {
            default(input, base)
        } else {
            base + number(input, 0.)?
        };
        out.insert(name.into(), rounded(time).into());
    }
    // When enabled, the speed start-time fallback inherits the shared duration.
    let start_time_speed_default = if shared_start_time {
        number("StartBoosterTime", 1000.)?
    } else {
        1000.
    };
    for (name, input, fallback) in [
        ("itemBoosterTime", "ItemBoosterTime", 3000.),
        ("animalBoosterTime", "AnimalBoosterTime", 4000.),
        ("superBoosterTime", "SuperBoosterTime", 3500.),
        ("startBoosterTimeItem", "StartBoosterTimeItem", 1000.),
        (
            "startBoosterTimeSpeed",
            "StartBoosterTimeSpeed",
            start_time_speed_default,
        ),
        ("chargerSystemUseTime", "chargerSystemUseTime", 0.),
    ] {
        out.insert(name.into(), rounded(number(input, fallback)?).into());
    }
    let forward = out["forwardAccel"].as_f64().unwrap();
    let factors = read_start_factors(|name| number(name, 0.))?;
    out.insert(
        "startForwardAccelItem".into(),
        start_acceleration(factors[0], forward).into(),
    );
    out.insert(
        "startForwardAccelSpeed".into(),
        start_acceleration(factors[1], forward).into(),
    );
    out.insert(
        "partsLocks".into(),
        json!([
            "PartsEngineLock",
            "PartsWheelLock",
            "PartsSteeringLock",
            "PartsBoosterLock",
            "PartsCoatingLock",
            "PartsTailLampLock"
        ]
        .map(|name| boolean(name, 0.))),
    );
    for name in [
        "instAccelGaugeCooldownTime",
        "wallCollGaugeCooldownTime",
        "instAccelGaugeLength",
    ] {
        // BodyParam stores seconds and the Launcher constructor stores milliseconds.
        let scale = if constructor { 1. } else { 1000. };
        out.insert(name.into(), rounded(number(name, 0.)? * scale).into());
    }
    let minimum = if constructor {
        default("instAccelGaugeMinUsable", 0.)
    } else {
        let length = number("instAccelGaugeLength", 0.)?;
        // The Launcher uses the unscaled length as the fallback value.
        if launcher.is_some()
            && attr("instAccelGaugeMinUsable").is_none_or(|text| text.trim().is_empty())
        {
            length
        } else {
            number("instAccelGaugeMinUsable", 0.)? * length * 1000.
        }
    };
    out.insert("instAccelGaugeMinUsable".into(), rounded(minimum).into());
    out.insert(
        "chargerSystemBoosterUseCount".into(),
        number("chargerSystemboosterUseCount", 0.)?.into(),
    );
    out.insert(
        "vehicleFunctionChargerBranchValue".into(),
        number("chargerSystemboosterUseCount", 0.)?.into(),
    );
    out.insert(
        "vehicleFunctionWallCollisionGaugeValue".into(),
        rounded(number("wallCollGaugeMaxVelLoss", 0.)?).into(),
    );
    for name in [
        "footprintExtent0",
        "footprintExtent1",
        "startItemTableId",
        "startItemId",
        "startItemUid",
    ] {
        out.insert(name.into(), 0.into());
    }
    out.insert(
        "partsBoosterEffectLock".into(),
        boolean("PartsBoosterEffectLock", 0.).into(),
    );
    Ok(Value::Object(out))
}

fn read_start_factors(mut number: impl FnMut(&str) -> Result<f64>) -> Result<[f64; 2]> {
    Ok([
        number("StartForwardAccelFactorItem")?,
        number("StartForwardAccelFactorSpeed")?,
    ])
}

pub fn launcher_start_factors(attributes: &Value) -> Result<[f64; 2]> {
    let attrs = attributes
        .as_array()
        .ok_or("invalid BodyParam attributes")?;
    read_start_factors(|name| {
        let Some(text) = attrs
            .iter()
            .find(|a| {
                a["name"]
                    .as_str()
                    .is_some_and(|key| key.eq_ignore_ascii_case(name))
            })
            .and_then(|attr| attr["value"].as_str())
            .filter(|text| !text.trim_matches(is_unicode_space).is_empty())
        else {
            return Ok(0.);
        };
        parse_decimal_number(text)
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("BodyParam {name} is not finite"))
    })
}

// P3563 Launcher KartSpec::.ctor defaults, before adding the speed row.
fn launcher_constructor_default(name: &str) -> Option<f64> {
    Some(match name {
        "draftTick" => 2000.,
        "driftBoostMulAccelFactor" => 1.4,
        "driftBoostTick" => 500.,
        "chargeBoostBySpeed" => 350.,
        "UseTransformBooster" => 1.,
        "DragFactor" => -0.083,
        "ForwardAccelForce" => 154.,
        "BackwardAccelForce" => 100.,
        "SteerConstraint" => 2.36,
        "DriftEscapeForce" => 1600.,
        "CornerDrawFactor" => 0.074,
        "DriftLeanFactor" => 0.06,
        "DriftMaxGauge" => -440.,
        "NormalBoosterTime" => 2900.,
        "TeamBoosterTime" => 4350.,
        "TransAccelFactor" => 1.854,
        "StartBoosterTimeSpeed" => 1500.,
        "StartForwardAccelFactorSpeed" => 1.7,
        "DriftGaguePreservePercent" => 0.5,
        "antiCollideBalance" => 0.91,
        "draftMulAccelFactor" => 1.1,
        "dualBoosterTickMin" => 20.,
        "dualBoosterTickMax" => 30.,
        "dualMulAccelFactor" => 1.04,
        "PartsEngineLock" | "PartsWheelLock" | "PartsSteeringLock" | "PartsBoosterLock"
        | "PartsCoatingLock" | "PartsTailLampLock" => 1.,
        "chargeInstAccelGaugeByGrip" => 0.06,
        "chargeInstAccelGaugeByWall" => 0.15,
        "instAccelFactor" => 1.11,
        "instAccelGaugeCooldownTime" | "wallCollGaugeCooldownTime" => 3000.,
        "instAccelGaugeLength" => 2500.,
        "instAccelGaugeMinUsable" => 750.,
        "instAccelGaugeMinVelBound" => 0.,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::static_tables::speed_baselines;

    #[test]
    fn wall_gauge_and_rear_wheel_use_authored_body_values() {
        let fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let attrs = json!([
            {"name":"DriftGaguePreservePercent", "value":"0.5"},
            {"name":"BikeRearWheel", "value":"false"},
        ]);
        let spec = body_spec(&attrs, &fields, false, false).unwrap();
        assert_eq!(spec["driftGaguePreservePercent"], 0.5);
        let mapped = crate::parameters::apply(
            "kartMapping",
            &json!({
                "parameters":spec, "engineGrade":8, "resourceVersion":"p3553"
            }),
        )
        .unwrap();
        assert_eq!(mapped["driftGaguePreservePercent"], 0.5);
        assert_eq!(mapped["effectSetupSelectorByte"], 0.);
    }

    #[test]
    fn bike_rear_wheel_numeric_selector_preserves_two_rear_wheels() {
        let fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let spec = body_spec(
            &json!([{"name":"BikeRearWheel", "value":"2"}]),
            &fields,
            false,
            false,
        )
        .unwrap();
        assert_eq!(spec["effectSetupSelectorByte"], 2.);

        let mapped = crate::parameters::apply(
            "kartMapping",
            &json!({
                "parameters":spec, "engineGrade":8, "resourceVersion":"p3553"
            }),
        )
        .unwrap();
        assert_eq!(mapped["effectSetupSelectorByte"], 2.);
    }

    #[test]
    fn p3563_s5_uses_authored_steer_lean_and_separates_body_defaults() {
        let s5 = speed_baselines::require_json("cn", 5).unwrap()["fields"].clone();
        let lean = launcher_body_spec(&json!([]), &s5, false, false).unwrap();
        assert_eq!(lean["steerLeanFactor"], f64::from(0.0115_f32));

        let s7 = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let missing = launcher_body_spec(&json!([]), &s7, false, true).unwrap();
        let present = launcher_body_spec(&json!([]), &s7, false, false).unwrap();
        assert_eq!(missing["forwardAccel"], 2304.);
        assert_eq!(missing["startBoosterTimeSpeed"], 1500.);
        assert_eq!(missing["startForwardAccelSpeed"], f64::from(3745.588_f32));
        assert_eq!(missing["instAccelGaugeMinUsable"], 750.);
        assert_eq!(present["forwardAccel"], 2150.);
        assert_eq!(present["startBoosterTimeSpeed"], 1000.);
        let partial = launcher_body_spec(
            &json!([{"name":"instAccelGaugeLength","value":"2.5"}]),
            &s7,
            false,
            false,
        )
        .unwrap();
        assert_eq!(partial["instAccelGaugeMinUsable"], 2.5);
    }

    #[test]
    fn authored_attribute_aliases_and_baseline_fields_reach_the_spec() {
        let attributes = json!({
            "attributes": [
                {"name": "DriftGaguePreservePercent", "value": "0.5"},
                {"name": "driftGaguePreservePercent", "value": "0.25"},
                {"name": "SteerLeanFactor", "value": "0.002"}
            ]
        });
        let baseline = json!({
            "mass": 100.0,
            "airFriction": 3.0,
            "dragFactor": 0.75,
            "backwardAccel": 1725.0,
            "gripBrake": 2070.0,
            "slipBrake": 1415.0,
            "maxSteerDeg": 10.0,
            "steerConstraint": 22.25,
            "frontGripFactor": 5.0,
            "rearGripFactor": 5.0,
            "driftTrigFactor": 0.2,
            "driftTrigTime": 0.2,
            "driftSlipFactor": 0.2,
            "driftEscapeForce": 2600.0,
            "cornerDrawFactor": 0.18,
            "forwardAccel": 2150.0,
            "transAccelFactor": 1.5,
            "boostAccelFactor": 1.5,
            "driftLeanFactor": 0.07,
            "driftMaxGauge": 4300.0,
            "normalBoosterTime": 3000.0,
            "teamBoosterTime": 4500.0,
            "steerLeanFactor": 0.0015
        });
        let result = body_spec(&attributes["attributes"], &baseline, false, false).unwrap();
        assert_eq!(result["driftGaguePreservePercent"], json!(0.5));
        assert_eq!(result["steerLeanFactor"], json!(f64::from(0.0135_f32)));
    }
}

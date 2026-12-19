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
    let attrs = attributes
        .as_array()
        .ok_or("invalid BodyParam attributes")?;
    let attr = |name: &str| {
        attrs
            .iter()
            .find(|a| a["name"] == name)
            .and_then(|a| a["value"].as_str())
    };
    let number = |name: &str, fallback: f64| -> Result<f64> {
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
    let boolean = |name: &str, fallback: f64| match attr(name) {
        Some("true") => 1.,
        Some("false") => 0.,
        _ => fallback,
    };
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
        ("driftGaguePreservePercent", 0.),
        ("boostAccelFactorOnlyItem", 1.5),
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
    for (name, input, fallback) in [
        ("useTransformBooster", "UseTransformBooster", 0.),
        ("motorcycleType", "motorcycleType", 0.),
        ("effectSetupSelectorByte", "BikeRearWheel", 1.),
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
        out.insert(
            name.into(),
            rounded(field(name)? + number(input, 0.)?).into(),
        );
    }
    for (name, input, base) in [
        ("driftLeanFactor", "DriftLeanFactor", 0.07),
        (
            "steerLeanFactor",
            "SteerLeanFactor",
            field("steerLeanFactor")?,
        ),
        (
            "transAccelFactor",
            "TransAccelFactor",
            field("transAccelFactor")?,
        ),
        (
            "boostAccelFactor",
            "BoostAccelFactor",
            field("boostAccelFactor")?,
        ),
    ] {
        out.insert(
            name.into(),
            rounded(
                base + number(
                    input,
                    if name == "transAccelFactor" || name == "boostAccelFactor" {
                        1.5
                    } else {
                        0.
                    },
                )?,
            )
            .into(),
        );
    }
    out.insert(
        "driftMaxGauge".into(),
        rounded(
            field("driftMaxGauge")?
                + if speed_only {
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
        out.insert(
            name.into(),
            rounded(if field(name)? == 2_000_000. {
                2_000_000.
            } else {
                base + number(input, 0.)?
            })
            .into(),
        );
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
    out.insert(
        "startForwardAccelItem".into(),
        start_acceleration(number("StartForwardAccelFactorItem", 0.)?, forward).into(),
    );
    out.insert(
        "startForwardAccelSpeed".into(),
        start_acceleration(number("StartForwardAccelFactorSpeed", 0.)?, forward).into(),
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
    for name in ["instAccelGaugeCooldownTime", "wallCollGaugeCooldownTime"] {
        out.insert(name.into(), (number(name, 0.)? * 1000.).into());
    }
    out.insert(
        "instAccelGaugeLength".into(),
        rounded(number("instAccelGaugeLength", 0.)? * 1000.).into(),
    );
    out.insert(
        "instAccelGaugeMinUsable".into(),
        rounded(
            number("instAccelGaugeMinUsable", 0.)? * number("instAccelGaugeLength", 0.)? * 1000.,
        )
        .into(),
    );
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
        "partsBoosterEffectLock",
    ] {
        out.insert(name.into(), 0.into());
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(result["steerLeanFactor"], json!(f64::from(0.0035_f32)));
    }
}

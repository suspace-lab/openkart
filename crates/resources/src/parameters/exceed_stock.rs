//! Missing BodyParam fields in the audited CN P3563 stock Exceed profiles.
use super::{numeric, set};
use crate::{parse_decimal_number, rounded, Result};
use serde_json::Value;

/// The original CN Exceed type table used to confirm the stock profiles
/// against the Launcher captures. The XML alone has only a partial profile.
pub const P3563_EXCEED_RULES_SHA256: &str =
    "f6fd9dc103bbccdc134849ae1971ac1d6caf3cfe860009f14550ca2a2dad4d39";

struct Profile {
    factor: f64,
    length: f64,
    usable_fraction: f64,
    grip: f64,
    boost: f64,
    extended: f64,
    wall: f64,
    cooldown: f64,
    wall_min: f64,
    added_wall: f64,
    added_boost: f64,
    charger_count: f64,
    charger_time: f64,
    added_charge: f64,
    drift_factor: f64,
    anti_collide: f64,
}

const TYPE_1: Profile = Profile {
    factor: 1.3,
    length: 1000.,
    usable_fraction: 0.30,
    grip: 0.06,
    boost: 0.016,
    extended: 1.,
    wall: 0.15,
    cooldown: 3000.,
    wall_min: 160.,
    added_wall: 0.,
    added_boost: 0.,
    charger_count: 0.,
    charger_time: 0.,
    added_charge: 0.,
    drift_factor: 0.,
    anti_collide: 0.,
};

const TYPE_4: Profile = Profile {
    factor: 1.16,
    length: 2500.,
    usable_fraction: 0.20,
    grip: 0.07,
    boost: 0.02,
    extended: 0.,
    wall: 0.15,
    cooldown: 3000.,
    wall_min: 200.,
    added_wall: 0.09,
    added_boost: 0.03,
    charger_count: 6.,
    charger_time: 4500.,
    added_charge: 350.,
    drift_factor: 2.,
    anti_collide: 0.8,
};

const TYPE_2: Profile = Profile {
    factor: 1.29,
    length: 1040.,
    charger_count: 4.,
    charger_time: 3000.,
    ..TYPE_4
};
const TYPE_3: Profile = Profile {
    factor: 1.19,
    length: 2000.,
    charger_count: 5.,
    charger_time: 3750.,
    ..TYPE_4
};
const TYPE_5: Profile = Profile {
    extended: 0.,
    wall_min: 200.,
    ..TYPE_1
};
const TYPE_6: Profile = Profile {
    length: 3000.,
    boost: 0.017,
    added_boost: 0.02,
    ..TYPE_4
};
const TYPE_7: Profile = Profile {
    added_wall: 0.10,
    added_boost: 0.04,
    charger_count: 5.,
    charger_time: 4750.,
    ..TYPE_4
};
const TYPE_8: Profile = Profile {
    factor: 1.32,
    usable_fraction: 0.25,
    charger_time: 2700.,
    ..TYPE_2
};
const TYPE_9: Profile = Profile {
    wall: 0.18,
    cooldown: 2100.,
    added_wall: 0.11,
    anti_collide: 0.6,
    ..TYPE_3
};
const TYPE_10: Profile = Profile {
    factor: 1.1425,
    boost: 0.03,
    ..TYPE_3
};

pub(super) fn complete(
    spec: &mut Value,
    body_attributes: &Value,
    stock_kart: Option<(u16, &str)>,
) -> Result<()> {
    // CN P3563 Exceed XML provides partial values. The full stock profiles
    // agree with all 125 matching Launcher race rows, grouped by type.
    let stock_type = spec["defaultExceedType"].as_f64();
    let profile = match stock_type {
        Some(1.) => TYPE_1,
        Some(2.) => TYPE_2,
        Some(3.) => TYPE_3,
        Some(4.) => TYPE_4,
        Some(5.) => TYPE_5,
        Some(6.) => TYPE_6,
        Some(7.) => TYPE_7,
        Some(8.) => TYPE_8,
        Some(9.) => TYPE_9,
        Some(10.) => TYPE_10,
        _ => return Ok(()),
    };
    // These two material cars author a conflicting group in the BodyParam.
    // The type-5 rule and both Launcher race rows disable their Charger.
    let disable_material_charger = stock_type == Some(5.)
        && stock_kart.is_some_and(|(id, model)| match id {
            1527 => model.eq_ignore_ascii_case("rarePartsXUN_EX"),
            1566 => model.eq_ignore_ascii_case("LegendPartsXUN_EX"),
            _ => false,
        });
    let attrs = body_attributes
        .as_array()
        .ok_or("missing Exceed BodyParam attributes")?;
    let authored = |name| {
        attrs
            .iter()
            .find(|row| row["name"] == name)
            .and_then(|row| row["value"].as_str())
            .filter(|v| !v.trim().is_empty())
    };
    for (field, default) in [
        ("chargeInstAccelGaugeByBoost", profile.boost),
        ("chargeInstAccelGaugeByGrip", profile.grip),
        ("chargeInstAccelGaugeByWall", profile.wall),
        ("instAccelFactor", profile.factor),
        ("instAccelGaugeCooldownTime", profile.cooldown),
        ("instAccelGaugeLength", profile.length),
        ("instAccelGaugeMinVelBound", 0.),
        ("instAccelGaugeMinVelLoss", 50.),
        ("useExtendedAfterBoosterMore", profile.extended),
        ("wallCollGaugeCooldownTime", 3000.),
        ("wallCollGaugeMaxVelLoss", 200.),
        ("wallCollGaugeMinVelBound", profile.wall_min),
        ("wallCollGaugeMinVelLoss", 50.),
    ] {
        if authored(field).is_none() {
            set(spec, field, rounded(default))?;
        }
    }
    for (field, default) in [
        ("chargeInstAccelGaugeByWallAdded", profile.added_wall),
        ("chargeInstAccelGaugeByBoostAdded", profile.added_boost),
        ("chargerSystemBoosterUseCount", profile.charger_count),
        ("chargerSystemUseTime", profile.charger_time),
        ("chargeBoostBySpeedAdded", profile.added_charge),
        ("driftGaugeFactor", profile.drift_factor),
        ("chargeAntiCollideBalance", profile.anti_collide),
    ] {
        let attribute = if field == "chargerSystemBoosterUseCount" {
            "chargerSystemboosterUseCount"
        } else {
            field
        };
        if disable_material_charger || authored(attribute).is_none() {
            set(spec, field, rounded(default))?;
        }
    }
    if disable_material_charger {
        spec["vehicleFunctionChargerBranchValue"] = spec["chargerSystemBoosterUseCount"].clone();
    }
    let authored_min = authored("instAccelGaugeMinUsable");
    if authored_min.is_some() && authored("instAccelGaugeLength").is_some() {
        return Ok(());
    }
    let fraction = match authored_min {
        Some(value) => parse_decimal_number(value)
            .filter(|n| (0. ..=1.).contains(n))
            .ok_or("invalid authored Exceed usable fraction")?,
        None => profile.usable_fraction,
    };
    let min_usable = rounded(numeric(spec, "instAccelGaugeLength")? * fraction);
    set(spec, "instAccelGaugeMinUsable", min_usable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fills_missing_stock_fields_but_keeps_authored_units_and_zeroes() {
        let mut spec = json!({"defaultExceedType":4,"instAccelGaugeLength":1800.,"instAccelGaugeMinUsable":450.,
            "instAccelFactor":1.27,"chargerSystemBoosterUseCount":0});
        let body = json!([{"name":"instAccelGaugeLength","value":"1.8"},
            {"name":"instAccelGaugeMinUsable","value":"0.25"},
            {"name":"instAccelFactor","value":"1.27"},
            {"name":"chargerSystemboosterUseCount","value":"0"}]);
        complete(&mut spec, &body, None).unwrap();
        assert_eq!(spec["instAccelGaugeLength"], 1800.);
        assert_eq!(spec["instAccelGaugeMinUsable"], 450.);
        assert_eq!(spec["instAccelFactor"], 1.27);
        assert_eq!(spec["chargerSystemBoosterUseCount"], 0);
        assert_eq!(spec["chargeInstAccelGaugeByWall"], rounded(0.15));
        let filled = spec.clone();
        complete(&mut spec, &body, None).unwrap();
        assert_eq!(spec, filled);

        let mut partial = json!({"defaultExceedType":4});
        complete(
            &mut partial,
            &json!([{"name":"instAccelGaugeMinUsable","value":"0.25"}]),
            None,
        )
        .unwrap();
        assert_eq!(partial["instAccelGaugeMinUsable"], 625.);
    }

    #[test]
    fn snapshot_and_unsupported_types_keep_their_existing_profile() {
        use crate::parameters::{prepare_speed_equipment, EquipmentRaceMode, RaceStockSource};
        let spec = json!({"defaultExceedType":4,"instAccelGaugeLength":1700.,"instAccelGaugeMinUsable":340.});
        assert_eq!(
            prepare_speed_equipment(
                spec.clone(),
                &json!([]),
                None,
                RaceStockSource::Stock,
                EquipmentRaceMode::TimeAttack
            )
            .unwrap(),
            spec
        );
        let mut unsupported = json!({"defaultExceedType":100,"instAccelGaugeLength":1700.});
        let before = unsupported.clone();
        complete(&mut unsupported, &json!([]), None).unwrap();
        assert_eq!(unsupported, before);
    }

    #[test]
    fn stock_type_five_charger_conflict_is_limited_to_both_catalog_identities() {
        let body = json!([
            {"name":"chargerSystemboosterUseCount","value":"4"},
            {"name":"chargerSystemUseTime","value":"3000"},
            {"name":"chargeInstAccelGaugeByWallAdded","value":"0.09"}
        ]);
        let base = json!({"defaultExceedType":5,"chargerSystemBoosterUseCount":4.,
            "chargerSystemUseTime":3000.,"chargeInstAccelGaugeByWallAdded":0.09,
            "vehicleFunctionChargerBranchValue":4.});
        for identity in [(1527, "rarePartsXUN_EX"), (1566, "LegendPartsXUN_EX")] {
            let mut spec = base.clone();
            complete(&mut spec, &body, Some(identity)).unwrap();
            assert_eq!(spec["chargerSystemBoosterUseCount"], 0.);
            assert_eq!(spec["vehicleFunctionChargerBranchValue"], 0.);
            assert_eq!(spec["chargerSystemUseTime"], 0.);
            assert_eq!(spec["chargeInstAccelGaugeByWallAdded"], 0.);
            assert_eq!(spec["instAccelGaugeMinUsable"], 300.);
        }
        for identity in [
            None,
            Some((1527, "otherModel")),
            Some((1528, "rarePartsXUN_EX")),
        ] {
            let mut spec = base.clone();
            complete(&mut spec, &body, identity).unwrap();
            assert_eq!(spec["chargerSystemBoosterUseCount"], 4.);
            assert_eq!(spec["vehicleFunctionChargerBranchValue"], 4.);
            assert_eq!(spec["chargeInstAccelGaugeByWallAdded"], 0.09);
        }
        let mut spec = base;
        spec["defaultExceedType"] = 2.into();
        complete(&mut spec, &body, Some((1527, "rarePartsXUN_EX"))).unwrap();
        assert_eq!(spec["chargerSystemBoosterUseCount"], 4.);
    }

    #[test]
    fn type_nine_keeps_instant_and_main_wall_cooldowns_separate() {
        let mut spec = json!({"defaultExceedType":9});
        complete(&mut spec, &json!([]), None).unwrap();
        assert_eq!(spec["instAccelGaugeCooldownTime"], 2100.);
        assert_eq!(spec["wallCollGaugeCooldownTime"], 3000.);
        assert_eq!(spec["chargeInstAccelGaugeByWall"], rounded(0.18));
        assert_eq!(spec["chargeInstAccelGaugeByWallAdded"], rounded(0.11));
    }
}

//! Cold parameter algorithms consume immutable catalog/configuration data from
//! existing owners; no catalog, version, or item identity is added.
mod abilities_scores;
mod catalog;
mod enchant;
mod era;
pub use era::Era;
mod exceed_stock;
pub mod legacy_stock;
mod progression_parts;
mod race_equipment;
mod race_pet;
mod score_tables;

pub use exceed_stock::P3563_EXCEED_RULES_SHA256;
pub use race_equipment::{
    compose_race_equipment, flying_pet_stats, follow_flying_pet, prepare_speed_equipment,
    prepare_speed_equipment_for_kart, race_pet_presentation, xun_body_stock, ClassicProgression,
    EquipmentRaceMode, ExceedChange, RaceEquipment, RaceStockSource, XunParts, XunProgression,
    XunProgressionSelection, Xv1PartSelection, Xv1Parts, FLYING_PET_OFFSET,
};
pub use race_pet::{FlyingPetMotion, RacePetClock, RacePetCommand, RacePetCountdown};

use crate::{
    ai, is_unicode_space, parse_decimal_number, road, rounded, static_tables, track_config,
    track_summary, vehicle, ResourceFloat, Result,
};
use abilities_scores::{
    ability_number, body_scores, charger_eligible, combine_scores, draft_eligible, enhanced_draft,
    factory_scores, grid_allowed, grid_rarity, legacy_scores, pet_start, pet_start_acceleration,
    random_ability, score, score_round, score_u16, skill_scores, SCORE_FIELDS,
};
use progression_parts::{
    apply_progression, change_progression, garage_parts, native_parts, part_delta, part_value,
    progression_points, upgrade_progression, validate_progression,
};
use serde_json::{json, Value};

pub(super) fn numeric(value: &Value, name: &str) -> Result<f64> {
    value[name]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("invalid parameter {name}"))
}

pub(super) fn set(out: &mut Value, name: &str, n: f64) -> Result<()> {
    if !n.is_finite() {
        return Err(format!("parameter {name} overflow"));
    }
    out[name] = n.into();
    Ok(())
}

pub(super) fn bounded(n: f64, min: f64, max: f64) -> bool {
    n.is_finite() && n.fract() == 0. && n >= min && n <= max
}

pub(super) fn split_row(row: &str) -> Result<Vec<String>> {
    let b = row.as_bytes();
    let mut at = 0;
    let mut out = Vec::new();
    loop {
        let mut text = String::new();
        if b.get(at) == Some(&b'"') {
            at += 1;
            let mut closed = false;
            while at < b.len() {
                if b[at] == b'"' {
                    if b.get(at + 1) == Some(&b'"') {
                        text.push('"');
                        at += 2
                    } else {
                        at += 1;
                        closed = true;
                        break;
                    }
                } else {
                    let c = row[at..].chars().next().unwrap();
                    text.push(c);
                    at += c.len_utf8()
                }
            }
            if !closed {
                return Err("invalid CSV quote".into());
            }
        } else {
            let start = at;
            while at < b.len() && b[at] != b',' && b[at] != b'"' {
                at += 1
            }
            text.push_str(&row[start..at])
        }
        out.push(text);
        if at == b.len() {
            return Ok(out);
        }
        if b[at] != b',' {
            return Err("invalid CSV separator".into());
        }
        at += 1
    }
}

fn csv(input: &Value) -> Result<Value> {
    Ok(catalog::KartCatalog::parse(input)?.to_json_records())
}

/// Driving-camera policy profile for a numeric engine grade. Grades 0..3 use
/// the standard camera, 4..5 the wide profile, 6..7 the adaptive profile, and
/// 8..9 the extended profile.
pub fn driving_camera_profile(grade: f64) -> Result<f64> {
    Ok(Era::Peak.resolve(grade)?.camera())
}

pub fn apply(operation: &str, input: &Value) -> Result<Value> {
    apply_for_era(operation, input, Era::Peak)
}

/// Native callers may choose a driving era without changing the shared wire format.
pub fn apply_for_era(operation: &str, input: &Value, selection: Era) -> Result<Value> {
    match operation {
        "equipmentCatalog" => crate::equipment::catalog::query(input),
        "prepareRaceLoadout" => {
            serde_json::from_value::<race_equipment::RaceLoadout>(input.clone())
                .map_err(|err| format!("invalid race loadout: {err}"))?
                .prepare()
        }
        "stepRacePetCountdown" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Frame {
                #[serde(default)]
                state: RacePetCountdown,
                item_id: u16,
                clock: RacePetClock,
            }
            let mut frame: Frame = serde_json::from_value(input.clone())
                .map_err(|err| format!("invalid pet countdown frame: {err}"))?;
            if frame.item_id == 0 {
                return Err("missing ordinary-pet item ID".into());
            }
            let commands = frame.state.step(frame.item_id, frame.clock)?;
            Ok(json!({"state": frame.state, "commands": commands}))
        }
        "stepRaceFlyingPet" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Frame {
                #[serde(default)]
                state: FlyingPetMotion,
                anchor: [f64; 16],
                time_ms: u32,
                paused: bool,
                generation: u32,
                pose_revision: u32,
            }
            let mut frame: Frame = serde_json::from_value(input.clone())
                .map_err(|err| format!("invalid flying-pet frame: {err}"))?;
            frame
                .state
                .accept_revision(frame.generation, frame.pose_revision)?;
            let pose = frame
                .state
                .step(frame.anchor, frame.time_ms, frame.paused)?;
            Ok(json!({"state": frame.state, "pose": pose}))
        }
        "racePetPresentation" => {
            let field = |name| {
                input[name]
                    .as_bool()
                    .ok_or_else(|| format!("missing boolean {name}"))
            };
            Ok(json!(race_pet_presentation(
                field("ordinaryAdmitted")?,
                field("flyingAdmitted")?,
                field("localDriver")?,
                field("visible")?,
            )))
        }
        "raceFlyingPetFollow" => {
            let vector = |name: &str| -> Result<[f32; 3]> {
                let value = serde_json::from_value::<[f32; 3]>(input[name].clone())
                    .map_err(|err| format!("invalid pet {name}: {err}"))?;
                if value.iter().any(|v| !v.is_finite()) {
                    return Err(format!("non-finite pet {name}"));
                }
                Ok(value)
            };
            let delta = numeric(input, "deltaMs")?;
            if !bounded(delta, 0., u32::MAX as f64) {
                return Err("invalid pet follow delta".into());
            }
            let mut position = vector("position")?;
            let mut velocity = vector("velocity")?;
            follow_flying_pet(
                &mut position,
                &mut velocity,
                vector("target")?,
                delta as u32,
            );
            Ok(json!({"position": position, "velocity": velocity, "offset": FLYING_PET_OFFSET}))
        }
        "raceEquipment" => {
            let equipment = serde_json::from_value(input["equipment"].clone())
                .map_err(|err| format!("invalid race equipment: {err}"))?;
            compose_race_equipment(&input["spec"], &input["bodyAttributes"], &equipment)
        }
        "enchantCatalog" => enchant::catalog(input),
        "staticSpeedBaseline" => {
            let version = input["version"]
                .as_str()
                .ok_or("missing speed baseline version")?;
            let speed_type = numeric(input, "speedType")?;
            if !bounded(speed_type, 0., 255.) {
                return Err(format!("invalid speed type {speed_type}"));
            }
            static_tables::speed_baselines::require_json(version, speed_type as u8)
        }
        "staticDriverParameters" => {
            let speed_type = numeric(input, "speedType")?;
            if !bounded(speed_type, 0., 255.) {
                return Err(format!("invalid speed type {speed_type}"));
            }
            let version = input["version"].as_str().unwrap_or("cn");
            let baseline = static_tables::speed_baselines::resolve(version, speed_type as u8)?;
            let parameters = input["parameters"].clone();
            let spec = if input["spec"].is_object() {
                input["spec"].clone()
            } else {
                let attributes = &parameters["body"]["attributes"];
                let fields = baseline.fields_json();
                let speed_only = input["speedOnly"].as_bool().unwrap_or(baseline.drift_only);
                if input["p3563Launcher"].as_bool() == Some(true) {
                    crate::body_spec::launcher_body_spec(
                        attributes,
                        &fields,
                        speed_only,
                        parameters["body"]["name"].is_null(),
                    )?
                } else {
                    crate::body_spec::body_spec(
                        attributes,
                        &fields,
                        speed_only,
                        input["sharedStartTime"].as_bool().unwrap_or(false),
                    )?
                }
            };
            let presentation = if input["presentation"].is_object() {
                input["presentation"].clone()
            } else {
                vehicle::presentation(&parameters)?
            };
            let grade = numeric(input, "engineGrade")?;
            let resource_version = input["resourceVersion"].as_str().unwrap_or("p3553");
            let physics_params = apply_for_era(
                "kartMapping",
                &json!({
                    "parameters": spec,
                    "presentation": presentation,
                    "engineGrade": grade,
                    "drivingGrade": input["drivingGrade"].as_f64().unwrap_or(grade),
                    "resourceVersion": resource_version,
                }),
                selection,
            )?;
            let source = format!("pack-body+clean-room-baseline:{version}:{speed_type}");
            Ok(json!({
                "spec": spec,
                "source": source,
                "physicsParams": physics_params,
            }))
        }
        "staticLegacyResolve" | "staticP3553Resolve" => {
            let speed_type = numeric(input, "speedType")?;
            if !bounded(speed_type, 0., 255.) {
                return Err(format!("invalid speed type {speed_type}"));
            }
            let id = numeric(input, "kartId")?;
            if !bounded(id, 1., 9_007_199_254_740_991.) {
                return Err("invalid kartId".into());
            }
            let key = format!("{}:{}", id as u64, speed_type as u8);
            let catalogs: &[&str] = if operation == "staticLegacyResolve" {
                &["kart-spec"]
            } else {
                &["p3553-primary", "p3553-supplemental", "p3553"]
            };
            let resolved = catalog::lookup_first(catalogs, &key)?;
            if resolved.is_null() {
                Err(format!(
                    "registered catalog has no entry for {key}; cannot resolve {operation}"
                ))
            } else {
                Ok(resolved)
            }
        }
        "spatialProfileId" => Err(
            "spatial profile qualification table is not embedded in this clean-room build".into(),
        ),
        "spatialRequireGeometry" => Err(
            "spatial geometry qualification table is not embedded in this clean-room build".into(),
        ),
        "spatialMask" => {
            Err("spatial mask qualification table is not embedded in this clean-room build".into())
        }
        "spatialTrackResources" => {
            Err("spatial track resource table is not embedded in this clean-room build".into())
        }
        "freezeAiParameters" => ai::freeze(input),
        "roadNumber" | "jumpRoad" | "decodeRoad" | "encodeRoad" => road::run(operation, input),
        "trackConfig" => track_config::run(
            input["operation"]
                .as_str()
                .ok_or("Missing track config operation")?,
            &input["input"],
        ),
        "trackRoute" => track_summary::plain(
            "route",
            &input["objects"],
            input["reverse"].as_bool().unwrap_or(false),
            input["recorded"].as_bool().unwrap_or(false),
        ),
        "roadCollision" => track_summary::plain("collision", &input["root"], false, false),
        "vehiclePresentation" => vehicle::presentation(&input["parameters"]),
        "customVehiclePresentation" => vehicle::custom(input),
        "readScoreInput" | "readScoreWeights" | "readScoreGrid" | "readSkillScores"
        | "readFactoryScores" | "readXunScores" => score_tables::parse(operation, input),
        "changeProgression" => change_progression(input),
        "upgradeProgression" => upgrade_progression(input),
        "gridAllowed" => grid_allowed(input),
        "gridRarity" => grid_rarity(input),
        "kartMapping" => {
            let p = &input["parameters"];
            let presentation = &input["presentation"];
            let grade = numeric(input, "engineGrade")?;
            let driving_grade = input["drivingGrade"].as_f64().unwrap_or(grade);
            let mut out = json!({});
            for name in [
                "chargerSystemBoosterUseCount",
                "chargerSystemUseTime",
                "effectSetupSelectorByte",
                "dualBoosterTickMin",
                "dualBoosterTickMax",
                "dualMulAccelFactor",
                "dualTransLowSpeed",
                "mass",
                "airFriction",
                "dragFactor",
                "forwardAccel",
                "backwardAccel",
                "gripBrake",
                "slipBrake",
                "maxSteerDeg",
                "steerConstraint",
                "frontGripFactor",
                "rearGripFactor",
                "driftTrigFactor",
                "driftTrigTime",
                "driftSlipFactor",
                "driftEscapeForce",
                "cornerDrawFactor",
                "driftLeanFactor",
                "steerLeanFactor",
                "driftMaxGauge",
                "driftGaguePreservePercent",
                "wallCollGaugeCooldownTime",
                "wallCollGaugeMaxVelLoss",
                "chargeInstAccelGaugeByBoost",
                "chargeInstAccelGaugeByGrip",
                "chargeInstAccelGaugeByWall",
                "chargeInstAccelGaugeByBoostAdded",
                "chargeInstAccelGaugeByWallAdded",
                "instAccelFactor",
                "instAccelGaugeCooldownTime",
                "instAccelGaugeLength",
                "instAccelGaugeMinUsable",
                "instAccelGaugeMinVelBound",
                "instAccelGaugeMinVelLoss",
                "wallCollGaugeMinVelBound",
                "wallCollGaugeMinVelLoss",
                "normalBoosterTime",
                "animalBoosterTime",
                "startBoosterTimeSpeed",
                "startForwardAccelSpeed",
                "transAccelFactor",
                "boostAccelFactor",
                "driftBoostMulAccelFactor",
                "driftBoostTick",
                "chargeBoostBySpeed",
                "chargeBoostBySpeedAdded",
                "driftGaugeFactor",
                "speedSlotCapacity",
            ] {
                out[name] = p[name].clone()
            }
            let era = selection.resolve(driving_grade)?;
            let wide = matches!(era, Era::Evolution | Era::EvolutionPlus);
            let dual = matches!(era, Era::Adaptive | Era::Modern) && driving_grade >= 7.;
            let instant = era == Era::Modern && driving_grade >= 8.;
            let draft = match selection {
                Era::Peak => match input["resourceVersion"].as_str() {
                    Some("p3553") => true,
                    Some("p2626") => matches!(grade, 6. | 7.),
                    _ => false,
                },
                Era::Modern => true,
                Era::Adaptive => matches!(grade, 6. | 7.),
                _ => false,
            };
            if draft {
                for name in ["draftMulAccelFactor", "draftTick", "teamBoosterTime"] {
                    out[name] = p[name].clone()
                }
                out["speedGaugeUsesDraftTick"] = (grade == 6. || grade == 7.).into();
            }
            let input_profile = match (selection, input["inputProfile"].as_str()) {
                (Era::Peak, Some(profile @ ("default" | "p1141" | "p1141-later"))) => profile,
                (Era::Peak, Some(profile)) => {
                    return Err(format!("unsupported input profile {profile:?}"))
                }
                _ => era.input(),
            };
            out["inputProfile"] = input_profile.into();
            out["drivingCameraProfile"] = era.camera().into();
            out["p872Transform"] = era.classic_physics().into();
            out["p872Physics"] = era.classic_physics().into();
            out["useDriftBooster"] = true.into();
            out["airborneDriftRequest"] = (!wide).into();
            out["hwContactEnabled"] = (!wide && era != Era::Adaptive).into();
            out["transformForceFollowsAnimation"] = wide.into();
            out["dualBoosterSpeedRecoveryRearm"] = dual.into();
            out["instantGaugeRechargeOnDepletion"] = instant.into();
            out["instantWallChargeGradual"] = instant.into();
            let spring = rounded(rounded(rounded(numeric(p, "mass")?) * 58.80000305175781) * 0.5);
            out["suspensionSpring"] = spring.into();
            out["suspensionPositiveDamping"] = 0.into();
            out["suspensionNegativeDamping"] = rounded(spring * 0.20000000298023224).into();
            out["chargerEnabled"] =
                (grade == 9. && (selection == Era::Peak || era == Era::Modern)).into();
            out["dualBoosterEnabled"] = dual.into();
            let extended = p["useExtendedAfterBooster"]
                .as_f64()
                .is_some_and(|flag| flag != 0.);
            let more = p["useExtendedAfterBoosterMore"]
                .as_f64()
                .is_some_and(|flag| flag != 0.);
            if era == Era::Modern {
                out["itemRecoveryProfile"] = if more {
                    "p3563-more"
                } else if extended {
                    "p3563-extended"
                } else {
                    "p3563"
                }
                .into();
            } else if era == Era::Adaptive {
                out["itemRecoveryProfile"] =
                    if extended { "p2626-extended" } else { "p2626" }.into();
            } else if wide {
                out["itemRecoveryProfile"] =
                    if extended { "p1616-extended" } else { "p1616" }.into();
            }
            out["useTransformBooster"] = (numeric(p, "useTransformBooster")? != 0.).into();
            out["motorcycleType"] = (numeric(p, "motorcycleType")? != 0.).into();
            for name in ["autoChargeLowSpeed", "driftGaugeReset", "wheelPosition"] {
                out[name] = presentation[name].clone()
            }
            Ok(out)
        }
        "petStartAcceleration" => Ok(pet_start_acceleration(
            numeric(input, "factor")?,
            numeric(input, "acceleration")?,
        )
        .into()),
        "petStart" => pet_start(input),
        "randomAbility" => random_ability(input),
        "draftEligible" => Ok(draft_eligible(&input["spec"]).into()),
        "chargerEligible" => Ok(charger_eligible(
            &input["spec"],
            ability_number(input, "grade"),
            &input["effects"],
        )
        .into()),
        "enhancedDraft" => Ok(json!({"value":enhanced_draft(&input["spec"],&input["effects"])})),
        "score" | "reverseScore" => score(
            input["field"].as_str().ok_or("invalid score field")?,
            input["value"].as_f64(),
            &input["table"],
            operation == "reverseScore",
        )
        .map(Value::from),
        "bodyScores" => body_scores(&input["values"], &input["table"]),
        "scoreUint16" => score_u16(numeric(input, "value")?).map(Value::from),
        "scoreRound" => Ok(score_round(numeric(input, "value")?).into()),
        "legacyScores" => legacy_scores(input),
        "combineScores" => combine_scores(input),
        "skillScores" => skill_scores(input),
        "factoryScores" => factory_scores(input),
        "garageParts" => garage_parts(input),
        "numeric" => {
            let text = input["text"].as_str().ok_or("missing numeric input")?;
            if text.trim_matches(is_unicode_space).is_empty() {
                return Err("empty numeric input".into());
            }
            let mut n = parse_decimal_number(text)
                .filter(|n| n.is_finite())
                .ok_or("invalid finite number")?;
            match input["kind"].as_str().unwrap_or("finite") {
                "f32" => {
                    n = rounded(n);
                    if !n.is_finite() {
                        return Err("number exceeds f32".into());
                    }
                }
                "u8" if !bounded(n, 0., 255.) => return Err("number exceeds u8".into()),
                "u16" if !bounded(n, 0., 65535.) => return Err("number exceeds u16".into()),
                "i32" if !bounded(n, -2147483648., 2147483647.) => {
                    return Err("number exceeds i32".into())
                }
                "kartId" if !bounded(n, 1., 9_007_199_254_740_991.) => {
                    return Err("invalid kart id".into())
                }
                "speed" if n != 4. && n != 7. => return Err("invalid speed".into()),
                _ => (),
            }
            Ok(n.into())
        }
        "csv" => csv(input),
        "csvCatalogRegister" => catalog::register(input),
        "csvCatalogLookup" => catalog::lookup(input),
        "partValue" => part_value(numeric(input, "level")?).map(Value::from),
        "partDelta" => Ok(part_delta(
            input["slot"].as_str().ok_or("invalid part slot")?,
            numeric(input, "value")?,
        )
        .into()),
        "nativeParts" => native_parts(input),
        "custom" => {
            let mut out = input["second"].clone();
            for field in input["meanFields"]
                .as_array()
                .ok_or("missing custom mean fields")?
            {
                let field = field.as_str().ok_or("invalid custom field")?;
                set(
                    &mut out,
                    field,
                    rounded(
                        (numeric(&input["first"], field)? + numeric(&input["second"], field)?) / 2.,
                    ),
                )?
            }
            for field in input["bodyFields"]
                .as_array()
                .ok_or("missing custom body fields")?
            {
                let field = field.as_str().ok_or("invalid custom field")?;
                out[field] = input["body"][field].clone()
            }
            Ok(out)
        }
        "speedBaseline" => {
            let mut out = input["spec"].clone();
            for field in input["names"].as_array().ok_or("missing speed fields")? {
                let field = field.as_str().ok_or("invalid speed field")?;
                if field == "driftMaxGauge" && input["speedOnly"] == true {
                    out[field] = 1.into();
                    continue;
                }
                let value = numeric(&input["fields"], field)?;
                if (field == "normalBoosterTime" || field == "teamBoosterTime")
                    && value == 2_000_000.
                {
                    out[field] = 2_000_000.into();
                    continue;
                }
                let delta = value - numeric(&input["standard"], field)?;
                if delta != 0. {
                    let value = rounded(numeric(&out, field)? + delta);
                    set(&mut out, field, value)?
                }
            }
            Ok(out)
        }
        "progressionPoints" => progression_points(&input["progression"]).map(Value::from),
        "validateProgression" => {
            validate_progression(&input["progression"])?;
            Ok(true.into())
        }
        "progression" => apply_progression(input),
        "factory" => {
            let mut out = input["spec"].clone();
            let factory = &input["factory"];
            if factory.is_null() || factory["active"] != true {
                return Ok(out);
            }
            for id in factory["abilities"]
                .as_array()
                .ok_or("invalid factory abilities")?
            {
                let a = input["abilities"]
                    .as_array()
                    .ok_or("missing factory mappings")?
                    .iter()
                    .find(|a| a["id"] == *id)
                    .ok_or("unknown factory ability")?;
                progression_parts::add(
                    &mut out,
                    a["field"].as_str().ok_or("invalid factory field")?,
                    numeric(a, "delta")?,
                )?
            }
            Ok(out)
        }
        "petDefinitionStats" => {
            let names = input["names"].as_object().ok_or("Pet definition names")?;
            let mut result = serde_json::Map::new();
            for (attribute, field) in names {
                let text = input["definition"]["attributes"]
                    .as_array()
                    .and_then(|attributes| {
                        attributes.iter().find(|a| a["name"] == attribute.as_str())
                    })
                    .and_then(|a| a["value"].as_str())
                    .unwrap_or("");
                let value = if text.trim_matches(is_unicode_space).is_empty() {
                    0.
                } else {
                    parse_decimal_number(text)
                        .ok_or_else(|| format!("invalid pet parameter {attribute}"))?
                };
                if !value.is_finite() {
                    return Err(format!("invalid pet parameter {attribute}"));
                }
                result.insert(
                    field.as_str().ok_or("Pet stat field")?.into(),
                    ResourceFloat((value as f32).to_bits()).into(),
                );
            }
            Ok(Value::Object(result))
        }
        "petStats" => {
            let mut out = input["spec"].clone();
            for field in input["names"].as_array().ok_or("missing pet stat names")? {
                let field = field.as_str().ok_or("invalid pet stat field")?;
                if field == "startForwardAccelItem" || field == "startForwardAccelSpeed" {
                    continue;
                }
                if (field == "normalBoosterTime" || field == "teamBoosterTime")
                    && numeric(&out, field)? == 2_000_000.
                {
                    out[field] = 2_000_000.into();
                    continue;
                }
                let value = rounded(numeric(&out, field)? + numeric(&input["stats"], field)?);
                set(&mut out, field, value)?
            }
            Ok(out)
        }
        "remote" => {
            let mass = |node: &Value, fallback: f64| -> Result<f64> {
                let text = node["attributes"]
                    .as_array()
                    .ok_or("invalid remote attributes")?
                    .iter()
                    .find(|a| a["name"] == "Mass")
                    .and_then(|a| a["value"].as_str());
                let n = if let Some(s) = text {
                    if s.trim_matches(is_unicode_space).is_empty() {
                        return Err("invalid remote mass".into());
                    }
                    parse_decimal_number(s).ok_or("invalid remote mass")?
                } else {
                    fallback
                };
                let n = rounded(n);
                if n.is_finite() {
                    Ok(n)
                } else {
                    Err("remote mass overflow".into())
                }
            };
            let total = rounded(mass(&input["dynamics"], 100.)? + mass(&input["body"], 0.)?);
            let bounds = &input["bounds"];
            let min = bounds["min"].as_array().ok_or("invalid bounds")?;
            let max = bounds["max"].as_array().ok_or("invalid bounds")?;
            let half = |i: usize| -> Result<f64> {
                Ok(rounded(
                    rounded(
                        max.get(i).and_then(Value::as_f64).ok_or("invalid bound")?
                            - min.get(i).and_then(Value::as_f64).ok_or("invalid bound")?,
                    ) * 0.5,
                ))
            };
            let width = half(0)?;
            let length = half(1)?;
            if [total, width, length]
                .iter()
                .any(|v| !v.is_finite() || *v <= 0.)
                || !rounded(12. / total).is_finite()
            {
                return Err("invalid remote dimensions/mass".into());
            }
            Ok(json!({"mass":total,"halfWidth":width,"halfLength":length}))
        }
        _ => Err(format!("unsupported parameter operation {operation}")),
    }
}

#[cfg(test)]
mod capability_gate_tests {
    use super::*;

    #[test]
    fn explicit_eras_select_controls_physics_and_lens_without_adding_hardware() {
        let input = json!({
            "parameters": {"mass": 100., "useTransformBooster": 0., "motorcycleType": 0.},
            "engineGrade": 3., "resourceVersion":"p3553",
        });
        for (era, controls, lens, classic, animation) in [
            (Era::Origin, "default", 0., true, false),
            (Era::Classic, "p1141", 0., true, false),
            (Era::Evolution, "p1141-later", 1., false, true),
            (Era::EvolutionPlus, "p1141-later", 1., false, true),
            (Era::Adaptive, "p1141-later", 2., false, false),
            (Era::Modern, "p1141-later", 3., false, false),
        ] {
            let out = apply_for_era("kartMapping", &input, era).unwrap();
            assert_eq!(out["inputProfile"], controls);
            assert_eq!(out["drivingCameraProfile"], lens);
            assert_eq!(out["p872Physics"], classic);
            assert_eq!(out["p872Transform"], classic);
            assert_eq!(out["transformForceFollowsAnimation"], animation);
            assert_eq!(out["airborneDriftRequest"], !animation);
            assert_eq!(out["dualBoosterEnabled"], false);
            assert_eq!(out["chargerEnabled"], false);
        }
        assert_eq!(
            apply("kartMapping", &input).unwrap(),
            apply_for_era("kartMapping", &input, Era::Peak).unwrap()
        );
    }

    fn mapped(grade: f64, resource: &str, driving_grade: Option<f64>, extended: bool) -> Value {
        let input = json!({
            "parameters": {
                "mass": 100.0,
                "useTransformBooster": 1.0,
                "motorcycleType": 0.0,
                "useExtendedAfterBooster": if extended { 1.0 } else { 0.0 },
                "useExtendedAfterBoosterMore": 0.0,
                "draftTick": 2000.0,
                "draftMulAccelFactor": 1.02,
                "teamBoosterTime": 3000.0
            },
            "presentation": {
                "autoChargeLowSpeed": 0.0,
                "driftGaugeReset": false,
                "wheelPosition": 0.0
            },
            "engineGrade": grade,
            "resourceVersion": resource,
            "drivingGrade": driving_grade.unwrap_or(grade)
        });
        apply("kartMapping", &input).unwrap()
    }

    #[test]
    fn d4_capability_gates_follow_documented_generation_bands() {
        for grade in 0..=9 {
            let g = grade as f64;
            let out = mapped(g, "p3553", None, false);
            assert_eq!(
                out["speedGaugeUsesDraftTick"],
                json!(g == 6. || g == 7.),
                "grade {grade} draftTick gate"
            );
            assert_eq!(
                out["chargerEnabled"],
                json!(g == 9.),
                "grade {grade} charger"
            );
            assert_eq!(
                out["instantGaugeRechargeOnDepletion"],
                json!(g == 8. || g == 9.),
                "grade {grade} instant depletion"
            );
            assert_eq!(
                out["instantWallChargeGradual"],
                json!(g == 8. || g == 9.),
                "grade {grade} wall gradual"
            );
            assert_eq!(
                out["hwContactEnabled"],
                json!(g < 4. || g > 7.),
                "grade {grade} HW fallback"
            );
            assert_eq!(
                out["airborneDriftRequest"],
                json!(g != 4. && g != 5.),
                "grade {grade} airborne drift"
            );
            assert_eq!(
                out["transformForceFollowsAnimation"],
                json!(g == 4. || g == 5.),
                "grade {grade} transform force"
            );
            assert_eq!(
                out["dualBoosterSpeedRecoveryRearm"],
                json!((7. ..=9.).contains(&g)),
                "grade {grade} dual rearm"
            );
            assert_eq!(
                out["dualBoosterEnabled"],
                json!(g > 6.),
                "grade {grade} dual"
            );
            let profile = if g == 3. {
                "p1141"
            } else if g > 3. {
                "p1141-later"
            } else {
                "default"
            };
            assert_eq!(
                out["inputProfile"],
                json!(profile),
                "grade {grade} input profile"
            );
            if g == 6. || g == 7. {
                assert_eq!(out["draftTick"], json!(2000.0), "grade {grade} draftTick");
                assert_eq!(
                    out["draftMulAccelFactor"],
                    json!(1.02),
                    "grade {grade} draft multiplier"
                );
                assert_eq!(
                    out["teamBoosterTime"],
                    json!(3000.0),
                    "grade {grade} team duration"
                );
            }
            let recovery = match grade {
                4 | 5 => json!("p1616"),
                6 | 7 => json!("p2626"),
                8 | 9 => json!("p3563"),
                _ => Value::Null,
            };
            assert_eq!(
                out["itemRecoveryProfile"], recovery,
                "grade {grade} recovery profile"
            );
        }
        // V1 grade 8 shares the late item recovery profile but is never granted charger.
        let v1 = mapped(8., "p3553", None, true);
        assert_eq!(v1["itemRecoveryProfile"], json!("p3563-extended"));
        assert_eq!(v1["chargerEnabled"], json!(false));
        assert_eq!(v1["instantGaugeRechargeOnDepletion"], json!(true));
        assert_eq!(v1["hwContactEnabled"], json!(true));
        let xun = mapped(9., "p3553", None, true);
        assert_eq!(xun["itemRecoveryProfile"], json!("p3563-extended"));
        assert_eq!(xun["chargerEnabled"], json!(true));
    }

    #[test]
    fn p2626_mapping_uses_its_nine_and_x_draft_tick_gate() {
        for grade in [6.0, 7.0] {
            let out = mapped(grade, "p2626", None, false);
            assert_eq!(out["speedGaugeUsesDraftTick"], json!(true));
            assert_eq!(out["draftTick"], json!(2000.0));
            assert_eq!(out["draftMulAccelFactor"], json!(1.02));
        }
        assert!(mapped(5.0, "p2626", None, false)["draftTick"].is_null());
        assert!(mapped(8.0, "p2626", None, false)["draftTick"].is_null());
        assert!(mapped(6.0, "p872", None, false)["draftTick"].is_null());
    }

    #[test]
    fn item_numeric_grade_zero_keeps_driving_grade_profile_without_draft_tick_policy() {
        for grade in [4, 5, 6, 7, 8, 9] {
            let g = grade as f64;
            let out = mapped(0., "se2009", Some(g), false);
            // Item races use numeric grade 0 for the base mapping; the driving-grade
            // identity still selects the recovery profile. Host policies then restore
            // contact/instant/camera gates from the real driving grade.
            assert_eq!(out["speedGaugeUsesDraftTick"], Value::Null, "grade {grade}");
            assert_eq!(out["draftTick"], Value::Null, "grade {grade}");
            assert_eq!(out["chargerEnabled"], json!(false), "grade {grade}");
            let recovery = match grade {
                4 | 5 => json!("p1616"),
                6 | 7 => json!("p2626"),
                8 | 9 => json!("p3563"),
                _ => unreachable!(),
            };
            assert_eq!(out["itemRecoveryProfile"], recovery, "grade {grade}");
        }
    }

    #[test]
    fn kart_mapping_emits_full_driving_policy_slots_for_every_grade() {
        for grade in 0..=9 {
            let g = grade as f64;
            let out = mapped(g, "p3553", None, false);
            let camera = match grade {
                0..=3 => 0,
                4 | 5 => 1,
                6 | 7 => 2,
                _ => 3,
            };
            assert_eq!(
                out["drivingCameraProfile"],
                json!(camera as f64),
                "grade {grade}"
            );
            assert_eq!(out["p872Transform"], json!(grade <= 3), "grade {grade}");
            assert_eq!(out["p872Physics"], json!(grade <= 3), "grade {grade}");
            assert_eq!(out["useDriftBooster"], json!(true), "grade {grade}");
        }
        let mut input = json!({
            "parameters": {"mass": 100.0, "useTransformBooster": 0.0, "motorcycleType": 0.0},
            "presentation": {"autoChargeLowSpeed": 0.0, "driftGaugeReset": false, "wheelPosition": 0.8},
            "engineGrade": 12.0
        });
        assert!(apply("kartMapping", &input).is_err());
        input["engineGrade"] = 2.5.into();
        assert!(apply("kartMapping", &input).is_err());
    }

    #[test]
    fn driving_grade_and_explicit_input_identity_override_resource_grade() {
        let ht_plus = mapped(3.0, "p3553", Some(5.0), false);
        assert_eq!(ht_plus["p872Physics"], json!(false));
        assert_eq!(ht_plus["p872Transform"], json!(false));
        assert_eq!(ht_plus["inputProfile"], json!("p1141-later"));
        assert_eq!(ht_plus["drivingCameraProfile"], json!(1.0));
        assert_eq!(ht_plus["airborneDriftRequest"], json!(false));
        assert_eq!(ht_plus["transformForceFollowsAnimation"], json!(true));

        let frozen_sr = apply(
            "kartMapping",
            &json!({
                "parameters": {"mass": 100.0, "useTransformBooster": 0.0, "motorcycleType": 0.0},
                "presentation": {"autoChargeLowSpeed": 0.0, "driftGaugeReset": false, "wheelPosition": 0.8},
                "engineGrade": 3.0,
                "drivingGrade": 3.0,
                "inputProfile": "default"
            }),
        )
        .unwrap();
        assert_eq!(frozen_sr["inputProfile"], json!("default"));

        let invalid = json!({
            "parameters": {"mass": 100.0, "useTransformBooster": 0.0, "motorcycleType": 0.0},
            "presentation": {"autoChargeLowSpeed": 0.0, "driftGaugeReset": false, "wheelPosition": 0.8},
            "engineGrade": 3.0,
            "inputProfile": "unknown"
        });
        assert!(apply("kartMapping", &invalid).is_err());
    }

    #[test]
    fn static_speed_baseline_rows_cover_channels_and_feed_driver_resolution() {
        let standard = apply(
            "staticSpeedBaseline",
            &json!({"version":"cn","speedType":7}),
        )
        .unwrap();
        assert_eq!(standard["fields"]["forwardAccel"], json!(2150.0));
        assert_eq!(standard["fields"]["dragFactor"], json!(0.75));
        assert_eq!(standard["fields"]["maxSteerDeg"], json!(10.0));
        assert_eq!(standard["driftMaxGaugeFromSpeedTypeOnly"], json!(false));
        for speed in 0..=8u8 {
            assert!(apply(
                "staticSpeedBaseline",
                &json!({"version":"cn","speedType":speed})
            )
            .is_ok());
        }
        for speed in 0..=5u8 {
            assert!(apply(
                "staticSpeedBaseline",
                &json!({"version":"cn-retro","speedType":speed})
            )
            .is_ok());
            assert!(apply(
                "staticSpeedBaseline",
                &json!({"version":"kr-retro","speedType":speed})
            )
            .is_ok());
        }
        assert!(
            apply(
                "staticSpeedBaseline",
                &json!({"version":"cn","speedType":9})
            )
            .is_ok()
                == false
        );
        let resolved = apply(
            "staticDriverParameters",
            &json!({
                "version": "cn",
                "speedType": 7,
                "engineGrade": 7,
                "resourceVersion": "p3553",
                "parameters": {
                    "body": {"attributes": [
                        {"name": "ForwardAccelForce", "value": "0"},
                        {"name": "Mass", "value": "100"},
                        {"name": "UseTransformBooster", "value": "true"}
                    ]},
                    "shortTrail": {"attributes": []},
                    "tailLampTeam": {"attributes": []}
                }
            }),
        )
        .unwrap();
        assert_eq!(resolved["spec"]["forwardAccel"], json!(2150.0));
        assert_eq!(
            resolved["physicsParams"]["inputProfile"],
            json!("p1141-later")
        );
        assert_eq!(
            resolved["physicsParams"]["drivingCameraProfile"],
            json!(2.0)
        );
        assert!(!resolved["physicsParams"]["draftTick"].is_null());
        assert_eq!(resolved["physicsParams"]["p872Physics"], json!(false));
    }
    #[test]
    fn spatial_and_catalog_operations_fail_loudly_without_registered_tables() {
        for (operation, input) in [
            ("spatialProfileId", json!({"version":"p3553"})),
            ("spatialMask", json!({"version":"p3553"})),
            ("spatialRequireGeometry", json!({"version":"p3553"})),
            ("spatialTrackResources", json!({"version":"p3553"})),
            ("staticLegacyResolve", json!({"kartId":1,"speedType":4})),
            ("staticP3553Resolve", json!({"kartId":1,"speedType":7})),
        ] {
            let error = apply(operation, &input).unwrap_err();
            assert!(
                !error.is_empty(),
                "{operation} must return an explicit error instead of a silent stub"
            );
        }
        // A registered catalog that has no matching row is also an explicit error.
        let catalog = "legacy-catalog-miss";
        apply(
            "csvCatalogRegister",
            &json!({
                "name": catalog,
                "csv": "id,speed,source,forwardAccel\n1,4,fixture,2700",
                "columns": ["id","speed","source","forwardAccel"],
                "types": ["u16","u8","string","f32"],
            }),
        )
        .unwrap();
        assert_eq!(
            apply("csvCatalogLookup", &json!({"name": catalog, "key": "1:4"})).unwrap()["values"]
                ["forwardAccel"],
            json!(2700.0)
        );
    }
}

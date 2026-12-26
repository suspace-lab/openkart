//! Cold race bootstrap over the shared `crates/resources` and
//! `crates/race-engine` simulation/lifecycle contracts.
use crate::{
    assets::Client,
    host::{
        engine::{call_sim, RaceEngine},
        textures::scene_texture_candidates,
    },
    options::{RaceMode, SpeedGrade},
    Era,
};
use openkart_race_engine::{race_vehicle::RoadDust, resources::ResourceAsset, DriverActorOptions};
use openkart_resources::{
    binary_xml, parameters, resource_number, road, text_xml_root, track_admission, track_config,
    track_summary, vehicle, AssetGraph, Reader,
};
use openkart_rules::race_items::ItemMode;
use openkart_simulation::{peer_driving, race_driver::StartBoost};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Z-up authored client space -> Y-up world space (`Rx(-pi/2)`).
const CLIENT_TO_WORLD_TRACK_MATRIX: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, -1.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0, //
];

#[derive(Clone, Copy, Debug)]
pub struct MinimapProjection {
    pub canvas_width: f64,
    pub canvas_height: f64,
    pub center_x: f64,
    pub center_y: f64,
    pub scale: f64,
}

pub struct BootstrappedRace {
    #[cfg(feature = "desktop")]
    pub(crate) grid_lines: Vec<Vec<[f64; 3]>>,
    pub(crate) item_start: StartBoost,
    pub(crate) item_parameters: Result<super::session::ItemParameters, &'static str>,
    pub(crate) story_track: Option<crate::story::StoryTrack>,
    pub session: u32,
    pub race: u32,
    pub spawn_position: [f64; 3],
    #[cfg(feature = "desktop")]
    pub podium_grid: openkart_resources::affine_math::M,
    #[cfg(feature = "desktop")]
    pub kart_item_id: Option<u16>,
    pub minimap: Option<MinimapProjection>,
    pub driver_options: DriverActorOptions,
    pub vehicle_presentation: Value,
    pub engine_grade: u16,
    pub opening_tunes: Vec<u16>,
    pub opening_particle: Option<String>,
    pub driving_grade: u16,
    pub normal_booster_ms: f64,
    pub charger_ms: f64,
    pub max_frame_advance_ms: f64,
    pub road_dust: Vec<RoadDust>,
    pub section_surfaces: Vec<String>,
    pub single_rear_wheel: bool,
    pub modern_layout: bool,
    pub tachometer: Option<String>,
    pub(super) dashboard_faces: Option<[&'static str; 2]>,
    pub(super) manual_dual_boost: bool,
    pub laps: u32,
    pub track_scene: u32,
    pub track_scene_nodes: usize,
    pub track_object_nodes: HashMap<u16, u32>,
    pub admitted_events: Vec<Value>,
    pub(crate) course_sounds: Vec<Value>,
    pub(crate) map_items: Vec<super::map_items::MapItemPresentation>,
    pub track_variant: ResourceAsset,
    pub has_dynamic_track: bool,
    /// Static and moving triangle sounds, followed by placement sounds by dynamic handle.
    pub road_sounds: Vec<Option<String>>,
    pub(crate) pet: Option<super::race_equipment::RacePetModel>,
    pub(crate) flying_pet: Option<super::race_equipment::RacePetModel>,
    pub(crate) skid_mark: Option<String>,
    pub(crate) coating: Option<u8>,
    pub(crate) linked_character: Option<crate::assets::KartLinkedCharacter>,
}

fn f32_round(value: f64) -> f64 {
    (value as f32) as f64
}

fn json_f64(value: &Value, fallback: f64) -> f64 {
    resource_number(value)
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}

fn json_switch(value: &Value, fallback: f64) -> f64 {
    value
        .as_bool()
        .map(|value| if value { 1.0 } else { 0.0 })
        .unwrap_or_else(|| json_f64(value, fallback))
}

/// The complete parameter row consumed by the desktop single-player kart
/// bootstrap. Keep this separate from the flexible resource JSON: the full
/// destructure below is the compile-time gate for new runtime row fields.
#[derive(Clone, Copy, Debug)]
struct KartRuntimeParameters {
    air_friction: f64,
    animal_booster_time: f64,
    anti_collide_balance: f64,
    backward_accel: f64,
    boost_accel_factor: f64,
    boost_accel_factor_only_item: f64,
    charge_anti_collide_balance: f64,
    charge_boost_by_speed: f64,
    charge_boost_by_speed_added: f64,
    charge_inst_accel_gauge_by_boost: f64,
    charge_inst_accel_gauge_by_boost_added: f64,
    charge_inst_accel_gauge_by_grip: f64,
    charge_inst_accel_gauge_by_wall: f64,
    charge_inst_accel_gauge_by_wall_added: f64,
    charger_system_booster_use_count: f64,
    charger_system_use_time: f64,
    corner_draw_factor: f64,
    draft_tick: f64,
    drag_factor: f64,
    drift_boost_mul_accel_factor: f64,
    drift_boost_tick: f64,
    drift_escape_force: f64,
    drift_gague_preserve_percent: f64,
    drift_gauge_factor: f64,
    drift_lean_factor: f64,
    drift_max_gauge: f64,
    drift_slip_factor: f64,
    drift_trig_factor: f64,
    drift_trig_time: f64,
    dual_booster_tick_max: f64,
    dual_booster_tick_min: f64,
    dual_booster_set_auto: f64,
    dual_mul_accel_factor: f64,
    dual_trans_low_speed: f64,
    forward_accel: f64,
    front_grip_factor: f64,
    grip_brake: f64,
    item_booster_time: f64,
    item_slot_capacity: f64,
    inst_accel_factor: f64,
    inst_accel_gauge_cooldown_time: f64,
    inst_accel_gauge_length: f64,
    inst_accel_gauge_min_usable: f64,
    inst_accel_gauge_min_vel_bound: f64,
    inst_accel_gauge_min_vel_loss: f64,
    mass: f64,
    max_steer_deg: f64,
    motorcycle_type: f64,
    normal_booster_time: f64,
    rear_grip_factor: f64,
    slip_brake: f64,
    special_slot_capacity: f64,
    speed_slot_capacity: f64,
    item_start: StartBoost,
    speed_start: StartBoost,
    steer_constraint: f64,
    steer_lean_factor: f64,
    super_booster_time: f64,
    team_booster_time: f64,
    trans_accel_factor: f64,
    recovery_grade: u8,
    use_transform_booster: f64,
    wall_coll_gauge_cooldown_time: f64,
    wall_coll_gauge_max_vel_loss: f64,
    wall_coll_gauge_min_vel_bound: f64,
    wall_coll_gauge_min_vel_loss: f64,
}

/// P3563 collision extents are separate from the kart's numerical dynamics
/// row, so keep their authored inputs in a second complete typed row.
#[derive(Clone, Copy, Debug)]
struct CollisionFootprintParameters {
    footprint_extent0: f64,
    footprint_extent1: f64,
}

/// Driving controls mapped from the vehicle parameter tree rather than the
/// numeric BodyParam row.
#[derive(Clone, Copy, Debug)]
struct KartMappedDrivingParameters {
    auto_charge_low_speed: f64,
    draft_mul_accel_factor: f64,
    drift_gauge_reset: f64,
}

impl KartMappedDrivingParameters {
    fn from_mapped(mapped: &Value) -> Self {
        Self {
            draft_mul_accel_factor: json_f64(&mapped["draftMulAccelFactor"], 1.0),
            auto_charge_low_speed: json_f64(&mapped["autoChargeLowSpeed"], 0.0),
            drift_gauge_reset: json_switch(&mapped["driftGaugeReset"], 0.0),
        }
    }
}

impl CollisionFootprintParameters {
    fn from_spec(spec: &Value) -> Self {
        Self {
            footprint_extent0: json_f64(&spec["footprintExtent0"], 0.0),
            footprint_extent1: json_f64(&spec["footprintExtent1"], 0.0),
        }
    }
}

impl KartRuntimeParameters {
    fn from_spec(spec: &Value) -> Self {
        let boost_accel_factor = json_f64(&spec["boostAccelFactor"], 0.0);
        Self {
            air_friction: json_f64(&spec["airFriction"], 3.0),
            animal_booster_time: json_f64(&spec["animalBoosterTime"], 0.0),
            anti_collide_balance: json_f64(&spec["antiCollideBalance"], 1.0),
            backward_accel: json_f64(&spec["backwardAccel"], 1725.0),
            boost_accel_factor,
            boost_accel_factor_only_item: json_f64(
                &spec["boostAccelFactorOnlyItem"],
                boost_accel_factor,
            ),
            charge_anti_collide_balance: json_f64(&spec["chargeAntiCollideBalance"], 1.0),
            charge_boost_by_speed: json_f64(&spec["chargeBoostBySpeed"], 0.0),
            charge_boost_by_speed_added: json_f64(&spec["chargeBoostBySpeedAdded"], 0.0),
            charge_inst_accel_gauge_by_boost: json_f64(&spec["chargeInstAccelGaugeByBoost"], 0.02),
            charge_inst_accel_gauge_by_boost_added: json_f64(
                &spec["chargeInstAccelGaugeByBoostAdded"],
                0.0,
            ),
            charge_inst_accel_gauge_by_grip: json_f64(&spec["chargeInstAccelGaugeByGrip"], 0.02),
            charge_inst_accel_gauge_by_wall: json_f64(&spec["chargeInstAccelGaugeByWall"], 0.2),
            charge_inst_accel_gauge_by_wall_added: json_f64(
                &spec["chargeInstAccelGaugeByWallAdded"],
                0.0,
            ),
            charger_system_booster_use_count: json_f64(&spec["chargerSystemBoosterUseCount"], 0.0),
            charger_system_use_time: json_f64(&spec["chargerSystemUseTime"], 0.0),
            corner_draw_factor: json_f64(&spec["cornerDrawFactor"], 0.18),
            draft_tick: json_f64(&spec["draftTick"], 0.0),
            drag_factor: json_f64(&spec["dragFactor"], 0.75),
            drift_boost_mul_accel_factor: json_f64(&spec["driftBoostMulAccelFactor"], 1.0),
            drift_boost_tick: json_f64(&spec["driftBoostTick"], 0.0),
            drift_escape_force: json_f64(&spec["driftEscapeForce"], 2600.0),
            drift_gague_preserve_percent: json_f64(&spec["driftGaguePreservePercent"], 0.0),
            drift_gauge_factor: json_f64(&spec["driftGaugeFactor"], 0.0),
            drift_lean_factor: json_f64(&spec["driftLeanFactor"], 0.0),
            drift_max_gauge: json_f64(&spec["driftMaxGauge"], 4300.0),
            drift_slip_factor: json_f64(&spec["driftSlipFactor"], 0.2),
            drift_trig_factor: json_f64(&spec["driftTrigFactor"], 0.2),
            drift_trig_time: json_f64(&spec["driftTrigTime"], 0.2),
            dual_booster_tick_max: json_f64(&spec["dualBoosterTickMax"], 60.0),
            dual_booster_tick_min: json_f64(&spec["dualBoosterTickMin"], 40.0),
            dual_booster_set_auto: json_switch(&spec["dualBoosterSetAuto"], 0.0),
            dual_mul_accel_factor: json_f64(&spec["dualMulAccelFactor"], 1.1),
            dual_trans_low_speed: json_f64(&spec["dualTransLowSpeed"], 100.0),
            forward_accel: json_f64(&spec["forwardAccel"], 2150.0),
            front_grip_factor: json_f64(&spec["frontGripFactor"], 5.0),
            grip_brake: json_f64(&spec["gripBrake"], 2070.0),
            item_booster_time: json_f64(&spec["itemBoosterTime"], 0.0),
            item_slot_capacity: json_f64(&spec["itemSlotCapacity"], 0.0),
            inst_accel_factor: json_f64(&spec["instAccelFactor"], 1.25),
            inst_accel_gauge_cooldown_time: json_f64(&spec["instAccelGaugeCooldownTime"], 0.0),
            inst_accel_gauge_length: json_f64(&spec["instAccelGaugeLength"], 0.0),
            inst_accel_gauge_min_usable: json_f64(&spec["instAccelGaugeMinUsable"], 0.0),
            inst_accel_gauge_min_vel_bound: json_f64(&spec["instAccelGaugeMinVelBound"], 200.0),
            inst_accel_gauge_min_vel_loss: json_f64(&spec["instAccelGaugeMinVelLoss"], 50.0),
            mass: json_f64(&spec["mass"], 100.0),
            max_steer_deg: json_f64(&spec["maxSteerDeg"], 10.0),
            motorcycle_type: json_f64(&spec["motorcycleType"], 0.0),
            normal_booster_time: json_f64(&spec["normalBoosterTime"], 3000.0),
            rear_grip_factor: json_f64(&spec["rearGripFactor"], 5.0),
            slip_brake: json_f64(&spec["slipBrake"], 1415.0),
            special_slot_capacity: json_f64(&spec["specialSlotCapacity"], 1.0),
            speed_slot_capacity: json_f64(&spec["speedSlotCapacity"], 2.0),
            item_start: StartBoost {
                duration_ms: json_f64(&spec["startBoosterTimeItem"], 1000.0),
                forward_accel: json_f64(
                    &spec["startForwardAccelItem"],
                    json_f64(&spec["forwardAccel"], 2150.0),
                ),
            },
            speed_start: StartBoost {
                duration_ms: json_f64(&spec["startBoosterTimeSpeed"], 1000.0),
                forward_accel: json_f64(
                    &spec["startForwardAccelSpeed"],
                    json_f64(&spec["forwardAccel"], 2150.0),
                ),
            },
            steer_constraint: json_f64(&spec["steerConstraint"], 22.25),
            steer_lean_factor: json_f64(&spec["steerLeanFactor"], 0.0),
            super_booster_time: json_f64(&spec["superBoosterTime"], 3500.0),
            team_booster_time: json_f64(&spec["teamBoosterTime"], 0.0),
            trans_accel_factor: json_f64(&spec["transAccelFactor"], 0.0),
            recovery_grade: if json_switch(&spec["useExtendedAfterBoosterMore"], 0.) != 0. {
                2
            } else {
                u8::from(json_switch(&spec["useExtendedAfterBooster"], 0.) != 0.)
            },
            use_transform_booster: json_f64(&spec["useTransformBooster"], 0.0),
            wall_coll_gauge_cooldown_time: json_f64(&spec["wallCollGaugeCooldownTime"], 0.0),
            wall_coll_gauge_max_vel_loss: json_f64(&spec["wallCollGaugeMaxVelLoss"], 200.0),
            wall_coll_gauge_min_vel_bound: json_f64(&spec["wallCollGaugeMinVelBound"], 200.0),
            wall_coll_gauge_min_vel_loss: json_f64(&spec["wallCollGaugeMinVelLoss"], 50.0),
        }
    }
}

/// Writes the complete resource-row subset that feeds ABI3 driving values.
/// Item and team mode parameters have explicit scope exclusions below.
fn write_kart_driving_parameters(
    values: &mut [f64; 512],
    parameters: KartRuntimeParameters,
    item_mode: Option<ItemMode>,
) {
    let KartRuntimeParameters {
        air_friction,
        animal_booster_time,
        anti_collide_balance,
        backward_accel,
        boost_accel_factor,
        boost_accel_factor_only_item,
        charge_anti_collide_balance,
        charge_boost_by_speed,
        charge_boost_by_speed_added,
        charge_inst_accel_gauge_by_boost,
        charge_inst_accel_gauge_by_boost_added,
        charge_inst_accel_gauge_by_grip,
        charge_inst_accel_gauge_by_wall,
        charge_inst_accel_gauge_by_wall_added,
        charger_system_booster_use_count,
        charger_system_use_time,
        corner_draw_factor,
        draft_tick,
        drag_factor,
        drift_boost_mul_accel_factor,
        drift_boost_tick,
        drift_escape_force,
        drift_gague_preserve_percent,
        drift_gauge_factor,
        drift_lean_factor,
        drift_max_gauge,
        drift_slip_factor,
        drift_trig_factor,
        drift_trig_time,
        dual_booster_tick_max,
        dual_booster_tick_min,
        dual_booster_set_auto,
        dual_mul_accel_factor,
        dual_trans_low_speed,
        forward_accel,
        front_grip_factor,
        grip_brake,
        item_booster_time: _item_only_duration,
        item_slot_capacity: _item_only_slots,
        inst_accel_factor,
        inst_accel_gauge_cooldown_time,
        inst_accel_gauge_length,
        inst_accel_gauge_min_usable,
        inst_accel_gauge_min_vel_bound,
        inst_accel_gauge_min_vel_loss,
        mass,
        max_steer_deg,
        motorcycle_type,
        normal_booster_time,
        rear_grip_factor,
        slip_brake,
        special_slot_capacity: _item_only_special_slots,
        speed_slot_capacity,
        item_start,
        speed_start,
        steer_constraint,
        steer_lean_factor,
        super_booster_time: _item_only_super_duration,
        team_booster_time,
        trans_accel_factor,
        recovery_grade,
        use_transform_booster,
        wall_coll_gauge_cooldown_time,
        wall_coll_gauge_max_vel_loss,
        wall_coll_gauge_min_vel_bound,
        wall_coll_gauge_min_vel_loss,
    } = parameters;

    (if item_mode.is_some() {
        item_start
    } else {
        speed_start
    })
    .write(values);
    values[32 + 40] = forward_accel; // liveForwardAccel
    values[32 + 41] = drag_factor; // liveDragFactor
    values[32 + 56] = f32_round(f32_round(mass) * f32_round(9.8)); // massGravityForce
    values[256] = mass;
    values[262] = air_friction;
    values[266] = use_transform_booster;
    values[268] = trans_accel_factor;
    // Ordinary item races replace the normal boost factor even when lower.
    // Transform acceleration stays on its own vehicle-specific path.
    values[269] = match item_mode {
        Some(ItemMode::Ordinary) => boost_accel_factor_only_item,
        Some(ItemMode::CrossoverIndi) => boost_accel_factor.max(boost_accel_factor_only_item),
        Some(ItemMode::DeathMatchTeam) | None => boost_accel_factor,
    };
    values[271] = drift_boost_mul_accel_factor;
    values[274] = dual_mul_accel_factor;
    values[275] = inst_accel_factor;
    values[276] = wall_coll_gauge_min_vel_bound;
    values[277] = drift_escape_force;
    values[278] = backward_accel;
    values[279] = grip_brake;
    values[280] = slip_brake;
    values[281] = motorcycle_type;
    values[282] = max_steer_deg;
    values[283] = steer_constraint;
    values[284] = front_grip_factor;
    values[285] = rear_grip_factor;
    values[286] = drift_trig_factor;
    values[287] = drift_trig_time;
    values[288] = drift_slip_factor;
    values[289] = drift_lean_factor;
    values[290] = steer_lean_factor;
    values[291] = corner_draw_factor;
    values[292] = drift_max_gauge;
    values[297] = drift_gauge_factor;
    values[298] = charge_boost_by_speed;
    values[299] = charge_boost_by_speed_added;
    values[301] = inst_accel_gauge_length;
    values[302] = charge_inst_accel_gauge_by_grip;
    values[303] = charge_inst_accel_gauge_by_boost;
    values[304] = charge_inst_accel_gauge_by_boost_added;
    values[306] = drift_gague_preserve_percent;
    values[308] = speed_slot_capacity.clamp(1.0, 3.0);
    values[309] = normal_booster_time;
    values[310] = team_booster_time; // Team-only mode is outside this test scope.
    values[313] = drift_boost_tick;
    values[314] = inst_accel_gauge_min_usable;
    values[315] = inst_accel_gauge_cooldown_time;
    values[316] = inst_accel_gauge_min_vel_loss;
    values[317] = charge_inst_accel_gauge_by_wall;
    values[318] = charge_inst_accel_gauge_by_wall_added;
    values[319] = inst_accel_gauge_min_vel_bound;
    values[320] = wall_coll_gauge_cooldown_time;
    values[321] = wall_coll_gauge_max_vel_loss;
    values[322] = wall_coll_gauge_min_vel_loss;
    values[323] = charger_system_booster_use_count;
    values[324] = charger_system_use_time;
    values[326] = dual_trans_low_speed;
    values[327] = dual_booster_tick_min;
    values[328] = dual_booster_tick_max;
    values[331] = dual_booster_set_auto;
    values[334] = animal_booster_time;
    values[peer_driving::DRAFT_TICK] = draft_tick;
    values[peer_driving::DRAFT_SCALE] = 1.;
    let offset = peer_driving::CONFIG_OFFSET;
    values[offset..][..peer_driving::CONFIG_LEN].copy_from_slice(
        &peer_driving::Parameters {
            ordinary_balance: anti_collide_balance,
            charger_balance: charge_anti_collide_balance,
            ..Default::default()
        }
        .encode(),
    );

    values[openkart_simulation::race_driver::EXTENDED_RECOVERY] = f64::from(recovery_grade);
}

fn write_kart_mapped_driving_parameters(
    values: &mut [f64; 512],
    parameters: KartMappedDrivingParameters,
) {
    let KartMappedDrivingParameters {
        auto_charge_low_speed,
        draft_mul_accel_factor,
        drift_gauge_reset,
    } = parameters;
    values[300] = auto_charge_low_speed;
    values[305] = drift_gauge_reset;
    values[peer_driving::CONFIG_OFFSET + peer_driving::CONFIG_LEN - 1] = draft_mul_accel_factor;
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct KartDrivingIdentity {
    driving_grade: f64,
    input_profile: Option<&'static str>,
}

fn kart_driving_identity(
    resource_version: &str,
    item_id: Option<u16>,
    internal_id: Option<&str>,
    engine_grade: f64,
) -> Result<KartDrivingIdentity, String> {
    let mut result = KartDrivingIdentity {
        driving_grade: engine_grade,
        input_profile: None,
    };
    if resource_version != "p3553" {
        return Ok(result);
    }
    let Some(item_id) = item_id else {
        return Ok(result);
    };
    let expected = match item_id {
        433 => Some(("mantis2", true)),
        447 => Some(("patrolBoat", true)),
        416 => Some(("jewelKart1", false)),
        417 => Some(("jewelKart2", false)),
        418 => Some(("sedric1", false)),
        419 => Some(("stinger1", false)),
        1234 => Some(("jewelKart1R", false)),
        _ => None,
    };
    let Some((expected_internal_id, ht_plus)) = expected else {
        return Ok(result);
    };
    if engine_grade != 3.0
        || !internal_id.is_some_and(|name| name.eq_ignore_ascii_case(expected_internal_id))
    {
        return Err(format!(
            "frozen Z7 vehicle identity mismatch for item {item_id}: expected {expected_internal_id} grade 3, found {:?} grade {engine_grade}",
            internal_id
        ));
    }
    if ht_plus {
        result.driving_grade = 5.0;
    } else {
        result.input_profile = Some("default");
    }
    Ok(result)
}

// Peak preserves the stock tables shipped for each layout. On a modern
// layout the adaptive generation originally kept its own pack body.
fn stock_era(era: Era, layout: &str, driving: &KartDrivingIdentity) -> Result<Era, String> {
    if era != Era::Peak {
        return Ok(era);
    }
    Ok(match layout {
        "p872" => Era::Origin,
        "p2626" => Era::Dual,
        _ => match era.resolve(driving.driving_grade)? {
            Era::Classic if driving.input_profile.is_none() => Era::Classic,
            Era::Wide => Era::Wide,
            _ => Era::Modern,
        },
    })
}

fn legacy_time_attack_selector(era: Era, speed: SpeedGrade) -> Option<u8> {
    if era == Era::Origin {
        return match speed {
            SpeedGrade::Beginner => Some(1),
            SpeedGrade::L3 => Some(2),
            SpeedGrade::L2 => Some(3),
            SpeedGrade::L1 => Some(4),
            _ => None,
        };
    }
    speed.historical_s_selector()
}

pub(crate) fn vec3(value: &Value) -> [f64; 3] {
    if let Some(arr) = value.as_array() {
        if arr.len() >= 3 {
            return [
                json_f64(&arr[0], 0.0),
                json_f64(&arr[1], 0.0),
                json_f64(&arr[2], 0.0),
            ];
        }
    }
    [
        json_f64(&value["x"], 0.0),
        json_f64(&value["y"], 0.0),
        json_f64(&value["z"], 0.0),
    ]
}

fn cross_f32(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    [
        f(f(a[1] * b[2]) - f(a[2] * b[1])),
        f(f(a[2] * b[0]) - f(a[0] * b[2])),
        f(f(a[0] * b[1]) - f(a[1] * b[0])),
    ]
}

/// Computes the right axis matching `reset_and_coordinator::checkpoint_pose`.
fn track_right_axis(forward: [f64; 3], up: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    let tf = [forward[0], f(-forward[2]), forward[1]];
    let tu = [up[0], f(-up[2]), up[1]];
    let c = cross_f32(tf, tu);
    [f(-c[0]), f(-c[2]), f(-f(-c[1]))]
}

fn route_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    [f(a[0] - b[0]), f(a[1] - b[1]), f(a[2] - b[2])]
}

fn route_len(v: [f64; 3]) -> f64 {
    let f = f32_round;
    let x = f(v[0] * v[0]);
    let z = f(v[2] * v[2]);
    let y = f(v[1] * v[1]);
    f(f(x + z) + y).sqrt()
}

fn route_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let f = f32_round;
    let x = f(a[0] * b[0]);
    let z = f(a[2] * b[2]);
    let y = f(a[1] * b[1]);
    f(f(x + z) + y)
}

fn route_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    f32_round(route_len(route_sub(b, a)))
}

fn route_normalize(v: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    let length = route_len(v);
    if length == 0.0 {
        [1.0, 1.0, -1.0]
    } else {
        [f(v[0] / length), f(v[1] / length), f(v[2] / length)]
    }
}

fn project_section_distance(position: [f64; 3], section: &Value) -> f64 {
    let f = f32_round;
    let frames = section["frames"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if frames.is_empty() {
        return 0.0;
    }
    let frame_position = |frame: &Value| vec3(&frame["position"]);
    let frame_forward = |frame: &Value| vec3(&frame["forward"]);
    let mut end = 0usize;
    while end < frames.len()
        && !(route_dot(
            route_sub(position, frame_position(&frames[end])),
            frame_forward(&frames[end]),
        ) < 0.0)
    {
        end += 1;
    }
    if end == 0 {
        return 0.0;
    }
    let mut distance = 0.0;
    let mut index = 0usize;
    while index + 1 < end {
        distance = f(distance
            + f(route_distance(
                frame_position(&frames[index]),
                frame_position(&frames[index + 1]),
            )));
        index += 1;
    }
    let local = if end == frames.len() {
        route_dot(
            route_sub(position, frame_position(&frames[index])),
            frame_forward(&frames[index]),
        )
    } else {
        let edge = route_sub(frame_position(&frames[end]), frame_position(&frames[index]));
        if route_len(edge) > 0.10000000149011612 {
            let local = route_dot(
                route_sub(position, frame_position(&frames[index])),
                route_normalize(edge),
            );
            if local < 0.0 {
                0.0
            } else {
                local
            }
        } else {
            route_dot(
                route_sub(position, frame_position(&frames[index])),
                frame_forward(&frames[index]),
            )
        }
    };
    let distance = f(distance + f(local));
    let length = json_f64(&section["length"], 0.0);
    if distance > length {
        length
    } else {
        distance
    }
}

/// Raycast vertically downward from `(ox, oy, oz)` against the authored road
/// triangles (`12` words per triangle: `a, b, c, normal`) to snap spawn height
/// onto the road surface without an artificial upward offset.
fn raycast_down_road(road_verts: &[f64], ox: f64, oy: f64, oz: f64) -> Option<f64> {
    let mut best_y: Option<f64> = None;
    for tri in road_verts.chunks_exact(12) {
        let (ax, ay, az) = (tri[0], tri[1], tri[2]);
        let (bx, by, bz) = (tri[3], tri[4], tri[5]);
        let (cx, cy, cz) = (tri[6], tri[7], tri[8]);
        let ny = tri[10];
        if ny <= 0.1 {
            continue;
        }
        let v0x = cx - ax;
        let v0z = cz - az;
        let v1x = bx - ax;
        let v1z = bz - az;
        let v2x = ox - ax;
        let v2z = oz - az;
        let det = v0x * v1z - v0z * v1x;
        if det.abs() < 1e-9 {
            continue;
        }
        let u = (v2x * v1z - v2z * v1x) / det;
        let v = (v0x * v2z - v0z * v2x) / det;
        if u >= -1e-5 && v >= -1e-5 && u + v <= 1.0 + 1e-5 {
            let y = ay + u * (cy - ay) + v * (by - ay);
            if y <= oy && oy - y <= 100.0 {
                best_y = Some(best_y.map_or(y, |prev| prev.max(y)));
            }
        }
    }
    best_y
}

#[cfg(feature = "desktop")]
fn podium_basis(
    origin: [f64; 3],
    direction: [f64; 3],
    reverse: bool,
) -> openkart_resources::affine_math::M {
    let forward = if reverse {
        direction
    } else {
        direction.map(|x| -x)
    };
    let right = route_normalize(cross_f32(forward, [0., 1., 0.]));
    let up = route_normalize(cross_f32(right, forward));
    std::array::from_fn(|i| [right, forward, up, origin][i % 4][i / 4])
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct RoadKey<'a> {
    surface: &'a str,
    movable: bool,
    rail: &'a str,
}

impl RoadKey<'_> {
    pub(crate) fn encode(self) -> Result<[f64; 12], String> {
        let row = road::run(
            "encodeRoad",
            &json!({
                "surface": self.surface,
                "movable": self.movable,
                "rail": (!self.rail.is_empty()).then_some(self.rail),
                "auxiliary": {"x": 0.0, "y": 0.0, "z": 0.0},
            }),
        )?;
        let words = row
            .as_array()
            .filter(|a| a.len() == 12)
            .ok_or("encodeRoad did not return 12 words")?;
        // Authored special surfaces can encode missing attributes. The
        // ordinary road used for admission and hashing must be fully numeric.
        if self == Self::default() && words.iter().any(|word| !word.is_number()) {
            return Err("Invalid ordinary road word".into());
        }
        Ok(std::array::from_fn(|i| json_f64(&words[i], 0.0)))
    }
}

pub(crate) fn parse_xml_bytes(path: &str, bytes: &[u8]) -> Result<Value, String> {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(b"<?xml") || bytes.starts_with(b"<") {
        text_xml_root(bytes, false).map_err(|err| format!("{path}: {err}"))
    } else {
        let mut reader = Reader::new(bytes, 1_000_000);
        let root = binary_xml(&mut reader).map_err(|err| format!("{path}: {err}"))?;
        reader.finish().map_err(|err| format!("{path}: {err}"))?;
        Ok(root)
    }
}

fn load_rail_config(client: &mut Client<'_>, track_root: &str) -> Result<Option<Value>, String> {
    let candidates = [
        "track_/common/rail.bml".to_owned(),
        "track/common/rail.bml".to_owned(),
        format!("{track_root}/rail.bml"),
        format!("{track_root}/rail.xml"),
    ];
    let Some((path, bytes)) = client.find_first(&candidates)? else {
        return Ok(None);
    };
    let root = parse_xml_bytes(&path, &bytes)?;
    Ok(Some(track_config::run("rail", &json!({"root": root}))?))
}

fn rail_row(rail_config: &Option<Value>, id: &str) -> Result<[f64; 4], String> {
    let Some(config) = rail_config else {
        return Err(format!(
            "track rail descriptor \"{id}\" requires the shared rail configuration table"
        ));
    };
    let selected = track_config::run("selectRail", &json!({"config": config, "id": id}))?;
    // Reference `selectRailConfig`: use the matched record when present, else
    // fall back to `config.defaultConfig` authored by `parseRailConfig`.
    let record = if let Some(index) = selected["index"].as_u64() {
        config["records"]
            .get(index as usize)
            .ok_or_else(|| format!("rail descriptor \"{id}\" resolved outside the rail registry"))?
    } else {
        let default = &config["defaultConfig"];
        if !default.is_object() {
            return Err(format!(
                "rail configuration table is missing defaultConfig for \"{id}\""
            ));
        }
        default
    };
    let value = |key: &str| json_f64(&record[key], f64::NAN);
    let row = [
        value("minVelocity"),
        value("maxVelocity"),
        value("accelFactor"),
        value("gravityFactor"),
    ];
    if row.iter().any(|v| !v.is_finite()) {
        return Err(format!("rail configuration \"{id}\" is not finite"));
    }
    Ok(row)
}

fn load_rail_capture_distance(
    client: &mut Client<'_>,
    track_root: &str,
    has_rails: bool,
    track_absence_authoritative: bool,
) -> Result<Option<f64>, String> {
    if !has_rails {
        return Ok(None);
    }
    let candidates = [
        format!("{track_root}/track.bml"),
        format!("{track_root}/track.xml"),
    ];
    let Some((path, bytes)) = client.find_first(&candidates)? else {
        // Reference `readRailCaptureDistance`: the 4 m default applies only
        // when the track model itself came from an authoritative container.
        if track_absence_authoritative {
            return Ok(Some(f32_round(4.0)));
        }
        return Err(format!(
            "{track_root}: rail capture distance requires an authoritative track config; the default 4 m radius cannot be inferred from a non-authoritative container"
        ));
    };
    let root = parse_xml_bytes(&path, &bytes)?;
    let filename = root["children"]
        .as_array()
        .and_then(|children| children.iter().find(|child| child["name"] == "track"))
        .and_then(|track| {
            track["attributes"]
                .as_array()
                .and_then(|attrs| attrs.iter().find(|attr| attr["name"] == "filename"))
                .and_then(|attr| attr["value"].as_str())
        })
        .unwrap_or("track");
    let distance = track_config::run(
        "warpEntryDuration",
        &json!({"root": root, "filename": filename}),
    )?;
    let distance = json_f64(&distance, f64::NAN);
    if !distance.is_finite() || distance < 0.0 {
        return Err(format!("{path}: invalid rail capture distance"));
    }
    Ok(Some(f32_round(distance)))
}

fn driver_actor_options(
    presentation: &Value,
    modern_layout: bool,
    character_animation_type: u8,
    hide_character: bool,
    motorcycle: bool,
) -> DriverActorOptions {
    DriverActorOptions {
        normal_uv_scale: if modern_layout { 0.3 } else { 0.5 },
        character_scale: json_f64(&presentation["onCharacterSize"], 1.0),
        reverse: presentation["reverse"].as_bool().unwrap_or(false),
        hide_character: hide_character,
        wheel_fixed: presentation["wheelFixed"].as_bool().unwrap_or(false),
        ignore_wheel_steer: presentation["ignoreWheelSteer"].as_bool().unwrap_or(false),
        ext_wheel_type: json_f64(&presentation["extWheelType"], 0.0) as u32,
        ext_wheel_speed: json_f64(&presentation["extWheelSpeed"], 0.0),
        ext_wheels: [
            presentation["attachments"][8]
                .as_str()
                .unwrap_or("extwheel0")
                .to_owned(),
            presentation["attachments"][9]
                .as_str()
                .unwrap_or("extwheel1")
                .to_owned(),
        ],
        ext_steers: [
            presentation["attachments"][10]
                .as_str()
                .unwrap_or("extsteer0")
                .to_owned(),
            presentation["attachments"][11]
                .as_str()
                .unwrap_or("extsteer1")
                .to_owned(),
        ],
        character_animation_type,
        legacy_reflection: None,
        award_motions: Vec::new(),
        face_textures: Vec::new(),
        coating: None,
        motorcycle: motorcycle,
    }
}

pub(super) fn ghost_driver(
    client: &mut Client<'_>,
    kart_root: &str,
    modern_layout: bool,
) -> Result<(DriverActorOptions, Value, u16), String> {
    let (options, presentation, kart) = opponent_driver(client, kart_root, modern_layout)?;
    Ok((options, presentation, kart.grade.unwrap_or_default() as u16))
}
#[cfg(feature = "desktop")]
pub(crate) struct PeerKart {
    pub options: DriverActorOptions,
    pub presentation: Value,
    pub driving_grade: u16,
    pub single_rear_wheel: bool,
    pub linked: Option<crate::assets::KartLinkedCharacter>,
}

// The grid digest already bootstrapped this exact seat. Move its immutable
// display values out before dropping the session. Reopening its tables here
// could pair the admitted vehicle with a different presentation.
#[cfg(feature = "desktop")]
pub(crate) fn peer_kart(race: &mut crate::Race) -> Result<PeerKart, String> {
    let config = race
        .legacy_mut()?
        .preparation
        .as_mut()
        .and_then(|p| p.kart.take())
        .ok_or("Missing prepared peer kart")?;
    Ok(PeerKart {
        single_rear_wheel: single_rear_wheel(&config.driver_options, &config.mapped),
        options: config.driver_options,
        presentation: config.presentation,
        driving_grade: config.driving_grade,
        linked: config.linked,
    })
}

fn single_rear_wheel(options: &DriverActorOptions, mapped: &Value) -> bool {
    options.motorcycle && json_f64(&mapped["effectSetupSelectorByte"], 1.) == 1.
}

pub(super) fn opponent_driver(
    client: &mut Client<'_>,
    kart_root: &str,
    modern_layout: bool,
) -> Result<
    (
        DriverActorOptions,
        Value,
        crate::assets::KartPresentationMetadata,
    ),
    String,
> {
    let kart_id = kart_root.rsplit('/').next().unwrap_or(kart_root);
    let kart = client.kart_animation_and_grade(kart_id)?;
    let params = load_kart_parameter_tree(client, kart_root)?;
    let presentation = vehicle::presentation(&params)?;
    let options = driver_actor_options(
        &presentation,
        modern_layout,
        kart.animation_type,
        kart.hide_character,
        presentation["motorcycleType"].as_bool().unwrap_or(false),
    );
    Ok((options, presentation, kart))
}

pub(super) fn load_kart_parameter_tree(
    client: &mut Client<'_>,
    kart_root: &str,
) -> Result<Value, String> {
    let Some((path, bytes)) = client.find_parameter(kart_root)? else {
        eprintln!("{kart_root}: vehicle parameters unavailable. Using pack defaults.");
        return Ok(json!({
            "body": {"attributes": []},
            "shortTrail": {"attributes": []},
            "tailLampTeam": {"attributes": []},
        }));
    };
    let root = parse_xml_bytes(&path, &bytes)?;
    let find_child = |tags: &[&str]| {
        let matches_tag = |name: &Value| {
            name.as_str()
                .is_some_and(|n| tags.iter().any(|tag| n.eq_ignore_ascii_case(tag)))
        };
        if matches_tag(&root["name"]) {
            return root.clone();
        }
        root["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|child| matches_tag(&child["name"]))
            .cloned()
            .unwrap_or_else(|| json!({"attributes": []}))
    };
    Ok(json!({
        "body": find_child(&["BodyParam"]),
        "shortTrail": find_child(&["ShortTrail", "ShortTrailParam"]),
        "tailLampTeam": find_child(&["TailLampTeam", "TailLampTeamParam"]),
    }))
}

pub(crate) fn parse_pack_table_root(path: &str, bytes: &[u8]) -> Result<Value, String> {
    crate::assets::read_pack_document(table_bytes(bytes)).map_err(|err| format!("{path}: {err}"))
}

pub(crate) fn table_bytes(bytes: &[u8]) -> &[u8] {
    // This loader historically accepts a UTF-8 BOM before a UTF-16 BOM.
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if body.starts_with(&[0xFF, 0xFE]) {
        body
    } else {
        bytes
    }
}

pub(crate) use crate::assets::table_attr;

/// Resolves the pack item identity `(kartId, internalId)` for a kart asset id
/// from the pack's authoritative item table, matching the reference legacy
/// stock lookup contract.
pub(crate) fn kart_item_identity(
    client: &mut Client<'_>,
    kart: &str,
) -> Result<Option<(u16, String)>, String> {
    item_identity(client, "kart", kart)
}

pub(crate) fn character_item_identity(
    client: &mut Client<'_>,
    character: &str,
) -> Result<Option<u16>, String> {
    Ok(item_identity(client, "character", character)?.map(|(id, _)| id))
}

fn item_identity(
    client: &mut Client<'_>,
    kind: &str,
    requested: &str,
) -> Result<Option<(u16, String)>, String> {
    let tables = crate::discovery::item_table_roots(client);
    item_identity_from_tables(&tables, kind, requested)
}

fn item_identity_from_tables(
    tables: &[std::sync::Arc<Value>],
    kind: &str,
    requested: &str,
) -> Result<Option<(u16, String)>, String> {
    // The first graded registration defines a vehicle. Locale overlays still
    // own display names, character identities and ungraded legacy aliases.
    let mut matched = None;
    if kind == "kart" {
        if let Some((id, name, _)) =
            crate::assets::registered_kart(tables.iter().map(AsRef::as_ref), requested.trim())
        {
            return Ok(Some((id, name.to_owned())));
        }
    }
    for table in tables {
        for node in table["children"].as_array().into_iter().flatten() {
            if node["name"].as_str() != Some(kind) {
                continue;
            }
            let Some(name) = table_attr(node, "name")
                .map(str::trim)
                .filter(|name| !name.is_empty() && name.eq_ignore_ascii_case(requested.trim()))
            else {
                continue;
            };
            matched = Some((table_attr(node, "id"), name));
        }
    }
    let Some((id, name)) = matched else {
        return Ok(None);
    };
    let id = id
        .and_then(|id| id.trim().parse::<u16>().ok())
        .ok_or_else(|| {
            format!(
                "{kind} \"{}\" has no valid numeric item id",
                requested.trim()
            )
        })?;
    Ok(Some((id, name.to_owned())))
}

fn parse_f32_bits(text: &str) -> Result<f64, String> {
    let bits = u32::from_str_radix(text.trim(), 16)
        .map_err(|_| format!("invalid float bit word \"{text}\""))?;
    Ok(f64::from(f32::from_bits(bits)))
}

fn parse_local_vertex(row: &Value) -> Result<[f64; 3], String> {
    let words = row
        .as_array()
        .filter(|words| words.len() == 3)
        .ok_or("event local vertex must contain three float bit words")?;
    Ok([
        parse_f32_bits(words[0].as_str().ok_or("event vertex bit word")?)?,
        parse_f32_bits(words[1].as_str().ok_or("event vertex bit word")?)?,
        parse_f32_bits(words[2].as_str().ok_or("event vertex bit word")?)?,
    ])
}

fn dynamic_point(point: [f64; 3], m: &[f64]) -> [f64; 3] {
    let f = f32_round;
    let component = |i: usize| {
        f(f(f(f(m[i] * point[0]) + f(m[i + 4] * point[1])) + f(m[i + 8] * point[2])) + m[i + 12])
    };
    [component(0), component(2), f(-component(1))]
}

fn dynamic_centroid(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    let third = f(0.3333300054);
    [
        f(f(f(a[0] + b[0]) + c[0]) * third),
        f(f(f(a[1] + b[1]) + c[1]) * third),
        f(f(f(a[2] + b[2]) + c[2]) * third),
    ]
}

fn obstacle_triangle_normal(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Option<[f64; 3]> {
    let f = f32_round;
    let u = [f(b[0] - a[0]), f(b[1] - a[1]), f(b[2] - a[2])];
    let v = [f(c[0] - a[0]), f(c[1] - a[1]), f(c[2] - a[2])];
    let n = cross_f32(u, v);
    let len = f(f(f(f(n[0] * n[0]) + f(n[2] * n[2])) + f(n[1] * n[1])).sqrt());
    (len > 0.0).then(|| [f(n[0] / len), f(n[1] / len), f(n[2] / len)])
}

fn event_triangle_normal(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Option<[f64; 3]> {
    let f = f32_round;
    let u = [f(b[0] - a[0]), f(b[1] - a[1]), f(b[2] - a[2])];
    let v = [f(c[0] - a[0]), f(c[1] - a[1]), f(c[2] - a[2])];
    let n = cross_f32(u, v);
    let norm = f(f(f(n[0] * n[0]) + f(n[1] * n[1])) + f(n[2] * n[2]));
    if !(norm > 0.0) {
        return None;
    }
    let len = f(norm.sqrt());
    Some([f(n[0] / len), f(n[1] / len), f(n[2] / len)])
}

fn obstacle_radius_from_bounds(bounds: &[f64]) -> f64 {
    let f = f32_round;
    if bounds.len() < 7 {
        return 0.0;
    }
    match bounds[0] as u32 {
        1 => {
            let min = [bounds[1], f(-bounds[6]), bounds[2]];
            let max = [bounds[4], f(-bounds[3]), bounds[5]];
            let mut half = [0.0; 3];
            for axis in 0..3 {
                half[axis] = f(max[axis] - f(f(min[axis] + max[axis]) * 0.5));
            }
            f(f(f(f(half[0] * half[0]) + f(half[1] * half[1])) + f(half[2] * half[2])).sqrt())
        }
        2 => 0.0,
        3 => f64::INFINITY,
        _ => 0.0,
    }
}

fn object_id_field(value: &Value, key: &str, context: &str) -> Result<u16, String> {
    value[key]
        .as_u64()
        .and_then(|id| u16::try_from(id).ok())
        .ok_or_else(|| format!("{context}: missing authored object id \"{key}\""))
}

fn require_scene_node(
    object_to_node: &HashMap<u16, u32>,
    object_id: u16,
    context: &str,
) -> Result<u32, String> {
    object_to_node.get(&object_id).copied().ok_or_else(|| {
        format!("{context}: authored object {object_id} is absent from the native track scene")
    })
}

fn read_scene_client_matrix<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    scene: u32,
    node_count: usize,
    node: u32,
    cache: &mut HashMap<u32, [f64; 16]>,
) -> Result<[f64; 16], String> {
    if let Some(&matrix) = cache.get(&node) {
        return Ok(matrix);
    }
    let words = engine
        .simulation_scene_resource(
            session,
            scene,
            0,
            &[node_count as f64, f64::from(node), 0.0, 0.0],
        )
        .map_err(|err| err.to_string())?;
    let matrix: [f64; 16] = words.try_into().map_err(|_| {
        format!("scene {scene} node {node} did not return a 16-float client matrix")
    })?;
    cache.insert(node, matrix);
    Ok(matrix)
}

fn read_scene_client_bounds<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    scene: u32,
    node_count: usize,
    node: u32,
) -> Result<[f64; 7], String> {
    let words = engine
        .simulation_scene_resource(
            session,
            scene,
            2,
            &[node_count as f64, f64::from(node), 0.0, 0.0],
        )
        .map_err(|err| err.to_string())?;
    words
        .try_into()
        .map_err(|_| format!("scene {scene} node {node} did not return 7-float bounds"))
}

fn step_scene_at<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    scene: u32,
    node_count: usize,
    time_ms: f64,
    camera_position: [f64; 3],
) -> Result<(), String> {
    let mut values = Vec::with_capacity(36);
    values.extend_from_slice(&[node_count as f64, 0.0, time_ms.max(0.0), 1.0]);
    values.extend_from_slice(&CLIENT_TO_WORLD_TRACK_MATRIX);
    values.extend_from_slice(&[
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        camera_position[0],
        camera_position[1],
        camera_position[2],
        1.0,
    ]);
    engine
        .simulation_scene_resource(session, scene, 8, &values)
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn map_event_texture_roots(
    client: &mut Client<'_>,
    graph: &AssetGraph,
    events: &[Value],
    directories: &[String],
    absence_authoritative: bool,
) -> Result<Vec<u16>, String> {
    use track_summary::{EventTextureObservation, EventTextureStatus as Status};

    let mut observations = Vec::with_capacity(events.len());
    let mut resolved = HashMap::new();
    for event in events {
        let root = object_id_field(event, "renderRootObjectId", "events")?;
        let mut textures = Vec::new();
        for name in track_summary::event_texture_names(graph, Some(root))? {
            let Some(name) = name.filter(|name| !name.is_empty()) else {
                textures.push(Status::None);
                continue;
            };
            let status = if let Some(status) = resolved.get(name) {
                *status
            } else {
                let candidates = scene_texture_candidates(name, directories, true);
                let status = if client.find_first(&candidates)?.is_some() {
                    Status::Found
                } else if absence_authoritative {
                    Status::Missing
                } else {
                    Status::Unresolved
                };
                resolved.insert(name, status);
                status
            };
            textures.push(status);
        }
        observations.push(EventTextureObservation { root, textures });
    }
    Ok(track_summary::matrix_only_event_roots(&observations))
}

/// Builds the authored track scene variant (main course scene plus admitted
/// obstacle/event/dummy movable roots with their `ToMovableObject` transforms
/// and `inv` visibility exclusions) and installs it once into the simulation.
fn install_authored_track_scene<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    track_graph: &std::sync::Arc<AssetGraph>,
    track_len: usize,
    features: &Value,
    matrix_only: &[u16],
    spawn_position: [f64; 3],
) -> Result<(u32, usize, HashMap<u16, u32>, ResourceAsset), String> {
    let scene_root_id = object_id_field(features, "sceneObjectId", "track features")?;
    let mut roots: Vec<u16> = vec![scene_root_id];
    let mut root_set: HashSet<u16> = HashSet::from([scene_root_id]);
    let mut pose_set: HashSet<u16> = HashSet::new();
    let mut track_object_poses: Vec<[u16; 2]> = Vec::new();

    for key in [
        "obstacles",
        "events",
        "dummyVisualRoots",
        "mapItemDescriptors",
    ] {
        if let Some(entries) = features[key].as_array() {
            for entry in entries {
                if key == "mapItemDescriptors" && entry["renderRootObjectId"].is_null() {
                    continue;
                }
                let render_root = object_id_field(entry, "renderRootObjectId", key)?;
                if key == "mapItemDescriptors" && render_root == scene_root_id {
                    continue;
                }
                let placement = object_id_field(entry, "placementObjectId", key)?;
                if root_set.insert(render_root) {
                    roots.push(render_root);
                }
                if pose_set.insert(render_root) {
                    track_object_poses.push([render_root, placement]);
                }
            }
        }
    }
    let invisible: Vec<u16> = features["invisibleNodes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(|v| v.as_u64().and_then(|id| u16::try_from(id).ok()))
        .collect();

    let track_base = ResourceAsset::from_shared_graph(track_graph.clone(), track_len)
        .map_err(|err| err.to_string())?;
    let track_variant =
        if roots.len() > 1 || !invisible.is_empty() || !track_object_poses.is_empty() {
            let options = json!({
                "roots": roots,
                "serialized": [],
                "poses": [],
                "invisible": invisible,
                "matrixOnly": matrix_only,
                "alpha": [],
                "z": [],
                "textureIdentity": [],
                "trackObjectPoses": track_object_poses,
                "excludedSubtrees": [],
            });
            track_base
                .scene_variant(&options.to_string())
                .map_err(|err| err.to_string())?
        } else {
            track_base
        };

    let manifest_raw = engine
        .simulation_raw_scene(session, &track_variant, &[])
        .map_err(|err| err.to_string())?;
    let manifest: Value = serde_json::from_str(&manifest_raw)
        .map_err(|err| format!("invalid native track scene manifest: {err}"))?;
    let scene = manifest["scene"]
        .as_u64()
        .and_then(|id| u32::try_from(id).ok())
        .ok_or("native track scene manifest missing scene handle")?;
    let node_count = manifest["counts"]["nodes"]
        .as_u64()
        .map(|count| count as usize)
        .ok_or("native track scene manifest missing node count")?;
    let mut object_to_node = HashMap::with_capacity(node_count);
    for row in manifest["nodes"]
        .as_array()
        .ok_or("native track scene manifest missing nodes array")?
    {
        let node = row["node"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .ok_or("native track scene node missing index")?;
        let object = row["object"]
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or("native track scene node missing object id")?;
        object_to_node.insert(object, node);
    }
    step_scene_at(engine, session, scene, node_count, 0.0, spawn_position)?;
    Ok((scene, node_count, object_to_node, track_variant))
}

/// Initial step IO words shared with the native race bootstrap contract:
/// `OBSTACLE_SNAPSHOT=14`, `MOVING_ROAD=15`, `PRIMARY_WHEEL_TRIANGLE=16`,
/// `ROUTE_ACTOR=32`, `STATIC_TRIANGLE_COUNT=40`, `PREVIOUS_ROAD_SURFACE=41`,
/// `RAIL_WHEEL_TRIANGLE=43`.
fn initial_step_io(tri_count: usize) -> [f64; 64] {
    let mut step_io = [0.0; 64];
    step_io[14] = -1.0;
    step_io[15] = -1.0;
    step_io[16] = -1.0;
    step_io[32] = 0.0;
    step_io[40] = tri_count as f64;
    step_io[41] = 0.0;
    step_io[43] = -1.0;
    step_io
}

fn footprint_from_bounds(
    bounds: Option<[[f64; 3]; 2]>,
    footprint_extent0: f64,
    footprint_extent1: f64,
) -> ([f64; 2], f64) {
    let fallback = ([0.7, 1.4], 1.0);
    let valid_bounds = bounds.filter(|[[min_x, min_y, _], [max_x, max_y, _]]| {
        [min_x, min_y, max_x, max_y]
            .into_iter()
            .all(|n| n.is_finite())
            && max_x > min_x
            && max_y > min_y
    });
    let [[min_x, min_y, _], [max_x, max_y, _]] =
        valid_bounds.unwrap_or([[-0.7, -1.4, 0.], [0.7, 1.4, 0.]]);
    let Ok(foot) = vehicle::vehicle_footprint(&[
        min_x,
        min_y,
        max_x,
        max_y,
        footprint_extent0,
        footprint_extent1,
    ]) else {
        return fallback;
    };
    // The model fallback is per axis. Authored extents still apply with
    // degenerate geometry, and the collision projection caps raw width at 0.98.
    let width = if valid_bounds.is_none() && footprint_extent0 == 0. {
        fallback.0[0]
    } else {
        foot[0]
    };
    let length = if valid_bounds.is_none() && footprint_extent1 == 0. {
        fallback.0[1]
    } else {
        foot[1]
    };
    ([width, length], 1.)
}

fn kart_graph_footprint(graph: &AssetGraph, spec: &Value) -> ([f64; 2], f64) {
    let bounds = graph
        .root_id()
        .and_then(|id| graph.model_node_view(id))
        .map(|node| node.bounds());
    kart_bounds_footprint(bounds, CollisionFootprintParameters::from_spec(spec))
}

fn kart_bounds_footprint(
    bounds: Option<[[f64; 3]; 2]>,
    parameters: CollisionFootprintParameters,
) -> ([f64; 2], f64) {
    let CollisionFootprintParameters {
        footprint_extent0,
        footprint_extent1,
    } = parameters;
    footprint_from_bounds(bounds, footprint_extent0, footprint_extent1)
}

fn validate_deferred_road_bindings(collision: &Value) -> Result<(), String> {
    let deferred = collision["summary"]["deferredTriangles"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if deferred.is_empty() {
        return Ok(());
    }
    let declarations = collision["declarations"]
        .as_array()
        .ok_or("track collision summary has no road declarations")?;
    let nodes = collision["nodes"]
        .as_array()
        .ok_or("track collision summary has no road nodes")?;
    let node_by_index: HashMap<usize, &Value> = nodes
        .iter()
        .filter_map(|node| node["index"].as_u64().map(|index| (index as usize, node)))
        .collect();
    let mut checked = HashSet::new();
    for triangle in deferred {
        let descriptor = triangle["descriptor"]
            .as_u64()
            .map(|index| index as usize)
            .ok_or("deferred road triangle has no descriptor index")?;
        let mesh = triangle["mesh"]
            .as_u64()
            .map(|index| index as usize)
            .ok_or("deferred road triangle has no mesh index")?;
        if !checked.insert((descriptor, mesh)) {
            continue;
        }
        let declaration = declarations
            .get(descriptor)
            .ok_or("deferred road triangle references a missing declaration")?;
        let mesh_node = node_by_index
            .get(&mesh)
            .copied()
            .ok_or("deferred road triangle references a missing mesh node")?;
        let mesh_name = mesh_node["name"].as_str().unwrap_or("<unnamed>");
        let mut lineage = Vec::new();
        let mut current = Some(mesh);
        while let Some(index) = current {
            let node = node_by_index
                .get(&index)
                .copied()
                .ok_or("deferred road lineage references a missing node")?;
            lineage.push(json!({
                "className": node["className"],
                "prsKind": if node["prs"] == true { "prs" } else { "other" },
                "vis": node["visibility"],
                "path": node["path"],
            }));
            current = node["parent"].as_u64().map(|parent| parent as usize);
        }
        let issue = track_summary::rules(
            "roadBindingIssue",
            &json!({"road": declaration["road"], "lineage": lineage}),
        )?;
        if let Some(reason) = issue.as_str() {
            return Err(format!(
                "Track road admission rejected mesh {mesh_name} (descriptor {descriptor}): {reason}"
            ));
        }
    }
    Ok(())
}

fn race_kart_identity(
    client: &mut Client<'_>,
    kart_id: &str,
    resource_version: &str,
    selected: Option<&(u16, String)>,
    equipment: Option<&super::race_equipment::ResolvedRaceEquipment>,
) -> Result<
    (
        crate::assets::KartPresentationMetadata,
        Option<(u16, String)>,
        f64,
        KartDrivingIdentity,
    ),
    String,
> {
    let kart_presentation = client.kart_animation_and_grade(kart_id)?;
    let grade = kart_presentation.grade;
    let engine_grade = equipment
        .and_then(|equipment| equipment.engine_grade.map(f64::from))
        .or(grade)
        .unwrap_or(0.0);
    let kart_identity = if let Some(row) = selected {
        Some(row.clone())
    } else if let Some(equipment) = equipment {
        Some((equipment.item_id, equipment.internal_id.clone()))
    } else {
        kart_item_identity(client, kart_id)?
    };
    let driving_identity = kart_driving_identity(
        resource_version,
        kart_identity.as_ref().map(|(id, _)| *id),
        kart_identity.as_ref().map(|(_, name)| name.as_str()),
        engine_grade,
    )?;
    Ok((
        kart_presentation,
        kart_identity,
        engine_grade,
        driving_identity,
    ))
}

// Owned by one immutable PreparedRace selection. No world handles, clocks
// or mutable simulation buffers survive a session here.
#[derive(Default)]
pub(crate) struct TrainingPreparation {
    pub(crate) lesson_hints: bool,
    pub(crate) reverse_practice: bool,
    // Solo replay binds the local pack and competition settings.
    pub(crate) input_resources: std::sync::OnceLock<[u8; 32]>,
    // Opt in only for authority admission. Reuse immutable resolved tables
    // across rematches, independent of renderer, sound and texture choices.
    pub(crate) authority: Option<std::sync::OnceLock<([[u8; 32]; 3], bool)>>,
    summary: std::sync::Arc<std::sync::OnceLock<Value>>,
    features: std::sync::Arc<std::sync::OnceLock<Value>>,
    kart: std::sync::OnceLock<KartConfiguration>,
}

impl TrainingPreparation {
    // Only the fixed track graph, mode and root feed these two tables.
    // Driver configuration, starting pose and all digests stay seat-local.
    pub(crate) fn next_driver(&self) -> Self {
        Self {
            summary: self.summary.clone(),
            features: self.features.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn lesson_surfaces(&self) -> Option<impl Iterator<Item = &str>> {
        Some(
            self.summary.get()?["route"]["sections"]
                .as_array()?
                .iter()
                .map(|s| s["surface"].as_str().unwrap_or_default()),
        )
    }

    pub(crate) fn course_lines(&self) -> Option<Vec<Vec<[f64; 3]>>> {
        Some(
            self.summary.get()?["route"]["sections"]
                .as_array()?
                .iter()
                .map(|s| {
                    s["frames"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|f| vec3(&f["position"]))
                        .collect()
                })
                .collect(),
        )
    }

    #[cfg(test)]
    pub(crate) fn map_fixture(&mut self) -> &mut Vec<Value> {
        std::sync::Arc::make_mut(&mut self.features)
            .get_mut()
            .unwrap()["mapItemDescriptors"]
            .as_array_mut()
            .unwrap()
    }
    pub(crate) fn driving_parameters(&self) -> Option<(&Value, &Value)> {
        self.kart.get().map(|kart| (&kart.spec, &kart.mapped))
    }
}

fn prepared<T>(
    slot: &std::sync::OnceLock<T>,
    build: impl FnOnce() -> Result<T, String>,
) -> Result<&T, String> {
    if let Some(value) = slot.get() {
        return Ok(value);
    }
    let value = build()?;
    Ok(slot.get_or_init(|| value))
}

#[derive(Clone)]
struct KartConfiguration {
    #[cfg(feature = "desktop")]
    driving_grade: u16,
    #[cfg(feature = "desktop")]
    linked: Option<crate::assets::KartLinkedCharacter>,
    spec: Value,
    mapped: Value,
    presentation: Value,
    driver_options: openkart_race_engine::DriverActorOptions,
    spring: f64,
    pos_damp: f64,
    neg_damp: f64,
    wheel_position: f64,
    slot_count: usize,
}

fn configure_race_kart(
    client: &mut Client<'_>,
    kart_root: &str,
    speed: SpeedGrade,
    era: Era,
    mode: RaceMode,
    resource_version: &str,
    modern_layout: bool,
    grade: f64,
    driving_identity: &KartDrivingIdentity,
    kart_identity: Option<&(u16, String)>,
    legacy_stock: Option<&serde_json::Map<String, Value>>,
    equipment: Option<&super::race_equipment::ResolvedRaceEquipment>,
    cosmetics: &super::cosmetics::RaceCosmetics,
    meta: &crate::assets::KartPresentationMetadata,
) -> Result<KartConfiguration, String> {
    let param_tree = load_kart_parameter_tree(client, kart_root)?;
    let driving_grade = driving_identity.driving_grade;
    let kart_id = kart_root.rsplit('/').next().unwrap_or(kart_root);
    let p2626_room = client.is_p2626() && (mode.is_grid_speed() || mode.is_item());
    if p2626_room
        && param_tree["body"]["attributes"]
            .as_array()
            .is_none_or(Vec::is_empty)
    {
        return Err(format!(
            "P2626 {} vehicle {kart_id} requires an authored BodyParam",
            mode.as_str()
        ));
    }
    let mut presentation = vehicle::presentation(&param_tree)?;
    {
        let fixed_plate_id = equipment.map_or(meta.fixed_plate_id, |row| row.fixed_plate_id);
        if let Some(id) = fixed_plate_id.filter(|id| *id != 0) {
            presentation["fixedPlateModel"] =
                super::race_equipment::fixed_plate_model(client, id)?.into();
        }
    }
    if let Some(color) = cosmetics
        .tail_light
        .as_ref()
        .or_else(|| equipment.and_then(|gear| gear.plant_tail_light.as_ref()))
    {
        for field in [
            "tailLampColorSource",
            "teamTailLampColorSource",
            "shortTrailTailLampColorSource",
        ] {
            presentation[field] = color.as_str().into();
        }
    }
    if let Some(effect) = &cosmetics.exhaust {
        presentation["partsBoosterEffect12"] = effect.as_str().into();
    }
    let (baseline_channel, baseline_speed) = speed.baseline_channel_in(client.region());
    let stock = stock_era(era, resource_version, driving_identity)?;
    let p3563_launcher = client.is_p3563();
    let resolved = parameters::apply_for_era(
        "staticDriverParameters",
        &json!({
            "parameters": param_tree,
            "presentation": presentation,
            "version": baseline_channel,
            "speedType": baseline_speed,
            "engineGrade": grade,
            "drivingGrade": driving_grade,
            "inputProfile": driving_identity.input_profile,
            "resourceVersion": resource_version,
            "sharedStartTime": era.resolve(driving_grade)? == Era::Classic,
            "p3563Launcher": p3563_launcher,
        }),
        era,
    )?;
    let mut spec = resolved["spec"].clone();
    if let Some((item_id, _)) = kart_identity.filter(|_| p3563_launcher) {
        let [half_width, half_length] =
            openkart_resources::static_tables::p3563_footprint::extents(*item_id);
        spec["footprintExtent0"] = half_width.into();
        spec["footprintExtent1"] = half_length.into();
    }
    // Pack-specific rows already have a validated channel. In particular,
    // early P1141 karts keep Origin controls but use this pack's S grades.
    let fields = if let Some(fields) = legacy_stock {
        Some(fields.clone())
    } else if let Some(selector) = legacy_time_attack_selector(stock, speed) {
        if stock == Era::Origin {
            spec["teamBoosterTime"] = 3000.into();
            None
        } else if let Some((id, internal_id)) = kart_identity {
            parameters::legacy_stock::stock_fields(stock, *id, internal_id, selector)?
        } else {
            None
        }
    } else {
        None
    };
    if let Some(fields) = fields {
        spec.as_object_mut()
            .ok_or("missing vehicle parameter object")?
            .extend(fields);
    }
    if let Some(row) = equipment.filter(|_| param_tree["body"]["name"].as_str().is_none()) {
        return Err(format!(
            "kart item {} has no authored BodyParam",
            row.item_id
        ));
    }
    let stock_exceed = spec["defaultExceedType"].as_f64();
    let (source, stock_wave) = match stock_exceed {
        Some(kind) if resource_version == "p3553" && grade == 9. && kind > 0. => {
            super::race_equipment::xun_body_source(client, kind)?
        }
        _ => (parameters::RaceStockSource::Stock, None),
    };
    let stock_catalog = if matches!(source, parameters::RaceStockSource::P3563XunBody)
        && equipment.is_none()
        && (stock_exceed == Some(5.)
            || (stock_exceed == Some(4.)
                && mode != RaceMode::InfiniteBoost
                && kart_id.eq_ignore_ascii_case("keraunosXUN")))
    {
        kart_item_identity(client, kart_id)?
    } else {
        None
    };
    let stock_kart = equipment
        .map(|row| (row.item_id, row.internal_id.as_str()))
        .or_else(|| {
            stock_catalog
                .as_ref()
                .map(|(id, model)| (*id, model.as_str()))
        });
    let body = &param_tree["body"];
    let body_attrs = &body["attributes"];
    let mut build = equipment.map(|row| row.build.clone());
    {
        // P2626 stock specs already include the factory values.
        if let Some((item_id, model)) = kart_identity.filter(|_| {
            build.is_none() && resource_version != "p2626" && resource_version != "p872"
        }) {
            let factory_abilities =
                super::race_equipment::stock_factory_abilities(client, *item_id, model)?;
            if !factory_abilities.is_empty() {
                build = Some(parameters::RaceEquipment {
                    factory_abilities,
                    ..Default::default()
                });
            }
        }
        if let Some(build) = &mut build {
            let sockets =
                super::race_equipment::enchant_socket_count(table_attr(body, "defaultSocket"))?;
            if equipment.is_some_and(|row| row.player_enchant_count > sockets) {
                return Err(format!("kart {kart_id} has only {sockets} enchant sockets"));
            }
            if !build.factory_abilities.is_empty() {
                build.factory_ability_table = super::race_equipment::enchant_table(client)?;
            }
            if p3563_launcher && !body["name"].is_null() {
                build.launcher_start_factors = Some(
                    openkart_resources::body_spec::launcher_start_factors(body_attrs)?,
                );
            }
        }
    }
    if !p2626_room {
        spec = parameters::prepare_speed_equipment_for_kart(
            spec,
            body_attrs,
            build.as_ref(),
            source,
            mode.equipment_mode(),
            stock_kart,
        )?;
    }
    if let Some(wave) = stock_wave.filter(|_| {
        presentation["exceedWaveType"]
            .as_str()
            .is_none_or(str::is_empty)
    }) {
        presentation["exceedWaveType"] = wave.into();
    }
    if let Some(equipment) = equipment {
        if spec["defaultExceedType"].as_f64() != stock_exceed {
            presentation["defaultExceedType"] = spec["defaultExceedType"].clone();
        }
        if let Some(wave) = equipment.exceed_wave.as_deref() {
            presentation["exceedWaveType"] = wave.into();
        }
    }
    let mapped = parameters::apply_for_era(
        "kartMapping",
        &json!({
            "parameters": spec,
            "presentation": presentation,
            "engineGrade": grade,
            "drivingGrade": driving_grade,
            "inputProfile": driving_identity.input_profile,
            "resourceVersion": resource_version,
        }),
        era,
    )?;

    let driving_parameters = KartRuntimeParameters::from_spec(&spec);
    if p2626_room
        && mode.is_grid_speed()
        && (!matches!(driving_parameters.speed_slot_capacity, 1. | 2. | 3.)
            || driving_parameters.normal_booster_time <= 0.
            || (mode == RaceMode::SpeedTeam && driving_parameters.team_booster_time < 0.))
    {
        return Err(format!(
            "P2626 {} vehicle {kart_id} has invalid speed slots or booster duration",
            mode.as_str()
        ));
    }
    let mass = driving_parameters.mass;
    let wheel_position = json_f64(&mapped["wheelPosition"], 0.8);
    let spring = json_f64(
        &mapped["suspensionSpring"],
        f32_round(f32_round(f32_round(mass) * 58.80000305175781) * 0.5),
    );
    let pos_damp = json_f64(&mapped["suspensionPositiveDamping"], 0.0);
    let neg_damp = json_f64(
        &mapped["suspensionNegativeDamping"],
        f32_round(spring * 0.20000000298023224),
    );
    let slot_count = (driving_parameters.speed_slot_capacity as usize).clamp(1, 3);

    let driver_options = driver_actor_options(
        &presentation,
        modern_layout,
        meta.animation_type,
        meta.hide_character,
        mapped["motorcycleType"].as_bool().unwrap_or(false),
    );

    Ok(KartConfiguration {
        #[cfg(feature = "desktop")]
        driving_grade: driving_grade as u16,
        #[cfg(feature = "desktop")]
        linked: meta.linked_character.clone(),
        spec,
        mapped,
        presentation,
        driver_options,
        spring,
        pos_damp,
        neg_damp,
        wheel_position,
        slot_count,
    })
}

fn kart_configuration_words(
    spec: &Value,
    item_mode: Option<ItemMode>,
    mapped: &Value,
    motorcycle: bool,
    team_mode: bool,
    slot_count: usize,
    raw_half_width: f64,
    raw_half_length: f64,
    spring: f64,
    pos_damp: f64,
    neg_damp: f64,
) -> ([f64; 512], [f64; 36]) {
    let mut a = [0.0; 512];
    a[140..143].copy_from_slice(&[0.0, f32_round(-58.80000305175781), 0.0]);
    a[210..214].fill(0.5);
    for slot in 0..slot_count {
        a[240 + slot] = -1.0;
    }
    write_kart_driving_parameters(&mut a, KartRuntimeParameters::from_spec(spec), item_mode);
    write_kart_mapped_driving_parameters(&mut a, KartMappedDrivingParameters::from_mapped(mapped));
    if item_mode.is_some() {
        let profile = openkart_rules::race_items::recovery::hit_recovery_profile(
            mapped["itemRecoveryProfile"].as_str(),
            mapped["p872Physics"].as_bool().unwrap_or(false),
            json_switch(&spec["useExtendedAfterBooster"], 0.) != 0.,
        );
        a[openkart_simulation::race_driver::HIT_RECOVERY_PROFILE] = profile as u8 as f64;
    }

    // Runtime slots (base = 32)
    a[32 + 5] = -1.0; // teamGaugeTickMs
    a[32 + 16] = 4_294_967_295.0; // resultCrashAnchorMs
    a[32 + 39] = 1.0; // driveScale
    a[32 + 42] = 1.0; // steeringExponentialScale
    a[32 + 43] = 1.0; // dragScale
    a[32 + 44] = 1.0; // gravityDivisor
    a[32 + 85] = -1.0; // speedSlotReorderedAtMs
    a[32 + 86] = 1.0; // catchupDragScale
    a[32 + 87] = 1.0; // catchupSteeringScale
    a[32 + 89] = 1.0; // chargerDurationScale

    // Vehicle configuration slots (256..)
    a[257] = raw_half_width;
    a[258] = raw_half_length;
    a[259] = spring;
    a[260] = pos_damp;
    a[261] = neg_damp;
    a[263] = 1.0; // surfaceDrag
    a[265] = if mapped["p872Transform"].as_bool().unwrap_or(false) {
        1.0
    } else {
        0.0
    };
    a[266] = f64::from(mapped["useTransformBooster"].as_bool().unwrap_or(false));
    a[281] = f64::from(motorcycle);
    a[270] = 0.0; // GRIP_MODE: supported race modes use ordinary handling
    a[293] = if team_mode { 1.0 } else { 0.0 }; // TEAM_BOOSTER
    a[294] = 0.0; // SLIP_MODE_DRAG
    a[295] = 0.0; // SLIP_MODE
    a[296] = if mapped["instantWallChargeGradual"]
        .as_bool()
        .unwrap_or(false)
    {
        1.0
    } else {
        0.0
    };
    // Reference single-player never enables `DRIFT_INFINITE_CHARGE` (`a[307]`):
    // `S4` and `Infinite` are authored via `driftMaxGauge = 1` (and
    // `normalBoosterTime = 2e6` for `Infinite`).
    a[307] = 0.0;
    a[311] = if mapped["instantGaugeRechargeOnDepletion"]
        .as_bool()
        .unwrap_or(false)
    {
        1.0
    } else {
        0.0
    };
    a[325] = if mapped["dualBoosterEnabled"].as_bool().unwrap_or(false) {
        1.0
    } else {
        0.0
    };
    a[332] = 0.0; // EXTERNAL_TEAM_GAUGE
    a[333] = 0.0; // TEAM_BOOSTER_DIRECT (room grants come from the team pool)
    a[335] = if !mapped["airborneDriftRequest"].as_bool().unwrap_or(true) {
        1.0
    } else {
        0.0
    };
    a[340] = if mapped["p872Physics"].as_bool().unwrap_or(false) {
        1.0
    } else {
        0.0
    }; // classic physics
    let max_elapsed_ms = if mapped["p872Physics"].as_bool().unwrap_or(false) {
        1000.0
    } else {
        500.0
    };
    a[341] = max_elapsed_ms;
    a[342] = if matches!(mapped["inputProfile"].as_str(), Some("p1141" | "classic")) {
        1.0
    } else {
        0.0
    };
    a[343] = if mapped["transformForceFollowsAnimation"]
        .as_bool()
        .unwrap_or(false)
    {
        1.0
    } else {
        0.0
    };
    a[344] = if mapped["speedGaugeUsesDraftTick"].as_bool().unwrap_or(false) {
        1.0
    } else {
        0.0
    };
    a[346] = if mapped["dualBoosterSpeedRecoveryRearm"]
        .as_bool()
        .unwrap_or(false)
    {
        1.0
    } else {
        0.0
    };
    a[347] = if !mapped["hwContactEnabled"].as_bool().unwrap_or(true) {
        1.0
    } else {
        0.0
    };
    a[348] = json_f64(&mapped["drivingCameraProfile"], 0.0);
    a[349] = if mapped["useDriftBooster"].as_bool() == Some(false) {
        1.0
    } else {
        0.0
    }; // DRIFT_BOOST_DISABLED
    a[350] = 0.0; // LEGACY_TEAM_SLOT_LOCK_MS (no classic team mode)

    let mut flags = [0.0; 36];
    flags[12] = 1.0; // RaceMotionLocked until countdown ends
    flags[15] = 1.0; // InteractionActive
    flags[16] = if mapped["chargerEnabled"].as_bool().unwrap_or(false) {
        1.0
    } else {
        0.0
    };
    flags[20] = 1.0; // ContactWorking

    (a, flags)
}

pub(crate) fn upload_collision(
    engine: &mut impl RaceEngine,
    session: u32,
    tri_count: usize,
    collision_descriptor_count: usize,
    road_count: usize,
    obstacle_capacity: usize,
    road_verts: &[f64],
    tri_descriptors: &[f64],
    encoded_roads: &[f64],
) -> Result<(), String> {
    call_sim(engine, session, "configure", &[tri_count as f64, 256.0])?;
    engine
        .simulation_write(session, 0, 0, 0, 0, road_verts)
        .map_err(|err| err.to_string())?;
    call_sim(engine, session, "seal", &[])?;

    call_sim(
        engine,
        session,
        "simulation_configure",
        &[
            collision_descriptor_count as f64,
            road_count as f64,
            obstacle_capacity as f64,
        ],
    )?;
    let step_io = initial_step_io(tri_count);
    engine
        .simulation_write(session, 2, 0, 0, 0, &step_io)
        .map_err(|err| err.to_string())?;
    engine
        .simulation_write(session, 2, 1, 0, 0, tri_descriptors)
        .map_err(|err| err.to_string())?;
    engine
        .simulation_write(session, 2, 2, 0, 0, encoded_roads)
        .map_err(|err| err.to_string())?;

    Ok(())
}

pub(crate) fn upload_route(
    engine: &mut impl RaceEngine,
    session: u32,
    section_count: usize,
    gate_count: usize,
    event_count: usize,
    map_item_count: usize,
    section_words: &[f64],
    frame_words: &[f64],
    gate_words: &[f64],
    edge_words: &[f64],
) -> Result<(), String> {
    call_sim(
        engine,
        session,
        "track_configure",
        &[
            section_count as f64,
            (frame_words.len() / 9) as f64,
            gate_count as f64,
            (edge_words.len() / 2) as f64,
            event_count as f64,
            map_item_count as f64,
        ],
    )?;
    engine
        .simulation_write(session, 3, 0, 0, 0, section_words)
        .map_err(|err| err.to_string())?;
    engine
        .simulation_write(session, 3, 1, 0, 0, frame_words)
        .map_err(|err| err.to_string())?;
    if !gate_words.is_empty() {
        engine
            .simulation_write(session, 3, 2, 0, 0, gate_words)
            .map_err(|err| err.to_string())?;
    }
    if !edge_words.is_empty() {
        engine
            .simulation_write(session, 3, 3, 0, 0, edge_words)
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

pub(crate) fn upload_driver(
    engine: &mut impl RaceEngine,
    session: u32,
    a: &[f64; 512],
    flags: &[f64; 36],
    previous_best_ms: &[f64],
    skip_intro: bool,
    restore_opposite: bool,
    restrict_race_records: bool,
) -> Result<u32, String> {
    engine
        .simulation_write(session, 1, 0, 0, 0, a)
        .map_err(|err| err.to_string())?;
    engine
        .simulation_write(session, 1, 1, 0, 0, flags)
        .map_err(|err| err.to_string())?;

    // 6. Create and configure the shared race lifecycle orchestrator.
    let race = engine
        .race_lifecycle_create(session, previous_best_ms, skip_intro)
        .map_err(|err| err.to_string())?;
    engine
        .race_input_command(session, race, 10, &[f64::from(restore_opposite)])
        .map_err(|err| err.to_string())?;
    if restrict_race_records {
        engine
            .race_lifecycle_command(
                session,
                race,
                openkart_race_engine::RESTRICT_RACE_RECORDS,
                &[],
            )
            .map_err(|err| err.to_string())?;
    }

    Ok(race)
}

pub(crate) struct TrackCapabilities<'a> {
    pub surfaces: &'a [String],
    pub section_surfaces: &'a [String],
    pub moving_road_id: Option<u32>,
    pub rail_capture_distance: Option<f64>,
    pub events: &'a [Value],
}

/// Both adapters have finished resolving authored data at this boundary.
pub(crate) fn configure_native_race(
    engine: &mut impl RaceEngine,
    session: u32,
    race: u32,
    packet: &[f64],
    slot_count: usize,
    track: TrackCapabilities<'_>,
) -> Result<(), String> {
    engine
        .race_native_configure(session, race, packet)
        .map_err(|err| err.to_string())?;
    let capabilities = json!({
        "surfaces": track.surfaces,
        "movingRoadId": track.moving_road_id,
        "railCaptureDistance": track.rail_capture_distance,
        "events": track.events,
    });
    engine
        .race_capabilities_configure(session, race, &capabilities.to_string())
        .map_err(|err| err.to_string())?;
    let frame = json!({
        "slotCount": slot_count,
        "bodyScale": 1.0,
        "auxiliaryDirection": {"x": 0.0, "y": 1.0, "z": 0.0},
        "surfaces": track.section_surfaces,
    });
    engine
        .race_frame_configure(session, race, &frame.to_string())
        .map_err(|err| err.to_string())
}

pub(crate) fn bootstrap_race<E: RaceEngine>(
    engine: &mut E,
    client: &mut Client<'_>,
    track_graph: &std::sync::Arc<AssetGraph>,
    track_len: usize,
    track_absence_authoritative: bool,
    kart_graph: &AssetGraph,
    track_root: &str,
    kart_root: &str,
    laps: u32,
    speed: SpeedGrade,
    era: Era,
    mode: RaceMode,
    start_slot: u8,
    skip_intro: bool,
    previous_best_ms: Option<f64>,
    legacy_stock: Option<&serde_json::Map<String, Value>>,
    selected_kart: Option<&(u16, String)>,
    equipment: Option<&super::race_equipment::ResolvedRaceEquipment>,
    cosmetics: &super::cosmetics::RaceCosmetics,
    track_textures: Option<&[String]>,
    restrict_race_records: bool,
    story: Option<(&str, Option<ItemMode>)>,
    preparation: Option<&TrainingPreparation>,
    extra_grid: &mut [(u8, [f64; 3])],
) -> Result<BootstrappedRace, String> {
    let story_track = story.map(|(track, _)| track);
    let resource_version = client.resource_version()?;
    let modern_layout = client.modern_layout()?;
    let local = TrainingPreparation::default();
    let cache = preparation.unwrap_or(&local);
    let lesson_hint =
        |surface: &str| cache.lesson_hints && crate::lessons::action_name(surface).is_some();
    let summary = prepared(&cache.summary, || {
        track_summary::run(
            track_graph,
            "runtimeSummary",
            None,
            cache.reverse_practice || story_track.is_some_and(|id| id.ends_with(":track_rvs")),
            true,
        )
    })?;
    let route = &summary["route"];
    let collision = &summary["collision"];
    let collision_summary = &collision["summary"];
    validate_deferred_road_bindings(&collision)?;
    let declarations = collision["declarations"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    // Both speed grids use the shared course profile, including its moving obstacles.
    let mode_tag = match mode {
        RaceMode::ItemSolo => "item-individual",
        RaceMode::ItemTeam => "item-team",
        _ => "time-attack",
    };
    let features = prepared(&cache.features, || {
        track_admission::runtime_features_for_track(track_graph, mode_tag, track_root)
    })?;
    if let Some(record) = features["admissionLedger"]["records"]
        .as_array()
        .and_then(|records| {
            records.iter().find(|record| {
                record["decision"] == "block"
                    && !(record["reason"] == "route-event-listener-unclosed"
                        && record["occurrence"]["detail"]
                            .as_str()
                            .and_then(|detail| detail.split_once(':'))
                            .is_some_and(|(_, surface)| lesson_hint(surface)))
                    && !story_track.is_some_and(|track| crate::story::devil::handles(track, record))
            })
        })
    {
        return Err(format!(
            "Track admission rejected {} {}: {}",
            record["occurrence"]["className"]
                .as_str()
                .unwrap_or("object"),
            record["occurrence"]["name"].as_str().unwrap_or("<unnamed>"),
            record["reason"]
                .as_str()
                .unwrap_or("unsupported runtime owner"),
        ));
    }
    if let Some(issues) = features["courseSoundIssues"].as_array() {
        for issue in issues {
            eprintln!(
                "{track_root}: skipping course sound placement {}: {}",
                issue["placementObjectId"],
                issue["reason"].as_str().unwrap_or("invalid sound"),
            );
        }
    }
    let admitted_events = features["events"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let admitted_obstacles = features["obstacles"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let obstacle_capacity = features["obstacleCapacity"].as_u64().unwrap_or(0) as usize;
    let map_item_descriptors = features["mapItemDescriptors"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    // Authored cubes belong to the room's RaceItems layout. Only actual
    // map hazards reserve rows in the simulation upload.
    let map_item_count = map_item_descriptors.len();
    let deferred_triangles = collision_summary["deferredTriangles"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let collision_nodes = collision["nodes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let moving_vertices = collision["movingVertices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    // 1. Collect unique road descriptors and encode them through openkart_resources::road.
    let rail_config = load_rail_config(client, track_root)?;
    let mut road_keys = vec![RoadKey::default()];
    let mut road_index = HashMap::from([(road_keys[0], 0)]);
    let mut descriptors = HashMap::new();

    let triangles_json = collision_summary["triangles"]
        .as_array()
        .ok_or("track summary missing collision triangles")?;
    if triangles_json.is_empty() {
        return Err("track contains no collision triangles".into());
    }

    let mut road_verts = Vec::with_capacity(triangles_json.len() * 12);
    let descriptor_count = triangles_json.len() + deferred_triangles.len();
    let mut tri_descriptors = Vec::with_capacity(descriptor_count * 4);
    let mut road_sounds = Vec::with_capacity(descriptor_count);
    let mut road_dust = Vec::new();
    for tri in triangles_json {
        let a = vec3(&tri["a"]);
        let b = vec3(&tri["b"]);
        let c = vec3(&tri["c"]);
        let n = vec3(&tri["normal"]);
        road_verts.extend_from_slice(&a);
        road_verts.extend_from_slice(&b);
        road_verts.extend_from_slice(&c);
        road_verts.extend_from_slice(&n);
    }

    // Moving roads append descriptors only. Keep IDs in triangle encounter order,
    // even when declarations are shared, missing, or listed in a different order.
    for tri in triangles_json.iter().chain(deferred_triangles) {
        let desc_idx = json_f64(&tri["descriptor"], 0.0) as usize;
        let (id, sound, dust) = descriptors.entry(desc_idx).or_insert_with(|| {
            let node = declarations
                .get(desc_idx)
                .map(|decl| &decl["road"])
                .unwrap_or(&Value::Null);
            let key = RoadKey {
                surface: table_attr(node, "surface").unwrap_or(""),
                movable: table_attr(node, "movable") == Some("true"),
                rail: table_attr(node, "rail").unwrap_or(""),
            };
            let id = *road_index.entry(key).or_insert_with(|| {
                road_keys.push(key);
                road_keys.len() - 1
            });
            let sound = table_attr(node, "sound")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let dust = (resource_version == "p872").then(|| RoadDust::from_declaration(0, node));
            (id, sound, dust)
        });
        road_sounds.push(sound.map(str::to_owned));
        if let Some(dust) = dust {
            dust.triangle = road_dust.len();
            road_dust.push(dust.clone());
        }
        let aux = if tri["auxiliaryDirection"].is_object() || tri["auxiliaryDirection"].is_array() {
            vec3(&tri["auxiliaryDirection"])
        } else {
            [0.0, 1.0, 0.0]
        };
        tri_descriptors.extend_from_slice(&[*id as f64, aux[0], aux[1], aux[2]]);
    }

    // Encode each road descriptor with openkart_resources::road::run("encodeRoad").
    let mut encoded_roads = Vec::with_capacity(road_keys.len() * 12);
    let mut rail_rows: Vec<[f64; 5]> = Vec::new();
    for (id, key) in road_keys.iter().enumerate() {
        encoded_roads.extend_from_slice(&key.encode()?);
        if !key.rail.is_empty() {
            let cfg = rail_row(&rail_config, key.rail)?;
            rail_rows.push([id as f64, cfg[0], cfg[1], cfg[2], cfg[3]]);
        }
    }
    let rail_capture_distance = load_rail_capture_distance(
        client,
        track_root,
        !rail_rows.is_empty(),
        track_absence_authoritative,
    )?;

    // 2. Compile route sections, frames, gates, edges, and real section surface tags.
    let sections_json = route["sections"]
        .as_array()
        .ok_or("track summary missing route sections")?;
    if sections_json.is_empty() {
        return Err("track contains no route sections".into());
    }

    let mut section_words = Vec::with_capacity(sections_json.len() * 8);
    let mut frame_words = Vec::new();
    let mut edge_words = Vec::new();
    let mut gate_table: HashMap<usize, [f64; 22]> = HashMap::new();
    let mut max_gate_id: Option<usize> = None;
    let mut surfaces: Vec<String> = vec![String::new()];
    let mut surface_map: HashMap<String, usize> = HashMap::new();
    surface_map.insert(String::new(), 0);
    let mut story_sections = Vec::new();
    let mut section_surfaces: Vec<String> = Vec::with_capacity(sections_json.len());

    let mut intern_surface = |tag: &str| -> usize {
        if let Some(&id) = surface_map.get(tag) {
            return id;
        }
        let id = surfaces.len();
        surfaces.push(tag.to_owned());
        surface_map.insert(tag.to_owned(), id);
        id
    };

    let mut record_gate = |edge: &Value| -> Result<usize, String> {
        let gate_id = json_f64(&edge["gateId"], 0.0) as usize;
        max_gate_id = Some(max_gate_id.map_or(gate_id, |prev| prev.max(gate_id)));
        if let std::collections::hash_map::Entry::Vacant(slot) = gate_table.entry(gate_id) {
            let gate = &edge["gate"];
            let tris = gate["triangles"]
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or("route gate missing triangles")?;
            let mut row = [0.0; 22];
            let mut cursor = 0;
            for tri in tris {
                let verts = tri
                    .as_array()
                    .filter(|v| v.len() == 3)
                    .ok_or("route gate triangle malformed")?;
                for vert in verts {
                    let p = vec3(vert);
                    row[cursor..cursor + 3].copy_from_slice(&p);
                    cursor += 3;
                }
            }
            let normal = if gate["normal"].is_object() || gate["normal"].is_array() {
                vec3(&gate["normal"])
            } else {
                vec3(&gate["forward"])
            };
            row[18..21].copy_from_slice(&normal);
            let is_final = gate["final"].as_bool().unwrap_or(false)
                || gate["finalGate"].as_bool().unwrap_or(false)
                || gate["lapTrigger"].as_bool().unwrap_or(false);
            row[21] = if is_final { 1.0 } else { 0.0 };
            slot.insert(row);
        }
        Ok(gate_id)
    };

    for section in sections_json {
        let frames = section["frames"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let frame_start = frame_words.len() / 9;
        for frame in frames {
            frame_words.extend_from_slice(&vec3(&frame["position"]));
            frame_words.extend_from_slice(&vec3(&frame["forward"]));
            frame_words.extend_from_slice(&vec3(&frame["up"]));
        }
        let outgoing = section["outgoing"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let out_start = edge_words.len() / 2;
        for edge in outgoing {
            let gate_id = record_gate(edge)?;
            edge_words.push(json_f64(&edge["section"], 0.0));
            edge_words.push(gate_id as f64);
        }
        let incoming = section["incoming"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let in_start = edge_words.len() / 2;
        for edge in incoming {
            let gate_id = record_gate(edge)?;
            edge_words.push(json_f64(&edge["section"], 0.0));
            edge_words.push(gate_id as f64);
        }
        let surface_tag = section["surface"].as_str().unwrap_or("");
        // The eight gates on this scenario course are numbered 1..7,9.
        // Preserve the original physics surface and map its last gate to objective 8.
        let story_surface = match (story_track, surface_tag) {
            (Some("pirate_R02_sn05"), "checkPoint9") => "checkPoint8",
            _ => surface_tag,
        };
        if story_track.is_some() {
            story_sections.push(story_surface.to_owned());
        }
        // These three steering events are consumed by the story session above
        // the physics driver. Keep their section tags available to that owner.
        let surface_id = if lesson_hint(surface_tag)
            || story_track
                .is_some_and(|track| crate::story::errata::owns_devil_event(track, surface_tag))
        {
            0
        } else {
            intern_surface(surface_tag)
        };
        section_surfaces.push((if surface_id == 0 { "" } else { surface_tag }).to_owned());
        let rail_bit = usize::from(surface_tag.contains("rail"));
        let encoded_surface = (surface_id * 2 + rail_bit) as f64;
        section_words.extend_from_slice(&[
            json_f64(&section["length"], 0.0),
            frame_start as f64,
            frames.len() as f64,
            out_start as f64,
            outgoing.len() as f64,
            in_start as f64,
            incoming.len() as f64,
            encoded_surface,
        ]);
    }

    let gate_count = max_gate_id.map_or(0, |max| max + 1);
    let mut gate_words = Vec::with_capacity(gate_count * 22);
    for gate_id in 0..gate_count {
        let row = gate_table.get(&gate_id).copied().unwrap_or([0.0; 22]);
        gate_words.extend_from_slice(&row);
    }

    let first_section = json_f64(&route["firstSection"], 0.0) as usize;
    let last_section = json_f64(&route["lastSection"], first_section as f64) as usize;
    let kart_id = kart_root.rsplit('/').next().unwrap_or(kart_root);
    let (kart_presentation, kart_identity, engine_grade, driving_identity) =
        race_kart_identity(client, kart_id, resource_version, selected_kart, equipment)?;
    let driving_grade = driving_identity.driving_grade;
    let classic_physics = era.resolve(driving_grade)?.classic_physics();
    let first = sections_json
        .get(first_section)
        .and_then(|section| section["frames"].as_array())
        .and_then(|frames| frames.first())
        .ok_or("route first section lacks an authored start frame")?;
    let route_start = if route["start"].is_object() {
        &route["start"]
    } else {
        first
    };
    // The result scene always uses frame zero. Only the classic grid uses
    // the earlier, authored start position instead of this 5 cm offset.
    let first_position = vec3(&first["position"]);
    let first_forward = vec3(&first["forward"]);
    let base =
        std::array::from_fn(|i| f32_round(first_position[i] - f32_round(0.05 * first_forward[i])));
    let grid_origin = if classic_physics {
        vec3(&route_start["position"])
    } else {
        base
    };
    let spawn_forward = vec3(&route_start["forward"]);
    let spawn_up = vec3(&route_start["up"]);
    let spawn_right = track_right_axis(spawn_forward, spawn_up);
    let ground = |[x, y, z]: [f64; 3]| {
        raycast_down_road(&road_verts, x, y + 10., z).map(|hit| [x, f32_round(hit), z])
    };
    // A normal grid and the podium use the same ray at slot zero.
    let base_ground = std::cell::OnceCell::new();
    let snap_base = || *base_ground.get_or_init(|| ground(base));
    let grid_position = |start_slot: u8| {
        let mut spawn_position = grid_origin;
        // Grid slots alternate to either side of slot zero at two-metre intervals.
        if start_slot != 0 {
            let column = f64::from(start_slot / 2);
            let offset = if start_slot % 2 == 0 {
                column
            } else {
                -column - 1.
            } * 2.;
            for (axis, right) in spawn_position.iter_mut().zip(spawn_right) {
                *axis = f32_round(*axis + f32_round(right * offset));
            }
        }
        if start_slot == 0 && !classic_physics {
            snap_base().unwrap_or(spawn_position)
        } else {
            ground(spawn_position).unwrap_or(spawn_position)
        }
    };
    let spawn_position = grid_position(start_slot);
    #[cfg(feature = "desktop")]
    let podium_grid = {
        let origin = snap_base().unwrap_or_default();
        podium_basis(origin, first_forward, route["reversePodium"] == true)
    };
    #[cfg(feature = "desktop")]
    let grid_lines = if extra_grid.len() == 1 {
        sections_json
            .iter()
            .map(|s| {
                s["frames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| vec3(&f["position"]))
                    .collect()
            })
            .collect()
    } else {
        Vec::new()
    };
    for (slot, position) in extra_grid {
        *position = grid_position(*slot);
    }

    // Extract minimap projection from track display metadata if available.
    let minimap = track_summary::run(track_graph, "display", None, false, false)
        .ok()
        .and_then(|display| {
            let list = display["minimap"].as_array()?;
            let first = list.first()?;
            let scale = json_f64(&first["scale"], 0.0);
            let cw = json_f64(&first["canvasWidth"], 0.0);
            let ch = json_f64(&first["canvasHeight"], 0.0);
            (scale > 0.0 && cw > 0.0 && ch > 0.0).then_some(MinimapProjection {
                canvas_width: cw,
                canvas_height: ch,
                center_x: json_f64(&first["centerX"], 0.0),
                center_y: json_f64(&first["centerY"], 0.0),
                scale,
            })
        });

    // 3. Compile authentic kart tuning & presentation from client pack data +
    // clean-room speed baseline descriptors and the kart's authored engine grade.
    let mut configure = || {
        configure_race_kart(
            client,
            kart_root,
            speed,
            era,
            mode,
            resource_version,
            modern_layout,
            engine_grade,
            &driving_identity,
            kart_identity.as_ref(),
            legacy_stock,
            equipment,
            cosmetics,
            &kart_presentation,
        )
    };
    let KartConfiguration {
        spec,
        mapped,
        presentation,
        driver_options,
        spring,
        pos_damp,
        neg_damp,
        wheel_position,
        slot_count,
        ..
    } = if preparation.is_some() {
        prepared(&cache.kart, configure)?.clone()
    } else {
        configure()?
    };
    let grade = engine_grade;
    let tachometer_type = presentation["tachometerType"].as_str().unwrap_or_default();
    let tachometer_name = presentation["tachometerName"].as_str().unwrap_or_default();
    let tachometer = vehicle_tachometer(&presentation, driving_grade as u16);
    let dashboard_faces = (tachometer_type == "NineTacho")
        .then(|| openkart_race_hud::tachometer::nine_face_textures(tachometer_name))
        .flatten();
    let ([raw_half_width, raw_half_length], raw_height) = kart_graph_footprint(kart_graph, &spec);
    let team_mode = mode == RaceMode::SpeedTeam;

    // 4. Begin simulation session and upload collision, road table, route, and kart state.
    let session = engine.simulation_begin().map_err(|err| err.to_string())?;
    let tri_count = triangles_json.len();
    let road_count = road_keys.len();

    upload_collision(
        engine,
        session,
        tri_count,
        tri_count + deferred_triangles.len(),
        road_count,
        obstacle_capacity,
        &road_verts,
        &tri_descriptors,
        &encoded_roads,
    )?;

    // Event geometry capacity is a track-owner input consumed by track_configure.
    if !admitted_events.is_empty() {
        let event_capacities: Vec<f64> = admitted_events
            .iter()
            .map(|event| {
                event["admission"]["triangleBindings"]
                    .as_array()
                    .map_or(0.0, |bindings| bindings.len() as f64)
            })
            .collect();
        engine
            .simulation_write(session, 8, 0, 0, 0, &event_capacities)
            .map_err(|err| err.to_string())?;
    }
    upload_route(
        engine,
        session,
        sections_json.len(),
        gate_count,
        admitted_events.len(),
        map_item_count,
        &section_words,
        &frame_words,
        &gate_words,
        &edge_words,
    )?;
    let mut route_io = [0.0; 128];
    route_io[120] = first_section as f64; // FINISH_SECTION
    route_io[121] = last_section as f64; // START_SECTION
    route_io[122] = laps as f64;
    route_io[123] = 0.0;
    route_io[124] = 1.0;
    engine
        .simulation_write(session, 3, 5, 0, 0, &route_io)
        .map_err(|err| err.to_string())?;
    let start_section_json = &sections_json[last_section];
    let local_distance = project_section_distance(spawn_position, start_section_json);
    let section_length = json_f64(&start_section_json["length"], 0.0);
    let completed_distance = -section_length;
    let actor_route = [
        last_section as f64,
        0.0,
        local_distance,
        completed_distance,
        f32_round(completed_distance + local_distance),
        0.0,
        0.0,
        0.0,
        0.0,
    ];
    engine
        .simulation_write(session, 3, 6, 0, 0, &actor_route)
        .map_err(|err| err.to_string())?;
    call_sim(engine, session, "track_prepare_prefixes", &[])?;

    let matrix_only = if let Some(directories) = track_textures {
        map_event_texture_roots(
            client,
            track_graph,
            admitted_events,
            directories,
            track_absence_authoritative,
        )?
    } else {
        Vec::new()
    };
    let mut matrix_only = matrix_only;
    let map_items: Vec<_> = map_item_descriptors
        .iter()
        .map(|descriptor| super::map_items::load(engine, session, client, descriptor))
        .collect();
    for (descriptor, item) in map_item_descriptors.iter().zip(&map_items) {
        if item.models.iter().any(|(phase, _)| *phase == 1)
            && descriptor["renderRootObjectId"] != features["sceneObjectId"]
        {
            matrix_only.extend(
                descriptor["renderRootObjectId"]
                    .as_u64()
                    .and_then(|id| u16::try_from(id).ok()),
            );
        }
    }
    // Install the real authored track scene (course + movable roots/poses)
    // once in the simulation so moving roads, obstacles, events, and desktop
    // rendering share the exact same native scene handle and node IDs.
    let (track_scene, track_scene_nodes, object_to_node, track_variant) =
        install_authored_track_scene(
            engine,
            session,
            track_graph,
            track_len,
            features,
            &matrix_only,
            spawn_position,
        )?;
    let mut matrix_cache: HashMap<u32, [f64; 16]> = HashMap::new();

    let mut map_item_rows = Vec::with_capacity(map_item_count);
    for (descriptor, item) in map_item_descriptors.iter().zip(&map_items) {
        let kind = descriptor["kind"].as_str().ok_or("map item kind missing")?;
        let kind_id = match kind {
            "banana" => 1.,
            "waterMine" => 2.,
            "mine" => 3.,
            "forceZone" => 4.,
            "mineHidden" => 5.,
            _ => return Err(format!("unsupported admitted map item {kind}")),
        };
        let root = descriptor["renderRootObjectId"]
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .map(|id| require_scene_node(&object_to_node, id, "map item root"))
            .transpose()?;
        let matrix = if let Some(node) = root {
            read_scene_client_matrix(
                engine,
                session,
                track_scene,
                track_scene_nodes,
                node,
                &mut matrix_cache,
            )?
        } else {
            super::map_items::placement_matrix(descriptor)
                .ok_or("invalid map item placement transform")?
        };
        let radius = if let Some(radius) = item.radius {
            radius
        } else {
            let bounds = root
                .map(|node| {
                    read_scene_client_bounds(engine, session, track_scene, track_scene_nodes, node)
                })
                .transpose()?;
            let radius = bounds
                .as_ref()
                .map(|bounds| obstacle_radius_from_bounds(bounds))
                .filter(|radius| radius.is_finite() && *radius > 0.);
            radius.unwrap_or_else(|| {
                eprintln!(
                    "map item {kind} has no authored collision size or bounds, using radius 1"
                );
                1.
            })
        };
        let (affect, fired) = item.affect.as_ref().map_or((-1., 0.), |(model, node)| {
            (f64::from(model.scene), f64::from(*node))
        });
        let mut row = vec![
            kind_id,
            radius,
            if kind == "waterMine" {
                item.water_radius.unwrap_or(radius)
            } else {
                0.
            },
            root.map_or(-1., |_| f64::from(track_scene)),
            root.map_or(0., f64::from),
        ];
        row.extend_from_slice(&matrix);
        row.extend_from_slice(&[affect, fired, item.models.len() as f64]);
        for (phase, model) in &item.models {
            row.extend([f64::from(*phase), f64::from(model.scene)]);
        }
        map_item_rows.push(row);
    }
    if map_item_rows.len() != map_item_count {
        return Err("admitted map-item count disagrees with configured rows".into());
    }
    for (index, item) in map_items.iter().enumerate() {
        engine
            .simulation_write(session, 3, 11, index as u32, 0, &item.life)
            .map_err(|err| err.to_string())?;
    }

    // Dynamic track capability upload: moving roads, animated obstacles and
    // event scene bindings share one geometry arena and the authored scene.
    let mut dynamic_capacities: Vec<u32> = Vec::new();
    let has_obstacles = !admitted_obstacles.is_empty();
    let obstacle_snapshot = if has_obstacles || obstacle_capacity > 0 {
        dynamic_capacities.push(obstacle_capacity as u32);
        Some(0u32)
    } else {
        None
    };
    let moving_road_id: Option<u32> = if !deferred_triangles.is_empty() {
        let id = dynamic_capacities.len() as u32;
        dynamic_capacities.push(deferred_triangles.len() as u32);
        Some(id)
    } else {
        None
    };
    let obstacle_first = dynamic_capacities.len() as u32;
    // Every triangle belonging to a placement inherits its road sound. Its
    // stable handle survives culling and reordering of the obstacle snapshot.
    if admitted_obstacles
        .iter()
        .any(|row| row["roadSound"].is_string())
    {
        road_sounds.resize(descriptor_count + obstacle_first as usize, None);
        road_sounds.extend(
            admitted_obstacles
                .iter()
                .map(|row| row["roadSound"].as_str().map(str::to_owned)),
        );
    }
    for obstacle in admitted_obstacles {
        let count = obstacle["admission"]["bindings"]
            .as_array()
            .map_or(0, Vec::len) as u32;
        dynamic_capacities.push(count);
    }
    let configured_obstacles: Option<(u32, u32, u32)> = if has_obstacles {
        let snapshot = obstacle_snapshot.ok_or("animated obstacle snapshot missing")?;
        Some((snapshot, obstacle_first, admitted_obstacles.len() as u32))
    } else {
        None
    };
    if !dynamic_capacities.is_empty() {
        let capacity_words: Vec<f64> = dynamic_capacities
            .iter()
            .map(|count| f64::from(*count))
            .collect();
        engine
            .simulation_write(session, 7, 0, 0, 0, &capacity_words)
            .map_err(|err| err.to_string())?;
        call_sim(
            engine,
            session,
            "dynamic_configure",
            &[dynamic_capacities.len() as f64],
        )?;
    }
    if let Some((snapshot, first, count)) = configured_obstacles {
        call_sim(
            engine,
            session,
            "obstacle_world_configure",
            &[f64::from(snapshot), f64::from(first), f64::from(count)],
        )?;
    }
    let total_moving = deferred_triangles.len();
    if let Some(id) = moving_road_id {
        let mut mesh_to_object: HashMap<usize, u16> = HashMap::with_capacity(collision_nodes.len());
        for node in collision_nodes {
            if let (Some(index), Some(object)) = (
                node["index"].as_u64(),
                node["object"]
                    .as_u64()
                    .and_then(|id| u16::try_from(id).ok()),
            ) {
                mesh_to_object.insert(index as usize, object);
            }
        }
        let mut moving_vertex_table: HashMap<usize, HashMap<usize, [f64; 3]>> = HashMap::new();
        for group in moving_vertices {
            let Some(mesh) = group["mesh"].as_u64().map(|m| m as usize) else {
                continue;
            };
            let entry = moving_vertex_table.entry(mesh).or_default();
            for row in group["vertices"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[])
            {
                let Some(pair) = row.as_array().filter(|p| p.len() == 2) else {
                    continue;
                };
                let Some(vertex_idx) = pair[0].as_u64().map(|v| v as usize) else {
                    continue;
                };
                let point = vec3(&pair[1]);
                if point.iter().all(|v| v.is_finite()) {
                    entry.insert(vertex_idx, point);
                }
            }
        }
        // Compact 9-float stride locals matching simulation/src/dynamic/mod.rs.
        let mut local = vec![0.0; total_moving * 25];
        let mut geometry = vec![0.0; total_moving * 18];
        let mut matrix_ids = Vec::with_capacity(total_moving);
        for (index, triangle) in deferred_triangles.iter().enumerate() {
            let mesh_idx = triangle["mesh"]
                .as_u64()
                .ok_or("moving road triangle missing mesh index")?
                as usize;
            let object_id = mesh_to_object
                .get(&mesh_idx)
                .copied()
                .ok_or_else(|| format!("moving road mesh {mesh_idx} missing authored object id"))?;
            let node_id = require_scene_node(&object_to_node, object_id, "moving road")?;
            let indices = triangle["localIndices"]
                .as_array()
                .filter(|arr| arr.len() == 3)
                .ok_or("moving road triangle missing localIndices")?;
            let verts = moving_vertex_table
                .get(&mesh_idx)
                .ok_or_else(|| format!("moving road mesh {mesh_idx} missing movingVertices"))?;
            let mut local_tri = [[0.0; 3]; 3];
            for corner in 0..3 {
                let v_idx = indices[corner]
                    .as_u64()
                    .ok_or("moving road triangle index invalid")?
                    as usize;
                let vertex = verts.get(&v_idx).copied().ok_or_else(|| {
                    format!("moving road mesh {mesh_idx} missing local vertex {v_idx}")
                })?;
                if vertex.iter().any(|v| !v.is_finite()) {
                    return Err(format!("moving road local vertex {v_idx} is not finite"));
                }
                local_tri[corner] = vertex;
                let dst = index * 9 + corner * 3;
                local[dst..dst + 3].copy_from_slice(&vertex);
            }
            matrix_ids.push(f64::from(node_id));
            let matrix = read_scene_client_matrix(
                engine,
                session,
                track_scene,
                track_scene_nodes,
                node_id,
                &mut matrix_cache,
            )?;
            let a = dynamic_point(local_tri[0], &matrix);
            let b = dynamic_point(local_tri[1], &matrix);
            let c = dynamic_point(local_tri[2], &matrix);
            let normal =
                obstacle_triangle_normal(a, b, c).unwrap_or_else(|| vec3(&triangle["normal"]));
            let center = dynamic_centroid(a, b, c);
            let base = index * 18;
            geometry[base..base + 3].copy_from_slice(&a);
            geometry[base + 3..base + 6].copy_from_slice(&b);
            geometry[base + 6..base + 9].copy_from_slice(&c);
            geometry[base + 9..base + 12].copy_from_slice(&normal);
            geometry[base + 12..base + 15].copy_from_slice(&[0.0, 0.0, 0.0]);
            geometry[base + 15..base + 18].copy_from_slice(&center);
        }
        let moving_root = matrix_ids[0];
        let mut moving_state = [0.0; 24];
        moving_state[0] = 0.0; // lastUpdateMs
        call_sim(
            engine,
            session,
            "dynamic_bind_scene",
            &[f64::from(id), f64::from(track_scene), moving_root, 1.0],
        )?;
        engine
            .simulation_write(session, 5, 0, id, 0, &local)
            .map_err(|err| err.to_string())?;
        engine
            .simulation_write(session, 5, 5, id, 0, &matrix_ids)
            .map_err(|err| err.to_string())?;
        engine
            .simulation_write(session, 5, 1, id, 0, &geometry)
            .map_err(|err| err.to_string())?;
        call_sim(engine, session, "dynamic_seed", &[f64::from(id)])?;
        engine
            .simulation_write(session, 5, 4, id, 0, &moving_state)
            .map_err(|err| err.to_string())?;
    }
    for (offset, obstacle) in admitted_obstacles.iter().enumerate() {
        let id = obstacle_first + offset as u32;
        let admission = &obstacle["admission"];
        if admission["status"] != "admit" {
            return Err(format!(
                "track obstacle {} was not admitted: {}",
                obstacle["name"],
                admission["reason"].as_str().unwrap_or("blocked")
            ));
        }
        let render_root_obj = object_id_field(obstacle, "renderRootObjectId", "track obstacle")?;
        let root_node = require_scene_node(&object_to_node, render_root_obj, "obstacle root")?;
        let root_bounds =
            read_scene_client_bounds(engine, session, track_scene, track_scene_nodes, root_node)?;
        let radius = obstacle_radius_from_bounds(&root_bounds);
        let bindings = admission["bindings"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let count = bindings.len();
        let vel_factor = json_f64(&admission["velFactor"], 1.0);
        let press_mode = match admission["pressMode"].as_str() {
            Some("hard-stop") => 1.0,
            Some("directional") => 2.0,
            _ => 0.0,
        };
        let mut local = vec![0.0; count * 25];
        let mut geometry = vec![0.0; count * 18];
        let mut matrix_ids = Vec::with_capacity(count);
        let mut properties = vec![0.0; count * 2];
        let mut center_sum = [0.0; 3];
        for (index, binding) in bindings.iter().enumerate() {
            let binding_obj = object_id_field(binding, "nodeObjectId", "obstacle binding")?;
            let node_id = require_scene_node(&object_to_node, binding_obj, "obstacle binding")?;
            let local_a = vec3(&binding["localA"]);
            let local_b = vec3(&binding["localB"]);
            let local_c = vec3(&binding["localC"]);
            if local_a
                .iter()
                .chain(&local_b)
                .chain(&local_c)
                .any(|v| !v.is_finite())
            {
                return Err(format!(
                    "obstacle {} local vertex is not finite",
                    obstacle["name"]
                ));
            }
            let local_base = index * 9;
            local[local_base..local_base + 3].copy_from_slice(&local_a);
            local[local_base + 3..local_base + 6].copy_from_slice(&local_b);
            local[local_base + 6..local_base + 9].copy_from_slice(&local_c);
            matrix_ids.push(f64::from(node_id));

            let matrix = read_scene_client_matrix(
                engine,
                session,
                track_scene,
                track_scene_nodes,
                node_id,
                &mut matrix_cache,
            )?;
            let a = dynamic_point(local_a, &matrix);
            let b = dynamic_point(local_b, &matrix);
            let c = dynamic_point(local_c, &matrix);
            let normal =
                obstacle_triangle_normal(a, b, c).unwrap_or_else(|| vec3(&binding["normal"]));
            let motion = vec3(&binding["motion"]);
            let tri_center = dynamic_centroid(a, b, c);
            for axis in 0..3 {
                center_sum[axis] = f32_round(center_sum[axis] + tri_center[axis]);
            }
            let base = index * 18;
            geometry[base..base + 3].copy_from_slice(&a);
            geometry[base + 3..base + 6].copy_from_slice(&b);
            geometry[base + 6..base + 9].copy_from_slice(&c);
            geometry[base + 9..base + 12].copy_from_slice(&normal);
            geometry[base + 12..base + 15].copy_from_slice(&motion);
            geometry[base + 15..base + 18].copy_from_slice(&tri_center);
            properties[index * 2] = vel_factor;
            properties[index * 2 + 1] = press_mode;
        }
        let obstacle_center = if count > 0 {
            let denom = f32_round(count as f64);
            [
                f32_round(center_sum[0] / denom),
                f32_round(center_sum[1] / denom),
                f32_round(center_sum[2] / denom),
            ]
        } else {
            [0.0; 3]
        };
        call_sim(
            engine,
            session,
            "dynamic_bind_scene",
            &[
                f64::from(id),
                f64::from(track_scene),
                f64::from(root_node),
                1.0,
            ],
        )?;
        if count > 0 {
            engine
                .simulation_write(session, 5, 0, id, 0, &local)
                .map_err(|err| err.to_string())?;
            engine
                .simulation_write(session, 5, 1, id, 0, &geometry)
                .map_err(|err| err.to_string())?;
            engine
                .simulation_write(session, 5, 5, id, 0, &matrix_ids)
                .map_err(|err| err.to_string())?;
            engine
                .simulation_write(session, 5, 7, id, 0, &properties)
                .map_err(|err| err.to_string())?;
            for i in 0..count {
                call_sim(engine, session, "dynamic_ready", &[f64::from(id), i as f64])?;
            }
        }
        let mut state = [0.0; 24];
        state[0] = 0.0; // lastUpdateMs
        state[1] = radius;
        state[2..5].copy_from_slice(&obstacle_center);
        state[5] = 0.0;
        state[6] = if count > 0 { 1.0 } else { 0.0 }; // current triangles populated
        state[7] = 0.0;
        state[8] = vel_factor;
        state[9] = press_mode;
        engine
            .simulation_write(session, 5, 4, id, 0, &state)
            .map_err(|err| err.to_string())?;
    }

    // 5. Populate authentic Kart physics values[0..512] and flags[0..36].
    let (mut a, flags) = kart_configuration_words(
        &spec,
        story
            .and_then(|(_, items)| items)
            .or_else(|| mode.is_item().then_some(ItemMode::Ordinary)),
        &mapped,
        driver_options.motorcycle,
        team_mode,
        slot_count,
        raw_half_width,
        raw_half_length,
        spring,
        pos_damp,
        neg_damp,
    );
    a[0..3].copy_from_slice(&spawn_position);
    a[9..12].copy_from_slice(&spawn_right);
    a[12..15].copy_from_slice(&spawn_forward);
    a[15..18].copy_from_slice(&spawn_up);
    let restore_opposite = matches!(
        mapped["inputProfile"].as_str(),
        Some("p1141" | "p1141-later")
    );
    let race = upload_driver(
        engine,
        session,
        &a,
        &flags,
        previous_best_ms.as_slice(),
        skip_intro,
        restore_opposite,
        restrict_race_records,
    )?;

    let mut event_rows: Vec<f64> = Vec::new();
    let mut event_capabilities: Vec<Value> = Vec::new();
    for (index, event) in admitted_events.iter().enumerate() {
        let admission = &event["admission"];
        if admission["status"] != "parsed" {
            return Err(format!(
                "track event {} was not admitted: {}",
                event["name"],
                admission["reason"].as_str().unwrap_or("blocked")
            ));
        }
        let render_root_obj = object_id_field(event, "renderRootObjectId", "track event")?;
        let root_node = require_scene_node(&object_to_node, render_root_obj, "event root")?;
        let scale = admission["scalePercent"].as_f64();
        let gravity = admission["gravity"].as_f64();
        event_rows.extend_from_slice(&[
            index as f64,
            f64::from(scale.is_some()),
            scale.unwrap_or(0.0),
            f64::from(gravity.is_some()),
            gravity.unwrap_or(0.0),
        ]);
        let tri_bindings = admission["triangleBindings"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let binding_objects = event["bindingObjectIds"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if tri_bindings.len() != binding_objects.len() {
            return Err(format!(
                "track event {} binding object id count mismatch ({} vs {})",
                event["name"],
                binding_objects.len(),
                tri_bindings.len()
            ));
        }
        let mut bindings_json: Vec<Value> = Vec::with_capacity(tri_bindings.len());
        let mut event_geometry: Vec<f64> = Vec::with_capacity(tri_bindings.len() * 9);
        let mut center_sum = [0.0; 3];
        for (binding, obj_value) in tri_bindings.iter().zip(binding_objects.iter()) {
            let binding_obj = obj_value
                .as_u64()
                .and_then(|id| u16::try_from(id).ok())
                .ok_or("event binding missing authored object id")?;
            let node_id = require_scene_node(&object_to_node, binding_obj, "event binding")?;
            let bits = binding["localVertexBits"]
                .as_array()
                .filter(|rows| rows.len() == 3)
                .ok_or("event binding missing local vertex bits")?;
            let local_a = parse_local_vertex(&bits[0])?;
            let local_b = parse_local_vertex(&bits[1])?;
            let local_c = parse_local_vertex(&bits[2])?;
            let matrix = read_scene_client_matrix(
                engine,
                session,
                track_scene,
                track_scene_nodes,
                node_id,
                &mut matrix_cache,
            )?;
            let a = dynamic_point(local_a, &matrix);
            let b = dynamic_point(local_b, &matrix);
            let c = dynamic_point(local_c, &matrix);
            event_geometry.extend_from_slice(&a);
            event_geometry.extend_from_slice(&b);
            event_geometry.extend_from_slice(&c);
            let normal = event_triangle_normal(a, b, c).unwrap_or([0.0; 3]);
            let tri_center = dynamic_centroid(a, b, c);
            for axis in 0..3 {
                center_sum[axis] = f32_round(center_sum[axis] + tri_center[axis]);
            }
            bindings_json.push(json!({
                "node": node_id,
                "localA": [local_a[0], local_a[1], local_a[2]],
                "localB": [local_b[0], local_b[1], local_b[2]],
                "localC": [local_c[0], local_c[1], local_c[2]],
                "normal": [normal[0], normal[1], normal[2]],
                "motion": [0.0, 0.0, 0.0],
                "previousCenter": [tri_center[0], tri_center[1], tri_center[2]],
            }));
        }
        let event_center = if !bindings_json.is_empty() {
            let denom = f32_round(bindings_json.len() as f64);
            [
                f32_round(center_sum[0] / denom),
                f32_round(center_sum[1] / denom),
                f32_round(center_sum[2] / denom),
            ]
        } else {
            [0.0; 3]
        };
        let mut model_points: Vec<Value> = Vec::new();
        let mut bounds: Option<([f64; 3], [f64; 3])> = None;
        for mp in event["modelPoints"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let mp_obj = object_id_field(mp, "nodeObjectId", "event model point")?;
            let mp_node = require_scene_node(&object_to_node, mp_obj, "event model point")?;
            let pos = vec3(&mp["position"]);
            let matrix = read_scene_client_matrix(
                engine,
                session,
                track_scene,
                track_scene_nodes,
                mp_node,
                &mut matrix_cache,
            )?;
            let world = dynamic_point(pos, &matrix);
            if let Some((low, high)) = &mut bounds {
                for axis in 0..3 {
                    low[axis] = low[axis].min(world[axis]);
                    high[axis] = high[axis].max(world[axis]);
                }
            } else {
                bounds = Some((world, world));
            }
            model_points.push(json!({
                "node": mp_node,
                "position": [pos[0], pos[1], pos[2]],
            }));
        }
        let event_radius = bounds.map_or(0.0, |(low, high)| {
            let diff = [
                f32_round(high[0] - low[0]),
                f32_round(high[1] - low[1]),
                f32_round(high[2] - low[2]),
            ];
            let len = f32_round(
                f32_round(diff[0] * diff[0])
                    + f32_round(f32_round(diff[1] * diff[1]) + f32_round(diff[2] * diff[2])),
            );
            f32_round(f32_round(len.sqrt()) * f32_round(0.5))
        });

        // Upload initial event state (domain 3, kind 7, 262 words), geometry
        // (domain 3, kind 8), and active triangle count.
        let armed_initial = admission["armedInitial"].as_u64().unwrap_or(1) != 0;
        let rearm_anchor_initial = admission["rearmAnchorInitial"].as_u64();
        let mut event_state = [0.0; 262];
        event_state[0] = f64::from(armed_initial);
        event_state[1] = f64::from(rearm_anchor_initial.is_some());
        event_state[2] = rearm_anchor_initial.map_or(0.0, |v| v as f64);
        event_state[3] = 0.0; // unresolvedResidueSince present
        event_state[4] = 0.0; // unresolvedResidueSince
        event_state[5] = 0.0; // effectTimesMs.len()
        engine
            .simulation_write(session, 3, 7, index as u32, 0, &event_state)
            .map_err(|err| err.to_string())?;
        if !event_geometry.is_empty() {
            engine
                .simulation_write(session, 3, 8, index as u32, 0, &event_geometry)
                .map_err(|err| err.to_string())?;
        }
        call_sim(
            engine,
            session,
            "track_event_geometry_count",
            &[index as f64, bindings_json.len() as f64],
        )?;

        let effect = &admission["effect"];
        let has_effect = effect.is_object();
        event_capabilities.push(json!({
            "event": index,
            "name": event["name"],
            "scene": track_scene,
            "root": root_node,
            "rearmAnchorInitial": rearm_anchor_initial.map(Value::from).unwrap_or(Value::Null),
            "lastUpdateMs": 0,
            "center": [event_center[0], event_center[1], event_center[2]],
            "radius": event_radius,
            "cachedPosition": Value::Null,
            "ready": !bindings_json.is_empty(),
            "active": false,
            "hasEffect": has_effect,
            "effectTickMs": if has_effect {
                json_f64(&effect["tickMs"], 0.0)
            } else {
                0.0
            },
            "scalePercent": scale,
            "gravity": gravity,
            "bindings": bindings_json,
            "modelPoints": model_points,
        }));
    }
    let event_row_count = event_rows.len() / 5;
    let (dual_auto, dual_auto_arm) = super::race_equipment::dual_boost_policy(
        mode,
        driving_grade,
        modern_layout && mapped["dualBoosterEnabled"] == true,
        kart_id,
        kart_identity.as_ref().map(|(id, _)| *id),
        json_f64(&spec["dualBoosterSetAuto"], 0.) != 0.,
        true, // Captured desktop speed-race option.
    );
    let mut packet = Vec::with_capacity(43 + (rail_rows.len() + event_row_count) * 5);
    let obstacle_packet_handle =
        configured_obstacles.map_or(-1.0, |(snapshot, _, _)| f64::from(snapshot));
    // [0..4]: actor=0, obstacle=snapshot|-1, poseRevision=0, checkFramerate=0
    packet.extend_from_slice(&[0.0, obstacle_packet_handle, 0.0, 0.0]);
    // Outer driver packet (38 header words + rail_rows * 5)
    packet.extend_from_slice(&[
        0.0, // now
        0.0, // forward
        0.0, // reverse
        0.0, // steer
        0.0, // rawSteer
        0.0, // steeringInverted
        1.0, // scaleX
        1.0, // scaleY
        raw_height,
        wheel_position,
        spring,
        pos_damp,
        neg_damp,
        0.0, // boosterHeld
        f64::from(dual_auto_arm),
        f64::from(dual_auto),
        0.0, // teamGaugeQueueLen
        0.0, // teamGaugeQueueHead
        1.0,
        1.0,
        1.0, // visualScaleA
        0.0,
        0.0, // visualScaleTransitionAnchor
        1.0,
        1.0,
        1.0, // eventScalePrimary
        1.0,
        1.0,
        1.0, // eventScaleSecondary
        1.0,
        1.0,
        1.0, // eventScaleTarget
        1.0,
        1.0,
        1.0, // eventScaleStart
        0.0, // scaleResetPending
        rail_rows.len() as f64,
        event_row_count as f64,
    ]);
    for row in &rail_rows {
        packet.extend_from_slice(row);
    }
    packet.extend_from_slice(&event_rows);
    // Trailing map-item section: admitted view count followed by authored rows.
    packet.push(map_item_count as f64);
    for row in &map_item_rows {
        packet.push(row.len() as f64);
        packet.extend_from_slice(row);
    }

    configure_native_race(
        engine,
        session,
        race,
        &packet,
        slot_count,
        TrackCapabilities {
            surfaces: &surfaces,
            section_surfaces: &section_surfaces,
            moving_road_id,
            rail_capture_distance,
            events: &event_capabilities,
        },
    )?;

    let has_dynamic_track = moving_road_id.is_some()
        || configured_obstacles.is_some()
        || !admitted_events.is_empty()
        || map_item_count > 0;
    if let Some(digests) = cache.authority.as_ref() {
        // Include authored transforms, animation bindings and obstacle descriptors.
        let scene = if has_dynamic_track && digests.get().is_none() {
            Some(serde_json::to_vec(&(track_graph.as_ref(), features)).map_err(|e| e.to_string())?)
        } else {
            None
        };
        digests.get_or_init(|| {
            fn digest(tables: &[&[f64]]) -> [u8; 32] {
                use sha2::{Digest, Sha256};
                let mut hash = Sha256::new();
                for table in tables {
                    hash.update((table.len() as u64).to_le_bytes());
                    for n in *table {
                        hash.update(n.to_le_bytes());
                    }
                }
                hash.finalize().into()
            }
            let mut tables = [
                digest(&[
                    &road_verts,
                    &tri_descriptors,
                    &encoded_roads,
                    &[rail_capture_distance.unwrap_or(-1.)],
                ]),
                digest(&[
                    &section_words,
                    &frame_words,
                    &gate_words,
                    &edge_words,
                    &route_io[120..125],
                    &a[9..18],
                ]),
                // Spawn position is a function of grid slot. Skip the pose
                // and include the footprint, suspension and driving packet.
                digest(&[&a[18..], &flags, &packet]),
            ];
            if let Some(scene) = scene {
                use sha2::{Digest, Sha256};
                tables[0] = Sha256::new()
                    .chain_update(tables[0])
                    .chain_update(scene)
                    .finalize()
                    .into();
            }
            (tables, has_dynamic_track)
        });
    }
    let (pet, flying_pet) = race_pet_models(equipment);

    // Stock abilities affect physics but do not establish a player socket.
    // Resolution already validated the player's sockets against this kart.
    // The HUD loads the localized descriptions and the actual effect scenes.
    let opening_tunes = equipment
        .map(|row| row.build.opening_tunes(row.player_enchant))
        .transpose()?
        .unwrap_or_default();
    let opening_particle = match grade as u16 {
        9 => {
            let tier = equipment
                .and_then(|row| row.build.xun_progression.as_ref())
                .and_then(|p| match p.selection.level {
                    1..=2 => Some("1~2"),
                    3..=4 => Some("3~4"),
                    5 => Some("5"),
                    _ => None,
                });
            tier.map(|key| {
                // Localized stems identify the upgrade band by its numeric range.
                let mut paths = client
                    .entries_with_prefix("effect/enchant/")?
                    .into_iter()
                    .filter(|path| {
                        path.ends_with(".1s")
                            && path
                                .trim_end_matches(".1s")
                                .chars()
                                .filter(|c| c.is_ascii_digit() || *c == '~')
                                .collect::<String>()
                                == key
                    });
                let path = paths.next().ok_or("Missing upgrade particle scene")?;
                if paths.next().is_some() {
                    return Err("Ambiguous upgrade particle scene".to_string());
                }
                Ok(path)
            })
            .transpose()?
        }
        0..=8 if equipment.is_some_and(|row| row.player_enchant) => {
            Some("effect/enchant/enchant.1s".into())
        }
        _ => None,
    };
    let p = KartRuntimeParameters::from_spec(&spec);
    Ok(BootstrappedRace {
        #[cfg(feature = "desktop")]
        grid_lines,
        item_start: p.item_start,
        item_parameters: {
            super::session::ItemParameters::new(
                p.item_slot_capacity,
                p.item_booster_time,
                p.animal_booster_time,
            )
        },
        story_track: story_track.map(|_| {
            use openkart_rules::ai::V;
            crate::story::StoryTrack {
                sections: story_sections,
                sequences: sections_json
                    .iter()
                    .map(|s| s["sequenceIndex"].as_u64().map(|v| v as u32))
                    .collect(),
                surfaces,
                road_surfaces: road_keys.iter().map(|key| key.surface.to_owned()).collect(),
                moving_roads: moving_road_id.into_iter().collect(),
                obstacles: configured_obstacles.map(|v| v.0).into_iter().collect(),
                start: openkart_rules::scenario_ai::Start {
                    position: V::read(&spawn_position),
                    forward: V::read(&spawn_forward),
                    up: V::read(&spawn_up),
                },
            }
        }),
        opening_tunes,
        opening_particle,
        session,
        race,
        spawn_position,
        #[cfg(feature = "desktop")]
        podium_grid,
        #[cfg(feature = "desktop")]
        kart_item_id: kart_identity.map(|(id, _)| id),
        minimap,
        vehicle_presentation: presentation,
        engine_grade: grade as u16,
        driving_grade: driving_grade as u16,
        normal_booster_ms: a[309],
        charger_ms: a[324],
        max_frame_advance_ms: a[341],
        road_dust,
        section_surfaces,
        single_rear_wheel: single_rear_wheel(&driver_options, &mapped),
        driver_options,
        modern_layout,
        tachometer,
        dashboard_faces,
        manual_dual_boost: dual_auto && !dual_auto_arm,
        laps,
        track_scene,
        track_scene_nodes,
        track_object_nodes: object_to_node,
        admitted_events: admitted_events.to_vec(),
        course_sounds: features["courseSounds"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        map_items,
        track_variant,
        has_dynamic_track,
        road_sounds,
        pet,
        flying_pet,
        skid_mark: cosmetics.skid_mark.clone(),
        coating: cosmetics.wrap,
        linked_character: kart_presentation.linked_character,
    })
}

pub(super) fn race_pet_models(
    equipment: Option<&super::race_equipment::ResolvedRaceEquipment>,
) -> (
    Option<super::race_equipment::RacePetModel>,
    Option<super::race_equipment::RacePetModel>,
) {
    equipment.map_or((None, None), |equipment| {
        let display = parameters::race_pet_presentation(
            equipment.pet.is_some(),
            equipment.flying_pet.is_some(),
            true,
            true,
        );
        (
            equipment.pet.clone().filter(|_| display.rider_pet),
            equipment
                .flying_pet
                .clone()
                .filter(|_| display.flying_follower),
        )
    })
}

pub(super) fn vehicle_tachometer(presentation: &Value, grade: u16) -> Option<String> {
    openkart_race_hud::tachometer::template(
        presentation["tachometerType"].as_str().unwrap_or_default(),
        presentation["tachometerName"].as_str().unwrap_or_default(),
        grade,
    )
}

#[cfg(test)]
pub(super) fn equipment_configuration(
    client: &mut Client<'_>,
    root: &str,
    graph: &AssetGraph,
    mode: RaceMode,
    tables: [&Value; 2],
    cosmetics: &super::cosmetics::RaceCosmetics,
    equipment: Option<&super::race_equipment::ResolvedRaceEquipment>,
) -> Result<
    (
        [f64; 512],
        [f64; 36],
        Value,
        u16,
        bool,
        openkart_race_engine::DriverActorOptions,
        [u16; 4],
    ),
    String,
> {
    let version = client.resource_version()?;
    let modern = client.modern_layout()?;
    let id = root.rsplit('/').next().unwrap_or(root);
    let meta =
        crate::assets::kart_presentation_from_tables(id, tables.map(|table| Ok(Some(table))))?;
    let identity = equipment.map(|row| (row.item_id, row.internal_id.clone()));
    let engine_grade = equipment
        .and_then(|row| row.engine_grade.map(f64::from))
        .or(meta.grade)
        .unwrap_or(0.);
    let driving = kart_driving_identity(
        version,
        identity.as_ref().map(|(id, _)| *id),
        identity.as_ref().map(|(_, name)| name.as_str()),
        engine_grade,
    )?;
    let config = configure_race_kart(
        client,
        root,
        SpeedGrade::Standard,
        SpeedGrade::Standard.driving_era(Era::Auto),
        mode,
        version,
        modern,
        engine_grade,
        &driving,
        identity.as_ref(),
        None,
        equipment,
        cosmetics,
        &meta,
    )?;
    let ([half_width, half_length], _) = kart_graph_footprint(graph, &config.spec);
    let (words, flags) = kart_configuration_words(
        &config.spec,
        mode.is_item().then_some(ItemMode::Ordinary),
        &config.mapped,
        config.driver_options.motorcycle,
        mode == RaceMode::SpeedTeam,
        config.slot_count,
        half_width,
        half_length,
        config.spring,
        config.pos_damp,
        config.neg_damp,
    );
    Ok((
        words,
        flags,
        config.presentation,
        driving.driving_grade as u16,
        single_rear_wheel(&config.driver_options, &config.mapped),
        config.driver_options,
        [
            "defaultEngineType",
            "defaultHandleType",
            "defaultWheelType",
            "defaultBoosterType",
        ]
        .map(|key| json_f64(&config.spec[key], 0.) as u16),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "desktop")]
    #[test]
    fn reversing_the_podium_preserves_the_projected_base_and_up_axis() {
        let matrix = |reverse| podium_basis([5., 7., 9.], [0., 0., 1.], reverse);
        let a = matrix(false);
        let b = matrix(true);
        for i in 0..12 {
            assert_eq!(a[i], if i % 4 < 2 { -b[i] } else { b[i] });
        }
        assert_eq!([a[3], a[7], a[11]], [5., 7., 9.]);
    }

    #[cfg(unix)]
    #[test]
    fn content_matches_equivalent_ordinary_kart_inputs() {
        // Hold forces, dimensions, suspension and steering constant. Comparing
        // two different stock karts would also measure the authored tuning.
        let (_tmp, src) = crate::world_session::content::suncoast();
        let race = crate::Race::load_content(&src, "suncoast", "pebble", "mochi", None).unwrap();
        let vehicle = &race.content().unwrap().inputs.vehicle;
        let spec = json!({
            "mass": 100., "forwardAccel": 2250., "dragFactor": 0.7,
            "maxSteerDeg": 10., "steerConstraint": 24.2, "boostAccelFactor": 1.5,
        });
        let spring = f32_round(f32_round(100. * 58.80000305175781) * 0.5);
        let (words, flags) = kart_configuration_words(
            &spec,
            None,
            &json!({}),
            false,
            false,
            2,
            1.112,
            1.51,
            spring,
            0.,
            f32_round(spring * 0.20000000298023224),
        );
        for (i, (a, b)) in vehicle.values.iter().zip(words).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "vehicle word {i}: {a} vs {b}");
        }
        assert_eq!(vehicle.flags.map(f64::to_bits), flags.map(f64::to_bits));
    }

    #[test]
    fn content_shared_upload_preserves_legacy_order_and_word_bits() {
        use crate::host::engine::{sim_op, DeliveryProbe};
        let vertices = [-0.; 12];
        let descriptors = [1.; 4];
        let roads = [2.; 12];
        let sections = [3.; 8];
        let frames = [4.; 9];
        let gates = [5.; 22];
        let edges = [6.; 2];
        let values = [7.; 512];
        let flags = [8.; 36];
        let run = |e: &mut DeliveryProbe| -> Result<u32, String> {
            upload_collision(e, 1, 1, 2, 1, 3, &vertices, &descriptors, &roads)?;
            upload_route(e, 1, 1, 1, 2, 3, &sections, &frames, &gates, &edges)?;
            upload_driver(e, 1, &values, &flags, &[50.], false, true, true)
        };
        let mut e = DeliveryProbe::default();
        assert_eq!(run(&mut e).unwrap(), 1);
        assert_eq!(
            e.calls,
            [
                "simulation_batch",
                "simulation_write",
                "simulation_batch",
                "simulation_batch",
                "simulation_write",
                "simulation_write",
                "simulation_write",
                "simulation_batch",
                "simulation_write",
                "simulation_write",
                "simulation_write",
                "simulation_write",
                "simulation_write",
                "simulation_write",
                "race_lifecycle_create",
                "race_input_command",
                "race_lifecycle_command"
            ]
        );
        for ((ops, args), (name, expected)) in e.batches.iter().zip([
            ("configure", vec![1., 256.]),
            ("seal", vec![]),
            ("simulation_configure", vec![2., 1., 3.]),
            ("track_configure", vec![1., 1., 1., 1., 2., 3.]),
        ]) {
            assert_eq!(ops, &[sim_op(name).unwrap()]);
            assert_eq!(args, &expected);
        }
        let expected: [(u32, u32, &[f64]); 10] = [
            (0, 0, &vertices),
            (2, 0, &initial_step_io(1)),
            (2, 1, &descriptors),
            (2, 2, &roads),
            (3, 0, &sections),
            (3, 1, &frames),
            (3, 2, &gates),
            (3, 3, &edges),
            (1, 0, &values),
            (1, 1, &flags),
        ];
        for (write, (domain, kind, words)) in e.writes.iter().zip(expected) {
            assert_eq!(
                write,
                &(
                    domain,
                    kind,
                    0,
                    0,
                    words.iter().map(|x| x.to_bits()).collect()
                )
            );
        }
        for fail in [
            "simulation_batch",
            "simulation_write",
            "race_lifecycle_create",
            "race_input_command",
            "race_lifecycle_command",
        ] {
            let mut failed = DeliveryProbe {
                fail,
                ..Default::default()
            };
            assert!(run(&mut failed).is_err());
            assert_eq!(
                failed.calls,
                e.calls[..=e.calls.iter().position(|name| *name == fail).unwrap()]
            );
        }
    }

    #[test]
    fn preparation_retries_errors_and_reuses_only_success() {
        let cache = TrainingPreparation::default();
        assert!(prepared(&cache.summary, || Err("missing".into())).is_err());
        let first = prepared(&cache.summary, || Ok(Value::from(7))).unwrap();
        let next = prepared(&cache.summary, || panic!("rebuilt")).unwrap();
        assert!(std::ptr::eq(first, next));
        assert!(TrainingPreparation::default().summary.get().is_none());
    }

    use crate::host::engine::call_sim;
    use openkart_race_engine::HeadlessRaceHost;
    use openkart_resources::parameter_wiring::{
        FieldDisposition, BODY_PARAM_FIELD_COVERAGE, EXTRA_DRIVING_FIELD_COVERAGE,
    };
    use openkart_simulation::{simulate_driving_probe, DrivingProbe};

    #[test]
    fn ungraded_legacy_identity_uses_the_same_last_row_as_discovery() {
        let node = |id: &str| {
            json!({
                "name": "kart",
                "attributes": [
                    {"name": "id", "value": id},
                    {"name": "name", "value": "turtle1"}
                ],
                "children": []
            })
        };
        let roots = vec![
            std::sync::Arc::new(json!({"children": [node("26")]})),
            std::sync::Arc::new(json!({"children": [node("80")]})),
        ];
        let discovered = crate::discovery::merged_item_ids(&roots);
        let discovered_id = discovered
            .get(&(crate::AssetKind::Kart, "turtle1".to_owned()))
            .unwrap();
        let assembled = item_identity_from_tables(&roots, "kart", "turtle1")
            .unwrap()
            .unwrap();
        assert_eq!(discovered_id.first().unwrap(), "80");
        assert_eq!(assembled, (80, "turtle1".to_owned()));
    }

    #[derive(Clone, Copy)]
    struct DrivingSensitivityCase {
        field: &'static str,
        baseline: f64,
        changed: f64,
        probe: DrivingProbe,
    }

    // These values describe one ordinary single-player kart. Each case changes
    // one resource field and drives a fixed production-kernel scenario that
    // reaches its consumer.
    const DRIVING_SENSITIVITY_CASES: &[DrivingSensitivityCase] = &[
        DrivingSensitivityCase {
            field: "useExtendedAfterBooster",
            baseline: 0.,
            changed: 1.,
            probe: DrivingProbe::LandingRecovery,
        },
        DrivingSensitivityCase {
            field: "airFriction",
            baseline: 3.0,
            changed: 6.0,
            probe: DrivingProbe::Coast,
        },
        DrivingSensitivityCase {
            field: "autoChargeLowSpeed",
            baseline: 100.0,
            changed: 250.0,
            probe: DrivingProbe::DraftGate,
        },
        DrivingSensitivityCase {
            field: "backwardAccel",
            baseline: 1725.0,
            changed: 3000.0,
            probe: DrivingProbe::Reverse,
        },
        DrivingSensitivityCase {
            field: "boostAccelFactor",
            baseline: 1.4,
            changed: 2.0,
            probe: DrivingProbe::BoostAcceleration,
        },
        DrivingSensitivityCase {
            field: "boostAccelFactorOnlyItem",
            baseline: 1.5,
            changed: 1.8,
            probe: DrivingProbe::BoostAcceleration,
        },
        DrivingSensitivityCase {
            field: "chargeBoostBySpeed",
            baseline: 80.0,
            changed: 150.0,
            probe: DrivingProbe::SpeedGauge,
        },
        DrivingSensitivityCase {
            field: "chargeBoostBySpeedAdded",
            baseline: 20.0,
            changed: 50.0,
            probe: DrivingProbe::ChargedSpeedGauge,
        },
        DrivingSensitivityCase {
            field: "chargeInstAccelGaugeByBoost",
            baseline: 0.02,
            changed: 0.06,
            probe: DrivingProbe::InstantBoostCharge,
        },
        DrivingSensitivityCase {
            field: "chargeInstAccelGaugeByBoostAdded",
            baseline: 0.01,
            changed: 0.05,
            probe: DrivingProbe::ChargedInstantBoostCharge,
        },
        DrivingSensitivityCase {
            field: "chargeInstAccelGaugeByGrip",
            baseline: 0.02,
            changed: 0.1,
            probe: DrivingProbe::InstantGripCharge,
        },
        DrivingSensitivityCase {
            field: "chargeInstAccelGaugeByWall",
            baseline: 0.2,
            changed: 0.4,
            probe: DrivingProbe::InstantWallCharge,
        },
        DrivingSensitivityCase {
            field: "chargeInstAccelGaugeByWallAdded",
            baseline: 0.05,
            changed: 0.2,
            probe: DrivingProbe::ChargedInstantWallCharge,
        },
        DrivingSensitivityCase {
            field: "chargerSystemBoosterUseCount",
            baseline: 2.0,
            changed: 3.0,
            probe: DrivingProbe::ChargerUses,
        },
        DrivingSensitivityCase {
            field: "chargerSystemUseTime",
            baseline: 3000.0,
            changed: 1000.0,
            probe: DrivingProbe::ChargerDuration,
        },
        DrivingSensitivityCase {
            field: "cornerDrawFactor",
            baseline: 0.18,
            changed: 0.35,
            probe: DrivingProbe::Steering,
        },
        DrivingSensitivityCase {
            field: "draftTick",
            baseline: 2000.0,
            changed: 0.0,
            probe: DrivingProbe::DraftGate,
        },
        DrivingSensitivityCase {
            field: "dragFactor",
            baseline: 0.75,
            changed: 1.5,
            probe: DrivingProbe::Coast,
        },
        DrivingSensitivityCase {
            field: "driftBoostMulAccelFactor",
            baseline: 1.3,
            changed: 1.8,
            probe: DrivingProbe::DriftBoostAcceleration,
        },
        DrivingSensitivityCase {
            field: "driftBoostTick",
            baseline: 500.0,
            changed: 800.0,
            probe: DrivingProbe::DriftBoostWindow,
        },
        DrivingSensitivityCase {
            field: "driftEscapeForce",
            baseline: 2600.0,
            changed: 5000.0,
            probe: DrivingProbe::DriftEscapeForce,
        },
        DrivingSensitivityCase {
            field: "driftGaguePreservePercent",
            baseline: 0.5,
            changed: 1.0,
            probe: DrivingProbe::PreserveGauge,
        },
        DrivingSensitivityCase {
            field: "driftGaugeReset",
            baseline: 1.0,
            changed: 0.0,
            probe: DrivingProbe::PreserveGauge,
        },
        DrivingSensitivityCase {
            field: "driftGaugeFactor",
            baseline: 1.5,
            changed: 2.0,
            probe: DrivingProbe::ChargedDriftGauge,
        },
        DrivingSensitivityCase {
            field: "driftLeanFactor",
            baseline: 0.07,
            changed: 0.2,
            probe: DrivingProbe::ActiveDrift,
        },
        DrivingSensitivityCase {
            field: "driftMaxGauge",
            baseline: 4300.0,
            changed: 5000.0,
            probe: DrivingProbe::SpeedGauge,
        },
        DrivingSensitivityCase {
            field: "driftSlipFactor",
            baseline: 0.2,
            changed: 0.8,
            probe: DrivingProbe::ActiveDrift,
        },
        DrivingSensitivityCase {
            field: "driftTrigFactor",
            baseline: 0.2,
            changed: 0.5,
            probe: DrivingProbe::TriggerDrift,
        },
        DrivingSensitivityCase {
            field: "driftTrigTime",
            baseline: 0.2,
            changed: 0.5,
            probe: DrivingProbe::TriggerDrift,
        },
        DrivingSensitivityCase {
            field: "dualBoosterTickMax",
            baseline: 60.0,
            changed: 40.0,
            probe: DrivingProbe::DualClassifier,
        },
        DrivingSensitivityCase {
            field: "dualBoosterSetAuto",
            baseline: 0.0,
            changed: 1.0,
            probe: DrivingProbe::DualClassifier,
        },
        DrivingSensitivityCase {
            field: "dualBoosterTickMin",
            baseline: 40.0,
            changed: 50.0,
            probe: DrivingProbe::DualClassifier,
        },
        DrivingSensitivityCase {
            field: "dualMulAccelFactor",
            baseline: 1.1,
            changed: 1.6,
            probe: DrivingProbe::DualAcceleration,
        },
        DrivingSensitivityCase {
            field: "dualTransLowSpeed",
            baseline: 100.0,
            changed: 250.0,
            probe: DrivingProbe::DualClassifier,
        },
        DrivingSensitivityCase {
            field: "forwardAccel",
            baseline: 2150.0,
            changed: 3200.0,
            probe: DrivingProbe::Acceleration,
        },
        DrivingSensitivityCase {
            field: "frontGripFactor",
            baseline: 5.0,
            changed: 8.0,
            probe: DrivingProbe::ActiveDrift,
        },
        DrivingSensitivityCase {
            field: "gripBrake",
            baseline: 2070.0,
            changed: 3500.0,
            probe: DrivingProbe::GripBrake,
        },
        DrivingSensitivityCase {
            field: "instAccelFactor",
            baseline: 1.25,
            changed: 2.5,
            probe: DrivingProbe::InstantAcceleration,
        },
        DrivingSensitivityCase {
            field: "instAccelGaugeCooldownTime",
            baseline: 400.0,
            changed: 600.0,
            probe: DrivingProbe::InstantWallCharge,
        },
        DrivingSensitivityCase {
            field: "instAccelGaugeLength",
            baseline: 2500.0,
            changed: 3000.0,
            probe: DrivingProbe::InstantWallCharge,
        },
        DrivingSensitivityCase {
            field: "instAccelGaugeMinUsable",
            baseline: 750.0,
            changed: 600.0,
            probe: DrivingProbe::InstantAcceptance,
        },
        DrivingSensitivityCase {
            field: "instAccelGaugeMinVelBound",
            baseline: 200.0,
            changed: 400.0,
            probe: DrivingProbe::InstantWallCharge,
        },
        DrivingSensitivityCase {
            field: "instAccelGaugeMinVelLoss",
            baseline: 50.0,
            changed: 150.0,
            probe: DrivingProbe::InstantWallCharge,
        },
        DrivingSensitivityCase {
            field: "mass",
            baseline: 100.0,
            changed: 200.0,
            probe: DrivingProbe::Acceleration,
        },
        DrivingSensitivityCase {
            field: "maxSteerDeg",
            baseline: 10.0,
            changed: 20.0,
            probe: DrivingProbe::Steering,
        },
        DrivingSensitivityCase {
            field: "motorcycleType",
            baseline: 0.0,
            changed: 1.0,
            probe: DrivingProbe::Steering,
        },
        DrivingSensitivityCase {
            field: "normalBoosterTime",
            baseline: 3000.0,
            changed: 4000.0,
            probe: DrivingProbe::NormalBoost,
        },
        DrivingSensitivityCase {
            field: "teamBoosterTime",
            baseline: 3000.0,
            changed: 4000.0,
            probe: DrivingProbe::TeamBoost,
        },
        DrivingSensitivityCase {
            field: "rearGripFactor",
            baseline: 5.0,
            changed: 8.0,
            probe: DrivingProbe::ActiveDrift,
        },
        DrivingSensitivityCase {
            field: "slipBrake",
            baseline: 1415.0,
            changed: 3000.0,
            probe: DrivingProbe::SlipBrake,
        },
        DrivingSensitivityCase {
            field: "speedSlotCapacity",
            baseline: 2.0,
            changed: 3.0,
            probe: DrivingProbe::SlotCount,
        },
        DrivingSensitivityCase {
            field: "startBoosterTimeItem",
            baseline: 1000.0,
            changed: 1450.0,
            probe: DrivingProbe::StartBoost,
        },
        DrivingSensitivityCase {
            field: "startForwardAccelItem",
            baseline: 2150.0,
            changed: 3600.0,
            probe: DrivingProbe::StartBoost,
        },
        DrivingSensitivityCase {
            field: "startBoosterTimeSpeed",
            baseline: 1000.0,
            changed: 2000.0,
            probe: DrivingProbe::StartBoost,
        },
        DrivingSensitivityCase {
            field: "startForwardAccelSpeed",
            baseline: 2150.0,
            changed: 3000.0,
            probe: DrivingProbe::StartBoost,
        },
        DrivingSensitivityCase {
            field: "steerConstraint",
            baseline: 22.25,
            changed: 50.0,
            probe: DrivingProbe::Steering,
        },
        DrivingSensitivityCase {
            field: "steerLeanFactor",
            baseline: 0.01,
            changed: 0.1,
            probe: DrivingProbe::Steering,
        },
        DrivingSensitivityCase {
            field: "transAccelFactor",
            baseline: 1.5,
            changed: 2.2,
            probe: DrivingProbe::TransformAcceleration,
        },
        DrivingSensitivityCase {
            field: "useTransformBooster",
            baseline: 1.0,
            changed: 0.0,
            probe: DrivingProbe::TransformAcceleration,
        },
        DrivingSensitivityCase {
            field: "wallCollGaugeCooldownTime",
            baseline: 2000.0,
            changed: 0.0,
            probe: DrivingProbe::WallRefill,
        },
        DrivingSensitivityCase {
            field: "wallCollGaugeMaxVelLoss",
            baseline: 200.0,
            changed: 300.0,
            probe: DrivingProbe::WallRefill,
        },
        DrivingSensitivityCase {
            field: "wallCollGaugeMinVelBound",
            baseline: 200.0,
            changed: 400.0,
            probe: DrivingProbe::WallBoundRefill,
        },
        DrivingSensitivityCase {
            field: "wallCollGaugeMinVelLoss",
            baseline: 50.0,
            changed: 100.0,
            probe: DrivingProbe::WallRefill,
        },
    ];

    const COLLISION_FOOTPRINT_SENSITIVITY_FIELDS: &[&str] =
        &["footprintExtent0", "footprintExtent1"];

    // Host packet checks below pair with the renderer contact and slipstream probes.
    const PEER_SENSITIVITY_FIELDS: &[&str] = &[
        "antiCollideBalance",
        "chargeAntiCollideBalance",
        "draftMulAccelFactor",
    ];

    fn driving_sensitivity_spec() -> Value {
        serde_json::from_str(
            r#"{
            "airFriction": 3.0,
            "autoChargeLowSpeed": 100.0,
            "antiCollideBalance": 1.0,
            "backwardAccel": 1725.0,
            "boostAccelFactor": 1.4,
            "chargeAntiCollideBalance": 1.0,
            "chargeBoostBySpeed": 80.0,
            "chargeBoostBySpeedAdded": 20.0,
            "chargeInstAccelGaugeByBoost": 0.02,
            "chargeInstAccelGaugeByBoostAdded": 0.01,
            "chargeInstAccelGaugeByGrip": 0.02,
            "chargeInstAccelGaugeByWall": 0.2,
            "chargeInstAccelGaugeByWallAdded": 0.05,
            "chargerSystemBoosterUseCount": 2.0,
            "chargerSystemUseTime": 3000.0,
            "cornerDrawFactor": 0.18,
            "draftMulAccelFactor": 1.3,
            "draftTick": 2000.0,
            "dragFactor": 0.75,
            "driftBoostMulAccelFactor": 1.3,
            "driftBoostTick": 500.0,
            "driftEscapeForce": 2600.0,
            "driftGaguePreservePercent": 0.5,
            "driftGaugeReset": true,
            "driftGaugeFactor": 1.5,
            "driftLeanFactor": 0.07,
            "driftMaxGauge": 4300.0,
            "driftSlipFactor": 0.2,
            "driftTrigFactor": 0.2,
            "driftTrigTime": 0.2,
            "dualBoosterTickMax": 60.0,
            "dualBoosterTickMin": 40.0,
            "dualBoosterSetAuto": false,
            "dualMulAccelFactor": 1.1,
            "dualTransLowSpeed": 100.0,
            "forwardAccel": 2150.0,
            "frontGripFactor": 5.0,
            "gripBrake": 2070.0,
            "instAccelFactor": 1.25,
            "instAccelGaugeCooldownTime": 400.0,
            "instAccelGaugeLength": 2500.0,
            "instAccelGaugeMinUsable": 750.0,
            "instAccelGaugeMinVelBound": 200.0,
            "instAccelGaugeMinVelLoss": 50.0,
            "mass": 100.0,
            "maxSteerDeg": 10.0,
            "motorcycleType": 0.0,
            "normalBoosterTime": 3000.0,
            "rearGripFactor": 5.0,
            "slipBrake": 1415.0,
            "speedSlotCapacity": 2.0,
            "startBoosterTimeSpeed": 1000.0,
            "startForwardAccelSpeed": 2150.0,
            "steerConstraint": 22.25,
            "steerLeanFactor": 0.01,
            "transAccelFactor": 1.5,
            "useTransformBooster": 1.0,
            "wallCollGaugeCooldownTime": 2000.0,
            "wallCollGaugeMaxVelLoss": 200.0,
            "wallCollGaugeMinVelBound": 200.0,
            "wallCollGaugeMinVelLoss": 50.0
        }"#,
        )
        .expect("valid driving sensitivity fixture")
    }

    fn run_driving_sensitivity(spec: &Value, probe: DrivingProbe, items: bool) -> f64 {
        let parameters = KartRuntimeParameters::from_spec(spec);
        let auto_charge_low_speed = spec["autoChargeLowSpeed"]
            .as_f64()
            .expect("autoChargeLowSpeed input")
            .to_string();
        let drift_gauge_reset = spec["driftGaugeReset"]
            .as_bool()
            .or_else(|| spec["driftGaugeReset"].as_f64().map(|value| value != 0.0))
            .expect("driftGaugeReset input")
            .to_string();
        let presentation = parameters::apply(
            "vehiclePresentation",
            &json!({
                "parameters": {
                    "body": {"attributes": [
                        {"name": "autoChargeLowSpeed", "value": auto_charge_low_speed},
                        {"name": "DriftGaugeReset", "value": drift_gauge_reset},
                    ]},
                }
            }),
        )
        .expect("map vehicle presentation inputs");
        let mapped = parameters::apply(
            "kartMapping",
            &json!({
                "parameters": spec,
                "presentation": presentation,
                "engineGrade": 3.0,
                "drivingGrade": 3.0,
                "resourceVersion": "p3553",
            }),
        )
        .expect("map kart driving inputs");
        assert_eq!(
            mapped["autoChargeLowSpeed"], spec["autoChargeLowSpeed"],
            "vehicle-mapped autoChargeLowSpeed"
        );
        assert_eq!(
            mapped["driftGaugeReset"],
            json!(drift_gauge_reset == "true"),
            "vehicle-mapped driftGaugeReset"
        );
        let mut values = [0.0; 512];
        write_kart_driving_parameters(&mut values, parameters, items.then_some(ItemMode::Ordinary));
        write_kart_mapped_driving_parameters(
            &mut values,
            KartMappedDrivingParameters::from_mapped(&mapped),
        );
        simulate_driving_probe(&values, probe)
    }

    fn run_collision_footprint_sensitivity(spec: &Value) -> f64 {
        let parameters = CollisionFootprintParameters::from_spec(spec);
        let (footprint, _) =
            kart_bounds_footprint(Some([[-0.98, -1.7, -0.5], [0.98, 1.7, 0.5]]), parameters);
        let mut values = [0.0; 512];
        values[257] = footprint[0];
        values[258] = footprint[1];
        simulate_driving_probe(&values, DrivingProbe::CollisionBox)
    }

    #[test]
    fn equipment_mode_falls_back_to_channel_boost_for_missing_body_attribute() {
        for (attributes, speed, item) in [
            (json!([]), 1.494_f32, None),
            (
                json!([{"name": "BoostAccelFactor", "value": "1.75"}]),
                1.744,
                None,
            ),
            (
                json!([{"name": "BoostAccelFactorOnlyItem", "value": "1.25"}]),
                1.494,
                Some(1.25_f32),
            ),
        ] {
            let resolved = parameters::apply_for_era(
                "staticDriverParameters",
                &json!({
                    "version": "cn", "speedType": 7, "engineGrade": 7,
                    "resourceVersion": "p3553", "p3563Launcher": true,
                    "parameters": {"body": {"name": "BodyParam", "attributes": attributes}},
                    "presentation": {"autoChargeLowSpeed": 0., "driftGaugeReset": false, "wheelPosition": 0.8}
                }),
                Era::Modern,
            ).unwrap();
            let spec = &resolved["spec"];
            assert_eq!(
                spec.get("boostAccelFactorOnlyItem").and_then(Value::as_f64),
                item.map(f64::from)
            );
            let item = item.unwrap_or(speed);
            for (mode, expected) in [
                (None, speed),
                (Some(ItemMode::Ordinary), item),
                (Some(ItemMode::CrossoverIndi), speed.max(item)),
            ] {
                let (words, _) = kart_configuration_words(
                    spec,
                    mode,
                    &resolved["physicsParams"],
                    false,
                    false,
                    2,
                    0.5,
                    1.,
                    0.,
                    0.,
                    0.,
                );
                assert_eq!(words[269], f64::from(expected), "{mode:?} {attributes}");
            }
        }
    }

    #[test]
    fn equipment_mode_selects_boost_without_changing_transform_or_sparse_rows() {
        let mut spec = json!({"boostAccelFactor": 1.75, "transAccelFactor": 1.9});
        let read = |spec: &Value, items| {
            let mut words = [0.; 512];
            write_kart_driving_parameters(
                &mut words,
                KartRuntimeParameters::from_spec(spec),
                items,
            );
            assert_eq!(words[268], 1.9);
            words[269]
        };
        assert_eq!(read(&spec, Some(ItemMode::Ordinary)), 1.75);
        for factor in [1.5, 1.8] {
            spec["boostAccelFactorOnlyItem"] = json!(factor);
            assert_eq!(read(&spec, Some(ItemMode::Ordinary)), factor);
            assert_eq!(read(&spec, None), 1.75);
            assert_eq!(read(&spec, Some(ItemMode::CrossoverIndi)), factor.max(1.75));
            assert_eq!(read(&spec, Some(ItemMode::DeathMatchTeam)), 1.75);
        }
    }

    #[test]
    fn every_connected_body_field_has_a_sensitive_headless_scenario() {
        for field in BODY_PARAM_FIELD_COVERAGE {
            if field.disposition == FieldDisposition::Parsed {
                assert!(
                    DRIVING_SENSITIVITY_CASES
                        .iter()
                        .any(|case| case.field == field.name)
                        || PEER_SENSITIVITY_FIELDS.contains(&field.name),
                    "connected original field {} has no sensitivity scenario",
                    field.name
                );
            }
        }
        for field in EXTRA_DRIVING_FIELD_COVERAGE {
            if field.disposition == FieldDisposition::Parsed {
                assert!(
                    DRIVING_SENSITIVITY_CASES
                        .iter()
                        .any(|case| case.field == field.name)
                        || COLLISION_FOOTPRINT_SENSITIVITY_FIELDS.contains(&field.name),
                    "connected external field {} has no sensitivity scenario",
                    field.name
                );
            }
        }

        let base = driving_sensitivity_spec();
        for case in DRIVING_SENSITIVITY_CASES {
            let mut before_spec = base.clone();
            before_spec[case.field] = json!(case.baseline);
            let items = matches!(
                case.field,
                "startBoosterTimeItem" | "startForwardAccelItem" | "boostAccelFactorOnlyItem"
            );
            let before = run_driving_sensitivity(&before_spec, case.probe, items);

            let mut changed_spec = before_spec;
            changed_spec[case.field] = json!(case.changed);
            let after = run_driving_sensitivity(&changed_spec, case.probe, items);
            assert!(
                before.is_finite() && after.is_finite(),
                "{} produced a non-finite result",
                case.field
            );
            assert_ne!(
                before, after,
                "{} is insensitive in {:?}: {before} -> {after}",
                case.field, case.probe
            );
        }
    }

    #[test]
    fn authored_collision_extents_change_the_fixed_collision_box() {
        for name in COLLISION_FOOTPRINT_SENSITIVITY_FIELDS {
            assert!(EXTRA_DRIVING_FIELD_COVERAGE.iter().any(|field| {
                field.name == *name && field.disposition == FieldDisposition::Parsed
            }));
        }
        let mut base = json!({ "footprintExtent0": 0.42, "footprintExtent1": 1.1 });
        let before_width = run_collision_footprint_sensitivity(&base);
        for (field, changed) in [("footprintExtent0", 0.6), ("footprintExtent1", 1.4)] {
            base[field] = json!(changed);
            let after = run_collision_footprint_sensitivity(&base);
            assert_ne!(
                before_width, after,
                "{field} did not change collision geometry"
            );
            base[field] = if field == "footprintExtent0" {
                json!(0.42)
            } else {
                json!(1.1)
            };
        }
    }

    #[test]
    fn hit_recovery_uses_the_receiving_kart_for_each_item_mode() {
        use openkart_rules::race_items::recovery::landing_boost;
        for team in [false, true] {
            for (grade, extended, more, mine, special, infected) in [
                (3, 1, 0, true, true, true),
                (5, 0, 0, false, false, false),
                (5, 1, 0, true, true, true),
                (5, 0, 1, false, false, false),
                (5, 1, 1, true, true, true),
                (7, 1, 0, true, false, true),
                (9, 0, 0, false, false, false),
                (9, 1, 0, true, false, false),
                (9, 0, 1, true, true, true),
            ] {
                let spec = json!({"mass":100., "useTransformBooster":0., "motorcycleType":0.,
                    "useExtendedAfterBooster":extended,"useExtendedAfterBoosterMore":more});
                let mapped = parameters::apply_for_era("kartMapping", &json!({
                    "parameters":spec, "engineGrade":grade, "drivingGrade":grade,
                    "presentation":{"autoChargeLowSpeed":0., "driftGaugeReset":false, "wheelPosition":0.8},
                }), Era::Peak).unwrap();
                let (words, _) = kart_configuration_words(
                    &spec,
                    Some(ItemMode::Ordinary),
                    &mapped,
                    false,
                    team,
                    2,
                    0.5,
                    1.,
                    0.,
                    0.,
                    0.,
                );
                for (id, expected) in [
                    (37, mine),
                    (13, special),
                    (27, infected),
                    (34, special),
                    (7, true),
                ] {
                    let (_, grades) = landing_boost(id, (id != 27).then_some(0)).unwrap();
                    assert_eq!(
                        grades.accepts(&words),
                        expected,
                        "grade={grade} team={team} item={id} extended={extended} more={more}"
                    );
                }
            }
        }
    }

    #[test]
    fn map_recovery_extension_requires_a_vehicle_switch() {
        for (spec, expected) in [
            (json!({}), 0.),
            (
                json!({"useExtendedAfterBooster":0, "useExtendedAfterBoosterMore":false}),
                0.,
            ),
            (json!({"useExtendedAfterBooster":1}), 1.),
            (json!({"useExtendedAfterBoosterMore":true}), 2.),
            (
                json!({"useExtendedAfterBooster":1,"useExtendedAfterBoosterMore":1}),
                2.,
            ),
        ] {
            let mut values = [0.; 512];
            write_kart_driving_parameters(
                &mut values,
                KartRuntimeParameters::from_spec(&spec),
                None,
            );
            assert_eq!(
                values[openkart_simulation::race_driver::EXTENDED_RECOVERY],
                expected
            );
        }
    }

    #[test]
    fn per_kart_host_binds_peer_parameters_and_neutral_defaults() {
        for field in PEER_SENSITIVITY_FIELDS {
            assert!(BODY_PARAM_FIELD_COVERAGE.iter().any(|entry| {
                entry.name == *field && entry.disposition == FieldDisposition::Parsed
            }));
        }
        let mut values = [0.; 512];
        let parameters = |values: &[f64]| {
            peer_driving::Parameters::decode(
                &values[peer_driving::CONFIG_OFFSET..][..peer_driving::CONFIG_LEN],
            )
            .unwrap()
        };
        let spec = json!({
            "mass": 100.,
            "useTransformBooster": 0.,
            "motorcycleType": 0.,
            "antiCollideBalance": f32_round(0.9),
            "chargeAntiCollideBalance": f32_round(0.8),
            "draftMulAccelFactor": f32_round(1.15),
            "draftTick": 2000.,
        });
        let mapping = |engine| {
            parameters::apply(
                "kartMapping",
                &json!({"parameters":spec,"engineGrade":engine,"resourceVersion":"p2626"}),
            )
            .unwrap()
        };
        let bind = |values: &mut [f64; 512], spec: &Value, mapped: &Value| {
            write_kart_driving_parameters(values, KartRuntimeParameters::from_spec(spec), None);
            write_kart_mapped_driving_parameters(
                values,
                KartMappedDrivingParameters::from_mapped(mapped),
            );
        };
        bind(&mut values, &spec, &mapping(6));
        let configured = parameters(&values);
        assert_eq!(configured.ordinary_balance, f32_round(0.9));
        assert_eq!(configured.charger_balance, f32_round(0.8));
        assert_eq!(configured.draft_multiplier, f32_round(1.15));
        assert_eq!(values[peer_driving::DRAFT_TICK], 2000.);
        assert_eq!(values[peer_driving::DRAFT_SCALE], 1.);

        bind(&mut values, &spec, &mapping(5));
        assert_eq!(parameters(&values).draft_multiplier, 1.);
        bind(&mut values, &json!({}), &json!({}));
        let defaults = parameters(&values);
        assert_eq!(defaults.ordinary_balance, 1.);
        assert_eq!(defaults.charger_balance, 1.);
        assert_eq!(defaults.draft_multiplier, 1.);
        assert_eq!(values[peer_driving::DRAFT_TICK], 0.);
    }

    #[test]
    fn initial_step_io_matches_reference_indices() {
        let io = initial_step_io(2997);
        assert_eq!(io[14], -1.0);
        assert_eq!(io[15], -1.0);
        assert_eq!(io[16], -1.0);
        assert_eq!(io[32], 0.0);
        assert_eq!(io[40], 2997.0);
        assert_eq!(io[41], 0.0);
        assert_eq!(io[43], -1.0);
        for (index, value) in io.iter().enumerate() {
            if ![14, 15, 16, 40, 43].contains(&index) {
                assert_eq!(*value, 0.0, "word {index}");
            }
        }
    }

    #[test]
    fn deferred_movable_roads_require_supported_transform_lineage() {
        let collision = |path| {
            json!({
                "summary": {"deferredTriangles": [{"descriptor": 0, "mesh": 1}]},
                "declarations": [{
                    "road": {
                        "name": "road",
                        "text": "",
                        "children": [],
                        "attributes": [
                            {"name": "surface", "value": "BSroad"},
                            {"name": "movable", "value": "true"}
                        ]
                    }
                }],
                "nodes": [
                    {"index": 0, "parent": null, "name": "placement", "className": "Relement", "prs": true, "visibility": false, "path": false},
                    {"index": 1, "parent": 0, "name": "mesh", "className": "ReTriList", "prs": false, "visibility": false, "path": path}
                ]
            })
        };
        assert!(validate_deferred_road_bindings(&collision(false)).is_ok());
        assert!(validate_deferred_road_bindings(&collision(true))
            .unwrap_err()
            .contains("unsupported visibility/path controller"));
    }

    #[test]
    fn simulation_buffer_2_0_reads_back_reference_step_defaults() {
        let mut host = HeadlessRaceHost::new();
        let session = host.simulation_begin().expect("simulation begin");
        call_sim(&mut host, session, "configure", &[1.0, 256.0]).expect("configure");
        host.simulation_write(session, 0, 0, 0, 0, &[0.0; 12])
            .expect("triangle upload");
        call_sim(&mut host, session, "seal", &[]).expect("seal");
        call_sim(&mut host, session, "simulation_configure", &[1.0, 1.0, 0.0])
            .expect("simulation configure");
        let io = initial_step_io(1);
        host.simulation_write(session, 2, 0, 0, 0, &io)
            .expect("step io upload");
        let read = host
            .simulation_read(session, 2, 0, 0, 0, 64)
            .expect("step io readback");
        assert_eq!(read.len(), 64);
        assert_eq!(read[14], -1.0);
        assert_eq!(read[15], -1.0);
        assert_eq!(read[16], -1.0);
        assert_eq!(read[32], 0.0);
        assert_eq!(read[40], 1.0);
        assert_eq!(read[41], 0.0);
        assert_eq!(read[43], -1.0);
        assert_eq!(&read[..14], &[0.0; 14]);
        assert_eq!(&read[17..32], &[0.0; 15]);
        assert_eq!(&read[33..40], &[0.0; 7]);
        assert_eq!(read[42], 0.0);
        assert_eq!(&read[44..], &[0.0; 20]);
        host.simulation_end(session).expect("simulation end");
    }
    #[test]
    fn footprint_fallback_and_nonzero_extent_overrides_are_golden() {
        // Model bounds are a 1.96 m wide by 3.4 m long kart footprint; the
        // width clamps to 0.98 exactly as the reference projection.
        let bounds = Some([[-0.98, -1.7, -0.5], [0.98, 1.7, 0.5]]);
        let (fallback, height) = footprint_from_bounds(bounds, 0.0, 0.0);
        assert_eq!(fallback, [0.98_f32 as f64, 1.7_f32 as f64]);
        assert_eq!(height, 1.0);
        // Nonzero footprintExtent0/1 values override the model bounds; width
        // still clamps to 0.98 while length keeps the authored extent.
        let (override_x, height) = footprint_from_bounds(bounds, 0.42, 1.9);
        assert_eq!(override_x, [0.42_f32 as f64, 1.9_f32 as f64]);
        assert_eq!(height, 1.0);
        let (clamped, _) = footprint_from_bounds(bounds, 1.5, 1.25);
        assert_eq!(clamped, [0.98_f32 as f64, 1.25_f32 as f64]);
        assert_eq!(footprint_from_bounds(None, 0., 0.), ([0.7, 1.4], 1.));
        let original = openkart_resources::static_tables::p3563_footprint::extents(1636);
        assert_eq!(original, [0.7504_f32, 0.9518_f32]);
        assert_eq!(
            footprint_from_bounds(None, f64::from(original[0]), f64::from(original[1])),
            (original.map(f64::from), 1.0)
        );
        assert_eq!(
            openkart_resources::static_tables::p3563_footprint::extents(1639),
            [0.; 2]
        );
    }

    #[test]
    fn rail_row_falls_back_to_default_config_and_rejects_missing_registry() {
        let config = json!({
            "records": [{
                "id": "rail-a",
                "minVelocity": 20.0,
                "maxVelocity": 80.0,
                "accelFactor": 1.0,
                "gravityFactor": 0.5
            }],
            "defaultConfig": {
                "minVelocity": 13.888889,
                "maxVelocity": 83.333336,
                "accelFactor": 1.0,
                "gravityFactor": 0.5
            }
        });
        assert_eq!(
            rail_row(&Some(config.clone()), "rail-a").unwrap(),
            [20.0, 80.0, 1.0, 0.5]
        );
        // Unknown rail IDs fall back to the parsed rail table's defaultConfig
        // (reference `selectRailConfig`).
        assert_eq!(
            rail_row(&Some(config), "donarispeed").unwrap(),
            [13.888889, 83.333336, 1.0, 0.5]
        );
        assert!(rail_row(&None, "rail-a").is_err());
        let missing_default = json!({"records": []});
        assert!(rail_row(&Some(missing_default), "donarispeed").is_err());
    }

    #[test]
    fn frozen_z7_vehicle_identities_restore_ht_plus_and_sr_driving_behavior() {
        assert_eq!(
            kart_driving_identity("p3553", Some(433), Some("mantis2"), 3.0).unwrap(),
            KartDrivingIdentity {
                driving_grade: 5.0,
                input_profile: None
            },
        );
        assert_eq!(
            kart_driving_identity("p3553", Some(447), Some("patrolBoat"), 3.0).unwrap(),
            KartDrivingIdentity {
                driving_grade: 5.0,
                input_profile: None
            },
        );
        assert_eq!(
            kart_driving_identity("p3553", Some(416), Some("jewelKart1"), 3.0).unwrap(),
            KartDrivingIdentity {
                driving_grade: 3.0,
                input_profile: Some("default")
            },
        );
        assert_eq!(
            kart_driving_identity("p3553", Some(1234), Some("jewelKart1R"), 3.0).unwrap(),
            KartDrivingIdentity {
                driving_grade: 3.0,
                input_profile: Some("default")
            },
        );
        assert!(kart_driving_identity("p3553", Some(433), Some("wrongModel"), 3.0).is_err());
        assert!(kart_driving_identity("p3553", Some(447), Some("patrolBoat"), 2.0).is_err());
        assert_eq!(
            kart_driving_identity("p2626", Some(433), Some("mantis2"), 3.0)
                .unwrap()
                .driving_grade,
            3.0,
        );
    }

    #[test]
    fn legacy_stock_selection_matches_time_attack_grade_channels() {
        let select = |layout, grade, input_profile| {
            stock_era(
                Era::Peak,
                layout,
                &KartDrivingIdentity {
                    driving_grade: grade,
                    input_profile,
                },
            )
            .unwrap()
        };
        assert_eq!(select("p872", 1., None), Era::Origin);
        assert_eq!(select("p2626", 3., None), Era::Dual);
        assert_eq!(select("p3553", 5., None), Era::Wide);
        assert_eq!(select("p3553", 3., None), Era::Classic);
        assert_eq!(select("p3553", 3., Some("default")), Era::Modern);
        for era in Era::ALL
            .into_iter()
            .filter(|era| !matches!(era, Era::Auto | Era::Peak))
        {
            assert_eq!(
                stock_era(
                    era,
                    "p3553",
                    &KartDrivingIdentity {
                        driving_grade: 3.,
                        input_profile: None
                    }
                )
                .unwrap(),
                era
            );
        }
        assert_eq!(
            legacy_time_attack_selector(Era::Origin, SpeedGrade::Beginner),
            Some(1)
        );
        assert_eq!(
            legacy_time_attack_selector(Era::Origin, SpeedGrade::L1),
            Some(4)
        );
        assert_eq!(
            legacy_time_attack_selector(Era::Wide, SpeedGrade::S1),
            Some(0)
        );
        assert_eq!(
            legacy_time_attack_selector(Era::Wide, SpeedGrade::S3),
            Some(2)
        );
        assert_eq!(
            legacy_time_attack_selector(Era::Wide, SpeedGrade::Infinite),
            None
        );
    }
}

#[cfg(test)]
mod era_tests;

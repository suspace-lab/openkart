use super::{error, input, Answer};
use serde::{de, Deserialize, Deserializer, Serialize};
use serde_json::{json, value::RawValue, Map, Number, Value};
fn object<'a>(v: &'a Value, code: &str) -> Result<&'a Map<String, Value>, String> {
    v.as_object().ok_or_else(|| error(code))
}
fn number(v: &Value, min: f64, max: f64, code: &str) -> Result<f64, String> {
    v.as_f64()
        .filter(|v| v.is_finite() && *v >= min && *v <= max)
        .ok_or_else(|| error(code))
}
fn integer(v: &Value, min: f64, max: f64, code: &str) -> Result<f64, String> {
    let value = number(v, min, max, code)?;
    if value.fract() != 0. {
        return Err(error(code));
    }
    Ok(value)
}
fn uint(v: &Value, max: f64, code: &str) -> Result<f64, String> {
    integer(v, 0., max, code)
}
fn boolean(v: &Value, code: &str) -> Result<bool, String> {
    v.as_bool().ok_or_else(|| error(code))
}
fn optional<T>(
    v: &Value,
    key: &str,
    read: impl FnOnce(&Value) -> Result<T, String>,
) -> Result<Option<T>, String> {
    v.get(key).map(read).transpose()
}

#[derive(Clone, Deserialize, Serialize)]
struct ReplayVector {
    x: f64,
    y: f64,
    z: f64,
}

fn vector(v: &Value, min: f64, max: f64, code: &str) -> Result<ReplayVector, String> {
    object(v, code)?;
    Ok(ReplayVector {
        x: number(&v["x"], min, max, code)?,
        y: number(&v["y"], min, max, code)?,
        z: number(&v["z"], min, max, code)?,
    })
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReplayInputEvent {
    time_ms: f64,
    mask: f64,
}

#[derive(Serialize)]
struct InputTape {
    version: u8,
    events: Vec<ReplayInputEvent>,
}

impl InputTape {
    fn from_wire(v: &Value, max: f64) -> Result<Self, String> {
        let code = "INVALID_REPLAY_INPUT_TAPE";
        object(v, code)?;
        if v["version"] != 1 {
            return Err(error(code));
        }
        let events = v["events"]
            .as_array()
            .filter(|a| a.len() <= 120000)
            .ok_or_else(|| error(code))?;
        let mut previous = -1.;
        let mut out = Vec::with_capacity(events.len());
        for e in events {
            object(e, code)?;
            let time_ms = number(&e["timeMs"], 0., max.min(600000.), code)?;
            if time_ms < previous {
                return Err(error(code));
            }
            previous = time_ms;
            out.push(ReplayInputEvent {
                time_ms,
                mask: integer(&e["mask"], 0., 1023., code)?,
            });
        }
        Ok(Self {
            version: 1,
            events: out,
        })
    }
}

pub fn tape(v: &Value, max: f64) -> Answer {
    Ok(json!(InputTape::from_wire(v, max)?))
}
fn camera(v: &Value) -> Result<[Number; 15], String> {
    let code = "INVALID_REPLAY_TELEMETRY";
    let a = v
        .as_array()
        .filter(|a| a.len() == 15)
        .ok_or_else(|| error(code))?;
    let x = a
        .iter()
        .map(|v| {
            v.as_f64()
                .filter(|n| n.is_finite())
                .ok_or_else(|| error(code))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if x[..3].iter().any(|v| v.abs() >= 1e7)
        || x[3..12].iter().any(|v| v.abs() >= 4.)
        || x[12] <= 1.
        || x[12] >= 179.
        || x[13] <= 0.
        || x[14] <= x[13]
        || x[14] >= 1e7
    {
        return Err(error(code));
    }
    let [xx, xy, xz, yx, yy, yz, zx, zy, zz] = x[3..12] else {
        unreachable!()
    };
    if (xx * (yy * zz - yz * zy) - xy * (yx * zz - yz * zx) + xz * (yx * zy - yy * zx)).abs() < 1e-6
    {
        return Err(error(code));
    }
    Ok(std::array::from_fn(|index| {
        a[index].as_number().unwrap().clone()
    }))
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DriverInput {
    timestamp_ms: f64,
    generation: f64,
    variant: f64,
    state_code: f64,
    motion_mode: f64,
    wheel_contact: bool,
    action8: bool,
    mr_contact: bool,
    hw_contact: bool,
    motorcycle_type: bool,
    average_wheel_hit_normal: ReplayVector,
    event_scale_secondary: ReplayVector,
    position_offset: ReplayVector,
    effective_reverse_scalar: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolution_mode: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    process_height_following: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route_surface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fairy_fov_factor: Option<f64>,
}

fn driver(v: &Value) -> Result<DriverInput, String> {
    let code = "INVALID_REPLAY_DRIVER_INPUT";
    object(v, code)?;
    Ok(DriverInput {
        timestamp_ms: uint(&v["timestampMs"], 4294967295., code)?,
        generation: uint(&v["generation"], 4294967295., code)?,
        variant: uint(&v["variant"], 4294967295., code)?,
        state_code: uint(&v["stateCode"], 255., code)?,
        motion_mode: uint(&v["motionMode"], 255., code)?,
        wheel_contact: boolean(&v["wheelContact"], code)?,
        action8: boolean(&v["action8"], code)?,
        mr_contact: boolean(&v["mrContact"], code)?,
        hw_contact: boolean(&v["hwContact"], code)?,
        motorcycle_type: boolean(&v["motorcycleType"], code)?,
        average_wheel_hit_normal: vector(&v["averageWheelHitNormal"], -1.01, 1.01, code)?,
        event_scale_secondary: vector(&v["eventScaleSecondary"], 1e-6, 1e3, code)?,
        position_offset: vector(&v["positionOffset"], -1e3, 1e3, code)?,
        effective_reverse_scalar: number(&v["effectiveReverseScalar"], -100., 100., code)?,
        resolution_mode: optional(v, "resolutionMode", |field| uint(field, 255., code))?,
        process_height_following: optional(v, "processHeightFollowing", |field| {
            boolean(field, code)
        })?,
        route_surface: optional(v, "routeSurface", |field| {
            field
                .as_str()
                .filter(|s| s.encode_utf16().count() <= 2048)
                .map(str::to_owned)
                .ok_or_else(|| error(code))
        })?,
        fairy_fov_factor: optional(v, "fairyFovFactor", |field| number(field, 1e-6, 100., code))?,
    })
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MapEffect {
    index: f64,
    age_ms: f64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MapItem {
    index: f64,
    age_ms: f64,
    anchor: [Number; 16],
}

#[derive(Clone, Deserialize, Serialize)]
struct MapRoute {
    surface: String,
    rain: bool,
    snow: bool,
    lensflare: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MapState {
    visual_scale: ReplayVector,
    effects: Vec<MapEffect>,
    items: Vec<MapItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<MapRoute>,
}

fn map(v: &Value) -> Result<MapState, String> {
    let code = "INVALID_REPLAY_MAP_STATE";
    object(v, code)?;
    let scale = vector(&v["visualScale"], 0., 100., code)?;
    if scale.x <= 0. || scale.y <= 0. || scale.z <= 0. {
        return Err(error(code));
    }
    let effects = v["effects"]
        .as_array()
        .filter(|a| a.len() <= 256)
        .ok_or_else(|| error(code))?;
    let items = v["items"]
        .as_array()
        .filter(|a| a.len() <= 256)
        .ok_or_else(|| error(code))?;
    let mut admitted_effects = Vec::with_capacity(effects.len());
    for x in effects {
        object(x, code)?;
        admitted_effects.push(MapEffect {
            index: uint(&x["index"], 65535., code)?,
            age_ms: uint(&x["ageMs"], 4294967295., code)?,
        });
    }
    let mut indexes = std::collections::BTreeSet::new();
    let mut admitted_items = Vec::with_capacity(items.len());
    for x in items {
        object(x, code)?;
        let index = uint(&x["index"], 65535., code)?;
        if !indexes.insert(index as u32) {
            return Err(error(code));
        }
        let anchor = map_anchor(&x["anchor"], code)?;
        admitted_items.push(MapItem {
            index,
            age_ms: uint(&x["ageMs"], 4294967295., code)?,
            anchor,
        });
    }
    let route = optional(v, "route", |r| {
        object(r, code)?;
        let surface = r["surface"]
            .as_str()
            .filter(|s| s.encode_utf16().count() <= 256)
            .ok_or_else(|| error(code))?;
        Ok(MapRoute {
            surface: surface.into(),
            rain: boolean(&r["rain"], code)?,
            snow: boolean(&r["snow"], code)?,
            lensflare: boolean(&r["lensflare"], code)?,
        })
    })?;
    Ok(MapState {
        visual_scale: scale,
        effects: admitted_effects,
        items: admitted_items,
        route,
    })
}

fn map_anchor(v: &Value, code: &str) -> Result<[Number; 16], String> {
    let a = v
        .as_array()
        .filter(|a| a.len() == 16)
        .ok_or_else(|| error(code))?;
    if a.iter().any(|v| {
        !v.as_f64()
            .is_some_and(|n| n.is_finite() && (n as f32).is_finite())
    }) || a[3] != 0
        || a[7] != 0
        || a[11] != 0
        || a[15] != 1
    {
        return Err(error(code));
    }
    Ok(std::array::from_fn(|index| {
        a[index].as_number().unwrap().clone()
    }))
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CollisionTiming {
    crash: bool,
    charging: bool,
    timer_enabled: bool,
    collision_anchor_ms: f64,
    refill_anchor_ms: f64,
    cooldown_ms: f64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Tachometer {
    clock_ms: f64,
    wall_compensation_event_id: f64,
    main_drain_at_ms: f64,
    team_settled_at_ms: f64,
    state_code: f64,
    dual_booster_state: f64,
    inc_gauge: bool,
    booster_unlimited: bool,
    exceed_full: bool,
    wall_compensation_ratio: f64,
    exceed_usable_threshold_ratio: f64,
    instant_interpolation_ms: f64,
    collision: CollisionTiming,
}

fn timing(v: &Value) -> Result<Tachometer, String> {
    let code = "INVALID_REPLAY_TELEMETRY";
    object(v, code)?;
    let c = &v["collision"];
    Ok(Tachometer {
        clock_ms: uint(&v["clockMs"], 4294967295., code)?,
        wall_compensation_event_id: uint(&v["wallCompensationEventId"], 4294967295., code)?,
        main_drain_at_ms: uint(&v["mainDrainAtMs"], 4294967295., code)?,
        team_settled_at_ms: uint(&v["teamSettledAtMs"], 4294967295., code)?,
        state_code: uint(&v["stateCode"], 255., code)?,
        dual_booster_state: uint(&v["dualBoosterState"], 255., code)?,
        inc_gauge: boolean(&v["incGauge"], code)?,
        booster_unlimited: boolean(&v["boosterUnlimited"], code)?,
        exceed_full: boolean(&v["exceedFull"], code)?,
        wall_compensation_ratio: number(&v["wallCompensationRatio"], 0., 1., code)?,
        exceed_usable_threshold_ratio: number(&v["exceedUsableThresholdRatio"], 0., 1., code)?,
        instant_interpolation_ms: uint(&v["instantInterpolationMs"], 600000., code)?,
        collision: {
            object(c, code)?;
            CollisionTiming {
                crash: boolean(&c["crash"], code)?,
                charging: boolean(&c["charging"], code)?,
                timer_enabled: boolean(&c["timerEnabled"], code)?,
                collision_anchor_ms: uint(&c["collisionAnchorMs"], 4294967295., code)?,
                refill_anchor_ms: uint(&c["refillAnchorMs"], 4294967295., code)?,
                cooldown_ms: uint(&c["cooldownMs"], 4294967295., code)?,
            }
        },
    })
}

#[derive(Clone, Deserialize, Serialize)]
struct Draft {
    charging: bool,
    active: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Charger {
    capacity: f64,
    duration_ms: f64,
    count: f64,
    remaining_ms: f64,
    active: bool,
}

fn charger(v: &Value, code: &str) -> Result<Charger, String> {
    object(v, code)?;
    let capacity = uint(&v["capacity"], 65535., code)?;
    let duration_ms = uint(&v["durationMs"], 600000., code)?;
    let count = uint(&v["count"], capacity, code)?;
    let remaining_ms = uint(&v["remainingMs"], duration_ms, code)?;
    let active = boolean(&v["active"], code)?;
    if capacity == 0. || duration_ms == 0. || (!active && remaining_ms != 0.) {
        return Err(error(code));
    }
    Ok(Charger {
        capacity,
        duration_ms,
        count,
        remaining_ms,
        active,
    })
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Telemetry {
    pub time_ms: f64,
    main_ratio: f64,
    instant_ratio: f64,
    flags: f64,
    dual_mode: i64,
    slots: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drift_active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draft: Option<Draft>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tachometer: Option<Tachometer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    map_state: Option<MapState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera: Option<[Number; 15]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    driver_input: Option<DriverInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_mask: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    team_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charger: Option<Charger>,
}

fn read_telemetry(v: &Value, max: f64) -> Result<Vec<Telemetry>, String> {
    let code = "INVALID_REPLAY_TELEMETRY";
    let frames = v
        .as_array()
        .filter(|a| a.len() <= 6002)
        .ok_or_else(|| error(code))?;
    let mut previous = -1.;
    let mut out = Vec::with_capacity(frames.len());
    for frame in frames {
        object(frame, code)?;
        let time_ms = uint(&frame["timeMs"], max.min(600000.), code)?;
        if time_ms <= previous {
            return Err(error(code));
        }
        previous = time_ms;
        let slots = frame["slots"]
            .as_array()
            .filter(|a| {
                a.len() <= 32
                    && a.iter()
                        .all(|v| [-1, 6, 14].contains(&v.as_i64().unwrap_or(-2)))
            })
            .ok_or_else(|| error(code))?;
        let dual_mode = frame["dualMode"]
            .as_i64()
            .filter(|mode| [0, 1, 3].contains(mode))
            .ok_or_else(|| error(code))?;
        out.push(Telemetry {
            time_ms,
            main_ratio: number(&frame["mainRatio"], 0., 1., code)?,
            instant_ratio: number(&frame["instantRatio"], 0., 1., code)?,
            flags: uint(&frame["flags"], 7., code)?,
            dual_mode,
            slots: slots.iter().map(|slot| slot.as_i64().unwrap()).collect(),
            drift_active: optional(frame, "driftActive", |value| boolean(value, code))?,
            draft: optional(frame, "draft", |value| {
                object(value, code)?;
                Ok(Draft {
                    charging: boolean(&value["charging"], code)?,
                    active: boolean(&value["active"], code)?,
                })
            })?,
            tachometer: optional(frame, "tachometer", timing)?,
            map_state: optional(frame, "mapState", map)?,
            camera: optional(frame, "camera", camera)?,
            driver_input: optional(frame, "driverInput", driver)?,
            input_mask: optional(frame, "inputMask", |value| uint(value, 1023., code))?,
            team_ratio: optional(frame, "teamRatio", |value| number(value, 0., 1., code))?,
            charger: optional(frame, "charger", |value| charger(value, code))?,
        });
    }
    Ok(out)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReplaySourceWindow {
    lead_in: f64,
    maximum: f64,
    #[serde(skip)]
    duration: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tape: Option<InputTape>,
    #[serde(skip_serializing_if = "Option::is_none")]
    telemetry: Option<Vec<Telemetry>>,
}

impl ReplaySourceWindow {
    fn read(source: &Value) -> Result<Self, String> {
        let lead_in = match source.get("timeBase").filter(|value| !value.is_null()) {
            None => 0.,
            Some(value) if value == "countdown" => 0.,
            Some(value) if value == "goal" => 7000.,
            _ => return Err(error("invalid replay time base.")),
        };
        let stamps = source["record"]["stamps"]
            .as_array()
            .filter(|stamps| !stamps.is_empty())
            .ok_or_else(|| error("replay has no trajectory."))?;
        let mut previous = -1.;
        let invalid_stamp = || error("invalid replay trajectory time or value.");
        for stamp in stamps {
            let values = stamp.as_object().ok_or_else(invalid_stamp)?;
            let time = stamp["time"].as_f64().ok_or_else(invalid_stamp)?;
            if values
                .values()
                .any(|value| !value.as_f64().is_some_and(f64::is_finite))
                || time < previous
                || time < 0.
            {
                return Err(invalid_stamp());
            }
            previous = time;
        }
        let maximum = previous * 100. + 100.;
        let extra = |key| {
            source
                .get(key)
                .filter(|value| !value.is_null() && *value != false)
        };
        Ok(Self {
            lead_in,
            maximum,
            duration: previous * 100. + lead_in,
            input_tape: extra("inputTape")
                .map(|tape| InputTape::from_wire(tape, maximum))
                .transpose()?,
            telemetry: extra("telemetry")
                .map(|frames| read_telemetry(frames, maximum))
                .transpose()?,
        })
    }
}

#[derive(Serialize)]
pub struct ReplayWindows {
    records: Vec<ReplaySourceWindow>,
    duration: f64,
}

impl ReplayWindows {
    pub fn read(sources: &Value) -> Result<Self, String> {
        let sources = sources
            .as_array()
            .ok_or_else(|| error("replay has no trajectory."))?;
        let mut result = Self {
            records: Vec::with_capacity(sources.len()),
            duration: f64::NEG_INFINITY,
        };
        for source in sources {
            let window = ReplaySourceWindow::read(source)?;
            result.duration = result.duration.max(window.duration);
            result.records.push(window);
        }
        if result.duration <= 0. {
            return Err(error("invalid replay duration."));
        }
        Ok(result)
    }
}

pub fn telemetry(v: &Value, max: f64) -> Answer {
    Ok(json!(read_telemetry(v, max)?))
}
fn upper<T>(frames: &[T], time: f64, stamp: impl Fn(&T) -> f64) -> usize {
    let (mut l, mut r) = (0, frames.len());
    while l < r {
        let m = (l + r) >> 1;
        if stamp(&frames[m]) <= time {
            l = m + 1;
        } else {
            r = m;
        }
    }
    l
}
pub fn charger_remaining(remaining: f64, stamp: f64, time: f64) -> f64 {
    (remaining - (time - stamp).trunc().max(0.)).max(0.)
}

enum TimelineInputTape {
    Events(Vec<ReplayInputEvent>),
    Invalid,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineSample {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_mask: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<Telemetry>,
}

#[derive(Default)]
pub struct Timeline {
    tape: Option<TimelineInputTape>,
    frames: Vec<Telemetry>,
}
#[derive(Serialize)]
struct ReplayStamp {
    time: f64,
    x: f64,
    y: f64,
    z: f64,
    w: f64,
    qx: f64,
    qy: f64,
    qz: f64,
    status: f64,
}

#[derive(Serialize)]
struct EnhancedRecord {
    stamps: Vec<ReplayStamp>,
}

fn enhanced_record(v: &Value) -> Result<EnhancedRecord, String> {
    let code = "enhanced replay content is invalid or incomplete.";
    object(v, code)?;
    let stamps = v["stamps"]
        .as_array()
        .filter(|values| (2..=6002).contains(&values.len()))
        .ok_or_else(|| error(code))?;
    let mut previous = -1.;
    let mut out = Vec::with_capacity(stamps.len());
    for stamp in stamps {
        object(stamp, code)?;
        let time = integer(&stamp["time"], 0., 6000., code)?;
        if time < previous {
            return Err(error(code));
        }
        previous = time;
        let component = |key, min, max| integer(&stamp[key], min, max, code);
        out.push(ReplayStamp {
            time,
            x: component("x", -32768., 32767.)?,
            y: component("y", -32768., 32767.)?,
            z: component("z", -30000., 120500.)?,
            w: component("w", -10001., 10001.)?,
            qx: component("qx", -10001., 10001.)?,
            qy: component("qy", -10001., 10001.)?,
            qz: component("qz", -10001., 10001.)?,
            status: component("status", 0., 65535.)?,
        });
    }
    if out[0].time != 0. || previous <= 0. {
        return Err(error(code));
    }
    Ok(EnhancedRecord { stamps: out })
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimelineSource<'a> {
    #[serde(borrow, rename = "$replayNetworkValue")]
    envelope: Option<&'a RawValue>,
    #[serde(borrow)]
    negative_zeros: Option<&'a RawValue>,
    #[serde(borrow)]
    value: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present_raw")]
    input_tape: Option<&'a RawValue>,
    #[serde(borrow)]
    telemetry: Option<&'a RawValue>,
}

fn present_raw<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
struct TimelineTapeSource<'a> {
    #[serde(borrow)]
    events: Option<&'a RawValue>,
}

impl<'a> TimelineSource<'a> {
    fn read(text: &'a str) -> serde_json::Result<Self> {
        if text.trim_start().starts_with('{') {
            serde_json::from_str(text)
        } else {
            Ok(Self::default())
        }
    }

    fn frames(self) -> serde_json::Result<Timeline> {
        let tape = self
            .input_tape
            .map(|raw| {
                let events = if raw.get().starts_with('{') {
                    serde_json::from_str::<TimelineTapeSource<'_>>(raw.get())?.events
                } else {
                    None
                };
                events.map_or(Ok(TimelineInputTape::Invalid), |events| {
                    serde_json::from_str(events.get()).map(TimelineInputTape::Events)
                })
            })
            .transpose()?;
        let frames = self
            .telemetry
            .filter(|raw| raw.get().starts_with('['))
            .map(|raw| serde_json::from_str(raw.get()))
            .transpose()?
            .unwrap_or_default();
        Ok(Timeline { tape, frames })
    }
}

/// Raw slices skip unknown fields, while the envelope entry validates all JSON
/// numbers and container depth before interpreting any timeline fields.
struct CheckedJson;

impl<'de> Deserialize<'de> for CheckedJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Self)
    }
}

impl<'de> de::Visitor<'de> for CheckedJson {
    type Value = Self;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a replay JSON value")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, mut rows: A) -> Result<Self, A::Error> {
        while rows.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: de::MapAccess<'de>>(self, mut fields: A) -> Result<Self, A::Error> {
        while fields.next_key::<de::IgnoredAny>()?.is_some() {
            fields.next_value::<Self>()?;
        }
        Ok(self)
    }
}

impl Timeline {
    pub fn new(text: &str) -> Result<Self, String> {
        if text.is_empty() {
            return Ok(Self::default());
        }
        if let Ok(Some(timeline)) = Self::read_direct(text) {
            serde_json::from_str::<CheckedJson>(text).map_err(|_| error("invalid replay JSON"))?;
            return Ok(timeline);
        }
        Self::from_projection(input(text)?)
    }

    fn read_direct(text: &str) -> serde_json::Result<Option<Self>> {
        let source = TimelineSource::read(text)?;
        let source = if source.envelope.map(RawValue::get) == Some("true") {
            let empty_path_list =
                |raw: &RawValue| serde_json::from_str::<[de::IgnoredAny; 0]>(raw.get()).is_ok();
            if !source.negative_zeros.is_some_and(empty_path_list) {
                return Ok(None);
            }
            TimelineSource::read(source.value.map_or("null", RawValue::get))?
        } else {
            source
        };
        source.frames().map(Some)
    }

    fn from_projection(mut wire: Value) -> Result<Self, String> {
        let tape = wire.get_mut("inputTape").map(|tape| {
            let events = tape
                .get_mut("events")
                .map(std::mem::take)
                .unwrap_or(Value::Null);
            match serde_json::from_value(events) {
                Ok(events) => TimelineInputTape::Events(events),
                Err(_) => TimelineInputTape::Invalid,
            }
        });
        let frames = match wire.get_mut("telemetry").filter(|frames| frames.is_array()) {
            Some(frames) => serde_json::from_value(std::mem::take(frames))
                .map_err(|_| error("INVALID_REPLAY_TELEMETRY"))?,
            None => Vec::new(),
        };
        Ok(Self { tape, frames })
    }

    pub fn sample(&self, time: f64) -> Result<TimelineSample, String> {
        let input_mask = match &self.tape {
            Some(TimelineInputTape::Events(events)) => {
                let n = upper(events, time, |event| event.time_ms);
                Some(if n == 0 { 0. } else { events[n - 1].mask })
            }
            Some(TimelineInputTape::Invalid) => return Err(error("INVALID_REPLAY_INPUT_TAPE")),
            None => None,
        };
        let mut telemetry = self
            .frames
            .first()
            .filter(|first| time >= first.time_ms)
            .and_then(|_| upper(&self.frames, time, |frame| frame.time_ms).checked_sub(1))
            .map(|index| self.frames[index].clone());
        if let Some(frame) = telemetry.as_mut() {
            if let Some(charger) = frame.charger.as_mut().filter(|charger| charger.active) {
                let remaining = charger_remaining(charger.remaining_ms, frame.time_ms, time);
                charger.remaining_ms = remaining;
                charger.active = remaining > 0.;
            }
        }
        Ok(TimelineSample {
            input_mask,
            telemetry,
        })
    }

    pub fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        let time = a.first().copied().unwrap_or(0.);
        match op {
            0 => Ok(json!(self.sample(time)?)),
            1 => tape(&input(text)?, a.first().copied().unwrap_or(600000.)),
            2 => telemetry(&input(text)?, a.first().copied().unwrap_or(600000.)),
            3 => Ok(json!(map(&input(text)?)?)),
            4 => Ok(json!(camera(&input(text)?)?)),
            5 => Ok(json!(driver(&input(text)?)?)),
            6 => Ok(json!(timing(&input(text)?)?)),
            7 => Ok(json!(enhanced_record(&input(text)?)?)),
            _ => Err(error("Invalid replay timeline operation")),
        }
    }
}
// Seeks keep stable upper-bound and charger truncation rather than cursor-only
// playback; seeks and reverse reads remain exact. Cursor/batched observation
// alternatives must validate duplicate input timestamps, telemetry ordering,
// retained objects, seek/rates and CPU/full-frame GPU behavior first.

#[cfg(test)]
mod constructor_tests {
    use super::*;

    #[test]
    fn direct_timeline_reads_host_envelope_and_signed_words() {
        let text = r#"{"value":{
            "inputTape":{"events":[{"timeMs":0,"mask":-0.0},{"timeMs":100,"mask":12}]},
            "telemetry":[{"timeMs":0,"mainRatio":-0.0,"instantRatio":0.5,
                "flags":0,"dualMode":0,"slots":[-1,6],"extension":{"present":true}}]},
            "$replayNetworkValue":true,"negativeZeros":[ ]}"#;
        let direct = Timeline::read_direct(text).unwrap().unwrap();
        let new = Timeline::new(text).unwrap();
        let previous = Timeline::from_projection(input(text).unwrap()).unwrap();
        for time in [-1., 0., 99.5, 100., f64::INFINITY, f64::NAN] {
            let expected = json!(previous.sample(time).unwrap());
            assert_eq!(json!(direct.sample(time).unwrap()), expected);
            assert_eq!(json!(new.sample(time).unwrap()), expected);
        }
        let frame = new.sample(0.).unwrap();
        assert_eq!(frame.input_mask.unwrap().to_bits(), (-0.0_f64).to_bits());
        assert_eq!(
            frame.telemetry.unwrap().main_ratio.to_bits(),
            (-0.0_f64).to_bits()
        );
    }

    #[test]
    fn timeline_constructor_preserves_wrapper_and_malformed_input_policy() {
        let overlay = r#"{"value":{"inputTape":{"events":[{"timeMs":0,"mask":0}]}},
            "$replayNetworkValue":true,"negativeZeros":[["value","inputTape","events","0","mask"]]}"#;
        assert!(Timeline::read_direct(overlay).unwrap().is_none());
        assert_eq!(
            Timeline::new(overlay)
                .unwrap()
                .sample(0.)
                .unwrap()
                .input_mask
                .unwrap()
                .to_bits(),
            (-0.0_f64).to_bits()
        );
        let too_deep = format!(r#"{{"unused":{}0{}}}"#, "[".repeat(140), "]".repeat(140));
        let compare = |text: &str| {
            let samples = |timeline: Timeline| -> Result<Vec<Value>, String> {
                [-1., 0., 100., 10., f64::NAN]
                    .into_iter()
                    .map(|time| timeline.sample(time).map(|sample| json!(sample)))
                    .collect()
            };
            let expected = input(text)
                .and_then(Timeline::from_projection)
                .and_then(samples);
            assert_eq!(Timeline::new(text).and_then(samples), expected, "{text}");
        };
        for text in [
            "null",
            "[]",
            "123",
            " ",
            "true",
            r#"{"inputTape":null,"telemetry":{}}"#,
            r#"{"inputTape":[[]],"telemetry":[]}"#,
            r#"{"inputTape":{"events":[["0",3]]}}"#,
            r#"{"inputTape":{"events":[{"timeMs":0,"mask":false,"mask":3}]}}"#,
            r#"{"inputTape":null,"inputTape":{"events":[{"timeMs":0,"mask":3}]}}"#,
            r#"{"inputTape":{"events":null,"events":[{"timeMs":0,"mask":3}]}}"#,
            r#"{"inputTape":null,"telemetry":[false]}"#,
            r#"{"telemetry":[false],"telemetry":[]}"#,
            r#"{"unused":[1e1000]}"#,
            r#"{"inputTape":{"events":[{"timeMs":0,"mask":3,"unused":1e1000}]}}"#,
            r#"{"$replayNetworkValue":true,"negativeZeros":[["value","unused"]],"value":{"unused":4}}"#,
            r#"{"$replayNetworkValue":true,"negativeZeros":{"wrong":true},"value":{}}"#,
            r#"{"$replayNetworkValue":true,"negativeZeros":[],"value":{"$replayNetworkValue":true}}"#,
            r#"{"$replayNetworkValue":true,"negativeZeros":[],"value":[]}"#,
            &too_deep,
        ] {
            compare(text);
        }
    }
}

//! Ambient/dummy scheduling and spatial arithmetic in the renderer's App.
//! host source nodes and onended callbacks are host capabilities only.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;
fn fail(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
fn f(value: f64) -> f64 {
    value as f32 as f64
}
fn tick(value: f64) -> u32 {
    value.trunc().rem_euclid(4294967296.0) as u32
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    min_radius: f64,
    max_radius: f64,
    min_volume: f64,
    max_volume: f64,
    panning: bool,
    spacing: f64,
    time_line: Vec<f64>,
    time_line_offset: f64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SoundInput {
    #[serde(default)]
    placement: bool,
    config: Config,
    position: [f64; 3],
    duration: f64,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    last_trigger_ms: f64,
    #[serde(default)]
    timeline_elapsed_ms: f64,
    #[serde(default = "minus_one")]
    timeline_index: i32,
}
fn minus_one() -> i32 {
    -1
}
#[derive(Deserialize)]
struct Input {
    kind: String,
    sounds: Vec<SoundInput>,
}
struct Spec {
    ambient: bool,
    config: Config,
    position: [f64; 3],
    repeat: u32,
}
#[derive(Clone)]
struct State {
    active: bool,
    last_trigger: u32,
    elapsed: u32,
    timeline: i32,
    pending_start: Option<u32>,
}
struct Frame {
    staged: Vec<State>,
    committed: usize,
}
struct Owner {
    specs: Vec<Spec>,
    states: Vec<State>,
    last_tick: Option<u32>,
    frame: Option<Frame>,
}
#[derive(Resource, Default)]
struct Owners {
    next: u32,
    rows: BTreeMap<u32, Owner>,
}
fn ambient_distance(position: [f64; 3], listener: [f64; 3]) -> f64 {
    let x = f(position[0] - listener[0]);
    let y = f(position[1] - listener[1]);
    let z = f(position[2] - listener[2]);
    f((f(f(x * x) + f(f(y * y) + f(z * z)))).sqrt())
}
fn ambient_volume(c: &Config, d: f64) -> f64 {
    if d <= c.max_radius {
        return f(c.max_volume);
    }
    let radius = f(c.min_radius - c.max_radius);
    let volume = f(c.max_volume - c.min_volume);
    let progress = f(f(d - c.max_radius) / radius);
    f(c.max_volume - f(volume * progress))
}
fn dummy_volume(c: &Config, d: f64) -> f64 {
    if d <= c.max_radius {
        c.max_volume
    } else {
        f(c.max_volume
            - f(
                f(f(c.max_volume - c.min_volume) / f(c.min_radius - c.max_radius))
                    * f(d - c.max_radius),
            ))
    }
}
fn right(q: [f64; 4]) -> [f64; 3] {
    let [x, y, z, w] = q;
    let tx = 2.0 * (y * 0.0 - z * 0.0);
    let ty = 2.0 * (z * 1.0 - x * 0.0);
    let tz = 2.0 * (x * 0.0 - y * 1.0);
    [
        1.0 + w * tx + y * tz - z * ty,
        0.0 + w * ty + z * tx - x * tz,
        0.0 + w * tz + x * ty - y * tx,
    ]
}
fn command(
    out: &mut Vec<f64>,
    index: usize,
    op: u32,
    volume: f64,
    pan: f64,
    looping: bool,
    time: u32,
    panning: bool,
) {
    out.extend([
        index as f64,
        op as f64,
        volume,
        pan,
        looping as u8 as f64,
        time as f64,
        panning as u8 as f64,
    ]);
}
pub fn create(world: &mut World, source: &str) -> Result<u32, RuntimeError> {
    if source.len() > 4_000_000 {
        return Err(fail("Spatial sound resource budget"));
    }
    let input: Input =
        serde_json::from_str(source).map_err(|_| fail("Invalid spatial sound resources"))?;
    if !["ambient", "dummy", "course"].contains(&input.kind.as_str()) || input.sounds.len() > 10000
    {
        return Err(fail("Invalid spatial sound kind/count"));
    }

    let mut specs = Vec::new();
    let mut states = Vec::new();
    for sound in input.sounds {
        let ambient = input.kind == "ambient" || input.kind == "course" && !sound.placement;
        let c = &sound.config;
        if ![
            c.min_radius,
            c.max_radius,
            c.min_volume,
            c.max_volume,
            c.spacing,
            c.time_line_offset,
            sound.duration,
        ]
        .iter()
        .chain(sound.position.iter())
        .chain(c.time_line.iter())
        .all(|v| (*v as f32).is_finite())
            || sound.duration < 0.0
        {
            return Err(fail("Invalid spatial sound number"));
        }
        if ambient
            && (c.panning
                || c.spacing != 0.0
                || !c.time_line.is_empty()
                || tick(c.time_line_offset) != u32::MAX)
            || !ambient && c.time_line_offset != -1.0
        {
            return Err(fail("Unsupported spatial sound scheduler"));
        }
        let repeat = tick(
            c.spacing
                + if c.spacing != 0.0 && c.time_line.is_empty() {
                    (sound.duration * 1000.0).trunc()
                } else {
                    0.0
                },
        );
        let position = if ambient && input.kind != "course" {
            sound.position
        } else {
            [sound.position[0], sound.position[2], -sound.position[1]]
        };
        specs.push(Spec {
            ambient,
            config: sound.config,
            position,
            repeat,
        });
        states.push(State {
            active: sound.active,
            last_trigger: tick(sound.last_trigger_ms),
            elapsed: tick(sound.timeline_elapsed_ms),
            timeline: sound.timeline_index,
            pending_start: None,
        });
    }
    world.init_resource::<Owners>();
    let mut owners = world.resource_mut::<Owners>();
    owners.next = owners
        .next
        .checked_add(1)
        .ok_or_else(|| fail("Spatial sound handle capacity"))?;
    let id = owners.next;
    owners.rows.insert(
        id,
        Owner {
            specs,
            states,
            last_tick: None,
            frame: None,
        },
    );
    Ok(id)
}
pub fn update(world: &mut World, id: u32, input: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    update_with_right(world, id, input, None)
}

pub(crate) fn update_with_right(
    world: &mut World,
    id: u32,
    input: &[f64],
    listener_right: Option<[f64; 3]>,
) -> Result<Vec<f64>, RuntimeError> {
    let mut owners = world
        .get_resource_mut::<Owners>()
        .ok_or_else(|| fail("No spatial sound owner"))?;
    let owner = owners
        .rows
        .get_mut(&id)
        .ok_or_else(|| fail("Stale spatial sound owner"))?;
    if input.len() != 8 + owner.specs.len()
        || input.iter().any(|v| !v.is_finite())
        || listener_right.is_some_and(|axis| axis.iter().any(|v| !v.is_finite()))
        || input[8..].iter().any(|v| *v != 0.0 && *v != 1.0)
    {
        return Err(fail("Invalid spatial sound host state"));
    }
    if owner.frame.is_some() {
        return Err(fail("Unacknowledged spatial sound frame"));
    }
    let time = tick(input[0]);
    let delta = owner
        .last_tick
        .map(|last| time.wrapping_sub(last))
        .unwrap_or(100);
    if delta < 100 {
        return Ok(Vec::new());
    }
    owner.last_tick = Some(time);
    let listener = [input[1], input[2], input[3]];
    let right = listener_right.unwrap_or_else(|| right([input[4], input[5], input[6], input[7]]));
    let mut staged = owner.states.clone();
    let mut out = Vec::new();
    for (i, (spec, state)) in owner.specs.iter().zip(staged.iter_mut()).enumerate() {
        let c = &spec.config;
        if spec.ambient {
            let d = ambient_distance(spec.position, listener);
            if d > c.min_radius {
                command(&mut out, i, 0, 0.0, 0.0, false, time, false);
                continue;
            }
            let volume = ambient_volume(c, d);
            if !volume.is_finite() {
                command(&mut out, i, 0, 0., 0., false, time, false);
                continue;
            }
            command(
                &mut out,
                i,
                if input[8 + i] != 0.0 { 1 } else { 2 },
                volume,
                0.0,
                true,
                time,
                false,
            );
            continue;
        }
        let dx = spec.position[0] - listener[0];
        let dy = spec.position[1] - listener[1];
        let dz = spec.position[2] - listener[2];
        let distance = f((dx * dx + dy * dy + dz * dz).sqrt());
        let repeating = c.spacing != 0.0 || !c.time_line.is_empty();
        let mut timeline_trigger = false;
        if !c.time_line.is_empty() {
            state.elapsed = state.elapsed.wrapping_add(delta);
            let mut index = -1;
            for j in 0..c.time_line.len() {
                if state.elapsed as f64 >= c.time_line[j]
                    && (j + 1 == c.time_line.len() || (state.elapsed as f64) < c.time_line[j + 1])
                {
                    index = j as i32;
                    break;
                }
            }
            timeline_trigger = index >= 0 && index != state.timeline;
            if timeline_trigger {
                state.timeline = index;
            }
            let end = tick(c.time_line[c.time_line.len() - 1] + c.spacing);
            if index == c.time_line.len() as i32 - 1 && state.elapsed >= end {
                state.elapsed = if end < delta {
                    0
                } else {
                    state.elapsed.wrapping_sub(end)
                };
                state.timeline = -1;
            }
            if !timeline_trigger {
                continue;
            }
        }
        if distance > c.min_radius {
            state.active = false;
            command(&mut out, i, 0, 0.0, 0.0, false, time, c.panning);
            continue;
        }
        let volume = dummy_volume(c, distance);
        let pan = if c.panning && distance > 0.0 {
            f((right[0] * dx + right[1] * dy + right[2] * dz) / distance)
        } else {
            0.0
        };
        // Finite inputs can still overflow a single-precision slope.
        if !volume.is_finite() || !pan.is_finite() {
            state.active = false;
            command(&mut out, i, 0, 0., 0., false, time, c.panning);
            continue;
        }
        if !state.active
            || repeating
                && (time.wrapping_sub(state.last_trigger) > spec.repeat || timeline_trigger)
        {
            state.pending_start = Some(time);
            command(&mut out, i, 2, volume, pan, !repeating, time, c.panning);
        } else {
            command(&mut out, i, 1, volume, pan, !repeating, time, c.panning);
        }
    }
    owner.frame = Some(Frame {
        staged,
        committed: 0,
    });
    Ok(out)
}
/// Commit only the commands actually executed by WebAudio. A failed start keeps
/// its timeline advance, clears active, restores trigger time and discards later
/// staged updates, matching the original sequential exception boundary.
pub fn acknowledge(
    world: &mut World,
    id: u32,
    index: u32,
    success: bool,
) -> Result<(), RuntimeError> {
    let mut owners = world
        .get_resource_mut::<Owners>()
        .ok_or_else(|| fail("No spatial sound owner"))?;
    let owner = owners
        .rows
        .get_mut(&id)
        .ok_or_else(|| fail("Stale spatial sound owner"))?;
    let Some(mut frame) = owner.frame.take() else {
        return Ok(());
    };
    let end = if index == u32::MAX {
        owner.states.len()
    } else {
        (index as usize + 1).min(owner.states.len())
    };
    if end < frame.committed {
        return Err(fail("Spatial sound acknowledgement order"));
    }
    for i in frame.committed..end {
        let mut state = frame.staged[i].clone();
        if let Some(time) = state.pending_start.take() {
            if i == index as usize && !success {
                state.active = false;
            } else {
                state.active = true;
                state.last_trigger = time;
            }
        }
        owner.states[i] = state;
    }
    frame.committed = end;
    if success && end < owner.states.len() && index != u32::MAX {
        owner.frame = Some(frame);
    }
    Ok(())
}
pub fn control(world: &mut World, id: u32, op: u32) -> Result<(), RuntimeError> {
    let mut owners = world
        .get_resource_mut::<Owners>()
        .ok_or_else(|| fail("No spatial sound owner"))?;
    if op == 2 {
        if owners.rows.remove(&id).is_none() {
            return Err(fail("Stale spatial sound owner"));
        }
        return Ok(());
    }
    let owner = owners
        .rows
        .get_mut(&id)
        .ok_or_else(|| fail("Stale spatial sound owner"))?;
    if op > 1 {
        return Err(fail("Invalid spatial sound control"));
    }
    owner.last_tick = None;
    owner.frame = None;
    for state in &mut owner.states {
        state.active = false;
        state.pending_start = None;
        if op == 1 {
            state.last_trigger = 0;
            state.elapsed = 0;
            state.timeline = -1;
        }
    }
    Ok(())
}
pub fn count(world: &World) -> usize {
    world
        .get_resource::<Owners>()
        .map_or(0, |owners| owners.rows.len())
}
pub fn audio_spatial_math(op: u32, input: &[f64]) -> Result<f64, RuntimeError> {
    match op {
        0 if input.len() == 6 => Ok(ambient_distance(
            [input[0], input[1], input[2]],
            [input[3], input[4], input[5]],
        )),
        1 if input.len() == 5 => {
            let c = Config {
                min_radius: input[0],
                max_radius: input[1],
                min_volume: input[2],
                max_volume: input[3],
                panning: false,
                spacing: 0.0,
                time_line: Vec::new(),
                time_line_offset: -1.0,
            };
            Ok(ambient_volume(&c, input[4]))
        }
        2 if input.len() == 3 => {
            let x = f(input[0]);
            let y = f(input[1]);
            let z = f(input[2]);
            Ok(f(f(f(f(f(x * x) + f(z * z)) + f(y * y)).sqrt()) * f(3.6)))
        }
        3 if input.len() == 4 => Ok(if input[3] != 0.0 && input[0] * input[1] > input[2] {
            input[0] * (1.0 - f64::EPSILON)
        } else {
            f64::NAN
        }),
        4 if input.len() == 4 => Ok(if input[0] != 0.0 {
            1.0
        } else if input[1] != 0.0 {
            2.0
        } else if input[2] != 0.0 {
            3.0
        } else if tick(input[3]) != u32::MAX {
            4.0
        } else {
            0.0
        }),
        5 if input.len() == 1 => Ok((input[0] != -1.0) as u8 as f64),
        6 if input.len() == 1 => Ok(f(input[0] * 0.1).clamp(0.1, 1.0)),
        7 if input.len() == 1 => Ok(f(input[0] * 0.04).clamp(0.1, 1.0)),
        8 | 9 if input.len() == 1 => {
            let positive = if input[0].is_nan() {
                f64::NAN
            } else {
                input[0].max(0.0)
            };
            Ok(if op == 8 {
                if positive < 128.0 {
                    f(f(positive * 0.01171875) + 0.25)
                } else {
                    1.5
                }
            } else if positive < 64.0 {
                f(f(positive * 0.01171875) + 0.25)
            } else {
                1.0
            })
        }
        10 if input.len() == 3 => Ok(if input[0] >= input[1] {
            if input[0] < input[2] {
                f(f(input[0] - input[1]) / f(input[2] - input[1]))
            } else {
                1.0
            }
        } else {
            0.0
        }),
        11 if input.len() == 3 => Ok((input[2] == 0.0
            || tick(input[0]).wrapping_sub(tick(input[1])) > 2000)
            as u8 as f64),
        12 if input.len() == 3 => {
            Ok((f(input[0]) != 0.0 && input[1] == 1.0 && input[2] == 0.0) as u8 as f64)
        }
        _ => Err(fail("Invalid spatial audio math input")),
    }
}
// Optimization note (spatial-audio-batch): staged numerical rows preserve the original
// per-source exception/ack order while batching one scene update. A resident
// shared command buffer could avoid Vec copies (NOT_MEASURED); require source
// failure/onended/reset/reentry and CPU/linear-memory A/B before adopting it.
// Optimization note (spatial-audio-numbers): explicit f64 evaluation/f32 sites preserve
// original ambient vs Three dummy paths. SIMD/glam reassociation gain NOT_MEASURED;
// prove radius/pan/100ms/timeline/wrap seams and accumulated clocks first.

fn ogg_vorbis(bytes: &[u8]) -> bool {
    if bytes.len() < 27 || &bytes[..4] != b"OggS" || bytes[4] != 0 || bytes[5] & 3 != 2 {
        return false;
    }
    let count = bytes[26] as usize;
    let start = 27 + count;
    if count == 0 || start > bytes.len() {
        return false;
    }
    let (mut length, mut complete) = (0usize, false);
    for &lace in &bytes[27..start] {
        length += lace as usize;
        if lace < 255 {
            complete = true;
            break;
        }
    }
    complete
        && length >= 30
        && start + length <= bytes.len()
        && bytes.get(start..start + 7) == Some(&[1, 118, 111, 114, 98, 105, 115])
}
fn ogg_frames(bytes: &[u8]) -> Result<u32, RuntimeError> {
    let (mut offset, mut serial, mut sequence, mut frames) = (0usize, None, None, 0u64);
    while offset < bytes.len() {
        if offset + 27 > bytes.len()
            || &bytes[offset..offset + 4] != b"OggS"
            || bytes[offset + 4] != 0
        {
            return Err(fail("Invalid or truncated Ogg page"));
        }
        let count = bytes[offset + 26] as usize;
        let header = offset + 27 + count;
        if header > bytes.len() {
            return Err(fail("Truncated Ogg segment table"));
        }
        let length: usize = bytes[offset + 27..header].iter().map(|b| *b as usize).sum();
        let end = header + length;
        let id = u32::from_le_bytes(bytes[offset + 14..offset + 18].try_into().unwrap());
        let seq = u32::from_le_bytes(bytes[offset + 18..offset + 22].try_into().unwrap());
        if end > bytes.len()
            || serial.map_or(false, |old| id != old)
            || sequence.map_or(false, |old: u32| seq != old.wrapping_add(1))
        {
            return Err(fail("Truncated, chained or disordered Ogg resource"));
        }
        serial = Some(id);
        sequence = Some(seq);
        if end == bytes.len() {
            if bytes[offset + 5] & 4 == 0 {
                return Err(fail("Ogg resource has no final page"));
            }
            frames = u64::from_le_bytes(bytes[offset + 6..offset + 14].try_into().unwrap());
        } else if bytes[offset + 5] & 4 != 0 {
            return Err(fail("Unexpected Ogg continuation after final page"));
        }
        offset = end;
    }
    if frames == 0 || frames > 8388608 {
        return Err(fail("Ogg PCM exceeds resource budget"));
    }
    Ok(frames as u32)
}
pub fn audio_codec_probe(op: u32, bytes: &[u8], values: &[f64]) -> Result<Vec<u32>, RuntimeError> {
    match op {
        0 => Ok(vec![ogg_vorbis(bytes) as u32]),
        1 => {
            if !ogg_vorbis(bytes) || bytes.len() > 16 * 1024 * 1024 {
                return Err(fail("Invalid or oversized Ogg Vorbis resource"));
            }
            Ok(vec![ogg_frames(bytes)?])
        }
        2 => {
            if values.len() < 5 {
                return Ok(vec![0]);
            }
            let (frames, rate, errors, expected, budget) =
                (values[0], values[1], values[2], values[3], values[4]);
            let channels = &values[5..];
            let valid = frames.is_finite()
                && frames > 0.0
                && frames.fract() == 0.0
                && frames <= 9007199254740991.0
                && rate.is_finite()
                && rate.fract() == 0.0
                && (8000.0..=96000.0).contains(&rate)
                && errors == 0.0
                && (expected == 0.0 || frames == expected)
                && (1..=2).contains(&channels.len())
                && (budget == 0.0
                    || frames * channels.len() as f64 * 4.0 <= 64.0 * 1024.0 * 1024.0)
                && channels.iter().all(|length| *length == frames);
            Ok(vec![valid as u32])
        }
        _ => Err(fail("Invalid audio codec operation")),
    }
}
// Optimization note (audio-codec-vendor): keep host decodeAudioData and the pinned
// mature Ogg Vorbis decoder as platform/external codecs. Rust now owns the Ogg
// packet/page/sequence/granule limits and PCM acceptance. A Rust Vorbis decoder
// is a candidate (NOT_MEASURED); require PCM/sample-rate/channel/error/loop-tail,
// cold CPU/init/download and peak-memory A/B before replacing the codec.

fn node_attr<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == key)
        .and_then(|a| a["value"].as_str())
}
fn decimal_number(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0.0);
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(digits) = text.strip_prefix(prefix) {
            if digits.is_empty() {
                return None;
            }
            let mut value = 0.0;
            for digit in digits.chars() {
                value = value * radix as f64 + digit.to_digit(radix)? as f64;
            }
            return Some(value);
        }
    }
    if text
        .bytes()
        .any(|b| !b.is_ascii_digit() && ![b'.', b'+', b'-', b'e', b'E'].contains(&b))
    {
        return None;
    }
    text.parse().ok()
}
fn music_mount(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_lowercase()
}
const MUSIC_THEMES: &[&str] = &[
    "steam",
    "forest",
    "desert",
    "village",
    "ice",
    "tomb",
    "mine",
    "northeu",
    "factory",
    "pirate",
    "fairy",
    "moonhill",
    "gold",
    "china",
    "castle",
    "nymph",
    "mechanic",
    "xyy",
    "wkc",
    "brodi",
    "park",
    "beach",
    "transFormer",
    "jurassic",
    "world",
    "nemo",
    "sword",
    "god",
    "abyss",
    "camelot",
    "olympos",
    "korea",
    "mabi",
    "maple",
    "fengshen",
];
pub fn audio_resource_rules(op: u32, source: &str) -> Result<String, RuntimeError> {
    use serde_json::{json, Value};
    let v: Value =
        serde_json::from_str(source).map_err(|_| fail("Invalid audio resource rules"))?;
    let text = |key: &str| v[key].as_str().unwrap_or("");
    let result = match op {
        0 => {
            let root = &v["root"];
            if root["name"] != "road" {
                return Err(fail(&format!(
                    "Expected road sound root, got {}",
                    root["name"].as_str().unwrap_or("")
                )));
            }
            let mut out = Vec::new();
            for node in root["children"]
                .as_array()
                .ok_or_else(|| fail("Invalid road sound children"))?
            {
                if node["name"] != "sound" {
                    return Err(fail(&format!(
                        "Expected a sound child, got {}",
                        node["name"].as_str().unwrap_or("")
                    )));
                }
                let required = |name: &str| {
                    node_attr(node, name)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| fail(&format!("Missing road sound {}", name)))
                };
                let number = |name: &str, fallback: f64| -> Result<f64, RuntimeError> {
                    let value = node_attr(node, name)
                        .map(decimal_number)
                        .unwrap_or(Some(fallback))
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| fail(&format!("Road sound {} must be finite", name)))?;
                    Ok(f(value))
                };
                let spacing = node_attr(node, "spacing").unwrap_or("false");
                if spacing != "true" && spacing != "false" {
                    return Err(fail("Road sound spacing must be Boolean"));
                }
                out.push(json!({"name":required("name")?,"filename":required("filename")?,"spacing":spacing=="true","spacingLen":number("spacingLen",5.0)?,"volume0":number("volume0",0.0)?,"volume100":number("volume100",1.0)?}));
            }
            if v["includeDelivery"] == true {
                let track = v["trackId"].as_str();
                json!({"roads":out,"boosterDeliveryEnabled":track.is_some_and(|id| !["castle_I01","nymph_I01","nymph_I02"].contains(&id))})
            } else {
                json!(out)
            }
        }
        1 => {
            let track = &v["track"];
            let id = track["id"].as_str().unwrap_or("");
            let folder = track["folder"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            let prefix = MUSIC_THEMES
                .iter()
                .find(|theme| folder.starts_with(**theme))
                .copied();
            let texture = track["texTheme"]
                .as_str()
                .and_then(|s| s.split('|').find(|theme| MUSIC_THEMES.contains(theme)));
            let theme = track["bgmTheme"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| track["theme"].as_str().filter(|s| !s.is_empty()))
                .or(prefix)
                .or(texture)
                .ok_or_else(|| fail(&format!("Invalid P3528 TimeAttack music theme {}", id)))?;
            json!(theme)
        }
        2 => json!(music_mount(text("path"))),
        3 => {
            let mount = format!("sound_/bgm/{}", text("theme"));
            if v["manifestAvailable"] != true {
                return Err(fail(
                    "P3528 TimeAttack music requires canonical aaa.pk mounts",
                ));
            }
            if v["hasMount"] != true {
                json!([])
            } else {
                let archives = v["archives"]
                    .as_array()
                    .ok_or_else(|| fail("Invalid music archives"))?;
                let count = archives
                    .iter()
                    .filter(|a| {
                        music_mount(a["mountPath"].as_str().unwrap_or("")) == music_mount(&mount)
                    })
                    .count();
                if count != 1 {
                    return Err(fail(&format!(
                        "{} selected archive count is {}",
                        mount, count
                    )));
                }
                if v.get("entries").is_none() {
                    return Ok("{\"entriesRequired\":true}".into());
                }
                let entries = v["entries"]
                    .as_array()
                    .ok_or_else(|| fail("Invalid music entries"))?;
                if !entries.is_empty() {
                    let first = &entries[0]["containerId"];
                    if entries.iter().any(|e| {
                        e["hasContainer"] != true
                            || e["containerId"] != *first
                            || e["absenceAuthoritative"] != true
                    }) {
                        return Err(fail(&format!(
                            "{} has ambiguous P3528 archive provenance",
                            mount
                        )));
                    }
                }
                let mut ids: Vec<usize> = entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| (e["extension"] == "ogg").then_some(i))
                    .collect();
                ids.sort_by(|&a, &b| {
                    entries[a]["sourceOrdinal"]
                        .as_f64()
                        .unwrap_or(-1.0)
                        .partial_cmp(&entries[b]["sourceOrdinal"].as_f64().unwrap_or(-1.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                json!(ids)
            }
        }
        4 => {
            let step = v["step"].as_f64().unwrap_or(f64::NAN);
            if !step.is_finite() || step.fract() != 0.0 || !(0.0..=15.0).contains(&step) {
                return Err(fail(&format!(
                    "Music transition step {} is out of bounds",
                    v["display"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| step.to_string())
                )));
            }
            json!({"incoming":f(step*f(0.0625)),"outgoing":f((15.0-step)*f(0.0625))})
        }
        5 => {
            let count = v["count"].as_u64().unwrap_or(0);
            if count > 1 {
                return Err(fail(&format!("{} source is ambiguous", text("label"))));
            }
            json!(count == 1)
        }
        6 => json!([
            format!(
                "sound_/fx/kart/engine_{}/{}.ogg",
                text("engine"),
                text("name")
            ),
            format!("sound_/fx/kart/engine_common/{}.ogg", text("name"))
        ]),
        7 => {
            let defaults = v["defaults"]
                .as_array()
                .ok_or_else(|| fail("Invalid default music table"))?;
            let bgms = v["bgms"]
                .as_array()
                .ok_or_else(|| fail("Invalid music table"))?;
            let resolve = |stage: &str| -> Result<String, RuntimeError> {
                let mut stage = stage.to_string();
                let mut seen = std::collections::BTreeSet::new();
                loop {
                    if !seen.insert(stage.clone()) {
                        return Err(fail("Multiplayer music reference cycle"));
                    }
                    let entry = defaults
                        .iter()
                        .find(|e| e["stage"].as_str() == Some(&stage))
                        .ok_or_else(|| fail(&format!("Missing {} music", stage)))?;
                    if let Some(reference) = entry["ref"].as_str().filter(|s| !s.is_empty()) {
                        stage = reference.to_string();
                        continue;
                    }
                    let music = if let Some(id) = entry["id"].as_str().filter(|s| !s.is_empty()) {
                        bgms.iter().find(|e| e["id"].as_str() == Some(id))
                    } else {
                        Some(entry)
                    };
                    let theme = music
                        .and_then(|m| m["theme"].as_str())
                        .filter(|s| !s.is_empty());
                    let name = music
                        .and_then(|m| m["name"].as_str())
                        .filter(|s| !s.is_empty());
                    let (theme, name) = theme
                        .zip(name)
                        .ok_or_else(|| fail("Invalid multiplayer music path"))?;
                    if theme.contains('/')
                        || theme.contains('\\')
                        || name.contains('/')
                        || name.contains('\\')
                        || theme.contains("..")
                        || name.contains("..")
                    {
                        return Err(fail("Invalid multiplayer music path"));
                    }
                    return Ok(format!("sound_/bgm/{}/{}.ogg", theme, name));
                }
            };
            let lobby = if text("lobbyPath").is_empty() {
                resolve("MainMenuEx")?
            } else {
                let valid = |s: &str| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                };
                if !bgms.iter().any(|m| {
                    let theme = m["theme"].as_str().unwrap_or("");
                    let name = m["name"].as_str().unwrap_or("");
                    valid(theme)
                        && valid(name)
                        && format!("sound_/bgm/{}/{}.ogg", theme, name) == text("lobbyPath")
                }) {
                    return Err(fail(
                        "Selected main menu music is absent from the track list",
                    ));
                }
                text("lobbyPath").to_string()
            };
            json!({"lobby":lobby,"room":resolve("GameReadyStage")?})
        }
        _ => return Err(fail("Invalid audio resource rule operation")),
    };
    serde_json::to_string(&result).map_err(|_| fail("Audio resource projection failed"))
}

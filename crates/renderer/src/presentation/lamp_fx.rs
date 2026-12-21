//! Lamp blink/normal-facing and bounded tail histories/geometry in Main World.
//! Three supplies capabilities on the compatibility path; resident actors call
//! these same reducers directly with their owned matrices before rendering.
use crate::process_fx::WeatherDraw;
use crate::{RuntimeError, RuntimeErrorExt};
use openkart_simulation::app_runtime as core;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
type V = [f64; 3];
fn error(s: impl ToString) -> RuntimeError {
    RuntimeError::message(&s.to_string())
}
fn f(v: f64) -> f64 {
    v as f32 as f64
}
fn word(v: f64) -> u32 {
    core::number_word(v)
}
fn n(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.)
}
fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn value(text: &str) -> Result<Value, RuntimeError> {
    let mut v: Value = serde_json::from_str(text).map_err(error)?;
    crate::race_modes::decode_numbers(&mut v);
    Ok(v)
}
fn vec3(v: &Value) -> Result<V, RuntimeError> {
    serde_json::from_value(v.clone()).map_err(error)
}
fn attr<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v["attributes"]
        .as_array()?
        .iter()
        .find(|a| s(a, "name") == key)?["value"]
        .as_str()
}
fn on_off(value: Option<&str>, label: &str) -> Result<bool, RuntimeError> {
    match value {
        None | Some("off") => Ok(false),
        Some("on") => Ok(true),
        Some(value) => Err(error(format!("{label} must be on or off, got {value}"))),
    }
}
fn positive(value: Option<&str>, label: &str) -> Result<f64, RuntimeError> {
    let v = value
        .filter(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0. && *v <= 9007199254740991.);
    v.ok_or_else(|| error(format!("{label} must be a positive integer")))
}
pub fn parse_lamp(xml: &Value) -> Result<Value, RuntimeError> {
    if s(xml, "name") != "LampFlare" {
        return Err(error(format!(
            "Expected LampFlare root, got {}",
            s(xml, "name")
        )));
    }
    let name = attr(xml, "name")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| error("Missing LampFlare name"))?;
    let mut slots = vec![];
    for index in 0..4 {
        let tag = format!("lampFlare{index}");
        let node = xml["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| s(v, "name") == tag)
            .ok_or_else(|| error(format!("LampFlare is missing {tag}")))?;
        let texture = attr(node, "texture")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| error(format!("{tag} is missing a texture")))?;
        let blink = on_off(attr(node, "isBlink"), &format!("{tag}.isBlink"))?;
        let lit = on_off(attr(node, "isLitUp"), &format!("{tag}.isLitUp"))?;
        slots.push(json!({"texture":texture,"blink":blink,"litUp":lit,"onTickMs":if blink{positive(attr(node,"onTick"),&format!("{tag}.onTick"))?}else{0.},"offTickMs":if blink{positive(attr(node,"offTick"),&format!("{tag}.offTick"))?}else{0.}}));
    }
    Ok(json!({"name":name,"slots":slots}))
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Slot {
    #[serde(default)]
    texture: String,
    #[serde(default)]
    blink: bool,
    #[serde(default)]
    lit_up: bool,
    #[serde(default)]
    on_tick_ms: Option<f64>,
    #[serde(default)]
    off_tick_ms: Option<f64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LampBinding {
    slot: u32,
    config: Option<Slot>,
    asset: Option<u32>,
    node: Option<u16>,
    back: Option<bool>,
    #[serde(default)]
    normals: Vec<V>,
    #[serde(default)]
    anchor_ms: f64,
    #[serde(default)]
    visible: bool,
}

struct Flare {
    slot: u32,
    config: Slot,
    back: bool,
    normals: Vec<V>,
    anchor: u32,
    visible: bool,
    last: LampSprite,
}
#[derive(Clone, Default)]
pub struct LampSprite {
    pub center: V,
    pub scale: [f64; 2],
    pub visible: bool,
}
#[derive(Clone)]
struct LampFrame {
    time: f64,
    camera: V,
    attachments: Vec<[f64; 16]>,
    enabled: bool,
}
pub struct Lamp {
    config: Value,
    bindings: Vec<Flare>,
    last_frame: Option<LampFrame>,
}
fn collect_normals(
    graph: &crate::asset_resources::AssetGraph,
    node: &Value,
    depth: usize,
) -> Result<Vec<V>, RuntimeError> {
    if depth > 256 {
        return Err(error("Lamp model hierarchy depth"));
    }
    for child in node["children"].as_array().into_iter().flatten() {
        let child = graph.resolve(child).map_err(error)?;
        if child["className"] == "ReToonRigid" {
            let geometry = graph.resolve(&child["geometry"]).map_err(error)?;
            return geometry["normals"]
                .as_array()
                .into_iter()
                .flatten()
                .map(vec3)
                .collect();
        }
        if [
            "ReKart",
            "Relement",
            "ReCharacter",
            "ReToonRigid",
            "ReTriList",
            "ReToonSkinned",
        ]
        .contains(&s(child, "className"))
        {
            let normals = collect_normals(graph, child, depth + 1)?;
            if !normals.is_empty() {
                return Ok(normals);
            }
        }
    }
    Ok(vec![])
}
fn normalized(v: V) -> V {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let inverse = 1. / if length == 0. { 1. } else { length };
    v.map(|v| v * inverse)
}
pub(crate) fn draw_matrix(mut matrix: [f64; 16], camera_world: &[f64; 16]) -> [f64; 16] {
    let mut toward_eye: V = std::array::from_fn(|i| camera_world[12 + i] - matrix[12 + i]);
    let [x, y, z] = toward_eye;
    if x * x + y * y + z * z == 0. {
        toward_eye.copy_from_slice(&camera_world[8..11]);
    }
    // ReLampFlare draws one world unit toward the eye, including in the rear-view mirror.
    for (coordinate, offset) in matrix[12..15].iter_mut().zip(normalized(toward_eye)) {
        *coordinate += offset;
    }
    matrix
}
fn normal_matrix(m: &[f64; 16]) -> [f64; 9] {
    let (a, b, c, d, e, h, i, j, k) = (m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]);
    let t11 = k * e - h * j;
    let t12 = h * i - k * d;
    let t13 = j * d - e * i;
    let det = a * t11 + b * t12 + c * t13;
    if det == 0. {
        return [0.; 9];
    }
    let inv = 1. / det;
    [
        t11 * inv,
        t12 * inv,
        t13 * inv,
        (c * j - k * b) * inv,
        (k * a - c * i) * inv,
        (b * i - j * a) * inv,
        (h * b - c * e) * inv,
        (c * d - h * a) * inv,
        (e * a - b * d) * inv,
    ]
}
fn facing(m: &[f64; 16], camera: V, back: bool, normals: &[V]) -> bool {
    let direction = [camera[0] - m[12], camera[1] - m[13], camera[2] - m[14]];
    if direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2] == 0.
    {
        return true;
    }
    let direction = normalized(direction);
    let matrix = normal_matrix(m);
    let matches = |normal: V| {
        let normal = normalized([
            matrix[0] * normal[0] + matrix[3] * normal[1] + matrix[6] * normal[2],
            matrix[1] * normal[0] + matrix[4] * normal[1] + matrix[7] * normal[2],
            matrix[2] * normal[0] + matrix[5] * normal[1] + matrix[8] * normal[2],
        ]);
        normal[0] * direction[0] + normal[1] * direction[1] + normal[2] * direction[2]
            > 0.20000000298023224
    };
    if back {
        return matches([0., 1., 0.]);
    }
    if normals.is_empty() {
        return matches([0., -1., 0.]);
    }
    normals.iter().any(|v| matches(*v))
}
fn sprite(m: &[f64; 16], visible: bool) -> LampSprite {
    let scale = 1.9837;
    let column = |c: usize| {
        std::array::from_fn::<_, 3, _>(|r| {
            m[r] * if c == 0 { scale } else { 0. }
                + m[4 + r] * if c == 1 { scale } else { 0. }
                + m[8 + r] * if c == 2 { scale } else { 0. }
                + m[12 + r] * 0.
        })
    };
    let x = column(0);
    let y = column(1);
    let center = std::array::from_fn(|r| m[r] * 0. + m[4 + r] * 0. + m[8 + r] * 0. + m[12 + r]);
    LampSprite {
        center,
        scale: [
            (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt(),
            (y[0] * y[0] + y[1] * y[1] + y[2] * y[2]).sqrt(),
        ],
        visible,
    }
}
impl Lamp {
    pub fn new(text: &str) -> Result<Self, RuntimeError> {
        let v = value(text)?;
        let config = if v.get("xml").is_some() {
            parse_lamp(&v["xml"])?
        } else {
            v["config"].clone()
        };
        let input: Vec<LampBinding> =
            serde_json::from_value(v["bindings"].clone()).map_err(error)?;
        let mut bindings = Vec::with_capacity(input.len());
        for binding in input {
            let slot = binding.slot;
            let settings = match binding.config {
                Some(config) => config,
                None => {
                    serde_json::from_value(config["slots"][slot as usize].clone()).map_err(error)?
                }
            };
            let normals = if let Some(asset) = binding.asset.filter(|asset| *asset != 0) {
                let graph = crate::asset_resources::asset_graph(asset).map_err(error)?;
                let node = graph
                    .object(
                        binding
                            .node
                            .ok_or_else(|| error("Lamp native node identity missing"))?,
                    )
                    .ok_or_else(|| error("Lamp native source node missing"))?;
                collect_normals(&graph, node, 0)?
            } else {
                binding.normals
            };
            let normals = if normals.is_empty() {
                vec![]
            } else {
                vec![
                    normals[0],
                    normals[normals.len() - 1],
                    normals[normals.len() >> 1],
                ]
            };
            let back = binding
                .back
                .unwrap_or_else(|| settings.texture.to_lowercase() == "back");
            bindings.push(Flare {
                slot,
                config: settings,
                back,
                normals,
                anchor: word(binding.anchor_ms),
                visible: binding.visible,
                last: LampSprite::default(),
            });
        }
        if bindings.len() > 4 {
            return Err(error("Lamp source capacity"));
        }
        Ok(Self {
            config,
            bindings,
            last_frame: None,
        })
    }
    pub fn pair(&mut self, front: bool, visible: bool) {
        let first = if front { 0 } else { 2 };
        for b in &mut self.bindings {
            if b.slot >= first && b.slot <= first + 1 && !b.config.blink {
                b.visible = visible
            }
        }
    }
    pub fn update(
        &mut self,
        time: f64,
        camera: V,
        attachments: &[[f64; 16]],
        enabled: bool,
    ) -> Result<Vec<LampSprite>, RuntimeError> {
        if let Some(frame) = &mut self.last_frame {
            frame.time = time;
            frame.camera = camera;
            frame.enabled = enabled;
            frame.attachments.clear();
            frame.attachments.extend_from_slice(attachments);
        } else {
            self.last_frame = Some(LampFrame {
                time,
                camera,
                attachments: attachments.to_vec(),
                enabled,
            });
        }
        if !enabled {
            for binding in &mut self.bindings {
                binding.last.visible = false;
            }
            return Ok(self
                .bindings
                .iter()
                .map(|binding| binding.last.clone())
                .collect());
        }
        if attachments.len() != self.bindings.len() {
            return Err(error("Lamp attachment matrix layout"));
        }
        let tick = word(time);
        for (b, m) in self.bindings.iter_mut().zip(attachments) {
            if b.config.blink {
                if b.anchor == 0 {
                    b.anchor = tick
                }
                let duration = if b.visible {
                    b.config.on_tick_ms
                } else {
                    b.config.off_tick_ms
                }
                .unwrap_or(f64::NAN);
                if tick.wrapping_sub(b.anchor) as f64 > duration {
                    b.anchor = tick;
                    b.visible = !b.visible
                }
            } else if b.config.lit_up {
                b.visible = true
            }
            b.last = sprite(m, b.visible && facing(m, camera, b.back, &b.normals));
        }
        Ok(self.bindings.iter().map(|b| b.last.clone()).collect())
    }
    pub fn frame(
        &mut self,
        time: f64,
        camera: V,
        attachments: &[[f64; 16]],
        enabled: bool,
        front: bool,
        rear: bool,
    ) -> Result<Vec<LampSprite>, RuntimeError> {
        self.pair(true, front);
        self.pair(false, rear);
        self.update(time, camera, attachments, enabled)
    }
    pub fn frozen(&mut self, camera: V) -> Vec<LampSprite> {
        if let Some(frame) = &mut self.last_frame {
            frame.camera = camera;
        }
        self.bindings
            .iter()
            .map(|binding| binding.last.clone())
            .collect()
    }
    pub fn state(&self) -> Vec<f64> {
        self.bindings
            .iter()
            .flat_map(|b| {
                [
                    b.anchor as f64,
                    b.visible as u8 as f64,
                    b.last.visible as u8 as f64,
                    b.last.center[0],
                    b.last.center[1],
                    b.last.center[2],
                    b.last.scale[0],
                    b.last.scale[1],
                ]
            })
            .collect()
    }
    pub(crate) fn config_json(&self) -> Result<String, RuntimeError> {
        serde_json::to_string(&self.config).map_err(error)
    }
    pub fn command(&mut self, op: u32, v: &[f64], text: &str) -> Result<Vec<f64>, RuntimeError> {
        match op {
            1 => {
                if v.len() < 6 {
                    return Err(error("Lamp frame layout"));
                }
                let count = v[5] as usize;
                if v.len() != 6 + count * 16 {
                    return Err(error("Lamp frame matrix count"));
                }
                let attachments = v[6..]
                    .chunks_exact(16)
                    .map(|m| m.try_into().unwrap())
                    .collect::<Vec<_>>();
                self.update(v[0], [v[2], v[3], v[4]], &attachments, v[1] != 0.)?;
                Ok(self.state())
            }
            2 => {
                self.pair(text == "front", v.first().copied().unwrap_or(0.) != 0.);
                Ok(self.state())
            }
            3 => {
                self.pair(true, false);
                self.pair(false, false);
                Ok(self.state())
            }
            4 => {
                let v = value(text)?;
                Ok(vec![facing(
                    &serde_json::from_value(v["matrix"].clone()).map_err(error)?,
                    vec3(&v["camera"])?,
                    v["back"].as_bool().unwrap_or(false),
                    &v["normals"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(vec3)
                        .collect::<Result<Vec<_>, _>>()?,
                ) as u8 as f64])
            }
            5 => Ok(self.state()),
            6 => {
                if let Some(frame) = self.last_frame.clone() {
                    self.update(
                        v.first().copied().unwrap_or(frame.time),
                        frame.camera,
                        &frame.attachments,
                        v.get(1).map_or(frame.enabled, |v| *v != 0.),
                    )?;
                }
                Ok(self.state())
            }
            7 => {
                if v.len() != 3 {
                    return Err(error("Lamp frozen camera layout"));
                }
                self.frozen([v[0], v[1], v[2]]);
                Ok(self.state())
            }
            _ => Err(error("Unknown lamp reducer command")),
        }
    }
}
// PARITY-LOCK(lamp-Number-matrix): preserve Three inverse-transpose,
// normalization reciprocal and Sprite compose arithmetic. Candidate glam/SIMD
// normal transforms risk singular/negative-scale and strict facing thresholds;
// require source matrix/facing/sprite oracles + CPU/GPU A/B; NOT_MEASURED.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectionRecord {
    pub(crate) attachment_slot: u32,
    pub(crate) source: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Projection {
    pub(crate) records: Vec<ProjectionRecord>,
    pub(crate) normal_record_count: usize,
    tail_lamp_size: f64,
    tail_lamp_color_source: Option<String>,
    short_trail_size: f64,
    short_trail_color_source: Option<String>,
    tail_lamp_lifetime_seconds: f64,
    maximum_records: usize,
}
pub(crate) fn project(v: &Value, mode: &str) -> Projection {
    let mut records = vec![];
    if n(v, "tailLampSize") > 0. {
        for slot in [14, 15] {
            records.push(ProjectionRecord {
                attachment_slot: slot,
                source: "tail-lamp".into(),
            })
        }
    }
    let normal_record_count = records.len();
    if n(v, "shortTrailTailLampSize") > 0. {
        for slot in v["shortTrailAttachmentSlots"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if records.len() < 16 {
                records.push(ProjectionRecord {
                    attachment_slot: slot.as_u64().unwrap_or(0) as u32,
                    source: "short-trail".into(),
                })
            }
        }
    }
    Projection {
        records,
        normal_record_count,
        tail_lamp_size: n(v, "tailLampSize"),
        tail_lamp_color_source: v["tailLampColorSource"].as_str().map(String::from),
        short_trail_size: n(v, "shortTrailTailLampSize"),
        short_trail_color_source: v["shortTrailTailLampColorSource"]
            .as_str()
            .map(String::from),
        tail_lamp_lifetime_seconds: f(if mode == "shadow" { 0.4 } else { 0.09 }),
        maximum_records: 16,
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Sample {
    left: V,
    right: V,
    center: V,
    direction: V,
    scale: f64,
    age_seconds: f64,
    lifetime_fraction: f64,
}
impl Default for Sample {
    fn default() -> Self {
        Self {
            left: [0.; 3],
            right: [0.; 3],
            center: [0.; 3],
            direction: [0.; 3],
            scale: 1.,
            age_seconds: 0.,
            lifetime_fraction: 0.,
        }
    }
}
fn hypot(v: V) -> f64 {
    crate::race_transfer::number_hypot3(v[0], v[1], v[2])
}

impl Sample {
    fn write(&mut self, center: V, direction: V, scale: f64, width: f64) {
        let length = hypot(direction);
        let x = if length > 0. {
            f(direction[0] / length)
        } else {
            0.
        };
        let z = if length > 0. {
            f(direction[2] / length)
        } else {
            0.
        };
        let side = [f(-z), 0., f(x)];
        let length = hypot(side);
        let nx = if length > 0. { f(side[0] / length) } else { 0. };
        let nz = if length > 0. { f(side[2] / length) } else { 0. };
        let half = f(f(f(width) * f(scale)) * 0.5);
        let ox = f(nx * half);
        let oz = f(nz * half);
        self.left = [f(center[0] - ox), center[1], f(center[2] - oz)];
        self.right = [f(center[0] + ox), center[1], f(center[2] + oz)];
        self.center = center;
        self.direction = direction;
        self.scale = scale;
        self.age_seconds = 0.;
        self.lifetime_fraction = 0.;
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct History {
    active: bool,
    activation_pending: bool,
    activation_started_ms: u32,
    last_update_ms: u32,
    width: f64,
    history: Vec<usize>,
    pool: Vec<usize>,
    samples: Vec<Sample>,
}
#[derive(Clone, Copy)]
struct Frame {
    center: V,
    direction: V,
    scale: f64,
}
pub(crate) const TAIL_VERTEX_CAPACITY: usize = 192;

pub struct Tail {
    projection: Projection,
    presentation: String,
    records: Vec<History>,
    last_draws: Vec<WeatherDraw>,
}
fn color(source: Option<&str>) -> [f64; 3] {
    let values = source.map(|s| {
        s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .split_whitespace()
            // FromStr uses host Number(string), including NaN/Infinity and radix prefixes.
            .map(crate::number_math::parse)
            .collect::<Vec<_>>()
    });
    if let Some(v) = values {
        if v.len() == 4
            && v.iter()
                .all(|v| v.is_finite() && v.fract() == 0. && *v >= 0. && *v <= 255.)
        {
            return [v[1], v[2], v[3]];
        }
    }
    [255., 0., 0.]
}
impl Tail {
    pub fn new(text: &str) -> Result<Self, RuntimeError> {
        let v = value(text)?;
        let projection = if v.get("projection").is_some() {
            serde_json::from_value(v["projection"].clone()).map_err(error)?
        } else {
            project(&v["config"], s(&v, "mode"))
        };
        if projection.records.len() > 16 {
            return Err(error("Tail source capacity"));
        }
        let records = projection
            .records
            .iter()
            .map(|record| History {
                active: false,
                activation_pending: false,
                activation_started_ms: 0,
                last_update_ms: 0,
                width: if record.source == "tail-lamp" {
                    projection.tail_lamp_size
                } else {
                    projection.short_trail_size
                },
                history: vec![],
                pool: (0..47).collect(),
                samples: vec![Sample::default(); 47],
            })
            .collect();
        let last_draws = vec![WeatherDraw::default(); projection.records.len()];
        Ok(Self {
            projection,
            presentation: v["presentation"].as_str().unwrap_or("driving").into(),
            records,
            last_draws,
        })
    }
    pub fn set_state(&mut self, state: f64, time: f64) {
        if state == 1. || state == 2. {
            return;
        }
        let tick = word(time);
        for record in &mut self.records {
            if state != 0. {
                if record.active || record.activation_pending {
                    continue;
                }
                if self.presentation == "driving" {
                    record.pool.append(&mut record.history)
                }
                record.activation_pending = true;
                record.activation_started_ms = tick;
            } else {
                record.active = false;
                record.activation_pending = false;
            }
        }
    }
    pub fn reset(&mut self) {
        self.last_draws.fill_with(WeatherDraw::default);
        for r in &mut self.records {
            r.pool.append(&mut r.history);
            r.active = false;
            r.activation_pending = false;
            r.activation_started_ms = 0;
            r.last_update_ms = 0;
        }
    }
    fn update(&mut self, time: f64, frames: &[Option<Frame>]) -> Result<(), RuntimeError> {
        let tick = word(time);
        for (index, r) in self.records.iter_mut().enumerate() {
            if r.activation_pending && tick.wrapping_sub(r.activation_started_ms) >= 100 {
                r.activation_pending = false;
                r.active = true;
                r.last_update_ms = tick
            }
            if !r.active {
                continue;
            }
            let frame = frames.get(index).copied().flatten();
            if self.presentation == "garage-preview" {
                if let Some(frame) = frame {
                    if r.history.is_empty() {
                        for segment in 0..2 {
                            let id = r
                                .pool
                                .pop()
                                .ok_or_else(|| error("KartTrailRuntime history pool exhausted."))?;
                            let center = [
                                frame.center[0],
                                frame.center[1],
                                f(frame.center[2] - segment as f64 * f(1.3)),
                            ];
                            r.samples[id].write(center, [0., 0., 1.], frame.scale, r.width);
                            r.samples[id].lifetime_fraction = segment as f64;
                            r.history.push(id)
                        }
                    }
                    for id in &r.history {
                        r.samples[*id].scale = frame.scale
                    }
                }
                r.last_update_ms = tick;
                continue;
            }
            let elapsed = if r.last_update_ms == 0 {
                0
            } else {
                tick.wrapping_sub(r.last_update_ms)
            };
            r.last_update_ms = tick;
            let lifetime = if index < self.projection.normal_record_count {
                self.projection.tail_lamp_lifetime_seconds
            } else {
                f(self.projection.tail_lamp_lifetime_seconds * f(0.6000000238418579))
            };
            if r.history.len() < 47 {
                if let Some(frame) = frame {
                    let id = r
                        .pool
                        .pop()
                        .ok_or_else(|| error("KartTrailRuntime history pool exhausted."))?;
                    r.samples[id].write(frame.center, frame.direction, frame.scale, r.width);
                    r.history.push(id)
                }
            }
            let seconds = f(f(elapsed as f64) * f(0.001));
            let mut retained = 0;
            for i in 0..r.history.len() {
                let id = r.history[i];
                let sample = &mut r.samples[id];
                let age = f(sample.age_seconds + seconds);
                if age >= lifetime {
                    r.pool.push(id);
                    continue;
                }
                sample.age_seconds = age;
                sample.lifetime_fraction = f((age / lifetime).min(1.));
                r.history[retained] = id;
                retained += 1;
            }
            r.history.truncate(retained);
        }
        Ok(())
    }
    fn update_matrices(
        &mut self,
        time: f64,
        root: &[f64; 16],
        attachments: &[Option<[f64; 16]>],
    ) -> Result<(), RuntimeError> {
        let scale = if self.records.is_empty() {
            1.
        } else {
            hypot([root[4], root[5], root[6]])
        };
        let frames = attachments
            .iter()
            .map(|matrix| {
                matrix.map(|m| Frame {
                    center: [m[12], m[13], m[14]],
                    direction: [root[4], root[5], root[6]],
                    scale,
                })
            })
            .collect::<Vec<_>>();
        self.update(time, &frames)
    }
    fn strip(&self, index: usize, camera: V, driving: bool) -> Vec<f64> {
        let Some(r) = self.records.get(index).filter(|r| r.active) else {
            return vec![];
        };
        let mut vertices = vec![];
        for (i, id) in r.history.iter().enumerate() {
            let sample = &r.samples[*id];
            let mut direction = sample.direction;
            if driving {
                let previous = &r.samples[*r.history.get(i.wrapping_sub(1)).unwrap_or(id)];
                let next = &r.samples[*r.history.get(i + 1).unwrap_or(id)];
                let delta =
                    std::array::from_fn(|axis| f(next.center[axis] - previous.center[axis]));
                if delta.iter().any(|v| *v != 0.) {
                    direction = delta
                }
            }
            let view: V = std::array::from_fn(|axis| f(camera[axis] - sample.center[axis]));
            let cross = [
                f(view[1] * direction[2] - view[2] * direction[1]),
                f(view[2] * direction[0] - view[0] * direction[2]),
                f(view[0] * direction[1] - view[1] * direction[0]),
            ];
            let length = hypot(cross);
            let normal: V = std::array::from_fn(|axis| {
                if length > 0. {
                    f(cross[axis] / length)
                } else {
                    0.
                }
            });
            let half = f(f(f(r.width) * f(sample.scale)) * 0.5);
            let offset: V = std::array::from_fn(|axis| f(normal[axis] * half));
            let fraction = f(sample.lifetime_fraction.max(0.).min(1.));
            for (side, sign) in [(-1., 0.), (1., 1.)] {
                vertices.extend((0..3).map(|axis| {
                    f(if side < 0. {
                        sample.center[axis] - offset[axis]
                    } else {
                        sample.center[axis] + offset[axis]
                    })
                }));
                vertices.extend([sign, fraction]);
            }
        }
        vertices
    }
    pub fn frame(
        &mut self,
        time: f64,
        state: f64,
        root: &[f64; 16],
        attachments: &[[f64; 16]],
        camera: V,
    ) -> Result<Vec<WeatherDraw>, RuntimeError> {
        self.set_state(state, time);
        self.update_matrices(
            time,
            root,
            &attachments.iter().map(|v| Some(*v)).collect::<Vec<_>>(),
        )?;
        let draws = (0..self.records.len())
            .map(|index| {
                let strip = self.strip(index, camera, self.presentation == "driving");
                let tint = color(if index < self.projection.normal_record_count {
                    self.projection.tail_lamp_color_source.as_deref()
                } else {
                    self.projection.short_trail_color_source.as_deref()
                });
                let mut vertices = vec![];
                for segment in 0..(strip.len() / 10).saturating_sub(1) {
                    for vertex in [
                        segment * 2,
                        segment * 2 + 1,
                        segment * 2 + 2,
                        segment * 2 + 3,
                    ] {
                        vertices
                            .extend(strip[vertex * 5..vertex * 5 + 5].iter().map(|v| *v as f32));
                        vertices.extend([
                            f(tint[0] / 255.) as f32,
                            f(tint[1] / 255.) as f32,
                            f(tint[2] / 255.) as f32,
                            1.,
                        ]);
                    }
                }
                let count = vertices.len() / 36 * 6;
                WeatherDraw {
                    vertices,
                    count,
                    visible: count > 0,
                }
            })
            .collect::<Vec<_>>();
        self.last_draws = draws.clone();
        Ok(draws)
    }
    pub fn snapshot(&self) -> Vec<WeatherDraw> {
        self.last_draws.clone()
    }
    pub(crate) fn projection_json(&self) -> Result<String, RuntimeError> {
        serde_json::to_string(&self.projection).map_err(error)
    }
    pub(crate) fn records_json(&self) -> Result<String, RuntimeError> {
        serde_json::to_string(&self.records).map_err(error)
    }
    pub fn command(&mut self, op: u32, v: &[f64], _: &str) -> Result<Vec<f64>, RuntimeError> {
        match op {
            1 => {
                if v.len() < 2 || v.len() != 2 + v[1] as usize * 8 {
                    return Err(error("Tail frame layout"));
                }
                let frames = v[2..]
                    .chunks_exact(8)
                    .map(|v| {
                        if v[0] == 0. {
                            None
                        } else {
                            Some(Frame {
                                center: [v[1], v[2], v[3]],
                                direction: [v[4], v[5], v[6]],
                                scale: v[7],
                            })
                        }
                    })
                    .collect::<Vec<_>>();
                self.update(v[0], &frames)?;
                Ok(vec![])
            }
            2 => {
                if v.len() != 2 {
                    return Err(error("Tail state layout"));
                }
                self.set_state(v[0], v[1]);
                Ok(vec![])
            }
            3 => {
                self.reset();
                Ok(vec![])
            }
            4 => {
                if self.presentation == "garage-preview" {
                    self.reset()
                }
                Ok(vec![])
            }
            5 => {
                if v.len() < 18 || v.len() != 18 + v[17] as usize * 17 {
                    return Err(error("Tail matrices layout"));
                }
                let matrices = v[18..]
                    .chunks_exact(17)
                    .map(|v| {
                        if v[0] == 0. {
                            None
                        } else {
                            Some(v[1..].try_into().unwrap())
                        }
                    })
                    .collect::<Vec<_>>();
                self.update_matrices(v[0], &v[1..17].try_into().unwrap(), &matrices)?;
                Ok(vec![])
            }
            7 => {
                if v.len() != 4 && v.len() != 5 {
                    return Err(error("Tail geometry layout"));
                }
                Ok(self.strip(
                    v[0] as usize,
                    [v[1], v[2], v[3]],
                    v.get(4)
                        .map_or(self.presentation == "driving", |value| *value != 0.),
                ))
            }
            8 => {
                let index = v.first().copied().unwrap_or(0.) as usize;
                let tint = color(if index < self.projection.normal_record_count {
                    self.projection.tail_lamp_color_source.as_deref()
                } else {
                    self.projection.short_trail_color_source.as_deref()
                });
                Ok(tint.to_vec())
            }
            9 => {
                let index = v.first().copied().unwrap_or(0.) as usize;
                let capacity = v.get(1).copied().unwrap_or(TAIL_VERTEX_CAPACITY as f64) as usize;
                if capacity > TAIL_VERTEX_CAPACITY {
                    return Err(error("Tail geometry capacity"));
                }
                let tint = color(if index < self.projection.normal_record_count {
                    self.projection.tail_lamp_color_source.as_deref()
                } else {
                    self.projection.short_trail_color_source.as_deref()
                });
                let mut output = Vec::with_capacity(capacity * 4 + capacity.saturating_sub(2) * 3);
                for _ in 0..capacity {
                    output.extend([f(tint[0] / 255.), f(tint[1] / 255.), f(tint[2] / 255.), 1.]);
                }
                for vertex in 0..capacity.saturating_sub(2) {
                    if vertex % 2 == 0 {
                        output.extend([vertex as f64, (vertex + 1) as f64, (vertex + 2) as f64]);
                    } else {
                        output.extend([(vertex + 1) as f64, vertex as f64, (vertex + 2) as f64]);
                    }
                }
                Ok(output)
            }
            _ => Err(error("Unknown tail reducer command")),
        }
    }
    pub fn stats(&self) -> [f64; 3] {
        [
            self.records.len() as f64,
            self.records.iter().map(|r| r.history.len()).sum::<usize>() as f64,
            self.records.iter().map(|r| r.samples.len()).sum::<usize>() as f64,
        ]
    }
}
// Optimization note (tail-history-and-strip): retain pool order, unsigned deadlines,
// explicit f32 boundaries and host Math.hypot. Candidate ring buffers and
// SIMD billboarding risk public sample identity, ageing and degenerate signed
// zero; require history/strip oracle and CPU/GPU A/B; NOT_MEASURED.

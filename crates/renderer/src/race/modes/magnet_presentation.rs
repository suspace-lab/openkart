//! Original magnetic crosshair, beam and overlay Number arithmetic. Resource,
//! visibility, model-controller and WebAudio callbacks stay at their old seams.
use crate::{RuntimeError, RuntimeErrorExt};
use openkart_simulation::app_runtime as core;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, RuntimeError>;
type V = [f64; 3];
type M = [f64; 16];
const CLIENT_TO_WORLD: M = [
    1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
];
fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn number(v: &Value) -> f64 {
    match v["$number"].as_str() {
        Some("NaN") => f64::NAN,
        Some("Infinity") => f64::INFINITY,
        Some("-Infinity") => f64::NEG_INFINITY,
        _ => v.as_f64().unwrap_or(0.),
    }
}
#[derive(Clone, Copy)]
struct VisualNumber(f64);

impl Serialize for VisualNumber {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let value = self.0;
        if value.is_finite() {
            return serializer.serialize_f64(value);
        }
        let tag = if value.is_nan() {
            "NaN"
        } else if value.is_sign_positive() {
            "Infinity"
        } else {
            "-Infinity"
        };
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry("$number", tag)?;
        map.end()
    }
}

fn numbers<const N: usize>(v: [f64; N]) -> [VisualNumber; N] {
    v.map(VisualNumber)
}
fn vector(v: &Value) -> V {
    [number(&v["x"]), number(&v["y"]), number(&v["z"])]
}
fn matrix(v: &Value) -> Result<M> {
    let a = v
        .as_array()
        .filter(|a| a.len() == 16)
        .ok_or_else(|| error("Magnet camera matrix layout"))?;
    Ok(std::array::from_fn(|i| number(&a[i])))
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalize(v: V) -> V {
    let length = dot(v, v).sqrt();
    // Three.Vector3.divideScalar multiplies by the reciprocal. host `length||1`
    // also chooses1 for NaN, preserving the original nonfinite visual edges.
    let inverse = 1.
        / if length == 0. || length.is_nan() {
            1.
        } else {
            length
        };
    v.map(|x| x * inverse)
}
fn project(v: V, m: M) -> V {
    let [x, y, z] = v;
    let w = 1. / (m[3] * x + m[7] * y + m[11] * z + m[15]);
    [
        (m[0] * x + m[4] * y + m[8] * z + m[12]) * w,
        (m[1] * x + m[5] * y + m[9] * z + m[13]) * w,
        (m[2] * x + m[6] * y + m[10] * z + m[14]) * w,
    ]
}
fn beam(p: V, target: V, source_right: V) -> M {
    let forward = normalize(std::array::from_fn(|i| target[i] - p[i]));
    let mut right = cross([0., 1., 0.], forward);
    right = if dot(right, right) == 0. {
        source_right
    } else {
        normalize(right)
    };
    let up = normalize(cross(forward, right));
    let m = [
        right[0],
        -right[2],
        right[1],
        0.,
        -forward[0],
        forward[2],
        -forward[1],
        0.,
        up[0],
        -up[2],
        up[1],
        0.,
        p[0],
        -p[2],
        p[1],
        1.,
    ];
    core::matrix_multiply(CLIENT_TO_WORLD, m)
}
fn serialize_number<S: Serializer>(
    value: &f64,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    VisualNumber(*value).serialize(serializer)
}

#[derive(Clone, Serialize)]
struct Use {
    #[serde(serialize_with = "serialize_number")]
    instance: f64,
    #[serde(rename = "atMs", serialize_with = "serialize_number")]
    at: f64,
    #[serde(rename = "targetId")]
    target: Option<String>,
}
impl Use {
    fn read(v: &Value) -> Option<Self> {
        v.is_object().then(|| Self {
            instance: number(&v["instance"]),
            at: number(&v["atMs"]),
            target: v["targetId"].as_str().map(str::to_owned),
        })
    }
}

fn serialize_view_matrix<S: Serializer>(
    matrix: &Option<M>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    matrix.map(numbers).serialize(serializer)
}

#[derive(Clone, Serialize)]
struct View {
    id: String,
    visible: bool,
    #[serde(serialize_with = "serialize_view_matrix")]
    matrix: Option<M>,
}
pub(crate) struct CrosshairSprite {
    pub index: usize,
    pub position: V,
    pub size: f64,
    pub rotation: f64,
}
#[derive(Serialize)]
struct CrosshairIntent {
    index: i8,
    sound: Option<&'static str>,
    stop: bool,
}

#[derive(Serialize)]
struct Crosshair {
    #[serde(flatten)]
    intent: CrosshairIntent,
    visible: bool,
    #[serde(flatten)]
    geometry: Option<CrosshairGeometry>,
}

#[derive(Serialize)]
struct CrosshairGeometry {
    position: [VisualNumber; 3],
    size: f64,
    rotation: f64,
}

struct CrosshairInput {
    intent: CrosshairIntent,
    frame: Option<CrosshairFrame>,
}

struct CrosshairFrame {
    position: V,
    target: Option<V>,
    forward: V,
    up: V,
    view: M,
    projection: M,
    time: u32,
    width: f64,
    height: f64,
    aim: Option<CrosshairAim>,
}

struct CrosshairAim {
    body: super::MagnetBody,
    target: V,
}

impl CrosshairInput {
    fn from_wire(command: &Value) -> Result<Self> {
        let intent = crosshair_intent(command);
        let frame = if intent.index >= 0 {
            let local = &command["local"];
            let target = &command["target"];
            let view = matrix(&command["worldInverse"])?;
            let projection = matrix(&command["projection"])?;
            Some(CrosshairFrame {
                position: vector(&local["position"]),
                target: target.is_object().then(|| vector(&target["position"])),
                forward: vector(&local["forward"]),
                up: vector(&local["up"]),
                view,
                projection,
                time: core::number_word(number(&command["time"])),
                width: number(&command["width"]),
                height: number(&command["height"]),
                aim: (intent.index == 1).then(|| CrosshairAim {
                    body: super::MagnetBody::from_command(local),
                    target: super::magnet::position(&target["position"]),
                }),
            })
        } else {
            None
        };
        Ok(Self { intent, frame })
    }
}

impl Crosshair {
    fn sample(input: CrosshairInput) -> Self {
        let mut crosshair = Self {
            intent: input.intent,
            visible: false,
            geometry: None,
        };
        let Some(frame) = input.frame else {
            return crosshair;
        };
        let offset: V = std::array::from_fn(|axis| frame.up[axis] * 1.5 - frame.forward[axis] * 2.);
        let screen = |position: V| {
            project(
                project(
                    std::array::from_fn(|axis| position[axis] + offset[axis]),
                    frame.view,
                ),
                frame.projection,
            )
        };
        let origin = screen(frame.position);
        let target = frame.target.map(screen);
        let time = frame.time;
        let (point, size) = match (crosshair.intent.index, target, frame.aim) {
            (1, Some(target), Some(aim)) => {
                let score = aim.body.aim(aim.target);
                let blend = f64::from((score - 0.1_f32) / 0.9_f32);
                (
                    std::array::from_fn(|axis| {
                        target[axis] + (origin[axis] - target[axis]) * blend
                    }),
                    128. + 128. * blend.max(0.).sqrt(),
                )
            }
            (2, Some(target), _) => (target, 64. + f64::from(time % 200) * 64. / 200.),
            _ => (origin, 256.),
        };
        let in_depth = |z| (-1. ..=1.).contains(&z);
        crosshair.visible = in_depth(origin[2]) && target.is_none_or(|point| in_depth(point[2]));
        // P872 compiled constant, in radians with Web screen Y up.
        const P872_PI: f64 = 3.141592025756836;
        crosshair.geometry = Some(CrosshairGeometry {
            position: numbers([
                point[0] * frame.width / 2.,
                point[1] * frame.height / 2.,
                0.,
            ]),
            size,
            rotation: -f64::from((time / 20) % 360) * P872_PI / 180.,
        });
        crosshair
    }
}

#[derive(Serialize)]
struct Overlay {
    bounds: [VisualNumber; 6],
    #[serde(flatten)]
    output: OverlayOutput,
}

#[derive(Serialize)]
#[serde(untagged)]
enum OverlayOutput {
    Projection {
        matrix: [VisualNumber; 16],
        inverse: [VisualNumber; 16],
    },
    Invalid {
        error: String,
    },
}

#[derive(Serialize)]
struct Observation<'a> {
    uses: &'a [(String, Use)],
    #[serde(serialize_with = "serialize_instances")]
    instances: &'a [(String, f64)],
}

fn serialize_instances<S: Serializer>(
    instances: &[(String, f64)],
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.collect_seq(
        instances
            .iter()
            .map(|(id, value)| (id, VisualNumber(*value))),
    )
}

#[derive(Serialize)]
struct Snapshot<'a> {
    observation: Observation<'a>,
    crosshair: &'a Option<Crosshair>,
    overlay: &'a Option<Overlay>,
    models: &'a [String],
    views: &'a [View],
}

struct EffectInput<'a> {
    id: &'a str,
    instance: f64,
    end: bool,
    at: f64,
    target: Option<&'a str>,
}

impl<'a> EffectInput<'a> {
    fn from_wire(id: &'a str, command: &'a Value) -> Self {
        let effect = &command["effect"];
        Self {
            id,
            instance: number(&effect["instance"]),
            end: text(effect, "action") == "end",
            at: number(&command["atMs"]),
            target: effect["targetId"].as_str(),
        }
    }
}

enum EffectOutcome {
    Ignored,
    Ended,
    Started,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EffectReceipt<'a> {
    reset: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    at_ms: Option<&'a Value>,
    observation: Observation<'a>,
}

struct VisibilityInput<'a> {
    id: &'a str,
    time: f64,
    used_at: Option<f64>,
    has_endpoints: bool,
    aiming: bool,
}

impl<'a> VisibilityInput<'a> {
    fn from_wire(id: &'a str, command: &Value) -> Self {
        let usage = &command["use"];
        Self {
            id,
            time: number(&command["time"]),
            used_at: usage.is_object().then(|| number(&usage["atMs"])),
            has_endpoints: command["from"].is_object() && command["to"].is_object(),
            aiming: text(&command["state"], "phase") == "aim",
        }
    }
}

#[derive(Serialize)]
struct Visibility {
    eligible: bool,
    stop: bool,
    expire: bool,
}

struct BeamInput {
    from: V,
    to: V,
    right: V,
    restart: bool,
}

impl BeamInput {
    fn from_wire(command: &Value) -> Option<Self> {
        command["visible"].as_bool().unwrap_or(false).then(|| Self {
            from: vector(&command["from"]["position"]),
            to: vector(&command["to"]["position"]),
            right: vector(&command["from"]["right"]),
            restart: command["voiceIdentity"] != command["identity"],
        })
    }
}

#[derive(Serialize)]
struct BeamReply {
    visible: bool,
    #[serde(flatten)]
    frame: Option<BeamFrame>,
}

#[derive(Serialize)]
struct BeamFrame {
    matrix: [VisualNumber; 16],
    restart: bool,
}

struct OverlayInput {
    width: f64,
    height: f64,
    zoom: f64,
    view: Option<OverlayViewport>,
    coordinate: f64,
}

struct OverlayViewport {
    full_width: f64,
    full_height: f64,
    offset_x: f64,
    offset_y: f64,
    width: f64,
    height: f64,
}

impl OverlayInput {
    fn from_wire(command: &Value) -> Self {
        let view = &command["view"];
        Self {
            width: number(&command["width"]),
            height: number(&command["height"]),
            zoom: number(&command["zoom"]),
            view: view["enabled"]
                .as_bool()
                .unwrap_or(false)
                .then(|| OverlayViewport {
                    full_width: number(&view["fullWidth"]),
                    full_height: number(&view["fullHeight"]),
                    offset_x: number(&view["offsetX"]),
                    offset_y: number(&view["offsetY"]),
                    width: number(&view["width"]),
                    height: number(&view["height"]),
                }),
            coordinate: number(&command["coordinateSystem"]),
        }
    }
}

impl Overlay {
    fn sample(input: OverlayInput) -> Self {
        let OverlayInput {
            width,
            height,
            zoom,
            view,
            coordinate,
        } = input;
        let left = -width / 2.;
        let right = width / 2.;
        let top = height / 2.;
        let bottom = -height / 2.;
        let dx = (right - left) / (2. * zoom);
        let dy = (top - bottom) / (2. * zoom);
        let cx = (right + left) / 2.;
        let cy = (top + bottom) / 2.;
        let (mut l, mut r, mut t, mut b) = (cx - dx, cx + dx, cy + dy, cy - dy);
        if let Some(view) = view {
            let sx = (right - left) / view.full_width / zoom;
            let sy = (top - bottom) / view.full_height / zoom;
            l += sx * view.offset_x;
            r = l + sx * view.width;
            t -= sy * view.offset_y;
            b = t - sy * view.height;
        }
        let bounds = numbers([left, right, top, bottom, -1., 1.]);
        if coordinate != 2000. && coordinate != 2001. {
            return Self {
                bounds,
                output: OverlayOutput::Invalid {
                    error: format!(
                        "THREE.Matrix4.makeOrthographic(): Invalid coordinate system: {coordinate}"
                    ),
                },
            };
        }
        let iw = 1. / (r - l);
        let ih = 1. / (t - b);
        let id = 1. / (1. - (-1.));
        let x = (r + l) * iw;
        let y = (t + b) * ih;
        let (z, tz) = if coordinate == 2000. {
            (-2. * id, (1. + (-1.)) * id)
        } else {
            (-1. * id, -1. * id)
        };
        let m = [
            2. * iw,
            0.,
            0.,
            0.,
            0.,
            2. * ih,
            0.,
            0.,
            0.,
            0.,
            z,
            0.,
            -x,
            -y,
            -tz,
            1.,
        ];
        Self {
            bounds,
            output: OverlayOutput::Projection {
                matrix: numbers(m),
                inverse: numbers(core::matrix_inverse(m)),
            },
        }
    }
}

pub struct Owner {
    local: String,
    models: Vec<String>,
    uses: Vec<(String, Use)>,
    instances: Vec<(String, f64)>,
    views: Vec<View>,
    crosshair: Option<Crosshair>,
    overlay: Option<Overlay>,
}
fn crosshair_intent(c: &Value) -> CrosshairIntent {
    let state = &c["state"];
    let target = c["target"].is_object();
    if text(state, "phase") == "aim" && c["local"].is_object() {
        let locked = state["locked"].as_bool().unwrap_or(false);
        let (index, sound) = if locked {
            (2, "ontarget")
        } else if target {
            (1, "inrange")
        } else {
            (0, "aiming")
        };
        CrosshairIntent {
            index,
            sound: Some(sound),
            stop: false,
        }
    } else {
        CrosshairIntent {
            index: -1,
            sound: None,
            stop: text(state, "phase") != "use",
        }
    }
}
impl Owner {
    pub fn new(v: &Value) -> Result<Self> {
        let local = v["localId"]
            .as_str()
            .ok_or_else(|| error("Missing magnet local identity"))?
            .to_owned();
        if local.len() > 256 {
            return Err(error("Magnet local identity budget"));
        }
        Ok(Self {
            local,
            models: vec![],
            uses: vec![],
            instances: vec![],
            views: vec![],
            crosshair: None,
            overlay: None,
        })
    }
    fn observation(&self) -> Observation<'_> {
        Observation {
            uses: &self.uses,
            instances: &self.instances,
        }
    }

    pub fn snapshot(&self) -> Value {
        json!(Snapshot {
            observation: self.observation(),
            crosshair: &self.crosshair,
            overlay: &self.overlay,
            models: &self.models,
            views: &self.views,
        })
    }
    pub fn stats(&self) -> [f64; 4] {
        [
            self.models.len() as f64,
            self.uses.len() as f64,
            self.instances.len() as f64,
            self.views.len() as f64,
        ]
    }
    pub fn placements(&self) -> Vec<(String, M, bool)> {
        self.views
            .iter()
            // Cold/never-visible beams remain registered hidden sources. The
            // renderer still validates their author roster before any use.
            .map(|v| {
                (
                    v.id.clone(),
                    v.matrix.unwrap_or([
                        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
                    ]),
                    v.visible,
                )
            })
            .collect()
    }
    pub fn overlay(&self) -> Option<(M, Option<CrosshairSprite>)> {
        let OverlayOutput::Projection { matrix, .. } = &self.overlay.as_ref()?.output else {
            return None;
        };
        let sprite = self.crosshair.as_ref().and_then(|crosshair| {
            let geometry = crosshair.geometry.as_ref()?;
            let index = crosshair.intent.index;
            (crosshair.visible && (0..3).contains(&index)).then(|| CrosshairSprite {
                index: index as usize,
                position: geometry.position.map(|v| v.0),
                size: if geometry.size.is_finite() {
                    geometry.size
                } else {
                    0.
                },
                rotation: geometry.rotation,
            })
        });
        Some((matrix.map(|v| v.0), sprite))
    }
    fn set_models(&mut self, ids: Vec<String>) -> Result<()> {
        if ids.len() > 512
            || ids
                .iter()
                .enumerate()
                .any(|(i, id)| id.len() > 256 || ids[..i].contains(id))
        {
            return Err(error("Magnet model identity budget"));
        }
        self.views = ids
            .iter()
            .map(|id| {
                self.views
                    .iter()
                    .find(|view| &view.id == id)
                    .cloned()
                    .unwrap_or(View {
                        id: id.clone(),
                        visible: false,
                        matrix: None,
                    })
            })
            .collect();
        self.models = ids;
        Ok(())
    }

    fn receive(&mut self, input: EffectInput<'_>) -> EffectOutcome {
        if !self.models.iter().any(|id| id == input.id) {
            return EffectOutcome::Ignored;
        }
        let previous = self
            .instances
            .iter()
            .find(|(id, _)| id == input.id)
            .map_or(0., |(_, value)| *value);
        if input.end && input.instance < previous || !input.end && !(input.instance > previous) {
            return EffectOutcome::Ignored;
        }
        if let Some((_, value)) = self.instances.iter_mut().find(|(id, _)| id == input.id) {
            *value = input.instance;
        } else {
            self.instances.push((input.id.to_owned(), input.instance));
        }
        if input.end {
            self.uses.retain(|(id, _)| id != input.id);
            EffectOutcome::Ended
        } else {
            let value = Use {
                instance: input.instance,
                at: input.at,
                target: input.target.map(str::to_owned),
            };
            if let Some((_, entry)) = self.uses.iter_mut().find(|(id, _)| id == input.id) {
                *entry = value;
            } else {
                self.uses.push((input.id.to_owned(), value));
            }
            EffectOutcome::Started
        }
    }

    fn visibility(&self, input: VisibilityInput<'_>) -> Visibility {
        Visibility {
            eligible: input
                .used_at
                .is_some_and(|at| input.time >= at && input.time - at < 3000.)
                && input.has_endpoints,
            stop: input.id != self.local || !input.aiming,
            expire: input.used_at.is_some_and(|at| input.time - at >= 3000.),
        }
    }

    fn set_beam(&mut self, id: &str, input: Option<BeamInput>) -> Result<BeamReply> {
        let view = self
            .views
            .iter_mut()
            .find(|view| view.id == id)
            .ok_or_else(|| error("Foreign magnet visual model"))?;
        view.visible = input.is_some();
        let frame = input.map(|input| {
            let matrix = beam(input.from, input.to, input.right);
            view.matrix = Some(matrix);
            BeamFrame {
                matrix: numbers(matrix),
                restart: input.restart,
            }
        });
        Ok(BeamReply {
            visible: view.visible,
            frame,
        })
    }

    pub fn command(&mut self, c: &Value) -> Result<Value> {
        let id = text(c, "id");
        match text(c, "op") {
            "clear-crosshair" => {
                if let Some(crosshair) = self.crosshair.as_mut() {
                    crosshair.visible = false;
                }
                Ok(Value::Null)
            }
            "models" => {
                let ids = serde::Deserialize::deserialize(&c["ids"])
                    .map_err(|_| error("Invalid magnet model identities"))?;
                self.set_models(ids)?;
                Ok(Value::Null)
            }
            "receive" => {
                let outcome = self.receive(EffectInput::from_wire(id, c));
                Ok(json!(EffectReceipt {
                    reset: matches!(outcome, EffectOutcome::Started),
                    // Echo the original timestamp, including a missing field's
                    // null projection, only for accepted effects.
                    at_ms: (!matches!(outcome, EffectOutcome::Ignored)).then_some(&c["atMs"]),
                    observation: self.observation(),
                }))
            }
            "use" if id == self.local && text(&c["state"], "phase") == "use" => {
                Ok(json!(Use::read(&c["state"])))
            }
            "use" => Ok(json!(self
                .uses
                .iter()
                .find(|(key, _)| key == id)
                .map(|(_, usage)| usage))),
            "crosshair-intent" => Ok(json!(crosshair_intent(c))),
            "crosshair" => {
                let input = CrosshairInput::from_wire(c)?;
                self.crosshair = Some(Crosshair::sample(input));
                Ok(json!(self.crosshair))
            }
            "visibility" => Ok(json!(self.visibility(VisibilityInput::from_wire(id, c)))),
            "beam" => Ok(json!(self.set_beam(id, BeamInput::from_wire(c))?)),
            "expire" => {
                self.uses.retain(|(key, _)| key != id);
                Ok(json!(self.observation()))
            }
            "overlay" => {
                self.overlay = Some(Overlay::sample(OverlayInput::from_wire(c)));
                Ok(json!(self.overlay))
            }
            "snapshot" => Ok(self.snapshot()),
            _ => Err(error("Unknown magnetic visual command")),
        }
    }
}
// PARITY-LOCK(magnet-visual-number-order): retain original Three Number
// reciprocal normalization, two-stage projection and shared dense multiply /
// inverse, including signed-zero/nonfinite clip edges. glam/SIMD/FMA are
// NOT_MEASURED; require strict beam, parallel/zero vectors, camera/view-offset,
// controller/audio callback order, release and CPU/GPU A/B before substitution.

#[cfg(test)]
mod intent_tests {
    use super::*;
    #[test]
    fn render_overlay_reads_typed_crosshair_and_retains_the_wire_projection() {
        let mut owner = Owner::new(&json!({"localId":"local"})).unwrap();
        assert!(owner.overlay().is_none());
        let overlay = owner
            .command(&json!({"op":"overlay","width":640,"height":480,"zoom":1,
            "coordinateSystem":2000}))
            .unwrap();
        assert_eq!(
            overlay["bounds"],
            json!([-320., 320., 240., -240., -1., 1.])
        );
        assert_eq!(
            owner.overlay().unwrap().0.map(f64::to_bits),
            matrix(&overlay["matrix"]).unwrap().map(f64::to_bits)
        );
        let identity = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ];
        let crosshair = owner
            .command(&json!({"op":"crosshair","state":{"phase":"aim"},
            "local":{"position":{"x":1.,"y":0.,"z":0.}},"width":{"$number":"Infinity"},
            "height":480,"time":0,"worldInverse":identity,"projection":identity}))
            .unwrap();
        let sprite = owner.overlay().unwrap().1.unwrap();
        assert_eq!(crosshair["position"][0], json!({"$number":"Infinity"}));
        assert_eq!(sprite.position, [f64::INFINITY, 0., 0.]);
        assert_eq!(sprite.size, 256.);
        assert!(sprite.rotation.is_sign_negative());
        owner.command(&json!({"op":"clear-crosshair"})).unwrap();
        assert!(owner.overlay().unwrap().1.is_none());
        let stored = owner.snapshot();
        assert_eq!(stored["crosshair"]["position"], crosshair["position"]);
        assert_eq!(stored["crosshair"]["visible"], Value::Bool(false));
        let invalid = owner
            .command(&json!({"op":"overlay","coordinateSystem":42}))
            .unwrap();
        assert!(invalid.get("matrix").is_none());
        assert!(invalid["error"].as_str().unwrap().ends_with(": 42"));
        assert!(owner.overlay().is_none());
    }
    #[test]
    fn intent_needs_no_camera_and_keeps_aim_use_and_stop_audio_rules() {
        for (locked, target, index, sound) in [
            (false, false, 0, "aiming"),
            (false, true, 1, "inrange"),
            (true, true, 2, "ontarget"),
        ] {
            let c = json!({"state":{"phase":"aim","locked":locked},"local":{},"target":if target{json!({})}else{Value::Null}});
            assert_eq!(
                json!(crosshair_intent(&c)),
                json!({"index":index,"sound":sound,"stop":false})
            );
        }
        assert_eq!(
            json!(crosshair_intent(&json!({"state":{"phase":"use"}}))),
            json!({"index":-1,"sound":Value::Null,"stop":false})
        );
        assert_eq!(
            json!(crosshair_intent(&json!({"state":{"phase":"idle"}}))),
            json!({"index":-1,"sound":Value::Null,"stop":true})
        );
    }
}

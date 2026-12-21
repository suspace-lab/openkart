//! Raw Object47 graph compiled directly into the existing core Scene arena.
//! Shared by CPU physics/queries and M2; no host PRS/matrix/schema compiler.
pub(crate) mod bank;
mod envelope;
mod properties;
mod track_projection;
use properties::Property;
pub(crate) use properties::{Properties, TextureBinding};
#[derive(Resource, Default)]
pub(crate) struct Banks(BTreeMap<(u32, u32), BankEntry>);

struct BankEntry {
    owner: bank::Shared,
    track: Option<track_projection::TrackScene>,
}

impl Banks {
    fn insert_entry(&mut self, session: u32, scene: u32, entry: BankEntry) {
        self.0.insert((session, scene), entry);
    }

    #[cfg(test)]
    pub(crate) fn insert(&mut self, session: u32, scene: u32, owner: bank::Shared) {
        self.insert_entry(session, scene, BankEntry { owner, track: None });
    }

    pub(crate) fn get(&self, session: u32, scene: u32) -> Option<bank::Shared> {
        self.0.get(&(session, scene)).map(|entry| entry.owner.clone())
    }
}
pub(crate) fn shared_bank(world: &World, session: u32, scene: u32) -> Option<bank::Shared> {
    world
        .get_resource::<Banks>()
        .and_then(|banks| banks.get(session, scene))
}
pub(crate) fn release_bank(world: &mut World, session: u32, scene: u32) {
    if let Some(mut banks) = world.get_resource_mut::<Banks>() {
        banks.0.remove(&(session, scene));
    }
    bank::drain_retired(world);
}

pub fn clear(world: &mut World, session: u32) {
    if let Some(mut banks) = world.get_resource_mut::<Banks>() {
        banks.0.retain(|(owner, _), _| *owner != session);
    }
    bank::drain_retired(world);
}
use crate::asset_resources::{AssetGraph, ResourceAsset};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
pub(crate) use envelope::run as envelope;
use openkart_resources::asset_graph::{
    CameraOptics, CoursePlacementRef, ModelTransform, TrackController, TrackControllerClock,
    TrackNodeRef,
};
use openkart_simulation::app_runtime as core;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
type R<T> = Result<T, &'static str>;
pub(crate) fn num(v: &Value) -> R<f64> {
    v.as_f64()
        .filter(|v| v.is_finite())
        .ok_or("Raw scene numeric field")
}
pub(crate) fn arr(v: &Value) -> R<&Vec<Value>> {
    v.as_array().ok_or("Raw scene array field")
}
pub(crate) fn numbers(v: &Value) -> R<Vec<f64>> {
    arr(v)?.iter().map(num).collect()
}
pub(crate) fn vec3(v: &Value) -> R<[f64; 3]> {
    numbers(v)?.try_into().map_err(|_| "Raw scene vector")
}
pub(crate) fn resource_vec3(v: &Value) -> R<[f64; 3]> {
    arr(v)?
        .iter()
        .map(|v| crate::asset_resources::resource_number(v).ok_or("Raw resource vector scalar"))
        .collect::<R<Vec<_>>>()?
        .try_into()
        .map_err(|_| "Raw resource vector")
}
pub(crate) fn field<'a>(g: &'a AssetGraph, v: &'a Value, k: &str) -> R<&'a Value> {
    g.resolve(&v[k])
}
pub(crate) fn slots<'a>(g: &'a AssetGraph, n: &'a Value, i: usize) -> R<&'a Value> {
    g.resolve(&n["slots"][i])
}
pub(crate) fn records(g: &AssetGraph, v: &Value) -> R<Vec<Vec<u8>>> {
    arr(field(g, v, "records")?)?
        .iter()
        .map(|r| {
            arr(&g.resolve(r)?["$bytes"])?
                .iter()
                .map(|v| {
                    v.as_u64()
                        .filter(|v| *v <= 255)
                        .map(|v| v as u8)
                        .ok_or("Raw scene key byte")
                })
                .collect()
        })
        .collect()
}
#[derive(Clone, Copy)]
pub(crate) enum SceneKeys<'a> {
    Native(&'a openkart_resources::KeyTrack),
    Projection(&'a Value),
}

impl<'a> SceneKeys<'a> {
    pub(crate) fn read(g: &'a AssetGraph, reference: &'a Value) -> R<Self> {
        if let Some(openkart_resources::AssetField::Keys(keys)) = g.geometry_field(reference) {
            Ok(Self::Native(keys))
        } else {
            Ok(Self::Projection(g.resolve(reference)?))
        }
    }

    pub(crate) fn from_field(g: &'a AssetGraph, id: Option<u16>) -> R<Self> {
        let Some(id) = id else {
            return Ok(Self::Projection(&Value::Null));
        };
        match g.typed_field(id) {
            Some(openkart_resources::AssetField::Keys(keys)) => Ok(Self::Native(keys)),
            _ => g
                .field(id)
                .map(Self::Projection)
                .ok_or("Asset graph field reference is dangling"),
        }
    }

    pub(crate) fn is_null(self) -> bool {
        matches!(self, Self::Projection(value) if value.is_null())
    }

    pub(crate) fn kind(self) -> R<f64> {
        match self {
            Self::Native(keys) => Ok(f64::from(keys.kind)),
            Self::Projection(value) => num(&value["type"]),
        }
    }

    fn axes(self, g: &'a AssetGraph) -> R<[Self; 3]> {
        match self {
            Self::Native(keys) => {
                let [x, y, z] = keys.components().ok_or("Raw scene array field")?;
                Ok([Self::Native(x), Self::Native(y), Self::Native(z)])
            }
            Self::Projection(value) => {
                let axes = arr(field(g, value, "axes")?)?;
                let [x, y, z] = axes.as_slice() else {
                    return Err("Raw PRS rotation axes");
                };
                Ok([Self::read(g, x)?, Self::read(g, y)?, Self::read(g, z)?])
            }
        }
    }

    pub(crate) fn rows(self, g: &'a AssetGraph) -> R<Vec<std::borrow::Cow<'a, [u8]>>> {
        match self {
            Self::Native(keys) => Ok(keys
                .fixed_records()
                .ok_or("Raw scene array field")?
                .map(std::borrow::Cow::Borrowed)
                .collect()),
            Self::Projection(value) => Ok(records(g, value)?
                .into_iter()
                .map(std::borrow::Cow::Owned)
                .collect()),
        }
    }
}

pub(crate) fn word(v: &[u8], at: usize) -> R<u32> {
    Ok(u32::from_le_bytes(
        v.get(at..at + 4)
            .ok_or("Raw scene key truncated")?
            .try_into()
            .unwrap(),
    ))
}
pub(crate) fn flt(v: &[u8], at: usize) -> R<f64> {
    Ok(f32::from_bits(word(v, at)?) as f64)
}
fn append_keys(
    g: &AssetGraph,
    t: SceneKeys<'_>,
    size: usize,
    key_words: &mut Vec<f64>,
) -> R<(usize, usize, [f64; 2])> {
    let start = key_words.len() / 5;
    let mut min = f64::INFINITY;
    let mut max: f64 = 0.;
    let kind = t.kind()?;
    for r in t.rows(g)? {
        let time = word(&r, 0)? as f64;
        min = min.min(time);
        max = max.max(time);
        key_words.push(time);
        for i in 0..4 {
            let w = if i < size {
                word(&r, 4 + i * 4)?
            } else if size == 1 && kind == 0. && i < 3 {
                word(&r, 4 + i * 4)?
            } else {
                0
            };
            key_words.push(w as f64);
        }
    }
    let n = key_words.len() / 5 - start;
    if n == 0 {
        return Err("Raw PRS empty key track");
    }
    Ok((start, n, [min, max]))
}
pub(crate) fn controller_clock(clock: TrackControllerClock) -> R<[f64; 3]> {
    let frequency = f32::from_bits(clock.frequency.0) as f64;
    if !frequency.is_finite() {
        return Err("Raw scene numeric field");
    }
    Ok([
        f64::from(clock.phase_word),
        frequency,
        f64::from(clock.cycle_mode),
    ])
}

#[derive(Clone, Copy)]
pub(crate) enum ControllerSource<'a> {
    Native {
        id: u16,
        controller: TrackController,
    },
    Other(u16),
    Edited(&'a Value),
}

impl<'a> ControllerSource<'a> {
    pub(crate) fn is_null(self) -> bool {
        matches!(self, Self::Edited(value) if value.is_null())
    }

    fn from_optional_id(graph: &'a AssetGraph, id: Option<u16>) -> R<Self> {
        id.map_or(Ok(Self::Edited(&Value::Null)), |id| {
            Self::from_id(graph, id)
        })
    }

    pub(crate) fn is_morph(self) -> bool {
        match self {
            Self::Native { controller, .. } => matches!(controller, TrackController::Morph { .. }),
            Self::Other(_) => false,
            Self::Edited(value) => value["kind"] == "morph-controller",
        }
    }

    pub(crate) fn from_reference(graph: &'a AssetGraph, reference: &'a Value) -> R<Self> {
        if let Some(id) = object_reference(reference) {
            return Self::from_id(graph, id);
        }
        Ok(Self::Edited(graph.resolve(reference)?))
    }

    fn from_id(graph: &'a AssetGraph, id: u16) -> R<Self> {
        match graph.track_controller(id) {
            Some(controller) => Ok(Self::Native { id, controller }),
            None if graph.contains_track_record(id) => Ok(Self::Other(id)),
            None => graph
                .object(id)
                .map(Self::Edited)
                .ok_or("Asset graph object reference is dangling"),
        }
    }

    pub(crate) fn prs(self) -> Option<(SceneIdentity, PrsSource<'a>)> {
        match self {
            Self::Native {
                id,
                controller:
                    TrackController::Prs {
                        clock,
                        position,
                        rotation,
                        scale,
                        ..
                    },
            } => Some((
                SceneIdentity::Native(id),
                PrsSource::Native {
                    clock,
                    position,
                    rotation,
                    scale,
                },
            )),
            Self::Edited(value) if value["kind"] == "prs" => Some((
                SceneIdentity::Edited(value as *const Value as usize),
                PrsSource::Edited(value),
            )),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PrsSource<'a> {
    Native {
        clock: TrackControllerClock,
        position: Option<u16>,
        rotation: Option<u16>,
        scale: Option<u16>,
    },
    Edited(&'a Value),
}

enum PrsRange<'a> {
    Native([f64; 2]),
    Edited(&'a Value),
}

impl<'a> PrsSource<'a> {
    fn clock(self, graph: &'a AssetGraph) -> R<([f64; 3], Option<PrsRange<'a>>)> {
        match self {
            Self::Native { clock, .. } => Ok((
                controller_clock(clock)?,
                Some(PrsRange::Native([
                    f64::from(clock.start_time_word),
                    f64::from(clock.stop_time_word),
                ])),
            )),
            Self::Edited(value) => {
                let base = field(graph, value, "base")?;
                Ok((
                    [
                        num(&base["phaseWord"])?,
                        num(&base["frequency"])?,
                        num(&base["cycleMode"])?,
                    ],
                    (!base["startTimeWord"].is_null()).then_some(PrsRange::Edited(base)),
                ))
            }
        }
    }

    pub(crate) fn keys(self, graph: &'a AssetGraph, channel: &str) -> R<SceneKeys<'a>> {
        match self {
            Self::Native {
                position,
                rotation,
                scale,
                ..
            } => {
                let field = match channel {
                    "position" => position,
                    "rotation" => rotation,
                    "scale" => scale,
                    _ => unreachable!("compiled PRS channel"),
                };
                SceneKeys::from_field(graph, field)
            }
            Self::Edited(value) => SceneKeys::read(graph, &value[channel]),
        }
    }
}

fn prs(g: &AssetGraph, source: PrsSource<'_>, keys: &mut Vec<f64>) -> R<([f64; 32], [f64; 2])> {
    let mut row = [0.; 32];
    for at in [3, 8, 13, 18, 21, 24] {
        row[at] = -1.;
    }
    let (base, range) = source.clock(g)?;
    row[..3].copy_from_slice(&base);
    let mut preferred = [0.; 2];
    for (channel, at, size) in [("position", 3, 3), ("scale", 13, 3), ("rotation", 8, 4)] {
        let t = source.keys(g, channel)?;
        if t.is_null() {
            continue;
        }
        let kind = t.kind()?;
        if channel == "rotation" && kind == 4. {
            row[8] = 3.;
            let axes = t.axes(g)?;
            let mut range = [f64::INFINITY, 0f64];
            for (i, axis) in axes.into_iter().enumerate() {
                let k = axis.kind()?;
                if ![0., 3.].contains(&k) {
                    return Err("Raw PRS axis type");
                };
                let (first, n, r) = append_keys(g, axis, 1, keys)?;
                let a = 18 + i * 3;
                row[a..a + 3].copy_from_slice(&[k, first as f64, n as f64]);
                range[0] = range[0].min(r[0]);
                range[1] = range[1].max(r[1]);
            }
            row[11..13].copy_from_slice(&range);
            preferred = range;
        } else {
            if channel == "rotation" && kind != 1.
                || channel != "rotation" && ![0., 1., 3.].contains(&kind)
            {
                return Err("Raw PRS track type");
            }
            let (first, n, range) = append_keys(g, t, size, keys)?;
            row[at..at + 5].copy_from_slice(&[
                if channel == "rotation" { 2. } else { kind },
                first as f64,
                n as f64,
                range[0],
                range[1],
            ]);
            preferred = range;
        }
    }
    if !source.keys(g, "scale")?.is_null() {
        preferred = [row[16], row[17]];
    } else if !source.keys(g, "rotation")?.is_null() {
        preferred = [row[11], row[12]];
    } else if !source.keys(g, "position")?.is_null() {
        preferred = [row[6], row[7]];
    }
    if let Some(range) = range {
        preferred = match range {
            PrsRange::Native(range) => range,
            PrsRange::Edited(base) => [num(&base["startTimeWord"])?, num(&base["stopTimeWord"])?],
        };
    }
    Ok((row, preferred))
}
#[derive(Clone, Copy)]
pub(crate) enum SceneNode<'a> {
    Native { id: u16, node: TrackNodeRef<'a> },
    Edited { id: Option<u16>, value: &'a Value },
}

impl<'a> SceneNode<'a> {
    fn from_reference(graph: &'a AssetGraph, reference: &'a Value) -> R<Self> {
        if let Some(id) = object_reference(reference) {
            return Self::from_id(graph, id, "Asset graph object reference is dangling");
        }
        Ok(Self::Edited {
            id: None,
            value: graph.resolve(reference)?,
        })
    }

    fn from_id(graph: &'a AssetGraph, id: u16, missing: &'static str) -> R<Self> {
        if let Some(node) = graph.track_node_view(id) {
            return Ok(Self::Native { id, node });
        }
        Ok(Self::Edited {
            id: Some(id),
            value: graph.object(id).ok_or(missing)?,
        })
    }

    fn id(self) -> Option<u16> {
        match self {
            Self::Native { id, .. } => Some(id),
            Self::Edited { id, .. } => id,
        }
    }

    fn identity(self) -> SceneIdentity {
        match self {
            Self::Native { id, .. } => SceneIdentity::Native(id),
            Self::Edited { value, .. } => SceneIdentity::Edited(value as *const Value as usize),
        }
    }

    pub(crate) fn class(self) -> Option<&'a str> {
        match self {
            Self::Native { node, .. } => Some(node.class()),
            Self::Edited { value, .. } => value["className"].as_str(),
        }
    }

    pub(crate) fn name(self) -> &'a str {
        match self {
            Self::Native { node, .. } => node.name(),
            Self::Edited { value, .. } => value["name"].as_str().unwrap_or(""),
        }
    }

    fn excluded(self) -> bool {
        matches!(self, Self::Edited { value, .. } if value["nativeExcludedSubtree"] == true)
    }

    pub(crate) fn matrix_only(self) -> bool {
        matches!(self, Self::Edited { value, .. } if value["nativeMatrixOnly"] == true)
    }

    pub(crate) fn skip_collection(self) -> bool {
        matches!(self, Self::Edited { value, .. } if value["nativeSkipCollection"] == true)
    }

    fn texture_identity(self) -> &'a Value {
        match self {
            Self::Native { .. } => &Value::Null,
            Self::Edited { value, .. } => &value["nativeTextureIdentity"],
        }
    }

    fn bounds_override(self) -> R<f64> {
        match self {
            Self::Native { node, .. } => Ok(f64::from(node.culling().0)),
            Self::Edited { value, .. } => num(&value["serializedBoundsOverride"]),
        }
    }

    fn traversal_mode(self) -> R<f64> {
        match self {
            Self::Native { node, .. } => Ok(f64::from(node.culling().1)),
            Self::Edited { value, .. } => num(&value["cullingTraversalMode"]),
        }
    }

    pub(crate) fn enabled(self) -> R<bool> {
        match self {
            Self::Native { node, .. } => Ok(node.enabled()),
            Self::Edited { value, .. } => Ok(num(&value["nodeEnabled"])? != 0.),
        }
    }

    pub(crate) fn disabled_wire(self) -> bool {
        match self {
            Self::Native { node, .. } => !node.enabled(),
            Self::Edited { value, .. } => value["nodeEnabled"] == 0,
        }
    }

    pub(crate) fn orientation_mode(self) -> R<f64> {
        match self {
            Self::Native { node, .. } => node
                .orientation_mode()
                .map(f64::from)
                .ok_or("Raw scene numeric field"),
            Self::Edited { value, .. } => num(&value["orientationMode"]),
        }
    }

    fn optional_orientation_mode(self) -> f64 {
        match self {
            Self::Native { node, .. } => node.orientation_mode().map_or(0., f64::from),
            Self::Edited { value, .. } => value["orientationMode"].as_f64().unwrap_or(0.),
        }
    }

    pub(crate) fn sort_depth(self) -> R<f64> {
        match self {
            Self::Native { node, .. } => node
                .sort_depth()
                .map(|word| f32::from_bits(word.0) as f64)
                .filter(|value| value.is_finite())
                .ok_or("Raw scene numeric field"),
            Self::Edited { value, .. } => num(&value["sortDepthBias"]),
        }
    }

    pub(crate) fn camera(self) -> CameraOptics {
        match self {
            Self::Native { node, .. } => node.camera(),
            Self::Edited { value, .. } => CameraOptics::from_node(value),
        }
    }

    pub(crate) fn geometry_field(
        self,
        graph: &'a AssetGraph,
        key: &str,
    ) -> Option<&'a openkart_resources::AssetField> {
        match self {
            Self::Native { node, .. } => graph.typed_field(node.geometry_field()?),
            Self::Edited { value, .. } => graph.geometry_field(&value[key]),
        }
    }

    pub(crate) fn controller(self, graph: &'a AssetGraph, index: usize) -> R<ControllerSource<'a>> {
        match self {
            Self::Native { node, .. } => match node.slot(index) {
                Some(id) => ControllerSource::from_id(graph, id),
                None => Ok(ControllerSource::Edited(&Value::Null)),
            },
            Self::Edited { value, .. } => {
                ControllerSource::from_reference(graph, &value["slots"][index])
            }
        }
    }

    pub(crate) fn property(self, graph: &'a AssetGraph, index: usize) -> R<Property<'a>> {
        Property::slot(graph, self, index)
    }

    pub(crate) fn vertex_controller(self, graph: &'a AssetGraph) -> R<ControllerSource<'a>> {
        if self.class() != Some("ReToonRigid") {
            if let Some(openkart_resources::AssetField::Vertex(mesh)) =
                self.geometry_field(graph, "vertexData")
            {
                return match mesh.property_id() {
                    Some(id) => ControllerSource::from_id(graph, id),
                    None => Ok(ControllerSource::Edited(&Value::Null)),
                };
            }
        }
        match self {
            Self::Native { .. } => Ok(ControllerSource::Edited(&Value::Null)),
            Self::Edited { value, .. } => ControllerSource::from_reference(
                graph,
                &field(graph, value, "vertexData")?["property"],
            ),
        }
    }

    pub(crate) fn compatibility(self, graph: &'a AssetGraph) -> R<&'a Value> {
        match self {
            Self::Native { id, .. } => graph
                .object(id)
                .ok_or("Asset graph object reference is dangling"),
            Self::Edited { value, .. } => Ok(value),
        }
    }

    fn input_transform(self) -> R<(ModelTransform, bool)> {
        match self {
            Self::Native { node, .. } => Ok((node.transform(), false)),
            Self::Edited { value, .. } => {
                let authored_override = &value["nativePose"];
                let edited = !authored_override.is_null();
                let translation = resource_vec3(if edited {
                    &authored_override["position"]
                } else {
                    &value["position"]
                })?;
                let scale = resource_vec3(if edited {
                    &authored_override["scale"]
                } else {
                    &value["scale"]
                })?;
                let basis = arr(if edited {
                    &authored_override["basis"]
                } else {
                    &value["transform"]
                })?;
                let basis = [
                    resource_vec3(&basis[0])?,
                    resource_vec3(&basis[1])?,
                    resource_vec3(&basis[2])?,
                ];
                Ok((
                    ModelTransform {
                        basis,
                        translation,
                        scale,
                    },
                    edited,
                ))
            }
        }
    }

    fn bounds(self) -> R<[[f64; 3]; 2]> {
        match self {
            Self::Native { node, .. } => Ok(node.bounds()),
            Self::Edited { value, .. } => Ok([
                resource_vec3(&value["bounds0"]["min"])?,
                resource_vec3(&value["bounds0"]["max"])?,
            ]),
        }
    }

    pub(crate) fn authored_matrix(self) -> R<[f64; 16]> {
        match self {
            Self::Native { node, .. } => {
                let ModelTransform {
                    basis,
                    translation,
                    scale,
                } = node.transform();
                local_matrix(translation, scale, |row| Ok(basis[row]))
            }
            Self::Edited { value, .. } => authored_local(value),
        }
    }

    pub(crate) fn children(self, graph: &'a AssetGraph) -> R<impl Iterator<Item = R<Self>> + 'a> {
        let (parsed, edited) = match self {
            Self::Native { node, .. } => (Some(node), None),
            Self::Edited { value, .. } => (None, Some(arr(field(graph, value, "children")?)?)),
        };
        Ok(parsed
            .into_iter()
            .flat_map(TrackNodeRef::children)
            .map(move |id| Self::from_id(graph, id, "Asset graph object reference is dangling"))
            .chain(
                edited
                    .into_iter()
                    .flatten()
                    .map(move |child| Self::from_reference(graph, child)),
            ))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SceneIdentity {
    Native(u16),
    NativeField(u16),
    Edited(usize),
}

pub(crate) struct Node<'a> {
    pub source: SceneNode<'a>,
    pub parent: i32,
    pub children: Vec<usize>,
    pub state: Properties<'a>,
    pub authored_world: [f64; 16],
    pub reverse: bool,
}
pub(crate) fn object_reference(value: &Value) -> Option<u16> {
    let id = value.get("$object").or_else(|| value.get("$objectValue"))?;
    u16::try_from(id.as_u64()?).ok()
}
pub(crate) fn authored_local(n: &Value) -> R<[f64; 16]> {
    let pose = &n["nativePose"];
    let edited = &n["nativeSerializedScale"];
    let moved = &n["nativeSerializedPosition"];
    let position = resource_vec3(if moved.is_array() {
        moved
    } else if edited.is_array() || pose.is_null() {
        &n["position"]
    } else {
        &pose["position"]
    })?;
    let scale = resource_vec3(if edited.is_array() {
        edited
    } else if pose.is_null() {
        &n["scale"]
    } else {
        &pose["scale"]
    })?;
    let basis = arr(if edited.is_array() || pose.is_null() {
        &n["transform"]
    } else {
        &pose["basis"]
    })?;
    local_matrix(position, scale, |row| resource_vec3(&basis[row]))
}

fn local_matrix(
    position: [f64; 3],
    scale: [f64; 3],
    basis: impl Fn(usize) -> R<[f64; 3]>,
) -> R<[f64; 16]> {
    let mut local = [0.; 16];
    for r in 0..3 {
        let row = basis(r)?;
        for c in 0..3 {
            local[c * 4 + r] = row[c] * scale[c];
        }
    }
    local[12..15].copy_from_slice(&position);
    local[15] = 1.;
    Ok(local)
}
#[cfg(test)]
fn visit<'a>(
    g: &'a AssetGraph,
    v: &'a Value,
    parent: i32,
    inherited: &Properties<'a>,
    nodes: &mut Vec<Node<'a>>,
    seen: &mut BTreeSet<SceneIdentity>,
) -> R<usize> {
    visit_resolved(
        g,
        SceneNode::from_reference(g, v)?,
        parent,
        inherited,
        nodes,
        seen,
        &mut Vec::new(),
    )
}

fn visit_resolved<'a>(
    g: &'a AssetGraph,
    n: SceneNode<'a>,
    parent: i32,
    inherited: &Properties<'a>,
    nodes: &mut Vec<Node<'a>>,
    seen: &mut BTreeSet<SceneIdentity>,
    serialized: &mut Vec<f64>,
) -> R<usize> {
    if matches!(n, SceneNode::Edited { value, .. } if value["kind"] != "node") {
        return Err("Raw scene requires TrackSceneNode");
    }
    if n.excluded() {
        return Err("Permanently excluded scene node cannot be selected as a root");
    }
    if nodes.len() >= 20000 || !seen.insert(n.identity()) {
        return Err("Raw scene node budget or shared node");
    }
    let mut p = *inherited;
    for (i, target) in [
        (3, &mut p.alpha),
        (4, &mut p.back),
        (5, &mut p.fog),
        (6, &mut p.material),
        (7, &mut p.texture),
        (8, &mut p.toon),
        (9, &mut p.wire),
        (10, &mut p.z),
    ] {
        let value = n.property(g, i)?;
        if !value.is_null() {
            *target = value;
        }
    }
    if !n.property(g, 2)?.is_null()
        || n.bounds_override()? != 0.
        || p.wire.wire_enabled()? != 0.
        || p.fog.fog_selector()? != 0.
    {
        return Err("Raw scene unsupported authored path/wire/fog/bounds");
    }
    let local = n.authored_matrix()?;
    serialized.extend_from_slice(&local);
    let authored_world = core::matrix_multiply(
        if parent < 0 {
            [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ]
        } else {
            nodes[parent as usize].authored_world
        },
        local,
    );
    let m = authored_world;
    let reverse = m[0] * (m[5] * m[10] - m[6] * m[9]) - m[4] * (m[1] * m[10] - m[2] * m[9])
        + m[8] * (m[1] * m[6] - m[2] * m[5])
        < 0.;
    let id = nodes.len();
    nodes.push(Node {
        source: n,
        parent,
        children: vec![],
        state: p,
        authored_world,
        reverse,
    });
    for child in n.children(g)? {
        let child = child?;
        if child.excluded() {
            continue;
        }
        let c = visit_resolved(g, child, id as i32, &p, nodes, seen, serialized)?;
        nodes[id].children.push(c);
    }
    Ok(id)
}

// Preserve the JSON key order for both scene APIs. Edited node names may be
// non-strings, so borrow their original value instead of normalizing them.
#[derive(serde::Serialize)]
#[serde(untagged)]
enum SceneName<'a> {
    Native(&'a str),
    Edited(&'a Value),
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SceneBinding<'a> {
    class_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    name: SceneName<'a>,
    node: usize,
    object: u16,
    parent: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<[f64; 2]>,
}

pub(crate) struct Compiled<'a> {
    pub nodes: Vec<Node<'a>>,
    pub buffers: Vec<(u32, Vec<f64>)>,
    pub counts: [usize; 5],
    pub ranges: Vec<[f64; 2]>,
    pub objects: Vec<u16>,
}
// Optimization note (raw-basic-material-sharing): compare the original canonical
// bytes after resolving authored references. Interning repeated keys needs
// alias, animation-reset and independent cold allocation measurements.
pub(crate) fn material_key(g: &AssetGraph, node: &Node) -> R<String> {
    use openkart_resources::asset_graph::MaterialKey;
    let mut key = MaterialKey::new(g, node.reverse);
    let state = node.state;
    state
        .texture
        .write_key(&mut key, properties::PropertyKey::Texture)?;
    state
        .alpha
        .write_key(&mut key, properties::PropertyKey::Alpha)?;
    match state.fog {
        Property::Edited(row) => key.edited(&row["selector"])?,
        _ => key.number(state.fog.fog_selector()?),
    }
    state
        .material
        .write_key(&mut key, properties::PropertyKey::Material)?;
    state
        .z
        .write_key(&mut key, properties::PropertyKey::Zbuffer)?;
    state
        .back
        .write_key(&mut key, properties::PropertyKey::Backface)?;
    key.edited(node.source.texture_identity())?;
    Ok(key.finish())
}
fn callback_flags(g: &AssetGraph, node: &Node) -> R<f64> {
    let class = node.source.class().ok_or("Raw node class")?;
    if node.source.matrix_only()
        || node.source.skip_collection()
        || !matches!(class, "ReTriList" | "ReTriStrip" | "ReToonRigid")
    {
        return Ok(0.);
    }
    let texture = node.state.texture;
    let uv = texture.uv_controllers()?;
    if uv.len() != 5 {
        return Err("Raw UV controller tuple");
    }
    let enabled = uv.iter(g).try_fold(0, |count, v| {
        Ok::<_, &str>(count + usize::from(!v?.is_null()))
    })?;
    if enabled != 0 && enabled != 5 {
        return Err("Raw UV controller tuple");
    }
    let colors = node.state.material.color_controllers()?;
    let material = enabled != 0
        || !texture.alpha_controller(g)?.is_null()
        || node.state.material.material_mode()? == 2.
            && (0..colors.len()).try_fold(false, |enabled, index| {
                Ok::<_, &str>(enabled || !colors.get(g, index)?.is_null())
            })?;
    let morph = node.source.vertex_controller(g)?.is_morph();
    Ok(if material { 1. } else { 0. } + if morph { 2. } else { 0. })
}

fn append_projected_black_plane(placement: &Value, black: &mut Vec<f64>) -> R<()> {
    if placement["kind"] == "ToBlackPlane" {
        for point in arr(&placement["vertices"])? {
            black.extend(numbers(point)?);
        }
        black.extend(numbers(&placement["planeNormal"])?);
        black.extend(numbers(&placement["edgeEnabled"])?);
    }
    Ok(())
}

/// Compile immutable source metadata. All numerical work stays in the original
/// core constructor/PRS sampler; buffers are internal Rust arena installation.
pub(crate) fn compile<'a>(g: &'a AssetGraph, roots: &[u32]) -> R<Compiled<'a>> {
    if roots.len() > 128 {
        return Err("Raw scene root budget");
    }
    let authored_course = g.root_course();
    let root = authored_course
        .is_none()
        .then(|| g.resolve(&g.root["root"]))
        .transpose()?;
    let mut nodes = vec![];
    let mut seen = BTreeSet::new();
    let mut serialized = Vec::new();
    let mut visit_root = |source| {
        visit_resolved(
            g,
            source,
            -1,
            &Properties::default(),
            &mut nodes,
            &mut seen,
            &mut serialized,
        )
    };
    if !roots.is_empty() {
        for id in roots {
            let id = u16::try_from(*id).map_err(|_| "Raw root selection")?;
            visit_root(SceneNode::from_id(g, id, "Raw selected object missing")?)?;
        }
    } else if g.root["nativeSceneRoots"].is_array() {
        for id in arr(&g.root["nativeSceneRoots"])? {
            let id = id
                .as_u64()
                .filter(|v| *v <= 65535)
                .ok_or("Raw scene variant root")? as u16;
            visit_root(SceneNode::from_id(g, id, "Raw scene variant root missing")?)?;
        }
    } else if let Some(course) = authored_course {
        visit_root(SceneNode::from_id(
            g,
            course.scene_id(),
            "Asset graph object reference is dangling",
        )?)?;
    } else {
        let root = root.expect("projected scene root resolved");
        let scene = if root["kind"] == "track" {
            &root["scene"]
        } else {
            &g.root["root"]
        };
        visit_root(SceneNode::from_reference(g, scene)?)?;
    }
    let count = nodes.len();
    if count == 0 {
        return Err("Raw scene empty");
    }
    let mut projected_ids = None;
    let mut meta = vec![0.; count * 12];
    let mut flags = vec![0.; count * 8];
    let mut input = vec![0.; count * 32];
    let mut states = vec![0.; count * 10];
    let mut client = vec![0.; count * 16];
    let mut children = Vec::with_capacity(count);
    let mut prs_rows = vec![];
    let mut key_words = vec![];
    let mut ranges = Vec::with_capacity(count);
    let mut objects = Vec::with_capacity(count);
    let mut controllers = BTreeMap::<SceneIdentity, (usize, [f64; 2])>::new();
    for (i, n) in nodes.iter().enumerate() {
        let v = n.source;
        let object = v
            .id()
            .or_else(|| {
                let SceneIdentity::Edited(pointer) = v.identity() else {
                    return None;
                };
                projected_ids
                    .get_or_insert_with(|| {
                        g.cached_object_projections()
                            .into_iter()
                            .map(|(id, value)| (value as *const Value as usize, id))
                            .collect::<BTreeMap<_, _>>()
                    })
                    .get(&pointer)
                    .copied()
            })
            .ok_or("Raw node identity missing")?;
        objects.push(object);
        let start = children.len();
        children.extend(n.children.iter().map(|v| *v as f64));
        let controller = v.controller(g, 1)?.prs();
        let has_prs = controller.is_some();
        let mut prs_id = -1.;
        let mut range = [0.; 2];
        if let Some((identity, source)) = controller {
            let (id, r) = if let Some(value) = controllers.get(&identity) {
                *value
            } else {
                let (row, r) = prs(g, source, &mut key_words)?;
                let id = prs_rows.len() / 32;
                prs_rows.extend(row);
                controllers.insert(identity, (id, r));
                (id, r)
            };
            prs_id = id as f64;
            range = r;
            states[i * 10 + 3] = 1.;
        }
        ranges.push(range);
        let billboard = v.class() == Some("ReBillboard");
        let orientation = if billboard {
            v.orientation_mode()?
        } else {
            -1.
        };
        if billboard && !matches!(orientation as u32, 1 | 3 | 4 | 5) {
            return Err("Raw billboard mode");
        }
        let row = [
            n.parent as f64,
            start as f64,
            children.len() as f64,
            prs_id,
            orientation,
            0.,
            v.traversal_mode()?,
            0.,
            callback_flags(g, n)?,
            if billboard { 1. } else { 0. },
        ];
        for (k, value) in row.into_iter().enumerate() {
            meta[k * count + i] = value;
        }
        flags[i] = if v.enabled()? { 1. } else { 0. };
        flags[count + i] = 1.;
        flags[2 * count + i] = 1.;
        flags[3 * count + i] = if has_prs || billboard { 1. } else { 0. };
        flags[6 * count + i] = if v.skip_collection() { 1. } else { 0. };
        flags[7 * count + i] =
            if v.class() == Some("ReToonRigid") && !v.matrix_only() && !v.skip_collection() {
                1.
            } else {
                0.
            };
        let (
            ModelTransform {
                basis,
                translation: p,
                scale,
            },
            edited_pose,
        ) = v.input_transform()?;
        input[i * 32..i * 32 + 3].copy_from_slice(&p);
        // PARITY-LOCK(raw-scene-pose-hypot): retain existing Number hypot for
        // authored override normalization; Rust hypot/SIMD gain NOT_MEASURED.
        // Require nonunit/zero/near-boundary basis and strict pose/matrix A/B.
        let mut lengths = [1.; 3];
        if edited_pose {
            let basis_rows = basis;
            for c in 0..3 {
                let length = crate::race_transfer::number_hypot3(
                    basis_rows[0][c],
                    basis_rows[1][c],
                    basis_rows[2][c],
                );
                lengths[c] = if length == 0. { 1. } else { length };
            }
        }
        for r in 0..3 {
            let row = basis[r];
            for c in 0..3 {
                input[i * 32 + 3 + r * 3 + c] = row[c] / lengths[c];
            }
        }
        for c in 0..3 {
            input[i * 32 + 12 + c] = scale[c] * lengths[c];
        }
        let [min, max] = v.bounds()?;
        input[i * 32 + 17..i * 32 + 20].copy_from_slice(&min);
        input[i * 32 + 20..i * 32 + 23].copy_from_slice(&max);
        input[i * 32 + 23] = v.optional_orientation_mode();
        client[i * 16..i * 16 + 16].copy_from_slice(&n.authored_world);
    }
    // Preorder places parents before their children. In reverse order each
    // subtree has already propagated its animation flag to its own root.
    for i in (0..count).rev() {
        let parent = nodes[i].parent;
        if parent >= 0 && (flags[3 * count + i] != 0. || flags[4 * count + i] != 0.) {
            flags[4 * count + parent as usize] = 1.;
        }
    }
    let mut black = vec![];
    if roots.is_empty() {
        if let Some(course) = authored_course {
            for id in course.placement_ids() {
                match g
                    .course_placement(id)
                    .ok_or("Asset graph object reference is dangling")?
                {
                    CoursePlacementRef::BlackPlane(plane) => {
                        for word in plane.vertices.iter().flatten().chain(&plane.plane_normal) {
                            let value = f32::from_bits(word.0) as f64;
                            if !value.is_finite() {
                                return Err("Raw scene numeric field");
                            }
                            black.push(value);
                        }
                        black.extend(plane.edge_enabled.map(f64::from));
                    }
                    CoursePlacementRef::Edited(row) => {
                        append_projected_black_plane(row, &mut black)?
                    }
                    CoursePlacementRef::Other => {}
                }
            }
        } else if let Some(root) = root.filter(|root| root["kind"] == "track") {
            for object in arr(field(g, root, "trackObjects")?)? {
                append_projected_black_plane(g.resolve(object)?, &mut black)?;
            }
        }
    }
    let counts = [
        count,
        children.len(),
        prs_rows.len() / 32,
        key_words.len() / 5,
        black.len() / 19,
    ];
    // Scene objects and their separate culling Groups both begin with the
    // Object3D identity matrixWorld. This is construction, not a hierarchy/PRS
    // sample: retain authored client values and the uninitialized inverse.
    let mut graphics = vec![0.; count * 16];
    for matrix in graphics.chunks_exact_mut(16) {
        for at in [0, 5, 10, 15] {
            matrix[at] = 1.;
        }
    }
    let buffers = vec![
        (0, meta),
        (1, children),
        (2, flags),
        (3, input),
        (4, serialized.clone()),
        (5, serialized),
        (6, client),
        (7, vec![0.; count * 16]),
        (8, graphics.clone()),
        (9, graphics),
        (10, vec![0.; count * 7]),
        (12, states),
        (13, prs_rows),
        (14, key_words),
        (15, black),
    ];
    Ok(Compiled {
        nodes,
        buffers,
        counts,
        ranges,
        objects,
    })
}
impl<'a> Compiled<'a> {
    pub(crate) fn binding(&self, node: usize, range: Option<[f64; 2]>) -> SceneBinding<'a> {
        let n = &self.nodes[node];
        SceneBinding {
            class_name: n.source.class().unwrap_or(""),
            enabled: (range.is_none() && n.source.disabled_wire()).then_some(false),
            name: match n.source {
                SceneNode::Native { node, .. } => SceneName::Native(node.name()),
                SceneNode::Edited { value, .. } => SceneName::Edited(&value["name"]),
            },
            node,
            object: self.objects[node],
            parent: n.parent,
            range,
        }
    }

    /// Release the new scene if any authored buffer or the topology is rejected.
    pub(crate) fn install(&self, world: &mut World) -> R<u32> {
        let counts = self
            .counts
            .map(|count| u32::try_from(count).unwrap_or(u32::MAX));
        let id = core::scenes::create(world, counts, true)?;
        let result = (|| {
            for (kind, values) in &self.buffers {
                if *kind != 6 && *kind != 7 {
                    core::buffer_in_world(world, 4, *kind, id, 0, values.len(), Some(values))?;
                }
            }
            core::scenes::seal(world, id)?;
            // Publish authored client matrices before the first PRS sample.
            for (kind, values) in &self.buffers {
                if *kind == 6 || *kind == 7 {
                    core::buffer_in_world(world, 4, *kind, id, 0, values.len(), Some(values))?;
                }
            }
            Ok(id)
        })();
        if result.is_err() {
            core::scenes::dispose(world, id);
        }
        result
    }
}
/// Offline observation of the same authored-motion sampler used by item authority.
/// The temporary scene is released before returning. The runtime must be idle.
pub(crate) fn sample_track_motion(
    world: &mut World,
    graph: &AssetGraph,
    roots: &[u32],
    ages: &[f64],
) -> R<Vec<f64>> {
    if roots.is_empty()
        || ages.is_empty()
        || ages.len() > 256
        || ages
            .iter()
            .any(|age| !(0.0..=f64::from(u32::MAX)).contains(age) || age.fract() != 0.)
    {
        return Err("Invalid offline motion sample ages or roots");
    }
    if world
        .get_resource::<crate::simulation::Owner>()
        .is_some_and(|owner| owner.active)
    {
        return Err("Offline motion sampling requires an idle runtime");
    }
    let compiled = compile(graph, roots)?;
    let nodes = roots
        .iter()
        .map(|root| {
            compiled
                .objects
                .iter()
                .position(|object| u32::from(*object) == *root)
                .map(|node| node as u32)
                .ok_or("Offline motion sample root missing")
        })
        .collect::<R<Vec<_>>>()?;
    let scene = compiled.install(world)?;
    let result = core::scenes::with_instance(world, scene, |instance| {
        let mut positions = Vec::with_capacity(roots.len() * ages.len() * 3);
        for node in nodes {
            for age in ages {
                let matrix = instance.sample_authored_motion(node, *age)?;
                positions.extend_from_slice(&matrix[12..15]);
            }
        }
        Ok(positions)
    });
    core::scenes::dispose(world, scene);
    result
}

pub fn create(
    world: &mut World,
    session: u32,
    asset: &ResourceAsset,
    roots: &[u32],
) -> Result<String, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let compiled = compile(&asset.graph, roots).map_err(|e| RuntimeError::message(e))?;
    let bank = bank::Bank::new(&asset.graph, &compiled.nodes).map_err(RuntimeError::message)?;
    let scene = compiled.install(world).map_err(RuntimeError::message)?;
    #[derive(serde::Serialize)]
    struct InstalledScene<'a> {
        counts: Value,
        nodes: Vec<SceneBinding<'a>>,
        scene: u32,
    }
    let [nodes, children, controllers, keys, planes] = compiled.counts;
    let result = serde_json::to_string(&InstalledScene {
        counts: json!({
            "nodes": nodes, "children": children, "controllers": controllers,
            "keys": keys, "planes": planes,
        }),
        nodes: (0..nodes)
            .map(|i| compiled.binding(i, Some(compiled.ranges[i])))
            .collect(),
        scene,
    })
    .map_err(|_| RuntimeError::message("Raw scene manifest serialization"));
    if result.is_ok() {
        use track_projection::{Role, TrackScene};
        let role = if asset.graph.root["nativeTrackVisualOnly"] == true {
            Some(Role::Visual)
        } else {
            asset.graph.root_course().map(|_| Role::Authority)
        };
        let track = role.map(|role| {
            let nodes = compiled
                .objects
                .iter()
                .copied()
                .zip(compiled.nodes.iter().map(|node| node.parent));
            TrackScene::new(role, nodes)
        });
        let owner = bank::create(world, bank);
        world.init_resource::<Banks>();
        world
            .resource_mut::<Banks>()
            .insert_entry(session, scene, BankEntry { owner, track });
    } else {
        core::scenes::dispose(world, scene);
    }
    result
}
/// Read projection identities from the scenes already installed in this session.
pub(crate) fn track_projection_json(
    world: &World,
    session: u32,
    authority: u32,
    visual: Option<u32>,
    input: &str,
) -> Result<String, RuntimeError> {
    use track_projection::{Role, TrackProjectionPlan};
    crate::simulation::validate(world, session)?;
    let plan: TrackProjectionPlan = serde_json::from_str(input)
        .map_err(|err| RuntimeError::message(&format!("Invalid track projection plan: {err}")))?;
    let track = |scene, role, message| {
        if world
            .get_resource::<core::SceneIndex>()
            .and_then(|index| index.entity(scene))
            .is_none()
        {
            return Err(RuntimeError::message(message));
        }
        world.get_resource::<Banks>()
            .and_then(|banks| banks.0.get(&(session, scene)))
            .and_then(|entry| entry.track.as_ref())
            .filter(|track| track.role == role)
            .ok_or_else(|| RuntimeError::message(message))
    };
    let authority = track(
        authority, Role::Authority, "Track projection authority scene is unavailable.",
    )?;
    let result = if let Some(visual) = visual {
        let visual = track(visual, Role::Visual, "Track projection visual scene is unavailable.")?;
        serde_json::to_string(&plan.bindings(authority, visual).map_err(RuntimeError::message)?)
    } else {
        serde_json::to_string(&plan.roots(authority))
    };
    result.map_err(|_| RuntimeError::message("Track projection plan serialization"))
}
// Optimization note (raw-scene-compat-buffers): retain the existing arena layout,
// authored f64 multiply order and original f32 key words for exact host behavior.
// A direct constructor/packed arena may remove intermediate Rust vectors;
// gain NOT_MEASURED. Require independent matrix/PRS/billboard/collision/query,
// growth, failed-load rollback, shared GPU borrowing and disposal A/B first.

fn with_scene_owner<T>(
    world: &mut World,
    scene: u32,
    body: impl FnOnce(&mut core::SceneInstance<'_>) -> R<T>,
) -> R<T> {
    let entity = world
        .get_resource::<core::SceneIndex>()
        .and_then(|index| index.entity(scene))
        .ok_or("Stale scene")?;
    let mut columns = world
        .get_mut::<core::SceneColumns>(entity)
        .ok_or("Stale scene")?;
    body(&mut columns.instance())
}
fn scene_span(world: &World, scene: u32, count: usize) -> bool {
    let Some(entity) = world
        .get_resource::<core::SceneIndex>()
        .and_then(|index| index.entity(scene))
    else {
        return false;
    };
    let Some(columns) = world.get::<core::SceneColumns>(entity) else {
        return false;
    };
    columns.matrix((count - 1) as u32).is_some() && columns.matrix(count as u32).is_none()
}
/// Existing scene arena query/control boundary used before GPU source adoption.
/// values prefix [nodeCount,node,time,arg], followed by optional scale/parent.
pub fn access(
    world: &mut World,
    session: u32,
    scene: u32,
    op: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if op == 15 {
        release_bank(world, session, scene);
        return Ok(vec![]);
    }
    let bank = shared_bank(world, session, scene);
    if op == 16 {
        let Some(bank) = &bank else {
            return Ok(vec![0., 0., 0., 0.]);
        };
        let counts = bank.counts();
        return Ok(vec![
            1.,
            counts[0] as f64,
            counts[1] as f64,
            counts[2] as f64,
        ]);
    }

    let run = |world: &mut World, mut bank_state: Option<&mut bank::BankState>| -> R<Vec<f64>> {
        if values.len() < 4 || values.iter().any(|v| !v.is_finite()) {
            return Err("Raw scene access values");
        }
        let count = values[0] as usize;
        let node = values[1] as usize;
        if op == 20 {
            if values[0] != count as f64
                || values[1] != node as f64
                || count == 0
                || node > count
                || !scene_span(world, scene, count)
            {
                return Err("Raw presentation owner shape");
            }
            bank_state
                .as_deref_mut()
                .ok_or("Raw scene presentation bank missing")?
                .bank
                .presentation
                .set(node, &values[4..])?;
            return Ok(vec![]);
        }

        let time = values[2];
        let arg = values[3];
        if count == 0
            || count > 20000
            || values[0] != count as f64
            || node >= count
            || values[1] != node as f64
            || !scene_span(world, scene, count)
        {
            return Err("Raw scene access shape");
        }
        match op {
            18 => with_scene_owner(world, scene, |instance| {
                // Explicit refresh only republishes existing Object3D locals.
                // It must not mutate authored serialization or client history.
                instance.graphics_refresh(count, None)?;
                Ok(vec![])
            }),
            19 => {
                let writer = arg as u32;
                if values.len() != 20 || arg != writer as f64 {
                    return Err("Raw scene local pose shape");
                }
                // ReEnchant sets each root's scale before the next hierarchy
                // update. The root pose belongs to this scene
                // instance. Its descendants still sample their authored PRS.
                with_scene_owner(world, scene, |instance| {
                    let pose = core::ScenePose::Local(values[4..20].try_into().unwrap());
                    instance.pose_override(writer, node, Some(pose))?;
                    // Explicit-camera playback also refreshes the current locals
                    // immediately after sampling the frame.
                    instance.local(node * 16, 16, Some(&values[4..20]))?;
                    Ok(vec![])
                })
            }
            17 => bank_state
                .as_deref()
                .ok_or("Raw scene bank missing")?
                .bank
                .diagnostic(node),
            0 => with_scene_owner(world, scene, |instance| {
                Ok(instance
                    .client_matrix(node as u32)
                    .ok_or("Stale raw scene node")?
                    .to_vec())
            }),
            1 => with_scene_owner(world, scene, |instance| {
                Ok(instance.sample(node as u32, time)?.to_vec())
            }),
            2 => with_scene_owner(world, scene, |instance| instance.bounds(node * 7, 7, None)),
            9 => with_scene_owner(world, scene, |instance| {
                instance.update_bounds()?;
                Ok(vec![])
            }),
            3..=6 => {
                with_scene_owner(world, scene, |instance| {
                    let ids = instance.meta(count * 3, count, None)?;
                    let mut states = instance.states(0, count * 10, None)?;
                    for i in 0..count {
                        if ids[i] < 0. {
                            continue;
                        }
                        let row = instance.prs(ids[i] as usize * 32, 32, None)?;
                        let state = &mut states[i * 10..i * 10 + 10];
                        let authored = if values.len() == 4 + count * 2 {
                            [values[4 + i * 2], values[5 + i * 2]]
                        } else if row[13] >= 0. {
                            [row[16], row[17]]
                        } else if row[8] >= 0. {
                            [row[11], row[12]]
                        } else {
                            [row[6], row[7]]
                        };
                        let range = if op == 6 && !(state[6] == 0. && state[7] == 0.) {
                            [state[6], state[7]]
                        } else {
                            authored
                        };

                        match op {
                            3 => {
                                state[0] = core::number_word(time) as f64;
                                state[1] = 0.;
                                state[2] = 0.;
                                state[3] = 1.;
                                state[5] = 0.;
                                state[9] = 0.;
                            }
                            4 => {
                                state[0] = core::number_word(time) as f64;
                                state[1] = 0.;
                                state[2] = 0.;
                                state[9] = 0.;
                                state[6] = range[0];
                                state[7] = range[1];
                                state[3] = 1.;
                                let duration = core::number_word(arg);
                                if duration != 0 && range[1] != 0. {
                                    let length = core::number_word(
                                        ((range[1] as u32).wrapping_sub(range[0] as u32) as f32
                                            * row[1] as f32)
                                            as f64,
                                    ) as f32;
                                    state[3] = (length / duration as f32) as f64;
                                }
                            }
                            5 => {
                                state[4] = core::number_word(arg) as f64;
                                state[8] = 1.;
                            }
                            6 => {
                                state[5] = core::controller_time(
                                    &row[..3],
                                    state,
                                    core::number_word(time),
                                    range[0],
                                    range[1],
                                )?;
                                state[9] = 1.;
                            }
                            _ => unreachable!(),
                        }
                    }
                    instance.states(0, count * 10, Some(&states))?;
                    if op == 3 {
                        instance.flags(count, count, Some(&vec![1.; count]))?;
                    }
                    Ok(())
                })?;
                if let Some(bank) = bank_state.as_deref_mut() {
                    bank.command(op - 3, core::number_word(time), arg)?;
                }
                Ok(vec![])
            }
            7 => {
                if values.len() != 20 {
                    return Err("Raw scene scale shape");
                }
                with_scene_owner(world, scene, |instance| {
                    let prs = instance.meta(count * 3 + node, 1, None)?[0];
                    if prs >= 0. {
                        return Err("Raw controlled node scale");
                    }
                    instance.serialized(node * 16, 16, Some(&values[4..20]))?;
                    let parents = instance.meta(0, count, None)?;
                    instance.flags(count + node, 1, Some(&[1.]))?;
                    instance.flags(3 * count + node, 1, Some(&[1.]))?;
                    let mut p = parents[node];
                    while p >= 0. {
                        instance.flags(4 * count + p as usize, 1, Some(&[1.]))?;
                        p = parents[p as usize];
                    }
                    Ok(vec![])
                })
            }
            8 => {
                if values.len() != 20 && values.len() != 36 && values.len() != 40 {
                    return Err("Raw scene hierarchy values");
                }
                let parent: [f64; 16] = values[4..20].try_into().unwrap();
                let mut input = core::SceneFrameInput {
                    time,
                    force_hierarchy: arg,
                    camera_available: values.len() >= 36,
                    cull_camera: values.len() == 40,
                    occlusion: 1.,
                    client_parent: [
                        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
                    ],
                    graphics_parent: parent,
                    billboard_camera: [[0.; 3]; 4],
                    camera_world: [0.; 16],
                    frustum: [0.; 4],
                    eye: [0.; 3],
                };
                if values.len() >= 36 {
                    let camera: [f64; 16] = values[20..36].try_into().unwrap();
                    let basis = core::matrix_multiply(core::matrix_inverse(parent), camera);
                    for c in 0..3 {
                        let offset = c * 4;
                        let length = (basis[offset] * basis[offset]
                            + basis[offset + 1] * basis[offset + 1]
                            + basis[offset + 2] * basis[offset + 2])
                            .sqrt();
                        for r in 0..3 {
                            input.billboard_camera[c][r] =
                                basis[offset + r] * (1. / if length == 0. { 1. } else { length });
                        }
                    }
                    input.billboard_camera[3].copy_from_slice(&basis[12..15]);
                    input.camera_world = camera;
                    input.eye.copy_from_slice(&camera[12..15]);
                    if values.len() == 40 {
                        input.frustum.copy_from_slice(&values[36..40]);
                    }
                }
                let enabled = if let Some(bank) = bank_state.as_deref_mut() {
                    Some(bank.enabled(core::number_word(time), true)?)
                } else {
                    None
                };
                let mut events = Vec::new();
                let collect = bank_state.is_some();
                with_scene_owner(world, scene, |instance| {
                    instance.prepare_frame(count, enabled.as_deref(), &input)?;
                    let mut step = instance.hierarchy();
                    // PARITY-LOCK(raw-scene-billboard-number-port): V8 trig stays.
                    // The owner stays borrowed; Math.acos/sin/cos does not reenter.
                    while step.status == 3 {
                        let request = step.billboard.ok_or("Map hierarchy failed")?;
                        let angle = angle_acos(request[0]);
                        let heading = if request[2] == 3. {
                            if request[1] != 0. {
                                1.570796012878418 - angle
                            } else {
                                angle + 1.570796012878418
                            }
                        } else {
                            angle
                        };
                        step = instance.continue_hierarchy([
                            crate::process_fx::angle_cos(heading),
                            crate::process_fx::angle_sin(heading),
                        ]);
                    }
                    if step.status != 0 {
                        return Err("Map hierarchy failed");
                    }
                    if instance.cull_collect(None, collect.then_some(&mut events))? != 0 {
                        return Err("Raw scene callback collection");
                    }
                    Ok(())
                })?;
                if let Some(bank) = bank_state.as_deref_mut() {
                    for event in events {
                        let event = event as u32;
                        bank.sample(
                            (event >> 1) as usize,
                            event & 1 != 0,
                            core::number_word(time),
                        )?;
                    }
                }
                Ok(vec![])
            }
            _ => Err("Unknown raw scene resource operation"),
        }
    };
    let result = if let Some(owner) = bank.as_ref().filter(|_| matches!(op, 3..=6 | 8 | 17 | 20)) {
        bank::cold_scope(world, owner, |world, state| run(world, Some(state)))
            .and_then(|value| value)
    } else {
        run(world, None)
    }
    .map_err(RuntimeError::message);
    if result.is_ok() && matches!(op, 3..=6 | 8) {
        if let Some(owner) = &bank {
            let views = world
                .get_resource::<crate::views::Handles>()
                .map(|models| models.models.keys().copied().collect::<Vec<_>>())
                .unwrap_or_default();
            for view in views {
                if !crate::world_scene::get_model(world, view).is_some_and(|model| {
                    model.instance.sources.iter().any(|source| {
                        source
                            .bank
                            .as_ref()
                            .is_some_and(|binding| std::sync::Arc::ptr_eq(owner, &binding.owner))
                    })
                }) {
                    continue;
                }
                crate::world_scene::preparation::run(world, view, |model, scenes| {
                    for source in &model.instance.sources {
                        if let Some(binding) = &source.bank {
                            if std::sync::Arc::ptr_eq(owner, &binding.owner) {
                                binding.publish_all(
                                    &mut scenes.banks,
                                    &mut model.instance.geometries,
                                    &mut model.instance.materials,
                                )?;
                            }
                        }
                    }
                    Ok::<_, &'static str>(())
                })?;
            }
        }
    }
    result
}

fn variant_child_identity(graph: &AssetGraph, reference: &Value) -> R<Option<u16>> {
    if let Some(id) = object_reference(reference) {
        if !graph.contains_object(id) {
            return Err("Asset graph object reference is dangling");
        }
        // Road records carry a separate compatibility row and never matched
        // the Object47 node identity table.
        return Ok(graph.road_records(id).is_none().then_some(id));
    }
    let target = graph.resolve(reference)?;
    Ok(graph
        .cached_object_projections()
        .into_iter()
        .find(|(_, value)| std::ptr::eq(*value, target))
        .map(|(id, _)| id))
}

pub(crate) fn variant(graph: &std::sync::Arc<AssetGraph>, options: &Value) -> R<AssetGraph> {
    // Immutable fields/mesh/key payloads remain in the canonical graph. Each
    // instance changes only its root metadata and copied Object47 override rows;
    // controller/history state is still allocated separately by scene compile.
    let mut result = AssetGraph::derived(graph);
    let roots = arr(&options["roots"])?;
    if roots.is_empty() || roots.len() > 128 {
        return Err("Raw scene variant roots");
    }
    for id in roots {
        let id = id
            .as_u64()
            .filter(|id| *id <= 65535)
            .ok_or("Raw variant root id")? as u16;
        if !graph.contains_object(id) {
            return Err("Raw variant root missing");
        }
    }
    result.root["nativeSceneRoots"] = Value::Array(roots.clone());
    if options["trackVisualOnly"] == true {
        let scene = graph
            .root_course()
            .ok_or("Track visual projection requires a course")?
            .scene_id();
        if roots.first() != Some(&Value::from(scene)) {
            return Err("Track visual projection requires the authored scene first");
        }
        // The derived draw asset keeps shared mesh/property storage but exposes
        // the Relement, so the candidate's course and track-object tables are
        // unreachable from the root used to build the native scene.
        result.root = json!({
            "root": {"$object":scene},
            "nativeSceneRoots": roots,
            "nativeTrackVisualOnly": true,
        });
    }
    // Original parseBoosterScene multiplies each authored f32 scale by f32(1.2)
    // and rounds once more. Keep this authored variant native before any scene
    // or draw compilation; host metadata is identity/texture transport only.
    // PARITY-LOCK(booster-authored-scale): retain the two original f32 rounds.
    // Vectorized scale compilation is a candidate, gain NOT_MEASURED; require
    // signed-zero/subnormal/overflow and PRS-root graphics A/B before changing
    // evaluation order or sharing a normalized root-pose override.
    if options["boosterScale"] == true {
        if options["serialized"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
            || options["poses"].as_array().is_some_and(|v| !v.is_empty())
        {
            return Err("Conflicting booster root override");
        }
        for root in roots {
            let node = result
                .object_mut(root.as_u64().unwrap() as u16)
                .ok_or("Booster root missing")?;
            let scale = vec3(&node["scale"])?;
            node["scale"] = json!(scale.map(|v| ((v as f32) * 1.2_f32) as f64));
        }
    }
    if let Some(rows) = options["serialized"].as_array() {
        for row in rows {
            let id = row[0]
                .as_u64()
                .filter(|id| *id <= 65535)
                .ok_or("Serialized root identity")? as u16;
            if !roots.iter().any(|root| root.as_u64() == Some(id as u64)) {
                return Err("Serialized override requires a selected root");
            };
            let pose = &row[1];
            vec3(&pose["position"])?;
            vec3(&pose["scale"])?;
            if options["poses"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|v| v[0] == row[0]))
            {
                return Err("Conflicting serialized and normalized root override");
            };
            let node = result.object_mut(id).ok_or("Serialized root missing")?;
            if !node["nativePose"].is_null() {
                return Err("Serialized root already has normalized override");
            };
            node["position"] = pose["position"].clone();
            node["scale"] = pose["scale"].clone();
        }
    }

    if options["auraDepth"] == true {
        fn first_bias(g: &AssetGraph, id: u16) -> R<Option<u16>> {
            if let Some(n) = g.track_node_view(id) {
                if n.sort_depth().is_some() {
                    return Ok(Some(id));
                }
                for child in n.children() {
                    if !g.contains_object(child) {
                        return Err("Asset graph object reference is dangling");
                    }
                    if let Some(id) = first_bias(g, child)? {
                        return Ok(Some(id));
                    }
                }
                return Ok(None);
            }
            let Some(n) = g.object(id) else {
                return Ok(None);
            };
            if !n["sortDepthBias"].is_null() {
                return Ok(Some(id));
            }
            let Some(children) = field(g, n, "children")?.as_array() else {
                return Ok(None);
            };
            for child in children {
                let Some(id) = variant_child_identity(g, child)? else {
                    return Ok(None);
                };
                if let Some(id) = first_bias(g, id)? {
                    return Ok(Some(id));
                }
            }
            Ok(None)
        }
        for id in graph.object_ids() {
            if graph
                .track_node_view(id)
                .is_some_and(|node| node.class() == "ReBillboard")
                || graph
                    .edited_object(id)
                    .is_some_and(|node| node["className"] == "ReBillboard")
            {
                let target = result.object_mut(id).ok_or("Aura billboard identity")?;
                target["slots"][3] = json!({"kind":"alpha","blendEnable":1,"srcBlend":5,"dstBlend":6,"alphaTestEnable":0,"compare":8,"alphaRef":0});
                target["slots"][10] = json!({"kind":"zbuffer","zFunc":4,"zWrite":1});
                if let Some(bias) = first_bias(graph, id)? {
                    result.object_mut(bias).unwrap()["sortDepthBias"] = json!(-1000);
                }
            }
        }
    }
    if options["depthDisabled"] == true {
        let ids: Vec<_> = result
            .object_ids()
            .into_iter()
            .filter(|id| {
                result.track_node_view(*id).is_some()
                    || result
                        .edited_object(*id)
                        .is_some_and(|node| node["kind"] == "node")
            })
            .collect();
        for id in ids {
            result.object_mut(id).unwrap()["slots"][10] =
                json!({"kind":"zbuffer","zFunc":8,"zWrite":0});
        }
    }
    if let Some(identities) = options["textureIdentity"].as_array() {
        for row in identities {
            let id = num(&row[0])? as u16;
            let node = result.object_mut(id).ok_or("Raw texture identity node")?;
            node["nativeTextureIdentity"] = row[1].clone();
        }
    }
    for (field, key) in [
        ("invisible", "nativeSkipCollection"),
        ("matrixOnly", "nativeMatrixOnly"),
        ("excludedSubtrees", "nativeExcludedSubtree"),
    ] {
        // Older cold configurations omit permanent exclusions entirely.
        if field == "excludedSubtrees" && options[field].is_null() {
            continue;
        }
        for id in arr(&options[field])? {
            let id = id
                .as_u64()
                .filter(|id| *id <= 65535)
                .ok_or("Raw variant node id")? as u16;
            let mut ids = vec![id];
            if field == "matrixOnly" || field == "excludedSubtrees" {
                let mut at = 0;
                while at < ids.len() {
                    if ids.len() > 20000 {
                        return Err("Raw variant subtree budget");
                    };
                    if let Some(node) = graph.track_node_view(ids[at]) {
                        for id in node.children() {
                            if !graph.contains_object(id) {
                                return Err("Asset graph object reference is dangling");
                            }
                            ids.push(id);
                        }
                    } else {
                        let n = graph.object(ids[at]).ok_or("Raw variant missing node")?;
                        for c in arr(field_value(graph, n, "children")?)? {
                            let id = variant_child_identity(graph, c)?
                                .ok_or("Raw variant child identity")?;
                            ids.push(id);
                        }
                    }
                    at += 1;
                }
            }
            for id in ids {
                let n = result.object_mut(id).ok_or("Raw variant missing node")?;
                if field == "excludedSubtrees" && n["kind"] != "node" {
                    return Err("Excluded subtree requires a scene node");
                }
                n[key] = true.into();
            }
        }
    }
    for (name, slot) in [("alpha", 3usize), ("z", 10usize)] {
        for pair in arr(&options[name])? {
            let id = pair[0]
                .as_u64()
                .filter(|id| *id <= 65535)
                .ok_or("Raw variant property id")? as u16;
            let n = result.object_mut(id).ok_or("Raw variant property node")?;
            n["slots"][slot] = pair[1].clone();
        }
    }
    for pair in arr(&options["poses"])? {
        let id = pair[0]
            .as_u64()
            .filter(|id| *id <= 65535)
            .ok_or("Raw variant pose id")? as u16;
        let pose = &pair[1];
        vec3(&pose["position"])?;
        vec3(&pose["scale"])?;
        if arr(&pose["basis"])?.len() != 3 {
            return Err("Raw variant pose basis");
        };
        for row in arr(&pose["basis"])? {
            vec3(row)?;
        }
        result.object_mut(id).ok_or("Raw variant pose node")?["nativePose"] = pose.clone();
    }
    // Source-derived poses transport only linked Object47 identities. Reusing
    // their IEEE-valued resource transform avoids a JSON Number round trip;
    // explicit host pose overrides above retain their finite-value contract.
    let mut source_roots = BTreeSet::new();
    if let Some(value) = options.get("trackObjectPoses") {
        for pair in arr(value)? {
            let pair = arr(pair)?;
            if pair.len() != 2 {
                return Err("Raw track pose identity pair");
            }
            let identity = |v: &Value| {
                v.as_u64()
                    .filter(|n| *n <= u16::MAX as u64)
                    .map(|n| n as u16)
                    .ok_or("Raw track pose identity")
            };
            let node_id = identity(&pair[0])?;
            let source_id = identity(&pair[1])?;
            if !graph.contains_object(source_id) {
                return Err("Raw track pose source missing");
            }
            if !graph.contains_object(node_id) {
                return Err("Raw track pose node missing");
            }
            let authored = graph.authored_movable_pose(source_id);
            let edited = if let Some((link, _)) = authored {
                if !graph.contains_object(link) {
                    return Err("Asset graph object reference is dangling");
                }
                if link != node_id {
                    return Err("Raw track pose source mismatch");
                }
                None
            } else if let Some(source) = graph.edited_object(source_id) {
                if source["kind"] != "ToMovableObject"
                    || !std::ptr::eq(
                        field(graph, source, "object")?,
                        graph.object(node_id).unwrap(),
                    )
                {
                    return Err("Raw track pose source mismatch");
                }
                Some(source)
            } else {
                return Err("Raw track pose source mismatch");
            };
            if !source_roots.insert(node_id)
                || result
                    .edited_object(node_id)
                    .is_some_and(|node| !node["nativePose"].is_null())
                || options["serialized"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row[0] == pair[0]))
            {
                return Err("Conflicting raw track root pose");
            }
            let pose = if let Some((_, pose)) = authored {
                // This is an explicit Object47 edit. Preserve authored IEEE
                // words through ResourceFloat's compatibility serializer.
                serde_json::to_value(pose).map_err(|_| "Raw track pose serialization")?
            } else {
                let pose = field(
                    graph,
                    edited.expect("accepted edited placement"),
                    "transform",
                )?;
                resource_vec3(&pose["position"])?;
                resource_vec3(&pose["scale"])?;
                let basis = arr(&pose["basis"])?;
                if basis.len() != 3 {
                    return Err("Raw track pose basis");
                }
                for row in basis {
                    resource_vec3(row)?;
                }
                pose.clone()
            };
            result.object_mut(node_id).unwrap()["nativePose"] = pose;
        }
    }
    crate::resource_scene_preview::apply(&mut result, options)?;
    Ok(result)
}
// Optimization note (cached-graphics-publication): original explicit Particle scale
// refresh preserves stale client/inverse/PRS and uses current graphics locals.
// Sparse subtree publication is a candidate, gain NOT_MEASURED; require initial
// hidden render, explicit update/scale/reset, parent motion and independent
// graphics/client/bounds/clock and actual image A/B before coalescing phases.
// Alias avoids the options loop's authored field label shadowing the resolver.
fn field_value<'a>(graph: &'a AssetGraph, value: &'a Value, key: &str) -> R<&'a Value> {
    field(graph, value, key)
}

#[cfg(test)]
mod cold_scene_exclusion_tests {
    use super::*;
    use std::sync::Arc;

    fn node(name: &str, children: &[u16]) -> Value {
        json!({"kind":"node","className":"Relement","name":name,"serializedBoundsOverride":0,
            "children":children.iter().map(|id|json!({"$object":id})).collect::<Vec<_>>(),
            "slots":vec![Value::Null;11],"position":[0.,0.,0.],"scale":[1.,1.,1.],
            "transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]})
    }
    fn graph() -> Arc<AssetGraph> {
        let mut root = node("root", &[2, 4]);
        root["slots"][7] = json!({"kind":"texture","name":"parent-texture"});
        let mut excluded = node("duplicate", &[3]);
        excluded["slots"][7] = json!({"kind":"texture","name":"excluded-texture"});
        Arc::new(AssetGraph {
            root: json!({"root":{"$object":1}}),
            base: None,
            road_records: Default::default(),
            fields: Default::default(),
            objects: BTreeMap::from([
                (1, root),
                (2, excluded),
                (3, node("mesh", &[])),
                (4, node("duplicate", &[5])),
                (5, node("mesh", &[])),
                (10, json!({"kind":"texture"})),
            ])
            .into(),
        })
    }
    fn options() -> Value {
        json!({"roots":[1],"serialized":[],"poses":[],"invisible":[],"matrixOnly":[],
            "alpha":[],"z":[],"textureIdentity":[],"trackObjectPoses":[],"excludedSubtrees":[2]})
    }

    #[test]
    fn authored_course_black_plane_matches_compatibility_buffers_bitwise() {
        fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes()); // Empty name.
        }
        let mut bytes = Vec::new();
        object(&mut bytes, 0x28f90598, 1); // TrackContainer.
        object(&mut bytes, 0x0e07033c, 2); // Relement.
        bytes.extend(0_u32.to_le_bytes()); // No children.
        for value in [
            1_f32, 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1., 1.,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 6 * 4 + 1 + 4 + 6 * 4 + 4]); // Bounds and scalar.
        bytes.push(1); // Enabled.
        bytes.extend([0; 12]); // Slots and XML.
        bytes.extend(1_u32.to_le_bytes());
        object(&mut bytes, 0x1cf80490, 3); // ToBlackPlane.
        bytes.push(0); // No placement XML.
        for value in [
            -0_f32, 0., 0., 2., 0., 0., 2., 0., 2., 0., 0., 2., 0., 1., 0.,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([1, 0, 1, 1]);

        let graph = openkart_resources::parse_track(&bytes).unwrap();
        let mut compatibility = graph.clone();
        compatibility.object_mut(1).unwrap();
        let native = compile(&graph, &[]).unwrap();
        let projected = compile(&compatibility, &[]).unwrap();
        assert_eq!(native.counts, projected.counts);
        assert_eq!(native.counts[4], 1);
        let buffer = |scene: &Compiled<'_>| {
            scene
                .buffers
                .iter()
                .find(|(id, _)| *id == 15)
                .unwrap()
                .1
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>()
        };
        let words = buffer(&native);
        assert_eq!(words, buffer(&projected));
        assert_eq!(words[0], (-0_f64).to_bits());
    }
    #[test]
    fn cold_exclusion_prunes_the_selected_identity_and_descendants_preserving_parent_inheritance() {
        let source = graph();
        let derived = variant(&source, &options()).unwrap();
        let mut nodes = vec![];
        visit(
            &derived,
            derived.object(1).unwrap(),
            -1,
            &Properties::default(),
            &mut nodes,
            &mut BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            nodes
                .iter()
                .map(|node| node.source.name())
                .collect::<Vec<_>>(),
            ["root", "duplicate", "mesh"]
        );
        assert_eq!(nodes[0].children, [1]);
        assert_eq!(nodes[1].children, [2]);
        assert_eq!(
            nodes[2]
                .state
                .texture_binding(&derived, 2, false)
                .unwrap()
                .name,
            "parent-texture"
        );
        assert!(derived.object(2).unwrap()["nativeExcludedSubtree"] == true);
        assert!(derived.object(3).unwrap()["nativeExcludedSubtree"] == true);
        assert!(
            derived.object(4).unwrap()["nativeExcludedSubtree"].is_null(),
            "Same names do not share admission"
        );
        assert!(
            source.object(2).unwrap()["nativeExcludedSubtree"].is_null(),
            "Canonical source stays immutable"
        );
    }
    #[test]
    fn collection_mask_keeps_descendants_and_dynamic_visibility_keeps_admitted_topology() {
        let source = graph();
        let mut config = options();
        config["excludedSubtrees"] = json!([]);
        config["invisible"] = json!([2]);
        let mut derived = variant(&source, &config).unwrap();
        derived.object_mut(2).unwrap()["nodeEnabled"] = json!(0);
        let mut nodes = vec![];
        visit(
            &derived,
            derived.object(1).unwrap(),
            -1,
            &Properties::default(),
            &mut nodes,
            &mut BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(nodes.len(), 5);
        assert_eq!(
            nodes[2]
                .state
                .texture_binding(&derived, 2, false)
                .unwrap()
                .name,
            "excluded-texture"
        );
        assert!(derived.object(2).unwrap()["nativeSkipCollection"] == true);
        assert!(
            derived.object(3).unwrap()["nativeSkipCollection"].is_null(),
            "Collection mask is node-local"
        );
    }
    #[test]
    fn excluded_roots_and_descendant_roots_cannot_be_readmitted_and_invalid_identities_fail() {
        let source = graph();
        let derived = variant(&source, &options()).unwrap();
        for id in [2, 3] {
            assert!(visit(
                &derived,
                derived.object(id).unwrap(),
                -1,
                &Properties::default(),
                &mut vec![],
                &mut BTreeSet::new()
            )
            .is_err());
        }
        for excluded in [json!([999]), json!([10]), json!("bad")] {
            let mut config = options();
            config["excludedSubtrees"] = excluded;
            assert!(variant(&source, &config).is_err());
        }
    }
}

pub(crate) use crate::number_math::acos as angle_acos;
#[cfg(test)]
mod pose_writer_tests {
    use crate::asset_core_scene::authored_local;
    use serde_json::json;

    #[test]
    fn parsed_variant_borrows_pose_and_preserves_untouched_records() {
        use std::sync::Arc;
        fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes()); // Name length.
        }
        fn node(bytes: &mut Vec<u8>, stamp: u32, id: u16, children: u32) {
            object(bytes, stamp, id);
            bytes.extend(children.to_le_bytes());
        }
        fn core(bytes: &mut Vec<u8>) {
            bytes.extend([0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 12]);
        }
        let mut bytes = Vec::new();
        object(&mut bytes, 0x28f90598, 1);
        node(&mut bytes, 0x0e07033c, 2, 2);
        node(&mut bytes, 0x189f0442, 3, 1);
        node(&mut bytes, 0x10d40382, 4, 0);
        core(&mut bytes);
        bytes.extend(7_f32.to_le_bytes()); // Triangle sort depth.
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(40_u16.to_le_bytes());
        bytes.extend([0; 10]); // Empty vertex data.
        core(&mut bytes);
        bytes.extend(0_u32.to_le_bytes()); // Billboard orientation.
        node(&mut bytes, 0x0e07033c, 5, 0);
        core(&mut bytes);
        core(&mut bytes);
        bytes.extend(1_u32.to_le_bytes());
        object(&mut bytes, 0x2e6105e0, 6);
        bytes.push(0);
        for word in [
            1_f32.to_bits(),
            0,
            0,
            0,
            1_f32.to_bits(),
            0,
            0,
            0,
            1_f32.to_bits(),
            0x8000_0000,
            0x7fc0_1234,
            0,
            1_f32.to_bits(),
            1_f32.to_bits(),
            1_f32.to_bits(),
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(0x47bb_u16.to_le_bytes());
        bytes.extend(4_u16.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());

        let native = Arc::new(openkart_resources::parse_track(&bytes).unwrap());
        let mut projected = openkart_resources::parse_track(&bytes).unwrap();
        for id in projected.object_ids() {
            projected.object_mut(id).unwrap();
        }
        let mut options = track_options();
        options["roots"] = json!([2]);
        options["auraDepth"] = json!(true);
        options["matrixOnly"] = json!([3]);
        options["trackObjectPoses"] = json!([[4, 6]]);
        let patched = super::variant(&native, &options).unwrap();
        let equivalent = super::variant(&Arc::new(projected), &options).unwrap();
        for id in [3, 4] {
            assert_eq!(patched.edited_object(id), equivalent.edited_object(id));
        }
        let node = patched.edited_object(4).unwrap();
        assert_eq!(node["sortDepthBias"], -1000);
        assert_eq!(
            node["nativePose"]["position"][0]
                .as_f64()
                .unwrap()
                .to_bits(),
            (-0_f64).to_bits()
        );
        assert_eq!(
            node["nativePose"]["position"][1]["$float32"],
            0x7fc0_1234_u32
        );
        assert_eq!(
            native
                .cached_object_projections()
                .keys()
                .copied()
                .collect::<Vec<_>>(),
            [3, 4]
        );
    }
    #[test]
    fn authored_ieee_scale_is_preserved_while_override_vectors_remain_finite() {
        let n = json!({"position":[1.,2.,3.],"scale":[1.,1.,{"$float32":4290772992u32}],"transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]});
        let local = authored_local(&n).unwrap();
        assert!(local[10].is_nan());
        assert_eq!(&local[12..15], &[1., 2., 3.]);
        assert!(crate::asset_core_scene::vec3(&n["scale"]).is_err());
        assert!(crate::asset_core_scene::resource_vec3(&json!([1., 2., null])).is_err());
    }
    fn track_graph() -> std::sync::Arc<crate::asset_resources::AssetGraph> {
        std::sync::Arc::new(crate::asset_resources::AssetGraph {
            root: json!({"root":{"$object":1}}),
            base: None,
            road_records: Default::default(),
            fields: Default::default(),
            objects: std::collections::BTreeMap::from([
                (
                    1,
                    json!({"kind":"node","position":[0.,0.,0.],"scale":[1.,1.,1.],"transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]}),
                ),
                (
                    2,
                    json!({"kind":"ToMovableObject","object":{"$object":1},"transform":{"position":[{"$float32":2143289344u32},2.,3.],"scale":[1.,1.,1.],"basis":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]}}),
                ),
                (3, json!({"kind":"node"})),
            ]).into(),
        })
    }
    fn track_options() -> serde_json::Value {
        json!({"roots":[1],"poses":[],"alpha":[],"z":[],"serialized":[],"textureIdentity":[],"invisible":[],"matrixOnly":[],"trackObjectPoses":[[1,2]]})
    }
    #[test]
    fn linked_track_pose_preserves_authored_ieee_without_editing_the_source() {
        let graph = track_graph();
        let result = crate::asset_core_scene::variant(&graph, &track_options()).unwrap();
        let node = result.object(1).unwrap();
        assert!(
            crate::asset_core_scene::resource_vec3(&node["nativePose"]["position"]).unwrap()[0]
                .is_nan()
        );
        assert_eq!(
            node["nativePose"]["position"][0],
            json!({"$float32":2143289344u32})
        );
        assert!(graph.object(1).unwrap()["nativePose"].is_null());
        assert_eq!(graph.object(1).unwrap()["position"], json!([0., 0., 0.]));
        assert!(
            crate::asset_core_scene::vec3(&node["nativePose"]["position"]).is_err(),
            "Explicit finite-pose admission remains strict"
        );
    }
    #[test]
    fn track_pose_identity_and_conflict_guards_reject_foreign_or_ambiguous_inputs() {
        let graph = track_graph();
        for pairs in [
            json!([[3, 2]]),
            json!([[1, 3]]),
            json!([[1, 99]]),
            json!([[1, 2], [1, 2]]),
            json!([[1]]),
            json!([[1, -1]]),
        ] {
            let mut options = track_options();
            options["trackObjectPoses"] = pairs;
            assert!(crate::asset_core_scene::variant(&graph, &options).is_err());
        }
        let mut options = track_options();
        options["poses"] = json!([[1,{"position":[0.,0.,0.],"scale":[1.,1.,1.],"basis":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]}]]);
        assert!(crate::asset_core_scene::variant(&graph, &options).is_err());
        let mut options = track_options();
        options["serialized"] = json!([[1,{"position":[0.,0.,0.],"scale":[1.,1.,1.]}]]);
        assert!(crate::asset_core_scene::variant(&graph, &options).is_err());
    }
    #[test]
    fn finite_track_source_pose_matches_the_explicit_pose_matrix() {
        let mut graph = (*track_graph()).clone();
        graph.object_mut(2).unwrap()["transform"]["position"] = json!([7., 8., 9.]);
        let graph = std::sync::Arc::new(graph);
        let source = crate::asset_core_scene::variant(&graph, &track_options()).unwrap();
        let mut explicit = track_options();
        explicit["trackObjectPoses"] = json!([]);
        explicit["poses"] = json!([[1, graph.object(2).unwrap()["transform"]]]);
        let explicit = crate::asset_core_scene::variant(&graph, &explicit).unwrap();
        assert_eq!(
            authored_local(source.object(1).unwrap())
                .unwrap()
                .map(f64::to_bits),
            authored_local(explicit.object(1).unwrap())
                .unwrap()
                .map(f64::to_bits)
        );
        for malformed in [json!(null), json!("bad"), json!({})] {
            let mut options = track_options();
            options["trackObjectPoses"] = malformed;
            assert!(crate::asset_core_scene::variant(&graph, &options).is_err());
        }
    }
    #[test]
    fn malformed_source_pose_tags_cannot_be_coerced_into_resource_numbers() {
        let mut graph = (*track_graph()).clone();
        graph.object_mut(2).unwrap()["transform"]["position"][0] = serde_json::Value::Null;
        assert!(
            crate::asset_core_scene::variant(&std::sync::Arc::new(graph), &track_options())
                .is_err()
        );
    }
    #[test]
    fn serialized_pose_keeps_authored_basis() {
        let n = json!({"position":[1.,2.,3.],"scale":[1.,1.,1.],"transform":[[0.,1.,0.],[-1.,0.,0.],[0.,0.,1.]],
            "nativeSerializedScale":[2.,3.,4.],"nativeSerializedPosition":[5.,6.,7.]});
        let local = authored_local(&n).unwrap();
        assert_eq!(&local[12..15], &[5., 6., 7.]);
        assert_eq!(local[1], -2.);
        assert_eq!(local[4], 3.);
        assert_eq!(local[10], 4.);
        let plain = authored_local(&json!({"position":[1.,2.,3.],"scale":[1.,1.,1.],"transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]})).unwrap();
        assert_eq!(&plain[12..15], &[1., 2., 3.]);
    }
}

#[cfg(test)]
mod track_projection_tests {
    use super::*;

    // One track root and three authored elements with preorder [2, 3, 4].
    fn course() -> ResourceAsset {
        let mut bytes = Vec::new();
        let mut object = |stamp: u32, id: u16, data: &[u8]| {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes());
            bytes.extend(data);
        };
        let core = [0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 12];
        object(0x28f90598, 1, &[]);
        object(0x0e07033c, 2, &2_u32.to_le_bytes());
        for id in [3, 4] {
            let leaf = [0_u32.to_le_bytes().as_slice(), &core].concat();
            object(0x0e07033c, id, &leaf);
        }
        bytes.extend(core);
        bytes.extend(0_u32.to_le_bytes()); // No track objects.
        ResourceAsset::new("track", &bytes).unwrap()
    }

    #[test]
    fn projection_uses_installed_indices_after_exclusion_and_rejects_stale_scene_roles() {
        let mut world = World::new();
        let session = 1;
        world.insert_resource(crate::simulation::Owner {
            generation: session,
            active: true,
            ..Default::default()
        });
        let source = course();
        let install = |world: &mut World, asset| {
            let manifest: Value =
                serde_json::from_str(&create(world, session, asset, &[]).unwrap()).unwrap();
            manifest["scene"].as_u64().unwrap() as u32
        };
        let authority = install(&mut world, &source);
        let plan =
            json!({"roots":[[3,4]],"exclude":[3],"retain":[3,4],"mirror":[[4,4]]}).to_string();
        let roots = track_projection_json(&world, session, authority, None, &plan).unwrap();
        let roots: Value = serde_json::from_str(&roots).unwrap();
        assert_eq!(roots, json!({"roots":[],"exclude":[3]}));

        let options = json!({
            "trackVisualOnly":true,"roots":[2],"excludedSubtrees":roots["exclude"],
            "invisible":[],"matrixOnly":[],"poses":[],"alpha":[],"z":[]
        });
        let variant = source.scene_variant(&options.to_string()).unwrap();
        let visual = install(&mut world, &variant);
        let bindings =
            track_projection_json(&world, session, authority, Some(visual), &plan).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&bindings).unwrap(),
            json!({"mirror":[[2,1]],"retain":[1]})
        );

        assert!(
            track_projection_json(&world, session + 1, authority, Some(visual), &plan).is_err()
        );
        assert!(track_projection_json(&world, session, visual, None, &plan).is_err());
        assert!(track_projection_json(&world, session, authority, Some(authority), &plan).is_err());
        access(&mut world, session, visual, 15, &[]).unwrap();
        assert!(track_projection_json(&world, session, authority, Some(visual), &plan).is_err());
        core::scenes::dispose(&mut world, visual);
        core::scenes::dispose(&mut world, authority);
    }
}

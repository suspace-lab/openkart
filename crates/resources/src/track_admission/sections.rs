use super::cameras_and_spawns::admit_object;
use super::record::{
    record, weather_base, AdmissionBase, Decision, Occurrence, OccurrenceInput, OccurrenceKind,
    ParsedPlacementSource, ParsedProperty, PlacementIdentity, Provenance, Rule,
};
use super::surfaces::{route_record, RouteOptions};
use super::{arr, attr, bytes, child, integer, label, n, object_type, only_item, shared, text};
use crate::{
    mesh_fields::{ObjectOccurrence, Position},
    object_parser::{
        nodes::TrackNode,
        placement::{TrackObjectKind, TrackPlacement},
        track_auxiliary::{TrackPrsFields, TrackRenderProperty},
    },
    track_summary, AssetField, AssetGraph, KeyTrack, ResourceFloat, Result, RoadRecords,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeSet;

struct RecordWidths {
    count: usize,
    minimum: Option<usize>,
}

impl RecordWidths {
    fn from_track(track: &KeyTrack) -> Option<Self> {
        let mut records = track.fixed_records()?;
        Some(Self {
            count: records.len(),
            minimum: records.next().map(<[u8]>::len),
        })
    }

    fn read(track: &Value) -> Option<Self> {
        let rows = arr(track.get("records")?);
        Some(Self {
            count: rows.len(),
            minimum: rows.iter().map(|record| bytes(record).len()).min(),
        })
    }

    fn require(&self, width: usize) -> Result<()> {
        if self.minimum.is_some_and(|minimum| minimum < width) {
            return Err("offset out of bounds".into());
        }
        Ok(())
    }
}

struct PrsTrack {
    kind: f64,
    records: Option<RecordWidths>,
    axes: Option<Vec<PrsAxis>>,
}

struct PrsAxis {
    kind: f64,
    records: Option<RecordWidths>,
}

impl PrsTrack {
    fn from_track(track: &KeyTrack) -> Option<Self> {
        Some(Self {
            kind: f64::from(track.scene_kind()?),
            records: RecordWidths::from_track(track),
            axes: track.components().map(|components| {
                components
                    .iter()
                    .map(|axis| PrsAxis {
                        kind: f64::from(axis.kind),
                        records: RecordWidths::from_track(axis),
                    })
                    .collect()
            }),
        })
    }

    fn read(wire: &Value) -> Option<Self> {
        if wire.is_null() {
            return None;
        }
        let axes = if wire["axes"].is_null() {
            &wire["components"]
        } else {
            &wire["axes"]
        };
        Some(Self {
            kind: n(&wire["type"]),
            records: RecordWidths::read(wire),
            axes: axes.as_array().map(|axes| {
                axes.iter()
                    .map(|axis| PrsAxis {
                        kind: n(&axis["type"]),
                        records: RecordWidths::read(axis),
                    })
                    .collect()
            }),
        })
    }

    fn require_words(&self, fixed_width: usize) -> Result<()> {
        if let Some(records) = &self.records {
            records.require(fixed_width)?;
        } else if let Some(axes) = &self.axes {
            for axis in axes {
                if let Some(records) = &axis.records {
                    records.require(if axis.kind == 0. { 16 } else { 8 })?;
                }
            }
        }
        Ok(())
    }
}

struct ObstaclePrs {
    position: Option<PrsTrack>,
    rotation: Option<PrsTrack>,
    scale: Option<PrsTrack>,
}

impl ObstaclePrs {
    fn from_fields(graph: &AssetGraph, fields: TrackPrsFields) -> Option<Self> {
        let read = |field: Option<crate::mesh_fields::FieldValue>| {
            let Some(field) = field else {
                return Some(None);
            };
            let AssetField::Keys(track) = graph.typed_field(field.id)? else {
                return None;
            };
            PrsTrack::from_track(track).map(Some)
        };
        Some(Self {
            position: read(fields.position)?,
            rotation: read(fields.rotation)?,
            scale: read(fields.scale)?,
        })
    }

    fn read(wire: &Value) -> Self {
        Self {
            position: PrsTrack::read(&wire["position"]),
            rotation: PrsTrack::read(&wire["rotation"]),
            scale: PrsTrack::read(&wire["scale"]),
        }
    }

    fn issue(&self) -> Result<Option<String>> {
        for (name, field) in [("position", &self.position), ("scale", &self.scale)] {
            if let Some(field) = field {
                let kind = field.kind;
                let Some(records) = field
                    .records
                    .as_ref()
                    .filter(|_| [0., 1., 3.].contains(&kind))
                else {
                    return Ok(Some(format!("{} Vec3 keyType {}", name, kind)));
                };
                if records.count == 0 {
                    return Ok(Some(format!("{} has no key", name)));
                }
            }
        }
        if let Some(rotation) = &self.rotation {
            let kind = rotation.kind;
            if let Some(records) = &rotation.records {
                if kind != 1. {
                    return Ok(Some(format!("rotation keyType {}", kind)));
                }
                if records.count == 0 {
                    return Ok(Some("rotation has no key".into()));
                }
            } else {
                if kind != 4. {
                    return Ok(Some(format!("rotation composite keyType {}", kind)));
                }
                let Some(axes) = rotation.axes.as_ref().filter(|axes| axes.len() == 3) else {
                    return Ok(Some("rotation type4 requires three scalar axes".into()));
                };
                for axis in axes {
                    let kind = axis.kind;
                    if ![0., 3.].contains(&kind) {
                        return Ok(Some(format!("rotation scalar keyType {}", kind)));
                    }
                    if axis
                        .records
                        .as_ref()
                        .is_none_or(|records| records.count == 0)
                    {
                        return Ok(Some("rotation scalar has no key".into()));
                    }
                }
            }
        }
        // The preload reads schema-fixed words, including scalar tangents.
        for (track, width) in [
            (&self.position, 16),
            (&self.rotation, 20),
            (&self.scale, 16),
        ] {
            if let Some(track) = track {
                track.require_words(width)?;
            }
        }
        Ok(None)
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ObstaclePress {
    Directional,
    HardStop,
}

impl ObstaclePress {
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::Directional => "directional",
            Self::HardStop => "hard-stop",
        }
    }
}

#[derive(Default, Serialize)]
struct ObstacleVector {
    x: f64,
    y: f64,
    z: f64,
}

#[derive(Serialize)]
struct ObstacleBinding {
    node: usize,
    indices: [usize; 3],
    normal: ObstacleVector,
    motion: ObstacleVector,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RuntimeObstacleBinding {
    node: usize,
    node_object_id: u16,
    indices: [usize; 3],
    local_a: [f64; 3],
    local_b: [f64; 3],
    local_c: [f64; 3],
    normal: [f64; 3],
    motion: [f64; 3],
    previous_center: Option<[f64; 3]>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RuntimeObstaclePlan {
    bindings: Vec<RuntimeObstacleBinding>,
    has_prs: bool,
    collision_triangle_count: usize,
    marker_profile: BTreeSet<&'static str>,
    vel_factor: ResourceFloat,
    #[serde(skip_serializing_if = "Option::is_none")]
    press_mode: Option<ObstaclePress>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub(super) enum RuntimeObstacleAdmission {
    Admit(RuntimeObstaclePlan),
    Block { reason: String },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ObstaclePlan {
    bindings: Vec<ObstacleBinding>,
    pub(super) has_prs: bool,
    pub(super) collision_triangle_count: usize,
    pub(super) marker_profile: BTreeSet<&'static str>,
    vel_factor: ResourceFloat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) press_mode: Option<ObstaclePress>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub(super) enum ObstacleAdmission {
    Admit(ObstaclePlan),
    Block { reason: String },
}

const OBSTACLE_MARKERS: [&str; 5] = ["effect", "gravity", "inv", "ob", "scale"];

enum PrsSlot {
    Unsupported,
    Tracks(ObstaclePrs),
}

enum ObstacleIndices<'a> {
    Projected(Vec<f64>),
    Native(&'a [u16]),
}

impl ObstacleIndices<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Projected(indices) => indices.len(),
            Self::Native(indices) => indices.len(),
        }
    }

    fn triangle(&self, index: usize) -> [f64; 3] {
        match self {
            Self::Projected(indices) => [indices[index], indices[index + 1], indices[index + 2]],
            Self::Native(indices) => {
                [indices[index], indices[index + 1], indices[index + 2]].map(f64::from)
            }
        }
    }
}

enum ObstacleGeometry<'a> {
    MissingPositions,
    Indexed {
        positions: usize,
        native_positions: Option<&'a [Position]>,
        indices: ObstacleIndices<'a>,
        strip: bool,
    },
}

struct ObstacleNode<'a> {
    object_id: Option<u16>,
    label: &'a str,
    prs: Option<PrsSlot>,
    markers: [bool; 5],
    press: Option<ObstaclePress>,
    cull: Option<f64>,
    geometry: Option<ObstacleGeometry<'a>>,
    children: Vec<ObstacleNode<'a>>,
}

impl<'a> ObstacleNode<'a> {
    fn read(wire: &'a Value, include_geometry: bool) -> Self {
        let slot = &wire["slotOccurrences"][1];
        let prs = (!slot.is_null()).then(|| {
            if slot["value"]["kind"] == "prs" {
                PrsSlot::Tracks(ObstaclePrs::read(&slot["value"]))
            } else {
                PrsSlot::Unsupported
            }
        });
        let property = &wire["additionalProperty"];
        let markers = OBSTACLE_MARKERS.map(|name| child(property, name).is_some());
        let press = if child(property, "press").is_some() {
            Some(ObstaclePress::Directional)
        } else if child(property, "press100").is_some() {
            Some(ObstaclePress::HardStop)
        } else {
            None
        };
        let backface = &wire["slotOccurrences"][4]["value"];
        let cull = (backface["kind"] == "backface" && !backface["cull"].is_null())
            .then(|| n(&backface["cull"]));
        let class = text(&wire["className"]);
        let geometry =
            (include_geometry && ["ReTriList", "ReTriStrip"].contains(&class)).then(|| {
                let data = &wire["vertexData"];
                let Some(positions) = data["positions"].as_array() else {
                    return ObstacleGeometry::MissingPositions;
                };
                ObstacleGeometry::Indexed {
                    positions: positions.len(),
                    native_positions: None,
                    indices: ObstacleIndices::Projected(
                        arr(&data["indices"]).iter().map(n).collect(),
                    ),
                    strip: class == "ReTriStrip",
                }
            });
        let child_has_obstacle = child(property, "ob").is_some();
        Self {
            object_id: None,
            label: label(wire),
            prs,
            markers,
            press,
            cull,
            geometry,
            children: arr(&wire["children"])
                .iter()
                .map(|node| Self::read(node, child_has_obstacle))
                .collect(),
        }
    }

    fn from_node(
        graph: &'a AssetGraph,
        object_id: u16,
        node: &'a TrackNode,
        include_geometry: bool,
    ) -> Option<Self> {
        let prs = if let Some(slot) = node.core.slots[1] {
            let record = graph.track_record(slot.id)?;
            Some(match record.prs_fields() {
                Some(fields) => PrsSlot::Tracks(ObstaclePrs::from_fields(graph, fields)?),
                None => PrsSlot::Unsupported,
            })
        } else {
            None
        };
        let property = match node.core.property {
            Some(reference) => {
                let AssetField::Xml(xml) = graph.typed_field(reference.id())? else {
                    return None;
                };
                Some(&xml.source)
            }
            None => None,
        };
        let has_marker = |name| {
            property.is_some_and(|property| {
                property
                    .children
                    .iter()
                    .any(|child| super::cstr(&child.name) == name)
            })
        };
        let markers = OBSTACLE_MARKERS.map(has_marker);
        let press = if has_marker("press") {
            Some(ObstaclePress::Directional)
        } else if has_marker("press100") {
            Some(ObstaclePress::HardStop)
        } else {
            None
        };
        let cull = match node.core.slots[4] {
            Some(slot) => match graph.track_record(slot.id)?.render_property() {
                Some(TrackRenderProperty::Backface(cull)) => Some(f64::from(cull)),
                _ => None,
            },
            None => None,
        };
        let class = node.core.class();
        let geometry = if include_geometry && ["ReTriList", "ReTriStrip"].contains(&class) {
            let AssetField::Vertex(mesh) = graph.typed_field(node.vertex_field()?)? else {
                return None;
            };
            Some(match &mesh.columns.positions {
                Some(positions) => ObstacleGeometry::Indexed {
                    positions: positions.len(),
                    native_positions: Some(positions.as_slice()),
                    indices: ObstacleIndices::Native(&mesh.columns.indices),
                    strip: class == "ReTriStrip",
                },
                None => ObstacleGeometry::MissingPositions,
            })
        } else {
            None
        };
        let children = node
            .core
            .children
            .iter()
            .map(|child| {
                Self::from_node(
                    graph,
                    child.id,
                    graph.track_node(child.id)?,
                    has_marker("ob"),
                )
            })
            .collect::<Option<_>>()?;
        Some(Self {
            object_id: Some(object_id),
            label: if node.core.name.is_empty() {
                class
            } else {
                &node.core.name
            },
            prs,
            markers,
            press,
            cull,
            geometry,
            children,
        })
    }
}

#[derive(Default)]
struct ObstacleTraversal {
    bindings: Vec<ObstacleBinding>,
    runtime_bindings: Vec<RuntimeObstacleBinding>,
    issue: Option<String>,
    prs: bool,
    press: Option<ObstaclePress>,
    markers: BTreeSet<&'static str>,
    next_node: usize,
}

impl ObstacleTraversal {
    fn visit(&mut self, node: &ObstacleNode<'_>, inherited_cull: f64) -> Result<()> {
        let ordinal = self.next_node;
        self.next_node += 1;
        match &node.prs {
            Some(PrsSlot::Unsupported) => {
                self.issue
                    .get_or_insert_with(|| format!("{} has an unsupported PRS type", node.label));
            }
            Some(PrsSlot::Tracks(prs)) => {
                if let Some(reason) = prs.issue()? {
                    self.issue
                        .get_or_insert_with(|| format!("{} {}", node.label, reason));
                } else {
                    self.prs = true;
                }
            }
            None => (),
        }
        for (marker, present) in OBSTACLE_MARKERS.into_iter().zip(node.markers) {
            if present {
                self.markers.insert(marker);
            }
        }
        self.press = node.press.or(self.press);
        let cull = node.cull.unwrap_or(inherited_cull);
        match &node.geometry {
            Some(ObstacleGeometry::MissingPositions) => {
                self.issue.get_or_insert_with(|| {
                    format!("{} obstacle geometry is missing positions", node.label)
                });
            }
            Some(ObstacleGeometry::Indexed {
                positions,
                native_positions,
                indices,
                strip,
            }) => {
                let step = if *strip { 1 } else { 3 };
                for i in (0..indices.len().saturating_sub(2)).step_by(step) {
                    let mut ids = indices.triangle(i);
                    if *strip && i % 2 != 0 {
                        ids.swap(0, 1);
                    }
                    if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] {
                        continue;
                    }
                    if cull == 3. {
                        ids.swap(1, 2);
                    }
                    if ids
                        .iter()
                        .any(|i| !integer(*i, usize::MAX as f64) || *i as usize >= *positions)
                    {
                        self.issue.get_or_insert_with(|| {
                            format!("{} obstacle index out of bounds", node.label)
                        });
                        continue;
                    }
                    let tri = ids.map(|i| i as usize);
                    self.bindings.push(ObstacleBinding {
                        node: ordinal,
                        indices: tri,
                        normal: ObstacleVector::default(),
                        motion: ObstacleVector::default(),
                    });
                    if let (Some(object_id), Some(verts)) = (node.object_id, native_positions) {
                        let vertex = |idx: usize| {
                            verts[idx].map(|word| f64::from(f32::from_bits(word.0)))
                        };
                        self.runtime_bindings.push(RuntimeObstacleBinding {
                            node: ordinal,
                            node_object_id: object_id,
                            indices: tri,
                            local_a: vertex(tri[0]),
                            local_b: vertex(tri[1]),
                            local_c: vertex(tri[2]),
                            normal: [0.0, 0.0, 0.0],
                            motion: [0.0, 0.0, 0.0],
                            previous_center: None,
                        });
                    }
                }
            }
            None => (),
        }
        for child in &node.children {
            self.visit(child, cull)?;
        }
        Ok(())
    }
}

pub(super) fn obstacle(source: &Value) -> Result<ObstacleAdmission> {
    let blocked = |reason| Ok(ObstacleAdmission::Block { reason });
    if object_type(&source["property"]) != Some("obstacle") {
        return blocked("not-obstacle".into());
    }
    let root = &source["object"];
    if root["kind"] != "node" {
        return blocked("nested object is not a Relement".into());
    }
    let root = ObstacleNode::read(root, false);
    let raw = child(&source["property"], "object").and_then(|o| attr(o, "velFactor"));
    finish_obstacle(&root, raw)
}

pub(super) fn parsed_obstacle(
    graph: &AssetGraph,
    placement: &TrackPlacement,
    vel_factor: Option<&str>,
) -> Option<Result<ObstacleAdmission>> {
    let root_id = placement.object()?;
    let node = graph.track_node(root_id)?;
    let root = ObstacleNode::from_node(graph, root_id, node, false)?;
    Some(finish_obstacle(&root, vel_factor))
}

pub(super) fn parsed_obstacle_runtime(
    graph: &AssetGraph,
    placement: &TrackPlacement,
    vel_factor: Option<&str>,
) -> Option<Result<RuntimeObstacleAdmission>> {
    let root_id = placement.object()?;
    let node = graph.track_node(root_id)?;
    let root = ObstacleNode::from_node(graph, root_id, node, false)?;
    Some(finish_obstacle_runtime(&root, vel_factor))
}

fn finish_obstacle_runtime(
    root: &ObstacleNode<'_>,
    raw: Option<&str>,
) -> Result<RuntimeObstacleAdmission> {
    let blocked = |reason| Ok(RuntimeObstacleAdmission::Block { reason });
    let mut plan = ObstacleTraversal::default();
    plan.visit(root, 2.)?;
    if let Some(issue) = plan.issue {
        return blocked(issue);
    }
    let factor = if let Some(raw) = raw {
        track_summary::parse_float(raw)
    } else {
        Some(1.)
    };
    let Some(factor) = factor else {
        return blocked(format!("invalid velFactor={}", raw.unwrap_or("undefined")));
    };
    Ok(RuntimeObstacleAdmission::Admit(RuntimeObstaclePlan {
        collision_triangle_count: plan.runtime_bindings.len(),
        bindings: plan.runtime_bindings,
        has_prs: plan.prs,
        marker_profile: plan.markers,
        vel_factor: ResourceFloat((factor as f32).to_bits()),
        press_mode: plan.press,
    }))
}

fn finish_obstacle(root: &ObstacleNode<'_>, raw: Option<&str>) -> Result<ObstacleAdmission> {
    let blocked = |reason| Ok(ObstacleAdmission::Block { reason });
    let mut plan = ObstacleTraversal::default();
    plan.visit(root, 2.)?;
    if let Some(issue) = plan.issue {
        return blocked(issue);
    }
    let factor = if let Some(raw) = raw {
        track_summary::parse_float(raw)
    } else {
        Some(1.)
    };
    let Some(factor) = factor else {
        return blocked(format!("invalid velFactor={}", raw.unwrap_or("undefined")));
    };
    Ok(ObstacleAdmission::Admit(ObstaclePlan {
        collision_triangle_count: plan.bindings.len(),
        bindings: plan.bindings,
        has_prs: plan.prs,
        marker_profile: plan.markers,
        vel_factor: ResourceFloat((factor as f32).to_bits()),
        press_mode: plan.press,
    }))
}

pub(super) fn selected_indices(object_count: usize, indices: Option<&Value>) -> Result<Vec<usize>> {
    let Some(indices) = indices else {
        return Ok((0..object_count).collect());
    };
    let indices = indices
        .as_array()
        .ok_or("Native track runtime selection must be an array")?;
    let mut selected = BTreeSet::new();
    for index in indices {
        let value = n(index);
        if !value.is_finite() || value < 0. || value.fract() != 0. || value >= object_count as f64 {
            return Err("Native track runtime selection index is out of range".into());
        }
        if !selected.insert(value as usize) {
            return Err("Native track runtime selection contains a duplicate index".into());
        }
    }
    // Membership selects occurrences; caller index order never reorders source.
    Ok(selected.into_iter().collect())
}

pub(super) fn runtime_omission(mode: &str, legacy: bool) -> bool {
    if legacy {
        ["speed-individual", "time-attack"].contains(&mode)
    } else {
        shared(mode)
    }
}

pub(super) fn runtime_obstacles_allowed(mode: &str, legacy: bool) -> bool {
    if legacy {
        mode == "time-attack"
    } else {
        super::item_grid(mode) || ["time-attack", "challenger", "school-speed"].contains(&mode)
    }
}

enum RuntimeObjectKind {
    TrackObject,
    Passive,
    Cube,
    Movable,
    Other(String),
}

impl RuntimeObjectKind {
    fn read(kind: &str) -> Self {
        match kind {
            "TrackObject" => Self::TrackObject,
            "ToRoad" | "ToDummy" | "ToBlackPlane" | "ToMinimap" => Self::Passive,
            "ToItemCube" => Self::Cube,
            "ToMovableObject" => Self::Movable,
            other => Self::Other(other.into()),
        }
    }
}

pub(super) struct RuntimeIssueObject {
    kind: RuntimeObjectKind,
    name: String,
    ordinal: String,
    object_type: Option<String>,
    only_item: bool,
    obstacle: Option<Result<bool>>,
}

impl RuntimeIssueObject {
    pub(super) fn from_fields(
        kind: &str,
        name: &str,
        ordinal: String,
        object_type: Option<&str>,
        only_item: bool,
    ) -> Self {
        Self {
            kind: RuntimeObjectKind::read(kind),
            name: name.into(),
            ordinal,
            object_type: object_type.map(str::to_owned),
            only_item,
            obstacle: None,
        }
    }

    pub(super) fn with_obstacle(mut self, admission: Result<ObstacleAdmission>) -> Self {
        self.obstacle = Some(admission.map(|result| matches!(result, ObstacleAdmission::Admit(_))));
        self
    }

    pub(super) fn from_projected(object: &Value, mode: &str, legacy: bool) -> Self {
        let mut object_header = Self::from_fields(
            text(&object["kind"]),
            text(&object["name"]),
            object["instanceOrdinal"].to_string(),
            object_type(&object["property"]),
            only_item(object),
        );
        object_header.obstacle = (matches!(object_header.kind, RuntimeObjectKind::Movable)
            && object_header.object_type.as_deref() == Some("obstacle")
            && runtime_obstacles_allowed(mode, legacy)
            && !(runtime_omission(mode, legacy) && object_header.only_item))
            .then(|| obstacle(object).map(|result| matches!(result, ObstacleAdmission::Admit(_))));
        object_header
    }

    fn name_or_unnamed(&self) -> &str {
        if self.name.is_empty() {
            "<unnamed>"
        } else {
            &self.name
        }
    }
}

pub(super) fn runtime_issues(
    track: bool,
    objects: impl IntoIterator<Item = RuntimeIssueObject>,
    mode: &str,
    legacy: bool,
) -> Result<Vec<String>> {
    if !track {
        return Ok(Vec::new());
    }
    let omit = runtime_omission(mode, legacy);
    let training = !legacy && mode == "training";
    let mut issues = Vec::new();
    for object in objects {
        match &object.kind {
            RuntimeObjectKind::TrackObject => {
                if object.name != "track" {
                    issues.push(format!(
                        "TrackObject {} has no runtime consumer",
                        object.name_or_unnamed()
                    ));
                }
            }
            RuntimeObjectKind::Passive => (),
            RuntimeObjectKind::Cube if training || omit => (),
            RuntimeObjectKind::Movable if training => (),
            RuntimeObjectKind::Movable => {
                let kind = object.object_type.as_deref();
                if omit && (object.only_item || kind == Some("itemCube")) {
                    continue;
                }
                let label = if object.name.is_empty() {
                    format!("#{}", object.ordinal)
                } else {
                    object.name
                };
                match kind {
                    Some(kind @ ("obstacle" | "event")) => {
                        if !object.obstacle.transpose()?.unwrap_or(false) {
                            issues.push(format!(
                                "ToMovableObject {} object type={} has no runtime support",
                                label, kind
                            ));
                        }
                    }
                    other => {
                        let kind = other.map_or("<missing>", |kind| {
                            if kind.is_empty() {
                                "<empty>"
                            } else {
                                kind
                            }
                        });
                        issues.push(format!(
                            "ToMovableObject {} object type={} has no runtime consumer",
                            label, kind
                        ));
                    }
                }
            }
            RuntimeObjectKind::Cube | RuntimeObjectKind::Other(_) => {
                let kind = match &object.kind {
                    RuntimeObjectKind::Other(kind) => kind.as_str(),
                    _ => "ToItemCube",
                };
                issues.push(format!(
                    "{} {} has no runtime consumer",
                    kind,
                    object.name_or_unnamed()
                ));
            }
        }
    }
    Ok(issues)
}

pub(super) struct LedgerOptions<'a> {
    training_track: Option<&'a str>,
    rain_on_start: String,
    lightning_sound: bool,
    course_sound: bool,
    coins: bool,
    route: RouteOptions,
    map_items: BTreeSet<u64>,
}

impl<'a> LedgerOptions<'a> {
    pub(super) fn from_wire(wire: &'a Value, map_items: &Value) -> Self {
        let training = &wire["trainingCourse"];
        let weather = &wire["weather"];
        let rain_enabled = weather["rainEnabled"] == true;
        Self {
            training_track: (!training.is_null()).then(|| text(&training["track"])),
            rain_on_start: if rain_enabled {
                weather["rainOnStart"].to_string()
            } else {
                String::new()
            },
            lightning_sound: !weather["lightningSound"].is_null(),
            course_sound: wire["courseSound"] == true,
            coins: wire["coinItems"] == true,
            route: RouteOptions {
                training_kind: n(&training["type"]) as usize,
                fairy_warp: wire["warp"]["inType"] == "fairy",
                rain_enabled,
                snow_enabled: weather["snowEnabled"] == true,
            },
            map_items: arr(map_items).iter().filter_map(Value::as_u64).collect(),
        }
    }
}

pub(super) enum LedgerObject<'a> {
    Projected(Cow<'a, Value>),
    Parsed {
        placement: &'a TrackPlacement,
        property: ParsedProperty<'a>,
        road: Option<&'a RoadRecords>,
        graph_source: ParsedPlacementSource<'a>,
    },
}

impl LedgerObject<'_> {
    fn occurrence(&self, source: PlacementIdentity) -> OccurrenceInput<'_> {
        match self {
            Self::Projected(object) => OccurrenceInput::Projected { source, object },
            Self::Parsed {
                placement,
                property,
                graph_source,
                ..
            } => OccurrenceInput::Parsed {
                source,
                placement,
                property: *property,
                graph_source: *graph_source,
            },
        }
    }

    fn is_lensflare(&self) -> bool {
        match self {
            Self::Parsed { placement, .. } => {
                placement.kind == TrackObjectKind::Dummy && placement.name == "lensflare"
            }
            Self::Projected(object) => object["kind"] == "ToDummy" && object["name"] == "lensflare",
        }
    }

    fn road_surfaces(&self) -> impl Iterator<Item = &str> {
        let (rows, projected) = match self {
            Self::Parsed {
                road: Some(road), ..
            } => (road.records.as_slice(), &[][..]),
            Self::Projected(object) if object["kind"] == "ToRoad" => {
                (&[][..], arr(&object["records"]))
            }
            _ => (&[][..], &[][..]),
        };
        rows.iter()
            .map(|record| record.surface.as_str())
            .chain(projected.iter().map(|record| text(&record["surface"])))
    }
}

pub(super) enum LedgerOccurrences<'a> {
    Native(&'a [ObjectOccurrence]),
    Projected(&'a [Value]),
}

impl LedgerOccurrences<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Native(rows) => rows.len(),
            Self::Projected(rows) => rows.len(),
        }
    }

    fn identity(&self, index: usize) -> PlacementIdentity {
        match self {
            Self::Native(rows) => PlacementIdentity::Native(rows[index]),
            Self::Projected(rows) => PlacementIdentity::from_wire(&rows[index]),
        }
    }
}

pub(super) struct LedgerCourse<'a> {
    pub(super) is_track: bool,
    pub(super) objects: Vec<LedgerObject<'a>>,
    pub(super) occurrences: Option<LedgerOccurrences<'a>>,
}

impl<'a> LedgerCourse<'a> {
    pub(super) fn from_wire(root: &'a Value) -> Self {
        Self {
            is_track: root["kind"] == "track",
            objects: arr(&root["trackObjects"])
                .iter()
                .map(|object| LedgerObject::Projected(Cow::Borrowed(object)))
                .collect(),
            occurrences: root["trackObjectOccurrences"]
                .as_array()
                .map(|rows| LedgerOccurrences::Projected(rows)),
        }
    }
}

pub(super) fn ledger(
    course: LedgerCourse<'_>,
    source: &Value,
    mode: &str,
    options: LedgerOptions<'_>,
    scene: track_summary::AdmissionScene<'_>,
) -> Result<Value> {
    if !course.is_track {
        return Err("standalone track resource has no TrackObject runtime occurrence".into());
    }
    let provenance = Provenance::from_wire(source);
    let source = &provenance;
    if mode == "training"
        && options.training_track.is_none_or(|track| {
            source.logical_path.to_lowercase() != format!("track_/{track}/track.1s").to_lowercase()
        })
    {
        return Err("training course does not match the track identity".into());
    }
    let occurrences = course
        .occurrences
        .filter(|occurrences| occurrences.len() == course.objects.len())
        .ok_or("TrackContainer is missing complete Object47 occurrence provenance")?;
    let lens = course
        .objects
        .iter()
        .filter(|object| object.is_lensflare())
        .count();
    let mut records = Vec::new();
    if (shared(mode) || mode == "speed-team" || mode == "training") && options.route.rain_enabled {
        let base = weather_base(
            -1,
            "rain effect",
            "rainEffect",
            format!("onStart={}", options.rain_on_start),
            mode,
            source,
        );
        records.push(record(
            base,
            Rule {
                producer: "track.bml rainEffect enable/onStart",
                consumer: ("rain effect toggle and norain surface").into(),
                owner: "stage rain effect",
                lifecycle: "screen quad update/render and route toggle",
                order: "after stage weather construction, before route listeners",
                decision: if options.lightning_sound {
                    Decision::Block
                } else {
                    Decision::Admit
                },
                reason: if options.lightning_sound {
                    "weather-rain-audio-unclosed"
                } else {
                    "weather-rain-admitted"
                },
            },
        ));
    }
    if (shared(mode) || mode == "speed-team" || mode == "training") && options.route.snow_enabled {
        records.push(record(
            weather_base(
                -2,
                "snow effect",
                "snow",
                "seasonal xmas variant".into(),
                mode,
                source,
            ),
            Rule {
                producer: "seasonal xmas resource suffix",
                consumer: ("snow effect toggle and nosnow surface").into(),
                owner: "stage snow effect",
                lifecycle: "textured screen quad update/render and route toggle",
                order: "after stage snow construction, before route listeners",
                decision: Decision::Admit,
                reason: "weather-snow-admitted",
            },
        ));
    }
    for (i, object) in course.objects.iter().enumerate() {
        let occurrence = object.occurrence(occurrences.identity(i));
        records.push(admit_object(
            &occurrence,
            i,
            mode,
            source,
            lens,
            options.course_sound,
            options.coins,
            options.map_items.contains(&(i as u64)),
            true,
        )?);
        for (j, surface) in object.road_surfaces().enumerate() {
            records.push(route_record(
                &occurrence,
                i,
                j,
                surface,
                mode,
                source,
                &options.route,
                lens,
            ));
        }
    }
    for (i, road) in track_summary::road_admissions(scene)?
        .into_iter()
        .enumerate()
    {
        let movable = road.binding.movable;
        let failed = road.binding.issue.is_some();
        let mut detail = format!("Typed27:{}", road.property_id);
        if let Some(issue) = road.binding.issue.as_deref() {
            detail.push(';');
            detail.push_str(issue);
        }
        let base = AdmissionBase {
            occurrence: Occurrence {
                kind: OccurrenceKind::RoadDescriptor,
                index: i.into(),
                encoding: Some(road.encoding),
                object_id: Some(road.object_id),
                class_name: road.class_name,
                name: road.name,
                detail: Some(detail),
            },
            mode,
            source,
        };
        records.push(record(
            base,
            Rule {
                producer: "TRACKDATA#TRK-ROAD TexProperty/BinaryXML direct road",
                consumer: (if failed {
                    "not implemented"
                } else if movable {
                    "DRIVING#DRV-MOVING tracked road update and query"
                } else {
                    "DRIVING#DRV-ROAD track collision and road consumers"
                })
                .into(),
                owner: "track descriptor and triangle registration",
                lifecycle: if failed {
                    "blocked"
                } else {
                    "setup registration, track destruction"
                },
                order: if failed {
                    "not implemented"
                } else if movable {
                    "track queries the previous scene traversal before vehicle updates"
                } else {
                    "track query before vehicle collision response"
                },
                decision: if failed {
                    Decision::Block
                } else {
                    Decision::Admit
                },
                reason: if failed {
                    "road-descriptor-unclosed"
                } else {
                    "road-descriptor-admitted"
                },
            },
        ));
    }
    Ok(json!({"mode":mode,"source":source,"records":records}))
}

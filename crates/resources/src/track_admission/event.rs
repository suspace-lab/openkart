use super::{arr, child, cstr, integer, label, n, object_type, text};
use crate::{
    mesh_fields::{Position, VertexColumns},
    object_parser::{
        nodes::TrackNode, placement::TrackPlacement, track_auxiliary::TrackRenderProperty,
    },
    parse_decimal_number, AssetField, AssetGraph, BinaryXml,
};
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

fn property_valid(v: &Value) -> bool {
    v["name"].is_string()
        && v["text"].is_string()
        && v["attributes"].is_array()
        && arr(&v["attributes"])
            .iter()
            .all(|a| a["name"].is_string() && a["value"].is_string())
        && v["children"].is_array()
        && arr(&v["children"]).iter().all(property_valid)
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventMarker<'a> {
    name: &'a str,
    attributes: BTreeMap<&'a str, &'a str>,
    attribute_keys: Vec<&'a str>,
}

impl<'a> EventMarker<'a> {
    fn read(name: &'a str, attrs: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let mut attributes = BTreeMap::new();
        let mut attribute_keys = Vec::new();
        for (name, value) in attrs {
            let key = cstr(name);
            if attributes.insert(key, cstr(value)).is_none() {
                attribute_keys.push(key);
            }
        }
        Self {
            name: cstr(name),
            attributes,
            attribute_keys,
        }
    }

    fn string(&self, key: &str) -> Option<&'a str> {
        self.attributes.get(key).copied().filter(|s| !s.is_empty())
    }

    fn number(&self, key: &str) -> Option<f64> {
        parse_decimal_number(self.string(key)?).filter(|v| v.is_finite())
    }

    fn integer(&self, key: &str) -> Option<f64> {
        let raw = self.string(key)?;
        let digits = raw.strip_prefix('-').unwrap_or(raw);
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        self.number(key)
            .filter(|v| v.fract() == 0. && v.abs() <= 9007199254740991.)
    }
}

enum EventPositions<'a> {
    Native(&'a [Position]),
    Projected(Vec<[f64; 3]>),
}

struct EventMesh<'a> {
    positions: EventPositions<'a>,
    indices: Cow<'a, [u16]>,
}

impl<'a> EventMesh<'a> {
    fn read(value: &Value) -> Option<Self> {
        let positions = value["positions"].as_array()?;
        if n(&value["vertexCount"]) != positions.len() as f64 {
            return None;
        }
        let positions = positions
            .iter()
            .map(|point| {
                let words = point.as_array()?;
                let [x, y, z] = words.as_slice() else {
                    return None;
                };
                let position = [n(x), n(y), n(z)];
                position
                    .iter()
                    .all(|word| word.is_finite())
                    .then_some(position)
            })
            .collect::<Option<_>>()?;
        let indices = value["indices"]
            .as_array()?
            .iter()
            .map(|index| {
                let value = n(index);
                integer(value, 65535.).then_some(value as u16)
            })
            .collect::<Option<_>>()?;
        Some(Self {
            positions: EventPositions::Projected(positions),
            indices: Cow::Owned(indices),
        })
    }

    fn from_columns(columns: &'a VertexColumns) -> Option<Self> {
        let positions = columns.positions.as_deref()?;
        if positions.len() != columns.vertex_count
            || positions
                .iter()
                .flatten()
                .any(|word| !f32::from_bits(word.0).is_finite())
        {
            return None;
        }
        Some(Self {
            positions: EventPositions::Native(positions),
            indices: Cow::Borrowed(&columns.indices),
        })
    }

    fn position(&self, index: usize) -> Option<[f64; 3]> {
        match &self.positions {
            EventPositions::Native(positions) => Some(
                positions
                    .get(index)?
                    .map(|word| f64::from(f32::from_bits(word.0))),
            ),
            EventPositions::Projected(positions) => positions.get(index).copied(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventTriangle<'a> {
    node_preorder_path: Vec<usize>,
    mesh_class: &'a str,
    source_ordinal: usize,
    indices: [usize; 3],
    cull: f64,
    inherited_inv: bool,
    local_vertex_bits: [[HexWord; 3]; 3],
}

struct HexWord(u32);

impl Serialize for HexWord {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{:08x}", self.0))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventEffect<'a> {
    model: &'a str,
    sound_name: &'a str,
    sound_type: f64,
    tick_ms: f64,
    distance: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EventSound<'a> {
    filename: &'a str,
    max_volume: f64,
    max_radius: f64,
    min_volume: f64,
    min_radius: f64,
    panning: bool,
    spacing: f64,
    #[serde(rename = "timeLineOffset")]
    timeline_offset: f64,
    #[serde(rename = "timeLine")]
    timeline: Vec<f64>,
}

impl EventSound<'_> {
    fn runtime_issue(&self) -> Option<&'static str> {
        if self.panning {
            Some("panning owner is not supported")
        } else if self.spacing != 0. {
            Some("spacing scheduler is not supported")
        } else if !self.timeline.is_empty() {
            Some("timeline scheduler is not supported")
        } else if self.timeline_offset.trunc().rem_euclid(4294967296.) != 4294967295. {
            Some("timeline offset scheduler is not supported")
        } else {
            None
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EventPlan<'a> {
    raw_markers: Vec<EventMarker<'a>>,
    prs_nodes: usize,
    triangle_count: usize,
    source_triangle_count: usize,
    selected_triangle_count: usize,
    skipped_triangle_count: usize,
    degenerate_triangle_count: usize,
    triangle_bindings: Vec<EventTriangle<'a>>,
    armed_initial: u8,
    rearm_anchor_initial: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    effect: Option<EventEffect<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scale_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gravity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sound: Option<EventSound<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub(super) enum EventAdmission<'a> {
    Block { reason: String },
    Parsed(Box<EventPlan<'a>>),
}

impl<'a> EventAdmission<'a> {
    fn block(reason: impl Into<String>) -> Self {
        Self::Block {
            reason: reason.into(),
        }
    }

    pub(super) fn ledger_detail(&self, shared: bool) -> (bool, String) {
        let event = match self {
            Self::Parsed(event) => event,
            Self::Block { reason } => return (false, format!("event;projection-block={reason}")),
        };
        let issue = event.sound.as_ref().and_then(EventSound::runtime_issue);
        let decimal = |value: Option<f64>| {
            value.map_or_else(
                || "none".into(),
                |value| ryu_js::Buffer::new().format(value).to_owned(),
            )
        };
        let detail = format!(
            concat!(
                "event;prs={};triangles={};source={};selected={};skipped={};degenerate={};",
                "effect={};scale={};gravity={};sound={};rearm=countdown-normalized;geometry=live;",
                "pair=capacity8;collision=wired;scaleConsumer=wired;gravityConsumer=wired;",
                "dispatch=excluded-network-only;effectOwner=wired;standaloneSound={}"
            ),
            event.prs_nodes,
            event.triangle_count,
            event.source_triangle_count,
            event.selected_triangle_count,
            event.skipped_triangle_count,
            event.degenerate_triangle_count,
            event.effect.is_some(),
            decimal(event.scale_percent),
            decimal(event.gravity),
            event.sound.is_some(),
            issue.unwrap_or("wired"),
        );
        (shared && issue.is_none(), detail)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EventModelPoint {
    pub(super) node_object_id: u16,
    pub(super) position: [f64; 3],
}

#[derive(Clone, Copy)]
enum EventNode<'a> {
    Projected(&'a Value),
    Native {
        graph: &'a AssetGraph,
        object_id: u16,
        node: &'a TrackNode,
    },
}

enum EventProperty<'a> {
    Projected(&'a Value),
    Native(Option<&'a BinaryXml>),
}

impl<'a> EventNode<'a> {
    fn object_id(self) -> Option<u16> {
        match self {
            Self::Projected(_) => None,
            Self::Native { object_id, .. } => Some(object_id),
        }
    }

    fn label(self) -> &'a str {
        match self {
            Self::Projected(node) => label(node),
            Self::Native { node, .. } if node.core.name.is_empty() => node.core.class(),
            Self::Native { node, .. } => &node.core.name,
        }
    }

    fn class(self) -> &'a str {
        match self {
            Self::Projected(node) => text(&node["className"]),
            Self::Native { node, .. } => node.core.class(),
        }
    }

    fn has_prs(self) -> bool {
        match self {
            Self::Projected(node) => !node["slotOccurrences"][1].is_null(),
            Self::Native { node, .. } => node.core.slots[1].is_some(),
        }
    }

    fn cull(self) -> Option<std::result::Result<f64, &'static str>> {
        Some(match self {
            Self::Projected(node) => {
                let occurrence = &node["slotOccurrences"][4];
                if occurrence.is_null() {
                    if node["slots"][4].is_null() {
                        Ok(2.)
                    } else {
                        Err("BackFace property missing occurrence")
                    }
                } else {
                    let value = &occurrence["value"];
                    let cull = n(&value["cull"]);
                    if value["kind"] != "backface" || !integer(cull, 4294967295.) {
                        Err("BackFace property malformed")
                    } else {
                        Ok(cull)
                    }
                }
            }
            Self::Native { graph, node, .. } => match node.core.slots[4] {
                None => Ok(2.),
                Some(slot) => match graph.track_record(slot.id)?.render_property() {
                    Some(TrackRenderProperty::Backface(cull)) => Ok(f64::from(cull)),
                    _ => Err("BackFace property malformed"),
                },
            },
        })
    }

    fn mesh(self) -> Option<Option<EventMesh<'a>>> {
        match self {
            Self::Projected(node) => Some(EventMesh::read(&node["vertexData"])),
            Self::Native { graph, node, .. } => {
                let AssetField::Vertex(mesh) = graph.typed_field(node.vertex_field()?)? else {
                    return None;
                };
                Some(EventMesh::from_columns(&mesh.columns))
            }
        }
    }

    fn property(self) -> Option<EventProperty<'a>> {
        match self {
            Self::Projected(node) => Some(EventProperty::Projected(&node["additionalProperty"])),
            Self::Native { graph, node, .. } => {
                let Some(reference) = node.core.property else {
                    return Some(EventProperty::Native(None));
                };
                let AssetField::Xml(xml) = graph.typed_field(reference.id())? else {
                    return None;
                };
                Some(EventProperty::Native(Some(&xml.source)))
            }
        }
    }
}

impl<'a> EventProperty<'a> {
    fn markers(self, markers: &mut Vec<EventMarker<'a>>) -> Option<(bool, bool)> {
        match self {
            Self::Projected(property) => {
                let present = !property.is_null();
                if present && !property_valid(property) {
                    return None;
                }
                markers.extend(arr(&property["children"]).iter().map(|node| {
                    EventMarker::read(
                        text(&node["name"]),
                        arr(&node["attributes"])
                            .iter()
                            .map(|attr| (text(&attr["name"]), text(&attr["value"]))),
                    )
                }));
                Some((present, child(property, "inv").is_some()))
            }
            Self::Native(None) => Some((false, false)),
            Self::Native(Some(property)) => {
                markers.extend(property.children.iter().map(|node| {
                    EventMarker::read(
                        &node.name,
                        node.attributes
                            .iter()
                            .map(|attr| (attr.name.as_str(), attr.value.as_str())),
                    )
                }));
                Some((
                    true,
                    property
                        .children
                        .iter()
                        .any(|node| cstr(&node.name) == "inv"),
                ))
            }
        }
    }
}

#[derive(Default)]
struct Plan<'a> {
    markers: Vec<EventMarker<'a>>,
    bindings: Vec<EventTriangle<'a>>,
    binding_object_ids: Vec<u16>,
    prs: usize,
    source: usize,
    skipped: usize,
    degenerate: usize,
    failure: Option<String>,
}

struct NodeGeometry<'a, 'p> {
    object_id: Option<u16>,
    label: &'a str,
    class: &'a str,
    path: &'p [usize],
    cull: f64,
    inherited_inv: bool,
}

impl<'a> Plan<'a> {
    fn add_mesh(&mut self, mesh: EventMesh<'a>, node: NodeGeometry<'a, '_>) -> Option<String> {
        let indices = mesh.indices.as_ref();
        if node.class == "ReTriList" && indices.len() % 3 != 0 {
            return Some(format!(
                "{} event ReTriList index count malformed",
                node.label
            ));
        }
        let strip = node.class == "ReTriStrip";
        let count = if strip {
            indices.len().saturating_sub(2)
        } else {
            indices.len() / 3
        };
        self.source += count;
        for i in 0..count {
            let mut ids = if strip {
                [
                    usize::from(indices[i + i % 2]),
                    usize::from(indices[i + 1 - i % 2]),
                    usize::from(indices[i + 2]),
                ]
            } else {
                [
                    usize::from(indices[i * 3]),
                    usize::from(indices[i * 3 + 1]),
                    usize::from(indices[i * 3 + 2]),
                ]
            };
            if node.cull == 3. {
                ids.swap(1, 2)
            }
            let duplicate = ids[0] == ids[1] || ids[0] == ids[2] || ids[1] == ids[2];
            if strip && duplicate {
                self.skipped += 1;
                continue;
            }
            let [Some(a), Some(b), Some(c)] = ids.map(|id| mesh.position(id)) else {
                return Some(format!("{} event index out of range", node.label));
            };
            let u: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f64; 3] = std::array::from_fn(|i| c[i] - a[i]);
            if duplicate
                || [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ]
                .iter()
                .all(|v| *v == 0.)
            {
                self.degenerate += 1
            }
            let bits = |point: [f64; 3]| point.map(|word| HexWord((word as f32).to_bits()));
            self.bindings.push(EventTriangle {
                node_preorder_path: node.path.to_vec(),
                mesh_class: node.class,
                source_ordinal: i,
                indices: ids,
                cull: node.cull,
                inherited_inv: node.inherited_inv,
                local_vertex_bits: [bits(a), bits(b), bits(c)],
            });
            if let Some(object_id) = node.object_id {
                self.binding_object_ids.push(object_id);
            }
        }
        None
    }
}

fn visit<'a>(
    node: EventNode<'a>,
    parent_property: bool,
    inherited_inv: bool,
    path: &mut Vec<usize>,
    plan: &mut Plan<'a>,
) -> Option<()> {
    if node.has_prs() {
        plan.prs += 1;
    }
    let cull = match node.cull()? {
        Ok(value) => value,
        Err(reason) => {
            plan.failure = Some(format!("{} {reason}", node.label()));
            return Some(());
        }
    };
    let class = node.class();
    if parent_property && ["ReTriList", "ReTriStrip"].contains(&class) {
        let Some(mesh) = node.mesh()? else {
            plan.failure = Some(format!(
                "{} event geometry malformed vertex/index data",
                node.label()
            ));
            return Some(());
        };
        if let Some(failure) = plan.add_mesh(
            mesh,
            NodeGeometry {
                object_id: node.object_id(),
                label: node.label(),
                class,
                path,
                cull,
                inherited_inv,
            },
        ) {
            plan.failure = Some(failure);
            return Some(());
        }
    }
    let Some((present, inv)) = node.property()?.markers(&mut plan.markers) else {
        plan.failure = Some(format!(
            "{} event additional property malformed",
            node.label()
        ));
        return Some(());
    };

    let mut visit_child = |index, child| {
        path.push(index);
        let result = visit(child, present, inv, path, plan);
        path.pop();
        result.map(|()| plan.failure.is_none())
    };
    match node {
        EventNode::Projected(node) => {
            for (index, child) in arr(&node["children"]).iter().enumerate() {
                if !visit_child(index, EventNode::Projected(child))? {
                    break;
                }
            }
        }
        EventNode::Native { graph, node, .. } => {
            for (index, reference) in node.core.children.iter().enumerate() {
                let child = graph.track_node(reference.id)?;
                if !visit_child(
                    index,
                    EventNode::Native {
                        graph,
                        object_id: reference.id,
                        node: child,
                    },
                )? {
                    break;
                }
            }
        }
    }
    Some(())
}

fn collect_event_model_points(
    graph: &AssetGraph,
    object_id: u16,
    points: &mut Vec<EventModelPoint>,
) -> Option<()> {
    let node = graph.track_node(object_id)?;
    if let Some(field_id) = node.geometry_field() {
        match graph.typed_field(field_id) {
            Some(AssetField::Vertex(mesh)) => {
                if let Some(positions) = &mesh.columns.positions {
                    for pos in positions {
                        points.push(EventModelPoint {
                            node_object_id: object_id,
                            position: pos.map(|word| f64::from(f32::from_bits(word.0))),
                        });
                    }
                }
            }
            Some(AssetField::Rigid(mesh)) => {
                for pos in &mesh.positions {
                    points.push(EventModelPoint {
                        node_object_id: object_id,
                        position: pos.map(|word| f64::from(f32::from_bits(word.0))),
                    });
                }
            }
            _ => {}
        }
    }
    for child in &node.core.children {
        collect_event_model_points(graph, child.id, points)?;
    }
    Some(())
}

pub(super) fn parsed_event<'a>(
    graph: &'a AssetGraph,
    placement: &TrackPlacement,
) -> Option<EventAdmission<'a>> {
    let root = placement.object()?;
    let node = graph.track_node(root)?;
    let mut plan = Plan::default();
    visit(
        EventNode::Native {
            graph,
            object_id: root,
            node,
        },
        false,
        false,
        &mut vec![0],
        &mut plan,
    )?;
    Some(finish(plan))
}

pub(super) fn parsed_event_runtime<'a>(
    graph: &'a AssetGraph,
    placement: &TrackPlacement,
) -> Option<(EventAdmission<'a>, Vec<u16>, Vec<EventModelPoint>)> {
    let root = placement.object()?;
    let node = graph.track_node(root)?;
    let mut plan = Plan::default();
    visit(
        EventNode::Native {
            graph,
            object_id: root,
            node,
        },
        false,
        false,
        &mut vec![0],
        &mut plan,
    )?;
    let binding_object_ids = std::mem::take(&mut plan.binding_object_ids);
    let mut model_points = Vec::new();
    collect_event_model_points(graph, root, &mut model_points)?;
    Some((finish(plan), binding_object_ids, model_points))
}

pub(super) fn event(source: &Value) -> EventAdmission<'_> {
    if object_type(&source["property"]) != Some("event") {
        return EventAdmission::block("not-event");
    }
    let root = &source["object"];
    if root["kind"] != "node" {
        return EventAdmission::block("event nested object is not a Relement");
    }
    let mut plan = Plan::default();
    let _ = visit(
        EventNode::Projected(root),
        false,
        false,
        &mut vec![0],
        &mut plan,
    );
    finish(plan)
}

fn finish(mut p: Plan<'_>) -> EventAdmission<'_> {
    let last = |name: &str| p.markers.iter().rev().find(|marker| marker.name == name);
    let mut effect = None;
    if let Some(marker) = last("effect") {
        if let (Some(model), Some(sound), Some(kind), Some(tick), Some(distance)) = (
            marker.string("model"),
            marker.string("soundName"),
            marker.integer("soundType"),
            marker.integer("tick"),
            marker.number("distance"),
        ) {
            effect = Some(EventEffect {
                model,
                sound_name: sound,
                sound_type: kind,
                tick_ms: tick,
                distance,
            });
        } else {
            p.failure
                .get_or_insert("effect marker field is invalid".into());
        }
    }
    let scale = last("scale").and_then(|m| m.number("value"));
    if last("scale").is_some() && scale.is_none() {
        p.failure
            .get_or_insert("scale marker value is invalid".into());
    }
    let gravity = last("gravity").and_then(|m| m.number("value"));
    if last("gravity").is_some() && gravity.is_none() {
        p.failure
            .get_or_insert("gravity marker value is invalid".into());
    }
    let sound = last("sound").and_then(|marker| {
        let sound = parse_sound(marker, false);
        if sound.is_none() {
            p.failure
                .get_or_insert("sound marker field is invalid".into());
        }
        sound
    });
    if let Some(failure) = p.failure {
        return EventAdmission::block(failure);
    }
    let count = p.bindings.len();
    EventAdmission::Parsed(Box::new(EventPlan {
        raw_markers: p.markers,
        prs_nodes: p.prs,
        triangle_count: count,
        source_triangle_count: p.source,
        selected_triangle_count: count,
        skipped_triangle_count: p.skipped,
        degenerate_triangle_count: p.degenerate,
        triangle_bindings: p.bindings,
        armed_initial: 1,
        rearm_anchor_initial: "uninitialized-target-heap",
        effect,
        scale_percent: scale,
        gravity,
        sound,
    }))
}

pub(super) fn placement_sound(node: &BinaryXml) -> Result<EventSound<'_>, &'static str> {
    let marker = EventMarker::read(
        &node.name,
        node.attributes
            .iter()
            .map(|a| (a.name.as_str(), a.value.as_str())),
    );
    let sound = parse_sound(&marker, true).ok_or("invalid sound attributes")?;
    // The spatial scheduler checks single-precision range for the entire bank.
    // Reject invalid values here while each placement is still independent.
    let finite = |value: f64| (value as f32).is_finite();
    if ![
        sound.min_radius,
        sound.max_radius,
        sound.min_volume,
        sound.max_volume,
    ]
    .into_iter()
    .all(finite)
    {
        return Err("invalid radius or volume");
    }
    if sound.timeline_offset != -1. {
        return Err("unsupported timeLineOffset");
    }
    if !finite(sound.spacing) || sound.spacing < 0. {
        return Err("invalid spacing");
    }
    if sound.timeline.iter().any(|&t| !finite(t) || t < 0.)
        || sound.timeline.windows(2).any(|pair| pair[0] > pair[1])
    {
        return Err("invalid timeLine");
    }
    Ok(sound)
}

fn parse_sound<'a>(marker: &EventMarker<'a>, placement: bool) -> Option<EventSound<'a>> {
    let number_default = |key: &str, fallback: f64| {
        if !marker.attributes.contains_key(key) {
            Some(fallback)
        } else {
            marker.number(key)
        }
    };
    let integer_default = |key: &str, fallback: f64| {
        if !marker.attributes.contains_key(key) {
            Some(fallback)
        } else {
            marker.integer(key)
        }
    };
    let panning = match marker.attributes.get("panning").copied() {
        None | Some("true") => true,
        Some("false") => false,
        _ => return None,
    };
    // Placement times can be fractional milliseconds. Nested event markers
    // retain their integer contract.
    let time = |key| {
        if placement {
            marker.number(key)
        } else {
            marker.integer(key)
        }
    };
    // Time marks use XML insertion order, including the unnumbered form.
    let mut timeline = Vec::new();
    for &key in &marker.attribute_keys {
        if key != "timeLineOffset" && key.starts_with("timeLine") {
            timeline.push(time(key)?);
        }
    }
    Some(EventSound {
        filename: marker.string("filename")?,
        max_volume: number_default("maxVolume", 1.)?,
        max_radius: number_default("maxRadius", 0.)?,
        min_volume: number_default("minVolume", 0.)?,
        min_radius: number_default("minRadius", 1.)?,
        panning,
        spacing: if marker.attributes.contains_key("spacing") {
            time("spacing")?
        } else {
            0.
        },
        timeline_offset: integer_default("timeLineOffset", -1.)?,
        timeline,
    })
}

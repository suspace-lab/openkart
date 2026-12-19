use super::{add, cross, f, normalize, scale, source::Source, sub, TrackPoint, V};
use crate::{
    asset_graph::ObjectRef,
    is_unicode_space,
    mesh_fields::{FieldOccurrence, ObjectOccurrence, OccurrenceEncoding},
    object_parser::{nodes::TrackNode, track_auxiliary::TrackRenderProperty},
    occurrence_value::OccurrenceValue,
    AssetField, AssetGraph, BinaryXml, ResourceFloat, Result, VertexColumns,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn dot(a: f64, x: f64, b: f64, y: f64, c: f64, z: f64) -> f64 {
    f(f(f(a * x) + f(b * y)) + f(c * z))
}
fn read_local(node: Source<'_>) -> [f64; 12] {
    let t = node.field("transform");
    let s = node.field("scale").vector();
    let p = node.field("position").vector();
    std::array::from_fn(|i| {
        let row = i / 4;
        let col = i % 4;
        if col == 3 {
            f(p[row])
        } else {
            f(t.index(row).index(col).number() * s[col])
        }
    })
}
fn parsed_local(node: &TrackNode) -> [f64; 12] {
    let basis = node.core.basis;
    let scale = node.core.scale;
    let position = node.core.position;
    std::array::from_fn(|i| {
        let row = i / 4;
        let col = i % 4;
        if col == 3 {
            f(vertex_value(position[row]))
        } else {
            f(vertex_value(basis[row][col]) * vertex_value(scale[col]))
        }
    })
}

fn multiply(a: [f64; 12], b: [f64; 12]) -> [f64; 12] {
    std::array::from_fn(|i| {
        let row = i / 4 * 4;
        let col = i % 4;
        if col == 3 {
            f(dot(a[row], b[3], a[row + 1], b[7], a[row + 2], b[11]) + a[row + 3])
        } else {
            dot(
                a[row],
                b[col],
                a[row + 1],
                b[4 + col],
                a[row + 2],
                b[8 + col],
            )
        }
    })
}
fn transform(p: V, m: [f64; 12]) -> V {
    std::array::from_fn(|i| {
        let r = i * 4;
        f(dot(m[r], p[0], m[r + 1], p[1], m[r + 2], p[2]) + m[r + 3])
    })
}

pub fn parse_float(s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    let s = s.trim_start_matches(is_unicode_space);
    if s.is_empty() {
        return None;
    }
    let mut end = 0;
    for (i, c) in s.char_indices() {
        if c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E') {
            end = i + c.len_utf8()
        } else {
            break;
        }
    }
    while end > 0 {
        if let Ok(n) = s[..end].parse::<f64>() {
            return n.is_finite().then_some(n);
        }
        end -= 1;
        while !s.is_char_boundary(end) {
            end -= 1
        }
    }
    None
}

struct RoadAttribute<'a> {
    name: &'a str,
    value: &'a str,
}

struct RoadProperty<'a> {
    empty_text: bool,
    has_children: bool,
    attributes: Vec<RoadAttribute<'a>>,
}

impl<'a> RoadProperty<'a> {
    fn from_source(road: Source<'a>) -> Self {
        Self {
            empty_text: road.field("text").string() == Some(""),
            has_children: road.field("children").array().len() != 0,
            attributes: road
                .field("attributes")
                .array()
                .map(|attribute| RoadAttribute {
                    name: attribute.field("name").text(),
                    value: attribute.field("value").text(),
                })
                .collect(),
        }
    }

    fn from_binary(road: &'a BinaryXml) -> Self {
        Self {
            empty_text: road.text.is_empty(),
            has_children: !road.children.is_empty(),
            attributes: road
                .attributes
                .iter()
                .map(|attribute| RoadAttribute {
                    name: &attribute.name,
                    value: &attribute.value,
                })
                .collect(),
        }
    }

    fn surface(&self) -> &str {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == "surface")
            .map_or("", |attribute| attribute.value)
    }

    fn movable(&self) -> bool {
        self.attributes
            .iter()
            .any(|attribute| attribute.name == "movable" && attribute.value == "true")
    }
}

pub(crate) struct RoadLineageNode<'a> {
    pub(crate) class_name: &'a str,
    pub(crate) prs: bool,
    pub(crate) visibility: bool,
    pub(crate) path: bool,
}

pub(crate) struct RoadBinding {
    pub(crate) movable: bool,
    pub(crate) issue: Option<String>,
}

pub(crate) fn road_binding<'a>(
    road: &Value,
    force_movable: bool,
    lineage: impl IntoIterator<Item = RoadLineageNode<'a>>,
) -> RoadBinding {
    bind_road(
        &RoadProperty::from_source(Source::plain(road)),
        force_movable,
        lineage,
    )
}

fn bind_road<'a>(
    road: &RoadProperty<'_>,
    force_movable: bool,
    lineage: impl IntoIterator<Item = RoadLineageNode<'a>>,
) -> RoadBinding {
    let movable = road.movable();
    let allow_movable = force_movable || movable;
    let issue = road_issue(road, allow_movable).or_else(|| {
        if force_movable && !movable {
            return Some("road descriptor is not movable=true".into());
        }
        if movable {
            for node in lineage {
                if node.prs {
                    break;
                }
                if node.visibility || node.path {
                    return Some(
                        "movable=true lineage contains an unsupported visibility/path controller"
                            .into(),
                    );
                }
                if !["Relement", "ReTriList", "ReTriStrip"].contains(&node.class_name) {
                    return Some(format!(
                        "movable=true lineage node class {} has an unsupported matrix callback",
                        node.class_name
                    ));
                }
            }
        }
        None
    });
    RoadBinding { movable, issue }
}

pub(super) fn descriptor_issue(road: &Value, allow_movable: bool) -> Option<String> {
    road_issue(
        &RoadProperty::from_source(Source::plain(road)),
        allow_movable,
    )
}

fn road_issue(road: &RoadProperty<'_>, allow_movable: bool) -> Option<String> {
    if !road.empty_text {
        return Some("road text is not empty".into());
    }
    if road.has_children {
        return Some("road has child nodes".into());
    }
    let mut seen = BTreeSet::new();
    for &RoadAttribute { name: n, value } in &road.attributes {
        if !seen.insert(n) {
            return Some(format!("duplicate road attribute {}", n));
        }
        if n == "surface" {
            let prefix = value.get(..2).unwrap_or(value);
            // Track-format surface identifiers; these literal tokens are required
            // to parse user-supplied track files and are intentionally preserved.
            if [
                "bcharge", "bcharget", "dirt", "pit", "retire", "slip", "리셋", "점프", "촋",
            ]
            .contains(&value)
            {
                continue;
            }
            if !["BH", "MZ", "BS", "JM", "DJ", "DF", "MR", "HW"].contains(&prefix) {
                return Some(format!("road surface={} is not supported", value));
            }
            if prefix == "DJ" {
                let tokens: Vec<_> = value[2..].split('/').collect();
                if tokens.len() < 3
                    || tokens[..3]
                        .iter()
                        .any(|s| !s.is_empty() && parse_float(s).is_none())
                {
                    return Some(format!("road surface={} has invalid DJ tokens", value));
                }
            }
            let utf16: Vec<u16> = value.encode_utf16().collect();
            if ["BH", "MZ"].contains(&prefix) && utf16.get(4) == Some(&(b'.' as u16)) {
                let indices: &[usize] = if prefix == "BH" {
                    &[3, 7, 11, 15]
                } else {
                    &[3, 7, 11]
                };
                if indices.iter().any(|&i| {
                    let token = if i >= utf16.len() {
                        String::new()
                    } else {
                        String::from_utf16_lossy(&utf16[i..(i + 3).min(utf16.len())])
                    };
                    !token.is_empty() && parse_float(&token).is_none()
                }) {
                    return Some(format!(
                        "road surface={} has invalid fixed-width float tokens",
                        value
                    ));
                }
            }
        } else if allow_movable && n == "movable" && value == "true" {
            continue;
        } else if !["alphaBias", "dust", "dustVel", "sound", "soung", "rail"].contains(&n) {
            return Some(format!("road attribute {}={} is not supported", n, value));
        }
    }
    None
}

fn auxiliary(
    surface: &str,
    mesh: &RoadMesh<'_>,
    a: V,
    b: V,
    c: V,
    indices: [usize; 3],
) -> TrackPoint {
    let fallback = TrackPoint::from_client([0., 0., 1.]);
    if surface.encode_utf16().count() <= 3
        || !(surface.starts_with("BS") || surface.starts_with("JM"))
    {
        return fallback;
    }
    let Some(ua) = mesh.uv(indices[0]) else {
        return fallback;
    };
    let Some(ub) = mesh.uv(indices[1]) else {
        return fallback;
    };
    let Some(uc) = mesh.uv(indices[2]) else {
        return fallback;
    };
    let diff = |a: [f64; 2], b: [f64; 2]| [f(a[0] - b[0]), f(a[1] - b[1])];
    let ab = diff(ub, ua);
    let ac = diff(uc, ua);
    let bc = diff(uc, ub);
    let edge_ab = sub(b, a);
    let edge_ac = sub(c, a);
    let edge_bc = sub(c, b);
    let delta = f(ac[0] - ab[0]);
    let epsilon = f(0.000009999999747378752);
    let direction = if delta <= epsilon && delta >= -epsilon {
        if bc[0] < 0. {
            scale(edge_bc, -1.)
        } else {
            edge_bc
        }
    } else {
        let weight = f(ac[0] / delta);
        let mut d = add(scale(edge_ab, weight), scale(edge_ac, f(1. - weight)));
        if f(ac[1] + f(weight * f(ab[1] - ac[1]))) < 0. {
            d = scale(d, -1.)
        }
        d
    };
    TrackPoint::from_client(scale(normalize(direction), -1.))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CollisionTriangle {
    a: TrackPoint,
    b: TrackPoint,
    c: TrackPoint,
    normal: TrackPoint,
    auxiliary_direction: TrackPoint,
    descriptor: usize,
    mesh: usize,
    local_indices: [usize; 3],
}

#[derive(Serialize)]
struct CollisionIssue {
    descriptor: usize,
    mesh: usize,
    reason: String,
}

#[derive(Serialize)]
pub(crate) struct DescriptorUse {
    pub(crate) descriptor: usize,
    pub(crate) mesh: usize,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct CollisionStats {
    road_mesh_count: usize,
    own_road_mesh_count: usize,
    expanded_triangle_count: usize,
    registered_triangle_count: usize,
    admitted_triangle_count: usize,
    deferred_triangle_count: usize,
    reversed_triangle_count: usize,
    road_mesh_names: Vec<String>,
}

enum SceneSlot<T> {
    Inherit,
    MissingOccurrence,
    WrongType,
    Present(T),
}

fn read_slot<'a, T>(
    node: Source<'a>,
    index: usize,
    kind: &str,
    decode: impl FnOnce(Source<'a>) -> T,
) -> SceneSlot<T> {
    let occurrence = node.field("slotOccurrences").index(index);
    if occurrence.is_null() {
        return if !node.has_slot(index) {
            SceneSlot::Inherit
        } else {
            SceneSlot::MissingOccurrence
        };
    }
    let value = occurrence.field("value");
    if value.field("kind").string() != Some(kind) {
        return SceneSlot::WrongType;
    }
    SceneSlot::Present(decode(value))
}

struct TextureRoad<'a> {
    property: RoadProperty<'a>,
    index: usize,
    encoding: &'static str,
}

fn read_texture_road(texture: Source<'_>) -> Option<TextureRoad<'_>> {
    let occurrence = texture.field("propertyOccurrence");
    let property = occurrence.field("value");
    if property.field("name").string() != Some("property") {
        return None;
    }
    let (index, road) = property
        .field("children")
        .array()
        .enumerate()
        .find(|(_, child)| child.field("name").string() == Some("road"))?;
    Some(TextureRoad {
        property: RoadProperty::from_source(road),
        index,
        encoding: if occurrence.field("encoding").string() == Some("reference") {
            "ref"
        } else {
            "new"
        },
    })
}

struct ParsedRoad<'a> {
    texture: ObjectOccurrence,
    property: FieldOccurrence,
    index: usize,
    road: &'a BinaryXml,
}

enum TextureRead<'a> {
    Inherit,
    WrongType,
    NoRoad,
    Parsed(ParsedRoad<'a>),
    Projected,
}

fn parsed_texture_road<'a>(graph: &'a AssetGraph, node: &TrackNode) -> TextureRead<'a> {
    let Some(slot) = node.core.slots[7] else {
        return TextureRead::Inherit;
    };
    let texture = match graph.object_ref(slot.id) {
        Some(ObjectRef::TrackRecord(record)) => match record.render_property() {
            Some(TrackRenderProperty::Texture(texture)) => texture,
            _ => return TextureRead::WrongType,
        },
        Some(ObjectRef::Projected(_)) | None => return TextureRead::Projected,
        _ => return TextureRead::WrongType,
    };
    let Some(property) = texture.property else {
        return TextureRead::NoRoad;
    };
    let Some(AssetField::Xml(xml)) = graph.typed_field(property.id()) else {
        return TextureRead::Projected;
    };
    let root = &xml.source;
    if root.name != "property" {
        return TextureRead::NoRoad;
    }
    let Some((index, road)) = root
        .children
        .iter()
        .enumerate()
        .find(|(_, child)| child.name == "road")
    else {
        return TextureRead::NoRoad;
    };
    TextureRead::Parsed(ParsedRoad {
        texture: slot,
        property,
        index,
        road,
    })
}

fn collision_texture<'a>(source: Source<'a>) -> SceneSlot<Option<TextureRoad<'a>>> {
    let reading = source
        .parsed_node()
        .map_or(TextureRead::Projected, |(graph, node)| {
            parsed_texture_road(graph, node)
        });
    match reading {
        TextureRead::Inherit => SceneSlot::Inherit,
        TextureRead::WrongType => SceneSlot::WrongType,
        TextureRead::NoRoad => SceneSlot::Present(None),
        TextureRead::Parsed(road) => SceneSlot::Present(Some(TextureRoad {
            property: RoadProperty::from_binary(road.road),
            index: road.index,
            encoding: if matches!(road.property.encoding(), OccurrenceEncoding::Reference) {
                "ref"
            } else {
                "new"
            },
        })),
        TextureRead::Projected => read_slot(source, 7, "texture", read_texture_road),
    }
}

fn parsed_backface(source: Source<'_>, graph: &AssetGraph, node: &TrackNode) -> SceneSlot<f64> {
    let Some(slot) = node.core.slots[4] else {
        return SceneSlot::Inherit;
    };
    match graph.object_ref(slot.id) {
        Some(ObjectRef::TrackRecord(record)) => match record.render_property() {
            Some(TrackRenderProperty::Backface(cull)) => SceneSlot::Present(f64::from(cull)),
            _ => SceneSlot::WrongType,
        },
        Some(ObjectRef::Projected(_)) | None => {
            read_slot(source, 4, "backface", |value| value.field("cull").number())
        }
        _ => SceneSlot::WrongType,
    }
}

struct RoadMesh<'a> {
    geometry: RoadGeometry<'a>,
    strip: bool,
}

enum RoadGeometry<'a> {
    Columns {
        positions: &'a [[ResourceFloat; 3]],
        indices: &'a [u16],
        uvs: &'a [[ResourceFloat; 2]],
    },
    Projected {
        positions: Vec<V>,
        indices: Vec<f64>,
        uvs: Vec<[f64; 2]>,
    },
}

fn vertex_value(value: ResourceFloat) -> f64 {
    f32::from_bits(value.0) as f64
}

impl<'a> RoadMesh<'a> {
    fn from_columns(columns: &'a VertexColumns, strip: bool) -> Option<Self> {
        Some(Self {
            geometry: RoadGeometry::Columns {
                positions: columns.positions.as_deref()?,
                indices: &columns.indices,
                uvs: columns.uvs(),
            },
            strip,
        })
    }

    fn from_projection(vertex: Source<'a>, strip: bool) -> Option<Self> {
        let positions = vertex.field("positions");
        if !positions.is_array() {
            return None;
        }
        Some(Self {
            geometry: RoadGeometry::Projected {
                positions: positions.array().map(Source::vector).collect(),
                indices: vertex
                    .field("indices")
                    .array()
                    .map(Source::number)
                    .collect(),
                uvs: vertex
                    .field("uvs")
                    .array()
                    .flat_map(Source::array)
                    .map(|uv| [uv.index(0).number(), uv.index(1).number()])
                    .collect(),
            },
            strip,
        })
    }

    fn world_positions(&self, world: [f64; 12]) -> Vec<V> {
        match &self.geometry {
            RoadGeometry::Columns { positions, .. } => positions
                .iter()
                .map(|point| transform(point.map(vertex_value), world))
                .collect(),
            RoadGeometry::Projected { positions, .. } => positions
                .iter()
                .map(|point| transform(*point, world))
                .collect(),
        }
    }

    fn index_count(&self) -> usize {
        match &self.geometry {
            RoadGeometry::Columns { indices, .. } => indices.len(),
            RoadGeometry::Projected { indices, .. } => indices.len(),
        }
    }

    fn indices_at(&self, offset: usize) -> [f64; 3] {
        match &self.geometry {
            RoadGeometry::Columns { indices, .. } => {
                [indices[offset], indices[offset + 1], indices[offset + 2]].map(f64::from)
            }
            RoadGeometry::Projected { indices, .. } => {
                [indices[offset], indices[offset + 1], indices[offset + 2]]
            }
        }
    }

    fn uv(&self, index: usize) -> Option<[f64; 2]> {
        match &self.geometry {
            RoadGeometry::Columns { uvs, .. } => uvs.get(index).map(|uv| uv.map(vertex_value)),
            RoadGeometry::Projected { uvs, .. } => uvs.get(index).copied(),
        }
    }
}

struct SceneNode<'a> {
    local: [f64; 12],
    name: &'a str,
    class_name: &'a str,
    texture: SceneSlot<Option<TextureRoad<'a>>>,
    backface: SceneSlot<f64>,
    mesh: Option<RoadMesh<'a>>,
    authored_geometry: bool,
    children: Vec<SceneNode<'a>>,
}

impl<'a> SceneNode<'a> {
    fn from_source(node: Source<'a>, inherited_road: bool) -> Self {
        let parsed = node.parsed_node();
        let name = parsed.map_or_else(
            || node.field("name").text(),
            |(_, node)| node.core.name.as_str(),
        );
        let class_name = parsed.map_or_else(
            || node.field("className").text(),
            |(_, node)| node.class_name(),
        );
        let texture = collision_texture(node);
        let backface = parsed.map_or_else(
            || read_slot(node, 4, "backface", |value| value.field("cull").number()),
            |(graph, parsed)| parsed_backface(node, graph, parsed),
        );
        let road = match &texture {
            SceneSlot::Inherit => inherited_road,
            SceneSlot::Present(road) => road.is_some(),
            _ => false,
        };
        let columns = node.vertex_columns();
        let vertex = columns.is_none().then(|| node.field("vertexData"));
        let mesh = if road && matches!(class_name, "ReTriList" | "ReTriStrip") {
            let strip = class_name == "ReTriStrip";
            if let Some(columns) = columns {
                RoadMesh::from_columns(columns, strip)
            } else {
                vertex.and_then(|vertex| RoadMesh::from_projection(vertex, strip))
            }
        } else {
            None
        };
        Self {
            local: parsed.map_or_else(|| read_local(node), |(_, node)| parsed_local(node)),
            name,
            class_name,
            texture,
            backface,
            mesh,
            authored_geometry: columns.is_some()
                || vertex.is_some_and(|vertex| !vertex.is_null())
                || node.has_rigid_geometry(),
            children: node
                .children()
                .map(|child| Self::from_source(child, road))
                .collect(),
        }
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CollisionSummary {
    triangles: Vec<CollisionTriangle>,
    deferred_triangles: Vec<CollisionTriangle>,
    issues: Vec<CollisionIssue>,
    descriptor_uses: Vec<DescriptorUse>,
    #[serde(rename = "descriptorNodes")]
    descriptors: Vec<usize>,
    #[serde(rename = "descriptorRoadIndices")]
    road_indices: Vec<usize>,
    stats: CollisionStats,
}

#[derive(Serialize)]
struct RoadSceneNode<'a> {
    index: usize,
    parent: Option<usize>,
    object: u16,
    name: &'a str,
    #[serde(rename = "className")]
    class_name: &'a str,
    prs: bool,
    visibility: bool,
    path: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RoadDeclaration<'a> {
    texture_id: u16,
    texture_encoding: &'a str,
    property_id: u16,
    property_encoding: &'a str,
    road: RoadContent<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum RoadContent<'a> {
    Parsed(&'a BinaryXml),
    Projected(&'a Value),
}

impl RoadContent<'_> {
    fn movable(&self) -> bool {
        match self {
            Self::Parsed(road) => road
                .attributes
                .iter()
                .any(|a| a.name == "movable" && a.value == "true"),
            Self::Projected(road) => RoadProperty::from_source(Source::plain(road)).movable(),
        }
    }
}

fn road_declaration(node: Source<'_>, road_index: usize) -> Result<RoadDeclaration<'_>> {
    if let Some((graph, node)) = node.parsed_node() {
        if let TextureRead::Parsed(road) = parsed_texture_road(graph, node) {
            return Ok(RoadDeclaration {
                texture_id: road.texture.id,
                texture_encoding: road.texture.encoding.label(),
                property_id: road.property.id(),
                property_encoding: road.property.encoding().label(),
                road: RoadContent::Parsed(road.road),
            });
        }
    }
    let texture = node.field("slotOccurrences").index(7);
    let property = texture.field("value").field("propertyOccurrence");
    let id = |value: Source<'_>| {
        value
            .field("id")
            .raw_value()
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or("Missing native road declaration identity")
    };
    Ok(RoadDeclaration {
        texture_id: id(texture)?,
        texture_encoding: texture.field("encoding").text(),
        property_id: id(property)?,
        property_encoding: property.field("encoding").text(),
        road: RoadContent::Projected(
            property
                .field("value")
                .field("children")
                .index(road_index)
                .raw_value(),
        ),
    })
}

fn road_lineage(node: Source<'_>) -> RoadLineageNode<'_> {
    let projected_prs =
        |slots: Source<'_>| slots.index(1).field("value").field("kind").text() == "prs";
    if let Some((graph, parsed)) = node.parsed_node() {
        let slots = parsed.core.slots;
        let prs = slots[1].is_some_and(|slot| match graph.object_ref(slot.id) {
            Some(ObjectRef::TrackRecord(record)) => record.prs_fields().is_some(),
            Some(ObjectRef::Projected(row)) => {
                Source::graph(graph, row).field("kind").text() == "prs"
            }
            _ => false,
        });
        return RoadLineageNode {
            class_name: parsed.class_name(),
            prs,
            visibility: slots[0].is_some(),
            path: slots[2].is_some(),
        };
    }
    let slots = node.field("slotOccurrences");
    RoadLineageNode {
        class_name: node.field("className").text(),
        prs: projected_prs(slots),
        visibility: !slots.index(0).is_null(),
        path: !slots.index(2).is_null(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MovingRoadVertices {
    mesh: usize,
    vertices: Vec<(usize, [super::TrackNumber; 3])>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RuntimeCollision<'a> {
    pub(super) summary: CollisionSummary,
    nodes: Vec<RoadSceneNode<'a>>,
    declarations: Vec<RoadDeclaration<'a>>,
    moving_vertices: Vec<MovingRoadVertices>,
}

fn collision_nodes<'a>(root: Source<'a>) -> Vec<(Source<'a>, Option<usize>)> {
    fn visit<'a>(
        node: Source<'a>,
        parent: Option<usize>,
        nodes: &mut Vec<(Source<'a>, Option<usize>)>,
    ) {
        let index = nodes.len();
        nodes.push((node, parent));
        for child in node.children() {
            visit(child, Some(index), nodes);
        }
    }
    let mut nodes = Vec::new();
    visit(root, None, &mut nodes);
    nodes
}

pub(super) fn runtime(root: Source<'_>) -> Result<RuntimeCollision<'_>> {
    let summary = run(root)?;
    let nodes = collision_nodes(root);
    let mut included: BTreeSet<usize> = summary.descriptors.iter().copied().collect();
    included.extend(summary.issues.iter().map(|issue| issue.mesh));
    included.extend(summary.descriptor_uses.iter().map(|use_| use_.mesh));
    // Walk the authored parent chains so the existing movable-road restrictions
    // can be evaluated without transferring any unrelated draw nodes.
    for index in included.iter().copied().collect::<Vec<_>>() {
        let mut next = nodes[index].1;
        while let Some(parent) = next {
            if !included.insert(parent) {
                break;
            }
            next = nodes[parent].1;
        }
    }
    let declarations = summary
        .descriptors
        .iter()
        .zip(&summary.road_indices)
        .map(|(&node, &road_index)| road_declaration(nodes[node].0, road_index))
        .collect::<Result<Vec<_>>>()?;
    let movable: Vec<_> = declarations
        .iter()
        .map(|declaration| declaration.road.movable())
        .collect();
    let mut moving = BTreeMap::<usize, BTreeSet<usize>>::new();
    for triangle in &summary.deferred_triangles {
        if movable[triangle.descriptor] {
            moving
                .entry(triangle.mesh)
                .or_default()
                .extend(triangle.local_indices);
        }
    }
    let moving_vertices = moving
        .into_iter()
        .map(|(mesh, indices)| {
            let node = nodes[mesh].0;
            let columns = node.vertex_columns();
            MovingRoadVertices {
                mesh,
                vertices: indices
                    .into_iter()
                    .map(|index| {
                        let point = if let Some(columns) = columns {
                            columns
                                .positions
                                .as_ref()
                                .and_then(|positions| positions.get(index))
                                .map_or([f64::NAN; 3], |point| point.map(vertex_value))
                        } else {
                            node.field("vertexData")
                                .field("positions")
                                .index(index)
                                .vector()
                        };
                        (index, point.map(super::TrackNumber::new))
                    })
                    .collect(),
            }
        })
        .collect();
    let bindings = included
        .into_iter()
        .map(|index| {
            let (node, parent) = nodes[index];
            let lineage = road_lineage(node);
            let name = node.parsed_node().map_or_else(
                || node.field("name").text(),
                |(_, node)| node.core.name.as_str(),
            );
            Ok(RoadSceneNode {
                index,
                parent,
                object: node
                    .object_id()
                    .ok_or("Missing native road node identity")?,
                name,
                class_name: lineage.class_name,
                prs: lineage.prs,
                visibility: lineage.visibility,
                path: lineage.path,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(RuntimeCollision {
        summary,
        nodes: bindings,
        declarations,
        moving_vertices,
    })
}

impl CollisionSummary {
    pub(super) fn is_empty(&self) -> bool {
        self.triangles.is_empty() && self.deferred_triangles.is_empty()
    }
}

#[derive(Default)]
struct Collision<'a> {
    summary: CollisionSummary,
    roads: Vec<&'a TextureRoad<'a>>,
    reported: BTreeSet<usize>,
    nodes: usize,
}

impl<'a> Collision<'a> {
    fn visit(
        &mut self,
        node: &'a SceneNode<'a>,
        parent: [f64; 12],
        inherited: Option<usize>,
        inherited_cull: f64,
    ) -> Result<()> {
        let mesh = self.nodes;
        self.nodes += 1;
        let world = multiply(parent, node.local);
        let label = if node.name.is_empty() {
            node.class_name
        } else {
            node.name
        };
        let own = matches!(node.texture, SceneSlot::Present(Some(_)));
        let descriptor = match &node.texture {
            SceneSlot::Inherit => inherited,
            SceneSlot::Present(road) => road.as_ref().map(|road| {
                let id = self.summary.descriptors.len();
                self.summary.descriptors.push(mesh);
                self.roads.push(road);
                self.summary.road_indices.push(road.index);
                id
            }),
            SceneSlot::WrongType => return Err(format!("{} slot 8 is not a TexProperty", label)),
            SceneSlot::MissingOccurrence => {
                return Err(format!(
                    "{} TexProperty is missing its Object47 occurrence",
                    label
                ));
            }
        };
        let cull = match node.backface {
            SceneSlot::Present(cull) => cull,
            SceneSlot::Inherit => inherited_cull,
            SceneSlot::WrongType => {
                return Err(format!("{} slot 5 is not a BackFaceProperty", label))
            }
            SceneSlot::MissingOccurrence => {
                return Err(format!(
                    "{} BackFaceProperty is missing its Object47 occurrence",
                    label
                ));
            }
        };
        if let Some(descriptor) = descriptor {
            if node.mesh.is_none() && node.authored_geometry {
                self.summary.issues.push(CollisionIssue {
                    descriptor,
                    mesh,
                    reason: format!(
                        "road mesh class {} is not ReTriList/ReTriStrip",
                        node.class_name
                    ),
                });
            }
            if let Some(geometry) = &node.mesh {
                self.summary
                    .descriptor_uses
                    .push(DescriptorUse { descriptor, mesh });
                self.summary.stats.road_mesh_count += 1;
                if own {
                    self.summary.stats.own_road_mesh_count += 1;
                }
                let road = self.roads[descriptor];
                self.summary.stats.road_mesh_names.push(format!(
                    "{}:{}",
                    if own { road.encoding } else { "inherited" },
                    node.name
                ));
                let points = geometry.world_positions(world);
                let surface = road.property.surface();
                let issue = road_issue(&road.property, false);
                if let Some(issue) = &issue {
                    if self.reported.insert(descriptor) {
                        self.summary.issues.push(CollisionIssue {
                            descriptor,
                            mesh,
                            reason: issue.clone(),
                        });
                    }
                }
                let strip = geometry.strip;
                let step = if strip { 1 } else { 3 };
                let mut i = 0;
                let index_count = geometry.index_count();
                while i + 2 < index_count {
                    let mut ids = geometry.indices_at(i);
                    if strip && i % 2 != 0 {
                        ids.swap(0, 1);
                    }
                    i += step;
                    if strip && (ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2]) {
                        continue;
                    }
                    self.summary.stats.expanded_triangle_count += 1;
                    if cull == 3. {
                        ids.swap(1, 2);
                        self.summary.stats.reversed_triangle_count += 1;
                    }
                    let valid = ids
                        .iter()
                        .all(|i| i.is_finite() && i.fract() == 0. && *i >= 0.);
                    if !valid {
                        return Err(format!("{} road index out of bounds", node.name));
                    }
                    let ids = ids.map(|i| i as usize);
                    let a = *points
                        .get(ids[0])
                        .ok_or_else(|| format!("{} road index out of bounds", node.name))?;
                    let b = *points
                        .get(ids[1])
                        .ok_or_else(|| format!("{} road index out of bounds", node.name))?;
                    let c = *points
                        .get(ids[2])
                        .ok_or_else(|| format!("{} road index out of bounds", node.name))?;
                    if ![a, b, c]
                        .iter()
                        .all(|p| p[0] >= 0. && p[0] < 2000. && p[1] >= 0. && p[1] < 2000.)
                    {
                        continue;
                    }
                    let normal = normalize(cross(sub(b, a), sub(c, a)));
                    let triangle = CollisionTriangle {
                        a: TrackPoint::from_client(a),
                        b: TrackPoint::from_client(b),
                        c: TrackPoint::from_client(c),
                        normal: TrackPoint::from_client(normal),
                        auxiliary_direction: auxiliary(surface, geometry, a, b, c, ids),
                        descriptor,
                        mesh,
                        local_indices: ids,
                    };
                    if issue.is_some() {
                        self.summary.deferred_triangles.push(triangle);
                        self.summary.stats.deferred_triangle_count += 1
                    } else {
                        self.summary.triangles.push(triangle);
                        self.summary.stats.admitted_triangle_count += 1
                    }
                    self.summary.stats.registered_triangle_count += 1;
                }
            }
        }
        for child in &node.children {
            self.visit(child, world, descriptor, cull)?
        }
        Ok(())
    }
}

pub fn collision(root: &Value) -> Result<Value> {
    Ok(json!(run(Source::plain(root))?))
}

pub(crate) struct RoadAdmission {
    pub(crate) encoding: OccurrenceValue,
    pub(crate) object_id: OccurrenceValue,
    pub(crate) class_name: OccurrenceValue,
    pub(crate) name: OccurrenceValue,
    pub(crate) property_id: OccurrenceValue,
    pub(crate) binding: RoadBinding,
}

struct AdmissionDeclaration<'a> {
    encoding: OccurrenceValue,
    object_id: OccurrenceValue,
    property_id: OccurrenceValue,
    road: RoadProperty<'a>,
}

fn admission_declaration(node: Source<'_>, index: usize) -> AdmissionDeclaration<'_> {
    if let Some(TextureRead::Parsed(road)) = node
        .parsed_node()
        .map(|(graph, node)| parsed_texture_road(graph, node))
    {
        return AdmissionDeclaration {
            encoding: OccurrenceValue::text(road.texture.encoding.label()),
            object_id: OccurrenceValue::Number(road.texture.id.into()),
            property_id: OccurrenceValue::Number(road.property.id().into()),
            road: RoadProperty::from_binary(road.road),
        };
    }
    let texture = node.field("slotOccurrences").index(7);
    let property = texture.field("value").field("propertyOccurrence");
    let road = property.field("value").field("children").index(index);
    AdmissionDeclaration {
        encoding: OccurrenceValue::from_wire(texture.field("encoding").raw_value()),
        object_id: OccurrenceValue::from_wire(texture.field("id").raw_value()),
        property_id: OccurrenceValue::from_wire(property.field("id").raw_value()),
        road: RoadProperty::from_source(road),
    }
}

pub(crate) enum AdmissionScene<'a> {
    Plain(&'a Value),
    Graph(&'a AssetGraph, &'a Value),
    Native(&'a AssetGraph, ObjectOccurrence),
}

pub(crate) fn road_admissions(scene: AdmissionScene<'_>) -> Result<Vec<RoadAdmission>> {
    let root = match scene {
        AdmissionScene::Plain(scene) => Source::plain(scene),
        AdmissionScene::Graph(graph, scene) => Source::graph(graph, scene),
        AdmissionScene::Native(graph, scene) => Source::object_occurrence(graph, scene),
    };
    let collision = run(root)?;
    let nodes = collision_nodes(root);
    let mut declarations = BTreeMap::new();
    Ok(collision
        .descriptor_uses
        .iter()
        .map(|usage| {
            let declaration = declarations.entry(usage.descriptor).or_insert_with(|| {
                let node = nodes[collision.descriptors[usage.descriptor]].0;
                admission_declaration(node, collision.road_indices[usage.descriptor])
            });
            let lineage = std::iter::successors(Some(usage.mesh), |index| nodes[*index].1)
                .map(|index| road_lineage(nodes[index].0));
            let mesh = nodes[usage.mesh].0;
            let (class_name, name) = mesh.parsed_node().map_or_else(
                || {
                    (
                        OccurrenceValue::from_wire(mesh.field("className").raw_value()),
                        OccurrenceValue::from_wire(mesh.field("name").raw_value()),
                    )
                },
                |(_, node)| {
                    (
                        OccurrenceValue::text(node.class_name()),
                        OccurrenceValue::text(&node.core.name),
                    )
                },
            );
            RoadAdmission {
                encoding: declaration.encoding.clone(),
                object_id: declaration.object_id.clone(),
                class_name,
                name,
                property_id: declaration.property_id.clone(),
                binding: bind_road(&declaration.road, false, lineage),
            }
        })
        .collect())
}

pub(super) fn run(root: Source<'_>) -> Result<CollisionSummary> {
    let root = SceneNode::from_source(root, false);
    let mut owner = Collision::default();
    owner.visit(
        &root,
        [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.],
        None,
        2.,
    )?;
    Ok(owner.summary)
}

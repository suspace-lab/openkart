use super::source::{validate, Source};
use super::{arr, num, text, TrackNumber, TrackPoint, V};
use crate::{
    asset_graph::CameraOptics,
    object_parser::{
        placement::{TrackObjectKind, TrackPlacement},
        track::TrackContainer,
        track_auxiliary::TrackRenderProperty,
    },
    scene_settings, AssetField, AssetGraph, ResourceFloat, Result,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MinimapProjection {
    center_x: TrackNumber,
    center_y: TrackNumber,
    scale: TrackNumber,
    canvas_width: TrackNumber,
    canvas_height: TrackNumber,
    padding: TrackNumber,
}

#[derive(Clone, Copy)]
pub(super) enum TrackSource<'a> {
    Parsed(&'a TrackContainer),
    Projected(&'a Value),
}

enum Placement<'a> {
    Parsed(&'a TrackPlacement),
    Projected(&'a Value),
}

impl<'a> TrackSource<'a> {
    fn is_track(self) -> bool {
        match self {
            Self::Parsed(_) => true,
            Self::Projected(root) => root["kind"] == "track",
        }
    }

    fn placements(
        self,
        graph: &'a AssetGraph,
        resolve_list: bool,
    ) -> Result<impl Iterator<Item = Result<Placement<'a>>> + 'a> {
        let (parsed, projected) = match self {
            Self::Parsed(course) => (course.objects.as_slice(), &[][..]),
            Self::Projected(root) => {
                let objects = &root["trackObjects"];
                let objects = if resolve_list {
                    graph.resolve(objects)?
                } else {
                    objects
                };
                (&[][..], arr(objects))
            }
        };
        Ok(parsed
            .iter()
            .map(move |reference| {
                if let Some(placement) = graph.track_placement(reference.id) {
                    return Ok(Placement::Parsed(placement));
                }
                graph
                    .object(reference.id)
                    .map(Placement::Projected)
                    .ok_or_else(|| "Asset graph object reference is dangling".into())
            })
            .chain(projected.iter().map(move |reference| {
                graph
                    .resolve(reference)
                    .map(Placement::Projected)
                    .map_err(str::to_owned)
            })))
    }
}

fn resource_word(value: ResourceFloat) -> f64 {
    f32::from_bits(value.0) as f64
}

impl<'a> Placement<'a> {
    fn name(&self) -> &'a str {
        match self {
            Self::Parsed(object) => &object.name,
            Self::Projected(object) => text(&object["name"]),
        }
    }

    fn is_kind(&self, kind: TrackObjectKind) -> bool {
        match self {
            Self::Parsed(object) => object.kind == kind,
            Self::Projected(object) => object["kind"] == kind.label(),
        }
    }

    fn ordinal(&self) -> Option<u64> {
        match self {
            Self::Parsed(object) => object.instance_ordinal().map(u64::from),
            Self::Projected(object) => object["instanceOrdinal"].as_u64(),
        }
    }

    fn anchor(&self, graph: &AssetGraph) -> Result<Option<RoomAnchor>> {
        match self {
            Self::Parsed(object) => Ok(object.transform().map(|transform| RoomAnchor {
                basis: transform
                    .basis
                    .map(|row| row.map(|word| TrackNumber::new(resource_word(word)))),
                position: transform
                    .position
                    .map(|word| TrackNumber::new(resource_word(word))),
            })),
            Self::Projected(object) => {
                let transform = graph.resolve(&object["transform"])?;
                let words =
                    |value: &Value| std::array::from_fn(|axis| TrackNumber::new(num(&value[axis])));
                Ok((!transform.is_null()).then(|| RoomAnchor {
                    basis: std::array::from_fn(|row| words(&transform["basis"][row])),
                    position: words(&transform["position"]),
                }))
            }
        }
    }

    fn position(&self, graph: &AssetGraph) -> Result<Option<V>> {
        match self {
            Self::Parsed(object) => Ok(object
                .transform()
                .map(|transform| transform.position.map(resource_word))),
            Self::Projected(object) => {
                let transform = graph.resolve(&object["transform"])?;
                Ok(position(graph.resolve(&transform["position"])?))
            }
        }
    }

    fn minimap(&self) -> Option<MinimapProjection> {
        match self {
            Self::Parsed(object) => {
                let settings = object.minimap()?;
                Some(MinimapProjection {
                    center_x: TrackNumber::new(resource_word(settings.center_x)),
                    center_y: TrackNumber::new(resource_word(settings.center_y)),
                    scale: TrackNumber::new(resource_word(settings.scale)),
                    canvas_width: TrackNumber::new(f64::from(settings.canvas_width)),
                    canvas_height: TrackNumber::new(f64::from(settings.canvas_height)),
                    padding: TrackNumber::new(f64::from(settings.padding)),
                })
            }
            Self::Projected(object) if object["kind"] == "ToMinimap" => {
                let number = |key| TrackNumber::new(num(&object[key]));
                Some(MinimapProjection {
                    center_x: number("centerX"),
                    center_y: number("centerY"),
                    scale: number("scale"),
                    canvas_width: number("canvasWidth"),
                    canvas_height: number("canvasHeight"),
                    padding: number("padding"),
                })
            }
            Self::Projected(_) => None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrackDisplay {
    settings: crate::asset_graph::SceneSettings,
    minimap: Vec<MinimapProjection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lightning_effect: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lens_flare_position: Option<[TrackNumber; 3]>,
}

#[derive(Serialize)]
struct RoomAnchor {
    basis: [[TrackNumber; 3]; 3],
    position: [TrackNumber; 3],
}

#[derive(Serialize)]
pub(super) struct HouseDisplay {
    rider: Option<RoomAnchor>,
    parking: Option<RoomAnchor>,
    settings: crate::asset_graph::SceneSettings,
}

pub(super) fn house_display(graph: &AssetGraph, root: TrackSource<'_>) -> Result<HouseDisplay> {
    if !root.is_track() {
        return Err("house display requires a track root".into());
    }
    let mut rider = None;
    let mut parking = None;
    for object in root.placements(graph, false)? {
        let object = object?;
        let target = match object.name() {
            "rider00" => &mut rider,
            "parking00" => &mut parking,
            _ => continue,
        };
        if target.is_none() {
            *target = Some(object.anchor(graph)?);
        }
    }
    Ok(HouseDisplay {
        rider: rider.flatten(),
        parking: parking.flatten(),
        settings: scene_settings(graph)?,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NamedCamera<'a> {
    object: Option<u16>,
    class_name: &'a str,
    #[serde(flatten)]
    optics: CameraOptics,
}

// The outer option requests the projected traversal when a caller has replaced
// any visited node. The inner option carries the result of the parsed traversal.
pub(super) fn parsed_warp_camera<'a>(
    graph: &'a AssetGraph,
    course: &TrackContainer,
) -> Option<Option<NamedCamera<'a>>> {
    let mut pending = vec![course.scene.id];
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let node = graph.track_node(id)?;
        if node.core.name == "warpnextcamera_cam" {
            return Some(Some(NamedCamera {
                object: Some(id),
                class_name: node.core.class(),
                optics: CameraOptics::from_track_node(node),
            }));
        }
        pending.extend(node.core.children.iter().rev().map(|child| child.id));
    }
    Some(None)
}

pub(super) fn warp_camera<'a>(
    graph: &'a AssetGraph,
    root: &'a Value,
) -> Result<Option<NamedCamera<'a>>> {
    if root["kind"] != "track" {
        return Err("warpnext camera requires a TrackContainer".into());
    }
    let mut pending = vec![&root["scene"]];
    let mut seen = HashSet::new();
    while let Some(reference) = pending.pop() {
        let node = graph.resolve(reference)?;
        if !seen.insert(node as *const Value) {
            continue;
        }
        if node["name"] == "warpnextcamera_cam" {
            let object = reference["$objectValue"]
                .as_u64()
                .and_then(|id| u16::try_from(id).ok());
            return Ok(Some(NamedCamera {
                object,
                class_name: node["className"].as_str().unwrap_or(""),
                optics: CameraOptics::from_node(node),
            }));
        }
        pending.extend(arr(graph.resolve(&node["children"])?).iter().rev());
    }
    Ok(None)
}

pub(super) fn parsed_minimap_vertices(
    graph: &AssetGraph,
    id: u16,
) -> Result<Option<Vec<[TrackNumber; 3]>>> {
    let Some(root) = graph.track_node(id) else {
        return Ok(None);
    };
    super::source::validate_track_object(graph, id, 0)?;
    for child in &root.core.children {
        let Some(node) = graph.track_node(child.id) else {
            return Ok(None);
        };
        if let Some(field) = node.vertex_field() {
            let Some(AssetField::Vertex(mesh)) = graph.typed_field(field) else {
                return Ok(None);
            };
            return Ok(Some(minimap_points(&mesh.columns)));
        }
    }
    Ok(Some(Vec::new()))
}

fn minimap_points(columns: &crate::VertexColumns) -> Vec<[TrackNumber; 3]> {
    columns
        .positions
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|point| point.map(|word| TrackNumber::new(resource_word(word))))
        .collect()
}

pub(super) fn minimap_vertices(graph: &AssetGraph, root: &Value) -> Result<Vec<[TrackNumber; 3]>> {
    validate(graph, root, 0)?;
    let plane = Source::graph(graph, root);
    let points = plane
        .field("children")
        .array()
        .find_map(|child| {
            if let Some(columns) = child.unwrapped_vertex_columns() {
                return Some(minimap_points(columns));
            }
            let vertex = child.field("vertexData");
            (!vertex.is_null()).then(|| {
                vertex
                    .field("positions")
                    .array()
                    .map(|position| position.vector().map(TrackNumber::new))
                    .collect()
            })
        })
        .unwrap_or_default();
    Ok(points)
}

/// Resolve the ordered, inherited texture names for event geometry. Consumers
/// only test each name against their mounted archives.
pub(super) fn parsed_event_textures(
    graph: &AssetGraph,
    root: u16,
) -> Result<Option<Vec<Option<&str>>>> {
    let mut pending = vec![(root, None)];
    let mut visited = HashSet::new();
    let mut names = Vec::new();
    while let Some((id, inherited)) = pending.pop() {
        let Some(node) = graph.track_node(id) else {
            return Ok(None);
        };
        let label = if node.core.name.is_empty() {
            node.core.class()
        } else {
            &node.core.name
        };
        if !visited.insert(id) {
            return Err(format!(
                "{label} uses a shared scene node with no unique render owner"
            ));
        }
        let mut name = inherited;
        for (index, kind) in EVENT_RENDER_SLOTS {
            let Some(slot) = node.core.slots[index] else {
                continue;
            };
            let Some(property) = graph.track_record(slot.id) else {
                return Ok(None);
            };
            let property = property.render_property();
            if property.as_ref().map(TrackRenderProperty::label) != Some(kind) {
                return Err(format!("{label} slot {} is not {kind}", index + 1));
            }
            if let Some(TrackRenderProperty::Texture(texture)) = property {
                name = graph.authored_texture_name(&texture)?;
            }
        }
        if node.core.enabled == 0 {
            continue;
        }
        if matches!(
            node.core.class(),
            "ReTriList" | "ReTriStrip" | "ReToonRigid"
        ) {
            names.push(name);
        }
        pending.extend(
            node.core
                .children
                .iter()
                .rev()
                .map(|child| (child.id, name)),
        );
    }
    Ok(Some(names))
}

const EVENT_RENDER_SLOTS: [(usize, &str); 8] = [
    (3, "alpha"),
    (4, "backface"),
    (5, "fog-property"),
    (6, "material"),
    (7, "texture"),
    (8, "toon"),
    (9, "wire"),
    (10, "zbuffer"),
];

pub(super) fn event_textures<'a>(
    graph: &'a AssetGraph,
    root: &'a Value,
) -> Result<Vec<Option<&'a str>>> {
    let mut pending = vec![(root, None)];
    let mut visited = HashSet::new();
    let mut names = Vec::new();
    while let Some((reference, inherited)) = pending.pop() {
        let node = graph.resolve(reference)?;
        let label = node["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| text(&node["className"]));
        if !visited.insert(node as *const Value) {
            return Err(format!(
                "{label} uses a shared scene node with no unique render owner"
            ));
        }
        let mut name = inherited;
        for (index, kind) in EVENT_RENDER_SLOTS {
            let occurrence = &node["slotOccurrences"][index];
            if occurrence.is_null() {
                if !node["slots"][index].is_null() {
                    return Err(format!(
                        "{label} slot {} is missing its Object47 occurrence",
                        index + 1
                    ));
                }
                continue;
            }
            let property = graph.resolve(occurrence)?;
            if property["kind"] != kind {
                return Err(format!("{label} slot {} is not {kind}", index + 1));
            }
            if kind == "texture" {
                name = graph.resolve(&property["name"])?.as_str();
            }
        }
        if node["nodeEnabled"].as_u64() == Some(0) {
            continue;
        }
        if matches!(
            node["className"].as_str(),
            Some("ReTriList" | "ReTriStrip" | "ReToonRigid")
        ) {
            names.push(name);
        }
        pending.extend(
            arr(&node["children"])
                .iter()
                .rev()
                .map(|child| (child, name)),
        );
    }
    Ok(names)
}

#[derive(Serialize)]
pub(super) struct TrackCoin<'a> {
    name: &'a str,
    ordinal: u64,
    position: TrackPoint,
}

pub(super) fn coin_positions<'a>(
    graph: &'a AssetGraph,
    root: TrackSource<'a>,
) -> Result<Vec<TrackCoin<'a>>> {
    if !root.is_track() {
        return Err("coin display requires a track root".into());
    }
    let mut coins = Vec::new();
    let mut ordinals = HashSet::new();
    for object in root.placements(graph, true)? {
        let object = object?;
        if !object.is_kind(TrackObjectKind::Lucci) {
            continue;
        }
        let name = object.name();
        let ordinal = object
            .ordinal()
            .filter(|ordinal| ordinals.insert(*ordinal))
            .ok_or_else(|| format!("{name} requires a unique instance ordinal"))?;
        let position = object
            .position(graph)?
            .filter(|axes| axes.iter().all(|axis| axis.is_finite()))
            .ok_or_else(|| format!("{name} has invalid coordinates"))?;
        coins.push(TrackCoin {
            name,
            ordinal,
            position: TrackPoint::from_client(position),
        });
    }
    Ok(coins)
}

fn lens_position(owners: impl Iterator<Item = Option<V>>) -> Result<Option<V>> {
    let mut first = None;
    let mut count = 0;
    for position in owners {
        if count == 0 {
            first = position;
        }
        count += 1;
    }
    if count > 1 {
        return Err(format!(
            "lensflare requires at most one exact ToDummy owner, found {count}"
        ));
    }
    Ok(first)
}

fn position(value: &Value) -> Option<V> {
    let axes = value.as_array()?;
    Some(std::array::from_fn(|axis| {
        axes.get(axis).map(num).unwrap_or(f64::NAN)
    }))
}

fn is_lens_owner(object: &Value) -> bool {
    object["kind"] == "ToDummy" && object["name"] == "lensflare"
}

/// Standalone lens lookup input over projected track data.
pub fn projected_lens_position(input: &Value) -> Result<Option<[f64; 3]>> {
    if input["kind"] != "track" {
        return Ok(None);
    }
    lens_position(
        arr(&input["objects"])
            .iter()
            .filter(|object| is_lens_owner(object))
            .map(|object| position(&object["position"])),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn parsed_course(duplicate_refs: bool) -> AssetGraph {
        fn string(bytes: &mut Vec<u8>, name: &str) {
            bytes.extend((name.encode_utf16().count() as u32).to_le_bytes());
            for unit in name.encode_utf16() {
                bytes.extend(unit.to_le_bytes());
            }
        }
        fn object_header(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
        }
        fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16, name: &str) {
            object_header(bytes, stamp, id);
            string(bytes, name);
        }
        fn placement(bytes: &mut Vec<u8>, stamp: u32, id: u16, name: &str) {
            object(bytes, stamp, id, name);
            bytes.push(0); // Optional Typed27 property.
        }
        fn transform(bytes: &mut Vec<u8>, position: [f32; 3]) {
            for word in [1.0_f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
                .into_iter()
                .chain(position)
                .chain([1.0; 3])
            {
                bytes.extend(word.to_le_bytes());
            }
        }
        fn node_tail(bytes: &mut Vec<u8>, position: [f32; 3]) {
            node_tail_with_texture(bytes, position, None);
        }
        fn node_tail_with_texture(
            bytes: &mut Vec<u8>,
            position: [f32; 3],
            texture: Option<(u16, u16, &str)>,
        ) {
            transform(bytes, position);
            bytes.extend([0; 6 * 4 + 1 + 4 + 6 * 4 + 4]);
            bytes.push(1); // Enabled.
            bytes.extend([0; 7]);
            bytes.push(u8::from(texture.is_some()));
            if let Some((id, field, name)) = texture {
                object_header(bytes, 0x1a790496, id);
                bytes.extend(0_u32.to_le_bytes()); // Texture operation.
                bytes.push(1);
                bytes.extend(0x27aa_u16.to_le_bytes());
                bytes.extend(field.to_le_bytes());
                string(bytes, name);
                for word in [257_u32, 2, 3, 4, 5, 6] {
                    bytes.extend(word.to_le_bytes());
                }
                bytes.extend([0; 5 + 4 + 1 + 1]);
            }
            bytes.extend([0; 3 + 1]); // Remaining slots and property.
        }
        fn reference(bytes: &mut Vec<u8>, id: u16) {
            bytes.extend(0x47bb_u16.to_le_bytes());
            bytes.extend(id.to_le_bytes());
        }

        let mut bytes = Vec::new();
        object(&mut bytes, 0x28f90598, 1, "Root");
        object(&mut bytes, 0x0e07033c, 2, "Scene");
        bytes.extend((4_u32 + u32::from(duplicate_refs)).to_le_bytes()); // Children.
        object(&mut bytes, 0x0cf20300, 9, "warpnextcamera_cam");
        bytes.extend(1_u32.to_le_bytes());
        object(&mut bytes, 0x0e07033c, 11, "Controller");
        bytes.extend(0_u32.to_le_bytes());
        node_tail(&mut bytes, [0.0; 3]);
        node_tail(&mut bytes, [-0.0, 5.0, f32::from_bits(0x7f800123)]);
        bytes.push(1); // Projection mode.
        bytes.extend(55.0_f32.to_le_bytes());
        bytes.push(0);
        bytes.extend((-0.0_f32).to_le_bytes());
        bytes.push(0);
        bytes.extend(0x7f800321_u32.to_le_bytes());
        bytes.push(1);
        reference(&mut bytes, 11); // Far clip controller.
        object(&mut bytes, 0x0cf20300, 10, "warpnextcamera_cam");
        bytes.extend(0_u32.to_le_bytes());
        node_tail(&mut bytes, [0.0; 3]);
        bytes.extend([0; 1 + 3 * (4 + 1)]);
        object(&mut bytes, 0x10d40382, 12, "MapGeometry");
        bytes.extend(0_u32.to_le_bytes());
        node_tail(&mut bytes, [0.0; 3]);
        bytes.extend(0_u32.to_le_bytes()); // Sort bias.
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(40_u16.to_le_bytes());
        bytes.extend(2_u16.to_le_bytes());
        bytes.push(1); // Positions.
        for word in [
            0x80000000_u32,
            0xff800000,
            0,
            0x3f800000,
            0x40000000,
            0x40400000,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0; 1 + 1 + 2 + 1 + 2]); // Other columns, property and indices.
        object(&mut bytes, 0x10d40382, 14, "DetailGeometry");
        bytes.extend(0_u32.to_le_bytes());
        node_tail_with_texture(&mut bytes, [0.0; 3], Some((15, 42, "detail.dds")));
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(0x27bb_u16.to_le_bytes());
        bytes.extend(40_u16.to_le_bytes());
        if duplicate_refs {
            reference(&mut bytes, 12);
        }
        node_tail_with_texture(&mut bytes, [0.0; 3], Some((13, 41, "base.dds")));
        bytes.extend((7_u32 + u32::from(duplicate_refs)).to_le_bytes());
        placement(&mut bytes, 0x1953044c, 3, "parking00");
        placement(&mut bytes, 0x0aa802cf, 4, "parking00");
        transform(&mut bytes, [1.0, 2.0, 3.0]);
        placement(&mut bytes, 0x0aa802cf, 5, "rider00");
        transform(&mut bytes, [-0.0, 5.0, f32::NEG_INFINITY]);
        placement(&mut bytes, 0x0aa802cf, 6, "lensflare");
        transform(&mut bytes, [8.0, 9.0, 10.0]);
        placement(&mut bytes, 0x1140038e, 7, "Minimap");
        for value in [-0.0_f32, 1.5, 2.0] {
            bytes.extend(value.to_le_bytes());
        }
        for value in [256_u32, 128, 8] {
            bytes.extend(value.to_le_bytes());
        }
        reference(&mut bytes, 7);
        placement(&mut bytes, 0x0a8e02b3, 8, "coin");
        transform(&mut bytes, [2.0, -0.0, 4.0]);
        bytes.extend(29_u32.to_le_bytes());
        if duplicate_refs {
            reference(&mut bytes, 8);
        }
        crate::object_parser::parse_track(&bytes).unwrap()
    }

    #[test]
    fn parsed_scene_texture_queries_match_compatibility_projection() {
        let native = parsed_course(false);
        crate::track_admission::run_graph(&native, "admissionLedger", &json!({})).unwrap();
        for id in [13, 15] {
            assert!(!native.objects.track_record_projection_cached(id));
        }
        let mut missing_name = parsed_course(false);
        missing_name.fields.remove(&41);
        assert_eq!(
            crate::track_admission::run_graph(&missing_name, "admissionLedger", &json!({}))
                .unwrap_err(),
            "Asset graph field reference is dangling"
        );
        let mut projected = native.clone();
        for id in projected.object_ids() {
            projected.object_mut(id).unwrap();
        }
        let query = |graph: &AssetGraph, operation, object| {
            super::super::run(graph, operation, object, false, false)
        };
        for (operation, object, expected) in [
            ("eventTextures", Some(2), json!(["base.dds", "detail.dds"])),
            (
                "authoredTextureNames",
                None,
                json!([{"object":2,"name":"base.dds"},{"object":14,"name":"detail.dds"}]),
            ),
            (
                "textureSampler",
                Some(2),
                json!({"addressU":null,"addressV":2,"minFilter":3,"magFilter":4,"mipFilter":5}),
            ),
            ("textureSampler", Some(12), Value::Null),
        ] {
            let parsed = query(&native, operation, object).unwrap();
            let projected = query(&projected, operation, object).unwrap();
            assert_eq!(
                serde_json::to_vec(&parsed).unwrap(),
                serde_json::to_vec(&projected).unwrap()
            );
            assert_eq!(parsed, expected);
        }
        assert_eq!(
            query(&parsed_course(true), "eventTextures", Some(2)).unwrap_err(),
            "MapGeometry uses a shared scene node with no unique render owner",
        );
        let mut edited = native.clone();
        edited.object_mut(13).unwrap()["kind"] = json!("alpha");
        assert_eq!(
            query(&edited, "eventTextures", Some(2)).unwrap_err(),
            "Scene slot 8 is not texture",
        );
        edited.fields.remove(&42);
        assert_eq!(
            query(&edited, "authoredTextureNames", None).unwrap_err(),
            "Asset graph field reference is dangling",
        );
    }

    #[test]
    fn parsed_track_queries_match_compatibility_projection() {
        fn query(graph: &AssetGraph, operation: &str) -> Result<Value> {
            super::super::run(graph, operation, None, false, false)
        }
        let native = parsed_course(false);
        assert!(native.track_container(1).is_some());
        assert!(native.track_placement(8).is_some());
        let mut projected = native.clone();
        for id in projected.object_ids() {
            projected.object_mut(id).unwrap();
        }
        let vertex = projected.field(40).unwrap().clone();
        projected.fields.insert(40, vertex.into());
        assert!(projected.track_container(1).is_none());
        for operation in ["display", "houseDisplay", "coinPositions", "warpCamera"] {
            let native = query(&native, operation).unwrap();
            let projected = query(&projected, operation).unwrap();
            assert_eq!(
                serde_json::to_vec(&native).unwrap(),
                serde_json::to_vec(&projected).unwrap(),
                "{operation}",
            );
        }
        let house = query(&native, "houseDisplay").unwrap();
        assert!(house["parking"].is_null());
        assert_eq!(
            house["rider"]["position"][2],
            json!({"$float32":0xff800000_u32})
        );
        let display = query(&native, "display").unwrap();
        assert_eq!(display["minimap"].as_array().unwrap().len(), 2);
        assert_eq!(display["lensFlarePosition"], json!([8.0, 9.0, 10.0]));
        let coins = query(&native, "coinPositions").unwrap();
        assert_eq!(coins[0]["ordinal"], 29);
        assert_eq!(coins[0]["position"], json!({"x":2.0,"y":4.0,"z":0.0}));
        assert_eq!(
            query(&parsed_course(true), "coinPositions").unwrap_err(),
            "coin requires a unique instance ordinal",
        );
        let camera = query(&native, "warpCamera").unwrap();
        assert_eq!(camera["object"], 9);
        assert_eq!(camera["farClip"], json!({"$float32":0x7f800321_u32}));
        assert_eq!(camera["animatedOptics"], true);
        let pose = |graph| super::super::run(graph, "nodePose", Some(9), false, false).unwrap();
        let native_pose = pose(&native);
        assert_eq!(
            serde_json::to_vec(&native_pose).unwrap(),
            serde_json::to_vec(&pose(&projected)).unwrap(),
        );
        assert_eq!(
            native_pose[9].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(native_pose[11], json!({"$float32":0x7f800123_u32}));
        let vertices = |graph: &AssetGraph| {
            super::super::run(graph, "minimapVertices", Some(2), false, false).unwrap()
        };
        let native_vertices = vertices(&native);
        assert_eq!(
            serde_json::to_vec(&native_vertices).unwrap(),
            serde_json::to_vec(&vertices(&projected)).unwrap(),
        );
        assert_eq!(
            native_vertices[0][0].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(native_vertices[0][1], json!({"$float32":0xff800000_u32}));
        let mut wrapped = native.clone();
        wrapped.object_mut(12).unwrap()["vertexData"] =
            json!({"$field":40,"encoding":"new","id":40});
        assert_eq!(vertices(&wrapped), json!([]));
        let mut edited = native.clone();
        edited.object_mut(9).unwrap()["name"] = json!("another_camera");
        assert_eq!(query(&edited, "warpCamera").unwrap()["object"], 10);
    }

    #[test]
    fn native_minimap_preflight_preserves_projection_errors_and_field_overrides() {
        let check = |graph: AssetGraph, mut projected: AssetGraph| {
            for id in projected.object_ids() {
                projected.object_mut(id).unwrap();
            }
            for field in projected.fields.values_mut() {
                *field = field.compatibility_value().clone().into();
            }
            let raw = projected.object(2).unwrap();
            for depth in [0, 235, 243, 244, 247, 248, 249, 250, 253, 256, 257] {
                assert_eq!(
                    super::super::source::validate_track_object(&graph, 2, depth),
                    validate(&projected, raw, depth),
                    "depth {depth}"
                );
            }
            assert!(!graph.objects.track_node_projection_cached(2));
            assert!(!graph.objects.track_node_projection_cached(12));
            assert!(!graph.objects.track_record_projection_cached(13));
        };
        check(parsed_course(false), parsed_course(false));

        let dangling_fixture = |missing_vertex| {
            let mut graph = parsed_course(false);
            graph.objects.insert(15, json!({"$objectValue":404}));
            if missing_vertex {
                graph.fields.remove(&40);
            }
            graph
        };
        check(dangling_fixture(false), dangling_fixture(false));
        assert_eq!(
            parsed_minimap_vertices(&dangling_fixture(false), 2)
                .err()
                .unwrap(),
            "Asset graph object reference is dangling"
        );
        check(dangling_fixture(true), dangling_fixture(true));
        assert_eq!(
            parsed_minimap_vertices(&dangling_fixture(true), 2)
                .err()
                .unwrap(),
            "Asset graph field reference is dangling"
        );

        let cycle = || {
            let mut graph = parsed_course(false);
            graph.object_mut(11).unwrap()["children"] = json!([{"$objectValue":2}]);
            graph
        };
        check(cycle(), cycle());
        assert_eq!(
            parsed_minimap_vertices(&cycle(), 2).err().unwrap(),
            "Native track summary nesting exceeds limit"
        );

        let mut override_columns = parsed_course(false);
        override_columns
            .fields
            .insert(40, json!({"positions":[[7.0,-0.0,9.0]]}).into());
        assert!(parsed_minimap_vertices(&override_columns, 2)
            .unwrap()
            .is_none());
        let points =
            super::super::run(&override_columns, "minimapVertices", Some(2), false, false).unwrap();
        assert_eq!(serde_json::to_string(&points).unwrap(), "[[7.0,-0.0,9.0]]");
    }

    #[test]
    fn display_borrows_the_ordered_minimap_and_lens_occurrences() {
        let graph = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([
                (
                    1,
                    json!({"kind":"track","scene":{"$objectValue":999},"trackObjects":[{"$objectValue":2},{"$objectValue":3},{"$objectValue":2}]}),
                ),
                (
                    2,
                    json!({"kind":"ToMinimap","centerX":-0.0,"centerY":1.5,"scale":2,"canvasWidth":256,"canvasHeight":128,"padding":8}),
                ),
                (
                    3,
                    json!({"kind":"ToDummy","name":"lensflare","transform":{"position":[1,2,3]}}),
                ),
            ]).into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let display = super::super::run(&graph, "display", None, false, false).unwrap();
        assert_eq!(display["minimap"].as_array().unwrap().len(), 2);
        assert_eq!(display["minimap"][0], display["minimap"][1]);
        assert_eq!(
            display["minimap"][0]["centerX"].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(display["lensFlarePosition"], json!([1.0, 2.0, 3.0]));
    }

    #[test]
    fn lens_compatibility_preserves_duplicate_rejection_and_position_words() {
        let owner = json!({"kind":"ToDummy","name":"lensflare","position":[-0.0,{"$float32":0x7f800000_u32}]});
        let position = projected_lens_position(&json!({"kind":"track","objects":[owner]}))
            .unwrap()
            .unwrap();
        assert_eq!(position[0].to_bits(), (-0.0_f64).to_bits());
        assert_eq!(position[1], f64::INFINITY);
        assert!(position[2].is_nan());
        assert_eq!(
            projected_lens_position(&json!({"kind":"track","objects":[owner,owner]})).unwrap_err(),
            "lensflare requires at most one exact ToDummy owner, found 2"
        );
    }

    #[test]
    fn warp_camera_keeps_the_first_named_node_and_raw_optical_words() {
        let graph = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([
                (1, json!({"kind":"track","scene":{"$objectValue":2}})),
                (
                    2,
                    json!({"kind":"node","children":[{"$objectValue":5},{"$objectValue":3}]}),
                ),
                (
                    3,
                    json!({"kind":"node","name":"warpnextcamera_cam","className":"ReCamera","camera":{"projectionMode":0}}),
                ),
                (5, json!({"kind":"node","children":[{"$objectValue":4}]})),
                (
                    4,
                    json!({"kind":"node","name":"warpnextcamera_cam","className":"ReCamera","camera":{"projectionMode":1,"nearClip":-0.0,"farClip":{"$float32":0x7f800000_u32},"farClipController":{"$objectValue":999}}}),
                ),
            ]).into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let camera = super::super::run(&graph, "warpCamera", None, false, false).unwrap();
        assert_eq!(camera["object"], 4);
        assert_eq!(camera["projectionMode"], 1);
        assert_eq!(
            camera["nearClip"].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(camera["farClip"], json!({"$float32":0x7f800000_u32}));
        assert_eq!(camera["animatedOptics"], true);
    }
}

pub(super) fn read(graph: &AssetGraph, root: TrackSource<'_>) -> Result<TrackDisplay> {
    let mut minimap = Vec::new();
    let mut lens_owners = Vec::new();
    let mut lightning_effect = None;
    if root.is_track() {
        for object in root.placements(graph, true)? {
            let object = object?;
            if lightning_effect.is_none()
                && object.is_kind(TrackObjectKind::Basic)
                && object.name() == "track"
            {
                lightning_effect = match &object {
                    Placement::Parsed(p) => {
                        match p.property.and_then(|field| graph.typed_field(field.id)) {
                            Some(AssetField::Xml(xml)) => xml
                                .source
                                .children
                                .iter()
                                .find(|node| node.name == "LightningEffect")
                                .map(|node| serde_json::json!(node)),
                            _ => None,
                        }
                    }
                    Placement::Projected(p) => arr(&graph.resolve(&p["property"])?["children"])
                        .iter()
                        .find(|node| node["name"] == "LightningEffect")
                        .cloned(),
                };
            }
            minimap.extend(object.minimap());
            if object.is_kind(TrackObjectKind::Dummy) && object.name() == "lensflare" {
                lens_owners.push(object.position(graph)?);
            }
        }
    }
    Ok(TrackDisplay {
        settings: scene_settings(graph)?,
        minimap,
        lightning_effect,
        lens_flare_position: lens_position(lens_owners.into_iter())?
            .map(|axes| axes.map(TrackNumber::new)),
    })
}

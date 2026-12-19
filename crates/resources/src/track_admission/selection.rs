use super::{arr, n, text};
use crate::{
    asset_graph::ObjectRef,
    mesh_fields::{nonfinite, vector_projection_height, AssetXml, RigidMesh, VertexMesh},
    object_parser::{
        nodes::TrackNode,
        placement::{TrackObjectKind, TrackPlacement},
        track::TrackContainer,
        track_auxiliary::{MorphData, TrackAdmissionReference, TrackRecord},
    },
    AssetField, AssetGraph, Result,
};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrackObject {
    Other,
    Movable,
    MovableNode,
}

impl TrackObject {
    fn from_kind(kind: &str, has_node: bool) -> Self {
        if kind != "ToMovableObject" {
            Self::Other
        } else if has_node {
            Self::MovableNode
        } else {
            Self::Movable
        }
    }
}

enum SelectionKind {
    Movable,
    MapMotion,
    DummyRoots,
    Unknown,
}

struct LedgerOccurrence<'a> {
    index: f64,
    name: &'a str,
    admitted: bool,
    map_motion: bool,
    dummy_root: bool,
}

pub(super) struct SelectionRequest<'a> {
    kind: SelectionKind,
    occurrences: Vec<LedgerOccurrence<'a>>,
}

impl<'a> SelectionRequest<'a> {
    pub(super) fn from_wire(input: &'a Value) -> Self {
        let kind = match text(&input["selection"]) {
            "movable" => SelectionKind::Movable,
            "mapMotion" => SelectionKind::MapMotion,
            "dummyRoots" => SelectionKind::DummyRoots,
            _ => SelectionKind::Unknown,
        };
        let occurrences = arr(&input["ledger"]["records"])
            .iter()
            .filter_map(|record| {
                let occurrence = &record["occurrence"];
                if occurrence["kind"] != "track-object" {
                    return None;
                }
                let reason = text(&record["reason"]);
                Some(LedgerOccurrence {
                    index: n(&occurrence["index"]),
                    name: text(&occurrence["name"]),
                    admitted: record["decision"] == "admit",
                    map_motion: reason == "map-item-runtime-admitted"
                        || (record["decision"] == "omit"
                            && reason == "excluded-nonboost-item-runtime"
                            && ["banana", "waterMine"].contains(&text(&occurrence["detail"]))),
                    dummy_root: reason == "movable-dummy-visual-admitted",
                })
            })
            .collect();
        Self { kind, occurrences }
    }

    pub(super) fn select(&self, objects: &[TrackObject]) -> Result<Vec<usize>> {
        match self.kind {
            SelectionKind::DummyRoots => self
                .occurrences
                .iter()
                .filter(|entry| entry.dummy_root)
                .map(|entry| {
                    // Dummy selection historically converts malformed indices
                    // before looking up the object. Keep that wire behavior.
                    let index = entry.index as usize;
                    if objects.get(index) != Some(&TrackObject::MovableNode) {
                        return Err(format!(
                            "ToMovableObject {} is missing its nested item scene",
                            entry.name
                        ));
                    }
                    Ok(index)
                })
                .collect(),
            SelectionKind::Movable | SelectionKind::MapMotion => {
                let map_motion = matches!(self.kind, SelectionKind::MapMotion);
                Ok(objects
                    .iter()
                    .enumerate()
                    .filter_map(|(index, object)| {
                        let eligible = if map_motion {
                            *object == TrackObject::MovableNode
                        } else {
                            *object != TrackObject::Other
                        };
                        (eligible
                            && self.occurrences.iter().any(|entry| {
                                entry.index == index as f64
                                    && if map_motion {
                                        entry.map_motion
                                    } else {
                                        entry.admitted
                                    }
                            }))
                        .then_some(index)
                    })
                    .collect())
            }
            SelectionKind::Unknown => Ok(Vec::new()),
        }
    }

    pub(super) fn select_from_projected_root(&self, root: &Value) -> Result<Vec<usize>> {
        if root["kind"] != "track" {
            return Ok(Vec::new());
        }
        let objects = arr(&root["trackObjects"])
            .iter()
            .map(|object| {
                TrackObject::from_kind(text(&object["kind"]), object["object"]["kind"] == "node")
            })
            .collect::<Vec<_>>();
        self.select(&objects)
    }
}

// Validate the unchanged expand() depth contract without cloning shared meshes.
// Only reference targets are memoized; numeric vertex/key arrays allocate no
// cache entries. The cached height is checked at every occurrence's own depth.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum ExpansionKey {
    Projected(*const Value),
    Vertex(*const VertexMesh),
    Rigid(*const RigidMesh),
    Skin(*const crate::SkinMesh),
    Xml(*const AssetXml),
    Placement(*const TrackPlacement),
    Course(*const TrackContainer),
    Scene(*const TrackNode),
    TrackRecord(*const TrackRecord),
    Morph(*const MorphData),
}

fn local_height(
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
    key: ExpansionKey,
    read: impl FnOnce() -> usize,
) -> usize {
    let height = cache.entry(key).or_insert_with(|| Some(read()));
    height.expect("local field depths do not follow references")
}

fn check_height(depth: usize, height: usize) -> Result<usize> {
    if depth + height > 256 {
        Err("Native admission nesting exceeds limit".into())
    } else {
        Ok(height)
    }
}

fn typed_field_height(
    graph: &AssetGraph,
    field: Option<&AssetField>,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<Option<usize>> {
    let height = match field {
        Some(AssetField::Vertex(mesh)) => Some(vertex_reference_height(graph, mesh, depth, cache)?),
        Some(AssetField::Rigid(mesh)) => Some(
            1 + local_height(cache, ExpansionKey::Rigid(mesh.as_ref()), || {
                mesh.projection_height()
            }),
        ),
        Some(AssetField::Skin(mesh)) => Some(
            1 + local_height(cache, ExpansionKey::Skin(mesh.as_ref()), || {
                mesh.projection_height()
            }),
        ),
        Some(AssetField::Xml(xml)) => Some(
            1 + local_height(
                cache,
                ExpansionKey::Xml(xml.as_ref()),
                // Each child adds two JSON levels. Descendants beyond 128
                // XML edges already exceed the admission depth limit.
                || xml.source.projection_height(128),
            ),
        ),
        Some(AssetField::Morph(morph)) => Some(morph_reference_height(graph, morph, depth, cache)?),
        Some(AssetField::Text(_)) => Some(1),
        Some(AssetField::Keys(keys)) => Some(1 + keys.projection_height()),
        _ => None,
    };
    if let Some(height) = height {
        check_height(depth, height)?;
    }
    Ok(height)
}

fn vertex_reference_height(
    graph: &AssetGraph,
    mesh: &VertexMesh,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    let key = ExpansionKey::Vertex(mesh);
    if let Some(height) = cached_height(cache, key, depth) {
        return height;
    }
    cache.insert(key, None);
    let (before, after) = mesh.local_projection_heights();
    let mut height = check_height(depth, 1 + before)?;
    if let Some(id) = mesh.property_id() {
        height = height.max(2 + object_reference_height(graph, id, depth + 2, true, cache)?);
    }
    height = height.max(check_height(depth, 1 + after)?);
    cache.insert(key, Some(height));
    Ok(height)
}

fn cached_height(
    cache: &HashMap<ExpansionKey, Option<usize>>,
    key: ExpansionKey,
    depth: usize,
) -> Option<Result<usize>> {
    cache
        .get(&key)
        .map(|height| check_height(depth, height.unwrap_or(257)))
}

fn expansion_height(
    graph: &AssetGraph,
    value: &Value,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
    memoize: bool,
) -> Result<usize> {
    let nesting = || "Native admission nesting exceeds limit".to_owned();
    if depth > 256 {
        return Err(nesting());
    }
    let key = ExpansionKey::Projected(value);
    if memoize {
        if let Some(height) = cache.get(&key) {
            return match height {
                Some(height) if *height <= 256 - depth => Ok(*height),
                _ => Err(nesting()),
            };
        }
        cache.insert(key, None);
    }
    let reference_id = |reference: &Value| {
        reference
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or("Asset graph reference ID is outside u16")
    };
    // In the compatibility walker, a resident road value takes precedence
    // over other keys on the same edited reference object.
    let road_id = value
        .get("$objectValue")
        .and_then(|id| reference_id(id).ok())
        .filter(|id| graph.road_records(*id).is_some());
    let wrapper = value.get("$object").is_some() || value.get("$field").is_some();
    let reference_height = if let Some(id) = road_id {
        Some(object_reference_height(graph, id, depth, false, cache)?)
    } else if let Some(id) = value.get("$object").or_else(|| value.get("$objectValue")) {
        let id = reference_id(id)?;
        let same_value = matches!(graph.object_ref(id), Some(ObjectRef::Projected(target)) if std::ptr::eq(target, value));
        (wrapper || !same_value)
            .then(|| {
                object_reference_height(graph, id, depth, value.get("$object").is_some(), cache)
            })
            .transpose()?
    } else if let Some(id) = value.get("$field").or_else(|| value.get("$fieldValue")) {
        let id = reference_id(id)?;
        let same_value = matches!(graph.typed_field(id), Some(AssetField::Data(target)) if std::ptr::eq(target, value));
        (wrapper || !same_value)
            .then(|| field_reference_height(graph, id, depth, cache))
            .transpose()?
    } else {
        None
    };
    if let Some(height) = reference_height {
        if memoize {
            cache.insert(key, Some(height));
        }
        return Ok(height);
    }
    let mut height = 0;
    match value {
        Value::Array(values) => {
            for child in values {
                height = height.max(1 + expansion_height(graph, child, depth + 1, cache, false)?);
            }
        }
        Value::Object(values) => {
            for (name, child) in values {
                // Identical to expand(): occurrence metadata is omitted and
                // slots are projected to bool/null without traversing values.
                if [
                    "rootOccurrence",
                    "childOccurrences",
                    "trackObjectOccurrences",
                    "vertexDataOccurrence",
                    "additionalPropertyOccurrence",
                    "objectOccurrence",
                    "transformOccurrence",
                    "positionOccurrence",
                    "rotationOccurrence",
                    "scaleOccurrence",
                    "sourceBytes",
                    "slots",
                ]
                .contains(&name.as_str())
                {
                    continue;
                }
                height = height.max(1 + expansion_height(graph, child, depth + 1, cache, false)?);
            }
        }
        _ => {}
    }
    if memoize {
        cache.insert(key, Some(height));
    }
    Ok(height)
}

// Occurrence wrappers expand to {encoding,id,value}, not to the underlying
// value. Unusual shapes retain the full legacy path instead of guessing schema.
pub(super) fn selection_value<'a>(
    graph: &'a AssetGraph,
    mut value: &'a Value,
) -> Result<Option<&'a Value>> {
    for _ in 0..=256 {
        if value.get("$object").is_some() || value.get("$field").is_some() {
            return Ok(None);
        }
        if let Some((object, _)) = graph.road_for_ref(value) {
            return Ok(Some(object));
        }
        let resolved = graph.resolve(value)?;
        if std::ptr::eq(value, resolved) {
            return Ok(Some(value));
        }
        value = resolved;
    }
    Ok(None)
}

pub(super) fn value_object_id(reference: &Value) -> Option<u16> {
    if reference.get("$object").is_some() || reference.get("$field").is_some() {
        return None;
    }
    u16::try_from(reference["$objectValue"].as_u64()?).ok()
}

fn parsed_selection(graph: &AssetGraph, id: u16) -> Option<TrackObject> {
    let object = graph.track_placement(id)?;
    if object.kind != TrackObjectKind::Movable {
        return Some(TrackObject::Other);
    }
    let id = object.object()?;
    match graph.object_ref(id)? {
        ObjectRef::Track(_) => Some(TrackObject::MovableNode),
        ObjectRef::TrackRecord(_) | ObjectRef::Course(_) | ObjectRef::Placement(_) => {
            Some(TrackObject::Movable)
        }
        ObjectRef::Projected(row)
            if row.get("$object").is_none()
                && row.get("$objectValue").is_none()
                && row.get("$field").is_none()
                && row.get("$fieldValue").is_none() =>
        {
            row["kind"]
                .as_str()
                .map(|kind| TrackObject::from_kind("ToMovableObject", kind == "node"))
        }
        _ => None,
    }
}

fn projected_selection(graph: &AssetGraph, object: &Value) -> Result<Option<TrackObject>> {
    let Some(object) = selection_value(graph, object)? else {
        return Ok(None);
    };
    let Some(kind) = object["kind"].as_str() else {
        return Ok(None);
    };
    let has_node = if kind == "ToMovableObject" {
        let Some(nested) = selection_value(graph, &object["object"])? else {
            return Ok(None);
        };
        let Some(kind) = nested["kind"].as_str() else {
            return Ok(None);
        };
        kind == "node"
    } else {
        false
    };
    Ok(Some(TrackObject::from_kind(kind, has_node)))
}

pub(super) fn parsed_selections(
    graph: &AssetGraph,
    course: &TrackContainer,
) -> Result<Option<Vec<TrackObject>>> {
    let mut metadata = Vec::with_capacity(course.objects.len());
    for occurrence in &course.objects {
        let id = occurrence.id;
        let selected = if let Some(selected) = parsed_selection(graph, id) {
            Some(selected)
        } else {
            let raw = graph
                .object(id)
                .ok_or("Asset graph object reference is dangling")?;
            projected_selection(graph, raw)?
        };
        let Some(selected) = selected else {
            return Ok(None);
        };
        metadata.push(selected);
    }
    Ok(Some(metadata))
}

pub(super) fn selection_root(graph: &AssetGraph, raw: &Value) -> Result<Option<Vec<TrackObject>>> {
    if raw["kind"] != "track"
        || raw.get("$object").is_some()
        || raw.get("$field").is_some()
        || !std::ptr::eq(raw, graph.resolve(raw)?)
    {
        return Ok(None);
    }
    let Some(objects) = raw["trackObjects"].as_array() else {
        return Ok(None);
    };
    let mut metadata = Vec::with_capacity(objects.len());
    for object in objects {
        let selected = if let Some(selected) =
            value_object_id(object).and_then(|id| parsed_selection(graph, id))
        {
            Some(selected)
        } else {
            projected_selection(graph, object)?
        };
        let Some(selected) = selected else {
            return Ok(None);
        };
        metadata.push(selected);
    }
    validate_expansion(graph, raw)?;
    Ok(Some(metadata))
}

fn field_reference_height(
    graph: &AssetGraph,
    id: u16,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    check_height(depth, 0)?;
    let field = graph
        .typed_field(id)
        .ok_or("Asset graph field reference is dangling")?;
    if let Some(height) = typed_field_height(graph, Some(field), depth, cache)? {
        return Ok(height);
    }
    Ok(1 + expansion_height(graph, field.compatibility_value(), depth + 1, cache, true)?)
}

fn morph_reference_height(
    graph: &AssetGraph,
    morph: &MorphData,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    let key = ExpansionKey::Morph(morph);
    if let Some(height) = cached_height(cache, key, depth) {
        return height;
    }
    cache.insert(key, None);
    // One level for the field reference, followed by the record array and the
    // record's key field. The same key can occur at multiple graph depths.
    let mut height = check_height(depth, 1)?;
    for (keys, columns_height) in morph.admission_rows() {
        let keys_height = field_reference_height(graph, keys, depth + 3, cache)?;
        height = height.max(check_height(
            depth,
            2 + columns_height.max(1 + keys_height),
        )?);
    }
    cache.insert(key, Some(height));
    Ok(height)
}

fn object_reference_height(
    graph: &AssetGraph,
    id: u16,
    depth: usize,
    occurrence_wrapper: bool,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    check_height(depth, 0)?;
    let object = graph
        .object_ref(id)
        .ok_or("Asset graph object reference is dangling")?;
    let target_depth = depth + 1;
    let height = match object {
        ObjectRef::Track(node) => scene_height(graph, node, target_depth, cache)?,
        ObjectRef::TrackRecord(record) => track_record_height(graph, record, target_depth, cache)?,
        ObjectRef::Placement(placement) => {
            placement_height(graph, id, placement, target_depth, cache)?
        }
        ObjectRef::Course(course) => course_height(graph, course, target_depth, cache)?,
        _ => {
            if let Some((base, road)) = (!occurrence_wrapper).then(|| graph.road(id)).flatten() {
                expansion_height(graph, base, target_depth, cache, true)?.max(road.wire_height)
            } else {
                expansion_height(
                    graph,
                    graph.object(id).expect("validated object identity"),
                    target_depth,
                    cache,
                    true,
                )?
            }
        }
    };
    check_height(depth, 1 + height)
}

fn track_record_height(
    graph: &AssetGraph,
    record: &TrackRecord,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    let key = ExpansionKey::TrackRecord(record);
    if let Some(height) = cached_height(cache, key, depth) {
        return height;
    }
    cache.insert(key, None);
    let mut height = 0;
    record.admission_references(|reference| {
        let field = match reference {
            TrackAdmissionReference::Local(local) => check_height(depth, local)?,
            TrackAdmissionReference::Field(id) => {
                1 + field_reference_height(graph, id, depth + 1, cache)?
            }
            TrackAdmissionReference::ObjectValue { id, field_depth } => {
                field_depth + object_reference_height(graph, id, depth + field_depth, false, cache)?
            }
            TrackAdmissionReference::ObjectOccurrence { id, field_depth } => {
                field_depth + object_reference_height(graph, id, depth + field_depth, true, cache)?
            }
        };
        height = height.max(field);
        Ok(())
    })?;
    cache.insert(key, Some(height));
    Ok(height)
}

fn scene_height(
    graph: &AssetGraph,
    node: &TrackNode,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    let key = ExpansionKey::Scene(node);
    if let Some(height) = cached_height(cache, key, depth) {
        return height;
    }
    cache.insert(key, None);
    let core = &node.core;
    let mut height = check_height(depth, 1)?;
    // Walk references in the projected field order. Wrapper and array levels
    // count even though the typed parser no longer needs to construct them.
    if let Some(property) = core.property {
        height = height.max(1 + field_reference_height(graph, property.id(), depth + 1, cache)?);
    }
    let bounds = [&core.bounds0, &core.bounds1];
    let bounds_height = 3 + usize::from(
        bounds
            .iter()
            .any(|bound| bound.min.iter().chain(&bound.max).any(nonfinite)),
    );
    height = height.max(check_height(depth, bounds_height)?);
    if let Some(camera) = node.camera() {
        for (scalar, controller) in [
            (camera.far_clip, camera.far_clip_controller),
            (
                camera.field_of_view_degrees,
                camera.field_of_view_controller,
            ),
            (camera.near_clip, camera.near_clip_controller),
        ] {
            height = height.max(check_height(depth, 2 + usize::from(nonfinite(&scalar)))?);
            if let Some(controller) = controller {
                height = height.max(
                    2 + object_reference_height(graph, controller.id, depth + 2, false, cache)?,
                );
            }
        }
    }
    for child in &core.children {
        height = height.max(2 + object_reference_height(graph, child.id, depth + 2, false, cache)?);
    }
    height = height.max(check_height(
        depth,
        2 + usize::from(core.position.iter().any(nonfinite)),
    )?);
    height = height.max(check_height(
        depth,
        1 + usize::from(nonfinite(&core.scalar)),
    )?);
    let vertex = node.vertex_field();
    if let Some(geometry) = node.geometry_field().filter(|_| vertex.is_none()) {
        height = height.max(1 + field_reference_height(graph, geometry, depth + 1, cache)?);
    }
    height = height.max(check_height(
        depth,
        2 + usize::from(core.scale.iter().any(nonfinite)),
    )?);
    for slot in core.slots.iter().flatten() {
        height = height.max(2 + object_reference_height(graph, slot.id, depth + 2, true, cache)?);
    }
    if let Some(sort_depth) = node.sort_depth() {
        height = height.max(check_height(
            depth,
            1 + usize::from(nonfinite(&sort_depth)),
        )?);
    }
    height = height.max(check_height(depth, vector_projection_height(&core.basis))?);
    if let Some(vertex) = vertex {
        height = height.max(1 + field_reference_height(graph, vertex, depth + 1, cache)?);
    }
    cache.insert(key, Some(height));
    Ok(height)
}

fn placement_height(
    graph: &AssetGraph,
    id: u16,
    placement: &TrackPlacement,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    let key = ExpansionKey::Placement(placement);
    if let Some(height) = cached_height(cache, key, depth) {
        return height;
    }
    cache.insert(key, None);
    let (before, after) = placement.admission_heights();
    let mut height = check_height(depth, before)?;
    // The nested object precedes the XML property in the projected key order.
    if let Some(object) = placement.object() {
        height = height.max(1 + object_reference_height(graph, object, depth + 1, false, cache)?);
    }
    if let Some(property) = placement.property {
        height = height.max(1 + field_reference_height(graph, property.id, depth + 1, cache)?);
    }
    if let Some(road) = graph.road_records(id) {
        height = height.max(check_height(depth, road.wire_height)?);
    }
    height = height.max(check_height(depth, after)?);
    cache.insert(key, Some(height));
    Ok(height)
}

fn course_height(
    graph: &AssetGraph,
    course: &TrackContainer,
    depth: usize,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<usize> {
    let key = ExpansionKey::Course(course);
    if let Some(height) = cached_height(cache, key, depth) {
        return height;
    }
    cache.insert(key, None);
    check_height(depth, 1)?;
    let mut height = 1 + object_reference_height(graph, course.scene.id, depth + 1, false, cache)?;
    for placement in &course.objects {
        height =
            height.max(2 + object_reference_height(graph, placement.id, depth + 2, false, cache)?);
    }
    cache.insert(key, Some(height));
    Ok(height)
}

pub(super) fn validate_course_expansion(graph: &AssetGraph, course: &TrackContainer) -> Result<()> {
    course_height(graph, course, 0, &mut HashMap::new()).map(|_| ())
}

fn validate_selected_occurrences(
    graph: &AssetGraph,
    ids: impl IntoIterator<Item = u16>,
    cache: &mut HashMap<ExpansionKey, Option<usize>>,
) -> Result<()> {
    for id in ids {
        object_reference_height(graph, id, 2, false, cache)?;
    }
    Ok(())
}

pub(super) fn validate_native_selection(
    graph: &AssetGraph,
    ids: impl IntoIterator<Item = u16>,
) -> Result<()> {
    validate_selected_occurrences(graph, ids, &mut HashMap::new())
}

pub(super) fn validate_placement_expansion(graph: &AssetGraph, id: u16) -> Result<()> {
    let mut cache = HashMap::new();
    if let Some(placement) = graph.track_placement(id) {
        placement_height(graph, id, placement, 0, &mut cache)?;
    } else {
        let raw = graph
            .object(id)
            .ok_or("Native admission object identity missing")?;
        expansion_height(graph, raw, 0, &mut cache, true)?;
    }
    Ok(())
}

pub(super) fn validate_expansion(graph: &AssetGraph, raw: &Value) -> Result<()> {
    expansion_height(graph, raw, 0, &mut HashMap::new(), true).map(|_| ())
}

pub(super) fn validate_selected_expansions<'a>(
    graph: &AssetGraph,
    objects: impl IntoIterator<Item = &'a Value>,
) -> Result<()> {
    let mut heights = HashMap::new();
    for object in objects {
        expansion_height(graph, object, 2, &mut heights, true)?;
    }
    Ok(())
}

//! Cold course admission owns authored eligibility and geometry selection. These
//! results grant no new capabilities: unsupported metadata remains blocked using
//! the established policy and error order. Callers retain their identity aliases.
mod cameras_and_spawns;
mod event;
mod record;
mod sections;
mod selection;
mod surfaces;

use crate::{
    object_parser::{
        placement::{TrackObjectKind, TrackPlacement},
        track::TrackContainer,
    },
    resource_number,
    track_summary::AdmissionScene,
    AssetGraph, Result,
};
use cameras_and_spawns::admit_object;
use event::{event, parsed_event, parsed_event_runtime};
use record::{
    record, AdmissionBase, AdmissionRecord, Decision, OccurrenceInput, ParsedPlacementSource,
    ParsedProperty, PlacementIdentity, Provenance, Rule,
};
use sections::{
    ledger, obstacle, parsed_obstacle, parsed_obstacle_runtime, runtime_issues,
    runtime_obstacles_allowed, runtime_omission, selected_indices, LedgerCourse, LedgerObject,
    LedgerOccurrences, LedgerOptions, RuntimeIssueObject,
};
use selection::{
    parsed_selections, selection_root, selection_value, validate_course_expansion,
    validate_expansion, validate_native_selection, validate_placement_expansion,
    validate_selected_expansions, value_object_id, SelectionRequest,
};
use serde_json::{json, Value};
use std::borrow::Cow;
use surfaces::{route_record, RouteOptions};

pub(super) fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub(super) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub(super) fn cstr(s: &str) -> &str {
    s.split('\0').next().unwrap_or("")
}
pub(super) fn n(v: &Value) -> f64 {
    resource_number(v).unwrap_or(f64::NAN)
}
pub(super) fn attr<'a>(p: &'a Value, name: &str) -> Option<&'a str> {
    arr(&p["attributes"])
        .iter()
        .find(|a| cstr(text(&a["name"])) == name)
        .map(|a| text(&a["value"]))
}
pub(super) fn child<'a>(p: &'a Value, name: &str) -> Option<&'a Value> {
    arr(&p["children"])
        .iter()
        .find(|c| cstr(text(&c["name"])) == name)
}
pub(super) fn object_type(p: &Value) -> Option<&str> {
    child(p, "object").and_then(|o| attr(o, "type")).map(cstr)
}
pub(super) fn label(node: &Value) -> &str {
    if text(&node["name"]).is_empty() {
        text(&node["className"])
    } else {
        text(&node["name"])
    }
}
pub fn expand(graph: &AssetGraph, value: &Value, depth: usize) -> Result<Value> {
    if depth > 256 {
        return Err("Native admission nesting exceeds limit".into());
    }
    let resolved = graph.resolve(value)?;
    if value.get("$object").is_some() || value.get("$field").is_some() {
        return Ok(
            json!({"encoding":value["encoding"],"id":value["id"],"value":expand(graph,resolved,depth+1)?}),
        );
    }
    if !std::ptr::eq(value, resolved) {
        return expand(graph, resolved, depth + 1);
    }
    Ok(match value {
        Value::Array(v) => Value::Array(
            v.iter()
                .map(|v| expand(graph, v, depth + 1))
                .collect::<Result<_>>()?,
        ),
        Value::Object(v) => {
            let mut out = serde_json::Map::new();
            for (k, v) in v {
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
                ]
                .contains(&k.as_str())
                {
                    continue;
                }
                if k == "slots" {
                    out.insert(
                        k.clone(),
                        Value::Array(
                            arr(v)
                                .iter()
                                .map(|v| {
                                    if v.is_null() {
                                        Value::Null
                                    } else {
                                        json!(true)
                                    }
                                })
                                .collect(),
                        ),
                    );
                } else {
                    out.insert(k.clone(), expand(graph, v, depth + 1)?);
                }
            }
            Value::Object(out)
        }
        _ => value.clone(),
    })
}
pub(super) fn bytes(v: &Value) -> &[Value] {
    if v["$bytes"].is_array() {
        arr(&v["$bytes"])
    } else {
        arr(v)
    }
}
pub(super) fn integer(v: f64, max: f64) -> bool {
    v.is_finite() && v.fract() == 0. && v >= 0. && v <= max
}
fn item_grid(mode: &str) -> bool {
    matches!(mode, "item-individual" | "item-team")
}

// The item grid shares the obstacle and hazard runtime, but also admits
// placements marked onlyItemGame. Keep this separate from loader omission.
fn shared_course(mode: &str) -> bool {
    shared(mode) || item_grid(mode)
}

pub(super) fn shared(mode: &str) -> bool {
    [
        "time-attack",
        "challenger",
        "speed-individual",
        "school-speed",
    ]
    .contains(&mode)
}
pub(super) fn omits(mode: &str) -> bool {
    shared(mode) || mode == "speed-team"
}
fn omitted<'a>(base: AdmissionBase<'a>, reason: &'static str) -> AdmissionRecord<'a> {
    record(
        base,
        Rule {
            producer: "TRACKDATA TrackObject record",
            consumer: ("omitted by policy").into(),
            owner: "no runtime object created",
            lifecycle: "not applicable",
            order: "no ordering placeholder created",
            decision: Decision::Omit,
            reason,
        },
    )
}
fn blocked<'a>(base: AdmissionBase<'a>, reason: &'static str) -> AdmissionRecord<'a> {
    record(
        base,
        Rule {
            producer: "TRACKDATA TrackObject record",
            consumer: ("not implemented").into(),
            owner: "not implemented",
            lifecycle: "not implemented",
            order: "not implemented",
            decision: Decision::Block,
            reason,
        },
    )
}
pub(super) fn movable_type(object: &Value) -> &str {
    movable_type_label(object_type(&object["property"]))
}
pub(super) fn movable_type_label(kind: Option<&str>) -> &str {
    kind.map(|s| if s.is_empty() { "<empty>" } else { s })
        .unwrap_or("<missing>")
}
pub(super) fn only_item(object: &Value) -> bool {
    only_item_property(&object["property"])
}
fn only_item_property(property: &Value) -> bool {
    child(property, "object")
        .and_then(|o| attr(o, "onlyItemGame"))
        .is_some_and(|v| cstr(&v.to_lowercase()) == "true")
}
struct ObjectAdmissionRequest<'a> {
    mode: &'a str,
    provenance: Provenance,
    index: usize,
    lensflare_count: usize,
    course_sound: bool,
    coins: bool,
    map_item: bool,
    training: bool,
}

impl<'a> ObjectAdmissionRequest<'a> {
    fn from_wire(input: &'a Value) -> Self {
        Self {
            mode: input["mode"].as_str().unwrap_or("strict"),
            provenance: Provenance::from_wire(&input["provenance"]),
            index: n(&input["index"]) as usize,
            lensflare_count: n(&input["lensflareCount"]) as usize,
            course_sound: input["courseSound"] == true,
            coins: input["coins"] == true,
            map_item: input["mapItem"] == true,
            training: input["training"] != false,
        }
    }

    fn admit(&self, occurrence: &OccurrenceInput<'_>) -> Result<AdmissionRecord<'_>> {
        admit_object(
            occurrence,
            self.index,
            self.mode,
            &self.provenance,
            self.lensflare_count,
            self.course_sound,
            self.coins,
            self.map_item,
            self.training,
        )
    }
}

fn collect_invisible_nodes(
    graph: &AssetGraph,
    object_id: u16,
    parent_inv: bool,
    out: &mut Vec<u16>,
) {
    let Some(node) = graph.track_node(object_id) else {
        return;
    };
    let class = node.core.class();
    if parent_inv && matches!(class, "ReTriList" | "ReTriStrip") && !out.contains(&object_id) {
        out.push(object_id);
    }
    let children_invisible = node
        .core
        .property
        .and_then(|reference| match graph.typed_field(reference.id()) {
            Some(crate::AssetField::Xml(xml)) => Some(&xml.source),
            _ => None,
        })
        .is_some_and(|xml| xml.children.iter().any(|child| cstr(&child.name) == "inv"));
    for child in &node.core.children {
        collect_invisible_nodes(graph, child.id, children_invisible, out);
    }
}

/// Positions in the same Y-up coordinates as the race driver.
pub fn story_targets(graph: &AssetGraph) -> Result<Vec<[f64; 3]>> {
    let course = graph.root_course().ok_or("track has no course")?;
    let mut targets = std::collections::BTreeMap::new();
    for id in course.placement_ids() {
        let Some(p) = graph.track_placement(id) else {
            continue;
        };
        if p.kind != TrackObjectKind::Dummy {
            continue;
        }
        let Some(index) = p
            .name
            .strip_prefix("target")
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let [x, y, z] = p
            .transform()
            .ok_or("missing target pose")?
            .position
            .map(|v| f64::from(f32::from_bits(v.0)));
        if ![x, y, z].iter().all(|v| v.is_finite()) || targets.insert(index, [x, z, -y]).is_some() {
            return Err("invalid target position or id".into());
        }
    }
    Ok(targets.into_values().collect())
}

pub fn story_cubes(graph: &AssetGraph) -> Result<Vec<[f64; 3]>> {
    let course = graph.root_course().ok_or("track has no course")?;
    let mut out = Vec::new();
    for id in course.placement_ids() {
        let Some(p) = graph.track_placement(id) else {
            continue;
        };
        if p.kind != TrackObjectKind::ItemCube {
            continue;
        }
        let t = p.transform().ok_or("missing item cube pose")?;
        let [x, y, z] = t.position.map(|v| f64::from(f32::from_bits(v.0)));
        if ![x, y, z].iter().all(|v| v.is_finite()) {
            return Err("invalid cube position".into());
        }
        out.push([x, z, -y]);
    }
    Ok(out)
}

/// Admits the authored runtime feature set for a parsed track graph.
///
/// Events and obstacles are decoded from their TrackObject / movable entries
/// using the same admission rules as the track ledger. Shared map-item
/// descriptors are independent of the item-mode cube count.
pub fn runtime_features(graph: &AssetGraph, mode: &str) -> Result<Value> {
    runtime_features_for_track(graph, mode, "")
}

/// Builds desktop race features for a concrete track identity. The identity is
/// needed because the legacy shared TimeAttack stage only enabled the authored
/// factory force-zone map item for `factory_I02`.
pub fn runtime_features_for_track(graph: &AssetGraph, mode: &str, track_id: &str) -> Result<Value> {
    let course = graph
        .root_course()
        .ok_or("track has no course container for runtime admission")?;
    let mut events = Vec::new();
    let mut obstacles = Vec::new();
    let mut course_sounds = Vec::new();
    let mut course_sound_issues = Vec::new();
    let mut sound_ids = std::collections::HashSet::new();
    let course_audio = shared_course(mode) && mode != "school-speed";
    let mut dummy_visual_roots = Vec::new();
    let mut invisible_nodes = Vec::new();
    let mut map_item_descriptors = Vec::new();
    let mut map_item_occurrences = Vec::new();
    let mut item_cubes = 0usize;
    let omit = runtime_omission(mode, false);
    // Only this course has verified legacy force-zone admission.
    const FORCE_ZONE_TRACK: &str = "factory_I02";
    let factory_track = track_id
        .rsplit(['/', '\\'])
        .next()
        .is_some_and(|id| id.eq_ignore_ascii_case(FORCE_ZONE_TRACK));
    for (index, id) in course.placement_ids().enumerate() {
        let Some(placement) = graph.track_placement(id) else {
            continue;
        };
        if placement.kind == TrackObjectKind::ItemCube {
            item_cubes += 1;
            continue;
        }
        let dummy = placement.kind == TrackObjectKind::Dummy;
        if placement.kind != TrackObjectKind::Movable
            && !(course_audio && dummy && placement.name.starts_with("sound"))
        {
            continue;
        }
        let Some(property) = ParsedProperty::read(graph, placement) else {
            continue;
        };
        if omit && property.only_item {
            continue;
        }
        // Placement sound is a sibling of object/road. Never walk the render
        // subtree here: it may mirror the very same placement sound.
        if course_audio && sound_ids.insert(id) {
            if let (Some(node), Some(transform)) = (property.sound, placement.transform()) {
                // Distinct placements may share a display name and use different clips.
                match event::placement_sound(node) {
                    Ok(config) => course_sounds.push(
                        json!({"placementObjectId":id, "config":config, "position":transform.position}),
                    ),
                    Err(reason) => course_sound_issues.push(json!({"placementObjectId":id,"reason":reason})),
                }
            }
        }
        if dummy {
            continue;
        }
        let map_kind = match property.movable_type {
            Some("banana" | "mine" | "mineHidden" | "waterMine") if shared_course(mode) => {
                property.movable_type
            }
            Some("forceZone") if factory_track && shared_course(mode) => property.movable_type,
            _ => None,
        };
        if let Some(kind) = map_kind {
            let root_id = placement.object();
            if let Some(root_id) = root_id {
                collect_invisible_nodes(graph, root_id, false, &mut invisible_nodes);
            }
            map_item_occurrences.push(json!(index));
            map_item_descriptors.push(json!({
                "kind": kind,
                "name": placement.name,
                "placementIndex": index,
                "placementObjectId": id,
                "renderRootObjectId": root_id,
                "transform": placement.transform(),
                "model": property.model,
                "size": property.size,
            }));
        }
        let Some(root_id) = placement.object() else {
            continue;
        };
        match property.movable_type {
            Some("event") => {
                if let Some((admission, binding_object_ids, model_points)) =
                    parsed_event_runtime(graph, placement)
                {
                    collect_invisible_nodes(graph, root_id, false, &mut invisible_nodes);
                    let admission = serde_json::to_value(&admission).map_err(|e| e.to_string())?;
                    events.push(json!({
                        "name": placement.name,
                        "placementObjectId": id,
                        "renderRootObjectId": root_id,
                        "admission": admission,
                        "bindingObjectIds": binding_object_ids,
                        "modelPoints": model_points,
                    }));
                }
            }
            Some("obstacle") if runtime_obstacles_allowed(mode, false) => {
                if let Some(result) = parsed_obstacle_runtime(graph, placement, property.vel_factor)
                {
                    collect_invisible_nodes(graph, root_id, false, &mut invisible_nodes);
                    let admission = serde_json::to_value(&result?).map_err(|e| e.to_string())?;
                    let mut obstacle = json!({
                        "name": placement.name,
                        "placementObjectId": id,
                        "renderRootObjectId": root_id,
                        "admission": admission,
                    });
                    if let Some(sound) = property.road_sound {
                        obstacle["roadSound"] = sound.into();
                    }
                    obstacles.push(obstacle);
                }
            }
            None | Some("") | Some("dummy") if shared_course(mode) => {
                if graph.track_node(root_id).is_some() {
                    collect_invisible_nodes(graph, root_id, false, &mut invisible_nodes);
                    dummy_visual_roots.push(json!({
                        "name": placement.name,
                        "placementObjectId": id,
                        "renderRootObjectId": root_id,
                    }));
                }
            }
            _ => {}
        }
    }
    let item_mode = mode == "item" || item_grid(mode);
    let obstacle_capacity: u64 = obstacles
        .iter()
        .filter_map(|row| row["admission"]["collisionTriangleCount"].as_u64())
        .sum();
    let path = if track_id.is_empty() {
        "track_/runtime/track.1s".to_owned()
    } else {
        format!("{}/track.1s", track_id.trim_end_matches(['/', '\\']))
    };
    let admission_ledger = run_graph(
        graph,
        "admissionLedger",
        &json!({
            "mode": mode,
            "provenance": {"logicalPath": path},
            "options": {"courseSound": course_audio, "coinItems": false},
            "mapItems": map_item_occurrences,
        }),
    )?;
    Ok(json!({
        "sceneObjectId": course.scene_id(),
        "events": events,
        "obstacles": obstacles,
        "dummyVisualRoots": dummy_visual_roots,
        "courseSounds": course_sounds,
        "courseSoundIssues": course_sound_issues,
        "invisibleNodes": invisible_nodes,
        "mapItems": if item_mode { item_cubes } else { 0 },
        "mapItemDescriptors": map_item_descriptors,
        "admissionLedger": admission_ledger,
        "itemCubes": item_cubes,
        "eventCount": events.len(),
        "obstacleCapacity": obstacle_capacity,
    }))
}

pub fn run(operation: &str, input: &Value) -> Result<Value> {
    let mode = input["mode"].as_str().unwrap_or("strict");
    let source = &input["source"];
    Ok(match operation {
        "admissionGate" => {
            let ledger = &input["ledger"];
            let speed = input["speed"] == true;
            let expected = if speed {
                "speed-individual"
            } else {
                "time-attack"
            };
            if ledger["mode"] != expected {
                return Err(if speed {
                    "normal coordinator accepts only a speed-individual admission ledger"
                } else {
                    "time-attack coordinator accepts only a time-attack admission ledger"
                }
                .into());
            }
            if let Some(record) = arr(&ledger["records"])
                .iter()
                .find(|r| r["decision"] == "block")
            {
                let name = text(&record["occurrence"]["name"]);
                return Err(format!(
                    "{} {} is blocked by {} in {}",
                    text(&record["occurrence"]["className"]),
                    if name.is_empty() { "<unnamed>" } else { name },
                    text(&record["reason"]),
                    if speed {
                        "Speed individual"
                    } else {
                        "TimeAttack"
                    }
                ));
            }
            json!(true)
        }
        "admissionSelection" => {
            json!(SelectionRequest::from_wire(input).select_from_projected_root(&input["root"])?)
        }
        "admissionSource" => {
            let entry = &input["entry"];
            if entry["containerId"].as_str().is_none_or(|s| s.is_empty()) {
                return Err(format!(
                    "{} is missing logical container provenance",
                    text(&entry["virtualPath"])
                ));
            }
            let mut value = json!({"sourceName":entry["sourceName"],"containerId":entry["containerId"],"logicalPath":if entry["canonicalPath"].is_null(){&entry["virtualPath"]}else{&entry["canonicalPath"]}});
            if let Some(kind) = entry.get("sourceKind") {
                value["sourceKind"] = kind.clone()
            }
            value
        }
        "admissionObstacle" => json!(obstacle(source)?),
        "admissionEvent" => json!(event(source)),
        "admissionLedger" => {
            return ledger(
                LedgerCourse::from_wire(&input["root"]),
                &input["provenance"],
                mode,
                LedgerOptions::from_wire(&input["options"], &input["mapItems"]),
                AdmissionScene::Plain(&input["root"]["scene"]),
            );
        }
        "admissionObject" => json!(ObjectAdmissionRequest::from_wire(input)
            .admit(&OccurrenceInput::read(&input["occurrence"]))?),
        "admissionRuntimeIssues" => {
            let root = &input["root"];
            let objects = arr(&root["trackObjects"]);
            let selected = selected_indices(objects.len(), input.get("selectedIndices"))?;
            let legacy = input["legacy"] == true;
            json!(runtime_issues(
                root["kind"] == "track",
                selected
                    .into_iter()
                    .map(|index| RuntimeIssueObject::from_projected(&objects[index], mode, legacy)),
                mode,
                legacy,
            )?)
        }
        "admissionTrainingSurface" => json!(route_record(
            &OccurrenceInput::read(&input["occurrence"]),
            n(&input["index"]) as usize,
            n(&input["recordIndex"]) as usize,
            text(&input["surface"]),
            "training",
            &Provenance::from_wire(&input["provenance"]),
            &RouteOptions {
                training_kind: n(&input["type"]) as usize,
                ..Default::default()
            },
            0,
        )),
        "admissionMovableType" => movable_type(source).into(),
        "admissionItemOnly" => json!(only_item(source)),
        "admissionOmitCubes" => json!(omits(mode)),
        "admissionOmitSceneCubes" => json!(shared(mode)),
        _ => return Err("Unknown native track admission operation".into()),
    })
}

pub fn run_graph(graph: &AssetGraph, operation: &str, input: &Value) -> Result<Value> {
    let object_id = input["objectId"]
        .as_u64()
        .and_then(|id| u16::try_from(id).ok());
    let selected_id = object_id.or_else(|| graph.root_id());
    let course = selected_id.and_then(|id| graph.track_container(id));
    if let Some(course) = course {
        match operation {
            "admissionLedger" => {
                validate_course_expansion(graph, course)?;
                let ledger_course = LedgerCourse {
                    is_track: true,
                    objects: native_admission_objects(graph, course)?,
                    occurrences: Some(LedgerOccurrences::Native(&course.objects)),
                };
                return ledger(
                    ledger_course,
                    &input["provenance"],
                    input["mode"].as_str().unwrap_or("strict"),
                    LedgerOptions::from_wire(&input["options"], &input["mapItems"]),
                    AdmissionScene::Native(graph, course.scene),
                );
            }
            "admissionRuntimeIssues" => {
                let selected =
                    selected_indices(course.objects.len(), input.get("selectedIndices"))?;
                let ids = selected.iter().map(|&index| course.objects[index].id);
                validate_native_selection(graph, ids.clone())?;
                let mode = input["mode"].as_str().unwrap_or("strict");
                let legacy = input["legacy"] == true;
                let objects = ids
                    .map(|id| native_runtime_issue_object(graph, id, mode, legacy))
                    .collect::<Result<Vec<_>>>()?;
                return Ok(json!(runtime_issues(true, objects, mode, legacy)?));
            }
            "admissionSelection" => {
                if let Some(objects) = parsed_selections(graph, course)? {
                    validate_course_expansion(graph, course)?;
                    return Ok(json!(SelectionRequest::from_wire(input).select(&objects)?));
                }
            }
            _ => {}
        }
    }
    if (input.is_object() || input.is_null())
        && matches!(
            operation,
            "admissionMovableType" | "admissionItemOnly" | "admissionObject"
        )
    {
        if let Some((id, placement, property)) = selected_id.and_then(|id| {
            let placement = graph.track_placement(id)?;
            let property = ParsedProperty::read(graph, placement)?;
            Some((id, placement, property))
        }) {
            let occurrence = &input["occurrence"];
            if operation == "admissionObject" && (occurrence.is_object() || occurrence.is_null()) {
                validate_placement_expansion(graph, id)?;
                let occurrence = OccurrenceInput::Parsed {
                    source: PlacementIdentity::from_wire(occurrence),
                    placement,
                    property,
                    graph_source: ParsedPlacementSource::native(graph, id, 0),
                };
                return Ok(json!(
                    ObjectAdmissionRequest::from_wire(input).admit(&occurrence)?
                ));
            }
            if placement.kind == TrackObjectKind::Movable && operation != "admissionObject" {
                validate_placement_expansion(graph, id)?;
                return Ok(match operation {
                    "admissionMovableType" => movable_type_label(property.movable_type).into(),
                    _ => property.only_item.into(),
                });
            }
        }
    }
    if matches!(operation, "admissionEvent" | "admissionObstacle") {
        let expected = if operation == "admissionEvent" {
            "event"
        } else {
            "obstacle"
        };
        if let Some((id, placement)) =
            selected_id.and_then(|id| graph.track_placement(id).map(|placement| (id, placement)))
        {
            if let Some(property) = ParsedProperty::read(graph, placement)
                .filter(|property| property.movable_type == Some(expected))
            {
                validate_placement_expansion(graph, id)?;
                let admission = if expected == "event" {
                    parsed_event(graph, placement).map(|admission| Ok(json!(admission)))
                } else {
                    parsed_obstacle(graph, placement, property.vel_factor)
                        .map(|result| result.map(|admission| json!(admission)))
                };
                if let Some(admission) = admission {
                    return admission;
                }
            }
        }
    }
    let raw = if let Some(id) = object_id {
        graph
            .object(id)
            .ok_or("Native admission object identity missing")?
    } else {
        graph.resolve(&graph.root["root"])?
    };
    if operation == "admissionRuntimeIssues" {
        let objects = arr(graph.resolve(&raw["trackObjects"])?);
        let selected = selected_indices(objects.len(), input.get("selectedIndices"))?;
        validate_selected_expansions(graph, selected.iter().map(|&index| &objects[index]))?;
        let mode = input["mode"].as_str().unwrap_or("strict");
        let legacy = input["legacy"] == true;
        let objects = selected
            .into_iter()
            .map(|index| runtime_issue_object(graph, &objects[index], 2, mode, legacy))
            .collect::<Result<Vec<_>>>()?;
        return Ok(json!(runtime_issues(
            raw["kind"] == "track",
            objects,
            mode,
            legacy
        )?));
    }
    if operation == "admissionSelection" {
        if let Some(objects) = selection_root(graph, raw)? {
            return Ok(json!(SelectionRequest::from_wire(input).select(&objects)?));
        }
    }
    if operation == "admissionLedger"
        && raw["kind"] == "track"
        && raw.get("$object").is_none()
        && raw.get("$field").is_none()
        && std::ptr::eq(raw, graph.resolve(raw)?)
    {
        validate_expansion(graph, raw)?;
        let ledger_course = LedgerCourse {
            is_track: true,
            objects: admission_objects(graph, &raw["trackObjects"])?,
            occurrences: raw["trackObjectOccurrences"]
                .as_array()
                .map(|rows| LedgerOccurrences::Projected(rows)),
        };
        return ledger(
            ledger_course,
            &input["provenance"],
            input["mode"].as_str().unwrap_or("strict"),
            LedgerOptions::from_wire(&input["options"], &input["mapItems"]),
            AdmissionScene::Graph(graph, &raw["scene"]),
        );
    }
    let mut input = input.clone();
    let mut root = expand(graph, raw, 0)?;
    retain_occurrences(&mut root, raw);
    if operation == "admissionObject" {
        input["occurrence"]["value"] = root;
        return run(operation, &input);
    }
    if [
        "admissionObstacle",
        "admissionEvent",
        "admissionMovableType",
        "admissionItemOnly",
    ]
    .contains(&operation)
    {
        input["source"] = root
    } else {
        input["root"] = root
    }
    run(operation, &input)
}

fn parsed_runtime_issue_object(
    graph: &AssetGraph,
    placement: &TrackPlacement,
    mode: &str,
    legacy: bool,
) -> Option<RuntimeIssueObject> {
    let kind = placement.kind.label();
    if placement.kind != TrackObjectKind::Movable {
        return Some(RuntimeIssueObject::from_fields(
            kind,
            &placement.name,
            "null".into(),
            None,
            false,
        ));
    }
    let property = ParsedProperty::read(graph, placement)?;
    let property_kind = property.movable_type;
    let only_item = property.only_item;
    let ordinal = placement
        .instance_ordinal()
        .map_or_else(|| "null".into(), |id| id.to_string());
    let object =
        RuntimeIssueObject::from_fields(kind, &placement.name, ordinal, property_kind, only_item);
    if runtime_obstacles_allowed(mode, legacy)
        && !(runtime_omission(mode, legacy) && only_item)
        && property_kind == Some("obstacle")
    {
        let admission = parsed_obstacle(graph, placement, property.vel_factor)?;
        return Some(object.with_obstacle(admission));
    }
    Some(object)
}

fn native_runtime_issue_object(
    graph: &AssetGraph,
    id: u16,
    mode: &str,
    legacy: bool,
) -> Result<RuntimeIssueObject> {
    if let Some(object) = graph
        .track_placement(id)
        .and_then(|object| parsed_runtime_issue_object(graph, object, mode, legacy))
    {
        return Ok(object);
    }
    let object = graph
        .object(id)
        .ok_or("Asset graph object reference is dangling")?;
    runtime_issue_object(graph, object, 3, mode, legacy)
}

fn runtime_issue_object(
    graph: &AssetGraph,
    reference: &Value,
    depth: usize,
    mode: &str,
    legacy: bool,
) -> Result<RuntimeIssueObject> {
    if let Some(object) = value_object_id(reference)
        .and_then(|id| graph.track_placement(id))
        .and_then(|placement| parsed_runtime_issue_object(graph, placement, mode, legacy))
    {
        return Ok(object);
    }
    let Some(object) =
        selection_value(graph, reference)?.filter(|object| object["kind"].is_string())
    else {
        return Ok(RuntimeIssueObject::from_projected(
            &expand(graph, reference, depth)?,
            mode,
            legacy,
        ));
    };
    let kind = text(&object["kind"]);
    let name = expand(graph, &object["name"], 3)?;
    if kind == "ToMovableObject" {
        let property = expand(graph, &object["property"], 3)?;
        let only_item = only_item_property(&property);
        let property_kind = object_type(&property);
        if runtime_obstacles_allowed(mode, legacy)
            && !(runtime_omission(mode, legacy) && only_item)
            && property_kind == Some("obstacle")
        {
            return Ok(RuntimeIssueObject::from_projected(
                &expand(graph, reference, depth)?,
                mode,
                legacy,
            ));
        }
        let ordinal = expand(graph, &object["instanceOrdinal"], 3)?.to_string();
        return Ok(RuntimeIssueObject::from_fields(
            kind,
            text(&name),
            ordinal,
            property_kind,
            only_item,
        ));
    }
    Ok(RuntimeIssueObject::from_fields(
        kind,
        text(&name),
        "null".into(),
        None,
        false,
    ))
}

fn admission_objects<'a>(
    graph: &'a AssetGraph,
    source: &'a Value,
) -> Result<Vec<LedgerObject<'a>>> {
    let Some(objects) = source.as_array() else {
        let Value::Array(objects) = expand(graph, source, 1)? else {
            return Ok(Vec::new());
        };
        return Ok(objects
            .into_iter()
            .map(|object| LedgerObject::Projected(Cow::Owned(object)))
            .collect());
    };
    objects
        .iter()
        .map(|reference| {
            if let Some(object) =
                value_object_id(reference).and_then(|id| parsed_ledger_object(graph, id))
            {
                return Ok(object);
            }
            let object = if let Some((road, records)) = graph.road_for_ref(reference) {
                projected_road(road, records)
            } else {
                projected_admission_object(graph, reference, 2)?
            };
            Ok(LedgerObject::Projected(Cow::Owned(object)))
        })
        .collect()
}

fn native_admission_objects<'a>(
    graph: &'a AssetGraph,
    course: &TrackContainer,
) -> Result<Vec<LedgerObject<'a>>> {
    course
        .objects
        .iter()
        .map(|&occurrence| {
            if let Some(object) = parsed_ledger_object(graph, occurrence.id) {
                return Ok(object);
            }
            let object = if let Some((road, records)) = graph.road(occurrence.id) {
                projected_road(road, records)
            } else {
                let raw = graph
                    .object(occurrence.id)
                    .ok_or("Asset graph object reference is dangling")?;
                projected_admission_object(graph, raw, 3)?
            };
            Ok(LedgerObject::Projected(Cow::Owned(object)))
        })
        .collect()
}

fn parsed_ledger_object<'a>(graph: &'a AssetGraph, id: u16) -> Option<LedgerObject<'a>> {
    let placement = graph.track_placement(id)?;
    let property = ParsedProperty::read(graph, placement)?;
    let road = graph.road_records(id);
    if road.is_some() && placement.kind != TrackObjectKind::Road {
        return None;
    }
    Some(LedgerObject::Parsed {
        placement,
        property,
        road,
        graph_source: ParsedPlacementSource::native(graph, id, 3),
    })
}

fn projected_road(road: &Value, records: &crate::RoadRecords) -> Value {
    let surfaces = records
        .records
        .iter()
        .map(|record| json!({"surface":record.surface}))
        .collect::<Vec<_>>();
    json!({ "kind":"ToRoad", "name":road["name"], "records":surfaces })
}

fn projected_admission_object(
    graph: &AssetGraph,
    reference: &Value,
    depth: usize,
) -> Result<Value> {
    let Some(road) = selection_value(graph, reference)?.filter(|object| object["kind"] == "ToRoad")
    else {
        return expand(graph, reference, depth);
    };
    let Some(records) = selection_value(graph, &road["records"])?.and_then(Value::as_array) else {
        return expand(graph, reference, depth);
    };
    let surfaces = records
        .iter()
        .map(|record| {
            let surface = match selection_value(graph, record)? {
                Some(record) => expand(graph, &record["surface"], 4)?,
                None => Value::Null,
            };
            Ok(json!({"surface":surface}))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({
        "kind":"ToRoad",
        "name":expand(graph, &road["name"], 3)?,
        "records":surfaces,
    }))
}

fn retain_occurrences(root: &mut Value, raw: &Value) {
    if let Some(occurrences) = raw["trackObjectOccurrences"].as_array() {
        root["trackObjectOccurrences"] = Value::Array(
            occurrences
                .iter()
                .map(|o| json!({"id":o["id"],"encoding":o["encoding"]}))
                .collect(),
        );
    }
}

// Raw ResourceAsset owners keep cold selection independent of graphics startup.
// A shared explicit course lease could avoid repeated parsing; verify admission
// failure, alias and release behavior before reusing native ownership.
// Parser depth counts decoded objects, not expanded JSON edges. Keep full
// depth/reference validation even for ignored scene data, preserving errors
// before caller-ledger policy. A parse-time certified expansion height or shared
// lease could remove this pass; verify derived-graph identity, bad references
// and cycles, depth, caller-ledger mutation, error ordering and release behavior
// first. Other operations still need the full decoded graph.

#[cfg(test)]
mod selection_tests;

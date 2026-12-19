//! Native cold collision and course owners over the resident raw TRACKDATA arena.
//! Only node identities are projected; all gates, transforms, admission bounds,
//! winding, f32 arithmetic and route graph construction are owned here.
mod collision;
mod course_bindings;
mod display;
mod route;
mod source;

pub use collision::{collision, parse_float};
pub(crate) use collision::{road_admissions, AdmissionScene};
use collision::{road_binding, RoadLineageNode};
pub use display::projected_lens_position;

use crate::{
    object_parser::track::TrackContainer, occurrence_value::OccurrenceValue, resource_number,
    AssetGraph, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use source::Source;

pub(super) type V = [f64; 3];

pub(super) fn f(n: f64) -> f64 {
    (n as f32) as f64
}
pub(super) fn num(v: &Value) -> f64 {
    resource_number(v).unwrap_or(f64::NAN)
}
pub(super) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub(super) fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub(super) fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] + b[i]))
}
pub(super) fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] - b[i]))
}
pub(super) fn scale(a: V, s: f64) -> V {
    a.map(|v| f(v * s))
}
pub(super) fn cross(a: V, b: V) -> V {
    [
        f(f(a[1] * b[2]) - f(a[2] * b[1])),
        f(f(a[2] * b[0]) - f(a[0] * b[2])),
        f(f(a[0] * b[1]) - f(a[1] * b[0])),
    ]
}
pub(super) fn normalize(a: V) -> V {
    let n = f(f(f(f(a[0] * a[0]) + f(a[1] * a[1])) + f(a[2] * a[2])).sqrt());
    if n != 0. {
        a.map(|v| f(v / n))
    } else {
        [1.; 3]
    }
}
#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
enum TrackNumber {
    Finite(f64),
    Float32 {
        #[serde(rename = "$float32")]
        bits: u32,
    },
}

impl TrackNumber {
    fn new(value: f64) -> Self {
        if value.is_finite() {
            Self::Finite(value)
        } else {
            Self::Float32 {
                bits: (value as f32).to_bits(),
            }
        }
    }

    fn value(self) -> f64 {
        match self {
            Self::Finite(value) => value,
            Self::Float32 { bits } => f32::from_bits(bits) as f64,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
struct TrackPoint {
    x: TrackNumber,
    y: TrackNumber,
    z: TrackNumber,
}

impl TrackPoint {
    fn from_client([x, y, z]: V) -> Self {
        Self::from_world([x, z, -y])
    }

    fn from_world([x, y, z]: V) -> Self {
        Self {
            x: TrackNumber::new(x),
            y: TrackNumber::new(y),
            z: TrackNumber::new(z),
        }
    }

    fn world(self) -> V {
        [self.x.value(), self.y.value(), self.z.value()]
    }

    fn client(self) -> V {
        [self.x.value(), -self.z.value(), self.y.value()]
    }

    fn reversed(self) -> Self {
        Self::from_world(self.world().map(|value| -value))
    }
}
pub(super) fn attr<'a>(v: &'a Value, name: &str) -> Option<&'a str> {
    arr(&v["attributes"])
        .iter()
        .find(|a| a["name"] == name)
        .map(|a| text(&a["value"]))
}

// An unusually shaped container name retains the projected compatibility result.
fn materialize_name(graph: &AssetGraph, value: &Value, depth: usize) -> Result<Value> {
    if depth > 256 {
        return Err("Native track summary nesting exceeds limit".into());
    }
    let resolved = graph.resolve(value)?;
    if value.get("$object").is_some() || value.get("$field").is_some() {
        return Ok(
            json!({"encoding":value["encoding"],"id":value["id"],"value":materialize_name(graph,resolved,depth+1)?}),
        );
    }
    if !std::ptr::eq(resolved, value) {
        return materialize_name(graph, resolved, depth + 1);
    }
    Ok(match value {
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|v| materialize_name(graph, v, depth + 1))
                .collect::<Result<_>>()?,
        ),
        Value::Object(o) => {
            let mut out = serde_json::Map::new();
            for (k, v) in o {
                if source::field_is_projected(k) {
                    out.insert(k.clone(), materialize_name(graph, v, depth + 1)?);
                } else if k == "slots" {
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
                } else if k == "rigidGeometry" {
                    out.insert(k.clone(), json!(!v.is_null()));
                }
            }
            Value::Object(out)
        }
        _ => value.clone(),
    })
}

pub fn plain(operation: &str, input: &Value, reverse: bool, recorded: bool) -> Result<Value> {
    match operation {
        "route" => track_projection(route::route(Source::plain(input), reverse, recorded)?),
        "collision" => collision(input),
        _ => Err("Unknown native track summary operation".into()),
    }
}

fn track_projection(record: impl Serialize) -> Result<Value> {
    serde_json::to_value(record).map_err(|error| error.to_string())
}

#[cfg(test)]
pub(crate) fn runtime_collision_projection(graph: &AssetGraph, scene: &Value) -> Result<Value> {
    source::validate(graph, scene, 0)?;
    track_projection(collision::runtime(Source::graph(graph, scene))?)
}

#[derive(Serialize)]
#[serde(untagged)]
enum SummaryCollision<'a> {
    Plain(collision::CollisionSummary),
    Runtime(collision::RuntimeCollision<'a>),
}

#[derive(Serialize)]
#[serde(untagged)]
enum ContainerName<'a> {
    Authored(&'a str),
    Projected(OccurrenceValue),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TrackSummary<'a> {
    container_name: ContainerName<'a>,
    collision: SummaryCollision<'a>,
    route: route::RouteSummary<'a>,
}

#[derive(Clone, Copy)]
enum SummarySource<'a> {
    Parsed(&'a TrackContainer),
    Scene(Source<'a>),
    Projected(Source<'a>),
}

impl<'a> SummarySource<'a> {
    fn read(
        graph: &'a AssetGraph,
        object_id: Option<u16>,
        course: Option<&'a TrackContainer>,
    ) -> Result<Self> {
        let selected = object_id.or_else(|| graph.root_id());
        if let Some(course) = course {
            source::validate_course(graph, course)?;
            Ok(Self::Parsed(course))
        } else if let Some(id) = selected.filter(|id| graph.track_node(*id).is_some()) {
            source::validate_track_object(graph, id, 0)?;
            Ok(Self::Scene(Source::from_object_id(graph, id)))
        } else {
            let object = track_object(graph, object_id)?;
            source::validate(graph, object, 0)?;
            Ok(Self::Projected(Source::graph(graph, object)))
        }
    }

    fn collision_scene(self, graph: &'a AssetGraph, selected: Option<u16>) -> Source<'a> {
        match self {
            Self::Parsed(course) => Source::object_occurrence(graph, course.scene),
            Self::Projected(root) if root.field("kind").string() == Some("track") => {
                root.field("scene")
            }
            Self::Scene(scene) => scene,
            Self::Projected(root) => root.with_object_hint(selected),
        }
    }

    fn route(
        self,
        graph: &'a AssetGraph,
        reverse: bool,
        recorded: bool,
    ) -> Result<route::RouteSummary<'a>> {
        match self {
            Self::Parsed(course) => route::native_route(graph, course, reverse, recorded),
            Self::Scene(_) => route::route(Source::plain(&Value::Null), reverse, recorded),
            Self::Projected(root) => route::route(root.field("trackObjects"), reverse, recorded),
        }
    }

    fn name(self, graph: &'a AssetGraph) -> Result<ContainerName<'a>> {
        match self {
            Self::Parsed(course) => Ok(ContainerName::Authored(&course.name)),
            Self::Scene(scene) => Ok(ContainerName::Authored(
                &scene
                    .parsed_node()
                    .expect("parsed summary scene")
                    .1
                    .core
                    .name,
            )),
            Self::Projected(root) => {
                let name = root.field("name");
                if let Some(name) = name.string() {
                    Ok(ContainerName::Authored(name))
                } else {
                    let name = materialize_name(graph, name.raw_value(), 0)?;
                    Ok(ContainerName::Projected(OccurrenceValue::from_wire(&name)))
                }
            }
        }
    }
}

fn track_object(
    graph: &AssetGraph,
    object_id: Option<u16>,
) -> std::result::Result<&Value, &'static str> {
    if let Some(id) = object_id {
        graph.object(id).ok_or("Native track node handle missing")
    } else {
        graph.resolve(&graph.root["root"])
    }
}

pub fn event_texture_names(graph: &AssetGraph, object: Option<u16>) -> Result<Vec<Option<&str>>> {
    if let Some(id) = object.or_else(|| graph.root_id()) {
        if let Some(names) = display::parsed_event_textures(graph, id)? {
            return Ok(names);
        }
    }
    display::event_textures(graph, track_object(graph, object)?)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EventTextureStatus {
    Found,
    Missing,
    None,
    Unresolved,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventTextureObservation {
    pub root: u16,
    pub textures: Vec<EventTextureStatus>,
}

/// Keep the event's moving-road/audio transforms when every authored draw
/// texture is confirmed missing from the exact visual resource view.
pub fn matrix_only_event_roots(events: &[EventTextureObservation]) -> Vec<u16> {
    events
        .iter()
        .filter(|event| {
            !event.textures.is_empty()
                && event.textures.iter().all(|status| *status == EventTextureStatus::Missing)
        })
        .map(|event| event.root)
        .collect()
}

pub fn matrix_only_event_roots_json(input: &str) -> Result<String> {
    let events = serde_json::from_str::<Vec<EventTextureObservation>>(input)
        .map_err(|err| err.to_string())?;
    serde_json::to_string(&matrix_only_event_roots(&events)).map_err(|err| err.to_string())
}

fn read_summary(
    graph: &AssetGraph,
    object_id: Option<u16>,
    reverse: bool,
    recorded: bool,
    runtime: bool,
) -> Result<TrackSummary<'_>> {
    let selected = object_id.or_else(|| graph.root_id());
    let course = selected.and_then(|id| graph.track_container(id));
    let view = SummarySource::read(graph, object_id, course)?;
    let has_route = match view {
        SummarySource::Parsed(_) => true,
        SummarySource::Scene(_) => false,
        SummarySource::Projected(root) => root.field("kind").string() == Some("track"),
    };
    if !has_route {
        return Err("standalone track resource does not contain TrackContainer route data".into());
    }
    let scene = view.collision_scene(graph, selected);
    let collision = if runtime {
        let bindings = collision::runtime(scene)?;
        (!bindings.summary.is_empty()).then_some(SummaryCollision::Runtime(bindings))
    } else {
        let summary = collision::run(scene)?;
        (!summary.is_empty()).then_some(SummaryCollision::Plain(summary))
    };
    let Some(collision) = collision else {
        return Err("track resource does not contain <property><road/> collision data".into());
    };
    let route = view.route(graph, reverse, recorded)?;
    Ok(TrackSummary {
        container_name: view.name(graph)?,
        collision,
        route,
    })
}

/// Serialize large typed track records directly to the projected form.
pub fn wire_json(
    graph: &AssetGraph,
    operation: &str,
    object_id: Option<u16>,
    reverse: bool,
    recorded: bool,
) -> Result<String> {
    match operation {
        "courseBindings" => serde_json::to_string(&course_bindings::read(graph, object_id)?),
        "summary" | "runtimeSummary" => serde_json::to_string(&read_summary(
            graph,
            object_id,
            reverse,
            recorded,
            operation == "runtimeSummary",
        )?),
        _ => serde_json::to_string(&run(graph, operation, object_id, reverse, recorded)?),
    }
    .map_err(|error| error.to_string())
}

pub fn run(
    graph: &AssetGraph,
    operation: &str,
    object_id: Option<u16>,
    reverse: bool,
    recorded: bool,
) -> Result<Value> {
    if operation == "courseBindings" {
        return track_projection(course_bindings::read(graph, object_id)?);
    }
    if matches!(operation, "summary" | "runtimeSummary") {
        return track_projection(read_summary(
            graph,
            object_id,
            reverse,
            recorded,
            operation == "runtimeSummary",
        )?);
    }
    let source = || track_object(graph, object_id);
    let selected = object_id.or_else(|| graph.root_id());
    let course = selected.and_then(|id| graph.track_container(id));
    if matches!(operation, "display" | "houseDisplay" | "coinPositions") {
        let track = if let Some(course) = course {
            display::TrackSource::Parsed(course)
        } else {
            display::TrackSource::Projected(source()?)
        };
        return match operation {
            "display" => track_projection(display::read(graph, track)?),
            "houseDisplay" => track_projection(display::house_display(graph, track)?),
            _ => track_projection(display::coin_positions(graph, track)?),
        };
    }
    if operation == "warpCamera" {
        let camera = match course.and_then(|course| display::parsed_warp_camera(graph, course)) {
            Some(camera) => camera,
            None => display::warp_camera(graph, source()?)?,
        };
        return track_projection(camera);
    }
    if operation == "nodePose" {
        if let Some(node) = selected.and_then(|id| graph.track_node(id)) {
            return track_projection(crate::asset_graph::track_node_pose(node));
        }
        return track_projection(crate::asset_graph::scene_node_pose(source()?)?);
    }
    if operation == "eventTextures" {
        return track_projection(event_texture_names(graph, object_id)?);
    }
    if operation == "textureSampler" {
        let sampler = match selected
            .and_then(|id| graph.track_node(id))
            .and_then(|node| crate::asset_graph::parsed_texture_sampler(graph, node))
        {
            Some(sampler) => sampler,
            None => crate::asset_graph::authored_texture_sampler(graph, source()?)?,
        };
        return track_projection(sampler);
    }
    if operation == "authoredTextureNames" {
        if object_id.is_some() {
            source()?;
        }
        return track_projection(crate::asset_graph::authored_texture_names(graph)?);
    }
    if operation == "minimapVertices" {
        if let Some(id) = selected {
            if let Some(points) = display::parsed_minimap_vertices(graph, id)? {
                return track_projection(points);
            }
        }
        return track_projection(display::minimap_vertices(graph, source()?)?);
    }
    if operation == "materialSlot" {
        let material = match selected.and_then(|id| graph.track_node(id)) {
            Some(node) => graph.track_material_slot(node)?,
            None => graph.resolve(&source()?["slots"][6])?["kind"] == "material",
        };
        return track_projection(material);
    }
    if operation == "garagePartDuration" {
        let duration = match selected
            .and_then(|id| crate::asset_graph::parsed_part_animation_duration(graph, id))
        {
            Some(duration) => duration,
            None => crate::asset_graph::part_animation_duration(graph, source()?)?,
        };
        return track_projection(duration);
    }
    if operation == "flagCourse" {
        let flags = match course {
            Some(course) => crate::track_config::flag_course_from_track(graph, course, reverse)?,
            None => crate::track_config::flag_course_from_asset(graph, source()?, reverse)?,
        };
        return track_projection(flags);
    }
    let view = SummarySource::read(graph, object_id, course)?;
    match operation {
        "route" => track_projection(view.route(graph, reverse, recorded)?),
        "collision" => track_projection(collision::run(view.collision_scene(graph, selected))?),
        _ => Err("Unknown native track summary operation".into()),
    }
}
// gateId/node ordinals preserve alias identities while consumers expose
// object-shaped descriptors and routes. Fully resident native course/road
// consumers can remove this output JSON; require branching/reverse, all f32
// boundaries and identity/lifetime checks.

pub fn rules(operation: &str, input: &Value) -> Result<Value> {
    let road = &input["road"];
    let movable = arr(&road["attributes"])
        .iter()
        .any(|a| a["name"] == "movable" && a["value"] == "true");
    let issue = match operation {
        "roadSurface" => {
            return Ok(attr(road, "surface")
                .map(Value::from)
                .unwrap_or(Value::Null))
        }
        "roadSound" => return Ok(attr(road, "sound").map(Value::from).unwrap_or(Value::Null)),
        "roadRail" => return Ok(attr(road, "rail").map(Value::from).unwrap_or(Value::Null)),
        "roadMovable" => return Ok(json!(movable)),
        "roadFloatToken" => {
            return Ok(json!(
                text(&input["token"]).is_empty() || parse_float(text(&input["token"])).is_some()
            ))
        }
        "roadSurfaceIssue" => {
            let road = json!({"name":"road","text":"","children":[],"attributes":[{"name":"surface","value":input["surface"]}]});
            collision::descriptor_issue(&road, false)
        }
        "roadDescriptorIssue" => {
            collision::descriptor_issue(road, input["allowMovable"].as_bool().unwrap_or(false))
        }
        "roadMovableIssue" | "roadBindingIssue" => {
            road_binding(
                road,
                operation == "roadMovableIssue",
                arr(&input["lineage"]).iter().map(|node| RoadLineageNode {
                    class_name: text(&node["className"]),
                    prs: node["prsKind"] == "prs",
                    visibility: node["vis"] == true,
                    path: node["path"] == true,
                }),
            )
            .issue
        }
        _ => return Err("Unknown native road descriptor operation".into()),
    };
    Ok(issue.map(Value::from).unwrap_or(Value::Null))
}

#[cfg(test)]
mod matrix_only_tests {
    use super::matrix_only_event_roots_json;

    #[test]
    fn matrix_only_requires_complete_negative_coverage_in_the_visual_view() {
        let input = r#"[
            {"root":121,"textures":["missing","missing"]},
            {"root":122,"textures":[]},
            {"root":123,"textures":["missing","none"]},
            {"root":124,"textures":["missing","found"]},
            {"root":125,"textures":["missing","unresolved"]},
            {"root":126,"textures":["missing"]}
        ]"#;
        assert_eq!(matrix_only_event_roots_json(input).unwrap(), "[121,126]");
        assert!(matrix_only_event_roots_json(r#"[{"root":200,"textures":["unknown"]}]"#).is_err());
    }
}

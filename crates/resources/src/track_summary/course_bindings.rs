//! Cold assembly references. The renderer, admission and collision kernels
//! keep using the decoded graph behind the shared resource handle.
use super::{arr, text};
use crate::{
    asset_graph::{scene_settings, SceneSettings},
    mesh_fields::ObjectOccurrence,
    object_parser::placement::PlacementTransform,
    AssetField, AssetGraph, BinaryXml, ResourceFloat, Result,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

type Point = [ResourceFloat; 3];

fn object_id(reference: &Value) -> Result<u16> {
    reference
        .get("$object")
        .unwrap_or(&reference["$objectValue"])
        .as_u64()
        .and_then(|id| u16::try_from(id).ok())
        .ok_or_else(|| "Asset graph reference ID is outside u16".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CourseBindings<'a> {
    root: Reference<'a>,
    name: &'a str,
    scene: Reference<'a>,
    settings: SceneSettings,
    occurrences: Vec<Reference<'a>>,
    objects: BTreeMap<u16, TrackBinding<'a>>,
    nodes: BTreeMap<u16, NodeBinding<'a>>,
}

#[derive(Serialize)]
struct Reference<'a> {
    id: u16,
    encoding: &'a str,
}

impl<'a> Reference<'a> {
    fn from_occurrence(value: ObjectOccurrence) -> Self {
        Self {
            id: value.id,
            encoding: value.encoding.label(),
        }
    }

    fn read(value: &'a Value) -> Result<Self> {
        Ok(Self {
            id: object_id(value)?,
            encoding: text(&value["encoding"]),
        })
    }
}

fn point(value: &Value) -> Result<Point> {
    let word = |index: usize| {
        value[index]
            .as_f64()
            .map(|v| (v as f32).to_bits())
            .or_else(|| u32::try_from(value[index]["$float32"].as_u64()?).ok())
            .map(ResourceFloat)
            .ok_or_else(|| String::from("Invalid native course position word"))
    };
    Ok([word(0)?, word(1)?, word(2)?])
}

#[derive(Serialize)]
#[serde(untagged)]
enum Property<'a> {
    Xml(&'a BinaryXml),
    Projected(&'a Value),
}

#[derive(Serialize)]
struct PropertyBinding<'a> {
    field: Option<u16>,
    value: Property<'a>,
}

fn property<'a>(
    graph: &'a AssetGraph,
    reference: &'a Value,
) -> Result<Option<PropertyBinding<'a>>> {
    let field = reference
        .get("$fieldValue")
        .or_else(|| reference.get("$field"))
        .and_then(|id| u16::try_from(id.as_u64()?).ok());
    let value = match graph.geometry_field(reference) {
        Some(AssetField::Xml(xml)) => Property::Xml(&xml.source),
        _ => {
            let value = graph.resolve(reference)?;
            if value.is_null() {
                return Ok(None);
            }
            Property::Projected(value)
        }
    };
    Ok(Some(PropertyBinding { field, value }))
}

fn property_by_id(graph: &AssetGraph, id: u16) -> Result<Option<PropertyBinding<'_>>> {
    let field = graph
        .typed_field(id)
        .ok_or("Asset graph field reference is dangling")?;
    let value = if let AssetField::Xml(xml) = field {
        Property::Xml(&xml.source)
    } else {
        let value = field.compatibility_value();
        if value.is_null() {
            return Ok(None);
        }
        Property::Projected(value)
    };
    Ok(Some(PropertyBinding {
        field: Some(id),
        value,
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TrackBinding<'a> {
    kind: &'a str,
    name: &'a str,
    instance_ordinal: Option<u64>,
    transform: Option<PlacementTransform>,
    property: Option<PropertyBinding<'a>>,
    object: Option<u16>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeBinding<'a> {
    kind: Option<&'a str>,
    name: &'a str,
    class_name: &'a str,
    children: Vec<u16>,
    positions: Option<&'a [Point]>,
    additional_property: Option<PropertyBinding<'a>>,
}

fn node_binding<'a>(graph: &'a AssetGraph, id: u16, walk: bool) -> Result<NodeBinding<'a>> {
    if let Some(node) = graph.track_node(id) {
        let positions = match node.vertex_field().and_then(|id| graph.typed_field(id)) {
            Some(AssetField::Vertex(mesh)) => mesh.columns.positions.as_deref(),
            _ => None,
        };
        let additional_property = node
            .core
            .property
            .map(|occurrence| property_by_id(graph, occurrence.id()))
            .transpose()?
            .flatten();
        return Ok(NodeBinding {
            kind: Some("node"),
            name: &node.core.name,
            class_name: node.core.class(),
            children: if walk {
                node.core.children.iter().map(|child| child.id).collect()
            } else {
                Vec::new()
            },
            positions,
            additional_property,
        });
    }
    let node = graph
        .object(id)
        .ok_or("Asset graph object reference is dangling")?;
    let positions = match graph.geometry_field(&node["vertexData"]) {
        Some(AssetField::Vertex(mesh)) => mesh.columns.positions.as_deref(),
        _ => None,
    };
    Ok(NodeBinding {
        kind: node["kind"].as_str(),
        name: text(&node["name"]),
        class_name: text(&node["className"]),
        children: if walk && node["kind"] == "node" {
            arr(&node["children"])
                .iter()
                .map(object_id)
                .collect::<Result<_>>()?
        } else {
            Vec::new()
        },
        positions,
        additional_property: property(graph, &node["additionalProperty"])?,
    })
}

pub(super) fn read(graph: &AssetGraph, selected_id: Option<u16>) -> Result<CourseBindings<'_>> {
    let native = selected_id
        .or_else(|| graph.root_id())
        .and_then(|id| graph.track_container(id));
    let projected = if native.is_some() {
        None
    } else {
        let track = if let Some(id) = selected_id {
            graph.object(id).ok_or("Native track node handle missing")?
        } else {
            graph.resolve(&graph.root["root"])?
        };
        if track["kind"] != "track" {
            return Err(
                "standalone track resource does not contain TrackContainer route data".into(),
            );
        }
        Some(track)
    };
    let scene = match native {
        Some(track) => Reference::from_occurrence(track.scene),
        None => Reference::read(&projected.expect("projected track source")["sceneOccurrence"])?,
    };
    let mut nodes = BTreeMap::from([(scene.id, node_binding(graph, scene.id, false)?)]);
    let mut seen = HashSet::new();
    let mut objects = BTreeMap::new();
    let native_ids = native
        .into_iter()
        .flat_map(|track| track.objects.iter())
        .map(|row| (Ok(row.id), None));
    let projected_ids = projected
        .into_iter()
        .flat_map(|track| arr(&track["trackObjects"]))
        .map(|row| (object_id(row), Some(row)));
    for (id, reference) in native_ids.chain(projected_ids) {
        let id = id?;
        if objects.contains_key(&id) {
            continue;
        }
        let source = graph.track_placement(id);
        let (kind, name, instance_ordinal, transform, nested, projected) =
            if let Some(object) = source {
                (
                    object.kind.label(),
                    object.name.as_str(),
                    object.instance_ordinal().map(u64::from),
                    object.transform(),
                    object.object(),
                    None,
                )
            } else {
                let object = if let Some(reference) = reference {
                    match graph.road_for_ref(reference) {
                        Some((road, _)) => road,
                        None => graph.resolve(reference)?,
                    }
                } else {
                    match graph.road(id) {
                        Some((road, _)) => road,
                        None => graph
                            .object(id)
                            .ok_or("Asset graph object reference is dangling")?,
                    }
                };
                let transform = graph.resolve(&object["transform"])?;
                let transform = if transform.is_null() {
                    None
                } else {
                    Some(PlacementTransform {
                        basis: [
                            point(&transform["basis"][0])?,
                            point(&transform["basis"][1])?,
                            point(&transform["basis"][2])?,
                        ],
                        position: point(&transform["position"])?,
                        scale: point(&transform["scale"])?,
                    })
                };
                let nested = &object["object"];
                let nested = (!nested.is_null()).then(|| object_id(nested)).transpose()?;
                (
                    text(&object["kind"]),
                    text(&object["name"]),
                    object["instanceOrdinal"].as_u64(),
                    transform,
                    nested,
                    Some(&object["property"]),
                )
            };
        if let Some(nested) = nested {
            let mut pending = vec![nested];
            while let Some(id) = pending.pop() {
                if seen.insert(id) {
                    let binding = node_binding(graph, id, true)?;
                    pending.extend(binding.children.iter().copied());
                    nodes.insert(id, binding);
                }
            }
        }
        let property = match projected {
            Some(reference) => property(graph, reference)?,
            None => source
                .and_then(|object| object.property)
                .map(|reference| property_by_id(graph, reference.id))
                .transpose()?
                .flatten(),
        };
        objects.insert(
            id,
            TrackBinding {
                kind,
                name,
                instance_ordinal,
                transform,
                property,
                object: nested,
            },
        );
    }
    Ok(CourseBindings {
        root: Reference::read(&graph.root["rootOccurrence"])?,
        name: native.map_or_else(
            || text(&projected.expect("projected track source")["name"]),
            |track| track.name.as_str(),
        ),
        scene,
        settings: scene_settings(graph)?,
        occurrences: match native {
            Some(track) => track
                .objects
                .iter()
                .copied()
                .map(Reference::from_occurrence)
                .collect(),
            None => arr(&projected.expect("projected track source")["trackObjectOccurrences"])
                .iter()
                .map(Reference::read)
                .collect::<Result<_>>()?,
        },
        objects,
        nodes,
    })
}

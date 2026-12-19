use super::{arr, num, V};
use crate::{
    asset_graph::ObjectRef,
    mesh_fields::{nonfinite, vector_projection_height, ObjectOccurrence},
    object_parser::{nodes::TrackNode, track::TrackContainer},
    AssetField, AssetGraph, Result, VertexColumns,
};
use serde_json::Value;

fn occurrence(value: &Value) -> bool {
    value.get("$object").is_some() || value.get("$field").is_some()
}

pub(super) fn field_is_projected(key: &str) -> bool {
    matches!(
        key,
        "root"
            | "scene"
            | "trackObjects"
            | "children"
            | "transform"
            | "position"
            | "scale"
            | "slotOccurrences"
            | "className"
            | "name"
            | "kind"
            | "vertexData"
            | "propertyOccurrence"
            | "property"
            | "encoding"
            | "id"
            | "cull"
            | "positions"
            | "indices"
            | "uvs"
            | "records"
            | "cyclic"
            | "frames"
            | "surface"
            | "surfaceIndices"
            | "gateIndices"
            | "storedForward"
            | "up"
            | "text"
            | "attributes"
            | "value"
            | "$float32"
    )
}

/// Preserve the traversal order of every projected field and reference
/// before asking the decoded route or collision rules to make a decision.
pub(super) fn validate(graph: &AssetGraph, value: &Value, depth: usize) -> Result<()> {
    check_depth(depth)?;
    let reference_id = |reference: &Value| {
        reference
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or("Asset graph reference ID is outside u16")
    };
    if depth <= 248 {
        if let Some(id) = value
            .get("$objectValue")
            .and_then(|id| reference_id(id).ok())
        {
            if graph.road_records(id).is_some() {
                return validate_track_object(graph, id, depth + 1);
            }
        }
    }
    if let Some(id) = value.get("$object").or_else(|| value.get("$objectValue")) {
        let id = reference_id(id)?;
        let same_value = matches!(graph.object_ref(id), Some(ObjectRef::Projected(target)) if std::ptr::eq(target, value));
        if occurrence(value) || !same_value || graph.road_records(id).is_some() {
            return validate_track_object(graph, id, depth + 1);
        }
    } else if let Some(id) = value.get("$field").or_else(|| value.get("$fieldValue")) {
        let id = reference_id(id)?;
        let same_value = matches!(graph.typed_field(id), Some(AssetField::Data(target)) if std::ptr::eq(target, value));
        if occurrence(value) || !same_value {
            return validate_field(graph, id, depth + 1);
        }
    }
    match value {
        Value::Array(entries) => {
            for entry in entries {
                validate(graph, entry, depth + 1)?;
            }
        }
        Value::Object(entries) => {
            for (key, entry) in entries {
                if field_is_projected(key) {
                    validate(graph, entry, depth + 1)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn check_depth(depth: usize) -> Result<()> {
    if depth > 256 {
        Err("Native track summary nesting exceeds limit".into())
    } else {
        Ok(())
    }
}

fn validate_field(graph: &AssetGraph, id: u16, depth: usize) -> Result<()> {
    let field = graph
        .typed_field(id)
        .ok_or("Asset graph field reference is dangling")?;
    check_depth(depth)?;
    match field {
        AssetField::Xml(xml) => check_depth(depth + xml.source.projection_height(128)),
        AssetField::Vertex(mesh) => {
            // Only the property link can reach the limit from a shallow
            // occurrence. The local numeric columns need no traversal there.
            let (before, after) = if depth > 251 {
                mesh.summary_heights()
            } else {
                (0, 0)
            };
            check_depth(depth + before)?;
            if let Some(property) = mesh.property_id() {
                validate_track_object(graph, property, depth + 2)?;
            }
            check_depth(depth + after)
        }
        AssetField::Keys(keys) => check_depth(depth + keys.summary_height()),
        AssetField::Morph(morph) if depth > 251 => check_depth(depth + morph.summary_height()),
        AssetField::Rigid(mesh) if depth > 252 => {
            check_depth(depth + vector_projection_height(&mesh.positions))
        }
        AssetField::Data(value) => validate(graph, value, depth),
        AssetField::Morph(_) | AssetField::Rigid(_) | AssetField::Skin(_) | AssetField::Text(_) => {
            Ok(())
        }
    }
}

pub(super) fn validate_track_object(graph: &AssetGraph, id: u16, depth: usize) -> Result<()> {
    let object = graph
        .object_ref(id)
        .ok_or("Asset graph object reference is dangling")?;
    check_depth(depth)?;
    match object {
        ObjectRef::Track(node) => {
            let n = &node.core;
            check_depth(depth + 1)?;
            for link in &n.children {
                check_depth(depth + 2)?;
                validate_track_object(graph, link.id, depth + 3)?;
            }
            for axis in [&n.position, &n.scale] {
                check_depth(depth + 2 + usize::from(axis.iter().any(nonfinite)))?;
            }
            check_depth(depth + 2)?; // Even an unbound slot is a null array member.
            for link in n.slots.iter().flatten() {
                validate_track_object(graph, link.id, depth + 3)?;
            }
            check_depth(depth + vector_projection_height(&n.basis))?;
            if let Some(field) = node.vertex_field() {
                validate_field(graph, field, depth + 2)?;
            }
            Ok(())
        }
        ObjectRef::Placement(placement) => {
            check_depth(depth + 1)?;
            if depth > 252 {
                check_depth(depth + placement.summary_positions_height())?;
            }
            if let Some(property) = placement.property {
                validate_field(graph, property.id, depth + 2)?;
            }
            if let Some(road) = graph.road_records(id) {
                check_depth(depth + road.wire_height)?;
            }
            if let Some(map) = placement.minimap() {
                check_depth(depth + 1 + usize::from(nonfinite(&map.scale)))?;
            }
            if let Some(transform) = placement.transform() {
                // The projected transform retains position and scale.
                let nonfinite = transform
                    .position
                    .iter()
                    .chain(&transform.scale)
                    .any(nonfinite);
                check_depth(depth + 3 + usize::from(nonfinite))?;
            }
            Ok(())
        }
        ObjectRef::TrackRecord(record) => {
            check_depth(depth + 1)?;
            for field in record.summary_fields().into_iter().flatten() {
                validate_field(graph, field, depth + 2)?;
            }
            Ok(())
        }
        ObjectRef::Course(course) => validate_course_at_depth(graph, course, depth),
        ObjectRef::Projected(_) if depth > 249 && graph.road_records(id).is_some() => validate(
            graph,
            graph.object(id).expect("validated road identity"),
            depth,
        ),
        _ => validate(
            graph,
            occurrence_value(graph, id).expect("validated object identity"),
            depth,
        ),
    }
}

pub(super) fn validate_course(graph: &AssetGraph, course: &TrackContainer) -> Result<()> {
    validate_course_at_depth(graph, course, 0)
}

fn validate_course_at_depth(
    graph: &AssetGraph,
    course: &TrackContainer,
    depth: usize,
) -> Result<()> {
    check_depth(depth + 1)?;
    validate_track_object(graph, course.scene.id, depth + 2)?;
    for placement in &course.objects {
        check_depth(depth + 2)?;
        validate_track_object(graph, placement.id, depth + 3)?;
    }
    Ok(())
}

fn occurrence_value(graph: &AssetGraph, id: u16) -> Option<&Value> {
    graph
        .road(id)
        .map(|(object, _)| object)
        .or_else(|| graph.object(id))
}

#[derive(Clone, Copy)]
enum SourceValue<'a> {
    Projected(&'a Value),
    Scene(&'a TrackNode),
}

/// Reads a validated graph or a projected compatibility value. Native scene
/// nodes retain their parsed payload and only project when a compatibility
/// field is required.
#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    graph: Option<&'a AssetGraph>,
    value: SourceValue<'a>,
    referred: Option<&'a Value>,
    object: Option<u16>,
}

impl<'a> Source<'a> {
    pub(super) fn plain(value: &'a Value) -> Self {
        Self {
            graph: None,
            value: SourceValue::Projected(value),
            referred: None,
            object: None,
        }
    }

    pub(super) fn graph(graph: &'a AssetGraph, value: &'a Value) -> Self {
        Self::read(Some(graph), value)
    }

    pub(super) fn object_occurrence(graph: &'a AssetGraph, occurrence: ObjectOccurrence) -> Self {
        Self::from_object_id(graph, occurrence.id)
    }

    pub(super) fn from_object_id(graph: &'a AssetGraph, id: u16) -> Self {
        if let Some(node) = graph.track_node(id) {
            return Self::scene(graph, id, node);
        }
        let value = occurrence_value(graph, id).expect("track projection already validated");
        Self::read_with_object(Some(graph), value, Some(id))
    }

    fn scene(graph: &'a AssetGraph, id: u16, node: &'a TrackNode) -> Self {
        Self {
            graph: Some(graph),
            value: SourceValue::Scene(node),
            referred: None,
            object: Some(id),
        }
    }

    fn read(graph: Option<&'a AssetGraph>, value: &'a Value) -> Self {
        Self::read_with_object(graph, value, None)
    }

    fn read_with_object(
        graph: Option<&'a AssetGraph>,
        mut value: &'a Value,
        mut object: Option<u16>,
    ) -> Self {
        if let Some(graph) = graph {
            loop {
                if !occurrence(value) {
                    if let Some(id) = value["$objectValue"]
                        .as_u64()
                        .and_then(|id| u16::try_from(id).ok())
                    {
                        if let Some(node) = graph.track_node(id) {
                            return Self::scene(graph, id, node);
                        }
                    }
                }
                let resolved = graph.road_for_ref(value).map_or_else(
                    || {
                        graph
                            .resolve(value)
                            .expect("track projection already validated")
                    },
                    |(base, _)| base,
                );
                if occurrence(value) {
                    return Self {
                        graph: Some(graph),
                        value: SourceValue::Projected(value),
                        referred: Some(resolved),
                        object: None,
                    };
                }
                if std::ptr::eq(resolved, value) {
                    break;
                }
                if let Some(id) = value["$objectValue"].as_u64() {
                    object = u16::try_from(id).ok();
                }
                value = resolved;
            }
        }
        Self {
            graph,
            value: SourceValue::Projected(value),
            referred: None,
            object,
        }
    }

    pub(super) fn with_object_hint(mut self, id: Option<u16>) -> Self {
        if self.object.is_none() && self.referred.is_none() {
            self.object = id.filter(|id| {
                self.graph
                    .and_then(|graph| graph.object(*id))
                    .is_some_and(|value| std::ptr::eq(value, self.raw_value()))
            });
        }
        self
    }

    pub(super) fn parsed_node(self) -> Option<(&'a AssetGraph, &'a TrackNode)> {
        let graph = self.graph?;
        let node = match self.value {
            SourceValue::Scene(node) => node,
            SourceValue::Projected(_) => graph.track_node(self.object?)?,
        };
        Some((graph, node))
    }

    pub(super) fn road(self) -> Option<&'a crate::RoadRecords> {
        self.graph?.road_records(self.object?)
    }

    pub(super) fn raw_value(self) -> &'a Value {
        match self.value {
            SourceValue::Projected(value) => value,
            SourceValue::Scene(_) => self
                .graph
                .and_then(|graph| graph.object(self.object.expect("native scene object identity")))
                .expect("validated native scene value"),
        }
    }

    pub(super) fn object_id(self) -> Option<u16> {
        self.object
    }

    pub(super) fn field(self, key: &str) -> Self {
        if let Some(referred) = self.referred {
            return match key {
                "value" => Self::read(self.graph, referred),
                "id" | "encoding" => Self::plain(&self.raw_value()[key]),
                _ => Self::plain(&Value::Null),
            };
        }
        if self.graph.is_some() && !field_is_projected(key) {
            return Self::plain(&Value::Null);
        }
        if key == "vertexData" {
            if let Some((graph, node)) = self.parsed_node() {
                return match node.vertex_field() {
                    Some(id) => Self::graph(
                        graph,
                        graph.field(id).expect("track projection already validated"),
                    ),
                    None => Self::plain(&Value::Null),
                };
            }
        }
        Self::read(self.graph, &self.raw_value()[key])
    }

    pub(super) fn index(self, index: usize) -> Self {
        Self::read(self.graph, &self.raw_value()[index])
    }

    pub(super) fn children(self) -> impl Iterator<Item = Self> + 'a {
        let parsed = self.parsed_node();
        let projected = parsed.is_none().then(|| self.field("children").array());
        parsed
            .into_iter()
            .flat_map(|(graph, node)| {
                node.core
                    .children
                    .iter()
                    .copied()
                    .map(|child| Self::object_occurrence(graph, child))
            })
            .chain(projected.into_iter().flatten())
    }

    pub(super) fn array(self) -> impl ExactSizeIterator<Item = Self> + Clone + 'a {
        arr(self.raw_value())
            .iter()
            .map(move |entry| Self::read(self.graph, entry))
    }

    pub(super) fn is_array(self) -> bool {
        self.raw_value().is_array()
    }

    pub(super) fn is_null(self) -> bool {
        self.raw_value().is_null()
    }

    pub(super) fn string(self) -> Option<&'a str> {
        self.raw_value().as_str()
    }

    pub(super) fn text(self) -> &'a str {
        self.string().unwrap_or("")
    }

    pub(super) fn boolean(self) -> bool {
        self.raw_value().as_bool().unwrap_or(false)
    }

    pub(super) fn number(self) -> f64 {
        if self.graph.is_none() {
            return num(self.raw_value());
        }
        if let Some(number) = self.raw_value().as_f64() {
            return number;
        }
        if self.referred.is_some() {
            return f64::NAN;
        }
        if let Some(fields) = self.raw_value().as_object() {
            if fields
                .keys()
                .filter(|key| {
                    field_is_projected(key) || matches!(key.as_str(), "slots" | "rigidGeometry")
                })
                .count()
                == 1
            {
                if let Some(bits) = self
                    .field("$float32")
                    .raw_value()
                    .as_u64()
                    .and_then(|bits| u32::try_from(bits).ok())
                {
                    return f32::from_bits(bits) as f64;
                }
            }
        }
        f64::NAN
    }

    pub(super) fn vector(self) -> V {
        std::array::from_fn(|i| self.index(i).number())
    }

    pub(super) fn attribute(self, name: &str) -> Option<&'a str> {
        self.field("attributes")
            .array()
            .find(|attribute| attribute.field("name").string() == Some(name))
            .map(|attribute| attribute.field("value").text())
    }

    pub(super) fn has_slot(self, index: usize) -> bool {
        if let Some((_, node)) = self.parsed_node() {
            return node.core.slots.get(index).is_some_and(Option::is_some);
        }
        self.referred.is_none() && !self.raw_value()["slots"][index].is_null()
    }

    pub(super) fn vertex_columns(self) -> Option<&'a VertexColumns> {
        if self.referred.is_some() {
            return None;
        }
        let field = if let Some((graph, node)) = self.parsed_node() {
            graph.typed_field(node.vertex_field()?)?
        } else {
            self.graph?
                .geometry_field(&self.raw_value()["vertexData"])?
        };
        match field {
            AssetField::Vertex(mesh) => Some(mesh.columns.as_ref()),
            _ => None,
        }
    }

    pub(super) fn unwrapped_vertex_columns(self) -> Option<&'a VertexColumns> {
        if self.parsed_node().is_none() && occurrence(&self.raw_value()["vertexData"]) {
            return None;
        }
        self.vertex_columns()
    }

    pub(super) fn has_rigid_geometry(self) -> bool {
        if self.referred.is_some() {
            false
        } else if let Some((_, node)) = self.parsed_node() {
            node.vertex_field().is_none() && node.geometry_field().is_some()
        } else if self.graph.is_some() {
            !self.raw_value()["rigidGeometry"].is_null()
        } else {
            self.raw_value()["rigidGeometry"].as_bool() == Some(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn graph() -> AssetGraph {
        AssetGraph {
            root: Value::Null,
            objects: BTreeMap::from([
                (
                    1,
                    json!({"name":"Relement","position":[-0.0,{"$float32":0x7f800000_u32,"ignored":1},4],"unused":{"$objectValue":999}}),
                ),
                (2, json!({"children":[{"$objectValue":2}]})),
            ]).into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        }
    }

    #[test]
    fn borrowed_projection_preserves_occurrences_flags_and_number_words() {
        let graph = graph();
        let root = json!({
            "propertyOccurrence":{"$object":1,"encoding":"reference","id":1},
            "slots":[null,{"$objectValue":999}],
            "rigidGeometry":{"$fieldValue":999}
        });
        validate(&graph, &root, 0).unwrap();
        let source = Source::graph(&graph, &root);
        assert!(!source.has_slot(0));
        assert!(source.has_slot(1));
        assert!(source.has_rigid_geometry());
        let reference = source.field("propertyOccurrence");
        assert_eq!(reference.field("encoding").string(), Some("reference"));
        assert!(reference.field("name").is_null());
        let resolved = reference.field("value");
        assert_eq!(resolved.field("name").string(), Some("Relement"));
        let [x, y, z] = resolved.field("position").vector();
        assert_eq!(x.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(y, f64::INFINITY);
        assert_eq!(z, 4.0);
    }

    #[test]
    fn projected_references_are_validated_before_selecting_an_operation() {
        let mut graph = graph();
        graph.root = json!({"root":{"kind":"track","scene":{"$objectValue":999}}});
        assert_eq!(
            super::super::run(&graph, "route", None, false, false).unwrap_err(),
            "Asset graph object reference is dangling"
        );
        assert_eq!(
            validate(&graph, graph.object(2).unwrap(), 0).unwrap_err(),
            "Native track summary nesting exceeds limit"
        );
    }
}

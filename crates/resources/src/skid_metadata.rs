use crate::affine_math::{affine, authored_local, f, mul, M};
use crate::asset_graph::ObjectRef;
use crate::mesh_fields::ObjectOccurrence;
use crate::object_parser::nodes::{Bounds, ModelNode, ModelShape, Node, Vector};
use crate::{AssetGraph, ResourceFloat, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

// Cold skid origins belong to the authored model graph, not the intentionally
// inert attachment nodes. Reuse the same rounded affine owner as actors.
#[derive(Serialize)]
struct SkidPoint {
    x: f64,
    y: f64,
    z: u8,
}

#[derive(Serialize)]
struct SkidSetup {
    sources: Vec<SkidPoint>,
    width: f64,
}

#[derive(Clone, Copy)]
enum NodeRef<'a> {
    Authored(u16),
    Projected(&'a Value),
}

enum NodeSource<'a> {
    Authored(&'a Node),
    Projected(&'a Value),
}

impl<'a> NodeRef<'a> {
    fn resolve(self, graph: &'a AssetGraph) -> Result<NodeSource<'a>> {
        let id = match self {
            Self::Authored(id) => id,
            Self::Projected(value) => {
                let Some(id) = value.get("$object").or_else(|| value.get("$objectValue")) else {
                    return Ok(NodeSource::Projected(graph.resolve(value)?));
                };
                id.as_u64()
                    .and_then(|id| u16::try_from(id).ok())
                    .ok_or("Asset graph reference ID is outside u16")?
            }
        };
        Ok(match graph.object_ref(id) {
            Some(ObjectRef::Model(node)) => NodeSource::Authored(&node.core),
            Some(ObjectRef::Track(node)) => NodeSource::Authored(&node.core),
            _ => NodeSource::Projected(
                graph
                    .object(id)
                    .ok_or("Asset graph object reference is dangling")?,
            ),
        })
    }

    fn occurrence_id(self, error: &'static str) -> Result<u16> {
        match self {
            Self::Authored(id) => Ok(id),
            Self::Projected(value) => value["id"]
                .as_u64()
                .map(|id| id as u16)
                .ok_or_else(|| error.into()),
        }
    }
}

impl<'a> NodeSource<'a> {
    fn class_is(&self, class: &str) -> bool {
        match self {
            Self::Authored(node) => node.class() == class,
            Self::Projected(value) => value["className"] == class,
        }
    }

    fn child(&self, index: usize) -> NodeRef<'a> {
        match self {
            Self::Authored(node) => node
                .children
                .get(index)
                .map_or(NodeRef::Projected(&Value::Null), |child| {
                    NodeRef::Authored(child.id)
                }),
            Self::Projected(value) => NodeRef::Projected(&value["children"][index]),
        }
    }

    fn child_count(&self) -> Result<usize> {
        match self {
            Self::Authored(node) => Ok(node.children.len()),
            Self::Projected(value) => value["children"]
                .as_array()
                .map(Vec::len)
                .ok_or_else(|| "Native character children missing".into()),
        }
    }

    fn supported_character_culling(&self) -> bool {
        match self {
            Self::Authored(node) => node.bounds_override == 0 && node.traversal_mode == 3,
            Self::Projected(value) => {
                value["serializedBoundsOverride"] == 0 && value["cullingTraversalMode"] == 3
            }
        }
    }

    fn skid_bound(&self, maximum: bool, axis: usize) -> Result<f64> {
        let number = match self {
            Self::Authored(node) => {
                let row = if maximum {
                    node.bounds0.max
                } else {
                    node.bounds0.min
                };
                Some(f64::from(f32::from_bits(row[axis].0)))
            }
            Self::Projected(node) => {
                let key = if maximum { "max" } else { "min" };
                node["bounds0"][key][axis].as_f64()
            }
        };
        number
            .filter(|v| v.is_finite())
            .ok_or_else(|| "Skid model bounds".into())
    }
}

fn skid_setup(
    graph: &AssetGraph,
    matrix: impl Fn(u16) -> Result<[f64; 16]>,
) -> Result<Option<(u16, SkidSetup)>> {
    let reference = NodeRef::Projected(&graph.root["root"]);
    let root = reference.resolve(graph)?;
    if !root.class_is("ReKart") {
        return Ok(None);
    }
    let local = |reference: NodeRef<'_>| -> Result<M> {
        let id = reference.occurrence_id("Skid model identity")?;
        Ok(affine(matrix(id)?))
    };
    let root_matrix = local(reference)?;
    let mut sources = Vec::new();
    let mut width = 0.;
    for index in [4, 5] {
        let parent_ref = root.child(index);
        let parent = parent_ref.resolve(graph)?;
        let wheel_ref = parent.child(0);
        let wheel = wheel_ref.resolve(graph)?;
        if !parent.class_is("Relement") || !wheel.class_is("ReToonRigid") {
            return Err("Skid rear wheel structure".into());
        }
        let matrix = mul(mul(root_matrix, local(parent_ref)?), local(wheel_ref)?);
        let center = |axis| -> Result<f64> {
            Ok(f(f(
                wheel.skid_bound(false, axis)? + wheel.skid_bound(true, axis)?
            ) * f(0.5)))
        };
        sources.push(SkidPoint {
            x: f(f(matrix[3]) + center(0)?),
            y: f(f(matrix[7]) + center(1)?),
            z: 0,
        });
        if index == 4 {
            width = f(wheel.skid_bound(true, 0)? - wheel.skid_bound(false, 0)?);
        }
    }
    let id = reference.occurrence_id("Skid root identity")?;
    Ok(Some((id, SkidSetup { sources, width })))
}

fn authored_matrix(value: &Value) -> Result<[f64; 16]> {
    let component = |value: &Value| {
        value
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| "Invalid native actor transform".to_string())
    };
    let transform = &value["transform"];
    let mut basis = [[0.; 3]; 3];
    let mut translation = [0.; 3];
    let mut scale = [0.; 3];
    for r in 0..3 {
        translation[r] = component(&transform["translation"][r])?;
        scale[r] = component(&transform["scale"][r])?;
        for c in 0..3 {
            basis[r][c] = component(&transform["basis"][r][c])?;
        }
    }
    Ok(authored_local(basis, translation, scale))
}

/// Cold attachment metadata only. Geometry/skin/key arenas stay resident and
/// are consumed directly by actor_asset, never projected into output arrays.
pub fn actor_metadata(graph: &AssetGraph) -> Result<AssetGraph> {
    let mut objects = BTreeMap::new();
    for (id, value) in graph.objects_view() {
        let class = value["className"].as_str().unwrap_or("");
        if matches!(class, "AlphaProperty" | "ZBufProperty") {
            objects.insert(id, value.clone());
        } else if matches!(
            class,
            "ReKart"
                | "RePet2"
                | "ReCharacter"
                | "Relement"
                | "ReTriList"
                | "ReToonRigid"
                | "ReToonSkinned"
        ) {
            let local = authored_matrix(value)?;
            let mut value = value.clone();
            let object = value
                .as_object_mut()
                .ok_or_else(|| "Invalid actor node".to_string())?;
            object.insert("nativeLocalMatrix".into(), json!(local));
            object.remove("geometry");
            object.remove("vertexData");
            if let Some(slots) = object.get_mut("slots").and_then(Value::as_array_mut) {
                for (index, slot) in slots.iter_mut().enumerate() {
                    if index != 3 && index != 10 {
                        *slot = Value::Null;
                    }
                }
            }
            objects.insert(id, value);
        }
    }
    if let Some((root, setup)) = skid_setup(graph, |id| {
        let value = &objects.get(&id).ok_or("Skid model metadata")?["nativeLocalMatrix"];
        serde_json::from_value(value.clone()).map_err(|_| "Skid authored matrix".into())
    })? {
        objects
            .get_mut(&root)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("nativeSkidSetup".into(), json!(setup));
    }
    Ok(AssetGraph {
        base: None,
        road_records: Default::default(),
        root: graph.root.clone(),
        objects: objects.into(),
        fields: BTreeMap::new(),
    })
}

#[derive(Clone, Copy, Serialize)]
struct AttachmentRef {
    id: u16,
    encoding: &'static str,
}

impl AttachmentRef {
    fn authored(value: ObjectOccurrence) -> Self {
        Self {
            id: value.id,
            encoding: value.encoding.label(),
        }
    }

    fn read(wire: &Value) -> Result<Option<Self>> {
        if wire.is_null() {
            return Ok(None);
        }
        let id = wire["id"]
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or("Native actor attachment identity")?;
        let encoding = match wire["encoding"].as_str() {
            Some("new") => "new",
            Some("reference") => "reference",
            _ => return Err("Native actor attachment encoding".into()),
        };
        Ok(Some(Self { id, encoding }))
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum AttachmentField<'a, T> {
    Authored(T),
    Projected(&'a Value),
}

impl<'a, T> AttachmentField<'a, T> {
    fn optional_projection(value: &'a Value) -> Option<Self> {
        (!value.is_null()).then_some(Self::Projected(value))
    }
}

#[derive(Serialize)]
struct AttachmentTransform {
    basis: [Vector; 3],
    translation: Vector,
    scale: Vector,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachmentNode<'a> {
    id: u16,
    name: &'a str,
    class_name: &'a str,
    children: Vec<AttachmentRef>,
    transform: AttachmentField<'a, AttachmentTransform>,
    bounds0: AttachmentField<'a, &'a Bounds>,
    bounds1: AttachmentField<'a, &'a Bounds>,
    serialized_bounds_override: u8,
    culling_traversal_mode: u32,
    raw_scalar: AttachmentField<'a, ResourceFloat>,
    node_enabled: u8,
    native_local_matrix: [f64; 16],
    slots: [Option<AttachmentRef>; 2],
    secondary_reference: Option<AttachmentRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    character_scalar: Option<AttachmentField<'a, ResourceFloat>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort_depth_bias: Option<AttachmentField<'a, ResourceFloat>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_bounds: Option<AttachmentField<'a, &'a Bounds>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    simple_shadow: Option<AttachmentField<'a, [ResourceFloat; 4]>>,
}

impl<'a> AttachmentNode<'a> {
    fn authored(id: u16, node: &'a ModelNode) -> Result<Self> {
        let core = &node.core;
        let component = |word: ResourceFloat| f64::from(f32::from_bits(word.0));
        let basis = core.basis.map(|row| row.map(component));
        let translation = core.position.map(component);
        let scale = core.scale.map(component);
        if !basis
            .iter()
            .flatten()
            .chain(&translation)
            .chain(&scale)
            .all(|word| word.is_finite())
        {
            return Err("Invalid native actor transform".into());
        }
        let mut row = Self {
            id,
            name: &core.name,
            class_name: core.class(),
            children: core
                .children
                .iter()
                .copied()
                .map(AttachmentRef::authored)
                .collect(),
            transform: AttachmentField::Authored(AttachmentTransform {
                basis: core.basis,
                translation: core.position,
                scale: core.scale,
            }),
            bounds0: AttachmentField::Authored(&core.bounds0),
            bounds1: AttachmentField::Authored(&core.bounds1),
            serialized_bounds_override: core.bounds_override,
            culling_traversal_mode: core.traversal_mode,
            raw_scalar: AttachmentField::Authored(core.scalar),
            node_enabled: core.enabled,
            native_local_matrix: authored_local(basis, translation, scale),
            slots: [
                core.slots[3].map(AttachmentRef::authored),
                core.slots[10].map(AttachmentRef::authored),
            ],
            secondary_reference: None,
            character_scalar: None,
            sort_depth_bias: None,
            root_bounds: None,
            simple_shadow: None,
        };
        match &node.extra {
            ModelShape::Plain => {}
            ModelShape::Kart {
                sort_depth,
                bounds,
                shadow,
            } => {
                row.sort_depth_bias = Some(AttachmentField::Authored(*sort_depth));
                row.root_bounds = Some(AttachmentField::Authored(bounds));
                row.simple_shadow = Some(AttachmentField::Authored(*shadow));
            }
            ModelShape::Character(scalar) => {
                row.character_scalar = Some(AttachmentField::Authored(*scalar))
            }
            ModelShape::Pet(sort_depth)
            | ModelShape::Rigid(sort_depth, _)
            | ModelShape::Triangles(sort_depth, _) => {
                row.sort_depth_bias = Some(AttachmentField::Authored(*sort_depth));
            }
            ModelShape::Skinned {
                sort_depth,
                secondary,
                ..
            } => {
                row.sort_depth_bias = Some(AttachmentField::Authored(*sort_depth));
                row.secondary_reference = secondary.map(AttachmentRef::authored);
            }
        }
        Ok(row)
    }
}

#[derive(Serialize)]
struct AttachmentProperty<'a> {
    id: u16,
    value: &'a Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorAttachments<'a> {
    root: AttachmentRef,
    node_count: u32,
    mesh_count: u32,
    nodes: Vec<AttachmentNode<'a>>,
    properties: Vec<AttachmentProperty<'a>>,
    skid: Option<SkidSetup>,
}

impl ActorAttachments<'_> {
    pub fn nodes_by_name(&self) -> impl Iterator<Item = (&str, u16)> {
        self.nodes.iter().map(|node| (node.name, node.id))
    }

    /// Original exhaust mount offset accumulates the authored local
    /// translations without composing the intermediate rotations.
    pub fn exhaust_offset(&self, root: u16, object: u16) -> Option<[f64; 3]> {
        let mut node = self.nodes.iter().find(|node| node.id == object)?;
        if node.native_local_matrix[12..15] == [0.; 3] {
            return None;
        }
        let mut offset = [0_f32; 3];
        for _ in 0..self.nodes.len() {
            for (axis, value) in offset.iter_mut().enumerate() {
                *value += node.native_local_matrix[12 + axis] as f32;
            }
            if node.id == root {
                return Some(offset.map(f64::from));
            }
            node = self.nodes.iter().find(|parent| parent.children.iter().any(|child| child.id == node.id))?;
        }
        None
    }

    pub fn simple_shadow(&self, root: u16) -> Option<[f64; 4]> {
        let shadow = self.nodes.iter().find(|node| node.id == root)?.simple_shadow.as_ref()?;
        match shadow {
            AttachmentField::Authored(words) => Some(words.map(|word| f64::from(f32::from_bits(word.0)))),
            AttachmentField::Projected(value) => {
                let mut rect = [0.; 4];
                for (i, coord) in rect.iter_mut().enumerate() {
                    *coord = crate::resource_number(&value[i])?;
                }
                Some(rect)
            }
        }
    }

    pub fn skid_geometry(&self) -> Option<(f64, Vec<[f64; 3]>)> {
        let skid = self.skid.as_ref()?;
        Some((skid.width, skid.sources.iter().map(|p| [p.x, p.y, f64::from(p.z)]).collect()))
    }
}

/// Cold attachment rows contain stable Object47 IDs and ordinals. The
/// runtime model keeps its authored properties, controllers and mesh columns.
pub fn actor_attachments(graph: &AssetGraph) -> Result<ActorAttachments<'_>> {
    let mut nodes = Vec::new();
    let mut properties = Vec::new();
    let mut matrices = BTreeMap::new();
    for id in graph.object_ids() {
        match graph
            .object_ref(id)
            .ok_or("Native actor attachment identity")?
        {
            ObjectRef::Model(node) => {
                let row = AttachmentNode::authored(id, node)?;
                matrices.insert(id, row.native_local_matrix);
                nodes.push(row);
                continue;
            }
            ObjectRef::ModelRecord(record)
                if !matches!(record.class_name(), "AlphaProperty" | "ZBufProperty") =>
            {
                continue;
            }
            _ => {}
        }
        let node = graph.object(id).ok_or("Native actor attachment identity")?;
        let class_name = node["className"].as_str().unwrap_or("");
        match class_name {
            "AlphaProperty" | "ZBufProperty" => {
                properties.push(AttachmentProperty { id, value: node });
                continue;
            }
            "ReKart" | "RePet2" | "ReCharacter" | "Relement" | "ReTriList" | "ReToonRigid"
            | "ReToonSkinned" => {}
            _ => continue,
        }
        let matrix = authored_matrix(node)?;
        matrices.insert(id, matrix);
        let children = node["children"]
            .as_array()
            .ok_or("Native actor attachment children")?
            .iter()
            .map(|child| {
                AttachmentRef::read(child)?.ok_or_else(|| "Native actor attachment child".into())
            })
            .collect::<Result<_>>()?;
        let slots = [
            AttachmentRef::read(&node["slots"][3])?,
            AttachmentRef::read(&node["slots"][10])?,
        ];
        nodes.push(AttachmentNode {
            id,
            name: node["name"]
                .as_str()
                .ok_or("Native actor attachment name")?,
            class_name,
            children,
            transform: AttachmentField::Projected(&node["transform"]),
            bounds0: AttachmentField::Projected(&node["bounds0"]),
            bounds1: AttachmentField::Projected(&node["bounds1"]),
            serialized_bounds_override: node["serializedBoundsOverride"].as_u64().unwrap_or(0)
                as u8,
            culling_traversal_mode: node["cullingTraversalMode"].as_u64().unwrap_or(0) as u32,
            raw_scalar: AttachmentField::Projected(&node["rawScalar"]),
            node_enabled: node["nodeEnabled"].as_u64().unwrap_or(0) as u8,
            native_local_matrix: matrix,
            slots,
            secondary_reference: AttachmentRef::read(&node["secondaryReference"])?,
            character_scalar: AttachmentField::optional_projection(&node["characterScalar"]),
            sort_depth_bias: AttachmentField::optional_projection(&node["sortDepthBias"]),
            root_bounds: AttachmentField::optional_projection(&node["rootBounds"]),
            simple_shadow: AttachmentField::optional_projection(&node["simpleShadow"]),
        });
    }
    let root = AttachmentRef::read(&graph.root["root"])?.ok_or("Native actor attachment root")?;
    let skid = skid_setup(graph, |id| {
        matrices
            .get(&id)
            .copied()
            .ok_or_else(|| "Skid model metadata".into())
    })?;
    Ok(ActorAttachments {
        root,
        node_count: graph.root["nodeCount"].as_u64().unwrap_or(0) as u32,
        mesh_count: graph.root["meshCount"].as_u64().unwrap_or(0) as u32,
        nodes,
        properties,
        skid: skid.map(|(_, setup)| setup),
    })
}

pub fn character_metadata(graph: &AssetGraph) -> Result<AssetGraph> {
    let mut objects = BTreeMap::new();
    for (id, value) in graph.objects_view() {
        let class = value["className"].as_str().unwrap_or("");
        if matches!(
            class,
            "CharSequence" | "PetSequence" | "PRSTontroller" | "IntTontroller"
        ) {
            let mut value = value.clone();
            let object = value
                .as_object_mut()
                .ok_or_else(|| "Invalid character metadata".to_string())?;
            if class == "CharSequence" || class == "PetSequence" {
                object.insert("nativeMetadata".into(), true.into());
            } else {
                for key in ["position", "rotation", "scale", "keys"] {
                    object.remove(key);
                }
            }
            objects.insert(id, value);
        }
    }
    Ok(AssetGraph {
        base: None,
        road_records: Default::default(),
        root: graph.root.clone(),
        objects: objects.into(),
        fields: BTreeMap::new(),
    })
}

/// Object47 IDs in authored child order. Each row carries the parent row and
/// child slot so a cold socket lookup can bind the ordinal path.
pub fn character_socket_topology(graph: &AssetGraph) -> Result<Vec<u32>> {
    fn visit(
        graph: &AssetGraph,
        reference: NodeRef<'_>,
        parent: u32,
        slot: u32,
        depth: usize,
        seen: &mut std::collections::BTreeSet<u16>,
        rows: &mut Vec<u32>,
    ) -> Result<()> {
        let id = match reference {
            NodeRef::Authored(id) => id,
            NodeRef::Projected(value) => value["$object"]
                .as_u64()
                .and_then(|id| u16::try_from(id).ok())
                .ok_or("Native character source identity unavailable.")?,
        };
        if depth >= 256 || seen.len() >= 4096 || !seen.insert(id) {
            return Err("Invalid native character source topology.".into());
        }
        let row = rows.len() as u32 / 3;
        rows.extend_from_slice(&[u32::from(id), parent, slot]);
        let node = reference.resolve(graph)?;
        for slot in 0..node.child_count()? {
            visit(
                graph,
                node.child(slot),
                row,
                slot as u32,
                depth + 1,
                seen,
                rows,
            )?;
        }
        Ok(())
    }

    let reference = NodeRef::Projected(&graph.root["root"]);
    let root = reference.resolve(graph)?;
    let skin = root.child(0).resolve(graph)?;
    if !root.supported_character_culling() || !skin.class_is("ReToonSkinned") {
        return Err("Native character root/skin unsupported.".into());
    }
    let mut rows = Vec::new();
    visit(
        graph,
        reference,
        u32::MAX,
        0,
        0,
        &mut Default::default(),
        &mut rows,
    )?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
        bytes.extend(0x47aa_u16.to_le_bytes());
        bytes.extend(stamp.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }

    fn head(bytes: &mut Vec<u8>, stamp: u32, id: u16, children: u32) {
        object(bytes, stamp, id);
        bytes.extend(0_u32.to_le_bytes()); // Empty name.
        bytes.extend(children.to_le_bytes());
    }

    fn pose(bytes: &mut Vec<u8>, traversal: u32, min_x: f32) {
        for value in [
            1_f32, 0., 0., 0., 1., 0., 0., 0., 1., -0., 3., 0., 1., 1., 1., min_x, -1., 0., 1., 3.,
            4.,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(0); // Bounds override.
        bytes.extend(traversal.to_le_bytes());
        bytes.extend([0; 7 * 4]); // Secondary bounds and scalar.
        bytes.push(1); // Enabled.
    }

    fn projected(graph: &AssetGraph) -> AssetGraph {
        AssetGraph {
            base: None,
            road_records: Default::default(),
            root: graph.root.clone(),
            objects: graph
                .objects_view()
                .into_iter()
                .map(|(id, row)| (id, row.clone()))
                .collect::<BTreeMap<_, _>>()
                .into(),
            fields: BTreeMap::new(),
        }
    }

    #[test]
    fn sockets_keep_ordinals_and_reject_repeat_identity_without_projection() {
        for repeated in [false, true] {
            let mut bytes = Vec::new();
            head(&mut bytes, 0x186f0444, 1, 1 + u32::from(repeated)); // ReCharacter.
            head(&mut bytes, 0x23330523, 2, 1); // ReToonSkinned.
            head(&mut bytes, 0x0e07033c, 3, 0); // Relement.
            pose(&mut bytes, 0, -2.);
            bytes.extend([0; 12]); // Slots and property.
            pose(&mut bytes, 0, -2.);
            bytes.extend([0; 12 + 4]); // Slots, property and sort depth.
            bytes.extend(0x27aa_u16.to_le_bytes());
            bytes.extend(10_u16.to_le_bytes());
            bytes.extend([0; 16 + 1]); // Empty skin and secondary reference.
            if repeated {
                bytes.extend(0x47bb_u16.to_le_bytes());
                bytes.extend(3_u16.to_le_bytes());
            }
            pose(&mut bytes, 3, -2.);
            bytes.extend([0; 12 + 4]); // Slots, property and character scalar.
            let graph = crate::parse_model(&bytes, "model").unwrap();
            let expected = if repeated {
                Err("Invalid native character source topology.".into())
            } else {
                Ok(vec![1, u32::MAX, 0, 2, 0, 0, 3, 1, 0])
            };
            assert_eq!(character_socket_topology(&graph), expected);
            assert!(graph.cached_object_projections().is_empty());
            assert_eq!(character_socket_topology(&projected(&graph)), expected);
        }
    }

    #[test]
    fn kart_attachment_wire_preserves_skid_math_and_skips_unused_controller() {
        for minimum in [-2., f32::NAN] {
            let mut bytes = Vec::new();
            head(&mut bytes, 0x078c0249, 1, 6); // ReKart.
            for parent in 2..=7 {
                let rear = parent >= 6;
                head(&mut bytes, 0x0e07033c, parent, u32::from(rear));
                if rear {
                    head(&mut bytes, 0x192a0446, parent + 10, 0); // ReToonRigid.
                    pose(&mut bytes, 0, minimum);
                    bytes.extend([0; 12 + 4]); // Slots, property and sort depth.
                    bytes.extend(0x27aa_u16.to_le_bytes());
                    bytes.extend((parent + 20).to_le_bytes());
                    bytes.extend([0; 16]); // Empty rigid mesh.
                }
                pose(&mut bytes, 0, -2.);
                bytes.extend([0; 12]);
            }
            pose(&mut bytes, 0, -2.);
            bytes.push(1);
            object(&mut bytes, 0x224b052a, 8); // PRSTontroller.
            bytes.extend([0; 32 + 3 + 24]); // Clock, absent keys and first/last cache.
            bytes.extend([0; 2]);
            bytes.push(1);
            object(&mut bytes, 0x2359054b, 9); // AlphaProperty.
            bytes.extend([0; 15]);
            bytes.extend([0; 8 + 4 + 24 + 16]); // Slots, property, sort depth, bounds and shadow.

            let graph = crate::parse_model(&bytes, "model").unwrap();
            let wire = |graph: &AssetGraph| -> Result<String> {
                Ok(serde_json::to_string(&actor_attachments(graph)?).unwrap())
            };
            let authored = wire(&graph);
            assert_eq!(
                graph
                    .cached_object_projections()
                    .into_keys()
                    .collect::<Vec<_>>(),
                vec![9]
            );
            let compatibility = projected(&graph);
            let compatibility = wire(&compatibility);
            if minimum.is_nan() {
                assert_eq!(authored.unwrap_err(), "Skid model bounds");
                assert_eq!(compatibility.unwrap_err(), "Skid model bounds");
            } else {
                let data: Value = serde_json::from_str(&authored.unwrap()).unwrap();
                let compatibility: Value = serde_json::from_str(&compatibility.unwrap()).unwrap();
                assert_eq!(data, compatibility);
                for rows in [data["nodes"].as_array(), compatibility["nodes"].as_array()] {
                    for row in rows.unwrap() {
                        assert_eq!(
                            row["nativeLocalMatrix"][12].as_f64().unwrap().to_bits(),
                            (-0_f64).to_bits()
                        );
                    }
                }
                assert_eq!(
                    data["skid"],
                    json!({"sources":[{"x":-0.5,"y":10.0,"z":0},{"x":-0.5,"y":10.0,"z":0}],"width":3.0})
                );
            }
        }
    }
}

//! Native character admission over the existing immutable ResourceAsset graph.
//! The topology is compiled once into Actor's resident nodes. No host scene tree
//! or second animation owner participates in node lookup or attachment identity.
use crate::{actor_math, asset_resources::AssetGraph};
use bevy::ecs::storage::SparseSetIndex;
use bevy::prelude::*;
use openkart_resources::asset_graph::{ModelNodeRef, ModelTransform};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc};

type R<T> = Result<T, String>;
const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 256;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CharacterDescriptor {
    schema: u32,
    toon_texture: u32,
    body_texture: u32,
    faces: Vec<[u32; 2]>,
    convert_client_coordinates: bool,
    transition: Value,
}

/// NS-1 identity includes the existing Main World's identity. Its versioned
/// payload is exposed through the existing ABI34 actor/node adapters.
/// View handles are monotonic only inside one World; a receiver alone cannot
/// distinguish an accidentally forwarded node from another runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeNodeRef {
    pub schema: u32,
    pub runtime: u32,
    pub view: u32,
    pub actor: u32,
    pub object: u16,
    pub node: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeCharacterAdmission {
    pub schema: u32,
    pub runtime: u32,
    pub view: u32,
    pub actor: u32,
    pub node_count: u32,
    pub root: NativeNodeRef,
}

/// This immutable component lives on the actual Actor entity, not in another
/// handle registry. The Arc keeps source child order available for cold socket
/// lookup after the caller releases its ResourceAsset facade. Despawning that
/// Actor drops this lease; it does not pin every previously loaded model.
#[derive(Component)]
pub(crate) struct NativeCharacterTopology {
    graph: Arc<AssetGraph>,
    objects: BTreeMap<u16, u32>,
    root: u16,
    node_count: u32,
}

pub(crate) struct NativeCharacterPlan {
    pub skeleton: Vec<f64>,
    pub config: Value,
    pub topology: NativeCharacterTopology,
}

fn object_id(reference: &Value) -> R<u16> {
    let id = reference
        .get("$object")
        .or_else(|| reference.get("$objectValue"))
        .and_then(Value::as_u64)
        .and_then(|id| u16::try_from(id).ok())
        .ok_or("Native character Object47 reference")?;
    if reference
        .get("id")
        .is_some_and(|value| value.as_u64() != Some(id as u64))
    {
        return Err("Native character Object47 identity mismatch".into());
    }
    Ok(id)
}

#[derive(Clone, Copy)]
enum CharacterNode<'a> {
    Parsed(ModelNodeRef<'a>),
    Projected(&'a Value),
}

enum Children<'a> {
    Parsed(ModelNodeRef<'a>),
    Projected(&'a [Value]),
}

impl Children<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Parsed(node) => node.child_count(),
            Self::Projected(rows) => rows.len(),
        }
    }

    fn id(&self, index: usize, missing: &'static str) -> R<u16> {
        match self {
            Self::Parsed(node) => node.child(index).ok_or_else(|| missing.into()),
            Self::Projected(rows) => object_id(rows.get(index).ok_or(missing)?),
        }
    }
}

impl<'a> CharacterNode<'a> {
    fn read(graph: &'a AssetGraph, id: u16) -> R<Self> {
        if let Some(node) = graph.model_node_view(id) {
            return Ok(Self::Parsed(node));
        }
        graph
            .object(id)
            .map(Self::Projected)
            .ok_or("Native character object missing".into())
    }

    fn class(self) -> Option<&'a str> {
        match self {
            Self::Parsed(node) => Some(node.class()),
            Self::Projected(node) => node["className"].as_str(),
        }
    }

    fn uses_character_culling(self) -> bool {
        match self {
            Self::Parsed(node) => node.culling() == (0, 3),
            Self::Projected(node) => {
                node["serializedBoundsOverride"] == 0 && node["cullingTraversalMode"] == 3
            }
        }
    }

    fn enabled(self) -> R<bool> {
        match self {
            Self::Parsed(node) => Ok(node.enabled()),
            Self::Projected(node) => node["nodeEnabled"]
                .as_u64()
                .filter(|value| *value <= u8::MAX as u64)
                .map(|value| value != 0)
                .ok_or("Native character node visibility".into()),
        }
    }

    fn name(self) -> Option<&'a str> {
        match self {
            Self::Parsed(node) => Some(node.name()),
            Self::Projected(node) => node["name"].as_str(),
        }
    }

    fn children(self) -> R<Children<'a>> {
        match self {
            Self::Parsed(node) => Ok(Children::Parsed(node)),
            Self::Projected(node) => node["children"]
                .as_array()
                .map(|rows| Children::Projected(rows))
                .ok_or("Native character children missing".into()),
        }
    }

    fn local_matrix(self) -> R<[f64; 16]> {
        match self {
            Self::Parsed(node) => {
                let ModelTransform {
                    basis,
                    translation,
                    scale,
                } = node.transform();
                if !basis
                    .iter()
                    .flatten()
                    .chain(&translation)
                    .chain(&scale)
                    .all(|n| n.is_finite())
                {
                    return Err("Invalid native actor transform".into());
                }
                Ok(actor_math::authored_local(basis, translation, scale))
            }
            Self::Projected(node) => local_matrix(node),
        }
    }
}

fn component(value: &Value) -> R<f64> {
    value
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or("Invalid native actor transform".into())
}

fn local_matrix(node: &Value) -> R<[f64; 16]> {
    let transform = &node["transform"];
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
    Ok(actor_math::authored_local(basis, translation, scale))
}

fn validate_fields(value: &Value, allowed: &[&str], error: &'static str) -> R<()> {
    let object = value.as_object().ok_or(error)?;
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(error.into());
    }
    Ok(())
}

fn handle(value: &Value) -> R<u32> {
    value
        .as_u64()
        .and_then(|id| u32::try_from(id).ok())
        .filter(|id| *id != 0)
        .ok_or("Native character requires a cold transition owner".into())
}

fn optional_u32(value: &Value, name: &str) -> R<()> {
    if let Some(value) = value.get(name) {
        value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or("Native character control integer")?;
    }
    Ok(())
}

fn optional_bool(value: &Value, name: &str) -> R<()> {
    if value.get(name).is_some_and(|value| !value.is_boolean()) {
        return Err("Native character control boolean".into());
    }
    Ok(())
}

fn validate_transition(value: &Value) -> R<()> {
    validate_fields(
        value,
        &["coldTransition", "control", "reverse", "award"],
        "Native character transition descriptor",
    )?;
    handle(&value["coldTransition"])?;
    optional_bool(value, "reverse")?;
    let control = &value["control"];
    validate_fields(
        control,
        &["kind", "state", "alwaysLinked", "bootstrapMotion"],
        "Native character control descriptor",
    )?;
    if !matches!(
        control["kind"].as_str(),
        Some("driving" | "single" | "linked" | "alternate" | "collection" | "action" | "npc")
    ) {
        return Err("Native character control kind".into());
    }
    optional_u32(control, "state")?;
    optional_u32(control, "bootstrapMotion")?;
    optional_bool(control, "alwaysLinked")?;
    if let Some(award) = value.get("award") {
        validate_fields(
            award,
            &["coldTransition", "reverse", "active", "last"],
            "Native character award descriptor",
        )?;
        let award_handle = handle(&award["coldTransition"])?;
        if award_handle == handle(&value["coldTransition"])? {
            return Err("Native character award cannot alias its driver".into());
        }
        optional_bool(award, "reverse")?;
        optional_bool(award, "active")?;
        optional_u32(award, "last")?;
    }
    Ok(())
}

struct Builder<'a> {
    graph: &'a AssetGraph,
    skeleton: Vec<f64>,
    objects: BTreeMap<u16, u32>,
    bindings: Vec<Value>,
    face_nodes: Vec<u16>,
}

impl<'a> Builder<'a> {
    fn node(&mut self, parent: i32, visible: bool, client: bool, local: [f64; 16]) -> R<u32> {
        let index = (self.skeleton.len() - 1) / 19;
        if index >= MAX_NODES {
            return Err("Native character node budget".into());
        }
        self.skeleton.extend([
            parent as f64,
            u8::from(visible) as f64,
            u8::from(client) as f64,
        ]);
        self.skeleton.extend(local);
        self.skeleton[0] = (index + 1) as f64;
        Ok(index as u32)
    }

    fn authored_node(
        &mut self,
        id: u16,
        parent: u32,
        parent_face: bool,
    ) -> R<(u32, bool, Children<'a>)> {
        let source = CharacterNode::read(self.graph, id)?;
        if self.objects.contains_key(&id) {
            return Err("Shared native character scene node".into());
        }
        let class = source.class().ok_or("Native character node class")?;
        if !matches!(
            class,
            "ReKart" | "Relement" | "ReCharacter" | "ReToonRigid" | "ReTriList" | "ReToonSkinned"
        ) {
            return Err("Native character child is not an element".into());
        }
        let enabled = source.enabled()?;
        let name = source.name().ok_or("Native character node name")?;
        let face = parent_face || name == "face" || name == "eyebrow";
        let owner = self.node(parent as i32, enabled, true, source.local_matrix()?)?;
        self.objects.insert(id, owner);
        let (body, outline) = if class == "ReTriList" {
            (owner as i32, -1)
        } else if matches!(class, "ReToonRigid" | "ReToonSkinned") {
            let identity = actor_math::wide(actor_math::ID);
            let body = self.node(owner as i32, true, false, identity)?;
            let outline = self.node(owner as i32, true, false, identity)?;
            if class == "ReToonRigid" && face {
                self.face_nodes.push(id);
            }
            (body as i32, outline as i32)
        } else {
            (-1, -1)
        };
        self.bindings.push(json!([id, owner, body, outline]));
        Ok((owner, face, source.children()?))
    }

    fn authored(&mut self, id: u16, parent: u32, parent_face: bool, depth: usize) -> R<()> {
        let (owner, face, children) = self.authored_node(id, parent, parent_face)?;
        for index in 0..children.len() {
            if depth + 1 >= MAX_DEPTH {
                return Err("Native character hierarchy depth".into());
            }
            let child = children.id(index, "Native character child missing")?;
            self.authored(child, owner, face, depth + 1)?;
        }
        Ok(())
    }
}

/// Build the descriptor consumed by the existing actor compiler. Geometry,
/// material inheritance, skin, transition state and publication stay there.
pub(crate) fn character(graph: Arc<AssetGraph>, descriptor: &Value) -> R<NativeCharacterPlan> {
    let descriptor: CharacterDescriptor = serde_json::from_value(descriptor.clone())
        .map_err(|error| format!("Native character descriptor: {error}"))?;
    if descriptor.schema != 1 {
        return Err("Native character schema mismatch".into());
    }
    if descriptor.faces.len() > 256 {
        return Err("Native character face budget".into());
    }
    let mut faces = std::collections::BTreeSet::new();
    for face in &descriptor.faces {
        if !faces.insert(face[0]) {
            return Err("Duplicate native character face".into());
        }
    }
    validate_transition(&descriptor.transition)?;
    let root_id = object_id(&graph.root["root"])?;
    let root = CharacterNode::read(&graph, root_id)?;
    if root.class() != Some("ReCharacter") {
        return Err("Native character root class".into());
    }
    if !root.uses_character_culling() {
        return Err("Native character root bounds mode unsupported".into());
    }
    let first = root
        .children()?
        .id(0, "Native character main skin missing")?;
    if CharacterNode::read(&graph, first)?.class() != Some("ReToonSkinned") {
        return Err("Native character main skin must be child0".into());
    }
    let mut builder = Builder {
        graph: &graph,
        skeleton: vec![0.],
        objects: BTreeMap::new(),
        bindings: vec![],
        face_nodes: vec![],
    };
    let identity = actor_math::wide(actor_math::ID);
    let outer = if descriptor.convert_client_coordinates {
        [
            1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
        ]
    } else {
        identity
    };
    // Actor input owns only the preview's placement root. Keeping the model's
    // fixed coordinate conversion below it matches Scene -> character -> cull
    // and prevents a later placement command from erasing that conversion.
    let placement = builder.node(-1, true, false, identity)?;
    let root = builder.node(placement as i32, true, true, outer)?;
    let culling = builder.node(root as i32, true, false, identity)?;
    builder.authored(root_id, culling, false, 0)?;
    let node_count = builder.skeleton[0] as u32;
    let config = json!({
        "toonTexture": descriptor.toon_texture,
        "models": [{
            "asset": 0, "kind": "character", "bodyTexture": descriptor.body_texture,
            "faces": descriptor.faces, "transition": descriptor.transition,
            "nodes": builder.bindings, "faceNodes": builder.face_nodes, "outlineRoot": culling,
            "appearances": [],
        }],
    });
    Ok(NativeCharacterPlan {
        skeleton: builder.skeleton,
        config,
        topology: NativeCharacterTopology {
            objects: builder.objects,
            graph,
            root: root_id,
            node_count,
        },
    })
}

/// Assemble the authored kart hierarchy (with Y-up client coordinate conversion,
/// wheel bindings, and mounted driver character) for `map_raw_actor`.
#[cfg(not(target_arch = "wasm32"))]
// The body, wheel batches and named animated parts follow the original coating projection.
fn kart_coating(
    graph: &AssetGraph,
    nodes: &BTreeMap<u16, u32>,
    root: u16,
    coating: &crate::DriverCoating,
) -> R<Value> {
    use crate::race_vehicle::KART_CHANNELS;
    let child = |id, index| {
        CharacterNode::read(graph, id)
            .ok()?
            .children()
            .ok()?
            .id(index, "coating child")
            .ok()
    };
    let body = child(root, 0).ok_or("coating requires a kart body")?;
    let is_rigid = |id| {
        CharacterNode::read(graph, id)
            .ok()
            .and_then(CharacterNode::class)
            == Some("ReToonRigid")
    };
    let mut draws = BTreeMap::new();
    let mut add = |id: Option<u16>,
                   matrix: Option<u16>,
                   enabled: bool,
                   reflection: bool,
                   body_visibility: bool|
     -> R<()> {
        if let Some(id) = id.filter(|id| is_rigid(*id)) {
            let draw = json!({
                "object": id, "enabled": enabled, "reflection": reflection,
                "matrixNode": nodes[&matrix.unwrap_or(id)],
                "bodyVisibilityNode": if body_visibility { nodes[&body] as i64 } else { -1 },
            });
            if draws.insert(id, draw).is_some() {
                return Err("coating draw appears in multiple authored batches".into());
            }
        }
        Ok(())
    };
    add(Some(body), Some(root), true, true, false)?;
    for index in 1..=5 {
        add(
            child(root, index).and_then(|id| child(id, 0)),
            None,
            false,
            index == 1,
            false,
        )?;
    }
    for name in coating
        .attachments
        .iter()
        .map(String::as_str)
        .filter(|name| !name.is_empty())
        .chain(KART_CHANNELS.iter().copied())
    {
        let mut matching = nodes.keys().copied().filter(|&id| {
            CharacterNode::read(graph, id)
                .ok()
                .and_then(CharacterNode::name)
                == Some(name)
        });
        if let Some(parent) = matching.next() {
            if matching.next().is_some() {
                return Err(format!("ambiguous coating attachment {name}"));
            }
            add(
                child(parent, 0),
                None,
                true,
                true,
                KART_CHANNELS.contains(&name),
            )?;
        }
    }
    if !draws.contains_key(&body)
        || nodes
            .keys()
            .any(|id| is_rigid(*id) && !draws.contains_key(id))
    {
        return Err("coating is incompatible with this kart's rigid model batches".into());
    }
    Ok(json!({
        "environment": coating.environment, "clock": coating.clock, "atlasLease": coating.atlas_lease,
        "sourceIndex": coating.source_index, "offset": [0, 0], "draws": draws.into_values().collect::<Vec<_>>(),
    }))
}

pub(crate) fn driver_topology(
    kart: &AssetGraph,
    character: &AssetGraph,
    textures: [u32; 4],
    options: &crate::DriverActorOptions,
    clip_count: usize,
    motions: &[[i32; 5]],
    linked: Option<LinkedCharacterTopology<'_>>,
) -> R<(Vec<f64>, Value, u32)> {
    let [toon, body, suit, face] = textures;
    let identity = actor_math::wide(actor_math::ID);
    // Matches `convertClientCoordinates` (Rx(-pi/2)): maps authored Z-up kart/rider
    // space into the engine's unified Y-up world space beneath actor node 0.
    let mut client_to_world = identity;
    client_to_world[5] = 0.;
    client_to_world[6] = -1.;
    client_to_world[9] = 1.;
    client_to_world[10] = 0.;

    let mut builder = Builder {
        graph: kart,
        skeleton: vec![0.],
        objects: BTreeMap::new(),
        bindings: vec![],
        face_nodes: vec![],
    };
    let placement = builder.node(-1, true, false, identity)?;
    let outer = builder.node(placement as i32, true, true, client_to_world)?;
    let culling = builder.node(outer as i32, true, false, identity)?;
    let root_id = object_id(&kart.root["root"])?;
    let root = CharacterNode::read(kart, root_id)?;
    if root.class() != Some("ReKart") {
        return Err("Kart root is not ReKart".into());
    }
    let children = root.children()?;
    let seat_id = children.id(6, "Kart has no rider mount")?;
    // During transformation the kart hides its children up to the balloon
    // marker, except for the seat that carries both riders. Gate that prefix
    // as a group so sampled part visibility survives both transitions.
    let body_gate = if linked.as_ref().is_some_and(|link| !link.always) {
        let (owner, face, _) = builder.authored_node(root_id, culling, false)?;
        let gate = builder.node(owner as i32, true, false, identity)?;
        let mut prefix = true;
        for index in 0..children.len() {
            let child = children.id(index, "Missing kart child")?;
            if CharacterNode::read(kart, child)?.name() == Some("balloon") {
                prefix = false;
            }
            let parent = if prefix && child != seat_id {
                gate
            } else {
                owner
            };
            builder.authored(child, parent, face, 1)?;
        }
        Some(gate)
    } else {
        builder.authored(root_id, culling, false, 0)?;
        None
    };
    let seat = *builder
        .objects
        .get(&seat_id)
        .ok_or("Kart rider mount is unavailable")?;
    let kart_root = builder.objects[&root_id];

    let mut wheel_wire = vec![
        f64::from(options.wheel_fixed),
        f64::from(options.ignore_wheel_steer),
        f64::from(options.ext_wheel_type.min(2)),
        options.ext_wheel_speed,
    ];
    let bind = |id: u16| -> R<[f64; 7]> {
        let matrix = CharacterNode::read(kart, id)?.local_matrix()?;
        let scale = |i: usize| {
            let column: &[f64] = &matrix[i..i + 3];
            column.iter().map(|v| v * v).sum::<f64>().sqrt()
        };
        Ok([
            f64::from(builder.objects[&id]),
            matrix[12],
            matrix[13],
            matrix[14],
            scale(0),
            scale(4),
            scale(8),
        ])
    };
    let steer_mount_id = children.id(1, "Kart steering mount is unavailable")?;
    let steer_mount = CharacterNode::read(kart, steer_mount_id)?;
    if steer_mount.class() != Some("Relement") {
        return Err("Kart steering mount is not Relement".into());
    }
    let handle_id = steer_mount
        .children()?
        .id(0, "Kart steering handle is unavailable")?;
    let handle = CharacterNode::read(kart, handle_id)?;
    if handle.class() != Some("ReToonRigid") {
        return Err("Kart steering handle is not ReToonRigid".into());
    }
    wheel_wire.extend(bind(handle_id)?);
    let mut main_wheels = [0; 4];
    for (index, id) in main_wheels.iter_mut().enumerate() {
        let mount = children.id(index + 2, "Kart wheel mount is unavailable")?;
        let wheel = CharacterNode::read(kart, mount)?
            .children()?
            .id(0, "Kart wheel is unavailable")?;
        if CharacterNode::read(kart, wheel)?.class() != Some("ReToonRigid") {
            return Err("Kart wheel is not ReToonRigid".into());
        }
        wheel_wire.extend(bind(wheel)?);
        *id = wheel;
    }
    let find_named_attachment = |name: &str| -> Option<u16> {
        if name.is_empty() {
            return None;
        }
        let parent_id = builder.objects.keys().copied().find(|&id| {
            CharacterNode::read(kart, id)
                .ok()
                .and_then(CharacterNode::name)
                .is_some_and(|node_name| node_name == name)
        })?;
        let child_id = CharacterNode::read(kart, parent_id)
            .ok()?
            .children()
            .ok()?
            .id(0, "Kart attachment child is unavailable")
            .ok()?;
        let child = CharacterNode::read(kart, child_id).ok()?;
        (child.class() == Some("ReToonRigid") && builder.objects.contains_key(&child_id))
            .then_some(child_id)
    };
    for name in &options.ext_wheels {
        if let Some(id) = find_named_attachment(name) {
            wheel_wire.push(1.);
            wheel_wire.extend(bind(id)?);
        } else {
            wheel_wire.push(0.);
        }
    }
    for name in &options.ext_steers {
        if let Some(id) = find_named_attachment(name) {
            wheel_wire.push(1.);
            wheel_wire.extend(bind(id)?);
        } else {
            wheel_wire.push(0.);
        }
    }
    if options.motorcycle {
        wheel_wire.push(1.);
        wheel_wire.extend([f64::from(seat), 0., 0., 0., 1., 1., 1.]);
    } else {
        wheel_wire.push(0.);
    }

    let reflection = options
        .legacy_reflection
        .map(|environment| {
            let mut draws = Vec::new();
            for (&object, &node) in &builder.objects {
                if CharacterNode::read(kart, object)?.class() == Some("ReToonRigid") {
                    draws.push(json!({
                        "object": object,
                        "enabled": true,
                        "reflection": !main_wheels.contains(&object),
                        "matrixNode": node,
                        "bodyVisibilityNode": -1,
                    }));
                }
            }
            Ok::<_, String>(json!({
                "p872": true, "root": kart_root, "environment": environment,
                "clock": 0, "atlasLease": 0, "sourceIndex": 0, "offset": [0, 0], "draws": draws,
            }))
        })
        .transpose()?;
    let coating = options
        .coating
        .as_ref()
        .map(|coating| kart_coating(kart, &builder.objects, root_id, coating))
        .transpose()?;
    // Optional named rigid attachments share the kart's outline.
    let attachments: Vec<_> = (1..=8)
        .filter_map(|i| find_named_attachment(&format!("hart{i:02}")))
        .map(|id| builder.objects[&id])
        .collect();
    let kart_bindings = std::mem::take(&mut builder.bindings);
    builder.objects.clear();
    builder.face_nodes.clear();
    builder.graph = character;
    let character_root = object_id(&character.root["root"])?;
    if !options.character_scale.is_finite() || options.character_scale <= 0. {
        return Err("Invalid authored character scale".into());
    }
    let mut character_local = identity;
    character_local[0] = options.character_scale;
    character_local[5] = options.character_scale;
    character_local[10] = options.character_scale;
    let character_mount = builder.node(
        seat as i32,
        !options.hide_character && linked.as_ref().is_none_or(|linked| !linked.always),
        true,
        character_local,
    )?;
    builder.authored(character_root, character_mount, false, 0)?;
    let driver = builder.objects[&character_root];

    let mut config = json!({
        "toonTexture": toon,
        "wheels": wheel_wire,
        "kartAttachments": attachments,
        "models": [
            {
                "asset": 0,
                "kind": "kart",
                "bodyTexture": body,
                "normalUvScale": options.normal_uv_scale,
                "faceNodes": [],
                "faces": [],
                "nodes": kart_bindings,
                "outlineRoot": kart_root,
                "coating": coating.or(reflection)
            },
            driving_character(&builder, 1, driver, suit, face, options, clip_count, motions),
        ]
    });
    if let Some(linked) = linked {
        let linked_mount = builder.node(seat as i32, linked.always, true, character_local)?;
        let linked_root = object_id(&linked.graph.root["root"])?;
        builder.graph = linked.graph;
        builder.objects.clear();
        builder.bindings.clear();
        builder.face_nodes.clear();
        builder.authored(linked_root, linked_mount, false, 0)?;
        let linked_driver = builder.objects[&linked_root];
        let mut linked_options = options.clone();
        linked_options.face_textures = linked.face_textures.to_vec();
        let asset = 2 + clip_count;
        let mut linked_model = driving_character(
            &builder,
            asset,
            linked_driver,
            linked.body_texture,
            linked.face_texture,
            &linked_options,
            linked.clip_count,
            linked.motions,
        );
        linked_model["transition"]["control"] = json!({
            "kind": "linked",
            "alwaysLinked": linked.always,
        });
        config["models"]
            .as_array_mut()
            .expect("driver models")
            .push(linked_model);
        let mut normal = vec![character_mount];
        normal.extend(body_gate);
        config["linked"] = json!({
            "normalPrefixNodes": normal,
            "linkedMountNode": linked_mount,
            "linkedCharacterNode": linked_driver,
            "alwaysLinked": linked.always,
            "mode": if linked.always { 3 } else { 0 },
            "previousState": 0,
            "deadline": 0,
            "shadowEnabled": !linked.always,
            "speedRace": true,
            "resetMode": if linked.always { 3 } else { 0 },
        });
    }
    Ok((builder.skeleton, config, outer))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct LinkedCharacterTopology<'a> {
    pub graph: &'a AssetGraph,
    pub body_texture: u32,
    pub face_texture: u32,
    pub face_textures: &'a [[u32; 2]],
    pub clip_count: usize,
    pub motions: &'a [[i32; 5]],
    pub always: bool,
}

#[cfg(not(target_arch = "wasm32"))]
fn driving_character(
    builder: &Builder<'_>,
    asset: usize,
    outline: u32,
    suit: u32,
    face: u32,
    options: &crate::DriverActorOptions,
    clip_count: usize,
    motions: &[[i32; 5]],
) -> Value {
    let clip_indices: Vec<usize> = (0..clip_count).map(|i| i + asset + 1).collect();
    let motion_rows: Vec<Value> = if motions.is_empty() {
        vec![json!([0, 0, 0, -1, -1])]
    } else {
        motions
            .iter()
            .map(|row| json!([row[0], row[1], row[2], row[3], row[4]]))
            .collect()
    };
    let control = if options.character_animation_type == 1 {
        json!({"kind":"alternate"})
    } else if motions.len() > 1 {
        json!({"kind": "driving"})
    } else {
        json!({"kind": "single", "state": 0})
    };
    let mut faces = vec![[0, face]];
    faces.extend_from_slice(&options.face_textures);
    let initial_state = motions.first().map_or(0, |row| row[0]);

    let mut model = json!({
        "asset": asset, "kind": "character", "bodyTexture": suit, "faces": faces,
        "faceNodes": builder.face_nodes, "nodes": builder.bindings, "outlineRoot": outline,
        "transition": {
            "clips": clip_indices, "source": 0, "initialState": initial_state,
            "motions": motion_rows, "control": control, "reverse": options.reverse,
        }
    });
    if let Some(idle) = options.award_motions.first() {
        model["transition"]["award"] = json!({
            "clips": clip_indices, "source": 0, "initialState": idle[0], "motions": options.award_motions,
        });
    }
    model
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn hud_rider_topology(
    character: &AssetGraph,
    [toon, suit, face]: [u32; 3],
    options: &crate::DriverActorOptions,
    clip_count: usize,
    motions: &[[i32; 5]],
) -> R<(Vec<f64>, Value)> {
    let mut builder = Builder {
        graph: character,
        skeleton: vec![0.],
        objects: BTreeMap::new(),
        bindings: vec![],
        face_nodes: vec![],
    };
    let identity = actor_math::wide(actor_math::ID);
    let placement = builder.node(-1, true, false, identity)?;
    let outer = builder.node(
        placement as i32,
        true,
        true,
        [
            1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
        ],
    )?;
    let culling = builder.node(outer as i32, true, false, identity)?;
    let root = object_id(&character.root["root"])?;
    builder.authored(root, culling, false, 0)?;
    let model = if CharacterNode::read(character, root)?.class() == Some("ReKart") {
        json!({"asset":0,"kind":"kart","bodyTexture":suit,"normalUvScale":options.normal_uv_scale,
               "faceNodes":[],"faces":[],"nodes":builder.bindings,"outlineRoot":builder.objects[&root]})
    } else {
        driving_character(
            &builder, 0, culling, suit, face, options, clip_count, motions,
        )
    };
    Ok((
        builder.skeleton,
        json!({"toonTexture": toon, "models": [model]}),
    ))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct DecorationMount<'a> {
    pub node: u32,
    pub decoration: &'a crate::DriverDecoration,
    pub balloon: Option<[u32; 3]>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn pet_rider_model(config: &Value) -> usize {
    // Driver topology emits kart, normal rider, then optional linked rider.
    // Only a permanent replacement hides the normal rider from the start.
    if config["linked"]["alwaysLinked"] == true {
        2
    } else {
        1
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn driver_decoration_mounts<'a>(
    skeleton: &mut Vec<f64>,
    config: &mut Value,
    kart: &AssetGraph,
    character: &AssetGraph,
    hide_rider: bool,
    decorations: &'a [crate::DriverDecoration],
) -> R<Vec<DecorationMount<'a>>> {
    use crate::DriverDecorationSlot::*;
    let mut mounts = Vec::new();
    for decoration in decorations {
        if hide_rider && !matches!(decoration.slot, Balloon | OpeningParticle) {
            return Err(format!("{:?} requires a visible rider", decoration.slot));
        }
        let model = |index: usize, id| -> R<u32> {
            config["models"][index]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|row| row[0] == id)
                .and_then(|row| row[1].as_u64())
                .map(|node| node as u32)
                .ok_or_else(|| {
                    format!(
                        "{:?} attachment is incompatible with the model",
                        decoration.slot
                    )
                })
        };
        let character_root = character.root_id().ok_or("rider model has no root")?;
        let kart_root = kart.root_id().ok_or("kart model has no root")?;
        let mut builder = Builder {
            graph: kart,
            skeleton: std::mem::take(skeleton),
            objects: BTreeMap::new(),
            bindings: Vec::new(),
            face_nodes: Vec::new(),
        };
        let mut balloon = None;
        let identity = actor_math::wide(actor_math::ID);
        let node = match decoration.slot {
            FlyingPetLaunch | FlyingPetAlive => {
                let mut local = identity;
                local[12..15].copy_from_slice(&crate::actor_model::FLYING_PET_START);
                let driver = config["models"][pet_rider_model(config)]["outlineRoot"]
                    .as_u64()
                    .ok_or("Missing flying pet effect driver")?;
                builder.node(driver as i32, true, true, local)?
            }
            OpeningParticle => {
                let parent = model(0, kart_root)?;
                for x in [-0.85, 0.85] {
                    let mut local = identity;
                    local[12..15].copy_from_slice(&[x, 1.25, 1.1]);
                    mounts.push(DecorationMount {
                        node: builder.node(parent as i32, true, true, local)?,
                        decoration,
                        balloon: None,
                    });
                }
                *skeleton = builder.skeleton;
                continue;
            }
            Aura => {
                let parent = model(1, character_root)?;
                let kart = model(0, kart_root)?;
                let mount = builder.node(parent as i32, true, true, identity)?;
                config["auraPositions"] = json!([[mount, parent, kart]]);
                mount
            }
            Balloon => {
                let parent = model(0, kart_root)?;
                let root = CharacterNode::read(kart, kart_root)?.children()?;
                let rear = |index| {
                    CharacterNode::read(
                        kart,
                        root.id(index, "balloon requires rear-wheel mounts")?,
                    )?
                    .local_matrix()
                };
                let (left, right) = (rear(4)?, rear(5)?);
                let mut local = actor_math::wide(actor_math::ID);
                for axis in 12..15 {
                    local[axis] = ((left[axis] as f32 + right[axis] as f32) * 0.5) as f64;
                }
                let anchor = builder.node(parent as i32, true, true, local)?;
                let swing = builder.node(anchor as i32, true, true, identity)?;
                let model = builder.node(swing as i32, true, true, identity)?;
                balloon = Some([anchor, swing, model]);
                model
            }
            slot => {
                let [branch, leaf] = match slot {
                    Goggle => [3, 0],
                    HeadBand => [3, 3],
                    HeadPhone => [3, 4],
                    HandGearL => [4, 0],
                    Balloon | Aura | OpeningParticle | FlyingPetLaunch | FlyingPetAlive => {
                        unreachable!()
                    }
                };
                let branch = CharacterNode::read(character, character_root)?
                    .children()?
                    .id(branch, "rider decoration branch is missing")?;
                let node = CharacterNode::read(character, branch)?
                    .children()?
                    .id(leaf, "rider decoration socket is missing")?;
                model(1, node)?
            }
        };
        *skeleton = builder.skeleton;
        mounts.push(DecorationMount {
            node,
            decoration,
            balloon,
        });
    }
    Ok(mounts)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn append_driver_pets(
    skeleton: &mut Vec<f64>,
    config: &mut Value,
    character: &AssetGraph,
    pets: &crate::DriverPets<'_>,
    handles: &mut Vec<u32>,
) -> R<()> {
    let rider_model = pet_rider_model(config);
    let driver = config["models"][rider_model]["outlineRoot"]
        .as_u64()
        .ok_or("Missing driver node")? as u32;
    let seat = skeleton[1 + driver as usize * 19] as u32;
    let root = object_id(&character.root["root"])?;
    let head = CharacterNode::read(character, root)?
        .children()?
        .id(3, "Pet head branch unavailable")?;
    let socket = CharacterNode::read(character, head)?
        .children()?
        .id(5, "Pet head socket unavailable")?;
    let socket = config["models"][rider_model]["nodes"]
        .as_array()
        .and_then(|nodes| {
            nodes
                .iter()
                .find(|node| node[0] == socket)
                .and_then(|node| node[1].as_u64())
        })
        .ok_or("Pet head socket not mapped")? as u32;
    let mut ground = append_pet_model(skeleton, driver, &pets.ground, handles)?;
    ground["racePet"] = json!({
        "headAnimation": pets.head.animation, "character": driver, "socket": socket, "mount": seat
    });
    let head = append_pet_model(skeleton, socket, &pets.head, handles)?;
    config["models"]
        .as_array_mut()
        .ok_or("Missing driver models")?
        .extend([ground, head]);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn append_pet_model(
    skeleton: &mut Vec<f64>,
    parent: u32,
    part: &crate::DriverPetModel<'_>,
    handles: &mut Vec<u32>,
) -> R<Value> {
    let identity = actor_math::wide(actor_math::ID);
    let graph = &part.model.graph;
    let mut builder = Builder {
        graph,
        skeleton: std::mem::take(skeleton),
        objects: BTreeMap::new(),
        bindings: vec![],
        face_nodes: vec![],
    };
    let root = object_id(&graph.root["root"])?;
    let source = CharacterNode::read(graph, root)?;
    if source.class() != Some("RePet2") {
        return Err("Driver Pet root must be RePet2".into());
    }
    let model_root = builder.node(
        parent as i32,
        source.enabled()?,
        true,
        source.local_matrix()?,
    )?;
    builder.bindings.push(json!([root, model_root, -1, -1]));
    let children = source.children()?;
    let skin = children.id(0, "Driver Pet has no primary skin")?;
    if CharacterNode::read(graph, skin)?.class() != Some("ReToonSkinned") {
        return Err("Driver Pet primary skin class".into());
    }
    builder.authored(skin, model_root, false, 0)?;
    let start = 1 + builder.objects[&skin] as usize * 19 + 3;
    builder.skeleton[start..start + 16].copy_from_slice(&identity);
    for i in 1..=2 {
        let holder = children.id(i, "Driver Pet has no rigid holder")?;
        let child = CharacterNode::read(graph, holder)?.children()?;
        if i == 2 && child.len() == 0 {
            continue;
        }
        let leaf = child.id(0, "Driver Pet has no rigid attachment")?;
        if CharacterNode::read(graph, leaf)?.class() != Some("ReToonRigid") {
            return Err("Driver Pet rigid attachment class".into());
        }
        let binding = builder.bindings.len();
        builder.authored(leaf, model_root, i == 1, 0)?;
        if i == 2 {
            builder.bindings[binding][3] = (-1).into();
        }
    }
    if children.len() > 3 {
        let head = children.id(3, "Driver Pet has no head branch")?;
        builder.authored(head, model_root, false, 0)?;
    }
    let row = json!({
        "asset": handles.len(), "kind": "pet", "petAnimation": part.animation,
        "bodyTexture": part.body_texture, "faces": part.faces,
        "faceNodes": builder.face_nodes, "nodes": builder.bindings,
        "outlineRoot": model_root,
    });
    *skeleton = builder.skeleton;
    handles.push(part.model.handle());
    Ok(row)
}

impl NativeCharacterTopology {
    fn node(&self, runtime: u32, view: u32, actor: u32, object: u16) -> R<NativeNodeRef> {
        let node = *self
            .objects
            .get(&object)
            .ok_or("Native character object is not a resident node")?;
        Ok(NativeNodeRef {
            schema: 1,
            runtime,
            view,
            actor,
            object,
            node,
        })
    }

    pub(crate) fn admission(
        &self,
        runtime: u32,
        view: u32,
        actor: u32,
    ) -> NativeCharacterAdmission {
        NativeCharacterAdmission {
            schema: 1,
            runtime,
            view,
            actor,
            node_count: self.node_count,
            root: self
                .node(runtime, view, actor, self.root)
                .expect("Compiled native character root"),
        }
    }

    fn socket(&self, runtime: u32, view: u32, actor: u32, path: &[u32]) -> R<NativeNodeRef> {
        if path.len() > MAX_DEPTH {
            return Err("Native character socket depth".into());
        }
        let mut id = self.root;
        for index in path {
            let children = CharacterNode::read(&self.graph, id)?.children()?;
            id = children.id(*index as usize, "Native character socket missing")?;
        }
        self.node(runtime, view, actor, id)
    }

    fn validate(&self, runtime: u32, view: u32, actor: u32, node: &NativeNodeRef) -> R<u32> {
        if node.schema != 1 || node.runtime != runtime || node.view != view || node.actor != actor {
            return Err("Native character node scope mismatch".into());
        }
        if self.objects.get(&node.object) != Some(&node.node) || node.node >= self.node_count {
            return Err("Native character object/node identity mismatch".into());
        }
        Ok(node.node)
    }
}

/// Reuse Bevy's checked, process-unique WorldId; no second handle registry or
/// mutable owner is introduced. Device recovery retains this Main World.
pub(crate) fn runtime_id(world: &World) -> R<u32> {
    u32::try_from(world.id().sparse_set_index())
        .map_err(|_| "Native character runtime identity exhausted".into())
}

pub(crate) fn character_view(world: &World, view: u32) -> R<crate::world_scene::ModelRef<'_>> {
    if world
        .get_resource::<crate::views::Handles>()
        .is_none_or(|handles| !handles.views.contains_key(&view))
        || world.get_resource::<crate::views::Handles>().is_none()
    {
        return Err("Stale native character view".into());
    }
    let model = crate::world_scene::get_model(world, view).ok_or("Stale native character map")?;
    if world
        .get_resource::<crate::simulation::Owner>()
        .is_none_or(|owner| !owner.active || owner.generation != model.session)
    {
        return Err("Stale native character session".into());
    }
    Ok(model)
}

fn resident(world: &World, view: u32, actor: u32) -> R<&NativeCharacterTopology> {
    let model = character_view(world, view)?;
    let entity = *model
        .instance
        .actors
        .get(actor as usize)
        .ok_or("Stale native character actor")?;
    let topology = world
        .get::<NativeCharacterTopology>(entity)
        .ok_or("Actor is not a native character")?;
    if world
        .get::<crate::actor_model::Actor>(entity)
        .is_none_or(|actor| actor.matrices.len() != topology.node_count as usize)
    {
        return Err("Stale native character topology".into());
    }
    Ok(topology)
}

#[cfg(test)]
pub(crate) fn character_socket(
    world: &World,
    view: u32,
    actor: u32,
    path: &[u32],
) -> R<NativeNodeRef> {
    resident(world, view, actor)?.socket(runtime_id(world)?, view, actor, path)
}

/// The caller's target scope is explicit so a valid node from a different actor
/// cannot accidentally attach merely because both actors use the same index.
pub(crate) fn validate_character_node(
    world: &World,
    view: u32,
    actor: u32,
    node: &NativeNodeRef,
) -> R<u32> {
    resident(world, view, actor)?.validate(runtime_id(world)?, view, actor, node)
}

/// Reserved query prefix cannot collide with a valid actor node index (<=4095).
/// Ordinary map_actor_nodes calls retain their pose-snapshot contract.
pub(crate) const QUERY: u32 = u32::MAX;
pub(crate) const ATTACH: u32 = u32::MAX - 1;
pub(crate) fn query(world: &World, view: u32, actor: u32, request: &[u32]) -> R<Vec<f64>> {
    if request.len() < 3 || request[0] != QUERY || request[1] != 1 {
        return Err("Native character query schema".into());
    }
    let topology = resident(world, view, actor)?;
    let runtime = runtime_id(world)?;
    match request[2] {
        0 if request.len() == 3 => {
            let root = topology.node(runtime, view, actor, topology.root)?;
            let mut result = vec![
                1.,
                runtime as f64,
                view as f64,
                actor as f64,
                topology.node_count as f64,
                topology.objects.len() as f64,
                root.object as f64,
                root.node as f64,
            ];
            for (object, node) in &topology.objects {
                result.extend([*object as f64, *node as f64]);
            }
            Ok(result)
        }
        1 => {
            let node = topology.socket(runtime, view, actor, &request[3..])?;
            Ok(vec![
                node.schema as f64,
                node.runtime as f64,
                node.view as f64,
                node.actor as f64,
                node.object as f64,
                node.node as f64,
            ])
        }
        2 if request.len() == 9 => {
            let node = node_from_wire(&request[3..])?;
            Ok(vec![topology.validate(runtime, view, actor, &node)? as f64])
        }
        _ => Err("Native character query operation/length".into()),
    }
}

fn node_from_wire(values: &[u32]) -> R<NativeNodeRef> {
    if values.len() != 6 {
        return Err("Native character node length".into());
    }
    Ok(NativeNodeRef {
        schema: values[0],
        runtime: values[1],
        view: values[2],
        actor: values[3],
        object: u16::try_from(values[4]).map_err(|_| "Native character Object47 range")?,
        node: values[5],
    })
}

/// Exact, versioned headBand transaction on the existing map_attachments ABI.
/// A complete group is validated before the existing owner publishes bindings.
pub(crate) fn attach_wire(
    world: &mut World,
    view: u32,
    values: &[u32],
) -> Result<(), crate::RuntimeError> {
    if values.len() != 14 || values[0] != ATTACH || values[1] != 1 {
        return Err(crate::world_scene::error(
            "Native character attachment schema/length",
        ));
    }
    let node = node_from_wire(&values[3..9]).map_err(|error| crate::world_scene::error(&error))?;
    let sources = [values[10], values[11], values[12], values[13]];
    attach_head_band(world, view, values[2], &node, sources, values[9]).map_err(|error| match error
    {
        NativeAttachmentError::Scope(message) => crate::world_scene::error(&message),
        NativeAttachmentError::Binding(error) => error,
    })
}

#[derive(Debug)]
pub(crate) enum NativeAttachmentError {
    Scope(String),
    Binding(crate::RuntimeError),
}

/// Shared native topology/production adapter wiring; no new host export.
/// Four authored sources borrow the existing ProcessFX owner and Actor socket.
/// The existing attachment transaction owns source validation and publication.
pub(crate) fn attach_head_band(
    world: &mut World,
    view: u32,
    actor: u32,
    node: &NativeNodeRef,
    sources: [u32; 4],
    owner: u32,
) -> Result<(), NativeAttachmentError> {
    let index =
        validate_character_node(world, view, actor, node).map_err(NativeAttachmentError::Scope)?;
    crate::process_fx::headband_owner_checked(world, owner)
        .map_err(|error| NativeAttachmentError::Scope(error.into()))?;
    let model =
        crate::world_scene::get_model(world, view).expect("Validated native character view");
    let mut owners = Vec::with_capacity(4);
    for source in sources {
        let source = model
            .instance
            .sources
            .get(source as usize)
            .ok_or_else(|| NativeAttachmentError::Scope("Head band source missing".into()))?;
        let nodes = u32::try_from(source.parents.len())
            .map_err(|_| NativeAttachmentError::Scope("Head band source node budget".into()))?;
        owners.push([model.session, source.scene, nodes]);
    }
    crate::process_fx::validate_headband_bindings(world, owner, &owners)
        .map_err(|error| NativeAttachmentError::Scope(error.into()))?;
    let mut bindings = Vec::with_capacity(25);
    bindings.push(u32::MAX);
    for (slot, source) in sources.into_iter().enumerate() {
        bindings.extend([source, actor, index, owner, slot as u32, 1]);
    }
    crate::world_scene::attached_owner::socket_attachments(world, view, &bindings)
        .map_err(NativeAttachmentError::Binding)
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod driver_topology_tests {
    use super::*;

    fn node(
        class_name: &str,
        name: &str,
        translation: [f64; 3],
        scale: [f64; 3],
        children: Vec<u16>,
    ) -> Value {
        json!({
            "className": class_name,
            "name": name,
            "nodeEnabled": 1,
            "serializedBoundsOverride": 0,
            "cullingTraversalMode": 0,
            "transform": {
                "basis": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                "translation": translation,
                "scale": scale
            },
            "children": children.into_iter().map(|id| json!({"$object": id})).collect::<Vec<_>>()
        })
    }

    fn minimal_character() -> AssetGraph {
        AssetGraph {
            root: json!({"root": {"$object": 1}}),
            objects: BTreeMap::from([(
                1,
                node(
                    "Relement",
                    "character",
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![],
                ),
            )])
            .into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        }
    }

    fn minimal_kart(steer_mount_class: &str, handle_class: &str) -> AssetGraph {
        // Root (1) children:
        //   0: body (2)
        //   1: steer_mount (3) -> child 0: handle (10)
        //   2..5: wheel mounts (4..7) -> child 0: wheels (11..14)
        //   6: seat (8)
        //   7: extsteer0 mount (9) -> child 0: extsteer_mesh (15)
        let objects = BTreeMap::from([
            (
                1,
                node(
                    "ReKart",
                    "kart",
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![2, 3, 4, 5, 6, 7, 8, 9, 16, 17],
                ),
            ),
            (
                2,
                node(
                    "ReToonRigid",
                    "body",
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![],
                ),
            ),
            (
                3,
                node(
                    steer_mount_class,
                    "handle_mount",
                    [10.0, 20.0, 30.0],
                    [2.0, 2.0, 2.0],
                    vec![10],
                ),
            ),
            (
                10,
                node(
                    handle_class,
                    "handle_mesh",
                    [0.25, -0.5, 0.75],
                    [1.25, 1.5, 1.75],
                    vec![],
                ),
            ),
            (
                4,
                node(
                    "Relement",
                    "wheel0_mount",
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![11],
                ),
            ),
            (
                11,
                node(
                    "ReToonRigid",
                    "wheel0",
                    [1.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![],
                ),
            ),
            (
                5,
                node(
                    "Relement",
                    "wheel1_mount",
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![12],
                ),
            ),
            (
                12,
                node(
                    "ReToonRigid",
                    "wheel1",
                    [-1.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![],
                ),
            ),
            (
                6,
                node(
                    "Relement",
                    "wheel2_mount",
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![13],
                ),
            ),
            (
                13,
                node(
                    "ReToonRigid",
                    "wheel2",
                    [1.0, -2.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![],
                ),
            ),
            (
                7,
                node(
                    "Relement",
                    "wheel3_mount",
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![14],
                ),
            ),
            (
                14,
                node(
                    "ReToonRigid",
                    "wheel3",
                    [-1.0, -2.0, 0.0],
                    [1.0, 1.0, 1.0],
                    vec![],
                ),
            ),
            (
                8,
                node(
                    "Relement",
                    "rider_seat",
                    [0.0, 0.0, 0.5],
                    [1.0, 1.0, 1.0],
                    vec![],
                ),
            ),
            (
                9,
                node(
                    "Relement",
                    "extsteer0",
                    [5.0, 6.0, 7.0],
                    [3.0, 3.0, 3.0],
                    vec![15],
                ),
            ),
            (
                15,
                node(
                    "ReToonRigid",
                    "extsteer0_mesh",
                    [0.1, 0.2, 0.3],
                    [0.5, 0.6, 0.7],
                    vec![],
                ),
            ),
            (16, node("Relement", "balloon", [0.; 3], [1.; 3], vec![])),
            (17, node("Relement", "after", [0.; 3], [1.; 3], vec![])),
        ]);
        AssetGraph {
            root: json!({"root": {"$object": 1}}),
            objects: objects.into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        }
    }

    #[test]
    fn steering_handle_binds_child_zero_not_parent_mount() {
        let kart = minimal_kart("Relement", "ReToonRigid");
        let character = minimal_character();
        let options = crate::DriverActorOptions::default();
        let (_skeleton, config, _) =
            driver_topology(&kart, &character, [1, 2, 3, 4], &options, 1, &[], None).unwrap();
        let wheels = config["wheels"].as_array().unwrap();
        let kart_nodes = config["models"][0]["nodes"].as_array().unwrap();
        let node_for_object = |obj: u64| -> f64 {
            kart_nodes
                .iter()
                .find(|row| row[0].as_u64() == Some(obj))
                .and_then(|row| row[1].as_f64())
                .unwrap()
        };
        let steer_mount_node = node_for_object(3);
        let handle_node = node_for_object(10);
        let extsteer_mount_node = node_for_object(9);
        let extsteer_child_node = node_for_object(15);
        assert_ne!(handle_node, steer_mount_node);
        // Layout: [4 header words][7 steering handle words][4 * 7 wheel words]...
        assert_eq!(wheels[4].as_f64(), Some(handle_node));
        assert_eq!(wheels[5].as_f64(), Some(0.25));
        assert_eq!(wheels[6].as_f64(), Some(-0.5));
        assert_eq!(wheels[7].as_f64(), Some(0.75));
        assert_eq!(wheels[8].as_f64(), Some(1.25));
        assert_eq!(wheels[9].as_f64(), Some(1.5));
        assert_eq!(wheels[10].as_f64(), Some(1.75));
        // ext_wheels[0..2] absent => 2 zeros at indices 39, 40;
        // ext_steers[0] ("extsteer0") present => 1.0 at index 41, followed by child 0 (15) transform.
        assert_eq!(wheels[39].as_f64(), Some(0.0));
        assert_eq!(wheels[40].as_f64(), Some(0.0));
        assert_eq!(wheels[41].as_f64(), Some(1.0));
        assert_eq!(wheels[42].as_f64(), Some(extsteer_child_node));
        assert_ne!(wheels[42].as_f64(), Some(extsteer_mount_node));
        assert_eq!(wheels[43].as_f64(), Some(0.1));
        assert_eq!(wheels[44].as_f64(), Some(0.2));
        assert_eq!(wheels[45].as_f64(), Some(0.3));
    }

    #[test]
    fn flying_pet_effects_inherit_rider_seat_and_scale() {
        use crate::DriverDecorationSlot::{FlyingPetAlive, FlyingPetLaunch};
        let kart = minimal_kart("Relement", "ReToonRigid");
        let character = minimal_character();
        let options = crate::DriverActorOptions {
            character_scale: 1.5,
            ..Default::default()
        };
        let (mut skeleton, mut config, _) =
            driver_topology(&kart, &character, [1, 2, 3, 4], &options, 1, &[], None).unwrap();
        let decorations = [FlyingPetLaunch, FlyingPetAlive].map(|slot| crate::DriverDecoration {
            slot,
            scenes: vec![],
            wire_color: 0,
            balloon_motion: None,
        });
        let mounts = driver_decoration_mounts(
            &mut skeleton,
            &mut config,
            &kart,
            &character,
            false,
            &decorations,
        )
        .unwrap();
        assert_eq!(mounts.len(), 2);
        let parent = |node: usize| skeleton[1 + node * 19] as usize;
        let local = |node: usize, index| skeleton[4 + node * 19 + index];
        for mount in mounts {
            let node = mount.node as usize;
            let driver = parent(node);
            assert_eq!(driver as u64, config["models"][1]["outlineRoot"]);
            let scale = parent(driver);
            let seat = parent(scale);
            assert_eq!(local(seat, 14) + local(scale, 10) * local(node, 14), 1.25);
            assert_eq!(local(node, 13), -0.75);
        }
    }

    #[test]
    fn conditional_link_switches_body_and_rider_together_without_hiding_the_seat() {
        let kart = minimal_kart("Relement", "ReToonRigid");
        let character = minimal_character();
        let (mut skeleton, mut config, _) = driver_topology(
            &kart,
            &character,
            [1, 2, 3, 4],
            &Default::default(),
            1,
            &[],
            Some(LinkedCharacterTopology {
                graph: &character,
                body_texture: 5,
                face_texture: 6,
                face_textures: &[],
                clip_count: 1,
                motions: &[],
                always: false,
            }),
        )
        .unwrap();
        // Equipped balloons are added after the authored kart has been built.
        let decorations = [crate::DriverDecoration {
            slot: crate::DriverDecorationSlot::Balloon,
            scenes: vec![],
            wire_color: 0,
            balloon_motion: None,
        }];
        let mounts = driver_decoration_mounts(
            &mut skeleton,
            &mut config,
            &kart,
            &character,
            false,
            &decorations,
        )
        .unwrap();
        let [anchor, swing, balloon] = mounts[0].balloon.unwrap();
        let node = |id: u64| {
            config["models"][0]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row[0] == id)
                .unwrap()[1]
                .as_u64()
                .unwrap() as usize
        };
        let parent = |index: usize| skeleton[1 + 19 * index] as usize;
        assert_eq!(parent(anchor as usize), node(1));
        assert_eq!(parent(swing as usize), anchor as usize);
        assert_eq!(parent(balloon as usize), swing as usize);
        let gate = parent(node(2));
        for id in [3, 4, 5, 6, 7, 9] {
            assert_eq!(parent(node(id)), gate);
        }
        assert_eq!(parent(gate), node(1));
        for id in [8, 16, 17] {
            assert_eq!(parent(node(id)), node(1));
        }
        let mut link =
            crate::actor_model::linked::Linked::read(&config["linked"], skeleton[0] as usize)
                .unwrap();
        assert_eq!(
            link.normal,
            [
                parent(config["models"][1]["outlineRoot"].as_u64().unwrap() as usize),
                gate
            ]
        );
        assert_eq!(parent(link.mount), node(8));
        for start in [0, 1000] {
            link.frame(3, start);
            link.frame(3, start + 100);
            assert!(link.updates().is_none());
            link.frame(3, start + 101);
            let hide = link.updates().unwrap();
            assert!(hide.contains(&(gate, false)));
            assert!(hide.contains(&(link.character, true)));
            link.frame(0, start + 400);
            let show = link.updates().unwrap();
            assert!(show.contains(&(gate, true)));
            assert!(show.contains(&(link.character, false)));
        }
    }

    #[test]
    fn pet_effects_follow_the_initially_visible_rider() {
        use crate::DriverDecorationSlot::{FlyingPetAlive, FlyingPetLaunch};
        let kart = minimal_kart("Relement", "ReToonRigid");
        let character = minimal_character();
        let effects = [FlyingPetLaunch, FlyingPetAlive].map(|slot| crate::DriverDecoration {
            slot,
            scenes: vec![],
            wire_color: 0,
            balloon_motion: None,
        });
        for always in [false, true] {
            let (mut skeleton, mut config, _) = driver_topology(
                &kart,
                &character,
                [1, 2, 3, 4],
                &Default::default(),
                1,
                &[],
                Some(LinkedCharacterTopology {
                    graph: &character,
                    body_texture: 5,
                    face_texture: 6,
                    face_textures: &[],
                    clip_count: 1,
                    motions: &[],
                    always,
                }),
            )
            .unwrap();
            let linked = &config["linked"];
            let enabled = |node: &Value| skeleton[2 + 19 * node.as_u64().unwrap() as usize] != 0.;
            assert_eq!(enabled(&linked["normalPrefixNodes"][0]), !always);
            assert_eq!(enabled(&linked["linkedMountNode"]), always);
            let expected = if always {
                &linked["linkedCharacterNode"]
            } else {
                &config["models"][1]["outlineRoot"]
            }
            .as_u64()
            .unwrap();
            assert_eq!(
                config["models"][pet_rider_model(&config)]["outlineRoot"],
                expected
            );
            let mounts = driver_decoration_mounts(
                &mut skeleton,
                &mut config,
                &kart,
                &character,
                false,
                &effects,
            )
            .unwrap();
            assert_eq!(mounts.len(), 2);
            for mount in mounts {
                assert_eq!(skeleton[1 + 19 * mount.node as usize] as u64, expected);
            }
        }
    }

    #[test]
    fn steering_handle_rejects_wrong_mount_or_child_classes() {
        let character = minimal_character();
        let options = crate::DriverActorOptions::default();
        let bad_mount = minimal_kart("ReToonRigid", "ReToonRigid");
        let err = driver_topology(&bad_mount, &character, [1, 2, 3, 4], &options, 1, &[], None)
            .unwrap_err();
        assert!(err.contains("Relement"), "{err}");

        let bad_handle = minimal_kart("Relement", "Relement");
        let err = driver_topology(
            &bad_handle,
            &character,
            [1, 2, 3, 4],
            &options,
            1,
            &[],
            None,
        )
        .unwrap_err();
        assert!(err.contains("ReToonRigid"), "{err}");
    }

    #[test]
    fn driver_topology_consumes_vehicle_rider_presentation_and_linked_character() {
        let kart = minimal_kart("Relement", "ReToonRigid");
        let character = minimal_character();
        let options = crate::DriverActorOptions {
            character_scale: 0.75,
            reverse: true,
            hide_character: true,
            ..Default::default()
        };
        let (_skeleton, config, _) = driver_topology(
            &kart,
            &character,
            [1, 2, 3, 4],
            &options,
            1,
            &[],
            Some(LinkedCharacterTopology {
                graph: &character,
                body_texture: 5,
                face_texture: 6,
                face_textures: &[],
                clip_count: 1,
                motions: &[],
                always: true,
            }),
        )
        .unwrap();

        assert_eq!(config["models"][1]["transition"]["reverse"], true);
        assert_eq!(
            config["models"][2]["transition"]["control"]["kind"],
            "linked"
        );
        assert_eq!(
            config["models"][2]["transition"]["control"]["alwaysLinked"],
            true
        );
        assert_eq!(config["linked"]["alwaysLinked"], true);
        assert_eq!(config["linked"]["mode"], 3);
        assert_eq!(pet_rider_model(&config), 2);
        let normal_mount = config["linked"]["normalPrefixNodes"][0].as_u64().unwrap() as usize;
        let parent = 1 + normal_mount * 19;
        let skeleton = _skeleton;
        assert_eq!(skeleton[parent + 1], 0.0);
        assert_eq!(skeleton[parent + 3], 0.75);
        assert_eq!(skeleton[parent + 8], 0.75);
        assert_eq!(skeleton[parent + 13], 0.75);
    }
}

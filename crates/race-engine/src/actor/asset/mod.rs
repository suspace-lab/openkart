//! Compile verified raw model/animation arenas directly into resident M3 owners.
//! Host input describes application attachment topology and explicit appearance
//! overrides only; authored vertices, skin, properties and records stay in Rust.
mod clip_source;
mod mesh_wires;
mod model_scene;
pub(crate) mod pet_animation;
use crate::{
    actor_math::Reader,
    actor_model::Actor,
    asset_core_scene::resource_vec3,
    asset_resources::{asset_graph, resource_number, AssetGraph},
    world_scene::{self, AssetAccess, ModelParts, ModelRead},
};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::World;
use clip_source::pack_clip;
use mesh_wires::{authored_mesh, pack_outline_source, pack_skin_source};
use model_scene::{
    properties, property_state, CoatingOrigin, ModelLink, ModelNodeSource, Properties,
};
use pet_animation as pet_owner;
pub(crate) use pet_owner::{shared_pet, PetAnimation, SharedPet};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, OnceLock},
};
type R<T> = Result<T, String>;
use openkart_race_core::sequence::{arr, num, number_error};
fn index(v: &Value, max: usize) -> R<usize> {
    let n = num(v)?;
    if n < 0. || n.fract() != 0. || n >= max as f64 {
        Err("Raw actor index invalid".into())
    } else {
        Ok(n as usize)
    }
}
#[track_caller]
fn numbers(v: &Value) -> R<Vec<f64>> {
    let at = std::panic::Location::caller();
    arr(v)?
        .iter()
        .map(|value| {
            num(value).map_err(|error| format!("{error}; vector at {}:{}", at.file(), at.line()))
        })
        .collect()
}
fn field<'a>(g: &'a AssetGraph, n: &'a Value, key: &str) -> R<&'a Value> {
    Ok(g.resolve(&n[key])?)
}
struct Mesh {
    object: u16,
    body: usize,
    edge: i32,
    geometry: usize,
    material: usize,
    edge_geometry: Option<usize>,
    edge_material: Option<usize>,
    skin: bool,
    appearance: Value,
}
struct ModelSource {
    graph: Arc<AssetGraph>,
    config: Value,
    meshes: Vec<Mesh>,
}
fn material(
    model: &mut ModelParts<'_, impl AssetAccess>,
    state: &Properties,
    texture: f64,
    toon: bool,
    env: f64,
    appearance: &Value,
    coating: Option<(&Value, &Value, CoatingOrigin<'_>)>,
) -> R<usize> {
    let a = state.alpha;
    let mut v = [0.; 32];
    v[0] = texture;
    v[1] = if texture >= 0. { 1. } else { 0. };
    v[2] = 1.;
    v[4] = a.number("alphaTestEnable", |alpha| {
        f64::from(alpha.alpha_test_enable)
    })?;
    v[5] = a.number("alphaFunc", |alpha| f64::from(alpha.alpha_func))?;
    v[6] = a.number("alphaRef", |alpha| f64::from(alpha.alpha_ref))? / 255.;
    v[7..14].fill(1.);
    v[17] = 1.;
    v[18] = 1.;
    v[20] = a.number("blendEnable", |alpha| f64::from(alpha.blend_enable))?;
    // Three's authored alpha setter leaves constructor blend factors in place
    // when blending is disabled. Keep those inactive values for exact source
    // snapshots as well as the rendered opaque behavior.
    v[21] = if v[20] == 0. {
        5.
    } else {
        a.number("srcBlend", |alpha| f64::from(alpha.src_blend))?
    };
    v[22] = if v[20] == 0. {
        6.
    } else {
        a.number("dstBlend", |alpha| f64::from(alpha.dst_blend))?
    };
    v[23] = state.z.number("mode", |z| f64::from(z.mode))?;
    v[24] = state.z.number("enabled", |z| f64::from(z.enabled))?;
    v[25] = if toon { 2. } else { 0. };
    v[26] = if toon { 1. } else { 0. };
    v[27] = env;
    v[28] = if toon { 1. } else { 0. };
    if appearance["ghost"] == true {
        v[4] = 1.;
        v[5] = 5.;
        v[6] = 0.;
        v[20] = 1.;
        v[21] = 5.;
        v[22] = 6.;
        v[29] = 0.6796875;
    } else if !appearance.is_null() {
        for (name, i) in [
            ("alphaTestEnabled", 4),
            ("alphaFunction", 5),
            ("alphaReference", 6),
            ("currentAlpha", 7),
            ("textureAlpha", 8),
            ("side", 25),
        ] {
            v[i] = num(&appearance[name])?
        }
        v[20] = if appearance["transparent"] == true {
            1.
        } else {
            0.
        };
        v[21] = blend(num(&appearance["blendSrc"])?)?;
        v[22] = blend(num(&appearance["blendDst"])?)?;
        v[23] = depth(num(&appearance["depthFunc"])?)?;
        v[24] = if appearance["depthWrite"] == true {
            1.
        } else {
            0.
        };
        v[28] = num(&appearance["normalUvOffset"][0])?;
        v[29] = num(&appearance["normalUvOffset"][1])?
    }
    if let Some((coating, draw, origin)) = coating {
        if !toon {
            return Err("Coating requires a toon rigid draw".into());
        }
        let enabled = draw["enabled"] == true;
        let reflection = draw["reflection"] == true;
        v[26] = 7.;
        v[27] = if enabled {
            num(&coating["environment"])?
        } else {
            env
        };
        let mut values = v.to_vec();
        let mut tail = [0.; 16];
        tail[0] = if enabled && reflection { 0. } else { 1. };
        tail[1] = if enabled { 1. } else { 0. };
        // The origin is an authored vertex, never a JSON host-state round trip.
        let origin = origin.words()?;
        tail[2..5].copy_from_slice(&origin);
        if enabled {
            let offset = numbers(&coating["offset"])?;
            if offset.len() != 2 {
                return Err("Coating offset pair".into());
            }
            tail[5..7].copy_from_slice(&offset);
            tail[7] = num(&coating["clock"])?;
            tail[8] = num(&coating["atlasLease"])?;
            tail[12] = num(&coating["sourceIndex"])?;
        }
        tail[9] = model.instance.actors.len() as f64;
        tail[10] = num(&draw["matrixNode"])?;
        tail[11] = num(&draw["bodyVisibilityNode"])?;
        values.extend(tail);
        return Ok(world_scene::authored_coating_material(model, &values)? as usize);
    }
    Ok(world_scene::material(model, &v)? as usize)
}
fn blend(v: f64) -> R<f64> {
    if v.fract() == 0. && (200. ..=210.).contains(&v) {
        Ok(v - 199.)
    } else {
        Err("Raw actor blend factor".into())
    }
}
fn depth(v: f64) -> R<f64> {
    let values = [1., 8., 2., 4., 3., 7., 5., 6.];
    if v.fract() == 0. && v >= 0. && v < 8. {
        Ok(values[v as usize])
    } else {
        Err("Raw actor depth function".into())
    }
}
fn edge_material(model: &mut ModelParts<'_, impl AssetAccess>, env: f64) -> R<usize> {
    let mut v = [0.; 32];
    v[0] = -1.;
    v[2] = 1.;
    v[5] = 8.;
    v[7..14].fill(1.);
    v[17] = 1.;
    v[18] = 1.;
    v[20] = 1.;
    v[21] = 5.;
    v[22] = 6.;
    v[23] = 4.;
    v[25] = 2.;
    v[26] = 2.;
    v[27] = env;
    Ok(world_scene::material(model, &v)? as usize)
}
fn source_scalar(value: &Value) -> R<f64> {
    resource_number(value).ok_or("Raw actor source scalar invalid".into())
}
#[cfg(test)]
fn geometry(
    model: &mut ModelParts<'_, impl AssetAccess>,
    g: &AssetGraph,
    node: &Value,
) -> R<Option<(usize, bool)>> {
    geometry_from_source(model, g, ModelNodeSource::Edited(node))
}
fn geometry_from_source(
    model: &mut ModelParts<'_, impl AssetAccess>,
    g: &AssetGraph,
    node: ModelNodeSource<'_>,
) -> R<Option<(usize, bool)>> {
    let class = node.class().ok_or("Raw actor node class")?;
    use openkart_resources::AssetField;
    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    let scalar = |value: openkart_resources::ResourceFloat| f32::from_bits(value.0) as f64 as f32;
    let field_name = if class == "ReTriList" {
        "vertexData"
    } else {
        "geometry"
    };
    match (class, node.typed_geometry(g, field_name)) {
        ("ReToonRigid", Some(AssetField::Rigid(mesh))) => {
            if mesh.faces.is_empty() {
                return Ok(None);
            }
            for (position, normal, uv) in mesh.corners() {
                vertices.extend(position.map(scalar));
                vertices.extend([scalar(uv.u), scalar(uv.v), 1., 1., 1., 1.]);
                normals.extend(normal.map(scalar));
                indices.push(indices.len() as u32);
            }
        }
        ("ReToonSkinned", Some(AssetField::Skin(mesh))) => {
            if mesh.triangles.is_empty() {
                return Ok(None);
            }
            for wedge in &mesh.wedges {
                let vertex = &mesh.vertices[wedge.skin_vertex_index as usize];
                vertices.extend(vertex.position.map(scalar));
                vertices.extend([scalar(wedge.u), scalar(wedge.v), 1., 1., 1., 1.]);
                normals.extend(vertex.normal.map(scalar));
            }
            for triangle in &mesh.triangles {
                indices.extend(triangle.wedge_indices.map(u32::from));
            }
        }
        ("ReTriList", Some(AssetField::Vertex(mesh))) => {
            use crate::world_scene::asset::{vertex_color, vertex_float};
            let columns = &mesh.columns;
            if columns.indices.is_empty() {
                return Ok(None);
            }
            let positions = columns.positions.as_ref().ok_or("Raw scene array field")?;
            if columns.uv_sets == 0 {
                return Err("Raw kart triangle UV0 unavailable".into());
            }
            for (i, point) in positions.iter().enumerate() {
                vertices.extend(point.map(vertex_float));
                vertices.extend(
                    columns
                        .uv0(i)
                        .expect("validated actor UV0")
                        .map(vertex_float),
                );
                vertices.extend(vertex_color(
                    columns.colors.as_ref().map_or(u32::MAX, |colors| colors[i]),
                ));
                normals.extend([0.; 3]);
            }
            indices.extend(columns.indices.iter().copied().map(u32::from));
        }
        _ => {
            let (data, primitives) = match class {
                "ReToonRigid" => (node.geometry_projection(g, "geometry")?, "faces"),
                "ReToonSkinned" => (node.geometry_projection(g, "geometry")?, "triangles"),
                "ReTriList" => (node.geometry_projection(g, "vertexData")?, "indices"),
                _ => return Err("Unsupported raw actor mesh class".into()),
            };
            // Authored mesh nodes may be empty attachment/animation sockets. Preserve
            // their skeleton node, but create no drawable, material or GPU geometry.
            // Missing primitive arrays and nonempty malformed geometry still fail.
            if arr(&data[primitives])?.is_empty() {
                return Ok(None);
            }
            if class == "ReToonRigid" {
                let data = node.geometry_projection(g, "geometry")?;
                let positions = arr(&data["positions"])?;
                let ns = arr(&data["normals"])?;
                let uv = arr(&data["texcoords"])?;
                for face in arr(&data["faces"])? {
                    for k in 0..3 {
                        let p = &positions[index(&face["positionIndices"][k], positions.len())?];
                        let u = &uv[index(&face["texcoordIndices"][k], uv.len())?];
                        vertices.extend(resource_vec3(p)?.into_iter().map(|v| v as f32));
                        vertices.extend([
                            source_scalar(&u["u"])? as f32,
                            source_scalar(&u["v"])? as f32,
                            1.,
                            1.,
                            1.,
                            1.,
                        ]);
                        normals.extend(
                            resource_vec3(&ns[index(&u["normalIndex"], ns.len())?])?
                                .into_iter()
                                .map(|v| v as f32),
                        );
                        indices.push(indices.len() as u32)
                    }
                }
            } else if class == "ReToonSkinned" {
                let data = node.geometry_projection(g, "geometry")?;
                let source = arr(&data["vertices"])?;
                for wedge in arr(&data["wedges"])? {
                    let vertex = &source[index(&wedge["skinVertexIndex"], source.len())?];
                    vertices.extend(
                        resource_vec3(&vertex["position"])?
                            .into_iter()
                            .map(|v| v as f32),
                    );
                    vertices.extend([
                        source_scalar(&wedge["u"])? as f32,
                        source_scalar(&wedge["v"])? as f32,
                        1.,
                        1.,
                        1.,
                        1.,
                    ]);
                    normals.extend(
                        resource_vec3(&vertex["normal"])?
                            .into_iter()
                            .map(|v| v as f32),
                    );
                }
                for triangle in arr(&data["triangles"])? {
                    indices.extend(
                        arr(&triangle["wedgeIndices"])?
                            .iter()
                            .map(|v| index(v, vertices.len() / 9).map(|i| i as u32))
                            .collect::<R<Vec<_>>>()?,
                    );
                }
            } else if class == "ReTriList" {
                let data = node.geometry_projection(g, "vertexData")?;
                let positions = arr(&data["positions"])?;
                if num(&data["uvSetsPerVertex"])? == 0. {
                    return Err("Raw kart triangle UV0 unavailable".into());
                }
                for (i, p) in positions.iter().enumerate() {
                    vertices.extend(resource_vec3(p)?.into_iter().map(|v| v as f32));
                    let uv = &data["uvs"][i][0];
                    vertices.extend([source_scalar(&uv[0])? as f32, source_scalar(&uv[1])? as f32]);
                    let color = data["diffuseColors"][i].as_u64().unwrap_or(u32::MAX as u64) as u32;
                    vertices.extend([
                        ((color >> 16) & 255) as f32 / 255.,
                        ((color >> 8) & 255) as f32 / 255.,
                        (color & 255) as f32 / 255.,
                        ((color >> 24) & 255) as f32 / 255.,
                    ]);
                    normals.extend([0.; 3]);
                }
                indices.extend(
                    arr(&data["indices"])?
                        .iter()
                        .map(|v| index(v, positions.len()).map(|i| i as u32))
                        .collect::<R<Vec<_>>>()?,
                );
            } else {
                return Err("Unsupported raw actor mesh class".into());
            }
        }
    }
    let dimensions = (
        vertices.len(),
        indices.len(),
        model.instance.geometries.len(),
        model
            .instance
            .geometries
            .iter()
            .map(|g| (g.vertices.len() + g.indices.len()) * 4)
            .sum::<usize>(),
    );
    let id = world_scene::geometry_columns(
        model,
        world_scene::Geometry {
            unculled_indices: None,
            skin: None,
            normals: normals.into(),
            dynamic: false,
            vertex_capacity: vertices.len() / 9,
            index_capacity: indices.len(),
            vertices: vertices.into(),
            indices: indices.into(),
        },
    )
    .map_err(|error| {
        format!(
            "{error}; vertex_values={}, indices={}, resident_geometries={}, resident_bytes={}",
            dimensions.0, dimensions.1, dimensions.2, dimensions.3
        )
    })? as usize;
    Ok(Some((id, class == "ReToonSkinned")))
}
fn pack_transition(wire: &mut Vec<f64>, transition: &Value, assets: &[Arc<AssetGraph>]) -> R<()> {
    if let Some(handle) = transition["coldTransition"].as_u64() {
        if handle == 0 || handle > u32::MAX as u64 {
            return Err("Invalid cold character handle".into());
        }
        wire.extend([-1., handle as f64]);
        return Ok(());
    }
    let clips = arr(&transition["clips"])?;
    wire.push(clips.len() as f64);
    for clip in clips {
        pack_clip(wire, clip, assets)?
    }
    wire.extend([
        num(&transition["source"])?,
        num(&transition["initialState"])?,
    ]);
    let motions = arr(&transition["motions"])?;
    wire.push(motions.len() as f64);
    for motion in motions {
        let values = numbers(motion)?;
        if values.len() != 5 {
            return Err("Raw motion policy size".into());
        }
        wire.extend(values)
    }
    wire.extend([
        if transition["collectionClock"] == true {
            1.
        } else {
            0.
        },
        if transition["reverse"] == true {
            1.
        } else {
            0.
        },
    ]);
    Ok(())
}
fn pack_character(wire: &mut Vec<f64>, source: &ModelSource, assets: &[Arc<AssetGraph>]) -> R<()> {
    let graph = &source.graph;
    let config = &source.config;
    let transition = &config["transition"];
    if config["kind"] == "pet" {
        wire.extend([-2., num(&config["petAnimation"])?]);
    } else {
        pack_transition(wire, transition, assets)?;
    }
    let skins = source.meshes.iter().filter(|m| m.skin).collect::<Vec<_>>();
    if skins.is_empty() {
        return Err("Raw character lacks skin".into());
    }
    wire.push(skins.len() as f64);
    for mesh in &skins {
        if let Some(openkart_resources::AssetField::Skin(skin)) = authored_mesh(graph, mesh.object)
        {
            pack_skin_source(wire, mesh.geometry, skin, config["kind"] == "pet")?;
        } else {
            let node = graph
                .object(mesh.object)
                .ok_or("Raw skin Object47 missing")?;
            let data = field(graph, node, "geometry")?;
            mesh_wires::pack_projected_skin(wire, mesh.geometry, data, config["kind"] == "pet")?;
        }
    }
    let root = ModelNodeSource::from_reference(graph, &graph.root["root"])?;
    let children = root.children()?;
    let bindings = arr(&config["nodes"])?;
    let mut attachments = Vec::new();
    for i in 1..=if config["kind"] == "pet" { 3 } else { 5 } {
        if let Some(child) = children.get(i) {
            let child = if config["kind"] == "pet" && i <= 2 {
                let holder = child.resolve(graph)?;
                match holder.optional_child(0) {
                    Some(child) => child,
                    None => continue,
                }
            } else {
                child
            };
            let id = child.identity()?;
            if let Some(binding) = bindings.iter().find(|b| b[0].as_f64() == Some(id)) {
                attachments.push([
                    num(&binding[1])?,
                    if i <= 3 {
                        5.
                    } else if i == 4 {
                        9.
                    } else {
                        14.
                    },
                    if i <= 2 { 1. } else { 0. },
                ])
            }
        }
    }
    wire.push(attachments.len() as f64);
    for attachment in attachments {
        wire.extend(attachment)
    }
    let face_nodes = arr(&config["faceNodes"])?;
    let materials = source
        .meshes
        .iter()
        .filter(|m| {
            face_nodes
                .iter()
                .any(|n| n.as_u64() == Some(m.object as u64))
        })
        .map(|m| m.material)
        .collect::<BTreeSet<_>>();
    wire.push(materials.len() as f64);
    wire.extend(materials.into_iter().map(|id| id as f64));
    let faces = arr(&config["faces"])?;
    wire.push(faces.len() as f64);
    for face in faces {
        let values = numbers(face)?;
        if values.len() != 2 {
            return Err("Raw face binding size".into());
        }
        wire.extend(values)
    }
    Ok(())
}
fn collection_configuration(source: &ModelSource) -> R<Value> {
    let graph = &source.graph;
    let root_link = ModelLink::Edited(&graph.root["root"]);
    let root = root_link.resolve(graph)?;
    let children = root.children()?;
    let bindings = arr(&source.config["nodes"])?;
    let owner = |reference: ModelLink<'_>| -> R<Value> {
        let id = reference.identity()?;
        bindings
            .iter()
            .find(|binding| binding[0].as_f64() == Some(id))
            .map(|binding| binding[1].clone())
            .ok_or("Collection raw node binding missing".into())
    };
    let first = children.get(0).ok_or("Collection main skin missing")?;
    if first.resolve(graph)?.class() != Some("ReToonSkinned")
        || source.meshes.iter().filter(|mesh| mesh.skin).count() != 1
    {
        return Err("Collection requires child0 unique main skin".into());
    }
    let mut rigids = Vec::new();
    for index in [1, 2] {
        let holder = children
            .get(index)
            .ok_or("Collection rigid holder missing")?;
        let leaves = holder.resolve(graph)?.children()?;
        if let Some(leaf) = leaves.get(0) {
            if leaf.resolve(graph)?.class() != Some("ReToonRigid") {
                return Err("Collection rigid leaf class".into());
            }
            rigids.push(owner(leaf)?);
        } else if index == 1 {
            return Err("Collection first rigid leaf missing".into());
        }
    }
    let mut sockets = Vec::new();
    for (index, bone) in [(3, 5), (4, 9), (5, 14)] {
        sockets.push(json!([
            owner(children.get(index).ok_or("Collection socket missing")?)?,
            bone
        ]));
    }
    Ok(json!({"root":owner(root_link)?,"body":owner(first)?,"rigids":rigids,"sockets":sockets}))
}
// PARITY-LOCK(actor-outline-number-trig): generate the cold join table with
// original Number trig/f32 ordering. Native trig or a fixed audited table could
// avoid imports (NOT_MEASURED); require every table entry, all join pixels and
// initialization/CPU A/B before changing this compatibility implementation.
fn joins() -> &'static Vec<f64> {
    static JOINS: OnceLock<Vec<f64>> = OnceLock::new();
    JOINS.get_or_init(|| outline_joins(f32::from_bits(0x3fb33333) as f64, 4.))
}
pub(crate) fn enlarged_outline_joins() -> &'static Vec<[f64; 3]> {
    static JOINS: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
    JOINS.get_or_init(|| {
        outline_joins(15., 20.)
            .chunks_exact(3)
            .map(|j| [j[0], j[1], j[2]])
            .collect()
    })
}
pub(crate) fn alternate_outline_joins() -> &'static Vec<[f64; 3]> {
    static JOINS: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
    JOINS.get_or_init(|| {
        outline_joins(2., 2.5)
            .chunks_exact(3)
            .map(|j| [j[0], j[1], j[2]])
            .collect()
    })
}
fn outline_joins(width: f64, limit: f64) -> Vec<f64> {
    let f = crate::actor_math::f;
    let turn = f32::from_bits(0x40c90fda) as f64;
    let step = f32::from_bits(0x3d000000) as f64;
    let quarter = f32::from_bits(0x3fc90fd8) as f64;
    let mut out = Vec::new();
    for first in 0..32 {
        let a = f(f(first as f64 * turn) * step);
        for second in 0..32 {
            let b = f(f(((second + 16) & 31) as f64 * turn) * step);
            let mut delta = f(b - a);
            if !(a > b) {
                delta = f(delta - turn)
            }
            let half = f(delta * 0.5);
            let reciprocal = f(1. / f(crate::number_math::cos(f(quarter - half.abs()))));
            let angle = f(a + half);
            let x = f(-f(f(crate::number_math::cos(angle)) * reciprocal) * width);
            let y = f(-f(f(crate::number_math::sin(angle)) * reciprocal) * width);
            out.extend([
                x,
                y,
                if f(limit * limit) >= f(f(x * x) + f(y * y)) {
                    1.
                } else {
                    0.
                },
            ])
        }
    }
    out
}
fn pack_outline(
    wire: &mut Vec<f64>,
    source: &ModelSource,
    mesh: &Mesh,
    model: &impl ModelRead,
) -> R<()> {
    let model = model.read();
    if !pack_outline_source(wire, mesh, authored_mesh(&source.graph, mesh.object)) {
        let node = source
            .graph
            .object(mesh.object)
            .ok_or("Raw outline source")?;
        let data = field(&source.graph, node, "geometry")?;
        mesh_wires::pack_projected_outline(wire, mesh, data)?;
    }
    wire.extend(
        model.instance.geometries[mesh.geometry]
            .indices
            .iter()
            .map(|n| *n as f64),
    );
    wire.extend([
        0.,
        0.,
        0.,
        1.,
        0.,
        0.,
        0.,
        127. / 255.,
        if mesh.edge >= 0 { 1. } else { 0. },
    ]);
    wire.extend(joins());
    Ok(())
}
fn compile(
    model: &mut ModelParts<'_, impl AssetAccess>,
    assets: &[Arc<AssetGraph>],
    skeleton: &[f64],
    config: &Value,
    collector: &mut crate::actor_model::PoseCollector,
    animations: &mut dyn AnimationAccess,
) -> R<Actor> {
    let count = *skeleton.first().ok_or("Raw actor topology missing")?;
    if count.fract() != 0.
        || count < 1.
        || count > 4096.
        || skeleton.len() != 1 + count as usize * 19
    {
        return Err("Raw actor topology size".into());
    }
    let count = count as usize;
    let configs = arr(&config["models"])?;
    let env = num(&config["toonTexture"])?;
    if env < 0. || env.fract() != 0. || env >= model.assets.textures.len() as f64 {
        return Err("Raw actor toon texture".into());
    }
    let material_start = model.instance.materials.len();
    let mut sources = Vec::new();
    let mut mapped = BTreeSet::new();
    for config in configs {
        let graph = assets[index(&config["asset"], assets.len())?].clone();
        let mut state = BTreeMap::new();
        properties(
            &graph,
            &graph.root["root"],
            Properties::default(),
            &mut state,
            &mut BTreeSet::new(),
        )?;
        if config["kind"] == "pet" {
            let root = ModelNodeSource::from_reference(&graph, &graph.root["root"])?;
            if root.class() != Some("RePet2") {
                return Err("Raw Pet root class".into());
            }
            let parent = property_state(&graph, root, Properties::default())?;
            for index in [1, 2] {
                if let Some(holder) = root.optional_child(index) {
                    if let Some(leaf) = holder.resolve(&graph)?.optional_resolved_first(&graph)? {
                        let id = leaf.identity()? as u16;
                        state.insert(id, property_state(&graph, leaf.resolve(&graph)?, parent)?);
                    }
                }
            }
        }
        let mut meshes = Vec::new();
        for binding in arr(&config["nodes"])? {
            let id = num(&binding[0])?;
            if id < 0. || id.fract() != 0. || id > 65535. {
                return Err("Raw source id".into());
            }
            let id = id as u16;
            // Validate the authored owner even though residency uses body/edge bindings.
            index(&binding[1], count)?;
            let body = num(&binding[2])?;
            let edge = num(&binding[3])?;
            let node = ModelNodeSource::at(&graph, id, "Raw source node missing")?;
            if body < 0. {
                continue;
            }
            let body = index(&binding[2], count)?;
            if !mapped.insert(body) {
                return Err("Duplicate raw drawable binding".into());
            }
            if edge >= 0. && (!mapped.insert(index(&binding[3], count)?)) {
                return Err("Duplicate raw outline binding".into());
            }
            let Some((geometry, skin)) =
                geometry_from_source(model, &graph, node).map_err(|error| {
                    format!("Raw actor geometry object {id} {}: {error}", node.name())
                })?
            else {
                continue;
            };
            let appearance = config["appearances"]
                .as_array()
                .and_then(|a| a.iter().find(|a| a[0].as_u64() == Some(id as u64)))
                .map(|a| a[1].clone())
                .unwrap_or(Value::Null);
            let texture = if arr(&config["faceNodes"])?
                .iter()
                .any(|v| v.as_u64() == Some(id as u64))
            {
                arr(&config["faces"])?
                    .first()
                    .map(|v| num(&v[1]))
                    .transpose()?
                    .unwrap_or(num(&config["bodyTexture"])?)
            } else {
                num(&config["bodyTexture"])?
            };
            let toon = node.class() != Some("ReTriList");
            let material = material(
                model,
                state
                    .get(&id)
                    .ok_or("Raw model property inheritance missing")?,
                texture,
                toon,
                env,
                &appearance,
                config["coating"]["draws"]
                    .as_array()
                    .and_then(|draws| {
                        draws
                            .iter()
                            .find(|draw| draw["object"].as_u64() == Some(id as u64))
                    })
                    .map(|draw| -> R<_> {
                        Ok((&config["coating"], draw, node.coating_origin(&graph)?))
                    })
                    .transpose()?,
            )?;
            if config["coating"]["p872"] == true
                && model.instance.materials[material].coating.is_some()
            {
                model.instance.p872_reflections.insert(
                    material,
                    world_scene::P872Reflection {
                        actor: model.instance.actors.len(),
                        root: index(&config["coating"]["root"], count)?,
                        ..Default::default()
                    },
                );
            }
            if toon {
                model.instance.materials[material].values[30] =
                    -config["normalUvScale"].as_f64().unwrap_or(0.3);
            }
            let edge_geometry = if edge >= 0. {
                Some(world_scene::geometry(model, &[0.; 9], &[0, 0, 0])? as usize)
            } else {
                None
            };
            let edge_material = if edge >= 0. {
                Some(edge_material(model, env)?)
            } else {
                None
            };
            meshes.push(Mesh {
                object: id,
                body,
                edge: edge as i32,
                geometry,
                material,
                edge_geometry,
                edge_material,
                skin,
                appearance,
            });
        }
        drop(state);
        sources.push(ModelSource {
            graph,
            config: config.clone(),
            meshes,
        });
    }
    // Original object traversal interleaves mounted characters with later kart
    // parts. Keep the same resource/edge order across native model owners.
    let mut order = Vec::new();
    for source in &sources {
        for mesh in &source.meshes {
            order.push((mesh.body, mesh.material));
            if let Some(material) = mesh.edge_material {
                order.push((mesh.edge as usize, material));
            }
        }
    }
    order.sort_by_key(|entry| entry.0);
    let mut seen = BTreeSet::new();
    order.retain(|entry| seen.insert(entry.1));
    if order.len() != model.instance.materials.len() - material_start {
        return Err("Raw material traversal ownership".into());
    }
    let old = model.instance.materials.split_off(material_start);
    let mut remap = BTreeMap::new();
    for (_, id) in order {
        let new = model.instance.materials.len();
        model
            .instance
            .materials
            .push(old[id - material_start].clone());
        remap.insert(id, new);
    }
    for source in &mut sources {
        for mesh in &mut source.meshes {
            mesh.material = remap[&mesh.material];
            if let Some(material) = mesh.edge_material {
                mesh.edge_material = Some(remap[&material]);
            }
        }
    }
    let mut wire = skeleton.to_vec();
    if let Some(chain) = config["parentChain"].as_array() {
        let compose = |value: &Value| -> R<[f64; 16]> {
            let values = numbers(value)?;
            if values.len() != 10 {
                return Err("Raw semantic TRS shape".into());
            }
            Ok(crate::actor_math::compose_number(
                values[..3].try_into().unwrap(),
                values[3..7].try_into().unwrap(),
                values[7..10].try_into().unwrap(),
            ))
        };
        for transform in arr(&config["autoTransforms"])? {
            let values = arr(transform)?;
            if values.len() != 11 {
                return Err("Raw semantic TRS row".into());
            }
            let node = index(&values[0], count)?;
            let local = compose(&Value::Array(values[1..].to_vec()))?;
            wire[4 + node * 19..20 + node * 19].copy_from_slice(&local);
        }
        let mut parent = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ];
        for (i, ancestor) in chain.iter().enumerate() {
            let local = if ancestor["trs"].is_array() {
                compose(&ancestor["trs"])?
            } else {
                numbers(&ancestor["local"])?
                    .try_into()
                    .map_err(|_| "Raw semantic local shape")?
            };
            parent = if ancestor["worldAuto"] == false {
                numbers(&ancestor["world"])?
                    .try_into()
                    .map_err(|_| "Raw semantic frozen world")?
            } else if i == 0 {
                local
            } else if ancestor["client"] == true {
                crate::actor_math::wide(crate::actor_math::mul(
                    crate::actor_math::affine(parent),
                    crate::actor_math::affine(local),
                ))
            } else {
                openkart_simulation::app_runtime::matrix_multiply(parent, local)
            };
        }
        if !chain.is_empty() {
            let local: [f64; 16] = wire[4..20].try_into().unwrap();
            let world = if wire[3] != 0. {
                crate::actor_math::wide(crate::actor_math::mul(
                    crate::actor_math::affine(parent),
                    crate::actor_math::affine(local),
                ))
            } else {
                openkart_simulation::app_runtime::matrix_multiply(parent, local)
            };
            wire[4..20].copy_from_slice(&world);
        }
    }

    let characters = sources
        .iter()
        .filter(|s| s.config["kind"] == "character" || s.config["kind"] == "pet")
        .collect::<Vec<_>>();
    wire.push(characters.len() as f64);
    for source in &characters {
        pack_character(&mut wire, source, assets)?
    }
    let mut edges = sources
        .iter()
        .flat_map(|source| {
            source
                .meshes
                .iter()
                .filter(move |mesh| {
                    ModelNodeSource::at(&source.graph, mesh.object, "Raw outline source")
                        .is_ok_and(|node| node.class() != Some("ReTriList"))
                })
                .map(move |mesh| (source, mesh))
        })
        .collect::<Vec<_>>();
    edges.sort_by_key(|(_, mesh)| mesh.body);
    let outline_roots = edges
        .iter()
        .map(|(source, mesh)| {
            source.config["outlineRoot"]
                .as_u64()
                .map_or(Ok(mesh.body), |index| {
                    if index < count as u64 {
                        Ok(index as usize)
                    } else {
                        Err("Raw outline culling scope")
                    }
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    wire.push(edges.len() as f64);
    for (source, mesh) in edges {
        pack_outline(&mut wire, source, mesh, model)?
    }
    let mut draws = Vec::new();
    for source in &sources {
        for mesh in &source.meshes {
            let node = ModelNodeSource::at(&source.graph, mesh.object, "Raw source node missing")?;
            let a = &mesh.appearance;
            let pet = source.config["kind"] == "pet";
            let pet_root = if pet {
                let root = &source.graph.root["root"];
                let id = num(&root["id"])?;
                let binding = arr(&source.config["nodes"])?
                    .iter()
                    .find(|binding| binding[0].as_f64() == Some(id))
                    .ok_or("Pet sort root missing")?;
                Some((
                    num(&binding[1])?,
                    ModelNodeSource::from_reference(&source.graph, root)?.sort_depth()?,
                ))
            } else {
                None
            };
            let bias = a["bias"]
                .as_f64()
                .unwrap_or(if let Some((_, bias)) = pet_root {
                    bias
                } else {
                    node.sort_depth()?
                });
            let transparent = model.instance.materials[mesh.material].values[20];
            let offset =
                a["keyOffset"]
                    .as_f64()
                    .unwrap_or(if transparent != 0. { -0.01 } else { 0. });
            let sort = a["sortNode"]
                .as_f64()
                .unwrap_or(pet_root.map_or(mesh.body as f64, |value| value.0));
            draws.push((
                mesh.body,
                vec![
                    mesh.body as f64,
                    mesh.geometry as f64,
                    mesh.material as f64,
                    bias,
                    transparent,
                    offset,
                    sort,
                ],
            ));
            if let (Some(g), Some(m)) = (mesh.edge_geometry, mesh.edge_material) {
                draws.push((
                    mesh.edge as usize,
                    vec![
                        mesh.edge as f64,
                        g as f64,
                        m as f64,
                        bias,
                        1.,
                        0.,
                        pet_root.map_or(mesh.edge as f64, |value| value.0),
                    ],
                ))
            }
        }
    }
    draws.sort_by_key(|d| d.0);
    wire.push(draws.len() as f64);
    for (_, draw) in draws {
        wire.extend(draw)
    }
    if config["wheels"].is_null() {
        wire.push(0.)
    } else {
        wire.push(1.);
        wire.extend(numbers(&config["wheels"])?)
    }
    wire.push(0.);
    if wire.len() > 4_000_000 {
        return Err("Raw actor compiled budget".into());
    }
    let mut r = Reader { data: &wire, at: 0 };
    let mut actor = Actor::read(model, &mut r, animations)?;
    actor.configure_outline_roots(&outline_roots)?;
    if let Some(rows) = config["auraPositions"].as_array() {
        if rows.len() > 8 {
            return Err("Aura position binding budget".into());
        }
        for row in rows {
            if arr(row)?.len() != 3 {
                return Err("Aura position binding shape".into());
            }
            actor.configure_aura_position(
                index(&row[0], count)?,
                index(&row[1], count)?,
                index(&row[2], count)?,
            )?;
        }
    }
    for (index, source) in characters.iter().enumerate() {
        if source.config["kind"] == "pet" {
            let root_id = num(&source.graph.root["root"]["id"])?;
            let binding = arr(&source.config["nodes"])?
                .iter()
                .find(|row| row[0].as_f64() == Some(root_id))
                .ok_or("Raw Pet root binding missing")?;
            actor.configure_pet_root(index, num(&binding[1])? as usize)?;
            continue;
        }

        let control = &source.config["transition"]["control"];
        let kind = control["kind"].as_str().unwrap_or("driving");
        let cold = source.config["transition"]["coldTransition"]
            .as_u64()
            .map(|n| n as u32);
        if cold.is_none_or(transition_dirty) {
            actor.configure_character(
                index,
                kind,
                control["alwaysLinked"] == true,
                if cold.is_some() {
                    None
                } else {
                    control["bootstrapMotion"].as_u64().map(|n| n as u32)
                },
                animations,
            )?;
            if let Some(state) = control["state"].as_u64() {
                actor.configure_character_state(index, state as u32, animations)?;
            }
        }
        actor.configure_character_reverse(
            index,
            source.config["transition"]["reverse"] == true,
            animations,
        )?;
        let award = &source.config["transition"]["award"];
        if kind == "collection" {
            actor.configure_collection(
                index,
                &collection_configuration(source)?,
                collector,
                animations,
            )?;
        }
        if let Some(handle) = award["coldTransition"].as_u64() {
            if cold.is_none_or(transition_dirty) || transition_dirty(handle as u32) {
                actor.configure_shared_award(
                    index,
                    shared_transition(handle as u32)?,
                    award["active"] == true,
                    award["last"].as_u64().map(|n| n as u32),
                    animations,
                )?;
            }
        } else if !award.is_null() {
            let mut values = Vec::new();
            pack_transition(&mut values, award, assets)?;
            let mut input = Reader {
                data: &values,
                at: 0,
            };
            let sequence = crate::actor_animation::Transition::read(&mut input)?;
            if input.at != values.len() {
                return Err("Trailing raw award sequence".into());
            }
            actor.configure_award(index, sequence, award["active"] == true, animations)?;
        }
    }

    for (rig, source) in characters.iter().enumerate() {
        let binding = &source.config["racePet"];
        if source.config["flyingFollower"] == true {
            if source.config["kind"] != "pet" || !binding.is_null() {
                return Err("Flying follower must own an independent Pet rig".into());
            }
            actor.configure_flying_follower(rig)?;
            if let Some(second) = source.config["secondRoot"].as_u64() {
                actor.configure_flying_second(second as usize)?;
            }
        }
        if binding.is_null() {
            continue;
        }
        if source.config["kind"] != "pet" {
            return Err("Race Pet requires a pet resource owner".into());
        }
        let head = binding["headAnimation"]
            .as_u64()
            .filter(|handle| *handle > 0 && *handle <= u32::MAX as u64)
            .ok_or("Race Pet head animation identity")? as u32;
        // A linked kart carries two independent character animations. Resolve
        // the one owning both attachment nodes in the actor's rig order.
        let character = index(&binding["character"], count)?;
        let socket = index(&binding["socket"], count)?;
        let mut rider = None;
        for (i, model) in characters.iter().enumerate() {
            if model.config["kind"] != "character" {
                continue;
            }
            let root = num(&model.graph.root["root"]["id"])?;
            let nodes = arr(&model.config["nodes"])?;
            if nodes
                .iter()
                .any(|n| n[0].as_f64() == Some(root) && n[1].as_f64() == Some(character as f64))
            {
                if rider.is_some() || !nodes.iter().any(|n| n[1].as_f64() == Some(socket as f64)) {
                    return Err("Ambiguous rider or foreign pet socket".into());
                }
                rider = Some(i);
            }
        }
        actor.configure_race_pet(
            rider.ok_or("Pet rider root missing")?,
            rig,
            head,
            character,
            socket,
            index(&binding["mount"], count)?,
            if binding["effect"].is_null() {
                None
            } else {
                Some(index(&binding["effect"], count)?)
            },
        )?;
    }
    for source in &sources {
        if !source.config["animation"].is_null() {
            actor.configure_kart_animation(&source.graph, assets, &source.config["animation"])?;
        }
    }
    if !config["linked"].is_null() {
        actor.configure_linked(&config["linked"])?;
    }
    if r.at != wire.len() {
        return Err("Trailing raw compiled actor".into());
    }
    for source in &sources {
        for value in [
            &source.config["transition"]["coldTransition"],
            &source.config["transition"]["award"]["coldTransition"],
        ] {
            if let Some(handle) = value.as_u64() {
                mark_transition_clean(handle as u32);
            }
        }
    }
    Ok(actor)
}
pub fn upload(
    world: &mut World,
    view: u32,
    handles: &[u32],
    skeleton: &[f64],
    config: &str,
) -> Result<u32, RuntimeError> {
    if handles.len() > 256 || config.len() > 2_000_000 || skeleton.len() > 1 + 4096 * 19 {
        return Err(world_scene::error("Raw actor descriptor budget"));
    }
    let config: Value = serde_json::from_str(config)
        .map_err(|e| world_scene::error(&format!("Raw actor configuration: {e}")))?;
    // NS-1 selects the delivered native compiler at this existing production
    // adapter. No host skeleton may accompany a native character descriptor.
    if let Some(descriptor) = config.get("nativeCharacter") {
        if handles.len() != 1
            || !skeleton.is_empty()
            || config.as_object().is_none_or(|fields| fields.len() != 1)
        {
            return Err(world_scene::error("Native character admission envelope"));
        }
        return upload_native_character(world, view, handles[0], &descriptor.to_string())
            .map(|admission| admission.actor);
    }
    let assets = handles
        .iter()
        .map(|id| asset_graph(*id))
        .collect::<R<Vec<_>>>()
        .map_err(|e| world_scene::error(&e))?;
    upload_prepared(world, view, &assets, skeleton, &config)
}

/// NS-1 native admission compiles the authored topology without constructing or
/// walking a host Object3D tree. It shares the actual raw actor compiler, its
/// resource limits and transaction, rather than calling a compatibility bridge.
pub(crate) fn upload_native_character(
    world: &mut World,
    view: u32,
    asset: u32,
    config: &str,
) -> Result<crate::actor_native_topology::NativeCharacterAdmission, RuntimeError> {
    if config.len() > 2_000_000 {
        return Err(world_scene::error("Native character descriptor budget"));
    }
    // Check before compilation publishes any Actor or shared resource state.
    let runtime = crate::actor_native_topology::runtime_id(world)
        .map_err(|error| world_scene::error(&error))?;
    // A revoked view may still retain its model until queued reads retire.
    // It must stop accepting new native actors before that deferred disposal.
    crate::actor_native_topology::character_view(world, view)
        .map_err(|error| world_scene::error(&error))?;
    let graph = asset_graph(asset).map_err(|error| world_scene::error(&error))?;
    let descriptor: Value = serde_json::from_str(config)
        .map_err(|error| world_scene::error(&format!("Native character configuration: {error}")))?;
    let plan = crate::actor_native_topology::character(graph.clone(), &descriptor)
        .map_err(|error| world_scene::error(&error))?;
    let checkpoint = NativeCharacterTransitionCheckpoint::capture(world, &descriptor["transition"])
        .map_err(|error| world_scene::error(&error))?;
    let actor = checkpoint.run(world, |world| {
        upload_prepared(world, view, &[graph], &plan.skeleton, &plan.config)
    })?;
    // append_actor just installed this entity under the same validated map.
    // No user callback/await occurs between publication and this immutable tag.
    let entity = world_scene::get_model(world, view)
        .expect("Admitted native character map")
        .instance
        .actors[actor as usize];
    let admission = plan.topology.admission(runtime, view, actor);
    world.entity_mut(entity).insert(plan.topology);
    Ok(admission)
}

/// NS-1 is a cold, synchronous admission. Snapshot the actual ECS transitions
/// and their existing award descendants, not another animation owner. In
/// particular, retaining a main SharedTransition here would invalidate the
/// existing registry + facade + temporary Arc admission check.
struct NativeCharacterTransitionCheckpoint {
    states: Vec<(bevy::prelude::Entity, Transition)>,
    dirty: Vec<(u32, bevy::prelude::Entity, bool)>,
    collector: Option<crate::actor_model::PoseCollector>,
}
impl NativeCharacterTransitionCheckpoint {
    fn capture(world: &mut World, transition: &Value) -> R<Self> {
        let handle = |value: &Value| -> R<u32> {
            value
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value != 0)
                .ok_or("Native character checkpoint transition handle".into())
        };
        let mut pending = vec![shared_transition(handle(&transition["coldTransition"])?)?];
        if let Some(award) = transition.get("award") {
            pending.push(shared_transition(handle(&award["coldTransition"])?)?);
        }
        let mut seen = BTreeSet::new();
        let mut checkpoint = Self {
            states: Vec::new(),
            dirty: Vec::new(),
            collector: world
                .get_resource::<crate::actor_model::PoseCollector>()
                .cloned(),
        };
        while let Some(owner) = pending.pop() {
            // Check World and the complete live award chain before deduplicating
            // Entity: different Worlds can allocate equal Entity values.
            let snapshot = {
                let mut animations = WorldAnimations(world);
                let state = owner.lock(&mut animations)?;
                if !seen.insert(owner.entity) {
                    continue;
                }
                (*state).clone()
            };
            CHARACTER_TRANSITIONS.with(|registry| {
                for (handle, (candidate, dirty)) in registry.borrow().iter() {
                    if Arc::ptr_eq(candidate, &owner) {
                        checkpoint.dirty.push((*handle, owner.entity, *dirty));
                    }
                }
            });
            if let Some(award) = &snapshot.award {
                pending.push(award.clone());
            }
            checkpoint.states.push((owner.entity, snapshot));
        }
        Ok(checkpoint)
    }
    fn restore(self, world: &mut World) {
        // Collection preparation can touch the World's sparse pose history.
        // Failed admission restores it; ordinary actors/frames never reset it.
        if let Some(collector) = self.collector {
            world.insert_resource(collector);
        } else {
            world.remove_resource::<crate::actor_model::PoseCollector>();
        }
        for (entity, snapshot) in self.states {
            // The descriptor handles remain in the registry; snapshots retain
            // all old award links. There is no await/user callback or registry
            // removal between capture and this rollback, so these owners cannot
            // retire. Restore directly, independently of a newly bound chain.
            world
                .get_mut::<crate::actor_animation_owner::TransitionState>(entity)
                .expect("Live native character checkpoint owner")
                .0 = snapshot;
        }
        CHARACTER_TRANSITIONS.with(|registry| {
            let mut registry = registry.borrow_mut();
            for (handle, entity, dirty) in self.dirty {
                let entry = registry
                    .get_mut(&handle)
                    .expect("Live native character checkpoint handle");
                assert_eq!(
                    entry.0.entity, entity,
                    "Native character checkpoint identity"
                );
                entry.1 = dirty;
            }
        });
    }
    fn run<T, E>(
        self,
        world: &mut World,
        upload: impl FnOnce(&mut World) -> Result<T, E>,
    ) -> Result<T, E> {
        let result = upload(world);
        if result.is_err() {
            self.restore(world);
        }
        result
    }
}

type BalloonAdmission = (
    usize,
    usize,
    usize,
    Option<usize>,
    crate::process_fx::SharedBalloon,
);

fn compile_admitted(
    model: &mut ModelParts<'_, impl AssetAccess>,
    assets: &[Arc<AssetGraph>],
    skeleton: &[f64],
    config: &Value,
    collector: &mut crate::actor_model::PoseCollector,
    animations: &mut dyn AnimationAccess,
    balloons: Vec<BalloonAdmission>,
) -> R<Actor> {
    crate::actor_model::validate_actor_admission(model.instance.actors.len(), model.view.sealed)?;
    let before = (
        model.instance.geometries.len(),
        model.instance.materials.len(),
        model.instance.draws.len(),
    );
    let result =
        compile(model, assets, skeleton, config, collector, animations).and_then(|mut actor| {
            for (root, swing, geometry, source, owner) in balloons {
                actor.configure_balloon(root, swing, geometry, source, owner, model)?;
            }
            let sun_shadows = model
                .instance
                .drift_pbr
                .as_ref()
                .is_some_and(|config| config.shadow_radius > 0.5);
            if model
                .instance
                .geometries
                .iter()
                .map(|g| g.gpu_capacity_bytes(sun_shadows))
                .sum::<usize>()
                > 256 * 1024 * 1024
            {
                return Err("Raw actor GPU capacity budget".into());
            }
            Ok(actor)
        });
    if result.is_err() {
        model.instance.geometries.truncate(before.0);
        model.instance.materials.truncate(before.1);
        model.instance.draws.truncate(before.2);
    }
    result
}

fn upload_prepared(
    world: &mut World,
    view: u32,
    assets: &[Arc<AssetGraph>],
    skeleton: &[f64],
    config: &Value,
) -> Result<u32, RuntimeError> {
    let session = crate::world_scene::get_model(world, view)
        .ok_or_else(|| world_scene::error("Stale map"))?
        .session;
    crate::simulation::validate(world, session)?;
    let mut balloons = vec![];
    if let Some(rows) = config["balloons"].as_array() {
        if rows.len() > 8 {
            return Err(world_scene::error("Balloon actor budget"));
        }
        for row in rows {
            let values = numbers(row).map_err(|e| world_scene::error(&e))?;
            if ![4, 5].contains(&values.len())
                || values
                    .iter()
                    .any(|v| *v < 0. || v.fract() != 0. || *v > u32::MAX as f64)
            {
                return Err(world_scene::error("Balloon actor binding"));
            }
            let shared = crate::process_fx::balloon_owner(world, values[0] as u32)?;
            balloons.push((
                values[1] as usize,
                values[2] as usize,
                values[3] as usize,
                values.get(4).map(|v| *v as usize),
                shared,
            ));
        }
    }
    world.init_resource::<crate::actor_model::PoseCollector>();
    let actor = world.resource_scope(
        |world, mut collector: bevy::prelude::Mut<crate::actor_model::PoseCollector>| {
            crate::world_scene::with_model(world, view, |model, animations| {
                compile_admitted(
                    model,
                    assets,
                    skeleton,
                    config,
                    &mut collector,
                    animations,
                    balloons,
                )
                .map_err(|error| world_scene::error(&error))
            })
        },
    )?;
    world_scene::append_actor(world, view, actor)
}

// CPU construction and resident actors share one exact native transition owner.
use crate::actor_animation::{SharedTransition, Transition};
use crate::actor_animation_owner::{AnimationAccess, WorldAnimations};
use std::cell::{Cell, RefCell};
thread_local! {
    static CHARACTER_TRANSITIONS:RefCell<BTreeMap<u32,(SharedTransition,bool)>>=RefCell::new(BTreeMap::new());
    static NEXT_CHARACTER_TRANSITION:Cell<u32>=const{Cell::new(1)};
}
pub(crate) fn shared_transition(handle: u32) -> Result<SharedTransition, &'static str> {
    CHARACTER_TRANSITIONS
        .with(|owners| owners.borrow().get(&handle).map(|entry| entry.0.clone()))
        .ok_or("Unknown native character transition")
}
fn mark_transition_dirty(handle: u32) {
    CHARACTER_TRANSITIONS.with(|owners| {
        if let Some(entry) = owners.borrow_mut().get_mut(&handle) {
            entry.1 = true;
        }
    })
}
fn transition_dirty(handle: u32) -> bool {
    CHARACTER_TRANSITIONS.with(|owners| owners.borrow().get(&handle).is_some_and(|entry| entry.1))
}
fn mark_transition_clean(handle: u32) {
    CHARACTER_TRANSITIONS.with(|owners| {
        if let Some(entry) = owners.borrow_mut().get_mut(&handle) {
            entry.1 = false;
        }
    })
}
pub(crate) fn read_shared_transition(
    reader: &mut Reader,
    animations: &mut dyn AnimationAccess,
) -> Result<SharedTransition, &'static str> {
    if reader.data.get(reader.at) == Some(&-1.) {
        reader.take()?;
        let handle = reader.count(u32::MAX as usize)? as u32;
        let owner = shared_transition(handle)?;
        // Registry + facade + this temporary are the only owners before an
        // Actor attaches. A second active actor must not advance shared clocks.
        if Arc::strong_count(&owner) > 3 {
            return Err("Character transition already has an actor owner");
        }
        Ok(owner)
    } else {
        animations.create_transition(Transition::read(reader)?)
    }
}
pub struct ResourceCharacterTransition {
    handle: u32,
    inner: SharedTransition,
    route: crate::cold_runtime::AppRoute,
}
impl Drop for ResourceCharacterTransition {
    fn drop(&mut self) {
        CHARACTER_TRANSITIONS.with(|owners| owners.borrow_mut().remove(&self.handle));
    }
}
impl ResourceCharacterTransition {
    pub fn new(handles: &[u32], config: &str) -> Result<ResourceCharacterTransition, RuntimeError> {
        if handles.is_empty() || handles.len() > 256 || config.len() > 1_000_000 {
            return Err(RuntimeError::message("Cold character input budget"));
        }
        let assets = handles
            .iter()
            .map(|id| asset_graph(*id))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| RuntimeError::message(&e))?;
        let config: Value =
            serde_json::from_str(config).map_err(|e| RuntimeError::message(&e.to_string()))?;
        if !config["coldTransition"].is_null() {
            return Err(RuntimeError::message(
                "Recursive cold transition construction",
            ));
        }
        let mut wire = Vec::new();
        pack_transition(&mut wire, &config, &assets).map_err(|e| RuntimeError::message(&e))?;
        let mut reader = Reader { data: &wire, at: 0 };
        let transition = Transition::read(&mut reader).map_err(RuntimeError::message)?;
        if reader.at != wire.len() {
            return Err(RuntimeError::message("Trailing cold transition input"));
        }
        let handle = NEXT_CHARACTER_TRANSITION.with(|next| {
            let id = next.get();
            let following = id
                .checked_add(1)
                .ok_or_else(|| RuntimeError::message("Cold transition handles exhausted"))?;
            next.set(following);
            Ok::<u32, RuntimeError>(id)
        })?;
        let route = crate::cold_runtime::route()?;
        let inner = {
            let mut world = route.world()?;
            crate::actor_animation_owner::create_transition(&mut world, transition)
        };
        CHARACTER_TRANSITIONS
            .with(|owners| owners.borrow_mut().insert(handle, (inner.clone(), true)));
        Ok(Self {
            handle,
            inner,
            route,
        })
    }
    pub fn handle(&self) -> u32 {
        self.handle
    }
    pub fn reset(&self) -> Result<(), RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        mark_transition_dirty(self.handle);
        self.inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Cold transition poisoned"))?
            .reset()
            .map_err(RuntimeError::message)
    }
    pub fn request(&self, state: u32) -> Result<(), RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        mark_transition_dirty(self.handle);
        self.inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Cold transition poisoned"))?
            .resource_request(state)
            .map_err(RuntimeError::message)
    }
    pub fn accepts(&self, state: u32) -> Result<bool, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        Ok(self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Cold transition poisoned"))?
            .resource_accepts(state))
    }
    pub fn pending(&self) -> Result<bool, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        Ok(self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Cold transition poisoned"))?
            .resource_pending())
    }
    pub fn update(&self, time: u32) -> Result<(), RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        mark_transition_dirty(self.handle);
        self.inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Cold transition poisoned"))?
            .update(time)
            .map_err(RuntimeError::message)
    }
    pub fn state(&self) -> Result<Vec<f64>, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let owner = self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Cold transition poisoned"))?;
        let (target, elapsed) = owner.resource_progress();
        Ok(vec![owner.root, owner.face, target as f64, elapsed.into()])
    }
    pub fn pose(&self) -> Result<Vec<f64>, RuntimeError> {
        let mut world = self.route.world()?;
        let mut animations = WorldAnimations(&mut world);
        let owner = self
            .inner
            .lock(&mut animations)
            .map_err(|_| RuntimeError::message("Cold transition poisoned"))?;
        Ok(owner.pose.iter().flatten().copied().collect())
    }
}
pub fn resource_character_stats() -> Vec<f64> {
    CHARACTER_TRANSITIONS.with(|owners| vec![owners.borrow().len() as f64])
}

#[cfg(test)]
mod authored_attribute_tests {
    use super::*;
    use crate::world_scene::{SceneAssets, SceneInstance, ViewPacket};
    #[test]
    fn native_character_partial_compile_rolls_back_before_actor_publication_and_allows_retry() {
        let mut graph = crate::actor_native_topology::tests::graph();
        let source = Arc::get_mut(&mut graph).unwrap();
        source.objects.get_mut(&20).unwrap()["geometry"] = json!({"triangles":[]});
        source.objects.get_mut(&31).unwrap()["geometry"] = json!({
            "positions":[[0,0,0]],"normals":[[0,0,1]],"texcoords":[{"u":0,"v":0,"normalIndex":0}],
            "faces":[{"positionIndices":[0,0,0],"texcoordIndices":[0,0,0]}],
        });
        source.objects.get_mut(&32).unwrap()["vertexData"] = json!({
            "positions":[[0,0,0]],"uvSetsPerVertex":1,"uvs":[[[0,0]]],"indices":[0,0,1],
        });
        let source_before = serde_json::to_string(graph.as_ref()).unwrap();
        let plan = crate::actor_native_topology::character(
            graph.clone(),
            &crate::actor_native_topology::tests::descriptor(),
        )
        .unwrap();
        let mut assets = SceneAssets::default();
        for _ in 0..4 {
            assets.textures.push(Arc::new(crate::world_scene::Texture {
                borrowed_target: None,
                layout: vec![],
                data: vec![],
            }));
        }
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        crate::world_scene::geometry(&mut model, &[0.; 27], &[0, 1, 2]).unwrap();
        model.instance.materials.push(crate::world_scene::Material {
            values: [0.75; 32],
            coating: None,
        });
        let geometry = model.instance.geometries[0].vertices.as_ptr();
        let texture = Arc::as_ptr(&model.assets.textures[0]);
        let mut world = World::new();
        let mut collector = crate::actor_model::PoseCollector::default();
        for _ in 0..3 {
            let error = compile_admitted(
                &mut model,
                std::slice::from_ref(&graph),
                &plan.skeleton,
                &plan.config,
                &mut collector,
                &mut WorldAnimations(&mut world),
                vec![],
            )
            .err()
            .expect("malformed later mesh");
            assert!(error.contains("Raw actor index invalid"), "{error}");
            assert_eq!(model.instance.geometries.len(), 1);
            assert_eq!(model.instance.materials.len(), 1);
            assert!(model.instance.draws.is_empty());
            assert!(model.instance.actors.is_empty());
            assert_eq!(model.instance.geometries[0].vertices.as_ptr(), geometry);
            assert_eq!(model.instance.materials[0].values, [0.75; 32]);
            assert_eq!(Arc::as_ptr(&model.assets.textures[0]), texture);
        }
        assert_eq!(
            serde_json::to_string(graph.as_ref()).unwrap(),
            source_before
        );
        assert_eq!(crate::actor_animation_owner::stats(&mut world), [0, 0]);
    }
    #[test]
    fn rigid_source_geometry_preserves_ieee_and_rejects_invalid_indices() {
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let graph = AssetGraph {
            root: Value::Null,
            objects: Default::default(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let mut node = json!({"className":"ReToonRigid","geometry":{
            "positions":[[{"$float32":4290772992u32},0,0]],
            "normals":[[0,{"$float32":2139095040u32},0]],
            "texcoords":[{"u":{"$float32":4290772992u32},"v":0,"normalIndex":0}],
            "faces":[{"positionIndices":[0,0,0],"texcoordIndices":[0,0,0]}]}});
        let (id, skin) = geometry(&mut model, &graph, &node).unwrap().unwrap();
        assert!(!skin);
        let source = &model.instance.geometries[id];
        assert!(source.vertices[0].is_nan());
        assert!(source.vertices[3].is_nan());
        assert!(source.normals[1].is_infinite());
        node["geometry"]["faces"][0]["positionIndices"][0] = json!(1);
        assert!(geometry(&mut model, &graph, &node).is_err());
        assert_eq!(model.instance.geometries.len(), 1);
    }
    #[test]
    fn empty_authored_meshes_have_no_drawable_but_malformed_meshes_still_fail() {
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let graph = AssetGraph {
            root: Value::Null,
            objects: Default::default(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        for (class, field_name, primitives) in [
            ("ReToonRigid", "geometry", "faces"),
            ("ReToonSkinned", "geometry", "triangles"),
            ("ReTriList", "vertexData", "indices"),
        ] {
            let mut node = json!({"className":class});
            node[field_name] = json!({});
            node[field_name][primitives] = json!([]);
            assert!(geometry(&mut model, &graph, &node).unwrap().is_none());
            node[field_name][primitives] = json!([0]);
            assert!(geometry(&mut model, &graph, &node).is_err());
            node[field_name] = json!({});
            assert!(geometry(&mut model, &graph, &node).is_err());
        }
        assert!(model.instance.geometries.is_empty());
        assert!(model.instance.materials.is_empty());
    }
}

#[cfg(test)]
mod native_transition_checkpoint_tests {
    use super::*;
    use crate::actor_animation_owner::{create_transition, TransitionState};

    fn transition() -> Transition {
        let mut wire = vec![1., 40.];
        for _ in 0..48 {
            wire.extend([0., 0., 0., 0.]);
        }
        wire.extend([
            0., 0., 0., 0., 1., 0., 0., 3., 1., 3., 0., 0., 0., -1., 0., 0.,
        ]);
        let mut input = Reader { data: &wire, at: 0 };
        let value = Transition::read(&mut input).unwrap();
        assert_eq!(input.at, wire.len());
        value
    }
    struct Registrations(Vec<u32>);
    impl Drop for Registrations {
        fn drop(&mut self) {
            CHARACTER_TRANSITIONS.with(|registry| {
                for handle in &self.0 {
                    registry.borrow_mut().remove(handle);
                }
            });
        }
    }
    fn register(world: &mut World, count: usize) -> (Registrations, Vec<SharedTransition>) {
        let mut handles = Vec::new();
        let mut owners = Vec::new();
        for _ in 0..count {
            let owner = create_transition(world, transition());
            let handle = NEXT_CHARACTER_TRANSITION.with(|next| {
                let handle = next.get();
                next.set(handle.checked_add(1).unwrap());
                handle
            });
            CHARACTER_TRANSITIONS.with(|registry| {
                assert!(registry
                    .borrow_mut()
                    .insert(handle, (owner.clone(), true))
                    .is_none());
            });
            handles.push(handle);
            owners.push(owner);
        }
        (Registrations(handles), owners)
    }
    fn observed(
        world: &World,
        owner: &SharedTransition,
    ) -> (
        u32,
        bool,
        Vec<crate::actor_math::M>,
        Option<bevy::prelude::Entity>,
    ) {
        let value = &world.get::<TransitionState>(owner.entity).unwrap().0;
        (
            value.resource_controller_state_value(),
            value.reverse,
            value.pose.clone(),
            value.award.as_ref().map(|award| award.entity),
        )
    }

    #[test]
    fn native_checkpoint_restores_state_control_reverse_award_descendants_and_dirty_on_error() {
        let mut world = World::new();
        let (handles, owners) = register(&mut world, 5);
        {
            let mut animations = WorldAnimations(&mut world);
            animations
                .bind_award(&owners[1], owners[2].clone(), false)
                .unwrap();
            animations
                .bind_award(&owners[0], owners[1].clone(), false)
                .unwrap();
            animations
                .bind_award(&owners[3], owners[4].clone(), false)
                .unwrap();
            for (index, owner) in owners.iter().enumerate() {
                let mut state = owner.lock(&mut animations).unwrap();
                state.control("action", false).unwrap();
                state.resource_controller_state(90 + index as u32);
                state.pose[0][3] = 100. + index as f64;
                if index % 2 == 0 {
                    mark_transition_dirty(handles.0[index]);
                } else {
                    mark_transition_clean(handles.0[index]);
                }
            }
        }
        let before: Vec<_> = owners.iter().map(|owner| observed(&world, owner)).collect();
        let dirty: Vec<_> = handles
            .0
            .iter()
            .map(|handle| transition_dirty(*handle))
            .collect();
        let descriptor =
            json!({"coldTransition":handles.0[0],"award":{"coldTransition":handles.0[3]}});
        assert_eq!(Arc::strong_count(&owners[0]), 2);
        let checkpoint =
            NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor).unwrap();
        assert_eq!(
            checkpoint.states.len(),
            5,
            "capture both descriptor roots and both old chains"
        );
        assert_eq!(
            Arc::strong_count(&owners[0]),
            2,
            "checkpoint must not retain a main lease"
        );
        let failure = Box::new(719_u32);
        let original = &*failure as *const u32;
        let result: Result<(), Box<u32>> = checkpoint.run(&mut world, |world| {
            world.init_resource::<crate::actor_model::PoseCollector>();
            let mut animations = WorldAnimations(world);
            let wire = [-1., handles.0[0] as f64];
            let mut reader = Reader { data: &wire, at: 0 };
            let actor_owner = read_shared_transition(&mut reader, &mut animations).unwrap();
            assert!(Arc::ptr_eq(&actor_owner, &owners[0]));
            assert_eq!(
                Arc::strong_count(&owners[0]),
                3,
                "the real admission gate still accepts its third Arc"
            );
            drop(actor_owner);
            animations
                .bind_award(&owners[0], owners[3].clone(), true)
                .unwrap();
            for (index, owner) in owners.iter().enumerate() {
                let mut state = owner.lock(&mut animations).unwrap();
                state.control("linked", true).unwrap();
                state.resource_controller_state(7 + index as u32);
                state.reverse = true;
                state.pose[0][3] = -100.;
                if dirty[index] {
                    mark_transition_clean(handles.0[index]);
                } else {
                    mark_transition_dirty(handles.0[index]);
                }
            }
            Err(failure)
        });
        let returned = result.unwrap_err();
        assert_eq!(
            &*returned as *const u32, original,
            "preserve the exact original error value"
        );
        assert!(
            !world.contains_resource::<crate::actor_model::PoseCollector>(),
            "failed admission cannot leave a new pose history owner"
        );
        for (index, owner) in owners.iter().enumerate() {
            assert_eq!(observed(&world, owner), before[index]);
            assert_eq!(transition_dirty(handles.0[index]), dirty[index]);
            // Action ignores an unknown motion; linked would return an error.
            // This checks restored controller family without a test-only getter.
            assert!(owner
                .lock(&mut WorldAnimations(&mut world))
                .unwrap()
                .command(1, 999)
                .is_ok());
        }
        assert_eq!(Arc::strong_count(&owners[0]), 2);
    }

    #[test]
    fn native_checkpoint_success_keeps_configuration_and_clean_flags() {
        let mut world = World::new();
        let (handles, owners) = register(&mut world, 2);
        owners[0]
            .lock(&mut WorldAnimations(&mut world))
            .unwrap()
            .control("action", false)
            .unwrap();
        let descriptor =
            json!({"coldTransition":handles.0[0],"award":{"coldTransition":handles.0[1]}});
        let checkpoint =
            NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor).unwrap();
        let result: Result<u32, &'static str> = checkpoint.run(&mut world, |world| {
            world.init_resource::<crate::actor_model::PoseCollector>();
            let mut animations = WorldAnimations(world);
            let wire = [-1., handles.0[0] as f64];
            let mut reader = Reader { data: &wire, at: 0 };
            let actor_owner = read_shared_transition(&mut reader, &mut animations)?;
            assert_eq!(Arc::strong_count(&owners[0]), 3);
            animations.bind_award(&actor_owner, owners[1].clone(), true)?;
            let mut state = actor_owner.lock(&mut animations)?;
            state.control("driving", false)?;
            state.resource_controller_state(88);
            state.reverse = true;
            for handle in &handles.0 {
                mark_transition_clean(*handle);
            }
            Ok(19)
        });
        assert_eq!(result, Ok(19));
        assert!(world.contains_resource::<crate::actor_model::PoseCollector>());
        let state = observed(&world, &owners[0]);
        assert_eq!(state.0, 88);
        assert!(state.1);
        assert_eq!(state.3, Some(owners[1].entity));
        for handle in &handles.0 {
            assert!(!transition_dirty(*handle));
        }
        assert_eq!(Arc::strong_count(&owners[0]), 2);
        assert!(owners[0]
            .lock(&mut WorldAnimations(&mut world))
            .unwrap()
            .command(1, 999)
            .is_err());
    }

    #[test]
    fn native_checkpoint_rejects_foreign_world_even_when_entity_bits_collide() {
        let mut world = World::new();
        let mut foreign = World::new();
        let (local_handles, local) = register(&mut world, 1);
        let (foreign_handles, other) = register(&mut foreign, 1);
        assert_eq!(
            local[0].entity, other[0].entity,
            "fixture must exercise equal Entity values"
        );
        let before = observed(&world, &local[0]);
        let descriptor = json!({"coldTransition":foreign_handles.0[0]});
        let error = NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor)
            .err()
            .unwrap();
        assert_eq!(error, "Foreign animation World");
        assert_eq!(observed(&world, &local[0]), before);
        assert!(transition_dirty(local_handles.0[0]));
        assert!(transition_dirty(foreign_handles.0[0]));
    }

    #[test]
    fn native_checkpoint_rejects_missing_award_before_main_configuration() {
        let mut world = World::new();
        let (handles, owners) = register(&mut world, 1);
        let before = observed(&world, &owners[0]);
        let descriptor = json!({"coldTransition":handles.0[0],"award":{"coldTransition":u32::MAX}});
        let error = NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor)
            .err()
            .unwrap();
        assert_eq!(error, "Unknown native character transition");
        assert_eq!(observed(&world, &owners[0]), before);
        assert!(transition_dirty(handles.0[0]));
        assert_eq!(Arc::strong_count(&owners[0]), 2);
    }
}

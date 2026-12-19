//! Raw Object47 asset -> resident M2 resources. No host scene/geometry projection.
use super::*;
use crate::asset_core_scene::{
    arr, compile, field, flt, material_key, num, numbers, object_reference, resource_vec3, word,
    ControllerSource, Node, Properties, SceneBinding, SceneIdentity, SceneKeys, SceneNode,
    TextureBinding,
};
use crate::{
    actor_math::f,
    asset_resources::{AssetGraph, ResourceAsset},
};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
type R<T> = Result<T, &'static str>;
pub(crate) fn scalar_source(
    g: &AssetGraph,
    source: crate::asset_core_scene::ControllerSource<'_>,
    color: bool,
) -> R<Option<Controller>> {
    use crate::asset_core_scene::ControllerSource;
    use openkart_resources::asset_graph::TrackController;
    match source {
        ControllerSource::Native {
            controller:
                TrackController::Scalar {
                    clock,
                    keys,
                    visibility,
                    ..
                },
            ..
        } => scalar_native(g, clock, keys, visibility, color).map(Some),
        ControllerSource::Native { id, .. } | ControllerSource::Other(id) => scalar(
            g,
            g.object(id)
                .ok_or("Asset graph object reference is dangling")?,
            None,
            color,
        )
        .map(Some),
        ControllerSource::Edited(value) if value.is_null() => Ok(None),
        ControllerSource::Edited(value) => scalar(g, value, None, color).map(Some),
    }
}

fn scalar_native(
    g: &AssetGraph,
    clock: openkart_resources::asset_graph::TrackControllerClock,
    keys: u16,
    visibility: bool,
    color: bool,
) -> R<Controller> {
    let track = SceneKeys::from_field(g, Some(keys))?;
    let kind = track.kind()?;
    let rows = track.rows(g)?;
    let interval = [
        f64::from(clock.start_time_word),
        f64::from(clock.stop_time_word),
    ];
    pack_scalar(
        kind,
        rows,
        crate::asset_core_scene::controller_clock(clock)?,
        interval,
        visibility,
        color,
    )
}

fn scalar(g: &AssetGraph, c: &Value, keys: Option<&Value>, color: bool) -> R<Controller> {
    let b = field(g, c, "base")?;
    let keys = SceneKeys::read(g, keys.unwrap_or(&c["keys"]))?;
    let kind = keys.kind()?;
    let rows = keys.rows(g)?;
    let clock = [
        num(&b["phaseWord"])?,
        num(&b["frequency"])?,
        num(&b["cycleMode"])?,
    ];
    let interval = [num(&b["startTimeWord"])?, num(&b["stopTimeWord"])?];
    pack_scalar(
        kind,
        rows,
        clock,
        interval,
        c["kind"] == "visibility",
        color,
    )
}

fn pack_scalar(
    kind: f64,
    rows: Vec<std::borrow::Cow<'_, [u8]>>,
    clock: [f64; 3],
    interval: [f64; 2],
    visibility: bool,
    color: bool,
) -> R<Controller> {
    let mut v = vec![
        clock[0],
        clock[1],
        clock[2],
        kind + if color { 10. } else { 0. },
        rows.len() as f64,
        0.,
        0.,
        0.,
        1.,
        0.,
        0.,
        0.,
        0.,
        0.,
        0.,
        interval[0],
        interval[1],
    ];
    for r in rows {
        v.extend([
            word(&r, 0)? as f64,
            if visibility {
                *r.get(4).ok_or("Raw visibility key")? as f64
            } else if color {
                word(&r, 4)? as f64
            } else {
                flt(&r, 4)?
            },
            if kind == 0. { flt(&r, 8)? } else { 0. },
            if kind == 0. { flt(&r, 12)? } else { 0. },
        ]);
    }
    Controller::parse(&v)
}
pub(crate) fn vertex_color(color: u32) -> [f32; 4] {
    [
        ((color >> 16) & 255) as f32 / 255.,
        ((color >> 8) & 255) as f32 / 255.,
        (color & 255) as f32 / 255.,
        ((color >> 24) & 255) as f32 / 255.,
    ]
}

pub(crate) fn vertex_float(value: openkart_resources::ResourceFloat) -> f32 {
    // The projection decoder historically promotes the authored bits through
    // Number before packing f32 again. Keep that conversion for NaN payloads.
    f32::from_bits(value.0) as f64 as f32
}

fn triangle_indices(mut indices: Vec<u32>, strip: bool, count: usize) -> R<Vec<u32>> {
    if strip {
        let mut triangles = Vec::new();
        for (i, row) in indices.windows(3).enumerate() {
            let [a, b, c] = if i % 2 == 0 {
                [row[0], row[1], row[2]]
            } else {
                [row[1], row[0], row[2]]
            };
            if a != b && b != c && a != c {
                triangles.extend([a, b, c]);
            }
        }
        indices = triangles;
    }
    if indices.iter().any(|index| *index as usize >= count) {
        return Err("Raw geometry local index");
    }
    Ok(indices)
}

pub(crate) fn geometry_data(g: &AssetGraph, n: SceneNode<'_>) -> R<(Vec<f32>, Vec<f32>, Vec<u32>)> {
    let strip = n.class() == Some("ReTriStrip");
    if let Some(openkart_resources::AssetField::Vertex(mesh)) = n.geometry_field(g, "vertexData") {
        let columns = &mesh.columns;
        let positions = columns.positions.as_ref().ok_or("Raw scene array field")?;
        let mut vertices = Vec::with_capacity(positions.len() * 9);
        let mut normals = Vec::with_capacity(positions.len() * 3);
        for (i, point) in positions.iter().enumerate() {
            vertices.extend(point.map(vertex_float));
            vertices.extend(columns.uv0(i).map_or([0.; 2], |uv| uv.map(vertex_float)));
            vertices.extend(vertex_color(
                columns.colors.as_ref().map_or(u32::MAX, |colors| colors[i]),
            ));
            normals.extend(
                columns
                    .normals
                    .as_ref()
                    .map_or([0.; 3], |normals| normals[i].map(vertex_float)),
            );
        }
        let indices = triangle_indices(
            columns.indices.iter().copied().map(u32::from).collect(),
            strip,
            positions.len(),
        )?;
        return Ok((vertices, normals, indices));
    }
    let data = field(g, n.compatibility(g)?, "vertexData")?;
    let positions = arr(&data["positions"])?;
    let count = positions.len();
    let uvs = arr(&data["uvs"])?;
    let colors = data["diffuseColors"].as_array();
    let normal = data["normals"].as_array();
    let mut vertices = Vec::with_capacity(count * 9);
    let mut normals = Vec::with_capacity(count * 3);
    for (i, p) in positions.iter().enumerate() {
        vertices.extend(resource_vec3(p)?.map(|v| v as f32));
        let uv = &uvs[i][0];
        // Absent UV channels have the original zero default. Present authored
        // IEEE values, including NaN, must survive the same decoder as poses;
        // an encoded float is not a missing JSON number.
        let uv = if uv.is_null() {
            [0.; 2]
        } else {
            let values = arr(uv)?;
            if values.len() != 2 {
                return Err("Raw UV vector");
            }
            [
                crate::asset_resources::resource_number(&values[0]).ok_or("Raw UV scalar")?,
                crate::asset_resources::resource_number(&values[1]).ok_or("Raw UV scalar")?,
            ]
        };
        vertices.extend(uv.map(|v| v as f32));
        let color = colors.map_or(u32::MAX, |c| {
            c[i].as_u64().unwrap_or(u32::MAX as u64) as u32
        });
        vertices.extend(vertex_color(color));
        normals.extend(if let Some(normal) = normal {
            resource_vec3(&normal[i])?.map(|v| v as f32)
        } else {
            [0.; 3]
        });
    }
    let indices = triangle_indices(
        numbers(&data["indices"])?
            .into_iter()
            .map(|value| value as u32)
            .collect(),
        strip,
        count,
    )?;
    Ok((vertices, normals, indices))
}
fn raw_geometry(
    model: &mut ModelParts<'_, impl AssetAccess>,
    g: &AssetGraph,
    n: SceneNode<'_>,
) -> R<usize> {
    let (vertices, normals, indices) = geometry_data(g, n)?;
    let id = geometry(model, &vertices, &indices)? as usize;
    model.instance.geometries[id].normals = normals.into();
    Ok(id)
}
/// One immutable pooled payload for one exact graph and authored node selection.
/// Instance writers detach individual columns before mutating them.
pub struct GeometryPoolAsset {
    pub geometry: Geometry,
    ranges: std::collections::BTreeMap<usize, (usize, u32, u32)>,
}
#[derive(Resource, Default)]
struct GeometryPools(
    Vec<(
        std::sync::Weak<AssetGraph>,
        Vec<u16>,
        std::sync::Weak<GeometryPoolAsset>,
    )>,
);
fn cached_geometry_pool(
    world: &mut World,
    graph: &std::sync::Arc<AssetGraph>,
    objects: &[u16],
) -> Option<std::sync::Arc<GeometryPoolAsset>> {
    world.init_resource::<GeometryPools>();
    let mut pools = world.resource_mut::<GeometryPools>();
    pools
        .0
        .retain(|(graph, _, pool)| graph.strong_count() != 0 && pool.strong_count() != 0);
    pools.0.iter().find_map(|(owner, keys, value)| {
        (keys == objects
            && owner
                .upgrade()
                .is_some_and(|owner| std::sync::Arc::ptr_eq(&owner, graph)))
        .then(|| value.upgrade())
        .flatten()
    })
}
fn build_geometry_pool(
    graph: &std::sync::Arc<AssetGraph>,
    nodes: &[Node],
) -> R<std::sync::Arc<GeometryPoolAsset>> {
    let g = graph.as_ref();
    let mut ranges = std::collections::BTreeMap::new();
    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let n = node.source;
        if n.matrix_only()
            || n.skip_collection()
            || !matches!(n.class(), Some("ReTriList" | "ReTriStrip"))
            || n.vertex_controller(g)?.is_morph()
        {
            continue;
        }
        let (v, n, i) = geometry_data(g, n)?;
        let base = (vertices.len() / 9) as u32;
        let first = indices.len() as u32;
        let count = i.len() as u32;
        vertices.extend(v);
        normals.extend(n);
        indices.extend(i.into_iter().map(|index| index + base));
        ranges.insert(index, (0, first, count));
    }
    let value = std::sync::Arc::new(GeometryPoolAsset {
        geometry: Geometry {
            unculled_indices: None,
            skin: None,
            vertex_capacity: vertices.len() / 9,
            index_capacity: indices.len(),
            dynamic: false,
            vertices: vertices.into(),
            normals: normals.into(),
            indices: indices.into(),
        },
        ranges,
    });
    Ok(value)
}
fn remember_geometry_pool(
    world: &mut World,
    graph: &std::sync::Arc<AssetGraph>,
    objects: &[u16],
    value: &std::sync::Arc<GeometryPoolAsset>,
) {
    // Cache owns weak identities only; it cannot prolong any asset or GPU life.
    let mut pools = world.resource_mut::<GeometryPools>();
    if pools.0.len() < 4096
        && !pools.0.iter().any(|(owner, keys, _)| {
            keys == objects
                && owner
                    .upgrade()
                    .is_some_and(|owner| std::sync::Arc::ptr_eq(&owner, graph))
        })
    {
        pools.0.push((
            std::sync::Arc::downgrade(graph),
            objects.to_vec(),
            std::sync::Arc::downgrade(value),
        ));
    }
}
#[cfg(test)]
fn geometry_pool_asset(
    world: &mut World,
    graph: &std::sync::Arc<AssetGraph>,
    objects: &[u16],
    nodes: &[Node],
) -> R<std::sync::Arc<GeometryPoolAsset>> {
    if let Some(value) = cached_geometry_pool(world, graph, objects) {
        return Ok(value);
    }
    let value = build_geometry_pool(graph, nodes)?;
    remember_geometry_pool(world, graph, objects, &value);
    Ok(value)
}

fn geometry_pool(
    model: &mut ModelMut<'_>,
    asset: &std::sync::Arc<GeometryPoolAsset>,
) -> R<std::collections::BTreeMap<usize, (usize, u32, u32)>> {
    let mut ranges = asset.ranges.clone();
    if !ranges.is_empty() {
        let id = geometry_columns(model, asset.geometry.clone())? as usize;
        for range in ranges.values_mut() {
            range.0 = id;
        }
        model.assets.geometry_leases.push(asset.clone());
    }
    Ok(ranges)
}

fn raw_toon(
    model: &mut ModelParts<'_, impl AssetAccess>,
    g: &AssetGraph,
    n: SceneNode<'_>,
    state: &Properties,
    source: usize,
    node: usize,
    texture: f64,
    reverse: bool,
) -> R<(usize, usize)> {
    use openkart_resources::AssetField;
    let mut vertices = Vec::new();
    let mut normal_data = Vec::new();
    let mut indices = Vec::new();
    let mut wire = Vec::new();
    let face_count;
    if let Some(AssetField::Rigid(mesh)) = n.geometry_field(g, "rigidGeometry") {
        let scalar = |value: openkart_resources::ResourceFloat| f32::from_bits(value.0) as f64;
        for (position, normal, uv) in mesh.corners() {
            vertices.extend(position.map(|value| scalar(value) as f32));
            vertices.extend([scalar(uv.u) as f32, scalar(uv.v) as f32, 1., 1., 1., 1.]);
            normal_data.extend(normal.map(|value| scalar(value) as f32));
            indices.push(indices.len() as u32);
        }
        wire.push(mesh.positions.len() as f64);
        for position in &mesh.positions {
            wire.extend(position.map(scalar));
        }
        face_count = mesh.faces.len();
        wire.push(face_count as f64);
        for face in &mesh.faces {
            wire.extend(face.position_indices.map(f64::from));
            wire.extend(face.adjacent_face_indices.map(f64::from));
            wire.push(f64::from(face.winding));
            wire.push(f64::from(face.outline_open_edge));
        }
    } else {
        let data = field(g, n.compatibility(g)?, "rigidGeometry")?;
        let positions = arr(&data["positions"])?;
        let normals = arr(&data["normals"])?;
        let texcoords = arr(&data["texcoords"])?;
        let faces = arr(&data["faces"])?;
        for face in faces {
            for i in 0..3 {
                let pi = index(num(&face["positionIndices"][i])?, positions.len())?;
                let ti = index(num(&face["texcoordIndices"][i])?, texcoords.len())?;
                let uv = texcoords.get(ti).ok_or("Raw toon texcoord")?;
                let ni = index(num(&uv["normalIndex"])?, normals.len())?;
                vertices.extend(
                    resource_vec3(positions.get(pi).ok_or("Raw toon position")?)?.map(|v| v as f32),
                );
                vertices.extend([
                    crate::asset_resources::resource_number(&uv["u"]).ok_or("Raw toon U")? as f32,
                    crate::asset_resources::resource_number(&uv["v"]).ok_or("Raw toon V")? as f32,
                    1.,
                    1.,
                    1.,
                    1.,
                ]);
                normal_data.extend(
                    resource_vec3(normals.get(ni).ok_or("Raw toon normal")?)?.map(|v| v as f32),
                );
                indices.push(indices.len() as u32);
            }
        }
        wire.push(positions.len() as f64);
        for p in positions {
            wire.extend(resource_vec3(p)?);
        }
        face_count = faces.len();
        wire.push(face_count as f64);
        for face in faces {
            wire.extend(numbers(&face["positionIndices"])?);
            wire.extend(numbers(&face["adjacentFaceIndices"])?);
            wire.push(num(&face["winding"])?);
            wire.push(num(&face["outlineOpenEdge"])?);
        }
    }
    let geom = geometry_columns(
        model,
        Geometry {
            unculled_indices: None,
            skin: None,
            normals: normal_data.into(),
            dynamic: true,
            vertex_capacity: vertices.len() / 9,
            index_capacity: indices.len(),
            vertices: vertices.into(),
            indices: indices.into(),
        },
    )? as usize;
    let mat = raw_material(model, g, state, texture, reverse)?;
    let words = state.toon.toon_words()?;
    if words[0] != 1. || words[5] != 2. {
        return Err("Raw toon mode/key");
    }
    let m = &mut model.instance.materials[mat].values;
    m[3] = 0.;
    m[25] = 2.;
    m[26] = 1.;
    m[28] = f32::from_bits(words[3] as u32) as f64;
    m[29] = f32::from_bits(words[4] as u32) as f64;
    let mode = state.material.material_mode()?;
    if mode != 0.
        && !(mode == 2.
            && state.texture.texture_op()? == 1.
            && state.texture.texture_scalar()? == 1.
            && state.texture.alpha_controller(g)?.is_null())
    {
        return Err("Raw toon material mode");
    }
    let enabled = state.toon.toon_enabled()?;
    wire.extend(
        model.instance.geometries[geom]
            .indices
            .iter()
            .map(|v| *v as f64),
    );
    let color = |word: f64| {
        let word = word as u32;
        [
            ((word >> 16) & 255) as f64 / 255.,
            ((word >> 8) & 255) as f64 / 255.,
            (word & 255) as f64 / 255.,
            ((word >> 24) & 255) as f64 / 255.,
        ]
    };
    wire.extend(color(words[7]));
    wire.extend(color(words[8]));
    wire.push(if enabled { 1. } else { 0. });
    let width = f32::from_bits(0x3fb33333) as f64;
    let turn = f32::from_bits(0x40c90fda) as f64;
    let step = f32::from_bits(0x3d000000) as f64;
    let quarter = f32::from_bits(0x3fc90fd8) as f64;
    for first in 0..32 {
        let a = f(f(first as f64 * turn) * step);
        for second in 0..32 {
            let b = f(f(((second + 16) & 31) as f64 * turn) * step);
            let mut delta = f(b - a);
            if !(a > b) {
                delta = f(delta - turn);
            }
            let half = f(delta * 0.5);
            let reciprocal = f(1. / f(super::angle_cos(f(quarter - half.abs()))));
            let angle = f(a + half);
            let x = f(-f(f(super::angle_cos(angle)) * reciprocal) * width);
            let y = f(-f(f(super::angle_sin(angle)) * reciprocal) * width);
            wire.extend([
                x,
                y,
                if 16. >= f(f(x * x) + f(y * y)) {
                    1.
                } else {
                    0.
                },
            ]);
        }
    }
    let mut r = crate::actor_math::Reader { data: &wire, at: 0 };
    let outline = crate::actor_outline::Outline::read(&mut r)?;
    model.instance.geometries[geom].unculled_indices = Some(outline.source_indices.clone());
    let edge = if enabled {
        let id = geometry(model, &[0.; 9], &[0, 0, 0])? as usize;
        let g = &mut model.instance.geometries[id];
        g.dynamic = true;
        g.vertex_capacity = (face_count * 12).clamp(1, 65535);
        g.index_capacity = (face_count * 30).max(3);
        let mut m = [0.; 32];
        m[0] = -1.;
        m[2] = 1.;
        m[5] = 8.;
        m[7] = 1.;
        m[8] = 1.;
        m[9] = 1.;
        m[10..14].fill(1.);
        m[17] = 1.;
        m[18] = 1.;
        m[20] = 1.;
        m[21] = 5.;
        m[22] = 6.;
        m[23] = 4.;
        m[25] = 2.;
        m[26] = 2.;
        let material = material(model, &m)? as usize;
        crate::scene_budget::draw_growth(model.instance.draws.len(), 1)?;
        model.instance.draws.push(Draw {
            source: crate::world_scene::DrawSource::Scene(source),
            node,
            geometry: id,
            material,
            first: 0,
            count: 3,
            bias: n.sort_depth()? as f32,
            key_offset: 0.,
            sort_node: node,
            transparent: true,
            phase: 0,
            display_space_effect: false,
            hud_marker: None,
        });
        Some(id)
    } else {
        None
    };
    model.instance.edges.push(WorldEdge {
        source,
        node,
        body: geom,
        geometry: edge,
        outline,
    });
    Ok((geom, mat))
}
fn raw_material(
    model: &mut ModelParts<'_, impl AssetAccess>,
    g: &AssetGraph,
    state: &Properties,
    texture: f64,
    reverse: bool,
) -> R<usize> {
    let t = state.texture;
    let a = state.alpha;
    let m = state.material;
    let mode = m.material_mode()?;
    if ![0., 1., 2.].contains(&mode) {
        return Err("Raw material mode");
    }
    let diffuse = m.diffuse()? as u32;
    let emissive = m.emissive()? as u32;
    let mut v = [0.; 32];
    v[0..15].copy_from_slice(&[
        texture,
        if texture != -1. { 1. } else { 0. },
        t.texture_op()?,
        if mode == 2. { 1. } else { 0. },
        a.alpha_test_enable()?,
        a.compare()?,
        a.alpha_ref()? / 255.,
        1.,
        1.,
        1.,
        if mode == 2. {
            ((emissive >> 16) & 255) as f64 / 255.
        } else {
            1.
        },
        if mode == 2. {
            ((emissive >> 8) & 255) as f64 / 255.
        } else {
            1.
        },
        if mode == 2. {
            (emissive & 255) as f64 / 255.
        } else {
            1.
        },
        if mode == 2. {
            ((diffuse >> 24) & 255) as f64 / 255.
        } else {
            1.
        },
        0.,
    ]);
    v[7] = f(t.texture_scalar()?);
    v[8] = if v[7] == 1. {
        1.
    } else {
        (core::number_word(f(v[7] * 255.)) & 255) as f64 / 255.
    };
    v[17] = 1.;
    v[18] = 1.;
    v[20] = a.blend_enable()?;
    v[21] = if v[20] == 0. { 5. } else { a.src_blend()? };
    v[22] = if v[20] == 0. { 6. } else { a.dst_blend()? };
    v[23] = state.z.z_func()?;
    v[24] = state.z.z_write()?;
    v[25] = match state.back.cull()? as u32 {
        1 => 2.,
        2 => {
            if reverse {
                1.
            } else {
                0.
            }
        }
        3 => {
            if reverse {
                0.
            } else {
                1.
            }
        }
        _ => return Err("Raw material cull"),
    };
    let id = material(model, &v)? as usize;
    let _ = g;
    Ok(id)
}
pub(crate) fn raw_morph(
    g: &AssetGraph,
    value: SceneNode<'_>,
    geometry: usize,
    geometries: &mut [Geometry],
) -> R<Option<crate::actor_morph::Morph>> {
    use crate::asset_core_scene::ControllerSource;
    use openkart_resources::{asset_graph::TrackController, AssetField};
    let morph = match value.vertex_controller(g)? {
        ControllerSource::Native {
            id,
            controller: TrackController::Morph { clock, data },
        } => {
            if let Some(AssetField::Morph(morph)) = g.typed_field(data) {
                let mut targets = morph.targets();
                let count = targets.len();
                let first = targets.next().ok_or("Raw morph empty targets")?;
                let position = first.positions.is_some();
                let mut wire = vec![geometry as f64, f64::from(!position), count as f64];
                for target in std::iter::once(first).chain(targets) {
                    if target.has_normals || target.has_scalars {
                        return Err("Raw morph normal/scalar");
                    }
                    let controller = scalar_native(g, clock, target.keys, false, false)?;
                    append_morph_controller(&mut wire, &controller);
                    if position {
                        morph_target_words(
                            target.positions.ok_or("Raw scene array field")?,
                            &mut wire,
                        )?;
                    } else {
                        morph_target_words(target.uvs.ok_or("Raw scene array field")?, &mut wire)?;
                    }
                }
                let mut reader = crate::actor_math::Reader { data: &wire, at: 0 };
                return Ok(Some(crate::actor_morph::Morph::read(
                    &mut reader,
                    geometries,
                )?));
            }
            // Explicitly edited target data still follows the host wire shape.
            g.object(id)
                .ok_or("Asset graph object reference is dangling")?
        }
        ControllerSource::Edited(value) => value,
        _ => return Ok(None),
    };
    let has_morph = morph["kind"] == "morph-controller";
    if has_morph {
        let records = arr(field(g, morph, "data")?)?;
        if records.is_empty() {
            return Err("Raw morph empty targets");
        }
        let channel = if !records[0]["positions"].is_null() {
            0
        } else {
            1
        };
        let mut wire = vec![geometry as f64, channel as f64, records.len() as f64];
        for r in records {
            if !r["normals"].is_null() || !r["scalars"].is_null() {
                return Err("Raw morph normal/scalar");
            }
            let c = scalar(g, morph, Some(&r["keys"]), false)?;
            append_morph_controller(&mut wire, &c);
            let target = arr(&r[if channel == 0 { "positions" } else { "uvs" }])?;
            wire.push((target.len() * if channel == 0 { 3 } else { 2 }) as f64);
            for v in target {
                wire.extend(numbers(v)?);
            }
        }
        let mut r = crate::actor_math::Reader { data: &wire, at: 0 };
        return Ok(Some(crate::actor_morph::Morph::read(&mut r, geometries)?));
    }
    Ok(None)
}
fn append_morph_controller(wire: &mut Vec<f64>, c: &Controller) {
    wire.push((5 + c.state.len() + c.authored.len() + c.keys.len() * 4) as f64);
    wire.extend([
        c.base[0],
        c.base[1],
        c.base[2],
        c.kind as f64,
        c.keys.len() as f64,
    ]);
    wire.extend(c.state);
    wire.extend(c.authored);
    for key in &c.keys {
        wire.extend(*key);
    }
}

fn morph_target_words<const N: usize>(
    rows: &[[openkart_resources::ResourceFloat; N]],
    wire: &mut Vec<f64>,
) -> R<()> {
    wire.push((rows.len() * N) as f64);
    for word in rows.iter().flatten() {
        let value = f32::from_bits(word.0) as f64;
        if !value.is_finite() {
            return Err("Raw scene numeric field");
        }
        wire.push(value);
    }
    Ok(())
}

pub fn raw_source(
    world: &mut World,
    view: u32,
    asset: &ResourceAsset,
    parent: &[f64],
    bindings: &[f64],
) -> Result<u32, RuntimeError> {
    raw_source_impl(world, view, asset, parent, bindings, false)
}
pub fn live_source(
    world: &mut World,
    view: u32,
    asset: &ResourceAsset,
    parent: &[f64],
    bindings: &[f64],
) -> Result<u32, RuntimeError> {
    raw_source_impl(world, view, asset, parent, bindings, true)
}
// Raw-source binding rows: non-negative first columns are [node, texture]
// rows. Negative columns are control rows appended after them in canonical
// order:
//   [-3, scene_handle]                 borrowed resident scene
//   [-4, authority_source]             track draw projection header
//   [-5, authority_node]               retained authority node
//   [-6 - visual_node, authority_node] mirrored authority draw node
// The numeric tags are part of the renderer ABI; parsing validates ordering,
// finiteness and exact integer encoding before decoding.
const BINDING_BORROWED_SCENE: f64 = -3.;
const BINDING_PROJECTION_HEADER: f64 = -4.;
const BINDING_PROJECTION_RETAIN: f64 = -5.;
const BINDING_PROJECTION_MIRROR_BASE: f64 = -6.;

#[derive(Debug)]
struct ParsedSourceBindings<'a> {
    borrowed: Option<f64>,
    projection: &'a [f64],
}

fn parse_source_bindings(bindings: &[f64]) -> R<ParsedSourceBindings<'_>> {
    if bindings.len() % 2 != 0 {
        return Err("Raw source bindings");
    }
    let mut borrowed = None;
    let mut projection_start = None;
    for (index, row) in bindings.chunks_exact(2).enumerate() {
        if !row[0].is_finite() || !row[1].is_finite() {
            return Err("Raw source binding values");
        }
        let tag = row[0];
        if tag >= 0. {
            if borrowed.is_some() || projection_start.is_some() {
                return Err("Source binding row after control rows");
            }
            continue;
        }
        if tag == BINDING_BORROWED_SCENE {
            if projection_start.is_some() {
                return Err("Borrowed scene binding ordering");
            }
            if borrowed.replace(row[1]).is_some() {
                return Err("Duplicate borrowed scene binding");
            }
        } else if tag == BINDING_PROJECTION_HEADER {
            if projection_start.is_some() {
                return Err("Duplicate track projection header");
            }
            projection_start = Some(index * 2);
        } else if tag == BINDING_PROJECTION_RETAIN {
            if projection_start.is_none() {
                return Err("Track projection control before header");
            }
        } else if tag <= BINDING_PROJECTION_MIRROR_BASE {
            if projection_start.is_none() {
                return Err("Track projection control before header");
            }
            let visual = BINDING_PROJECTION_MIRROR_BASE - tag;
            if visual < 0. || visual.fract() != 0. {
                return Err("Track projection mirror tag");
            }
        } else {
            return Err("Unknown source binding control tag");
        }
    }
    Ok(ParsedSourceBindings {
        borrowed,
        projection: projection_start.map_or(&[], |start| &bindings[start..]),
    })
}

fn track_draw_projection(
    sources: &[Source],
    draws: &[Draw],
    count: usize,
    projection_rows: &[f64],
    visual_asset: bool,
) -> R<Option<TrackDrawProjection>> {
    if projection_rows.is_empty() {
        return Ok(None);
    }
    let mut rows = projection_rows.chunks_exact(2);
    let header = rows.next().ok_or("Track projection draw source")?;
    if header[0] != BINDING_PROJECTION_HEADER || !visual_asset {
        return Err("Track projection draw source");
    }
    let authority = index(header[1], sources.len())?;
    let authority_count = sources[authority].parents.len();
    if sources[authority].track_projection.is_some() {
        return Err("Track projection authority cannot be a draw projection");
    }
    let authority_draws: std::collections::BTreeSet<_> = draws
        .iter()
        .filter(|draw| draw.source.scene() == Some(authority))
        .map(|draw| draw.node)
        .collect();
    let mut retained = std::collections::BTreeSet::new();
    let mut suppressed = std::collections::BTreeSet::new();
    let mut mirrored = vec![None; count];
    let mut owners = std::collections::BTreeSet::new();
    for row in rows {
        let owner = index(row[1], authority_count)?;
        if !owners.insert(owner) {
            return Err("Duplicate track projection authority node");
        }
        if row[0] == BINDING_PROJECTION_RETAIN {
            retained.insert(owner);
        } else if row[0] <= BINDING_PROJECTION_MIRROR_BASE {
            let target = index(BINDING_PROJECTION_MIRROR_BASE - row[0], count)?;
            if mirrored[target].replace(owner).is_some() {
                return Err("Duplicate track projection draw node");
            }
            if !authority_draws.contains(&owner) {
                suppressed.insert(target);
            }
        } else {
            return Err("Track projection control tag");
        }
    }
    Ok(Some(TrackDrawProjection {
        authority,
        retained,
        mirrored,
        suppressed,
    }))
}

fn raw_source_impl(
    world: &mut World,
    view: u32,
    asset: &ResourceAsset,
    parent: &[f64],
    bindings: &[f64],
    live: bool,
) -> Result<u32, RuntimeError> {
    let parsed = parse_source_bindings(bindings).map_err(error)?;
    if parent.len() < 17
        || parent.len() > 145
        || parent.iter().any(|v| !v.is_finite())
    {
        return Err(error("Raw source bindings"));
    }
    let borrowed_handle = match parsed.borrowed {
        Some(handle) => {
            if !handle.is_finite()
                || handle < 0.
                || handle > u32::MAX as f64
                || handle.fract() != 0.
            {
                return Err(error("Raw borrowed scene handle"));
            }
            Some(handle as u32)
        }
        None => None,
    };
    let session = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale raw view"))?
        .session;
    simulation::validate(world, session)?;
    if live
        && super::model(world, view)?
            .instance
            .role
            .projection_parent()
            .is_some()
    {
        return Err(error("Projection view cannot admit live sources"));
    }
    if live && borrowed_handle.is_none() {
        return Err(error("Live source requires a resident scene"));
    }
    let existing_bank = borrowed_handle
        .and_then(|scene| crate::asset_core_scene::shared_bank(world, session, scene));
    if live && existing_bank.is_none() {
        return Err(error("Live source requires a resident callback bank"));
    }
    if !live
        && (super::model(world, view)?.view.sealed
            || !super::model(world, view)?.instance.actors.is_empty())
    {
        return Err(error("Raw resources sealed"));
    }
    let roots = parent[17..]
        .iter()
        .map(|id| {
            if *id >= 0. && *id <= 65535. && id.fract() == 0. {
                Ok(*id as u32)
            } else {
                Err("Raw root selection")
            }
        })
        .collect::<R<Vec<_>>>()
        .map_err(|m| error(&format!("raw scene compile: {m}")))?;
    let compiled =
        compile(&asset.graph, &roots).map_err(|m| error(&format!("raw scene compile: {m}")))?;
    let state = super::model(world, view)?;
    let projection = track_draw_projection(
        &state.instance.sources,
        &state.instance.draws,
        compiled.nodes.len(),
        parsed.projection,
        asset.graph.root["nativeTrackVisualOnly"] == true && !live,
    )
    .map_err(error)?;
    let pool_objects = compiled.objects.clone();
    let mut pooled_asset = cached_geometry_pool(world, &asset.graph, &pool_objects);
    let owner = if let Some(owner) = existing_bank {
        owner
    } else {
        let bank = crate::asset_core_scene::bank::Bank::new(&asset.graph, &compiled.nodes)
            .map_err(|m| error(&format!("raw scene compile: {m}")))?;
        crate::asset_core_scene::bank::create(world, bank)
    };
    let mut model = super::model_mut(world, view)?;
    let lease_start = model.assets.geometry_leases.len();
    let start = [
        model.instance.geometries.len(),
        model.instance.materials.len(),
        model.instance.sources.len(),
        model.instance.controllers.len(),
        model.instance.animations.len(),
        model.instance.draws.len(),
        model.instance.morphs.len(),
        model.instance.edges.len(),
    ];
    let mut created = None;
    let mut context = String::from("raw scene compile");
    let prepared = (|| {
        let g = &asset.graph;
        let nodes = &compiled.nodes;
        let count = nodes.len();
        if owner.node_count() != count {
            return Err("Borrowed callback bank shape");
        }
        let mut totals = [
            model.instance.controllers.len(),
            model.instance.animations.len(),
            model.instance.morphs.len(),
        ];
        let mut owners = std::collections::BTreeSet::new();
        for binding in model
            .instance
            .sources
            .iter()
            .filter_map(|source| source.bank.as_ref())
        {
            let ptr = std::sync::Arc::as_ptr(&binding.owner) as usize;
            if owners.insert(ptr) {
                let counts = binding.owner.counts();
                for i in 0..3 {
                    totals[i] += counts[i];
                }
            }
        }
        if owners.insert(std::sync::Arc::as_ptr(&owner) as usize) {
            let counts = owner.counts();
            for i in 0..3 {
                totals[i] += counts[i];
            }
        }
        if totals[0] > 16384 || totals[1] > 4096 || totals[2] > 4096 {
            return Err("Raw callback bank model budget");
        }
        let mut bank = crate::asset_core_scene::bank::Binding::new(owner, count);
        let source = model.instance.sources.len();
        let mut metadata = vec![0.; count * 5];
        let meta = &compiled.buffers[0].1;
        // Compile on a miss at the original geometry-pool position, after
        // Bank creation and callback budgets. Cache lookup cannot reorder
        // parse errors or allocate mesh columns before the old fences.
        if pooled_asset.is_none() {
            pooled_asset = Some(build_geometry_pool(&asset.graph, nodes)?);
        }
        let pooled = geometry_pool(&mut model, pooled_asset.as_ref().unwrap())?;
        let mut basic_materials = std::collections::BTreeMap::<(String, u64), usize>::new();
        for (i, n) in nodes.iter().enumerate() {
            let v = n.source;
            let range = compiled.ranges[i];
            context = format!(
                "node {} {} geom={} material={}",
                compiled.objects[i],
                v.name(),
                model.instance.geometries.len(),
                model.instance.materials.len()
            );
            let class = v.class().ok_or("Raw node class")?;
            let billboard = class == "ReBillboard";
            if billboard && !matches!(v.orientation_mode()? as u32, 1 | 3 | 4 | 5) {
                return Err("Raw billboard mode");
            }
            let binding = bindings
                .chunks_exact(2)
                .find(|b| b[0] == i as f64)
                .map_or(-1., |b| b[1]);
            let mut callbacks = 0.;
            if !v.matrix_only()
                && !v.skip_collection()
                && matches!(class, "ReTriList" | "ReTriStrip" | "ReToonRigid")
            {
                let (geom, mat) = if class == "ReToonRigid" {
                    raw_toon(&mut model, g, v, &n.state, source, i, binding, n.reverse)?
                } else {
                    let geom = if let Some(range) = pooled.get(&i) {
                        range.0
                    } else {
                        raw_geometry(&mut model, g, v)?
                    };
                    let key = (material_key(g, n)?, binding.to_bits());
                    let mat = if let Some(mat) = basic_materials.get(&key) {
                        *mat
                    } else {
                        let mat = raw_material(&mut model, g, &n.state, binding, n.reverse)?;
                        basic_materials.insert(key, mat);
                        mat
                    };
                    (geom, mat)
                };
                callbacks = meta[8 * count + i];
                bank.targets[i] = Some((geom, mat));
                crate::scene_budget::draw_growth(model.instance.draws.len(), 1)?;
                model.instance.draws.push(Draw {
                    source: crate::world_scene::DrawSource::Scene(source),
                    node: i,
                    geometry: geom,
                    material: mat,
                    first: pooled.get(&i).map_or(0, |range| range.1),
                    count: pooled.get(&i).map_or(
                        model.instance.geometries[geom].indices.len() as u32,
                        |range| range.2,
                    ),
                    bias: v.sort_depth()? as f32,
                    key_offset: if model.instance.materials[mat].values[20] != 0. {
                        -0.01
                    } else {
                        0.
                    },
                    sort_node: i,
                    transparent: model.instance.materials[mat].values[20] != 0.,
                    phase: 0,
                    display_space_effect: false,
                    hud_marker: None,
                });
                if class == "ReToonRigid"
                    && model
                        .instance
                        .edges
                        .last()
                        .is_some_and(|edge| edge.geometry.is_some())
                {
                    let len = model.instance.draws.len();
                    model.instance.draws.swap(len - 1, len - 2);
                }
            }

            let visibility = -1;
            if callbacks != meta[8 * count + i] {
                return Err("Raw core callback mismatch");
            }
            metadata[i] = n.parent as f64;
            metadata[count + i] = if v.enabled()? { 1. } else { 0. };
            metadata[2 * count + i] = visibility as f64;
            metadata[3 * count + i] = range[0];
            metadata[4 * count + i] = range[1];
        }
        Ok((compiled, metadata, bank))
    })();
    if let Some(pooled_asset) = &pooled_asset {
        remember_geometry_pool(world, &asset.graph, &pool_objects, pooled_asset);
    }
    let result = prepared.and_then(|(compiled, metadata, bank)| {
        let count = compiled.nodes.len();
        let meta = &compiled.buffers[0].1;
        let scene = (|| {
            if let Some(handle) = borrowed_handle {
                if core::scenes::matrix(world, handle, (count - 1) as u32).is_none()
                    || core::scenes::matrix(world, handle, count as u32).is_some()
                {
                    return Err("Raw borrowed scene shape");
                }
                let existing = core::buffer_in_world(world, 4, 0, handle, 0, count * 12, None)?;
                for i in 0..count {
                    if existing[i] != meta[i] || existing[8 * count + i] != meta[8 * count + i] {
                        return Err("Raw borrowed scene binding mismatch");
                    }
                }
                Ok(handle)
            } else {
                let scene = compiled.install(world)?;
                created = Some(scene);
                Ok(scene)
            }
        })()?;
        super::preparation::run(world, view, |model, scenes| {
            let source_id =
                super::source_internal(model, scene, &parent[..17], &metadata, live)? as usize;
            bank.publish_all(
                &mut scenes.banks,
                &mut model.instance.geometries,
                &mut model.instance.materials,
            )?;
            model.instance.sources[source_id].bank = Some(bank);
            model.instance.sources[source_id].track_projection = projection;
            if created.is_some() {
                model.instance.owned_scenes.push(scene);
            }
            if live {
                model.instance.live_sources.insert(source_id);
                model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
            }
            Ok::<_, &'static str>(if live { source_id as u32 } else { scene })
        })
    });
    if result.is_err() {
        if let Some(scene) = created {
            core::scenes::dispose(world, scene);
        }
        let model = super::get_model_mut(world, view).unwrap();
        model.assets.geometry_leases.truncate(lease_start);
        model.instance.geometries.truncate(start[0]);
        model.instance.materials.truncate(start[1]);
        model.instance.sources.truncate(start[2]);
        model.instance.controllers.truncate(start[3]);
        model.instance.animations.truncate(start[4]);
        model.instance.draws.truncate(start[5]);
        model.instance.morphs.truncate(start[6]);
        model.instance.edges.truncate(start[7]);
    }
    crate::asset_core_scene::bank::drain_retired(world);
    result.map_err(|message| error(&format!("{context}: {message}")))
}
// Optimization note (raw-scene-build): preserve authored traversal, original f32 key
// bytes and material branches in the existing scene/Port. Packed serde arenas,
// geometry sharing and native texture decode have gain NOT_MEASURED; require
// identity, rollback, PRS/billboard/morph and independent cold/CPU/GPU/pixel A/B.

#[derive(Default)]
struct DurationWalk {
    native: Vec<u64>,
    edited: std::collections::BTreeSet<usize>,
    links: Vec<openkart_resources::asset_graph::AnimationReference>,
}

impl DurationWalk {
    fn insert(&mut self, key: SceneIdentity) -> bool {
        // Object and field IDs have separate 16-bit namespaces. Edited values
        // retain pointer identity, even when they share identical contents.
        let bit = match key {
            SceneIdentity::Native(id) => usize::from(id) * 2,
            SceneIdentity::NativeField(id) => usize::from(id) * 2 + 1,
            SceneIdentity::Edited(ptr) => return self.edited.insert(ptr),
        };
        let word = bit / 64;
        if self.native.len() <= word {
            self.native.resize(word + 1, 0);
        }
        let mask = 1 << (bit % 64);
        let fresh = self.native[word] & mask == 0;
        self.native[word] |= mask;
        fresh
    }
}

fn duration(g: &AssetGraph, value: &Value, seen: &mut DurationWalk) -> R<f64> {
    if let Some(id) = object_reference(value) {
        return duration_object(g, id, seen);
    }
    if value.get("$object").is_none() && value.get("$objectValue").is_none() {
        if let Some(id) = value
            .get("$field")
            .or_else(|| value.get("$fieldValue"))
            .and_then(Value::as_u64)
            .and_then(|id| u16::try_from(id).ok())
        {
            return duration_field(g, id, seen);
        }
    }
    duration_resolved(g, g.resolve(value)?, seen)
}

fn duration_resolved(g: &AssetGraph, value: &Value, seen: &mut DurationWalk) -> R<f64> {
    if !value.is_object() && !value.is_array() {
        return Ok(0.);
    }
    if !seen.insert(SceneIdentity::Edited(value as *const Value as usize)) {
        return Ok(0.);
    }
    let mut result = g.resolve(&value["base"])?["stopTimeWord"]
        .as_f64()
        .unwrap_or(0.);
    match value {
        Value::Array(values) => {
            for child in values {
                result = result.max(duration(g, child, seen)?);
            }
        }
        Value::Object(values) => {
            for child in values.values() {
                result = result.max(duration(g, child, seen)?);
            }
        }
        _ => {}
    }
    Ok(result)
}
fn duration_object(g: &AssetGraph, id: u16, seen: &mut DurationWalk) -> R<f64> {
    use openkart_resources::asset_graph::AnimationReference;
    if !seen.insert(SceneIdentity::Native(id)) {
        return Ok(0.);
    }
    let start = seen.links.len();
    let Some(stop) = g.scene_duration_links(id, &mut seen.links) else {
        return duration_resolved(
            g,
            g.object(id)
                .ok_or("Asset graph object reference is dangling")?,
            seen,
        );
    };
    let mut end = f64::from(stop);
    for i in start..seen.links.len() {
        let child = match seen.links[i] {
            AnimationReference::Object(id) => duration_object(g, id, seen)?,
            AnimationReference::Field(id) => duration_field(g, id, seen)?,
        };
        end = end.max(child);
    }
    seen.links.truncate(start);
    Ok(end)
}

fn duration_field(g: &AssetGraph, id: u16, seen: &mut DurationWalk) -> R<f64> {
    use openkart_resources::AssetField;
    if !seen.insert(SceneIdentity::NativeField(id)) {
        return Ok(0.);
    }
    let field = g
        .typed_field(id)
        .ok_or("Asset graph field reference is dangling")?;
    match field {
        AssetField::Vertex(mesh) => match mesh.property_id() {
            Some(id) => duration_object(g, id, seen),
            None => Ok(0.),
        },
        AssetField::Morph(morph) => {
            let mut end = 0_f64;
            for target in morph.targets() {
                end = end.max(duration_field(g, target.keys, seen)?);
            }
            Ok(end)
        }
        AssetField::Data(value) => duration_resolved(g, value, seen),
        _ => Ok(0.),
    }
}

fn last_decoration_key(g: &AssetGraph, keys: SceneKeys<'_>, multiple: bool) -> R<f64> {
    let rows = keys.rows(g)?;
    Ok(if rows.len() > if multiple { 1 } else { 0 } {
        word(rows.last().unwrap().as_ref(), 0)? as f64
    } else {
        0.
    })
}

fn decoration_channel(g: &AssetGraph, controller: ControllerSource<'_>) -> R<f64> {
    use openkart_resources::{asset_graph::TrackController, AssetField};
    let value = match controller {
        ControllerSource::Native {
            controller:
                TrackController::Prs {
                    position,
                    rotation,
                    scale,
                    first_last_cache,
                    ..
                },
            ..
        } => {
            let mut end = 0_f64;
            for (index, key) in [position, rotation, scale].into_iter().enumerate() {
                if !SceneKeys::from_field(g, key)?.is_null() {
                    end = end.max(f64::from(first_last_cache[index * 2 + 1]));
                }
            }
            return Ok(end);
        }
        ControllerSource::Native {
            controller:
                TrackController::Scalar {
                    keys,
                    contributes_decoration_duration: true,
                    ..
                },
            ..
        } => {
            return last_decoration_key(g, SceneKeys::from_field(g, Some(keys))?, true);
        }
        ControllerSource::Native {
            id,
            controller: TrackController::Morph { data, .. },
        } => {
            if let Some(AssetField::Morph(morph)) = g.typed_field(data) {
                let mut end = 0_f64;
                for target in morph.targets() {
                    end = end.max(last_decoration_key(
                        g,
                        SceneKeys::from_field(g, Some(target.keys))?,
                        false,
                    )?);
                }
                return Ok(end);
            }
            g.object(id)
                .ok_or("Asset graph object reference is dangling")?
        }
        ControllerSource::Native { .. } | ControllerSource::Other(_) => return Ok(0.),
        ControllerSource::Edited(value) => value,
    };
    match value["kind"].as_str().unwrap_or("") {
        "prs" => {
            let cache = arr(&value["firstLastCache"])?;
            let mut end = 0_f64;
            for (index, key) in ["position", "rotation", "scale"].into_iter().enumerate() {
                if !SceneKeys::read(g, &value[key])?.is_null() {
                    end = end.max(num(&cache[index * 2 + 1])?);
                }
            }
            Ok(end)
        }
        "morph-controller" => {
            let mut end = 0_f64;
            for target in arr(field(g, value, "data")?)? {
                end = end.max(last_decoration_key(
                    g,
                    SceneKeys::read(g, &target["keys"])?,
                    false,
                )?);
            }
            Ok(end)
        }
        "visibility" | "float-controller" | "color-controller" => {
            last_decoration_key(g, SceneKeys::read(g, &value["keys"])?, true)
        }
        _ => Ok(0.),
    }
}

fn decoration_duration(g: &AssetGraph, node: SceneNode<'_>, equipped: bool) -> R<f64> {
    use openkart_resources::asset_graph::TrackController;
    let mut duration = 0_f64;
    if equipped {
        for i in [0, 1] {
            duration = duration.max(decoration_channel(g, node.controller(g, i)?)?);
        }
        duration = duration.max(decoration_channel(g, node.vertex_controller(g)?)?);
        let texture = node.property(g, 7)?;
        for controller in texture.decoration_uv(g)?.iter(g) {
            duration = duration.max(decoration_channel(g, controller?)?);
        }
        duration = duration.max(decoration_channel(g, texture.alpha_controller(g)?)?);
        let material = node.property(g, 6)?;
        for controller in material.decoration_colors(g)?.iter(g) {
            duration = duration.max(decoration_channel(g, controller?)?);
        }
    } else {
        match node.controller(g, 1)? {
            ControllerSource::Native {
                controller:
                    TrackController::Prs {
                        first_last_cache, ..
                    },
                ..
            } => {
                for value in first_last_cache {
                    duration = duration.max(f64::from(value));
                }
            }
            ControllerSource::Edited(prs) if prs["kind"] == "prs" => {
                for value in arr(&prs["firstLastCache"])? {
                    duration = duration.max(num(value)?);
                }
            }
            _ => {}
        }
    }
    for child in node.children(g)? {
        duration = duration.max(decoration_duration(g, child?, equipped)?);
    }
    Ok(duration)
}
/// Small texture/node binding manifest; raw geometry/controllers never leave Rust.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SceneManifest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    authored_camera: Option<Value>,
    decoration_duration: f64,
    duration: f64,
    equipped_aura_duration: f64,
    nodes: Vec<SceneBinding<'a>>,
    root_kind: &'a str,
    root_object: u16,
    textures: Vec<TextureBinding<'a>>,
    toon: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_projection_bindings: Option<bool>,
}

pub fn requirements(asset: &ResourceAsset) -> Result<String, RuntimeError> {
    let g = &asset.graph;
    let compiled = compile(g, &[]).map_err(error)?;
    let nodes = &compiled.nodes;
    let mut textures = vec![];
    let mut bindings = Vec::with_capacity(nodes.len());
    for (i, n) in nodes.iter().enumerate() {
        let class = n.source.class().unwrap_or("");
        bindings.push(compiled.binding(i, None));
        if !n.source.matrix_only()
            && !n.source.skip_collection()
            && matches!(class, "ReTriList" | "ReTriStrip" | "ReToonRigid")
        {
            textures.push(
                n.state
                    .texture_binding(g, i, class == "ReToonRigid")
                    .map_err(error)?,
            );
        }
    }
    scene_manifest(g, &compiled, bindings, textures).and_then(|value| {
        serde_json::to_string(&value).map_err(|_| error("Raw scene manifest serialization"))
    })
}

fn scene_manifest<'a>(
    g: &'a AssetGraph,
    compiled: &crate::asset_core_scene::Compiled,
    bindings: Vec<SceneBinding<'a>>,
    textures: Vec<TextureBinding<'a>>,
) -> Result<SceneManifest<'a>, RuntimeError> {
    let nodes = &compiled.nodes;
    let scene_root = nodes
        .first()
        .ok_or_else(|| error("Decoration scene root"))?
        .source;
    let root_kind = if g.root_course().is_some() {
        "track"
    } else if object_reference(&g.root["root"])
        .and_then(|id| g.track_node_view(id))
        .is_some()
    {
        "node"
    } else {
        g.resolve(&g.root["root"]).map_err(error)?["kind"]
            .as_str()
            .unwrap_or("")
    };
    let root_object = *compiled
        .objects
        .first()
        .ok_or_else(|| error("Decoration scene root"))?;
    let decoration_duration_ms = decoration_duration(g, scene_root, false).map_err(error)?;
    let equipped_aura_duration = decoration_duration(g, scene_root, true).map_err(error)?;
    let duration = duration(g, &g.root, &mut DurationWalk::default()).map_err(error)?;
    let authored_camera = if root_kind == "node" {
        first_authored_camera(compiled)
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| error("Raw scene camera serialization"))?
    } else {
        None
    };
    Ok(SceneManifest {
        authored_camera,
        decoration_duration: decoration_duration_ms,
        duration,
        equipped_aura_duration,
        nodes: bindings,
        root_kind,
        root_object,
        textures,
        toon: nodes
            .iter()
            .any(|n| n.source.class() == Some("ReToonRigid")),
        track_projection_bindings: (root_kind == "track").then_some(true),
    })
}

#[derive(serde::Serialize)]
struct AuthoredCamera {
    object: u16,
    #[serde(flatten)]
    optics: openkart_resources::asset_graph::CameraOptics,
}

fn first_authored_camera(compiled: &crate::asset_core_scene::Compiled) -> Option<AuthoredCamera> {
    // Compiled scene nodes follow the source's pre-order traversal. Keep the
    // first camera, including an unsupported one, as the former host walk did.
    let index = compiled
        .nodes
        .iter()
        .position(|node| node.source.class() == Some("ReCamera"))?;
    Some(AuthoredCamera {
        object: compiled.objects[index],
        optics: compiled.nodes[index].source.camera(),
    })
}

// Optimization note (raw-geometry-pool): preserve the original static triangle pool
// and per-node index ranges under the existing 256-resource/128MiB budgets.
// Shared graph/GPU arena caching can remove cold vector concatenation; gain
// NOT_MEASURED. Require morph isolation, normals, source IDs, culling/sort,
// original pooled draw ranges, growth/cleanup and actual-track GPU/pixel A/B.

#[cfg(test)]
mod source_binding_protocol_tests {
    use super::*;

    #[test]
    fn source_bindings_parse_structured_control_rows() {
        let rows = [0., 1., 2., -1., -3., 7., -4., 0., -5., 3., -7., 4.];
        let parsed = parse_source_bindings(&rows).unwrap();
        assert_eq!(parsed.borrowed, Some(7.));
        assert_eq!(parsed.projection, &[-4., 0., -5., 3., -7., 4.]);
        let structural_only = parse_source_bindings(&[0., 1., 2., -1.]).unwrap();
        assert_eq!(structural_only.borrowed, None);
        assert!(structural_only.projection.is_empty());
        let borrowed_only = parse_source_bindings(&[-3., 5.]).unwrap();
        assert_eq!(borrowed_only.borrowed, Some(5.));
        assert!(borrowed_only.projection.is_empty());
    }

    #[test]
    fn source_binding_protocol_rejects_malformed_or_out_of_order_rows() {
        for (rows, message) in [
            (vec![0., 1., -2., 0.], "Unknown source binding control tag"),
            (vec![0., 1., -3.5, 0.], "Unknown source binding control tag"),
            (vec![-4., 0., -6.5, 0.], "Track projection mirror tag"),
            (vec![0., 1., -5., 0.], "Track projection control before header"),
            (vec![-4., 0., -4., 0.], "Duplicate track projection header"),
            (vec![-4., 0., 0., 1.], "Source binding row after control rows"),
            (vec![-3., 7., 0., 1.], "Source binding row after control rows"),
            (vec![-3., 7., -4., 0., -3., 8.], "Borrowed scene binding ordering"),
            (vec![-3., 7., -3., 8.], "Duplicate borrowed scene binding"),
            (vec![0., f64::NAN], "Raw source binding values"),
            (vec![0., 1., 2.], "Raw source bindings"),
        ] {
            assert_eq!(parse_source_bindings(&rows).unwrap_err(), message, "{rows:?}");
        }
    }

    #[test]
    fn track_projection_rejects_non_visual_header_and_empty_rows() {
        assert!(track_draw_projection(&[], &[], 1, &[], true).unwrap().is_none());
        assert_eq!(
            track_draw_projection(&[], &[], 1, &[-4., 0.], false).err(),
            Some("Track projection draw source")
        );
        assert_eq!(
            track_draw_projection(&[], &[], 1, &[-4., 0.], true).err(),
            Some("Invalid map resource index")
        );
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn duration_visited_ids_do_not_alias_across_namespaces_or_bitset_growth() {
        let mut walk = DurationWalk::default();
        for id in [0, 31, 32, u16::MAX] {
            assert!(walk.insert(SceneIdentity::Native(id)));
            assert!(walk.insert(SceneIdentity::NativeField(id)));
            assert!(walk.insert(SceneIdentity::Edited(usize::from(id))));
        }
        for id in [u16::MAX, 32, 31, 0] {
            assert!(!walk.insert(SceneIdentity::Native(id)));
            assert!(!walk.insert(SceneIdentity::NativeField(id)));
            assert!(!walk.insert(SceneIdentity::Edited(usize::from(id))));
        }
    }

    #[test]
    fn canonical_pool_uses_graph_identity_selection_and_weak_lifetime() {
        let mut world = World::new();
        let graph = Arc::new(AssetGraph {
            root: serde_json::Value::Null,
            objects: Default::default(),
            fields: Default::default(),
            base: None,
            road_records: Default::default(),
        });
        let first = geometry_pool_asset(&mut world, &graph, &[], &[]).unwrap();
        let second = geometry_pool_asset(&mut world, &graph, &[], &[]).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let selected = geometry_pool_asset(&mut world, &graph, &[1], &[]).unwrap();
        assert!(!Arc::ptr_eq(&first, &selected));
        let equal_but_foreign = Arc::new(graph.as_ref().clone());
        let foreign = geometry_pool_asset(&mut world, &equal_but_foreign, &[], &[]).unwrap();
        assert!(!Arc::ptr_eq(&first, &foreign));
        let retired = Arc::downgrade(&first);
        drop(first);
        drop(second);
        assert!(
            retired.upgrade().is_none(),
            "the lookup index must own no asset lease"
        );
    }

    use std::collections::BTreeMap;
    fn element(name: &str) -> Value {
        json!({
            "kind":"node","className":"Relement","name":name,
            "position":[0.,0.,0.],"scale":[1.,1.,1.],
            "transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
            "serializedBoundsOverride":0.,"cullingTraversalMode":0.,"nodeEnabled":1.,
            "bounds0":{"min":[0.,0.,0.],"max":[0.,0.,0.]},
            "slots":[null,null,null,null,null,null,null,null,null,null,null],
            "children":[]
        })
    }
    fn manifest_of(graph: &AssetGraph) -> Value {
        let compiled = crate::asset_core_scene::compile(graph, &[]).unwrap();
        serde_json::to_value(super::scene_manifest(graph, &compiled, vec![], vec![]).unwrap())
            .unwrap()
    }
    #[test]
    fn manifest_names_the_compile_start_without_projecting_the_graph() {
        let node = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([(1, element("root"))]).into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let manifest = manifest_of(&node);
        assert_eq!(manifest["rootKind"], "node");
        assert_eq!(manifest["rootObject"], 1);
        assert!(
            manifest.get("objects").is_none(),
            "manifest must not carry the object graph"
        );
        let track = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([
                (
                    1,
                    json!({"kind":"track","scene":{"$objectValue":2},"trackObjects":[]}),
                ),
                (2, element("scene")),
            ])
            .into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let manifest = manifest_of(&track);
        assert_eq!(manifest["rootKind"], "track");
        assert_eq!(manifest["rootObject"], 2);
    }

    #[test]
    fn manifest_keeps_first_authored_camera_and_its_source_identity() {
        let mut root = element("root");
        root["children"] = json!([{"$objectValue":8},{"$objectValue":3}]);
        let mut first = element("first");
        first["className"] = json!("ReCamera");
        first["camera"] = json!({
            "projectionMode": 2,
            "fieldOfViewDegrees": 37.5,
            "nearClip": 0.125,
            "farClip": {"$float32": 0x7f800000_u32},
            "fieldOfViewController": {"$objectValue":18}
        });
        let mut second = element("second");
        second["className"] = json!("ReCamera");
        second["camera"] = json!({"projectionMode":0});
        let graph = AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            objects: BTreeMap::from([
                (1, root),
                (3, second),
                (8, first),
                (
                    18,
                    json!({"kind":"float-controller","base":{"stopTimeWord":0}}),
                ),
            ])
            .into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        assert_eq!(
            manifest_of(&graph)["authoredCamera"],
            json!({
                "object": 8,
                "projectionMode": 2,
                "fieldOfViewDegrees": 37.5,
                "nearClip": 0.125,
                "farClip": {"$float32": 0x7f800000_u32},
                "animatedOptics": true
            })
        );
    }
}

#[cfg(test)]
mod authored_geometry_tests {
    use super::*;
    #[test]
    fn authored_ieee_geometry_is_not_a_missing_or_invalid_semantic_number() {
        let graph = AssetGraph {
            root: Value::Null,
            objects: Default::default(),
            fields: Default::default(),
            base: None,
            road_records: Default::default(),
        };
        // P872 forest_I02 ShadowCollection@s16 stores this exact NaN word.
        let node = json!({"vertexData":{"positions":[[{"$float32":4290772992u32},2.,3.]],
            "uvs":[[[{"$float32":4290772992u32},0.5]]],"normals":[[0.,1.,{"$float32":4290772992u32}]],"indices":[0,0,0]}});
        let (vertices, normals, indices) = geometry_data(
            &graph,
            SceneNode::Edited {
                id: None,
                value: &node,
            },
        )
        .unwrap();
        assert!(vertices[0].is_nan());
        assert!(vertices[3].is_nan());
        assert!(normals[2].is_nan());
        assert_eq!(vertices[4], 0.5);
        assert_eq!(indices, [0, 0, 0]);
        assert!(crate::asset_core_scene::vec3(&node["vertexData"]["positions"][0]).is_err());
        let mut malformed = node.clone();
        malformed["vertexData"]["positions"][0][0] = Value::Null;
        assert!(geometry_data(
            &graph,
            SceneNode::Edited {
                id: None,
                value: &malformed
            }
        )
        .is_err());
    }
}

#[cfg(test)]
#[path = "era_visual_tests.rs"]
mod era_visual_tests;

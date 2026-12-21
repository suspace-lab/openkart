use super::SceneKeys;
use super::{arr, field, flt, num, numbers, resource_vec3, word, SceneNode};
use crate::asset::geometry::Geometry;
use crate::{asset_resources::AssetGraph, world_animation::Controller};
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

pub(crate) fn scalar_native(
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

pub(crate) fn scalar(
    g: &AssetGraph,
    c: &Value,
    keys: Option<&Value>,
    color: bool,
) -> R<Controller> {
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

pub(crate) fn pack_scalar(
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

pub(crate) fn triangle_indices(mut indices: Vec<u32>, strip: bool, count: usize) -> R<Vec<u32>> {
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
pub(crate) fn append_morph_controller(wire: &mut Vec<f64>, c: &Controller) {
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

pub(crate) fn morph_target_words<const N: usize>(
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

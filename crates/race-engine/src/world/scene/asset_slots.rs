use super::*;

pub fn geometry(
    model: &mut ModelParts<'_, impl AssetAccess>,
    vertices: &[f32],
    indices: &[u32],
) -> Result<u32, &'static str> {
    validate_geometry_layout(&model, vertices, indices)?;
    if vertices.iter().any(|v| !v.is_finite()) {
        return Err("Nonfinite host geometry");
    }
    register_geometry(
        model,
        Geometry {
            unculled_indices: None,
            skin: None,
            normals: vec![].into(),
            dynamic: false,
            vertex_capacity: vertices.len() / 9,
            index_capacity: indices.len(),
            vertices: vertices.to_vec().into(),
            indices: indices.to_vec().into(),
        },
    )
}
pub(crate) fn geometry_columns(
    model: &mut ModelParts<'_, impl AssetAccess>,
    value: Geometry,
) -> Result<u32, &'static str> {
    // Canonical source columns preserve authored IEEE payloads, including
    // the NaN shadow vertices in P872 forest_I02. Host-generated geometry
    // validates finite values at geometry(); both share every layout budget.
    validate_geometry_layout(&model, &value.vertices, &value.indices)?;
    register_geometry(model, value)
}
pub(crate) fn reserve_drift_geometry(
    model: &mut ModelParts<'_, impl AssetAccess>,
    skid: bool,
) -> Result<u32, &'static str> {
    // Each segment or particle emits two triangles with sequential indices.
    let capacity = if skid { 96 * (47 - 1) * 6 } else { 10 * 2 * 6 };
    if !geometry_budget(&model, capacity * 9, capacity) {
        return Err("Invalid resident geometry");
    }
    register_geometry(
        model,
        Geometry {
            unculled_indices: None,
            skin: None,
            normals: vec![].into(),
            dynamic: true,
            vertex_capacity: capacity,
            index_capacity: capacity,
            vertices: vec![].into(),
            indices: vec![].into(),
        },
    )
}
pub(crate) fn reserve_clip_geometry(
    model: &mut ModelParts<'_, impl AssetAccess>,
    effect: &str,
) -> Result<u32, &'static str> {
    use crate::process_fx::weather::{quad_indices, WEATHER_PARTICLE_CAPACITY};
    let (quads, strip_winding) = match effect {
        "weather" => (WEATHER_PARTICLE_CAPACITY, false),
        "lens" => (10, true),
        "tail" => (crate::lamp_fx::TAIL_VERTEX_CAPACITY / 4, true),
        _ => return Err("Unknown resident clip geometry"),
    };
    let vertex_capacity = quads * 4;
    let index_capacity = quads * 6;
    if !geometry_budget(&model, vertex_capacity * 9, index_capacity) {
        return Err("Invalid resident geometry");
    }
    register_geometry(
        model,
        Geometry {
            unculled_indices: None,
            skin: None,
            normals: vec![].into(),
            dynamic: true,
            vertex_capacity,
            index_capacity,
            vertices: vec![].into(),
            indices: quad_indices(quads, strip_winding)
                .collect::<Vec<_>>()
                .into(),
        },
    )
}
pub(crate) fn reserve_balloon_geometry(
    model: &mut ModelParts<'_, impl AssetAccess>,
) -> Result<u32, &'static str> {
    let vertex_capacity = 30;
    let indices = crate::process_fx::balloon_wire_indices().collect::<Vec<_>>();
    let index_capacity = indices.len();
    if !geometry_budget(&model, vertex_capacity * 9, index_capacity) {
        return Err("Invalid resident geometry");
    }
    let vertex = [0., 0., 0., 0., 0., 1., 1., 1., 1.];
    register_geometry(
        model,
        Geometry {
            unculled_indices: None,
            skin: None,
            normals: vec![0.; vertex_capacity * 3].into(),
            dynamic: true,
            vertex_capacity,
            index_capacity,
            vertices: vertex.repeat(vertex_capacity).into(),
            indices: indices.into(),
        },
    )
}
fn register_geometry(
    model: &mut ModelParts<'_, impl AssetAccess>,
    value: Geometry,
) -> Result<u32, &'static str> {
    let id = model.instance.geometries.len() as u32;
    model.instance.geometries.push(value);
    Ok(id)
}
fn validate_geometry_layout(
    model: &impl ModelRead,
    vertices: &[f32],
    indices: &[u32],
) -> Result<(), &'static str> {
    if !geometry_budget(model, vertices.len(), indices.len())
        || vertices.is_empty()
        || vertices.len() % 9 != 0
        || vertices.len() > 18_000_000
        || indices.is_empty()
        || indices.len() % 3 != 0
        || indices.len() > 6_000_000
        || indices.iter().any(|v| *v as usize >= vertices.len() / 9)
    {
        return Err("Invalid resident geometry");
    }
    Ok(())
}
fn geometry_budget(model: &impl ModelRead, vertices: usize, indices: usize) -> bool {
    let model = model.read();
    if model.instance.geometries.len() >= 4096 {
        return false;
    }
    let resident = model
        .instance
        .geometries
        .iter()
        .map(|g| {
            let vertices = g.vertices.len().max(g.vertex_capacity * 9);
            let indices = g.indices.len().max(g.index_capacity);
            (vertices as u64 + indices as u64) * 4
        })
        .sum::<u64>();
    resident + (vertices as u64 + indices as u64) * 4 <= 256 * 1024 * 1024
}

pub fn texture_data(layout: &[u32], data: &[u8]) -> Result<Texture, &'static str> {
    if layout.len() < 10
        || layout[0] > 3
        || layout[1] == 0
        || layout[2] == 0
        || layout[1] > 4096
        || layout[2] > 4096
        || layout[3] == 0
        || layout[3] > 13
        || layout.len() != 10 + layout[3] as usize * 3
        || data.len() > 64 * 1024 * 1024
        || ![1000, 1001, 1002].contains(&layout[4])
        || ![1000, 1001, 1002].contains(&layout[5])
        || !(1003..=1008).contains(&layout[6])
        || ![1003, 1006].contains(&layout[7])
        || layout[8] > 16
        || layout[9] > 3
    {
        return Err("Invalid texture descriptor");
    }
    let mut bytes = 0usize;
    for (level, mip) in layout[10..].chunks_exact(3).enumerate() {
        if mip[0] != (layout[1] >> level).max(1)
            || mip[1] != (layout[2] >> level).max(1)
            || level > layout[1].max(layout[2]).ilog2() as usize
        {
            return Err("Mip dimensions do not match base");
        }
        let count = if layout[0] == 0 {
            mip[0] as usize * mip[1] as usize * 4
        } else {
            mip[0].div_ceil(4) as usize
                * mip[1].div_ceil(4) as usize
                * if layout[0] == 1 { 8 } else { 16 }
        };
        if mip[2] as usize != count || mip[0] == 0 || mip[1] == 0 {
            return Err("Invalid mip descriptor");
        }
        bytes = bytes.checked_add(count).ok_or("Texture size overflow")?;
    }
    if bytes != data.len() {
        return Err("Texture payload mismatch");
    }
    Ok(Texture {
        borrowed_target: None,
        layout: layout.to_vec(),
        data: data.to_vec(),
    })
}
// An original eight-rider recording can request 558 slots in its main view.
// The byte limit remains independent of the number of small textures.
pub(super) const MAX_SCENE_TEXTURE_SLOTS: usize = 1024;
// Full grids admit effect materials for every rider into the same scene.
pub(super) const MAX_SCENE_MATERIALS: usize = 4096;

pub fn texture(model: &mut ModelMut<'_>, layout: &[u32], data: &[u8]) -> Result<u32, &'static str> {
    texture_with_candidate(model, layout, data, None)
}
pub fn target_texture(model: &mut ModelMut<'_>, image: u32) -> Result<u32, &'static str> {
    if image == 0 || model.assets.textures.len() >= MAX_SCENE_TEXTURE_SLOTS {
        return Err("Invalid borrowed target image");
    }
    let id = model.assets.textures.len() as u32;
    model.assets.textures.push(std::sync::Arc::new(Texture {
        borrowed_target: Some(image),
        layout: Vec::new(),
        data: Vec::new(),
    }));
    Ok(id)
}
/// Reallocation/resize changes identity, not scene animation or clocks. A new
/// generation requires complete preparation; old publications cannot ACK it.
pub fn rebind_target(
    world: &mut World,
    view: u32,
    slot: u32,
    image: u32,
) -> Result<(), RuntimeError> {
    let model = get_model(world, view).ok_or_else(|| error("Stale target borrower"))?;
    simulation::validate(world, model.session)?;
    let old = model
        .assets
        .textures
        .get(slot as usize)
        .and_then(|texture| texture.borrowed_target)
        .ok_or_else(|| error("Texture slot is not a borrowed target"))?;
    if image == 0 {
        return Err(error("Invalid borrowed target image"));
    }
    if old == image {
        return Ok(());
    }
    let generation = model
        .view
        .resource_generation
        .checked_add(1)
        .ok_or_else(|| error("Target resource generation exhausted"))?;
    let model = get_model_mut(world, view).unwrap();
    model.assets.textures[slot as usize] = std::sync::Arc::new(Texture {
        borrowed_target: Some(image),
        layout: Vec::new(),
        data: Vec::new(),
    });
    model.view.resource_generation = generation;
    Ok(())
}
pub(super) fn texture_with_candidate(
    model: &mut ModelMut<'_>,
    layout: &[u32],
    data: &[u8],
    candidate: Option<std::sync::Arc<Texture>>,
) -> Result<u32, &'static str> {
    if model.assets.textures.len() >= MAX_SCENE_TEXTURE_SLOTS
        || model
            .assets
            .textures
            .iter()
            .map(|t| t.data.len())
            .sum::<usize>()
            + data.len()
            > 512 * 1024 * 1024
    {
        return Err("Scene texture budget exceeded");
    }
    // This candidate came from one actual, still-live source map selected by a
    // host Texture identity/version. Equality is only a mutation guard for that
    // identity; different sources are never interned by content or hashes.
    let value = match candidate.filter(|value| value.layout == layout && value.data == data) {
        Some(value) => value,
        None => std::sync::Arc::new(texture_data(layout, data)?),
    };
    let id = model.assets.textures.len() as u32;
    model.assets.textures.push(value);
    Ok(id)
}
/// Cold resource derivation for a subset of draws. Validate the complete batch
/// before registering anything; sibling consumers keep the canonical slots.
pub(crate) fn derive_textures(
    model: &mut ModelMut<'_>,
    ids: &std::collections::BTreeSet<usize>,
    mut transform: impl FnMut(&mut Texture) -> Result<(), &'static str>,
) -> Result<BTreeMap<usize, usize>, &'static str> {
    let variants = ids
        .iter()
        .map(|id| {
            let mut value = model
                .texture(*id)
                .ok_or("Texture variant source missing")?
                .clone();
            if value.borrowed_target.is_some() {
                return Err("Borrowed target cannot become CPU pixels");
            }
            transform(&mut value)?;
            let value = texture_data(&value.layout, &value.data)?;
            Ok((*id, value))
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    if model.assets.textures.len() + variants.len() > MAX_SCENE_TEXTURE_SLOTS
        || model
            .assets
            .textures
            .iter()
            .map(|t| t.data.len())
            .sum::<usize>()
            + variants.iter().map(|(_, t)| t.data.len()).sum::<usize>()
            > 512 * 1024 * 1024
    {
        return Err("Texture variant budget");
    }
    let mut result = BTreeMap::new();
    for (source, value) in variants {
        let id = model.assets.textures.len();
        model.assets.textures.push(std::sync::Arc::new(value));
        result.insert(source, id);
    }
    if !result.is_empty() {
        model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
    }
    Ok(result)
}
pub fn shared_texture(
    world: &mut World,
    view: u32,
    source_view: u32,
    source_texture: u32,
    layout: &[u32],
    data: &[u8],
) -> Result<u32, RuntimeError> {
    // A stale numeric view or texture is rejected. The host weak source cache
    // checks its actual view lifetime before invoking this optional cold path.
    let candidate = texture_owner_candidate(model(world, source_view)?, source_texture as usize)
        .map_err(error)?;
    edit(world, view, |model| {
        texture_with_candidate(model, layout, data, candidate)
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn borrow_immutable_texture(
    world: &mut World, view: u32, source_view: u32, slot: u32,
) -> Result<u32, RuntimeError> {
    let source = model(world, source_view)?;
    if source.session != model(world, view)?.session {
        return Err(error("Foreign actor texture session"));
    }
    let texture = texture_owner_candidate(source, slot as usize).map_err(error)?
        .ok_or_else(|| error("Actor texture is not immutable"))?;
    edit(world, view, |model| {
        texture_with_candidate(model, &texture.layout, &texture.data, Some(texture.clone()))
    })
}
pub(super) fn texture_owner_candidate(
    source: ModelRef<'_>,
    index: usize,
) -> Result<Option<std::sync::Arc<Texture>>, &'static str> {
    let asset = source
        .assets
        .textures
        .get(index)
        .ok_or("Stale shared texture")?;
    Ok((asset.borrowed_target.is_none()
        && !source.instance.dynamic_textures.contains_key(&index)
        && !source.instance.texture_overrides.contains_key(&index))
    .then(|| asset.clone()))
}
pub fn material(
    model: &mut ModelParts<'_, impl AssetAccess>,
    values: &[f64],
) -> Result<u32, &'static str> {
    if values.iter().any(|v| !v.is_finite()) {
        return Err("Nonfinite host material");
    }
    material_columns(model, values)
}
/// Only the three immutable source-coordinate cells are IEEE attributes.
/// Binding identities, clocks, UV offsets and material state remain finite.
pub(crate) fn authored_coating_material(
    model: &mut ModelParts<'_, impl AssetAccess>,
    values: &[f64],
) -> Result<u32, &'static str> {
    if values.len() != 48
        || values
            .iter()
            .enumerate()
            .any(|(i, v)| !(34..37).contains(&i) && !v.is_finite())
    {
        return Err("Invalid authored coating descriptor");
    }
    material_columns(model, values)
}
fn material_columns(
    model: &mut ModelParts<'_, impl AssetAccess>,
    values: &[f64],
) -> Result<u32, &'static str> {
    if model.instance.materials.len() >= MAX_SCENE_MATERIALS {
        return Err("Scene material budget exceeded");
    }
    if ![32, 48].contains(&values.len())
        || ![0., 1.].contains(&values[1])
        || ![-2., -1.].contains(&values[0]) && (values[0] < 0. || values[0].fract() != 0.)
        || [3, 4, 14, 20, 24]
            .iter()
            .any(|i| ![0., 1.].contains(&values[*i]))
        || [5, 23].iter().any(|i| values[*i].fract() != 0.)
        || [21, 22]
            .iter()
            .any(|i| values[*i].fract() != 0. || !(1. ..=11.).contains(&values[*i]))
        || ![1., 4.].contains(&values[2])
        || !(1. ..=8.).contains(&values[5])
        || !(1. ..=8.).contains(&values[23])
        || ![0., 1., 2.].contains(&values[25])
    {
        return Err("Invalid map material");
    }
    if values[31] != 0. {
        let pair = values[31] as u32;
        if values[31].fract() != 0.
            || pair > 187
            || !(1..=11).contains(&(pair & 15))
            || !(1..=11).contains(&(pair >> 4))
        {
            return Err("Invalid separate alpha blend factors");
        }
    }
    if values[0] >= 0. {
        index(values[0], model.assets.textures.len())?;
    }
    let coating = if values.len() == 48 {
        if values[26] != 7.
            || values[0] < 0.
            || ![0., 1.].contains(&values[32])
            || ![0., 1.].contains(&values[33])
            || values[39] < 0.
            || values[39] > u32::MAX as f64
            || values[39].fract() != 0.
            || values[40] < 0.
            || values[40] > u32::MAX as f64
            || values[40].fract() != 0.
            || (values[39] != 0. && values[40] == 0.)
            || values[41..44]
                .iter()
                .any(|v| *v < -1. || *v > 4096. || v.fract() != 0.)
            || ((values[41] < 0.) != (values[42] < 0.))
            || (values[41] < 0. && values[43] >= 0.)
            || values[44] < 0.
            || values[44] > 255.
            || values[44].fract() != 0.
            || values[45..].iter().any(|v| *v != 0.)
        {
            return Err("Invalid coating material binding");
        }
        index(values[27], model.assets.textures.len())?;
        Some(values[32..48].try_into().unwrap())
    } else {
        if values[26] == 7. {
            return Err("Coating material descriptor missing");
        }
        if matches!(values[26], 8. | 9.) {
            if values[0] < 0. {
                return Err("Lightmap material requires explicit base texture");
            }
            if values[27] != -1. {
                index(values[27], model.assets.textures.len())?;
            }
        }
        None
    };
    let id = model.instance.materials.len() as u32;
    model.instance.materials.push(Material {
        values: values[..32].try_into().unwrap(),
        coating,
    });
    Ok(id)
}
pub fn source(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scene: u32,
    parent: &[f64],
    metadata: &[f64],
) -> Result<u32, &'static str> {
    source_internal(model, scene, parent, metadata, false)
}
pub(crate) fn source_internal(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scene: u32,
    parent: &[f64],
    metadata: &[f64],
    live: bool,
) -> Result<u32, &'static str> {
    // A view can borrow the admitted core scenes, including B01's 328 coin
    // states. Its source capacity must agree with the owning scene arena.
    if model.instance.sources.len() >= core::MAX_LIVE_SCENES {
        return Err("Map scene source budget");
    }
    if (!live && !model.instance.actors.is_empty())
        || parent.len() != 17
        || parent.iter().any(|v| !v.is_finite())
        || metadata.is_empty()
        || metadata.len() % 5 != 0
        || metadata.iter().any(|v| !v.is_finite())
        || ![0., 1.].contains(&parent[16])
        || model
            .instance
            .sources
            .iter()
            .any(|s| !s.retired && s.scene == scene)
    {
        return Err("Invalid map scene source");
    }
    let n = metadata.len() / 5;
    if n > 20000 || metadata[n..n * 2].iter().any(|v| ![0., 1.].contains(v)) {
        return Err("Invalid source enable flags");
    }
    let mut parents = Vec::with_capacity(n);
    let mut visibility = Vec::with_capacity(n);
    for i in 0..n {
        let p = metadata[i];
        if p.fract() != 0. || p < -1. || p >= i as f64 {
            return Err("Invalid map parent order");
        }
        parents.push(p as i32);
        let c = metadata[n * 2 + i];
        if c != -1. {
            index(c, model.instance.controllers.len())?;
        }
        visibility.push(c as i32);
    }
    let id = model.instance.sources.len() as u32;
    model.instance.sources.push(Source {
        bank: None,
        track_projection: None,
        scene,
        retired: false,
        visible: true,
        sample_hidden: false,
        sample_hidden_callbacks: false,
        placement_started_at: None,
        item_camera: None,
        frozen_publication: false,
        graphics_auto: false,
        parent: parent[..16].try_into().unwrap(),
        parent_inverse: parent_inverse::ParentInverse::default(),
        parents,
        enabled: metadata[n..n * 2].to_vec(),
        visibility,
        sky: parent[16] != 0.,
        sprite_world: None,
        ranges: (0..n)
            .map(|i| [metadata[3 * n + i], metadata[4 * n + i]])
            .collect(),
    });
    Ok(id)
}
pub fn controller(
    model: &mut ModelParts<'_, impl AssetAccess>,
    values: &[f64],
) -> Result<u32, &'static str> {
    if model.instance.controllers.len() >= 16384 {
        return Err("Controller budget");
    }
    let c = Controller::parse(values)?;
    let id = model.instance.controllers.len() as u32;
    model.instance.controllers.push(c);
    Ok(id)
}
/// External placement/visibility only; authored motion remains in SceneColumns.
/// Retirement revokes the callback bank before the loader releases its scene.
pub fn live_sources(world: &mut World, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
    let model = model(world, view)?;
    simulation::validate(world, model.session)?;
    if model.instance.role.projection_parent().is_some() || values.len() % 18 != 0 {
        return Err(error("Live source frame shape"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in values.chunks_exact(18) {
        let source = index(row[0], model.instance.sources.len()).map_err(error)?;
        if !model.instance.live_sources.contains(&source)
            || !seen.insert(source)
            || ![-1., 0., 1.].contains(&row[1])
            || row[2..].iter().any(|v| !v.is_finite())
            || model.instance.sources[source].retired
        {
            return Err(error("Invalid live source frame"));
        }
    }
    let model = get_native_model_mut(world, view).unwrap();
    for row in values.chunks_exact(18) {
        let source = &mut model.instance.sources[row[0] as usize];
        source.visible = row[1] == 1.;
        if row[1] == -1. {
            source.retired = true;
            source.bank = None;
        } else {
            source.parent.copy_from_slice(&row[2..18]);
        }
    }
    Ok(())
}
// Optimization note (live-scene-arena-compaction): retired draws/materials retain
// stable indices until race-view teardown, like event occurrence slots. Native
// scene/bank leases are revoked immediately. Compacting resource columns is
// NOT_MEASURED; preserve actor draw IDs, GPU generations and pending views first.

pub fn animation(
    model: &mut ModelParts<'_, impl AssetAccess>,
    values: &[f64],
) -> Result<(), &'static str> {
    if values.first() == Some(&-1.) {
        if values.len() < 6 || model.instance.morphs.len() >= 4096 {
            return Err("Scene morph descriptor");
        }
        let source = index(values[1], model.instance.sources.len())?;
        let node = index(values[2], model.instance.sources[source].parents.len())?;
        let mut reader = crate::actor_math::Reader {
            data: &values[3..],
            at: 0,
        };
        let morph = crate::actor_morph::Morph::read(&mut reader, &mut model.instance.geometries)?;
        if reader.at != values.len() - 3 {
            return Err("Trailing scene morph descriptor");
        }
        model.instance.morphs.push(WorldMorph {
            source,
            node,
            morph,
        });
        return Ok(());
    }
    if ![9, 17].contains(&values.len()) || model.instance.animations.len() >= 4096 {
        return Err("Animation descriptor");
    }
    let source = index(values[0], model.instance.sources.len())?;
    let node = index(values[1], model.instance.sources[source].parents.len())?;
    let material = index(values[2], model.instance.materials.len())?;
    let mut controllers = [-1; 10];
    for i in 0..if values.len() == 17 { 10 } else { 6 } {
        if values[3 + i] != -1. {
            controllers[i] = index(values[3 + i], model.instance.controllers.len())? as i32;
        }
    }
    model.instance.animations.push(Animation {
        source,
        node,
        material,
        controllers,
        colors: if values.len() == 17 {
            Some(std::array::from_fn(|i| core::number_word(values[13 + i])))
        } else {
            None
        },
    });
    Ok(())
}
pub fn draw(model: &mut ModelParts<'_, impl AssetAccess>, v: &[f64]) -> Result<(), &'static str> {
    if v.len() != 9 || v.iter().any(|v| !v.is_finite()) {
        return Err("Draw descriptor");
    }
    let source = index(v[0], model.instance.sources.len())?;
    let node = index(v[1], model.instance.sources[source].parents.len())?;
    let geometry = index(v[2], model.instance.geometries.len())?;
    let material = index(v[3], model.instance.materials.len())?;
    if v[4] < 0.
        || v[5] < 0.
        || v[4].fract() != 0.
        || v[5].fract() != 0.
        || v[4] + v[5] > model.instance.geometries[geometry].indices.len() as f64
        || v[5] as u32 % 3 != 0
        || ![0., 1.].contains(&v[7])
        || ![0., 1.].contains(&v[8])
        || (v[7] != 0.) != (model.instance.materials[material].values[20] != 0.)
    {
        return Err("Draw range");
    }
    crate::scene_budget::draw_growth(model.instance.draws.len(), 1)?;
    model.view.public_draws.push(model.instance.draws.len());
    model.instance.draws.push(Draw {
        source: crate::world_scene::DrawSource::Scene(source),
        node,
        geometry,
        material,
        first: v[4] as u32,
        count: v[5] as u32,
        bias: v[6] as f32,
        key_offset: if v[7] != 0. { -0.01 } else { 0. },
        sort_node: node,
        transparent: v[7] != 0.,
        phase: v[8] as u32,
        display_space_effect: false,
        hud_marker: None,
    });
    Ok(())
}
/// Host draw IDs index explicit map_draw records; raw assets own additional
/// resident draws and must not shift those cold resource bindings.
pub fn draw_binding(
    model: &impl ModelRead,
    value: f64,
    geometry: usize,
) -> Result<usize, &'static str> {
    let model = model.read();
    let public = index(value, model.view.public_draws.len())?;
    let draw = model.view.public_draws[public];
    if model.instance.draws[draw].geometry != geometry {
        return Err("Draw geometry binding");
    };
    Ok(draw)
}

//! Published output leases cross extraction; GPU work belongs to Render Prepare.
//!
//! The packet contains no actor/controller/physics owners. Large geometry, skin,
//! texture and view columns are short-lived Arc leases. Prepare releases them
//! before another Main World update, so an ordinary next-frame write retains its
//! existing allocation rather than copying merely to satisfy the render stage.
use super::{
    ownership::RenderInstance, AssetColumns, Draw, Geometry, Handles, Material, Model, RenderScene,
    SceneAssets, SceneInstance, ViewPacket,
};
use crate::gpu_publication::{Publication, Token};
use bevy::{
    prelude::*,
    render::{
        mesh::{
            allocator::{MeshAllocator, MeshAllocatorSettings},
            RenderMesh,
        },
        render_asset::{
            ExtractedAssets, RenderAssetBytesPerFrame, RenderAssetBytesPerFrameLimiter,
            RenderAssets,
        },
        renderer::{RenderAdapter, RenderDevice, RenderQueue},
        sync_world::{MainEntity, RenderEntity, SyncToRenderWorld},
        texture::GpuImage,
        Extract,
    },
};
use std::{collections::BTreeMap, sync::Arc};

/// Empty sentinels are shared with the recycled packet. Releasing published
/// columns needs no new Arc allocations and never mutates a leased column.
struct EmptyViewColumns {
    materials: AssetColumns<Material>,
    draws: AssetColumns<Draw>,
    uniforms: AssetColumns<f32>,
    draw_world: AssetColumns<[f64; 16]>,
    draw_client: AssetColumns<[f64; 16]>,
    coating_world: AssetColumns<[f64; 16]>,
    order: AssetColumns<usize>,
    flips: AssetColumns<bool>,
    toon_tints: AssetColumns<[f32; 4]>,
}
struct RenderPacket {
    #[cfg(target_os = "macos")]
    panel_keys: std::collections::BTreeSet<[u32; 14]>,
    depth16: bool,
    assets: SceneAssets,
    view: ViewPacket,
    empty: EmptyViewColumns,
    geometries: Vec<Geometry>,
    materials: AssetColumns<Material>,
    draws: AssetColumns<Draw>,
    source_count: usize,
    gpu_skin: bool,
    specialize_shaders: bool,
    specialize_fog: bool,
    toon_texture: Option<usize>,
    dynamic_textures: BTreeMap<usize, u64>,
    texture_overrides: BTreeMap<usize, Arc<super::Texture>>,
    blur: Option<super::blur_owner::Blur>,
    drift_pbr: Option<Arc<super::drift_pbr_owner::DriftPbrConfig>>,
    #[cfg(feature = "diagnostics")]
    diagnostic_snapshot: bool,
}
impl Default for RenderPacket {
    fn default() -> Self {
        let view = ViewPacket::default();
        let empty = EmptyViewColumns {
            materials: AssetColumns::default(),
            draws: AssetColumns::default(),
            uniforms: view.uniforms.clone(),
            draw_world: view.draw_world.clone(),
            draw_client: view.draw_client.clone(),
            coating_world: view.coating_world.clone(),
            order: view.order.clone(),
            flips: view.flips.clone(),
            toon_tints: view.toon_tints.clone(),
        };
        let materials = empty.materials.clone();
        let draws = empty.draws.clone();
        Self {
            #[cfg(target_os = "macos")]
            panel_keys: Default::default(),
            assets: SceneAssets::default(),
            view,
            empty,
            geometries: Vec::new(),
            materials,
            draws,
            source_count: 0,
            depth16: false,
            gpu_skin: false,
            specialize_shaders: false,
            specialize_fog: false,
            toon_texture: None,
            dynamic_textures: BTreeMap::new(),
            texture_overrides: BTreeMap::new(),
            blur: None,
            drift_pbr: None,
            #[cfg(feature = "diagnostics")]
            diagnostic_snapshot: false,
        }
    }
}
impl RenderPacket {
    #[cfg(target_os = "macos")]
    fn add_panel_pipelines(&mut self, panel: &SceneInstance) {
        if panel.role != super::ViewRole::HudScene || panel.gpu_skin || panel.drift_pbr.is_some() {
            return;
        }
        for draw in panel.draws.iter() {
            if let Some(mat) = panel.materials.get(draw.material) {
                self.panel_keys.extend(crate::world_gpu::panel_keys(
                    &mat.values,
                    panel.specialize_shaders,
                    panel.depth16,
                ));
            }
        }
    }

    fn capture(
        &mut self,
        assets: &SceneAssets,
        instance: &SceneInstance,
        view: &ViewPacket,
        required: crate::gpu_publication::Domains,
    ) {
        #[cfg(feature = "diagnostics")]
        let _capture_trace = crate::diagnostics::span(37);
        self.assets.textures.clone_from(&assets.textures);
        self.assets
            .geometry_leases
            .clone_from(&assets.geometry_leases);
        self.assets.force_rgba = assets.force_rgba;
        // Only the published fields actually consumed by GpuWorld cross this
        // boundary. Keys, callback scratch and all gameplay owners stay in Main.
        self.view.prepared_time = view.prepared_time;
        self.view.resource_generation = view.resource_generation;
        self.view.revision = view.revision;
        self.view.sealed = view.sealed;
        self.view.viewport = view.viewport;
        self.view.camera_world = view.camera_world;
        self.view.uniforms = view.uniforms.clone();
        self.view.draw_world = view.draw_world.clone();
        self.view.draw_client = view.draw_client.clone();
        self.view.coating_world = view.coating_world.clone();
        self.view.order = view.order.clone();
        self.view.flips = view.flips.clone();
        self.view.toon_tints = view.toon_tints.clone();
        self.geometries.clear();
        if required.intersects(
            crate::gpu_publication::Domains::GEOMETRY | crate::gpu_publication::Domains::PALETTE,
        ) {
            self.geometries.extend_from_slice(&instance.geometries);
        }
        self.materials = self.empty.materials.clone();
        if required.intersects(crate::gpu_publication::Domains::UNIFORMS) {
            self.materials = instance.materials.clone();
        }
        self.draws = self.empty.draws.clone();
        if required.intersects(
            crate::gpu_publication::Domains::GEOMETRY
                | crate::gpu_publication::Domains::ORDER
                | crate::gpu_publication::Domains::UNIFORMS,
        ) {
            self.draws = instance.draws.clone();
        }
        self.source_count = instance.sources.len();
        self.depth16 = instance.depth16;
        self.gpu_skin = instance.gpu_skin;
        self.specialize_shaders = instance.specialize_shaders;
        self.specialize_fog = instance.specialize_fog;
        self.toon_texture = instance.toon_texture;
        self.dynamic_textures.clear();
        self.texture_overrides.clear();
        if required.intersects(crate::gpu_publication::Domains::TEXTURE) {
            self.dynamic_textures.clone_from(&instance.dynamic_textures);
            self.texture_overrides
                .clone_from(&instance.texture_overrides);
        }
        self.blur.clone_from(&instance.blur);
        self.drift_pbr.clone_from(&instance.drift_pbr);
        #[cfg(feature = "diagnostics")]
        {
            self.diagnostic_snapshot = true;
            crate::diagnostics::extraction_snapshot(0, false, self.diagnostic_counts());
        }
    }
    fn scene(&self) -> RenderScene<'_> {
        RenderScene {
            assets: &self.assets,
            view: &self.view,
            instance: RenderInstance {
                depth16: self.depth16,
                geometries: &self.geometries,
                materials: &self.materials,
                draws: &self.draws,
                source_count: self.source_count,
                gpu_skin: self.gpu_skin,
                specialize_shaders: self.specialize_shaders,
                specialize_fog: self.specialize_fog,
                toon_texture: self.toon_texture,
                dynamic_textures: &self.dynamic_textures,
                texture_overrides: &self.texture_overrides,
                blur: self.blur.as_ref(),
                drift_pbr: self.drift_pbr.as_ref(),
            },
        }
    }
    fn release(&mut self) {
        #[cfg(feature = "diagnostics")]
        let _release_trace = crate::diagnostics::span(38);
        #[cfg(feature = "diagnostics")]
        if self.diagnostic_snapshot {
            let mut counts = self.diagnostic_counts();
            // Release records only the exact leases/entries being dropped;
            // descriptors are not copied again merely because they are cleared.
            counts[3..].fill(0);
            crate::diagnostics::extraction_snapshot(0, true, counts);
            self.diagnostic_snapshot = false;
        }
        self.assets.textures.clear();
        #[cfg(target_os = "macos")]
        self.panel_keys.clear();
        self.assets.geometry_leases.clear();
        self.geometries.clear();
        self.materials = self.empty.materials.clone();
        self.draws = self.empty.draws.clone();
        self.dynamic_textures.clear();
        self.texture_overrides.clear();
        self.blur = None;
        self.drift_pbr = None;
        self.view.uniforms = self.empty.uniforms.clone();
        self.view.draw_world = self.empty.draw_world.clone();
        self.view.draw_client = self.empty.draw_client.clone();
        self.view.coating_world = self.empty.coating_world.clone();
        self.view.order = self.empty.order.clone();
        self.view.flips = self.empty.flips.clone();
        self.view.toon_tints = self.empty.toon_tints.clone();
    }
    #[cfg(feature = "diagnostics")]
    fn diagnostic_counts(&self) -> [u64; 8] {
        let mut columns = 9u64;
        // Elements mean each Vec's typed entries. A mat4 row counts once, not
        // 16 scalars; these are retained payload entries, never copied bytes.
        let mut elements = (self.view.uniforms.len()
            + self.view.draw_world.len()
            + self.view.draw_client.len()
            + self.view.coating_world.len()
            + self.view.order.len()
            + self.view.flips.len()
            + self.view.toon_tints.len()
            + self.materials.len()
            + self.draws.len()) as u64;
        for geometry in &self.geometries {
            columns += 3;
            elements +=
                (geometry.vertices.len() + geometry.normals.len() + geometry.indices.len()) as u64;
            if let Some(skin) = &geometry.skin {
                columns += 2;
                elements += (skin.rest.len() + skin.palette.len()) as u64;
            }
        }
        [
            columns,
            elements,
            (self.assets.textures.len()
                + self.assets.geometry_leases.len()
                + self.texture_overrides.len()) as u64,
            self.geometries.len() as u64,
            0, // Material descriptors are leased columns, no by-value rows.
            0, // Draw descriptors are leased columns, no by-value rows.
            // Map entries and optional blur descriptors only. Scalar header
            // assignments and private arrays inside Blur are not broken down.
            (self.dynamic_textures.len()
                + self.texture_overrides.len()
                + usize::from(self.blur.is_some())) as u64,
            0,
        ]
    }
}
/// Frame-local route from a Port handle to the actual synchronized render view.
#[derive(Clone, Copy)]
pub(crate) struct PreparedView {
    pub(crate) view: u32,
    pub(crate) main: Entity,
    pub(crate) render: Entity,
    pub(crate) publication: Option<Publication>,
    pub(crate) token: Token,
}
struct ExtractedView {
    view: PreparedView,
    requested_phases: u8,
    packet: Option<RenderPacket>,
}

pub(crate) fn rendered_view(views: &[PreparedView], view: u32) -> Option<PreparedView> {
    views
        .binary_search_by_key(&view, |row| row.view)
        .ok()
        .map(|index| views[index])
}

/// Called in Main before Bevy synchronizes entities. This also enrolls Model
/// entities that already existed in the cold App before RenderPlugin install.
pub(crate) fn sync_views(
    mut commands: Commands,
    views: Query<Entity, (With<Model>, Without<SyncToRenderWorld>)>,
) {
    for entity in &views {
        commands.entity(entity).insert(SyncToRenderWorld);
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedViews {
    selected: Vec<(u32, u8)>,
    ready: Vec<ExtractedView>,
    recycled: Vec<RenderPacket>,
    prepared: Vec<PreparedView>,
    sealed: bool,
    generation: u64,
    failure: Option<&'static str>,
    extractions: u64,
    preparations: u64,
    captures: u64,
    reused: u64,
}
impl ExtractedViews {
    fn release_pending(&mut self) {
        for work in self.ready.drain(..) {
            if let Some(mut packet) = work.packet {
                packet.release();
                self.recycled.push(packet);
            }
        }
    }
    pub(crate) fn failure(&self) -> Option<&'static str> {
        self.failure
    }
    pub(crate) fn prepared(&self, generation: u64) -> Option<&[PreparedView]> {
        (self.sealed && self.failure.is_none() && self.generation == generation)
            .then_some(self.prepared.as_slice())
    }
    #[cfg(test)]
    pub(crate) fn inject_prepared_for_test(&mut self, generation: u64, view: PreparedView) {
        self.generation = generation;
        self.sealed = true;
        self.prepared.push(view);
    }
    pub(crate) fn clear_prepared(&mut self) {
        self.sealed = false;
        self.prepared.clear();
    }
    pub(crate) fn stats(&self) -> serde_json::Value {
        serde_json::json!({"schema":1,"extractions":self.extractions,
            "preparations":self.preparations,"capturedPackets":self.captures,
            "residentReuses":self.reused,"pendingPackets":self.ready.len(),
            "retainedOutputLeases":self.ready.iter().filter(|work|work.packet.is_some()).count(),
            "failed":self.failure.is_some(),
            "scope":"Extract captures published output leases only; Render Prepare owns all GpuWorld creation/update. Recycled packets retain capacity, not asset/view leases."})
    }
}

pub(crate) fn extract(
    model_rows: Extract<
        Query<(
            &Model,
            &RenderEntity,
            &SceneAssets,
            &SceneInstance,
            &ViewPacket,
        )>,
    >,
    #[cfg(target_os = "macos")] panels: Extract<Option<Res<crate::panel_scene::Panels>>>,
    render_views: Query<(&MainEntity, Option<&crate::world_gpu::GpuWorld>)>,
    publications: Extract<Res<crate::gpu_publication::Queue>>,
    handles: Extract<Res<Handles>>,
    budget: Extract<Res<RenderAssetBytesPerFrame>>,
    port: Res<crate::render_port::Port>,
    state: Res<crate::DrawState>,
    mut extracted: ResMut<ExtractedViews>,
) {
    extracted.release_pending();
    extracted.clear_prepared();
    extracted.failure = None;
    extracted.extractions = extracted.extractions.wrapping_add(1);
    extracted.generation = state.gpu_generation;
    // EngineFrame returns an exact synchronous acceptance result. Splitting an
    // admitted frame over Bevy's optional upload budget would mix transaction
    // lifetimes. Default unlimited is deliberate; reject a changed policy
    // before staging any source, rather than starving or ACKing half a view.
    if budget.max_bytes.is_some() {
        extracted.failure =
            Some("Native publication requires an unlimited asset preparation transaction");
        return;
    }
    let active = handles.active;
    crate::world_selection::select(&mut extracted.selected, port.draw_phases(), active);
    // Keep the existing stable selected order. This local vector lends only the
    // index list; output leases are returned to the resource before Extract ends.
    let selected = std::mem::take(&mut extracted.selected);
    for (view, requested_phases) in selected.iter().copied() {
        let Some(&entity) = handles.models.get(&view) else {
            continue;
        };
        let Ok((_model, render_entity, assets, instance, packet)) = model_rows.get(entity) else {
            extracted.failure = Some("Native view is missing its Bevy render entity");
            break;
        };
        let Ok((main, gpu)) = render_views.get(render_entity.id()) else {
            extracted.failure = Some("Native view is missing in the Render World");
            break;
        };
        if main.id() != entity {
            extracted.failure = Some("Native render view owner mismatch");
            break;
        }
        if !packet.sealed {
            continue;
        }
        let token = Token {
            revision: packet.revision,
            resource_generation: packet.resource_generation,
        };
        let publication = publications.pending_publication(entity);
        let gpu = gpu.filter(|gpu| {
            gpu.gpu_generation == state.gpu_generation
                && gpu.resource_generation == token.resource_generation
        });
        let snapshot = if gpu.is_some_and(|gpu| !gpu.needs_prepare(state.gpu_generation, token)) {
            if publication.is_none() {
                extracted.reused = extracted.reused.wrapping_add(1);
            }
            None
        } else {
            let mut snapshot = extracted.recycled.pop().unwrap_or_default();
            let required = gpu.map_or(crate::gpu_publication::Domains::ALL, |gpu| {
                gpu.required_domains(state.gpu_generation, token, publication)
            });
            snapshot.capture(assets, instance, packet, required);
            // HUD portraits also set race_enabled. Only a cold, drawn race
            // world should pin hidden dashboard pipelines for its session.
            #[cfg(target_os = "macos")]
            if gpu.is_none()
                && requested_phases != 0
                && instance.race_enabled
                && instance.role == super::ViewRole::World
            {
                if let Some(panels) = panels.as_deref() {
                    for id in panels.views(_model.session) {
                        // Already selected panels prepare their own keys.
                        if selected
                            .binary_search_by_key(&id, |&(view, _)| view)
                            .is_ok()
                        {
                            continue;
                        }
                        let Some(&entity) = handles.models.get(&id) else {
                            continue;
                        };
                        let Ok((owner, _, _, panel, _)) = model_rows.get(entity) else {
                            continue;
                        };
                        if owner.session == _model.session {
                            snapshot.add_panel_pipelines(panel);
                        }
                    }
                }
            }
            extracted.captures = extracted.captures.wrapping_add(1);
            Some(snapshot)
        };
        extracted.ready.push(ExtractedView {
            view: PreparedView {
                view,
                main: entity,
                render: render_entity.id(),
                publication,
                token,
            },
            requested_phases,
            packet: snapshot,
        });
    }
    extracted.selected = selected;
}

/// Run after deferred extraction commands have installed the standard tables,
/// before MeshAllocator / RenderAsset preparation. No second App update.
pub(crate) fn stage_facilities(
    device: Res<RenderDevice>,
    settings: Res<MeshAllocatorSettings>,
    limiter: Res<RenderAssetBytesPerFrameLimiter>,
    render_views: Query<&crate::world_gpu::GpuWorld>,
    mut extracted: ResMut<ExtractedViews>,
    mut state: ResMut<crate::DrawState>,
    mut meshes: ResMut<ExtractedAssets<RenderMesh>>,
    mut images: ResMut<ExtractedAssets<GpuImage>>,
) {
    state.scene_assets.collect_unused(&mut meshes, &mut images);
    if extracted.failure.is_some() {
        return;
    }
    if extracted.generation != state.gpu_generation {
        extracted.failure = Some("Stale extracted GPU generation before source staging");
        return;
    }
    if limiter.max_bytes.is_some() {
        extracted.failure =
            Some("Native publication cannot split standard preparation over upload budgets");
        return;
    }
    // Fixed slabs do not invoke Bevy's internal grow/copy Queue.submit path.
    // Filled slabs allocate a new slab; large meshes get dedicated buffers.
    if !crate::world_gpu::fixed_mesh_allocator_policy(&settings) {
        extracted.failure =
            Some("Native MeshAllocator requires fixed slabs within the single submission contract");
        return;
    }
    let generation = state.gpu_generation;
    for index in 0..extracted.ready.len() {
        let work = &extracted.ready[index];
        let fresh = render_views.get(work.view.render).ok().is_none_or(|gpu| {
            gpu.resource_generation != work.view.token.resource_generation
                || gpu.gpu_generation != generation
        });
        if !fresh {
            continue;
        }
        let Some(packet) = work.packet.as_ref() else {
            extracted.failure = Some("Missing native source packet for GPU rebuild");
            break;
        };
        if let Err(error) = state.scene_assets.stage_facilities(
            work.view.view,
            &packet.scene(),
            generation,
            device.features(),
            &mut meshes,
            &mut images,
        ) {
            extracted.failure = Some(error);
            break;
        }
    }
    if extracted.failure.is_some() {
        state.scene_assets.finish_staging();
        // Cancel extracted sources before the standard allocator sees them.
        state.scene_assets.collect_unused(&mut meshes, &mut images);
    }
}

pub(crate) fn prepare(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    adapter: Res<RenderAdapter>,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
    images: Res<RenderAssets<GpuImage>>,
    port: Option<Res<crate::render_port::Port>>,
    phase_draw: Res<crate::world_gpu::PhaseDrawFunction>,
    mut render_views: Query<&mut crate::world_gpu::GpuWorld>,
    mut extracted: ResMut<ExtractedViews>,
    mut state: ResMut<crate::DrawState>,
) {
    #[cfg(feature = "diagnostics")]
    let _trace = crate::diagnostics::span(13);
    extracted.preparations = extracted.preparations.wrapping_add(1);
    #[cfg(target_os = "macos")]
    state
        .scene_assets
        .uploads
        .get_mut()
        .unwrap()
        .begin_prepare();
    if extracted.generation != state.gpu_generation {
        extracted.failure = Some("Stale extracted GPU generation");
        extracted.release_pending();
        state.scene_assets.finish_staging();
        return;
    }
    let generation = state.gpu_generation;
    let mut preparation = crate::world_gpu::PreparationContext::new(
        Res::clone(&device),
        Res::clone(&queue),
        adapter,
        phase_draw.0,
        Res::clone(&meshes),
        Res::clone(&allocator),
        Res::clone(&images),
        port.as_ref().map(Res::clone),
    );
    let mut ready = std::mem::take(&mut extracted.ready);
    for work in ready.drain(..) {
        if extracted.failure.is_none() {
            let view = work.view;
            let result = match work.packet.as_ref() {
                None => render_views
                    .get_mut(view.render)
                    .map(|mut gpu| gpu.prepare_phases(work.requested_phases))
                    .map_err(|_| "Native prepared view is missing"),
                Some(packet) => {
                    let scene = packet.scene();
                    let update = |gpu: &mut crate::world_gpu::GpuWorld,
                                  _state: &mut crate::DrawState| {
                        gpu.update(
                            &scene,
                            &queue,
                            generation,
                            view.publication,
                            #[cfg(target_os = "macos")]
                            (
                                device.wgpu_device(),
                                _state.scene_assets.uploads.get_mut().unwrap(),
                            ),
                        )
                        .map(|()| gpu.prepare_phases(work.requested_phases))
                    };
                    match render_views.get_mut(view.render) {
                        Ok(mut gpu)
                            if gpu.resource_generation == view.token.resource_generation
                                && gpu.gpu_generation == generation =>
                        {
                            update(&mut gpu, &mut state)
                        }
                        _ => crate::world_gpu::GpuWorld::new(
                            view.view,
                            &scene,
                            device.wgpu_device(),
                            &queue,
                            generation,
                            &mut state.scene_assets,
                            &mut preparation,
                            #[cfg(target_os = "macos")]
                            &packet.panel_keys,
                            (view.main, view.render),
                        )
                        .and_then(|mut gpu| {
                            // Keep the resident owner even if its first update fails.
                            // Its unchanged token makes the next attempt retry.
                            let result = update(&mut gpu, &mut state);
                            commands.entity(view.render).insert(gpu);
                            result
                        }),
                    }
                }
            };
            match result {
                Ok(()) => extracted.prepared.push(view),
                Err(error) => extracted.failure = Some(error),
            }
        }
        // Return the source column leases before the graph and the next frame.
        if let Some(mut packet) = work.packet {
            packet.release();
            extracted.recycled.push(packet);
        }
    }
    extracted.ready = ready;
    state.scene_assets.finish_staging();
}

fn validate_prepared(world: &World, extracted: &ExtractedViews) -> Result<(), &'static str> {
    let state = world.resource::<crate::DrawState>();
    if extracted.generation != state.gpu_generation {
        return Err("Native prepared views have a stale GPU generation");
    }
    for view in &extracted.prepared {
        let gpu = world
            .get::<crate::world_gpu::GpuWorld>(view.render)
            .ok_or("Native prepared view is missing")?;
        if world.get::<MainEntity>(view.render).map(MainEntity::id) != Some(view.main)
            || gpu.view != view.view
            || gpu.prepared_token(state.gpu_generation) != Some(view.token)
            || !state.scene_assets.prepared_world_in(gpu, world)
        {
            return Err("Native Bevy prepared asset set is incomplete or stale");
        }
    }
    world
        .resource::<crate::render_port::Port>()
        .validate_scene_draws(world, &extracted.prepared)
}

/// Deferred GPU components are installed before this system. Validate the live
/// owners after retirement, and seal only once all ordered target reads pass.
pub(crate) fn finish_facilities(world: &mut World) {
    let retired = crate::world_gpu::sweep_unused(world);
    let extracted = world.resource::<ExtractedViews>();
    let failure = extracted.failure.or_else(|| {
        retired
            .err()
            .map(|_| "Native GPU facility retirement failed")
            .or_else(|| validate_prepared(world, extracted).err())
    });
    let mut extracted = world.resource_mut::<ExtractedViews>();
    if let Some(failure) = failure {
        extracted.failure = Some(failure);
        extracted.clear_prepared();
    } else {
        extracted.sealed = true;
    }
}

// Optimization note (render-packet-metadata): large payloads are shared short leases;
// Material/draw descriptors now use the same short column leases. Map entries
// still snapshot in source order. Narrower GPU invalidation is NOT_MEASURED;
// retain failure-prefix, hidden/regrowth and shared-view semantics.

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admission_rejects_a_missing_resident_component_before_the_graph() {
        let mut world = World::new();
        let main = Entity::from_raw_u32(7).unwrap();
        let render = world.spawn(MainEntity::from(main)).id();
        let view = PreparedView {
            view: 31,
            main,
            render,
            publication: None,
            token: Token {
                revision: 2,
                resource_generation: 1,
            },
        };
        let mut state = crate::draw_state([800, 600]);
        state.gpu_generation = 3;
        world.insert_resource(state);
        world.insert_resource(ExtractedViews {
            generation: 3,
            prepared: vec![view],
            ..Default::default()
        });
        assert!(world.resource::<ExtractedViews>().prepared(3).is_none());
        finish_facilities(&mut world);
        let extracted = world.resource::<ExtractedViews>();
        assert_eq!(extracted.failure(), Some("Native prepared view is missing"));
        assert!(extracted.prepared(3).is_none());
        assert!(extracted.prepared.is_empty());
    }

    #[test]
    fn published_toon_tints_cross_prepare_and_release_with_the_view() {
        let mut view = ViewPacket::default();
        view.toon_tints = vec![[0.25, 0.5, 0.75, 1.0]].into();
        let mut packet = RenderPacket::default();
        packet.capture(
            &SceneAssets::default(),
            &SceneInstance::default(),
            &view,
            crate::gpu_publication::Domains::UNIFORMS,
        );
        assert_eq!(&*packet.scene().view.toon_tints, &[[0.25, 0.5, 0.75, 1.0]]);
        packet.release();
        assert!(packet.view.toon_tints.is_empty());
        assert_eq!(view.toon_tints.len(), 1);
    }
    #[cfg(feature = "diagnostics")]
    #[test]
    fn snapshot_diagnostics_count_typed_leases_and_descriptor_rows_without_byte_claims() {
        let mut assets = SceneAssets::default();
        assets.textures.push(Arc::new(super::super::Texture {
            layout: vec![0, 1, 1, 1],
            data: vec![0; 4],
            borrowed_target: None,
        }));
        let mut instance = SceneInstance::default();
        instance.geometries.push(Geometry {
            unculled_indices: None,
            vertices: vec![0.0; 9].into(),
            normals: vec![0.0; 3].into(),
            indices: vec![0, 0, 0].into(),
            skin: Some(super::super::SkinGpu {
                rest: vec![0.0; 20].into(),
                palette: vec![0.0; 16].into(),
            }),
            dynamic: true,
            vertex_capacity: 1,
            index_capacity: 3,
        });
        instance.materials.push(Material {
            values: [0.0; 32],
            coating: None,
        });
        instance.draws.push(Draw {
            source: crate::world_scene::DrawSource::Scene(0),
            node: 0,
            geometry: 0,
            material: 0,
            first: 0,
            count: 3,
            bias: 0.0,
            key_offset: 0.0,
            sort_node: 0,
            transparent: false,
            phase: 0,
            display_space_effect: false,
            hud_marker: None,
        });
        instance.dynamic_textures.insert(0, 1);
        instance
            .texture_overrides
            .insert(0, assets.textures[0].clone());
        let mut view = ViewPacket::default();
        view.uniforms = vec![0.0; 2].into();
        view.draw_world = vec![[0.0; 16]].into();
        view.draw_client = vec![[0.0; 16]].into();
        view.coating_world = vec![[0.0; 16]].into();
        view.order = vec![0, 0].into();
        view.flips = vec![false, false].into();
        let mut packet = RenderPacket::default();
        packet.capture(
            &assets,
            &instance,
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        assert_eq!(packet.diagnostic_counts(), [14, 62, 2, 1, 0, 0, 2, 0]);
        packet.release();
        assert!(!packet.diagnostic_snapshot);
        assert_eq!(packet.diagnostic_counts(), [9, 0, 0, 0, 0, 0, 0, 0]);
        // Empty sentinels are retained metadata, not another published packet.
        packet.release();
        assert!(!packet.diagnostic_snapshot);
    }
    #[test]
    fn nonempty_coating_and_every_gpu_view_input_survive_capture_bit_exactly() {
        // Exercise the same get(draw) used by GpuWorld::update for toon/coating.
        // An empty/default ViewPacket would miss this publication requirement.
        let first = std::array::from_fn(|i| match i {
            0 => -0.0,
            1 => f64::from_bits(0x3ff0000000000001),
            _ => i as f64 * 0.125,
        });
        let second = std::array::from_fn(|i| i as f64 + 0.375);
        let mut view = ViewPacket::default();
        view.resource_generation = 17;
        view.revision = 23;
        view.sealed = true;
        view.viewport = [800.0, 600.0];
        view.camera_world = second;
        view.uniforms = vec![-0.0, f32::from_bits(0x3f800001)].into();
        view.draw_world = vec![second, first].into();
        view.draw_client = vec![first, second].into();
        view.coating_world = vec![first, second].into();
        view.order = vec![1, 0, 1].into();
        view.flips = vec![false, true].into();
        let original = view.coating_world.identity();
        let mut packet = RenderPacket::default();
        packet.capture(
            &SceneAssets::default(),
            &SceneInstance::default(),
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        {
            let scene = packet.scene();
            assert_eq!(scene.view.resource_generation, 17);
            assert_eq!(scene.view.revision, 23);
            assert!(scene.view.sealed);
            assert_eq!(scene.view.viewport, [800.0, 600.0]);
            assert_eq!(
                scene.view.camera_world.map(f64::to_bits),
                second.map(f64::to_bits)
            );
            assert_eq!(
                scene
                    .view
                    .uniforms
                    .iter()
                    .map(|x| x.to_bits())
                    .collect::<Vec<_>>(),
                vec![(-0.0f32).to_bits(), 0x3f800001]
            );
            assert_eq!(
                scene.view.draw_world.get(1).unwrap().map(f64::to_bits),
                first.map(f64::to_bits)
            );
            assert_eq!(
                scene.view.draw_client.get(0).unwrap().map(f64::to_bits),
                first.map(f64::to_bits)
            );
            assert_eq!(scene.view.coating_world.identity(), original);
            assert_eq!(
                scene
                    .view
                    .coating_world
                    .get(0)
                    .expect("Published coating matrix")
                    .map(f64::to_bits),
                first.map(f64::to_bits)
            );
            assert_eq!(
                scene.view.coating_world.get(1).unwrap().map(f64::to_bits),
                second.map(f64::to_bits)
            );
            assert_eq!(&scene.view.order[..], &[1, 0, 1]);
            assert_eq!(&scene.view.flips[..], &[false, true]);
        }
        view.coating_world[0][0] = 1.0;
        assert_eq!(
            packet.scene().view.coating_world[0][0].to_bits(),
            (-0.0f64).to_bits()
        );
        packet.release();
        assert!(packet.scene().view.coating_world.is_empty());
        let next = view.coating_world.identity();
        view.coating_world[0][1] = 2.0;
        assert_eq!(view.coating_world.identity(), next);
        packet.capture(
            &SceneAssets::default(),
            &SceneInstance::default(),
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        packet.release();
        let next = view.coating_world.identity();
        view.coating_world[0][2] = 3.0;
        assert_eq!(view.coating_world.identity(), next);
    }
    #[test]
    fn published_snapshot_is_independent_and_release_does_not_force_next_frame_cow() {
        let mut assets = SceneAssets::default();
        assets.textures.push(Arc::new(super::super::Texture {
            layout: vec![0, 1, 1, 1],
            data: vec![1, 2, 3, 4],
            borrowed_target: None,
        }));
        let mut instance = SceneInstance::default();
        instance.texture_overrides.insert(
            0,
            Arc::new(super::super::Texture {
                layout: vec![0, 1, 1, 1],
                data: vec![5, 6, 7, 8],
                borrowed_target: None,
            }),
        );
        let mut view = ViewPacket::default();
        view.uniforms = vec![-0.0, 2.0].into();
        view.order = vec![0].into();
        let original = view.uniforms.identity();
        let mut packet = RenderPacket::default();
        packet.capture(
            &assets,
            &instance,
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        assert_eq!(packet.view.uniforms.identity(), original);
        assert!(Arc::ptr_eq(&packet.assets.textures[0], &assets.textures[0]));
        assert!(Arc::ptr_eq(
            &packet.texture_overrides[&0],
            &instance.texture_overrides[&0]
        ));
        view.uniforms[1] = 9.0;
        assert_eq!(packet.view.uniforms[1], 2.0);
        assert_eq!(packet.view.uniforms[0].to_bits(), (-0.0f32).to_bits());
        packet.release();
        assert!(packet.assets.textures.is_empty());
        assert!(packet.texture_overrides.is_empty());
        assert!(packet.view.uniforms.is_empty());
        let current = view.uniforms.identity();
        view.uniforms[1] = 10.0;
        assert_eq!(view.uniforms.identity(), current);
        packet.capture(
            &assets,
            &instance,
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        let leased = view.uniforms.identity();
        packet.release();
        view.uniforms[1] = 11.0;
        assert_eq!(view.uniforms.identity(), leased);
    }
    fn scene_with_one_draw() -> SceneInstance {
        let mut instance = SceneInstance::default();
        instance.materials.push(Material {
            values: [-0.; 32],
            coating: None,
        });
        instance.draws.push(Draw {
            source: crate::world_scene::DrawSource::Scene(0),
            node: 0,
            geometry: 0,
            material: 0,
            first: 0,
            count: 3,
            bias: -0.,
            key_offset: 0.,
            sort_node: 0,
            transparent: true,
            phase: 0,
            display_space_effect: false,
            hud_marker: None,
        });
        instance
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn panel_warmup_only_pins_referenced_static_hud_materials_until_release() {
        let mut panel = scene_with_one_draw();
        let mut packet = RenderPacket::default();
        packet.add_panel_pipelines(&panel);
        assert!(packet.panel_keys.is_empty());
        panel.role = crate::world_scene::ViewRole::HudScene;
        panel.gpu_skin = true;
        packet.add_panel_pipelines(&panel);
        assert!(packet.panel_keys.is_empty());
        panel.gpu_skin = false;
        panel.materials.push(Material {
            values: [1.; 32],
            coating: None,
        });
        packet.add_panel_pipelines(&panel);
        assert_eq!(packet.panel_keys.len(), 4);
        packet.release();
        assert!(packet.panel_keys.is_empty());
    }

    #[test]
    fn material_and_draw_descriptors_are_short_leases_with_exact_writer_isolation() {
        let mut instance = scene_with_one_draw();
        let mut packet = RenderPacket::default();
        let assets = SceneAssets::default();
        let view = ViewPacket::default();
        packet.capture(
            &assets,
            &instance,
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        assert_eq!(packet.materials.identity(), instance.materials.identity());
        assert_eq!(packet.draws.identity(), instance.draws.identity());
        instance.materials[0].values[0] = 1.;
        instance.draws[0].count = 6;
        assert_eq!(packet.materials[0].values[0].to_bits(), (-0f64).to_bits());
        assert_eq!(packet.draws[0].count, 3);
        packet.release();
        packet.capture(
            &assets,
            &instance,
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        let identities = (instance.materials.identity(), instance.draws.identity());
        let revisions = (instance.materials.revision(), instance.draws.revision());
        packet.release();
        instance.materials[0].values[0] = 2.;
        instance.draws[0].count = 9;
        assert_eq!(
            (instance.materials.identity(), instance.draws.identity()),
            identities
        );
        assert_ne!(
            (instance.materials.revision(), instance.draws.revision()),
            revisions
        );
    }
    #[test]
    fn stale_or_abandoned_extract_releases_short_leases_and_preserves_metadata_capacity() {
        let mut view = ViewPacket::default();
        view.uniforms = vec![1.0, 2.0].into();
        let mut packet = RenderPacket::default();
        packet.capture(
            &SceneAssets::default(),
            &SceneInstance::default(),
            &view,
            crate::gpu_publication::Domains::ALL,
        );
        let original = view.uniforms.identity();
        let mut extracted = ExtractedViews::default();
        extracted.ready.push(ExtractedView {
            view: PreparedView {
                view: 1,
                main: Entity::PLACEHOLDER,
                render: Entity::PLACEHOLDER,
                publication: None,
                token: Token {
                    revision: 1,
                    resource_generation: 1,
                },
            },
            requested_phases: 0,
            packet: Some(packet),
        });
        extracted.release_pending();
        assert!(extracted.ready.is_empty());
        assert_eq!(extracted.recycled.len(), 1);
        assert!(extracted.recycled[0].view.uniforms.is_empty());
        view.uniforms[0] = 3.0;
        assert_eq!(view.uniforms.identity(), original);
    }
    #[test]
    fn unchanged_geometry_palette_and_texture_are_not_cloned_into_the_packet() {
        let mut assets = SceneAssets::default();
        assets.textures.push(Arc::new(super::super::Texture {
            layout: vec![0, 1, 1, 1],
            data: vec![0; 4],
            borrowed_target: None,
        }));
        let mut instance = SceneInstance::default();
        instance.geometries.push(Geometry {
            unculled_indices: None,
            vertices: vec![1.0; 9].into(),
            normals: vec![0.0; 3].into(),
            indices: vec![0, 1, 2].into(),
            skin: Some(super::super::SkinGpu {
                rest: vec![0.0; 20].into(),
                palette: vec![0.0; 16].into(),
            }),
            dynamic: true,
            vertex_capacity: 1,
            index_capacity: 3,
        });
        instance.materials.push(Material {
            values: [0.0; 32],
            coating: None,
        });
        instance.draws.push(Draw {
            source: crate::world_scene::DrawSource::Scene(0),
            node: 0,
            geometry: 0,
            material: 0,
            first: 0,
            count: 3,
            bias: 0.0,
            key_offset: 0.0,
            sort_node: 0,
            transparent: false,
            phase: 0,
            display_space_effect: false,
            hud_marker: None,
        });
        instance.dynamic_textures.insert(0, 7);
        instance
            .texture_overrides
            .insert(0, assets.textures[0].clone());
        let mut view = ViewPacket::default();
        view.uniforms = vec![1.0].into();
        view.draw_world = vec![[2.0; 16]].into();
        let mut packet = RenderPacket::default();
        packet.capture(
            &assets,
            &instance,
            &view,
            crate::gpu_publication::Domains::UNIFORMS,
        );
        assert!(packet.geometries.is_empty());
        assert!(packet.dynamic_textures.is_empty());
        assert!(packet.texture_overrides.is_empty());
        assert_eq!(packet.materials.len(), 1);
        assert_eq!(packet.draws.len(), 1);
        assert_eq!(packet.view.uniforms.len(), 1);
        assert_eq!(packet.view.draw_world.len(), 1);
        assert_eq!(packet.view.draw_world[0][0], 2.0);
    }
}

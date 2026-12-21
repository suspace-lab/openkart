//! GPU side of resident M2 maps, within the existing Bevy Render World.
use crate::world_scene::{RenderScene, Texture};
mod bevy_assets;
pub(crate) use bevy_assets::PreparationContext;
mod mesh_allocator;
use bevy::render::{
    mesh::{allocator::MeshAllocator, RenderMesh},
    render_asset::{ExtractedAssets, RenderAssets},
    texture::GpuImage,
};
use mesh_allocator::{StaticMeshAssets, StaticMeshLease};
mod phase;
use bevy::render::render_phase::{
    DrawError, DrawFunctionId, PhaseItemExtraIndex, SortedRenderPhase, TrackedRenderPass,
};
use bevy::render::render_resource::{BindGroup, Buffer};
use phase::ScenePhaseItem;
pub(crate) use phase::{install_phases, PhaseDrawFunction};
use wgpu::util::DeviceExt;

pub(crate) fn viewport_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Panel viewport transform"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(16),
            },
            count: None,
        }],
    })
}
pub(crate) fn viewport_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    offset: u64,
) -> BindGroup {
    device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Panel viewport binding"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset,
                    size: NonZeroU64::new(16),
                }),
            }],
        })
        .into()
}
use std::{
    collections::BTreeMap,
    num::NonZeroU64,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};
mod uniform_publication;
use uniform_publication::{
    prepare_dense_uniforms, stage_uniform_row, uniform_base_row, uniform_prefix_current,
};
mod geometry_publication;
use crate::gpu_publication::{ConsumerCursor, DomainCursor, Domains, Publication, Token};
use geometry_publication::UploadCache;
mod asset_leases;
mod draw_batches;
pub(crate) mod drift_pbr;
mod fog_capability;
mod parameters;
#[cfg(target_os = "macos")]
pub(crate) mod uploads;
use asset_leases::{DeviceAssets, ImageBindings, LayoutKey, Layouts, PipelineLease};

struct GpuSkin {
    rest: Buffer,
    palette: wgpu::Buffer,
    group: BindGroup,
}
pub struct GpuGeometry {
    generation: u64,
    skin: Option<GpuSkin>,
    vertices: Buffer,
    indices: Buffer,
}
enum GeometryLease {
    Standard(Arc<StaticMeshLease>),
    Custom(Box<GpuGeometry>),
}
impl GeometryLease {
    fn custom(&self) -> Result<&GpuGeometry, &'static str> {
        match self {
            Self::Custom(gpu) => Ok(gpu),
            Self::Standard(_) => Err("Immutable allocator geometry cannot accept dynamic writes"),
        }
    }
    fn has_skin(&self) -> bool {
        matches!(self, Self::Custom(gpu) if gpu.skin.is_some())
    }
}
// Source payloads are staged directly in RenderApp. Record the exact last
// lease drop here so Bevy's removal systems can run at the existing boundaries.
struct RetirementQueue<T>(Arc<Mutex<Vec<T>>>);

impl<T> Default for RetirementQueue<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Copy> RetirementQueue<T> {
    fn on_drop(&self, asset: T) -> RetireOnDrop<T> {
        RetireOnDrop {
            asset,
            pending: Arc::downgrade(&self.0),
        }
    }

    fn drain(&self) -> Vec<T> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

struct RetireOnDrop<T: Copy> {
    asset: T,
    pending: Weak<Mutex<Vec<T>>>,
}

impl<T: Copy> Drop for RetireOnDrop<T> {
    fn drop(&mut self) {
        if let Some(pending) = self.pending.upgrade() {
            pending.lock().unwrap().push(self.asset);
        }
    }
}

#[derive(Default)]
pub struct ResourceArena {
    standard_meshes: StaticMeshAssets,
    generation: Option<u64>,
    assets: DeviceAssets,
    #[cfg(target_os = "macos")]
    pub(crate) uploads: Mutex<uploads::Uploads>,
}
impl ResourceArena {
    pub(crate) fn collect_unused(
        &mut self,
        meshes: &mut ExtractedAssets<RenderMesh>,
        images: &mut ExtractedAssets<GpuImage>,
    ) {
        self.standard_meshes.collect_unused(meshes);
        self.assets.collect_unused(images);
    }
    pub(crate) fn prepared_counts(&self, world: &bevy::prelude::World) -> serde_json::Value {
        let standard = self.standard_mesh_stats(world);
        let (custom_meshes, custom_materials) = self.custom_counts(world);
        serde_json::json!({"meshes":custom_meshes+standard["prepared"].as_u64().unwrap_or(0) as usize,
            "images":self.assets.prepared_images(world.get_resource::<RenderAssets<GpuImage>>()),"materials":custom_materials})
    }
    pub(crate) fn prepared_world(
        &self,
        world: &GpuWorld,
        meshes: &RenderAssets<RenderMesh>,
        allocator: &MeshAllocator,
        images: &RenderAssets<GpuImage>,
        port: Option<&crate::render_port::Port>,
    ) -> bool {
        let generation = world.gpu_generation;
        self.generation == Some(generation)
            && world.geometries.iter().all(|lease| match lease {
                GeometryLease::Standard(lease) => lease.ready(generation, meshes, allocator),
                GeometryLease::Custom(gpu) => gpu.generation == generation,
            })
            && world
                .pipelines
                .iter()
                .all(|lease| lease.generation == generation)
            && world
                .textures
                .iter()
                .chain(world.coating_images.values())
                .chain(std::iter::once(&world.white))
                .all(|binding| {
                    self.assets
                        .prepared_binding(binding, generation, images, port)
                })
    }
    pub(crate) fn prepared_world_in(&self, gpu: &GpuWorld, world: &bevy::prelude::World) -> bool {
        match (
            world.get_resource::<RenderAssets<RenderMesh>>(),
            world.get_resource::<MeshAllocator>(),
            world.get_resource::<RenderAssets<GpuImage>>(),
        ) {
            (Some(meshes), Some(allocator), Some(images)) => self.prepared_world(
                gpu,
                meshes,
                allocator,
                images,
                world.get_resource::<crate::render_port::Port>(),
            ),
            _ => false,
        }
    }
    fn standard_mesh_stats(&self, world: &bevy::prelude::World) -> serde_json::Value {
        let mut stats = self.standard_meshes.stats();
        let gpu = match (
            world.get_resource::<RenderAssets<RenderMesh>>(),
            world.get_resource::<MeshAllocator>(),
        ) {
            (Some(meshes), Some(allocator)) => {
                self.standard_meshes
                    .gpu_stats(self.generation.unwrap_or(0), meshes, allocator)
            }
            _ => serde_json::json!({"ready":0,"vertexSlices":0,"indexSlices":0,"metadataReady":0}),
        };
        stats["prepared"] = gpu["ready"].clone();
        stats["allocations"] = gpu;
        stats
    }
    pub(crate) fn stats(&self, world: &bevy::prelude::World) -> serde_json::Value {
        let (custom_meshes, custom_materials) = self.custom_counts(world);
        serde_json::json!({"schema":3,"gpuGeneration":self.generation,
            "liveGeometries":self.standard_meshes.len()+custom_meshes,
            "standardMeshes":self.standard_mesh_stats(world),"customMeshes":{"prepared":custom_meshes,"sourcePayloads":0,"owner":"Live GpuWorld geometry; no secondary prepared registry"},
            "deviceAssets":self.assets.stats(world.get_resource::<RenderAssets<GpuImage>>(), custom_materials),
            "prepared":self.prepared_counts(world),
            "scope":"MeshAllocator/RenderMesh own immutable nonempty meshes; GpuImage owns resident scene image allocations. Dynamic/skin/empty geometry and P872 pipelines are directly owned Custom resources."})
    }
    /// Read actual live owners only for diagnostics. No shadow registry or
    /// cumulative counter can keep a retired Custom allocation alive.
    fn custom_counts(&self, world: &bevy::prelude::World) -> (usize, usize) {
        let Some(mut views) = world.try_query::<&GpuWorld>() else {
            return (0, 0);
        };
        let mut meshes = 0;
        let mut pipelines = std::collections::BTreeSet::new();
        for view in views.iter(world) {
            meshes += view
                .geometries
                .iter()
                .filter(|geometry| {
                    matches!(geometry,
                GeometryLease::Custom(gpu) if Some(gpu.generation) == self.generation)
                })
                .count();
            pipelines.extend(
                view.pipelines
                    .iter()
                    .filter(|lease| Some(lease.generation) == self.generation)
                    .map(|lease| Arc::as_ptr(lease) as usize),
            );
        }
        (meshes, pipelines.len())
    }
    pub(crate) fn stage_facilities(
        &mut self,
        view: u32,
        scene: &RenderScene<'_>,
        generation: u64,
        features: wgpu::Features,
        meshes: &mut ExtractedAssets<RenderMesh>,
        images: &mut ExtractedAssets<GpuImage>,
    ) -> Result<(), &'static str> {
        self.prepare_generation(generation);
        for geometry in scene
            .instance
            .geometries
            .iter()
            .filter(|geometry| mesh_allocator::eligible(geometry))
        {
            self.standard_meshes.stage(geometry, generation, meshes)?;
        }
        self.assets
            .stage_images(view, scene, features, images, generation)
    }
    pub(crate) fn finish_staging(&mut self) {
        self.standard_meshes.finish_staging();
        self.assets.finish_staging();
    }
    fn prepare_generation(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            self.standard_meshes.clear();
            self.assets.clear();
            self.generation = Some(generation);
        }
    }
}

/// Release resident GPU leases now. Bevy still owns synchronized entity
/// removal, which may only happen on the next Main-to-Render sync.
pub(crate) fn retire_view(
    world: &mut bevy::prelude::World,
    view: u32,
    main: bevy::prelude::Entity,
    render: bevy::prelude::Entity,
) {
    if world
        .get::<GpuWorld>(render)
        .is_some_and(|gpu| gpu.view == view && gpu.main_entity == main)
    {
        world.entity_mut(render).remove::<GpuWorld>();
    }
}

pub(crate) fn retire_all_views(world: &mut bevy::prelude::World) {
    use bevy::prelude::{Entity, With};
    let removed: Vec<_> = world
        .query_filtered::<Entity, With<GpuWorld>>()
        .iter(world)
        .collect();
    for entity in removed {
        world.entity_mut(entity).remove::<GpuWorld>();
    }
}

/// Retire dead native leases immediately on normal leave. This invokes only
/// Bevy's removal path; it neither advances the App nor submits a render graph.
pub(crate) fn sweep_unused(world: &mut bevy::prelude::World) -> Result<(), String> {
    let mut meshes = ExtractedAssets::<RenderMesh>::default();
    let mut images = ExtractedAssets::<GpuImage>::default();
    if let Some(mut state) = world.get_resource_mut::<crate::DrawState>() {
        state.scene_assets.collect_unused(&mut meshes, &mut images);
    }
    mesh_allocator::retire_sources(
        world,
        &meshes.removed.into_iter().collect::<Vec<_>>(),
        &images.removed.into_iter().collect::<Vec<_>>(),
    )
}

pub(crate) fn fixed_mesh_allocator_settings() -> bevy::render::mesh::allocator::MeshAllocatorSettings
{
    mesh_allocator::fixed_slab_settings()
}
pub(crate) fn fixed_mesh_allocator_policy(
    settings: &bevy::render::mesh::allocator::MeshAllocatorSettings,
) -> bool {
    mesh_allocator::fixed_slabs(settings)
}
// Immutable images, sampler/bindings, layouts and raster pipelines now share
// exact canonical leases in this device generation. Dynamic texture overrides
// remain private; weak indexes cannot extend view or CPU asset lifetime.
#[derive(bevy::prelude::Component)]
pub struct GpuWorld {
    main_entity: bevy::prelude::Entity,
    render_entity: bevy::prelude::Entity,
    draw_function: DrawFunctionId,
    phases: [SortedRenderPhase<ScenePhaseItem>; 5],
    prepared_phases: u8,
    // Unpublished scratch, scoped to this view and device generation.
    previous_items: [Vec<ScenePhaseItem>; 5],
    display_scratch: Vec<draw_batches::Item>,
    phase_builds: u64,
    phase_items_built: u64,
    encoded_standard_meshes: AtomicU64,
    encoded_standard_images: AtomicU64,
    encoded_borrowed_targets: AtomicU64,
    borrowed_target_images: usize,
    pub view: u32,
    pub revision: u64,
    pub resource_generation: u64,
    pub gpu_generation: u64,
    depth16: bool,
    publication: ConsumerCursor,
    domain_cursor: DomainCursor,
    pub blur: Option<crate::world_scene::blur_owner::Gpu>,
    pub drift_ext: Option<Box<drift_pbr::DriftGpuExt>>,
    geometries: Vec<GeometryLease>,
    dynamic_geometries: Vec<usize>,
    textures: Vec<Arc<ImageBindings>>,
    coating_images: BTreeMap<(usize, usize), Arc<ImageBindings>>,
    material_environments: Vec<Option<usize>>,
    dynamic_images: BTreeMap<usize, (wgpu::Texture, u64)>,
    white: Arc<ImageBindings>,
    _layouts: Arc<Layouts>,
    viewport_identity: BindGroup,
    parameters: parameters::UniformBanks,
    // Main-World revisions publish into these Render-World-owned scratch rows.
    // Capacity follows this view's sealed draw/geometry budgets and dies with it.
    uniform_values: Vec<f32>,
    uniform_inheritance: Vec<usize>,
    uniform_slots: Vec<usize>,
    uniform_staged_slots: Vec<usize>,
    uniform_draws: Vec<usize>,
    uniform_current: bool,
    vertex_scratch: Vec<f32>,
    geometry_uploads: UploadCache,
    initial_geometry: Option<Token>,
    pipelines: Vec<Arc<PipelineLease>>,
    #[cfg(target_os = "macos")]
    _panel_leases: Vec<Arc<PipelineLease>>,
    pipeline_fog_modes: Vec<Option<u32>>,
    variants: usize,
    fog_variants: usize,
    material_fog_modes: Vec<Option<u32>>,
    fog_profiles: fog_capability::Selection,
    identity_skin: BindGroup,
    material_pipelines: Vec<[usize; 2]>,
    // Per-draw offset of the classic material family for display-space effects.
    drift_display: Vec<Option<usize>>,
    mergeable_materials: Vec<bool>,
    outlines: Vec<bool>,
    pub order: Vec<usize>,
    pub resolved: Vec<usize>,
    pub draws: Vec<(usize, u32, u32)>,
    pub materials: Vec<usize>,
    flips: Vec<bool>,
    pub compressed: u32,
    pub fallback: u32,
}
fn material_key(
    values: &[f64; 32],
    specialize: bool,
    flip: u32,
    skin: u32,
    oriented: u32,
    fog: Option<u32>,
    depth16: bool,
) -> [u32; 14] {
    [
        values[20] as u32,
        values[21] as u32,
        values[22] as u32,
        values[23] as u32,
        values[24] as u32,
        values[25] as u32,
        flip,
        skin,
        oriented,
        if specialize {
            shader_kind(values[26])
        } else {
            u32::MAX
        },
        if specialize {
            (values[4] != 0. && values[5] != 8.) as u32
        } else {
            u32::MAX
        },
        values[31] as u32,
        fog.unwrap_or(u32::MAX),
        u32::from(depth16),
    ]
}

// Play1S dashboard panels use static geometry. Request only their base
// variants, using the very same keys as the eventual first visible frame.
#[cfg(target_os = "macos")]
pub(crate) fn panel_keys(values: &[f64; 32], specialize: bool, depth16: bool) -> [[u32; 14]; 4] {
    std::array::from_fn(|i| {
        material_key(
            values,
            specialize,
            i as u32 / 2,
            0,
            i as u32 % 2,
            None,
            depth16,
        )
    })
}

fn material_pipelines_for_depth(
    key: [u32; 14],
    kind: f64,
    mut pipeline: impl FnMut([u32; 14]) -> Result<usize, &'static str>,
) -> Result<[usize; 2], &'static str> {
    let world = pipeline(key)?;
    let mut outline = world;
    if kind == 2. && key[8] != 0 && key[13] != 0 {
        let mut key = key;
        key[13] = 0;
        outline = pipeline(key)?;
    }
    Ok([world, outline])
}

fn shader_kind(value: f64) -> u32 {
    match value as f32 {
        1. => 1,
        2. => 2,
        3. => 3,
        4. => 4,
        5. => 5,
        6. => 6,
        7. => 7,
        8. => 8,
        9. => 9,
        _ => 0,
    }
}
pub(crate) fn depth(v: u32) -> wgpu::CompareFunction {
    use wgpu::CompareFunction::*;
    match v {
        1 => Never,
        2 => Less,
        3 => Equal,
        4 => LessEqual,
        5 => Greater,
        6 => NotEqual,
        7 => GreaterEqual,
        _ => Always,
    }
}
pub(crate) fn blend(v: u32) -> wgpu::BlendFactor {
    use wgpu::BlendFactor::*;
    match v {
        1 => Zero,
        2 => One,
        3 => Src,
        4 => OneMinusSrc,
        5 => SrcAlpha,
        6 => OneMinusSrcAlpha,
        7 => DstAlpha,
        8 => OneMinusDstAlpha,
        9 => Dst,
        10 => OneMinusDst,
        11 => SrcAlphaSaturated,
        _ => One,
    }
}
fn address(v: u32) -> wgpu::AddressMode {
    match v {
        1000 => wgpu::AddressMode::Repeat,
        1002 => wgpu::AddressMode::MirrorRepeat,
        _ => wgpu::AddressMode::ClampToEdge,
    }
}
pub(crate) struct Image {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
}
pub(crate) fn image_source(
    device: &wgpu::Device,
    t: &Texture,
    rgba: bool,
    srgb: bool,
) -> Result<(bevy::prelude::Image, bool), &'static str> {
    image_source_for_features(device.features(), t, rgba, srgb)
}
fn image_source_for_features(
    features: wgpu::Features,
    t: &Texture,
    rgba: bool,
    srgb: bool,
) -> Result<(bevy::prelude::Image, bool), &'static str> {
    if t.borrowed_target.is_some() {
        return Err("Borrowed Port target cannot be converted into a CPU image");
    }
    let header = &t.layout;
    let kind = header[0];
    let compressed = kind != 0
        && header[1] % 4 == 0
        && header[2] % 4 == 0
        && !rgba
        && features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
    let format = if compressed {
        match kind {
            1 => wgpu::TextureFormat::Bc1RgbaUnorm,
            2 => wgpu::TextureFormat::Bc2RgbaUnorm,
            _ => wgpu::TextureFormat::Bc3RgbaUnorm,
        }
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let format = if srgb {
        match format {
            wgpu::TextureFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Bc1RgbaUnorm => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
            wgpu::TextureFormat::Bc2RgbaUnorm => wgpu::TextureFormat::Bc2RgbaUnormSrgb,
            wgpu::TextureFormat::Bc3RgbaUnorm => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
            other => other,
        }
    } else {
        format
    };
    // Build the one Bevy source payload directly. Holding all decoded mip
    // Vecs and then concatenating them would double cold texture residency.
    // Native texture admission has already validated each mip against base.
    let generate = header[9] & 1 != 0 && kind == 0 && header[3] == 1;
    let mut mip_count = header[3];
    let mut payload_len = 0usize;
    for row in header[10..].chunks_exact(3) {
        let bytes = if kind != 0 && !compressed {
            row[0] as usize * row[1] as usize * 4
        } else {
            row[2] as usize
        };
        payload_len = payload_len
            .checked_add(bytes)
            .ok_or("Native image payload overflow")?;
    }
    if generate {
        let (mut width, mut height) = (header[1], header[2]);
        while width > 1 || height > 1 {
            width = (width / 2).max(1);
            height = (height / 2).max(1);
            payload_len = payload_len
                .checked_add(width as usize * height as usize * 4)
                .ok_or("Native image mip payload overflow")?;
            mip_count += 1;
        }
    }
    let mut data = Vec::with_capacity(payload_len);
    let mut offset = 0usize;
    for row in header[10..].chunks_exact(3) {
        let bytes = &t.data[offset..offset + row[2] as usize];
        if kind != 0 && !compressed {
            data.extend_from_slice(&crate::world_texture::decode(bytes, row[0], row[1], kind)?);
        } else {
            data.extend_from_slice(bytes);
        }
        offset += row[2] as usize;
    }
    // Preserve the original RGBA box filter and rounding. Compressed sources
    // never grow a new mip chain, including when they are decoded to RGBA.
    if generate {
        let (mut width, mut height, mut previous) = (header[1], header[2], 0usize);
        while width > 1 || height > 1 {
            let next = crate::world_texture::mip(&data[previous..], width, height);
            previous = data.len();
            data.extend_from_slice(&next);
            width = (width / 2).max(1);
            height = (height / 2).max(1);
        }
    }
    let mut source = bevy::prelude::Image::new_uninit(
        wgpu::Extent3d {
            width: header[1],
            height: header[2],
            depth_or_array_layers: 1,
        },
        wgpu::TextureDimension::D2,
        format,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    source.texture_descriptor.label = Some("Bevy P872 native Image");
    source.texture_descriptor.mip_level_count = mip_count;
    source.texture_descriptor.usage =
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    source.data = Some(data);
    let linear = matches!(header[6], 1006 | 1007 | 1008);
    let mag = header[7] == 1006;
    source.sampler = bevy::image::ImageSampler::Descriptor(
        wgpu::SamplerDescriptor {
            label: Some("P872 address/filter"),
            address_mode_u: address(header[4]),
            address_mode_v: address(header[5]),
            mag_filter: if mag {
                wgpu::FilterMode::Linear
            } else {
                wgpu::FilterMode::Nearest
            },
            min_filter: if linear {
                wgpu::FilterMode::Linear
            } else {
                wgpu::FilterMode::Nearest
            },
            mipmap_filter: if matches!(header[6], 1005 | 1008) {
                wgpu::FilterMode::Linear
            } else {
                wgpu::FilterMode::Nearest
            },
            lod_max_clamp: if matches!(header[6], 1003 | 1006) {
                0.
            } else {
                (mip_count - 1) as f32
            },
            anisotropy_clamp: if linear && mag && matches!(header[6], 1005 | 1008) {
                header[8].clamp(1, 16) as u16
            } else {
                1
            },
            ..Default::default()
        }
        .into(),
    );
    Ok((source, compressed))
}

// Offscreen/UI upload callers share the same native -> Bevy Image conversion.
// Resident scene images use the installed TexturePlugin / GpuImage preparation.
pub(crate) fn image(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    _layout: &wgpu::BindGroupLayout,
    texture: &Texture,
    rgba: bool,
    srgb: bool,
) -> Result<(Image, bool), &'static str> {
    let (source, compressed) = image_source(device, texture, rgba, srgb)?;
    let texture = device.create_texture_with_data(
        queue,
        &source.texture_descriptor,
        source.data_order,
        source.data.as_ref().ok_or("Bevy Image source missing")?,
    );
    let bevy::image::ImageSampler::Descriptor(sampler) = source.sampler else {
        return Err("Bevy Image sampler missing");
    };
    Ok((
        Image {
            view: texture.create_view(&Default::default()),
            texture,
            sampler: device.create_sampler(&sampler.as_wgpu()),
        },
        compressed,
    ))
}

fn bind_image(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    image: &Image,
    env: &Image,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("M3 base and toon environment"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&image.view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&image.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&env.view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(&env.sampler),
            },
        ],
    })
}
fn interleave_into(g: &crate::world_scene::Geometry, out: &mut Vec<f32>) {
    out.clear();
    out.reserve(g.vertices.len() / 9 * 12);
    for (i, v) in g.vertices.chunks_exact(9).enumerate() {
        out.extend_from_slice(v);
        for k in 0..3 {
            out.push(*g.normals.get(i * 3 + k).unwrap_or(&0.));
        }
    }
}
fn material_environment(
    material: &crate::world_scene::Material,
    toon: Option<usize>,
) -> Option<usize> {
    if material.coating.is_some()
        || (matches!(material.values[26] as f32, 8. | 9.) && material.values[27] >= 0.)
    {
        Some(material.values[27] as usize)
    } else if matches!(material.values[26] as f32, 1. | 7.) {
        toon
    } else {
        None
    }
}

impl GpuWorld {
    pub fn new(
        view: u32,
        model: &RenderScene<'_>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gpu_generation: u64,
        arena: &mut ResourceArena,
        context: &mut PreparationContext<'_>,
        #[cfg(target_os = "macos")] panel_keys: &std::collections::BTreeSet<[u32; 14]>,
        (main_entity, render_entity): (bevy::prelude::Entity, bevy::prelude::Entity),
    ) -> Result<Self, &'static str> {
        crate::scene_budget::draw_growth(model.instance.draws.len(), 0)?;
        if model
            .instance
            .draws
            .len()
            .max(1)
            .checked_mul(256)
            .is_none_or(|bytes| {
                bytes as u64 > device.limits().max_buffer_size || bytes > u32::MAX as usize
            })
        {
            return Err("Scene draw GPU buffer capacity");
        }
        if model.instance.dynamic_textures.keys().any(|index| {
            model
                .texture(*index)
                .is_some_and(|texture| texture.borrowed_target.is_some())
        }) {
            return Err("Borrowed Port target cannot have CPU texture publication");
        }

        arena.prepare_generation(gpu_generation);
        let layouts = arena.assets.layouts(LayoutKey([3, 64, 192]), || {
            let images = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("M3 material images"),
                entries: &std::array::from_fn::<_, 4, _>(|i| wgpu::BindGroupLayoutEntry {
                    binding: i as u32,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: if i % 2 == 0 {
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        }
                    } else {
                        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
                    },
                    count: None,
                }),
            });
            let uniforms = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("map dynamic uniform layout"),
                entries: &std::array::from_fn::<_, 3, _>(|binding| wgpu::BindGroupLayoutEntry {
                    binding: binding as u32,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new([64, 192, 256][binding]),
                    },
                    count: None,
                }),
            });
            let skin_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("M3 skin palette"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(1536),
                    },
                    count: None,
                }],
            });
            let viewport = viewport_layout(device);
            let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shared map pipeline layout"),
                bind_group_layouts: &[&images, &uniforms, &skin_layout, &viewport],
                push_constant_ranges: &[],
            });
            Layouts {
                images,
                uniforms,
                skin: skin_layout,
                viewport,
                pipeline,
            }
        });
        let uniforms = &layouts.uniforms;
        let skin_layout = &layouts.skin;
        let skin_group = |buffer: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("M3 skin palette binding"),
                layout: skin_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            })
        };
        let identity_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("default skin palette"),
            size: 1536,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let identity_skin = skin_group(&identity_buffer).into();
        let base_variants = if model.instance.gpu_skin { 2 } else { 1 };
        let variants = base_variants * 2;
        // Pipeline leases retain their exact layout and immutable shader module.
        // The shared module cache preserves the GLES constants-key workaround.
        let fog_variants = if model.instance.specialize_shaders && model.instance.specialize_fog {
            2
        } else {
            1
        };
        // One common view hint preserves original batches; every staged row is checked.
        // Optimization note (fog-cold-pipelines): lazy families may lower cold cost (NOT_MEASURED).
        // Keep eager creation until partial failure, retry and device recovery are proven.
        let mut fog_counts = [0usize; 4];
        let mut first_seen = [usize::MAX; 4];
        if fog_variants == 2 {
            for (position, &draw) in model.view.order.iter().enumerate() {
                if let Some(d) = model.instance.draws.get(draw) {
                    if fog_capability::consumes_fog(shader_kind(
                        model.instance.materials[d.material].values[26],
                    )) {
                        if let Some(&value) = model.view.uniforms.get(draw * 64 + 55) {
                            let mode = fog_capability::mode(value) as usize;
                            fog_counts[mode] += 1;
                            first_seen[mode] = first_seen[mode].min(position);
                        }
                    }
                }
            }
        }
        let preferred = (0..4)
            .filter(|&mode| fog_counts[mode] != 0)
            .max_by_key(|&mode| (fog_counts[mode], std::cmp::Reverse(first_seen[mode])))
            .map(|mode| mode as u32);
        let material_fog_modes = model
            .instance
            .materials
            .iter()
            .map(|material| {
                fog_capability::consumes_fog(shader_kind(material.values[26]))
                    .then_some(preferred)
                    .flatten()
            })
            .collect::<Vec<_>>();
        let mut loaded_images = Vec::new();
        let mut compressed = 0;
        let mut fallback = 0;
        let mut borrowed_target_images = 0;
        for index in 0..model.assets.textures.len() {
            let texture = model.texture(index).ok_or("Texture publication missing")?;
            let shared = if let Some(target) = texture.borrowed_target {
                borrowed_target_images += 1;
                DeviceAssets::target_image(context, target, gpu_generation)?
            } else {
                arena.assets.image(context, view, index, gpu_generation)?
            };
            let bc = shared.compressed;
            if bc {
                compressed += 1;
            } else if texture.borrowed_target.is_none() && texture.layout[0] != 0 {
                fallback += 1;
            }
            loaded_images.push(shared);
        }
        let white = arena
            .assets
            .image(context, view, usize::MAX, gpu_generation)?;
        let (drift_ext, mut pipelines, mut pipeline_fog_modes, mut material_pipelines) =
            if let Some(cfg) = model.instance.drift_pbr {
                let (ext, d_pipes, d_fog, d_mat_pipes) = drift_pbr::DriftGpuExt::new(
                    context.params.0.as_ref(),
                    queue,
                    &layouts,
                    model,
                    cfg,
                    context
                        .adapter
                        .get_texture_format_features(wgpu::TextureFormat::Rgba16Float),
                    &loaded_images,
                    &white,
                    gpu_generation,
                )?;
                (Some(Box::new(ext)), d_pipes, d_fog, d_mat_pipes)
            } else {
                (None, Vec::new(), Vec::new(), Vec::new())
            };
        let mut keys = BTreeMap::new();
        let mut display_materials = BTreeMap::new();
        if drift_ext.is_some() {
            for draw in model
                .instance
                .draws
                .iter()
                .filter(|draw| draw.display_space_effect)
            {
                display_materials.insert(draw.material, 0);
            }
        }
        for (material_index, mat) in model.instance.materials.iter().enumerate() {
            if drift_ext.is_some() {
                let Some(start) = display_materials.get_mut(&material_index) else {
                    continue;
                };
                *start = material_pipelines.len();
            }
            for flip in 0..2 {
                for gpu in 0..variants {
                    for fog_profile in 0..fog_variants {
                        #[cfg(feature = "perf-timing")]
                        let started = std::time::Instant::now();
                        let key = material_key(
                            &mat.values,
                            model.instance.specialize_shaders,
                            flip,
                            (gpu % base_variants) as u32,
                            (gpu / base_variants) as u32,
                            if fog_profile == 1 {
                                material_fog_modes[material_index]
                            } else {
                                None
                            },
                            model.instance.depth16,
                        );
                        #[cfg(feature = "perf-timing")]
                        let key_ns = started.elapsed().as_nanos();
                        material_pipelines.push(material_pipelines_for_depth(
                            key,
                            mat.values[26],
                            |key| {
                                let id = if let Some(id) = keys.get(&key) {
                                    *id
                                } else {
                                    #[cfg(feature = "perf-timing")]
                                    crate::perf_timing::event(format_args!("pipeline_key generation={gpu_generation} base_ns={key_ns} key={key:?}"));
                                    let pipeline = arena.assets.pipeline(
                                        context,
                                        &layouts,
                                        key,
                                        gpu_generation,
                                    )?;
                                    let id = pipelines.len();
                                    pipelines.push(pipeline);
                                    pipeline_fog_modes
                                        .push((key[12] != u32::MAX).then_some(key[12]));
                                    keys.insert(key, id);
                                    id
                                };
                                Ok(id)
                            },
                        )?);
                    }
                }
            }
        }
        // The asset index is weak. Pin panel pipelines for this race and
        // device generation, without adding draws or binding any textures.
        #[cfg(target_os = "macos")]
        let panel_leases = panel_keys
            .iter()
            .filter(|key| !keys.contains_key(*key))
            .map(|key| {
                arena
                    .assets
                    .pipeline(context, &layouts, *key, gpu_generation)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let drift_display = if drift_ext.is_some() {
            model
                .instance
                .draws
                .iter()
                .map(|draw| {
                    draw.display_space_effect
                        .then(|| display_materials[&draw.material])
                })
                .collect()
        } else {
            Vec::new()
        };
        // Basic/sprite materials never sample the Toon environment. Binding a
        // view-private actor ramp to every basic texture prevented otherwise
        // identical factory bindings from sharing. Keep real environment leases
        // only on the material kinds that actually consume them.
        let textures = loaded_images
            .iter()
            .map(|image| arena.assets.bindings(device, &layouts, image, &white))
            .collect();
        let mut coating_images = BTreeMap::new();
        if let Some(environment) = model.instance.toon_texture.filter(|_| {
            model
                .instance
                .materials
                .iter()
                .any(|m| m.coating.is_none() && matches!(m.values[26] as f32, 1. | 7.))
        }) {
            let env = loaded_images.get(environment).unwrap_or(&white);
            for (base, source) in loaded_images
                .iter()
                .enumerate()
                .chain(std::iter::once((usize::MAX, &white)))
            {
                coating_images.insert(
                    (base, environment),
                    arena.assets.bindings(device, &layouts, source, env),
                );
            }
        }
        for material in model.instance.materials {
            if material.coating.is_some()
                || (matches!(material.values[26] as f32, 8. | 9.) && material.values[27] >= 0.)
            {
                let base = material.values[0] as usize;
                let environment = material.values[27] as usize;
                let base_image = loaded_images.get(base).ok_or("Coating base texture")?;
                let environment_image = loaded_images
                    .get(environment)
                    .ok_or("Coating environment texture")?;
                let key = (base, environment);
                if !coating_images.contains_key(&key) {
                    coating_images.insert(
                        key,
                        arena
                            .assets
                            .bindings(device, &layouts, base_image, environment_image),
                    );
                }
            }
        }
        let white = arena.assets.bindings(device, &layouts, &white, &white);

        let geometries = model
            .instance
            .geometries
            .iter()
            .map(|g| {
                if mesh_allocator::eligible(g) {
                    let lease = arena
                        .standard_meshes
                        .resolve(g, gpu_generation)
                        .ok_or("Native static mesh source was not staged")?;
                    if !lease.ready(gpu_generation, &context.meshes, &context.allocator) {
                        return Err(
                            "Standard MeshAllocator asset not ready; frame cannot be accepted",
                        );
                    }
                    return Ok(GeometryLease::Standard(lease));
                }
                let gpu =
                    bevy_assets::prepare_geometry(g, &layouts, device, queue, gpu_generation)?;
                Ok(GeometryLease::Custom(Box::new(gpu)))
            })
            .collect::<Result<Vec<_>, &'static str>>()?;
        // The standard/custom preparation above already uploaded these exact
        // prefixes. Seed the existing publication cache from those writes;
        // the first publication must not upload a second copy of the mesh.
        let mut geometry_uploads = UploadCache::default();
        let mut vertex_scratch = Vec::new();
        for (index, g) in model
            .instance
            .geometries
            .iter()
            .enumerate()
            .filter(|(_, g)| g.dynamic)
        {
            let gpu = geometries[index].custom()?;
            if g.skin.is_none() {
                interleave_into(g, &mut vertex_scratch);
                let bytes = bytemuck::cast_slice(&vertex_scratch);
                let capacity = gpu.vertices.size();
                geometry_uploads.accept(index, 1, bytes, capacity);
                geometry_uploads.accept_revision(
                    index,
                    1,
                    [g.vertices.revision(), g.normals.revision()],
                    bytes.len(),
                    capacity,
                );
            }
            let indices = bytemuck::cast_slice(&g.indices);
            let capacity = gpu.indices.size();
            geometry_uploads.accept(index, 2, indices, capacity);
            geometry_uploads.accept_revision(
                index,
                2,
                [g.indices.revision(), Some(0)],
                indices.len(),
                capacity,
            );
            if let (Some(skin), Some(source)) = (&gpu.skin, &g.skin) {
                let palette = bytemuck::cast_slice(&source.palette);
                geometry_uploads.accept(index, 3, palette, skin.palette.size());
                geometry_uploads.accept_revision(
                    index,
                    3,
                    [source.palette.revision(), Some(0)],
                    palette.len(),
                    skin.palette.size(),
                );
            }
        }
        vertex_scratch.clear();
        let viewport_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Identity panel viewport"),
            contents: bytemuck::cast_slice(&[1f32, 1., 0., 0.]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let viewport_identity = viewport_group(device, &layouts.viewport, &viewport_buffer, 0);
        let parameters =
            parameters::UniformBanks::new(device, uniforms, model.instance.draws.len());
        Ok(Self {
            main_entity,
            render_entity,
            draw_function: context.draw_function,
            phases: std::array::from_fn(|_| SortedRenderPhase::default()),
            prepared_phases: 0,
            previous_items: Default::default(),
            display_scratch: Vec::new(),
            phase_builds: 0,
            phase_items_built: 0,
            encoded_standard_meshes: AtomicU64::new(0),
            encoded_standard_images: AtomicU64::new(0),
            encoded_borrowed_targets: AtomicU64::new(0),
            borrowed_target_images,
            view,
            revision: 0,
            resource_generation: model.view.resource_generation,
            gpu_generation,
            depth16: model.instance.depth16,
            publication: ConsumerCursor::default(),
            domain_cursor: DomainCursor::default(),
            blur: model
                .instance
                .blur
                .map(|blur| crate::world_scene::blur_owner::Gpu::new(device, queue, model, blur)),
            drift_ext,
            geometries,
            dynamic_geometries: model
                .instance
                .geometries
                .iter()
                .enumerate()
                .filter_map(|(index, g)| g.dynamic.then_some(index))
                .collect(),
            textures,
            dynamic_images: model
                .instance
                .dynamic_textures
                .iter()
                .map(|(index, revision)| {
                    (*index, (loaded_images[*index].texture.clone(), *revision))
                })
                .collect(),
            coating_images,
            material_environments: model
                .instance
                .materials
                .iter()
                .map(|material| material_environment(material, model.instance.toon_texture))
                .collect(),
            white,
            _layouts: layouts,
            #[cfg(target_os = "macos")]
            _panel_leases: panel_leases,
            viewport_identity,
            parameters,
            uniform_values: Vec::new(),
            uniform_inheritance: vec![usize::MAX; model.instance.draws.len()],
            uniform_slots: vec![usize::MAX; model.instance.draws.len()],
            uniform_staged_slots: vec![usize::MAX; model.instance.draws.len()],
            uniform_draws: Vec::new(),
            uniform_current: false,
            vertex_scratch,
            geometry_uploads,
            initial_geometry: Some(Token {
                revision: model.view.revision,
                resource_generation: model.view.resource_generation,
            }),
            pipelines,
            pipeline_fog_modes,
            variants,
            fog_variants,
            material_fog_modes,
            fog_profiles: fog_capability::Selection::new(model.instance.draws.len()),
            identity_skin,
            material_pipelines,
            drift_display,
            mergeable_materials: model
                .instance
                .materials
                .iter()
                .map(|m| m.values[20] == 0.)
                .collect(),
            outlines: model
                .instance
                .draws
                .iter()
                .map(|d| model.instance.materials[d.material].values[26] == 2.)
                .collect(),
            order: vec![],
            resolved: vec![usize::MAX; model.instance.draws.len()],
            draws: model
                .instance
                .draws
                .iter()
                .map(|d| (d.geometry, d.first, d.count))
                .collect(),
            materials: model.instance.draws.iter().map(|d| d.material).collect(),
            flips: vec![false; model.instance.draws.len()],
            compressed,
            fallback,
        })
    }
    pub fn needs_prepare(&self, gpu_generation: u64, token: Token) -> bool {
        self.publication.needs_prepare(gpu_generation, token)
    }
    pub fn prepared_token(&self, gpu_generation: u64) -> Option<Token> {
        self.publication.prepared_token(gpu_generation)
    }
    pub fn needs_submission(&self) -> bool {
        self.publication.needs_submission()
    }
    pub fn acknowledge(&mut self, gpu_generation: u64, token: Token) -> bool {
        self.publication.submitted(gpu_generation, token)
    }
    pub fn required_domains(
        &self,
        gpu_generation: u64,
        token: Token,
        publication: Option<Publication>,
    ) -> Domains {
        self.domain_cursor
            .required(gpu_generation, token, publication)
    }
    pub fn prepared_domains_match(
        &self,
        gpu_generation: u64,
        token: Token,
        publication: Option<Publication>,
    ) -> bool {
        self.domain_cursor
            .matches(gpu_generation, token, publication)
    }
    pub fn update(
        &mut self,
        model: &RenderScene<'_>,
        queue: &wgpu::Queue,
        gpu_generation: u64,
        publication: Option<Publication>,
        #[cfg(target_os = "macos")] staging: (&wgpu::Device, &mut uploads::Uploads),
    ) -> Result<(), &'static str> {
        #[cfg(target_os = "macos")]
        let writes = &mut uploads::Writer {
            device: staging.0,
            queue,
            uploads: staging.1,
        };
        #[cfg(not(target_os = "macos"))]
        let writes = queue;
        let token = Token {
            revision: model.view.revision,
            resource_generation: model.view.resource_generation,
        };
        // Only a successful view publication advances Token. Writer-domain
        // notifications may precede a partial failure and cannot publish it.
        if !self.publication.needs_prepare(gpu_generation, token) {
            return Ok(());
        }
        // A new token can change order, batch keys or uniform offsets. Failed
        // updates also invalidate old queues, while retaining their capacity.
        self.prepared_phases = 0;
        for (phase, previous) in self.phases.iter_mut().zip(&mut self.previous_items) {
            if !phase.items.is_empty() {
                *previous = std::mem::take(&mut phase.items);
            }
        }
        let required = self
            .domain_cursor
            .required(gpu_generation, token, publication);
        // Resource-generation changes rebuild the view. Within one generation
        // a static source is immutable: never ACK new columns with an old
        // allocation merely because its metadata is still ready.
        if required.intersects(Domains::GEOMETRY | Domains::PALETTE) {
            if model.instance.geometries.len() != self.geometries.len() {
                return Err("Native geometry membership changed without resource generation");
            }
            for (lease, source) in self.geometries.iter().zip(model.instance.geometries) {
                if let GeometryLease::Standard(lease) = lease {
                    if !lease.matches(source, gpu_generation) {
                        return Err(
                            "Immutable MeshAllocator source changed without resource generation",
                        );
                    }
                }
            }
        }
        if required.intersects(Domains::TEXTURE) {
            if model.assets.textures.len() != self.textures.len() {
                return Err("Native image membership changed without resource generation");
            }
            for (index, binding) in self.textures.iter().enumerate() {
                let texture = model.texture(index).ok_or("Texture publication missing")?;
                if !DeviceAssets::binding_target_matches(binding, texture.borrowed_target) {
                    return Err("Borrowed target changed without resource generation");
                }
                if let Some(source) = asset_leases::immutable_image_source(
                    &model.assets.textures,
                    model.instance.dynamic_textures,
                    model.instance.texture_overrides,
                    index,
                ) {
                    if !DeviceAssets::binding_source_matches(binding, source) {
                        return Err(
                            "Immutable GpuImage source changed without resource generation",
                        );
                    }
                }
            }
        }
        #[cfg(feature = "diagnostics")]
        let texture_refresh_trace = crate::diagnostics::span(14);
        if let (Some(gpu), Some(blur)) = (&mut self.blur, model.instance.blur) {
            gpu.plan = blur.plan.clone();
        }
        if let Some(drift) = &mut self.drift_ext {
            drift.update(model, queue);
        }
        if required.intersects(Domains::TEXTURE) {
            for (index, (image, revision)) in &mut self.dynamic_images {
                let current = *model
                    .instance
                    .dynamic_textures
                    .get(index)
                    .ok_or("Coating GPU texture revision missing")?;
                if *revision != current {
                    let source = model.texture(*index).ok_or("Texture publication missing")?;
                    if source.borrowed_target.is_some() {
                        return Err("Borrowed Port target cannot accept CPU texture uploads");
                    }
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: image,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &source.data,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(source.layout[1] * 4),
                            rows_per_image: None,
                        },
                        wgpu::Extent3d {
                            width: source.layout[1],
                            height: source.layout[2],
                            depth_or_array_layers: 1,
                        },
                    );
                    *revision = current;
                }
            }
        }

        #[cfg(feature = "diagnostics")]
        drop(texture_refresh_trace);
        let mut uniform_staging = None;
        if required.intersects(Domains::UNIFORMS) {
            #[cfg(feature = "diagnostics")]
            let uniform_stage_trace = crate::diagnostics::span(15);
            // Preserve complete ordered texture validation before coating/row
            // expansion. Scratch slots do not replace the accepted GPU mapping
            // until the original queue publication succeeds.
            prepare_dense_uniforms(
                &model.view.order,
                |draw| {
                    model.instance.materials[model.instance.draws[draw].material].values[0] as i32
                },
                &mut self.resolved,
                &mut self.uniform_inheritance,
                &mut self.uniform_staged_slots,
                &mut self.uniform_draws,
            )?;
            if let Some(drift) = &mut self.drift_ext {
                drift.prepare_draw_groups(model, &self.uniform_draws, &self.resolved);
            }
            // Only visible unique draw rows are shader-addressable. Hidden old tail
            // data need not be zeroed because no accepted binding points to it.
            // Duplicated draws keep the old shared-row semantics and cannot grow
            // the publication beyond the sealed GPU capacity of model.instance.draws.len().
            let words = self.uniform_draws.len() * 128;
            let was_current =
                uniform_prefix_current(self.uniform_current, self.uniform_values.len(), words);
            self.uniform_current = false;
            self.uniform_values.resize(words, 0.);
            let mut changed = None;
            let rotation = [
                1.,
                0.,
                0.,
                0.,
                0.,
                6.123233995736766e-17,
                1.,
                0.,
                0.,
                -1.,
                6.123233995736766e-17,
                0.,
                0.,
                0.,
                0.,
                1.,
            ];
            for (slot, i) in self.uniform_draws.iter().enumerate() {
                let mut expanded = [0f32; 128];
                let base = uniform_base_row(&model.view.uniforms, *i, self.uniform_inheritance[*i]);
                expanded[..64].copy_from_slice(&base);
                expanded[96] = model.view.viewport[0] as f32;
                expanded[97] = model.view.viewport[1] as f32;
                if base[60] == 5. || base[60] == 8. || base[60] == 9. {
                    for k in 0..16 {
                        expanded[64 + k] = model.view.draw_world[*i][k] as f32;
                    }
                }
                if base[60] == 8. || base[60] == 9. {
                    let material = model.instance.draws[*i].material;
                    let maps = model
                        .instance
                        .drift_pbr
                        .as_ref()
                        .and_then(|config| config.material_maps.get(material));
                    expanded[104..108].copy_from_slice(&[
                        model.view.camera_world[12] as f32,
                        model.view.camera_world[13] as f32,
                        model.view.camera_world[14] as f32,
                        if maps.is_some_and(|slots| slots.reflection >= 0) {
                            1.
                        } else {
                            0.
                        },
                    ]);
                    expanded[110] = maps.map_or(0., |slots| slots.emissive_strength);
                    if base[50] == 2. {
                        let subsurface =
                            maps.and_then(|slots| slots.subsurface).unwrap_or([1.0; 4]);
                        expanded[100..104].copy_from_slice(&subsurface);
                    }
                }
                if [1., 7.].contains(&base[60]) {
                    let material = &model.instance.materials[model.instance.draws[*i].material];
                    let world = *model
                        .view
                        .coating_world
                        .get(*i)
                        .ok_or("Coating matrix publication missing")?;
                    let client = if material.values[26] == 1.
                        && model.instance.draws[*i]
                            .source
                            .scene()
                            .is_some_and(|source| source < model.instance.source_count)
                    {
                        model.view.draw_client[*i]
                    } else {
                        openkart_simulation::app_runtime::matrix_multiply(rotation, world)
                    };
                    for k in 0..16 {
                        expanded[64 + k] = client[k] as f32;
                    }
                    if let Some(coating) =
                        &model.instance.materials[model.instance.draws[*i].material].coating
                    {
                        let inverse = openkart_simulation::app_runtime::matrix_inverse(client);
                        for k in 0..16 {
                            expanded[80 + k] = inverse[k] as f32;
                        }
                        expanded[100..104].copy_from_slice(&[
                            coating[2] as f32,
                            coating[3] as f32,
                            coating[4] as f32,
                            coating[1] as f32,
                        ]);
                        expanded[104..108].copy_from_slice(&[
                            model.view.camera_world[12] as f32,
                            -model.view.camera_world[14] as f32,
                            model.view.camera_world[13] as f32,
                            coating[0] as f32,
                        ]);
                        expanded[108..110].copy_from_slice(&[coating[5] as f32, coating[6] as f32]);
                    }
                }
                let material = model.instance.draws[*i].material;
                expanded[124..128]
                    .copy_from_slice(model.view.toon_tints.get(*i).unwrap_or(&[0.; 4]));
                self.fog_profiles.stage(
                    *i,
                    if self.fog_variants == 2 {
                        self.material_fog_modes[material]
                    } else {
                        None
                    },
                    &expanded,
                );
                stage_uniform_row(
                    &mut self.uniform_values,
                    slot * 128,
                    &expanded,
                    &mut changed,
                );
            }
            #[cfg(feature = "diagnostics")]
            drop(uniform_stage_trace);
            uniform_staging = Some((was_current, changed));
        }
        #[cfg(feature = "diagnostics")]
        let geometry_upload_trace = crate::diagnostics::span(16);
        // Membership is fixed for this resource generation, in original index
        // order. Actor/morph/bank registration happens before sealing; late FX
        // registration and event expansion must advance resource_generation.
        // This replaces the old full scan with its cached GPU-dynamic predicate.
        // Domain notifications skip unrelated output classes; within affected
        // classes the original ordered accepted-prefix checks remain mandatory.
        if required.intersects(Domains::GEOMETRY | Domains::PALETTE)
            && self.initial_geometry != Some(token)
        {
            for &i in &self.dynamic_geometries {
                let g = &model.instance.geometries[i];
                let gpu = self.geometries[i].custom()?;
                if g.vertices.len() / 9 > g.vertex_capacity || g.indices.len() > g.index_capacity {
                    return Err("Dynamic actor geometry capacity");
                }
                // GPU skin uses its immutable rest/attribute buffer, so the
                // per-frame CPU-interleaved vertices were computed but unused.
                if required.intersects(Domains::GEOMETRY) && g.skin.is_none() {
                    let target = &gpu.vertices;
                    let columns = [g.vertices.revision(), g.normals.revision()];
                    let bytes = g.vertices.len() / 9 * 12 * 4;
                    if self
                        .geometry_uploads
                        .matches_revision(i, 1, columns, bytes, target.size())
                    {
                        #[cfg(feature = "diagnostics")]
                        crate::diagnostics::upload(1, bytes, 0);
                    } else if bytes != 0 {
                        interleave_into(g, &mut self.vertex_scratch);
                        let vertices = bytemuck::cast_slice(&self.vertex_scratch);
                        let write = !self.geometry_uploads.matches(i, 1, vertices, target.size());
                        if write {
                            writes.write_buffer(target, 0, vertices);
                            self.geometry_uploads.accept(i, 1, vertices, target.size());
                        }
                        self.geometry_uploads
                            .accept_revision(i, 1, columns, bytes, target.size());
                        #[cfg(feature = "diagnostics")]
                        crate::diagnostics::upload(
                            1,
                            vertices.len(),
                            if write { vertices.len() } else { 0 },
                        );
                    }
                }
                if required.intersects(Domains::GEOMETRY) && !g.indices.is_empty() {
                    let target = &gpu.indices;
                    let indices = bytemuck::cast_slice(&g.indices);
                    let columns = [g.indices.revision(), Some(0)];
                    let write = !self.geometry_uploads.matches_revision(
                        i,
                        2,
                        columns,
                        indices.len(),
                        target.size(),
                    ) && !self.geometry_uploads.matches(i, 2, indices, target.size());
                    if write {
                        writes.write_buffer(target, 0, indices);
                        self.geometry_uploads.accept(i, 2, indices, target.size());
                    }
                    self.geometry_uploads.accept_revision(
                        i,
                        2,
                        columns,
                        indices.len(),
                        target.size(),
                    );
                    #[cfg(feature = "diagnostics")]
                    crate::diagnostics::upload(
                        2,
                        indices.len(),
                        if write { indices.len() } else { 0 },
                    );
                }
                if required.intersects(Domains::PALETTE) {
                    if let (Some(skin), Some(data)) = (&gpu.skin, &g.skin) {
                        let palette = bytemuck::cast_slice(&data.palette);
                        let columns = [data.palette.revision(), Some(0)];
                        let write =
                            !self.geometry_uploads.matches_revision(
                                i,
                                3,
                                columns,
                                palette.len(),
                                skin.palette.size(),
                            ) && !self
                                .geometry_uploads
                                .matches(i, 3, palette, skin.palette.size());
                        if write {
                            writes.write_buffer(&skin.palette, 0, palette);
                            self.geometry_uploads
                                .accept(i, 3, palette, skin.palette.size());
                        }
                        self.geometry_uploads.accept_revision(
                            i,
                            3,
                            columns,
                            palette.len(),
                            skin.palette.size(),
                        );
                        #[cfg(feature = "diagnostics")]
                        crate::diagnostics::upload(
                            3,
                            palette.len(),
                            if write { palette.len() } else { 0 },
                        );
                    }
                }
                // Optimization note (world-geometry-revisions): the exact accepted-byte
                // cache is bounded to 2MiB actual Vec capacity/4096 entries per
                // GpuWorld, preserving original prefix-write order and retries.
                // Column writer stamps now skip unchanged vertex/normal, index
                // and palette prefixes after the original capacity validation.
                // Changed/unknown stamps retain exact accepted-byte checks;
                // material metadata still uses exact parameter row publication.
                // More selective callback/material writer tracking has gain
                // NOT_MEASURED; retain partial writes, retries and overflow fallback.
            }
        }
        #[cfg(feature = "diagnostics")]
        drop(geometry_upload_trace);
        #[cfg(feature = "diagnostics")]
        let _uniform_finish_trace = crate::diagnostics::span(17);
        if required.intersects(Domains::GEOMETRY | Domains::ORDER) {
            for (i, d) in model.instance.draws.iter().enumerate() {
                self.draws[i] = (d.geometry, d.first, d.count);
            }
        }
        // Expand with the original arithmetic before splitting exact words into
        // camera/object/material banks. Per-draw projections and texture
        // inheritance remain addressable; only identical packed rows share slots.
        if let Some((was_current, changed)) = uniform_staging {
            // Exact equality includes row count and a successful prior upload.
            // The draw-to-slot mapping and fog selection still publish below.
            let uploaded = self.parameters.stage_and_upload(
                writes,
                &self.uniform_values,
                was_current && changed.is_none(),
            )?;
            #[cfg(feature = "diagnostics")]
            crate::diagnostics::upload_writes(
                0,
                model.instance.draws.len() * 512,
                uploaded.uploaded_bytes.iter().sum(),
                uploaded
                    .uploaded_bytes
                    .iter()
                    .filter(|bytes| **bytes != 0)
                    .count(),
            );
            #[cfg(not(feature = "diagnostics"))]
            let _ = uploaded;
            self.uniform_current = true;
            std::mem::swap(&mut self.uniform_slots, &mut self.uniform_staged_slots);
            self.fog_profiles.accept();
        }
        if required.intersects(Domains::ORDER | Domains::TRANSFORM) {
            self.order.clone_from(&model.view.order);
            self.flips.clone_from(&model.view.flips);
        }
        self.initial_geometry = None;
        self.revision = model.view.revision;
        self.domain_cursor
            .prepared(gpu_generation, token, publication);
        self.publication.prepared(gpu_generation, token);
        Ok(())
    }
    pub(crate) fn architecture_stats(&self) -> serde_json::Value {
        let phases: Vec<_> = (0..5)
            .map(|phase| {
                let authored = self.authored_draws(phase).count();
                let prepared = self.phase_prepared(phase);
                let batches = if prepared {
                    self.phases[phase as usize].items.len()
                } else {
                    // Preserve the diagnostic breakdown of possible variants.
                    // Enumerate unused variants only when asked for statistics.
                    draw_batches::ordered(self.authored_draws(phase)).count()
                };
                let fog_specialized = self.authored_draws(phase).filter(|draw| self.pipeline_fog_modes[draw.key.pipeline].is_some()).count();
                serde_json::json!({"phase":phase,"prepared":prepared,"authoredDraws":authored,"batches":batches,"fogSpecializedAuthoredDraws":fog_specialized})
            })
            .collect();
        let optimized = self
            .order
            .iter()
            .filter(|&&draw| self.fog_profiles.accepted(draw) == 1)
            .count();
        serde_json::json!({"view":self.view,"gpuSkinnedMeshes":self.geometries.iter().filter(|mesh|mesh.has_skin()).count(),
            "fogSpecialization":{"eligibleMaterials":self.material_fog_modes.iter().filter(|mode|mode.is_some()).count(),"acceptedOptimizedRows":optimized,"acceptedGenericRows":self.order.len()-optimized,"families":self.fog_variants},"parameterBanks":self.parameters.stats(),
            "drawBatches":phases,"bevyRenderPhase":"SortedRenderPhase<P872ScenePhaseItem>","phaseItems":self.phases.iter().map(|phase|phase.items.len()).sum::<usize>(),
            "phaseBuilds":self.phase_builds,"phaseItemsBuilt":self.phase_items_built,
            "standardFacilityConsumption":{"encodedMeshes":self.encoded_standard_meshes.load(Ordering::Relaxed),
                "encodedImages":self.encoded_standard_images.load(Ordering::Relaxed),
                "scope":"Actual phase draw encodes using allocator slices / standard GpuImage bindings; not GPU completion."},
            "targetBorrowConsumption":{"boundImages":self.borrowed_target_images,"encodedBindings":self.encoded_borrowed_targets.load(Ordering::Relaxed),
                "scope":"Actual phase draw encodes binding existing Port target images; no CPU image or additional upload."},
            "scope":"Actual Bevy sorted render phase items dispatch the preserved P872 custom draw function."})
    }
    pub(crate) fn submitted_indices(&self, draw: usize) -> u32 {
        let Some(&(geometry, first, count)) = self.draws.get(draw) else {
            return 0;
        };
        if count > 0
            && self.order.contains(&draw)
            && self
                .phases
                .iter()
                .flat_map(|phase| &phase.items)
                .any(|item| {
                    item.draw.key.geometry == geometry
                        && item.draw.first <= first
                        && item.draw.first + item.draw.count >= first + count
                })
        {
            count
        } else {
            0
        }
    }

    fn authored_draws(&self, phase: u32) -> impl Iterator<Item = draw_batches::Item> + '_ {
        self.order.iter().filter_map(move |i| {
            if ((phase == 1 || phase == 4) && self.outlines[*i])
                || (phase == 2 && !self.outlines[*i])
            {
                return None;
            }
            let (geometry, first, count) = self.draws[*i];
            if count == 0 {
                return None;
            }
            // Reuse the existing target-oriented shader and opposite winding
            // pipeline: reflecting clip Y changes both raster orientation and
            // front faces. No new shader/pipeline family is compiled for races.
            let drift_display = self.drift_display.get(*i).copied().flatten();
            let is_hdr = self.drift_ext.is_some() && drift_display.is_none();
            let fog_choice = if self.drift_ext.is_some() {
                0
            } else {
                self.fog_profiles.accepted(*i)
            };
            let material_start =
                drift_display.unwrap_or(self.materials[*i] * 2 * self.variants * self.fog_variants);
            let flipped = self.flips[*i] ^ (phase >= 3);
            let variant = usize::from(flipped) * self.variants
                + usize::from(self.geometries[geometry].has_skin())
                + if phase >= 2 { self.variants / 2 } else { 0 };
            let pipeline = self.material_pipelines
                [material_start + variant * self.fog_variants + fog_choice]
                [usize::from(phase == 2)];
            Some(draw_batches::Item {
                key: draw_batches::Key {
                    pipeline,
                    geometry,
                    texture: self.resolved[*i],
                    environment: self.material_environments[self.materials[*i]],
                    drift_group: self
                        .drift_ext
                        .as_ref()
                        .filter(|_| is_hdr)
                        .map(|d| d.draw_group(*i)),
                    parameters: self.parameters.draw_offsets(self.uniform_slots[*i]),
                },
                first,
                count,
                mergeable: !self.outlines[*i] && self.mergeable_materials[self.materials[*i]],
                drift_translucent: is_hdr && !self.mergeable_materials[self.materials[*i]],
            })
        })
    }
    pub(crate) fn prepare_phases(&mut self, requested: u8) {
        let missing = requested & !self.prepared_phases;
        for phase in 0..self.phases.len() {
            if missing & (1 << phase) == 0 {
                continue;
            }
            let mut items = std::mem::take(&mut self.previous_items[phase]);
            let mut display = std::mem::take(&mut self.display_scratch);
            let rebuilt = draw_batches::refresh(
                &mut items,
                &mut display,
                self.drift_ext.is_some(),
                draw_batches::ordered(self.authored_draws(phase as u32)),
                |item| &item.draw,
                |ordinal, draw| self.phase_item(ordinal, draw),
            );
            self.display_scratch = display;
            self.phase_builds += 1;
            self.phase_items_built += rebuilt as u64;
            // Items were appended in ascending sort-key order from the
            // published draw stream. Bevy renders this list as supplied.
            self.phases[phase].items = items;
            self.prepared_phases |= 1 << phase;
        }
    }
    fn phase_item(&self, ordinal: usize, draw: draw_batches::Item) -> ScenePhaseItem {
        ScenePhaseItem {
            render_entity: self.render_entity,
            main_entity: self.main_entity.into(),
            ordinal,
            draw,
            draw_function: self.draw_function,
            batch: 0..1,
            extra: PhaseItemExtraIndex::None,
        }
    }
    /// Actual shader-addressable content for a submitted native HUD view.
    /// Revisions, frame clocks and host telemetry are deliberately excluded.
    pub(crate) fn hud_content_fingerprint(&self, capture_content: bool) -> Option<u64> {
        crate::native_scene_graph::capture_fingerprint(capture_content, || {
            let mut hash = crate::native_scene_graph::fingerprint(
                crate::native_scene_graph::HASH_SEED,
                bytemuck::cast_slice(&self.uniform_values),
            );
            for &draw in &self.order {
                hash = crate::native_scene_graph::fingerprint(hash, &(draw as u64).to_le_bytes());
                hash = crate::native_scene_graph::fingerprint(
                    hash,
                    &(self.resolved[draw] as u64).to_le_bytes(),
                );
                let (geometry, first, count) = self.draws[draw];
                for value in [geometry as u64, first as u64, count as u64] {
                    hash = crate::native_scene_graph::fingerprint(hash, &value.to_le_bytes());
                }
            }
            hash
        })
    }
    pub fn render_phase_in_world<'w>(
        &'w self,
        world: &'w bevy::prelude::World,
        pass: &mut TrackedRenderPass<'w>,
        phase: u32,
        viewport: Option<&'w BindGroup>,
    ) -> Result<(), DrawError> {
        let items = &self.phases[phase as usize].items;
        let end = self.drift_display_range(phase).start;
        pass.set_bind_group(3, viewport.unwrap_or(&self.viewport_identity), &[]);
        if end == items.len() {
            self.phases[phase as usize].render(pass, world, self.render_entity)
        } else {
            self.phases[phase as usize].render_range(pass, world, self.render_entity, 0..end)
        }
    }
    pub(crate) fn phase_prepared(&self, phase: u32) -> bool {
        (phase as usize) < self.phases.len() && self.prepared_phases & (1 << phase) != 0
    }
    pub(crate) fn drift_display_range(&self, phase: u32) -> std::ops::Range<usize> {
        let items = &self.phases[phase as usize].items;
        let display = if self.drift_ext.is_some() {
            items
                .iter()
                .rev()
                .take_while(|item| item.draw.key.drift_group.is_none())
                .count()
        } else {
            0
        };
        items.len() - display..items.len()
    }
    pub(crate) fn drift_opaque_range_end(&self, phase: u32) -> (usize, usize) {
        let items = &self.phases[phase as usize].items[..self.drift_display_range(phase).start];
        let split = items
            .iter()
            .position(|item| item.draw.drift_translucent)
            .unwrap_or(items.len());
        (split, items.len())
    }

    pub(crate) fn render_drift_range<'w>(
        &'w self,
        world: &'w bevy::prelude::World,
        pass: &mut TrackedRenderPass<'w>,
        phase: u32,
        viewport: Option<&'w BindGroup>,
        range: std::ops::Range<usize>,
    ) -> Result<(), DrawError> {
        pass.set_bind_group(3, viewport.unwrap_or(&self.viewport_identity), &[]);
        self.phases[phase as usize].render_range(pass, world, self.render_entity, range)
    }
    /// Resolve the bindings used by actual draws, not every unused source slot.
    /// Port calls this for the complete command stream before opening a pass.
    pub(crate) fn depth_format(&self, phase: u32) -> wgpu::TextureFormat {
        if self.depth16 && phase != 2 {
            wgpu::TextureFormat::Depth16Unorm
        } else {
            wgpu::TextureFormat::Depth32Float
        }
    }
    pub(crate) fn has_target_borrows(&self) -> bool {
        self.borrowed_target_images != 0
    }
    pub(crate) fn validate_target_reads(
        &self,
        phase: u32,
        destination: &wgpu::Texture,
    ) -> Result<(), &'static str> {
        let phase = self
            .phases
            .get(phase as usize)
            .ok_or("P872 render phase outside plan")?;
        for item in &phase.items {
            let images = self.draw_images(&item.draw.key);
            if images.samples_target(destination) {
                return Err("Native scene target sampling aliases its destination");
            }
        }
        Ok(())
    }
    fn draw_images(&self, key: &draw_batches::Key) -> &ImageBindings {
        if let Some(environment) = key.environment {
            &self.coating_images[&(key.texture, environment)]
        } else if key.texture == usize::MAX {
            &self.white
        } else {
            &self.textures[key.texture]
        }
    }
    fn encode_item<'w>(
        &'w self,
        world: &'w bevy::prelude::World,
        pass: &mut TrackedRenderPass<'w>,
        item: &draw_batches::Item,
    ) -> Result<(), DrawError> {
        let draw_batches::Key {
            pipeline,
            geometry,
            parameters,
            ..
        } = item.key;
        #[cfg(feature = "perf-timing")]
        if let Some((key, first)) = &self.pipelines[pipeline].timing {
            first.call_once(|| {
                crate::perf_timing::event(format_args!(
                    "pipeline_bind generation={} key={key:?}",
                    self.pipelines[pipeline].generation
                ))
            });
        }
        pass.set_render_pipeline(&self.pipelines[pipeline]);
        let images = self.draw_images(&item.key);
        if let (Some(drift), Some(group)) = (&self.drift_ext, item.key.drift_group) {
            pass.set_bind_group(0, drift.bind_group(group), &[]);
        } else {
            pass.set_bind_group(0, images, &[]);
        }
        pass.set_bind_group(1, self.parameters.group(), &parameters);
        let geometry = &self.geometries[geometry];
        match geometry {
            GeometryLease::Standard(lease) => {
                let slices = lease
                    .slices(world.resource::<MeshAllocator>(), item.first, item.count)
                    .map_err(DrawError::RenderCommandFailure)?;
                pass.set_vertex_buffer(0, slices.vertices);
                let index_offset = slices.indices.offset();
                pass.set_index_buffer(slices.indices, index_offset, wgpu::IndexFormat::Uint32);
                pass.set_bind_group(2, &self.identity_skin, &[]);
            }
            GeometryLease::Custom(gpu) => {
                pass.set_vertex_buffer(0, gpu.vertices.slice(..));
                if let Some(skin) = &gpu.skin {
                    pass.set_vertex_buffer(1, skin.rest.slice(..));
                    pass.set_bind_group(2, &skin.group, &[]);
                } else {
                    pass.set_bind_group(2, &self.identity_skin, &[]);
                }
                pass.set_index_buffer(gpu.indices.slice(..), 0, wgpu::IndexFormat::Uint32);
            }
        }
        pass.draw_indexed(item.first..item.first + item.count, 0, 0..1);
        if matches!(geometry, GeometryLease::Standard(_)) {
            self.encoded_standard_meshes.fetch_add(1, Ordering::Relaxed);
        }
        if images.samples_standard(item.key.environment.is_some()) {
            self.encoded_standard_images.fetch_add(1, Ordering::Relaxed);
        }
        if images.samples_borrowed(item.key.environment.is_some()) {
            self.encoded_borrowed_targets
                .fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

// Optimization note (world-uniform-sparse-writes): camera/object/material banks now
// share exact packed rows, retaining the original 128-word expansion as oracle.
// Each bank merges changed words into one aligned write, including gaps. Sparse
// writes or a different material storage layout have gain NOT_MEASURED; compare
// bind overhead, row bits, inheritance, growth, retries and both-backend pixels.

// Optimization note (world-shader-capabilities): kind/alpha remain immutable; fog
// mode uses a staged-row guard with a prebuilt generic fallback. UV controllers,
// texture inheritance and colors retain
// original uniform/f32 expressions. Further specialization/native shader rewrites
// have gain NOT_MEASURED; prove animated materials, all capabilities, cold pipeline
// count, GL/GPU pixels, restoration and independent full-frame A/B first.

// Optimization note (m2-toon-client-publication): source scenes shade with their
// original resource client matrix, excluding outer actor/socket placement;
// M3/coating consume the actual draw/matrix-source world. Cached native values
// avoid host matrices and stale TLS reads. Cache fusion is NOT_MEASURED; require
// independent attached Toon images, inverse/nonuniform/phase and CPU/GPU A/B.

#[cfg(test)]
mod ownership_tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    fn panel_warmup_covers_both_orientations_and_windings_without_skin_or_fog() {
        let mut material = [0.; 32];
        material[4] = 1.;
        material[20..27].copy_from_slice(&[1., 2., 3., 4., 5., 6., 2.]);
        material[31] = 11.;
        let keys = panel_keys(&material, true, false);
        for (key, (flip, oriented)) in keys.into_iter().zip([(0, 0), (0, 1), (1, 0), (1, 1)]) {
            assert_eq!(
                key,
                [1, 2, 3, 4, 5, 6, flip, 0, oriented, 2, 1, 11, u32::MAX, 0]
            );
        }
        assert_eq!(
            &panel_keys(&material, false, true)[0][9..],
            &[u32::MAX, u32::MAX, 11, u32::MAX, 1]
        );
    }

    #[test]
    fn image_bindings_include_only_the_environment_the_shader_consumes() {
        let mut material = crate::world_scene::Material {
            values: [0.; 32],
            coating: None,
        };
        for kind in [0., 2., 3., 4., 5., 6.] {
            material.values[26] = kind;
            assert_eq!(material_environment(&material, Some(8)), None);
        }
        for kind in [1., 7., 7.00000001] {
            material.values[26] = kind;
            assert_eq!(material_environment(&material, Some(8)), Some(8));
            assert_eq!(material_environment(&material, None), None);
        }
        material.coating = Some([0.; 16]);
        material.values[27] = 5.;
        assert_eq!(material_environment(&material, Some(8)), Some(5));
        material.coating = None;
        material.values[26] = 8.;
        material.values[27] = -1.;
        assert_eq!(material_environment(&material, Some(8)), None);
        material.values[27] = 5.;
        assert_eq!(material_environment(&material, Some(8)), Some(5));
    }
    // Immutable identity/sharing, COW, stale generation and final-reference
    // behavior now exercise the actual standard source leases in mesh_allocator.
}

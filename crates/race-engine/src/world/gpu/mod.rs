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
use uniform_publication::prepare_dense_uniforms;
mod geometry_publication;
use crate::gpu_publication::{ConsumerCursor, DomainCursor, Domains, Publication, Token};
use geometry_publication::UploadCache;
mod asset_leases;
mod device_resources;
mod draw_batches;
pub(crate) mod drift_pbr;
mod fog_capability;
mod frame_uploads;
mod parameters;
#[cfg(target_os = "macos")]
pub(crate) mod uploads;
use asset_leases::{DeviceAssets, ImageBindings, Layouts, PipelineLease};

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
        10. => 10,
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
    let count = g.vertices.len() / 9;
    if g.normals.len() >= count * 3 || g.normals.is_empty() {
        let mut normals = g.normals.chunks_exact(3);
        for v in g.vertices.chunks_exact(9) {
            out.extend_from_slice(v);
            out.extend_from_slice(normals.next().unwrap_or(&[0.; 3]));
        }
        return;
    }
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
            let mut items = std::mem::take(&mut self.phases[phase].items);
            let mut display = std::mem::take(&mut self.display_scratch);
            draw_batches::emit_in_phase_order(
                &mut display,
                self.drift_ext.is_some(),
                draw_batches::ordered(self.authored_draws(phase as u32)),
                |draw| items.push(self.phase_item(phase, items.len(), draw)),
            );
            let count = items.len();
            if let Some(head) = items.first_mut() {
                head.batch.end = phase::head_batch_len(count, self.drift_ext.is_some());
            }
            self.display_scratch = display;
            self.phase_builds += 1;
            self.phase_items_built += items.len() as u64;
            // Items were appended in ascending sort-key order from the
            // published draw stream. Bevy renders this list as supplied.
            self.phases[phase].items = items;
            self.prepared_phases |= 1 << phase;
        }
    }
    fn phase_item(&self, phase: usize, ordinal: usize, draw: draw_batches::Item) -> ScenePhaseItem {
        ScenePhaseItem {
            render_entity: self.render_entity,
            main_entity: self.main_entity.into(),
            ordinal,
            phase: phase as u8,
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
        pass.set_bind_group(0, viewport.unwrap_or(&self.viewport_identity), &[]);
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
        pass.set_bind_group(0, viewport.unwrap_or(&self.viewport_identity), &[]);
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
    fn encode_batch<'w>(
        &'w self,
        world: &'w bevy::prelude::World,
        pass: &mut TrackedRenderPass<'w>,
        items: &[ScenePhaseItem],
    ) -> Result<(), DrawError> {
        // State is local to this callback. Never retain bindings across passes,
        // viewports or asset replacements. Each draw keeps its uniform offsets.
        let mut allocator = None;
        let mut pipeline_bound = None;
        let mut material = None;
        let mut standard = false;
        let mut borrowed = false;
        let (mut meshes, mut images_used, mut targets) = (0u64, 0u64, 0u64);
        for entry in items {
            let item = &entry.draw;
            let draw_batches::Key {
                pipeline,
                geometry,
                parameters,
                ..
            } = item.key;
            if pipeline_bound != Some(pipeline) {
                pipeline_bound = Some(pipeline);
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
            }
            let binding = item.key.image_binding();
            if material != Some(binding) {
                material = Some(binding);
                let images = self.draw_images(&item.key);
                standard = images.samples_standard(item.key.environment.is_some());
                borrowed = images.samples_borrowed(item.key.environment.is_some());
                if let (Some(drift), Some(group)) = (&self.drift_ext, item.key.drift_group) {
                    pass.set_bind_group(2, drift.bind_group(group), &[]);
                } else {
                    pass.set_bind_group(2, images, &[]);
                }
            }
            pass.set_bind_group(3, self.parameters.group(), &parameters);
            let geometry = &self.geometries[geometry];
            let (indices, base_vertex) = match geometry {
                GeometryLease::Standard(lease) => {
                    let slices = lease
                        .bindings(
                            *allocator.get_or_insert_with(|| world.resource::<MeshAllocator>()),
                            item.first,
                            item.count,
                            cfg!(target_os = "windows"),
                        )
                        .map_err(DrawError::RenderCommandFailure)?;
                    pass.set_vertex_buffer(0, slices.vertices);
                    let index_offset = slices.indices.offset();
                    pass.set_index_buffer(slices.indices, index_offset, wgpu::IndexFormat::Uint32);
                    pass.set_bind_group(1, &self.identity_skin, &[]);
                    (slices.draw, slices.base_vertex)
                }
                GeometryLease::Custom(gpu) => {
                    pass.set_vertex_buffer(0, gpu.vertices.slice(..));
                    if let Some(skin) = &gpu.skin {
                        pass.set_vertex_buffer(1, skin.rest.slice(..));
                        pass.set_bind_group(1, &skin.group, &[]);
                    } else {
                        pass.set_bind_group(1, &self.identity_skin, &[]);
                    }
                    pass.set_index_buffer(gpu.indices.slice(..), 0, wgpu::IndexFormat::Uint32);
                    (item.first..item.first + item.count, 0)
                }
            };
            pass.draw_indexed(indices, base_vertex, 0..1);
            meshes += u64::from(matches!(geometry, GeometryLease::Standard(_)));
            images_used += u64::from(standard);
            targets += u64::from(borrowed);
        }
        for (counter, count) in [
            (&self.encoded_standard_meshes, meshes),
            (&self.encoded_standard_images, images_used),
            (&self.encoded_borrowed_targets, targets),
        ] {
            if count != 0 {
                counter.fetch_add(count, Ordering::Relaxed);
            }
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

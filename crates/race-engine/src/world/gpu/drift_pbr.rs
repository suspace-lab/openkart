//! Isolated GPU owner for UE4 Next-Gen Drift tracks (`SceneInstance::drift_pbr`).
//!
//! Classic P872–P3563 views never instantiate `DriftGpuExt` (`Option<Box<DriftGpuExt>> = None`),
//! preserving 100% of original bind-group layouts, shaders, depth formats, and frame passes.
use super::{asset_leases::ImageLease, bevy_assets, GeometryLease, GpuWorld, Layouts};
use crate::world_scene::{drift_pbr_owner::DriftPbrConfig, RenderScene};
use bevy::render::{mesh::allocator::MeshAllocator, renderer::RenderDevice};
use std::{collections::BTreeMap, num::NonZeroU64, ops::Range, sync::Arc};
use wgpu::util::DeviceExt;

const SHADOW_MAP_DIM: u32 = 2048;
const BLOOM_MIPS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DriftGlobalsUniform {
    eye_to_sun_clip: [f32; 16],
    eye_to_world: [f32; 16],
    sun_dir_and_time: [f32; 4],
    sun_color_and_shadow_radius: [f32; 4],
    fog_color_and_density: [f32; 4],
    fog_height_and_inscatter: [f32; 4],
    camera_pos_and_exposure: [f32; 4],
    water_and_wind: [f32; 4],
    atmosphere_and_storage: [f32; 4],
    sky_diffuse_sh: [[f32; 4]; 7],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowGlobalsUniform {
    eye_to_sun_clip: [f32; 16],
}

struct BloomChain {
    size: [u32; 2],
    scene: wgpu::TextureView,
    down_views: [wgpu::TextureView; BLOOM_MIPS],
    down_groups: [wgpu::BindGroup; BLOOM_MIPS],
    up_groups: [wgpu::BindGroup; BLOOM_MIPS - 1],
    composite_group: wgpu::BindGroup,
    filmic_only_group: wgpu::BindGroup,
}

struct ContactOcclusion {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    nearest: wgpu::Sampler,
    projection: Option<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MaterialImages {
    base: usize,
    environment: usize,
    normal_orm: Option<usize>,
    l1_or_detail: Option<usize>,
    reflection: Option<usize>,
    emissive: Option<usize>,
}

impl MaterialImages {
    fn resolve(
        material: &crate::world_scene::Material,
        toon: Option<usize>,
        maps: Option<&crate::world_scene::drift_pbr_owner::MaterialMapSlots>,
        resolved_tex: usize,
    ) -> Self {
        Self {
            base: resolved_tex,
            environment: super::material_environment(material, toon).unwrap_or(usize::MAX),
            normal_orm: maps.and_then(|m| usize::try_from(m.normal_orm).ok()),
            l1_or_detail: maps.and_then(|m| usize::try_from(m.l1_or_detail).ok()),
            reflection: maps.and_then(|m| usize::try_from(m.reflection).ok()),
            emissive: maps.and_then(|m| usize::try_from(m.emissive).ok()),
        }
    }
}

fn draws_actor_shadow(m: &crate::world_scene::Material) -> bool {
    matches!(super::shader_kind(m.values[26]), 0 | 1 | 7)
        && m.values[20] == 0.
        && m.values[24] != 0.
}

struct ShadowMeshIndices {
    buffer: wgpu::Buffer,
    ranges: Vec<Range<u32>>,
}

impl ShadowMeshIndices {
    fn new(device: &wgpu::Device, model: &RenderScene<'_>) -> Result<Option<Self>, &'static str> {
        // Camera-space toon culling rewrites the color pass index buffer every
        // frame. Keep the authored triangles in a single immutable light-space
        // buffer and reuse each mesh's current vertex data and skin palette.
        let mut indices = Vec::new();
        let ranges = model
            .instance
            .geometries
            .iter()
            .map(|geometry| {
                let first = indices.len() as u32;
                if let Some(source) = &geometry.unculled_indices {
                    indices.extend_from_slice(source);
                }
                first..indices.len() as u32
            })
            .collect();
        if indices.is_empty() {
            return Ok(None);
        }
        let contents = bytemuck::cast_slice(&indices);
        if contents.len() as u64 > device.limits().max_buffer_size {
            return Err("Drift unculled shadow index buffer capacity");
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Drift unculled shadow indices"),
            contents,
            usage: wgpu::BufferUsages::INDEX,
        });
        Ok(Some(Self { buffer, ranges }))
    }
}

struct MaterialBindings {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    images: Vec<Arc<ImageLease>>,
    white: Arc<ImageLease>,
    normal_orm: (wgpu::TextureView, wgpu::Sampler),
    l1_or_detail: (wgpu::TextureView, wgpu::Sampler),
    ibl: (wgpu::TextureView, wgpu::Sampler),
    shadow_sampler: wgpu::Sampler,
    indices: BTreeMap<MaterialImages, u32>,
    groups: Vec<bevy::render::render_resource::BindGroup>,
}

impl MaterialBindings {
    fn prepare(
        &mut self,
        key: MaterialImages,
        shadow_view: &wgpu::TextureView,
        globals: &wgpu::Buffer,
    ) -> u32 {
        *self.indices.entry(key).or_insert_with(|| {
            let image = |slot| self.images.get(slot).unwrap_or(&self.white);
            let base = image(key.base);
            let env = image(key.environment);
            let optional = |slot: Option<usize>, fallback| {
                slot.and_then(|slot| self.images.get(slot))
                    .map_or(fallback, |img| (&img.view, &img.sampler))
            };
            let (normal, normal_sampler) =
                optional(key.normal_orm, (&self.normal_orm.0, &self.normal_orm.1));
            let (l1, l1_sampler) = optional(
                key.l1_or_detail,
                (&self.l1_or_detail.0, &self.l1_or_detail.1),
            );
            let (ibl, ibl_sampler) = optional(key.reflection, (&self.ibl.0, &self.ibl.1));
            let (emissive, emissive_sampler) =
                optional(key.emissive, (&self.white.view, &self.white.sampler));
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Drift material @group(0)"),
                layout: &self.layout,
                entries: &[
                    tex_entry(0, &base.view),
                    samp_entry(1, &base.sampler),
                    tex_entry(2, &env.view),
                    samp_entry(3, &env.sampler),
                    tex_entry(4, normal),
                    samp_entry(5, normal_sampler),
                    tex_entry(6, l1),
                    samp_entry(7, l1_sampler),
                    tex_entry(8, ibl),
                    samp_entry(9, ibl_sampler),
                    tex_entry(10, shadow_view),
                    samp_entry(11, &self.shadow_sampler),
                    wgpu::BindGroupEntry {
                        binding: 12,
                        resource: globals.as_entire_binding(),
                    },
                    tex_entry(13, emissive),
                    samp_entry(14, emissive_sampler),
                ],
            });
            let index = self.groups.len() as u32;
            self.groups.push(group.into());
            index
        })
    }
}

pub struct DriftGpuExt {
    config: Arc<DriftPbrConfig>,
    globals_buffer: wgpu::Buffer,
    shadow_globals_buffer: wgpu::Buffer,
    shadow_globals_group: wgpu::BindGroup,
    _shadow_texture: wgpu::Texture,
    shadow_view: wgpu::TextureView,
    _fallback_textures: Vec<wgpu::Texture>,
    materials: MaterialBindings,
    shadow_image_groups: Vec<bevy::render::render_resource::BindGroup>,
    shadow_white_group: bevy::render::render_resource::BindGroup,
    draw_groups: Vec<u32>,
    material_alpha_masked: Vec<bool>,
    material_casts_shadow: Vec<bool>,
    unculled_shadow_indices: Option<ShadowMeshIndices>,
    shadow_static_opaque: wgpu::RenderPipeline,
    shadow_skinned_opaque: wgpu::RenderPipeline,
    shadow_static_masked: wgpu::RenderPipeline,
    shadow_skinned_masked: wgpu::RenderPipeline,
    hdr_format: wgpu::TextureFormat,
    radiance_scale: f32,
    bloom_layout: wgpu::BindGroupLayout,
    bloom_sampler: wgpu::Sampler,
    bloom_threshold_down: wgpu::RenderPipeline,
    bloom_down: wgpu::RenderPipeline,
    bloom_up: wgpu::RenderPipeline,
    bloom_composite: wgpu::RenderPipeline,
    bloom_composite_over: wgpu::RenderPipeline,
    bloom_chain: std::sync::Mutex<Option<BloomChain>>,
    contact: Option<ContactOcclusion>,
}

impl DriftGpuExt {
    pub(super) fn new(
        render_device: &RenderDevice,
        queue: &wgpu::Queue,
        shared_layouts: &Layouts,
        model: &RenderScene<'_>,
        config: &Arc<DriftPbrConfig>,
        float_features: wgpu::TextureFormatFeatures,
        loaded_images: &[Arc<super::asset_leases::ImageLease>],
        white_image: &Arc<ImageLease>,
        gpu_generation: u64,
    ) -> Result<
        (
            Self,
            Vec<Arc<super::asset_leases::PipelineLease>>,
            Vec<Option<u32>>,
            Vec<[usize; 2]>,
        ),
        &'static str,
    > {
        let device = render_device.wgpu_device();

        let float_hdr = float_features.allowed_usages.contains(
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        ) && float_features.flags.contains(
            wgpu::TextureFormatFeatureFlags::FILTERABLE
                | wgpu::TextureFormatFeatureFlags::BLENDABLE,
        );
        // Keep the same linear resolve on GPU backend contexts without a blendable float target.
        let (hdr_format, radiance_scale) = if float_hdr {
            (wgpu::TextureFormat::Rgba16Float, 1.0)
        } else {
            (wgpu::TextureFormat::Rgba8Unorm, 0.25)
        };

        // 1. Build the Drift material layout, including the indirect and emissive textures.
        let mut entries = Vec::with_capacity(15);
        for (texture, sampler) in [(0, 1), (2, 3), (4, 5), (6, 7), (8, 9), (13, 14)] {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: texture,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: sampler,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            });
        }
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 10,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        });
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 11,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        });
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 12,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(std::mem::size_of::<DriftGlobalsUniform>() as u64),
            },
            count: None,
        });

        let drift_images_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Drift UE4 PBR material layout"),
                entries: &entries,
            });
        let drift_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Drift UE4 PBR pipeline layout"),
                bind_group_layouts: &[
                    &drift_images_layout,
                    &shared_layouts.uniforms,
                    &shared_layouts.skin,
                    &shared_layouts.viewport,
                ],
                push_constant_ranges: &[],
            });

        // 2. Build pipelines against drift_world_scene.wgsl (including hardware DepthBias on bit 256)
        let base_variants = if model.instance.gpu_skin { 2 } else { 1 };
        let variants = base_variants * 2;
        let fog_variants = if model.instance.specialize_shaders && model.instance.specialize_fog {
            2
        } else {
            1
        };
        let mut pipelines = Vec::new();
        let mut pipeline_fog_modes = Vec::new();
        let mut material_pipelines = Vec::new();
        let mut keys: BTreeMap<[u32; 14], usize> = BTreeMap::new();
        let mut shader_cache: BTreeMap<[u32; 3], Arc<super::asset_leases::ShaderLease>> =
            BTreeMap::new();
        // Dummy layouts wrapper only to satisfy PipelineLease ownership
        let dummy_layouts = Arc::new(Layouts {
            images: drift_images_layout.clone(),
            uniforms: shared_layouts.uniforms.clone(),
            skin: shared_layouts.skin.clone(),
            viewport: shared_layouts.viewport.clone(),
            pipeline: drift_pipeline_layout.clone(),
        });

        for (mat_idx, mat) in model.instance.materials.iter().enumerate() {
            let depth_bias = config
                .material_maps
                .get(mat_idx)
                .is_some_and(|slots| slots.depth_bias);
            for flip in 0..2 {
                for gpu in 0..variants {
                    for _fog_profile in 0..fog_variants {
                        let key = [
                            mat.values[20] as u32,
                            mat.values[21] as u32,
                            mat.values[22] as u32,
                            mat.values[23] as u32,
                            mat.values[24] as u32,
                            mat.values[25] as u32,
                            flip,
                            (gpu % base_variants) as u32,
                            (gpu / base_variants) as u32,
                            if model.instance.specialize_shaders {
                                super::shader_kind(mat.values[26])
                            } else {
                                u32::MAX
                            },
                            if model.instance.specialize_shaders {
                                (mat.values[4] != 0. && mat.values[5] != 8.) as u32
                            } else {
                                u32::MAX
                            },
                            (mat.values[31] as u32) | if depth_bias { 256 } else { 0 },
                            u32::MAX,
                            u32::from(model.instance.depth16),
                        ];
                        material_pipelines.push(super::material_pipelines_for_depth(
                            key,
                            mat.values[26],
                            |key| {
                                let id = if let Some(&existing) = keys.get(&key) {
                                    existing
                                } else {
                                    let skey = [key[9], key[10], key[12]];
                                    let shader = shader_cache
                                        .entry(skey)
                                        .or_insert_with(|| {
                                            Arc::new(super::asset_leases::ShaderLease {
                                                module: device.create_shader_module(
                                                    wgpu::ShaderModuleDescriptor {
                                                        label: Some("Drift UE4 world shader"),
                                                        source: wgpu::ShaderSource::Wgsl(
                                                            include_str!(
                                                                "../../drift_world_scene.wgsl"
                                                            )
                                                            .into(),
                                                        ),
                                                    },
                                                ),
                                            })
                                        })
                                        .clone();
                                    let raw_pipe = bevy_assets::prepare_material(
                                        render_device,
                                        &drift_pipeline_layout,
                                        &shader.module,
                                        key,
                                        hdr_format,
                                        true,
                                    );
                                    let lease =
                                        Arc::new(super::asset_leases::PipelineLease::new_custom(
                                            gpu_generation,
                                            raw_pipe,
                                            shader,
                                            dummy_layouts.clone(),
                                        ));
                                    let id = pipelines.len();
                                    pipelines.push(lease);
                                    pipeline_fog_modes.push(None);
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

        // 3. Allocate 2048x2048 Depth32Float Local Sun Shadow Map + Comparison Sampler
        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Drift 2048x2048 Local Sun Shadow Map"),
            size: wgpu::Extent3d {
                width: SHADOW_MAP_DIM,
                height: SHADOW_MAP_DIM,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Drift PCF comparison sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });

        // 4. Create Neutral Fallback Textures (NormalORM, L1/Detail, Procedural 6-Mip Octahedral IBL)
        let mut fallback_textures = Vec::new();
        let (norm_tex, norm_view, norm_samp) = create_rgba_1x1(
            device,
            queue,
            "Drift neutral NormalORM",
            [199, 128, 255, 128],
            wgpu::AddressMode::Repeat,
        );
        fallback_textures.push(norm_tex);

        let (l1_tex, l1_view, l1_samp) = create_rgba_1x1(
            device,
            queue,
            "Drift neutral L1/Detail",
            [128, 128, 128, 0],
            wgpu::AddressMode::Repeat,
        );
        fallback_textures.push(l1_tex);

        let (proc_ibl_tex, proc_ibl_view, proc_ibl_samp) =
            create_procedural_octahedral_ibl(device, queue, config.sun_direction);
        fallback_textures.push(proc_ibl_tex);

        let (ibl_view, ibl_samp) = if let Some(ibl_slot) = config.ibl_texture {
            let img = loaded_images
                .get(ibl_slot)
                .ok_or("Drift IBL slot missing")?;
            (&img.view, &img.sampler)
        } else {
            (&proc_ibl_view, &proc_ibl_samp)
        };

        // 5. Uniform buffers for Globals + Shadow Globals
        let init_globals = DriftGlobalsUniform {
            eye_to_sun_clip: identity_mat4(),
            eye_to_world: identity_mat4(),
            sun_dir_and_time: [
                config.sun_direction[0],
                config.sun_direction[1],
                config.sun_direction[2],
                0.0,
            ],
            sun_color_and_shadow_radius: [
                config.sun_color[0],
                config.sun_color[1],
                config.sun_color[2],
                config.shadow_radius,
            ],
            fog_color_and_density: config.fog_color_density,
            fog_height_and_inscatter: config.fog_height_inscatter,
            camera_pos_and_exposure: [0.0, 0.0, 0.0, config.exposure_bloom[0]],
            water_and_wind: config.water_wind,
            atmosphere_and_storage: [
                config.fog_start_meters,
                radiance_scale,
                config.exposure_bloom[3],
                0.0,
            ],
            sky_diffuse_sh: config.sky_diffuse_sh.unwrap_or_default(),
        };
        let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Drift globals uniform"),
            contents: bytemuck::bytes_of(&init_globals),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let init_shadow_globals = ShadowGlobalsUniform {
            eye_to_sun_clip: identity_mat4(),
        };
        let shadow_globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Drift shadow globals uniform"),
            contents: bytemuck::bytes_of(&init_shadow_globals),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        // Material bindings are prepared after texture inheritance and animation resolve.
        let materials = MaterialBindings {
            device: device.clone(),
            layout: drift_images_layout,
            images: loaded_images.to_vec(),
            white: Arc::clone(white_image),
            normal_orm: (norm_view, norm_samp),
            l1_or_detail: (l1_view, l1_samp),
            ibl: (ibl_view.clone(), ibl_samp.clone()),
            shadow_sampler,
            indices: BTreeMap::new(),
            groups: Vec::new(),
        };

        // 7. Shadow Caster Pipelines + 2-entry Image BindGroups (no feedback loop with shadow_view!)
        let shadow_img_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Drift shadow alpha-cutout image layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shadow_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Drift shadow globals layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(
                            std::mem::size_of::<ShadowGlobalsUniform>() as u64,
                        ),
                    },
                    count: None,
                }],
            });
        let shadow_globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Drift shadow globals group"),
            layout: &shadow_globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_globals_buffer.as_entire_binding(),
            }],
        });
        let shadow_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Drift shadow pipeline layout"),
            bind_group_layouts: &[
                &shadow_img_layout,
                &shared_layouts.uniforms,
                &shared_layouts.skin,
                &shadow_globals_layout,
            ],
            push_constant_ranges: &[],
        });
        let shadow_white_group = device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Drift shadow white group"),
                layout: &shadow_img_layout,
                entries: &[
                    tex_entry(0, &white_image.view),
                    samp_entry(1, &white_image.sampler),
                ],
            })
            .into();
        let shadow_image_groups = loaded_images
            .iter()
            .map(|img| {
                device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("Drift shadow image group"),
                        layout: &shadow_img_layout,
                        entries: &[tex_entry(0, &img.view), samp_entry(1, &img.sampler)],
                    })
                    .into()
            })
            .collect();

        let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Drift shadow & Kawase bloom shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../drift_bloom.wgsl").into()),
        });

        let shadow_static_opaque =
            create_shadow_pipeline(device, &shadow_pipe_layout, &post_shader, false, false);
        let shadow_skinned_opaque =
            create_shadow_pipeline(device, &shadow_pipe_layout, &post_shader, true, false);
        let shadow_static_masked =
            create_shadow_pipeline(device, &shadow_pipe_layout, &post_shader, false, true);
        let shadow_skinned_masked =
            create_shadow_pipeline(device, &shadow_pipe_layout, &post_shader, true, true);

        let material_alpha_masked = model
            .instance
            .materials
            .iter()
            .map(|m| m.values[4] != 0. && m.values[5] != 8.)
            .collect();
        let material_casts_shadow = model
            .instance
            .materials
            .iter()
            .map(draws_actor_shadow)
            .collect();
        let unculled_shadow_indices = if config.shadow_radius > 0.5 {
            ShadowMeshIndices::new(device, model)?
        } else {
            None
        };

        // 8. 4-Mip Dual-Kawase HDR Bloom Post-Process Pipelines
        let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Drift Kawase bloom bind layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(16),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let bloom_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Drift Kawase bloom pipeline layout"),
            bind_group_layouts: &[&bloom_layout],
            push_constant_ranges: &[],
        });
        let bloom_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Drift Kawase bloom linear sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let bloom_threshold_down = create_bloom_pipeline(
            device,
            &bloom_pipe_layout,
            &post_shader,
            "bloom_threshold_downsample_fs",
            hdr_format,
            None,
        );
        let bloom_down = create_bloom_pipeline(
            device,
            &bloom_pipe_layout,
            &post_shader,
            "bloom_downsample_fs",
            hdr_format,
            None,
        );
        let bloom_up = create_bloom_pipeline(
            device,
            &bloom_pipe_layout,
            &post_shader,
            "bloom_upsample_fs",
            hdr_format,
            Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::REPLACE,
            }),
        );
        let bloom_composite = create_bloom_pipeline(
            device,
            &bloom_pipe_layout,
            &post_shader,
            "bloom_composite_fs",
            wgpu::TextureFormat::Rgba8Unorm,
            None,
        );
        let bloom_composite_over = create_bloom_pipeline(
            device,
            &bloom_pipe_layout,
            &post_shader,
            "bloom_composite_fs",
            wgpu::TextureFormat::Rgba8Unorm,
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        );
        let contact = (config.contact_occlusion > 0.0).then(|| {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Drift contact occlusion depth"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 6,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: NonZeroU64::new(64),
                        },
                        count: None,
                    },
                ],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Drift contact occlusion pipeline layout"),
                bind_group_layouts: &[&layout],
                push_constant_ranges: &[],
            });
            let pipeline = create_bloom_pipeline(
                device,
                &pipeline_layout,
                &post_shader,
                "contact_occlusion_fs",
                hdr_format,
                Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
            );
            ContactOcclusion {
                layout,
                pipeline,
                nearest: device.create_sampler(&wgpu::SamplerDescriptor::default()),
                projection: None,
            }
        });

        Ok((
            Self {
                config: config.clone(),
                globals_buffer,
                shadow_globals_buffer,
                shadow_globals_group,
                _shadow_texture: shadow_texture,
                shadow_view,
                _fallback_textures: fallback_textures,
                materials,
                shadow_image_groups,
                shadow_white_group,
                draw_groups: vec![0; model.instance.draws.len()],
                material_alpha_masked,
                material_casts_shadow,
                unculled_shadow_indices,
                shadow_static_opaque,
                shadow_skinned_opaque,
                shadow_static_masked,
                shadow_skinned_masked,
                hdr_format,
                radiance_scale,
                bloom_layout,
                bloom_sampler,
                bloom_threshold_down,
                bloom_down,
                bloom_up,
                bloom_composite,
                bloom_composite_over,
                bloom_chain: std::sync::Mutex::new(None),
                contact,
            },
            pipelines,
            pipeline_fog_modes,
            material_pipelines,
        ))
    }

    pub(super) fn prepare_draw_groups(
        &mut self,
        model: &RenderScene<'_>,
        draws: &[usize],
        resolved: &[usize],
    ) {
        for &draw in draws {
            let index = model.instance.draws[draw].material;
            let material = &model.instance.materials[index];
            let key = MaterialImages::resolve(
                material,
                model.instance.toon_texture,
                self.config.material_maps.get(index),
                resolved[draw],
            );
            self.draw_groups[draw] =
                self.materials
                    .prepare(key, &self.shadow_view, &self.globals_buffer);
        }
    }

    pub(super) fn draw_group(&self, draw: usize) -> u32 {
        self.draw_groups[draw]
    }

    pub(super) fn bind_group(&self, group: u32) -> &bevy::render::render_resource::BindGroup {
        &self.materials.groups[group as usize]
    }

    pub(super) fn update(&mut self, model: &RenderScene<'_>, queue: &wgpu::Queue) {
        if let Some(contact) = &mut self.contact {
            contact.projection = model.view.order.first().and_then(|draw| {
                let row = &model.view.uniforms[draw * 64..draw * 64 + 16];
                if row[11] != -1.0 || row[0] <= 0.0 || row[5] <= 0.0 || row[14] >= 0.0 {
                    return None;
                }
                Some([row[0], row[5], row[10], row[14]])
            });
        }
        let cw = &model.view.camera_world;
        let cam_pos = [cw[12] as f32, cw[13] as f32, cw[14] as f32];
        let cam_fwd = normalize3(
            [-cw[8] as f32, -cw[9] as f32, -cw[10] as f32],
            [0.0, 0.0, -1.0],
        );
        let time_sec = (model.view.prepared_time.unwrap_or(0.0) * 0.001) as f32;
        let exposure = self.config.evaluate_exposure(cam_pos);

        let eye_to_world: [f32; 16] = std::array::from_fn(|k| cw[k] as f32);
        let radius = self.config.shadow_radius;
        let sun_dir = normalize3(self.config.sun_direction, [0.449, 0.818, 0.359]);
        let eye_to_sun_clip = if radius > 0.5 {
            let focus = [
                cam_pos[0] + cam_fwd[0] * (radius * 0.32),
                cam_pos[1] + cam_fwd[1] * (radius * 0.10),
                cam_pos[2] + cam_fwd[2] * (radius * 0.32),
            ];
            let sun_vp = build_texel_snapped_sun_ortho(focus, sun_dir, radius, SHADOW_MAP_DIM);
            mul_mat4(&sun_vp, &eye_to_world)
        } else {
            identity_mat4()
        };

        let globals = DriftGlobalsUniform {
            eye_to_sun_clip,
            eye_to_world,
            sun_dir_and_time: [sun_dir[0], sun_dir[1], sun_dir[2], time_sec],
            sun_color_and_shadow_radius: [
                self.config.sun_color[0],
                self.config.sun_color[1],
                self.config.sun_color[2],
                radius,
            ],
            fog_color_and_density: self.config.fog_color_density,
            fog_height_and_inscatter: self.config.fog_height_inscatter,
            camera_pos_and_exposure: [cam_pos[0], cam_pos[1], cam_pos[2], exposure],
            water_and_wind: self.config.water_wind,
            atmosphere_and_storage: [
                self.config.fog_start_meters,
                self.radiance_scale,
                self.config.exposure_bloom[3],
                0.0,
            ],
            sky_diffuse_sh: self.config.sky_diffuse_sh.unwrap_or_default(),
        };
        queue.write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        let shadow_globals = ShadowGlobalsUniform { eye_to_sun_clip };
        queue.write_buffer(
            &self.shadow_globals_buffer,
            0,
            bytemuck::bytes_of(&shadow_globals),
        );
    }

    pub(crate) fn render_shadow_pass(
        &self,
        world: &bevy::prelude::World,
        encoder: &mut wgpu::CommandEncoder,
        scene: &GpuWorld,
    ) -> bool {
        if self.config.shadow_radius <= 0.5 {
            return false;
        }
        let allocator = world.resource::<MeshAllocator>();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Drift 2048x2048 Local Sun Shadow Pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(3, &self.shadow_globals_group, &[]);

        for &draw_idx in &scene.order {
            let mat_idx = scene.materials[draw_idx];
            if !self
                .material_casts_shadow
                .get(mat_idx)
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            let (geom_idx, first, count) = scene.draws[draw_idx];
            let unculled = self.unculled_shadow_indices.as_ref().and_then(|source| {
                let range = &source.ranges[geom_idx];
                (!range.is_empty()).then_some((&source.buffer, range.clone()))
            });
            if count == 0 && unculled.is_none() {
                continue;
            }
            let slot = scene.uniform_slots[draw_idx];
            if slot == usize::MAX {
                continue;
            }
            let offsets = scene.parameters.draw_offsets(slot);
            let geom = &scene.geometries[geom_idx];
            let skinned = geom.has_skin();
            let masked = self
                .material_alpha_masked
                .get(mat_idx)
                .copied()
                .unwrap_or(false);

            let pipe = match (skinned, masked) {
                (false, false) => &self.shadow_static_opaque,
                (true, false) => &self.shadow_skinned_opaque,
                (false, true) => &self.shadow_static_masked,
                (true, true) => &self.shadow_skinned_masked,
            };
            pass.set_pipeline(pipe);

            let tex_idx = scene.resolved[draw_idx];
            let img_grp = if masked && tex_idx < self.shadow_image_groups.len() {
                &self.shadow_image_groups[tex_idx]
            } else {
                &self.shadow_white_group
            };
            pass.set_bind_group(0, &**img_grp, &[]);
            pass.set_bind_group(1, &**scene.parameters.group(), &offsets);

            match geom {
                GeometryLease::Standard(lease) => {
                    let Ok(slices) = lease.slices(allocator, first, count) else {
                        continue;
                    };
                    pass.set_vertex_buffer(0, *slices.vertices);
                    pass.set_index_buffer(*slices.indices, wgpu::IndexFormat::Uint32);
                    pass.set_bind_group(2, &*scene.identity_skin, &[]);
                    pass.draw_indexed(first..first + count, 0, 0..1);
                }
                GeometryLease::Custom(gpu) => {
                    pass.set_vertex_buffer(0, *gpu.vertices.slice(..));
                    if let Some(skin) = &gpu.skin {
                        pass.set_vertex_buffer(1, *skin.rest.slice(..));
                        pass.set_bind_group(2, &*skin.group, &[]);
                    } else {
                        pass.set_bind_group(2, &*scene.identity_skin, &[]);
                    }
                    let (indices, range) =
                        unculled.unwrap_or((&*gpu.indices, first..first + count));
                    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(range, 0, 0..1);
                }
            }
        }
        true
    }

    pub(crate) fn hdr_target(&self, device: &wgpu::Device, size: [u32; 2]) -> wgpu::TextureView {
        let mut chain = self.bloom_chain.lock().unwrap();
        if chain.as_ref().is_none_or(|c| c.size != size) {
            *chain = Some(self.allocate_bloom_chain(device, size));
        }
        chain.as_ref().unwrap().scene.clone()
    }

    pub(crate) fn has_contact_occlusion(&self) -> bool {
        self.contact
            .as_ref()
            .is_some_and(|contact| contact.projection.is_some())
    }

    pub(crate) fn apply_contact_occlusion(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        hdr: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        viewport: [f32; 4],
        clip: [u32; 4],
        depth_range: [f32; 2],
    ) {
        let contact = self
            .contact
            .as_ref()
            .expect("Enabled Drift contact occlusion");
        let projection = contact
            .projection
            .expect("Perspective Drift contact occlusion");
        let [x, y, width, height] = clip;
        let parameters = [
            projection,
            viewport,
            [x as f32, y as f32, (x + width) as f32, (y + height) as f32],
            [
                depth_range[0],
                (depth_range[1] - depth_range[0]).recip(),
                self.config.contact_occlusion,
                0.90,
            ],
        ];
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Drift contact projection and scope"),
            contents: bytemuck::bytes_of(&parameters),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Drift opaque depth sampling"),
            layout: &contact.layout,
            entries: &[
                tex_entry(4, depth),
                samp_entry(5, &contact.nearest),
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Drift depth contact occlusion before translucency"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: hdr,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&contact.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.set_scissor_rect(x, y, width, height);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn resolve_hdr(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        bloom: bool,
        preserve_color: bool,
        scissor: Option<[u32; 4]>,
    ) {
        let guard = self.bloom_chain.lock().unwrap();
        let chain = guard
            .as_ref()
            .expect("HDR target was allocated before rendering");
        let bloom = bloom
            && self.config.exposure_bloom[2] > 0.002
            && chain.size[0] >= 32
            && chain.size[1] >= 32;

        if bloom {
            // 4-Mip Dual-Kawase Downsample Pyramid
            for mip in 0..BLOOM_MIPS {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Drift Kawase bloom downsample"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &chain.down_views[mip],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(if mip == 0 {
                    &self.bloom_threshold_down
                } else {
                    &self.bloom_down
                });
                pass.set_bind_group(0, &chain.down_groups[mip], &[]);
                pass.draw(0..3, 0..1);
            }

            // 3-Mip Additive Tent Upsample (down[3] -> down[2] -> down[1] -> down[0])
            for step in 0..(BLOOM_MIPS - 1) {
                let dst_mip = BLOOM_MIPS - 2 - step;
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Drift Kawase bloom tent upsample"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &chain.down_views[dst_mip],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.bloom_up);
                pass.set_bind_group(0, &chain.up_groups[step], &[]);
                pass.draw(0..3, 0..1);
            }
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Drift Filmic resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if preserve_color {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        if let Some([x, y, w, h]) = scissor {
            pass.set_scissor_rect(x, y, w, h);
        }
        pass.set_pipeline(if preserve_color {
            &self.bloom_composite_over
        } else {
            &self.bloom_composite
        });
        pass.set_bind_group(
            0,
            if bloom {
                &chain.composite_group
            } else {
                &chain.filmic_only_group
            },
            &[],
        );
        pass.draw(0..3, 0..1);
    }

    fn allocate_bloom_chain(&self, device: &wgpu::Device, size: [u32; 2]) -> BloomChain {
        let make_tex = |w: u32, h: u32, label: &'static str| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.hdr_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            tex.create_view(&wgpu::TextureViewDescriptor::default())
        };

        let scene = make_tex(size[0], size[1], "Drift linear scene color");
        let mut dims = [[0u32; 2]; BLOOM_MIPS];
        let mut cur_w = size[0];
        let mut cur_h = size[1];
        let down_views: [wgpu::TextureView; BLOOM_MIPS] = std::array::from_fn(|i| {
            cur_w = (cur_w / 2).max(2);
            cur_h = (cur_h / 2).max(2);
            dims[i] = [cur_w, cur_h];
            make_tex(cur_w, cur_h, "Drift bloom mip")
        });

        let make_group =
            |src_view: &wgpu::TextureView, scene_view: &wgpu::TextureView, params: [f32; 4]| {
                let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Drift bloom pass params"),
                    contents: bytemuck::cast_slice(&params),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Drift bloom group"),
                    layout: &self.bloom_layout,
                    entries: &[
                        tex_entry(0, src_view),
                        samp_entry(1, &self.bloom_sampler),
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: ubuf.as_entire_binding(),
                        },
                        tex_entry(3, scene_view),
                    ],
                })
            };

        let down_groups: [wgpu::BindGroup; BLOOM_MIPS] = std::array::from_fn(|i| {
            let (src_view, sw, sh) = if i == 0 {
                (&scene, size[0] as f32, size[1] as f32)
            } else {
                (
                    &down_views[i - 1],
                    dims[i - 1][0] as f32,
                    dims[i - 1][1] as f32,
                )
            };
            let threshold = self.config.exposure_bloom[3] * self.radiance_scale;
            let knee = self.config.bloom_knee * self.radiance_scale;
            make_group(src_view, src_view, [1.25 / sw, 1.25 / sh, threshold, knee])
        });

        let up_groups: [wgpu::BindGroup; BLOOM_MIPS - 1] = std::array::from_fn(|step| {
            let src_mip = BLOOM_MIPS - 1 - step;
            let sw = dims[src_mip][0] as f32;
            let sh = dims[src_mip][1] as f32;
            let src = &down_views[src_mip];
            make_group(src, src, [1.0 / sw, 1.0 / sh, 0.0, 0.68])
        });

        let resolve_group = |bloom_view, intensity| {
            make_group(
                bloom_view,
                &scene,
                [
                    self.config.color_grade[0],
                    self.config.color_grade[1],
                    intensity,
                    self.radiance_scale.recip(),
                ],
            )
        };
        let composite_group = resolve_group(&down_views[0], self.config.exposure_bloom[2]);
        let filmic_only_group = resolve_group(&scene, 0.0);

        BloomChain {
            size,
            scene,
            down_views,
            down_groups,
            up_groups,
            composite_group,
            filmic_only_group,
        }
    }
}

fn tex_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}
fn samp_entry(binding: u32, sampler: &wgpu::Sampler) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Sampler(sampler),
    }
}

fn create_rgba_1x1(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    rgba: [u8; 4],
    address: wgpu::AddressMode,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &rgba,
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (tex, view, sampler)
}

fn oct_decode(u: f32, v: f32) -> [f32; 3] {
    let px = u * 2.0 - 1.0;
    let pz = v * 2.0 - 1.0;
    let mut y = 1.0 - px.abs() - pz.abs();
    let mut x = px;
    let mut z = pz;
    if y < 0.0 {
        let ox = x;
        let oz = z;
        x = (1.0 - oz.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
        z = (1.0 - ox.abs()) * if oz >= 0.0 { 1.0 } else { -1.0 };
        y = -y.abs();
    }
    normalize3([x, y, z], [0.0, 1.0, 0.0])
}

/// Generates a 6-mip (`64x64`..`2x2`) Octahedral RGBM prefiltered environment map
/// with sky dome gradient, warm horizon bounce, sun specular lobe, and ground albedo.
fn create_procedural_octahedral_ibl(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    sun_dir: [f32; 3],
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let base_dim = 64u32;
    let mips = 6u32;
    let sun = normalize3(sun_dir, [0.449, 0.818, 0.359]);
    let mut all_bytes = Vec::new();
    for mip in 0..mips {
        let dim = (base_dim >> mip).max(2);
        let rough = mip as f32 / (mips - 1) as f32;
        for py in 0..dim {
            let v = (py as f32 + 0.5) / dim as f32;
            for px in 0..dim {
                let u = (px as f32 + 0.5) / dim as f32;
                let dir = oct_decode(u, v);
                let up = dir[1];
                let (mut r, mut g, mut b) = if up >= 0.0 {
                    let t = up.powf(0.65);
                    (
                        0.58 * (1.0 - t) + 0.19 * t,
                        0.72 * (1.0 - t) + 0.44 * t,
                        0.92 * (1.0 - t) + 0.84 * t,
                    )
                } else {
                    let g_t = (-up).clamp(0.0, 1.0);
                    (
                        0.32 * (1.0 - g_t) + 0.21 * g_t,
                        0.34 * (1.0 - g_t) + 0.20 * g_t,
                        0.36 * (1.0 - g_t) + 0.19 * g_t,
                    )
                };
                // Blur upper/lower hemisphere across high roughness mips
                let avg = [0.34, 0.46, 0.62];
                let blur = rough * rough * 0.72;
                r = r * (1.0 - blur) + avg[0] * blur;
                g = g * (1.0 - blur) + avg[1] * blur;
                b = b * (1.0 - blur) + avg[2] * blur;

                // Sun lobe prefiltered by roughness
                let sun_dot = (dir[0] * sun[0] + dir[1] * sun[1] + dir[2] * sun[2]).max(0.0);
                let exp = 2.0 + (1.0 - rough).powi(3) * 96.0;
                let lobe = sun_dot.powf(exp) * (1.0 - rough * 0.78) * 1.45;
                r += lobe * 1.35;
                g += lobe * 1.22;
                b += lobe * 1.02;

                // Encode sqrt(hdr) / 6.0 into RGBM
                let sr = r.max(0.0).sqrt();
                let sg = g.max(0.0).sqrt();
                let sb = b.max(0.0).sqrt();
                let max_c = sr.max(sg).max(sb).max(1e-4);
                let m = (max_c / 6.0).clamp(1.0 / 255.0, 1.0);
                let denom = m * 6.0;
                all_bytes.push(((sr / denom).clamp(0.0, 1.0) * 255.0).round() as u8);
                all_bytes.push(((sg / denom).clamp(0.0, 1.0) * 255.0).round() as u8);
                all_bytes.push(((sb / denom).clamp(0.0, 1.0) * 255.0).round() as u8);
                all_bytes.push((m * 255.0).round() as u8);
            }
        }
    }

    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("Drift procedural 6-mip Octahedral IBL"),
            size: wgpu::Extent3d {
                width: base_dim,
                height: base_dim,
                depth_or_array_layers: 1,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &all_bytes,
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Drift Octahedral IBL trilinear sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (tex, view, sampler)
}

fn create_shadow_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    skinned: bool,
    masked: bool,
) -> wgpu::RenderPipeline {
    let base_attrs = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32x4,3=>Float32x3];
    let skin_attrs = wgpu::vertex_attr_array![4=>Float32x3,5=>Float32x3,6=>Float32x4];
    let buffers = if skinned {
        vec![
            wgpu::VertexBufferLayout {
                array_stride: 48,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &base_attrs,
            },
            wgpu::VertexBufferLayout {
                array_stride: 40,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &skin_attrs,
            },
        ]
    } else {
        vec![wgpu::VertexBufferLayout {
            array_stride: 48,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &base_attrs,
        }]
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Drift local sun shadow pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if skinned {
                "shadow_vertex_gpu"
            } else {
                "shadow_vertex"
            }),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(if masked {
                "shadow_fragment_masked"
            } else {
                "shadow_fragment_opaque"
            }),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::LessEqual,
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 1.0,
                clamp: 0.0,
            },
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

fn create_bloom_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fs_entry: &'static str,
    format: wgpu::TextureFormat,
    blend_state: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fs_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("bloom_quad_vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: blend_state,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

fn identity_mat4() -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

fn normalize3(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-5 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        fallback
    }
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Column-major 4x4 matrix multiply `a * b`.
fn mul_mat4(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0f32;
            for k in 0..4 {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

/// Builds a texel-snapped orthographic sun View-Projection matrix (OpenGL `[-1, 1]` Z clip)
/// looking from `+to_sun` toward `focus`, eliminating sub-texel shadow swimming.
pub(crate) fn build_texel_snapped_sun_ortho(
    focus: [f32; 3],
    to_sun: [f32; 3],
    radius: f32,
    resolution: u32,
) -> [f32; 16] {
    let fwd_to_light = normalize3(to_sun, [0.449, 0.818, 0.359]);
    let ref_up = if fwd_to_light[1].abs() > 0.94 {
        [0.0, 0.0, 1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let right = normalize3(cross3(ref_up, fwd_to_light), [1.0, 0.0, 0.0]);
    let up = normalize3(cross3(fwd_to_light, right), [0.0, 1.0, 0.0]);

    let texel = (2.0 * radius) / resolution.max(1) as f32;
    let cx = (dot3(focus, right) / texel).round() * texel;
    let cy = (dot3(focus, up) / texel).round() * texel;
    let cz = dot3(focus, fwd_to_light);

    // Allow vertical receivers and elevated actors around the local footprint.
    let depth_half = radius + 12.0;
    let sx = 1.0 / radius;
    let sy = 1.0 / radius;
    // Camera looks along -fwd_to_light: z_light = dot(P, fwd_to_light) - cz in [-depth_half, +depth_half]
    // Near (closest to sun) has larger dot(P, fwd_to_light) -> map +depth_half to -1, -depth_half to +1!
    let sz = -1.0 / depth_half;

    // Column-major View * Ortho combined directly:
    [
        right[0] * sx,
        up[0] * sy,
        fwd_to_light[0] * sz,
        0.0,
        right[1] * sx,
        up[1] * sy,
        fwd_to_light[1] * sz,
        0.0,
        right[2] * sx,
        up[2] * sy,
        fwd_to_light[2] * sz,
        0.0,
        -cx * sx,
        -cy * sy,
        -cz * sz,
        1.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_draw_binding_follows_the_current_frame_texture() {
        let mut actor = crate::world_scene::Material {
            values: [0.; 32],
            coating: None,
        };
        actor.values[0] = -2.;
        actor.values[26] = 7.;
        let mut resolved = [usize::MAX; 2];
        let mut inherited = [usize::MAX; 2];
        let mut slots = [usize::MAX; 2];
        let mut draws = Vec::new();
        let mut frame_key = |animated_texture| {
            super::super::prepare_dense_uniforms(
                &[0, 1],
                |draw| {
                    if draw == 0 {
                        animated_texture
                    } else {
                        actor.values[0] as i32
                    }
                },
                &mut resolved,
                &mut inherited,
                &mut slots,
                &mut draws,
            )
            .unwrap();
            MaterialImages::resolve(&actor, Some(4), None, resolved[1])
        };
        let initial = frame_key(2);
        let next = frame_key(3);
        assert_eq!((initial.base, next.base), (2, 3));
        assert_eq!((initial.environment, next.environment), (4, 4));
        assert_ne!(initial, next);
        assert_eq!(frame_key(2), initial);
    }

    #[test]
    fn only_opaque_depth_writing_actor_materials_cast_local_shadows() {
        let mut material = crate::world_scene::Material {
            values: [0.; 32],
            coating: None,
        };
        material.values[24] = 1.;
        for kind in 0..=9 {
            material.values[26] = kind as f64;
            assert_eq!(draws_actor_shadow(&material), matches!(kind, 0 | 1 | 7));
        }
        material.values[26] = 1.;
        material.values[20] = 1.;
        assert!(!draws_actor_shadow(&material));
        material.values[20] = 0.;
        material.values[24] = 0.;
        assert!(!draws_actor_shadow(&material));
    }

    #[test]
    fn texel_snapped_sun_ortho_maps_focus_inside_ndc_and_stabilizes_subtexel_shifts() {
        let sun = normalize3([0.449, 0.818, 0.359], [0.0, 1.0, 0.0]);
        // Start at a texel center so the jitter cannot cross a snap boundary.
        let center = build_texel_snapped_sun_ortho([0.0, 0.0, 0.0], sun, 14.0, 2048);
        let jitter = build_texel_snapped_sun_ortho([0.001, 0.0, 0.001], sun, 14.0, 2048);
        assert_eq!(&center[12..14], &jitter[12..14]);

        // A point 5m closer to the sun must produce a smaller clip Z.
        let p_ground = [120.0, 12.0, -340.0];
        let m0 = build_texel_snapped_sun_ortho(p_ground, sun, 14.0, 2048);
        let p_caster = [
            120.0 + sun[0] * 5.0,
            12.0 + sun[1] * 5.0,
            -340.0 + sun[2] * 5.0,
        ];
        let z_ground = m0[2] * p_ground[0] + m0[6] * p_ground[1] + m0[10] * p_ground[2] + m0[14];
        let z_caster = m0[2] * p_caster[0] + m0[6] * p_caster[1] + m0[10] * p_caster[2] + m0[14];
        assert!(
            z_caster < z_ground,
            "Sun-side caster must have smaller depth than receiver"
        );
        assert!(z_caster > -1.0 && z_ground < 1.0);
    }

    #[test]
    fn drift_wgsl_shaders_validate_with_baseline_capabilities() {
        for (name, src) in [
            (
                "drift_world_scene.wgsl",
                include_str!("../../drift_world_scene.wgsl"),
            ),
            ("drift_bloom.wgsl", include_str!("../../drift_bloom.wgsl")),
        ] {
            let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|err| {
                panic!("{name} failed WGSL parse:\n{}", err.emit_to_string(src))
            });
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|err| panic!("{name} failed downlevel validation:\n{err:?}"));
        }
    }
}

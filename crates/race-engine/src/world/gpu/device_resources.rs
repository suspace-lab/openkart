//! Device-generation resources acquired when a view is built.
use super::{
    asset_leases::{ImageLease, LayoutKey},
    bevy_assets, drift_pbr, fog_capability, interleave_into, material_environment, material_key,
    material_pipelines_for_depth, mesh_allocator, parameters, shader_kind, viewport_group,
    viewport_layout, DeviceAssets, GeometryLease, GpuWorld, ImageBindings, Layouts, PipelineLease,
    PreparationContext, ResourceArena, UploadCache,
};
use crate::{
    gpu_publication::{ConsumerCursor, DomainCursor, Token},
    world_scene::RenderScene,
};
use bevy::render::render_phase::SortedRenderPhase;
use std::{
    collections::BTreeMap,
    num::NonZeroU64,
    sync::{atomic::AtomicU64, Arc},
};
use wgpu::util::DeviceExt;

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
        validate_scene(model, device)?;

        arena.prepare_generation(gpu_generation);
        let layouts = arena
            .assets
            .layouts(LayoutKey([3, 64, 192]), || create_layouts(device));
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

        let family = pipeline_variants(model);
        let images = load_images(view, model, gpu_generation, arena, context)?;
        let ScenePipelines {
            drift_ext,
            pipelines,
            pipeline_fog_modes,
            material_pipelines,
            #[cfg(target_os = "macos")]
            panel_leases,
            drift_display,
        } = prepare_pipelines(
            model,
            queue,
            gpu_generation,
            arena,
            context,
            &layouts,
            &family,
            &images,
            #[cfg(target_os = "macos")]
            panel_keys,
        )?;
        let MaterialBindings {
            textures,
            coating_images,
            white,
        } = bind_material_images(model, device, arena, &layouts, &images)?;
        let geometries = prepare_geometries(
            model,
            device,
            queue,
            gpu_generation,
            arena,
            context,
            &layouts,
        )?;
        let (geometry_uploads, vertex_scratch) = seed_geometry_uploads(model, &geometries)?;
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
            display_scratch: Vec::new(),
            phase_builds: 0,
            phase_items_built: 0,
            encoded_standard_meshes: AtomicU64::new(0),
            encoded_standard_images: AtomicU64::new(0),
            encoded_borrowed_targets: AtomicU64::new(0),
            borrowed_target_images: images.borrowed_target_images,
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
                    (*index, (images.leases[*index].texture.clone(), *revision))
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
            variants: family.variants,
            fog_variants: family.fog_variants,
            material_fog_modes: family.material_fog_modes,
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
            compressed: images.compressed,
            fallback: images.fallback,
        })
    }
}

fn validate_scene(model: &RenderScene<'_>, device: &wgpu::Device) -> Result<(), &'static str> {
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
    Ok(())
}

fn create_layouts(device: &wgpu::Device) -> Layouts {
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
        // wgpu-core rebinds the compatible suffix from the changed group.
        // Keep per-draw dynamic offsets last in both world pipelines.
        bind_group_layouts: &[&viewport, &skin_layout, &images, &uniforms],
        push_constant_ranges: &[],
    });
    Layouts {
        images,
        uniforms,
        skin: skin_layout,
        viewport,
        pipeline,
    }
}

struct PipelineVariants {
    base_variants: usize,
    variants: usize,
    fog_variants: usize,
    material_fog_modes: Vec<Option<u32>>,
}

fn pipeline_variants(model: &RenderScene<'_>) -> PipelineVariants {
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
    PipelineVariants {
        base_variants,
        variants,
        fog_variants,
        material_fog_modes,
    }
}

struct LoadedImages {
    white: Arc<ImageLease>,
    leases: Vec<Arc<ImageLease>>,
    compressed: u32,
    fallback: u32,
    borrowed_target_images: usize,
}

fn load_images(
    view: u32,
    model: &RenderScene<'_>,
    gpu_generation: u64,
    arena: &ResourceArena,
    context: &PreparationContext<'_>,
) -> Result<LoadedImages, &'static str> {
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
    Ok(LoadedImages {
        white,
        leases: loaded_images,
        compressed,
        fallback,
        borrowed_target_images,
    })
}

struct ScenePipelines {
    drift_ext: Option<Box<drift_pbr::DriftGpuExt>>,
    pipelines: Vec<Arc<PipelineLease>>,
    pipeline_fog_modes: Vec<Option<u32>>,
    material_pipelines: Vec<[usize; 2]>,
    #[cfg(target_os = "macos")]
    panel_leases: Vec<Arc<PipelineLease>>,
    drift_display: Vec<Option<usize>>,
}

fn prepare_pipelines(
    model: &RenderScene<'_>,
    queue: &wgpu::Queue,
    gpu_generation: u64,
    arena: &mut ResourceArena,
    context: &mut PreparationContext<'_>,
    layouts: &Arc<Layouts>,
    family: &PipelineVariants,
    images: &LoadedImages,
    #[cfg(target_os = "macos")] panel_keys: &std::collections::BTreeSet<[u32; 14]>,
) -> Result<ScenePipelines, &'static str> {
    let PipelineVariants {
        base_variants,
        variants,
        fog_variants,
        ref material_fog_modes,
    } = *family;
    let (drift_ext, mut pipelines, mut pipeline_fog_modes, mut material_pipelines) =
        if let Some(cfg) = model.instance.drift_pbr {
            let (ext, d_pipes, d_fog, d_mat_pipes) = drift_pbr::DriftGpuExt::new(
                context.params.0.as_ref(),
                queue,
                layouts,
                model,
                cfg,
                context
                    .adapter
                    .get_texture_format_features(wgpu::TextureFormat::Rgba16Float),
                &images.leases,
                &images.white,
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
                                    layouts,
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
                .pipeline(context, layouts, *key, gpu_generation)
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
    Ok(ScenePipelines {
        drift_ext,
        pipelines,
        pipeline_fog_modes,
        material_pipelines,
        #[cfg(target_os = "macos")]
        panel_leases,
        drift_display,
    })
}

struct MaterialBindings {
    textures: Vec<Arc<ImageBindings>>,
    coating_images: BTreeMap<(usize, usize), Arc<ImageBindings>>,
    white: Arc<ImageBindings>,
}

fn bind_material_images(
    model: &RenderScene<'_>,
    device: &wgpu::Device,
    arena: &mut ResourceArena,
    layouts: &Arc<Layouts>,
    images: &LoadedImages,
) -> Result<MaterialBindings, &'static str> {
    let LoadedImages {
        leases: loaded_images,
        white,
        ..
    } = images;
    // Basic/sprite materials never sample the Toon environment. Binding a
    // view-private actor ramp to every basic texture prevented otherwise
    // identical factory bindings from sharing. Keep real environment leases
    // only on the material kinds that actually consume them.
    let textures = loaded_images
        .iter()
        .map(|image| arena.assets.bindings(device, layouts, image, white))
        .collect();
    let mut coating_images = BTreeMap::new();
    if let Some(environment) = model.instance.toon_texture.filter(|_| {
        model
            .instance
            .materials
            .iter()
            .any(|m| m.coating.is_none() && matches!(m.values[26] as f32, 1. | 7.))
    }) {
        let env = loaded_images.get(environment).unwrap_or(white);
        for (base, source) in loaded_images
            .iter()
            .enumerate()
            .chain(std::iter::once((usize::MAX, white)))
        {
            coating_images.insert(
                (base, environment),
                arena.assets.bindings(device, layouts, source, env),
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
                        .bindings(device, layouts, base_image, environment_image),
                );
            }
        }
    }
    let white = arena.assets.bindings(device, layouts, white, white);
    Ok(MaterialBindings {
        textures,
        coating_images,
        white,
    })
}

fn prepare_geometries(
    model: &RenderScene<'_>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    gpu_generation: u64,
    arena: &ResourceArena,
    context: &PreparationContext<'_>,
    layouts: &Arc<Layouts>,
) -> Result<Vec<GeometryLease>, &'static str> {
    model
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
                    return Err("Standard MeshAllocator asset not ready; frame cannot be accepted");
                }
                return Ok(GeometryLease::Standard(lease));
            }
            let gpu = bevy_assets::prepare_geometry(g, layouts, device, queue, gpu_generation)?;
            Ok(GeometryLease::Custom(Box::new(gpu)))
        })
        .collect()
}

fn seed_geometry_uploads(
    model: &RenderScene<'_>,
    geometries: &[GeometryLease],
) -> Result<(UploadCache, Vec<f32>), &'static str> {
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
    Ok((geometry_uploads, vertex_scratch))
}

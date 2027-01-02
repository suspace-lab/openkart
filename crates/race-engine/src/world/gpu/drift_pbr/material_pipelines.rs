//! Drift material layouts and per-scene pipeline variants.
use super::super::{
    asset_leases::{PipelineLease, ShaderLease},
    bevy_assets, material_pipelines_for_depth, shader_kind, Layouts,
};
use super::{DriftGlobalsUniform, DriftPbrConfig, RenderScene};
use bevy::render::renderer::RenderDevice;
use std::{collections::BTreeMap, num::NonZeroU64, sync::Arc};

pub(super) fn create_layouts(device: &wgpu::Device, shared_layouts: &Layouts) -> Arc<Layouts> {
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

    let drift_images_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Drift UE4 PBR material layout"),
        entries: &entries,
    });
    let drift_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Drift UE4 PBR pipeline layout"),
        bind_group_layouts: &[
            &shared_layouts.viewport,
            &shared_layouts.skin,
            &drift_images_layout,
            &shared_layouts.uniforms,
        ],
        push_constant_ranges: &[],
    });

    // Material bindings and pipeline leases must share the same layout handles.
    Arc::new(Layouts {
        images: drift_images_layout,
        uniforms: shared_layouts.uniforms.clone(),
        skin: shared_layouts.skin.clone(),
        viewport: shared_layouts.viewport.clone(),
        pipeline: drift_pipeline_layout,
    })
}

pub(super) struct MaterialPipelines {
    pub(super) pipelines: Vec<Arc<PipelineLease>>,
    pub(super) pipeline_fog_modes: Vec<Option<u32>>,
    pub(super) material_pipelines: Vec<[usize; 2]>,
}

pub(super) fn create_pipelines(
    render_device: &RenderDevice,
    layouts: &Arc<Layouts>,
    model: &RenderScene<'_>,
    config: &DriftPbrConfig,
    hdr_format: wgpu::TextureFormat,
    gpu_generation: u64,
) -> Result<MaterialPipelines, &'static str> {
    let device = render_device.wgpu_device();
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
    let mut shader_cache: BTreeMap<[u32; 3], Arc<ShaderLease>> = BTreeMap::new();

    let mut pipeline = |key: [u32; 14]| {
        if let Some(&existing) = keys.get(&key) {
            return Ok(existing);
        }
        let skey = [key[9], key[10], key[12]];
        let shader = shader_cache
            .entry(skey)
            .or_insert_with(|| {
                Arc::new(ShaderLease {
                    module: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("Drift UE4 world shader"),
                        source: wgpu::ShaderSource::Wgsl(
                            include_str!("../../../drift_world_scene.wgsl").into(),
                        ),
                    }),
                })
            })
            .clone();
        let raw_pipe = bevy_assets::prepare_material(
            render_device,
            &layouts.pipeline,
            &shader.module,
            key,
            hdr_format,
            true,
        );
        let lease = Arc::new(PipelineLease::new_custom(
            gpu_generation,
            raw_pipe,
            shader,
            Arc::clone(layouts),
        ));
        let id = pipelines.len();
        pipelines.push(lease);
        pipeline_fog_modes.push(None);
        keys.insert(key, id);
        Ok(id)
    };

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
                            shader_kind(mat.values[26])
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
                    material_pipelines.push(material_pipelines_for_depth(
                        key,
                        mat.values[26],
                        &mut pipeline,
                    )?);
                }
            }
        }
    }
    Ok(MaterialPipelines {
        pipelines,
        pipeline_fog_modes,
        material_pipelines,
    })
}

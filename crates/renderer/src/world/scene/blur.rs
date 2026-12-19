//! Original boost blur state and ordered capture/history/overlay GPU consumer.
use super::{error, AssetAccess, ModelParts, RenderScene};
use crate::RuntimeError;
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
use openkart_simulation::boost_blur::{blur_capture_opacity, BoostBlurTransition};
use wgpu::util::DeviceExt;
#[derive(Clone)]
pub(crate) struct Blur {
    pub textures: Vec<usize>,
    pub colors: Vec<u32>,
    duration: u32,
    allowed: bool,
    transition: BoostBlurTransition,
    last: Vec<Option<u32>>,
    pub plan: Vec<(Option<f32>, f32)>,
}
impl Blur {
    pub fn state(&self) -> Vec<f64> {
        let mut out = vec![
            self.transition.enabled as u8 as f64,
            self.transition.drawable as u8 as f64,
            self.transition.start as f64,
            self.transition.previous as f64,
            self.allowed as u8 as f64,
        ];
        for (index, last) in self.last.iter().enumerate() {
            out.push(last.map(|v| v as f64).unwrap_or(-1.));
            let plan = self.plan.get(index);
            out.push(plan.and_then(|v| v.0).map(|v| v as f64).unwrap_or(-1.));
            out.push(plan.map(|v| v.1 as f64).unwrap_or(0.));
        }
        out
    }
    pub fn reset(&mut self) {
        self.transition = BoostBlurTransition::default();
        self.last.fill(None);
        self.plan.clear();
    }
}
pub fn blur(
    world: &mut World,
    view: u32,
    textures: &[u32],
    values: &[f64],
) -> Result<(), RuntimeError> {
    if textures.is_empty()
        || textures.len() > 2
        || values.len() != textures.len() + 2
        || values.iter().any(|v| !v.is_finite())
        || values[0] < 0.
        || values[0] > u32::MAX as f64
        || values[0].fract() != 0.
        || values[0] > 0. && values[0] < 100.
        || ![0., 1.].contains(&values[1])
        || values[2..]
            .iter()
            .any(|v| *v < 0. || *v > u32::MAX as f64 || v.fract() != 0.)
    {
        return Err(error("Native boost blur source layout"));
    }
    let model =
        crate::world_scene::get_model(world, view).ok_or_else(|| error("Stale blur view"))?;
    crate::simulation::validate(world, model.session)?;
    if model.instance.actors.is_empty()
        || model.instance.role.is_hud_scene()
        || model.instance.role.is_hud_portrait()
    {
        return Err(error("Native boost blur local actor missing"));
    }
    for id in textures {
        let texture = model
            .assets
            .textures
            .get(*id as usize)
            .ok_or_else(|| error("Blur mask texture missing"))?;
        if texture.borrowed_target.is_some()
            || texture.layout.len() < 4
            || texture.layout[..4] != [0, 128, 128, 1]
            || texture.data.len() != 128 * 128 * 4
        {
            return Err(error("Original blur mask dimensions/format"));
        }
    }
    let textures = textures.iter().map(|id| *id as usize).collect::<Vec<_>>();
    let colors = values[2..].iter().map(|v| *v as u32).collect::<Vec<_>>();
    let duration = values[0] as u32;
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    if let Some(old) = &mut model.instance.blur {
        if old.textures != textures || old.colors != colors || old.duration != duration {
            return Err(error("Blur source topology changed"));
        }
        old.allowed = values[1] != 0.;
        return Ok(());
    }
    if model.view.sealed {
        return Err(error("Blur source sealed"));
    }
    model.instance.blur = Some(Blur {
        last: vec![None; textures.len()],
        textures,
        colors,
        duration,
        allowed: values[1] != 0.,
        transition: BoostBlurTransition::default(),
        plan: vec![],
    });
    Ok(())
}
pub(super) fn update(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    time: u32,
) -> Result<(), &'static str> {
    let Some(blur) = &mut model.instance.blur else {
        return Ok(());
    };
    blur.plan.clear();
    if !model.instance.race_paused {
        let input = scenes.actor(model.instance.actors[0])?.input;
        let state = core::number_word(input[43]);
        let speed = input[44];
        blur.transition.advance(time, state, speed, blur.allowed);
    }
    let Some(opacity) = blur.transition.opacity(time) else {
        return Ok(());
    };
    for (index, color) in blur.colors.iter().enumerate() {
        let capture = blur_capture_opacity(blur.last[index], time, blur.duration);
        if capture.is_some() {
            blur.last[index] = Some(time)
        }
        let alpha = ((*color >> 24) as f32 * opacity).trunc() as f64 / 255.;
        blur.plan.push((capture, alpha as f32));
    }
    Ok(())
}
struct Layer {
    mask: wgpu::TextureView,
    history: wgpu::TextureView,
    color: u32,
}
pub struct Gpu {
    layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    capture: wgpu::TextureView,
    layers: Vec<Layer>,
    pub plan: Vec<(Option<f32>, f32)>,
}
impl Gpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        model: &RenderScene<'_>,
        blur: &Blur,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Original blur sources"),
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Original boost blur"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../world_blur.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = |blended: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Original blur pass"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        // History samples use RGB. Source-over alpha preserves
                        // coverage when the same blend is used on the surface.
                        blend: blended.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let texture = |size, label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let capture = texture(256, "Original blur capture").create_view(&Default::default());
        let layers = blur
            .textures
            .iter()
            .zip(&blur.colors)
            .map(|(id, color)| {
                let mask = texture(128, "Original blur mask");
                queue.write_texture(
                    mask.as_image_copy(),
                    &model.texture(*id).expect("Validated blur mask").data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(128 * 4),
                        rows_per_image: Some(128),
                    },
                    wgpu::Extent3d {
                        width: 128,
                        height: 128,
                        depth_or_array_layers: 1,
                    },
                );
                Layer {
                    mask: mask.create_view(&Default::default()),
                    history: texture(256, "Original blur history").create_view(&Default::default()),
                    color: *color,
                }
            })
            .collect();
        Self {
            layout,
            copy: pipeline(false),
            blend: pipeline(true),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            capture,
            layers,
            plan: blur.plan.clone(),
        }
    }
    pub fn render(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: [u32; 2],
    ) {
        for (index, (capture, opacity)) in self.plan.iter().enumerate() {
            let layer = &self.layers[index];
            if let Some(alpha) = capture {
                self.pass(
                    device,
                    encoder,
                    &self.capture,
                    target,
                    &layer.mask,
                    [1., 1., 1., 1.],
                    [0., 0.],
                    0,
                    false,
                );
                let color = layer.color;
                self.pass(
                    device,
                    encoder,
                    &layer.history,
                    &self.capture,
                    &layer.mask,
                    [
                        ((color >> 16) & 255) as f32 / 255.,
                        ((color >> 8) & 255) as f32 / 255.,
                        (color & 255) as f32 / 255.,
                        *alpha,
                    ],
                    [-0.5 / 256., 0.5 / 256.],
                    1,
                    true,
                );
            }
            self.pass(
                device,
                encoder,
                target,
                &layer.history,
                &layer.mask,
                [1., 1., 1., *opacity],
                [-0.5 / size[0] as f32, 0.5 / size[1] as f32],
                2,
                true,
            );
        }
    }
    fn pass(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        image: &wgpu::TextureView,
        mask: &wgpu::TextureView,
        color: [f32; 4],
        offset: [f32; 2],
        mode: u32,
        blend: bool,
    ) {
        let mut bytes = vec![];
        for value in color.into_iter().chain(offset) {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(mode.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Original blur values"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(image),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(mask),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Original boost blur ordered pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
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
        pass.set_pipeline(if blend { &self.blend } else { &self.copy });
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}
// Optimization note (blur-history-pass): preserve 256-square capture, per-layer
// sequential framebuffer feedback and exact quantized decay. Pass fusion,
// scratch bindgroups or alternative blur are NOT_MEASURED; require state/wrap,
// pause/resize/masks/layer order/recovery images and isolated CPU/GPU A/B.

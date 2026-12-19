//! Official Bevy 0.17.3 FXAA on the Port's shared RenderDevice. Captures and
//! bindings are Rust-owned; an ordered panel command replaces legacy host quads.
use std::collections::{BTreeMap, BTreeSet};

pub type Key = [u32; 3]; // destination identity, panel width, panel height
struct Capture {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}
pub struct Fxaa {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    captures: BTreeMap<Key, Capture>,
}
impl Fxaa {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Bevy FXAA source layout"),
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
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Bevy 0.17.3 official FXAA High"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../vendor/bevy-fxaa/fxaa.wgsl").into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Bevy FXAA pipeline layout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Bevy FXAA High"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("fullscreen_vertex_shader"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        Self {
            pipeline,
            layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("Bevy FXAA linear clamp"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            captures: BTreeMap::new(),
        }
    }
    pub fn prepare(&mut self, device: &wgpu::Device, keys: &BTreeSet<Key>) {
        // Keep only this frame's panel sizes. Same-frame resize and multiple
        // panels each retain their own snapshot; AA off releases all captures.
        self.captures.retain(|key, _| keys.contains(key));
        for &key in keys {
            self.captures.entry(key).or_insert_with(|| {
                let texture = crate::texture(
                    device,
                    "Bevy FXAA panel capture",
                    key[1],
                    key[2],
                    wgpu::TextureFormat::Rgba8Unorm,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                let view = texture.create_view(&Default::default());
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Bevy FXAA panel source"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                Capture { texture, group }
            });
        }
    }
    pub fn remove(&mut self, target: u32) {
        self.captures.retain(|key, _| key[0] != target);
    }
    pub fn stats(&self) -> [f64; 2] {
        [
            self.captures.len() as f64,
            self.captures
                .keys()
                .map(|k| k[1] as u64 * k[2] as u64 * 4)
                .sum::<u64>() as f64,
        ]
    }
    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        view: &wgpu::TextureView,
        target: u32,
        rect: [u32; 4],
    ) {
        let [x, y, width, height] = rect;
        let capture = &self.captures[&[target, width, height]];
        let mut source = texture.as_image_copy();
        source.origin = wgpu::Origin3d { x, y, z: 0 };
        encoder.copy_texture_to_texture(
            source,
            capture.texture.as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Bevy FXAA High"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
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
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0., 1.);
        pass.set_scissor_rect(x, y, width, height);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &capture.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

// Optimization note (fxaa-capture): the official WGSL runs directly; no host numeric
// compatibility path. A copied panel avoids texture feedback and isolates cards.
// Native ping-pong final targets could remove this copy (NOT_MEASURED), once
// scene/effect/outline/HUD ownership, transparent panels and recovery A/B pass.

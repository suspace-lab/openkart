//! NativeUI geometry expansion. Layout/font/atlas lookup remain host owners;
//! ordered affine rectangles become indexed GPU vertices only inside Rust.
use bevy::render::{
    render_phase::TrackedRenderPass,
    render_resource::{BindGroup, Buffer, RawBufferVec, RenderPipeline},
    renderer::{RenderDevice, RenderQueue},
};
pub use openkart_native_ui::quads::{expand, CAPACITY, STRIDE};
pub use openkart_native_ui::tree_paint::QuadDepth;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};
use wgpu::util::DeviceExt;
struct Pack {
    pipeline: RenderPipeline,
    multiply: Option<RenderPipeline>,
    uniforms: wgpu::BindGroupLayout,
    dashboard: HashMap<(wgpu::TextureFormat, QuadDepth), RenderPipeline>,
}
enum Storage {
    Private {
        vertices: Buffer,
        uniforms: BindGroup,
    },
    Arena {
        offset: u64,
        bytes: u64,
        uniform: u32,
    },
}
pub struct Draw {
    pub(crate) content_fingerprint: Option<u64>,
    storage: Storage,
    source: u32,
    count: u32,
    depth: Option<(wgpu::TextureFormat, QuadDepth)>,
    multiply: bool,
}
struct Arena {
    uniforms: wgpu::Buffer,
    group: BindGroup,
    uniform_capacity: u64,
}

fn changed_vertices(uploaded: &[f32], next: &[f32]) -> Option<Range<usize>> {
    if uploaded.len() != next.len() {
        return (!next.is_empty()).then_some(0..next.len());
    }
    let uploaded = bytemuck::cast_slice::<_, u32>(uploaded);
    let next = bytemuck::cast_slice::<_, u32>(next);
    let first = uploaded
        .iter()
        .zip(next)
        .position(|(old, new)| old != new)?;
    let unchanged_tail = uploaded[first + 1..]
        .iter()
        .rev()
        .zip(next[first + 1..].iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    Some(first..next.len() - unchanged_tail)
}

pub struct Quads {
    private: Option<Pack>,
    shared: Option<Pack>,
    indices: Buffer,
    images: wgpu::BindGroupLayout,
    groups: BTreeMap<u32, BindGroup>,
    targets: std::collections::BTreeSet<u32>,
    arena: Option<Arena>,
    vertices: RawBufferVec<f32>,
    uniforms: Vec<u8>,
    uniform_offsets: BTreeMap<[u32; 4], u32>,
    vertex_shadow: Vec<f32>,
    uniform_shadow: Vec<u8>,
    // Last frame: batches, private VB/UB, arena VB/UB allocations,
    // uniform bind groups, passes, vertex/uniform queue writes.
    metrics: [f64; 9],
}
impl Quads {
    fn vertex_buffer() -> RawBufferVec<f32> {
        let mut vertices = RawBufferVec::new(wgpu::BufferUsages::VERTEX);
        vertices.set_label(Some("NativeUI vertex arena"));
        vertices
    }

    pub fn new(device: &wgpu::Device) -> Self {
        let indices: Vec<u32> = (0..CAPACITY as u32)
            .flat_map(|i| [i * 4, i * 4 + 1, i * 4 + 2, i * 4, i * 4 + 2, i * 4 + 3])
            .collect();
        Self {
            private: None,
            shared: None,
            indices: device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("NativeUI shared quad indices"),
                    contents: bytemuck::cast_slice(&indices),
                    usage: wgpu::BufferUsages::INDEX,
                })
                .into(),
            images: crate::render_port::image_layout(device, 1),
            groups: BTreeMap::new(),
            targets: Default::default(),
            arena: None,
            vertices: Self::vertex_buffer(),
            uniforms: Vec::new(),
            uniform_offsets: BTreeMap::new(),
            vertex_shadow: Vec::new(),
            uniform_shadow: Vec::new(),
            metrics: [0.; 9],
        }
    }
    fn pack(device: &wgpu::Device, images: &wgpu::BindGroupLayout, dynamic: bool) -> Pack {
        let uniforms = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("NativeUI quad view"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: dynamic,
                    min_binding_size: std::num::NonZeroU64::new(16),
                },
                count: None,
            }],
        });
        let pipeline = Self::pipeline(device, images, &uniforms, None, false);
        Pack {
            pipeline,
            multiply: None,
            uniforms,
            dashboard: HashMap::new(),
        }
    }

    fn pipeline(
        device: &wgpu::Device,
        images: &wgpu::BindGroupLayout,
        uniforms: &wgpu::BindGroupLayout,
        depth: Option<(wgpu::TextureFormat, QuadDepth)>,
        multiply: bool,
    ) -> RenderPipeline {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("NativeUI quad pipeline"),
            bind_group_layouts: &[uniforms, images],
            push_constant_ranges: &[],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("NativeUI quad WGSL"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../ui_quads.wgsl").into()),
        });
        let attributes =
            wgpu::vertex_attr_array![0=>Float32x2,1=>Float32x2,2=>Float32x4,3=>Float32x4];
        device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("NativeUI semantic quads"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: 48,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    }],
                },
                fragment: wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: Some(if multiply {
                            wgpu::BlendState {
                                color: wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::Dst,
                                    dst_factor: wgpu::BlendFactor::Zero,
                                    operation: wgpu::BlendOperation::Add,
                                },
                                alpha: wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::Zero,
                                    dst_factor: wgpu::BlendFactor::One,
                                    operation: wgpu::BlendOperation::Add,
                                },
                            }
                        } else {
                            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }
                .into(),
                primitive: Default::default(),
                depth_stencil: depth.map(|(format, mode)| wgpu::DepthStencilState {
                    format,
                    depth_write_enabled: true,
                    depth_compare: match mode {
                        QuadDepth::DashboardMask => wgpu::CompareFunction::GreaterEqual,
                        _ => wgpu::CompareFunction::LessEqual,
                    },
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
            .into()
    }
    pub fn begin_frame(&mut self) {
        self.vertices.clear();
        self.uniforms.clear();
        self.uniform_offsets.clear();
        self.metrics = [0.; 9];
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        vertices: &[f32],
        target: u32,
        source: u32,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        size: [u32; 2],
        premultiplied: bool,
        shared: bool,
        capture_content: bool,
        multiply: bool,
        depth: Option<(wgpu::TextureFormat, QuadDepth)>,
    ) -> Draw {
        self.metrics[0] += 1.;
        self.targets.insert(target);
        let pack = if shared {
            &mut self.shared
        } else {
            &mut self.private
        };
        if pack.is_none() {
            *pack = Some(Self::pack(device, &self.images, shared));
        }
        let pack = pack.as_mut().unwrap();
        if let Some(key) = depth {
            pack.dashboard.entry(key).or_insert_with(|| {
                Self::pipeline(device, &self.images, &pack.uniforms, Some(key), false)
            });
        }
        if multiply && pack.multiply.is_none() {
            pack.multiply = Some(Self::pipeline(
                device,
                &self.images,
                &pack.uniforms,
                None,
                true,
            ));
        }
        self.groups.entry(source).or_insert_with(|| {
            device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("NativeUI source"),
                    layout: &self.images,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
                .into()
        });
        let values = [
            size[0] as f32,
            size[1] as f32,
            u32::from(premultiplied) as f32,
            u32::from(depth.is_some()) as f32,
        ];
        let storage = if shared {
            let offset = self.vertices.len() as u64 * 4;
            self.vertices.values_mut().extend_from_slice(vertices);
            let key = [
                size[0],
                size[1],
                u32::from(premultiplied),
                u32::from(depth.is_some()),
            ];
            let uniform = if let Some(offset) = self.uniform_offsets.get(&key) {
                *offset
            } else {
                let offset = (self.uniforms.len() + 255) & !255;
                self.uniforms.resize(offset + 16, 0);
                self.uniforms[offset..offset + 16].copy_from_slice(bytemuck::cast_slice(&values));
                self.uniform_offsets.insert(key, offset as u32);
                offset as u32
            };
            Storage::Arena {
                offset,
                bytes: vertices.len() as u64 * 4,
                uniform,
            }
        } else {
            self.metrics[1] += 1.;
            self.metrics[2] += 1.;
            self.metrics[5] += 1.;
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("NativeUI view parameters"),
                contents: bytemuck::cast_slice(&values),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let uniforms = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("NativeUI view binding"),
                layout: &self.private.as_ref().unwrap().uniforms,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            Storage::Private {
                vertices: device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("NativeUI Rust expanded vertices"),
                        contents: bytemuck::cast_slice(vertices),
                        usage: wgpu::BufferUsages::VERTEX,
                    })
                    .into(),
                uniforms: uniforms.into(),
            }
        };
        let hash = crate::native_scene_graph::capture_fingerprint(capture_content, || {
            let hash = crate::native_scene_graph::fingerprint(
                crate::native_scene_graph::HASH_SEED,
                bytemuck::cast_slice(vertices),
            );
            let hash = crate::native_scene_graph::fingerprint(
                hash,
                bytemuck::cast_slice(&[
                    target,
                    source,
                    size[0],
                    size[1],
                    u32::from(premultiplied),
                    u32::from(multiply),
                ]),
            );
            depth.map_or(hash, |(_, mode)| {
                crate::native_scene_graph::fingerprint(hash, &(mode as u32).to_le_bytes())
            })
        });
        Draw {
            content_fingerprint: hash,
            storage,
            source,
            count: vertices.len() as u32 / 48 * 6,
            depth,
            multiply,
        }
    }
    fn buffer(
        device: &wgpu::Device,
        label: &str,
        capacity: u64,
        usage: wgpu::BufferUsages,
    ) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: capacity,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    fn group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffer: &wgpu::Buffer,
    ) -> BindGroup {
        device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("NativeUI arena view binding"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer,
                        offset: 0,
                        size: std::num::NonZeroU64::new(16),
                    }),
                }],
            })
            .into()
    }
    pub fn upload(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        passes: u32,
    ) -> Result<(), String> {
        self.metrics[6] = passes as f64;
        if self.vertices.is_empty() {
            return Ok(());
        }
        if self.vertices.len() > self.vertices.capacity() {
            // Preserve the original minimum of 256 bytes and power-of-two growth.
            self.vertices
                .reserve(self.vertices.len().next_power_of_two().max(64), device);
            self.vertex_shadow.clear();
            self.metrics[3] += 1.;
        }
        let gpu_device = device.wgpu_device();
        let uniform_bytes = self.uniforms.len() as u64;
        if self.arena.is_none() {
            let uniform_capacity = uniform_bytes.next_power_of_two().max(256);
            let uniforms = Self::buffer(
                gpu_device,
                "NativeUI uniform arena",
                uniform_capacity,
                wgpu::BufferUsages::UNIFORM,
            );
            let group = Self::group(
                gpu_device,
                &self.shared.as_ref().unwrap().uniforms,
                &uniforms,
            );
            self.arena = Some(Arena {
                uniforms,
                group,
                uniform_capacity,
            });
            self.metrics[4] += 1.;
            self.metrics[5] += 1.;
            self.uniform_shadow.clear();
        }
        let arena = self.arena.as_mut().unwrap();
        if uniform_bytes > arena.uniform_capacity {
            arena.uniform_capacity = uniform_bytes.next_power_of_two();
            arena.uniforms = Self::buffer(
                gpu_device,
                "NativeUI uniform arena",
                arena.uniform_capacity,
                wgpu::BufferUsages::UNIFORM,
            );
            arena.group = Self::group(
                gpu_device,
                &self.shared.as_ref().unwrap().uniforms,
                &arena.uniforms,
            );
            self.uniform_shadow.clear();
            self.metrics[4] += 1.;
            self.metrics[5] += 1.;
        }
        // Queue writes follow the previous frame's submits; distinct offsets
        // keep all same-frame versions alive. Compare bits, including -0.
        if let Some(range) = changed_vertices(&self.vertex_shadow, self.vertices.values()) {
            self.vertices
                .write_buffer_range(queue, range)
                .map_err(|error| error.to_string())?;
            self.vertex_shadow.clone_from(self.vertices.values());
            self.metrics[7] += 1.;
        }
        if self.uniforms != self.uniform_shadow {
            queue.write_buffer(&arena.uniforms, 0, &self.uniforms);
            self.uniform_shadow.clone_from(&self.uniforms);
            self.metrics[8] += 1.;
        }
        Ok(())
    }
    pub fn render<'a>(
        &'a self,
        device: &RenderDevice,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth: Option<&wgpu::TextureView>,
        clear_depth: bool,
        draws: impl Iterator<Item = &'a Draw>,
    ) {
        let mut draws = draws.peekable();
        let first = draws.peek().unwrap();
        let pack = if matches!(first.storage, Storage::Arena { .. }) {
            self.shared.as_ref().unwrap()
        } else {
            self.private.as_ref().unwrap()
        };
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("NativeUI semantic quads"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: if clear_depth {
                        wgpu::LoadOp::Clear(1.)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        let mut pass = TrackedRenderPass::new(device, pass);
        pass.set_index_buffer(self.indices.slice(..), 0, wgpu::IndexFormat::Uint32);
        for draw in draws {
            let pipeline = if draw.multiply {
                pack.multiply.as_ref().unwrap()
            } else {
                draw.depth
                    .map_or(&pack.pipeline, |key| &pack.dashboard[&key])
            };
            pass.set_render_pipeline(pipeline);
            match &draw.storage {
                Storage::Private { vertices, uniforms } => {
                    pass.set_bind_group(0, uniforms, &[]);
                    pass.set_vertex_buffer(0, vertices.slice(..));
                }
                Storage::Arena {
                    offset,
                    bytes,
                    uniform,
                } => {
                    let arena = self.arena.as_ref().unwrap();
                    pass.set_bind_group(0, &arena.group, &[*uniform]);
                    let vertices = self.vertices.buffer().unwrap();
                    pass.set_vertex_buffer(0, vertices.slice(*offset..offset + bytes));
                }
            }
            pass.set_bind_group(1, &self.groups[&draw.source], &[]);
            pass.draw_indexed(0..draw.count, 0, 0..1);
        }
    }
    pub fn remove(&mut self, id: u32) {
        self.groups.remove(&id);
        self.targets.remove(&id);
        if self.targets.is_empty() {
            self.arena = None;
            self.vertices = Self::vertex_buffer();
            self.uniforms = Vec::new();
            self.vertex_shadow = Vec::new();
            self.uniform_shadow = Vec::new();
        }
    }
    pub fn stats(&self) -> [f64; 11] {
        let mut values = [0.; 11];
        values[..9].copy_from_slice(&self.metrics);
        if let Some(a) = &self.arena {
            values[9] = (self.vertices.capacity() * 4) as f64;
            values[10] = a.uniform_capacity as f64;
        }
        values
    }
}

#[cfg(test)]
mod vertex_upload_tests {
    use super::changed_vertices;

    #[test]
    fn one_word_aligned_write_reproduces_the_full_vertex_image() {
        let nan = f32::from_bits(0x7fc00042);
        let mut uploaded = [1., 0., nan, 4., 5., 6.];
        let next = [1., -0., nan, 4., 7., 6.];
        let range = changed_vertices(&uploaded, &next).unwrap();
        assert_eq!(range, 1..5);
        assert_eq!(changed_vertices(&uploaded, &next), Some(range.clone()));
        uploaded[range.clone()].copy_from_slice(&next[range]);
        assert_eq!(uploaded.map(f32::to_bits), next.map(f32::to_bits));
        assert_eq!(changed_vertices(&uploaded, &next), None);
    }

    #[test]
    fn size_change_or_new_allocation_initializes_the_entire_live_prefix() {
        let vertices = [1., 2., 3., 4.];
        assert_eq!(changed_vertices(&[], &vertices), Some(0..4));
        assert_eq!(changed_vertices(&vertices, &vertices[..2]), Some(0..2));
        assert_eq!(changed_vertices(&vertices[..2], &vertices), Some(0..4));
        assert_eq!(changed_vertices(&vertices, &[]), None);
    }
}
// F64 affine operations then f32 storage preserve
// surface/legacy BufferAttribute rounding; SIMD/FMA or f32-only matrices have gain
// NOT_MEASURED. Prove fractional/rotated/DPR, negative sizes, alpha/clip and A/B.
// Optimization note (ui-quad-arena-rings): one bounded arena relies on Queue ordering.
// A buffer ring/mapped staging could reduce write waits, but increases peak GPU
// memory (NOT_MEASURED). Prove in-flight frames, dirty skips, growth, release,
// recovery and independent CPU/GPU A/B before changing this lifetime contract.

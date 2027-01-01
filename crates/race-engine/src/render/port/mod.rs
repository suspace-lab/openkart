//! Shared-device, ordered render targets and existing-shader consumers for M4.
use crate::shader_compile;
#[cfg(not(target_arch = "wasm32"))]
mod desktop_readback;
mod execute;
pub(crate) mod frame_input_ranges;
mod prepare;
mod prepare_draws;
mod present;
mod render_plan;
mod restore;
mod rewind_path;
mod submit;
pub(crate) use restore::RestoreRecipe;
pub(crate) mod hud_intent;
use bevy::{
    prelude::Resource,
    render::{
        render_phase::TrackedRenderPass,
        render_resource::{BindGroup, Buffer, RenderPipeline},
        renderer::{RenderDevice, RenderQueue},
    },
};
use render_plan::{Load as AttachmentLoad, RenderPlan, WORLD_WITH_DEPTH_RESOLVE};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, OnceLock};
use submit::{FrameArena, UniformField};
use wgpu::util::DeviceExt;
const STRIDE: usize = 40;
const MAX_BYTES: usize = 64 * 1024 * 1024;
struct Program {
    restore: (String, String, u32, Vec<u32>, u32, Vec<u32>),
    fields: Vec<UniformField>,
    vertex: wgpu::ShaderModule,
    fragment: wgpu::ShaderModule,
    uniforms: wgpu::BindGroupLayout,
    images: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    attributes: Vec<wgpu::VertexAttribute>,
    stride: u64,
    bytes: u64,
    samplers: usize,
    depth_output: bool,
}
struct Mesh {
    vertex: Buffer,
    index: Buffer,
    values: Vec<f32>,
    indices: Vec<u32>,
    stride: usize,
}
struct Image {
    restore: Arc<Mutex<ImageRestore>>,
    alias_sampler: Option<[u32; 4]>,
    // Bound to this exact texture view + sampler owner, never a reusable ID.
    // Removal, replacement, alias creation and device restore create/drop it
    // with the Image, so no bind group can survive into another GPU generation.
    present_group: OnceLock<wgpu::BindGroup>,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    depth: Option<wgpu::TextureView>,
    world_depth: Option<WorldDepth>,
    target: bool,
    size: [u32; 2],
}
/// A D16 world can write directly into a D32 composition target's color.
struct WorldDepth {
    view: wgpu::TextureView,
    resolve_group: wgpu::BindGroup,
}
fn image_depth_format(image: &Image) -> wgpu::TextureFormat {
    match &*image.restore.lock().unwrap() {
        ImageRestore::Raw { flags, .. } if flags.get(4) == Some(&16) => {
            wgpu::TextureFormat::Depth16Unorm
        }
        _ => wgpu::TextureFormat::Depth32Float,
    }
}
enum ImageRestore {
    Raw {
        size: [u32; 2],
        flags: Vec<u32>,
        rgba: Vec<u8>,
        target: bool,
    },
    Encoded {
        layout: Vec<u32>,
        bytes: Vec<u8>,
        flip: bool,
        srgb: bool,
        base_rgba: Option<Vec<u8>>,
    },
}

fn flip_rows(rgba: &mut [u8], width: u32) {
    let stride = width as usize * 4;
    let half = rgba.len() / stride / 2 * stride;
    let (top, bottom) = rgba.split_at_mut(half);
    for (a, b) in top
        .chunks_exact_mut(stride)
        .zip(bottom.rchunks_exact_mut(stride))
    {
        a.swap_with_slice(b);
    }
}

// The layout and mip lengths have already passed texture_data admission.
fn rgba_mip(kind: u32, mip: &[u32], bytes: &[u8], flip: bool) -> Result<Vec<u8>, String> {
    let mut rgba = if kind == 0 {
        bytes.to_vec()
    } else {
        crate::world_texture::decode(bytes, mip[0], mip[1], kind).map_err(fail)?
    };
    if flip {
        flip_rows(&mut rgba, mip[0]);
    }
    Ok(rgba)
}

// Return the upload payload and any base-only write needed after GPU image creation.
fn encoded_upload<'a>(
    layout: &[u32],
    bytes: &[u8],
    flip_y: bool,
    base_rgba: Option<&'a [u8]>,
) -> Result<(crate::world_scene::Texture, Option<&'a [u8]>), String> {
    let mut source = crate::world_scene::texture_data(layout, bytes).map_err(fail)?;
    if base_rgba.is_some_and(|base| base.len() != (layout[1] * layout[2] * 4) as usize) {
        return Err(fail("M4 restored base texture size"));
    }
    if !flip_y {
        return Ok((source, base_rgba));
    }
    let kind = layout[0];
    if kind == 0 {
        let mut offset = 0;
        for mip in layout[10..].chunks_exact(3) {
            let end = offset + mip[2] as usize;
            flip_rows(&mut source.data[offset..end], mip[0]);
            offset = end;
        }
        // Generated RGBA mips must still derive from the original, unpatched base.
        return Ok((source, base_rgba));
    }

    // Check the entire expanded chain before decoding even the first block.
    let mut total = 0usize;
    for mip in source.layout[10..].chunks_exact_mut(3) {
        mip[2] = mip[0] * mip[1] * 4;
        total = total
            .checked_add(mip[2] as usize)
            .filter(|&len| len <= MAX_BYTES)
            .ok_or("M4 decoded texture budget")?;
    }
    source.layout[0] = 0;
    // Keep BC's original mip count when passing the decoded payload as RGBA.
    source.layout[9] &= !1;

    // A patched base is already in upload coordinates, including the flip.
    let mut offset = layout[12] as usize;
    source.data = match base_rgba {
        Some(base) => base.to_vec(),
        None => rgba_mip(kind, &layout[10..13], &bytes[..offset], true)?,
    };
    source.data.reserve_exact(total - source.data.len());
    for mip in layout[13..].chunks_exact(3) {
        let end = offset + mip[2] as usize;
        source
            .data
            .extend_from_slice(&rgba_mip(kind, mip, &bytes[offset..end], true)?);
        offset = end;
    }
    Ok((source, None))
}

struct Draw {
    pipeline: RenderPipeline,
    uniforms: BindGroup,
    images: BindGroup,
    vertex: Option<[u64; 2]>,
    index: Option<[u64; 2]>,
}
struct Frame {
    next_outline_scope: crate::world_draw_scope::PassScope,
    panel_viewports: BTreeMap<usize, bevy::render::render_resource::BindGroup>,
    offscreen: bool,
    commands: Vec<[u32; STRIDE]>,
    floats: Buffer,
    bytes: Buffer,
    index_bytes: Buffer,
    uploads: Option<wgpu::Buffer>,
    vertices: BTreeMap<u32, [u64; 2]>,
    indices: BTreeMap<u32, [u64; 2]>,
    prepared: Vec<Option<Draw>>,
    ui: BTreeMap<usize, crate::ui_quads::Draw>,
    values: Vec<f32>,
    plan: RenderPlan,
}
#[derive(Resource)]
pub struct Port {
    programs: BTreeMap<u32, Program>,
    meshes: BTreeMap<u32, Mesh>,
    images: BTreeMap<u32, Image>,
    pipelines: BTreeMap<Vec<u32>, RenderPipeline>,
    frame: Option<Frame>,
    outline_scope: crate::world_draw_scope::PassScope,
    image_groups: BTreeMap<Vec<u32>, BindGroup>,
    next: u32,
    present_pipeline: wgpu::RenderPipeline,
    exact_present_pipeline: wgpu::RenderPipeline,
    region_present: crate::surface_region::Presenter,
    present_layout: wgpu::BindGroupLayout,
    viewport_layout: wgpu::BindGroupLayout,
    cropped_panel_submissions: u64,
    depth_pipelines: [wgpu::RenderPipeline; 4],
    depth_layout: wgpu::BindGroupLayout,
    depth_groups: BTreeMap<u32, wgpu::BindGroup>,
    depth_sampler: wgpu::Sampler,
    counters: [f64; 8],
    fxaa: Option<crate::fxaa::Fxaa>,
    smaa: Option<crate::smaa::Smaa>,
    ui: Option<crate::ui_quads::Quads>,
    builtins: [Option<(u32, u32)>; 2],
    arena: FrameArena,
    submit_metrics: [f64; 8],
    plan_scratch: RenderPlan,
    attachment_plan: [usize; 6],
    elided_full_clear_passes: usize,
}
fn fail(s: &str) -> String {
    s.into()
}
/// Explicit Port post-process row kinds. FXAA and SMAA are distinct rows so a
/// requested SMAA frame can never silently execute the FXAA pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PostProcess {
    Fxaa,
    Smaa,
}
impl PostProcess {
    pub(crate) const FXAA_ROW: u32 = 10;
    pub(crate) const SMAA_ROW: u32 = 23;
    pub(crate) fn for_row_kind(kind: u32) -> Option<Self> {
        match kind {
            Self::FXAA_ROW => Some(Self::Fxaa),
            Self::SMAA_ROW => Some(Self::Smaa),
            _ => None,
        }
    }
    #[cfg(test)]
    pub(crate) fn row_kind(self) -> u32 {
        match self {
            Self::Fxaa => Self::FXAA_ROW,
            Self::Smaa => Self::SMAA_ROW,
        }
    }
}
fn ui_end(rows: &[[u32; STRIDE]], first: usize) -> usize {
    let mut end = first + 1;
    let start = &rows[first];
    if start[6] & 2 != 0 {
        while end < rows.len()
            && rows[end][0] == 12
            && rows[end][1] == start[1]
            && rows[end][6] == start[6]
            // Dashboard masks change the depth comparison per draw, not the
            // attachment. Preserve order and never mix depthless pipelines.
            && (rows[end][8] == start[8]
                || (cfg!(not(target_arch = "wasm32")) && rows[end][8] != 0 && start[8] != 0))
        {
            end += 1;
        }
    }
    end
}
fn sampler(device: &wgpu::Device, flags: &[u32]) -> wgpu::Sampler {
    let address = |v| match v {
        1000 => wgpu::AddressMode::Repeat,
        1002 => wgpu::AddressMode::MirrorRepeat,
        _ => wgpu::AddressMode::ClampToEdge,
    };
    device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: address(flags[0]),
        address_mode_v: address(flags[1]),
        mag_filter: if flags[3] == 1006 {
            wgpu::FilterMode::Linear
        } else {
            wgpu::FilterMode::Nearest
        },
        min_filter: if matches!(flags[2], 1006..=1008) {
            wgpu::FilterMode::Linear
        } else {
            wgpu::FilterMode::Nearest
        },
        ..Default::default()
    })
}
pub(crate) fn image_layout(device: &wgpu::Device, n: usize) -> wgpu::BindGroupLayout {
    let entries: Vec<_> = (0..n * 2)
        .map(|i| wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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
        })
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("M4 image/sampler interface"),
        entries: &entries,
    })
}
const PRESENT: &str = r#"
@group(0) @binding(0) var image:texture_2d<f32>;
@group(0) @binding(1) var imageSampler:sampler;
struct V{@builtin(position) p:vec4<f32>,@location(0) uv:vec2<f32>}
@vertex fn vertex(@builtin(vertex_index) i:u32)->V{var points=array<vec2<f32>,3>(vec2<f32>(-1.,-1.),vec2<f32>(3.,-1.),vec2<f32>(-1.,3.));var v:V;v.p=vec4<f32>(points[i],0.,1.);v.uv=(points[i]+vec2<f32>(1.))*0.5;return v;}
@fragment fn fragment(v:V)->@location(0) vec4<f32>{return textureSample(image,imageSampler,v.uv);}
// A 1:1 copy still needs PRESENT's vertical flip. Use pixel centers directly
// to avoid filtering and implicit LOD calculation for this full-screen pass.
@fragment fn exact(v:V)->@location(0) vec4<f32>{
    let xy = vec2<i32>(v.p.xy);
    let y = i32(textureDimensions(image, 0).y) - 1 - xy.y;
    return textureLoad(image, vec2<i32>(xy.x, y), 0);
}
"#;
fn scene_phase(row: &[u32; STRIDE]) -> Option<u32> {
    match row[0] {
        6 => Some(row[3]),
        WORLD_WITH_DEPTH_RESOLVE => Some(3),
        11 => Some(3),
        _ => None,
    }
}
impl Port {
    /// Borrow the existing target allocation and its exact sampler. The Port
    /// remains the only allocator/restoration owner; scene materials retain a
    /// lease to these objects and validate this mapping before drawing/ACK.
    pub(crate) fn borrow_target_image(
        &self,
        id: u32,
    ) -> Result<crate::world_gpu::Image, &'static str> {
        let image = self
            .images
            .get(&id)
            .filter(|image| image.target)
            .ok_or("Native scene target borrow is stale or not a target")?;
        Ok(crate::world_gpu::Image {
            texture: image.texture.clone(),
            view: image.view.clone(),
            sampler: image.sampler.clone(),
        })
    }

    pub(crate) fn target_image_matches(&self, id: u32, borrowed: &crate::world_gpu::Image) -> bool {
        self.images.get(&id).is_some_and(|image| {
            image.target
                && image.texture == borrowed.texture
                && image.view == borrowed.view
                && image.sampler == borrowed.sampler
        })
    }

    /// Resolve every native scene command against this frame's prepared ECS
    /// owners and validate actual texture reads before encoding any commands.
    pub(crate) fn validate_scene_draws(
        &self,
        world: &bevy::prelude::World,
        prepared: &[crate::world_scene::PreparedView],
    ) -> Result<(), &'static str> {
        let Some(frame) = &self.frame else {
            return Ok(());
        };
        for row in &frame.commands {
            let phase = scene_phase(row);
            if phase.is_none() && row[0] != 13 {
                continue;
            }
            let view = crate::world_scene::rendered_view(prepared, row[2])
                .ok_or("Native scene command refers to an unprepared view")?;
            let gpu = world
                .get::<crate::world_gpu::GpuWorld>(view.render)
                .ok_or("Native prepared view is missing")?;
            if let Some(phase) = phase {
                if !gpu.phase_prepared(phase) {
                    return Err("P872 render phase was not prepared");
                }
                let target = self
                    .images
                    .get(&row[1])
                    .ok_or("Native scene destination missing")?;
                let world_format = if row[0] == WORLD_WITH_DEPTH_RESOLVE {
                    wgpu::TextureFormat::Depth16Unorm
                } else {
                    image_depth_format(target)
                };
                if gpu.depth_format(phase) != world_format {
                    return Err("Native scene pipeline depth format does not match its attachment");
                }
                if gpu.has_target_borrows() {
                    gpu.validate_target_reads(phase, &target.texture)?;
                }
            }
        }
        Ok(())
    }

    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let present_layout = image_layout(device, 1);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("M4 surface layout"),
            bind_group_layouts: &[&present_layout],
            push_constant_ranges: &[],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("M4 surface copy"),
            source: wgpu::ShaderSource::Wgsl(PRESENT.into()),
        });
        let present = |entry: &'static str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("M4 surface present"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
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
        let depth_layout = execute::depth_copy_layout(device);
        let depth_pipelines = [
            execute::depth_copy_pipeline(
                device,
                &depth_layout,
                wgpu::TextureFormat::Depth32Float,
                true,
            ),
            execute::depth_copy_pipeline(
                device,
                &depth_layout,
                wgpu::TextureFormat::Depth16Unorm,
                true,
            ),
            execute::depth_copy_pipeline(
                device,
                &depth_layout,
                wgpu::TextureFormat::Depth32Float,
                false,
            ),
            execute::depth_copy_pipeline(
                device,
                &depth_layout,
                wgpu::TextureFormat::Depth16Unorm,
                false,
            ),
        ];
        Self {
            depth_pipelines,
            depth_layout,
            depth_groups: BTreeMap::new(),
            depth_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("Depth copy nearest"),
                ..Default::default()
            }),
            programs: BTreeMap::new(),
            meshes: BTreeMap::new(),
            images: BTreeMap::new(),
            pipelines: BTreeMap::new(),
            frame: None,
            outline_scope: Default::default(),
            image_groups: BTreeMap::new(),
            next: 1,
            present_pipeline: present("fragment"),
            exact_present_pipeline: present("exact"),
            region_present: crate::surface_region::Presenter::new(device, format, &present_layout),
            present_layout,
            viewport_layout: crate::world_gpu::viewport_layout(device),
            cropped_panel_submissions: 0,
            counters: [0.; 8],
            fxaa: None,
            smaa: None,
            ui: None,
            builtins: [None; 2],
            arena: FrameArena::default(),
            submit_metrics: [0.; 8],
            plan_scratch: RenderPlan::default(),
            attachment_plan: [0; 6],
            elided_full_clear_passes: 0,
        }
    }
    fn id(&mut self) -> Result<u32, String> {
        self.next = self.next.checked_add(1).ok_or("M4 handle exhaustion")?;
        Ok(self.next - 1)
    }
    pub fn program(
        &mut self,
        device: &wgpu::Device,
        vertex: &str,
        fragment: &str,
        bytes: u32,
        attributes: &[u32],
        samplers: u32,
        uniform_layout: &[u32],
    ) -> Result<u32, String> {
        if self.programs.len() >= 256
            || bytes == 0
            || bytes > 65536
            || bytes % 16 != 0
            || attributes.is_empty()
            || attributes.len() % 2 != 0
            || attributes.len() > 32
            || samplers > 8
        {
            return Err(fail("M4 shader interface budget"));
        }
        let fields = submit::fields(uniform_layout, bytes as usize)?;
        let mut offset = 0;
        let mut attrs = vec![];
        for a in attributes.chunks_exact(2) {
            if a[0] >= 16
                || !(1..=4).contains(&a[1])
                || attrs
                    .iter()
                    .any(|v: &wgpu::VertexAttribute| v.shader_location == a[0])
            {
                return Err(fail("M4 shader attribute"));
            }
            attrs.push(wgpu::VertexAttribute {
                format: match a[1] {
                    1 => wgpu::VertexFormat::Float32,
                    2 => wgpu::VertexFormat::Float32x2,
                    3 => wgpu::VertexFormat::Float32x3,
                    _ => wgpu::VertexFormat::Float32x4,
                },
                offset,
                shader_location: a[0],
            });
            offset += a[1] as u64 * 4;
        }
        let vs = shader_compile::compile(vertex, true)?;
        let fs = shader_compile::compile(fragment, false)?;
        // Inspect the compiled WGSL capability, including GLSL extension
        // spellings, before deciding that a disabled depth test is color-only.
        let depth_output = fs.contains("frag_depth");
        let uniforms = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("M4 uniform interface"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(bytes as u64),
                },
                count: None,
            }],
        });
        let images = image_layout(device, samplers as usize);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("M4 original shader layout"),
            bind_group_layouts: &[&uniforms, &images],
            push_constant_ranges: &[],
        });
        let id = self.id()?;
        self.programs.insert(
            id,
            Program {
                fields,
                restore: (
                    vertex.into(),
                    fragment.into(),
                    bytes,
                    attributes.to_vec(),
                    samplers,
                    uniform_layout.to_vec(),
                ),
                vertex: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("M4 original vertex"),
                    source: wgpu::ShaderSource::Wgsl(vs.into()),
                }),
                fragment: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("M4 original fragment"),
                    source: wgpu::ShaderSource::Wgsl(fs.into()),
                }),
                uniforms,
                images,
                layout,
                attributes: attrs,
                stride: offset,
                bytes: bytes as u64,
                samplers: samplers as usize,
                depth_output,
            },
        );
        self.counters[0] += 1.;
        Ok(id)
    }
    pub fn geometry(
        &mut self,
        device: &wgpu::Device,
        values: &[f32],
        indices: &[u32],
        stride: u32,
    ) -> Result<u32, String> {
        if self.meshes.len() >= 8192
            || stride == 0
            || stride > 64
            || values.is_empty()
            || values.len() % stride as usize != 0
            || values.len() * 4 > MAX_BYTES
            || indices.len() * 4 > MAX_BYTES
            || values.iter().any(|v| !v.is_finite())
            || indices
                .iter()
                .any(|i| *i as usize >= values.len() / stride as usize)
        {
            return Err(fail("M4 geometry descriptor"));
        }
        let id = self.id()?;
        let usage = wgpu::BufferUsages::COPY_DST;
        self.meshes.insert(
            id,
            Mesh {
                vertex: device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("M4 resident vertices"),
                        contents: bytemuck::cast_slice(values),
                        usage: usage | wgpu::BufferUsages::VERTEX,
                    })
                    .into(),
                index: device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("M4 resident indices"),
                        contents: bytemuck::cast_slice(if indices.is_empty() {
                            &[0]
                        } else {
                            indices
                        })
                        .into(),
                        usage: usage | wgpu::BufferUsages::INDEX,
                    })
                    .into(),
                values: values.to_vec(),
                indices: indices.to_vec(),
                stride: stride as usize,
            },
        );
        self.counters[1] += 1.;
        Ok(id)
    }
    pub fn reserve_rewind_path(&mut self, device: &wgpu::Device) -> Result<u32, String> {
        let capacity = rewind_path::MAX_VERTICES;
        let indices = (0..capacity as u32).collect::<Vec<_>>();
        self.geometry(device, &vec![0.; capacity * 3], &indices, 3)
    }
    pub(crate) fn free_image_slots(&self) -> usize {
        2048usize.saturating_sub(self.images.len())
    }
    pub fn encoded_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &[u32],
        bytes: &[u8],
        flip_y: bool,
        srgb: bool,
        base_rgba: Option<&[u8]>,
    ) -> Result<u32, String> {
        if self.free_image_slots() == 0 {
            return Err(fail("M4 image budget"));
        }
        let (source, overlay) = encoded_upload(layout, bytes, flip_y, base_rgba)?;
        let (image, _) = crate::world_gpu::image(
            device,
            queue,
            &image_layout(device, 1),
            &source,
            overlay.is_some(),
            srgb,
        )
        .map_err(fail)?;
        if let Some(rgba) = overlay {
            queue.write_texture(
                image.texture.as_image_copy(),
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(layout[1] * 4),
                    rows_per_image: Some(layout[2]),
                },
                wgpu::Extent3d {
                    width: layout[1],
                    height: layout[2],
                    depth_or_array_layers: 1,
                },
            );
        }
        let id = self.id()?;
        self.images.insert(
            id,
            Image {
                restore: Arc::new(Mutex::new(ImageRestore::Encoded {
                    layout: layout.to_vec(),
                    bytes: bytes.to_vec(),
                    flip: flip_y,
                    srgb,
                    base_rgba: base_rgba.map(|v| v.to_vec()),
                })),
                alias_sampler: None,
                present_group: OnceLock::new(),
                texture: image.texture,
                view: image.view,
                sampler: image.sampler,
                depth: None,
                world_depth: None,
                target: false,
                size: [layout[1], layout[2]],
            },
        );
        self.counters[2] += 1.;
        Ok(id)
    }
    pub fn image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        flags: &[u32],
        rgba: &[u8],
        target: bool,
    ) -> Result<u32, String> {
        if self.free_image_slots() == 0
            || width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || width as usize * height as usize * 4 > MAX_BYTES
            || !(flags.len() == 4 || flags.len() == 5 && flags[4] == 16 && target)
            || !([1000, 1001, 1002].contains(&flags[0]) && [1000, 1001, 1002].contains(&flags[1]))
            || !(1003..=1008).contains(&flags[2])
            || ![1003, 1006].contains(&flags[3])
            || (!rgba.is_empty() && rgba.len() != width as usize * height as usize * 4)
        {
            return Err(fail("M4 image/target descriptor"));
        }
        let texture = crate::texture(
            device,
            "M4 resident image/target",
            width,
            height,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | if target {
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                } else {
                    wgpu::TextureUsages::empty()
                },
        );
        if !rgba.is_empty() {
            queue.write_texture(
                texture.as_image_copy(),
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        let id = self.id()?;
        self.images.insert(
            id,
            Image {
                restore: Arc::new(Mutex::new(ImageRestore::Raw {
                    size: [width, height],
                    flags: flags.to_vec(),
                    rgba: rgba.to_vec(),
                    target,
                })),
                alias_sampler: None,
                present_group: OnceLock::new(),
                view: texture.create_view(&Default::default()),
                texture,
                sampler: sampler(device, flags),
                // Target permission and depth ownership are independent. A
                // semantic 2D surface/present target never needs a depth image.
                depth: None,
                world_depth: None,
                target,
                size: [width, height],
            },
        );
        self.counters[2] += 1.;
        Ok(id)
    }
    pub fn alias_image(
        &mut self,
        device: &wgpu::Device,
        id: u32,
        filter: u32,
        address: u32,
    ) -> Result<u32, String> {
        if self.free_image_slots() == 0
            || ![1003, 1006].contains(&filter)
            || ![1000, 1001].contains(&address)
        {
            return Err(fail("M4 sampler alias budget"));
        }
        let source = self.images.get(&id).ok_or("Stale M4 sampler source")?;
        let flags = [address, address, filter, filter];
        let image = Image {
            restore: source.restore.clone(),
            alias_sampler: Some(flags),
            present_group: OnceLock::new(),
            texture: source.texture.clone(),
            view: source.view.clone(),
            sampler: sampler(device, &flags),
            depth: None,
            world_depth: None,
            target: false,
            size: source.size,
        };
        let id = self.id()?;
        self.images.insert(id, image);
        Ok(id)
    }
    pub(crate) fn images_released(&self, images: &[u32]) -> bool {
        images.iter().all(|id| !self.images.contains_key(id))
    }

    pub fn remove(&mut self, kind: u32, id: u32) -> Result<(), String> {
        match kind {
            0 => {
                self.programs.remove(&id);
                self.arena.groups.remove(&id);
                self.image_groups.retain(|key, _| key[0] != id);
                self.pipelines.retain(|k, _| k[0] != id);
            }
            1 => {
                self.meshes.remove(&id);
            }
            2 => {
                self.images.remove(&id);
                if let Some(ui) = &mut self.ui {
                    ui.remove(id);
                }
                if let Some(fxaa) = &mut self.fxaa {
                    fxaa.remove(id);
                }
                if let Some(smaa) = &mut self.smaa {
                    smaa.remove(id);
                }
                self.depth_groups.remove(&id);
                if !self.images.values().any(|i| i.target) {
                    self.arena = FrameArena::default();
                }
                self.image_groups.retain(|key, _| !key[1..].contains(&id));
            }
            _ => return Err(fail("M4 resource kind")),
        };
        Ok(())
    }
    fn target(&self, id: u32) -> Result<&Image, String> {
        self.images
            .get(&id)
            .filter(|i| i.target)
            .ok_or_else(|| fail("Stale M4 target"))
    }
}

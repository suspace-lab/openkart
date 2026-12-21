//! SMAA 1x Medium: luma edge detection, orthogonal crossing-edge pattern
//! areas, then a dominant-axis neighborhood resolve. The weight pass evaluates
//! the zero-subsample orthogonal area function directly at integer distances.
//! Each RGBA8 weight channel holds unsigned coverage, with exact zero for no blend.
//! The world and target store sRGB-encoded RGB in RGBA8Unorm. Edges use
//! those encoded values, while the neighborhood resolve filters linear RGB.
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const SMAA_EDGE_WGSL: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn fullscreen_vertex(@builtin(vertex_index) index: u32) -> VertexOutput {
    var points = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VertexOutput;
    out.position = vec4<f32>(points[index], 0.0, 1.0);
    out.uv = vec2<f32>(
        (points[index].x + 1.0) * 0.5,
        (1.0 - points[index].y) * 0.5,
    );
    return out;
}

@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

fn luma(p: vec2<i32>) -> f32 {
    let limit = vec2<i32>(textureDimensions(source_texture)) - vec2<i32>(1);
    let color = textureLoad(source_texture, clamp(p, vec2<i32>(0), limit), 0);
    return dot(color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn edge_fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let p = vec2<i32>(input.position.xy);
    let x = vec2<i32>(1, 0);
    let y = vec2<i32>(0, 1);
    let center = luma(p);
    let west = luma(p - x);
    let north = luma(p - y);
    let delta = abs(vec2<f32>(center - west, center - north));
    let threshold = vec2<f32>(0.1);
    if all(delta < threshold) {
        return vec4<f32>(0.0);
    }
    let opposite = abs(vec2<f32>(center - luma(p + x), center - luma(p + y)));
    let outer = abs(vec2<f32>(west - luma(p - 2 * x), north - luma(p - 2 * y)));
    let contrast = max(max(delta, opposite), outer);
    let local_threshold = 0.5 * max(contrast.x, contrast.y);
    let edges = step(max(threshold, vec2<f32>(local_threshold)), delta);
    return vec4<f32>(edges, 0.0, 0.0);
}
"#;

pub(crate) const SMAA_WEIGHT_WGSL: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn fullscreen_vertex(@builtin(vertex_index) index: u32) -> VertexOutput {
    var points = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VertexOutput;
    out.position = vec4<f32>(points[index], 0.0, 1.0);
    out.uv = vec2<f32>(
        (points[index].x + 1.0) * 0.5,
        (1.0 - points[index].y) * 0.5,
    );
    return out;
}

@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var edges_texture: texture_2d<f32>;
@group(0) @binding(3) var edges_sampler: sampler;

fn edges(p: vec2<i32>) -> vec2<f32> {
    if any(p < vec2<i32>(0)) || any(p >= vec2<i32>(textureDimensions(edges_texture))) {
        return vec2<f32>(0.0);
    }
    return textureLoad(edges_texture, p, 0).rg;
}

fn crossing(p: vec2<i32>, normal: vec2<i32>, run_channel: u32) -> vec2<f32> {
    let channel = 1u - run_channel;
    return vec2<f32>(edges(p - normal)[channel], edges(p)[channel]);
}

// The reference pseudo-gather and search-length lookup recover the last
// connected texel. Here we inspect those edge bits directly, one texel at
// a time. Eight two-texel steps is the Medium preset's search radius.
fn endpoint(
    origin: vec2<i32>, tangent: vec2<i32>, normal: vec2<i32>,
    channel: u32, positive: bool,
) -> i32 {
    var distance = 0;
    let direction = select(-1, 1, positive);
    for (var i = 0; i < 16; i++) {
        let at = origin + tangent * (distance * direction);
        let next = at + tangent * direction;
        let junction = select(at, next, positive);
        if any(crossing(junction, normal, channel) > vec2<f32>(0.0)) ||
            edges(next)[channel] == 0.0 {
            break;
        }
        distance++;
    }
    return distance;
}

// Integrate the signed line over the part of this pixel in the segment.
// When the line crosses the original boundary, each triangle contributes
// coverage to a different side. Otherwise the area is a trapezoid.
fn area(pixel: f32, x0: f32, x1: f32, y0: f32, y1: f32) -> vec2<f32> {
    let lo = max(pixel, x0);
    let hi = min(pixel + 1.0, x1);
    if hi <= lo {
        return vec2<f32>(0.0);
    }
    let a = mix(y0, y1, (lo - x0) / (x1 - x0));
    let b = mix(y0, y1, (hi - x0) / (x1 - x0));
    if a * b >= 0.0 {
        let signed_area = (a + b) * 0.5 * (hi - lo);
        return max(vec2<f32>(-signed_area, signed_area), vec2<f32>(0.0));
    }
    let span = (hi - lo) / (2.0 * abs(a - b));
    let signed_area = vec2<f32>(min(a, b), max(a, b));
    return span * signed_area * signed_area;
}

fn pattern_area(distance: vec2<f32>, first: vec2<f32>, last: vec2<f32>) -> vec2<f32> {
    let length = distance.x + distance.y + 1.0;
    let half = length * 0.5;
    let left = first.x + first.y;
    let right = last.x + last.y;
    // Positive offset enters the far/negative-neighbor texel. Crossing
    // on both sides at one endpoint is a T junction.
    let a = 0.5 * (first.x - first.y);
    let b = 0.5 * (last.x - last.y);
    if left == 1.0 && right == 1.0 && a == b {
        let l = area(distance.x, 0.0, half, a, 0.0);
        let r = area(distance.x, half, length, 0.0, b);
        let smoothing = clamp(length / 32.0, 0.0, 1.0);
        return mix(sqrt(2.0 * l) * 0.5, l, smoothing) +
            mix(sqrt(2.0 * r) * 0.5, r, smoothing);
    }
    if (left == 1.0 && right == 1.0) || (left == 2.0 && right == 1.0) ||
        (left == 1.0 && right == 2.0) {
        return area(distance.x, 0.0, length,
            select(a, -b, left == 2.0), select(b, -a, right == 2.0));
    }
    if left == 1.0 && right == 0.0 && distance.x <= distance.y {
        return area(distance.x, 0.0, half, a, 0.0);
    }
    if left == 0.0 && right == 1.0 && distance.x >= distance.y {
        return area(distance.x, half, length, 0.0, b);
    }
    // A straight edge, an isolated T junction, or two T junctions.
    return vec2<f32>(0.0);
}

fn weights(p: vec2<i32>, tangent: vec2<i32>, normal: vec2<i32>, channel: u32) -> vec2<f32> {
    let lo = endpoint(p, tangent, normal, channel, false);
    let hi = endpoint(p, tangent, normal, channel, true);
    let first = crossing(p - lo * tangent, normal, channel);
    let last = crossing(p + (hi + 1) * tangent, normal, channel);
    return pattern_area(vec2<f32>(f32(lo), f32(hi)), first, last);
}

@fragment
fn weight_fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let p = vec2<i32>(input.position.xy);
    let x = vec2<i32>(1, 0);
    let y = vec2<i32>(0, 1);
    let e = edges(p);
    var horizontal = vec2<f32>(0.0);
    var vertical = vec2<f32>(0.0);
    if e.x > 0.0 {
        horizontal = weights(p, y, x, 0u);
    }
    if e.y > 0.0 {
        vertical = weights(p, x, y, 1u);
    }
    // left, right, top, bottom. Positive-direction coverage belongs to
    // the pixel on the opposite side of the edge; the resolve gathers it.
    return vec4<f32>(horizontal, vertical);
}
"#;

pub(crate) const SMAA_BLEND_WGSL: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn fullscreen_vertex(@builtin(vertex_index) index: u32) -> VertexOutput {
    var points = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VertexOutput;
    out.position = vec4<f32>(points[index], 0.0, 1.0);
    out.uv = vec2<f32>(
        (points[index].x + 1.0) * 0.5,
        (1.0 - points[index].y) * 0.5,
    );
    return out;
}

@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var blend_texture: texture_2d<f32>;
@group(0) @binding(3) var blend_sampler: sampler;

fn coverage(p: vec2<i32>) -> vec4<f32> {
    if any(p >= vec2<i32>(textureDimensions(blend_texture))) {
        return vec4<f32>(0.0);
    }
    return textureLoad(blend_texture, p, 0);
}

fn linear_color(p: vec2<i32>, limit: vec2<i32>) -> vec4<f32> {
    let encoded = textureLoad(source_texture, clamp(p, vec2<i32>(0), limit), 0);
    let linear = select(encoded.rgb / 12.92,
        pow((encoded.rgb + 0.055) / 1.055, vec3<f32>(2.4)),
        encoded.rgb > vec3<f32>(0.04045));
    return vec4<f32>(linear, encoded.a);
}

@fragment
fn blend_fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_texture));
    let p = vec2<i32>(input.uv * size);
    let here = coverage(p);
    let x = vec2<i32>(1, 0);
    let y = vec2<i32>(0, 1);
    let horizontal = vec2<f32>(here.x, coverage(p + x).y);
    let vertical = vec2<f32>(here.z, coverage(p + y).w);
    if all(horizontal == vec2<f32>(0.0)) && all(vertical == vec2<f32>(0.0)) {
        return textureLoad(source_texture, p, 0);
    }
    let use_x = max(horizontal.x, horizontal.y) > max(vertical.x, vertical.y);
    let axis = select(y, x, use_x);
    let w = select(vertical, horizontal, use_x);
    let limit = vec2<i32>(size) - 1;
    let center = linear_color(p, limit);
    let a = mix(center, linear_color(p - axis, limit), w.x);
    let b = mix(center, linear_color(p + axis, limit), w.y);
    let resolved = (a * w.x + b * w.y) / (w.x + w.y);
    let encoded = select(resolved.rgb * 12.92,
        1.055 * pow(resolved.rgb, vec3<f32>(1.0 / 2.4)) - 0.055,
        resolved.rgb > vec3<f32>(0.0031308));
    return vec4<f32>(encoded, resolved.a);
}
"#;

pub type Key = [u32; 3];

struct Capture {
    texture: wgpu::Texture,
    // Same lifetime and dimensions as the bind groups sampling these targets.
    edges_view: wgpu::TextureView,
    blend_view: wgpu::TextureView,
    source_group: wgpu::BindGroup,
    weight_group: wgpu::BindGroup,
    blend_group: wgpu::BindGroup,
}

pub struct Smaa {
    edge_pipeline: wgpu::RenderPipeline,
    weight_pipeline: wgpu::RenderPipeline,
    blend_pipeline: wgpu::RenderPipeline,
    source_layout: wgpu::BindGroupLayout,
    stages_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    captures: BTreeMap<Key, Capture>,
}

fn source_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("SMAA source layout"),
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
    })
}

fn stages_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("SMAA stages layout"),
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
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

fn pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &'static str,
    entry_point: &str,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[layout],
        push_constant_ranges: &[],
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("fullscreen_vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(entry_point),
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
    })
}

impl Smaa {
    pub fn new(device: &wgpu::Device) -> Self {
        let source_layout = source_layout(device);
        let stages_layout = stages_layout(device);
        let edge_pipeline = pipeline(
            device,
            "SMAA edge detection",
            SMAA_EDGE_WGSL,
            "edge_fragment",
            &source_layout,
        );
        let weight_pipeline = pipeline(
            device,
            "SMAA blend weights",
            SMAA_WEIGHT_WGSL,
            "weight_fragment",
            &stages_layout,
        );
        let blend_pipeline = pipeline(
            device,
            "SMAA neighborhood blend",
            SMAA_BLEND_WGSL,
            "blend_fragment",
            &stages_layout,
        );
        Self {
            edge_pipeline,
            weight_pipeline,
            blend_pipeline,
            source_layout,
            stages_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("SMAA linear clamp"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            captures: BTreeMap::new(),
        }
    }

    fn texture(
        device: &wgpu::Device,
        label: &str,
        width: u32,
        height: u32,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage,
            view_formats: &[],
        })
    }

    fn capture_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        label: &str,
        source: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        other: Option<&wgpu::TextureView>,
    ) -> wgpu::BindGroup {
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(source),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ];
        if let Some(view) = other {
            entries.push(wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(view),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            });
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &entries,
        })
    }

    pub fn prepare(&mut self, device: &wgpu::Device, keys: &BTreeSet<Key>) {
        self.captures.retain(|key, _| keys.contains(key));
        for &key in keys {
            if self.captures.contains_key(&key) {
                continue;
            }
            let [_, width, height] = key;
            let texture = Self::texture(
                device,
                "SMAA source capture",
                width,
                height,
                wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            let edges = Self::texture(
                device,
                "SMAA edges target",
                width,
                height,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            let blend = Self::texture(
                device,
                "SMAA blend target",
                width,
                height,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            let source_view = texture.create_view(&Default::default());
            let edges_view = edges.create_view(&Default::default());
            let blend_view = blend.create_view(&Default::default());
            let source_group = Self::capture_group(
                device,
                &self.source_layout,
                "SMAA source capture",
                &source_view,
                &self.sampler,
                None,
            );
            let weight_group = Self::capture_group(
                device,
                &self.stages_layout,
                "SMAA edge weights",
                &source_view,
                &self.sampler,
                Some(&edges_view),
            );
            let blend_group = Self::capture_group(
                device,
                &self.stages_layout,
                "SMAA blend weights",
                &source_view,
                &self.sampler,
                Some(&blend_view),
            );
            self.captures.insert(
                key,
                Capture {
                    texture,
                    edges_view,
                    blend_view,
                    source_group,
                    weight_group,
                    blend_group,
                },
            );
        }
    }

    pub fn remove(&mut self, target: u32) {
        self.captures.retain(|key, _| key[0] != target);
    }

    fn draw_fullscreen(
        encoder: &mut wgpu::CommandEncoder,
        label: &str,
        view: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        group: &wgpu::BindGroup,
        rect: Option<[u32; 4]>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if rect.is_some() {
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
        if let Some([x, y, width, height]) = rect {
            pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0., 1.);
            pass.set_scissor_rect(x, y, width, height);
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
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
        // Pass 1: luma/color edge detection -> edges_tex.
        Self::draw_fullscreen(
            encoder,
            "SMAA edge detection",
            &capture.edges_view,
            &self.edge_pipeline,
            &capture.source_group,
            None,
        );
        // Pass 2: edge-run search -> blend_tex.
        Self::draw_fullscreen(
            encoder,
            "SMAA blend weights",
            &capture.blend_view,
            &self.weight_pipeline,
            &capture.weight_group,
            None,
        );
        // Pass 3: neighborhood blend into the original target panel.
        Self::draw_fullscreen(
            encoder,
            "SMAA neighborhood blend",
            view,
            &self.blend_pipeline,
            &capture.blend_group,
            Some([x, y, width, height]),
        );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::render::port::PostProcess;

    fn validate_wgsl(source: &str) -> Result<(), String> {
        let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .map_err(|e| e.emit_to_string(source))?;
        Ok(())
    }

    #[test]
    fn smaa_three_pass_shaders_compile_and_port_mode_is_distinct_from_fxaa() {
        for source in [SMAA_EDGE_WGSL, SMAA_WEIGHT_WGSL, SMAA_BLEND_WGSL] {
            validate_wgsl(source).expect("valid SMAA WGSL");
        }
        assert_eq!(PostProcess::for_row_kind(10), Some(PostProcess::Fxaa));
        assert_eq!(PostProcess::for_row_kind(23), Some(PostProcess::Smaa));
        assert_eq!(PostProcess::for_row_kind(14), None);
        assert_eq!(PostProcess::for_row_kind(13), None);
        assert_eq!(PostProcess::for_row_kind(0), None);
        assert_ne!(
            PostProcess::for_row_kind(10),
            PostProcess::for_row_kind(14),
            "SMAA must never dispatch through the FXAA row kind"
        );
        assert_eq!(PostProcess::Fxaa.row_kind(), 10);
        assert_eq!(PostProcess::Smaa.row_kind(), 23);
    }

    fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
    }

    #[test]
    fn gpu_smaa_matches_complete_independent_reference_fixtures() {
        let (device, queue) = headless_device().expect("SMAA GPU test needs a wgpu adapter");
        const WIDTH: usize = 48;
        const HEIGHT: usize = 40;
        const SIZE: usize = WIDTH * HEIGHT * 4;
        let data = include_bytes!("../../tests/fixtures/smaa/medium-48x40.rgba");
        let fixtures = [
            ("aligned-x", false),
            ("aligned-y", false),
            ("stair-x", true),
            ("stair-y", true),
            ("corners", true),
            ("search-limit", true),
            ("flat", false),
            ("below-threshold", false),
        ];
        assert_eq!(data.len(), 2 * SIZE * fixtures.len());
        // Feed independent images through the same cached attachment views.
        let mut smaa = Smaa::new(&device);
        for ((name, blends), fixture) in fixtures.into_iter().zip(data.chunks_exact(2 * SIZE)) {
            let (source, expected) = fixture.split_at(SIZE);
            assert_eq!(source != expected, blends, "{name} reference coverage");
            let actual = gpu_apply(
                &mut smaa,
                &device,
                &queue,
                WIDTH as u32,
                HEIGHT as u32,
                source,
            );
            for (byte, (&actual, &expected)) in actual.iter().zip(expected).enumerate() {
                let tolerance = u8::from(source[byte] != expected);
                assert!(
                    actual.abs_diff(expected) <= tolerance,
                    "{name} pixel ({}, {}) channel {}: {actual}, reference {expected}",
                    byte / 4 % WIDTH,
                    byte / 4 / WIDTH,
                    byte % 4,
                );
            }
        }
        assert_eq!(smaa.captures.len(), 1);
        smaa.prepare(&device, &Default::default());
        assert!(smaa.captures.is_empty());
    }

    fn gpu_apply(
        smaa: &mut Smaa,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        source: &[u8],
    ) -> Vec<u8> {
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("SMAA test target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        queue.write_texture(
            target.as_image_copy(),
            source,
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
        let key = [1u32, width, height];
        smaa.prepare(device, &std::collections::BTreeSet::from([key]));
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        smaa.render(&mut encoder, &target, &view, 1, [0, 0, width, height]);
        queue.submit(Some(encoder.finish()));
        let padded = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("SMAA test readback"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let submission = queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::wait_for(submission))
            .expect("poll SMAA readback");
        receiver.recv().unwrap().expect("map SMAA readback");
        let mapped = slice.get_mapped_range();
        let mut actual = vec![0u8; (width * height * 4) as usize];
        for row in 0..height as usize {
            let src = row * padded as usize;
            let dst = row * width as usize * 4;
            actual[dst..dst + width as usize * 4]
                .copy_from_slice(&mapped[src..src + width as usize * 4]);
        }
        actual
    }
}

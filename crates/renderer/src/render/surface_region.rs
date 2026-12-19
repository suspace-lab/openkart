//! Exact native-texel presentation through a native surface.
use wgpu::util::DeviceExt;
pub struct Region {
    pub origin: [u32; 2],
    pub extent: [u32; 2],
    height: u32,
}
impl Region {
    pub fn new(source: [u32; 2], surface: [u32; 2], words: &[u32]) -> Result<Self, &'static str> {
        let [x, y, width, height]: [u32; 4] =
            words.try_into().map_err(|_| "Presentation region shape")?;
        if width == 0
            || height == 0
            || width > surface[0]
            || height > surface[1]
            || x.checked_add(width).is_none_or(|end| end > source[0])
            || y.checked_add(height).is_none_or(|end| end > source[1])
        {
            return Err("Presentation region bounds");
        }
        Ok(Self {
            origin: [x, y],
            extent: [width, height],
            height: source[1],
        })
    }
    fn words(&self) -> [u32; 4] {
        [self.origin[0], self.origin[1], self.height, 0]
    }
}
const SHADER: &str = r#"
@group(0) @binding(0) var image:texture_2d<f32>;
@group(1) @binding(0) var<uniform> region:vec4<u32>;
@vertex fn vertex(@builtin(vertex_index) i:u32)->@builtin(position) vec4<f32>{
 var points=array<vec2<f32>,3>(vec2<f32>(-1.,-1.),vec2<f32>(3.,-1.),vec2<f32>(-1.,3.));return vec4<f32>(points[i],0.,1.);
}
@fragment fn fragment(@builtin(position) p:vec4<f32>)->@location(0) vec4<f32>{
 // Matches the existing present UV orientation, without filtering or rescaling.
 return textureLoad(image,vec2<i32>(i32(region.x)+i32(p.x),i32(region.z)-1-i32(region.y)-i32(p.y)),0);
}
"#;
pub struct Presenter {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}
impl Presenter {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        images: &wgpu::BindGroupLayout,
    ) -> Self {
        let uniforms = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Presentation region"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
                count: None,
            }],
        });
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Presentation region"),
            contents: &[0; 16],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Presentation region"),
            layout: &uniforms,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Presentation region"),
            bind_group_layouts: &[images, &uniforms],
            push_constant_ranges: &[],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Presentation region"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Presentation region"),
            layout: Some(&layout),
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
        });
        Self {
            pipeline,
            buffer,
            group,
        }
    }
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        surface: &wgpu::TextureView,
        image: &wgpu::BindGroup,
        region: &Region,
    ) {
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&region.words()));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Presentation region"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: surface,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, image, &[]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_viewport(
            0.,
            0.,
            region.extent[0] as f32,
            region.extent[1] as f32,
            0.,
            1.,
        );
        pass.set_scissor_rect(0, 0, region.extent[0], region.extent[1]);
        pass.draw(0..3, 0..1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn region_shader_validates() {
        let module = naga::front::wgsl::parse_str(SHADER).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }
    #[test]
    fn native_texel_tiles_keep_orientation_and_bounds() {
        let r = Region::new([1600, 900], [2133, 1200], &[0, 0, 1600, 900]).unwrap();
        assert_eq!(r.words(), [0, 0, 900, 0]);
        let r = Region::new([1600, 900], [800, 600], &[800, 600, 800, 300]).unwrap();
        assert_eq!(r.words(), [800, 600, 900, 0]);
        assert_eq!(r.height - 1 - r.origin[1], 299);
    }
    #[test]
    fn invalid_regions_reject_before_submission() {
        for words in [
            &[0, 0, 0, 1][..],
            &[0, 0, 801, 1],
            &[1500, 0, 101, 1],
            &[0, 899, 1, 2],
            &[u32::MAX, 0, 2, 1],
            &[0, 0, 1],
        ] {
            assert!(Region::new([1600, 900], [800, 600], words).is_err());
        }
    }
}

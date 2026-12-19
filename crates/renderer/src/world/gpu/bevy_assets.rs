//! Custom dynamic/skin geometry and P872 materials on the game's Bevy device.
//!
//! Standard Mesh conversion is used only for immutable allocator sources.
//! Custom dynamic/skin buffers and exact P872 pipelines are owned directly by
//! GpuWorld/PipelineLease. They never enter a second, manually driven Assets or
//! RenderAssets registry. Dynamic publications update the same custom buffers
//! in place, preserving accepted-prefix order.
use super::{asset_leases::Layouts, GpuGeometry, GpuSkin};
#[cfg(test)]
use bevy::image::ImageSampler;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, Mesh, MeshVertexAttribute},
    prelude::Res,
    render::{
        mesh::{allocator::MeshAllocator, RenderMesh},
        render_asset::RenderAssets,
        render_resource::RenderPipeline,
        renderer::{RenderDevice, RenderQueue},
        texture::GpuImage,
    },
};

pub(crate) struct PreparationContext<'w> {
    pub(crate) params: (Res<'w, RenderDevice>, Res<'w, RenderQueue>),
    pub(crate) adapter: Res<'w, bevy::render::renderer::RenderAdapter>,
    pub(crate) draw_function: bevy::render::render_phase::DrawFunctionId,
    pub(crate) meshes: Res<'w, RenderAssets<RenderMesh>>,
    pub(crate) allocator: Res<'w, MeshAllocator>,
    pub(crate) images: Res<'w, RenderAssets<GpuImage>>,
    pub(crate) port: Option<Res<'w, crate::render_port::Port>>,
}
impl<'w> PreparationContext<'w> {
    pub(crate) fn new(
        device: Res<'w, RenderDevice>,
        queue: Res<'w, RenderQueue>,
        adapter: Res<'w, bevy::render::renderer::RenderAdapter>,
        draw_function: bevy::render::render_phase::DrawFunctionId,
        meshes: Res<'w, RenderAssets<RenderMesh>>,
        allocator: Res<'w, MeshAllocator>,
        images: Res<'w, RenderAssets<GpuImage>>,
        port: Option<Res<'w, crate::render_port::Port>>,
    ) -> Self {
        Self {
            params: (device, queue),
            adapter,
            draw_function,
            meshes,
            allocator,
            images,
            port,
        }
    }
}

// Attribute IDs are deliberately ordered by the established P872 shader ABI:
// position, UV, vertex color, normal (48 bytes). Standard Mesh attribute IDs use
// another ordering; changing the shader implicitly would break toon/coating.
const POSITION: MeshVertexAttribute =
    MeshVertexAttribute::new("P872_Position", 0, wgpu::VertexFormat::Float32x3);
const UV: MeshVertexAttribute =
    MeshVertexAttribute::new("P872_Uv", 1, wgpu::VertexFormat::Float32x2);
const COLOR: MeshVertexAttribute =
    MeshVertexAttribute::new("P872_Color", 2, wgpu::VertexFormat::Float32x4);
const NORMAL: MeshVertexAttribute =
    MeshVertexAttribute::new("P872_Normal", 3, wgpu::VertexFormat::Float32x3);

fn validate_geometry(g: &crate::world_scene::Geometry) -> Result<(), &'static str> {
    if g.vertices.len() % 9 != 0
        || g.vertices.len() / 9 > g.vertex_capacity
        || g.indices.len() > g.index_capacity
    {
        return Err("Bevy scene mesh geometry capacity");
    }
    Ok(())
}
pub(super) fn native_mesh(g: &crate::world_scene::Geometry) -> Result<Mesh, &'static str> {
    validate_geometry(g)?;
    let mut positions = Vec::with_capacity(g.vertices.len() / 9);
    let mut uvs = Vec::with_capacity(positions.capacity());
    let mut colors = Vec::with_capacity(positions.capacity());
    let mut normals = Vec::with_capacity(positions.capacity());
    for (index, row) in g.vertices.chunks_exact(9).enumerate() {
        positions.push([row[0], row[1], row[2]]);
        uvs.push([row[3], row[4]]);
        colors.push([row[5], row[6], row[7], row[8]]);
        normals.push(std::array::from_fn::<_, 3, _>(|axis| {
            *g.normals.get(index * 3 + axis).unwrap_or(&0.)
        }));
    }
    let mesh = Mesh::new(
        wgpu::PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(POSITION, positions)
    .with_inserted_attribute(UV, uvs)
    .with_inserted_attribute(COLOR, colors)
    .with_inserted_attribute(NORMAL, normals)
    .with_inserted_indices(Indices::U32(g.indices.to_vec()));
    Ok(mesh)
}

/// Cold custom preparation uses the same packed layout as subsequent native
/// publication writes. No temporary Mesh attribute arrays or asset registry
/// are needed for buffers that remain with the dedicated dynamic/skin owner.
pub(super) fn custom_geometry_data(
    source: &crate::world_scene::Geometry,
) -> Result<Vec<f32>, &'static str> {
    validate_geometry(source)?;
    let mut data = Vec::with_capacity(source.vertices.len() / 9 * 12);
    super::interleave_into(source, &mut data);
    Ok(data)
}

pub(super) fn prepare_geometry(
    source: &crate::world_scene::Geometry,
    layouts: &Layouts,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    generation: u64,
) -> Result<GpuGeometry, &'static str> {
    let data = custom_geometry_data(source)?;
    let vertices = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Custom P872 mesh vertices"),
        size: (source.vertex_capacity.max(1) * 48) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !data.is_empty() {
        queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&data));
    }
    let indices = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Custom P872 mesh indices"),
        size: (source.index_capacity.max(3) * 4) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !source.indices.is_empty() {
        queue.write_buffer(&indices, 0, bytemuck::cast_slice(&source.indices));
    }
    let skin = source.skin.as_ref().map(|data| {
        let rest = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Bevy P872 Mesh skin influences"),
            size: (data.rest.len().max(1) * 4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !data.rest.is_empty() {
            queue.write_buffer(&rest, 0, bytemuck::cast_slice(&data.rest));
        }
        let palette = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Bevy P872 Mesh skin palette"),
            size: 1536,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !data.palette.is_empty() {
            queue.write_buffer(&palette, 0, bytemuck::cast_slice(&data.palette));
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Bevy P872 Mesh skin binding"),
            layout: &layouts.skin,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: palette.as_entire_binding(),
            }],
        });
        GpuSkin {
            rest: rest.into(),
            palette,
            group: group.into(),
        }
    });
    Ok(GpuGeometry {
        generation,
        skin,
        vertices: vertices.into(),
        indices: indices.into(),
    })
}

pub(super) fn prepare_material(
    device: &RenderDevice,
    pipeline_layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    key: [u32; 14],
    color_format: wgpu::TextureFormat,
    drift_linear: bool,
) -> RenderPipeline {
    use super::{blend, depth};

    let component = wgpu::BlendComponent {
        src_factor: blend(key[1]),
        dst_factor: blend(key[2]),
        operation: wgpu::BlendOperation::Add,
    };
    let target = wgpu::ColorTargetState {
        format: color_format,
        blend: if key[0] != 0 {
            Some(wgpu::BlendState {
                color: component,
                alpha: if drift_linear
                    && (component.dst_factor == wgpu::BlendFactor::OneMinusSrcAlpha
                        || (component.src_factor == wgpu::BlendFactor::SrcAlpha
                            && component.dst_factor == wgpu::BlendFactor::One))
                {
                    // Straight-alpha translucency and additive water share source-over coverage.
                    // Opaque HDR pixels stay at alpha 1 through both blend modes.
                    wgpu::BlendComponent::OVER
                } else if (key[11] & 255) == 0 {
                    // The surface alpha represents coverage. Straight-alpha RGB
                    // blending must keep an opaque destination opaque.
                    if component.src_factor == wgpu::BlendFactor::SrcAlpha
                        && component.dst_factor == wgpu::BlendFactor::OneMinusSrcAlpha
                    {
                        wgpu::BlendComponent::OVER
                    } else {
                        component
                    }
                } else {
                    wgpu::BlendComponent {
                        src_factor: blend(key[11] & 15),
                        dst_factor: blend((key[11] >> 4) & 15),
                        operation: wgpu::BlendOperation::Add,
                    }
                },
            })
        } else {
            None
        },
        write_mask: wgpu::ColorWrites::ALL,
    };
    let constants = [
        (
            "MATERIAL_KIND",
            if key[9] == u32::MAX {
                -1.
            } else {
                key[9] as f64
            },
        ),
        (
            "FOG_MODE",
            if key[12] == u32::MAX {
                -1.
            } else {
                key[12] as f64
            },
        ),
        (
            "ALPHA_TEST",
            if key[10] == u32::MAX {
                -1.
            } else {
                key[10] as f64
            },
        ),
    ];
    let vertex_attributes =
        wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32x4,3=>Float32x3];
    // Bevy 0.17 PipelineCache's descriptor does not carry WGSL override values.
    // Use Bevy's RenderDevice with the raw descriptor, and keep lease eviction.
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("P872 map raster state"),
        layout: Some(pipeline_layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(match (key[7], key[8]) {
                (1, 0) => "vertex_gpu",
                (0, 0) => "vertex",
                (1, _) => "vertex_gpu_target",
                _ => "vertex_target",
            }),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            buffers: &if key[7] == 1 {
                vec![
                    wgpu::VertexBufferLayout {
                        array_stride: 48,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &vertex_attributes,
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: 40,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 0,
                                shader_location: 4,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 12,
                                shader_location: 5,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 24,
                                shader_location: 6,
                            },
                        ],
                    },
                ]
            } else {
                vec![wgpu::VertexBufferLayout {
                    array_stride: 48,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &vertex_attributes,
                }]
            },
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fragment"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            targets: &[Some(target)],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: if key[6] != 0 {
                wgpu::FrontFace::Cw
            } else {
                wgpu::FrontFace::Ccw
            },
            cull_mode: match key[5] {
                0 => Some(wgpu::Face::Back),
                1 => Some(wgpu::Face::Front),
                _ => None,
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: if key[13] != 0 {
                wgpu::TextureFormat::Depth16Unorm
            } else {
                wgpu::TextureFormat::Depth32Float
            },
            depth_write_enabled: key[4] != 0,
            depth_compare: depth(key[3]),
            stencil: Default::default(),
            bias: if (key[11] & 256) != 0 {
                wgpu::DepthBiasState {
                    constant: -2,
                    slope_scale: -0.5,
                    clamp: 0.0,
                }
            } else {
                Default::default()
            },
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_mesh_preserves_p872_shader_bytes_and_declared_capacity() {
        let mut geometry = crate::world_scene::Geometry {
            unculled_indices: None,
            skin: None,
            dynamic: true,
            vertex_capacity: 3,
            index_capacity: 6,
            vertices: vec![
                1., 2., 3., 0.25, 0.75, 0.1, 0.2, 0.3, 0.4, -4., 5., 6., 0.5, 0.125, 0.9, 0.8, 0.7,
                0.6,
            ]
            .into(),
            normals: vec![0., 1., 0., 1., 0., -1.].into(),
            indices: vec![1, 0, 1].into(),
        };
        let mesh = native_mesh(&geometry).unwrap();
        let expected: [f32; 24] = [
            1., 2., 3., 0.25, 0.75, 0.1, 0.2, 0.3, 0.4, 0., 1., 0., -4., 5., 6., 0.5, 0.125, 0.9,
            0.8, 0.7, 0.6, 1., 0., -1.,
        ];
        assert_eq!(
            mesh.create_packed_vertex_buffer_data(),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
        // The direct Custom owner must upload the same independent P872 row
        // fixture, without manufacturing a Mesh/Assets transfer first.
        assert_eq!(
            bytemuck::cast_slice::<f32, u8>(&custom_geometry_data(&geometry).unwrap()),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
        assert_eq!(mesh.get_vertex_size(), 48);
        assert_eq!(
            mesh.get_index_buffer_bytes().unwrap(),
            bytemuck::cast_slice::<u32, u8>(&[1u32, 0, 1])
        );
        assert_eq!(mesh.asset_usage, RenderAssetUsages::RENDER_WORLD);
        // Capacity is a native publication contract, never auto-grown by Mesh.
        geometry.vertex_capacity = 1;
        assert_eq!(
            native_mesh(&geometry).err(),
            Some("Bevy scene mesh geometry capacity")
        );
        assert_eq!(
            custom_geometry_data(&geometry).err(),
            Some("Bevy scene mesh geometry capacity")
        );
    }

    #[test]
    fn custom_geometry_preserves_empty_skin_and_float_bits_without_source_conversion() {
        let mut geometry = crate::world_scene::Geometry {
            unculled_indices: None,
            skin: Some(crate::world_scene::SkinGpu {
                rest: vec![7., 11.].into(),
                palette: vec![13., 17.].into(),
            }),
            dynamic: true,
            vertex_capacity: 4,
            index_capacity: 6,
            vertices: vec![-0., 2., 3., 0.25, 0.75, 0.1, 0.2, 0.3, 0.4].into(),
            normals: vec![-0.].into(),
            indices: vec![0, 0, 0].into(),
        };
        let expected: [f32; 12] = [-0., 2., 3., 0.25, 0.75, 0.1, 0.2, 0.3, 0.4, -0., 0., 0.];
        let actual = custom_geometry_data(&geometry).unwrap();
        assert_eq!(
            actual.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            expected.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(&*geometry.skin.as_ref().unwrap().rest, &[7., 11.]);
        assert_eq!(&*geometry.skin.as_ref().unwrap().palette, &[13., 17.]);
        geometry.vertices = Vec::new().into();
        geometry.normals = Vec::new().into();
        geometry.indices = Vec::new().into();
        assert!(custom_geometry_data(&geometry).unwrap().is_empty());
        geometry.vertices = vec![1., 2.].into();
        assert!(custom_geometry_data(&geometry).is_err());
    }

    #[test]
    fn native_image_preserves_explicit_rgba_mips_srgb_and_sampler_contract() {
        let bytes: Vec<u8> = (0..44).collect();
        let texture = crate::world_scene::texture_data(
            &[
                0, 4, 2, 3, 1000, 1002, 1008, 1006, 4, 2, 4, 2, 32, 2, 1, 8, 1, 1, 4,
            ],
            &bytes,
        )
        .unwrap();
        let (source, compressed) =
            super::super::image_source_for_features(wgpu::Features::empty(), &texture, false, true)
                .unwrap();
        assert!(!compressed);
        assert_eq!(source.data.as_ref().unwrap(), &bytes);
        assert_eq!(
            source.texture_descriptor.format,
            wgpu::TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(source.texture_descriptor.mip_level_count, 3);
        assert_eq!(
            source.texture_descriptor.usage,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST
        );
        assert!(!source.copy_on_resize);
        let ImageSampler::Descriptor(sampler) = source.sampler else {
            panic!("native sampler descriptor");
        };
        let sampler = sampler.as_wgpu();
        assert_eq!(sampler.address_mode_u, wgpu::AddressMode::Repeat);
        assert_eq!(sampler.address_mode_v, wgpu::AddressMode::MirrorRepeat);
        assert_eq!(sampler.mag_filter, wgpu::FilterMode::Linear);
        assert_eq!(sampler.min_filter, wgpu::FilterMode::Linear);
        assert_eq!(sampler.mipmap_filter, wgpu::FilterMode::Linear);
        assert_eq!(sampler.lod_max_clamp, 2.);
        assert_eq!(sampler.anisotropy_clamp, 4);

        let rgba = [
            0, 20, 40, 60, 10, 30, 50, 70, 20, 40, 60, 80, 30, 50, 70, 90,
        ];
        let generated = crate::world_scene::texture_data(
            &[0, 2, 2, 1, 1001, 1001, 1006, 1006, 1, 1, 2, 2, 16],
            &rgba,
        )
        .unwrap();
        let (source, _) = super::super::image_source_for_features(
            wgpu::Features::empty(),
            &generated,
            false,
            false,
        )
        .unwrap();
        let mut expected = rgba.to_vec();
        expected.extend_from_slice(&[15, 35, 55, 75]);
        assert_eq!(source.data.unwrap(), expected);
        assert_eq!(source.texture_descriptor.mip_level_count, 2);
        let ImageSampler::Descriptor(sampler) = source.sampler else {
            panic!("native sampler descriptor");
        };
        assert_eq!(sampler.lod_max_clamp, 0.);
    }

    #[test]
    fn native_image_keeps_bc_blocks_or_decodes_exact_rgba_without_new_mips() {
        for (kind, block, linear, srgb) in [
            (
                1,
                8,
                wgpu::TextureFormat::Bc1RgbaUnorm,
                wgpu::TextureFormat::Bc1RgbaUnormSrgb,
            ),
            (
                2,
                16,
                wgpu::TextureFormat::Bc2RgbaUnorm,
                wgpu::TextureFormat::Bc2RgbaUnormSrgb,
            ),
            (
                3,
                16,
                wgpu::TextureFormat::Bc3RgbaUnorm,
                wgpu::TextureFormat::Bc3RgbaUnormSrgb,
            ),
        ] {
            let bytes = vec![0u8; block as usize * 3];
            let texture = crate::world_scene::texture_data(
                &[
                    kind, 4, 4, 3, 1001, 1001, 1008, 1006, 1, 0, 4, 4, block, 2, 2, block, 1, 1,
                    block,
                ],
                &bytes,
            )
            .unwrap();
            for (is_srgb, format) in [(false, linear), (true, srgb)] {
                let (source, compressed) = super::super::image_source_for_features(
                    wgpu::Features::TEXTURE_COMPRESSION_BC,
                    &texture,
                    false,
                    is_srgb,
                )
                .unwrap();
                assert!(compressed);
                assert_eq!(source.texture_descriptor.format, format);
                assert_eq!(source.data.unwrap(), bytes);
            }
            for (features, force) in [
                (wgpu::Features::empty(), false),
                (wgpu::Features::TEXTURE_COMPRESSION_BC, true),
            ] {
                let (source, compressed) =
                    super::super::image_source_for_features(features, &texture, force, false)
                        .unwrap();
                assert!(!compressed);
                assert_eq!(
                    source.texture_descriptor.format,
                    wgpu::TextureFormat::Rgba8Unorm
                );
                assert_eq!(source.texture_descriptor.mip_level_count, 3);
                let pixel = if kind == 1 {
                    [0, 0, 0, 255]
                } else {
                    [0, 0, 0, 0]
                };
                assert_eq!(source.data.unwrap(), pixel.repeat(21));
            }
            let npot = crate::world_scene::texture_data(
                &[kind, 6, 4, 1, 1001, 1001, 1006, 1006, 1, 1, 6, 4, block * 2],
                &vec![0; block as usize * 2],
            )
            .unwrap();
            let (source, compressed) = super::super::image_source_for_features(
                wgpu::Features::TEXTURE_COMPRESSION_BC,
                &npot,
                false,
                false,
            )
            .unwrap();
            assert!(!compressed);
            assert_eq!(
                source.texture_descriptor.format,
                wgpu::TextureFormat::Rgba8Unorm
            );
            assert_eq!(source.texture_descriptor.mip_level_count, 1);
            assert_eq!(source.data.unwrap().len(), 6 * 4 * 4);
        }
    }
}

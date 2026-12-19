use super::*;

pub(super) struct StagedBuffers {
    pub(super) bytes: Buffer,
    pub(super) float_buffer: Buffer,
    pub(super) index_bytes: Buffer,
    pub(super) uploads: Option<wgpu::Buffer>,
    pub(super) uniform_groups: BTreeMap<u32, BindGroup>,
    pub(super) vertex_commits: BTreeMap<u32, [u64; 2]>,
    pub(super) index_commits: BTreeMap<u32, [u64; 2]>,
}

impl Port {
    pub(super) fn stage_buffers(
        &mut self,
        render_device: &RenderDevice,
        queue: &RenderQueue,
        rows: &mut Vec<[u32; STRIDE]>,
        floats: &[f32],
        bytes: &[u8],
        flags: u32,
        lowered: [f64; 2],
        semantic_bytes: usize,
    ) -> Result<StagedBuffers, String> {
        let device = render_device.wgpu_device();
        let mut float_data = floats.to_vec();
        let mut index_data = Vec::new();
        let mut vertex_updates = BTreeMap::<u32, (usize, usize)>::new();
        let mut index_updates = BTreeMap::<u32, (usize, usize)>::new();
        for r in rows.iter_mut() {
            if r[0] == 5 {
                let image = &self.images[&r[1]];
                let mut restore = image.restore.lock().unwrap();
                let pixels = match &mut *restore {
                    ImageRestore::Raw { rgba, target, .. } => {
                        if *target {
                            None
                        } else {
                            Some(rgba)
                        }
                    }
                    ImageRestore::Encoded {
                        layout,
                        bytes,
                        flip,
                        base_rgba,
                        ..
                    } => {
                        if base_rgba.is_none() {
                            let length = layout[12] as usize;
                            let mut rgba = if layout[0] == 0 {
                                bytes[..length].to_vec()
                            } else {
                                crate::world_texture::decode(
                                    &bytes[..length],
                                    layout[1],
                                    layout[2],
                                    layout[0],
                                )
                                .map_err(fail)?
                            };
                            if *flip && layout[0] == 0 {
                                let row = layout[1] as usize * 4;
                                for y in 0..layout[2] as usize / 2 {
                                    for x in 0..row {
                                        rgba.swap(
                                            y * row + x,
                                            (layout[2] as usize - y - 1) * row + x,
                                        );
                                    }
                                }
                            }
                            *base_rgba = Some(rgba);
                        }
                        base_rgba.as_mut()
                    }
                };
                // Keep one bounded base-level image, never an accumulating dirty
                // journal. Aliases share it; other mips retain original contents.
                if let Some(rgba) = pixels {
                    rgba.resize(image.size[0] as usize * image.size[1] as usize * 4, 0);
                    for y in 0..r[5] as usize {
                        let dst =
                            ((r[3] as usize + y) * image.size[0] as usize + r[2] as usize) * 4;
                        let src = r[6] as usize + y * r[7] as usize;
                        rgba[dst..dst + r[4] as usize * 4]
                            .copy_from_slice(&bytes[src..src + r[4] as usize * 4]);
                    }
                }
            }
            if r[0] == 3 || r[0] == 8 {
                let n = r[3] as usize;
                self.meshes.get_mut(&r[1]).unwrap().values[..n]
                    .copy_from_slice(&floats[r[2] as usize..r[2] as usize + n]);
                let update = vertex_updates.entry(r[1]).or_default();
                update.0 = update.0.max(n);
                update.1 = n;
                r[0] = 3;
            }
            if r[0] == 4 || r[0] == 9 {
                let original = r[2] as usize;
                let payload = &bytes[original..original + r[3] as usize * 4];
                let mesh = self.meshes.get_mut(&r[1]).unwrap();
                for (i, b) in payload.chunks_exact(4).enumerate() {
                    mesh.indices[i] = u32::from_le_bytes(b.try_into().unwrap());
                }
                r[2] = index_data.len() as u32;
                index_data.extend_from_slice(payload);
                let n = r[3] as usize;
                let update = index_updates.entry(r[1]).or_default();
                update.0 = update.0.max(n);
                update.1 = n;
                r[0] = 4;
            }
        }
        // A later short snapshot must not discard an earlier longer update.
        // Keep draw snapshots separate from the union committed for next frame
        // and device restoration. All retained mesh state belongs to Rust.
        let mut vertex_commits = BTreeMap::new();
        for (id, (maximum, last)) in vertex_updates {
            if maximum > last {
                let offset = float_data.len();
                float_data.extend_from_slice(&self.meshes[&id].values[..maximum]);
                vertex_commits.insert(id, [(offset * 4) as u64, (maximum * 4) as u64]);
            }
        }
        let mut index_commits = BTreeMap::new();
        for (id, (maximum, last)) in index_updates {
            if maximum > last {
                let offset = index_data.len();
                index_data
                    .extend_from_slice(bytemuck::cast_slice(&self.meshes[&id].indices[..maximum]));
                index_commits.insert(id, [offset as u64, (maximum * 4) as u64]);
            }
        }
        // Clear/viewport values stay CPU-only; only actual vertex snapshots and
        // retained union commits belong in the GPU vertex arena.
        if flags & 1 != 0 {
            float_data = self.partition_vertices(rows, &float_data, &mut vertex_commits)?;
        }
        let float_bytes = if float_data.is_empty() {
            &[0; 4][..]
        } else {
            bytemuck::cast_slice(&float_data)
        };
        let index_slice = if index_data.is_empty() {
            &[0; 4][..]
        } else {
            &index_data
        };
        // CPU descriptors/index payloads never enter the retained UBO arena.
        // Dirty texture uploads are an ordered, frame-scoped copy source; a cold
        // atlas must not pin a multi-megabyte hot-frame uniform arena.
        let partitioned = if flags & 1 != 0 {
            Some(self.partition(rows, bytes)?)
        } else {
            None
        };
        let uniform_bytes = partitioned.as_ref().map_or(bytes, |p| p.0.as_slice());
        let uploads = partitioned.as_ref().filter(|p| !p.1.is_empty()).map(|p| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Ordered dirty texture uploads"),
                contents: &p.1,
                usage: wgpu::BufferUsages::COPY_SRC,
            })
        });
        let upload_length = partitioned.as_ref().map_or(0, |p| p.1.len());
        let ([byte_buffer, float_buffer, index_bytes], allocs, writes) = if flags & 1 != 0 {
            let (buffers, metrics) = self.arena.upload(
                render_device,
                queue,
                uniform_bytes,
                float_bytes,
                index_slice,
            );
            (buffers, metrics[0], metrics[1])
        } else {
            let make = |label, contents, usage| {
                device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(label),
                        contents,
                        usage,
                    })
                    .into()
            };
            (
                [
                    make(
                        "M4 ordered uniform/index snapshots",
                        bytes,
                        wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_SRC,
                    ),
                    make(
                        "M4 ordered vertex snapshots",
                        float_bytes,
                        wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
                    ),
                    make(
                        "M4 index snapshots (GPU backend-safe)",
                        index_slice,
                        wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC,
                    ),
                ],
                0.,
                0.,
            )
        };
        self.submit_metrics = [
            lowered[0],
            lowered[1],
            semantic_bytes as f64,
            (uniform_bytes.len() + upload_length + float_bytes.len() + index_slice.len()) as f64,
            if flags & 1 == 0 {
                3.
            } else {
                f64::from(uploads.is_some())
            },
            allocs,
            writes,
            0.,
        ];
        Ok(StagedBuffers {
            bytes: byte_buffer,
            float_buffer,
            index_bytes,
            uploads,
            uniform_groups: BTreeMap::new(),
            vertex_commits,
            index_commits,
        })
    }

    pub(super) fn prepare_draws(
        &mut self,
        device: &wgpu::Device,
        rows: &[[u32; STRIDE]],
        plan: &RenderPlan,
        flags: u32,
        byte_buffer: &Buffer,
        uniform_groups: &mut BTreeMap<u32, BindGroup>,
        vertex_commits: BTreeMap<u32, [u64; 2]>,
        index_commits: BTreeMap<u32, [u64; 2]>,
    ) -> (
        BTreeMap<u32, [u64; 2]>,
        BTreeMap<u32, [u64; 2]>,
        Vec<Option<Draw>>,
    ) {
        let mut vertices = BTreeMap::new();
        let mut indices = BTreeMap::new();
        let mut prepared = Vec::with_capacity(rows.len());
        for (row, r) in rows.iter().enumerate() {
            if r[0] != 1 {
                if r[0] == 3 {
                    vertices.insert(r[1], [r[2] as u64 * 4, r[3] as u64 * 4]);
                }
                if r[0] == 4 {
                    indices.insert(r[1], [r[2] as u64, r[3] as u64 * 4]);
                }
                prepared.push(None);
                continue;
            }
            let depth_format = image_depth_format(&self.images[&r[1]]);
            let key: Vec<u32> = std::iter::once(r[2])
                .chain(r[6..19].iter().copied())
                .chain(std::iter::once(u32::from(plan.raster_depth(row))))
                .chain(std::iter::once(u32::from(
                    depth_format == wgpu::TextureFormat::Depth16Unorm,
                )))
                .collect();
            let p = &self.programs[&r[2]];
            let pipeline = self
                .pipelines
                .entry(key)
                .or_insert_with(|| {
                    let component = |src, dst, equation| wgpu::BlendComponent {
                        src_factor: crate::world_gpu::blend(src),
                        dst_factor: crate::world_gpu::blend(dst),
                        operation: match equation {
                            1 => wgpu::BlendOperation::Subtract,
                            2 => wgpu::BlendOperation::ReverseSubtract,
                            3 => wgpu::BlendOperation::Min,
                            4 => wgpu::BlendOperation::Max,
                            _ => wgpu::BlendOperation::Add,
                        },
                    };
                    device
                        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                            label: Some("M4 original material raster state"),
                            layout: Some(&p.layout),
                            vertex: wgpu::VertexState {
                                module: &p.vertex,
                                entry_point: Some("main"),
                                compilation_options: Default::default(),
                                buffers: &[wgpu::VertexBufferLayout {
                                    array_stride: p.stride,
                                    step_mode: wgpu::VertexStepMode::Vertex,
                                    attributes: &p.attributes,
                                }],
                            },
                            fragment: Some(wgpu::FragmentState {
                                module: &p.fragment,
                                entry_point: Some("main"),
                                compilation_options: Default::default(),
                                targets: &[Some(wgpu::ColorTargetState {
                                    format: wgpu::TextureFormat::Rgba8Unorm,
                                    blend: if r[6] != 0 {
                                        Some(wgpu::BlendState {
                                            color: component(r[7], r[8], r[17]),
                                            alpha: component(r[9], r[10], r[18]),
                                        })
                                    } else {
                                        None
                                    },
                                    write_mask: if r[16] != 0 {
                                        wgpu::ColorWrites::ALL
                                    } else {
                                        wgpu::ColorWrites::empty()
                                    },
                                })],
                            }),
                            primitive: wgpu::PrimitiveState {
                                front_face: if r[15] == 0 {
                                    wgpu::FrontFace::Cw
                                } else {
                                    wgpu::FrontFace::Ccw
                                },
                                cull_mode: match r[14] {
                                    0 => Some(wgpu::Face::Back),
                                    1 => Some(wgpu::Face::Front),
                                    _ => None,
                                },
                                ..Default::default()
                            },
                            depth_stencil: plan.raster_depth(row).then(|| {
                                wgpu::DepthStencilState {
                                    format: depth_format,
                                    depth_write_enabled: r[11] != 0 && r[13] != 0,
                                    depth_compare: if r[11] != 0 {
                                        crate::world_gpu::depth(r[12])
                                    } else {
                                        wgpu::CompareFunction::Always
                                    },
                                    stencil: Default::default(),
                                    bias: Default::default(),
                                }
                            }),
                            multisample: Default::default(),
                            multiview: None,
                            cache: None,
                        })
                        .into()
                })
                .clone();
            let groups = if flags & 1 != 0 {
                &mut self.arena.groups
            } else {
                &mut *uniform_groups
            };
            if !groups.contains_key(&r[2]) {
                self.submit_metrics[7] += 1.;
            }
            let uniforms = groups
                .entry(r[2])
                .or_insert_with(|| {
                    device
                        .create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("M4 draw uniforms"),
                            layout: &p.uniforms,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: byte_buffer,
                                    offset: 0,
                                    size: NonZeroU64::new(p.bytes),
                                }),
                            }],
                        })
                        .into()
                })
                .clone();
            let mut entries = vec![];
            for (i, read) in plan.samples(row).iter().enumerate() {
                let image = &self.images[&read.image];
                entries.push(wgpu::BindGroupEntry {
                    binding: i as u32 * 2,
                    resource: wgpu::BindingResource::TextureView(&image.view),
                });
                entries.push(wgpu::BindGroupEntry {
                    binding: i as u32 * 2 + 1,
                    resource: wgpu::BindingResource::Sampler(&image.sampler),
                });
            }
            let image_key: Vec<_> = std::iter::once(r[2])
                .chain(plan.samples(row).iter().map(|read| read.image))
                .collect();
            let images = self
                .image_groups
                .entry(image_key)
                .or_insert_with(|| {
                    device
                        .create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("M4 draw texture bindings"),
                            layout: &p.images,
                            entries: &entries,
                        })
                        .into()
                })
                .clone();
            prepared.push(Some(Draw {
                pipeline,
                uniforms,
                images,
                vertex: vertices.get(&r[3]).copied(),
                index: indices.get(&r[3]).copied(),
            }));
        }
        vertices.extend(vertex_commits);
        indices.extend(index_commits);
        (vertices, indices, prepared)
    }

    pub(super) fn prepare_panel_viewports(
        &self,
        device: &wgpu::Device,
        rows: &[[u32; STRIDE]],
        floats: &[f32],
    ) -> Result<(BTreeMap<usize, BindGroup>, u64), String> {
        let mut panel_viewports = BTreeMap::new();
        let scopes: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r[0] == 11 && r[8] == 2)
            .collect();
        if !scopes.is_empty() {
            let stride = device.limits().min_uniform_buffer_offset_alignment.max(16) as usize;
            let length = stride
                .checked_mul(scopes.len())
                .filter(|size| *size <= MAX_BYTES)
                .ok_or("Panel viewport buffer budget")?;
            let mut data = vec![0u8; length];
            for (slot, (_, r)) in scopes.iter().enumerate() {
                let value = crate::panel_viewport::transform(
                    [r[3], r[4], r[5], r[6]],
                    &floats[r[7] as usize..r[7] as usize + 6],
                )
                .map_err(fail)?;
                data[slot * stride..slot * stride + 16]
                    .copy_from_slice(bytemuck::cast_slice(&value));
            }
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Frame panel viewports"),
                contents: &data,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            for (slot, (index, _)) in scopes.iter().enumerate() {
                panel_viewports.insert(
                    *index,
                    crate::world_gpu::viewport_group(
                        device,
                        &self.viewport_layout,
                        &buffer,
                        (slot * stride) as u64,
                    ),
                );
            }
        }
        Ok((panel_viewports, scopes.len() as u64))
    }
}

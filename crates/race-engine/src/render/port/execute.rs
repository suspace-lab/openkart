use super::*;

impl Port {
    pub fn render<'w>(
        &'w self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        surface: &wgpu::TextureView,
        world: &'w bevy::prelude::World,
        prepared: &[crate::world_scene::PreparedView],
    ) -> Result<crate::native_scene_graph::EncodedPasses, bevy::render::render_graph::NodeRunError>
    {
        let scene = |id| {
            let view = crate::world_scene::rendered_view(prepared, id)
                .expect("Scene commands passed frame preparation");
            world
                .get::<crate::world_gpu::GpuWorld>(view.render)
                .expect("Prepared scene remains owned during encoding")
        };
        let mut executed = crate::native_scene_graph::EncodedPasses::default();
        let capture_content = world
            .resource::<crate::native_scene_graph::Evidence>()
            .captures_content();
        let f = self.frame.as_ref().unwrap();
        executed.offscreen = u64::from(f.offscreen);
        let mut drift_shadow_views = BTreeSet::new();
        let mut i = 0;
        while i < f.commands.len() {
            // Seal only marks validated, consecutive full clears overwritten by
            // the immediately following World on the same image and texture.
            // Keep every command/receipt/lifetime; no GPU pass is opened here.
            if f.plan.clear_elided(i) {
                i += 1;
                continue;
            }
            // HDR portraits may run additional passes before drawing.
            let clear_hud = cfg!(not(target_arch = "wasm32"))
                && f.plan.clears_hud_depth(i)
                && scene(f.commands[i + 1][2]).drift_ext.is_none();
            if clear_hud {
                i += 1;
            }
            let r = f.commands[i];
            let attachment = f.plan.step(i);
            if r[0] == 12 {
                let end = ui_end(&f.commands, i);
                executed.hud += 1;
                if capture_content {
                    let mut hash = executed
                        .hud_fingerprint
                        .unwrap_or(crate::native_scene_graph::HASH_SEED);
                    for (_, draw) in f.ui.range(i..end) {
                        if let Some(content) = draw.content_fingerprint {
                            hash = crate::native_scene_graph::fingerprint(
                                hash,
                                &content.to_le_bytes(),
                            );
                        }
                    }
                    executed.hud_fingerprint = Some(hash);
                }
                let image = &self.images[&attachment.target.unwrap()];
                self.ui.as_ref().unwrap().render(
                    world.resource::<bevy::render::renderer::RenderDevice>(),
                    encoder,
                    &image.view,
                    (r[8] != 0).then(|| image.depth.as_ref().unwrap()),
                    f.ui.range(i..end).map(|(_, draw)| draw),
                );
                i = end;
                continue;
            }
            let scene_draw = scene_phase(&r).map(|phase| (scene(r[2]), phase));
            if let Some((target_scene, phase)) = scene_draw {
                if let Some(drift) = target_scene.drift_ext.as_ref().filter(|_| phase != 2) {
                    // Direct worlds and scoped views both sample the map. Encode its clear
                    // and casters before the first such read of this prepared view.
                    if drift_shadow_views.insert(r[2])
                        && drift.render_shadow_pass(world, encoder, target_scene)
                    {
                        executed.special += 1;
                    }
                }
            }
            if r[0] == 11 {
                let image = &self.images[&attachment.target.unwrap()];
                let (target_scene, phase) = scene_draw.unwrap();
                let drift = target_scene.drift_ext.as_deref();
                let hdr_target = drift.map(|ext| ext.hdr_target(device, image.size));
                let depth = if r[8] == 2 {
                    r[7] as usize + 4
                } else {
                    r[7] as usize
                };
                let depth_range = if r[8] != 0 {
                    [f.values[depth], f.values[depth + 1]]
                } else {
                    [0., 1.]
                };
                let clip = [r[3], r[4], r[5], r[6]];
                if drift.is_some_and(|ext| ext.has_contact_occlusion())
                    && depth_range[1] > depth_range[0]
                {
                    let projection_viewport = if r[8] == 2 {
                        f.values[r[7] as usize..r[7] as usize + 4]
                            .try_into()
                            .unwrap()
                    } else {
                        clip.map(|v| v as f32)
                    };
                    draw_drift_contact_scene(
                        device,
                        encoder,
                        world,
                        target_scene,
                        phase,
                        f.panel_viewports.get(&i),
                        hdr_target.as_ref().unwrap(),
                        image.depth.as_ref().unwrap(),
                        wgpu::LoadOp::Load,
                        clip,
                        projection_viewport,
                        depth_range,
                    )?;
                    executed.special += 1;
                } else {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("Rust HUD portrait"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: hdr_target.as_ref().unwrap_or(&image.view),
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: if hdr_target.is_some() {
                                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                                } else {
                                    wgpu::LoadOp::Load
                                },
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: image.depth.as_ref().unwrap(),
                            depth_ops: Some(wgpu::Operations {
                                load: if clear_hud {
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
                    pass.set_viewport(
                        r[3] as f32,
                        r[4] as f32,
                        r[5] as f32,
                        r[6] as f32,
                        depth_range[0],
                        depth_range[1],
                    );
                    pass.set_scissor_rect(r[3], r[4], r[5], r[6]);
                    let mut pass = bevy::render::render_phase::TrackedRenderPass::new(
                        world.resource::<bevy::render::renderer::RenderDevice>(),
                        pass,
                    );
                    target_scene.render_phase_in_world(
                        world,
                        &mut pass,
                        phase,
                        f.panel_viewports.get(&i),
                    )?;
                    drop(pass);
                }
                if let Some(drift) = drift {
                    drift.resolve_hdr(encoder, &image.view, false, true, Some(clip));
                    executed.special += 1;
                    let range = target_scene.drift_display_range(phase);
                    if !range.is_empty() {
                        draw_drift_range(
                            encoder,
                            world,
                            target_scene,
                            phase,
                            f.panel_viewports.get(&i),
                            &image.view,
                            image.depth.as_ref().unwrap(),
                            clip,
                            depth_range,
                            range,
                            wgpu::LoadOp::Load,
                            wgpu::LoadOp::Load,
                        )?;
                        executed.special += 1;
                    }
                }
                executed.hud += 1;
                if let Some(content) = target_scene.hud_content_fingerprint(capture_content) {
                    executed.hud_fingerprint = Some(crate::native_scene_graph::fingerprint(
                        executed
                            .hud_fingerprint
                            .unwrap_or(crate::native_scene_graph::HASH_SEED),
                        &content.to_le_bytes(),
                    ));
                }
                executed.views.insert(r[2]);
                i += 1;
                continue;
            }
            if let Some(mode) = PostProcess::for_row_kind(r[0]) {
                executed.special += 1;
                let target = &self.images[&attachment.target.unwrap()];
                match mode {
                    PostProcess::Fxaa => self.fxaa.as_ref().unwrap().render(
                        encoder,
                        &target.texture,
                        &target.view,
                        r[1],
                        [r[2], r[3], r[4], r[5]],
                    ),
                    PostProcess::Smaa => self.smaa.as_ref().unwrap().render(
                        encoder,
                        &target.texture,
                        &target.view,
                        r[1],
                        [r[2], r[3], r[4], r[5]],
                    ),
                }
                i += 1;
                continue;
            }
            if r[0] == 3 || r[0] == 4 {
                i += 1;
                continue;
            }
            if r[0] == 7 {
                executed.special += 1;
                let target = &self.images[&attachment.target.unwrap()];
                let group = &self.depth_groups[&attachment.source.unwrap()];
                self.copy_depth(encoder, target, group, r[3] == 0);
                i += 1;
                continue;
            }
            if r[0] == 13 {
                let image = &self.images[&attachment.target.unwrap()];
                if let Some(blur) = &scene(r[2]).blur {
                    blur.render(device, encoder, &image.view, image.size);
                    executed.special += 1;
                    executed.views.insert(r[2]);
                }
                i += 1;
                continue;
            }
            if matches!(r[0], 6 | WORLD_WITH_DEPTH_RESOLVE) {
                let image = &self.images[&attachment.target.unwrap()];
                let (target_scene, phase_idx) = scene_draw.unwrap();
                let drift = target_scene.drift_ext.as_deref();
                let hdr_target = drift.map(|ext| ext.hdr_target(device, image.size));
                let clear_color = attachment.color == AttachmentLoad::Clear;
                let depth = if r[0] == WORLD_WITH_DEPTH_RESOLVE {
                    Some(image.world_depth.as_ref().unwrap())
                } else {
                    None
                };
                let depth_view =
                    depth.map_or_else(|| image.depth.as_ref().unwrap(), |depth| &depth.view);
                let depth_load = if attachment.depth == AttachmentLoad::Clear {
                    wgpu::LoadOp::Clear(1.)
                } else {
                    wgpu::LoadOp::Load
                };
                let [width, height] = image.size;
                let clip = [0, 0, width, height];
                if phase_idx != 2 && drift.is_some_and(|ext| ext.has_contact_occlusion()) {
                    draw_drift_contact_scene(
                        device,
                        encoder,
                        world,
                        target_scene,
                        phase_idx,
                        None,
                        hdr_target.as_ref().unwrap(),
                        depth_view,
                        depth_load,
                        clip,
                        clip.map(|v| v as f32),
                        [0., 1.],
                    )?;
                    executed.special += 1;
                } else {
                    let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("M4 resident M2/M3 world"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: hdr_target.as_ref().unwrap_or(&image.view),
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: if clear_color || hdr_target.is_some() {
                                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                                } else {
                                    wgpu::LoadOp::Load
                                },
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: depth_load,
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                    });
                    let mut pass = bevy::render::render_phase::TrackedRenderPass::new(
                        world.resource::<bevy::render::renderer::RenderDevice>(),
                        pass,
                    );
                    target_scene.render_phase_in_world(world, &mut pass, phase_idx, None)?;
                    drop(pass);
                }
                if let Some(drift) = drift {
                    drift.resolve_hdr(encoder, &image.view, phase_idx != 2, !clear_color, None);
                    executed.special += 1;
                    let range = target_scene.drift_display_range(phase_idx);
                    if !range.is_empty() {
                        draw_drift_range(
                            encoder,
                            world,
                            target_scene,
                            phase_idx,
                            None,
                            &image.view,
                            depth_view,
                            clip,
                            [0., 1.],
                            range,
                            wgpu::LoadOp::Load,
                            wgpu::LoadOp::Load,
                        )?;
                        executed.special += 1;
                    }
                }
                if let Some(depth) =
                    depth.filter(|_| cfg!(target_arch = "wasm32") || !f.plan.depth_overwritten(i))
                {
                    // The direct world shader already oriented both attachments.
                    self.copy_depth(encoder, image, &depth.resolve_group, false);
                    executed.special += 1;
                }
                executed.world += 1;
                executed.views.insert(r[2]);
                i += 1;
                continue;
            }
            if r[0] == 5 {
                let image = &self.images[&attachment.target.unwrap()];
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: f.uploads.as_ref().unwrap_or(&f.bytes),
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: r[6] as u64,
                            bytes_per_row: Some(r[7]),
                            rows_per_image: Some(r[5]),
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &image.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: r[2],
                            y: r[3],
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: r[4],
                        height: r[5],
                        depth_or_array_layers: 1,
                    },
                );
                i += 1;
                continue;
            }
            if r[0] == 2 {
                let a = &self.images[&attachment.source.unwrap()];
                let b = &self.images[&attachment.target.unwrap()];
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &a.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: r[3],
                            y: r[4],
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &b.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: r[7],
                            y: r[8],
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: r[5],
                        height: r[6],
                        depth_or_array_layers: 1,
                    },
                );
                i += 1;
                continue;
            }
            let target_id = attachment.target.unwrap();
            let image = &self.images[&target_id];
            let clear = r[0] == 0;
            // Full-target clear is fast. Scoped clears are submitted as ordinary
            // solid/depth draws by the host, preserving its original clip.
            let color = if attachment.color == AttachmentLoad::Clear {
                let c = &f.values[r[3] as usize..r[3] as usize + 4];
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: c[0] as f64,
                    g: c[1] as f64,
                    b: c[2] as f64,
                    a: c[3] as f64,
                })
            } else {
                wgpu::LoadOp::Load
            };
            let depth = if attachment.depth == AttachmentLoad::Clear {
                wgpu::LoadOp::Clear(1.)
            } else {
                wgpu::LoadOp::Load
            };
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("M4 ordered view/pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &image.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: color,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: f.plan.raster_depth(i).then(|| {
                    wgpu::RenderPassDepthStencilAttachment {
                        view: image.depth.as_ref().unwrap(),
                        depth_ops: Some(wgpu::Operations {
                            load: depth,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if clear {
                i += 1;
            }
            let mut pass = TrackedRenderPass::new(world.resource::<RenderDevice>(), pass);
            let mut last_index = None;
            let mut last_viewport = None;
            let mut last_scissor = None;
            while i < f.commands.len() {
                let r = &f.commands[i];
                if r[0] == 3 || r[0] == 4 {
                    i += 1;
                    continue;
                }
                if r[0] != 1 || r[1] != target_id {
                    break;
                }
                if r[5] != 0 && r[23] != 0 && r[24] != 0 {
                    let draw = f.prepared[i].as_ref().unwrap();
                    let m = &self.meshes[&r[3]];
                    let v = &f.values[r[20] as usize..r[20] as usize + 6];
                    let (index, index_offset, index_size) = draw
                        .index
                        .map_or((&m.index, 0, m.index.size()), |[offset, size]| {
                            (&f.index_bytes, offset, size)
                        });
                    // Bevy 0.17 tracks the index buffer ID and offset, but not the
                    // slice length. Invalidate only when those two keys collide.
                    if last_index.is_some_and(|(id, offset, size)| {
                        id == index.id() && offset == index_offset && size != index_size
                    }) {
                        pass.wgpu_pass();
                    }
                    pass.set_render_pipeline(&draw.pipeline);
                    let viewport: [u32; 6] = std::array::from_fn(|j| v[j].to_bits());
                    if last_viewport != Some(viewport) {
                        pass.set_viewport(v[0], v[1], v[2], v[3], v[4], v[5]);
                        last_viewport = Some(viewport);
                    }
                    let scissor = [r[21], r[22], r[23], r[24]];
                    if last_scissor != Some(scissor) {
                        pass.set_scissor_rect(r[21], r[22], r[23], r[24]);
                        last_scissor = Some(scissor);
                    }
                    pass.set_bind_group(0, &draw.uniforms, &[r[19]]);
                    pass.set_bind_group(1, &draw.images, &[]);
                    let (vertex, offset, size) = draw
                        .vertex
                        .map_or((&m.vertex, 0, m.vertex.size()), |[offset, size]| {
                            (&f.floats, offset, size)
                        });
                    pass.set_vertex_buffer(0, vertex.slice(offset..offset + size));
                    pass.set_index_buffer(
                        index.slice(index_offset..index_offset + index_size),
                        index_offset,
                        wgpu::IndexFormat::Uint32,
                    );
                    last_index = Some((index.id(), index_offset, index_size));
                    pass.draw_indexed(r[4]..r[4] + r[5], 0, 0..1);
                }
                i += 1;
            }
        }
        for (id, [offset, size]) in &f.vertices {
            if *size != 0 {
                encoder.copy_buffer_to_buffer(
                    &f.floats,
                    *offset,
                    &self.meshes[id].vertex,
                    0,
                    *size,
                );
            }
        }
        for (id, [offset, size]) in &f.indices {
            if *size != 0 {
                encoder.copy_buffer_to_buffer(
                    &f.index_bytes,
                    *offset,
                    &self.meshes[id].index,
                    0,
                    *size,
                );
            }
        }
        if !f.offscreen {
            self.present_image(device, encoder, surface, f.plan.present())
                .expect("Validated native composition image");
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            if let Some(target) = world.resource::<crate::DrawState>().preview.as_ref() {
                // Same graph, format, source and orientation as the window. The
                // receiver only gets the dedicated, fully overwritten attachment.
                if !world.resource::<crate::DrawState>().direct {
                    let view = target.texture.create_view(&Default::default());
                    self.present_image(device, encoder, &view, f.plan.present())
                        .expect("Validated preview composition image");
                    executed.special += 1;
                }
                target.finish(encoder);
            }
            executed.special += 1;
        }
        Ok(executed)
    }
    fn copy_depth(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &Image,
        source: &wgpu::BindGroup,
        flip_y: bool,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Resident depth composition"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: target.depth.as_ref().unwrap(),
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        let format = usize::from(image_depth_format(target) == wgpu::TextureFormat::Depth16Unorm);
        pass.set_pipeline(&self.depth_pipelines[format + if flip_y { 0 } else { 2 }]);
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..3, 0..1);
    }
}
fn draw_drift_contact_scene<'w>(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    world: &'w bevy::prelude::World,
    scene: &'w crate::world_gpu::GpuWorld,
    phase: u32,
    viewport_group: Option<&'w bevy::render::render_resource::BindGroup>,
    hdr: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    depth_load: wgpu::LoadOp<f32>,
    clip: [u32; 4],
    projection_viewport: [f32; 4],
    depth_range: [f32; 2],
) -> Result<(), bevy::render::render_phase::DrawError> {
    let render = |encoder: &mut wgpu::CommandEncoder, range, color_load, depth_load| {
        draw_drift_range(
            encoder,
            world,
            scene,
            phase,
            viewport_group,
            hdr,
            depth,
            clip,
            depth_range,
            range,
            color_load,
            depth_load,
        )
    };
    let (opaque_end, end) = scene.drift_opaque_range_end(phase);
    render(
        encoder,
        0..opaque_end,
        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
        depth_load,
    )?;
    if opaque_end != 0 {
        scene.drift_ext.as_ref().unwrap().apply_contact_occlusion(
            device,
            encoder,
            hdr,
            depth,
            projection_viewport,
            clip,
            depth_range,
        );
    }
    if opaque_end < end {
        render(
            encoder,
            opaque_end..end,
            wgpu::LoadOp::Load,
            wgpu::LoadOp::Load,
        )?;
    }
    Ok(())
}

fn draw_drift_range<'w>(
    encoder: &mut wgpu::CommandEncoder,
    world: &'w bevy::prelude::World,
    scene: &'w crate::world_gpu::GpuWorld,
    phase: u32,
    viewport_group: Option<&'w bevy::render::render_resource::BindGroup>,
    color: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    clip: [u32; 4],
    depth_range: [f32; 2],
    range: std::ops::Range<usize>,
    color_load: wgpu::LoadOp<wgpu::Color>,
    depth_load: wgpu::LoadOp<f32>,
) -> Result<(), bevy::render::render_phase::DrawError> {
    let [x, y, width, height] = clip;
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Drift ordered world draws"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: color_load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: depth_load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    });
    pass.set_viewport(
        x as f32,
        y as f32,
        width as f32,
        height as f32,
        depth_range[0],
        depth_range[1],
    );
    pass.set_scissor_rect(x, y, width, height);
    let mut pass = TrackedRenderPass::new(world.resource::<RenderDevice>(), pass);
    scene.render_drift_range(world, &mut pass, phase, viewport_group, range)
}

// Optimization note (port-render-bundles): pass-local state dedup and owner-scoped
// present groups retain draw/copy/pass order. Native render bundles or graph
// batching may reduce encoding further (NOT_MEASURED), but mutable vertex/index
// snapshots, target alias/read order, preserve/scissor, resize and device recovery
// need independent CPU/GPU and image A/B before introducing retained commands.
// ABI16 implements capacity arenas, dirty writes and uniform binding caches.
// Ordered per-draw vertex/index snapshots and final union commits stay intact;
// GPU backend index staging excludes UNIFORM/VERTEX usages. Dirty image uploads use
// frame-scoped copy buffers so cold atlases cannot pin the hot uniform arena.
// Remaining ring/scratch candidates are indexed beside frame_submit.rs.

pub(super) fn depth_copy_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Resident depth layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                count: None,
            },
        ],
    })
}
pub(super) fn depth_copy_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Resident depth source"),
        layout,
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
}
pub(super) fn depth_copy_pipeline(
    device: &wgpu::Device,
    images: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    flip_y: bool,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Resident depth pipeline layout"),
        bind_group_layouts: &[images],
        push_constant_ranges: &[],
    });
    let shader=device.create_shader_module(wgpu::ShaderModuleDescriptor{label:Some("Resident depth orientation"),source:wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(0) var source:texture_2d<f32>;
@group(0) @binding(1) var nearest:sampler;
override flip_y:bool=true;
@vertex fn vertex(@builtin(vertex_index) i:u32)->@builtin(position) vec4<f32>{var p=array<vec2<f32>,3>(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.));return vec4(p[i],0.,1.);}
@fragment fn fragment(@builtin(position) point:vec4<f32>)->@builtin(frag_depth) f32{let size=textureDimensions(source);let y=point.y/f32(size.y);return textureSampleLevel(source,nearest,vec2<f32>(point.x/f32(size.x),select(y,1.-y,flip_y)),0.).r;}
"#.into())});
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Resident depth copy"),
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
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("flip_y", if flip_y { 1. } else { 0. })],
                ..Default::default()
            },
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Always,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}
// Optimization note (m5-depth-orientation): unadmitted map/preview and GL races retain
// the copy orientation; admitted GPU backend races use direct color/depth modes.
// Extending direct rendering to other consumers has gain NOT_MEASURED; prove
// winding, depthRange, effects, AA, multi-view and independent GL/GPU A/B first.

// Optimization note (render-prefix-packing): retained mesh state, ordered snapshots and
// union commits live in Rust; legacy consumers still derive active ranges and
// interleave used attributes in TS. Registered native HUD/quad producers could
// retire that packing (NOT_MEASURED); preserve grow/shrink, shared groups,
// normalized attributes, callback mutations and GL/GPU restore/frame A/B first.

use super::*;

mod raster;
mod scene;
mod transfer;

// The private D16 world attachment is cleared on every validated use.
// A drift pass can still sample depth after the main world draw.
fn world_depth_ops(
    load: AttachmentLoad,
    private_d16: bool,
    resolve: bool,
    drift: bool,
) -> wgpu::Operations<f32> {
    let clear = load == AttachmentLoad::Clear;
    wgpu::Operations {
        load: if clear {
            wgpu::LoadOp::Clear(1.)
        } else {
            wgpu::LoadOp::Load
        },
        store: if clear && private_d16 && !resolve && !drift {
            wgpu::StoreOp::Discard
        } else {
            wgpu::StoreOp::Store
        },
    }
}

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
            let clear_quads = cfg!(not(target_arch = "wasm32")) && f.plan.clears_quad_depth(i);
            if clear_hud || clear_quads {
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
                    clear_quads,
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
                scene::portrait(
                    device,
                    encoder,
                    world,
                    target_scene,
                    phase,
                    image,
                    hdr_target.as_ref(),
                    f,
                    i,
                    clear_hud,
                    &mut executed,
                )?;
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
                self.encode_post_process(encoder, mode, target, &r);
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
                let resolve =
                    depth.filter(|_| cfg!(target_arch = "wasm32") || !f.plan.depth_overwritten(i));
                scene::world(
                    device,
                    encoder,
                    world,
                    target_scene,
                    phase_idx,
                    image,
                    hdr_target.as_ref(),
                    depth_view,
                    clear_color,
                    world_depth_ops(
                        attachment.depth,
                        depth.is_some(),
                        resolve.is_some(),
                        drift.is_some(),
                    ),
                    &mut executed,
                )?;
                if let Some(depth) = resolve {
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
                transfer::upload(encoder, f, image, &r);
                i += 1;
                continue;
            }
            if r[0] == 2 {
                let a = &self.images[&attachment.source.unwrap()];
                let b = &self.images[&attachment.target.unwrap()];
                transfer::copy(encoder, a, b, &r);
                i += 1;
                continue;
            }
            let target_id = attachment.target.unwrap();
            let image = &self.images[&target_id];
            i = self.encode_raster_batch(encoder, world, f, i, attachment, target_id, image);
        }
        self.commit_mesh_updates(encoder, f);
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

    fn encode_post_process(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        mode: PostProcess,
        target: &Image,
        r: &[u32; STRIDE],
    ) {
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

#[test]
fn only_unused_private_world_depth_can_be_discarded() {
    use wgpu::StoreOp::{Discard, Store};
    use AttachmentLoad::{Clear, Preserve};
    assert_eq!(world_depth_ops(Clear, true, false, false).store, Discard);
    for (load, private, resolve, drift) in [
        (Preserve, true, false, false),
        (Clear, false, false, false),
        (Clear, true, true, false),
        (Clear, true, false, true),
    ] {
        assert_eq!(world_depth_ops(load, private, resolve, drift).store, Store);
    }
}

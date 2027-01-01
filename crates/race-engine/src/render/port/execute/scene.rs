use super::*;
use crate::native_scene_graph::EncodedPasses;
use crate::world_gpu::GpuWorld;
use bevy::prelude::World;
use bevy::render::render_phase::DrawError;

pub(super) fn portrait(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    world: &World,
    target_scene: &GpuWorld,
    phase: u32,
    image: &Image,
    hdr_target: Option<&wgpu::TextureView>,
    f: &Frame,
    i: usize,
    clear_hud: bool,
    executed: &mut EncodedPasses,
) -> Result<(), DrawError> {
    let r = &f.commands[i];
    let drift = target_scene.drift_ext.as_deref();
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
    if drift.is_some_and(|ext| ext.has_contact_occlusion()) && depth_range[1] > depth_range[0] {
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
            hdr_target.unwrap(),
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
                view: hdr_target.unwrap_or(&image.view),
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
        target_scene.render_phase_in_world(world, &mut pass, phase, f.panel_viewports.get(&i))?;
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
    Ok(())
}

pub(super) fn world(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    world: &World,
    target_scene: &GpuWorld,
    phase_idx: u32,
    image: &Image,
    hdr_target: Option<&wgpu::TextureView>,
    depth_view: &wgpu::TextureView,
    clear_color: bool,
    depth_ops: wgpu::Operations<f32>,
    executed: &mut EncodedPasses,
) -> Result<(), DrawError> {
    let drift = target_scene.drift_ext.as_deref();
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
            hdr_target.unwrap(),
            depth_view,
            depth_ops.load,
            clip,
            clip.map(|v| v as f32),
            [0., 1.],
        )?;
        executed.special += 1;
    } else {
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("M4 resident M2/M3 world"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: hdr_target.unwrap_or(&image.view),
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
                depth_ops: Some(depth_ops),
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
    Ok(())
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

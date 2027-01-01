use crate::*;
use bevy::ecs::system::RunSystemOnce;
use bevy::render::RenderApp;
use std::sync::atomic::Ordering;

impl BevyRenderer {
    /// Consume the acquisition time of the last accepted window frame.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn take_presented_acquisition(&mut self) -> Option<std::time::Instant> {
        self.presented_acquisition.take()
    }

    pub(crate) fn run_port_frame(
        &mut self,
        time: f64,
        commands: &[u32],
        floats: &[f32],
        bytes: &[u8],
        present: u32,
        semantics: &[u8],
        flags: u32,
    ) -> Result<u32, RuntimeError> {
        let result =
            self.submit_port_frame(time, commands, floats, bytes, present, semantics, flags);
        if result.is_err() {
            #[cfg(not(target_arch = "wasm32"))]
            self.presented_acquisition.take();
            // Preparation can fail before run_frame. Abort only the submitted
            // revisions, keeping other trees and earlier ordered passes intact.
            if let Ok(mut world) = self.main_world() {
                for row in commands.chunks_exact(40).filter(|row| row[0] == 17) {
                    let _ = ui_tree_paint::discard(&mut world, row[2], row[3]);
                }
            }
        }
        result
    }

    fn submit_port_frame(
        &mut self,
        time: f64,
        commands: &[u32],
        floats: &[f32],
        bytes: &[u8],
        present: u32,
        semantics: &[u8],
        flags: u32,
    ) -> Result<u32, RuntimeError> {
        #[cfg(feature = "diagnostics")]
        let _port_frame_trace = diagnostics::span(12);
        #[cfg(feature = "diagnostics")]
        let port_snapshot_trace = diagnostics::span(9);
        if !time.is_finite() || time < 0. || time > 9_007_199_254_740_991. {
            return Err(RuntimeError::message("Invalid M4 host time"));
        }
        render_port::hud_intent::validate_frame_rows(commands, floats)
            .map_err(RuntimeError::message)?;
        let mut world_guard = self.main_world()?;
        let world = &mut *world_guard;
        let active = world
            .resource::<views::Handles>()
            .active
            .filter(|id| world_scene::get_model(world, *id).is_some_and(|m| m.view.sealed));
        let session = active
            .map(|id| world_scene::get_model(world, id).unwrap().session)
            .or_else(|| {
                let owner = world.resource::<simulation::Owner>();
                owner.active.then_some(owner.generation)
            });
        let mut resident = std::collections::BTreeSet::new();
        if let Some(id) = active {
            resident.insert(id);
        }
        for &id in world.resource::<crate::views::Handles>().models.keys() {
            if world_scene::get_model(world, id).is_some_and(|m| {
                world_draw_scope::admits_projection(
                    active,
                    m.instance.role.projection_parent(),
                    m.view.sealed,
                    Some(m.session) == session,
                )
            }) {
                resident.insert(id);
            }
        }
        let hud: std::collections::BTreeSet<_> = world
            .resource::<crate::views::Handles>()
            .models
            .keys()
            .filter(|id| {
                world_scene::get_model(world, **id).is_some_and(|m| {
                    (m.instance.role.is_hud_portrait() || m.instance.role.is_hud_scene())
                        && m.view.sealed
                        && Some(m.session) == session
                })
            })
            .copied()
            .collect();
        let mut ui = std::collections::BTreeMap::new();
        let mut hud_groups = std::collections::BTreeMap::new();
        for (index, row) in commands.chunks_exact(40).enumerate() {
            if row[0] == 18 {
                hud_groups.insert(index, hud_scene::draws(world, row[2], row[7], session)?);
            }
            if row[0] == 17 {
                if row[5] & !3 != 0 || row[5] == 2 || row[6..].iter().any(|v| *v != 0) {
                    return Err(RuntimeError::message("Invalid retained UI submission"));
                }
                ui.insert(
                    index,
                    ui_tree_paint::snapshot(world, row[2], row[3], row[4])?,
                );
            }
        }
        #[cfg(feature = "diagnostics")]
        drop(port_snapshot_trace);
        #[cfg(feature = "diagnostics")]
        let port_prepare_trace = diagnostics::span(10);
        drop(world_guard);
        let capture_content = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app()?
            .sub_app(RenderApp)
            .world()
            .resource::<native_scene_graph::Evidence>()
            .captures_content();
        self.with_port(|p, d, q| {
            p.prepare(
                d,
                q,
                commands,
                floats,
                bytes,
                present,
                semantics,
                flags,
                &resident,
                &hud,
                &ui,
                &hud_groups,
                capture_content,
            )
        })?;
        #[cfg(feature = "diagnostics")]
        drop(port_prepare_trace);
        let result = self.run_frame(time);
        #[cfg(feature = "diagnostics")]
        let _port_cleanup_trace = diagnostics::span(11);
        self.with_port(|p, _, _| {
            p.finish(result.is_ok());
            Ok(())
        })?;
        // Paint segments belong to the logical presentation frame, not to
        // an intermediate ordered submission of that same frame.
        if flags & 2 == 0 && result.is_ok() {
            ui_tree_paint::finish(&mut *self.main_world()?);
        }
        result
    }
    pub(crate) fn run_frame(&mut self, time: f64) -> Result<u32, RuntimeError> {
        #[cfg(not(target_arch = "wasm32"))]
        self.presented_acquisition.take();
        if self.gpu_lost() {
            return Err(world_scene::error(
                "Graphics device lost; GPU recovery required",
            ));
        }
        if !time.is_finite() || time < 0. || time > 9_007_199_254_740_991. {
            return Err(RuntimeError::message("Invalid host time"));
        }
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app_mut()?;
        if !app
            .sub_app(RenderApp)
            .world()
            .resource::<render_port::Port>()
            .active()
        {
            return Err(world_scene::error(
                "Legacy frame entry is disabled; use native Session/View/Composition",
            ));
        }
        let generation = app
            .sub_app(RenderApp)
            .world()
            .resource::<DrawState>()
            .gpu_generation;
        app.sub_app(RenderApp)
            .world()
            .resource::<native_scene_graph::Evidence>()
            .begin(generation);
        #[cfg(feature = "diagnostics")]
        let frame_clock = diagnostics::start();
        #[cfg(feature = "diagnostics")]
        let pose_clock = diagnostics::start();
        if let Some(view) = app.world().resource::<views::Handles>().active {
            if let Some(model) = world_scene::get_model(app.world(), view) {
                simulation::validate(app.world(), model.session)?;
            }
        }
        simulation::update_actors(app.world_mut())?;
        #[cfg(feature = "diagnostics")]
        diagnostics::end(0, pose_clock);
        #[cfg(feature = "diagnostics")]
        let acquire_clock = diagnostics::start();
        // A submission barrier consumes queued poses into retained targets
        // without acquiring or presenting the surface surface.
        let offscreen = app
            .sub_app(RenderApp)
            .world()
            .resource::<render_port::Port>()
            .offscreen_target();
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        let offscreen = offscreen.or_else(|| {
            if self.surface.is_some() {
                return None;
            }
            app.sub_app(RenderApp)
                .world()
                .resource::<DrawState>()
                .preview
                .as_ref()
                .map(|t| t.texture.create_view(&Default::default()))
        });
        let output = if offscreen.is_some() {
            None
        } else {
            let surface = self
                .surface
                .as_ref()
                .ok_or_else(|| RuntimeError::message("Surface retired"))?;
            #[cfg(feature = "perf-timing")]
            let acquire_start = std::time::Instant::now();
            let result = surface.get_current_texture();
            #[cfg(feature = "perf-timing")]
            crate::perf_timing::event(format_args!(
                "surface_acquire elapsed_us={}",
                acquire_start.elapsed().as_micros()
            ));
            if matches!(
                result,
                Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated)
            ) {
                let device = app.sub_app(RenderApp).world().resource::<RenderDevice>();
                surface.configure(device.wgpu_device(), &self.config);
                self.surface_configurations += 1;
            }
            Some(result.map_err(crate::error::surface)?)
        };
        #[cfg(not(target_arch = "wasm32"))]
        let acquired = output.as_ref().map(|_| std::time::Instant::now());
        app.sub_app_mut(RenderApp)
            .world_mut()
            .resource_mut::<DrawState>()
            .view = offscreen.or_else(|| {
            output
                .as_ref()
                .map(|out| out.texture.create_view(&Default::default()))
        });
        #[cfg(feature = "diagnostics")]
        diagnostics::end(1, acquire_clock);
        let delta = self.last_time.map_or(0., |last| (time - last).max(0.));
        app.world_mut()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f64(delta / 1000.),
            ));
        #[cfg(feature = "diagnostics")]
        let update_clock = diagnostics::start();
        app.update();
        let preparation_failure = app
            .sub_app(RenderApp)
            .world()
            .resource::<world_scene::ExtractedViews>()
            .failure();
        if let Some(error) = preparation_failure {
            app.sub_app_mut(RenderApp)
                .world_mut()
                .resource_mut::<DrawState>()
                .view = None;
            // The graph may have recorded accepted buffer prefixes. Drop the
            // surface unpresented and withhold the receipt. Port::finish still
            // releases the frame so the caller can retry from producer edges.
            return Err(RuntimeError::message(error));
        }
        if let Some(error) = app
            .sub_app(RenderApp)
            .world()
            .resource::<native_scene_graph::Evidence>()
            .failure()
        {
            app.sub_app_mut(RenderApp)
                .world_mut()
                .resource_mut::<DrawState>()
                .view = None;
            return Err(world_scene::error(error));
        }
        #[cfg(feature = "diagnostics")]
        diagnostics::end(2, update_clock);
        #[cfg(feature = "diagnostics")]
        let present_clock = diagnostics::start();
        let sync_gl = app
            .sub_app(RenderApp)
            .world()
            .resource::<native_scene_graph::Evidence>()
            .captures_content();
        if let Err(error) = self.health.check_frame("native Bevy graph frame", sync_gl) {
            app.sub_app_mut(RenderApp)
                .world_mut()
                .resource_mut::<DrawState>()
                .view = None;
            return Err(error);
        }
        let mut state = app
            .sub_app_mut(RenderApp)
            .world_mut()
            .resource_mut::<DrawState>();
        state.view = None;
        let frames = state.frames.load(Ordering::Relaxed);
        drop(state);
        if let Some(output) = output {
            #[cfg(feature = "perf-timing")]
            let present_start = std::time::Instant::now();
            output.present();
            #[cfg(feature = "perf-timing")]
            crate::perf_timing::event(format_args!(
                "surface_present elapsed_us={}",
                present_start.elapsed().as_micros()
            ));
        }
        self.health
            .check_frame("native Bevy presentation before ACK", sync_gl)?;
        if !gpu_publication::accept_frame(&mut app) {
            return Err(world_scene::error("Native Bevy frame acceptance rejected"));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.presented_acquisition = acquired;
        }
        self.last_time = Some(time);
        self.probe[0] = frames as f32;
        self.probe[1] = time as f32;
        #[cfg(feature = "diagnostics")]
        diagnostics::end(3, present_clock);
        #[cfg(feature = "diagnostics")]
        diagnostics::end(8, frame_clock);
        Ok(frames)
    }
    pub(crate) fn present_surface_image(
        &mut self,
        id: u32,
        region: Option<&[u32]>,
    ) -> Result<(), RuntimeError> {
        self.health
            .check_frame("native graph surface composition", false)?;
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| world_scene::error("Renderer disposed"))?
            .app_mut()?;
        let render = app.sub_app_mut(RenderApp).world_mut();
        let sync_gl = render
            .resource::<native_scene_graph::Evidence>()
            .captures_content();
        if sync_gl {
            self.health
                .check_frame("native graph surface composition", true)?;
        }
        let port = render.resource::<render_port::Port>();
        if port.active() {
            return Err(world_scene::error(
                "Native composition frame is still active",
            ));
        }
        port.validate_surface_presentation(id, [self.config.width, self.config.height], region)
            .map_err(|e| world_scene::error(&e))?;
        let generation = render.resource::<DrawState>().gpu_generation;
        let output = self
            .surface
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Window surface unavailable"))?
            .get_current_texture()
            .map_err(|e| world_scene::error(&e.to_string()))?;
        render
            .resource::<native_scene_graph::Evidence>()
            .begin(generation);
        render.resource_mut::<DrawState>().view =
            Some(output.texture.create_view(&Default::default()));
        render
            .resource_mut::<native_scene_graph::SurfacePresentation>()
            .0 = Some(native_scene_graph::SurfaceRequest {
            image: id,
            region: region.map(<[u32]>::to_vec),
        });
        // Run the installed graph only. No App update, extraction, pose drain,
        // animation tick, or secondary queue/encoder is allowed on this path.
        // render_system also emits a time notification. A surface copy must not
        // fill or consume the Main World's pending frame-time channel. Route
        // only this notification to a temporary channel, then restore its owner.
        let (surface_sender, _surface_receiver) = bevy::time::create_time_channels();
        let frame_sender = render
            .remove_resource::<bevy::time::TimeSender>()
            .expect("RenderApp time channel");
        render.insert_resource(surface_sender);
        let result = render.run_system_once(bevy::render::renderer::render_system);
        render.insert_resource(frame_sender);
        render.resource_mut::<DrawState>().view = None;
        render
            .resource_mut::<native_scene_graph::SurfacePresentation>()
            .0 = None;
        result.map_err(|e| world_scene::error(&format!("Bevy surface graph: {e}")))?;
        if let Some(error) = render.resource::<native_scene_graph::Evidence>().failure() {
            return Err(world_scene::error(error));
        }
        self.health
            .check_frame("native Bevy surface graph submission", sync_gl)?;
        output.present();
        self.health
            .check_frame("native Bevy surface presentation", sync_gl)?;
        if !render
            .resource::<native_scene_graph::Evidence>()
            .accept(generation, |_| Vec::new())
        {
            return Err(world_scene::error(
                "Native Bevy surface acceptance rejected",
            ));
        }
        render
            .resource_mut::<render_port::Port>()
            .note_presentation();
        Ok(())
    }
}

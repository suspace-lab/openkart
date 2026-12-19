use crate::*;
use bevy::render::{
    renderer::{
        RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue, WgpuWrapper,
    },
    RenderApp,
};
use std::sync::{atomic::Ordering, Arc};

impl BevyRenderer {
    /// Retire the lost device while retaining CPU recipes and the game App.
    pub(crate) fn retire_lost_gpu(&mut self) -> Result<(), RuntimeError> {
        if self.restore_recipe.is_some() {
            return Ok(());
        }
        if !self.gpu_lost() {
            return Err(world_scene::error("Cannot retire a live graphics device"));
        }
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| world_scene::error("Renderer disposed"))?
            .app_mut()?;
        let render = app.sub_app_mut(RenderApp).world_mut();
        let port = render
            .remove_resource::<render_port::Port>()
            .ok_or_else(|| {
                world_scene::error("Graphics Port already retired without a restore recipe")
            })?;
        self.restore_recipe = Some(render_port::RestoreRecipe::capture(port));
        let mut state = render.resource_mut::<DrawState>();
        state.view = None;
        state.scene_assets = world_gpu::ResourceArena::default();
        let generation = state.gpu_generation;
        drop(state);
        world_gpu::retire_all_views(render);
        render.insert_resource(world_scene::ExtractedViews::default());
        render
            .resource::<native_scene_graph::Evidence>()
            .invalidate(generation);
        render
            .resource_mut::<native_scene_graph::SurfacePresentation>()
            .0 = None;
        self.surface = None;
        gpu_retirement::retire(&mut app);
        Ok(())
    }
    pub(crate) fn trigger_device_loss(&self) -> Result<(), RuntimeError> {
        let app = self
            .app
            .as_ref()
            .ok_or_else(|| world_scene::error("Renderer disposed"))?
            .app()?;
        self.lost.store(true, Ordering::Relaxed);
        app.sub_app(RenderApp)
            .world()
            .get_resource::<RenderDevice>()
            .ok_or_else(|| world_scene::error("Graphics device is already retired"))?
            .wgpu_device()
            .destroy();
        Ok(())
    }
    pub(crate) fn restore_lost_gpu(&mut self, gpu: BevyGpuReplacement) -> Result<(), RuntimeError> {
        let recipe = self.restore_recipe.as_ref().ok_or_else(|| {
            world_scene::error(
                "Old GPU objects must be retired during context loss before replacement",
            )
        })?;
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| world_scene::error("Renderer disposed"))?
            .app_mut()?;
        if gpu.gpu.lost.load(Ordering::Relaxed) {
            return Err(world_scene::error("Replacement device was lost"));
        }
        let gpu_device::ProductionGpu {
            instance,
            surface,
            adapter,
            info,
            device,
            queue,
            config,
            lost,
            health,
        } = gpu.gpu;
        health.check("replacement native Bevy device")?;
        let previous = app.sub_app(RenderApp).world().resource::<DrawState>();
        let frames = previous.frames.load(Ordering::Relaxed);
        let next_gpu_generation = previous
            .gpu_generation
            .checked_add(1)
            .ok_or_else(|| world_scene::error("GPU generation exhausted"))?;
        let next_recoveries = self
            .recoveries
            .checked_add(1)
            .ok_or_else(|| world_scene::error("GPU recovery counter exhausted"))?;
        let mut state = draw_state([config.width, config.height]);
        state.frames.store(frames, Ordering::Relaxed);
        state.gpu_generation = next_gpu_generation;
        let port = recipe
            .rebuild(&device, &queue, config.format)
            .map_err(|e| world_scene::error(&e))?;
        // The uncaptured-error callback guards reconstruction before the new GPU generation commits.
        let device = RenderDevice::from(device);
        let queue = RenderQueue(Arc::new(WgpuWrapper::new(queue)));
        let adapter = RenderAdapter(Arc::new(WgpuWrapper::new(adapter)));
        let info = RenderAdapterInfo(WgpuWrapper::new(info));
        app.world_mut().insert_resource(device.clone());
        app.world_mut().insert_resource(queue.clone());
        app.world_mut().insert_resource(adapter.clone());
        app.world_mut().insert_resource(info.clone());
        let render = app.sub_app_mut(RenderApp).world_mut();
        render.insert_resource(bevy::render::render_resource::PipelineCache::new(
            device.clone(),
            adapter.clone(),
            true,
        ));
        render.insert_resource(device);
        render.insert_resource(queue);
        render.insert_resource(adapter);
        render.insert_resource(info);
        render.insert_resource(RenderInstance(Arc::new(WgpuWrapper::new(instance))));
        render.insert_resource(port);
        // The old (empty) DrawState and its generation/frame count remain the
        // owner until *all* device resources have been rebuilt and checked.
        let reconstructed = gpu_retirement::reinitialize(&mut app)
            .map_err(|error| world_scene::error(&error))
            .and_then(|()| health.check("replacement native Bevy resources"));
        if let Err(error) = reconstructed {
            let render = app.sub_app_mut(RenderApp).world_mut();
            render.remove_resource::<render_port::Port>();
            render.insert_resource(world_scene::ExtractedViews::default());
            render
                .resource_mut::<native_scene_graph::SurfacePresentation>()
                .0 = None;
            gpu_retirement::retire(&mut app);
            // Preserve recipe, source handles, journal, Session and input/render
            // clocks. A new replacement may retry this same transaction.
            return Err(error);
        }
        let render = app.sub_app_mut(RenderApp).world_mut();
        render.insert_resource(state);
        render
            .resource::<native_scene_graph::Evidence>()
            .invalidate(next_gpu_generation);
        render
            .resource_mut::<native_scene_graph::SurfacePresentation>()
            .0 = None;
        self.restore_recipe = None;
        self.surface = Some(surface);
        self.config = config;
        self.health = health;
        self.lost = lost;
        self.recoveries = next_recoveries;
        Ok(())
    }
}

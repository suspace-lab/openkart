use crate::*;
use bevy::render::{renderer::RenderDevice, RenderApp};

impl BevyRenderer {
    pub fn gpu_lost(&self) -> bool {
        self.health.is_lost()
    }
    pub fn gpu_epoch(&self) -> u32 {
        self.recoveries
    }
    /// Retire a lost graphics device and retain the CPU recipes for replacement.
    pub fn gpu_retire_lost(&mut self) -> Result<(), RuntimeError> {
        self.retire_lost_gpu()
    }
    pub fn force_device_loss(&self) -> Result<(), RuntimeError> {
        self.trigger_device_loss()
    }
    pub fn restore_gpu(&mut self, gpu: BevyGpuReplacement) -> Result<(), RuntimeError> {
        self.restore_lost_gpu(gpu)
    }
    pub fn port_program(
        &mut self,
        vertex: &str,
        fragment: &str,
        bytes: u32,
        attributes: &[u32],
        samplers: u32,
        fields: &[u32],
    ) -> Result<u32, RuntimeError> {
        self.with_port(|p, d, _| {
            p.program(
                d.wgpu_device(),
                vertex,
                fragment,
                bytes,
                attributes,
                samplers,
                fields,
            )
        })
    }
    pub fn port_geometry(
        &mut self,
        values: &[f32],
        indices: &[u32],
        stride: u32,
    ) -> Result<u32, RuntimeError> {
        self.with_port(|p, d, _| p.geometry(d.wgpu_device(), values, indices, stride))
    }
    pub fn port_reserve_rewind_path(&mut self) -> Result<u32, RuntimeError> {
        self.with_port(|p, d, _| p.reserve_rewind_path(d.wgpu_device()))
    }
    pub fn port_free_image_slots(&mut self) -> Result<usize, RuntimeError> {
        self.with_port(|p, _, _| Ok(p.free_image_slots()))
    }
    pub fn port_image(
        &mut self,
        width: u32,
        height: u32,
        flags: &[u32],
        rgba: &[u8],
        target: bool,
    ) -> Result<u32, RuntimeError> {
        self.with_port(|p, d, q| p.image(d.wgpu_device(), q, width, height, flags, rgba, target))
    }
    pub fn port_image_encoded(
        &mut self,
        layout: &[u32],
        bytes: &[u8],
        flip_y: bool,
        srgb: bool,
    ) -> Result<u32, RuntimeError> {
        self.with_port(|p, d, q| {
            p.encoded_image(d.wgpu_device(), q, layout, bytes, flip_y, srgb, None)
        })
    }
    pub fn port_image_alias(&mut self, id: u32, filter: u32) -> Result<u32, RuntimeError> {
        self.port_image_alias_with_address(id, filter, 1001)
    }
    pub fn port_image_alias_with_address(
        &mut self,
        id: u32,
        filter: u32,
        address: u32,
    ) -> Result<u32, RuntimeError> {
        self.with_port(|p, d, _| p.alias_image(d.wgpu_device(), id, filter, address))
    }
    pub fn port_remove(&mut self, kind: u32, id: u32) -> Result<(), RuntimeError> {
        if let Some(recipe) = self.restore_recipe.as_mut() {
            return recipe
                .remove(kind, id)
                .map_err(|error| world_scene::error(&error));
        }
        self.with_port(|p, _, _| p.remove(kind, id))
    }
    pub fn port_stats(&mut self) -> Result<Vec<f64>, RuntimeError> {
        self.with_port(|p, _, _| Ok(p.stats()))
    }
    /// host filter layers snapshot already-rendered textures. This submits
    /// a surface copy only; it never advances Main World/App/actor clocks.
    pub fn port_present_image(&mut self, id: u32) -> Result<(), RuntimeError> {
        self.present_surface_image(id, None)
    }
    pub fn port_present_region(&mut self, id: u32, region: &[u32]) -> Result<(), RuntimeError> {
        self.present_surface_image(id, Some(region))
    }
    pub fn port_frame(
        &mut self,
        time: f64,
        commands: &[u32],
        floats: &[f32],
        bytes: &[u8],
        present: u32,
        semantics: &[u8],
        flags: u32,
    ) -> Result<u32, RuntimeError> {
        self.run_port_frame(time, commands, floats, bytes, present, semantics, flags)
    }
    pub fn backend(&self) -> String {
        self.backend.clone()
    }
    pub fn create_view(&mut self) -> Result<u32, RuntimeError> {
        views::create_view(&mut *self.main_world()?)
    }
    pub fn upload_resource(&mut self, clip: &[f32], indices: &[u32]) -> Result<u32, RuntimeError> {
        views::upload(&mut *self.main_world()?, clip, indices)
    }
    pub fn create_actor(&mut self, view: u32, mesh: u32) -> Result<u32, RuntimeError> {
        views::create_actor(&mut *self.main_world()?, view, mesh)
    }
    pub fn set_transforms(
        &mut self,
        view: u32,
        ids: &[u32],
        matrices: &[f32],
    ) -> Result<(), RuntimeError> {
        views::transforms(&mut *self.main_world()?, view, ids, matrices)
    }
    pub fn remove_actor(&mut self, view: u32, actor: u32) -> Result<(), RuntimeError> {
        views::remove_actor(&mut *self.main_world()?, view, actor)
    }
    pub fn remove_view(&mut self, view: u32) -> Result<(), RuntimeError> {
        let (identity, disposed) = {
            use bevy::render::sync_world::RenderEntity;
            let mut world = self.main_world()?;
            views::remove_view(&mut world, view)?;
            let identity = world
                .resource::<crate::views::Handles>()
                .models
                .get(&view)
                .map(|&main| (main, world.get::<RenderEntity>(main).map(RenderEntity::id)));
            (identity, world_scene::dispose(&mut world, view))
        };
        let retired = if let Some((main, render)) = identity {
            self.retire_scene_view(view, main, render)
        } else {
            Ok(())
        };
        disposed.and(retired)
    }
    pub fn remove_resource(&mut self, mesh: u32) -> Result<(), RuntimeError> {
        views::remove_mesh(&mut *self.main_world()?, mesh)
    }
    pub fn frame_view(&mut self, view: u32, time: f64) -> Result<u32, RuntimeError> {
        if !time.is_finite() || time < 0. || time > 9_007_199_254_740_991. {
            return Err(RuntimeError::message("Invalid host time"));
        }
        {
            let mut world = self.main_world()?;
            if let Some(model) = world_scene::get_model(&world, view) {
                simulation::validate(&world, model.session)?;
            }
            let mut handles = world.resource_mut::<views::Handles>();
            if !handles.views.contains_key(&view) {
                return Err(RuntimeError::message("Stale view"));
            }
            handles.active = Some(view);
        }
        self.frame(time)
    }
    pub fn frame(&mut self, time: f64) -> Result<u32, RuntimeError> {
        self.run_frame(time)
    }
    pub fn set_ui_paint(&mut self, view: u32, paint: &[f32]) -> Result<(), RuntimeError> {
        ui_paint::set(&mut *self.main_world()?, view, paint)
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RuntimeError> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(RuntimeError::message("Invalid M0 surface size"));
        }
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app_mut()?;
        // Validate the App lifetime above even when the extent is unchanged.
        if self.config.width == width && self.config.height == height {
            return Ok(());
        }
        // A live offscreen device has no swapchain. Resize its target
        // extent too, but keep rejecting a retired device.
        let device = app
            .sub_app(RenderApp)
            .world()
            .get_resource::<RenderDevice>()
            .ok_or_else(|| world_scene::error("Graphics device is retired"))?
            .clone();
        app.sub_app_mut(RenderApp)
            .world_mut()
            .resource_mut::<DrawState>()
            .surface_size = [width, height];
        self.surface_configurations += 1;
        self.config.width = width;
        self.config.height = height;
        if let Some(surface) = &self.surface {
            surface.configure(device.wgpu_device(), &self.config);
        }
        Ok(())
    }
}

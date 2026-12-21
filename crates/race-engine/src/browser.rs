use crate::*;
impl BevyGpuReplacement {
    pub async fn create(
        canvas: web_sys::HtmlCanvasElement,
        context: impl FnOnce() -> Result<web_sys::WebGl2RenderingContext, RuntimeError>,
    ) -> Result<BevyGpuReplacement, RuntimeError> {
        Ok(Self {
            gpu: gpu_device::create_browser(canvas, context).await?,
        })
    }
}

impl BevyRenderer {
    pub async fn create(
        canvas: web_sys::HtmlCanvasElement,
        context: impl FnOnce() -> Result<web_sys::WebGl2RenderingContext, RuntimeError>,
    ) -> Result<BevyRenderer, RuntimeError> {
        if APP_STARTED.swap(true, Ordering::Relaxed) {
            return Err(RuntimeError::message(
                "M0 Bevy App requires a fresh browser realm after disposal",
            ));
        }

        let replacement = match BevyGpuReplacement::create(canvas, context).await {
            Ok(replacement) => replacement,
            Err(error) => {
                APP_STARTED.store(false, Ordering::Relaxed);
                return Err(error);
            }
        };
        Self::from_gpu(replacement.gpu).await
    }

    pub fn port_scope_begin(&mut self) -> Result<(), RuntimeError> {
        let app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app()?;
        app.sub_app(RenderApp)
            .world()
            .get_resource::<RenderDevice>()
            .ok_or_else(|| world_scene::error("Graphics device is retired"))?
            .wgpu_device()
            .push_error_scope(wgpu::ErrorFilter::Validation);
        Ok(())
    }
    pub fn port_scope_end(
        &mut self,
    ) -> Result<impl std::future::Future<Output = String>, RuntimeError> {
        let app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app()?;
        let device = app
            .sub_app(RenderApp)
            .world()
            .get_resource::<RenderDevice>()
            .ok_or_else(|| world_scene::error("Graphics device is retired"))?
            .wgpu_device()
            .clone();
        let health = self.health.clone();
        Ok(async move {
            let message = match device.pop_error_scope().await {
                Some(e) => e.to_string(),
                None => health
                    .check("port error scope")
                    .err()
                    .map(RuntimeError::into_message)
                    .unwrap_or_default(),
            };
            message
        })
    }
    pub fn force_memory_growth(&mut self, pages: u32) -> Result<(), RuntimeError> {
        if self.app.is_none() || pages > 4 {
            return Err(RuntimeError::message("Invalid M0 growth request"));
        }
        if core::arch::wasm32::memory_grow::<0>(pages as usize) == usize::MAX {
            return Err(RuntimeError::message("Memory growth rejected"));
        }
        Ok(())
    }
    pub fn probe_ptr(&mut self) -> usize {
        if let Some(route) = self.app.as_ref() {
            let Ok(app) = route.app() else {
                return self.probe.as_ptr() as usize;
            };
            let h = app.world().resource::<views::Handles>();
            self.probe[2] = h.active.unwrap_or(0) as f32;
            self.probe[3] = h.views.len() as f32;
            self.probe[4] = h.meshes.len() as f32;
            self.probe[5] = h.actors.len() as f32;
            let _state = app.sub_app(RenderApp).world().resource::<DrawState>();
            // M0 mesh/actor GPU caches were removed. Native scene objects are
            // observed through scene_resource_stats and the exact frame receipt.
            self.probe[6..13].fill(0.);
            let poses = app.world().resource::<simulation::PoseCache>();
            self.probe[13] = poses.visits as f32;
            self.probe[14] = poses.reads as f32;
        }
        self.probe.as_ptr() as usize
    }
}

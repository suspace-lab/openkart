use super::*;
pub(crate) async fn create_browser(
    canvas: web_sys::HtmlCanvasElement,
    context: impl FnOnce() -> Result<web_sys::WebGl2RenderingContext, RuntimeError>,
) -> Result<ProductionGpu, RuntimeError> {
    let size = [canvas.width(), canvas.height()];
    valid_extent(size).map_err(RuntimeError::message)?;
    let experimental = cfg!(feature = "browser-gpu");
    let backends = if experimental {
        wgpu::Backends::BROWSER_WEBGPU
    } else {
        wgpu::Backends::GL
    };
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends,
        ..Default::default()
    });
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
        .map_err(|error| RuntimeError::message(&error.to_string()))?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        })
        .await
        .map_err(|error| RuntimeError::message(&error.to_string()))?;
    let info = adapter.get_info();
    if info.backend
        != if experimental {
            wgpu::Backend::BrowserWebGpu
        } else {
            wgpu::Backend::Gl
        }
    {
        return Err(RuntimeError::message(
            "GPU backend does not match the requested production capability",
        ));
    }
    let config = surface_config(
        size,
        &surface.get_capabilities(&adapter),
        Some(experimental),
    )
    .map_err(RuntimeError::message)?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("P872 Bevy shared production device"),
            required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            memory_hints: Default::default(),
            trace: wgpu::Trace::Off,
        })
        .await
        .map_err(|error| RuntimeError::message(&error.to_string()))?;
    let (lost, first_error) = observe_device(&device);
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    surface.configure(&device, &config);
    if let Some(error) = device.pop_error_scope().await {
        return Err(RuntimeError::message(&format!(
            "Surface capability validation: {error}"
        )));
    }
    #[cfg(not(feature = "browser-gpu"))]
    let gl = context()?;
    #[cfg(feature = "browser-gpu")]
    let _ = context;
    let health = DeviceHealth {
        lost: lost.clone(),
        first_error,
        #[cfg(not(feature = "browser-gpu"))]
        gl,
    };
    health.check("production device creation")?;
    Ok(ProductionGpu {
        instance,
        surface: Some(surface),
        adapter,
        info,
        device,
        queue,
        config,
        lost,
        health,
    })
}

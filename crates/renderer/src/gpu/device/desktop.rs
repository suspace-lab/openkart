use super::*;

pub(crate) async fn create_desktop(
    target: wgpu::SurfaceTarget<'static>,
    size: [u32; 2],
    preview: bool,
) -> Result<ProductionGpu, RuntimeError> {
    valid_extent(size).map_err(RuntimeError::message)?;
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::METAL | wgpu::Backends::DX12 | wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let surface = instance
        .create_surface(target)
        .map_err(|error| RuntimeError::message(&error.to_string()))?;
    // A preview can only export DX12 resources on Windows. The ordinary
    // adapter policy remains available when no such adapter supports this surface.
    let preferred = (cfg!(windows) && preview)
        .then(|| {
            instance
                .enumerate_adapters(wgpu::Backends::DX12)
                .into_iter()
                .filter(|adapter| adapter.is_surface_supported(&surface))
                .min_by_key(|adapter| match adapter.get_info().device_type {
                    wgpu::DeviceType::DiscreteGpu => 0,
                    wgpu::DeviceType::IntegratedGpu => 1,
                    _ => 2,
                })
        })
        .flatten();
    let adapter = if let Some(adapter) = preferred {
        adapter
    } else {
        instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
            })
            .await
            .map_err(|error| RuntimeError::message(&error.to_string()))?
    };
    let info = adapter.get_info();
    let config = surface_config(size, &surface.get_capabilities(&adapter), None)
        .map_err(RuntimeError::message)?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("OpenKart Bevy desktop device"),
            required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await
        .map_err(|error| RuntimeError::message(&error.to_string()))?;
    let (lost, first_error) = observe_device(&device);
    let health = DeviceHealth {
        lost: lost.clone(),
        first_error,
    };
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    surface.configure(&device, &config);
    if let Some(error) = device.pop_error_scope().await {
        return Err(RuntimeError::message(&format!(
            "Surface capability validation: {error}"
        )));
    }
    health.check("production device creation")?;
    Ok(ProductionGpu {
        instance,
        surface,
        adapter,
        info,
        device,
        queue,
        config,
        lost,
        health,
    })
}

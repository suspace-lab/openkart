use super::*;

pub(crate) async fn create_desktop(
    target: Option<wgpu::SurfaceTarget<'static>>,
    size: [u32; 2],
    preview: bool,
) -> Result<ProductionGpu, RuntimeError> {
    valid_extent(size).map_err(RuntimeError::message)?;
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::METAL | wgpu::Backends::DX12 | wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let surface = target
        .map(|target| instance.create_surface(target))
        .transpose()
        .map_err(|error| RuntimeError::message(&error.to_string()))?;
    // A preview can only export DX12 resources on Windows. The ordinary
    // adapter policy remains available when no such adapter supports this surface.
    let preferred = (cfg!(windows) && preview)
        .then(|| {
            instance
                .enumerate_adapters(wgpu::Backends::DX12)
                .into_iter()
                .filter(|adapter| {
                    surface
                        .as_ref()
                        .is_none_or(|s| adapter.is_surface_supported(s))
                })
                .min_by_key(|adapter| match adapter.get_info().device_type {
                    wgpu::DeviceType::DiscreteGpu => 0,
                    wgpu::DeviceType::IntegratedGpu => 1,
                    _ => 2,
                })
        })
        .flatten();
    // Probe once before installing any Bevy state. A failed preview adapter
    // must never prevent the normal rendering policy from being tried.
    if let Some(adapter) = preferred {
        match prepare(&surface, size, &adapter, false).await {
            Ok(prepared) => return Ok(prepared.install(instance, surface, adapter)),
            Err(error) => {
                eprintln!("DX12 preview device unavailable: {error}. Retrying without preview.")
            }
        }
    }
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface.as_ref(),
        })
        .await
        .map_err(|error| RuntimeError::message(&error.to_string()))?;
    let prepared = prepare(&surface, size, &adapter, cfg!(windows) && preview).await?;
    Ok(prepared.install(instance, surface, adapter))
}

struct Prepared {
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    health: DeviceHealth,
}

impl Prepared {
    fn install(
        self,
        instance: wgpu::Instance,
        surface: Option<wgpu::Surface<'static>>,
        adapter: wgpu::Adapter,
    ) -> ProductionGpu {
        ProductionGpu {
            instance,
            surface,
            info: adapter.get_info(),
            adapter,
            device: self.device,
            queue: self.queue,
            config: self.config,
            lost: self.health.lost.clone(),
            health: self.health,
        }
    }
}

async fn prepare(
    surface: &Option<wgpu::Surface<'_>>,
    size: [u32; 2],
    adapter: &wgpu::Adapter,
    _disable_preview: bool,
) -> Result<Prepared, RuntimeError> {
    let config = if let Some(surface) = surface {
        surface_config(size, &surface.get_capabilities(adapter), None)
            .map_err(RuntimeError::message)?
    } else {
        wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: wgpu::TextureFormat::Bgra8Unorm,
            width: size[0],
            height: size[1],
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 1,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![],
        }
    };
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
        lost,
        #[cfg(windows)]
        disable_preview: _disable_preview,
        first_error,
    };
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    if let Some(surface) = surface {
        surface.configure(&device, &config);
    }
    if let Some(error) = device.pop_error_scope().await {
        return Err(RuntimeError::message(&format!(
            "Surface capability validation: {error}"
        )));
    }
    health.check("production device creation")?;
    Ok(Prepared {
        device,
        queue,
        config,
        health,
    })
}

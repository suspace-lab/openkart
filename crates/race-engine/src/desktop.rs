
// Bevy 0.17.3 has process-global bind-group-layout initialization. One App
// owns a module lifetime; views reload inside it. Reject a second App before
// the dependency can panic; full runtime restart needs a fresh host realm.
static APP_STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Resource, Default)]
struct DrawState {
    view: Option<wgpu::TextureView>,
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    preview: Option<preview::Target>,
    direct: bool,
    surface_size: [u32; 2],
    frames: AtomicU32,
    gpu_generation: u64,
    scene_assets: world_gpu::ResourceArena,
}

fn draw_state(size: [u32; 2]) -> DrawState {
    DrawState {
        surface_size: size,
        ..Default::default()
    }
}

/// Shared attachment allocation used by the graph's UI/FXAA nodes. This helper
/// owns no scene, frame, encoder or submission path.
fn texture(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

pub struct BevyGpuReplacement {
    gpu: gpu_device::ProductionGpu,
}
pub struct BevyRenderer {
    health: gpu_device::DeviceHealth,
    restore_recipe: Option<render_port::RestoreRecipe>,
    app: Option<cold_runtime::AppRoute>,
    lost: Arc<AtomicBool>,
    recoveries: u32,
    surface_configurations: u64,
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    probe: Box<[f32; 16]>,
    backend: String,
    last_time: Option<f64>,
    #[cfg(not(target_arch = "wasm32"))]
    presented_acquisition: Option<std::time::Instant>,
}
impl BevyRenderer {
    pub fn dispose(&mut self) {
        if let Some(route) = self.app.as_ref() {
            let Ok(mut app) = route.app_mut() else {
                return;
            };
            let owner = app.world().resource::<simulation::Owner>();
            if owner.active {
                let session = owner.generation;
                let _ = simulation::end(app.world_mut(), session);
            }
            gpu_retirement::retire(&mut app);
            app.remove_sub_app(RenderApp);
            actor_animation_owner::retire_graphics(&mut app);
        }
        self.app = None;
        self.surface = None;
        self.restore_recipe = None;
    }
}
pub fn renderer_abi_version() -> u32 {
    46
}

impl BevyRenderer {
    async fn from_gpu(gpu: gpu_device::ProductionGpu) -> Result<Self, RuntimeError> {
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
        } = gpu;
        // Validate GPU capabilities before taking the cold App. A rejected
        // device must leave live CPU resource owners available for retry.
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let port = render_port::Port::new(&device, config.format);
        if let Some(error) = device.pop_error_scope().await {
            APP_STARTED.store(false, Ordering::Relaxed);
            return Err(RuntimeError::message(&format!(
                "Renderer capability validation: {error}"
            )));
        }
        let size = [config.width, config.height];
        let state = draw_state(size);
        let backend = format!("{:?}", info.backend);
        let creation = RenderCreation::manual(
            RenderDevice::from(device.clone()),
            RenderQueue(Arc::new(WgpuWrapper::new(queue))),
            RenderAdapterInfo(WgpuWrapper::new(info)),
            RenderAdapter(Arc::new(WgpuWrapper::new(adapter))),
            RenderInstance(Arc::new(WgpuWrapper::new(instance))),
        );
        let app_route = cold_runtime::take_app()?;
        let mut app = app_route.app_mut()?;
        // Keep the installed Bevy asset/time/render lifecycle and the existing
        // engine schedule boundary. The bootstrap delegate releases only the
        // plugin's extra manual-device clone after its normal cleanup hook.
        let window = WindowPlugin {
            primary_window: None,
            exit_condition: ExitCondition::DontExit,
            ..Default::default()
        };
        let render = gpu_render_plugin::ManualRenderPlugin::new(RenderPlugin {
            render_creation: creation,
            ..Default::default()
        });
        #[cfg(target_arch = "wasm32")]
        app.add_plugins(
            DefaultPlugins
                .set(window)
                .add_before::<RenderPlugin>(render)
                .disable::<RenderPlugin>(),
        );
        #[cfg(not(target_arch = "wasm32"))]
        // Cargo can unify Bevy features with the consuming desktop app. Keep
        // ownership of the window and redraw clock with that app regardless.
        app.add_plugins((
            bevy::app::TaskPoolPlugin::default(),
            bevy::diagnostic::FrameCountPlugin,
            bevy::time::TimePlugin,
            bevy::transform::TransformPlugin,
            bevy::diagnostic::DiagnosticsPlugin,
            bevy::input::InputPlugin,
            window,
            bevy::asset::AssetPlugin::default(),
            render,
            bevy::image::ImagePlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::camera::CameraPlugin,
        ));
        if app.plugins_state() != PluginsState::Ready {
            return Err(RuntimeError::message("Bevy plugins are not ready"));
        }
        app.init_resource::<views::Handles>();
        app.init_resource::<simulation::Owner>();
        app.init_resource::<crate::views::Handles>();
        app.init_resource::<gpu_publication::Queue>();
        app.init_resource::<actor_model::PoseCollector>();
        simulation::initialize(app.world_mut());
        app.world_mut().init_resource::<race_lifecycle::Sessions>();
        app.finish();
        app.cleanup();
        gpu_retirement::install_startup(&mut app).map_err(|error| world_scene::error(&error))?;
        #[cfg(feature = "diagnostics")]
        render_diagnostics::install(&mut app);
        app.add_systems(Last, world_scene::sync_views);
        let render = app.sub_app_mut(RenderApp);
        render.world_mut().insert_resource(port);
        render.world_mut().insert_resource(state);
        render
            .world_mut()
            .init_resource::<world_scene::ExtractedViews>();
        render
            .world_mut()
            .init_resource::<native_scene_graph::Evidence>();
        render
            .world_mut()
            .init_resource::<native_scene_graph::SurfacePresentation>();
        world_gpu::install_phases(render.world_mut());
        render
            .world_mut()
            .insert_resource(world_gpu::fixed_mesh_allocator_settings());
        // Exact scene RenderAssets are prepared in this RenderApp. Keep Bevy's
        // normal asset preparation enabled; unused global/view uniform plugins
        // do not own the P872 custom material parameters.
        render.add_systems(ExtractSchedule, world_scene::extract);
        render.add_systems(
            Render,
            world_scene::stage_gpu_facilities
                .after(RenderSystems::ExtractCommands)
                .before(RenderSystems::PrepareAssets),
        );
        render.add_systems(
            Render,
            (
                world_scene::prepare_gpu.in_set(RenderSystems::Prepare),
                world_scene::finish_gpu_facilities
                    .after(RenderSystems::Prepare)
                    .before(RenderSystems::Render),
            )
                .chain(),
        );
        render.world_mut().resource_mut::<RenderGraph>().add_node(
            native_scene_graph::NativeScenePass,
            native_scene_graph::NativeSceneNode,
        );
        drop(app);
        health.check("native Bevy graph bootstrap")?;
        Ok(Self {
            health,
            restore_recipe: None,
            app: Some(app_route),
            lost,
            recoveries: 0,
            surface_configurations: u64::from(surface.is_some()),
            surface,
            config,
            probe: Box::new([0.; 16]),
            backend,
            last_time: None,
            #[cfg(not(target_arch = "wasm32"))]
            presented_acquisition: None,
        })
    }

    // Queries may need a mutable World for Bevy's query cache. This borrow has
    // no lifecycle entry/drop hooks: observing counters must never drain owners.
    fn diagnostic_world(&self) -> Result<std::cell::RefMut<'_, World>, RuntimeError> {
        let app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app_mut()?;
        Ok(std::cell::RefMut::map(app, App::world_mut))
    }
    fn with_port<T>(
        &mut self,
        action: impl FnOnce(&mut render_port::Port, &RenderDevice, &RenderQueue) -> Result<T, String>,
    ) -> Result<T, RuntimeError> {
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app_mut()?;
        let world = app.sub_app_mut(RenderApp).world_mut();
        let device = world
            .get_resource::<RenderDevice>()
            .ok_or_else(|| world_scene::error("Graphics device is retired"))?
            .clone();
        let queue = world
            .get_resource::<RenderQueue>()
            .ok_or_else(|| world_scene::error("Graphics queue is retired"))?
            .clone();
        let mut port = world
            .get_resource_mut::<render_port::Port>()
            .ok_or_else(|| world_scene::error("Graphics Port is retired"))?;
        action(&mut port, &device, &queue).map_err(|e| RuntimeError::message(&e))
    }
    fn main_world(&self) -> Result<cold_runtime::WorldGuard<'_>, RuntimeError> {
        self.app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .world()
    }
    fn retire_scene_view(
        &mut self,
        view: u32,
        main: Entity,
        render_entity: Option<Entity>,
    ) -> Result<(), RuntimeError> {
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| world_scene::error("Renderer disposed"))?
            .app_mut()?;
        let render = app.sub_app_mut(RenderApp).world_mut();
        if let Some(entity) = render_entity {
            world_gpu::retire_view(render, view, main, entity);
        }
        render
            .resource_mut::<world_scene::ExtractedViews>()
            .clear_prepared();
        let retired = world_gpu::sweep_unused(render);
        render
            .resource::<native_scene_graph::Evidence>()
            .retire_view(view);
        retired.map_err(|error| world_scene::error(&error))
    }
}

impl Drop for BevyRenderer {
    fn drop(&mut self) {
        self.dispose();
    }
}

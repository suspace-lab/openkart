//! Device-owned resources from the installed Bevy plugins. The game App,
//! RenderApp, schedules, scene publications and CPU asset owners survive loss.
//! All old GL owners must be dropped before restoreContext creates new names.
use bevy::{
    ecs::{
        schedule::{Schedule, Schedules},
        system::{RunSystemOnce, System},
    },
    prelude::*,
    render::{
        batching::gpu_preprocessing::{GpuPreprocessingSupport, IndirectParametersBuffers},
        globals::GlobalsBuffer,
        mesh::{allocator::MeshAllocator, RenderMesh},
        render_asset::{ExtractedAssets, PrepareNextFrameAssets, RenderAssets},
        render_resource::{PipelineCache, SpecializedRenderPipelines},
        renderer::{RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue},
        storage::{GpuShaderStorageBuffer, ShaderStorageBuffer},
        texture::{
            DefaultImageSampler, FallbackImage, FallbackImageCubemap, FallbackImageFormatMsaaCache,
            FallbackImageZero, GpuImage, ManualTextureViews, TextureCache, TexturePlugin,
        },
        view::{
            visibility::RenderVisibilityRanges,
            window::{
                screenshot::{init_screenshot_to_screen_pipeline, ScreenshotToScreenPipeline},
                WindowSurfaces,
            },
            ExtractedWindows, ViewTargetAttachments, ViewUniforms,
        },
        RenderApp, RenderStartup,
    },
};

use std::any::TypeId;

/// The locked renderer has exactly two startup systems. The private empty
/// layout initializer retains an actual wgpu BindGroupLayout in a process-wide
/// OnceLock, and that object retains Arc<Device> (including its GLES VAO/fence).
/// The native graph uses explicit layouts, so creating that unused global
/// would prevent the first device's last reference from retiring on loss.
///
/// Replace only this verified startup inventory, before its first execution.
/// Keep Bevy's ordinary extract/render schedules and screenshot resource setup.
/// An added plugin/startup system must be audited instead of silently removed.
pub(crate) fn install_startup(app: &mut App) -> Result<(), String> {
    let render = app
        .get_sub_app_mut(RenderApp)
        .ok_or("Production RenderApp is missing")?;
    let world = render.world_mut();
    let mut previous = world
        .resource_mut::<Schedules>()
        .remove(RenderStartup)
        .ok_or("Production RenderStartup is missing")?;
    let mut replacement = native_startup();
    let result = replacement
        .initialize(world)
        .map_err(|error| format!("Inspect native RenderStartup: {error}"))
        .and_then(|_| {
            previous
                .initialize(world)
                .map_err(|error| format!("Inspect locked RenderStartup: {error}"))
        })
        .and_then(|_| {
            let screenshot_type = replacement
                .systems()
                .map_err(|error| format!("Inspect native startup systems: {error:?}"))?
                .next()
                .ok_or("Native startup has no screenshot initializer")?
                .1;
            let screenshot_type = System::type_id(screenshot_type.as_ref());
            let types: Vec<_> = previous
                .systems()
                .map_err(|error| format!("Inspect locked startup systems: {error:?}"))?
                .map(|(_, system)| System::type_id(system.as_ref()))
                .collect();
            validate_startup(&types, screenshot_type)
        });
    if result.is_err() {
        world.resource_mut::<Schedules>().insert(previous);
        return result;
    }
    world.resource_mut::<Schedules>().insert(replacement);
    Ok(())
}

fn validate_startup(types: &[TypeId], screenshot: TypeId) -> Result<(), String> {
    // Release builds intentionally omit Bevy debug names. TypeId still verifies
    // the public screenshot initializer. In the locked 0.17.3 installed plugin
    // inventory its one companion is the private empty-layout initializer.
    if types.len() == 2 && types.iter().filter(|id| **id == screenshot).count() == 1 {
        Ok(())
    } else {
        Err(format!(
            "Unaudited production RenderStartup inventory: {types:?}"
        ))
    }
}

fn native_startup() -> Schedule {
    let mut schedule = Schedule::new(RenderStartup);
    schedule.add_systems(init_screenshot_to_screen_pipeline);
    schedule
}

pub(crate) fn retire(app: &mut App) {
    let main = app.world_mut();
    main.remove_resource::<ManualTextureViews>();
    main.remove_resource::<RenderDevice>();
    main.remove_resource::<RenderQueue>();
    main.remove_resource::<RenderAdapter>();
    main.remove_resource::<RenderAdapterInfo>();
    main.remove_resource::<RenderInstance>();
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    let render = render_app.world_mut();
    // Keep the plugin's CPU policy while dropping all indirect buffer handles.
    if let Some(previous) = render.remove_resource::<IndirectParametersBuffers>() {
        render.insert_resource(IndirectParametersBuffers::new(
            previous.allow_copies_from_indirect_parameter_buffers,
        ));
    }
    render.remove_resource::<GpuPreprocessingSupport>();
    render.remove_resource::<PipelineCache>();
    render.remove_resource::<RenderAssets<GpuImage>>();
    render.remove_resource::<RenderAssets<RenderMesh>>();
    render.remove_resource::<RenderAssets<GpuShaderStorageBuffer>>();
    render.insert_resource(ExtractedAssets::<GpuImage>::default());
    render.insert_resource(ExtractedAssets::<RenderMesh>::default());
    render.insert_resource(ExtractedAssets::<GpuShaderStorageBuffer>::default());
    render.insert_resource(PrepareNextFrameAssets::<GpuImage>::default());
    render.insert_resource(PrepareNextFrameAssets::<RenderMesh>::default());
    render.insert_resource(PrepareNextFrameAssets::<GpuShaderStorageBuffer>::default());
    render.remove_resource::<MeshAllocator>();
    render.remove_resource::<bevy::mesh::MeshVertexBufferLayouts>();
    render.remove_resource::<TextureCache>();
    render.remove_resource::<ManualTextureViews>();
    render.remove_resource::<ViewTargetAttachments>();
    render.remove_resource::<ExtractedWindows>();
    render.remove_resource::<WindowSurfaces>();
    render.remove_resource::<GlobalsBuffer>();
    render.remove_resource::<ViewUniforms>();
    render.remove_resource::<RenderVisibilityRanges>();
    render.remove_resource::<DefaultImageSampler>();
    render.remove_resource::<FallbackImage>();
    render.remove_resource::<FallbackImageZero>();
    render.remove_resource::<FallbackImageCubemap>();
    render.remove_resource::<FallbackImageFormatMsaaCache>();
    render.remove_resource::<ScreenshotToScreenPipeline>();
    render.remove_resource::<SpecializedRenderPipelines<ScreenshotToScreenPipeline>>();
    render.remove_resource::<RenderDevice>();
    render.remove_resource::<RenderQueue>();
    render.remove_resource::<RenderAdapter>();
    render.remove_resource::<RenderAdapterInfo>();
    render.remove_resource::<RenderInstance>();
}

pub(crate) fn reinitialize(app: &mut App) -> Result<(), String> {
    app.insert_resource(bevy::image::CompressedImageFormatSupport(
        bevy::image::CompressedImageFormats::from_features(
            app.world().resource::<RenderDevice>().features(),
        ),
    ));
    app.world_mut().init_resource::<ManualTextureViews>();
    // Retained standard Bevy sources, if any, must re-enter their own ordinary
    // preparation systems. Native scene sources are rebuilt by their journal.
    app.world_mut()
        .resource_mut::<Assets<Image>>()
        .iter_mut()
        .for_each(|_| {});
    app.world_mut()
        .resource_mut::<Assets<Mesh>>()
        .iter_mut()
        .for_each(|_| {});
    app.world_mut()
        .resource_mut::<Assets<ShaderStorageBuffer>>()
        .iter_mut()
        .for_each(|_| {});
    // A new PipelineCache needs the retained embedded shader sources again.
    app.world_mut()
        .resource_mut::<Assets<bevy::shader::Shader>>()
        .iter_mut()
        .for_each(|_| {});
    let render = app.sub_app_mut(RenderApp).world_mut();
    render.init_resource::<IndirectParametersBuffers>();
    render.init_resource::<GpuPreprocessingSupport>();
    render.init_resource::<RenderAssets<GpuImage>>();
    render.init_resource::<RenderAssets<RenderMesh>>();
    render.init_resource::<RenderAssets<GpuShaderStorageBuffer>>();
    render.init_resource::<MeshAllocator>();
    render.init_resource::<bevy::mesh::MeshVertexBufferLayouts>();
    render.init_resource::<TextureCache>();
    render.init_resource::<ManualTextureViews>();
    render.init_resource::<ViewTargetAttachments>();
    render.init_resource::<ExtractedWindows>();
    render.init_resource::<WindowSurfaces>();
    render.init_resource::<GlobalsBuffer>();
    render.init_resource::<ViewUniforms>();
    render.init_resource::<RenderVisibilityRanges>();
    render.init_resource::<SpecializedRenderPipelines<ScreenshotToScreenPipeline>>();
    render
        .run_system_once(init_screenshot_to_screen_pipeline)
        .map_err(|error| format!("Restore Bevy screenshot resources: {error}"))?;
    // Recreate the plugin's sampler and fallback images through its public
    // lifecycle hook. Do not rerun RenderStartup: its process-wide empty layout
    // is not used by this custom graph and cannot be initialized a second time.
    TexturePlugin.finish(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{app::SubApp, asset::RenderAssetUsages};

    #[test]
    fn startup_inventory_rejects_missing_duplicate_and_added_initializers() {
        let screenshot = TypeId::of::<Image>();
        let other = TypeId::of::<Mesh>();
        assert!(validate_startup(&[other, screenshot], screenshot).is_ok());
        assert!(validate_startup(&[screenshot], screenshot).is_err());
        assert!(validate_startup(&[screenshot, screenshot], screenshot).is_err());
        assert!(validate_startup(&[other, other], screenshot).is_err());
        assert!(validate_startup(&[other, screenshot, TypeId::of::<u8>()], screenshot).is_err());
    }

    #[test]
    fn native_startup_keeps_only_the_world_owned_pipeline_initializer() {
        let mut schedule = native_startup();
        let mut world = World::new();
        schedule.initialize(&mut world).unwrap();
        assert_eq!(schedule.systems().unwrap().count(), 1);
        // Initialization registers accesses only: it never executes a function
        // or creates any GPU resource, even without a RenderDevice.
        assert!(!world.contains_resource::<ScreenshotToScreenPipeline>());
    }

    #[test]
    fn unaudited_startup_is_preserved_on_rejection_and_never_runs() {
        fn unexpected() {
            panic!("Startup inspection must not run systems");
        }
        let mut app = App::new();
        let mut render = SubApp::new();
        render.add_schedule(Schedule::new(RenderStartup));
        render.add_systems(RenderStartup, unexpected);
        app.insert_sub_app(RenderApp, render);
        assert!(install_startup(&mut app).unwrap_err().contains("Unaudited"));
        let schedule = app.sub_app(RenderApp).get_schedule(RenderStartup).unwrap();
        assert_eq!(schedule.systems_len(), 1);
    }

    #[test]
    fn repeated_retirement_preserves_cpu_handles_and_the_original_journal() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<crate::gpu_publication::Queue>();
        app.init_resource::<ManualTextureViews>();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_millis(1234));
        app.insert_resource(time);
        let image = Image::new_fill(
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            wgpu::TextureDimension::D2,
            &[31, 63, 127, 255],
            wgpu::TextureFormat::Rgba8Unorm,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        let image_handle = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(image.clone());
        let mesh_handle = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::new(
                wgpu::PrimitiveTopology::TriangleList,
                RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
            ));
        let entity = app.world_mut().spawn_empty().id();
        crate::gpu_publication::mark_domains(
            app.world_mut(),
            entity,
            crate::gpu_publication::Domains::TEXTURE,
        );
        let pending = app
            .world()
            .resource::<crate::gpu_publication::Queue>()
            .pending_publication(entity);
        let mut render = SubApp::new();
        render.init_resource::<RenderAssets<GpuImage>>();
        render.init_resource::<RenderAssets<RenderMesh>>();
        render.init_resource::<TextureCache>();
        render.init_resource::<ManualTextureViews>();
        let mut extracted = ExtractedAssets::<GpuImage>::default();
        extracted.extracted.push((image_handle.id(), image));
        extracted.modified.insert(image_handle.id());
        render.insert_resource(extracted);
        render.insert_resource(IndirectParametersBuffers::new(true));
        let mut draw_state = crate::draw_state([800, 600]);
        draw_state.gpu_generation = 6;
        draw_state
            .frames
            .store(37, std::sync::atomic::Ordering::Relaxed);
        render.insert_resource(draw_state);
        app.insert_sub_app(RenderApp, render);
        let main_world = app.world().id();
        let render_world = app.sub_app(RenderApp).world().id();

        for attempt in 0..2 {
            if attempt != 0 {
                // A rejected replacement may have reinstalled a partial Bevy
                // preparation inventory. Roll it back in the SAME worlds.
                let render = app.sub_app_mut(RenderApp).world_mut();
                render.insert_resource(RenderAssets::<GpuImage>::default());
                render.insert_resource(RenderAssets::<RenderMesh>::default());
                render.insert_resource(TextureCache::default());
                render.insert_resource(ManualTextureViews::default());
            }
            retire(&mut app);
            let world = app.world();
            assert_eq!(world.id(), main_world);
            assert_eq!(
                world.resource::<Time>().elapsed(),
                std::time::Duration::from_millis(1234)
            );
            assert!(world.get_entity(entity).is_ok());
            assert_eq!(
                world
                    .resource::<Assets<Image>>()
                    .get(&image_handle)
                    .unwrap()
                    .data
                    .as_deref(),
                Some(&[31, 63, 127, 255][..])
            );
            assert!(world.resource::<Assets<Mesh>>().contains(mesh_handle.id()));
            assert_eq!(
                world
                    .resource::<crate::gpu_publication::Queue>()
                    .pending_publication(entity),
                pending
            );
            assert!(!world.contains_resource::<ManualTextureViews>());
            let render = app.sub_app(RenderApp).world();
            assert_eq!(render.id(), render_world);
            let state = render.resource::<crate::DrawState>();
            assert_eq!(state.gpu_generation, 6);
            assert_eq!(state.frames.load(std::sync::atomic::Ordering::Relaxed), 37);
            assert!(!render.contains_resource::<RenderAssets<GpuImage>>());
            assert!(!render.contains_resource::<RenderAssets<RenderMesh>>());
            assert!(!render.contains_resource::<TextureCache>());
            assert!(!render.contains_resource::<ManualTextureViews>());
            let extracted = render.resource::<ExtractedAssets<GpuImage>>();
            assert!(extracted.extracted.is_empty());
            assert!(extracted.modified.is_empty());
            assert!(
                render
                    .resource::<IndirectParametersBuffers>()
                    .allow_copies_from_indirect_parameter_buffers
            );
        }
        app.remove_sub_app(RenderApp);
        retire(&mut app); // disposal after loss has no graphics sub-app to visit
        assert!(app
            .world()
            .resource::<Assets<Image>>()
            .contains(image_handle.id()));
    }
}

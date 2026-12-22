use crate::*;
use bevy::prelude::*;
use bevy::render::{
    renderer::{RenderDevice, RenderQueue},
    RenderApp,
};

impl BevyRenderer {
    /// Counts attributable to the local vehicle in the actual prepared Render
    /// World after port_frame, alongside the visible authored booster mounts.
    pub fn race_vehicle_evidence(&self, view: u32) -> Result<String, RuntimeError> {
        let app = self.app.as_ref().ok_or_else(|| RuntimeError::message("Renderer disposed"))?.app()?;
        let world = app.world();
        let model = world_scene::get_model(world, view)
            .ok_or_else(|| RuntimeError::message("Stale race vehicle view"))?;
        let render = app.sub_app(RenderApp).world();
        let gpu = render.try_query::<&world_gpu::GpuWorld>()
            .and_then(|mut query| query.iter(render).find(|gpu| gpu.view == view && gpu.revision == model.view.revision))
            .ok_or_else(|| RuntimeError::message("Missing submitted race vehicle view"))?;
        let shadow = model.instance.race_shadow.map_or(0, |shadow| gpu.submitted_indices(shadow.draw));
        let mut drift = [0; 6];
        let mut booster_sources = Vec::new();
        let actor = world_scene::actor(world, view, 0)?;
        if let Some(fx) = &model.instance.race_fx {
            drift = fx.surface_draws().map(|(_, draw)| gpu.submitted_indices(draw));
            for (source, node, kind, head) in fx.booster_bindings() {
                let resident = &model.instance.sources[source];
                let (draws, indices) = model.instance.draws.iter().enumerate()
                    .filter(|(_, draw)| draw.source.scene() == Some(source))
                    .map(|(draw, _)| gpu.submitted_indices(draw))
                    .filter(|&count| count > 0)
                    .fold((0, 0), |(draws, indices), count| (draws + 1, indices + count));
                booster_sources.push(serde_json::json!({
                    "kind": kind, "z7Head": head, "node": node, "anchorVisible": actor.visible[node],
                    "visible": resident.visible, "draws": draws, "indices": indices,
                }));
            }
        }
        let wind = world_scene::local_wind_draw(model.instance).map(|draw| gpu.submitted_indices(draw));
        let blur = gpu.blur.as_ref().map(|blur| blur.plan.iter().map(|&(_, opacity)| opacity).collect::<Vec<_>>());
        Ok(serde_json::json!({
            "shadowIndices": shadow, "driftIndices": drift, "boosters": booster_sources,
            "zetAirIndices": wind, "boostBlurOpacity": blur,
            "vehicleFX": world_scene::local_vehicle_evidence(model.instance, |draw| gpu.submitted_indices(draw)),
            "kartAnimationSlot": actor.kart_animation_slot(),
            "camera": model.instance.race_camera_frame.evidence(),
            "items": world_scene::item::evidence(&model, |draw| gpu.submitted_indices(draw)),
            "trackEvents": world_scene::event_evidence(model.instance, |draw| gpu.submitted_indices(draw)),
            "environmentIndices": world_scene::effects_owner::environment_evidence(model.instance, |draw| gpu.submitted_indices(draw)),
            "environmentFactors": world_scene::effects_owner::environment_factors(world, model.instance),
        }).to_string())
    }

    pub fn view_owned_race_resources(&self, view: u32) -> Result<(Vec<u32>, Vec<u32>), RuntimeError> {
        let app = self.app.as_ref().ok_or_else(|| RuntimeError::message("Renderer disposed"))?.app()?;
        let model = world_scene::get_model(app.world(), view)
            .ok_or_else(|| RuntimeError::message("Stale scene view"))?;
        Ok((model.instance.owned_scenes.clone(), model.instance.owned_effects.clone()))
    }

    pub fn view_release_verified(&self, view: u32, scenes: &[u32], effects: &[u32]) -> Result<bool, RuntimeError> {
        let app = self.app.as_ref().ok_or_else(|| RuntimeError::message("Renderer disposed"))?.app()?;
        let render = app.sub_app(RenderApp).world();
        let gpu_remaining = render.try_query::<&world_gpu::GpuWorld>()
            .is_some_and(|mut query| query.iter(render).any(|gpu| gpu.view == view));
        Ok(!gpu_remaining && world_scene::get_model(app.world(), view).is_none()
            && effects.iter().all(|&id| !crate::process_fx::contains_owner(app.world(), id))
            && scenes.iter().all(|&id| openkart_simulation::app_runtime::scenes::matrix(app.world(), id, 0).is_none()))
    }

    pub fn port_images_released(&mut self, images: &[u32]) -> Result<bool, RuntimeError> {
        if let Some(recipe) = &self.restore_recipe {
            return Ok(recipe.images_released(images));
        }
        self.with_port(|port, _, _| Ok(port.images_released(images)))
    }

    pub fn resident_owner_stats(&mut self) -> Result<Vec<f64>, RuntimeError> {
        let world_guard = self.diagnostic_world()?;
        let world = &*world_guard;
        let mut out = crate::replay_runtime::stats(world);
        out.extend(crate::race_modes::stats(world));
        out.extend(crate::race_modes::detail_stats(world));
        out.extend(crate::race_lifecycle::closed::resident_stats(world));
        out.extend(crate::ui_completion::stats(world));
        out.extend(crate::ui_tree::stats(world));
        out.extend(crate::camera_owner::stats(world));
        out.push(crate::spatial_audio::count(world) as f64);
        out.push(crate::process_fx::count(world) as f64);
        out.extend(crate::ui_widgets::stats(world));
        Ok(out)
    }
    /// Explicit heavyweight HUD-content collection. This does not change frame
    /// execution, generation checks or publication/ACK behavior.
    pub fn scene_evidence_capture(&self, enabled: bool) -> Result<(), RuntimeError> {
        let app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app()?;
        app.sub_app(RenderApp)
            .world()
            .resource::<native_scene_graph::Evidence>()
            .capture_content(enabled);
        Ok(())
    }
    /// Bounded owner evidence from the actual Render World, never a frame timer.
    pub fn scene_resource_stats(&self) -> Result<String, RuntimeError> {
        let app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app()?;
        let render = app.sub_app(RenderApp).world();
        let state = render.resource::<DrawState>();
        let assets = state.scene_assets.stats(render);
        let mut views = render
            .try_query::<&world_gpu::GpuWorld>()
            .map_or_else(Vec::new, |mut query| query.iter(render).collect());
        views.sort_unstable_by_key(|gpu| gpu.view);
        let adapter = render.get_resource::<bevy::render::renderer::RenderAdapterInfo>();
        serde_json::to_string(&serde_json::json!({"schemaGpu":1,"gpuGeneration":state.gpu_generation,
            "adapter":adapter.map(|info| serde_json::json!({"name":info.name,"backend":format!("{:?}",info.backend)})),
            "surface":{"width":self.config.width,"height":self.config.height,"configurations":self.surface_configurations+self.recoveries as u64},
            "sceneCapacity":world_scene::capacity_stats(app.world()),
            "residentViews":views.len(),"assets":assets,
            "deviceAssets":assets["deviceAssets"],
            "preparedViews":views.into_iter().map(world_gpu::GpuWorld::architecture_stats).collect::<Vec<_>>(),
            "attachments":render.get_resource::<render_port::Port>().map(|port|port.attachment_stats()),
            "gpuOwnership":{"retired":self.restore_recipe.is_some(),"surface":self.surface.is_some(),
                "renderDevice":render.contains_resource::<RenderDevice>(),"renderQueue":render.contains_resource::<RenderQueue>(),
                "port":render.contains_resource::<render_port::Port>(),
                "meshAllocator":render.contains_resource::<bevy::render::mesh::allocator::MeshAllocator>(),
                "imageAssets":render.get_resource::<bevy::render::render_asset::RenderAssets<bevy::render::texture::GpuImage>>().map_or(0,|images|images.iter().count()),
                "meshAssets":render.get_resource::<bevy::render::render_asset::RenderAssets<bevy::render::mesh::RenderMesh>>().map_or(0,|meshes|meshes.iter().count()),
                "recoveries":self.recoveries},
            "panels":panel_scene::stats(app.world()),
            "followCameras":world_scene::follow_stats(app.world()),
            "extraction":render.resource::<world_scene::ExtractedViews>().stats(),
            "nativeSceneBevy":render.resource::<native_scene_graph::Evidence>().snapshot(assets["prepared"].clone())}))
            .map_err(|_| RuntimeError::message("Scene owner diagnostics encoding"))
    }
    pub fn ecs_phase_stats(&mut self) -> Result<String, RuntimeError> {
        Ok(engine_schedule::stats(&*self.diagnostic_world()?))
    }
    pub fn ecs_store_stats(&mut self) -> Result<String, RuntimeError> {
        let mut world_guard = self.diagnostic_world()?;
        let world = &mut *world_guard;
        let animation = actor_animation_owner::stats(world);
        let entities = world.entities().len();
        let scenes = world
            .query::<&openkart_simulation::app_runtime::SceneColumns>()
            .iter(&world)
            .count();
        let models = world.query::<&world_scene::Model>().iter(&world).count();
        let actors = world.query::<&actor_model::Actor>().iter(&world).count();
        let scene_assets = world
            .query::<&world_scene::SceneAssets>()
            .iter(&world)
            .count();
        let scene_instances = world
            .query::<&world_scene::SceneInstance>()
            .iter(&world)
            .count();
        let view_packets = world
            .query::<&world_scene::ViewPacket>()
            .iter(&world)
            .count();
        let complete_views = world
            .query::<(
                &world_scene::Model,
                &world_scene::SceneAssets,
                &world_scene::SceneInstance,
                &world_scene::ViewPacket,
            )>()
            .iter(&world)
            .count();
        Ok(serde_json::json!({"schema":2,"entities":entities,"scenes":scenes,"models":models,"actors":actors,"sceneAssets":scene_assets,"sceneInstances":scene_instances,"viewPackets":view_packets,"completeViews":complete_views,"sceneNodeMetadataEntities":0,
          "aiActors":world.query::<&race_ai::AiActor>().iter(&world).count(),"scenarioActors":world.query::<&scenario_ai::ScenarioActor>().iter(&world).count(),
          "persistentPhysicsRoots":openkart_simulation::app_runtime::physics::root_count(&world),"persistentTrackRoots":openkart_simulation::app_runtime::route::root_count(&world),
          "transitions":animation[0],"pets":animation[1],"animationBanks":asset_core_scene::bank::debug_stats(world),
          "poseCollectorResources":u32::from(world.contains_resource::<actor_model::PoseCollector>()),"publication":gpu_publication::stats(&world)}).to_string())
    }
    pub fn ecs_tail_stats(&mut self) -> Result<String, RuntimeError> {
        self.ecs_store_stats()
    }
}

#[cfg(feature = "diagnostics")]
impl BevyRenderer {
    pub fn diagnostics_enable(&mut self, enabled: bool) {
        diagnostics::enable(enabled);
    }
    pub fn race_automation_teleport(
        &mut self,
        session: u32,
        race: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        race_automation::teleport(&mut *self.main_world()?, session, race, values)
    }
    pub fn diagnostics_read(&self) -> Vec<f64> {
        diagnostics::read()
    }
    pub fn diagnostics_labels(&self) -> String {
        serde_json::to_string(diagnostics::LABELS.as_slice()).expect("Static diagnostic labels")
    }
    pub fn diagnostics_counters(&self) -> String {
        diagnostics::counters()
    }
    pub fn diagnostics_world_size(&self) -> u32 {
        std::mem::size_of::<World>() as u32
    }
    /// Actual Main/Render schedules without acquiring or drawing a surface.
    pub fn diagnostics_update(&mut self, mode: u32) -> Result<(), RuntimeError> {
        let mut app = self
            .app
            .as_ref()
            .ok_or_else(|| RuntimeError::message("Renderer disposed"))?
            .app_mut()?;
        match mode {
            0 => simulation::update_actors(app.world_mut())?,
            1 => app.main_mut().update(),
            2 => {
                app.world_mut()
                    .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                        std::time::Duration::ZERO,
                    ));
                app.update();
            }
            _ => return Err(RuntimeError::message("Unknown diagnostic update")),
        }
        Ok(())
    }
    /// Compare the same original kernel/packed command with one scope per call
    /// or a scope shared by the loop. Both controls validate the session once
    /// before looping, retaining per-batch format checks and original kernels.
    /// This grouping ablation excludes per-call host/glue/session validation and
    /// must not be interpreted as isolating any one of those costs.
    pub fn diagnostics_core(
        &mut self,
        session: u32,
        mode: u32,
        op: u32,
        iterations: u32,
    ) -> Result<f64, RuntimeError> {
        use openkart_simulation::app_runtime as core;
        if iterations == 0 || iterations > 10000 {
            return Err(RuntimeError::message("Diagnostic iteration budget"));
        }
        let mut world_guard = self.main_world()?;
        let world = &mut *world_guard;
        simulation::validate(world, session)?;
        let ops = [op];
        let args = if mode >= 2 { &[8.][..] } else { &[][..] };
        let mut sum = 0.;
        match mode {
            0 | 2 => {
                for _ in 0..iterations {
                    sum +=
                        core::batch_in_world(world, &ops, args).map_err(RuntimeError::message)?[0];
                }
            }
            1 | 3 => {
                sum = core::repeat_command_in_world(world, op, args, iterations)
                    .map_err(RuntimeError::message)?;
            }
            4 => {
                for _ in 0..iterations {
                    sum += f64::from(core::road_rays(world, 8));
                }
            }
            _ => return Err(RuntimeError::message("Unknown diagnostic core mode")),
        }
        Ok(sum)
    }
}

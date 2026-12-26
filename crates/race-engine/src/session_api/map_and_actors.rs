use crate::*;
use bevy::render::RenderApp;

impl BevyRenderer {
    pub fn map_story_fleet(&mut self, view: u32, id: u32, time: u32) -> Result<(), RuntimeError> {
        self.map_story_fleet_result(view, id, time, Vec::new())
    }

    pub fn map_story_fleet_result(
        &mut self,
        view: u32,
        id: u32,
        time: u32,
        rider_results: Vec<(u32, openkart_race_hud::finish::FinishOutcome)>,
    ) -> Result<(), RuntimeError> {
        let mut world = self.main_world()?;
        let model = world_scene::get_model_mut(&mut world, view)
            .ok_or_else(|| RuntimeError::message("missing story view"))?;
        let participants = model
            .instance
            .participants
            .as_mut()
            .ok_or_else(|| RuntimeError::message("missing story actors"))?;
        if participants.story.map(|s| s.0) != Some(id) {
            participants.pending_results.clear();
        }
        participants.story = Some((id, time));
        participants.pending_results.extend(rider_results);
        Ok(())
    }
    pub fn map_story_placements(
        &mut self,
        view: u32,
        rows: &[openkart_simulation::race_driver::ScenePlacement],
    ) -> Result<(), RuntimeError> {
        world_scene::apply_scene_placements(&mut *self.main_world()?, view, rows)
    }
    /// Override the texture scalar on this item instance alone, after sampling
    /// its authored material. Other instances may share the decoded asset.
    pub fn map_item_alpha(
        &mut self,
        view: u32,
        scene: u32,
        alpha: f32,
    ) -> Result<(), RuntimeError> {
        if !(0.0..=1.0).contains(&alpha) {
            return Err(RuntimeError::message("invalid item alpha"));
        }
        let mut world = self.main_world()?;
        let model = world_scene::get_model_mut(&mut world, view)
            .ok_or_else(|| RuntimeError::message("missing item view"))?;
        let source = model
            .instance
            .sources
            .iter()
            .position(|s| s.scene == scene && !s.retired)
            .ok_or_else(|| RuntimeError::message("missing item scene"))?;
        for (index, draw) in model.instance.draws.iter().enumerate() {
            if draw.source.scene() == Some(source) {
                model.instance.presentation_materials.set_override(
                    index,
                    crate::presentation_materials::MaterialOverride {
                        alpha: Some(alpha),
                        ..Default::default()
                    },
                );
            }
        }
        Ok(())
    }
    pub fn map_item_outline(
        &mut self,
        view: u32,
        scene: u32,
        node: &str,
        center: Option<u32>,
    ) -> Result<(), RuntimeError> {
        self.map_item_node_outline(view, scene, node, None, center)
    }
    /// Select an optional direct child in authored order, including unnamed geometry.
    pub fn map_item_node_outline(
        &mut self,
        view: u32,
        scene: u32,
        node: &str,
        child: Option<usize>,
        center: Option<u32>,
    ) -> Result<(), RuntimeError> {
        world_scene::preparation::run(&mut *self.main_world()?, view, |model, scenes| {
            if let Some(bank) = model
                .instance
                .sources
                .iter()
                .find(|s| s.scene == scene && !s.retired)
                .and_then(|s| s.bank.as_ref())
            {
                bank.item_outline(&mut scenes.banks, node, child, center)?;
            }
            Ok(())
        })
        .map_err(world_scene::error)
    }
    pub fn map_balloon_item(
        &mut self,
        view: u32,
        actor: u32,
        state: u32,
        time: f64,
    ) -> Result<(), RuntimeError> {
        world_scene::actor_balloon_item(&mut *self.main_world()?, view, actor, state, time)
    }
    pub fn map_kart_command(
        &mut self,
        view: u32,
        actor: u32,
        kart: u32,
        op: u32,
        state: u32,
        time: u32,
        duration: u32,
    ) -> Result<bool, RuntimeError> {
        world_scene::actor_kart_control(
            &mut *self.main_world()?,
            view,
            actor,
            kart,
            op,
            state,
            time,
            duration,
        )
    }
    pub fn map_kart_practice_restore(
        &mut self,
        view: u32,
        actor: u32,
        kart: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::actor_mut(&mut *self.main_world()?, view, actor as usize)?
            .restore_kart_practice(kart as usize, values)
            .map_err(world_scene::error)
    }
    pub fn map_linked_command(
        &mut self,
        view: u32,
        actor: u32,
        op: u32,
        mode: i32,
    ) -> Result<(), RuntimeError> {
        world_scene::actor_linked_control(&mut *self.main_world()?, view, actor, op, mode)
    }
    pub fn map_flag_sources(&mut self, view: u32, config: &str) -> Result<(), RuntimeError> {
        world_scene::flag_sources(&mut *self.main_world()?, view, config)
    }
    pub fn map_flag_snapshot(&mut self, view: u32, snapshot: &str) -> Result<bool, RuntimeError> {
        world_scene::flag_snapshot(&mut *self.main_world()?, view, snapshot)
    }
    /// Stage the complete display sample for a race, primary driver first.
    pub fn map_race_projection(
        &mut self,
        view: u32,
        frames: &[crate::RolloutFrame],
        step: u32,
        observer: Option<openkart_race_hud::presentation::ObserverView>,
    ) -> Result<(), RuntimeError> {
        world_scene::participants_owner::project(
            &mut *self.main_world()?,
            view,
            frames,
            step,
            observer,
        )
    }

    pub fn map_race_participants(
        &mut self,
        view: u32,
        race: u32,
        drivers: &[u32],
        others: &[u32],
    ) -> Result<(), RuntimeError> {
        world_scene::participants_owner::race_participants(
            &mut *self.main_world()?,
            view,
            race,
            drivers,
            others,
        )
    }
    pub fn map_participants(
        &mut self,
        view: u32,
        bindings: &[u32],
        effects: &[f64],
        source: &str,
    ) -> Result<(), RuntimeError> {
        world_scene::participants(&mut *self.main_world()?, view, bindings, effects, source)
    }
    pub fn map_project(
        &mut self,
        view: u32,
        parent: u32,
        camera: &[f64],
        viewport: &[f64],
        outlines: bool,
    ) -> Result<f64, RuntimeError> {
        world_scene::preparation::project_world(
            &mut *self.main_world()?,
            view,
            parent,
            camera,
            viewport,
            outlines,
        )
    }
    pub fn map_participant_prepare(
        &mut self,
        view: u32,
        time: f64,
        camera: &[f64],
        viewport: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::participant_prepare(&mut *self.main_world()?, view, time, camera, viewport)
    }
    pub fn map_vehicle_sources(&mut self, view: u32, source: &str) -> Result<(), RuntimeError> {
        world_scene::vehicle_sources(&mut *self.main_world()?, view, source)
    }
    pub fn map_blur(
        &mut self,
        view: u32,
        textures: &[u32],
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::blur(&mut *self.main_world()?, view, textures, values)
    }
    pub fn map_drift_pbr(&mut self, view: u32, config: &str) -> Result<(), RuntimeError> {
        world_scene::drift_pbr(&mut *self.main_world()?, view, config)
    }
    pub fn map_event_sources(
        &mut self,
        view: u32,
        owner: u32,
        bindings: &[u32],
    ) -> Result<(), RuntimeError> {
        world_scene::event_sources(&mut *self.main_world()?, view, owner, bindings)
    }
    pub fn map_effects(
        &mut self,
        view: u32,
        ids: &[u32],
        bindings: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::effects(&mut *self.main_world()?, view, ids, bindings)
    }
    pub fn map_camera_owner(&mut self, view: u32, owner: u32) -> Result<(), RuntimeError> {
        world_scene::camera_owner(&mut *self.main_world()?, view, owner)
    }
    pub fn map_preview_setup(&mut self, view: u32, shadow: &[f64]) -> Result<(), RuntimeError> {
        world_scene::preview_setup(&mut *self.main_world()?, view, shadow)
    }
    /// Independently placed actors and authored world/sky share one UI panel.
    /// Portrait setup remains restricted to its single-actor/shadow contract.
    pub fn map_world_panel_setup(&mut self, view: u32) -> Result<(), RuntimeError> {
        world_scene::world_panel_setup(&mut *self.main_world()?, view)
    }

    pub fn map_actor_presentation(
        &mut self,
        view: u32,
        actor: u32,
        node: u32,
        profile: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::actor_mut(&mut *self.main_world()?, view, actor as usize)?
            .presentation_command(node as usize, profile)
            .map_err(world_scene::error)
    }
    /// Transient outline layer on the mounted kart and its riders.
    pub fn map_driver_outline(
        &mut self,
        view: u32,
        actor: u32,
        center: Option<u32>,
    ) -> Result<(), RuntimeError> {
        world_scene::actor_mut(&mut *self.main_world()?, view, actor as usize)?
            .presentation
            .driver_outline(center);
        Ok(())
    }
    pub fn map_outline_settings(
        &mut self,
        view: u32,
        enabled: bool,
        style: u32,
    ) -> Result<(), RuntimeError> {
        if style > 1 {
            return Err(world_scene::error("Invalid outline style"));
        }
        world_scene::with_model(&mut *self.main_world()?, view, |model, _| {
            model.instance.outline_settings =
                crate::presentation_state::OutlineSettings { enabled, style };
            Ok(())
        })
    }
    pub fn map_actor_control(
        &mut self,
        view: u32,
        actor: u32,
        character: u32,
        op: u32,
        state: u32,
    ) -> Result<(), RuntimeError> {
        world_scene::actor_control(&mut *self.main_world()?, view, actor, character, op, state)
    }
    pub fn map_raw_actor(
        &mut self,
        view: u32,
        assets: &[u32],
        bindings: &[f64],
        config: &str,
    ) -> Result<u32, RuntimeError> {
        actor_asset::upload(&mut *self.main_world()?, view, assets, bindings, config)
    }
    pub fn map_raw_source(
        &mut self,
        view: u32,
        asset: &asset_resources::ResourceAsset,
        parent: &[f64],
        bindings: &[f64],
    ) -> Result<u32, RuntimeError> {
        world_scene::raw_source(&mut *self.main_world()?, view, asset, parent, bindings)
    }
    /// Admit a race item, including its optional authored screen-space camera.
    /// Visibility and restart timestamps are supplied by the item placements.
    pub fn map_item_source(
        &mut self,
        view: u32,
        asset: &asset_resources::ResourceAsset,
        parent: &[f64],
        bindings: &[f64],
    ) -> Result<u32, RuntimeError> {
        world_scene::asset::item_source(&mut *self.main_world()?, view, asset, parent, bindings)
    }

    /// Late scene admission keeps authored callbacks in the resident bank and
    /// actor draw identities in the same globally sorted race view.
    pub fn map_live_source(
        &mut self,
        view: u32,
        asset: &asset_resources::ResourceAsset,
        parent: &[f64],
        bindings: &[f64],
    ) -> Result<u32, RuntimeError> {
        world_scene::live_source(&mut *self.main_world()?, view, asset, parent, bindings)
    }
    pub fn map_live_texture(
        &mut self,
        view: u32,
        layout: &[u32],
        bytes: &[u8],
    ) -> Result<u32, RuntimeError> {
        let world = &mut *self.main_world()?;
        let session = world_scene::model(world, view)?.session;
        simulation::validate(world, session)?;
        let mut model = world_scene::model_mut(world, view)?;
        if model.instance.role.projection_parent().is_some() {
            return Err(world_scene::error(
                "Projection view cannot admit live textures",
            ));
        }
        let id = world_scene::texture(&mut model, layout, bytes).map_err(world_scene::error)?;
        model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
        Ok(id)
    }
    pub fn map_live_sources(&mut self, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
        world_scene::live_sources(&mut *self.main_world()?, view, values)
    }
    pub fn map_classic_prepare(
        &mut self,
        view: u32,
        time: f64,
        scene: u32,
        node: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::classic_prepare(&mut *self.main_world()?, view, time, scene, node, values)
    }
    pub fn map_attachments(&mut self, view: u32, bindings: &[u32]) -> Result<(), RuntimeError> {
        if bindings.first() == Some(&actor_native_topology::ATTACH) {
            return actor_native_topology::attach_wire(&mut *self.main_world()?, view, bindings);
        }
        world_scene::attachments(&mut *self.main_world()?, view, bindings)
    }
    pub fn map_preview_fx(&mut self, view: u32, config: &str) -> Result<(), RuntimeError> {
        world_scene::preview_fx(&mut *self.main_world()?, view, config)
    }
    pub fn map_preview_fx_command(
        &mut self,
        view: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::preview_fx_command(&mut *self.main_world()?, view, op, values)
    }
    pub fn map_magnet_sources(
        &mut self,
        view: u32,
        owner: u32,
        models: &str,
    ) -> Result<(), RuntimeError> {
        world_scene::magnet_sources(&mut *self.main_world()?, view, owner, models)
    }
    pub fn map_magnet_overlay(
        &mut self,
        view: u32,
        owner: u32,
        bindings: &[u32],
    ) -> Result<(), RuntimeError> {
        world_scene::magnet_overlay(&mut *self.main_world()?, view, owner, bindings)
    }
    pub fn map_magnet_prepare(&mut self, view: u32, time: f64) -> Result<(), RuntimeError> {
        world_scene::magnet_prepare(&mut *self.main_world()?, view, time)
    }
    pub fn map_actor(&mut self, view: u32, data: &[f64]) -> Result<u32, RuntimeError> {
        if data.len() > 4_000_000 {
            return Err(world_scene::error("Actor packet budget"));
        }
        let mut world_guard = self.main_world()?;
        let world = &mut *world_guard;
        let actor = world_scene::with_model(world, view, |m, animations| {
            actor_model::validate_actor_admission(m.instance.actors.len(), m.view.sealed)?;
            let before = m.instance.draws.len();
            let flags: Vec<_> = m
                .instance
                .geometries
                .iter()
                .map(|g| {
                    (
                        g.dynamic,
                        g.vertex_capacity,
                        g.index_capacity,
                        g.skin.clone(),
                        g.unculled_indices.clone(),
                    )
                })
                .collect();
            let mut r = actor_math::Reader { data, at: 0 };
            let parsed = actor_model::Actor::read(m, &mut r, animations).and_then(|actor| {
                if r.at != data.len() {
                    return Err("Trailing actor packet");
                }
                let sun_shadows = m
                    .instance
                    .drift_pbr
                    .as_ref()
                    .is_some_and(|config| config.shadow_radius > 0.5);
                if m.instance
                    .geometries
                    .iter()
                    .map(|g| g.gpu_capacity_bytes(sun_shadows))
                    .sum::<usize>()
                    > 256 * 1024 * 1024
                {
                    return Err("Actor GPU capacity budget");
                }
                Ok(actor)
            });
            match parsed {
                Ok(actor) => Ok(actor),
                Err(error) => {
                    m.instance.draws.truncate(before);
                    for (g, (d, v, i, skin, unculled)) in
                        m.instance.geometries.iter_mut().zip(flags)
                    {
                        g.dynamic = d;
                        g.skin = skin;
                        g.unculled_indices = unculled;
                        g.vertex_capacity = v;
                        g.index_capacity = i;
                    }
                    Err(error)
                }
            }
        })?;
        world_scene::append_actor(world, view, actor)
    }
    pub fn map_actor_state(
        &mut self,
        view: u32,
        actor: u32,
        kind: u32,
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::preparation::actor_state(&mut *self.main_world()?, view, actor, kind)
    }
    pub fn map_geometry_state(
        &mut self,
        view: u32,
        geometry: u32,
        kind: u32,
    ) -> Result<Vec<f64>, RuntimeError> {
        let mut world_guard = self.main_world()?;
        let g = world_scene::get_model(&mut *world_guard, view)
            .and_then(|m| m.instance.geometries.get(geometry as usize))
            .ok_or_else(|| world_scene::error("Stale actor geometry"))?;
        Ok(match kind {
            0 => g.vertices.iter().map(|v| *v as f64).collect(),
            1 => g.normals.iter().map(|v| *v as f64).collect(),
            2 => g.indices.iter().map(|v| *v as f64).collect(),
            _ => return Err(world_scene::error("Geometry snapshot kind")),
        })
    }
    pub fn map_toon(&mut self, view: u32, texture: u32) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            if texture as usize >= m.assets.textures.len() {
                return Err("Toon texture index");
            }
            m.instance.toon_texture = Some(texture as usize);
            Ok(())
        })
    }
    /// The rendering consumer reads the numerical owner in this same Main World.
    pub fn map_kart_prepare(
        &mut self,
        view: u32,
        time: u32,
        packet: &[f64],
        external: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::view_prepare::kart_prepare(
            &mut *self.main_world()?,
            view,
            time,
            packet,
            external,
        )
    }
    pub fn map_race_camera(&mut self, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
        world_scene::view_prepare::race_camera(&mut *self.main_world()?, view, values)
    }
    pub fn map_native_prepare(
        &mut self,
        view: u32,
        time: u32,
        viewport: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::view_prepare::native_prepare(&mut *self.main_world()?, view, time, viewport)
    }
    /// Presentation observation only. Session/camera authority stays inside the
    /// successful native preparation; no host matrix/actor mirrors are needed.
    /// The shared entry uses `time` for both animation and reset visibility;
    /// hosts with a separate world clock call the simulation-time variant.
    pub fn map_native_view_prepare(
        &mut self,
        view: u32,
        time: u32,
        viewport: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::view_prepare::native_view_prepare(
            &mut *self.main_world()?,
            view,
            time,
            viewport,
        )
    }
    /// Prepare a view whose world/animation clock differs from the accepted
    /// effective simulation clock used for reset visibility and item placements.
    pub fn map_native_view_prepare_with_simulation_time(
        &mut self,
        view: u32,
        time: u32,
        simulation_time: u32,
        viewport: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::view_prepare::native_view_prepare_with_simulation_time(
            &mut *self.main_world()?,
            view,
            time,
            simulation_time,
            viewport,
        )
    }
    /// Same single view preparation as the simulation-time path, exposing
    /// its actual camera for the item reticle only while the driver is aiming.
    pub fn map_native_item_prepare(
        &mut self,
        view: u32,
        time: u32,
        simulation_time: u32,
        viewport: &[f64],
    ) -> Result<([f64; 16], [f64; 16]), RuntimeError> {
        let packet = world_scene::view_prepare::native_prepare_with_simulation_time(
            &mut *self.main_world()?,
            view,
            time,
            simulation_time,
            viewport,
        )?;
        let camera =
            crate::view_frame::ViewCamera::decode(&packet[..53]).map_err(RuntimeError::from)?;
        Ok((camera.view, camera.projection))
    }
    pub fn map_race_camera_restore(
        &mut self,
        view: u32,
        camera: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::view_prepare::race_camera_restore(&mut *self.main_world()?, view, camera)
    }
    /// Archived display sampling never enters the live Session's simulation,
    /// follow camera filters or consumable gameplay event path.
    pub fn map_race_sample_prepare(
        &mut self,
        view: u32,
        time: f64,
        sample: &[f64],
        camera: &[f64],
        viewport: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::view_prepare::race_sample_prepare(
            &mut *self.main_world()?,
            view,
            time,
            sample,
            camera,
            viewport,
        )
    }
    pub fn map_race_fx(&mut self, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
        world_scene::view_prepare::race_fx(&mut *self.main_world()?, view, values)
    }
    pub fn map_race_shadow(&mut self, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
        world_scene::view_prepare::race_shadow(&mut *self.main_world()?, view, values, 0.)
    }
    pub fn map_actor_nodes(
        &mut self,
        view: u32,
        actor: u32,
        nodes: &[u32],
    ) -> Result<Vec<f64>, RuntimeError> {
        world_scene::view_prepare::actor_nodes(&*self.main_world()?, view, actor, nodes)
    }
    pub fn map_actor_frame(
        &mut self,
        view: u32,
        time: f64,
        camera: &[f64],
        inputs: &[f64],
    ) -> Result<u32, RuntimeError> {
        self.map_actor_prepare(view, time, camera, inputs, &[256., 192.])?;
        self.frame_view(view, time)
    }
    pub fn map_actor_prepare(
        &mut self,
        view: u32,
        time: f64,
        camera: &[f64],
        inputs: &[f64],
        viewport: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::view_prepare::actor_prepare(
            &mut *self.main_world()?,
            view,
            time,
            camera,
            inputs,
            viewport,
        )
    }
    pub fn map_hud_portrait(&mut self, view: u32) -> Result<(), RuntimeError> {
        world_scene::view_prepare::hud_portrait(&mut *self.main_world()?, view)
    }
    pub fn map_hud_prepare(
        &mut self,
        view: u32,
        time: f64,
        camera: &[f64],
        inputs: &[f64],
        antialiasing: bool,
    ) -> Result<(), RuntimeError> {
        world_scene::view_prepare::hud_prepare(
            &mut *self.main_world()?,
            view,
            time,
            camera,
            inputs,
            antialiasing,
        )
    }
    pub fn map_follow_frame(
        &mut self,
        view: u32,
        time: u32,
        camera: &[f64],
        inputs: &[f64],
        surface: &str,
    ) -> Result<u32, RuntimeError> {
        self.map_follow_prepare(view, time, camera, inputs, surface, &[256., 192.])?;
        self.frame_view(view, time as f64)
    }
    pub fn map_follow_prepare(
        &mut self,
        view: u32,
        time: u32,
        camera: &[f64],
        inputs: &[f64],
        surface: &str,
        viewport: &[f64],
    ) -> Result<(), RuntimeError> {
        world_scene::view_prepare::follow_prepare(
            &mut *self.main_world()?,
            view,
            time,
            camera,
            inputs,
            surface,
            viewport,
        )
    }
    /// Match the authored world's D16 attachment without changing UI/portraits.
    pub fn map_world_depth16(&mut self, view: u32) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            if m.instance.role.is_hud_portrait() || m.instance.role.is_hud_scene() {
                return Err("World depth excludes HUD views");
            }
            m.instance.depth16 = true;
            Ok(())
        })
    }
    pub fn map_specialize_shaders(&mut self, view: u32, enabled: bool) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            m.instance.specialize_shaders = enabled;
            Ok(())
        })
    }
    /// Pre-seal render policy; edit publishes the existing cold invalidation.
    /// Disabling this retains the original kind/alpha shader specialization.
    pub fn map_specialize_fog(&mut self, view: u32, enabled: bool) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            m.instance.specialize_fog = enabled;
            Ok(())
        })
    }
    pub fn map_gpu_skin(&mut self, view: u32, enabled: bool) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            if !m.instance.actors.is_empty() {
                return Err("Skin backend must precede actor upload");
            }
            m.instance.gpu_skin = enabled;
            Ok(())
        })
    }
    pub fn map_create(&mut self, view: u32, session: u32, rgba: bool) -> Result<(), RuntimeError> {
        world_scene::create(&mut *self.main_world()?, view, session, rgba)
    }
    pub fn map_geometry(
        &mut self,
        view: u32,
        vertices: &[f32],
        indices: &[u32],
    ) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            world_scene::geometry(m, vertices, indices)
        })
    }
    pub fn map_reserve_drift_geometry(
        &mut self,
        view: u32,
        skid: bool,
    ) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |model| {
            world_scene::reserve_drift_geometry(model, skid)
        })
    }
    pub fn map_reserve_clip_geometry(
        &mut self,
        view: u32,
        effect: &str,
    ) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |model| {
            world_scene::reserve_clip_geometry(model, effect)
        })
    }
    pub fn map_reserve_balloon_geometry(&mut self, view: u32) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |model| {
            world_scene::reserve_balloon_geometry(model)
        })
    }
    pub fn map_texture(
        &mut self,
        view: u32,
        layout: &[u32],
        bytes: &[u8],
    ) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            world_scene::texture(m, layout, bytes)
        })
    }
    pub fn map_target_texture(&mut self, view: u32, image: u32) -> Result<u32, RuntimeError> {
        self.with_port(|port, _, _| {
            port.borrow_target_image(image)
                .map(|_| ())
                .map_err(str::to_owned)
        })?;
        world_scene::edit(&mut *self.main_world()?, view, |model| {
            world_scene::target_texture(model, image)
        })
    }
    pub fn map_target_rebind(
        &mut self,
        view: u32,
        slot: u32,
        image: u32,
    ) -> Result<(), RuntimeError> {
        self.with_port(|port, _, _| {
            port.borrow_target_image(image)
                .map(|_| ())
                .map_err(str::to_owned)
        })?;
        world_scene::rebind_target(&mut *self.main_world()?, view, slot, image)
    }
    pub fn map_texture_shared(
        &mut self,
        view: u32,
        source_view: u32,
        source_texture: u32,
        layout: &[u32],
        bytes: &[u8],
    ) -> Result<u32, RuntimeError> {
        world_scene::shared_texture(
            &mut *self.main_world()?,
            view,
            source_view,
            source_texture,
            layout,
            bytes,
        )
    }
    pub fn map_material(&mut self, view: u32, values: &[f64]) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            world_scene::material(m, values)
        })
    }
    pub fn map_controller(&mut self, view: u32, values: &[f64]) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            world_scene::controller(m, values)
        })
    }
    pub fn map_source(
        &mut self,
        view: u32,
        scene: u32,
        parent: &[f64],
        metadata: &[f64],
    ) -> Result<u32, RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            world_scene::source(m, scene, parent, metadata)
        })
    }
    pub fn map_animation(&mut self, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            world_scene::animation(m, values)
        })
    }
    pub fn map_draw(&mut self, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            world_scene::draw(m, values)
        })
    }
    pub fn map_fog(&mut self, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            let values = values.try_into().map_err(|_| "Invalid fog")?;
            if !crate::race_frame_presentation::RaceWorldLook::valid_fog(&values) {
                return Err("Invalid fog");
            }
            m.instance.fog = values;
            Ok(())
        })
    }
    pub fn map_command(
        &mut self,
        view: u32,
        op: u32,
        time: f64,
        arg: f64,
    ) -> Result<(), RuntimeError> {
        if !time.is_finite() || time < 0. || time > u32::MAX as f64 {
            return Err(RuntimeError::message("Invalid map playback time"));
        }
        // Original scene-prs start/freeze converts Math.trunc(time) >>> 0.
        // ReplayClock itself keeps fractional milliseconds; normalization belongs
        // to this authored animation clock, after validating the graphics ABI.
        world_scene::command(
            &mut *self.main_world()?,
            view,
            op,
            openkart_simulation::app_runtime::number_word(time),
            arg,
        )
    }
    pub fn map_frame(&mut self, view: u32, time: f64, camera: &[f64]) -> Result<u32, RuntimeError> {
        world_scene::frame(&mut *self.main_world()?, view, time, camera)?;
        self.frame_view(view, time)
    }
    pub fn map_state(&self, view: u32, kind: u32) -> Result<Vec<f64>, RuntimeError> {
        if kind == 10 {
            let app = self
                .app
                .as_ref()
                .ok_or_else(|| world_scene::error("Renderer disposed"))?
                .app()?;
            use bevy::render::sync_world::{MainEntity, RenderEntity};
            let main = app.world();
            let render = app.sub_app(RenderApp).world();
            let model = main
                .resource::<crate::views::Handles>()
                .models
                .get(&view)
                .and_then(|&owner| {
                    let entity = main.get::<RenderEntity>(owner)?.id();
                    (render.get::<MainEntity>(entity)?.id() == owner)
                        .then(|| render.get::<world_gpu::GpuWorld>(entity))
                        .flatten()
                });
            return Ok(model
                .map(|m| vec![m.view as f64, m.compressed as f64, m.fallback as f64])
                .unwrap_or_default());
        }
        world_scene::state(&mut *self.diagnostic_world()?, view, kind)
    }
    pub fn map_decode_bc(
        &self,
        kind: u32,
        w: u32,
        h: u32,
        bytes: &[u8],
    ) -> Result<Vec<u8>, RuntimeError> {
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return Err(world_scene::error("BC decode dimensions"));
        }
        world_texture::decode(bytes, w, h, kind).map_err(world_scene::error)
    }
}

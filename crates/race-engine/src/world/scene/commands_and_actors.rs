use super::*;

pub fn state(world: &mut World, view: u32, kind: u32) -> Result<Vec<f64>, RuntimeError> {
    let m = get_model(world, view).ok_or_else(|| error("Stale map"))?;
    Ok(match kind {
        0 => vec![
            m.instance.sources.len() as f64,
            m.instance.draws.len() as f64,
            m.view.order.len() as f64,
            m.instance.geometries.len() as f64,
            m.assets.textures.len() as f64,
            m.instance.materials.len() as f64,
            m.instance.math_ports as f64,
        ],
        1 => m.view.order.iter().map(|v| *v as f64).collect(),
        2 => m.view.uniforms.iter().map(|v| *v as f64).collect(),
        3 => m.instance.materials.iter().flat_map(|v| v.values).collect(),
        4 => m.view.keys.iter().map(|v| *v as f64).collect(),
        11 => m.instance.follow.snapshot.clone(),
        12 => m.instance.follow.camera.clone(),
        14 => m.instance.follow.capture_practice_state(),
        13 => m
            .instance
            .blur
            .as_ref()
            .map(|blur| blur.state())
            .unwrap_or_default(),
        _ => return Err(error("Unknown map snapshot")),
    })
}
pub fn command(
    world: &mut World,
    view: u32,
    op: u32,
    time: u32,
    arg: f64,
) -> Result<(), RuntimeError> {
    if op > 4 || !arg.is_finite() || arg < 0. || arg > u32::MAX as f64 || arg.fract() != 0. {
        return Err(error("Invalid map playback command"));
    }
    if get_model(world, view)
        .ok_or_else(|| error("Stale map"))?
        .instance
        .role
        .projection_parent()
        .is_some()
    {
        return Err(error("Projection views cannot mutate source clocks"));
    }
    let session = get_model(world, view)
        .ok_or_else(|| error("Stale map"))?
        .session;
    simulation::validate(world, session)?;
    if op == 0 {
        vehicle_fx::reset(world, view, time)?;
        effects::reset(world, view, time)?;
    }
    if op == 4 {
        let model = get_model_mut(world, view).unwrap();
        return model
            .instance
            .participants
            .as_mut()
            .ok_or_else(|| error("Unbound participant view"))?
            .visible((arg as u32) / 2, (arg as u32) & 1 != 0)
            .map_err(error);
    }
    if op == 0 {
        vehicle_owner::reset(world, view, time)?;
    }
    preparation::run(world, view, |m, scenes| {
        if op == 0 {
            m.instance.projection = None;
            m.instance.simulation_time = None;
            m.instance.race_camera_frame.clear();
            m.instance.follow.reset();
            m.instance.race_camera.reset();
            if let Some(fx) = m.instance.race_fx.as_mut() {
                fx.reset();
            }
            for fx in &mut m.instance.recorded_fx {
                fx.reset();
            }
            if let Some(participants) = m.instance.participants.as_mut() {
                participants.reset();
            }
            if let Some(blur) = m.instance.blur.as_mut() {
                blur.reset();
            }
        }
        for entity in &m.instance.actors {
            scenes
                .actors
                .get_mut(*entity)
                .map_err(|_| "Stale actor")?
                .command(
                    op,
                    time,
                    arg,
                    &mut m.instance.geometries,
                    scenes.pose,
                    &mut scenes.animations,
                )?;
        }
        for binding in &mut m.instance.morphs {
            binding.morph.command(
                op,
                time,
                arg,
                &mut m.instance.geometries[binding.morph.geometry],
            )?;
        }
        for c in &mut m.instance.controllers {
            c.command(op, time, arg)?;
        }
        for (index, source) in m.instance.sources.iter_mut().enumerate() {
            if op == 0 {
                // Retry can reuse both the resident scene and the original start time.
                source.placement_started_at = None;
            }
            if m.instance.live_sources.contains(&index) {
                continue;
            }
            source_clock(source, scenes, op, time, arg)?;
            if let Some(bank) = &source.bank {
                bank.publish_all(
                    &mut scenes.banks,
                    &mut m.instance.geometries,
                    &mut m.instance.materials,
                )?;
            }
        }
        Ok(())
    })
}

fn source_clock(
    source: &Source,
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    op: u32,
    time: u32,
    arg: f64,
) -> Result<(), &'static str> {
    if source.retired {
        return Ok(());
    }
    if let Some(bank) = &source.bank {
        bank.command(&mut scenes.banks, op, time, arg)?;
    }

    let n = source.parents.len();
    let ids = scenes.meta(source.scene, n * 3, n, None)?;
    let mut states = scenes.states(source.scene, 0, n * 10, None)?;
    for i in 0..n {
        if ids[i] < 0. {
            continue;
        }
        let base = scenes.prs(source.scene, ids[i] as usize * 32, 3, None)?;
        let state = &mut states[i * 10..i * 10 + 10];
        let [start, stop] = source.ranges[i];
        match op {
            0 | 1 => {
                let cycle = state[4];
                let cycle_set = state[8];
                state.copy_from_slice(&[time as f64, 0., 0., 1., 0., 0., start, stop, 0., 0.]);
                state[4] = cycle;
                state[8] = cycle_set;
                if op == 1 && arg != 0. && stop != 0. {
                    let length = (((stop as u32).wrapping_sub(start as u32) as f32)
                        * base[1] as f32)
                        .trunc() as u32;
                    state[3] = (length as f32 / arg as f32) as f64;
                }
            }
            2 => {
                state[4] = arg;
                state[8] = 1.;
            }
            3 => {
                let (range_start, range_stop) = if state[6] != 0. || state[7] != 0. {
                    (state[6], state[7])
                } else {
                    (start, stop)
                };
                state[5] = core::controller_time(&base, state, time, range_start, range_stop)?;
                state[9] = 1.;
            }
            _ => unreachable!(),
        }
    }
    scenes.states(source.scene, 0, n * 10, Some(&states))?;

    Ok(())
}
pub(crate) fn source_command_columns(
    sources: &[Source],
    geometries: &mut [Geometry],
    materials: &mut [Material],
    animations: &[Animation],
    controllers: &mut [Controller],
    morphs: &mut [WorldMorph],
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    source: usize,
    op: u32,
    time: u32,
    arg: f64,
) -> Result<(), &'static str> {
    source_clock(&sources[source], scenes, op, time, arg)?;
    if let Some(bank) = &sources[source].bank {
        bank.publish_all(&mut scenes.banks, geometries, materials)?;
    }
    let mut ids = std::collections::BTreeSet::new();
    for id in &sources[source].visibility {
        if *id >= 0 {
            ids.insert(*id as usize);
        }
    }
    for animation in animations {
        if animation.source == source {
            for id in animation.controllers {
                if id >= 0 {
                    ids.insert(id as usize);
                }
            }
        }
    }
    for id in ids {
        controllers[id].command(op, time, arg)?;
    }
    for binding in morphs {
        if binding.source == source {
            binding
                .morph
                .command(op, time, arg, &mut geometries[binding.morph.geometry])?;
        }
    }
    Ok(())
}
pub(crate) fn apply_scene_placements(
    world: &mut World,
    view: u32,
    placements: &[openkart_simulation::race_driver::ScenePlacement],
) -> Result<(), RuntimeError> {
    preparation::run(world, view, |model, scenes| {
        let instance = &mut model.instance;
        for index in 0..instance.sources.len() {
            let source = &mut instance.sources[index];
            if source.retired {
                continue;
            }
            let Some(row) = placements.iter().find(|row| row.scene == source.scene) else {
                continue;
            };
            source.parent = row.parent;
            source.visible = row.visible;
            let previous = source.placement_started_at;
            if let Some(time) = row
                .restart_at
                .filter(|time| Some(PlacementStart::Simulation(*time)) != previous)
            {
                // Apply the edge before this frame samples the source columns.
                restart_source_columns(
                    &instance.sources,
                    &mut instance.geometries,
                    &mut instance.materials,
                    &instance.animations,
                    &mut instance.controllers,
                    &mut instance.morphs,
                    scenes,
                    index,
                    time,
                )?;
            }
            instance.sources[index].placement_started_at =
                row.restart_at.map(PlacementStart::Simulation);
        }
        Ok(())
    })
    .map_err(error)
}

pub(crate) fn restart_source_columns(
    sources: &[Source],
    geometries: &mut [Geometry],
    materials: &mut [Material],
    animations: &[Animation],
    controllers: &mut [Controller],
    morphs: &mut [WorldMorph],
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    source: usize,
    time: u32,
) -> Result<(), &'static str> {
    scenes.play(sources[source].scene, time as f64)?;
    if let Some(bank) = &sources[source].bank {
        bank.command(&mut scenes.banks, 0, time, 0.)?;
        bank.publish_all(&mut scenes.banks, geometries, materials)?;
    }
    let mut controller_ids = std::collections::BTreeSet::new();
    for id in &sources[source].visibility {
        if *id >= 0 {
            controller_ids.insert(*id as usize);
        }
    }
    for animation in animations {
        if animation.source == source {
            for id in animation.controllers {
                if id >= 0 {
                    controller_ids.insert(id as usize);
                }
            }
        }
    }
    for id in controller_ids {
        controllers[id].command(0, time, 0.)?;
    }
    for binding in morphs {
        if binding.source == source {
            binding
                .morph
                .command(0, time, 0., &mut geometries[binding.morph.geometry])?;
        }
    }
    Ok(())
}

pub fn actor_control(
    world: &mut World,
    view: u32,
    actor: u32,
    character: u32,
    op: u32,
    state: u32,
) -> Result<(), RuntimeError> {
    let session = get_model(world, view)
        .ok_or_else(|| error("Stale actor view"))?
        .session;
    simulation::validate(world, session)?;
    preparation::run(world, view, |model, scenes| {
        let entity = *model
            .instance
            .actors
            .get(actor as usize)
            .ok_or("Stale actor")?;
        scenes
            .actors
            .get_mut(entity)
            .map_err(|_| "Stale actor")?
            .character_command(
                character as usize,
                op,
                state,
                scenes.pose,
                &mut scenes.animations,
            )
    })
    .map_err(error)
}

/// A prepared panel belongs to the active frame's session, but cannot replace
/// its main world. This applies to actor previews and authored HUD scenes alike.
pub(crate) fn activate_prepared_world(world: &mut World, view: u32) -> Result<(), &'static str> {
    let model = get_model(world, view).ok_or("Stale prepared model")?;
    if !model.instance.role.is_hud_portrait()
        && !model.instance.role.is_hud_scene()
        && model.instance.role.projection_parent().is_none()
    {
        world.resource_mut::<views::Handles>().active = Some(view);
    }
    Ok(())
}

pub fn world_panel_setup(world: &mut World, view: u32) -> Result<(), RuntimeError> {
    edit(world, view, |model| {
        // A resident world may contain only authored scenes (e.g. no
        // finishers). Actor count is a budget, not a scene identity.
        if model.instance.actors.len() > 16
            || model.instance.sources.is_empty()
            || model.instance.race_enabled
            || model.instance.role.is_hud_scene()
            || model.instance.role.is_hud_portrait()
            || model.instance.preview_shadow.is_some()
            || model.instance.preview_fx.is_some()
        {
            return Err("Foreign world panel model");
        }
        model.instance.role = model.instance.role.as_hud_portrait();
        Ok(())
    })
}

pub fn preview_setup(world: &mut World, view: u32, shadow: &[f64]) -> Result<(), RuntimeError> {
    let actor_nodes = if shadow.is_empty() {
        0
    } else {
        actor(world, view, 0)?.matrices.len()
    };
    edit(world, view, |model| {
        let source_only = model.instance.actors.is_empty()
            && shadow.is_empty()
            && attached_owner::source_only(&model.instance.attachments);
        let mut verified_sources = preview_fx_owner::sources(model);
        verified_sources.extend(attached_owner::sources(&model.instance.attachments));
        if (!source_only && model.instance.actors.len() != 1)
            || model
                .instance
                .sources
                .len()
                .saturating_sub(verified_sources.len())
                > 1
            || model.instance.race_enabled
            || model.instance.role.is_hud_scene()
            || model.instance.role.is_hud_portrait()
        {
            return Err("Foreign preview model");
        }
        if !shadow.is_empty() {
            if shadow.len() != 8
                || shadow.iter().any(|v| !v.is_finite())
                || shadow[..3].iter().any(|v| *v < 0. || v.fract() != 0.)
                || ![0., 1.].contains(&shadow[7])
            {
                return Err("Invalid preview shadow");
            }
            let geometry = index(shadow[0], model.instance.geometries.len())?;
            let draw = draw_binding(&model, shadow[1], geometry)?;
            let node = index(shadow[2], actor_nodes)?;
            if model.instance.geometries[geometry].vertices.len() != 36
                || model.instance.draws[draw].geometry != geometry
            {
                return Err("Preview shadow resource binding");
            }
            model.instance.geometries[geometry].dynamic = true;
            model.instance.preview_shadow = Some((
                geometry,
                draw,
                node,
                shadow[3..7].try_into().unwrap(),
                shadow[7] != 0.,
            ));
        } else if model.instance.sources.len() != verified_sources.len() {
            return Err("Unregistered preview sources");
        }
        model.instance.role = model.instance.role.as_hud_portrait();
        Ok(())
    })
}
// Optimization note (preview-flat-shadow): retain original f32 affine corner order
// for the no-ray preview owner. Shared matrix/SIMD math has gain NOT_MEASURED;
// prove negative/nonuniform scales, alpha/clipping, image and CPU/GPU A/B first.

pub fn camera_owner(world: &mut World, view: u32, handle: u32) -> Result<(), RuntimeError> {
    let session = get_model(world, view)
        .ok_or_else(|| error("Stale camera view"))?
        .session;
    simulation::validate(world, session)?;
    if handle != 0 {
        crate::camera_owner::matrix(world, handle, 1.)?;
    }
    get_model_mut(world, view).unwrap().instance.camera_owner =
        if handle == 0 { None } else { Some(handle) };
    Ok(())
}
/// A bound camera consumes only viewport aspect and occlusion intent from host.
/// Its projection/view/world matrices remain in the same native World.
pub(crate) fn resolve_camera(
    world: &World,
    view: u32,
    input: &[f64],
) -> Result<ViewCamera, RuntimeError> {
    let model = get_model(world, view).ok_or_else(|| error("Stale camera view"))?;
    crate::camera_owner::resolve(
        world,
        model.instance.camera_owner,
        model.view.viewport,
        &crate::camera_owner::CameraInput::decode(input),
    )
}

/// View-owned instance clocks are released before dropping their resources.
/// Borrowed track/scene handles retain the caller's existing session lease.
pub fn dispose(world: &mut World, view: u32) -> Result<(), RuntimeError> {
    if let Some(entity) = world.resource_mut::<Handles>().models.remove(&view) {
        crate::gpu_publication::remove(world, entity);
        if let Some((identity, _assets, instance, _packet)) = world
            .get_entity_mut(entity)
            .ok()
            .and_then(|mut entity| entity.take::<(Model, SceneAssets, SceneInstance, ViewPacket)>())
        {
            world.despawn(entity);
            if let Some(events) = &instance.events {
                crate::process_fx::unbind_event_owner(world, events.owner, identity.session);
            }
            for clock in &instance.coating_clocks {
                let _ = crate::process_fx::unbind_coating_draw(world, *clock);
            }
            for scene in instance.owned_scenes {
                core::scenes::dispose(world, scene);
            }
            for owner in instance.owned_effects {
                crate::process_fx::drop_owner(world, owner);
            }
        }
    }
    crate::asset_core_scene::bank::drain_retired(world);
    Ok(())
}

/// Semantic commands target an already sealed actor, without editing resources.
pub fn actor_kart_control(
    world: &mut World,
    view: u32,
    actor: u32,
    kart: u32,
    op: u32,
    state: u32,
    time: u32,
    duration: u32,
) -> Result<bool, RuntimeError> {
    let session = get_model(world, view)
        .ok_or_else(|| error("Stale kart view"))?
        .session;
    simulation::validate(world, session)?;
    actor_mut(world, view, actor as usize)?
        .kart_command(kart as usize, op, state, time, duration)
        .map_err(error)
}
pub fn actor_balloon_item(
    world: &mut World,
    view: u32,
    actor: u32,
    state: u32,
    time: f64,
) -> Result<(), RuntimeError> {
    let session = get_model(world, view)
        .ok_or_else(|| error("Stale balloon view"))?
        .session;
    simulation::validate(world, session)?;
    actor_mut(world, view, actor as usize)?
        .balloon_item(state, time)
        .map_err(error)
}
pub fn actor_linked_control(
    world: &mut World,
    view: u32,
    actor: u32,
    op: u32,
    mode: i32,
) -> Result<(), RuntimeError> {
    let session = get_model(world, view)
        .ok_or_else(|| error("Stale linked view"))?
        .session;
    simulation::validate(world, session)?;
    actor_mut(world, view, actor as usize)?
        .linked_command(op, mode)
        .map_err(error)
}

// PARITY-LOCK(classic-default-sort): ClassicAction calls the original generic
// renderer, so transparent depth is Number clip-space z and ignores authored
// World bias. A unified radix/depth policy is NOT_MEASURED; require opaque
// aliases, transparent ties, camera changes, intro pixels and CPU/GPU A/B.

/// Cold actor construction uses disjoint scene and animation queries. New
/// animation entities are staged once and applied before retirement processing;
/// the scene components stay resident throughout success and partial errors.
pub(crate) fn with_model<T, E: From<&'static str>>(
    world: &mut World,
    view: u32,
    run: impl FnOnce(
        &mut ModelFrame<'_>,
        &mut dyn crate::actor_animation_owner::AnimationAccess,
    ) -> Result<T, E>,
) -> Result<T, E> {
    preparation::construct(world, view, run)
}

use super::*;

pub fn validate_frame(time: f64, camera: &[f64]) -> Result<(), RuntimeError> {
    validate_view_frame(time, &ViewCamera::decode(camera).map_err(error)?)
}
pub(crate) fn validate_view_frame(time: f64, camera: &ViewCamera) -> Result<(), RuntimeError> {
    let near = camera.frustum[2];
    // PARITY-LOCK(play1s-zero-near): the authored panel's perspective
    // projects positive camera depth to zClip = wClip, without occlusion.
    let zero_near = near == 0.
        && camera.projection[10..12] == [-1., -1.]
        && camera.projection[14..16] == [0., 0.]
        && camera.occlusion == 0.;
    if camera.frustum[0] <= 0.
        || camera.frustum[1] <= 0.
        || (near <= 0. && !zero_near)
        || camera.frustum[3] <= camera.frustum[2]
        || ![0., 1.].contains(&camera.occlusion)
        || !time.is_finite()
        || time < 0.
        || time > u32::MAX as f64
    {
        return Err(error("Invalid map camera/time"));
    }
    Ok(())
}

pub fn frame(world: &mut World, view: u32, time: f64, camera: &[f64]) -> Result<(), RuntimeError> {
    crate::engine_schedule::prepare_view(world, view, time, camera)
}
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ViewAdmission<'w, 's> {
    index: Res<'w, Handles>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static SceneInstance,
            &'static ViewPacket,
        ),
    >,
    simulation: Res<'w, crate::simulation::Owner>,
}
impl ViewAdmission<'_, '_> {
    pub(crate) fn validate(
        &self,
        view: u32,
        time: f64,
        camera: &ViewCamera,
    ) -> Result<(), RuntimeError> {
        validate_view_frame(time, camera)?;
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale map"))?;
        let (identity, _, instance, _) = self.models.get(entity).map_err(|_| error("Stale map"))?;
        if instance.role.projection_parent().is_some() {
            return Err(error("Projection views cannot advance a world"));
        }
        if !self.simulation.active || identity.session != self.simulation.generation {
            return Err(error("Stale simulation session"));
        }
        Ok(())
    }
}
pub(super) fn has_native_actors(model: &impl ModelRead) -> bool {
    let model = model.read();
    model.instance.race_enabled
        || !model.instance.recorded_fx.is_empty()
        || model.instance.participants.is_some()
        || model.instance.vehicle_fx.is_some()
        || model.instance.effects.is_some()
        || model.instance.preview_fx.is_some()
        || !model.instance.attachments.is_empty()
}
/// Structural retirement barrier after Commands are applied, including failed
/// publications. The ordinary FinishPreparation system owns numerical FX finish.
pub(crate) fn finish_publication(
    world: &mut World,
    view: u32,
    accepted: bool,
) -> Result<(), RuntimeError> {
    crate::asset_core_scene::bank::drain_retired(world);
    let _ = (view, accepted);
    Ok(())
}
type ShadowRequest = (usize, usize, [f64; 4], [f64; 16], bool, f32);

fn write_shadow_positions(vertices: &mut [f32], positions: [f32; 12], lift: f32) {
    for (vertex, projected) in vertices.chunks_exact_mut(9).zip(positions.chunks_exact(3)) {
        vertex[..3].copy_from_slice(projected);
        if lift != 0. {
            vertex[1] += lift;
        }
    }
}
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ShadowPreparation<'w, 's> {
    index: Res<'w, Handles>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static ViewPacket,
        ),
    >,
    actors: Query<'w, 's, &'static crate::actor_model::Actor>,
    physics: core::DriftParams<'w, 's>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
    scratch: Local<'s, Vec<ShadowRequest>>,
}
impl ShadowPreparation<'_, '_> {
    pub(crate) fn prepare(&mut self, view: u32) -> Result<(), RuntimeError> {
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale map"))?;
        let (identity, assets, mut instance, packet) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale map"))?;
        let read = ModelRef {
            session: identity.session,
            assets,
            instance: &instance,
            view: packet,
        };
        if !has_native_actors(&read) {
            return Ok(());
        }
        let requests = &mut *self.scratch;
        requests.clear();
        if !instance.race_enabled || !instance.race_paused || instance.race_sampled {
            if let Some(participants) = &instance.participants {
                for &(actor, geometry, draw, node, rect, enabled) in &participants.shadows {
                    let actor = self
                        .actors
                        .get(instance.actors[actor])
                        .map_err(|_| error("Stale shadow actor"))?;
                    requests.push((
                        geometry,
                        draw,
                        rect,
                        actor.matrices[node],
                        enabled && actor.input[41] != 0. && actor.linked_shadow_enabled(),
                        0_f32,
                    ));
                }
            }
        }
        if let Some(shadow) = instance.race_shadow {
            let actor = self
                .actors
                .get(instance.actors[0])
                .map_err(|_| error("Stale shadow actor"))?;
            requests.push((
                shadow.geometry,
                shadow.draw,
                shadow.rect,
                actor.matrices[shadow.node],
                shadow.enabled && actor.input[41] != 0. && actor.linked_shadow_enabled(),
                shadow.lift,
            ));
        }
        if !requests.is_empty() {
            self.publications.mark(
                entity,
                ModelRef {
                    session: identity.session,
                    assets,
                    instance: &instance,
                    view: packet,
                }
                .preparation_domains(),
            );
        }
        let contact_only = instance.drift_pbr.is_some();
        for (geometry, draw, rect, matrix, visible, lift) in requests.iter().copied() {
            let positions = if visible {
                self.physics
                    .shadow(rect, matrix, contact_only)
                    .map_err(error)?
            } else {
                None
            };
            instance.draws[draw].count = if positions.is_some() { 6 } else { 0 };
            if let Some(positions) = positions {
                write_shadow_positions(&mut instance.geometries[geometry].vertices, positions, lift);
            }
        }
        Ok(())
    }
}

#[test]
fn contact_shadow_lift_is_applied_only_to_fresh_projected_positions() {
    let sample = [3., 0.025, 1., 2., 0.025, 2., 3., 0.025, 3., 2., 0.025, 4.];
    let mut vertices = [1.; 36];
    for _ in 0..2 {
        write_shadow_positions(&mut vertices, sample, 0.015);
        for (vertex, projected) in vertices.chunks_exact(9).zip(sample.chunks_exact(3)) {
            assert_eq!(vertex[..3], [projected[0], 0.04, projected[2]]);
            assert_eq!(vertex[3..], [1.; 6]);
        }
    }
    write_shadow_positions(&mut vertices, sample, 0.);
    for (vertex, projected) in vertices.chunks_exact(9).zip(sample.chunks_exact(3)) {
        assert_eq!(&vertex[..3], projected);
    }
}
pub(super) fn publication_matrix(
    sources: &[Source],
    actors: &[Entity],
    scenes: &preparation::Scenes<'_, '_, '_>,
    source: usize,
    node: usize,
) -> Result<[f64; 16], &'static str> {
    if source < sources.len() {
        scenes
            .matrix(sources[source].scene, node as u32)
            .ok_or("Stale map source")
    } else {
        let entity = *actors.get(source - sources.len()).ok_or("Stale actor")?;
        Ok(scenes.actor(entity)?.matrices[node])
    }
}
pub(super) fn publication_visible(
    sources: usize,
    actors: &[Entity],
    scenes: &preparation::Scenes<'_, '_, '_>,
    visibles: &[Vec<bool>],
    source: usize,
    node: usize,
) -> Result<bool, &'static str> {
    if source < sources {
        Ok(visibles[source][node])
    } else {
        let entity = *actors.get(source - sources).ok_or("Stale actor")?;
        Ok(scenes.actor(entity)?.visible[node])
    }
}
pub(super) fn source_presentation(
    sources: &[Source],
    actors: &[Entity],
    attachments: &[attached_owner::Attachment],
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    source: usize,
    node: usize,
) -> Result<crate::presentation_state::NodePresentation, &'static str> {
    if source >= sources.len() {
        let actor = scenes.actor(
            *actors
                .get(source - sources.len())
                .ok_or("Presentation actor")?,
        )?;
        return Ok(actor.presentation_state(node));
    }
    let mut state = if let Some(bank) = &sources[source].bank {
        bank.presentation(&mut scenes.banks, node)?
    } else {
        crate::presentation_state::NodePresentation::default()
    };
    if let Some(attachment) = attachments
        .iter()
        .find(|attachment| attachment.source == source && attachment.actor != u32::MAX as usize)
    {
        let actor = scenes.actor(
            *actors
                .get(attachment.actor)
                .ok_or("Presentation attachment actor")?,
        )?;
        // The scene bank owns its external root's semantic state. The actor
        // socket has that same identity; inherit only its parent to avoid
        // applying alpha twice at the Actor/Scene boundary.
        let parent = if sources[source].bank.is_some() {
            actor.parent_presentation_state(attachment.node)
        } else {
            actor.presentation_state(attachment.node)
        };
        state = state.inherit(parent);
    }
    Ok(state)
}
pub(super) fn update(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    time: f64,
    camera: &ViewCamera,
) -> Result<(), &'static str> {
    model
        .instance
        .presentation_materials
        .restore(&mut model.instance.draws);
    // This is allocation scratch, never an accepted-state cache. Refill every
    // snapshot in the original order, including nonmonotonic time and retries.
    // Keep it on the model through success and errors; disposal drops its storage.
    if model.instance.role.projection_parent().is_none() {
        vehicle_owner::before_sources(model, scenes, time as u32)?;
        attached_owner::before_sources(model, scenes, time)?;
    }
    let mut scratch = std::mem::take(&mut model.instance.scratch);
    let result = update_with_scratch(model, scenes, time, camera, &mut scratch);
    model.instance.scratch = scratch;
    result
}
fn update_with_scratch(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut preparation::Scenes<'_, '_, '_>,
    time: f64,
    camera: &ViewCamera,
    scratch: &mut UpdateScratch,
) -> Result<(), &'static str> {
    for source in &model.instance.sources {
        if source.retired {
            continue;
        }
        if scenes
            .matrix(source.scene, (source.parents.len() - 1) as u32)
            .is_none()
        {
            return Err("Stale map source");
        }
    }
    let projection: [f64; 16] = camera.projection;
    let view: [f64; 16] = camera.view;
    let camera_world: [f64; 16] = camera.world;
    model.view.camera_world = camera_world;
    let native_actors = has_native_actors(model);
    scratch
        .visibles
        .resize_with(model.instance.sources.len(), Vec::new);
    scratch
        .enabled
        .resize_with(model.instance.sources.len(), Vec::new);
    let UpdateScratch {
        visibles,
        events,
        enabled: enabled_rows,
    } = scratch;
    // Optimization note (world-scene-revision-cache): source visibility scratch is the
    // derived parent/enabled mask, not a second matrix owner. Actor matrices and
    // visibility stay on the actor; source graphics stay on SceneColumns and are
    // read at the draw. Skipping unchanged hierarchy/sample/cull/material still
    // needs per-source contracts for camera/sky/billboard, hidden publication,
    // parent edits and retries; gain NOT_MEASURED. Keep every original phase.
    for (source_index, source) in model.instance.sources.iter_mut().enumerate() {
        #[cfg(feature = "diagnostics")]
        let hierarchy_trace = crate::diagnostics::span(22);
        let n = source.parents.len();
        if source.retired || (source.item_camera.is_some() && !source.visible) {
            visibles[source_index].resize(n, false);
            visibles[source_index].fill(false);
            continue;
        }
        // Map and story items are started in effective simulation milliseconds.
        // Desktop animation time starts ten seconds earlier. Feed the same
        // clock to PRS, visibility, materials and morphs without rebasing the
        // scene shared with the physics sampler.
        let time = match (source.placement_started_at, model.instance.simulation_time) {
            (Some(PlacementStart::Simulation(_)), Some(t)) => f64::from(t),
            _ => time,
        };
        let overlay = source.item_camera.is_some();
        let (mut parent, camera) = if let Some(panel) = &mut source.item_camera {
            let item_view = panel.sample(scenes, source.scene, time, model.view.viewport)?;
            (ident(), item_view)
        } else {
            (source.parent, camera)
        };
        let camera_world = camera.world;
        if source.sky {
            parent[12..15].copy_from_slice(&camera_world[12..15]);
        }
        let (inverse, _parent_inverse_hit) =
            source.parent_inverse.resolve(parent, core::matrix_inverse);
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::parent_inverse(_parent_inverse_hit);
        let basis = core::matrix_multiply(inverse, camera_world);
        let mut billboard_camera: [[f64; 3]; 4] = [
            basis[..3].try_into().unwrap(),
            basis[4..7].try_into().unwrap(),
            basis[8..11].try_into().unwrap(),
            basis[12..15].try_into().unwrap(),
        ];
        for axis in &mut billboard_camera[..3] {
            let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
            if length != 0. {
                let reciprocal = 1. / length;
                for v in axis {
                    *v *= reciprocal;
                }
            }
        }
        let input = core::SceneFrameInput {
            time,
            force_hierarchy: 1.,
            camera_available: true,
            // HUD scenes keep their authored panel projection and no frustum.
            cull_camera: !overlay && !model.instance.role.is_hud_scene(),
            occlusion: camera.occlusion,
            client_parent: ident(),
            graphics_parent: parent,
            billboard_camera,
            camera_world,
            frustum: camera.frustum,
            eye: camera_world[12..15].try_into().unwrap(),
        };
        // Optimization note (scene-enabled-revision): retain each visibility clock,
        // hierarchy invocation and partial-error boundary; only destination
        // capacity is reused. Revision-based callback elision is NOT_MEASURED;
        // require hidden/rewind/shared-bank/error and CPU/GPU/pixel A/B first.
        let enabled = &mut enabled_rows[source_index];
        #[cfg(feature = "diagnostics")]
        let old_capacity = enabled.capacity();
        if let Some(bank) = &source.bank {
            bank.enabled_into(
                &mut scenes.banks,
                time as u32,
                source.visible || source.sample_hidden,
                enabled,
            )?;
        } else {
            enabled.clone_from(&source.enabled);
            if !source.visible && !source.sample_hidden {
                enabled.fill(0.);
            }
            for i in 0..n {
                if source.parents[i] >= 0 && enabled[source.parents[i] as usize] == 0. {
                    enabled[i] = 0.;
                }
                if source.visibility[i] >= 0 && enabled[i] != 0. {
                    enabled[i] = if model.instance.controllers[source.visibility[i] as usize]
                        .update(time as u32)?
                        != 0.
                    {
                        1.
                    } else {
                        0.
                    };
                }
            }
        }
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::enabled_scratch(old_capacity, enabled.capacity(), enabled.len());
        scenes.instance(source.scene, |scene| {
            scene.prepare_frame(n, Some(enabled.as_slice()), &input)
        })?;
        // Optimization note (particle-world-publication-phase): original before-first
        // camera update auto-publishes Object3D worlds, then explicit update
        // disables that path. beforeDraw still runs visibility/material/Morph
        // callbacks at render time. Keep those phases distinct; a unified native
        // scheduler is a candidate, gain NOT_MEASURED. Require initial-hidden,
        // moving parent/camera, explicit/nonmonotonic updates, scale/reset and
        // callback-failure state plus independent CPU/GPU and pixel A/B first.
        if source.frozen_publication {
            if source.graphics_auto {
                scenes.instance(source.scene, |scene| {
                    scene.graphics_refresh(n, Some(parent))
                })?;
            }
        } else {
            model.instance.math_ports += scenes.hierarchy(source.scene)?;
        }
        #[cfg(feature = "diagnostics")]
        drop(hierarchy_trace);
        #[cfg(feature = "diagnostics")]
        let _cull_trace = crate::diagnostics::span(23);
        // Original preparation publishes an unoccluded collection before the
        // requested final black-plane pass. Preserve controller epochs even for
        // materials hidden by that final pass.
        for pass in 0..if camera.occlusion != 0. { 2 } else { 1 } {
            if scenes.instance(source.scene, |scene| {
                scene.cull_collect(Some(if pass == 0 { 0. } else { 1. }), Some(&mut *events))
            })? != 0
            {
                return Err("Map culling failed");
            }
            for &event in events.iter() {
                if !source.visible && !source.sample_hidden_callbacks {
                    continue;
                }
                let event = event as u32;
                let node = (event >> 1) as usize;
                if let Some(bank) = &source.bank {
                    bank.sample(
                        &mut scenes.banks,
                        node,
                        event & 1 != 0,
                        time as u32,
                        &mut model.instance.geometries,
                        &mut model.instance.materials,
                    )?;
                    continue;
                }
                if event & 1 != 0 {
                    for binding in model
                        .instance
                        .morphs
                        .iter_mut()
                        .filter(|m| m.source == source_index && m.node == node)
                    {
                        binding.morph.frame(
                            time as u32,
                            &mut model.instance.geometries[binding.morph.geometry],
                        )?;
                    }
                    continue;
                }
                for a in model
                    .instance
                    .animations
                    .iter_mut()
                    .filter(|a| a.source == source_index && a.node == node)
                {
                    let mat = &mut model.instance.materials[a.material].values;
                    mat[14] = if a.controllers[..5].iter().any(|v| *v >= 0) {
                        1.
                    } else {
                        0.
                    };
                    for (slot, target) in [(0, 15), (1, 16), (2, 17), (3, 18), (4, 19)] {
                        if a.controllers[slot] >= 0 {
                            mat[target] = model.instance.controllers[a.controllers[slot] as usize]
                                .update(time as u32)?;
                        }
                    }
                    if a.controllers[5] >= 0 {
                        mat[7] = model.instance.controllers[a.controllers[5] as usize]
                            .update(time as u32)?;
                    }
                    if let Some(colors) = a.colors.as_mut() {
                        for (i, color) in colors.iter_mut().enumerate() {
                            if a.controllers[6 + i] >= 0 {
                                *color = core::number_word(
                                    model.instance.controllers[a.controllers[6 + i] as usize]
                                        .update(time as u32)?,
                                );
                            }
                        }
                        let diffuse = colors[1];
                        let emissive = colors[3];
                        mat[10] = ((emissive >> 16) & 255) as f64 / 255.;
                        mat[11] = ((emissive >> 8) & 255) as f64 / 255.;
                        mat[12] = (emissive & 255) as f64 / 255.;
                        mat[13] = ((diffuse >> 24) & 255) as f64 / 255.;
                    }
                    mat[8] = if mat[7] == 1. {
                        1.
                    } else {
                        (core::number_word((mat[7] * 255.) as f32 as f64) & 255) as f64 / 255.
                    };
                }
            }
        }
        scenes.instance(source.scene, |scene| {
            scene.publish_visibility(
                core::SceneViewVisibility {
                    source_visible: source.visible,
                    parents: &source.parents,
                    enabled: enabled.as_slice(),
                },
                &mut visibles[source_index],
            )
        })?;
    }
    if !native_actors {
        #[cfg(feature = "diagnostics")]
        let _trace = crate::diagnostics::span(21);
        // Native actors were sampled before source callbacks. This branch keeps
        // that boundary for views that have no native actor phase.
        actor_rows(
            model.instance,
            model.view.viewport,
            scenes.actors,
            scenes.pose,
            &mut scenes.animations,
            time as u32,
            projection,
            view,
            false,
        )?;
    }
    if let Some((geometry, draw, node, rect, enabled)) = model.instance.preview_shadow {
        let actor = scenes.actor(model.instance.actors[0])?;
        let enabled = enabled && actor.linked_shadow_enabled();
        let matrix = actor.matrices[node];
        model.instance.draws[draw].count = if enabled { 6 } else { 0 };
        if enabled {
            for (i, (x, y)) in [
                (rect[0], rect[1]),
                (rect[2], rect[1]),
                (rect[0], rect[3]),
                (rect[2], rect[3]),
            ]
            .into_iter()
            .enumerate()
            {
                for axis in 0..3 {
                    let f = crate::actor_math::f;
                    model.instance.geometries[geometry].vertices[i * 9 + axis] =
                        f(f(f(f(matrix[axis] * x) + f(matrix[axis + 4] * y))
                            + f(matrix[axis + 8] * f(0.01)))
                            + matrix[axis + 12]) as f32;
                }
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    let outlines_trace = crate::diagnostics::span(24);
    for edge in &mut model.instance.edges {
        let state = source_presentation(
            &model.instance.sources,
            &model.instance.actors,
            &model.instance.attachments,
            scenes,
            edge.source,
            edge.node,
        )?;
        edge.outline
            .presentation(state, model.instance.outline_settings);
        let visible = publication_visible(
            model.instance.sources.len(),
            &model.instance.actors,
            scenes,
            visibles,
            edge.source,
            edge.node,
        )?;
        let matrix = if visible {
            Some(publication_matrix(
                &model.instance.sources,
                &model.instance.actors,
                scenes,
                edge.source,
                edge.node,
            )?)
        } else {
            None
        };
        let geometry = &mut model.instance.geometries[edge.body];
        if let Some(matrix) = matrix {
            edge.outline.antialiasing(model.instance.race_outline_aa);
            edge.outline.frame(
                matrix,
                projection,
                view,
                model.view.viewport[0],
                model.view.viewport[1],
                &mut geometry.indices,
            )?;
        }
        if let Some(index) = edge.geometry {
            let g = &mut model.instance.geometries[index];
            if visible {
                std::ops::DerefMut::deref_mut(&mut g.vertices).clone_from(&edge.outline.vertices);
                std::ops::DerefMut::deref_mut(&mut g.indices).clone_from(&edge.outline.indices);
            } else {
                g.vertices.clear();
                g.indices.clear();
            }
        }
    }
    if !model.instance.edges.is_empty() {
        for draw in &mut model.instance.draws {
            if model.instance.edges.iter().any(|edge| {
                Some(edge.source) == draw.source.scene()
                    && edge.node == draw.node
                    && (edge.body == draw.geometry || edge.geometry == Some(draw.geometry))
            }) {
                draw.count = model.instance.geometries[draw.geometry]
                    .indices
                    .len()
                    .saturating_sub(draw.first as usize) as u32;
            }
        }
    }
    for (material, clock) in &mut model.instance.p872_reflections {
        if clock.tick == Some(time) {
            continue;
        }
        let actor = scenes.actor(
            *model
                .instance
                .actors
                .get(clock.actor)
                .ok_or("P872 reflection actor")?,
        )?;
        let matrix = actor
            .matrices
            .get(clock.root)
            .ok_or("P872 reflection root")?;
        let position = [
            crate::actor_math::f(matrix[12]),
            crate::actor_math::f(-matrix[14]),
        ];
        if let Some(coating) = model.instance.materials[*material].coating.as_mut() {
            coating[5..7].copy_from_slice(&clock.next);
        }
        for i in 0..2 {
            clock.next[i] = crate::actor_math::f(
                clock.next[i]
                    + crate::actor_math::f(position[i] - clock.position[i])
                        * crate::actor_math::f(0.03),
            ) % 1.;
        }
        clock.position = position;
        clock.tick = Some(time);
    }
    blur_owner::update(model, scenes, time as u32)?;
    #[cfg(feature = "diagnostics")]
    drop(outlines_trace);
    super::frame_stamps::publish_draws(
        model,
        scenes,
        time,
        projection,
        view,
        camera_world,
        visibles,
    )
}

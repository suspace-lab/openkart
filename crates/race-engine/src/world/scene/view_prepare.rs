use super::*;

/// A rigid actor has two view-owned source roots and no skeleton or motion
/// bank. Both consume the ordinary committed kart pose and visibility.
#[derive(Component, Clone)]
pub(crate) struct RigidDriver {
    pub roots: std::sync::Arc<[[usize; 2]]>,
    pub race: u32,
    pub seats: std::sync::Arc<[[f64; 16]]>,
}

impl RigidDriver {
    pub(super) fn peers(
        &self,
        model: &mut ModelMut<'_>,
        frames: &[crate::RolloutFrame],
    ) -> Result<(), RuntimeError> {
        if frames.len() != self.roots.len() {
            return Err(error("Mismatched rigid roster"));
        }
        for (slot, f) in frames.iter().enumerate().skip(1) {
            let mut body = [0.; 18];
            project_body(&mut body, f);
            self.place(
                model,
                slot,
                body_pose(&body),
                f.rider.is_none_or(|r| r.visible),
            );
        }
        Ok(())
    }
    fn place(&self, model: &mut ModelMut<'_>, slot: usize, pose: [f64; 16], visible: bool) {
        for (root, parent) in self.roots[slot]
            .into_iter()
            .zip([pose, core::matrix_multiply(pose, self.seats[slot])])
        {
            let source = &mut model.instance.sources[root];
            source.parent = parent;
            source.visible = visible;
        }
    }
}

fn body_pose(v: &[f64]) -> [f64; 16] {
    let r = &v[9..12];
    let fw = &v[12..15];
    let up = &v[15..18];
    [
        r[0], r[1], r[2], 0., up[0], up[1], up[2], 0., fw[0], fw[1], fw[2], 0., v[0], v[1], v[2],
        1.,
    ]
}

/// The rendering consumer reads the numerical owner in this same Main World.
pub(crate) fn kart_prepare(
    world: &mut World,
    view: u32,
    time: u32,
    packet: &[f64],
    external: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    Ok(prepare_kart(world, view, time, time, packet, external)?.packet(true))
}

// Keep the internal frame typed. Only the requested public packet crosses
// the boundary as a Vec, and observations never need the kart matrix.
struct PreparedKart {
    projection: [f64; 53],
    fov: f64,
    pose: [f64; 16],
    drift_random: Option<f64>,
}

impl PreparedKart {
    fn packet(&self, include_pose: bool) -> Vec<f64> {
        let mut out = Vec::with_capacity(
            54 + if include_pose { 16 } else { 0 } + usize::from(self.drift_random.is_some()),
        );
        out.extend_from_slice(&self.projection);
        out.push(self.fov);
        if include_pose {
            out.extend_from_slice(&self.pose);
        }
        out.extend(self.drift_random);
        out
    }
}

/// Prepare kart presentation with a world/animation clock and the accepted
/// effective simulation clock used by reset visibility and item placements.
fn prepare_kart(
    world: &mut World,
    view: u32,
    time: u32,
    simulation_time: u32,
    packet: &[f64],
    external: &[f64],
) -> Result<PreparedKart, RuntimeError> {
    use openkart_simulation::app_runtime as core;
    if packet.len() != 31
        || packet.iter().any(|v| !v.is_finite())
        || packet[0] <= 0.
        || packet[1] <= 0.
        || packet[0] > 4096.
        || packet[1] > 4096.
        || ![0., 1.].contains(&packet[3])
        || ![0., 1.].contains(&packet[4])
        || ![0., 1.].contains(&packet[5])
    {
        return Err(error("Invalid resident kart packet"));
    }
    let model = get_model(world, view).ok_or_else(|| error("Stale kart map"))?;
    let session = model.session;
    let observer = model.instance.projection.as_ref().and_then(|p| p.observer);
    let sample = if model.instance.projection.is_some() {
        get_model_mut(world, view)
            .unwrap()
            .instance
            .projection
            .as_mut()
            .map(|p| p.sample())
    } else {
        None
    };
    let mut native = crate::race_lifecycle::closed::presentation(world, session, simulation_time);
    if let (Some(f), Some(actor)) = (&sample, &mut native) {
        // A settlement may close the race without a finish-camera action.
        actor.mode = if observer.is_some() && f.phase >= 2 {
            1
        } else {
            f.camera_mode
        };
        actor.paused = f.phase == 5;
        if let Some(rider) = f.rider {
            actor.rider = rider;
        }
    }
    if native.is_some() {
        let session = get_model(world, view).unwrap().session;
        let placements = crate::race_lifecycle::closed::placements(world, session)?;
        if !placements.is_empty() {
            apply_scene_placements(world, view, &placements)?;
        }
    }
    let rigid = world
        .get::<RigidDriver>(
            *world
                .resource::<Handles>()
                .models
                .get(&view)
                .ok_or_else(|| error("Missing driver view"))?,
        )
        .cloned();
    if let (Some(_), Some(p)) = (&rigid, &mut native) {
        // Rigid mounts contain no authored cutscene cameras.
        p.mode = 1;
    }
    let mut owned_packet = [0.; 31];
    owned_packet.copy_from_slice(packet);
    if let Some(p) = &native {
        fill_actor_packet(&mut owned_packet, p);
    }
    let packet = &owned_packet;
    if native.is_none() && packet[3] == 0. {
        validate_frame(time as f64, external)?;
    } else if native.is_none() && !external.is_empty() {
        return Err(error("Native follow accepts no host camera"));
    }
    let model = get_model(world, view).ok_or_else(|| error("Stale kart map"))?;
    if rigid.is_none() && model.instance.actors.len() != 1 && !local_roster(&model) {
        return Err(error("Resident kart requires one admitted actor"));
    }
    simulation::validate(world, model.session)?;
    // Capture both arrays before the camera and actor updates mutate the world.
    let (mut v, mut flags) = crate::physics_observation::snapshot(world).map_err(error)?;
    if let Some(f) = &sample {
        project_observation(&mut v, &mut flags, f);
    }
    let flags = flags.map(f64::from);
    let mut actor = live_actor(&v, &flags, packet)?;
    let pose = body_pose(&v);
    if let Some(mount) = &rigid {
        if mount.roots.len() > 1 && sample.is_none() {
            let frames = crate::race_lifecycle::closed::grid::RaceField::snapshot(
                world, session, mount.race,
            )?;
            mount.peers(&mut model_mut(world, view)?, &frames)?;
        }
        mount.place(&mut model_mut(world, view)?, 0, pose, packet[5] != 0.);
    } else {
        if packet[4] != 0. {
            actor[..12].copy_from_slice(&super::actor(world, view, 0)?.input[..12]);
        }
        actor_mut(world, view, 0)?
            .prepare_kart_animations(time, &actor)
            .map_err(error)?;
    }
    let projection = match (|| -> Result<[f64; 53], RuntimeError> {
        if native.as_ref().is_some_and(|p| p.follow_reset) {
            let instance = &mut get_model_mut(world, view).unwrap().instance;
            instance.follow.reset();
            instance.race_camera_frame.clear();
        }
        let camera_key = native.as_ref().map(|p| {
            [
                time as f64,
                p.rider.pose_revision as f64,
                p.mode as f64,
                p.paused as u8 as f64,
                packet[2],
                get_model(world, view).unwrap().instance.follow.adaptive_fov as u8 as f64,
                p.fairy_fov.unwrap_or(-1.),
            ]
        });
        let cached = camera_key
            .map(|key| {
                get_model(world, view)
                    .unwrap()
                    .instance
                    .race_camera_frame
                    .sample(key, packet[0] / packet[1])
            })
            .transpose()
            .map_err(error)?
            .flatten();
        let projection = if let Some((projection, _)) = cached {
            projection
        } else {
            let mut camera = if let Some((_, target)) = observer {
                let mut values = [0.; 512];
                let mut bits = [0; 36];
                project_observation(&mut values, &mut bits, &target);
                let mut lens = *packet;
                if let Some(rider) = &target.rider {
                    fill_rider_packet(&mut lens, rider);
                }
                camera_input(&values, &bits.map(f64::from), &lens, true)
            } else {
                camera_input(&v, &flags, packet, native.is_some())
            };
            camera[26] = if (v[265] != 0. || v[266] != 0.)
                && rigid.is_none()
                && super::actor(world, view, 0)?.entering_transform()
            {
                1.
            } else {
                0.
            };
            let surface = if native.as_ref().is_some_and(|p| p.mode == 1) {
                let session = get_model(world, view).unwrap().session;
                crate::race_lifecycle::closed::camera_surface(world, session)?
            } else {
                String::new()
            };
            if let Some(presentation) = native.as_ref().filter(|p| p.mode == 1 && !p.paused) {
                let position = effects_owner::effects_camera(
                    world,
                    view,
                    time as f64,
                    &surface,
                    &camera[..12],
                    camera[35],
                    presentation.ordinary_solo,
                )?;
                camera[..3].copy_from_slice(&position);
            }
            let projection = if native.as_ref().is_some_and(|p| p.mode != 1) {
                let mode = native.as_ref().unwrap().mode;
                let mut camera_owner =
                    std::mem::take(&mut get_model_mut(world, view).unwrap().instance.race_camera);
                let result = camera_owner.frame(
                    world,
                    mode,
                    time,
                    &v,
                    packet[12],
                    packet[0] / packet[1],
                    packet[2],
                    packet[4] != 0.,
                );
                get_model_mut(world, view).unwrap().instance.race_camera = camera_owner;
                result.map_err(error)?
            } else if packet[3] != 0. {
                if (packet[4] != 0. || observer.is_some_and(|o| o.0.fixed_camera))
                    && get_model(world, view).unwrap().instance.follow.camera.len() == 53
                {
                    let previous = &mut get_model_mut(world, view).unwrap().instance.follow.camera;
                    if native.is_some() {
                        let resized = crate::actor_camera::refit_race_projection(
                            previous,
                            packet[0] / packet[1],
                        )
                        .map_err(error)?;
                        previous.copy_from_slice(&resized);
                        resized
                    } else {
                        previous.as_slice().try_into().unwrap()
                    }
                } else {
                    let group = usize::from(camera[35] != 0.);
                    let shared = world
                        .get_resource::<crate::actor_camera::ProcessHeights>()
                        .map_or(false, |heights| heights.0[group]);
                    let follow = &mut get_model_mut(world, view).unwrap().instance.follow;
                    if native.is_some() {
                        follow.height_following = shared;
                    }
                    let frame = follow
                        .frame_with_fairy(
                            time,
                            &camera,
                            &surface,
                            native.as_ref().and_then(|p| p.fairy_fov),
                        )
                        .map_err(error)?;
                    let height_following = follow.height_following;
                    if native.is_some() {
                        world.init_resource::<crate::actor_camera::ProcessHeights>();
                        world
                            .resource_mut::<crate::actor_camera::ProcessHeights>()
                            .0[group] = height_following;
                    }
                    frame
                }
            } else {
                external
                    .try_into()
                    .map_err(|_| error("Invalid map camera/time"))?
            };
            if let Some(key) = camera_key {
                let instance = get_model_mut(world, view).unwrap().instance;
                let fov = if native.as_ref().unwrap().mode != 1 {
                    instance.race_camera.fov
                } else {
                    instance.follow.vertical_fov
                };
                instance
                    .race_camera_frame
                    .remember(key, &projection, fov)
                    .map_err(error)?;
            }
            projection
        };
        Ok(projection)
    })() {
        Ok(projection) => projection,
        Err(error) => {
            if let Ok(actor_ref) = actor_mut(world, view, 0) {
                actor_ref.clear_prepared_kart_animations();
            }
            return Err(error);
        }
    };
    if let Some(p) = native.as_ref().filter(|_| rigid.is_none()) {
        if get_model(world, view).unwrap().instance.race_pose_revision != p.rider.pose_revision {
            actor_mut(world, view, 0)?.reset_flying_follower();
        }
        let model = get_model_mut(world, view).unwrap();
        model.instance.race_enabled = true;
        model.instance.race_paused = p.paused;
        model.instance.simulation_time = Some(simulation_time);
        model.instance.race_sampled = false;
        model.instance.race_pose_revision = p.rider.pose_revision;
        model.instance.race_head_effect = packet[14] != 0.;
    }
    let inputs = if rigid.is_some() { &[][..] } else { &actor[..] };
    if let Err(error) = actor_prepare(world, view, time as f64, &projection, inputs, &packet[..2]) {
        if let Ok(actor_ref) = actor_mut(world, view, 0) {
            actor_ref.clear_prepared_kart_animations();
        }
        return Err(error);
    }
    if rigid.is_none() && native.is_some() && sample.is_none() && packet[4] == 0. {
        if let Some(slot) = super::actor(world, view, 0)?.kart_animation_slot() {
            core::buffer_in_world(world, 1, 0, 0, 82, 1, Some(&[slot as f64])).map_err(error)?;
        }
    }
    let model = get_model(world, view).unwrap();
    let fov = if native.as_ref().is_some_and(|p| p.mode != 1) {
        model.instance.race_camera.fov
    } else if packet[3] != 0. {
        model.instance.follow.vertical_fov
    } else {
        0.
    };
    Ok(PreparedKart {
        projection,
        fov,
        pose,
        drift_random: model
            .instance
            .race_fx
            .as_ref()
            .map(|fx| fx.drift.random as f64),
    })
}
pub(crate) fn race_camera(
    world: &mut World,
    view: u32,
    values: &[f64],
) -> Result<(), RuntimeError> {
    let valid_camera = |slice: &[f64]| {
        slice.len() == 5
            && slice.iter().all(|v| v.is_finite())
            && slice[0] >= 0.
            && slice[1] >= 0.
            && slice[3] > 0.
            && slice[4] > slice[3]
    };
    if (values.len() != 5 && values.len() != 10)
        || !valid_camera(&values[..5])
        || (values.len() == 10 && !valid_camera(&values[5..10]))
    {
        return Err(error("Invalid native ready camera"));
    }
    let check_source = |world: &mut World, slice: &[f64], message: &'static str| {
        let valid = core::scenes::matrix(world, slice[0] as u32, slice[1] as u32).is_some();
        if valid {
            Ok((
                slice[0] as u32,
                slice[1] as u32,
                slice[2..5].try_into().unwrap(),
            ))
        } else {
            Err(error(message))
        }
    };
    let ready = check_source(world, &values[..5], "Stale native ready camera source")?;
    let warp = if values.len() == 10 {
        Some(check_source(
            world,
            &values[5..10],
            "Stale native warp camera source",
        )?)
    } else {
        None
    };
    let model = get_model_mut(world, view).ok_or_else(|| error("Stale map"))?;
    model.instance.race_camera.ready = Some(ready);
    model.instance.race_camera.warp = warp;
    Ok(())
}
pub(crate) fn native_prepare(
    world: &mut World,
    view: u32,
    time: u32,
    viewport: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    native_prepare_with_simulation_time(world, view, time, time, viewport)
}

pub(crate) fn native_prepare_with_simulation_time(
    world: &mut World,
    view: u32,
    time: u32,
    simulation_time: u32,
    viewport: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    Ok(prepare_native(world, view, time, simulation_time, viewport)?.packet(false))
}

fn prepare_native(
    world: &mut World,
    view: u32,
    time: u32,
    simulation_time: u32,
    viewport: &[f64],
) -> Result<PreparedKart, RuntimeError> {
    if viewport.len() != 6
        || viewport.iter().any(|v| !v.is_finite())
        || ![0., 1.].contains(&viewport[3])
        || ![0., 1.].contains(&viewport[4])
        || ![0., 1.].contains(&viewport[5])
    {
        return Err(error("Invalid native viewport packet"));
    }
    let model = get_model(world, view).ok_or_else(|| error("Stale native map"))?;
    if !crate::race_lifecycle::has_native(world, model.session) {
        return Err(error("Native map has no driving owner"));
    }
    let mut packet = [0.; 31];
    packet[..3].copy_from_slice(&viewport[..3]);
    packet[2] = model
        .instance
        .race_camera
        .viewport_far(viewport[2])
        .map_err(error)?;
    packet[3] = 1.;
    packet[5] = 1.;
    packet[14] = viewport[3];
    get_model_mut(world, view).unwrap().instance.race_outline_aa = viewport[4] != 0.;
    get_model_mut(world, view)
        .unwrap()
        .instance
        .follow
        .adaptive_fov = viewport[5] != 0.;
    prepare_kart(world, view, time, simulation_time, &packet, &[])
}
/// Presentation observation only. Session/camera authority stays inside the
/// successful native preparation; no host matrix/actor mirrors are needed.
pub(crate) fn native_view_prepare(
    world: &mut World,
    view: u32,
    time: u32,
    viewport: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    native_view_prepare_with_simulation_time(world, view, time, time, viewport)
}

pub(crate) fn native_view_prepare_with_simulation_time(
    world: &mut World,
    view: u32,
    time: u32,
    simulation_time: u32,
    viewport: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let trace_forward = viewport.len() == 7 && viewport[6] == 1.;
    let viewport = if trace_forward {
        &viewport[..6]
    } else {
        viewport
    };
    let prepared = prepare_native(world, view, time, simulation_time, viewport)?;
    let camera = crate::race_sample::camera_observation(&prepared.projection, prepared.fov)
        .map_err(error)?;
    let mut observation = Vec::with_capacity(if trace_forward { 13 } else { 10 });
    observation.extend_from_slice(&camera);
    if trace_forward {
        // A filtered follow basis can be non-orthonormal. Trace the drawn
        // forward column exactly, without round-tripping the quaternion.
        observation.extend(prepared.projection[40..43].iter().map(|v| -*v));
    }
    Ok(observation)
}
pub(crate) fn race_camera_restore(
    world: &mut World,
    view: u32,
    camera: &[f64],
) -> Result<(), RuntimeError> {
    if camera.len() < 10 {
        return Err(error("Invalid restored race camera"));
    }
    let projection =
        crate::race_sample::camera_projection(&camera[..10], &[4., 3.]).map_err(error)?;
    let session = get_model(world, view)
        .ok_or_else(|| error("Stale restored camera view"))?
        .session;
    simulation::validate(world, session)?;
    if !crate::race_lifecycle::has_native(world, session) {
        return Err(error("Restored camera has no native Session"));
    }
    let instance = get_model_mut(world, view).unwrap().instance;
    // A practice capture appends the native Follow owner's complete state after
    // the archived scalar observation. Restore it after the projection so the
    // resumed frame keeps the actual smoothed driving lens and filter inputs.
    let follow = if camera.len() == 10 {
        None
    } else {
        let mut candidate = instance.follow.clone();
        candidate
            .restore_practice_state(&camera[10..])
            .map_err(error)?;
        Some(candidate)
    };
    crate::race_camera_frame::restore(instance, &projection, camera[7]);
    let height = follow.as_ref().map(|follow| follow.practice_height_latch());
    if let Some(follow) = follow {
        instance.follow = follow;
    }
    if let Some((group, height_following)) = height {
        world.init_resource::<crate::actor_camera::ProcessHeights>();
        world
            .resource_mut::<crate::actor_camera::ProcessHeights>()
            .0[group] = height_following;
    }
    Ok(())
}
/// Archived display sampling never enters the live Session's simulation,
/// follow camera filters or consumable gameplay event path.
pub(crate) fn race_sample_prepare(
    world: &mut World,
    view: u32,
    time: f64,
    sample: &[f64],
    camera: &[f64],
    viewport: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let (actor, projection) =
        crate::race_sample::prepare(sample, camera, viewport).map_err(error)?;
    validate_frame(time, &projection)?;
    let previous = {
        let model = get_model(world, view).ok_or_else(|| error("Stale race sample view"))?;
        simulation::validate(world, model.session)?;
        if !crate::race_lifecycle::has_native(world, model.session) {
            return Err(error("Race sample has no native Session"));
        }
        let model = get_model_mut(world, view).unwrap();
        let previous = (
            model.instance.race_enabled,
            model.instance.race_paused,
            model.instance.camera_owner,
            model.instance.race_sampled,
        );
        model.instance.race_enabled = true;
        model.instance.race_paused = true;
        model.instance.race_sampled = true;
        model.instance.camera_owner = None;
        previous
    };
    let result = actor_prepare(world, view, time, &projection, &actor, viewport);
    {
        let model = get_model_mut(world, view).ok_or_else(|| error("Stale race sample view"))?;
        model.instance.race_enabled = previous.0;
        model.instance.race_paused = previous.1;
        model.instance.camera_owner = previous.2;
        model.instance.race_sampled = previous.3;
        if result.is_ok() {
            model.instance.race_rider_time = Some(time as u32);
        }
    }
    result?;
    Ok(
        crate::race_sample::camera_observation(&projection, camera[7])
            .map_err(error)?
            .to_vec(),
    )
}
pub(crate) fn race_fx(world: &mut World, view: u32, values: &[f64]) -> Result<(), RuntimeError> {
    let actor_nodes = actor(world, view, 0)
        .map(|actor| actor.matrices.len())
        .unwrap_or(0);
    let mut model = get_model_mut(world, view).ok_or_else(|| error("Stale FX view"))?;
    if model.instance.race_fx.is_some() {
        return Err(error("Native FX already configured"));
    }
    // FX installation can clear geometry or change static membership before
    // a later validation fails. Invalidate the derived GPU layout first.
    model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
    model.instance.race_fx =
        Some(crate::race_fx::Fx::parse(&mut model, values, actor_nodes).map_err(error)?);
    Ok(())
}
pub(crate) fn race_shadow(
    world: &mut World,
    view: u32,
    values: &[f64],
    lift: f32,
) -> Result<(), RuntimeError> {
    if values.len() != 8
        || values.iter().any(|v| !v.is_finite())
        || values[..3].iter().any(|v| *v < 0. || v.fract() != 0.)
        || ![0., 1.].contains(&values[7])
    {
        return Err(error("Invalid native shadow configuration"));
    }
    let actor_nodes = actor(world, view, 0)
        .map(|actor| actor.matrices.len())
        .unwrap_or(0);
    let model = get_model_mut(world, view).ok_or_else(|| error("Stale shadow view"))?;
    let geometry = values[0] as usize;
    let draw = draw_binding(&model, values[1], geometry).map_err(error)?;
    let node = values[2] as usize;
    if geometry >= model.instance.geometries.len()
        || draw >= model.instance.draws.len()
        || (model.instance.actors.len() != 1 && !local_roster(&model))
        || node >= actor_nodes
        || model.instance.geometries[geometry].vertices.len() != 36
    {
        return Err(error("Native shadow references rejected"));
    }
    if !model.instance.geometries[geometry].dynamic {
        model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
    }
    model.instance.geometries[geometry].dynamic = true;
    model.instance.race_shadow = Some(super::ownership::RaceShadow {
        geometry,
        draw,
        node,
        rect: values[3..7].try_into().unwrap(),
        enabled: values[7] != 0.,
        lift,
    });
    Ok(())
}
pub(crate) fn actor_nodes(
    world: &World,
    view: u32,
    actor: u32,
    nodes: &[u32],
) -> Result<Vec<f64>, RuntimeError> {
    if nodes.first() == Some(&crate::actor_native_topology::QUERY) {
        return crate::actor_native_topology::query(world, view, actor, nodes)
            .map_err(|err| error(&err));
    }
    if nodes.len() > 64 {
        return Err(error("Attachment snapshot budget"));
    }
    let model = get_model(world, view).ok_or_else(|| error("Stale attachment view"))?;
    simulation::validate(world, model.session)?;
    let actor =
        super::actor(world, view, actor as usize).map_err(|_| error("Stale attachment actor"))?;
    if nodes.iter().any(|id| *id as usize >= actor.matrices.len()) {
        return Err(error("Attachment node ID"));
    }
    Ok(nodes
        .iter()
        .flat_map(|id| actor.matrices[*id as usize])
        .collect())
}
pub(crate) fn actor_prepare(
    world: &mut World,
    view: u32,
    time: f64,
    camera: &[f64],
    inputs: &[f64],
    viewport: &[f64],
) -> Result<(), RuntimeError> {
    let resolved = resolve_camera(world, view, camera)?;
    validate_view_frame(time, &resolved)?;
    if viewport.len() != 2
        || viewport
            .iter()
            .any(|v| !v.is_finite() || *v <= 0. || *v > 4096.)
    {
        return Err(error("Invalid resident logical viewport"));
    }
    let m = model(world, view)?;
    if (inputs.len() != m.instance.actors.len() * 64 && !(inputs.len() == 64 && local_roster(&m)))
        || inputs.iter().any(|v| !v.is_finite())
    {
        return Err(error("Invalid actor input batch"));
    }
    let session = m.session;
    simulation::validate(world, session)?;
    set_actor_inputs(world, view, inputs, viewport)?;
    frame(world, view, time, camera)?;
    activate_prepared_world(world, view).map_err(error)?;
    Ok(())
}
pub(crate) fn hud_portrait(world: &mut World, view: u32) -> Result<(), RuntimeError> {
    edit(world, view, |m| {
        if m.instance.actors.len() != 1 || !m.instance.sources.is_empty() {
            return Err("HUD portrait requires one character actor");
        }
        m.instance.role = m.instance.role.as_hud_portrait();
        Ok(())
    })
}
pub(crate) fn hud_prepare(
    world: &mut World,
    view: u32,
    time: f64,
    camera: &[f64],
    inputs: &[f64],
    antialiasing: bool,
) -> Result<(), RuntimeError> {
    let resolved = resolve_camera(world, view, camera)?;
    validate_view_frame(time, &resolved)?;
    if inputs.len() != 64 || inputs.iter().any(|v| !v.is_finite()) {
        return Err(error("Invalid HUD portrait motion"));
    }
    let active = world.resource::<views::Handles>().active;
    let m = get_model(world, view).ok_or_else(|| error("Stale HUD portrait"))?;
    if !m.instance.role.is_hud_portrait()
        || active == Some(view)
        || !active
            .and_then(|id| get_model(world, id))
            .is_some_and(|a| a.session == m.session)
    {
        return Err(error("Foreign HUD portrait session"));
    }
    {
        let model = get_model_mut(world, view).unwrap();
        model.instance.race_enabled = true;
        model.instance.race_outline_aa = antialiasing;
    }
    let result = actor_prepare(world, view, time, camera, inputs, &[67., 67.]);
    world.resource_mut::<views::Handles>().active = active;
    result
}
pub(crate) fn follow_prepare(
    world: &mut World,
    view: u32,
    time: u32,
    camera: &[f64],
    inputs: &[f64],
    surface: &str,
    viewport: &[f64],
) -> Result<(), RuntimeError> {
    if viewport.len() != 2
        || viewport
            .iter()
            .any(|v| !v.is_finite() || *v <= 0. || *v > 4096.)
    {
        return Err(error("Invalid resident logical viewport"));
    }
    let m = get_model(world, view).ok_or_else(|| error("Stale map"))?;
    simulation::validate(world, m.session)?;
    if inputs.len() != m.instance.actors.len() * 64
        || inputs.iter().any(|v| !v.is_finite())
        || camera.len() != 36
        || camera.iter().any(|v| !v.is_finite())
        || surface.len() > 1024
    {
        return Err(error("Invalid follow frame"));
    }
    let projection = get_model_mut(world, view)
        .unwrap()
        .instance
        .follow
        .frame(time, camera, surface)
        .map_err(error)?;
    actor_prepare(world, view, time as f64, &projection, inputs, viewport)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race_lifecycle;

    #[test]
    fn camera_and_kart_packets_keep_distinct_optional_tail_offsets() {
        for drift_random in [None, Some(123.)] {
            let prepared = PreparedKart {
                projection: std::array::from_fn(|i| i as f64),
                fov: 53.,
                pose: std::array::from_fn(|i| (54 + i) as f64),
                drift_random,
            };
            for (include_pose, len) in [(false, 54), (true, 70)] {
                let values = prepared.packet(include_pose);
                assert_eq!(values.len(), len + usize::from(drift_random.is_some()));
                assert_eq!(values.capacity(), values.len());
                assert!(values[..len]
                    .iter()
                    .enumerate()
                    .all(|(i, v)| *v == i as f64));
                assert_eq!(values.get(len).copied(), drift_random);
            }
        }
    }

    fn driver_view() -> (World, u32, u32, u32) {
        driver_view_with_sources(|_, _| {})
    }

    fn driver_view_with_sources(load: impl FnOnce(&mut World, u32)) -> (World, u32, u32, u32) {
        let session = 1;
        let mut world = World::new();
        world.insert_resource(crate::simulation::Owner {
            generation: session,
            active: true,
            ..Default::default()
        });
        world.init_resource::<race_lifecycle::Sessions>();
        world.init_resource::<crate::race_modes::ModeOwners>();
        world.init_resource::<views::Handles>();
        world.init_resource::<crate::gpu_publication::Queue>();
        core::in_world(&mut world, || {
            core::prepare();
            core::batch(&[51], &[1., 2., 0., 0., 0., 0.]).unwrap();
        });
        let race = race_lifecycle::create(&mut world, session, &[], true).unwrap();
        crate::engine_frame::commit(&mut world, session, race, true).unwrap();
        let mut config = vec![0.; 43];
        config[1] = -1.;
        race_lifecycle::closed::configure(&mut world, session, race, &config).unwrap();
        race_lifecycle::edit_driver_local(&mut world, session, race, |driver| {
            driver.camera_mode = 1;
            Ok(())
        })
        .unwrap();
        let view = views::create_view(&mut world).unwrap();
        crate::world_scene::create(&mut world, view, session, false).unwrap();
        load(&mut world, view);
        crate::world_scene::append_actor(
            &mut world,
            view,
            crate::actor_model::actor_component_tests::actor(),
        )
        .unwrap();
        (world, session, race, view)
    }

    #[test]
    fn desktop_item_playback_uses_the_simulation_epoch_and_leaves_world_sources_alone() {
        use openkart_simulation::race_driver::ScenePlacement;
        let mut scenes = vec![];
        let (mut world, _, _, view) = driver_view_with_sources(|world, view| {
            let data = crate::world_scene::classic_camera_tests::bytes(false, true);
            let asset = crate::asset_resources::ResourceAsset::new("track", &data).unwrap();
            let mut parent = ident().to_vec();
            parent.push(0.);
            for _ in 0..2 {
                scenes.push(raw_source(world, view, &asset, &parent, &[]).unwrap());
            }
        });
        let start = 12_000;
        command(&mut world, view, 0, 2000, 0.).unwrap();
        for (age, expected) in [(0, 10.), (75, 42.), (100, 42.)] {
            apply_scene_placements(
                &mut world,
                view,
                &[ScenePlacement {
                    scene: scenes[0],
                    parent: ident(),
                    restart_at: Some(start),
                    visible: true,
                }],
            )
            .unwrap();
            native_prepare_with_simulation_time(
                &mut world,
                view,
                2000 + age,
                start + age,
                &[800., 600., 250., 1., 0., 0.],
            )
            .unwrap();
            for &scene in &scenes {
                assert_eq!(
                    core::scenes::matrix(&world, scene, 0).unwrap()[12],
                    expected
                );
            }
        }
        core::in_world(&mut world, core::reset);
    }

    #[test]
    fn projected_field_uses_native_camera_and_actors_without_simulating() {
        let (mut world, session, race, view) = driver_view();
        crate::world_scene::append_actor(
            &mut world,
            view,
            crate::actor_model::actor_component_tests::actor(),
        )
        .unwrap();
        crate::world_scene::participants::race_participants(&mut world, view, race, &[1], &[])
            .unwrap();
        let frame = crate::RolloutFrame {
            phase: 2,
            draft: openkart_rules::slipstream::Output {
                charging: true,
                scale: 1.1,
                hud_active: false,
            },
            camera_mode: 1,
            average_wheel_hit_normal: [0., 1., 0.],
            time_ms: 13_000.,
            position: [4., 5., 6.],
            forward: [0., 0., -1.],
            right: [1., 0., 0.],
            up: [0., 1., 0.],
            ..Default::default()
        };
        let peer = crate::RolloutFrame {
            draft: openkart_rules::slipstream::Output {
                charging: false,
                scale: 1.,
                hud_active: true,
            },
            position: [11., 12., 13.],
            ..frame
        };
        let physics = |world: &mut World| {
            let (n, f) = crate::physics_observation::snapshot(world).unwrap();
            (n.map(f64::to_bits), f)
        };
        let before = physics(&mut world);
        let project = crate::world_scene::participants::project;
        let mut query = bevy::ecs::system::SystemState::<
            Query<&race_lifecycle::closed::grid::RaceField>,
        >::new(&mut world);
        let mut drafts = |world: &World| {
            let fields = query.get(world);
            let model = get_model(world, view).unwrap();
            let roster = model.instance.participants.as_ref().unwrap();
            [0, 1].map(|actor| {
                roster
                    .draft(actor, model.instance.projection.as_ref(), &fields)
                    .unwrap()
            })
        };
        project(&mut world, view, &[frame, peer], 200, None).unwrap();
        assert_eq!(drafts(&world), [(true, false), (false, true)]);
        let mut corrected = frame;
        corrected.reset_kart_action = true;
        project(&mut world, view, &[corrected, peer], 200, None).unwrap();
        assert_eq!(drafts(&world), [(false, false), (false, true)]);
        project(&mut world, view, &[frame, peer], 200, None).unwrap();
        assert!(project(&mut world, view, &[frame], 201, None).is_err());
        assert!(project(
            &mut world,
            view,
            &[frame, crate::RolloutFrame::default()],
            201,
            None
        )
        .is_err());
        let viewport = [800., 600., 250., 1., 0., 0.];
        let a = native_prepare(&mut world, view, 3000, &viewport).unwrap();
        assert_eq!(
            &actor(&world, view, 0).unwrap().input[24..27],
            &frame.position
        );
        assert_eq!(
            &actor(&world, view, 1).unwrap().input[24..27],
            &peer.position
        );
        // Following a different kart changes only the camera. A locked lens
        // must keep its transform while a newer sample moves the tracked car.
        let watch = |seat, fixed_camera| {
            Some(openkart_race_hud::presentation::ObserverView {
                seat,
                fixed_camera,
                settled: false,
            })
        };
        assert!(project(&mut world, view, &[frame, peer], 200, watch(2, false)).is_err());
        project(&mut world, view, &[frame, peer], 200, watch(1, false)).unwrap();
        let followed = native_prepare(&mut world, view, 3000, &viewport).unwrap();
        assert_ne!(&a[..53], &followed[..53]);
        let mut moved = peer;
        moved.position[0] += 15.;
        project(&mut world, view, &[frame, moved], 201, watch(1, true)).unwrap();
        let fixed = native_prepare(&mut world, view, 3016, &viewport).unwrap();
        assert_eq!(&followed[..53], &fixed[..53]);
        assert_eq!(
            &actor(&world, view, 0).unwrap().input[24..27],
            &frame.position
        );
        assert_eq!(
            &actor(&world, view, 1).unwrap().input[24..27],
            &moved.position
        );
        project(&mut world, view, &[peer, frame], 201, None).unwrap();
        assert_eq!(drafts(&world), [(false, true), (true, false)]);
        let b = native_prepare(&mut world, view, 3016, &viewport).unwrap();
        assert_ne!(&a[..53], &b[..53]);
        assert_eq!(
            &actor(&world, view, 1).unwrap().input[24..27],
            &frame.position
        );
        assert_eq!(physics(&mut world), before);
        assert_eq!(
            race_lifecycle::read(&world, session, race).unwrap().state[0],
            0.
        );
        core::in_world(&mut world, core::reset);
    }

    #[test]
    fn projected_rider_reuses_native_blink_suspension_and_finish_motion() {
        let (mut world, session, race, view) = driver_view();
        crate::world_scene::append_actor(
            &mut world,
            view,
            crate::actor_model::actor_component_tests::actor(),
        )
        .unwrap();
        crate::world_scene::participants::race_participants(&mut world, view, race, &[1], &[])
            .unwrap();
        let (hidden, visible, finish) =
            race_lifecycle::edit_driver_local(&mut world, session, race, |driver| {
                driver.reset_phase = 1.;
                driver.reset_start = 10_250.;
                let hidden = crate::RiderPose::capture(driver, 10_350);
                let visible = crate::RiderPose::capture(driver, 10_450);
                driver.reset_phase = 0.;
                driver.finish_motion =
                    openkart_race_hud::finish::FinishOutcome::BeatTarget.rider_motion();
                let finish = crate::RiderPose::capture(driver, 15_000);
                assert_eq!(driver.finish_motion, finish.finish_motion);
                driver.finish_motion = 0;
                Ok((hidden, visible, finish))
            })
            .unwrap();
        assert!(hidden.resetting && !hidden.visible);
        assert!(visible.resetting && visible.visible);

        let mut values = [0.; 512];
        values[387] = -0.5;
        values[210..214].copy_from_slice(&[0.25, 0.5, 0.75, 1.]);
        values[224] = 0.625;
        let frame = crate::RolloutFrame {
            phase: 2,
            camera_mode: 1,
            time_ms: 10_350.,
            position: [4., 5., 6.],
            forward: [0., 0., -1.],
            right: [1., 0., 0.],
            up: [0., 1., 0.],
            average_wheel_hit_normal: [0., 1., 0.],
            rider: Some(hidden),
            motion: Some(crate::KartMotion::capture(&values, &[0; 36])),
            ..Default::default()
        };
        let peer = crate::RolloutFrame {
            rider: Some(visible),
            ..frame
        };
        let project = crate::world_scene::participants::project;
        let viewport = [800., 600., 250., 1., 0., 0.];
        project(&mut world, view, &[frame, peer], 20, None).unwrap();
        native_prepare(&mut world, view, 350, &viewport).unwrap();
        for (i, rider) in [hidden, visible].into_iter().enumerate() {
            let input = &actor(&world, view, i).unwrap().input;
            assert_eq!(input[41], f64::from(rider.visible));
            assert_eq!(&input[31..35], &values[210..214]);
            assert_eq!(input[1], values[387]);
            assert_eq!(input[36], values[224]);
        }
        let arrived = crate::RolloutFrame {
            phase: 3,
            time_ms: 15_000.,
            finish_ms: Some(2_000.),
            elapsed_ms: 2_000.,
            rider: Some(finish),
            ..frame
        };
        for (time, event) in [(5_000, f64::from(finish.finish_motion)), (5_016, 0.)] {
            project(&mut world, view, &[arrived, arrived], 21, None).unwrap();
            native_prepare(&mut world, view, time, &viewport).unwrap();
            for i in 0..2 {
                assert_eq!(actor(&world, view, i).unwrap().input[9], event);
            }
        }
        core::in_world(&mut world, core::reset);
    }

    #[test]
    fn paused_and_unpaused_follow_camera_prepare_keep_projection_and_aspect() {
        let (mut world, session, race, view) = driver_view();
        let source = [40., 50., 60., 0., 0., 0., 1., 63., 0.5, 250.];
        let archived = crate::race_sample::camera_projection(&source, &[4., 3.]).unwrap();
        // op 8 installs a valid paused lifecycle snapshot (resume phase 2).
        let mut snapshot = vec![0.; 17];
        snapshot[0] = 2.;
        race_lifecycle::command(&mut world, session, race, 8, &snapshot).unwrap();
        let instance = &mut get_model_mut(&mut world, view).unwrap().instance;
        instance.follow.camera = archived.to_vec();
        instance.follow.vertical_fov = source[7];
        assert!(instance.race_camera.viewport_far(0.).is_err());
        instance.race_camera.default_far = Some(1800.);
        instance.race_camera.reset();
        assert_eq!(instance.race_camera.viewport_far(0.).unwrap(), 1800.);
        assert_eq!(instance.race_camera.viewport_far(250.).unwrap(), 250.);
        let viewport = [800., 600., 0., 1., 0., 0.];
        let paused = native_prepare(&mut world, view, 100, &viewport).unwrap();
        assert_eq!(paused.len(), 54);
        assert_eq!(
            paused[..53],
            archived,
            "paused preparation keeps the archived follow projection"
        );
        assert_eq!(
            get_model(&world, view).unwrap().instance.follow.camera,
            archived.to_vec()
        );
        let mut trace = viewport.to_vec();
        trace.push(1.);
        let observed = native_view_prepare(&mut world, view, 100, &trace).unwrap();
        assert_eq!(
            observed[..10],
            crate::race_sample::camera_observation(&paused[..53], paused[53]).unwrap()
        );
        assert_eq!(observed[10..], [-paused[40], -paused[41], -paused[42]]);
        let wide_viewport = [1600., 600., 250., 1., 0., 0.];
        let wide = crate::actor_camera::refit_race_projection(&archived, 1600. / 600.).unwrap();
        let paused_wide = native_prepare(&mut world, view, 101, &wide_viewport).unwrap();
        assert_eq!(paused_wide[..53], wide);
        assert_eq!(
            get_model(&world, view).unwrap().instance.follow.camera,
            wide.to_vec()
        );
        race_lifecycle::command(&mut world, session, race, 3, &[0.]).unwrap();
        let live = native_prepare(&mut world, view, 100, &viewport).unwrap();
        assert_eq!(live.len(), 54);
        assert!(live[..53].iter().all(|value| value.is_finite()));
        assert_ne!(
            live[..53],
            paused[..53],
            "unpaused preparation advances the follow camera"
        );
        let source = crate::race_sample::camera_observation(&live[..53], live[53]).unwrap();
        assert!((source[9] - 1800.).abs() < 1.);
        core::in_world(&mut world, core::reset);
    }
}

// Primary, local peers and remote input-driven competitors share the same
// actor projection, including reset visibility, suspension and rider motion.
fn fill_actor_packet(packet: &mut [f64; 31], p: &crate::race_lifecycle::closed::Presentation) {
    packet[3] = (p.mode == 1) as u8 as f64;
    packet[4] = p.paused as u8 as f64;
    fill_rider_packet(packet, &p.rider);
}

fn fill_rider_packet(packet: &mut [f64; 31], rider: &crate::RiderPose) {
    packet[5] = f64::from(rider.visible);
    packet[6] = f64::from(rider.visual_mode);
    packet[7..10].copy_from_slice(&rider.scale);
    packet[10..13].copy_from_slice(&rider.secondary);
    packet[13] = f64::from(rider.finish_motion);
    packet[15..31].copy_from_slice(&rider.affect.unwrap_or([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]));
}

pub(crate) fn driver_actor(
    physics: core::physics::PhysicsRead<'_>,
    p: &crate::race_lifecycle::closed::Presentation,
) -> Result<[f64; 64], RuntimeError> {
    let mut packet = [0.; 31];
    fill_actor_packet(&mut packet, p);
    live_actor(physics.numbers(), &physics.flags().map(f64::from), &packet)
}

fn live_actor(v: &[f64], flags: &[f64], packet: &[f64]) -> Result<[f64; 64], RuntimeError> {
    if v[..18].iter().any(|v| !v.is_finite()) {
        return Err(error("Invalid numerical kart pose"));
    }
    let f = |x: f64| (x as f32) as f64;
    let r = &v[9..12];
    let fw = &v[12..15];
    let up = &v[15..18];
    let matrix = [
        r[0], -r[2], r[1], 0., -fw[0], fw[2], -fw[1], 0., up[0], -up[2], up[1], 0., 0., 0., 0., 1.,
    ];
    let mut affect = [0.; 16];
    affect.copy_from_slice(&packet[15..31]);
    let m = core::matrix_multiply(matrix, affect);
    let scale = &packet[7..10];
    let root = [
        f(m[0] * scale[0]),
        f(m[2] * scale[0]),
        -f(m[1] * scale[0]),
        0.,
        f(m[8] * scale[1]),
        f(m[10] * scale[1]),
        -f(m[9] * scale[1]),
        0.,
        -f(m[4] * scale[2]),
        -f(m[6] * scale[2]),
        f(m[5] * scale[2]),
        0.,
        v[0],
        v[1],
        v[2],
        1.,
    ];
    let mut actor = [0.; 64];
    actor[..11].copy_from_slice(&crate::race_sample::live_actor_motion(v, flags, packet));
    actor[12..28].copy_from_slice(&root);
    actor[28..31].copy_from_slice(&v[3..6]);
    actor[31..35].copy_from_slice(&v[210..214]);
    actor[35] = v[32 + 24];
    actor[36] = v[224];
    actor[37] = 0.;
    actor[38] = 1.;
    actor[39] = 1.;
    actor[40] = 1.;
    actor[41] = packet[5];
    actor[42] = v[426];
    actor[43] = v[424];
    actor[44] = v[425];
    actor[46] = 1.;
    if actor.iter().any(|v| !v.is_finite()) {
        return Err(error("Invalid numerical actor inputs"));
    }

    Ok(actor)
}

pub(super) fn validate_driver(f: &crate::RolloutFrame) -> Result<(), RuntimeError> {
    let valid_axis = |axis: [f64; 3]| {
        let length_squared = axis.iter().map(|x| x * x).sum::<f64>();
        length_squared.is_finite() && length_squared > 0.
    };
    if f.phase > 5
        || !f.valid_presentation()
        || f.camera_mode > 2
        || [f.position, f.velocity, f.slots, f.average_wheel_hit_normal]
            .iter()
            .flatten()
            .any(|x| !x.is_finite())
        || ![f.right, f.forward, f.up].into_iter().all(valid_axis)
        || ![
            f.speed_kmh,
            f.gauge_ratio,
            f.continuous_distance,
            f.time_ms,
            f.elapsed_ms,
        ]
        .iter()
        .all(|x| x.is_finite())
        || [f.finish_ms, f.countdown_start_ms]
            .into_iter()
            .flatten()
            .any(|x| !x.is_finite() || x < 0.)
    {
        return Err(error("Invalid projected driver frame"));
    }
    Ok(())
}

/// Overlay the sampled values on the admitted kart's display copy. Keep
/// authored chassis dimensions, ride height and camera tuning from that kart.
pub(super) fn project_body(v: &mut [f64], frame: &crate::RolloutFrame) {
    v[..3].copy_from_slice(&frame.position);
    v[3..6].copy_from_slice(&frame.velocity);
    v[9..12].copy_from_slice(&frame.right);
    v[12..15].copy_from_slice(&frame.forward);
    v[15..18].copy_from_slice(&frame.up);
}

fn project_observation(v: &mut [f64; 512], flags: &mut [u8; 36], frame: &crate::RolloutFrame) {
    project_body(v, frame);
    if let Some(motion) = &frame.motion {
        motion.apply(v, flags);
    }
    v[32 + 57] = frame.speed_kmh;
    v[32 + 35] = f64::from(frame.booster_state);
    v[195..198].copy_from_slice(&frame.average_wheel_hit_normal);
    v[222] = f64::from(frame.wheel_contact);
    v[223] = frame.gauge_ratio;
    v[226] = f64::from(frame.drifting);
    v[240..243].copy_from_slice(&frame.slots);
}

pub(crate) fn sample_actor(
    mut v: [f64; 512],
    mut flags: [u8; 36],
    f: &crate::RolloutFrame,
) -> Result<[f64; 64], RuntimeError> {
    project_observation(&mut v, &mut flags, f);
    let mut packet = [0.; 31];
    if let Some(rider) = &f.rider {
        fill_rider_packet(&mut packet, rider);
    } else {
        packet[5] = 1.;
        packet[7..10].fill(1.);
        for i in 0..4 {
            packet[15 + i * 5] = 1.;
        }
    }
    live_actor(&v, &flags.map(f64::from), &packet)
}

fn camera_input(v: &[f64; 512], flags: &[f64; 36], packet: &[f64; 31], native: bool) -> [f64; 36] {
    let mut camera = [0.; 36];
    camera[..3].copy_from_slice(&v[..3]);
    camera[3..6].copy_from_slice(&v[9..12]);
    camera[6..9].copy_from_slice(&v[12..15]);
    camera[9..12].copy_from_slice(&v[15..18]);
    camera[12..15].copy_from_slice(&v[3..6]);
    camera[15] = v[32 + 63];
    camera[16] = v[222];
    camera[17] = v[281];
    camera[18] = flags[18];
    camera[19] = flags[19];
    camera[20..23].copy_from_slice(&v[195..198]);
    camera[23] = v[32 + 20];
    camera[24] = v[32 + 35];
    camera[25] = flags[6];
    camera[27..30].copy_from_slice(&packet[10..13]);
    camera[30] = packet[0] / packet[1];
    camera[31] = packet[2];
    camera[33] = if native { 1. } else { 0. };
    camera[34] = 1.;
    camera[35] = v[348];

    camera
}

/// A second chase lens on an already prepared world. Its filters and redraw
/// cache belong to the viewport. It cannot advance the field or consume FX.
#[derive(Default)]
pub struct DriverCamera {
    follow: crate::actor_camera::Follow,
    cached: crate::race_camera_frame::Frame,
}

impl DriverCamera {
    pub fn project(
        &mut self,
        renderer: &mut crate::BevyRenderer,
        view: u32,
        parent: u32,
        frame: &crate::RolloutFrame,
        time: u32,
        size: [u32; 2],
        far: f64,
        adaptive_fov: bool,
    ) -> Result<(), RuntimeError> {
        validate_driver(frame)?;
        let rider = frame.rider.as_ref().ok_or("Missing local driver pose")?;
        let viewport = size.map(f64::from);
        let aspect = viewport[0] / viewport[1];
        let paused = frame.phase == 5;
        let key = [
            time as f64,
            rider.pose_revision as f64,
            1.,
            f64::from(paused),
            far,
            f64::from(adaptive_fov),
            -1.,
        ];
        let camera = if let Some((camera, _)) = self.cached.sample(key, aspect).map_err(error)? {
            camera
        } else if paused && !self.follow.camera.is_empty() {
            crate::actor_camera::refit_race_projection(&self.follow.camera, aspect)
                .map_err(error)?
        } else {
            let mut values = [0.; 512];
            let mut flags = [0; 36];
            project_observation(&mut values, &mut flags, frame);
            let mut packet = [0.; 31];
            packet[..2].copy_from_slice(&viewport);
            packet[2] = far;
            fill_rider_packet(&mut packet, rider);
            let input = camera_input(&values, &flags.map(f64::from), &packet, true);
            self.follow.adaptive_fov = adaptive_fov;
            if frame.reset_kart_action {
                self.follow.reset();
            }
            let camera = self
                .follow
                .frame_with_fairy(time, &input, "", None)
                .map_err(error)?;
            self.cached
                .remember(key, &camera, self.follow.vertical_fov)
                .map_err(error)?;
            camera
        };
        renderer.map_project(view, parent, &camera, &viewport, true)?;
        Ok(())
    }
}

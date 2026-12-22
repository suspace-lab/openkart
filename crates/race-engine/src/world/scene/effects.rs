//! Direct same-World factor/weather consumers. Compatibility facades keep only
//! explicit semantic commands and observations; frame vertices never visit host.
use super::{error, AssetAccess, ModelParts, ViewCamera};
use crate::process_fx::{self, Body, WeatherDraw, WeatherInput};
use crate::RuntimeError;
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
#[derive(Clone)]
pub struct Effects {
    ids: [u32; 8],
    draws: [Option<(usize, usize)>; 3],
    axis_gate: bool,
    replay: bool,
    subject: u32,
    epoch: Option<u32>,
    last: Option<u32>,
    chargers: Vec<super::charger_owner::Charger>,
    environment: Option<EnvironmentState>,
}
#[derive(Clone, Default)]
struct EnvironmentState {
    rain_on_start: bool,
    flash: u32,
    camera_surface: String,
    camera_offset: [f64; 3],
    observed_route: Option<u32>,
    seed: u32,
}

impl Effects {
    pub(super) fn reset(&mut self, time: u32) {
        self.epoch = Some(time);
        self.last = None;
        for charger in &mut self.chargers {
            charger.active = false;
            charger.next = false;
        }
    }
}

pub(super) fn reset(world: &mut World, view: u32, time: u32) -> Result<(), RuntimeError> {
    let (ids, session, environment) = {
        let model = crate::world_scene::get_model(world, view)
            .ok_or_else(|| error("Stale effect view"))?;
        let Some(config) = model.instance.effects.as_ref() else {
            return Ok(());
        };
        (config.ids, model.session, config.environment.clone())
    };
    let route = if environment.is_some() {
        crate::race_lifecycle::route_presentation(world, session).unwrap_or_default()
    } else {
        openkart_simulation::race_driver::RoutePresentation::default()
    };
    let (seed, rain_on_start) = environment
        .as_ref()
        .map(|state| (state.seed, state.rain_on_start))
        .unwrap_or((0, true));
    if world.get_resource::<process_fx::FxOwners>().is_some() {
        world
            .resource_mut::<process_fx::FxOwners>()
            .reset_race(ids, seed, rain_on_start, route)?;
    }
    let model = crate::world_scene::get_native_model_mut(world, view)
        .ok_or_else(|| error("Stale effect view"))?;
    if let Some(config) = model.instance.effects.as_mut() {
        config.reset(time);
        if let Some(environment) = config.environment.as_mut() {
            environment.flash = route.flash;
            environment.camera_surface.clear();
            environment.camera_offset = [0.; 3];
        }
    }
    Ok(())
}

pub(crate) fn environment_evidence(
    instance: &super::SceneInstance,
    submitted: impl Fn(usize) -> u32,
) -> [Option<u32>; 3] {
    instance.effects.as_ref().map_or([None; 3], |config| {
        config.draws.map(|binding| binding.map(|(_, draw)| submitted(draw)))
    })
}

pub(crate) fn environment_factors(
    world: &World,
    instance: &super::SceneInstance,
) -> Option<serde_json::Value> {
    let config = instance.effects.as_ref()?;
    let environment = config.environment.as_ref()?;
    Some(serde_json::json!({
        "flash": environment.flash,
        "light": process_fx::light_evidence(world, config.ids[1]),
        "cameraSurface": environment.camera_surface,
        "cameraOffset": environment.camera_offset,
    }))
}

pub(super) fn local_charger_sources(instance: &super::SceneInstance) -> impl Iterator<Item = usize> + '_ {
    instance.effects.iter().flat_map(|config| &config.chargers)
        .filter(|row| row.actor == 0 && row.pose == 0).map(|row| row.source)
}

pub fn effects(
    world: &mut World,
    view: u32,
    ids: &[u32],
    bindings: &[f64],
) -> Result<(), RuntimeError> {
    configure_effects(world, view, ids, bindings, None)
}

pub(crate) fn race_environment(
    world: &mut World,
    view: u32,
    ids: &[u32; 8],
    bindings: &[f64; 9],
    rain_on_start: bool,
    observed_route: Option<u32>,
    seed: u32,
) -> Result<(), RuntimeError> {
    configure_effects(world, view, ids, bindings, Some(EnvironmentState {
        rain_on_start,
        observed_route,
        seed,
        ..Default::default()
    }))
}

pub(crate) fn observed_environment_subject(
    world: &mut World,
    view: u32,
    subject: u32,
    route: u32,
) -> Result<(), RuntimeError> {
    let model = crate::world_scene::get_model(world, view).ok_or_else(|| error("Stale observed environment view"))?;
    if subject == 0 {
        return Err(error("Observed environment subject missing"));
    }
    crate::replay_runtime::validate_environment_route(world, model.session, route)?;
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    let config = model.instance.effects.as_mut().filter(|config| config.replay)
        .ok_or_else(|| error("Observed environment not configured"))?;
    let environment = config.environment.as_mut().filter(|state| state.observed_route.is_some())
        .ok_or_else(|| error("Observed environment route not configured"))?;
    if config.subject != subject || environment.observed_route != Some(route) {
        environment.observed_route = Some(route);
        config.subject = subject;
        config.last = None;
    }
    Ok(())
}

pub(crate) fn validate_race_environment_view(world: &World, view: u32) -> Result<u32, RuntimeError> {
    let model = crate::world_scene::get_model(world, view).ok_or_else(|| error("Stale race environment view"))?;
    if model.view.sealed || model.instance.effects.as_ref().is_some_and(|old| old.ids != [0; 8]) {
        return Err(error("Race environment already configured or view sealed"));
    }
    crate::simulation::validate(world, model.session)?;
    Ok(model.session)
}

fn configure_effects(
    world: &mut World,
    view: u32,
    ids: &[u32],
    bindings: &[f64],
    environment: Option<EnvironmentState>,
) -> Result<(), RuntimeError> {
    if ids.len() != 8
        || bindings.len() < 9
        || (if bindings.get(9) == Some(&-23.) {
            (bindings.len() - 10) % 23 != 0
        } else {
            (bindings.len() - 9) % 22 != 0
        })
        || bindings.iter().any(|v| !v.is_finite())
        || ![0., 1.].contains(&bindings[6])
        || ![0., 1.].contains(&bindings[7])
        || bindings[8] < 0.
        || bindings[8] > u32::MAX as f64
        || bindings[8].fract() != 0.
    {
        return Err(error("Process draw binding layout"));
    }
    let ids: [u32; 8] = ids.try_into().unwrap();
    for (index, kind) in [
        "random", "light", "shake", "wave", "rain", "snow", "lens", "sample",
    ]
    .into_iter()
    .enumerate()
    {
        if ids[index] != 0 {
            process_fx::validate_kind(world, ids[index], kind)?;
        }
    }
    if ids[2] != 0 && ids[7] == 0 {
        return Err(error("Camera shake sample binding missing"));
    }
    let model =
        crate::world_scene::get_model(world, view).ok_or_else(|| error("Stale effect view"))?;
    crate::simulation::validate(world, model.session)?;
    let mut draws = [None; 3];
    for (index, pair) in bindings[..6].chunks_exact(2).enumerate() {
        if pair == [-1., -1.] {
            if ids[4 + index] != 0 {
                return Err(error("Native effect geometry binding missing"));
            }
            continue;
        }
        if pair.iter().any(|v| *v < 0. || v.fract() != 0.) || ids[4 + index] == 0 {
            return Err(error("Native effect resource binding"));
        }
        let geometry = pair[0] as usize;
        let draw = super::draw_binding(&model, pair[1], geometry).map_err(error)?;
        if geometry >= model.instance.geometries.len()
            || draw >= model.instance.draws.len()
            || model.instance.draws[draw].geometry != geometry
            || model.instance.materials[model.instance.draws[draw].material].values[26]
                != (if index == 2 { 4. } else { 3. })
        {
            return Err(error("Native effect shader/geometry binding"));
        }
        draws[index] = Some((geometry, draw));
    }
    if let Some(old) = &model.instance.effects {
        if environment.is_none() && old.environment.is_some() {
            return Err(error("Race environment owns native effect registration"));
        }
        if environment.is_none() && (old.draws != draws || old.replay != (bindings[7] != 0.)) {
            return Err(error("Native effect draw topology changed"));
        }
    }
    let actor_nodes = (0..model.instance.actors.len())
        .map(|index| super::actor(world, view, index).map(|actor| actor.matrices.len()))
        .collect::<Result<Vec<_>, _>>()?;
    // Cold configuration may register derived textures. Per-frame writers still
    // borrow immutable SceneAssets through get_native_model_mut.
    let mut model = crate::world_scene::get_model_mut(world, view).unwrap();
    let mut chargers =
        super::charger_owner::parse(&mut model, &bindings[9..], &actor_nodes).map_err(error)?;
    if let Some(old) = &model.instance.effects {
        if environment.is_none()
            && (old.chargers.len() != chargers.len()
                || old.chargers.iter().zip(&chargers)
                    .any(|(a, b)| a.actor != b.actor || a.source != b.source || a.pose != b.pose))
        {
            return Err(error("Charger topology changed"));
        }
        chargers = old.chargers.clone();
    }
    // Late configuration can turn a resident static geometry into a dynamic
    // output or mirror its PNG bytes. Publish that structural transition even
    // on a later partial error; extraction must rebuild its membership list.
    if model.instance.effects.is_none()
        || draws
            .iter()
            .flatten()
            .any(|(geometry, _)| !model.instance.geometries[*geometry].dynamic)
    {
        model.view.resource_generation = model.view.resource_generation.wrapping_add(1);
    }
    if model.instance.effects.is_none() {
        super::charger_owner::configure_resources(&mut model, &chargers).map_err(error)?;
        super::mark_display_effect_sources(
            model.instance,
            chargers.iter().map(|charger| charger.source),
        );
    }
    for (_, draw) in draws.iter().flatten() {
        model.instance.draws[*draw].display_space_effect = true;
    }
    let epoch = model.instance.effects.as_ref().and_then(|old| old.epoch);
    let last = model.instance.effects.as_ref().and_then(|old| {
        if old.subject == bindings[8] as u32 && old.ids[1] == ids[1] {
            old.last
        } else {
            None
        }
    });
    for (geometry, _) in draws.iter().flatten() {
        model.instance.geometries[*geometry].dynamic = true;
    }
    model.instance.effects = Some(Effects {
        ids,
        draws,
        axis_gate: bindings[6] != 0.,
        replay: bindings[7] != 0.,
        subject: bindings[8] as u32,
        epoch,
        last,
        chargers,
        environment,
    });
    Ok(())
}
fn wave_axis_gate(ordinary_solo: bool, profile: f64, shared_environment: bool, legacy: bool) -> bool {
    use openkart_simulation::driving_camera::DrivingLens;
    legacy
        || ordinary_solo && DrivingLens::from_code(profile).is_some()
        || shared_environment && matches!(profile, 0. | 3.)
}

#[test]
fn ordinary_wave_axes_use_every_admitted_camera_profile() {
    for profile in [0., 1., 2., 3.] {
        assert!(wave_axis_gate(true, profile, true, false));
        assert!(wave_axis_gate(true, profile, false, false));
        assert!(!wave_axis_gate(false, profile, false, false));
        assert!(wave_axis_gate(false, profile, false, true));
        assert_eq!(wave_axis_gate(false, profile, true, false), matches!(profile, 0. | 3.));
    }
    assert!(!wave_axis_gate(true, -1., true, false));
}

pub(crate) fn effects_camera(
    world: &mut World,
    view: u32,
    time: f64,
    surface: &str,
    packet: &[f64],
    profile: f64,
    ordinary_solo: bool,
) -> Result<[f64; 3], RuntimeError> {
    if packet.len() != 12 || packet.iter().any(|v| !v.is_finite()) {
        return Err(error("Camera effect body"));
    }
    let config = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale camera effect view"))?
        .instance
        .effects
        .clone();
    let Some(config) = config else {
        return Ok(packet[..3].try_into().unwrap());
    };
    let body = Body {
        position: packet[..3].try_into().unwrap(),
        right: packet[3..6].try_into().unwrap(),
        forward: packet[6..9].try_into().unwrap(),
        up: packet[9..12].try_into().unwrap(),
        state: 0,
    };
    let axis_gate = wave_axis_gate(
        ordinary_solo,
        profile,
        config.environment.is_some(),
        config.axis_gate,
    );
    if let Some(state) = &config.environment {
        if state.camera_surface != surface {
            process_fx::camera_surface_transition(world, config.ids[2], config.ids[3], &state.camera_surface, surface)?;
            crate::world_scene::get_native_model_mut(world, view).unwrap().instance.effects
                .as_mut().unwrap().environment.as_mut().unwrap().camera_surface = surface.to_owned();
        }
    }
    let shake = if config.ids[2] != 0 {
        process_fx::shake_update(world, config.ids[2], time, surface, config.ids[7])?
    } else {
        [0.; 3]
    };
    let f = crate::actor_math::f;
    let position = std::array::from_fn(|axis| f(body.position[axis] + shake[axis]));
    let position = if config.ids[3] != 0 {
        process_fx::wave_update(
            world,
            config.ids[3],
            time,
            surface,
            body,
            position,
            axis_gate,
        )?
    } else {
        position
    };
    if config.environment.is_some() {
        let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
        let environment = model.instance.effects.as_mut().unwrap().environment.as_mut().unwrap();
        environment.camera_offset = std::array::from_fn(|axis| position[axis] - body.position[axis]);
    }
    Ok(position)
}
fn replay_body(pose: crate::replay_runtime::ActorPose) -> Body {
    let b = pose.basis;
    let f = crate::actor_math::f;
    let state = pose
        .display
        .physics_state()
        .map(core::number_word)
        .unwrap_or_else(|| {
            if pose.status & 8192 != 0 && pose.status & 4096 == 0 {
                10
            } else {
                [0, 3, 4, 2, 18, 13, 14, 1][(pose.status & 7) as usize]
            }
        });
    Body {
        position: [pose.position[0], pose.position[2], f(-pose.position[1])],
        right: [b[0][0], b[0][2], f(-b[0][1])],
        forward: [f(-b[1][0]), f(-b[1][2]), b[1][1]],
        up: [b[2][0], b[2][2], f(-b[2][1])],
        state,
    }
}
pub(super) fn publish_instance(
    instance: &mut super::SceneInstance,
    binding: (usize, usize),
    data: WeatherDraw,
) -> Result<(), RuntimeError> {
    publish_columns(&mut instance.geometries, &mut instance.draws, binding, data)
}
pub(super) fn publish_columns(
    geometries: &mut [super::Geometry],
    draws: &mut [super::Draw],
    binding: (usize, usize),
    data: WeatherDraw,
) -> Result<(), RuntimeError> {
    let (geometry, draw) = binding;
    let g = &mut geometries[geometry];
    if data.vertices.len() % 9 != 0
        || data.vertices.len() / 9 > g.vertex_capacity
        || data.count > g.indices.len()
        || data.count % 6 != 0
        || data.count / 6 * 4 > data.vertices.len() / 9
        || data.vertices.iter().any(|v| !v.is_finite())
    {
        return Err(error("Native effect vertex budget/value"));
    }
    g.vertices = data.vertices.into();
    draws[draw].count = if data.visible { data.count as u32 } else { 0 };
    Ok(())
}
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct EffectInputPreparation<'w, 's> {
    index: Res<'w, crate::views::Handles>,
    models: Query<
        'w,
        's,
        (
            &'static super::Model,
            &'static super::SceneAssets,
            &'static mut super::SceneInstance,
            &'static super::ViewPacket,
        ),
    >,
    factors: ResMut<'w, process_fx::FxOwners>,
    physics: core::physics::PhysicsReadParams<'w, 's>,
    drivers: crate::race_lifecycle::DriverParams<'w, 's>,
    replay: crate::replay_runtime::ReplayReadParams<'w>,
    replay_routes: crate::replay_runtime::ReplayRouteReadParams<'w, 's>,
    modes: crate::race_modes::ModeParams<'w, 's>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl EffectInputPreparation<'_, '_> {
    pub(crate) fn prepare(
        &mut self,
        view: u32,
        time: u32,
        camera: &ViewCamera,
    ) -> Result<(), RuntimeError> {
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale effect view"))?;
        let (identity, assets, mut instance, packet) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale effect view"))?;
        if instance.effects.is_none() {
            return Ok(());
        }
        let domains = super::ModelRef {
            session: identity.session,
            assets,
            instance: &instance,
            view: packet,
        }
        .preparation_domains();
        self.publications.mark(entity, domains);
        let super::SceneInstance {
            effects,
            projection,
            race_paused,
            race_fx,
            geometries,
            draws,
            ..
        } = &mut *instance;
        let config = effects.as_mut().unwrap();
        // Preserve each charger observation before light/RNG/weather, including
        // partial next/next_duration writes when a later participant is stale.
        for charger in &mut config.chargers {
            if charger.pose == 0 {
                if !self.drivers.has_driver(identity.session) {
                    return Err(error("Native charger state unavailable"));
                }
                let state = self
                    .physics
                    .read()
                    .and_then(|physics| physics.charger())
                    .map_err(|_| error("Native charger state unavailable"))?;
                charger.next = state.active;
                charger.next_duration = state.duration;
            } else {
                let pose = self
                    .replay
                    .actor_pose(charger.pose, &self.modes, &self.drivers)
                    .ok_or_else(|| error("Charger participant pose unavailable"))?;
                let (active, duration) = pose.display.charger();
                charger.next = active;
                charger.next_duration = duration.unwrap_or(charger.duration);
            }
        }
        let observed_route = config.environment.as_ref().and_then(|state| state.observed_route);
        let observed_reset = observed_route.is_some() && config.last.is_none_or(|last| time < last);
        let repeated = config.replay && config.last == Some(time);
        let advance = if config.replay {
            !repeated
        } else {
            !*race_paused && (config.environment.is_none() || config.last != Some(time))
        };
        if let Some(environment) = config.environment.as_mut() {
            if advance {
                let presentation = if let Some(route) = observed_route {
                    let presentation = self.replay_routes.environment(identity.session, route, time)
                        .ok_or_else(|| error("Observed weather route has no sampled state"))?;
                    if observed_reset {
                        self.factors.reset_observed_environment(config.ids, environment.seed, environment.rain_on_start)?;
                    }
                    presentation
                } else {
                    self.drivers.route_presentation(identity.session)
                        .ok_or_else(|| error("Native route presentation unavailable"))?
                };
                self.factors.route_environment(
                    [config.ids[1], config.ids[4], config.ids[5], config.ids[6]],
                    presentation,
                    environment.rain_on_start,
                    !observed_reset && environment.flash != presentation.flash,
                )?;
                environment.flash = presentation.flash;
            }
        }
        if config.ids[1] != 0
            && if config.environment.is_some() { advance } else { !config.replay || !repeated }
        {
            self.factors.light_update(config.ids[1])?;
        }
        // Staged WeatherDraw results are the existing semantic outputs. They
        // commit only after weather -> lens -> CRT sampling all succeed.
        let mut output = vec![];
        if (config.ids[4] != 0 && advance) || (config.ids[5] != 0 && (advance || repeated)) {
            let body = if let Some(sample) = projection.as_ref().filter(|_| config.subject == 0) {
                let f = &sample.primary;
                Body {
                    position: f.position,
                    right: f.right,
                    forward: f.forward,
                    up: f.up,
                    state: f.booster_state,
                }
            } else if config.subject == 0 {
                let physics = self.physics.read().map_err(error)?;
                let values = physics.numbers();
                Body {
                    position: values[..3].try_into().unwrap(),
                    right: values[9..12].try_into().unwrap(),
                    forward: values[12..15].try_into().unwrap(),
                    up: values[15..18].try_into().unwrap(),
                    state: core::number_word(values[67]),
                }
            } else {
                replay_body(
                    self.replay
                        .actor_pose(config.subject, &self.modes, &self.drivers)
                        .ok_or_else(|| error("Weather subject pose unavailable"))?,
                )
            };
            let epoch = *config.epoch.get_or_insert(time);
            let tick = if config.replay {
                time
            } else {
                time.wrapping_sub(epoch)
            };
            for index in 0..2 {
                if config.ids[4 + index] == 0 || index == 0 && !advance {
                    continue;
                }
                let data = self.factors.weather_frame(
                    config.ids[4 + index],
                    WeatherInput {
                        time: tick,
                        width: if config.replay {
                            packet.viewport[0]
                        } else {
                            800.
                        },
                        height: if config.replay {
                            packet.viewport[1]
                        } else {
                            600.
                        },
                        camera_view: camera.view,
                        camera_position: camera.world[12..15].try_into().unwrap(),
                        body,
                        mirror: index == 1 && repeated,
                    },
                )?;
                output.push((config.draws[index].unwrap(), data));
            }
        }
        if config.ids[6] != 0 {
            output.push((
                config.draws[2].unwrap(),
                self.factors.lens_frame(
                    config.ids[6],
                    camera.projection,
                    camera.view,
                    packet.viewport[0],
                    packet.viewport[1],
                )?,
            ));
        }
        let random = if config.ids[0] != 0 {
            Some(self.factors.random_state(config.ids[0])?)
        } else {
            None
        };
        for (binding, data) in output {
            publish_columns(geometries, draws, binding, data)?;
        }
        if let (Some(random), Some(fx)) = (random, race_fx.as_mut()) {
            fx.drift.random = random;
        }
        if config.environment.is_none() || advance {
            config.last = Some(time);
        }
        Ok(())
    }
}
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct FinishPreparation<'w, 's> {
    index: Res<'w, crate::views::Handles>,
    models: Query<
        'w,
        's,
        (
            &'static super::Model,
            &'static super::SceneAssets,
            &'static super::SceneInstance,
            &'static super::ViewPacket,
        ),
    >,
    effects: Option<ResMut<'w, crate::process_fx::FxOwners>>,
    physics: core::physics::DrivingFxParams<'w, 's>,
}
impl FinishPreparation<'_, '_> {
    pub(crate) fn finish(&mut self, view: u32) -> Result<(), RuntimeError> {
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale effect view"))?;
        let (_, _, instance, _) = self
            .models
            .get(entity)
            .map_err(|_| error("Stale effect view"))?;
        let state = instance.effects.as_ref().and_then(|effects| {
            instance
                .race_fx
                .as_ref()
                .map(|fx| (effects.ids[0], fx.drift.random))
        });
        if let Some((id, state)) = state {
            if id != 0 {
                self.effects
                    .as_mut()
                    .ok_or_else(|| error("Process CRT random owner missing"))?
                    .set_random_state(id, state)?;
            }
        }
        // A failed actor/effect/publication must leave one-shot gameplay
        // requests available to the retry. Acknowledge only after every
        // fallible preparation step and effect acceptance has succeeded.
        if (!instance.race_enabled || !instance.race_paused)
            && instance
                .vehicle_fx
                .as_ref()
                .is_some_and(|vehicles| vehicles.has_local())
        {
            self.physics.sample(true).map_err(error)?;
        }
        Ok(())
    }
}
// Optimization note (world-process-fx-scratch): keep original phase order, per-camera
// sample identity, fixed rain viewport and owned frame staging. Fused particle
// compute/scratch/zero-copy views are NOT_MEASURED; require RNG sequence, pause,
// repeats/subject reset, clip images/recovery and isolated CPU/GPU A/B.

pub(super) fn after_actors(
    model: &mut ModelParts<'_, impl AssetAccess>,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    time: u32,
) -> Result<(), &'static str> {
    let super::SceneInstance {
        effects,
        actors,
        race_enabled,
        race_paused,
        race_head_effect,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
        ..
    } = model.instance;
    if *race_enabled && *race_paused {
        return Ok(());
    }
    if let Some(effects) = effects.as_mut() {
        let mut columns = crate::race_fx::BoosterColumns {
            actors,
            head_effect: *race_head_effect,
            sources,
            geometries,
            materials,
            animations,
            controllers,
            morphs,
        };
        super::charger_owner::update_columns(&mut columns, scenes, &mut effects.chargers, time)?;
    }
    Ok(())
}

#[cfg(test)]
mod input_parameter_tests {
    use super::*;
    use bevy::ecs::system::SystemState;
    fn identity() -> [f64; 16] {
        [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ]
    }
    fn setup(physics: bool) -> (World, Entity, u32, u32, u32) {
        let mut world = World::new();
        world.insert_resource(crate::simulation::Owner {
            generation: 1,
            active: true,
            ..Default::default()
        });
        world.init_resource::<crate::race_lifecycle::Sessions>();
        world.init_resource::<crate::gpu_publication::Queue>();
        crate::race_modes::initialize_context_resources(&mut world);
        if physics {
            core::in_world(&mut world, core::prepare);
        }
        let random = process_fx::create(&mut world, "random", &[12345678.], "").unwrap();
        let light = process_fx::create(&mut world, "light", &[random as f64], "").unwrap();
        process_fx::command(&mut world, light, 0, &[], "").unwrap();
        let lens = process_fx::create(&mut world, "lens", &[0., 0., 0.], "").unwrap();
        process_fx::command(&mut world, lens, 1, &[1.], "").unwrap();
        let mut instance = super::super::SceneInstance::default();
        for _ in 0..2 {
            instance.geometries.push(super::super::Geometry {
                unculled_indices: None,
                skin: None,
                normals: vec![0.; 120].into(),
                dynamic: true,
                vertex_capacity: 40,
                index_capacity: 60,
                vertices: vec![0.; 360].into(),
                indices: (0..60).collect::<Vec<u32>>().into(),
            });
        }
        for geometry in 0..2 {
            instance.draws.push(super::super::Draw {
                source: crate::world_scene::DrawSource::Scene(0),
                node: 0,
                geometry,
                material: 0,
                first: 0,
                count: 60,
                bias: 0.,
                key_offset: 0.,
                sort_node: 0,
                transparent: false,
                phase: 0,
                display_space_effect: false,
                hud_marker: None,
            });
        }
        let assets = super::super::SceneAssets::default();
        let mut packet = super::super::ViewPacket::default();
        packet.viewport = [800., 600.];
        packet.public_draws = vec![0, 1];
        let mut values = vec![12345678., 1., 1., 0.2, 1., 0., 0., 0.];
        for _ in 0..6 {
            values.extend([1., 1.]);
        }
        values.push(0.);
        let mut model = ModelParts {
            session: 1,
            assets: &assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let fx = crate::race_fx::Fx::parse(&mut model, &values, 0).unwrap();
        instance.race_fx = Some(fx);
        instance.effects = Some(Effects {
            ids: [random, light, 0, 0, 0, 0, lens, 0],
            draws: [None, None, Some((0, 0))],
            axis_gate: false,
            replay: false,
            subject: 0,
            epoch: None,
            last: None,
            chargers: vec![],
            environment: None,
        });
        let entity = world
            .spawn((super::super::Model { session: 1 }, assets, instance, packet))
            .id();
        let mut models = crate::views::Handles::default();
        models.models.insert(7, entity);
        world.insert_resource(models);
        (world, entity, random, light, lens)
    }
    #[test]
    fn scheduled_effect_input_preserves_pause_repeat_rng_lens_geometry_and_resident_owner() {
        let (mut world, entity, random, light, lens) = setup(true);
        let (mut reference, _, ref_random, ref_light, ref_lens) = setup(false);
        assert_eq!((random, light, lens), (ref_random, ref_light, ref_lens));
        let mut params = SystemState::<EffectInputPreparation>::new(&mut world);
        let camera = ViewCamera {
            projection: identity(),
            view: identity(),
            world: identity(),
            frustum: [1., 1., 1., 100.],
            occlusion: 0.,
        };
        let before = world
            .get::<super::super::SceneInstance>(entity)
            .unwrap()
            .effects
            .as_ref()
            .unwrap() as *const Effects as usize;
        let mut last = None;
        for (time, replay, paused) in [
            (0, false, false),
            (17, false, true),
            (17, false, true),
            (34, true, false),
            (34, true, true),
            (1, true, false),
            (1, true, false),
            (50, false, false),
        ] {
            {
                let mut instance = world
                    .get_mut::<super::super::SceneInstance>(entity)
                    .unwrap();
                instance.race_paused = paused;
                instance.effects.as_mut().unwrap().replay = replay;
            }
            if !replay || last != Some(time) {
                process_fx::command(&mut reference, ref_light, 1, &[], "").unwrap();
            }
            let expected = process_fx::lens_frame(
                &mut reference,
                ref_lens,
                camera.projection,
                camera.view,
                800.,
                600.,
            )
            .unwrap();
            let expected_random = process_fx::random_state(&reference, ref_random).unwrap();
            params
                .get_mut(&mut world)
                .prepare(7, time, &camera)
                .unwrap();
            let instance = world.get::<super::super::SceneInstance>(entity).unwrap();
            assert_eq!(
                instance.geometries[0]
                    .vertices
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                expected
                    .vertices
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                instance.draws[0].count,
                if expected.visible {
                    expected.count as u32
                } else {
                    0
                }
            );
            assert_eq!(
                instance.race_fx.as_ref().unwrap().drift.random,
                expected_random
            );
            assert_eq!(
                process_fx::random_state(&world, random).unwrap(),
                expected_random
            );
            assert_eq!(instance.effects.as_ref().unwrap().last, Some(time));
            assert_eq!(
                instance.effects.as_ref().unwrap() as *const Effects as usize,
                before
            );
            last = Some(time);
        }
    }
}

/// Driving wind consumes the same stream before drift; hand off its updated
/// state so the drift reducer and final publication cannot restore an old seed.
pub(super) fn driving_random(
    instance: &mut super::SceneInstance,
    factors: &process_fx::FxOwners,
) -> Result<(), RuntimeError> {
    if let (Some(config), Some(fx)) = (&instance.effects, &mut instance.race_fx) {
        if config.ids[0] != 0 {
            fx.drift.random = factors.random_state(config.ids[0])?;
        }
    }
    Ok(())
}

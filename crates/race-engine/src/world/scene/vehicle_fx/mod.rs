//! Actual LampFlare and TailLampEffect consumers, after actor sampling and before
//! source hierarchy/uniform collection. No matrix or strip vertices cross host.
use super::*;
use serde::Deserialize;
mod driving;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    node: usize,
    geometry: usize,
    draw: usize,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vehicle {
    actor: usize,
    pose: u32,
    root: usize,
    lamp: u32,
    tail: u32,
    lamps: Vec<Binding>,
    tails: Vec<Binding>,
    #[serde(default)]
    driving: driving::Driving,
}
pub(super) struct Vehicles {
    rows: std::sync::Arc<[Vehicle]>,
    states: Vec<driving::State>,
}
impl Vehicles {
    pub(super) fn has_local(&self) -> bool {
        self.rows.iter().any(|vehicle| vehicle.pose == 0)
    }
}

pub(crate) fn local_wind_draw(instance: &SceneInstance) -> Option<usize> {
    instance.vehicle_fx.as_ref()?.rows.iter()
        .find(|row| row.actor == 0 && row.pose == 0)?.driving.wind_draw()
}

pub(crate) fn local_vehicle_evidence(
    instance: &SceneInstance,
    submitted: impl Fn(usize) -> u32,
) -> serde_json::Value {
    let mut draws = Vec::new();
    let mut sources = Vec::new();
    if let Some(row) = instance.vehicle_fx.as_ref()
        .and_then(|fx| fx.rows.iter().find(|row| row.actor == 0 && row.pose == 0))
    {
        draws.extend(row.lamps.iter().map(|binding| ("lampFlare", binding.draw)));
        draws.extend(row.tails.iter().map(|binding| ("tailLamp", binding.draw)));
        row.driving.evidence_draws(&mut draws);
        row.driving.evidence_sources(&mut sources);
    }
    sources.extend(super::effects_owner::local_charger_sources(instance).map(|source| ("charger", source)));
    let mut counts = std::collections::BTreeMap::new();
    for (name, draw) in draws {
        *counts.entry(name).or_insert(0) += submitted(draw);
    }
    let mut visible = std::collections::BTreeMap::new();
    for (name, source) in sources {
        let enabled = instance.sources[source].visible;
        *visible.entry(name).or_insert(0) += usize::from(enabled);
        *counts.entry(name).or_insert(0) += instance.draws.iter().enumerate()
            .filter(|(_, draw)| draw.source.scene() == Some(source))
            .map(|(draw, _)| submitted(draw)).sum::<u32>();
    }
    serde_json::json!({"indices":counts,"visibleSources":visible})
}
pub fn vehicle_sources(world: &mut World, view: u32, source: &str) -> Result<(), RuntimeError> {
    if source.len() > 16 * 1024 * 1024 {
        return Err(error("Vehicle effect binding budget"));
    }
    let mut vehicles: Vec<Vehicle> =
        serde_json::from_str(source).map_err(|_| error("Vehicle effect bindings JSON"))?;
    if vehicles.is_empty() || vehicles.len() > 9 {
        return Err(error("Vehicle effect actor count"));
    }
    let model = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale vehicle effect view"))?;
    simulation::validate(world, model.session)?;
    if model.view.sealed || model.instance.vehicle_fx.is_some() {
        return Err(error("Vehicle effects sealed"));
    }
    let mut actors = std::collections::BTreeSet::new();
    let mut draws = std::collections::BTreeSet::new();
    let mut owners = std::collections::BTreeSet::new();
    for vehicle in &mut vehicles {
        if vehicle.actor >= model.instance.actors.len()
            || vehicle.root >= super::actor(world, view, vehicle.actor)?.matrices.len()
            || !actors.insert(vehicle.actor)
            || vehicle.lamps.len() > 4
            || vehicle.tails.len() > 32
            || (vehicle.lamp == 0) != vehicle.lamps.is_empty()
            || (vehicle.tail == 0) != vehicle.tails.is_empty()
        {
            return Err(error("Vehicle effect actor/owner topology"));
        }
        if vehicle.lamp != 0 {
            if !owners.insert(vehicle.lamp) {
                return Err(error("Shared lamp owner stepped twice"));
            }
            crate::process_fx::validate_kind(world, vehicle.lamp, "lamp-flare")?;
        }
        if vehicle.tail != 0 {
            if !owners.insert(vehicle.tail) {
                return Err(error("Shared tail owner stepped twice"));
            }
            crate::process_fx::validate_kind(world, vehicle.tail, "tail-lamp")?;
        }
        vehicle
            .driving
            .validate(world, &model, view, vehicle.actor, vehicle.pose, &mut draws)?;
        for (kind, bindings) in [(5., &mut vehicle.lamps), (6., &mut vehicle.tails)] {
            for binding in bindings {
                if binding.node >= super::actor(world, view, vehicle.actor)?.matrices.len()
                    || binding.geometry >= model.instance.geometries.len()
                {
                    return Err(error("Vehicle effect attachment/geometry"));
                }
                binding.draw =
                    draw_binding(&model, binding.draw as f64, binding.geometry).map_err(error)?;
                if !draws.insert(binding.draw)
                    || model.instance.materials[model.instance.draws[binding.draw].material].values
                        [26]
                        != kind
                {
                    return Err(error("Vehicle effect draw/material"));
                }
            }
        }
    }
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    for vehicle in &vehicles {
        vehicle.driving.initialize(model.instance);
        for binding in vehicle.lamps.iter().chain(&vehicle.tails) {
            model.instance.draws[binding.draw].display_space_effect = true;
        }
        for binding in &vehicle.tails {
            model.instance.geometries[binding.geometry].dynamic = true;
        }
    }
    super::mark_display_effect_sources(
        model.instance,
        vehicles
            .iter()
            .flat_map(|vehicle| vehicle.driving.effect_sources()),
    );
    model.instance.vehicle_fx = Some(Vehicles {
        states: (0..vehicles.len())
            .map(|_| driving::State::default())
            .collect(),
        rows: vehicles.into(),
    });
    Ok(())
}
pub(super) fn reset(world: &mut World, view: u32, time: u32) -> Result<(), RuntimeError> {
    let Some(vehicles) = super::model(world, view)?
        .instance
        .vehicle_fx
        .as_ref()
        .map(|v| v.rows.clone())
    else {
        return Ok(());
    };
    for vehicle in vehicles.iter() {
        if vehicle.tail != 0 {
            crate::process_fx::tail_reset(world, vehicle.tail)?;
        }
        if vehicle.lamp != 0 {
            crate::process_fx::command(world, vehicle.lamp, 3, &[], "")?;
            crate::process_fx::command(world, vehicle.lamp, 6, &[time as f64, 0.], "")?;
        }
        let model = super::native_model_mut(world, view)?;
        vehicle.driving.initialize(model.instance);
        for binding in vehicle.lamps.iter().chain(&vehicle.tails) {
            model.instance.draws[binding.draw].count = 0;
        }
    }
    let model = super::native_model_mut(world, view)?;
    if let Some(vehicles) = &mut model.instance.vehicle_fx {
        for state in &mut vehicles.states {
            state.reset(time);
        }
    }
    Ok(())
}
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct VehiclePreparation<'w, 's> {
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
    fields: Query<'w, 's, &'static crate::race_lifecycle::closed::grid::RaceField>,
    effects: Option<ResMut<'w, crate::process_fx::FxOwners>>,
    physics: core::physics::DrivingFxParams<'w, 's>,
    drivers: crate::race_lifecycle::DriverParams<'w, 's>,
    replay: crate::replay_runtime::ReplayReadParams<'w>,
    modes: crate::race_modes::ModeParams<'w, 's>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl VehiclePreparation<'_, '_> {
    pub(crate) fn prepare(
        &mut self,
        view: u32,
        time: f64,
        camera: &ViewCamera,
    ) -> Result<(), RuntimeError> {
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale map"))?;
        let (identity, assets, mut instance, packet) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale map"))?;
        let Some(vehicles) = &instance.vehicle_fx else {
            return Ok(());
        };
        let vehicles = vehicles.rows.clone();
        let paused = instance.race_enabled && instance.race_paused;
        let session = identity.session;
        self.publications.mark(
            entity,
            ModelRef {
                session,
                assets,
                instance: &instance,
                view: packet,
            }
            .preparation_domains(),
        );
        let physics = if vehicles.iter().any(|v| v.pose == 0) {
            Some(match instance.projection.as_mut() {
                Some(sample) => sample.driving_fx(),
                None => self.physics.sample(false).map_err(error)?,
            })
        } else {
            None
        };
        let driving_active = !instance.race_enabled
            || instance.projection.as_ref().map_or_else(
                || self.drivers.driving_effects_active(session),
                |sample| sample.primary.phase == 2,
            );
        let mut driving_outputs = vec![];
        let mut lamp_outputs = vec![];
        let mut tail_outputs = vec![];
        for (vehicle_index, vehicle) in vehicles.iter().enumerate() {
            let actor = self
                .actors
                .get(
                    *instance
                        .actors
                        .get(vehicle.actor)
                        .ok_or_else(|| error("Stale actor"))?,
                )
                .map_err(|_| error("Stale actor"))?;
            let input = actor.input;
            let visible = input[41] != 0.;
            let root = actor.matrices[vehicle.root];
            let lamp_attachments = vehicle
                .lamps
                .iter()
                .map(|binding| {
                    Ok((
                        actor.matrices[binding.node],
                        instance.draws[binding.draw]
                            .source
                            .scene()
                            .ok_or_else(|| error("Lamp draw must have a scene"))?,
                    ))
                })
                .collect::<Result<Vec<_>, RuntimeError>>()?;
            let tail_attachments = vehicle
                .tails
                .iter()
                .map(|binding| actor.matrices[binding.node])
                .collect::<Vec<_>>();
            let position = camera.world[12..15].try_into().unwrap();
            let status = if vehicle.pose != 0 {
                self.replay
                    .actor_pose(vehicle.pose, &self.modes, &self.drivers)
                    .map(|p| p.status)
            } else {
                None
            };
            let draft = if vehicle.driving.has_draft() {
                instance
                    .participants
                    .as_ref()
                    .and_then(|participants| {
                        participants.draft(
                            vehicle.actor,
                            instance.projection.as_ref(),
                            &self.fields,
                        )
                    })
                    .unwrap_or_default()
            } else {
                (false, false)
            };
            let state = &mut instance.vehicle_fx.as_mut().unwrap().states[vehicle_index];
            if let Some(effects) = self.effects.as_mut() {
                driving_outputs.extend(driving::prepare(
                    &vehicle.driving,
                    state,
                    actor,
                    driving::Frame {
                        draft,
                        tick: time as u32,
                        paused,
                        active: driving_active,
                        visible,
                        root,
                        input,
                        status,
                        camera,
                        physics: if vehicle.actor == 0 && vehicle.pose == 0 {
                            physics.as_ref()
                        } else {
                            None
                        },
                    },
                    effects,
                )?);
            }

            if vehicle.lamp != 0 {
                let (front, rear) = if vehicle.pose == 0 {
                    self.drivers
                        .lamp_inputs(session)
                        .ok_or_else(|| error("Local lamp input owner unavailable"))?
                } else {
                    self.replay
                        .actor_pose(vehicle.pose, &self.modes, &self.drivers)
                        .map(|pose| (pose.display.front_lamp, pose.display.rear_lamp))
                        .unwrap_or((false, false))
                };
                let attachments = lamp_attachments.iter().map(|row| row.0).collect::<Vec<_>>();
                let effects = self
                    .effects
                    .as_mut()
                    .ok_or_else(|| error("Process FX owner disposed"))?;
                let sprites = if paused {
                    effects.lamp_frozen(vehicle.lamp, position)?
                } else {
                    effects.lamp_frame(
                        vehicle.lamp,
                        time,
                        position,
                        &attachments,
                        visible,
                        visible && front,
                        visible && rear,
                    )?
                };
                if sprites.len() != vehicle.lamps.len() {
                    return Err(error("Native lamp sprite count"));
                }
                for ((binding, (matrix, source)), sprite) in
                    vehicle.lamps.iter().zip(lamp_attachments).zip(sprites)
                {
                    let mut scale = ident();
                    scale[0] = 1.9837;
                    scale[5] = 1.9837;
                    lamp_outputs.push((
                        binding.draw,
                        source,
                        core::matrix_multiply(matrix, scale),
                        sprite.visible && visible,
                    ));
                }
            }
            if vehicle.tail != 0 {
                let effects = self
                    .effects
                    .as_mut()
                    .ok_or_else(|| error("Process FX owner disposed"))?;
                if !paused && !visible {
                    effects.tail_reset(vehicle.tail)?;
                }
                let output = if paused {
                    effects.tail_snapshot(vehicle.tail)?
                } else {
                    effects.tail_frame(
                        vehicle.tail,
                        time,
                        if visible { input[3] } else { 0. },
                        &root,
                        &tail_attachments,
                        position,
                    )?
                };
                if output.len() != vehicle.tails.len() {
                    return Err(error("Native tail strip count"));
                }
                for (binding, mut draw) in vehicle.tails.iter().zip(output) {
                    draw.visible &= visible;
                    tail_outputs.push(((binding.geometry, binding.draw), draw));
                }
            }
        }
        if let Some(effects) = self.effects.as_ref() {
            super::effects_owner::driving_random(&mut instance, effects)?;
        }
        for (binding, draw, parent) in driving_outputs {
            let source = instance.draws[binding.draw]
                .source
                .scene()
                .ok_or_else(|| error("Driving FX draw must have a scene"))?;
            instance.sources[source].parent = parent;
            super::effects_owner::publish_instance(
                &mut instance,
                (binding.geometry, binding.draw),
                draw,
            )?;
        }
        for (draw, source, matrix, visible) in lamp_outputs {
            instance.sources[source].sprite_world = Some(super::SpriteWorld::LampFlare(matrix));
            instance.draws[draw].count = if visible { 6 } else { 0 };
        }
        for (binding, draw) in tail_outputs {
            super::effects_owner::publish_instance(&mut instance, binding, draw)?;
        }
        Ok(())
    }
}
// Optimization note (vehicle-owner-staging): keep original actor→booster→charger→tail→
// lamp phase and authored draw/material identities. Scratch reuse/merged strips
// are NOT_MEASURED; require dual/hidden/pause/front/rear/wrap, images and A/B.

pub(super) use driving::before_sources;

//! Owned semantic and compatibility observations, projected in the Main World.
use crate::race_protocol::FrameResult;
use crate::RuntimeError;
use bevy::ecs::system::{SystemParam, SystemState};
use bevy::prelude::*;
use core::Kernel;
use openkart_simulation::app_runtime as core;
use openkart_simulation::race_driver::DriverFrame;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
mod binary;
mod delivery;
mod hud_values;
#[derive(Resource, Default)]
struct Deliveries(BTreeMap<(u32, u32), delivery::Pending>);
#[derive(Default)]
struct MultiplayerSideband {
    generation: u32,
    mode: Value,
    result: Value,
}
/// Pending wire sideband bytes plus the last emitted payload identity.
/// Steady unchanged frames omit `HAS_SIDEBAND` and never serialize JSON.
#[derive(Resource, Default)]
struct Sideband {
    pending: BTreeMap<(u32, u32), String>,
    rule: BTreeMap<(u32, u32), crate::race_lifecycle::closed::RuleObservationCache>,
    multiplayer: BTreeMap<(u32, u32), MultiplayerSideband>,
}
#[cfg(test)]
pub(crate) mod test_probe {
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Mutex, MutexGuard};
    pub(crate) static RULE_SERIALIZATIONS: AtomicUsize = AtomicUsize::new(0);
    pub(crate) static RULE_VALUE_BUILDS: AtomicUsize = AtomicUsize::new(0);
    pub(crate) static MULTIPLAYER_SERIALIZATIONS: AtomicUsize = AtomicUsize::new(0);
    static SERIAL: Mutex<()> = Mutex::new(());
    pub(crate) fn exclusive() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|error| error.into_inner())
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Projection {
    Delivery,
    Snapshot,
    Compatibility,
}
/// Audited queries carry a snapshot, never a new Driver commit or event ACK.
/// Other commands retain delivery semantics until their effects are classified.
pub(crate) fn read_only_command(command: &Value) -> bool {
    let op = command["op"].as_str().unwrap_or("");
    matches!(
        op,
        "observe" | "map-item-place" | "map-contacts" | "flag-restarting"
    ) || (op == "item-authority"
        && matches!(
            command["action"].as_str(),
            Some("project-reticle" | "visible-slots" | "slot-ready" | "remote-basis")
        ))
}
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum HostSlice {
    Delivery { events: Value },
    Snapshot { events: Value },
    Compatibility { compat: Value },
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectedFrame {
    schema: u32,
    time_ms: f64,
    semantic: Value,
    #[serde(flatten)]
    host: HostSlice,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    slot_count: usize,
    body_scale: f64,
    #[serde(default = "default_auxiliary")]
    auxiliary_direction: Value,
    surfaces: Vec<String>,
}
fn default_auxiliary() -> Value {
    json!({"x":0.,"y":1.,"z":0.})
}
#[derive(Resource, Default)]
struct Owners(BTreeMap<(u32, u32), Config>);

fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
fn f(x: f64) -> f64 {
    x as f32 as f64
}
fn vector(a: &[f64], at: usize) -> Value {
    json!({"x":a[at],"y":a[at+1],"z":a[at+2]})
}
pub fn configure(
    world: &mut World,
    session: u32,
    race: u32,
    source: &str,
) -> Result<(), RuntimeError> {
    crate::simulation::validate(world, session)?;
    let c: Config =
        serde_json::from_str(source).map_err(|_| error("Invalid observation bindings"))?;
    if !(1..=3).contains(&c.slot_count) || !c.body_scale.is_finite() || source.len() > 2_000_000 {
        return Err(error("Invalid observation capabilities"));
    }
    core::with_kernel(world, |kernel| {
        kernel.route(|p| p.validate_section_surface_bindings(&c.surfaces))
    })
    .map_err(error)?;
    crate::race_lifecycle::edit_driver_local(world, session, race, |driver| {
        driver.configure_body_scale(c.body_scale)
    })?;
    initialize_observation(world);
    world.resource_mut::<Owners>().0.insert((session, race), c);
    Ok(())
}
/// Read without consuming Driver events, expiry notifications or effect commands.
pub fn read_driver(
    world: &mut World,
    session: u32,
    race: u32,
    time: f64,
) -> Result<Value, RuntimeError> {
    let observation = crate::race_lifecycle::closed::with_driver(world, session, race, |driver| {
        driver.read_compatibility_frame()
    })?;
    with_observation(world, |access| {
        access.project_impl(
            session,
            race,
            &observation,
            time,
            0.,
            Projection::Compatibility,
        )
    })
}
pub fn project_driver(
    world: &mut World,
    session: u32,
    race: u32,
    observation: &DriverFrame,
    time: f64,
    raw_steer: f64,
) -> Result<Value, RuntimeError> {
    with_observation(world, |access| {
        access.project(session, race, observation, time, raw_steer, true)
    })
}
pub fn observe_driver(
    world: &mut World,
    session: u32,
    race: u32,
    observation: &DriverFrame,
    time: f64,
    steer: f64,
) -> Result<Value, RuntimeError> {
    with_observation(world, |access| {
        access.project(session, race, observation, time, steer, false)
    })
}
/// Native observation reads and consumes only these declared dependencies.
/// Projection math, sparse mirrors and commit semantics remain one shared kernel.
#[derive(SystemParam)]
pub(crate) struct ObservationParams<'w, 's> {
    simulation: Res<'w, crate::simulation::Owner>,
    bindings: Res<'w, Owners>,
    physics: core::physics::PhysicsReadParams<'w, 's>,
    actors: crate::race_lifecycle::ObservationOwnerParams<'w, 's>,
    effects: ResMut<'w, crate::process_fx::FxOwners>,
    frames: crate::engine_frame::CommitParams<'w, 's>,
    deliveries: ResMut<'w, Deliveries>,
    sideband: ResMut<'w, Sideband>,
}
#[derive(Resource)]
struct ObservationAccess(SystemState<ObservationParams<'static, 'static>>);
pub(crate) fn initialize_observation(world: &mut World) {
    world.init_resource::<Owners>();
    world.init_resource::<Deliveries>();
    world.init_resource::<Sideband>();
    world.init_resource::<crate::process_fx::FxOwners>();
}
fn with_observation<T>(
    world: &mut World,
    run: impl FnOnce(&mut ObservationParams) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    initialize_observation(world);
    if !world.contains_resource::<ObservationAccess>() {
        let state = SystemState::new(world);
        world.insert_resource(ObservationAccess(state));
    }
    world.resource_scope(|world, mut state: Mut<ObservationAccess>| {
        let mut params = state.0.get_mut(world);
        run(&mut params)
    })
}
impl ObservationParams<'_, '_> {
    pub(crate) fn project(
        &mut self,
        session: u32,
        race: u32,
        observation: &DriverFrame,
        time: f64,
        steer: f64,
        mutation: bool,
    ) -> Result<Value, RuntimeError> {
        let mode = if mutation {
            Projection::Delivery
        } else {
            Projection::Snapshot
        };
        let mut value = self.project_impl(session, race, observation, time, steer, mode)?;
        let revision = if mutation {
            self.frames.commit(session, race, false).map_err(error)?
        } else {
            self.frames.revision(session, race).map_err(error)?
        };
        value["revision"] =
            serde_json::to_value(revision).map_err(|_| error("Frame revision encoding"))?;
        Ok(value)
    }
    pub(crate) fn observe(
        &mut self,
        session: u32,
        race: u32,
        out: FrameResult,
    ) -> Result<String, RuntimeError> {
        let frame = self.project(session, race, &out.driver, out.time, out.input[19], true)?;
        let rule = self.actors.rule_observation(session, race)?;
        let source = serde_json::to_string(&observation_value(&out, frame, rule, None))
            .map_err(|_| error("Observation serialization failed"))?;
        self.seal_delivery(session, race)?;
        Ok(source)
    }
    pub(crate) fn observe_multiplayer(
        &mut self,
        session: u32,
        race: u32,
        reply: crate::race_lifecycle::closed::MultiplayerReply,
        time: f64,
    ) -> Result<String, RuntimeError> {
        let projection = self.project(session, race, &reply.driver, time, reply.input[19], true)?;
        let source = serde_json::to_string(&json!({"revision":projection["revision"],"mode":reply.mode,
            "actions":reply.actions,"input":reply.input,"result":reply.result,"projection":projection}))
            .map_err(|_| error("Native multiplayer projected reply"))?;
        self.seal_delivery(session, race)?;
        Ok(source)
    }
    fn prepare_binary_projection<T>(
        &mut self,
        session: u32,
        race: u32,
        observation: &DriverFrame,
        time: f64,
        raw_steer: f64,
        encode: impl FnOnce(&binary::ProjectedInputs<'_>) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        if !self.simulation.active || self.simulation.generation != session {
            return Err(error("Stale simulation session"));
        }
        let current_generation = self
            .frames
            .revision(session, race)
            .map_err(error)?
            .generation;
        {
            let pending = self.deliveries.0.entry((session, race)).or_default();
            pending.rebase(current_generation);
            pending.stage(&observation.effects, Vec::new());
        }
        let cfg = self
            .bindings
            .0
            .get(&(session, race))
            .ok_or_else(|| error("Native observation bindings missing"))?;
        let slot_count = cfg.slot_count;
        let body_scale = cfg.body_scale;
        if cfg.surfaces.get(observation.route[0] as usize).is_none() {
            return Err(error("Native observation route binding missing"));
        }
        let expired = self.actors.take_expired(session, race)?;
        let warp_active = self.actors.warp_active_or_pending(session, race);
        let pending = self.deliveries.0.entry((session, race)).or_default();
        pending.stage(&[], expired);
        pending.route(|rows, expired| {
            let triggers = rows
                .iter()
                .filter(|row| row[0] == 5.)
                .map(|row| (core::number_word(row[2]), row[1]))
                .collect::<Vec<_>>();
            self.effects.event_driver_frame(session, &triggers, expired)
        })?;
        let expired_events = pending.expired().collect::<Vec<_>>();
        let event_rows = pending.effects().collect::<Vec<_>>();
        let physics = self.physics.read().map_err(error)?;
        let charger = physics.charger().map_err(error)?;
        let revision = self.frames.commit(session, race, false).map_err(error)?;
        let inputs = binary::ProjectedInputs {
            delivery: true,
            revision,
            time_ms: time,
            raw_steer,
            slot_count,
            body_scale,
            warp_active_or_pending: warp_active,
            numbers: physics.numbers(),
            flags: physics.flags(),
            observation,
            charger,
            booster_hud_event: physics.booster_hud_event(),
            event_rows: &event_rows,
            expired_events: &expired_events,
        };
        encode(&inputs)
    }
    pub(crate) fn observe_binary(
        &mut self,
        session: u32,
        race: u32,
        out: FrameResult,
    ) -> Result<Vec<f64>, RuntimeError> {
        let generation = self
            .frames
            .revision(session, race)
            .map_err(error)?
            .generation;
        let observation = self.actors.rule_sideband(
            session,
            race,
            generation,
            self.sideband.rule.get(&(session, race)),
        )?;
        let rule_json = match observation {
            crate::race_lifecycle::closed::RuleSidebandObservation::Absent => {
                self.sideband.rule.remove(&(session, race));
                None
            }
            crate::race_lifecycle::closed::RuleSidebandObservation::Unchanged => None,
            crate::race_lifecycle::closed::RuleSidebandObservation::Emit { value, cache } => {
                #[cfg(test)]
                test_probe::RULE_SERIALIZATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let source = serde_json::to_string(&value)
                    .map_err(|_| error("Observation rule serialization failed"))?;
                self.sideband.rule.insert((session, race), cache);
                Some(source)
            }
        };
        let has_rule = rule_json.is_some();
        let words = self.prepare_binary_projection(
            session,
            race,
            &out.driver,
            out.time,
            out.input[19],
            |projected| Ok(binary::encode_race_reply(&out, has_rule, projected)),
        )?;
        match rule_json {
            Some(source) => {
                self.sideband.pending.insert((session, race), source);
            }
            None => {
                self.sideband.pending.remove(&(session, race));
            }
        }
        self.seal_delivery(session, race)?;
        Ok(words)
    }
    pub(crate) fn observe_multiplayer_binary(
        &mut self,
        session: u32,
        race: u32,
        reply: crate::race_lifecycle::closed::MultiplayerReply,
        time: f64,
    ) -> Result<Vec<f64>, RuntimeError> {
        let generation = self
            .frames
            .revision(session, race)
            .map_err(error)?
            .generation;
        let unchanged = reply.actions.is_empty()
            && self
                .sideband
                .multiplayer
                .get(&(session, race))
                .is_some_and(|last| {
                    last.generation == generation
                        && last.mode == reply.mode
                        && last.result == reply.result
                });
        let sideband = if unchanged {
            None
        } else {
            #[cfg(test)]
            test_probe::MULTIPLAYER_SERIALIZATIONS
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(
                serde_json::to_string(&json!({
                    "mode": reply.mode,
                    "actions": reply.actions,
                    "result": reply.result,
                }))
                .map_err(|_| error("Native multiplayer sideband reply"))?,
            )
        };
        let has_sideband = sideband.is_some();
        let words = self.prepare_binary_projection(
            session,
            race,
            &reply.driver,
            time,
            reply.input[19],
            |projected| {
                Ok(binary::encode_multiplayer_reply(
                    &reply.input,
                    has_sideband,
                    projected,
                ))
            },
        )?;
        match sideband {
            Some(source) => {
                self.sideband.pending.insert((session, race), source);
                self.sideband.multiplayer.insert(
                    (session, race),
                    MultiplayerSideband {
                        generation,
                        mode: reply.mode,
                        result: reply.result,
                    },
                );
            }
            None => {
                self.sideband.pending.remove(&(session, race));
            }
        }
        self.seal_delivery(session, race)?;
        Ok(words)
    }
    pub(crate) fn invalidate_sideband(&mut self, session: u32, race: u32) {
        self.sideband.rule.remove(&(session, race));
        self.sideband.multiplayer.remove(&(session, race));
    }
    fn seal_delivery(&mut self, session: u32, race: u32) -> Result<(), RuntimeError> {
        let revision = self.frames.revision(session, race).map_err(error)?;
        if let Some(pending) = self.deliveries.0.get_mut(&(session, race)) {
            pending.seal([revision.generation, revision.simulation]);
        }
        Ok(())
    }
    fn project_impl(
        &mut self,
        session: u32,
        race: u32,
        observation: &DriverFrame,
        time: f64,
        raw_steer: f64,
        mode: Projection,
    ) -> Result<Value, RuntimeError> {
        if !self.simulation.active || self.simulation.generation != session {
            return Err(error("Stale simulation session"));
        }
        if mode == Projection::Delivery {
            let pending = self.deliveries.0.entry((session, race)).or_default();
            pending.rebase(
                self.frames
                    .revision(session, race)
                    .map_err(error)?
                    .generation,
            );
            pending.stage(&observation.effects, Vec::new());
        }
        let read_only = mode == Projection::Compatibility;
        // Borrow authoritative columns while building owned output; no full
        // numerical snapshot or compatibility delta cache on hot frames.
        let physics = self.physics.read().map_err(error)?;
        let a = physics.numbers();
        let flags = &physics.flags()[..];
        let collision_scale = self.actors.collision_scale(session, race)?;
        let cfg = self
            .bindings
            .0
            .get(&(session, race))
            .ok_or_else(|| error("Native observation bindings missing"))?;
        let pending = self.deliveries.0.entry((session, race)).or_default();
        if mode == Projection::Delivery {
            pending.stage(&[], self.actors.take_expired(session, race)?);
            pending.route(|rows, expired| {
                let triggers = rows
                    .iter()
                    .filter(|row| row[0] == 5.)
                    .map(|row| (core::number_word(row[2]), row[1]))
                    .collect::<Vec<_>>();
                self.effects.event_driver_frame(session, &triggers, expired)
            })?;
        }
        let expired_events = if mode == Projection::Delivery {
            pending.expired().collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let n = |slot: usize| a[32 + slot];
        let flag = |slot: usize| flags[slot] != 0;
        let io = &observation.io[..];
        let p = &observation.packet;
        let route = &observation.route;
        let point = |at| vector(a, at);
        let pv = |at| vector(p, at);
        let visual_mode = if p[19] == f(0.2) {
            3
        } else if p[18] == f(0.2) {
            2
        } else if p[20] == f(0.2) {
            1
        } else {
            0
        };
        let scale = |at| json!({"x":f(p[at]*cfg.body_scale),"y":f(p[at+1]*cfg.body_scale),"z":f(p[at+2]*cfg.body_scale)});
        let motion = json!({"wheelContact":a[222]!=0.,"averageWheelHitNormal":point(195),"eventScaleSecondary":if cfg.body_scale!=1.{scale(26)}else{pv(26)},"stateCode":n(35),"motionMode":n(63),"action8":flag(6),"mrContact":flag(18),"hwContact":flag(19),"motorcycleType":a[281]!=0.,"tireTransient":n(25),"effectiveReverseScalar":n(20),"landingMotionTrigger":flag(22),"landingShockAudioStrength":n(58),"collisionMotionHit":flag(25),"collisionMotionStrength":n(59),"visualScaleMode":visual_mode});
        let unlimited = f(a[292].max(1.)) == 1.;
        let gauge_length = f(a[301]);
        let booster_hud_event = physics.booster_hud_event();
        let booster_duration = booster_hud_event.and_then(|event| event.duration_ms);
        let tachometer = hud_values::project(
            a,
            flags,
            physics.charger().map_err(error)?,
            booster_hud_event,
        );
        let hud = json!({"speedKmh":n(57),"gauges":{"mainRatio":a[223],"instantRatio":if gauge_length==0.{0.}else{f(f(n(7))/gauge_length)},"wallCompensationEventId":core::number_word(n(10)),"instantInterpolationMs":if a[296]!=0.{0}else{500},"teamRatio":if unlimited{0.}else{n(4)},"teamBooster":!unlimited&&a[293]!=0.},"tachometer":tachometer,"teamFullAtMs":if flag(5){Some(core::number_word(n(83)))}else{None},"slots":&a[240..240+cfg.slot_count],"disabled":a[245..245+cfg.slot_count].iter().map(|v|*v!=0.).collect::<Vec<_>>(),"slotWindowStartMs":if n(51)==0.{-1.}else{n(51)-1000.}});
        let body = read_only.then(||json!({"position":point(0),"linearVelocity":point(3),"angularVelocity":point(6),"right":point(9),"forward":point(12),"up":point(15)}));
        let rider = json!({"forwardSpeed":n(52),"rawSteer":raw_steer,"tireTransient":n(25),"boosterState":n(35),"instantAccelerationActive":flag(6),"motorcycle":a[281]!=0.,"landingTrigger":flag(22),"collisionHit":flag(25),"collisionStrength":n(59),"visualScaleMode":visual_mode});
        let runtime_fields_changed = read_only;
        let mut runtime_fields = runtime_fields_changed.then(||json!({"speedSlots":&a[240..240+cfg.slot_count],"speedSlotDisabled":a[245..245+cfg.slot_count].iter().map(|v|*v!=0.).collect::<Vec<_>>(),"visualScaleA":pv(18),"visualScaleTransitionAnchorMs":if p[21]!=0.{Some(p[22])}else{None},"eventScalePrimary":pv(23),"eventScaleSecondary":pv(26),"eventScaleTarget":pv(29),"eventScaleStart":pv(32),"animationInput":{"physicsState":a[424],"displaySpeedKmh":a[425],"dualMode":a[426],"dualBoosterState":a[427],"dualReadyRemainingMs":a[428]}}));
        if let Some(duration) = booster_duration {
            if let Some(fields) = runtime_fields.as_mut() {
                fields["tachometerNormalBoosterDuration"] = json!(duration);
            }
        }
        // PARITY-LOCK(frame-angle-number): retain original Math.atan2 Number
        // primitive for heading/slipAngle. Native atan2 is NOT_MEASURED; require signed
        // zero/quadrants and accumulated camera/pixel A/B before replacing it.
        let state_changed = read_only;
        let mut state = state_changed.then(||json!({"boostGauge":a[223],"motorcyclePresentation":a[224],"boostTime":a[225],"drifting":a[226]!=0.,"driftDirection":a[227],"driftTime":a[228],"nitro":a[229],"driftEnergy":a[239],"trackProgress":route[4],"x":a[0],"y":a[1],"z":a[2],"vx":a[3],"vy":a[4],"vz":a[5],"heading":crate::number_math::atan2(a[12],a[14]),"yawRate":a[7],"right":point(9),"forward":point(12),"up":point(15),"visualScale":{"x":f(p[18]*collision_scale[0]),"y":f(p[20]*collision_scale[2]),"z":f(p[19]*collision_scale[1])},"forwardSpeed":n(52),"lateralSpeed":n(53),"slipAngle":crate::number_math::atan2(n(53),n(52).abs()+0.0001),"steering":n(24),"wheelCompression":&a[210..214]}));
        if let Some(state) = state.as_mut() {
            state["mapItemAffectBasis"] = Value::Null;
        }
        let mut effects = vec![];
        let mut map_effects = vec![];
        let event_rows = if mode == Projection::Delivery {
            pending.effects().collect::<Vec<_>>()
        } else if mode == Projection::Compatibility {
            observation.effects.iter().map(|row| (row, false)).collect()
        } else {
            Vec::new()
        };
        for (row, events_consumed) in event_rows {
            match row[0] as u32 {
                11 => effects.push(json!({"kind":"wrong-way","atMs":row[1],"state":row[2]})),
                1 => effects.push(json!({"kind":"flatten","atMs":row[1],"mode":row[2]})),
                3 => effects.push(json!({"kind":"scale-reset","atMs":row[1]})),
                4 => effects
                    .push(json!({"kind":"scale","atMs":row[1],"start":&row[2..5],"target":row[5]})),
                2 | 6..=9 => map_effects.push(row.to_vec()),
                5 if !events_consumed => map_effects.push(row.to_vec()),
                _ => {}
            }
        }
        let mut slices = vec![];
        let mut left = if mode != Projection::Snapshot {
            observation.elapsed
        } else {
            0.
        };
        while left > 0. {
            let step = left.min(2.);
            slices.push(step);
            left -= step;
        }
        let route_value = read_only.then(||json!({"section":route[0],"lap":route[1],"localDistance":route[2],"completedDistance":route[3],"distance":route[4],"resetAux68":route[5],"resetAux74":route[6],"resetAux80":route[7],"resetAux8C":route[8]}));
        let controls = json!({"smallBoostReady":n(34)>0.,"smallBoostAutoSafe":n(35)==0.&&!flag(6),"secondaryCharge":if gauge_length<=0.{0.}else{n(7)/a[301]},"secondaryActive":flag(6)});
        let surface = cfg
            .surfaces
            .get(route[0] as usize)
            .ok_or_else(|| error("Native observation route binding missing"))?;
        let semantic = json!({"route":{"section":route[0],"lap":route[1],"localDistance":route[2],"completedDistance":route[3],"distance":route[4]},"hud":hud,"body":{"position":point(0),"forward":point(12),"right":point(9),"up":point(15)},"motion":motion,"rider":rider,"controls":controls,"lap":route[1],"crashes":n(17),"surface":surface});
        // P2/B1: default consume path publishes typed semantic + events only.
        // Physics-shaped compat groupings stay on read_only observeCompatibility /
        // Three/export. The old native publisher confused KART surfaceVelocity192
        // with averageNormal195; keep that contract only on the explicit compat path.
        let animation_input = json!({"physicsState":a[424],"displaySpeedKmh":a[425],"dualMode":a[426],"dualBoosterState":a[427],"dualReadyRemainingMs":a[428]});
        let events = json!({
            "slotReordered":mode == Projection::Delivery && flag(32),
            "effects":effects,
            "mapEffects":map_effects,
            "expiredEventEffects":expired_events,
            "slices":slices,
            "animationInput":animation_input,
            "tachometerNormalBoosterDuration":booster_duration,
            "io":io,
            "grounded":a[222]!=0.,
            "scaleResetPending":p[35]!=0.,
            "reset":{"phase":observation.reset_phase,"startMs":observation.reset_start},
            "interaction":observation.interaction,
            "poseRevision":observation.pose_revision,
            "gaugeFull":mode == Projection::Delivery && observation.gauge_full
        });
        let host = if read_only {
            let mut compat = json!({"body":body,"runtimeNumbers":&a[32..126],"flags":flags,"runtimeVectors":Some(json!({"gravity":point(140),"stagedExternalForce":point(143),"stagedExternalTorque":point(146),"integrationExtraForce":point(149),"specialNormal":point(152),"railPoint":point(155),"railRelativeOrientation":[point(439),point(442),point(445)]})),"runtimeFields":runtime_fields,"animationInput":animation_input,"tachometerNormalBoosterDuration":booster_duration,"wheels":Some(json!({"auxiliaryDirection":if io[29]>0.{vector(io,18)}else{cfg.auxiliary_direction.clone()},"surfaceVelocity":point(192),"averageNormal":point(195),"normals":[point(198),point(201),point(204),point(207)],"compression":&a[210..214],"compressionDelta":&a[214..218],"hit":a[218..222].iter().map(|v|*v!=0.).collect::<Vec<_>>(),"grounded":a[222]!=0.})),"state":state,"clock":Some(json!({"lastMs":a[230],"rhythmAccumulator":a[231],"rhythmEnabled":a[232]!=0.,"rhythmTick":a[233]!=0.,"pendingRhythmPreviousMs":if a[234]!=0.{Some(a[235])}else{None}})),"route":route_value,"effects":effects,"mapEffects":map_effects,"expiredEventEffects":expired_events,"slices":slices,"packet":{"scaleResetPending":p[35]!=0.},"io":io,"reset":{"phase":observation.reset_phase,"startMs":observation.reset_start},"interaction":observation.interaction,"poseRevision":observation.pose_revision,"gaugeFull":observation.gauge_full});
            compat.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            HostSlice::Compatibility { compat }
        } else {
            if mode == Projection::Delivery {
                HostSlice::Delivery { events }
            } else {
                HostSlice::Snapshot { events }
            }
        };
        serde_json::to_value(ProjectedFrame {
            schema: 1,
            time_ms: time,
            semantic,
            host,
        })
        .map_err(|_| error("Native projected frame encoding"))
    }
}
/// One public envelope for ordinary, rule and warp callback observations.
/// Compatibility words are produced only by the explicit raw public adapter.
pub(crate) fn observation_value(
    out: &FrameResult,
    frame: Value,
    rule: Option<Value>,
    result: Option<Value>,
) -> Value {
    let mut value = json!({"revision":frame["revision"],"time":out.time,"origin":out.origin,
        "lowSpeed":out.low_speed,"life":out.life,"input":out.input,
        "actions":out.action_words(),"elapsed":out.elapsed,"frame":frame,"rule":rule});
    if let Some(result) = result {
        value["result"] = result;
    }
    value
}
pub fn frame(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
    control: bool,
) -> Result<String, RuntimeError> {
    if control {
        crate::engine_schedule::control(world, session, race, values)
    } else {
        crate::engine_schedule::advance(world, session, race, values, false)
    }
}

pub fn take_sideband(
    world: &mut World,
    session: u32,
    race: u32,
) -> Result<Option<String>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    Ok(world
        .get_resource_mut::<Sideband>()
        .and_then(|mut sideband| sideband.pending.remove(&(session, race))))
}
/// Drop cached payload identity so a reset, restart, rewind or mutation always
/// emits a fresh sideband on the next observed frame.
pub(crate) fn invalidate_sideband(world: &mut World, session: u32, race: u32) {
    if let Some(mut sideband) = world.get_resource_mut::<Sideband>() {
        sideband.rule.remove(&(session, race));
        sideband.multiplayer.remove(&(session, race));
    }
}

pub fn clear(world: &mut World) {
    // Scheduled Res parameters stay registered across session generations.
    // Only the owner rows are session data; clearing them drops every retained
    // projection without making the next schedule depend on lazy resources.
    if let Some(mut owners) = world.get_resource_mut::<Owners>() {
        owners.0.clear();
    }
    if let Some(mut deliveries) = world.get_resource_mut::<Deliveries>() {
        deliveries.0.clear();
    }
    if let Some(mut sideband) = world.get_resource_mut::<Sideband>() {
        sideband.pending.clear();
        sideband.rule.clear();
        sideband.multiplayer.clear();
    }
}

/// Owner cleanup leaves no cached graph/observation after a race is disposed.
pub fn release(world: &mut World, session: u32, race: u32) {
    if let Some(mut o) = world.get_resource_mut::<Owners>() {
        o.0.remove(&(session, race));
    }
    if let Some(mut deliveries) = world.get_resource_mut::<Deliveries>() {
        deliveries.0.remove(&(session, race));
    }
    if let Some(mut sideband) = world.get_resource_mut::<Sideband>() {
        sideband.pending.remove(&(session, race));
        sideband.rule.remove(&(session, race));
        sideband.multiplayer.remove(&(session, race));
    }
}
pub(crate) fn seal_delivery(
    world: &mut World,
    session: u32,
    race: u32,
) -> Result<(), RuntimeError> {
    let revision = crate::engine_frame::revision(world, session, race)?;
    if let Some(mut deliveries) = world.get_resource_mut::<Deliveries>() {
        if let Some(pending) = deliveries.0.get_mut(&(session, race)) {
            pending.seal([revision.generation, revision.simulation]);
        }
    }
    Ok(())
}
pub(crate) fn acknowledge(
    world: &mut World,
    session: u32,
    race: u32,
    generation: u32,
    simulation: u32,
    accepted: bool,
) -> bool {
    world
        .get_resource_mut::<Deliveries>()
        .and_then(|mut deliveries| {
            deliveries.0.get_mut(&(session, race)).map(|pending| {
                if accepted {
                    pending.acknowledge([generation, simulation])
                } else {
                    pending.reject([generation, simulation])
                }
            })
        })
        .unwrap_or(false)
}

pub(crate) fn training_slots(
    world: &World,
    session: u32,
    race: u32,
    section: usize,
) -> Result<usize, RuntimeError> {
    let cfg = world
        .get_resource::<Owners>()
        .and_then(|owners| owners.0.get(&(session, race)))
        .ok_or("Native observation bindings missing")?;
    cfg.surfaces
        .get(section)
        .ok_or("Native observation route binding missing")?;
    Ok(cfg.slot_count)
}

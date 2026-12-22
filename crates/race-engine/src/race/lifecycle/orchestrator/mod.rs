//! Native ordinary-session orchestration, using the existing lifecycle/input.
use super::*;
use crate::race_multiplayer::item_authority::ItemParticipants;
use crate::race_protocol::{ControlFrame, ControlKind, FrameResult, InputFrame};
use openkart_simulation::race_driver::{Driver, DriverFrame};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod grid;
mod input_timeline;
pub(crate) mod native_phase;
pub(crate) use native_phase::SimulationParams;
pub(crate) mod resident;
mod rule_driver;
mod warp_driver;
#[cfg(any(test, feature = "desktop"))]
pub use rule_driver::{command_rule, configure_rule};
pub use rule_driver::{rule_observation, RuleBinding};
pub use warp_driver::SessionWarp;
#[cfg(feature = "desktop")]
pub(crate) use warp_driver::{configure_embedded_warp, validate_embedded_warp};
pub(crate) fn rule_observation_owner(life: &mut Lifecycle) -> Option<serde_json::Value> {
    rule_driver::observe_resident(life)
}
pub(crate) use rule_driver::{
    observe_resident_sideband, RuleObservationCache, RuleSidebandObservation,
};
pub(crate) fn owner_scenario(life: &Lifecycle) -> Option<u32> {
    rule_driver::owner_scenario(life)
}

fn access<T>(
    world: &mut World,
    session: u32,
    id: u32,
    run: impl FnOnce(&mut World, &mut Lifecycle) -> Result<T, &'static str>,
) -> Result<T, RuntimeError> {
    with_lifecycle(
        world,
        session,
        id,
        "Stale native race",
        "Foreign native race",
        |world, life| {
            core::flush_entity_retirements(world);
            let result = run(world, life);
            core::flush_entity_retirements(world);
            result.map_err(error)
        },
    )
}
pub(crate) fn with_driver<T>(
    world: &mut World,
    session: u32,
    race: u32,
    run: impl FnOnce(
        &mut openkart_simulation::race_driver::DriverKernel<'_, core::KernelParams<'_, '_>>,
    ) -> core::Result<T>,
) -> Result<T, RuntimeError> {
    native_phase::run(world, |params| params.with_driver(session, race, run))
}

pub fn bind_ai(
    world: &mut World,
    session: u32,
    id: u32,
    source: &str,
    paths: &[f64],
) -> Result<(), RuntimeError> {
    if source.len() > 2_000_000 {
        return Err(error("AI configuration budget"));
    }
    let config = crate::race_ai::decode_configuration(source, paths).map_err(error)?;
    access(world, session, id, |world, life| {
        let mut fleet = crate::race_ai::Fleet::new_in_world(world, config)?;
        if let Some(multi) = life.multiplayer.as_mut() {
            if multi.ai.is_some() {
                return Err("Native AI already configured");
            }
            if multi.start_at() != 0. {
                fleet.schedule_start(core::number_word(multi.start_at()))?;
            }
            multi.ai = Some(fleet);
        } else {
            if life.ai.is_some() {
                return Err("Native AI already configured");
            }
            if life.word(2) != 0 {
                fleet.schedule_start(life.word(2))?;
            }
            life.ai = Some(fleet);
        }
        Ok(())
    })
}
pub fn ai_pose(world: &World, session: u32, actor: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
    if let Some(id) = rule_driver::scenario_handle(world, session) {
        return crate::race_modes::scenario_pose(world, id, actor);
    }
    for (_, generation, life) in iter(world) {
        if generation != session {
            continue;
        }
        let fleet = life
            .ai
            .as_ref()
            .or_else(|| life.multiplayer.as_ref()?.ai.as_ref());
        if let Some(pose) = fleet.and_then(|f| f.pose(world, actor)) {
            return Some(pose);
        }
    }
    None
}

pub fn resident_stats(world: &World) -> Vec<f64> {
    let mut out = [0.; 9];
    for (_, _, life) in iter(world) {
        for (i, n) in rule_driver::resident_stats(life).into_iter().enumerate() {
            out[i] += n;
        }
    }
    out.to_vec()
}
pub fn bind_recording(
    world: &mut World,
    session: u32,
    id: u32,
    recorder: u32,
) -> Result<(), RuntimeError> {
    let binding = crate::recording::bound(world, recorder)?;
    access(world, session, id, |world, life| {
        let driver = life.driver.as_mut().ok_or("Native race is unconfigured")?;
        let sample = core::with_kernel(world, |kernel| {
            driver.with_kernel(kernel).recording_sample(0.)
        })?;
        crate::recording::seed(&binding, sample)?;
        life.recording = Some(binding);
        Ok(())
    })
}
pub fn configure(
    world: &mut World,
    session: u32,
    id: u32,
    values: &[f64],
) -> Result<(), RuntimeError> {
    if values.len() < 43
        || values.iter().any(|v| !v.is_finite())
        || values[..1].iter().any(|v| *v < 0. || v.fract() != 0.)
        || values[1] < -1.
        || values[1].fract() != 0.
        || values[2] < 0.
        || values[2].fract() != 0.
        || ![0., 1.].contains(&values[3])
    {
        return Err(error("Invalid native driving configuration"));
    }
    super::claim_driving(world, session, id).map_err(error)?;
    access(world, session, id, |world, life| {
        if values[40] < 0.
            || values[40] > 100001.
            || values[40].fract() != 0.
            || values[41] < 0.
            || values[41] > 512.
            || values[41].fract() != 0.
        {
            return Err("Invalid native rail/event packet counts");
        }
        let length = 38 + (values[40] as usize + values[41] as usize) * 5;
        if values.len() < 5 + length {
            return Err("Native driver packet/maps truncated");
        }
        let driver = core::with_kernel(world, |kernel| {
            let mut driver = Driver::new_with(
                kernel,
                &values[4..4 + length],
                values[0] as u32,
                (values[1] >= 0.).then_some(values[1] as u32),
            )?;
            driver.pose_revision = values[2] as u32;
            driver.check_framerate = values[3] != 0.;
            driver
                .with_kernel(kernel)
                .configure_maps(&values[4 + length..])?;
            Ok(driver)
        })?;
        life.driver = Some(driver);
        Ok(())
    })
}
pub fn configure_capabilities(
    world: &mut World,
    session: u32,
    id: u32,
    source: &str,
) -> Result<(), RuntimeError> {
    let mut value: serde_json::Value =
        serde_json::from_str(source).map_err(|_| error("Invalid native track capabilities"))?;
    crate::race_modes::decode_numbers(&mut value);
    let source =
        serde_json::to_string(&value).map_err(|_| error("Invalid native capability encoding"))?;
    with_driver(world, session, id, |driver| {
        driver.configure_capabilities(&source)
    })
}

/// The rider's immutable display state at the accepted simulation time.
/// Reading this for another view never consumes the local animation event.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RiderPose {
    pub resetting: bool,
    pub visible: bool,
    pub visual_mode: u8,
    pub scale: [f64; 3],
    pub secondary: [f64; 3],
    pub finish_motion: u32,
    pub affect: Option<[f64; 16]>,
    pub pose_revision: u32,
}

impl RiderPose {
    pub(crate) fn capture(driver: &Driver, simulation_time: u32) -> Self {
        let collision = driver.collision_scale();
        let [x, y, z] = driver.visual_scale();
        Self {
            resetting: driver.reset_phase != 0.,
            visible: reset_visible(driver.reset_phase, driver.reset_start, simulation_time),
            visual_mode: driver.visual_scale_mode(),
            scale: [
                (x * collision[0]) as f32 as f64,
                (z * collision[2]) as f32 as f64,
                (y * collision[1]) as f32 as f64,
            ],
            secondary: driver.secondary_visual_scale(),
            finish_motion: driver.finish_motion,
            affect: driver.affect_basis,
            pose_revision: driver.pose_revision,
        }
    }
}

pub struct Presentation {
    pub mode: u32,
    pub ordinary_solo: bool,
    pub paused: bool,
    pub rider: RiderPose,
    pub fairy_fov: Option<f64>,
    pub follow_reset: bool,
}
pub fn placements(
    world: &mut World,
    session: u32,
) -> Result<Vec<openkart_simulation::race_driver::ScenePlacement>, RuntimeError> {
    let id = find_race(world, session, Lifecycle::has_driver);
    if let Some(id) = id {
        with_driver(world, session, id, |driver| driver.scene_placements())
    } else {
        Ok(vec![])
    }
}
pub(crate) fn coin_placements(
    world: &World,
    session: u32,
) -> Result<Vec<openkart_simulation::race_driver::ScenePlacement>, RuntimeError> {
    let Some(coins) = rule_driver::coins_handle(world, session) else {
        return Ok(vec![]);
    };
    crate::race_modes::coin_scene_placements(world, coins)
        .ok_or_else(|| error("Native coin placements owner missing"))
}
pub fn camera_surface(world: &mut World, session: u32) -> Result<String, RuntimeError> {
    let id = find_race(world, session, Lifecycle::has_driver)
        .ok_or_else(|| error("Native camera Driver missing"))?;
    with_driver(world, session, id, |driver| driver.route_surface())
}
/// Read only the validated lifecycle generation; never advance or mutate it.
pub(crate) fn practice_best_lap(
    world: &World,
    session: u32,
    race: u32,
) -> Result<f64, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let entity = resolve(
        world,
        session,
        race,
        "Stale native race",
        "Foreign native race",
    )?;
    let life = world.get::<Lifecycle>(entity).unwrap();
    Ok(life.state[5])
}
/// Reset visibility uses the accepted effective simulation clock, while actor
/// animation sampling may use a separate world clock supplied by its host.
pub(crate) fn reset_visible(reset_phase: f64, reset_start: f64, simulation_time: u32) -> bool {
    reset_phase == 0.
        || reset_start == 0.
        || (((simulation_time as f64 - reset_start).max(0.) / 100.).floor() as u64) % 2 == 0
}

pub fn presentation(world: &mut World, session: u32, simulation_time: u32) -> Option<Presentation> {
    let id = find_race(world, session, Lifecycle::has_driver)?;
    let mut life = read_mut(world, session, id)?;
    driver_presentation(&mut life, simulation_time)
}

fn driver_presentation(life: &mut Lifecycle, simulation_time: u32) -> Option<Presentation> {
    let ordinary_solo = life.is_ordinary_solo();
    let paused = life.state[0] == 5.;
    let (warp_frozen, fairy_fov, follow_reset) = {
        let warp = if let Some(m) = life.multiplayer.as_mut() {
            Some(&mut m.warp)
        } else {
            life.warp.as_mut().map(|w| &mut w.state)
        };
        if let Some(warp) = warp {
            let frozen = matches!(warp.phase, 2 | 3);
            let fairy = (warp.phase == 6).then_some(warp.fairy_fov_factor_value as f64);
            let reset = !paused && std::mem::take(&mut warp.follow_reset_pending);
            (frozen, fairy, reset)
        } else {
            (false, None, false)
        }
    };
    let driver = if let Some(m) = life.multiplayer.as_mut() {
        &mut m.driver
    } else {
        life.driver.as_mut()?
    };
    let result = Presentation {
        mode: if warp_frozen { 3 } else { driver.camera_mode },
        ordinary_solo,
        paused,
        rider: RiderPose::capture(driver, simulation_time),
        fairy_fov,
        follow_reset,
    };
    if !paused {
        driver.finish_motion = 0;
    }
    Some(result)
}

pub fn advance(
    world: &mut World,
    session: u32,
    id: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let frame = advance_typed(
        world,
        session,
        id,
        &InputFrame::decode(values, false).map_err(error)?,
    )?;
    complete_wire(world, frame)
}
pub(crate) fn advance_typed(
    world: &mut World,
    session: u32,
    id: u32,
    input_frame: &InputFrame,
) -> Result<FrameResult, RuntimeError> {
    native_phase::run(world, |params| params.advance(session, id, input_frame))
}

/// Rare synchronous controls preserve immediate pause/cancel/reset timing.
pub fn control(
    world: &mut World,
    session: u32,
    id: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let frame = control_typed(
        world,
        session,
        id,
        &ControlFrame::decode(values).map_err(error)?,
    )?;
    complete_wire(world, frame)
}
fn complete_wire(world: &mut World, frame: FrameResult) -> Result<Vec<f64>, RuntimeError> {
    crate::physics_observation::read(world, |physics| {
        Ok(frame
            .map_driver(|driver| driver.complete(physics.numbers(), physics.flags()))
            .into_wire())
    })
    .map_err(error)
}
pub(crate) fn control_typed(
    world: &mut World,
    session: u32,
    id: u32,
    control: &ControlFrame,
) -> Result<FrameResult, RuntimeError> {
    native_phase::run(world, |params| params.control(session, id, control))
}

/// Read at the HUD's original update phase; no FrameView projection or ack.
pub fn hud_slots(world: &mut World, session: u32) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if find_race(world, session, Lifecycle::has_driver).is_none() {
        return Err(error("Slot binding has no native race"));
    }
    crate::physics_observation::slots(world).map_err(error)
}

/// Same-World HUD observation for live gauges, nitro and tachometer bindings.
pub(crate) fn hud_observation(
    world: &mut World,
    session: u32,
) -> Result<crate::physics_observation::HudObservation, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if find_race(world, session, Lifecycle::has_driver).is_none() {
        return Err(error("HUD binding has no native race"));
    }
    crate::physics_observation::hud(world).map_err(error)
}

/// Typed cold construction; values=[actor,obstacle,poseRevision,checkFramerate,
/// packetLength,packet...,mapDescriptors...]. No numerical facade is installed.
pub fn configure_multiplayer(
    world: &mut World,
    session: u32,
    id: u32,
    source: &str,
    values: &[f64],
) -> Result<(), RuntimeError> {
    if source.len() > 2_000_000
        || values.len() < 44
        || values.iter().any(|v| !v.is_finite())
        || values[4] < 38.
        || values[4].fract() != 0.
    {
        return Err(error("Invalid native multiplayer configuration"));
    }
    let mut config: serde_json::Value =
        serde_json::from_str(source).map_err(|_| error("Invalid native multiplayer metadata"))?;
    crate::race_modes::decode_numbers(&mut config);
    let length = values[4] as usize;
    if 5 + length >= values.len() {
        return Err(error("Invalid native multiplayer packet length"));
    }
    super::claim_driving(world, session, id).map_err(error)?;
    access(world, session, id, |world, life| {
        if life.multiplayer.is_some() {
            return Err("Native multiplayer already configured");
        }
        let mut multi = core::with_kernel(world, |kernel| {
            let mut driver = Driver::new_with(
                kernel,
                &values[5..5 + length],
                values[0] as u32,
                (values[1] >= 0.).then_some(values[1] as u32),
            )?;
            driver.pose_revision = values[2] as u32;
            driver.check_framerate = values[3] != 0.;
            driver
                .with_kernel(kernel)
                .configure_maps(&values[5 + length..])?;
            crate::race_multiplayer::Driving::new_with(kernel, driver, &config)
        })?;
        multi.ai = life.ai.take();
        life.driver = None;
        life.multiplayer = Some(multi);
        Ok(())
    })?;
    crate::race_modes::bind_driving_aliases(world, session, id, &config["modeHandles"])?;
    crate::race_frame::invalidate_sideband(world, session, id);
    Ok(())
}
pub(crate) struct MultiplayerReply {
    pub(crate) mode: serde_json::Value,
    pub(crate) actions: Vec<crate::race_modes::LifecycleAction>,
    pub(crate) driver: DriverFrame,
    pub(crate) input: Vec<f64>,
    pub(crate) result: serde_json::Value,
}

pub fn command_multiplayer(
    world: &mut World,
    session: u32,
    id: u32,
    source: &str,
) -> Result<String, RuntimeError> {
    if source.len() > 2_000_000 {
        return Err(error("Native multiplayer command budget"));
    }
    let mut c: serde_json::Value =
        serde_json::from_str(source).map_err(|_| error("Invalid native multiplayer command"))?;
    crate::race_modes::decode_numbers(&mut c);
    let magnet_rows = if c["op"] == "magnet-native-frame" {
        let fleet = read(world, session, id)
            .and_then(|life| {
                life.multiplayer
                    .as_ref()?
                    .pairing
                    .as_ref()
                    .map(|pair| pair.config.fleet)
            })
            .ok_or_else(|| error("Native magnet requires resident fleet"))?;
        Some(crate::replay_runtime::fleet_magnet_rows(
            world,
            fleet,
            c["time"].as_f64().unwrap_or(0.),
        )?)
    } else {
        None
    };
    let item_participants = if c["op"] == "item-authority" {
        let fleet =
            read(world, session, id).and_then(|life| life.multiplayer.as_ref()?.item_fleet());
        ItemParticipants::from_native(
            fleet
                .map(|fleet| crate::replay_runtime::fleet_item_poses(world, fleet))
                .unwrap_or_default(),
        )
    } else {
        ItemParticipants::default()
    };
    let reply = native_phase::run(world, |params| {
        params.command_multiplayer(session, id, &c, magnet_rows, item_participants)
    })?;
    project_multiplayer_reply(
        world,
        session,
        id,
        reply,
        c["observationTime"]
            .as_f64()
            .or_else(|| c["time"].as_f64())
            .unwrap_or(0.),
        !crate::race_frame::read_only_command(&c),
    )
}
pub fn advance_multiplayer(
    world: &mut World,
    session: u32,
    id: u32,
    values: &[f64],
) -> Result<String, RuntimeError> {
    let input = InputFrame::decode(values, true).map_err(error)?;
    let reply = simulate_multiplayer(world, session, id, &input)?;
    observe_multiplayer(world, session, id, reply, input.now)
}
pub(crate) fn observe_multiplayer(
    world: &mut World,
    session: u32,
    id: u32,
    reply: MultiplayerReply,
    time: f64,
) -> Result<String, RuntimeError> {
    project_multiplayer_reply(world, session, id, reply, time, true)
}
pub(crate) fn simulate_multiplayer(
    world: &mut World,
    session: u32,
    id: u32,
    input_frame: &InputFrame,
) -> Result<MultiplayerReply, RuntimeError> {
    native_phase::run(world, |params| params.multiplayer(session, id, input_frame))
}

fn project_multiplayer_reply(
    world: &mut World,
    session: u32,
    id: u32,
    reply: MultiplayerReply,
    time: f64,
    mutation: bool,
) -> Result<String, RuntimeError> {
    let project = if mutation {
        crate::race_frame::project_driver
    } else {
        crate::race_frame::observe_driver
    };
    let projection = project(world, session, id, &reply.driver, time, reply.input[19])?;
    let source = serde_json::to_string(&serde_json::json!({"revision":projection["revision"],"mode":reply.mode,"actions":reply.actions,"input":reply.input,"result":reply.result,"projection":projection})).map_err(|_|error("Native multiplayer projected reply"))?;
    if mutation {
        crate::race_frame::seal_delivery(world, session, id)?;
        crate::race_frame::invalidate_sideband(world, session, id);
    }
    Ok(source)
}
// Optimization note (native-frame-observation-allocation): frame ownership and exact
// f64 values stay typed through projection; the public JSON wire remains once.
// A borrowed/columnar semantic view is the next candidate (NOT_MEASURED), gated
// on independent full Driver/AI/callback/KSV and bounded CPU/GPU A/B.

pub(crate) fn mode_command(
    world: &mut World,
    session: u32,
    race: u32,
    kind: crate::race_modes::BoundModeKind,
    command: &serde_json::Value,
) -> Result<(serde_json::Value, serde_json::Value), RuntimeError> {
    let (state, result, mutation) = native_phase::run(world, |params| {
        params.bound_mode(session, race, kind, command)
    })?;
    use crate::race_multiplayer::mutation::ModeMutation;
    if mutation == ModeMutation::Discontinuity {
        crate::engine_frame::discontinuity(world, session, race)?;
    }
    if mutation != ModeMutation::None {
        crate::engine_frame::commit(world, session, race, false)?;
    }
    Ok((state, result))
}
pub(crate) fn giant_scale(world: &World, session: u32, race: u32) -> Option<[f64; 3]> {
    let life = read(world, session, race)?;
    Some(life.multiplayer.as_ref()?.giant.as_ref()?.scale())
}

#[cfg(test)]
mod reset_visibility_tests {
    use super::reset_visible;

    #[test]
    fn reset_visibility_alternates_every_100ms_and_restores_at_end() {
        let start = 10_250.;
        assert!(reset_visible(1., start, 10_250));
        assert!(reset_visible(1., start, 10_349));
        assert!(!reset_visible(1., start, 10_350));
        assert!(!reset_visible(1., start, 10_449));
        assert!(reset_visible(1., start, 10_450));
        assert!(!reset_visible(2., start, 10_550));
        assert!(reset_visible(3., start, 10_650));
        assert!(!reset_visible(3., start, 10_750));
        assert!(reset_visible(1., 0., 10_250));
        assert!(reset_visible(0., 0., 12_251));
        let retry_start = 10_000.;
        assert!(reset_visible(1., retry_start, 10_050));
        assert!(!reset_visible(1., retry_start, 10_150));
        assert!(reset_visible(1., retry_start, 10_250));
    }
}

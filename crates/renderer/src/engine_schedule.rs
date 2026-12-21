//! Host-requested ECS phases. These schedules never attach simulation to the
//! renderer's App.update/FixedUpdate, recovery warmup or an observation read.
use crate::camera_owner::CameraInput;
use crate::race_protocol::{ControlFrame, InputFrame, Request};
use crate::view_frame::ViewCamera;
use crate::RuntimeError;
use bevy::{
    ecs::schedule::{ExecutorKind, ScheduleLabel},
    prelude::*,
};
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct SimulationFrame;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct ViewPreparation;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct ViewInputs;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct ViewEvents;
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Input,
    Simulation,
    Observation,
    ViewInput,
    Actors,
    Publication,
}
#[derive(Resource, Default)]
struct Counters {
    simulation_requests: u64,
    view_requests: u64,
    completed_simulation: u64,
    completed_views: u64,
    failures: u64,
    phases: [u64; 6],
}
enum Prepared {
    Race(crate::race_protocol::FrameResult),
    Multiplayer {
        reply: crate::race_lifecycle::closed::MultiplayerReply,
        time: f64,
    },
}
#[derive(Resource, Default)]
struct SimulationWork {
    active: bool,
    binary: bool,
    session: u32,
    race: u32,
    invalidate_sideband: bool,
    request: Option<Request>,
    prepared: Option<Prepared>,
}
enum SimulationReply {
    Json(String),
    Binary(Vec<f64>),
}
#[derive(Default)]
struct SimulationOutcome(Option<Result<SimulationReply, RuntimeError>>);
#[derive(Resource, Default)]
struct ViewWork {
    active: bool,
    view: u32,
    time: f64,
    input: Option<CameraInput>,
    camera: Option<ViewCamera>,
    admitted: bool,
    resolved: Option<ViewCamera>,
    publication_started: bool,
}
#[derive(Default)]
struct ViewOutcome(Option<Result<(), RuntimeError>>);
fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}

// A view can be requested before the first driving step. Both schedules
// access the same resident race state, regardless of installation order.
fn initialize_shared(world: &mut World) {
    crate::race_frame::initialize_observation(world);
    crate::race_lifecycle::closed::native_phase::initialize(world);
    world.init_resource::<Counters>();
}

fn install_simulation(world: &mut World) {
    if world.contains_resource::<SimulationWork>() {
        return;
    }
    initialize_shared(world);
    world.init_resource::<SimulationWork>();
    world.insert_non_send_resource(SimulationOutcome::default());
    let mut simulation = Schedule::new(SimulationFrame);
    simulation.set_executor_kind(ExecutorKind::SingleThreaded);
    simulation.configure_sets((Phase::Input, Phase::Simulation, Phase::Observation).chain());
    simulation.add_systems((
        input.in_set(Phase::Input),
        simulate.in_set(Phase::Simulation),
        observe.in_set(Phase::Observation),
    ));
    world.add_schedule(simulation);
}

fn install_view(world: &mut World) {
    if world.contains_resource::<ViewWork>() {
        return;
    }
    initialize_shared(world);
    world.init_resource::<ViewWork>();
    world.init_resource::<crate::world_scene::EventWork>();
    world.init_resource::<crate::actor_model::PoseCollector>();
    world.init_resource::<crate::asset_core_scene::bank::Registry>();
    world.init_resource::<crate::gpu_publication::Queue>();
    world.insert_non_send_resource(ViewOutcome::default());
    let mut inputs = Schedule::new(ViewInputs);
    inputs.set_executor_kind(ExecutorKind::SingleThreaded);
    inputs.add_systems(
        (
            camera_resolve,
            view_input,
            participant_refresh,
            flag_refresh,
        )
            .chain()
            .in_set(Phase::ViewInput),
    );
    world.add_schedule(inputs);
    let mut events = Schedule::new(ViewEvents);
    events.set_executor_kind(ExecutorKind::SingleThreaded);
    events.add_systems(event_refresh);
    world.add_schedule(events);
    let mut view = Schedule::new(ViewPreparation);
    view.set_executor_kind(ExecutorKind::SingleThreaded);
    view.configure_sets((Phase::ViewInput, Phase::Actors, Phase::Publication).chain());
    view.add_systems((
        (magnet_prepare, effect_input, coating_prepare)
            .chain()
            .in_set(Phase::ViewInput),
        (
            actor_sample,
            actor_callbacks,
            shadow_prepare,
            attached_refresh,
            vehicle_prepare,
            race_fx,
            preview_tail,
        )
            .chain()
            .in_set(Phase::Actors),
        (
            view_publish,
            bevy::ecs::schedule::ApplyDeferred,
            view_retire,
            view_finish,
        )
            .chain()
            .in_set(Phase::Publication),
    ));
    world.add_schedule(view);
}
fn input(work: Res<SimulationWork>, mut counters: ResMut<Counters>) {
    if work.active {
        counters.phases[0] += 1;
    }
}
fn simulate(
    mut access: crate::race_lifecycle::closed::SimulationParams,
    mut frames: crate::engine_frame::CommitParams,
    mut work: ResMut<SimulationWork>,
    mut outcome: NonSendMut<SimulationOutcome>,
    mut counters: ResMut<Counters>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    counters.phases[1] += 1;
    let (session, race) = (work.session, work.race);
    let result = match work.request.take() {
        Some(Request::Multiplayer(input)) => {
            access
                .multiplayer(session, race, &input)
                .map(|reply| Prepared::Multiplayer {
                    reply,
                    time: input.now,
                })
        }
        Some(Request::Race(input)) => access.advance(session, race, &input).map(Prepared::Race),
        Some(Request::Control(control)) => {
            if matches!(
                control.kind,
                crate::race_protocol::ControlKind::Reset
                    | crate::race_protocol::ControlKind::Restart
                    | crate::race_protocol::ControlKind::RestoreObservation
            ) {
                work.invalidate_sideband = true;
            }
            access.control(session, race, &control).and_then(|out| {
                if control.discontinuity() {
                    frames.discontinuity(session, race).map_err(error)?;
                }
                Ok(Prepared::Race(out))
            })
        }
        None => Err(error("Engine simulation request already consumed")),
    };
    match result {
        Ok(prepared) => work.prepared = Some(prepared),
        Err(error) => outcome.0 = Some(Err(error)),
    }
}
fn observe(
    mut access: crate::race_frame::ObservationParams,
    mut work: ResMut<SimulationWork>,
    mut outcome: NonSendMut<SimulationOutcome>,
    mut counters: ResMut<Counters>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    counters.phases[2] += 1;
    if work.invalidate_sideband {
        access.invalidate_sideband(work.session, work.race);
        work.invalidate_sideband = false;
    }
    let result = match work.prepared.take() {
        Some(Prepared::Race(value)) if work.binary => access
            .observe_binary(work.session, work.race, value)
            .map(SimulationReply::Binary),
        Some(Prepared::Race(value)) => access
            .observe(work.session, work.race, value)
            .map(SimulationReply::Json),
        Some(Prepared::Multiplayer { reply, time }) if work.binary => access
            .observe_multiplayer_binary(work.session, work.race, reply, time)
            .map(SimulationReply::Binary),
        Some(Prepared::Multiplayer { reply, time }) => access
            .observe_multiplayer(work.session, work.race, reply, time)
            .map(SimulationReply::Json),
        None => Err(error("Engine simulation phase did not produce a frame")),
    };
    outcome.0 = Some(result);
}
fn camera_resolve(
    cameras: crate::camera_owner::CameraReadParams,
    models: Res<crate::views::Handles>,
    bindings: Query<(
        &crate::world_scene::SceneInstance,
        &crate::world_scene::ViewPacket,
    )>,
    mut work: ResMut<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
    mut counters: ResMut<Counters>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    let result = (|| {
        let entity = models
            .models
            .get(&work.view)
            .ok_or_else(|| error("Stale map"))?;
        let (instance, packet) = bindings.get(*entity).map_err(|_| error("Stale map"))?;
        cameras.resolve(
            instance.camera_owner,
            packet.viewport,
            work.input.as_ref().expect("Admitted camera input"),
        )
    })();
    match result {
        Ok(camera) => {
            work.camera = Some(camera);
            work.admitted = true;
            counters.view_requests += 1;
        }
        Err(error) => outcome.0 = Some(Err(error)),
    }
}
fn view_input(
    access: crate::world_scene::ViewAdmission,
    mut work: ResMut<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
    mut counters: ResMut<Counters>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    counters.phases[3] += 1;
    let camera = work.camera.expect("Admitted view camera");
    match access.validate(work.view, work.time, &camera) {
        Ok(()) => work.resolved = Some(camera),
        Err(error) => outcome.0 = Some(Err(error)),
    }
}
fn participant_refresh(
    mut access: crate::world_scene::ParticipantPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.refresh(work.view, work.time as u32) {
        outcome.0 = Some(Err(error));
    }
}
fn flag_refresh(
    mut access: crate::world_scene::FlagPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.refresh(work.view) {
        outcome.0 = Some(Err(error));
    }
}
fn event_refresh(
    mut access: crate::world_scene::EventPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.refresh(work.view) {
        outcome.0 = Some(Err(error));
    }
}
fn magnet_prepare(
    mut access: crate::world_scene::MagnetPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.prepare(work.view) {
        outcome.0 = Some(Err(error));
    }
}
fn effect_input(
    mut access: crate::world_scene::effects_owner::EffectInputPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.prepare(
        work.view,
        work.time as u32,
        &work.resolved.expect("Resolved camera"),
    ) {
        outcome.0 = Some(Err(error));
    }
}
fn actor_sample(
    mut access: crate::world_scene::preparation::ActorPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
    mut counters: ResMut<Counters>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    counters.phases[4] += 1;
    if let Err(error) = access.prepare(
        work.view,
        work.time,
        &work.resolved.expect("Resolved camera"),
    ) {
        outcome.0 = Some(Err(error));
    }
}
fn coating_prepare(
    mut access: crate::world_scene::coating_owner::CoatingPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.prepare(work.view, work.time) {
        outcome.0 = Some(Err(error));
    }
}
fn race_fx(
    mut access: crate::world_scene::preparation::Preparation,
    mut drift: openkart_simulation::app_runtime::DriftParams,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    let result = access.visit(work.view, |model, scenes| {
        crate::race_fx::Fx::prepare_native(model.instance, scenes, &mut drift, work.time as u32)
            .map_err(error)
    });
    if let Err(error) = result {
        outcome.0 = Some(Err(error));
    }
}
fn actor_callbacks(
    mut access: crate::world_scene::preparation::Preparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.after_actors(work.view, work.time) {
        outcome.0 = Some(Err(error));
    }
}
fn attached_refresh(
    mut access: crate::world_scene::AttachedPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.refresh(work.view, work.time as u32) {
        outcome.0 = Some(Err(error));
    }
}
fn vehicle_prepare(
    mut access: crate::world_scene::VehiclePreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.prepare(
        work.view,
        work.time,
        &work.resolved.expect("Resolved camera"),
    ) {
        outcome.0 = Some(Err(error));
    }
}
fn preview_tail(
    mut access: crate::world_scene::preparation::Preparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.preview_tail(work.view, &work.resolved.expect("Resolved camera")) {
        outcome.0 = Some(Err(error));
    }
}
fn shadow_prepare(
    mut access: crate::world_scene::ShadowPreparation,
    work: Res<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    if let Err(error) = access.prepare(work.view) {
        outcome.0 = Some(Err(error));
    }
}
fn view_publish(
    mut access: crate::world_scene::preparation::Preparation,
    mut work: ResMut<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
    mut counters: ResMut<Counters>,
) {
    if !work.active || outcome.0.is_some() {
        return;
    }
    counters.phases[5] += 1;
    work.publication_started = true;
    outcome.0 = Some(access.publish(
        work.view,
        work.time,
        &work.resolved.expect("Completed view input phase"),
    ));
}
/// A deferred-command barrier precedes this finish boundary even after a
/// partial callback error. Only successful preparation runs effect acceptance.
fn view_retire(world: &mut World) {
    let work = world.resource::<ViewWork>();
    if !work.active || !work.publication_started {
        return;
    }
    let view = work.view;
    let accepted = matches!(world.non_send_resource::<ViewOutcome>().0, Some(Ok(())));
    let result = crate::world_scene::finish_publication(world, view, accepted);
    if accepted {
        world.non_send_resource_mut::<ViewOutcome>().0 = Some(result);
    }
}
fn view_finish(
    mut access: crate::world_scene::effects_owner::FinishPreparation,
    mut work: ResMut<ViewWork>,
    mut outcome: NonSendMut<ViewOutcome>,
) {
    if !work.active || !work.publication_started {
        return;
    }
    if matches!(outcome.0, Some(Ok(()))) {
        outcome.0 = Some(access.finish(work.view));
    }
    work.publication_started = false;
}
fn dispatch_simulation_raw(
    world: &mut World,
    session: u32,
    race: u32,
    request: Request,
    binary: bool,
) -> Result<SimulationReply, RuntimeError> {
    install_simulation(world);
    if world.resource::<SimulationWork>().active {
        return Err(error("Reentrant engine simulation schedule"));
    }
    {
        let mut work = world.resource_mut::<SimulationWork>();
        work.active = true;
        work.binary = binary;
        work.session = session;
        work.race = race;
        work.invalidate_sideband = false;
        work.request = Some(request);
        work.prepared = None;
    }
    world.non_send_resource_mut::<SimulationOutcome>().0 = None;
    world.resource_mut::<Counters>().simulation_requests += 1;
    world.run_schedule(SimulationFrame);
    world.resource_mut::<SimulationWork>().active = false;
    let result = world
        .non_send_resource_mut::<SimulationOutcome>()
        .0
        .take()
        .unwrap_or_else(|| Err(error("Engine simulation schedule incomplete")));
    let mut counters = world.resource_mut::<Counters>();
    if result.is_ok() {
        counters.completed_simulation += 1;
    } else {
        counters.failures += 1;
    }
    result
}
fn dispatch_simulation(
    world: &mut World,
    session: u32,
    race: u32,
    request: Request,
) -> Result<String, RuntimeError> {
    match dispatch_simulation_raw(world, session, race, request, false)? {
        SimulationReply::Json(source) => Ok(source),
        SimulationReply::Binary(_) => Err(error("Unexpected binary simulation reply")),
    }
}
fn dispatch_simulation_binary(
    world: &mut World,
    session: u32,
    race: u32,
    request: Request,
) -> Result<Vec<f64>, RuntimeError> {
    match dispatch_simulation_raw(world, session, race, request, true)? {
        SimulationReply::Binary(words) => Ok(words),
        SimulationReply::Json(_) => Err(error("Unexpected JSON simulation reply")),
    }
}
pub fn advance(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
    multiplayer: bool,
) -> Result<String, RuntimeError> {
    let input = InputFrame::decode(values, multiplayer).map_err(error)?;
    let request = if multiplayer {
        Request::Multiplayer(input)
    } else {
        Request::Race(input)
    };
    dispatch_simulation(world, session, race, request)
}
pub fn advance_binary(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
    multiplayer: bool,
) -> Result<Vec<f64>, RuntimeError> {
    let input = InputFrame::decode(values, multiplayer).map_err(error)?;
    let request = if multiplayer {
        Request::Multiplayer(input)
    } else {
        Request::Race(input)
    };
    dispatch_simulation_binary(world, session, race, request)
}
pub fn control(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
) -> Result<String, RuntimeError> {
    let control = ControlFrame::decode(values).map_err(error)?;
    dispatch_simulation(world, session, race, Request::Control(control))
}
pub fn control_binary(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let control = ControlFrame::decode(values).map_err(error)?;
    dispatch_simulation_binary(world, session, race, Request::Control(control))
}
pub fn prepare_view(
    world: &mut World,
    view: u32,
    time: f64,
    camera: &[f64],
) -> Result<(), RuntimeError> {
    // The inclusive scene span must enclose every named view phase. Keeping
    // it in only the input system makes later phase residuals invalid.
    #[cfg(feature = "diagnostics")]
    let _scene_trace = crate::diagnostics::span(20);
    install_view(world);
    crate::asset_core_scene::bank::drain_retired(world);
    if let Ok(entity) = crate::world_scene::model_entity(world, view) {
        crate::gpu_publication::capture_frame_baseline(world, entity);
    }
    if world.resource::<ViewWork>().active {
        return Err(error("Reentrant engine view schedule"));
    }
    let input = CameraInput::decode(camera);
    {
        let mut work = world.resource_mut::<ViewWork>();
        work.active = true;
        work.view = view;
        work.time = time;
        work.input = Some(input);
        work.camera = None;
        work.admitted = false;
        work.resolved = None;
        work.publication_started = false;
    }
    world.non_send_resource_mut::<ViewOutcome>().0 = None;
    world.run_schedule(ViewInputs);
    world.run_schedule(ViewEvents);
    // Scene/Bank creation changes entity structure only when an event exhausts
    // its allocated slots. Warm event rows stay in their ordinary typed system.
    // Resume only that stage, preserving every row's restart/growth ordering.
    while world.non_send_resource::<ViewOutcome>().0.is_none()
        && world
            .resource::<crate::world_scene::EventWork>()
            .pending()
            .is_some()
    {
        match crate::world_scene::admit_event_growth(world) {
            Ok(()) => world.run_schedule(ViewEvents),
            Err(error) => world.non_send_resource_mut::<ViewOutcome>().0 = Some(Err(error)),
        }
    }
    if world.non_send_resource::<ViewOutcome>().0.is_some() {
        world
            .resource_mut::<crate::world_scene::EventWork>()
            .cancel();
    }
    world.run_schedule(ViewPreparation);
    world.resource_mut::<ViewWork>().active = false;
    crate::asset_core_scene::bank::drain_retired(world);
    let result = world
        .non_send_resource_mut::<ViewOutcome>()
        .0
        .take()
        .unwrap_or_else(|| Err(error("Engine view schedule incomplete")));
    if !world.resource::<ViewWork>().admitted {
        return result;
    }
    let mut counters = world.resource_mut::<Counters>();
    if result.is_ok() {
        counters.completed_views += 1;
    } else {
        counters.failures += 1;
    }
    result
}
pub fn stats(world: &World) -> String {
    let c = world.get_resource::<Counters>();
    serde_json::json!({"schema":1,"simulationRequests":c.map_or(0,|c|c.simulation_requests),"viewRequests":c.map_or(0,|c|c.view_requests),"completedSimulation":c.map_or(0,|c|c.completed_simulation),"completedViews":c.map_or(0,|c|c.completed_views),"failures":c.map_or(0,|c|c.failures),"phases":c.map_or([0;6],|c|c.phases),"phaseLabels":["input","simulation","observation","view-input","actors","publication"],"simulationAttachedToAppUpdate":false,"executor":"ordered-single-thread"}).to_string()
}
// Optimization note (ecs-phase-executor): native phases declare their typed ECS
// dependencies while retaining original ordered callbacks, partial failures and
// publication barriers. Parallel workers and numerical/layout optimizations
// remain NOT_MEASURED; change these only with independent behavior/performance A/B.

#[cfg(test)]
mod tests {
    use super::*;
    fn prepared_world() -> World {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        openkart_simulation::app_runtime::prepare_world(&mut world);
        world
    }

    fn run_idle_view(world: &mut World) {
        world.run_schedule(ViewInputs);
        world.run_schedule(ViewEvents);
        world.run_schedule(ViewPreparation);
    }

    #[test]
    fn simulation_alone_consumes_each_request_once_without_view_resources() {
        let mut world = prepared_world();
        install_simulation(&mut world);
        world.run_schedule(SimulationFrame);
        assert_eq!(world.resource::<Counters>().phases, [0; 6]);
        // A missing race fails during simulation, after consuming the input.
        let result = dispatch_simulation_raw(
            &mut world,
            1,
            1,
            Request::Race(InputFrame::decode(&[0., 0., 0.], false).unwrap()),
            true,
        );
        assert!(result.is_err());
        assert!(!world.contains_resource::<ViewWork>());
        assert!(!world.contains_resource::<crate::world_scene::EventWork>());
        assert!(!world.contains_resource::<crate::gpu_publication::Queue>());
        assert!(!world.contains_resource::<crate::actor_model::PoseCollector>());
        let counters = world.resource::<Counters>();
        assert_eq!(counters.simulation_requests, 1);
        assert_eq!(counters.failures, 1);
        assert_eq!(counters.phases, [1, 1, 0, 0, 0, 0]);
        let before = stats(&world);
        install_simulation(&mut world);
        world.run_schedule(SimulationFrame);
        assert_eq!(stats(&world), before);
        openkart_simulation::app_runtime::reset_world(&mut world);
    }

    #[test]
    fn either_schedule_can_run_first_and_reinstallation_preserves_state() {
        for view_first in [true, false] {
            let mut world = prepared_world();
            world.init_resource::<crate::views::Handles>();
            if view_first {
                // Exercise the real entry point without needing a window or GPU.
                let err = prepare_view(&mut world, 1, 0., &[]).unwrap_err();
                assert_eq!(err.to_string(), "Stale map");
                assert!(!world.contains_resource::<SimulationWork>());
            } else {
                install_simulation(&mut world);
                world.run_schedule(SimulationFrame);
                assert!(!world.contains_resource::<ViewWork>());
                assert!(!world.contains_resource::<crate::gpu_publication::Queue>());
                assert!(!world.contains_resource::<crate::actor_model::PoseCollector>());
            }
            world.resource_mut::<Counters>().completed_simulation = 7;
            let before = stats(&world);
            for _ in 0..2 {
                install_simulation(&mut world);
                install_view(&mut world);
                world.run_schedule(SimulationFrame);
                run_idle_view(&mut world);
                assert_eq!(stats(&world), before);
                assert!(world.non_send_resource::<SimulationOutcome>().0.is_none());
                assert!(world.non_send_resource::<ViewOutcome>().0.is_none());
            }
            openkart_simulation::app_runtime::reset_world(&mut world);
        }
    }
}

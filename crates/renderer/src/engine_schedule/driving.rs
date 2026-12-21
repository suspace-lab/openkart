//! Only explicit simulation requests can enter the input → simulation → observation chain.
use super::{error, initialize_shared, Counters};
use crate::race_protocol::{ControlFrame, InputFrame, Request};
use crate::RuntimeError;
use bevy::{
    ecs::schedule::{ExecutorKind, ScheduleLabel},
    prelude::*,
};

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct SimulationFrame;
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Input,
    Simulation,
    Observation,
}
enum Prepared {
    Race(crate::race_protocol::FrameResult),
    Multiplayer {
        reply: crate::race_lifecycle::closed::MultiplayerReply,
        time: f64,
    },
}
#[derive(Resource, Default)]
pub(super) struct SimulationWork {
    active: bool,
    binary: bool,
    session: u32,
    race: u32,
    invalidate_sideband: bool,
    request: Option<Request>,
    prepared: Option<Prepared>,
}
pub(super) enum SimulationReply {
    Json(String),
    Binary(Vec<f64>),
}
#[derive(Default)]
pub(super) struct SimulationOutcome(pub(super) Option<Result<SimulationReply, RuntimeError>>);

pub(super) fn install_simulation(world: &mut World) {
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

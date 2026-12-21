//! Camera, scene and publication work for a view request. Repeating a view
//! request must never submit a driving request or advance a race revision.
use super::{error, initialize_shared, Counters};
use crate::camera_owner::CameraInput;
use crate::view_frame::ViewCamera;
use crate::RuntimeError;
use bevy::{
    ecs::schedule::{ExecutorKind, ScheduleLabel},
    prelude::*,
};

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ViewPreparation;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ViewInputs;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ViewEvents;
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
enum Phase {
    ViewInput,
    Actors,
    Publication,
}
#[derive(Resource, Default)]
pub(super) struct ViewWork {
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
pub(super) struct ViewOutcome(pub(super) Option<Result<(), RuntimeError>>);

pub(super) fn install_view(world: &mut World) {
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

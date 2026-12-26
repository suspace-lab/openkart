//! Resident replay/remote pose bindings. Resource identities cross once; frame
//! transforms, controller inputs and booster clocks remain in the same World.
use super::{error, frame, resolve_camera, ModelRead};
use crate::RuntimeError;
use bevy::prelude::*;
use openkart_race_hud::presentation::ObserverView;
use openkart_simulation::app_runtime as core;
/// Resolve the wire tag once, when actors are admitted. A replay stays a
/// replay even in a view that also has a scripted fleet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pose {
    Driver(usize),
    Fleet(u32),
    Replay(u32),
}
#[derive(Clone, Copy)]
struct Binding {
    actor: u32,
    pose: Pose,
    flags: u32,
}
impl Binding {
    fn from_wire(row: &[u32]) -> Self {
        let pose = if row[1] & 0x80000000 != 0 {
            Pose::Fleet(row[1] & 0x7fffffff)
        } else {
            Pose::Replay(row[1])
        };
        Self {
            actor: row[0],
            pose,
            flags: row[2],
        }
    }
}

/// A published observation overrides pose sampling only. It never writes to
/// the local simulation, replays input or obtains a second race clock.
pub(crate) struct Projection {
    // Camera selection never reorders vehicles, item ownership or the receipt.
    pub(crate) observer: Option<(ObserverView, crate::RolloutFrame)>,
    pub(crate) primary: crate::RolloutFrame,
    pub(crate) finish_at_ms: Option<f64>,
    peers: Vec<[f64; 64]>,
    drafts: [(bool, bool); 8],
    step: u32,
    crash: bool,
    landing: bool,
    finish_played: [bool; 8],
}

impl Projection {
    // The authority retains the last finish event for late or corrected
    // samples. A view submits it just once, like the resident animation owner.
    pub(super) fn sample(&mut self) -> crate::RolloutFrame {
        let mut primary = self.primary;
        if primary.phase != 5 {
            if let Some(pose) = &mut primary.rider {
                if pose.finish_motion != 0 && std::mem::replace(&mut self.finish_played[0], true) {
                    pose.finish_motion = 0;
                }
            }
            for (actor, played) in self.peers.iter_mut().zip(&mut self.finish_played[1..]) {
                if actor[9] != 0. && std::mem::replace(played, true) {
                    actor[9] = 0.;
                }
            }
        }
        primary
    }

    pub(super) fn driving_fx(&mut self) -> core::physics::DrivingFxInput {
        let mut body = [0.; 18];
        super::view_prepare::project_body(&mut body, &self.primary);
        core::physics::DrivingFxInput {
            body,
            grounded: self.primary.wheel_contact,
            // A remote sample doesn't carry the wheel triangle. Never select
            // dust effects using the starting grid's road material.
            triangle: -1,
            crash: std::mem::take(&mut self.crash),
            landing: std::mem::take(&mut self.landing),
        }
    }
}

pub struct Participants {
    field: Option<Entity>,
    pub(crate) story: Option<(u32, u32)>,
    pub(crate) pending_results: Vec<(u32, openkart_race_hud::finish::FinishOutcome)>,
    bindings: Vec<Binding>,
    effects: Vec<(usize, crate::race_fx::BoosterTimeline)>,
    hidden: std::collections::BTreeSet<u32>,
    pub(super) shadows: Vec<(usize, usize, usize, usize, [f64; 4], bool)>,
}
// Driver poses and draft samples use the view order (focus first). A replay
// or story actor may share the view but never owns a live driver slot.
fn draft_flags(frame: &crate::RolloutFrame) -> (bool, bool) {
    if frame.phase != 2 || frame.reset_kart_action || frame.finish_ms.is_some() {
        return (false, false);
    }
    (frame.draft.charging, frame.draft.hud_active)
}

impl Participants {
    pub(super) fn draft(
        &self,
        actor: usize,
        projection: Option<&Projection>,
        fields: &Query<&crate::race_lifecycle::closed::grid::RaceField>,
    ) -> Option<(bool, bool)> {
        let owner = self.field?;
        let slot = if actor == 0 {
            0
        } else {
            self.bindings
                .iter()
                .find_map(|binding| match binding.pose {
                    Pose::Driver(index) if binding.actor as usize == actor => Some(index + 1),
                    _ => None,
                })?
        };
        if let Some(projection) = projection {
            return projection.drafts.get(slot).copied();
        }
        fields.get(owner).ok()?.frames().get(slot).map(draft_flags)
    }

    pub(super) fn contains(&self, actor: usize) -> bool {
        self.bindings.iter().any(|row| row.actor as usize == actor)
    }
    pub(super) fn local_roster(&self, count: usize) -> bool {
        count > 1
            && self.bindings.len() == count - 1
            && (1..count).all(|actor| self.contains(actor))
    }
    pub fn reset(&mut self) {
        self.story = None;
        self.pending_results.clear();
        self.hidden.clear();
        for (_, timeline) in &mut self.effects {
            timeline.reset();
        }
    }
    pub(super) fn visible(&mut self, actor: u32, visible: bool) -> Result<(), &'static str> {
        if !self.contains(actor as usize) {
            return Err("Unbound participant visibility");
        };
        if visible {
            self.hidden.remove(&actor);
        } else {
            self.hidden.insert(actor);
        }
        Ok(())
    }
}
pub(super) fn prepare_timelines(
    instance: &mut super::SceneInstance,
    scenes: &mut super::preparation::Scenes<'_, '_, '_>,
    time: u32,
) -> Result<(), &'static str> {
    let super::SceneInstance {
        participants,
        actors,
        race_enabled,
        race_paused,
        race_sampled,
        race_head_effect,
        sources,
        geometries,
        materials,
        animations,
        controllers,
        morphs,
        ..
    } = instance;
    if *race_enabled && *race_paused && !*race_sampled {
        return Ok(());
    }
    let Some(participants) = participants.as_mut() else {
        return Ok(());
    };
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
    for (actor, timeline) in &mut participants.effects {
        let input = scenes.actor(columns.actors[*actor])?.input;
        let visible = input[41] != 0.;
        timeline.prepare_columns(
            &mut columns,
            scenes,
            time,
            if visible { input[43] as u32 } else { 0 },
            if visible { input[42] as u32 } else { 0 },
            visible && input[4] != 0.,
            input[47] != 0.,
            true,
        )?;
    }
    Ok(())
}
pub fn local_roster(model: &impl ModelRead) -> bool {
    let model = model.read();
    model
        .instance
        .participants
        .as_ref()
        .is_some_and(|p| p.local_roster(model.instance.actors.len()))
}
fn validate_binding_wire(bindings: &[u32], effects: &[f64]) -> Result<(), &'static str> {
    if bindings.is_empty() || bindings.len() % 3 != 0 || bindings.len() / 3 > 8 {
        return Err("Participant binding layout");
    }
    if effects.len() % 22 != 0 {
        return Err("Participant effect layout");
    }
    // The same per-actor limit applies to local and remote booster timelines.
    // One shadow belongs to each actor; a full roster must not share one
    // actor's resource budget. Keep both packet and individual owner bounds.
    let count = bindings.len() / 3;
    if effects.len() / 22 > count * (crate::race_fx::MAX_BOOSTER_SOURCES + 1) {
        return Err("Participant effect packet budget");
    }
    if effects.iter().any(|v| !v.is_finite()) {
        return Err("Non-finite participant effect");
    }
    let owners = bindings
        .chunks_exact(3)
        .map(|row| row[0])
        .collect::<std::collections::BTreeSet<_>>();
    let mut counts = std::collections::BTreeMap::<u32, (usize, usize)>::new();
    for row in effects.chunks_exact(22) {
        if row[0] < 0.
            || row[0].fract() != 0.
            || row[0] > u32::MAX as f64
            || !owners.contains(&(row[0] as u32))
        {
            return Err("Participant effect owner");
        }
        let counter = counts.entry(row[0] as u32).or_default();
        if row[2] == 0. {
            counter.1 += 1;
            if counter.1 > 1 {
                return Err("Duplicate participant shadow owner");
            }
        } else {
            counter.0 += 1;
            if counter.0 > crate::race_fx::MAX_BOOSTER_SOURCES {
                return Err("Participant booster budget");
            }
        }
    }
    Ok(())
}
pub fn participants(
    world: &mut World,
    view: u32,
    bindings: &[u32],
    effects: &[f64],
    source: &str,
) -> Result<(), RuntimeError> {
    bind(world, view, None, bindings, effects, source)
}

fn bind(
    world: &mut World,
    view: u32,
    live: Option<(Entity, Vec<u32>)>,
    bindings: &[u32],
    effects: &[f64],
    source: &str,
) -> Result<(), RuntimeError> {
    let model = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale participant view"))?;
    crate::simulation::validate(world, model.session)?;
    if model.view.sealed {
        return Err(error("Participant binding after view seal"));
    }
    if model.instance.participants.is_some() {
        return Err(error("Participants already bound"));
    }
    let mut owned = std::collections::BTreeSet::new();
    if let Some((_, actors)) = &live {
        if actors.len() + bindings.len() / 3 > 8
            || actors.iter().any(|&actor| {
                actor == 0 || actor as usize >= model.instance.actors.len() || !owned.insert(actor)
            })
        {
            return Err(error("Invalid native participant"));
        }
    }
    if owned.is_empty() || !bindings.is_empty() || !effects.is_empty() {
        validate_binding_wire(bindings, effects).map_err(|message| {
            error(&format!(
                "{message} (actors={}, effectRows={})",
                bindings.len() / 3,
                effects.len() / 22
            ))
        })?;
    }
    let mut poses = std::collections::BTreeSet::new();
    for row in bindings.chunks_exact(3) {
        if row[0] as usize >= model.instance.actors.len()
            || row[1] == 0
            || row[2] > 15
            || !owned.insert(row[0])
            || !poses.insert(row[1])
        {
            return Err(error("Participant actor/pose binding"));
        }
    }
    if source.len() > 2048 {
        return Err(error("Participant player binding budget"));
    }
    let names: Vec<(u32, String)> =
        serde_json::from_str(source).map_err(|_| error("Participant player binding JSON"))?;
    let mut players = std::collections::BTreeMap::new();
    for (actor, name) in names {
        if !owned.contains(&actor)
            || name.is_empty()
            || name.len() > 128
            || players.values().any(|old| old == &name)
            || players.insert(actor, name).is_some()
        {
            return Err(error("Participant player identity binding"));
        }
    }
    let mut by_actor = std::collections::BTreeMap::<usize, Vec<f64>>::new();
    let mut sources = std::collections::BTreeSet::new();
    let mut shadows = vec![];
    for row in effects.chunks_exact(22) {
        if row[1] < 0. || row[1].fract() != 0. {
            return Err(error("Participant effect source"));
        }
        if row[2] == 0. {
            let actor = row[0] as usize;
            let geometry = row[1] as usize;
            let node = row[3] as usize;
            let draw = super::draw_binding(&model, row[4], geometry).map_err(error)?;
            if row[3..5].iter().any(|v| *v < 0. || v.fract() != 0.)
                || geometry >= model.instance.geometries.len()
                || draw >= model.instance.draws.len()
                || node >= super::actor(world, view, actor)?.matrices.len()
                || model.instance.draws[draw].geometry != geometry
                || model.instance.geometries[geometry].vertices.len() != 36
                || model.instance.geometries[geometry].indices.len() != 6
                || ![0., 1.].contains(&row[5])
                || row[10..].iter().any(|v| *v != 0.)
                || shadows
                    .iter()
                    .any(|r: &(usize, usize, usize, usize, [f64; 4], bool)| {
                        r.1 == geometry || r.2 == draw
                    })
            {
                return Err(error("Participant shadow binding"));
            }
            shadows.push((
                actor,
                geometry,
                draw,
                node,
                row[6..10].try_into().unwrap(),
                row[5] != 0.,
            ));
        } else {
            if !sources.insert(row[1] as usize) {
                return Err(error("Duplicate participant source"));
            }
            by_actor
                .entry(row[0] as usize)
                .or_default()
                .extend(&row[1..]);
        }
    }
    let timelines = by_actor
        .into_iter()
        .map(|(actor, rows)| {
            crate::race_fx::BoosterTimeline::read(
                &model,
                actor,
                &rows,
                super::actor(world, view, actor)
                    .map_err(|_| "Stale participant actor")?
                    .matrices
                    .len(),
            )
            .map(|timeline| (actor, timeline))
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    super::mark_display_effect_sources(
        model.instance,
        timelines
            .iter()
            .flat_map(|(_, timeline)| timeline.sources()),
    );
    for (_, timeline) in &timelines {
        for source in timeline.sources() {
            model.instance.sources[source].visible = false;
        }
    }
    for &(_, geometry, _, _, _, _) in &shadows {
        model.instance.geometries[geometry].dynamic = true;
    }
    let mut roster = Vec::with_capacity(owned.len());
    let field = live.map(|(owner, actors)| {
        roster.extend(actors.into_iter().enumerate().map(|(slot, actor)| Binding {
            actor,
            pose: Pose::Driver(slot),
            flags: 0,
        }));
        owner
    });
    roster.extend(bindings.chunks_exact(3).map(Binding::from_wire));
    model.instance.participants = Some(Participants {
        field,
        story: None,
        pending_results: Vec::new(),
        bindings: roster,
        effects: timelines,
        hidden: Default::default(),
        shadows,
    });
    Ok(())
}
pub fn participant_prepare(
    world: &mut World,
    view: u32,
    time: f64,
    camera: &[f64],
    viewport: &[f64],
) -> Result<(), RuntimeError> {
    let resolved = resolve_camera(world, view, camera)?;
    super::validate_view_frame(time, &resolved)?;
    if ![2, 3].contains(&viewport.len())
        || viewport[..2]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0. || *v > 4096.)
        || viewport.len() == 3 && ![0., 1.].contains(&viewport[2])
    {
        return Err(error("Participant viewport"));
    }
    let model = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale participant view"))?;
    crate::simulation::validate(world, model.session)?;
    if model.instance.participants.is_none() {
        return Err(error("Unbound participant view"));
    }
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    model.view.viewport.copy_from_slice(&viewport[..2]);
    if viewport.len() == 3 {
        model.instance.race_head_effect = viewport[2] != 0.;
    }
    frame(world, view, time, camera)?;
    world.resource_mut::<crate::views::Handles>().active = Some(view);
    Ok(())
}
// Optimization note (participant-input-scratch): keep owned, validated bootstrap IDs
// and per-frame input staging so an unsampled/stale rider cannot partially
// publish actor inputs. Scratch reuse and packed ECS queries are NOT_MEASURED;
// require seek/reset, retained snapshots, multi-rider ordering and CPU/GPU A/B.

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ParticipantPreparation<'w, 's> {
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
    actors: Query<'w, 's, &'static mut crate::actor_model::Actor>,
    fields: Query<'w, 's, &'static crate::race_lifecycle::closed::grid::RaceField>,
    drivers: crate::race_lifecycle::DriverParams<'w, 's>,
    replay: crate::replay_runtime::MutableReplayPresentationParams<'w>,
    modes: crate::race_modes::ModeParams<'w, 's>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl ParticipantPreparation<'_, '_> {
    pub(crate) fn refresh(&mut self, view: u32, time: u32) -> Result<(), RuntimeError> {
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale participant view"))?;
        let (identity, assets, mut instance, packet) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale participant view"))?;
        if instance.race_enabled && instance.race_paused && !instance.race_sampled {
            return Ok(());
        }
        let Some(participants) = &instance.participants else {
            return Ok(());
        };
        let session = identity.session;
        let mut inputs = Vec::with_capacity(instance.actors.len());
        let drivers = if let Some(projected) = &instance.projection {
            projected.peers.as_slice()
        } else if let Some(owner) = participants.field {
            self.fields
                .get(owner)
                .map_err(|_| error("Stale race field"))?
                .actors
                .as_slice()
        } else {
            &[]
        };
        for binding in &participants.bindings {
            let available = match binding.pose {
                Pose::Driver(i) => i < drivers.len(),
                Pose::Fleet(slot) => participants
                    .story
                    .and_then(|(fleet, _)| self.modes.scenario_pose(fleet, slot))
                    .is_some(),
                Pose::Replay(pose) => self
                    .replay
                    .actor_pose(pose, &self.modes, &self.drivers)
                    .is_some(),
            };
            if !available {
                return Err(error("Stale or unsampled participant pose"));
            }
        }
        for &Binding { actor, pose, flags } in &participants.bindings {
            let mut input = match pose {
                Pose::Driver(i) => Some(drivers[i]),
                Pose::Fleet(slot) => participants.story.and_then(|(fleet, elapsed)| {
                    self.modes.scenario_actor_input(fleet, slot, elapsed)
                }),
                Pose::Replay(pose) => self.replay.actor_input_mode(
                    pose,
                    time,
                    flags & 2 == 0,
                    &self.modes,
                    &self.drivers,
                ),
            }
            .ok_or_else(|| error("Unadmitted participant presentation"))?;
            if let Pose::Fleet(slot) = pose {
                if let Some((_, outcome)) = participants
                    .pending_results
                    .iter()
                    .find(|(id, _)| *id == slot)
                {
                    input[9] = outcome.rider_motion() as f64;
                }
            }
            if !matches!(pose, Pose::Driver(_)) {
                input[6] = (flags & 1) as f64;
            }
            if flags & 8 != 0 {
                input[47] = if flags & 4 != 0 { 1. } else { 0. };
            }
            inputs.push((actor, input));
        }
        if !inputs.is_empty() {
            self.publications.mark(
                entity,
                super::ModelRef {
                    session,
                    assets,
                    instance: &instance,
                    view: packet,
                }
                .preparation_domains(),
            );
        }
        for (actor, mut input) in inputs {
            if participants.hidden.contains(&actor) {
                input[41] = 0.;
            }
            let actor = *instance
                .actors
                .get(actor as usize)
                .ok_or_else(|| error("Stale actor"))?;
            self.actors
                .get_mut(actor)
                .map_err(|_| error("Stale actor"))?
                .input = input;
        }
        // A second view or a held result must not restart a result motion.
        if !participants.pending_results.is_empty() {
            instance
                .participants
                .as_mut()
                .unwrap()
                .pending_results
                .clear();
        }
        Ok(())
    }
}

#[cfg(test)]
mod binding_budget_tests {
    use super::validate_binding_wire;

    #[test]
    fn projected_roster_keeps_fleet_and_replay_owners_distinct() {
        use super::{Binding, Pose};
        let fleet = Binding::from_wire(&[1, 0x80000003, 0]);
        let replay = Binding::from_wire(&[2, 3, 2]);
        assert_eq!(fleet.pose, Pose::Fleet(3));
        assert_eq!(replay.pose, Pose::Replay(3));
    }

    #[test]
    fn restart_keeps_fleet_slots_but_discards_the_previous_race() {
        use super::{Binding, Participants, Pose};
        let mut participants = Participants {
            field: None,
            story: Some((7, 1234)),
            pending_results: vec![(1, openkart_race_hud::finish::FinishOutcome::BeatTarget)],
            bindings: vec![Binding::from_wire(&[1, 0x80000001, 0])],
            effects: vec![],
            hidden: [1].into(),
            shadows: vec![],
        };
        participants.reset();
        assert_eq!(participants.story, None);
        assert!(participants.pending_results.is_empty());
        assert!(participants.hidden.is_empty());
        assert_eq!(participants.bindings[0].pose, Pose::Fleet(1));
    }

    fn bindings(actors: u32) -> Vec<u32> {
        (1..=actors).flat_map(|actor| [actor, actor, 0]).collect()
    }
    fn effects(actor: u32, count: usize, shadow: bool) -> Vec<f64> {
        let mut values = vec![0.; count * 22];
        for (index, row) in values.chunks_exact_mut(22).enumerate() {
            row[0] = actor as f64;
            row[1] = index as f64;
            row[2] = if shadow { 0. } else { 1. };
            if !shadow {
                for slot in [6, 11, 16, 21] {
                    row[slot] = 1.;
                }
            }
        }
        values
    }
    #[test]
    fn full_roster_keeps_each_actors_effect_budget() {
        let mut rows = vec![];
        for actor in 1..=7 {
            rows.extend(effects(actor, 24, false));
            rows.extend(effects(actor, 1, true));
        }
        assert_eq!(rows.len() / 22, 175);
        assert_eq!(validate_binding_wire(&bindings(7), &rows), Ok(()));
        let mut maximum = vec![];
        for actor in 1..=8 {
            maximum.extend(effects(actor, crate::race_fx::MAX_BOOSTER_SOURCES, false));
            maximum.extend(effects(actor, 1, true));
        }
        assert_eq!(validate_binding_wire(&bindings(8), &maximum), Ok(()));
    }
    #[test]
    fn another_actors_unused_budget_does_not_allow_oversized_timeline() {
        assert_eq!(
            validate_binding_wire(&bindings(2), &effects(1, 129, false)),
            Err("Participant booster budget")
        );
        assert_eq!(
            validate_binding_wire(&bindings(2), &effects(1, 2, true)),
            Err("Duplicate participant shadow owner")
        );
        assert_eq!(
            validate_binding_wire(&bindings(2), &effects(3, 1, false)),
            Err("Participant effect owner")
        );
    }
    #[test]
    fn malformed_or_nonfinite_wire_is_never_accepted() {
        assert_eq!(
            validate_binding_wire(&bindings(9), &[]),
            Err("Participant binding layout")
        );
        assert_eq!(
            validate_binding_wire(&[1, 1], &[]),
            Err("Participant binding layout")
        );
        assert_eq!(
            validate_binding_wire(&bindings(1), &[0.]),
            Err("Participant effect layout")
        );
        let mut invalid = effects(1, 1, false);
        invalid[21] = f64::NAN;
        assert_eq!(
            validate_binding_wire(&bindings(1), &invalid),
            Err("Non-finite participant effect")
        );
    }
    #[test]
    fn packet_budget_is_bounded_by_its_admitted_roster() {
        assert_eq!(
            validate_binding_wire(&bindings(2), &effects(1, 259, false)),
            Err("Participant effect packet budget")
        );
        assert_eq!(validate_binding_wire(&bindings(1), &[]), Ok(()));
    }
}

/// Bind native drivers together with existing replay and scripted actors.
/// Native bindings are resolved by ECS owner and slot, never by replay ID.
pub(crate) fn race_participants(
    world: &mut World,
    view: u32,
    race: u32,
    live: &[u32],
    others: &[u32],
) -> Result<(), RuntimeError> {
    let session = crate::world_scene::get_model(world, view)
        .ok_or_else(|| error("Stale view"))?
        .session;
    let owner = crate::race_lifecycle::race_entity(world, session, race)
        .ok_or_else(|| error("Stale race"))?;
    bind(
        world,
        view,
        (!live.is_empty()).then(|| (owner, live.to_vec())),
        others,
        &[],
        "[]",
    )
}

/// Publish a complete set of display poses atomically. A corrected sample
/// may replace a previous prediction for the same step.
pub(crate) fn project(
    world: &mut World,
    view: u32,
    frames: &[crate::RolloutFrame],
    step: u32,
    observer: Option<ObserverView>,
) -> Result<(), RuntimeError> {
    let observer = match observer {
        Some(view) => Some((
            view,
            *frames
                .get(view.seat)
                .ok_or_else(|| error("Invalid observed driver"))?,
        )),
        None => None,
    };
    let model = super::get_model(world, view).ok_or_else(|| error("Stale projected view"))?;
    crate::simulation::validate(world, model.session)?;
    let rigid = world
        .resource::<crate::views::Handles>()
        .models
        .get(&view)
        .and_then(|&e| world.get::<super::view_prepare::RigidDriver>(e))
        .cloned();
    let count = model.instance.participants.as_ref().map_or_else(
        || rigid.as_ref().map_or(0, |r| r.roots.len() - 1),
        |roster| {
            roster
                .bindings
                .iter()
                .filter(|b| matches!(b.pose, Pose::Driver(_)))
                .count()
        },
    );
    if model
        .instance
        .projection
        .as_ref()
        .is_some_and(|sample| sample.step > step)
    {
        return Err(error("Stale projected race step"));
    }
    if frames.len() != count + 1 || frames.len() > 8 {
        return Err(error("Mismatched projected roster"));
    }
    for f in frames {
        super::view_prepare::validate_driver(f)?;
    }
    let primary = frames[0];
    // Derive every extra chassis from the same admitted reference kart.
    let (v, flags) = crate::physics_observation::snapshot(world).map_err(error)?;
    let peers = frames[1..]
        .iter()
        .map(|f| super::view_prepare::sample_actor(v, flags, f))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(mount) = &rigid {
        mount.peers(&mut super::model_mut(world, view)?, frames)?;
    }
    let model = super::get_model_mut(world, view).ok_or_else(|| error("Stale projected view"))?;
    let finish_at_ms = primary.finish_ms.map(|finish| {
        model
            .instance
            .projection
            .as_ref()
            .and_then(|p| p.finish_at_ms)
            .unwrap_or(primary.time_ms - primary.elapsed_ms + finish)
    });
    let prior = model.instance.projection.as_ref().filter(|p| p.step < step);
    let crash = prior.is_some_and(|p| primary.crashes > p.primary.crashes);
    let landing = prior.is_some_and(|p| primary.wheel_contact && !p.primary.wheel_contact);
    let finish_played = model
        .instance
        .projection
        .as_ref()
        .map_or([false; 8], |p| p.finish_played);
    let mut drafts = [(false, false); 8];
    for (out, frame) in drafts.iter_mut().zip(frames) {
        *out = draft_flags(frame);
    }
    let old_focus = model
        .instance
        .projection
        .as_ref()
        .and_then(|p| p.observer.as_ref().map(|o| o.0.seat));
    if old_focus != observer.as_ref().map(|o| o.0.seat) {
        model.instance.follow.reset();
        model.instance.race_camera_frame.clear();
    }
    let previous = model.instance.projection.replace(Projection {
        observer,
        drafts,
        primary,
        peers,
        step,
        finish_at_ms,
        crash,
        landing,
        finish_played,
    });
    if previous.is_none_or(|p| {
        // A rigid DNF can advance the field clock and step on a frozen pose.
        // Reapplying the follow filter even at zero delta shifts the camera.
        if rigid.is_some() && primary.phase == 4 && primary.finish_ms.is_none() {
            let mut prior = p.primary;
            prior.elapsed_ms = primary.elapsed_ms;
            prior != primary
        } else {
            p.step != step || p.primary != primary
        }
    }) {
        model.instance.race_camera_frame.clear();
    }
    Ok(())
}

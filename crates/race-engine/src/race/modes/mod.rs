//! Existing gameplay state machines resident in the renderer's Main World.
//! Inputs retain the original service-authority boundary; commands never invent
//! inventory/results. Source semantics: engine/src/race/{warp,multiplayer-lifecycle,
//! random-ability-runtime,magnet-runtime}, license/driving-lesson and maze/race.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub(crate) mod context;
use openkart_rules::{
    magnet,
    wire::{boolean_or_nonzero, number_or_zero},
};
mod magnet_presentation;
mod maze;
use magnet::MagnetCommand;
pub(crate) use magnet::{Magnet, MagnetBody, MagnetPeer};
pub(crate) use magnet_presentation::CrosshairSprite;
use maze::Maze;
pub(crate) use openkart_rules::ability::{Ability, RandomAbility, RandomAbilityIdentity};
pub(crate) use openkart_rules::lesson::{Lesson, LessonAction, LessonObservation};
pub(crate) use openkart_rules::race_lifecycle::{
    Lifecycle, LifecycleAction, LifecycleCommand, TimingSignal,
};
pub(crate) use openkart_rules::warp::{Warp, WarpAction, WarpFrame, WarpSettings};
use openkart_rules::{
    ability::{AbilityCommand, RandomAbilityCommand},
    lesson::{LessonCommand, LessonProfile},
    warp::WarpCommand,
};
mod practice_history;
#[cfg(feature = "desktop")]
pub(crate) use context::ModeReadParams;
pub(crate) use context::{LegacyModeContext, ModeContext, ModeFrame, ModeKernel, ModeParams};
fn err(s: impl ToString) -> RuntimeError {
    RuntimeError::message(&s.to_string())
}
enum AiModeCommand {
    Schedule(u32),
    Hook {
        phase: u32,
        time: u32,
        local_active: bool,
        half_extents: [f64; 2],
    },
    Observe,
    Finishes,
}

impl AiModeCommand {
    fn from_wire(wire: &Value) -> Result<Self, RuntimeError> {
        let time = || tick(number_or_zero(&wire["time"]));
        match wire["op"].as_str() {
            Some("schedule") => Ok(Self::Schedule(time())),
            Some("hook") => Ok(Self::Hook {
                phase: number_or_zero(&wire["phase"]) as u32,
                time: time(),
                local_active: boolean_or_nonzero(&wire["localActive"]),
                half_extents: [
                    number_or_zero(&wire["halfWidth"]),
                    number_or_zero(&wire["halfLength"]),
                ],
            }),
            Some("observe") => Ok(Self::Observe),
            Some("finishes") => Ok(Self::Finishes),
            _ => Err(err("Unknown AI fleet command")),
        }
    }
}

fn tick(v: f64) -> u32 {
    openkart_simulation::app_runtime::number_word(v)
}
pub(crate) use openkart_rules::wire::decode_numbers;
#[derive(Resource, Default)]
pub struct ModeOwners {
    next: u32,
    states: BTreeMap<u32, Mode>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoundModeKind {
    Lifecycle,
    Warp,
    Giant,
    Lte,
    Magnet,
    Random,
    Ability,
}

pub(crate) fn audio_draft(world: &World, session: u32, race: u32) -> (bool, bool) {
    world
        .get_resource::<ModeOwners>()
        .and_then(|owners| {
            owners.states.values().find_map(|mode| {
                if let Mode::Slipstream(stream) = mode {
                    if stream.belongs_to_race(session, race) {
                        return stream.presentation_flags(session, None, true);
                    }
                }
                None
            })
        })
        .unwrap_or_default()
}

impl BoundModeKind {
    fn from_wire(kind: &str) -> Option<Self> {
        Some(match kind {
            "life" => Self::Lifecycle,
            "warp" => Self::Warp,
            "giant" => Self::Giant,
            "lte" => Self::Lte,
            "magnet" => Self::Magnet,
            "random" => Self::Random,
            "ability" => Self::Ability,
            _ => return None,
        })
    }

    fn accepts(self, mode: &Mode) -> bool {
        matches!(
            (self, mode),
            (Self::Lifecycle, Mode::Lifecycle(_))
                | (Self::Warp, Mode::Warp(_))
                | (Self::Giant, Mode::Giant(_))
                | (Self::Lte, Mode::Lte(_))
                | (Self::Magnet, Mode::Magnet(_))
                | (Self::Random, Mode::Random(_))
                | (Self::Ability, Mode::Ability(_))
        )
    }
}

#[derive(Component)]
struct BoundConsumer {
    owner: Entity,
}
fn bind_consumer(
    world: &mut World,
    handle: u32,
    session: u32,
    race: u32,
    owner: Entity,
    kind: BoundModeKind,
) {
    let entity = world.spawn(BoundConsumer { owner }).id();
    crate::ecs_ownership::mark_race(world, entity, session, race);
    world.resource_mut::<ModeOwners>().states.insert(
        handle,
        Mode::Bound {
            session,
            race,
            kind,
            consumer: entity,
        },
    );
}
pub(crate) fn release_race(world: &mut World, session: u32, race: u32) {
    let handles: Vec<_> = world
        .get_resource::<ModeOwners>()
        .into_iter()
        .flat_map(|owners| owners.states.iter())
        .filter_map(|(&handle, mode)| match mode {
            Mode::Bound {
                session: s,
                race: r,
                ..
            } if (*s, *r) == (session, race) => Some(handle),
            Mode::Slipstream(stream) if stream.belongs_to_race(session, race) => Some(handle),
            _ => None,
        })
        .collect();
    for handle in handles {
        drop_owner(world, handle);
    }
}
fn consumer_is_live(world: &World, consumer: Entity, session: u32, race: u32) -> bool {
    world
        .get::<BoundConsumer>(consumer)
        .is_some_and(|v| crate::race_lifecycle::race_entity(world, session, race) == Some(v.owner))
}
// One authoritative mode table serves cold ABI admission and scheduled
// ModeParams. Native frames collect only checked mutable references; linked
// commands never remove payloads from this Resource. Bound session aliases
// resolve their existing ECS consumer entity and resident Driving owner.
// Optimization note (mode-registry-layout): separate typed tables could reduce enum
// dispatch (NOT_MEASURED). Preserve handles, linked-mode rejection, RNG and
// continuation/partial-failure order before changing this authority layout.
enum Mode {
    CollisionQuery,
    PracticeHistory(practice_history::History),
    Lifecycle(Lifecycle),
    Lesson(Lesson),
    Warp(Warp),
    Ability(Ability),
    Random(RandomAbility),
    Magnet(Magnet),
    MagnetVisual(magnet_presentation::Owner),
    Maze(Maze),
    Ai(crate::race_ai::Fleet),
    Scenario(crate::scenario_ai::ScenarioFleet),
    StoryItem(crate::story_item_authority::Owner),
    LicenseTargets(crate::license_targets::Owner),
    LicenseArrow(crate::race::license_arrow::Owner),
    Collision(crate::race_multiplayer::pairs::Framerate),
    Drift(openkart_simulation::app_runtime::DriftInfinite),
    Coins(crate::license_coins::Fleet),
    Rule(crate::lifecycle_rules::Owner),
    Slipstream(crate::race_slipstream::Slipstream),
    Giant(crate::race_mode_physics::Giant),
    Lte(crate::race_mode_physics::Lte),
    Bound {
        session: u32,
        race: u32,
        kind: BoundModeKind,
        consumer: Entity,
    },
}
/// Install the one mode authority before schedules validate their SystemParams.
/// Empty menu/map views need no mode entities, but share the same registry.
#[cfg(test)]
pub(crate) fn initialize_context_resources(world: &mut World) {
    world.init_resource::<ModeOwners>();
}
#[cfg(test)]
pub fn create(world: &mut World, kind: &str, source: &str) -> Result<u32, RuntimeError> {
    create_packed(world, kind, source, &[])
}
pub fn create_packed(
    world: &mut World,
    kind: &str,
    source: &str,
    routes: &[f64],
) -> Result<u32, RuntimeError> {
    world.init_resource::<ModeOwners>();
    if source.len() > 2_000_000 {
        return Err(err("Mode input budget"));
    }
    let mut v: Value = serde_json::from_str(source).map_err(err)?;
    decode_numbers(&mut v);
    let packed_paths = if routes.is_empty() {
        None
    } else {
        if !["scenario-fleet", "ai-fleet"].contains(&kind) {
            return Err(err("Unexpected native mode route words"));
        }
        Some(crate::race_ai::decode_paths(&mut v, routes).map_err(err)?)
    };
    let state = match kind {
        "practice-history" => Mode::PracticeHistory(Default::default()),
        "multiplayer-lifecycle" => Mode::Lifecycle(Lifecycle {
            last_announced_lap: 1,
            ..Default::default()
        }),
        "driving-lesson" => Mode::Lesson(Lesson::new(match v.get("profile") {
            None => LessonProfile::Classic,
            Some(Value::String(profile)) if profile == "p3563" => LessonProfile::P3563,
            _ => return Err(err("Unknown driving lesson profile")),
        })),
        "warp" => Mode::Warp(Warp {
            fairy_fov_factor_value: 1.,
            ..Default::default()
        }),
        "ability-action" => Mode::Ability(Ability {
            id: v["id"].as_str().unwrap_or_default().into(),
            ..Default::default()
        }),
        "random-ability" => Mode::Random(RandomAbility {
            local_ability: v["localAbility"].as_str().unwrap_or_default().into(),
            local_id: v["localId"].as_str().unwrap_or_default().into(),
            identity: serde::Deserialize::deserialize(&v["identity"]).map_err(err)?,
            ..Default::default()
        }),
        "collision-query" => Mode::CollisionQuery,
        "magnet" => Mode::Magnet(Magnet::default()),
        "magnet-presentation" => Mode::MagnetVisual(magnet_presentation::Owner::new(&v)?),
        "giant" => Mode::Giant(crate::race_mode_physics::Giant::new(boolean_or_nonzero(
            &v["local"],
        ))),
        "lte" => Mode::Lte(crate::race_mode_physics::Lte::default()),
        "maze-spectator" => Mode::Maze(Maze::default()),
        "slipstream" => Mode::Slipstream(crate::race_slipstream::Slipstream::new(&v)?),
        "challenger-lifecycle"
        | "time-attack-lifecycle"
        | "story-lifecycle"
        | "license-lifecycle"
        | "story-checkpoint"
        | "story-knockout" => Mode::Rule(crate::lifecycle_rules::Owner::new(kind, &v)?),
        "story-item-authority" => {
            let setup = crate::story_item_authority::StorySetup::from_wire(&v).map_err(err)?;
            Mode::StoryItem(crate::story_item_authority::Owner::new(setup))
        }
        "license-targets" => Mode::LicenseTargets(crate::license_targets::Owner::new(&v)?),
        "license-arrow" => Mode::LicenseArrow(crate::race::license_arrow::Owner::new(&v)?),
        "drift-infinite" => Mode::Drift(openkart_simulation::app_runtime::DriftInfinite::new(
            number_or_zero(&v["gauge"]),
        )),
        "license-coins" => Mode::Coins(crate::license_coins::Fleet::new(
            serde_json::from_value(v).map_err(err)?,
        )?),
        "collision-framerate" => {
            Mode::Collision(crate::race_multiplayer::pairs::Framerate::new(&v).map_err(err)?)
        }
        "scenario-fleet" => {
            let mut config: crate::scenario_ai::Configuration =
                serde_json::from_value(v).map_err(err)?;
            if let Some(paths) = packed_paths {
                config.paths = paths;
            }
            Mode::Scenario(crate::scenario_ai::ScenarioFleet::new(config).map_err(err)?)
        }
        "ai-fleet" => {
            let mut config: crate::race_ai::Configuration =
                serde_json::from_value(v).map_err(err)?;
            if let Some(paths) = packed_paths {
                config = config.with_route_paths(paths);
            }
            Mode::Ai(crate::race_ai::Fleet::new_in_world(world, config).map_err(err)?)
        }
        _ => return Err(err("Unknown gameplay owner")),
    };
    let mut owners = world.resource_mut::<ModeOwners>();
    if owners.states.len() >= 256 {
        return Err(err("Gameplay owner budget"));
    }
    owners.next = owners
        .next
        .checked_add(1)
        .ok_or_else(|| err("Gameplay owner generation exhausted"))?;
    let id = owners.next;
    owners.states.insert(id, state);
    Ok(id)
}
pub fn drop_owner(world: &mut World, id: u32) {
    let mode = world
        .get_resource_mut::<ModeOwners>()
        .and_then(|mut owners| owners.states.remove(&id));
    match mode {
        Some(Mode::Bound { consumer, .. }) => {
            world.despawn(consumer);
        }
        Some(Mode::Slipstream(mut stream)) => {
            // A race already torn down has no scale register left to clear.
            let _ = stream.command(world, &json!({"op":"reset"}));
        }
        _ => {}
    }
    openkart_simulation::app_runtime::flush_entity_retirements(world);
}
pub fn command(world: &mut World, id: u32, source: &str) -> Result<String, RuntimeError> {
    if source.len() > 2_000_000 {
        return Err(err("Mode command budget"));
    }
    let mut cmd: Value = serde_json::from_str(source).map_err(err)?;
    decode_numbers(&mut cmd);
    let (state, result) = invoke(world, id, &cmd)?;
    let frame = match world.resource::<ModeOwners>().states.get(&id) {
        Some(Mode::Bound { session, race, .. }) => Some(
            json!({"session":session,"race":race,"revision":crate::engine_frame::revision(world,*session,*race)?}),
        ),
        _ => None,
    };
    serde_json::to_string(&json!({"state":state,"result":result,"frame":frame})).map_err(err)
}
pub(crate) fn invoke(
    world: &mut World,
    id: u32,
    cmd: &Value,
) -> Result<(Value, Value), RuntimeError> {
    world.init_resource::<ModeOwners>();
    let binding = match world.resource::<ModeOwners>().states.get(&id) {
        Some(Mode::Bound {
            session,
            race,
            kind,
            consumer,
        }) => Some((*session, *race, *kind, *consumer)),
        _ => None,
    };
    if let Some((session, race, kind, consumer)) = binding {
        if !consumer_is_live(world, consumer, session, race) {
            return Err(err("Stale native mode binding"));
        }
        return crate::race_lifecycle::closed::mode_command(world, session, race, kind, cmd);
    }
    let mut mode = world
        .resource_mut::<ModeOwners>()
        .states
        .remove(&id)
        .ok_or_else(|| err("Stale gameplay owner"))?;
    let result: Result<Value, RuntimeError> = match &mut mode {
        Mode::CollisionQuery => crate::collision_queries::command(cmd),
        Mode::PracticeHistory(x) => x.command(cmd),
        Mode::Lifecycle(x) => LifecycleCommand::from_wire(cmd)
            .and_then(|command| x.apply(command).map_err(str::to_owned))
            .map_err(err)
            .and_then(|reply| serde_json::to_value(reply).map_err(err)),
        Mode::Lesson(x) => LessonCommand::from_wire(cmd)
            .map(|command| x.apply(command))
            .map_err(err)
            .and_then(|reply| serde_json::to_value(reply).map_err(err)),
        Mode::Warp(x) => WarpCommand::from_wire(cmd, x.phase == 0)
            .map(|command| x.apply(command))
            .map_err(err)
            .and_then(|reply| serde_json::to_value(reply).map_err(err)),
        Mode::Ability(x) => AbilityCommand::from_wire(cmd)
            .and_then(|command| x.apply(command))
            .map_err(err)
            .and_then(|reply| serde_json::to_value(reply).map_err(err)),
        Mode::Random(x) => RandomAbilityCommand::from_wire(cmd)
            .and_then(|command| x.apply(command))
            .map_err(err)
            .and_then(|reply| serde_json::to_value(reply).map_err(err)),
        Mode::Magnet(x) => MagnetCommand::from_wire(cmd)
            .and_then(|command| x.apply(command))
            .map_err(err)
            .and_then(|reply| serde_json::to_value(reply).map_err(err)),
        Mode::MagnetVisual(x) => x.command(&cmd),
        Mode::Maze(x) => x.command(&cmd),
        Mode::Giant(x) => x.command(&cmd),
        Mode::Lte(x) => x.command(&cmd),
        Mode::Rule(x) => x.command(world, &cmd),
        Mode::StoryItem(x) => {
            let request = x.decode_command(cmd);
            x.apply(&mut LegacyModeContext(world), request)
                .map_err(err)
                .and_then(|reply| serde_json::to_value(reply).map_err(err))
        }
        Mode::LicenseTargets(x) => x.command(world, &cmd),
        Mode::LicenseArrow(x) => x.command(&mut LegacyModeContext(world), cmd),
        Mode::Collision(x) => x.command(cmd).map_err(err),
        Mode::Drift(x) => x.command(cmd).map_err(err),
        Mode::Coins(x) => x.command(cmd),
        Mode::Slipstream(x) => x.command(world, &cmd),
        Mode::Scenario(x) => x
            .apply_in_world(world, crate::scenario_ai::ScenarioRequest::from_wire(cmd))
            .map_err(err)
            .and_then(|response| serde_json::to_value(response).map_err(err)),
        Mode::Bound { .. } => unreachable!("Bound modes dispatch through the race owner"),
        Mode::Ai(x) => AiModeCommand::from_wire(cmd).and_then(|command| match command {
            AiModeCommand::Schedule(time) => {
                x.schedule_start(time).map(|_| Value::Null).map_err(err)
            }
            AiModeCommand::Hook {
                phase,
                time,
                local_active,
                half_extents,
            } => with_ai_kernel(world, |ai, kernel| {
                ai.hook_with_kernel(x, kernel, phase, time, local_active, half_extents)?;
                Ok(Value::Null)
            }),
            AiModeCommand::Observe => {
                with_ai_kernel(world, |ai, kernel| ai.observe_with_kernel(x, kernel))
                    .and_then(|rows| serde_json::to_value(rows).map_err(err))
            }
            AiModeCommand::Finishes => Ok(json!(x.finish_events())),
        }),
    };
    let state = match &mode {
        Mode::PracticeHistory(_) => Ok(Value::Null),
        Mode::CollisionQuery => Ok(Value::Null),
        Mode::Lifecycle(x) => serde_json::to_value(x),
        Mode::Lesson(x) => serde_json::to_value(x),
        Mode::Warp(x) => serde_json::to_value(x),
        Mode::Ability(x) => serde_json::to_value(x),
        Mode::Random(x) => serde_json::to_value(x),
        Mode::Magnet(x) => serde_json::to_value(x),
        Mode::MagnetVisual(_) => Ok(Value::Null),
        Mode::Maze(x) => serde_json::to_value(x),
        Mode::Giant(x) => serde_json::to_value(x),
        Mode::Lte(x) => serde_json::to_value(x),
        Mode::Rule(x) => Ok(x.snapshot()),
        Mode::StoryItem(x) => Ok(x.snapshot()),
        Mode::LicenseTargets(x) => Ok(x.snapshot()),
        Mode::LicenseArrow(_) => Ok(Value::Null),
        Mode::Collision(x) => serde_json::to_value(x),
        Mode::Drift(x) => Ok(x.snapshot()),
        Mode::Coins(x) => Ok(x.snapshot()),
        Mode::Slipstream(x) => Ok(x.snapshot()),
        Mode::Bound { .. } => unreachable!("Bound modes observe the race owner"),
        Mode::Ai(_) => Ok(Value::Null),
        Mode::Scenario(_) => Ok(Value::Null),
    };
    world.resource_mut::<ModeOwners>().states.insert(id, mode);
    Ok((state.map_err(err)?, result?))
}

pub(crate) fn lifecycle_rule(
    world: &World,
    id: u32,
) -> Result<&crate::lifecycle_rules::Owner, RuntimeError> {
    let owners = world
        .get_resource::<ModeOwners>()
        .ok_or_else(|| err("Missing native rules"))?;
    match owners.states.get(&id) {
        Some(Mode::Rule(owner)) => Ok(owner),
        _ => Err(err("Foreign native rule binding")),
    }
}
pub(crate) fn bind_session_warp(
    world: &mut World,
    id: u32,
    session: u32,
    race: u32,
) -> Result<Warp, RuntimeError> {
    let race_owner = crate::race_lifecycle::race_entity(world, session, race)
        .ok_or_else(|| err("Stale native warp race"))?;
    let mut owners = world
        .get_resource_mut::<ModeOwners>()
        .ok_or_else(|| err("Native warp registry missing"))?;
    let owner = owners
        .states
        .remove(&id)
        .ok_or_else(|| err("Stale native warp owner"))?;
    match owner {
        Mode::Warp(warp) => {
            drop(owners);
            bind_consumer(world, id, session, race, race_owner, BoundModeKind::Warp);
            Ok(warp)
        }
        other => {
            owners.states.insert(id, other);
            Err(err("Foreign native warp owner"))
        }
    }
}
fn with_ai_kernel<T>(
    world: &mut World,
    run: impl FnOnce(
        &mut crate::race_ai::AiParams<'_, '_>,
        &mut openkart_simulation::app_runtime::KernelParams<'_, '_>,
    ) -> Result<T, &'static str>,
) -> Result<T, RuntimeError> {
    let mut state = bevy::ecs::system::SystemState::<(
        crate::race_ai::AiParams,
        openkart_simulation::app_runtime::KernelParams,
    )>::new(world);
    let (mut ai, mut kernel) = state.get_mut(world);
    run(&mut ai, &mut kernel).map_err(err)
}

pub(crate) fn take_scenario(
    world: &mut World,
    id: u32,
) -> Result<crate::scenario_ai::ScenarioFleet, RuntimeError> {
    let mode = world
        .resource_mut::<ModeOwners>()
        .states
        .remove(&id)
        .ok_or_else(|| err("Stale native scenario fleet"))?;
    match mode {
        Mode::Scenario(fleet) => Ok(fleet),
        other => {
            world.resource_mut::<ModeOwners>().states.insert(id, other);
            Err(err("Foreign native scenario fleet"))
        }
    }
}
pub(crate) fn put_scenario(world: &mut World, id: u32, fleet: crate::scenario_ai::ScenarioFleet) {
    world
        .resource_mut::<ModeOwners>()
        .states
        .insert(id, Mode::Scenario(fleet));
}
pub(crate) fn scenario_info(
    world: &mut World,
    id: u32,
) -> Result<crate::scenario_ai::ScenarioInfo, RuntimeError> {
    let fleet = take_scenario(world, id)?;
    let result = fleet.info_in_world(world).map_err(err);
    put_scenario(world, id, fleet);
    result
}
pub(crate) fn scenario_observation(
    world: &mut World,
    id: u32,
) -> Result<Vec<crate::scenario_ai::ScenarioObservation>, RuntimeError> {
    let fleet = take_scenario(world, id)?;
    let result = fleet.observe_in_world(world).map_err(err);
    put_scenario(world, id, fleet);
    result
}
pub(crate) fn scenario_pose(
    world: &World,
    id: u32,
    actor: u32,
) -> Option<([f64; 3], [[f64; 3]; 3])> {
    match world.get_resource::<ModeOwners>()?.states.get(&id)? {
        Mode::Scenario(fleet) => fleet
            .pose(world, actor)
            .map(|(p, basis, _)| (p.values(), basis)),
        _ => None,
    }
}
pub(crate) use openkart_rules::item_authority::ItemPoseRow as ItemPose;

pub(crate) fn local_item_poses(
    world: &World,
    targets: Option<u32>,
    scenario: Option<u32>,
) -> Vec<ItemPose> {
    let Some(owners) = world.get_resource::<ModeOwners>() else {
        return vec![];
    };
    let (mut poses, offset) = match targets.and_then(|id| owners.states.get(&id)) {
        Some(Mode::LicenseTargets(owner)) => (owner.item_poses().collect(), owner.len()),
        _ => (Vec::new(), 0),
    };
    if let Some(Mode::Scenario(fleet)) = scenario.and_then(|id| owners.states.get(&id)) {
        poses.extend((1..=7).filter_map(|actor| {
            fleet.pose(world, actor).map(|(p, basis, _)| {
                (
                    format!("ai-{}", offset + actor as usize - 1),
                    p.values(),
                    basis,
                )
            })
        }));
    }
    poses
}
pub(crate) fn bind_driving_aliases(
    world: &mut World,
    session: u32,
    race: u32,
    handles: &Value,
) -> Result<(), RuntimeError> {
    let Some(handles) = handles.as_object() else {
        return Ok(());
    };
    if !handles.values().any(|value| value.as_u64().is_some()) {
        return Ok(());
    }
    let race_owner = crate::race_lifecycle::race_entity(world, session, race)
        .ok_or_else(|| err("Stale native mode race"))?;
    let owners = world
        .get_resource::<ModeOwners>()
        .ok_or_else(|| err("Stale native mode aliases"))?;
    let mut seen = std::collections::BTreeSet::new();
    let mut aliases = Vec::new();
    for (kind, value) in handles {
        let Some(id) = value.as_u64() else {
            continue;
        };
        let id = u32::try_from(id).map_err(err)?;
        if !seen.insert(id) {
            return Err(err("Duplicate native mode alias"));
        }
        let state = owners
            .states
            .get(&id)
            .ok_or_else(|| err("Stale native mode alias"))?;
        let kind = BoundModeKind::from_wire(kind)
            .filter(|kind| kind.accepts(state))
            .ok_or_else(|| err("Foreign native mode alias"))?;
        aliases.push((id, kind));
    }
    for (handle, kind) in aliases {
        bind_consumer(world, handle, session, race, race_owner, kind);
    }
    Ok(())
}
pub fn giant_scale(world: &World, id: u32) -> Option<[f64; 3]> {
    let owners = world.get_resource::<ModeOwners>()?;
    match owners.states.get(&id)? {
        Mode::Giant(g) => Some(g.scale()),
        Mode::Bound {
            session,
            race,
            kind: BoundModeKind::Giant,
            consumer,
        } if consumer_is_live(world, *consumer, *session, *race) => {
            crate::race_lifecycle::closed::giant_scale(world, *session, *race)
        }
        _ => None,
    }
}
/// Generic rules/aliases are explicit owners; fleets live in Lifecycle/Driving.
pub fn stats(world: &World) -> Vec<f64> {
    let Some(owners) = world.get_resource::<ModeOwners>() else {
        return vec![0.; 4];
    };
    let mut stats = vec![owners.states.len() as f64, 0., 0., 0.];
    for mode in owners.states.values() {
        match mode {
            Mode::Bound { .. } => stats[1] += 1.,
            Mode::Ai(_) => stats[2] += 1.,
            _ => stats[3] += 1.,
        }
    }
    stats
}
/// Separate from the stable four generic counts: finite retained state details.
pub fn detail_stats(world: &World) -> Vec<f64> {
    let mut scenario = [0.; 6];
    let mut story = [0.; 6];
    let mut magnet_visual = [0.; 4];
    if let Some(owners) = world.get_resource::<ModeOwners>() {
        for mode in owners.states.values() {
            match mode {
                Mode::Scenario(owner) => {
                    for (i, n) in owner.stats(world).into_iter().enumerate() {
                        scenario[i] += n;
                    }
                }
                Mode::StoryItem(owner) => {
                    for (i, n) in owner.stats().into_iter().enumerate() {
                        story[i] += n;
                    }
                }
                Mode::MagnetVisual(owner) => {
                    for (i, n) in owner.stats().into_iter().enumerate() {
                        magnet_visual[i] += n;
                    }
                }
                _ => {}
            }
        }
    }
    scenario
        .into_iter()
        .chain(story)
        .chain(magnet_visual)
        .collect()
}

pub fn magnet_visual_placements(world: &World, id: u32) -> Option<Vec<(String, [f64; 16], bool)>> {
    match world.get_resource::<ModeOwners>()?.states.get(&id)? {
        Mode::MagnetVisual(owner) => Some(owner.placements()),
        _ => None,
    }
}
pub(crate) fn magnet_visual_overlay(
    world: &World,
    id: u32,
) -> Option<([f64; 16], Option<CrosshairSprite>)> {
    match world.get_resource::<ModeOwners>()?.states.get(&id)? {
        Mode::MagnetVisual(owner) => owner.overlay(),
        _ => None,
    }
}

pub(crate) fn coin_scene_placements(
    world: &World,
    id: u32,
) -> Option<Vec<openkart_simulation::race_driver::ScenePlacement>> {
    match world.get_resource::<ModeOwners>()?.states.get(&id)? {
        Mode::Coins(fleet) => Some(fleet.scene_placements()),
        _ => None,
    }
}

#[cfg(test)]
mod entity_tests;

#[cfg(test)]
mod packed_route_admission_tests {
    use super::*;
    #[test]
    fn local_items_keep_target_ordinals_when_a_target_is_destroyed() {
        let mut world = World::new();
        let transform = json!({"position":[7.,8.,9.],"basis":[[0.,1.,0.],[-1.,0.,0.],[0.,0.,1.]]});
        let targets = create(&mut world, "license-targets", &json!({
            "sources":[{"name":"target1","transform":transform},{"name":"iron","transform":transform}],
        }).to_string()).unwrap();
        let fleet = crate::scenario_ai::test_fixtures::license_trap_fixture(&mut world, "trap1");
        world
            .resource_mut::<ModeOwners>()
            .states
            .insert(targets + 1, Mode::Scenario(fleet));
        let poses = |world: &World| local_item_poses(world, Some(targets), Some(targets + 1));
        let before = poses(&world);
        assert_eq!(
            before[0],
            (
                "ai-0".to_owned(),
                [7., 8., 9.],
                [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]]
            )
        );
        assert_eq!(
            before
                .iter()
                .map(|(id, ..)| id.as_str())
                .collect::<Vec<_>>(),
            ["ai-0", "ai-1", "ai-2", "ai-3", "ai-4"]
        );
        invoke(&mut world, targets, &json!({"op":"strike","index":0})).unwrap();
        invoke(&mut world, targets, &json!({"op":"strike","index":1})).unwrap();
        assert_eq!(poses(&world), before[1..]);
        let (_, flags) = invoke(&mut world, targets, &json!({"op":"flags"})).unwrap();
        assert_eq!(
            flags["targets"][1],
            json!({"damage":false,"hit":false,"struck":true})
        );
        invoke(&mut world, targets, &json!({"op":"reset"})).unwrap();
        assert_eq!(poses(&world), before);
        let (_, flags) = invoke(&mut world, targets, &json!({"op":"flags"})).unwrap();
        assert_eq!(flags["targets"][1]["struck"], false);
    }

    #[test]
    fn scenario_uses_packed_authored_paths_in_the_same_mode_owner() {
        let mut world = World::new();
        let source = json!({"drivers":[{"speed":36.,"accel":15.,"startTick":0,"team":2,"mass":100.,"halfWidth":1.,"halfLength":2.,"ex":true}],
            "totalLaps":3,"start":{"position":{"x":0.,"y":0.,"z":0.},"forward":{"x":0.,"y":1.,"z":0.},"up":{"x":0.,"y":0.,"z":1.}},
            "paths":[{"pointCount":19,"lapMarkers":[0,18]}]}).to_string();
        let id = create_packed(&mut world, "scenario-fleet", &source, &vec![0.; 114]).unwrap();
        assert!(matches!(
            world.resource::<ModeOwners>().states.get(&id),
            Some(Mode::Scenario(_))
        ));
        drop_owner(&mut world, id);
        assert!(world.resource::<ModeOwners>().states.is_empty());
    }
    #[test]
    fn fairy_warp_latches_follow_reset_and_fov_without_altering_serialized_observation() {
        let mut warp = Warp {
            fairy_fov_factor_value: 1.,
            ..Default::default()
        };
        let frame = json!({"position":{"x":1.,"y":2.,"z":3.},"forward":{"x":0.,"y":1.,"z":0.},"up":{"x":0.,"y":0.,"z":1.}});
        let config = json!({"inType":"fairy","outType":"fairy","outTime":1000,"outFovAdjust":true,"outFovBase":800});
        let command = WarpCommand::from_wire(
            &json!({"op":"enter","tag":"warpnext:in:next","frame":frame,"time":5000,"config":config}),
            true,
        ).unwrap();
        warp.apply(command);
        assert_eq!(warp.phase, 6);
        assert!(!warp.follow_reset_pending);
        let actions = serde_json::to_value(warp.apply(WarpCommand::Tick(5400))).unwrap();
        assert!(warp.follow_reset_pending);
        assert_eq!(warp.fairy_fov_factor_value, 0.5);
        assert_eq!(actions[0]["kind"], "reset-drive-camera");
        let observed = serde_json::to_value(&warp).unwrap();
        assert!(observed.get("followResetPending").is_none());
        warp.apply(WarpCommand::Tick(6001));
        assert_eq!(warp.phase, 0);
        assert!(!warp.follow_reset_pending);
        assert_eq!(warp.fairy_fov_factor_value, 1.);
    }
}

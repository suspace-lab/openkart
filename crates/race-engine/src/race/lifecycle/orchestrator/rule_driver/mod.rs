//! Existing Story/License rule owners govern the same local Driver and input.
//! Mode commands run between core borrows: no nested World, host callback, or
//! duplicated lifecycle. The fifteen-number lifecycle remains an observation.
use super::*;
use crate::lifecycle_rules::{DriverRuleBindings, StoryAction, StorySnapshot};
use crate::story_item_authority::NativeItemEvent;
pub(crate) mod native;
#[cfg(test)]
mod sideband_tests;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Deserialize)]
struct Ghost {
    id: u32,
    handle: u32,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindingConfig {
    handle: u32,
    surfaces: Vec<String>,
    #[serde(default)]
    ghosts: Vec<Ghost>,
    pursuit_ghost: Option<u32>,
    #[serde(default)]
    defer_admission: bool,
}
#[derive(Deserialize)]
struct BindingRequest {
    #[serde(flatten)]
    binding: BindingConfig,
    config: Value,
}

use super::resident::PreparedFrame;
pub struct RuleBinding {
    config: BindingConfig,
    bindings: DriverRuleBindings,
    state: Option<StorySnapshot>,
    actions: Vec<StoryAction>,
    scenario: Option<Vec<crate::scenario_ai::ScenarioObservation>>,
    service_events: Vec<NativeItemEvent>,
    admitted: bool,
    pending_frame: Option<PreparedFrame>,
    item_authority: Option<crate::race_multiplayer::item_authority::ItemAuthority>,
}
impl RuleBinding {
    pub(super) fn note_reset(&mut self) {
        self.actions.push(StoryAction::ResetKart);
    }
    pub(super) fn discard_pending(&mut self) {
        self.actions.clear();
        self.pending_frame = None;
    }
}
pub(super) fn detached<T>(
    world: &mut World,
    session: u32,
    id: u32,
    run: impl FnOnce(&mut World, &mut Lifecycle) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    with_lifecycle(
        world,
        session,
        id,
        "Stale native rule race",
        "Foreign native rule race",
        run,
    )
}
pub(super) fn bound(world: &World, session: u32, id: u32) -> bool {
    read(world, session, id).is_some_and(|life| life.rule.is_some())
}
pub(super) fn scenario_handle(world: &World, session: u32) -> Option<u32> {
    iter(world)
        .filter(|(_, generation, _)| *generation == session)
        .find_map(|(_, _, life)| owner_scenario(life))
}
pub(super) fn owner_scenario(life: &Lifecycle) -> Option<u32> {
    let id = life.rule.as_ref()?.bindings.ai;
    (id != 0).then_some(id as u32)
}
pub(super) fn coins_handle(world: &World, session: u32) -> Option<u32> {
    iter(world)
        .filter(|(_, generation, _)| *generation == session)
        .find_map(|(_, _, life)| {
            let id = life.rule.as_ref()?.bindings.coins;
            (id != 0).then_some(id as u32)
        })
}

pub(super) fn resident_stats(life: &Lifecycle) -> [f64; 9] {
    let mut out = [0.; 9];
    if let Some(rule) = &life.rule {
        out[0] = 1.;
        out[1] = rule.pending_frame.is_some() as u8 as f64;
        if let Some(owner) = &rule.item_authority {
            out[2] = 1.;
            out[3..].copy_from_slice(&owner.stats());
        }
    }
    if let Some(stats) = life
        .multiplayer
        .as_ref()
        .and_then(|multi| multi.item_stats())
    {
        out[2] += 1.;
        for (i, n) in stats.into_iter().enumerate() {
            out[3 + i] += n;
        }
    }
    out
}
pub fn configure_rule(
    world: &mut World,
    session: u32,
    id: u32,
    source: &str,
) -> Result<(), RuntimeError> {
    if source.len() > 2_000_000 {
        return Err(error("Native race rule budget"));
    }
    let BindingRequest {
        binding: config,
        config: wire,
    } = serde_json::from_str(source).map_err(|_| error("Invalid native race rule binding"))?;
    let bindings = DriverRuleBindings::from_wire(&wire);
    if config.handle == 0
        || !wire.is_object()
        || config.ghosts.len() > 7
        || config.surfaces.is_empty()
        || config.surfaces.len() > 4096
    {
        return Err(error("Invalid native race rule capabilities"));
    }
    if config.ghosts.iter().enumerate().any(|(i, g)| {
        g.id == 0
            || g.handle == 0
            || config.ghosts[..i]
                .iter()
                .any(|other| other.id == g.id || other.handle == g.handle)
    }) {
        return Err(error("Duplicate native rule ghost"));
    }
    crate::race_modes::lifecycle_rule(world, config.handle)?;
    let mut registered = vec![];
    let checkpoint = bindings.checkpoint as u32;
    for surface in config.surfaces.iter().filter(|_| !config.defer_admission) {
        if surface.starts_with("event") {
            let (_, accepted) = crate::race_modes::invoke(
                world,
                config.handle,
                &json!({"op":"accepts-surface","surface":surface,"config":wire}),
            )?;
            let authority = bindings.item_authority as u32;
            let accepted = accepted == Value::Bool(true)
                || authority != 0
                    && crate::race_modes::invoke(
                        world,
                        authority,
                        &json!({"op":"license-accepts-surface","surface":surface}),
                    )?
                    .1 == Value::Bool(true);
            if !accepted {
                return Err(error("Unregistered native rule event"));
            }
            registered.push(surface.clone());
        }
        if surface.starts_with("checkPoint") {
            if checkpoint == 0 {
                return Err(error("Checkpoint course requires native checkpoint owner"));
            }
            let (_, accepted) = crate::race_modes::invoke(
                world,
                checkpoint,
                &json!({"op":"accepts","surface":surface}),
            )?;
            if accepted != Value::Bool(true) {
                return Err(error("Unregistered native checkpoint event"));
            }
        }
        let authority = bindings.item_authority as u32;
        if authority != 0
            && crate::race_modes::invoke(
                world,
                authority,
                &json!({"op":"license-accepts-surface","surface":surface}),
            )?
            .1 == Value::Bool(true)
            && !registered.contains(surface)
        {
            registered.push(surface.clone());
        }
        // Scenario boost tags require their own resident scenario dispatcher.
        if surface.starts_with("boostAI") && bindings.ai == 0 {
            return Err(error("Scenario surface requires native AI owner"));
        }
    }
    detached(world, session, id, |world, life| {
        if life.multiplayer.is_some() || life.driver.is_none() {
            return Err(error("Rule requires the configured local Driver"));
        }
        if !config.defer_admission {
            life.driver
                .as_mut()
                .unwrap()
                .configure_registered_surfaces(config.surfaces.clone(), &registered)
                .map_err(error)?;
        }
        let admitted = !config.defer_admission;
        let handle = config.handle;
        if let Some(rule) = life.rule.as_mut() {
            if rule.config.handle != config.handle {
                return Err(error("Native Rule handle cannot be replaced"));
            }
            rule.config = config;
            rule.bindings = bindings;
            rule.admitted = admitted;
        } else {
            life.rule = Some(RuleBinding {
                config,
                bindings,
                state: None,
                actions: vec![],
                scenario: None,
                service_events: vec![],
                admitted,
                pending_frame: None,
                item_authority: None,
            });
        }
        crate::race_modes::invoke(world, handle, &json!({"op":"info","config":wire}))?;
        let state = crate::race_modes::lifecycle_rule(world, handle)?.story_snapshot()?;
        state.copy_clock(&mut life.state).map_err(error)?;
        life.rule.as_mut().unwrap().state = Some(state);
        Ok(())
    })?;
    crate::race_frame::invalidate_sideband(world, session, id);
    Ok(())
}
pub fn rule_observation(world: &mut World, session: u32, id: u32) -> Option<Value> {
    let mut life = read_mut(world, session, id)?;
    observe_resident(&mut life)
}
/// Typed identity of the last emitted rule sideband. Steady frames compare this
/// without constructing serde_json::Value or walking cached Value trees.
pub(crate) struct RuleObservationCache {
    generation: u32,
    state: Option<StorySnapshot>,
    scenario: Option<Vec<crate::scenario_ai::ScenarioObservation>>,
}
pub(crate) enum RuleSidebandObservation {
    Absent,
    Unchanged,
    Emit {
        value: Value,
        cache: RuleObservationCache,
    },
}
fn resident_value(
    state: Option<&StorySnapshot>,
    actions: &[StoryAction],
    scenario: Option<&[crate::scenario_ai::ScenarioObservation]>,
    service_events: &[NativeItemEvent],
) -> Value {
    json!({
        "state": state.map(StorySnapshot::wire),
        "actions": actions,
        "ai": scenario,
        "serviceEvents": service_events,
    })
}
pub(super) fn observe_resident(life: &mut Lifecycle) -> Option<Value> {
    let rule = life.rule.as_mut()?;
    let service_events = std::mem::take(&mut rule.service_events);
    Some(resident_value(
        rule.state.as_ref(),
        &rule.actions,
        rule.scenario.as_deref(),
        &service_events,
    ))
}
/// Observe the resident rule without building JSON on unchanged frames. The
/// cache is invalidated by generation/reset/mutation owners like the old Value
/// payload, while one-shot actions and service events always force emission.
pub(crate) fn observe_resident_sideband(
    life: &mut Lifecycle,
    generation: u32,
    cached: Option<&RuleObservationCache>,
) -> RuleSidebandObservation {
    let Some(rule) = life.rule.as_mut() else {
        return RuleSidebandObservation::Absent;
    };
    let service_events = std::mem::take(&mut rule.service_events);
    let one_shot = !rule.actions.is_empty() || !service_events.is_empty();
    if !one_shot
        && cached.is_some_and(|cache| {
            cache.generation == generation
                && cache.state == rule.state
                && cache.scenario == rule.scenario
        })
    {
        return RuleSidebandObservation::Unchanged;
    }
    #[cfg(test)]
    crate::race_frame::test_probe::RULE_VALUE_BUILDS
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let value = resident_value(
        rule.state.as_ref(),
        &rule.actions,
        rule.scenario.as_deref(),
        &service_events,
    );
    RuleSidebandObservation::Emit {
        value,
        cache: RuleObservationCache {
            generation,
            state: rule.state.clone(),
            scenario: rule.scenario.clone(),
        },
    }
}

/// Native callback seam for item assets/service entropy. The pending frame is
/// held in this owner; the host cannot upload a replacement physical snapshot.
pub fn command_rule(
    world: &mut World,
    session: u32,
    id: u32,
    source: &str,
) -> Result<String, RuntimeError> {
    if source.len() > 2_000_000 {
        return Err(error("Native rule command budget"));
    }
    let mut command: Value =
        serde_json::from_str(source).map_err(|_| error("Invalid native rule command"))?;
    crate::race_modes::decode_numbers(&mut command);
    if matches!(
        command["op"].as_str(),
        Some("configure-warp" | "warp-actions" | "warp-reset")
    ) || !bound(world, session, id)
    {
        return warp_driver::command(world, session, id, &command);
    }
    let item_participants = if command["op"] == "item-authority" {
        let life = read(world, session, id);
        let owner = life.and_then(|life| life.rule.as_ref()?.item_authority.as_ref());
        let rows = if let Some(fleet) = owner.and_then(|owner| owner.fleet()) {
            crate::replay_runtime::fleet_item_poses(world, fleet)
        } else {
            crate::race_modes::local_item_poses(
                world,
                owner.and_then(|owner| owner.license_targets()),
                life.and_then(owner_scenario),
            )
        };
        ItemParticipants::from_native(rows)
    } else {
        ItemParticipants::default()
    };
    let (out, result) = native_phase::run(world, |params| {
        params.command_rule(session, id, &command, &item_participants)
    })?;
    let read_only = crate::race_frame::read_only_command(&command);
    let project = if read_only {
        crate::race_frame::observe_driver
    } else {
        crate::race_frame::project_driver
    };
    let projection = project(world, session, id, &out.driver, out.time, out.input[19])?;
    // A pure placement conversion cannot republish rule actions, drain service
    // events, replace a pending delivery or advance the authoritative revision.
    let observation = if read_only {
        None
    } else {
        rule_observation(world, session, id)
    };
    let response =
        crate::race_frame::observation_value(&out, projection, observation, Some(result));
    // Each callback observes only its own notifications; the final physics
    // response cannot replay prelude/lesson actions a second time.
    if !read_only {
        read_mut(world, session, id)
            .unwrap()
            .rule
            .as_mut()
            .unwrap()
            .actions
            .clear();
        crate::race_frame::invalidate_sideband(world, session, id);
    }
    let source = serde_json::to_string(&response)
        .map_err(|_| error("Native Rule command observation encoding"))?;
    if !read_only {
        crate::race_frame::seal_delivery(world, session, id)?;
    }
    Ok(source)
}

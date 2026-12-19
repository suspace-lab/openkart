//! Native mode execution borrows resident state. Recursive dispatch moves only
//! checked Rust references out of this phase map; every payload stays in its
//! original ECS Resource for the entire simulation and error path.
use super::*;
use crate::license_coins::CoinObservation;
use crate::license_targets::{TargetFlags, TargetObservation};
use crate::lifecycle_rules::CheckpointSurface;
use crate::race_ai::AiAccess;
use crate::scenario_ai::{ScenarioInfo, ScenarioItems, ScenarioObservation};
use crate::story_item_authority::{
    ItemContext, LicenseFlags, LicenseSurfaceInput, NativeItemEvent,
};
use bevy::ecs::system::SystemParam;
use core::Kernel as _;
use openkart_simulation::app_runtime as core;

pub(crate) trait ModeContext: ItemContext {
    fn advance_lesson(
        &mut self,
        id: u32,
        now: u32,
        observation: &LessonObservation,
    ) -> Result<(Lesson, Vec<LessonAction>), RuntimeError>;
    fn linked_rule(&mut self, id: u32) -> Result<&mut crate::lifecycle_rules::Owner, RuntimeError>;
    fn coin_observation(&self, id: u32) -> Result<CoinObservation, RuntimeError>;
    fn license_item_flags(&self, id: u32) -> Result<LicenseFlags, RuntimeError>;
    fn scenario_info(&mut self, id: u32) -> Result<ScenarioInfo, RuntimeError>;
    fn scene_matrix(&mut self, scene: u32, node: u32) -> Option<[f64; 16]>;
    fn project_route(&mut self) -> core::Result<()>;
    fn guidance_route(&mut self) -> core::Result<core::route::GuidanceRoute>;
    fn guidance_target(&self, id: u32) -> core::Result<Option<[f64; 3]>>;
    fn validate_driver(&mut self, session: u32, race: u32) -> Result<(), RuntimeError>;
}
pub(crate) struct LegacyModeContext<'a>(pub &'a mut World);

fn linked_rule(
    mode: Option<&mut Mode>,
) -> Result<&mut crate::lifecycle_rules::Owner, RuntimeError> {
    match mode {
        Some(Mode::Rule(owner)) => Ok(owner),
        Some(_) => Err(err("Foreign native linked rule")),
        None => Err(err("Stale gameplay owner")),
    }
}

fn coin_observation(mode: Option<&Mode>) -> Result<CoinObservation, RuntimeError> {
    match mode {
        Some(Mode::Coins(fleet)) => Ok(fleet.observation()),
        Some(_) => Err(err("Foreign native coin owner")),
        None => Err(err("Stale gameplay owner")),
    }
}

fn license_target_flags(
    mode: Option<&Mode>,
    index: usize,
) -> Result<Option<TargetFlags>, RuntimeError> {
    match mode {
        Some(Mode::LicenseTargets(owner)) => Ok(owner.flags_at(index)),
        Some(_) => Err(err("Foreign native license target owner")),
        None => Err(err("Stale gameplay owner")),
    }
}

fn license_target_observation<C: ModeContext>(
    mode: &mut Mode,
    context: &mut C,
    index: usize,
) -> Result<TargetObservation, RuntimeError> {
    match mode {
        Mode::LicenseTargets(owner) => owner.observe(context, index),
        _ => Err(err("Foreign native license target owner")),
    }
}

fn strike_license_target(mode: Option<&mut Mode>, index: usize) -> Result<(), RuntimeError> {
    match mode {
        Some(Mode::LicenseTargets(owner)) => owner.strike(index),
        Some(_) => Err(err("Foreign native license target owner")),
        None => Err(err("Stale gameplay owner")),
    }
}

fn license_item_flags<C: ModeContext>(
    mode: Option<&Mode>,
    context: &C,
) -> Result<LicenseFlags, RuntimeError> {
    match mode {
        Some(Mode::StoryItem(owner)) => owner.license_flags(context).map_err(err),
        Some(_) => Err(err("Foreign native story item owner")),
        None => Err(err("Stale gameplay owner")),
    }
}

impl ModeContext for LegacyModeContext<'_> {
    fn advance_lesson(
        &mut self,
        id: u32,
        now: u32,
        observation: &LessonObservation,
    ) -> Result<(Lesson, Vec<LessonAction>), RuntimeError> {
        match self.0.resource_mut::<ModeOwners>().states.get_mut(&id) {
            Some(Mode::Lesson(lesson)) => {
                let actions = lesson.advance(now, observation);
                Ok((lesson.clone(), actions))
            }
            Some(_) => Err(err("Foreign driving lesson owner")),
            None => Err(err("Stale gameplay owner")),
        }
    }
    fn linked_rule(&mut self, id: u32) -> Result<&mut crate::lifecycle_rules::Owner, RuntimeError> {
        let owners = self.0.resource_mut::<ModeOwners>().into_inner();
        linked_rule(owners.states.get_mut(&id))
    }
    fn coin_observation(&self, id: u32) -> Result<CoinObservation, RuntimeError> {
        coin_observation(self.0.resource::<ModeOwners>().states.get(&id))
    }
    fn license_item_flags(&self, id: u32) -> Result<LicenseFlags, RuntimeError> {
        let mode = self
            .0
            .get_resource::<ModeOwners>()
            .and_then(|owners| owners.states.get(&id));
        license_item_flags(mode, self)
    }
    fn scenario_info(&mut self, id: u32) -> Result<ScenarioInfo, RuntimeError> {
        super::scenario_info(self.0, id)
    }
    fn scene_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        core::scenes::matrix(self.0, s, n)
    }
    fn guidance_route(&mut self) -> core::Result<core::route::GuidanceRoute> {
        core::with_kernel(self.0, |kernel| kernel.route(|route| route.guidance(0)))
    }
    fn guidance_target(&self, id: u32) -> core::Result<Option<[f64; 3]>> {
        match self.0.resource::<ModeOwners>().states.get(&id) {
            Some(Mode::LicenseTargets(owner)) => Ok(owner.first_unstruck()),
            _ => Err("Foreign license guidance targets"),
        }
    }
    fn project_route(&mut self) -> core::Result<()> {
        core::batch_in_world(self.0, &[58], &[0., 0.]).map(|_| ())
    }
    fn validate_driver(&mut self, s: u32, r: u32) -> Result<(), RuntimeError> {
        crate::race_lifecycle::inspect_driver(self.0, s, r, |_| Ok(()))
    }
}

impl ItemContext for LegacyModeContext<'_> {
    fn rule_phase(&self, id: u32) -> Result<u32, String> {
        (|| super::lifecycle_rule(self.0, id).map(crate::lifecycle_rules::Owner::rule_phase))()
            .map_err(item_context_error)
    }
    fn license_target_flags(&self, id: u32, index: usize) -> Result<Option<TargetFlags>, String> {
        (|| {
            let mode = self
                .0
                .get_resource::<ModeOwners>()
                .and_then(|owners| owners.states.get(&id));
            license_target_flags(mode, index)
        })()
        .map_err(item_context_error)
    }
    fn strike_license_target(&mut self, id: u32, index: usize) -> Result<(), String> {
        (|| {
            let mode = self
                .0
                .get_resource_mut::<ModeOwners>()
                .and_then(|owners| owners.into_inner().states.get_mut(&id));
            strike_license_target(mode, index)
        })()
        .map_err(item_context_error)
    }
    fn license_target_observation(
        &mut self,
        id: u32,
        index: usize,
    ) -> Result<TargetObservation, String> {
        (|| {
            let mut mode = self
                .0
                .resource_mut::<ModeOwners>()
                .states
                .remove(&id)
                .ok_or_else(|| err("Stale gameplay owner"))?;
            let result = license_target_observation(&mut mode, self, index);
            self.0.resource_mut::<ModeOwners>().states.insert(id, mode);
            result
        })()
        .map_err(item_context_error)
    }
    fn scenario_observation(&mut self, id: u32) -> Result<Vec<ScenarioObservation>, String> {
        (|| super::scenario_observation(self.0, id))().map_err(item_context_error)
    }
    fn scenario_items<T>(
        &mut self,
        id: u32,
        run: impl FnOnce(&mut dyn ScenarioItems) -> Result<T, &'static str>,
    ) -> Result<T, String> {
        (|| {
            let mut fleet = super::take_scenario(self.0, id)?;
            let result = fleet.with_items_in_world(self.0, run).map_err(err);
            super::put_scenario(self.0, id, fleet);
            result
        })()
        .map_err(item_context_error)
    }
    fn buffer(
        &mut self,
        d: u32,
        k: u32,
        id: u32,
        o: usize,
        n: usize,
        v: Option<&[f64]>,
    ) -> core::Result<Vec<f64>> {
        core::buffer_in_world(self.0, d, k, id, o, n, v)
    }
    fn item_driver_state(&mut self, session: u32, race: u32) -> Result<(bool, [f64; 3]), String> {
        (|| {
            crate::race_lifecycle::inspect_driver(self.0, session, race, |driver| {
                Ok((driver.interaction, driver.collision_scale()))
            })
        })()
        .map_err(item_context_error)
    }
    fn item_route(&mut self, actor: u32) -> core::Result<[f64; 3]> {
        core::with_kernel(self.0, |kernel| {
            crate::race_multiplayer::item_authority::geometry::route(kernel, actor)
        })
    }
    fn item_stage_route(&mut self, start: [f64; 3], distance: f64) -> core::Result<[f64; 3]> {
        core::with_kernel(self.0, |kernel| {
            crate::race_multiplayer::item_authority::geometry::stage_route(kernel, start, distance)
        })
    }
    fn item_cloud_position(&mut self, actor: u32, distance: f64) -> core::Result<Option<[f64; 3]>> {
        core::with_kernel(self.0, |kernel| {
            crate::race_multiplayer::item_authority::geometry::cloud_position(
                kernel, actor, distance,
            )
        })
    }
    fn item_map_position(&mut self, scene: u32, node: u32) -> Option<[f64; 3]> {
        core::scenes::client_matrix(self.0, scene, node).map(|v| [v[12], v[13], v[14]])
    }
}
#[derive(SystemParam)]
pub(crate) struct ModeReadParams<'w> {
    owners: Res<'w, ModeOwners>,
}
impl ModeReadParams<'_> {
    pub(crate) fn magnet_visual_placements(
        &self,
        id: u32,
    ) -> Option<Vec<(String, [f64; 16], bool)>> {
        match self.owners.states.get(&id)? {
            Mode::MagnetVisual(owner) => Some(owner.placements()),
            _ => None,
        }
    }
}
#[derive(SystemParam)]
pub(crate) struct ModeParams<'w, 's> {
    owners: ResMut<'w, ModeOwners>,
    ai: crate::race_ai::AiParams<'w, 's>,
    scenario: crate::scenario_ai::ScenarioParams<'w, 's>,
    identities: Query<'w, 's, &'static crate::race_lifecycle::RaceIdentity>,
}
pub(crate) struct ModeFrame<'a, 'w, 's> {
    states: ModeReferences<'a>,
    ai: &'a mut crate::race_ai::AiParams<'w, 's>,
    scenario: &'a mut crate::scenario_ai::ScenarioParams<'w, 's>,
    identities: &'a Query<'w, 's, &'static crate::race_lifecycle::RaceIdentity>,
}
/// Authoritative values stay in ModeOwners. One sorted contiguous allocation
/// replaces per-node tree allocation; empty slots still reject recursive reentry.
struct ModeReferences<'a>(Vec<(u32, Option<&'a mut Mode>)>);
impl<'a> ModeReferences<'a> {
    fn slot(&self, id: &u32) -> Option<usize> {
        self.0.binary_search_by_key(id, |row| row.0).ok()
    }
    fn get(&self, id: &u32) -> Option<&&'a mut Mode> {
        self.0.get(self.slot(id)?)?.1.as_ref()
    }
    fn get_mut(&mut self, id: &u32) -> Option<&mut &'a mut Mode> {
        let at = self.slot(id)?;
        self.0[at].1.as_mut()
    }
    fn remove(&mut self, id: &u32) -> Option<&'a mut Mode> {
        let at = self.slot(id)?;
        self.0[at].1.take()
    }
    fn insert(&mut self, id: u32, value: &'a mut Mode) {
        let at = self
            .slot(&id)
            .expect("Restoring an admitted mode reference");
        assert!(
            self.0[at].1.replace(value).is_none(),
            "Mode reference already resident"
        );
    }
}
impl<'w, 's> ModeParams<'w, 's> {
    pub(crate) fn draft_flags(
        &self,
        session: u32,
        subject: Option<&str>,
        local: bool,
    ) -> Result<(bool, bool), RuntimeError> {
        let mut result = None;
        for mode in self.owners.states.values() {
            if let Mode::Slipstream(stream) = mode {
                if let Some(flags) = stream.presentation_flags(session, subject, local) {
                    if result.replace(flags).is_some() {
                        return Err(err("Ambiguous draft presentation owner"));
                    }
                }
            }
        }
        Ok(result.unwrap_or((false, false)))
    }

    pub(crate) fn giant_scale_with_driver(
        &self,
        id: u32,
        drivers: &crate::race_lifecycle::DriverParams,
    ) -> Option<[f64; 3]> {
        match self.owners.states.get(&id)? {
            Mode::Giant(giant) => Some(giant.scale()),
            Mode::Bound {
                session,
                race,
                kind: super::BoundModeKind::Giant,
                ..
            } => drivers.giant_scale(*session, *race),
            _ => None,
        }
    }

    pub(crate) fn ai_actor_input(
        &self,
        fleet: &mut crate::race_ai::Fleet,
        actor: u32,
        time: u32,
        affect: Option<[f64; 16]>,
    ) -> Option<[f64; 64]> {
        self.ai.actor_input(fleet, actor, time, affect)
    }
    pub(crate) fn scenario_actor_input(
        &mut self,
        id: u32,
        actor: u32,
        time: u32,
        affect: Option<[f64; 16]>,
    ) -> Option<[f64; 64]> {
        match self.owners.states.get(&id)? {
            Mode::Scenario(fleet) => self.scenario.actor_input(fleet, actor, time, affect),
            _ => None,
        }
    }

    pub(crate) fn scenario_pose(&self, id: u32, actor: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
        match self.owners.states.get(&id)? {
            Mode::Scenario(fleet) => self.scenario.pose(fleet, actor),
            _ => None,
        }
    }
    pub(crate) fn ai_pose(
        &self,
        fleet: &crate::race_ai::Fleet,
        actor: u32,
    ) -> Option<([f64; 3], [[f64; 3]; 3])> {
        self.ai.pose(fleet, actor)
    }
    // Optimization note (mode-phase-reference-arena): one contiguous reference array
    // still covers all admitted modes. Persistent/scoped storage is NOT_MEASURED;
    // preserve linked dispatch, reentry rejection and resident payloads.
    pub(crate) fn frame<'a>(&'a mut self) -> ModeFrame<'a, 'w, 's> {
        ModeFrame {
            states: ModeReferences(
                self.owners
                    .states
                    .iter_mut()
                    .map(|(id, value)| (*id, Some(value)))
                    .collect(),
            ),
            ai: &mut self.ai,
            scenario: &mut self.scenario,
            identities: &self.identities,
        }
    }
}
impl ModeFrame<'_, '_, '_> {
    fn rule_phase(&self, id: u32) -> Result<u32, RuntimeError> {
        match self.states.get(&id) {
            Some(Mode::Rule(owner)) => Ok(owner.rule_phase()),
            _ => Err(err("Foreign native rule binding")),
        }
    }
    pub(crate) fn with_scenario<R>(
        &mut self,
        id: u32,
        run: impl FnOnce(&mut Self, &mut crate::scenario_ai::ScenarioFleet) -> Result<R, RuntimeError>,
    ) -> Result<R, RuntimeError> {
        let value = self
            .states
            .remove(&id)
            .ok_or_else(|| err("Stale native scenario fleet"))?;
        let result = match value {
            Mode::Scenario(fleet) => run(self, fleet),
            _ => Err(err("Foreign native scenario fleet")),
        };
        self.states.insert(id, value);
        result
    }
    pub(crate) fn with_coins<R>(
        &mut self,
        id: u32,
        run: impl FnOnce(&mut Self, &mut crate::license_coins::Fleet) -> Result<R, RuntimeError>,
    ) -> Result<R, RuntimeError> {
        let value = self
            .states
            .remove(&id)
            .ok_or_else(|| err("Stale native coin owner"))?;
        let result = match value {
            Mode::Coins(fleet) => run(self, fleet),
            _ => Err(err("Foreign native coin owner")),
        };
        self.states.insert(id, value);
        result
    }
    pub(crate) fn validate_scenario(&mut self, id: u32) -> Result<(), RuntimeError> {
        self.with_scenario(id, |_, _| Ok(()))
    }
    pub(crate) fn validate_coins(&mut self, id: u32) -> Result<(), RuntimeError> {
        self.with_coins(id, |_, _| Ok(()))
    }
    pub(crate) fn scenario_info<K: core::Kernel>(
        &mut self,
        id: u32,
        kernel: &mut K,
    ) -> Result<crate::scenario_ai::ScenarioInfo, RuntimeError> {
        self.with_scenario(id, |this, fleet| {
            this.scenario.info(fleet, kernel).map_err(err)
        })
    }
    pub(crate) fn scenario_observation<K: core::Kernel>(
        &mut self,
        id: u32,
        kernel: &mut K,
    ) -> Result<Vec<crate::scenario_ai::ScenarioObservation>, RuntimeError> {
        self.with_scenario(id, |this, fleet| {
            this.scenario.observe(fleet, kernel).map_err(err)
        })
    }
    pub(crate) fn restart_scenario<K: core::Kernel>(
        &mut self,
        id: u32,
        kernel: &mut K,
    ) -> Result<Vec<ScenarioObservation>, RuntimeError> {
        self.with_scenario(id, |this, fleet| {
            this.scenario.restart(fleet, kernel).map_err(err)
        })
    }
    pub(crate) fn scenario_surface_kernel(
        &mut self,
        id: u32,
        tag: &str,
        time: u32,
    ) -> core::Result<bool> {
        match self.states.get_mut(&id) {
            Some(Mode::Scenario(fleet)) => fleet.surface(tag, time),
            Some(_) => Err("Foreign native scenario fleet"),
            None => Err("Stale native scenario fleet"),
        }
    }
    pub(crate) fn scenario_hook_kernel<K: core::Kernel>(
        &mut self,
        id: u32,
        stage: u32,
        now: u32,
        base: u32,
        phase: u32,
        passed: Option<bool>,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> core::Result<()> {
        match self.states.get_mut(&id) {
            Some(Mode::Scenario(fleet)) => self
                .scenario
                .hook(fleet, stage, now, base, phase, passed, driver),
            Some(_) => Err("Foreign native scenario fleet"),
            None => Err("Stale native scenario fleet"),
        }
    }
    pub(crate) fn coins_hook_kernel<K: core::Kernel>(
        &mut self,
        id: u32,
        stage: u32,
        now: u32,
        phase: u32,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> core::Result<()> {
        match self.states.get_mut(&id) {
            Some(Mode::Coins(fleet)) => fleet.hook_kernel(stage, now, phase, driver),
            Some(_) => Err("Foreign native coin owner"),
            None => Err("Stale native coin owner"),
        }
    }
    pub(crate) fn with_peer_modes<R>(
        &mut self,
        history: u32,
        ids: &[u32],
        run: impl for<'g> FnOnce(
            &mut Self,
            &mut crate::race_multiplayer::pairs::Framerate,
            &mut BTreeMap<u32, &'g mut crate::race_mode_physics::Giant>,
        ) -> Result<R, RuntimeError>,
    ) -> Result<R, RuntimeError> {
        let mut value = self
            .states
            .remove(&history)
            .ok_or_else(|| err("Stale native collision history"))?;
        let mut entries = Vec::new();
        let result = (|| {
            let Mode::Collision(history) = &mut value else {
                return Err(err("Foreign collision history"));
            };
            let mut seen = std::collections::BTreeSet::new();
            for id in ids {
                if !seen.insert(*id) {
                    return Err(err("Duplicate remote Giant owner"));
                }
                let item = self
                    .states
                    .remove(id)
                    .ok_or_else(|| err("Stale remote Giant owner"))?;
                entries.push((*id, item));
                if !matches!(entries.last().unwrap().1, Mode::Giant(_)) {
                    return Err(err("Foreign remote Giant owner"));
                }
            }
            let mut giants = entries
                .iter_mut()
                .map(|(id, item)| match item {
                    Mode::Giant(v) => (*id, v),
                    _ => unreachable!(),
                })
                .collect();
            run(self, history, &mut giants)
        })();
        self.states.insert(history, value);
        for (id, value) in entries {
            self.states.insert(id, value);
        }
        result
    }
    pub(crate) fn with_story_rule<K: core::Kernel, R>(
        &mut self,
        kernel: &mut K,
        id: u32,
        run: impl FnOnce(
            &mut crate::lifecycle_rules::Story,
            &mut ModeKernel<'_, '_, '_, '_, K>,
        ) -> Result<R, RuntimeError>,
    ) -> Result<(crate::lifecycle_rules::StorySnapshot, R), RuntimeError> {
        let value = self
            .states
            .remove(&id)
            .ok_or_else(|| err("Stale gameplay owner"))?;
        let result = match &mut *value {
            Mode::Rule(crate::lifecycle_rules::Owner::Story(story)) => {
                let mut context = ModeKernel {
                    frame: self,
                    kernel,
                };
                run(story, &mut context).map(|result| (story.diagnostics(), result))
            }
            _ => Err(err("Foreign native story rule")),
        };
        self.states.insert(id, value);
        result
    }

    pub(crate) fn license_item_surface<K: core::Kernel>(
        &mut self,
        kernel: &mut K,
        id: u32,
        input: LicenseSurfaceInput<'_>,
    ) -> Result<Vec<NativeItemEvent>, RuntimeError> {
        let value = self
            .states
            .remove(&id)
            .ok_or_else(|| err("Stale gameplay owner"))?;
        let result = match &mut *value {
            Mode::StoryItem(authority) => {
                let mut context = ModeKernel {
                    frame: self,
                    kernel,
                };
                authority
                    .license_surface_native(&mut context, input)
                    .map_err(err)
            }
            _ => Err(err("Foreign native story item authority")),
        };
        self.states.insert(id, value);
        result
    }

    pub(crate) fn checkpoint_surface(
        &mut self,
        id: u32,
        input: CheckpointSurface<'_>,
    ) -> Result<bool, RuntimeError> {
        let owner = linked_rule(self.states.get_mut(&id).map(|mode| &mut **mode))?;
        let crate::lifecycle_rules::Owner::Checkpoint(checkpoint) = owner else {
            return Err(err("Foreign native checkpoint binding"));
        };
        checkpoint.surface(input).map_err(err)
    }

    #[cfg(test)]
    pub(crate) fn invoke_with_kernel<K: core::Kernel>(
        &mut self,
        kernel: &mut K,
        id: u32,
        cmd: &Value,
    ) -> Result<(Value, Value), RuntimeError> {
        let value = self
            .states
            .remove(&id)
            .ok_or_else(|| err("Stale gameplay owner"))?;
        let result = {
            let mut context = ModeKernel {
                frame: self,
                kernel,
            };
            match &mut *value {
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
                Mode::MagnetVisual(x) => x.command(cmd),
                Mode::Maze(x) => x.command(cmd),
                Mode::Giant(x) => x.command(cmd),
                Mode::Lte(x) => x.command(cmd),
                Mode::Rule(x) => x.command_with(&mut context, cmd),
                Mode::StoryItem(x) => {
                    let request = x.decode_command(cmd);
                    x.apply(&mut context, request)
                        .map_err(err)
                        .and_then(|reply| serde_json::to_value(reply).map_err(err))
                }
                Mode::LicenseTargets(x) => x.command_with(&mut context, cmd),
                Mode::LicenseArrow(x) => x.command(&mut context, cmd),
                Mode::Slipstream(x) => x.command_with(&mut context, cmd),
                Mode::Collision(x) => x.command(cmd).map_err(err),
                Mode::Drift(x) => x.command(cmd).map_err(err),
                Mode::Coins(x) => x.command(cmd),
                Mode::Scenario(x) => context
                    .frame
                    .scenario
                    .command(x, context.kernel, cmd)
                    .map_err(err),
                Mode::Ai(x) => AiModeCommand::from_wire(cmd).and_then(|command| match command {
                    AiModeCommand::Schedule(time) => {
                        x.schedule_start(time).map(|_| Value::Null).map_err(err)
                    }
                    AiModeCommand::Hook {
                        phase,
                        time,
                        local_active,
                        half_extents,
                    } => context
                        .frame
                        .ai
                        .hook_with_kernel(
                            x,
                            context.kernel,
                            phase,
                            time,
                            local_active,
                            half_extents,
                        )
                        .map(|_| Value::Null)
                        .map_err(err),
                    AiModeCommand::Observe => context
                        .frame
                        .ai
                        .observe_with_kernel(x, context.kernel)
                        .map_err(err)
                        .and_then(|rows| serde_json::to_value(rows).map_err(err)),
                    AiModeCommand::Finishes => Ok(json!(x.finish_events())),
                }),
                Mode::Bound { .. } => Err(err("Bound mode requires its resident driving owner")),
            }
        };
        let state = match &mut *value {
            Mode::CollisionQuery => Ok(Value::Null),
            Mode::PracticeHistory(_) => Ok(Value::Null),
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
            Mode::Ai(_) | Mode::Scenario(_) | Mode::Bound { .. } => Ok(Value::Null),
        };
        self.states.insert(id, value);
        Ok((state.map_err(err)?, result?))
    }
}
impl AiAccess for ModeFrame<'_, '_, '_> {
    fn hook<K: core::Kernel>(
        &mut self,
        fleet: &mut crate::race_ai::Fleet,
        phase: u32,
        time: u32,
        active: bool,
        half: [f64; 2],
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> core::Result<()> {
        self.ai.hook(fleet, phase, time, active, half, driver)
    }
    fn observe<K: core::Kernel>(
        &mut self,
        fleet: &crate::race_ai::Fleet,
        kernel: &mut K,
    ) -> core::Result<Vec<crate::race_ai::AiObservation>> {
        self.ai.observe(fleet, kernel)
    }
    fn magnet_rows<K: core::Kernel, T>(
        &mut self,
        fleet: &crate::race_ai::Fleet,
        kernel: &mut K,
        capture: impl FnMut(String, Option<[f64; 3]>, f64, f64) -> T,
    ) -> core::Result<Vec<T>> {
        self.ai.magnet_rows(fleet, kernel, capture)
    }
    fn item_command(
        &mut self,
        fleet: &crate::race_ai::Fleet,
        player: &str,
        request: crate::race_ai::ItemRequest,
    ) -> core::Result<()> {
        self.ai.item_command(fleet, player, request)
    }
}
pub(crate) struct ModeKernel<'a, 'm, 'w, 's, K: core::Kernel> {
    frame: &'a mut ModeFrame<'m, 'w, 's>,
    kernel: &'a mut K,
}
impl<K: core::Kernel> ModeContext for ModeKernel<'_, '_, '_, '_, K> {
    fn advance_lesson(
        &mut self,
        id: u32,
        now: u32,
        observation: &LessonObservation,
    ) -> Result<(Lesson, Vec<LessonAction>), RuntimeError> {
        match self.frame.states.get_mut(&id).map(|mode| &mut **mode) {
            Some(Mode::Lesson(lesson)) => {
                let actions = lesson.advance(now, observation);
                Ok((lesson.clone(), actions))
            }
            Some(_) => Err(err("Foreign driving lesson owner")),
            None => Err(err("Stale gameplay owner")),
        }
    }
    fn linked_rule(&mut self, id: u32) -> Result<&mut crate::lifecycle_rules::Owner, RuntimeError> {
        linked_rule(self.frame.states.get_mut(&id).map(|mode| &mut **mode))
    }
    fn coin_observation(&self, id: u32) -> Result<CoinObservation, RuntimeError> {
        coin_observation(self.frame.states.get(&id).map(|mode| &**mode))
    }
    fn license_item_flags(&self, id: u32) -> Result<LicenseFlags, RuntimeError> {
        license_item_flags(self.frame.states.get(&id).map(|mode| &**mode), self)
    }
    fn scenario_info(&mut self, id: u32) -> Result<ScenarioInfo, RuntimeError> {
        self.frame.scenario_info(id, self.kernel)
    }
    fn scene_matrix(&mut self, s: u32, n: u32) -> Option<[f64; 16]> {
        self.kernel.scene_matrix(s, n)
    }
    fn guidance_route(&mut self) -> core::Result<core::route::GuidanceRoute> {
        self.kernel.route(|route| route.guidance(0))
    }
    fn guidance_target(&self, id: u32) -> core::Result<Option<[f64; 3]>> {
        match self.frame.states.get(&id).map(|value| &**value) {
            Some(Mode::LicenseTargets(owner)) => Ok(owner.first_unstruck()),
            _ => Err("Foreign license guidance targets"),
        }
    }
    fn project_route(&mut self) -> core::Result<()> {
        self.kernel.route(|r| {
            // The source batch ignores this numeric status, then reads the
            // shared scratch and restores it. Preserve that partial-error path.
            r.query(0, 0);
            Ok(())
        })
    }
    fn validate_driver(&mut self, s: u32, r: u32) -> Result<(), RuntimeError> {
        if self
            .frame
            .identities
            .iter()
            .any(|v| v.session == s && v.handle == r)
        {
            Ok(())
        } else {
            Err(err("Stale native race"))
        }
    }
}

impl<K: core::Kernel> ItemContext for ModeKernel<'_, '_, '_, '_, K> {
    fn rule_phase(&self, id: u32) -> Result<u32, String> {
        (|| self.frame.rule_phase(id))().map_err(item_context_error)
    }
    fn license_target_flags(&self, id: u32, index: usize) -> Result<Option<TargetFlags>, String> {
        (|| license_target_flags(self.frame.states.get(&id).map(|mode| &**mode), index))()
            .map_err(item_context_error)
    }
    fn license_target_observation(
        &mut self,
        id: u32,
        index: usize,
    ) -> Result<TargetObservation, String> {
        (|| {
            let mode = self
                .frame
                .states
                .remove(&id)
                .ok_or_else(|| err("Stale gameplay owner"))?;
            let result = license_target_observation(mode, self, index);
            self.frame.states.insert(id, mode);
            result
        })()
        .map_err(item_context_error)
    }
    fn strike_license_target(&mut self, id: u32, index: usize) -> Result<(), String> {
        (|| {
            strike_license_target(
                self.frame.states.get_mut(&id).map(|mode| &mut **mode),
                index,
            )
        })()
        .map_err(item_context_error)
    }
    fn scenario_observation(&mut self, id: u32) -> Result<Vec<ScenarioObservation>, String> {
        (|| self.frame.scenario_observation(id, self.kernel))().map_err(item_context_error)
    }
    fn scenario_items<T>(
        &mut self,
        id: u32,
        run: impl FnOnce(&mut dyn ScenarioItems) -> Result<T, &'static str>,
    ) -> Result<T, String> {
        (|| {
            self.frame.with_scenario(id, |frame, fleet| {
                frame
                    .scenario
                    .with_items(fleet, self.kernel, run)
                    .map_err(err)
            })
        })()
        .map_err(item_context_error)
    }
    fn buffer(
        &mut self,
        d: u32,
        k: u32,
        id: u32,
        o: usize,
        n: usize,
        v: Option<&[f64]>,
    ) -> core::Result<Vec<f64>> {
        self.kernel.buffer(d, k, id, o, n, v)
    }
    fn item_driver_state(&mut self, _session: u32, _race: u32) -> Result<(bool, [f64; 3]), String> {
        (|| Err(err("Native item phase requires the borrowed Driver facts")))()
            .map_err(item_context_error)
    }
    fn item_route(&mut self, actor: u32) -> core::Result<[f64; 3]> {
        crate::race_multiplayer::item_authority::geometry::route(self.kernel, actor)
    }
    fn item_stage_route(&mut self, start: [f64; 3], distance: f64) -> core::Result<[f64; 3]> {
        crate::race_multiplayer::item_authority::geometry::stage_route(self.kernel, start, distance)
    }
    fn item_cloud_position(&mut self, actor: u32, distance: f64) -> core::Result<Option<[f64; 3]>> {
        crate::race_multiplayer::item_authority::geometry::cloud_position(
            self.kernel,
            actor,
            distance,
        )
    }
    fn item_map_position(&mut self, scene: u32, node: u32) -> Option<[f64; 3]> {
        self.kernel
            .scene_client_matrix(scene, node)
            .map(|v| [v[12], v[13], v[14]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;
    #[test]
    fn resident_checkpoint_contacts_match_the_public_commands() {
        let mut world = World::new();
        crate::replay_runtime::initialize_fleets(&mut world);
        let config = r#"{"kind":"TimeAttack","values":[2000,3000,5000],"laps":2}"#;
        let wire = super::super::create(&mut world, "story-checkpoint", config).unwrap();
        let resident = super::super::create(&mut world, "story-checkpoint", config).unwrap();
        for id in [wire, resident] {
            super::super::invoke(
                &mut world,
                id,
                &json!({
                    "op": "bind", "surfaces": ["checkPoint1", "checkPoint2"],
                }),
            )
            .unwrap();
        }
        let mut access = SystemState::<ModeParams>::new(&mut world);
        for (tag, lap, sample, accepted, bonus) in [
            ("checkPoint0", 1., None, false, 0),
            ("checkPoint1:in:next:extra", 1., None, false, 0),
            ("checkPoint1:in:next", -1., None, true, 0),
            ("checkPoint1:out:next", 1., None, true, 0),
            ("checkPoint2:in:next", 1., None, true, 0),
            ("checkPoint1:in:prev", 1., Some((301.75, 120)), true, 2000),
            ("checkPoint1:in:next", 1., None, true, 2000),
            ("checkPoint2", 1., Some((303.75, 135)), true, 5000),
            ("checkPoint1:in:next", 2., Some((308.25, 220)), true, 10000),
            ("checkPoint2:in:next", 2., None, true, 10000),
        ] {
            let speed = sample.map(|(speed, _)| speed);
            let elapsed = sample.map(|(_, time)| f64::from(time));
            let (expected, result) = super::super::invoke(
                &mut world,
                wire,
                &json!({
                    "op": "surface", "tag": tag, "lap": lap, "speed": speed, "elapsedMs": elapsed,
                }),
            )
            .unwrap();
            assert_eq!(result, json!(accepted));
            assert_eq!(expected["bonus"], json!(f64::from(bonus)));
            let actual = access
                .get_mut(&mut world)
                .frame()
                .checkpoint_surface(
                    resident,
                    CheckpointSurface {
                        tag,
                        lap,
                        speed,
                        elapsed,
                    },
                )
                .unwrap();
            assert_eq!(actual, accepted);
            let state = super::super::invoke(&mut world, resident, &json!({"op": "snapshot"}))
                .unwrap()
                .0;
            assert_eq!(state, expected, "{tag} at lap {lap}");
        }
    }

    #[test]
    fn scheduled_modes_match_cold_commands_and_keep_partial_owner_mutations() {
        let mut expected = World::new();
        let mut actual = World::new();
        crate::replay_runtime::initialize_fleets(&mut actual);
        let old = super::super::create(&mut expected, "multiplayer-lifecycle", "{}").unwrap();
        let new = super::super::create(&mut actual, "multiplayer-lifecycle", "{}").unwrap();
        let config = json!({"drivers":[{"speed":10.,"accel":2.,"startTick":0,"mass":100.,"halfWidth":0.7,"halfLength":1.4}],"totalLaps":1,"start":{"position":{"x":0.,"y":0.,"z":0.},"forward":{"x":0.,"y":0.,"z":1.},"up":{"x":0.,"y":1.,"z":0.}}});
        let scenario =
            super::super::create(&mut actual, "scenario-fleet", &config.to_string()).unwrap();
        let mut access = SystemState::<(
            ModeParams,
            crate::replay_runtime::ReplayParams,
            core::KernelParams,
        )>::new(&mut actual);
        for cmd in [
            json!({"op":"timing","kind":1,"atMs":1000,"offset":20}),
            json!({"op":"update","nowMs":1080,"routeProgress":1,"routeTotal":2}),
            json!({"op":"authoritative","elapsedMs":520}),
            json!({"op":"reset"}),
        ] {
            let result = super::super::invoke(&mut expected, old, &cmd).unwrap();
            let (mut modes, _, mut kernel) = access.get_mut(&mut actual);
            // No in_world scope is installed for the scheduled dispatch.
            let mut frame = modes.frame();
            assert_eq!(
                frame.invoke_with_kernel(&mut kernel, new, &cmd).unwrap(),
                result
            );
        }
        {
            let (mut modes, _, _) = access.get_mut(&mut actual);
            let mut frame = modes.frame();
            let outcome: Result<(), RuntimeError> = frame.with_scenario(scenario, |_, fleet| {
                fleet.contacts = 17;
                Err(RuntimeError::message("Test callback failed"))
            });
            assert!(outcome.is_err());
            assert_eq!(
                frame
                    .with_scenario(scenario, |_, fleet| Ok(fleet.contacts))
                    .unwrap(),
                17
            );
        }
        let owners = actual.resource::<ModeOwners>();
        assert!(
            matches!(owners.states.get(&scenario),Some(Mode::Scenario(fleet))if fleet.contacts==17)
        );
        assert_eq!(owners.states.len(), 2);
    }
}

fn item_context_error(error: RuntimeError) -> String {
    error.into_message()
}

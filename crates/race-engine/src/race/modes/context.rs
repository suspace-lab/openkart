//! Native mode execution borrows resident state. Recursive dispatch moves only
//! checked Rust references out of this phase map; every payload stays in its
//! original ECS Resource for the entire simulation and error path.
use super::*;
use bevy::ecs::system::SystemParam;
use core::Kernel as _;
use openkart_rules::lifecycle_rules::ModeBuffer;
use openkart_simulation::app_runtime as core;

pub(crate) trait ModeContext: ModeBuffer {
    fn scene_matrix(&mut self, scene: u32, node: u32) -> Option<[f64; 16]>;
    fn project_route(&mut self) -> core::Result<()>;
    fn guidance_route(&mut self) -> core::Result<core::route::GuidanceRoute>;
    fn guidance_target(&self, id: u32) -> core::Result<Option<[f64; 3]>>;
    fn validate_driver(&mut self, session: u32, race: u32) -> Result<(), RuntimeError>;
}
pub(crate) struct LegacyModeContext<'a>(pub &'a mut World);

impl ModeContext for LegacyModeContext<'_> {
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

impl ModeBuffer for LegacyModeContext<'_> {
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
    scenario: crate::scenario_ai::ScenarioParams<'w, 's>,
    #[cfg(test)]
    identities: Query<'w, 's, &'static crate::race_lifecycle::RaceIdentity>,
}
pub(crate) struct ModeFrame<'a> {
    states: ModeReferences<'a>,
    #[cfg(test)]
    identities: Vec<&'a crate::race_lifecycle::RaceIdentity>,
}
/// Authoritative values stay in ModeOwners. One sorted contiguous allocation
/// replaces per-node tree allocation; empty slots still reject recursive reentry.
struct ModeReferences<'a>(Vec<(u32, Option<&'a mut Mode>)>);
impl<'a> ModeReferences<'a> {
    fn slot(&self, id: &u32) -> Option<usize> {
        self.0.binary_search_by_key(id, |row| row.0).ok()
    }
    #[cfg(test)]
    fn get(&self, id: &u32) -> Option<&&'a mut Mode> {
        self.0.get(self.slot(id)?)?.1.as_ref()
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

    pub(crate) fn scenario_actor_input(
        &mut self,
        id: u32,
        actor: u32,
        time: u32,
    ) -> Option<[f64; 64]> {
        match self.owners.states.get(&id)? {
            Mode::Scenario(fleet) => self.scenario.actor_input(fleet, actor, time, None),
            _ => None,
        }
    }

    pub(crate) fn scenario_pose(&self, id: u32, actor: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
        match self.owners.states.get(&id)? {
            Mode::Scenario(fleet) => self.scenario.pose(fleet, actor),
            _ => None,
        }
    }
    // Optimization note (mode-phase-reference-arena): one contiguous reference array
    // still covers all admitted modes. Persistent/scoped storage is NOT_MEASURED;
    // preserve linked dispatch, reentry rejection and resident payloads.
    pub(crate) fn frame<'a>(&'a mut self) -> ModeFrame<'a> {
        ModeFrame {
            states: ModeReferences(
                self.owners
                    .states
                    .iter_mut()
                    .map(|(id, value)| (*id, Some(value)))
                    .collect(),
            ),
            #[cfg(test)]
            identities: self.identities.iter().collect(),
        }
    }
}
impl ModeFrame<'_> {
    #[cfg(test)]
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
    pub(crate) fn with_peer_modes<R>(
        &mut self,
        history: u32,
        ids: &[u32],
        run: impl for<'g> FnOnce(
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
            run(history, &mut giants)
        })();
        self.states.insert(history, value);
        for (id, value) in entries {
            self.states.insert(id, value);
        }
        result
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
                Mode::LicenseTargets(x) => x.command_with(&mut context, cmd),
                Mode::LicenseArrow(x) => x.command(&mut context, cmd),
                Mode::Slipstream(x) => x.command_with(&mut context, cmd),
                Mode::Collision(x) => x.command(cmd).map_err(err),
                Mode::Drift(x) => x.command(cmd).map_err(err),
                Mode::Coins(x) => x.command(cmd),
                Mode::Scenario(_) => Err(err("Scenario fleets require typed requests")),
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
            Mode::LicenseTargets(x) => Ok(x.snapshot()),
            Mode::LicenseArrow(_) => Ok(Value::Null),
            Mode::Collision(x) => serde_json::to_value(x),
            Mode::Drift(x) => Ok(x.snapshot()),
            Mode::Coins(x) => Ok(x.snapshot()),
            Mode::Slipstream(x) => Ok(x.snapshot()),
            Mode::Scenario(_) | Mode::Bound { .. } => Ok(Value::Null),
        };
        self.states.insert(id, value);
        Ok((state.map_err(err)?, result?))
    }
}
#[cfg(test)]
pub(crate) struct ModeKernel<'a, 'm, K: core::Kernel> {
    frame: &'a mut ModeFrame<'m>,
    kernel: &'a mut K,
}
#[cfg(test)]
impl<K: core::Kernel> ModeContext for ModeKernel<'_, '_, K> {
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

#[cfg(test)]
impl<K: core::Kernel> ModeBuffer for ModeKernel<'_, '_, K> {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;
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
        let coins = super::super::create(
            &mut actual,
            "license-coins",
            r#"{"positions":[[0,0,0]],"radius":2,"eatenLifeMs":100}"#,
        )
        .unwrap();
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
            let (mut modes, _, mut kernel) = access.get_mut(&mut actual);
            let mut frame = modes.frame();
            let outcome: Result<(), RuntimeError> = frame.with_coins(coins, |_, fleet| {
                for stage in [4, 3] {
                    fleet.command(
                        &json!({"op":"diagnostic-hook", "stage":stage, "phase":2, "position":[0,0,0]}),
                    )?;
                }
                Err(RuntimeError::message("Test callback failed"))
            });
            assert_eq!(outcome.unwrap_err().to_string(), "Test callback failed");
            assert_eq!(
                frame
                    .invoke_with_kernel(&mut kernel, scenario, &json!({"op":"info"}))
                    .unwrap_err()
                    .to_string(),
                "Scenario fleets require typed requests"
            );
        }
        let owners = actual.resource::<ModeOwners>();
        assert!(matches!(
            owners.states.get(&scenario),
            Some(Mode::Scenario(_))
        ));
        assert!(
            matches!(owners.states.get(&coins), Some(Mode::Coins(fleet)) if fleet.observation().used_count() == 1)
        );
        assert_eq!(owners.states.len(), 3);
    }
}

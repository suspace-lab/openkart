//! Multiplayer contact borrows collision history and remote Giant states.
//! Only references leave the frame's slots. Payloads stay in the ECS resource
//! even when a lookup or the contact callback fails.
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
}
pub(crate) struct ModeFrame<'a> {
    states: ModeReferences<'a>,
}
/// Authoritative values stay in ModeOwners. One sorted contiguous allocation
/// replaces per-node tree allocation; empty slots still prevent borrowing a mode twice.
struct ModeReferences<'a>(Vec<(u32, Option<&'a mut Mode>)>);
impl<'a> ModeReferences<'a> {
    fn slot(&self, id: &u32) -> Option<usize> {
        self.0.binary_search_by_key(id, |row| row.0).ok()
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
    // preserve exclusive access and resident payloads.
    pub(crate) fn frame<'a>(&'a mut self) -> ModeFrame<'a> {
        ModeFrame {
            states: ModeReferences(
                self.owners
                    .states
                    .iter_mut()
                    .map(|(id, value)| (*id, Some(value)))
                    .collect(),
            ),
        }
    }
}
impl ModeFrame<'_> {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;

    #[test]
    fn peer_modes_restore_borrows_on_lookup_and_callback_errors_without_rolling_back() {
        let mut world = World::new();
        let history = create(
            &mut world,
            "collision-framerate",
            r#"{"opponents":["peer"],"enabled":true}"#,
        )
        .unwrap();
        let giant = create(&mut world, "giant", "{}").unwrap();
        let mut access = SystemState::<ModeParams>::new(&mut world);
        let mut modes = access.get_mut(&mut world);
        let mut frame = modes.frame();

        // The first Giant and history have already been borrowed when the duplicate fails.
        let duplicate = frame.with_peer_modes(
            history,
            &[giant, giant],
            |_, _| -> Result<(), RuntimeError> { panic!("invalid roster reached contact") },
        );
        assert_eq!(
            duplicate.unwrap_err().to_string(),
            "Duplicate remote Giant owner"
        );

        let failed: Result<(), RuntimeError> =
            frame.with_peer_modes(history, &[giant], |contacts, giants| {
                contacts
                    .command(&json!({"op":"record","id":"peer","collided":true}))
                    .unwrap();
                giants.get_mut(&giant).unwrap().main = 1;
                Err(err("contact failed"))
            });
        assert_eq!(failed.unwrap_err().to_string(), "contact failed");
        frame
            .with_peer_modes(history, &[giant], |contacts, giants| {
                let factor = contacts
                    .command(&json!({"op":"factor","id":"peer","fps":20}))
                    .unwrap();
                assert_eq!(factor, json!(2.));
                assert_eq!(giants[&giant].main, 1);
                Ok(())
            })
            .unwrap();
    }
}

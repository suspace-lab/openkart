//! Explicit network dependencies borrowing the same lifecycle and replay rows.
use super::*;
use crate::{race_lifecycle::DriverParams, race_modes::ModeParams};
use openkart_simulation::app_runtime::{Kernel, KernelParams};

pub(super) trait Access {
    fn validate_driver(&mut self, session: u32, race: u32) -> Result<(), String>;
    fn is_motion_clock(&self, id: u32) -> bool;
    fn recipient_mask(
        &mut self,
        id: u32,
        args: &[f64; 3],
        positions: &cadence::CadencePositions<'_>,
        compatibility_wire: impl FnOnce() -> String,
    ) -> Result<u32, String>;
    fn enqueue_team_target(&mut self, session: u32, race: u32, target: f64) -> Result<(), String>;
    fn consume_team_charge(&mut self, session: u32, race: u32) -> Result<f64, String>;
    fn sender_observation(&mut self, session: u32, race: u32) -> Result<(f64, [f64; 3]), String>;
    fn motion_tick(&self, id: u32, now: f64) -> Result<u32, String>;
    fn source(
        &mut self,
        session: u32,
        race: u32,
        tick: u32,
        suspended: bool,
    ) -> Result<local::MotionSource, String>;
    fn fleet_item_poses(&self, id: u32) -> Vec<(String, [f64; 3], [[f64; 3]; 3])>;
    fn ai_pose(&self, session: u32, actor: u32) -> Option<([f64; 3], [[f64; 3]; 3])>;
}
struct Dependencies<'a, 'w, 's, 'dw, 'ds, 'mw, 'ms, K: Kernel> {
    world: WorldId,
    entries: &'a mut BTreeMap<u32, Owner>,
    fleets: &'a Query<'w, 's, &'static mut FleetState>,
    drivers: &'a mut DriverParams<'dw, 'ds>,
    modes: &'a ModeParams<'mw, 'ms>,
    kernel: &'a mut K,
}
fn diagnostic_text(value: RuntimeError) -> String {
    value.into_message()
}
impl<K: Kernel> Access for Dependencies<'_, '_, '_, '_, '_, '_, '_, K> {
    fn validate_driver(&mut self, session: u32, race: u32) -> Result<(), String> {
        self.drivers
            .with_driver(session, race, self.kernel, |_| Ok(()))
            .map_err(diagnostic_text)
    }
    fn is_motion_clock(&self, id: u32) -> bool {
        matches!(self.entries.get(&id), Some(Owner::MotionClock(_)))
    }
    fn recipient_mask(
        &mut self,
        id: u32,
        args: &[f64; 3],
        positions: &cadence::CadencePositions<'_>,
        compatibility_wire: impl FnOnce() -> String,
    ) -> Result<u32, String> {
        match self.entries.get_mut(&id) {
            Some(Owner::Cadence(owner)) => owner.recipient_mask(args, positions),
            None => Err(error("Released resident remote owner")),
            // The compatibility sender accepts other registered replay handles.
            Some(_) => dependency_command(self.entries, id, 3, args, &compatibility_wire())
                .map(|reply| reply.as_u64().unwrap_or(0) as u32),
        }
    }
    fn enqueue_team_target(&mut self, session: u32, race: u32, target: f64) -> Result<(), String> {
        self.drivers
            .with_driver(session, race, self.kernel, |driver| {
                driver.enqueue_team_target(target)
            })
            .map_err(diagnostic_text)
    }
    fn consume_team_charge(&mut self, session: u32, race: u32) -> Result<f64, String> {
        self.drivers
            .with_driver(session, race, self.kernel, |driver| {
                driver.consume_team_charge()
            })
            .map_err(diagnostic_text)
    }
    fn sender_observation(&mut self, session: u32, race: u32) -> Result<(f64, [f64; 3]), String> {
        self.drivers
            .with_driver(
                session,
                race,
                self.kernel,
                super::local::sender_observation_with_kernel,
            )
            .map_err(diagnostic_text)
    }
    fn motion_tick(&self, id: u32, now: f64) -> Result<u32, String> {
        match self.entries.get(&id) {
            Some(Owner::MotionClock(offset)) => super::motion_tick(*offset, now),
            Some(_) => Err(error("Foreign resident remote owner")),
            None => Err(error("Released resident remote owner")),
        }
    }
    fn source(
        &mut self,
        session: u32,
        race: u32,
        tick: u32,
        suspended: bool,
    ) -> Result<local::MotionSource, String> {
        self.drivers
            .with_driver(session, race, self.kernel, |driver| {
                super::local::source_with_kernel(driver, f64::from(tick), suspended, [0.; 3])
            })
            .map_err(diagnostic_text)
    }
    fn fleet_item_poses(&self, id: u32) -> Vec<(String, [f64; 3], [[f64; 3]; 3])> {
        let Some(Owner::Events(handle)) = self.entries.get(&id) else {
            return vec![];
        };
        if handle.world != self.world {
            return vec![];
        }
        let Ok(fleet) = self.fleets.get(handle.entity) else {
            return vec![];
        };
        if fleet.id != id || fleet.world != self.world {
            return vec![];
        }
        fleet
            .events
            .pose_handles()
            .into_iter()
            .filter_map(|(id, handle)| {
                let Owner::Remote(remote) = self.entries.get(&handle)? else {
                    return None;
                };
                let (position, basis) = remote.pose()?;
                Some((id, position, basis))
            })
            .collect()
    }
    fn ai_pose(&self, session: u32, actor: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
        self.drivers.ai_pose(session, actor, self.modes)
    }
}
impl fleet::FleetParams<'_, '_> {
    pub(crate) fn network_command<K: Kernel>(
        &mut self,
        id: u32,
        op: u32,
        args: &[f64],
        text: &str,
        drivers: &mut DriverParams<'_, '_>,
        modes: &ModeParams<'_, '_>,
        kernel: &mut K,
    ) -> Result<Value, RuntimeError> {
        let handle = match self.owners.entries.get(&id) {
            Some(Owner::Policy(handle) | Owner::Sender(handle)) if handle.world == self.world => {
                *handle
            }
            _ => return Err(RuntimeError::message("Released replay/network owner")),
        };
        let policy = matches!(self.owners.entries.get(&id), Some(Owner::Policy(_)));
        let mut dependencies = Dependencies {
            world: self.world,
            entries: &mut self.owners.entries,
            fleets: &self.fleets,
            drivers,
            modes,
            kernel,
        };
        let answer = if policy {
            let mut state = self
                .policies
                .get_mut(handle.entity)
                .map_err(|_| RuntimeError::message("Released race network policy"))?;
            if state.id != id || state.world != self.world {
                return Err(RuntimeError::message("Foreign race network policy"));
            }
            state.policy.command(&mut dependencies, op, args, text)
        } else {
            let mut state = self
                .senders
                .get_mut(handle.entity)
                .map_err(|_| RuntimeError::message("Released outgoing motion owner"))?;
            if state.id != id || state.world != self.world {
                return Err(RuntimeError::message("Foreign outgoing motion owner"));
            }
            state.sender.command(&mut dependencies, op, args, text)
        };
        answer.map_err(|error| RuntimeError::message(&error))
    }
}
#[derive(Resource)]
struct State(
    SystemState<(
        ReplayParams<'static, 'static>,
        DriverParams<'static, 'static>,
        ModeParams<'static, 'static>,
        KernelParams<'static, 'static>,
    )>,
);
pub(crate) fn with_params<T>(
    world: &mut World,
    run: impl FnOnce(
        &mut ReplayParams<'_, '_>,
        &mut DriverParams<'_, '_>,
        &ModeParams<'_, '_>,
        &mut KernelParams<'_, '_>,
    ) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    fleet::initialize(world);
    // A standalone policy can run before any race or EngineSchedule installs
    // ModeOwners. Initialize the real context resources at this external entry;
    // init_resource retains every already registered owner and session value.
    world.init_resource::<crate::simulation::Owner>();
    world.init_resource::<crate::race_lifecycle::Sessions>();
    world.init_resource::<crate::race_modes::ModeOwners>();
    if !world.contains_resource::<State>() {
        let params = SystemState::new(world);
        world.insert_resource(State(params));
    }
    world.resource_scope(|world, mut state: Mut<State>| {
        let (mut replay, mut drivers, modes, mut kernel) = state.0.get_mut(world);
        run(&mut replay, &mut drivers, &modes, &mut kernel)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app_without_engine_schedule() -> App {
        let mut app = App::new();
        // Match the renderer's basic App resources. Network-only users have
        // not installed EngineSchedule or registered gameplay mode owners.
        app.init_resource::<crate::simulation::Owner>();
        app.init_resource::<crate::race_lifecycle::Sessions>();
        app
    }
    #[test]
    fn public_policy_commands_work_before_engine_schedule_initialization() {
        let mut app = app_without_engine_schedule();
        let world = app.world_mut();
        world.resource_mut::<crate::simulation::Owner>().generation = 42;
        assert!(!world.contains_resource::<crate::race_modes::ModeOwners>());
        let clock = create(world, 5, &[12.5], "").unwrap();
        let policy = create(world, 17, &[], "{\"mode\":\"team\",\"team\":1}").unwrap();
        let entities = world.entities().len();
        command(world, policy, 1, &[clock as f64], "").unwrap();
        command(
            world,
            policy,
            2,
            &[],
            "{\"atMs\":100,\"kind\":\"scale-reset\"}",
        )
        .unwrap();
        let drained: Value = serde_json::from_str(
            &command(
                world,
                policy,
                3,
                &[],
                "{\"phase\":\"racing\",\"reliable\":true}",
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            drained,
            json!([{"effect":{"atMs":112,"kind":"scale-reset"},"sequence":1.}])
        );
        let snapshot: Value =
            serde_json::from_str(&command(world, policy, 10, &[], "").unwrap()).unwrap();
        assert_eq!(snapshot["effectSequence"], 1.);
        assert_eq!(world.resource::<crate::simulation::Owner>().generation, 42);
        assert!(!world.resource::<crate::simulation::Owner>().active);
        assert!(world.contains_resource::<crate::race_modes::ModeOwners>());
        assert_eq!(world.entities().len(), entities);
        assert!(remove(world, policy));
        assert!(remove(world, clock));
        assert_eq!(stats(world), vec![0.; 21]);
    }
    #[test]
    fn public_sender_commands_work_before_engine_schedule_initialization() {
        let mut app = app_without_engine_schedule();
        let world = app.world_mut();
        world.resource_mut::<crate::simulation::Owner>().generation = 7;
        world.resource_mut::<crate::simulation::Owner>().active = true;
        openkart_simulation::app_runtime::in_world(world, || {
            openkart_simulation::app_runtime::prepare();
            openkart_simulation::app_runtime::batch(&[51], &[1., 2., 0., 0., 0., 0.]).unwrap();
        });
        let race = crate::race_lifecycle::create(world, 7, &[], true).unwrap();
        let mut config = vec![0.; 43];
        config[1] = -1.;
        crate::race_lifecycle::closed::configure(world, 7, race, &config).unwrap();
        assert!(!world.contains_resource::<crate::race_modes::ModeOwners>());
        let clock = create(world, 5, &[100.], "").unwrap();
        let sender = create(
            world,
            18,
            &[],
            &json!({"session":7,"race":race,"clock":clock,"playerId":"local"}).to_string(),
        )
        .unwrap();
        assert_eq!(command(world, sender, 0, &[64.], "").unwrap(), "true");
        command(
            world,
            sender,
            1,
            &[0.],
            "{\"observation\":true,\"recipients\":false}",
        )
        .unwrap();
        let payload: Value =
            serde_json::from_str(&command(world, sender, 3, &[64., 1.], "").unwrap()).unwrap();
        assert_eq!(payload["tick"], 164.);
        assert_eq!(command(world, sender, 3, &[64., 1.], "").unwrap(), "null");
        assert_eq!(world.resource::<crate::simulation::Owner>().generation, 7);
        assert!(world.resource::<crate::simulation::Owner>().active);
        assert!(remove(world, sender));
        assert!(remove(world, clock));
        assert_eq!(stats(world), vec![0.; 21]);
    }
    fn fixture() -> (World, u32, u32, u32, u32) {
        let mut world = World::new();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        world.init_resource::<crate::race_modes::ModeOwners>();
        world.insert_resource(crate::simulation::Owner {
            generation: 7,
            active: true,
            ..Default::default()
        });
        openkart_simulation::app_runtime::in_world(&mut world, || {
            openkart_simulation::app_runtime::prepare();
            openkart_simulation::app_runtime::batch(&[51], &[1., 2., 0., 0., 0., 0.]).unwrap();
        });
        let race = crate::race_lifecycle::create(&mut world, 7, &[], true).unwrap();
        let mut config = vec![0.; 43];
        config[1] = -1.;
        config[10] = 2.;
        config[11] = 3.;
        crate::race_lifecycle::closed::configure(&mut world, 7, race, &config).unwrap();
        let clock = create(&mut world, 5, &[100.], "").unwrap();
        let policy = create(&mut world, 17, &[], "{}").unwrap();
        let sender = create(
            &mut world,
            18,
            &[],
            &json!({"session":7,"race":race,"clock":clock,"playerId":"local"}).to_string(),
        )
        .unwrap();
        (world, race, clock, policy, sender)
    }
    #[test]
    fn item_flush_reads_current_driver_inside_bucket_without_consuming_observation() {
        let (mut world, _race, clock, policy, sender) = fixture();
        with_params(&mut world, |replay, drivers, modes, kernel| {
            let empty = replay.network_command(sender, 6, &[], "", drivers, modes, kernel)?;
            assert_eq!(empty, Value::Null);
            let context = json!({"presentation":{"animation":{}},"progress":{"distance":5,"lap":0}}).to_string();
            assert_eq!(replay.network_command(sender, 0, &[1024.,0.], &context, drivers, modes, kernel)?, json!(true));
            let options = json!({"observation":true,"recipients":true,"presentation":{"animation":{}},"progress":{"distance":5,"lap":0}}).to_string();
            replay.network_command(sender, 1, &[0.], &options, drivers, modes, kernel)?;
            kernel.buffer(1, 0, 0, 0, 3, Some(&[9.6,3.,-11.])).unwrap();
            let context = json!({"presentation":{"animation":{"physicsState":3}},"progress":{"distance":7.6,"lap":0},"resetStartedAt":1000}).to_string();
            assert_eq!(replay.network_command(sender, 0, &[1072.,1.], &context, drivers, modes, kernel)?, json!(false));
            // Install a pending observation after ingress to prove flush does not
            // replace or consume it; ordinary ingress clears the prior bucket.
            let options = json!({"observation":true,"recipients":false}).to_string();
            replay.network_command(sender, 1, &[0.], &options, drivers, modes, kernel)?;
            let before = replay.network_command(sender, 4, &[], "", drivers, modes, kernel)?;
            let flush = replay.network_command(sender, 6, &[], "", drivers, modes, kernel)?;
            assert_eq!(flush["mask"], Value::Null);
            assert_eq!(flush["payload"]["tick"],1172.);
            assert_eq!(flush["payload"]["position"],json!([9.6f32 as f64,11.,3.]));
            assert_eq!(flush["payload"]["linearVelocity"],json!([0.,0.,0.]));
            assert_eq!(flush["payload"]["resetStartedAt"],1100.);
            assert_eq!(flush["payload"]["raceProgress"]["distance"],7.6);
            assert_eq!(flush["payload"]["presentation"]["animation"]["physicsState"],3);
            assert_eq!(replay.network_command(sender, 4, &[], "", drivers, modes, kernel)?,before);
            Ok(())
        }).unwrap();
        for id in [sender, policy, clock] {
            assert!(remove(&mut world, id));
        }
        assert_eq!(stats(&mut world), vec![0.; 21]);
    }
    #[test]
    fn routed_sender_preserves_extensions_and_the_one_shot_observation() {
        let (mut world, race, clock, policy, original) = fixture();
        let cadence = create(
            &mut world,
            11,
            &[],
            r#"{"localId":"local","race":{"raceId":"race","roster":[{"playerId":"local"},{"playerId":"remote","slot":1,"equipment":{"itemIds":{"12":0}}}]}}"#,
        )
        .unwrap();
        command(
            &mut world,
            cadence,
            0,
            &[],
            r#"{"race":{"raceId":"race","loadedIds":["remote"]},"members":[{"playerId":"local"},{"playerId":"remote","slot":1}]}"#,
        )
        .unwrap();
        let sender = create(
            &mut world,
            18,
            &[],
            &json!({"session":7,"race":race,"clock":clock,"cadence":cadence,"playerId":"local"})
                .to_string(),
        )
        .unwrap();
        let state = r#"{"$replayNetworkValue":true,"negativeZeros":[["value","presentation","future","0"]],"value":{"observation":true,"presentation":{"animation":{},"future":[0,{"word":3}]},"progress":{"distance":2,"extension":null},"resetStartedAt":1}}"#;
        let run = |world: &mut World, op, args: &[f64], text| -> Value {
            serde_json::from_str(&command(world, sender, op, args, text).unwrap()).unwrap()
        };
        assert_eq!(run(&mut world, 0, &[64., 0.], state), json!(true));
        assert_eq!(
            run(&mut world, 1, &[0.], state),
            json!({"routing":true,"ready":true})
        );
        assert_eq!(run(&mut world, 2, &[64., 1.], ""), json!(true));
        let observed = run(&mut world, 4, &[], "")["pendingObservation"]["payload"].clone();
        let routed = run(&mut world, 5, &[], r#"{"observedPlayerId":null}"#);
        let mut expected = observed.clone();
        expected["routing"] = json!({"motionMode":0.,"observedPlayerId":"local"});
        assert_eq!(routed, json!({"payload":expected,"mask":2,"routing":false}));
        assert_eq!(observed["tick"], 164.);
        assert_eq!(observed["resetStartedAt"], 101);
        assert_eq!(observed["presentation"]["future"][1], json!({"word":3}));
        assert!(observed["presentation"]["future"][0]
            .as_f64()
            .unwrap()
            .is_sign_negative());
        assert_eq!(
            observed["raceProgress"],
            json!({"distance":2,"extension":null})
        );
        assert!(observed["collision"].is_object());
        assert_eq!(run(&mut world, 3, &[64., 1.], ""), observed);
        assert_eq!(run(&mut world, 3, &[64., 1.], ""), Value::Null);
        assert_eq!(run(&mut world, 0, &[95., 1.], state), json!(false));
        assert_eq!(
            run(&mut world, 6, &[], ""),
            json!({"routing":true,"ready":true})
        );
        assert_eq!(run(&mut world, 5, &[], r#"{"cancel":true}"#), Value::Null);
        assert_eq!(run(&mut world, 5, &[], "{}"), Value::Null);
        assert_eq!(
            run(&mut world, 6, &[], ""),
            json!({"routing":true,"ready":true})
        );
        let flushed = run(&mut world, 5, &[], r#"{"observedPlayerId":"remote"}"#);
        assert_eq!(flushed["payload"]["tick"], 195.);
        assert_eq!(flushed["payload"]["routing"]["observedPlayerId"], "remote");
        assert_eq!(flushed["payload"]["linearVelocity"], json!([0., 0., 0.]));
        assert_eq!(flushed["mask"], Value::Null);
        for id in [sender, cadence, original, policy, clock] {
            assert!(remove(&mut world, id));
        }
        assert_eq!(stats(&mut world), vec![0.; 21]);
    }
    #[test]
    fn network_io_keeps_registered_authority_and_observation_edges_on_original_phase() {
        let (mut world, race, clock, policy, sender) = fixture();
        let policy_entity = match world.resource::<Owners>().entries[&policy] {
            Owner::Policy(h) => h.entity,
            _ => unreachable!(),
        };
        let sender_entity = match world.resource::<Owners>().entries[&sender] {
            Owner::Sender(h) => h.entity,
            _ => unreachable!(),
        };
        let policy_address =
            world.get::<PolicyState>(policy_entity).unwrap() as *const PolicyState as usize;
        let sender_address =
            world.get::<SenderState>(sender_entity).unwrap() as *const SenderState as usize;
        with_params(&mut world, |replay, drivers, modes, kernel| {
            replay.network_command(policy, 0, &[7., race as f64], "", drivers, modes, kernel)?;
            replay.network_command(policy, 1, &[clock as f64], "", drivers, modes, kernel)?;
            replay.network_command(
                policy,
                2,
                &[],
                "{\"atMs\":50,\"kind\":\"scale\"}",
                drivers,
                modes,
                kernel,
            )?;
            let effects = replay.network_command(
                policy,
                3,
                &[],
                "{\"phase\":\"racing\",\"reliable\":true}",
                drivers,
                modes,
                kernel,
            )?;
            assert_eq!(
                effects,
                json!([{"effect":{"atMs":150,"kind":"scale"},"sequence":1.}])
            );
            let values = [1., -0., 3.];
            kernel.buffer(1, 0, 0, 0, 3, Some(&values)).unwrap();
            kernel.buffer(1, 1, 0, 22, 1, Some(&[1.])).unwrap();
            assert_eq!(
                replay.network_command(sender, 0, &[64.], "", drivers, modes, kernel)?,
                json!(true)
            );
            assert_eq!(
                replay.network_command(
                    sender,
                    1,
                    &[0.],
                    "{\"observation\":true,\"recipients\":false}",
                    drivers,
                    modes,
                    kernel
                )?,
                Value::Null
            );
            assert_eq!(
                replay.network_command(sender, 2, &[64., 1.], "", drivers, modes, kernel)?,
                json!(true)
            );
            let pending =
                replay.network_command(sender, 3, &[64., 1.], "", drivers, modes, kernel)?;
            assert_eq!(pending["tick"], 164.);
            assert_eq!(pending["position"], json!([1., -3., -0.]));
            assert_eq!(
                replay.network_command(sender, 3, &[64., 1.], "", drivers, modes, kernel)?,
                Value::Null
            );
            assert_eq!(kernel.buffer(1, 1, 0, 22, 1, None).unwrap(), vec![1.]);
            assert_eq!(
                replay.network_command(sender, 0, &[65.], "", drivers, modes, kernel)?,
                json!(false)
            );
            assert!(matches!(
                replay.owners.entries.get(&policy),
                Some(Owner::Policy(_))
            ));
            assert!(matches!(
                replay.owners.entries.get(&sender),
                Some(Owner::Sender(_))
            ));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            world.get::<PolicyState>(policy_entity).unwrap() as *const PolicyState as usize,
            policy_address
        );
        assert_eq!(
            world.get::<SenderState>(sender_entity).unwrap() as *const SenderState as usize,
            sender_address
        );
        assert!(remove(&mut world, policy));
        assert!(remove(&mut world, sender));
        assert!(world.get::<PolicyState>(policy_entity).is_none());
        assert!(world.get::<SenderState>(sender_entity).is_none());
    }
    #[test]
    fn network_policy_retains_successful_edges_before_later_effect_encoding_failure() {
        let (mut world, _race, clock, policy, _sender) = fixture();
        with_params(&mut world, |replay, drivers, modes, kernel| {
            let Owner::Policy(handle) = replay.owners.entries[&policy] else {
                unreachable!()
            };
            let mut state = replay.policies.get_mut(handle.entity).unwrap();
            let mut dependencies = Dependencies {
                world: replay.world,
                entries: &mut replay.owners.entries,
                fleets: &replay.fleets,
                drivers,
                modes,
                kernel,
            };
            state
                .policy
                .command(&mut dependencies, 1, &[clock as f64], "")
                .unwrap();
            state
                .policy
                .command(&mut dependencies, 2, &[], "{\"atMs\":50}")
                .unwrap();
            state
                .policy
                .command(&mut dependencies, 2, &[], "{\"atMs\":\"invalid\"}")
                .unwrap();
            assert_eq!(
                state
                    .policy
                    .command(
                        &mut dependencies,
                        3,
                        &[],
                        "{\"phase\":\"racing\",\"reliable\":true}"
                    )
                    .unwrap_err(),
                "Invalid motion clock"
            );
            let snapshot = state
                .policy
                .command(&mut dependencies, 10, &[], "")
                .unwrap();
            assert_eq!(snapshot["effectSequence"], 1.);
            assert_eq!(snapshot["pendingEffects"], json!([]));
            Ok(())
        })
        .unwrap();
    }
}

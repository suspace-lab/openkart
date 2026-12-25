//! Actual ECS dependencies of a requested simulation phase. The renderer's
//! App.update never runs this system and retries never replay an input request.
use super::*;
use crate::race_ai::AiAccess;
use bevy::ecs::system::{SystemParam, SystemState};
#[derive(SystemParam)]
pub(crate) struct SimulationParams<'w, 's> {
    #[cfg(not(target_arch = "wasm32"))]
    fields: Query<'w, 's, &'static mut grid::RaceField>,
    owners: super::super::DriverParams<'w, 's>,
    kernel: core::KernelParams<'w, 's>,
    modes: crate::race_modes::ModeParams<'w, 's>,
    replay: crate::replay_runtime::ReplayParams<'w, 's>,
}
impl SimulationParams<'_, '_> {
    pub(crate) fn with_driver<T>(
        &mut self,
        session: u32,
        race: u32,
        run: impl FnOnce(
            &mut openkart_simulation::race_driver::DriverKernel<'_, core::KernelParams<'_, '_>>,
        ) -> core::Result<T>,
    ) -> Result<T, RuntimeError> {
        self.owners
            .with_driver(session, race, &mut self.kernel, run)
    }

    pub(crate) fn advance(
        &mut self,
        session: u32,
        race: u32,
        input: &InputFrame,
    ) -> Result<FrameResult, RuntimeError> {
        let entity = self.owners.entity(session, race)?;
        let (_, mut life) = self
            .owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        let mut modes = self.modes.frame();
        #[cfg(not(target_arch = "wasm32"))]
        let mut field = self
            .fields
            .get_mut(entity)
            .map_err(|_| error("Missing race field"))?;
        if life.rule.is_some() {
            let rules = rule_driver::native::Rules {
                modes: &mut modes,
                replay: &mut self.replay,
            };
            #[cfg(not(target_arch = "wasm32"))]
            return field.drive(&mut life, &mut self.kernel, input, rules);
            #[cfg(target_arch = "wasm32")]
            return resident::solo(&mut life, &mut self.kernel, input, rules);
        }
        let rules = resident::trial(|fleet, stage, time, active, half, driver| {
            modes.hook(fleet, stage, time, active, half, driver)
        });
        #[cfg(not(target_arch = "wasm32"))]
        let result = field.drive(&mut life, &mut self.kernel, input, rules);
        #[cfg(target_arch = "wasm32")]
        let result = resident::solo(&mut life, &mut self.kernel, input, rules);
        result.map_err(error)
    }
    pub(crate) fn control(
        &mut self,
        session: u32,
        race: u32,
        control: &ControlFrame,
    ) -> Result<FrameResult, RuntimeError> {
        let entity = self.owners.entity(session, race)?;
        let (_, mut life) = self
            .owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        #[cfg(not(target_arch = "wasm32"))]
        let field_running = {
            let mut field = self
                .fields
                .get_mut(entity)
                .map_err(|_| error("Missing race field"))?;
            let running = field.has_unfinished_field();
            field.control_peers(&mut self.kernel, control, running)?;
            running
        };
        #[cfg(target_arch = "wasm32")]
        let field_running = false;
        let mut modes = self.modes.frame();
        let rules = life.rule.is_some().then_some(rule_driver::native::Rules {
            modes: &mut modes,
            replay: &mut self.replay,
        });
        resident::control(&mut life, &mut self.kernel, control, rules, field_running)
    }
    pub(crate) fn multiplayer(
        &mut self,
        session: u32,
        race: u32,
        input: &InputFrame,
    ) -> Result<MultiplayerReply, RuntimeError> {
        let entity = self.owners.entity(session, race)?;
        let (_, mut life) = self
            .owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        let pairing = life
            .multiplayer
            .as_ref()
            .and_then(|m| m.pairing.as_ref())
            .map(|p| p.config.clone());
        let mut modes = self.modes.frame();
        if let Some(pair) = pairing {
            let mut remote = self.replay.frame(pair.fleet)?;
            modes.with_peer_modes(
                pair.history,
                &pair.giant_handles,
                |modes, history, giants| {
                    let mut frame = crate::race_multiplayer::pairs::Frame {
                        remote: &mut remote,
                        history,
                        giants,
                    };
                    advance_multiplayer(&mut life, &mut self.kernel, modes, input, Some(&mut frame))
                        .map_err(error)
                },
            )
        } else {
            advance_multiplayer(&mut life, &mut self.kernel, &mut modes, input, None).map_err(error)
        }
    }
    pub(crate) fn command_rule(
        &mut self,
        session: u32,
        race: u32,
        command: &serde_json::Value,
    ) -> Result<(FrameResult, serde_json::Value), RuntimeError> {
        let entity = self.owners.entity(session, race)?;
        let (_, mut life) = self
            .owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        let (mut state, driver) = resident::split(&mut life).map_err(error)?;
        let mut driver = driver.with_kernel(&mut self.kernel);
        let mut modes = self.modes.frame();
        rule_driver::native::Rules {
            modes: &mut modes,
            replay: &mut self.replay,
        }
        .command(&mut state, &mut driver, command)
    }
    pub(crate) fn command_multiplayer(
        &mut self,
        session: u32,
        race: u32,
        c: &serde_json::Value,
        magnet_rows: Option<Vec<crate::replay_runtime::MagnetRankRow>>,
    ) -> Result<MultiplayerReply, RuntimeError> {
        let entity = self.owners.entity(session, race)?;
        let (_, mut life) = self
            .owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        let Lifecycle {
            clock, multiplayer, ..
        } = &mut *life;
        let raw = multiplayer
            .as_mut()
            .ok_or_else(|| error("Native multiplayer is unconfigured"))?;
        let mut modes = self.modes.frame();
        let mut multi = raw.with_kernel(&mut self.kernel, &mut modes);
        let time = c["time"].as_f64().unwrap_or(0.);
        let result = (|| -> core::Result<serde_json::Value> {
            let mut value = serde_json::Value::Null;
            match c["op"].as_str().unwrap_or("") {
                "schedule" => multi.schedule(time)?,
                "end" => multi.accept_end(
                    c["finishDeadline"].as_f64(),
                    c["raceOverAt"].as_f64(),
                    c["resultsReady"].as_bool().unwrap_or(false),
                    c["finishWindowActive"].as_bool().unwrap_or(false),
                )?,
                "authoritative-finish" => multi.accept_authoritative_finish(
                    c["elapsedMs"]
                        .as_u64()
                        .ok_or("Invalid authoritative elapsed")?
                        .try_into()
                        .map_err(|_| "Invalid authoritative elapsed")?,
                    time,
                )?,
                "reset" => {
                    value = serde_json::json!(
                        multi.request_reset(c["manual"].as_bool().unwrap_or(true), time)?
                    )
                }
                "cancel" => {
                    multi.driver.cancel(false)?;
                    clock.input.command(3, &[])?;
                }
                "observe" => {}
                "magnet-native-frame" => {
                    clock.input.command(0, &[])?;
                    multi.update_native_magnet(
                        time,
                        magnet_rows.ok_or("Native magnet requires resident fleet rows")?,
                    )?;
                }
                _ => value = multi.command(c)?,
            }
            Ok(value)
        })()
        .map_err(error)?;
        Ok(MultiplayerReply {
            mode: multi.observation(time).map_err(error)?,
            actions: Vec::new(),
            driver: if crate::race_frame::read_only_command(c) {
                multi.driver.read_frame().map_err(error)?
            } else {
                multi.driver.observe_frame().map_err(error)?
            },
            input: clock.input.command(0, &[]).map_err(error)?,
            result,
        })
    }
    pub(crate) fn command_warp(
        &mut self,
        session: u32,
        race: u32,
        c: &serde_json::Value,
    ) -> Result<(FrameResult, serde_json::Value), RuntimeError> {
        let entity = self.owners.entity(session, race)?;
        let (_, mut life) = self
            .owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        let (mut state, driver) = resident::split(&mut life).map_err(error)?;
        let mut driver = driver.with_kernel(&mut self.kernel);
        let value = match c["op"].as_str().unwrap_or("") {
            "configure-warp" => serde_json::Value::Null,
            "warp-actions" => state
                .warp
                .as_mut()
                .ok_or_else(|| error("Native warp is not configured"))?
                .take_actions(),
            "warp-reset" => {
                let warp = state
                    .warp
                    .as_mut()
                    .ok_or_else(|| error("Native warp is not configured"))?;
                warp.reset_native(&mut driver).map_err(error)?;
                serde_json::json!({"state":warp.state})
            }
            _ => crate::race_multiplayer::driver_command_native(&mut driver, None, c)
                .map_err(error)?
                .ok_or_else(|| error("Unregistered native gameplay command"))?,
        };
        let time = c["observationTime"].as_f64().unwrap_or(0.);
        let out = if state.rule.is_some() {
            let mut modes = self.modes.frame();
            rule_driver::native::Rules {
                modes: &mut modes,
                replay: &mut self.replay,
            }
            .result_view(&mut state, &mut driver, time)?
        } else {
            resident::view(state.clock, &mut driver, time, &[]).map_err(error)?
        };
        Ok((out, value))
    }
    pub(crate) fn bound_mode(
        &mut self,
        session: u32,
        race: u32,
        kind: crate::race_modes::BoundModeKind,
        c: &serde_json::Value,
    ) -> Result<
        (
            serde_json::Value,
            serde_json::Value,
            crate::race_multiplayer::mutation::ModeMutation,
        ),
        RuntimeError,
    > {
        let entity = self.owners.entity(session, race)?;
        let (_, mut life) = self
            .owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        if let Some(multi) = life.multiplayer.as_mut() {
            let mut modes = self.modes.frame();
            return multi
                .with_kernel(&mut self.kernel, &mut modes)
                .mode_command(kind, c)
                .map_err(error);
        }
        if kind == crate::race_modes::BoundModeKind::Warp {
            let warp = life
                .warp
                .as_mut()
                .ok_or_else(|| error("Native warp binding is stale"))?;
            let command = openkart_rules::warp::WarpCommand::from_wire(c, warp.state.phase == 0)
                .map_err(|_| error("Native warp alias command rejected"))?;
            let result = serde_json::to_value(warp.state.apply(command))
                .map_err(|_| error("Native warp alias command rejected"))?;
            let state = serde_json::to_value(&warp.state)
                .map_err(|_| error("Native warp observation encoding"))?;
            let mutation = crate::race_multiplayer::mutation::classify(
                kind,
                c["op"].as_str().unwrap_or(""),
                0,
            )
            .ok_or_else(|| error("Unknown warp commit classification"))?;
            return Ok((state, result, mutation));
        }
        Err(error("Native mode binding is stale"))
    }
}
fn advance_multiplayer<K: core::Kernel, A: crate::race_ai::AiAccess>(
    life: &mut Lifecycle,
    kernel: &mut K,
    ai: &mut A,
    input_frame: &InputFrame,
    peer_frame: Option<&mut crate::race_multiplayer::pairs::Frame<'_, '_, '_>>,
) -> Result<MultiplayerReply, &'static str> {
    let Lifecycle {
        clock,
        recording,
        multiplayer,
        ..
    } = life;
    let multi = multiplayer
        .as_mut()
        .ok_or("Native multiplayer is unconfigured")?;
    let mut multi = multi.with_kernel(kernel, ai);
    multi.driver.events.clear();
    multi.driver.acknowledge(input_frame.acknowledged)?;
    if input_frame.cancel {
        resident::cancel(clock, &mut multi.driver, false)?;
    }
    let flag_restarting = multi.flag_restarting(input_frame.now);
    let subdivide = !flag_restarting && multi.can_subdivide_local_frame(input_frame.now);
    let end = core::number_word(input_frame.now);
    let mut timeline =
        super::input_timeline::InputTimeline::new(input_frame, &mut multi.driver, end, subdivide)?;
    let timed = timeline.has_interval();
    while let Some(scheduled) =
        timeline.next(timed, |now| core::number_word(now.min(input_frame.now)))
    {
        if scheduled.advance {
            multi.advance_local_segment(scheduled.at, &clock.input.controls())?;
            timeline.record(&multi.driver);
        }
        if !dispatch_multiplayer_edge(
            &mut multi,
            clock,
            scheduled.edge,
            if timed {
                scheduled.at as f64
            } else {
                input_frame.now
            },
            flag_restarting,
        )? {
            break;
        }
    }
    let racing = multi.life.state == 2 && !input_frame.cancel && !flag_restarting;
    clock.input.auto_boost(&mut multi.driver, racing)?;
    let input = clock.input.command(0, &[])?;
    let actions = multi.update_with_peers(input_frame.now, &input[16..24], peer_frame)?;
    if timed {
        timeline.record(&multi.driver);
        timeline.publish(&mut multi.driver);
    }
    if !timeline.deferred().is_empty() {
        for &edge in timeline.deferred() {
            if !dispatch_multiplayer_edge(&mut multi, clock, edge, input_frame.now, false)? {
                break;
            }
        }
        let input = clock.input.command(0, &[])?;
        multi.driver.input(&input[16..24])?;
    }
    if let Some(recorder) = recording {
        if multi.life.state <= 3 {
            let elapsed = multi.elapsed(input_frame.now) as f64;
            crate::recording::advance(recorder, multi.driver.recording_sample(elapsed)?)?;
        }
    }
    Ok(MultiplayerReply {
        mode: multi.observation(input_frame.now)?,
        actions,
        driver: multi.driver.observe_frame()?,
        input: clock.input.command(0, &[])?,
        result: multi.take_mode_frame(input_frame.now),
    })
}
fn dispatch_multiplayer_edge<K: core::Kernel, A: crate::race_ai::AiAccess>(
    multi: &mut crate::race_multiplayer::DrivingKernel<'_, K, A>,
    clock: &mut Clock,
    edge: crate::race_protocol::InputEdge,
    time: f64,
    flag_restarting: bool,
) -> Result<bool, &'static str> {
    let Some(edge) = super::input_timeline::AcceptedEdge::apply(clock, edge)? else {
        return Ok(false);
    };
    if !flag_restarting {
        for (code, direction, buttons) in edge.commands() {
            multi.apply_driving_command(
                code,
                direction,
                buttons,
                time,
                clock.input.forward_reverse_swapped(),
            )?;
        }
    }
    Ok(true)
}
#[derive(Resource)]
struct Access(SystemState<SimulationParams<'static, 'static>>);
pub(crate) fn initialize(world: &mut World) {
    world.init_resource::<crate::race_modes::ModeOwners>();
    crate::replay_runtime::initialize_fleets(world);
}
pub(super) fn run<T>(
    world: &mut World,
    run: impl FnOnce(&mut SimulationParams<'_, '_>) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    initialize(world);
    if !world.contains_resource::<Access>() {
        let access = SystemState::<SimulationParams>::new(world);
        world.insert_resource(Access(access));
    }
    world.resource_scope(|world, mut access: Mut<Access>| {
        let mut params = access.0.get_mut(world);
        let result = run(&mut params);
        drop(params);
        access.0.apply(world);
        result
    })
}

#[cfg(test)]
mod resident_tests {
    use super::*;
    const RETIRED_COMMANDS: &[&str] = &[
        r#"{"op":"frame-begin","now":0,"cancelled":false,"acknowledgements":0}"#,
        r#"{"op":"driving-command","command":{"kind":"forward-down"},"time":10000}"#,
        r#"{"op":"driving-available","time":10000}"#,
        r#"{"op":"start-booster-window","time":10000}"#,
        r#"{"op":"ai-item"}"#,
        r#"{"op":"ai-local-effects","action":"observe"}"#,
        r#"{"op":"item-authority-configure"}"#,
        r#"{"op":"item-authority"}"#,
        r#"{"op":"item-driver"}"#,
        r#"{"op":"item-contact-state"}"#,
        r#"{"op":"item-slots"}"#,
        r#"{"op":"item-drag"}"#,
        r#"{"op":"item-affect"}"#,
        r#"{"op":"item-pose"}"#,
        r#"{"op":"consume-item"}"#,
        r#"{"op":"grant-booster"}"#,
        r#"{"op":"start-normal-booster"}"#,
        r#"{"op":"play-booster"}"#,
    ];

    fn fixture() -> (World, u32, Entity) {
        let mut world = World::new();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        world.insert_resource(crate::simulation::Owner {
            generation: 7,
            active: true,
            ..Default::default()
        });
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(
                core::batch(&[51], &[1., 2., 0., 0., 0., 0.]).unwrap(),
                vec![0.]
            );
        });
        let driver = core::with_kernel(&mut world, |kernel| {
            Driver::new_with(kernel, &[0.; 38], 0, None)
        })
        .unwrap();
        let race = crate::race_lifecycle::create(&mut world, 7, &[], true).unwrap();
        let entity = crate::race_lifecycle::race_entity(&world, 7, race).unwrap();
        let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
        life.driver = Some(driver);
        life.clock.state[0] = 5.;
        drop(life);
        initialize(&mut world);
        (world, race, entity)
    }
    #[test]
    fn multiplayer_snapshot_is_hot_read_only_and_does_not_drain_driver_events() {
        let (mut world, race, entity) = fixture();
        let driver = world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .driver
            .take()
            .unwrap();
        let multi=core::with_kernel(&mut world, |kernel|crate::race_multiplayer::Driving::new_with(kernel, driver,&serde_json::json!({"capabilities":{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}}))).unwrap();
        world.get_mut::<Lifecycle>(entity).unwrap().multiplayer = Some(multi);
        crate::race_frame::configure(
            &mut world,
            7,
            race,
            r#"{"slotCount":2,"bodyScale":1,"surfaces":[""]}"#,
        )
        .unwrap();
        for command in RETIRED_COMMANDS {
            let err = super::super::command_multiplayer(&mut world, 7, race, command).unwrap_err();
            assert_eq!(
                err.to_string(),
                "Unknown native multiplayer semantic command"
            );
        }
        world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .multiplayer
            .as_mut()
            .unwrap()
            .driver
            .events
            .extend([5., 10., 0., 0., 0., 0.]);
        for _ in 0..2 {
            let source = super::super::command_multiplayer(
                &mut world,
                7,
                race,
                r#"{"op":"observe","time":0}"#,
            )
            .unwrap();
            let reply: serde_json::Value = serde_json::from_str(&source).unwrap();
            assert_eq!(reply["projection"]["kind"], "snapshot");
            assert!(reply["projection"].get("compat").is_none());
            assert_eq!(
                reply["projection"]["events"]["mapEffects"],
                serde_json::json!([])
            );
            assert_eq!(
                world
                    .get::<Lifecycle>(entity)
                    .unwrap()
                    .multiplayer
                    .as_ref()
                    .unwrap()
                    .driver
                    .events
                    .len(),
                6
            );
        }
        let frame = run(&mut world, |params| {
            params.with_driver(7, race, |driver| driver.observe_frame())
        })
        .unwrap();
        let projection =
            crate::race_frame::project_driver(&mut world, 7, race, &frame, 0., 0.).unwrap();
        assert_eq!(
            projection["events"]["mapEffects"],
            serde_json::json!([[5., 10., 0., 0., 0., 0.]])
        );
        core::in_world(&mut world, core::reset);
    }
    #[test]
    fn placement_reads_preserve_commit_events_and_exact_matrix_result() {
        let (mut world, race, entity) = fixture();
        let driver = world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .driver
            .take()
            .unwrap();
        let multi=core::with_kernel(&mut world, |kernel|crate::race_multiplayer::Driving::new_with(kernel, driver,&serde_json::json!({"capabilities":{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}}))).unwrap();
        world.get_mut::<Lifecycle>(entity).unwrap().multiplayer = Some(multi);
        crate::race_frame::configure(
            &mut world,
            7,
            race,
            r#"{"slotCount":2,"bodyScale":1,"surfaces":[""]}"#,
        )
        .unwrap();
        world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .multiplayer
            .as_mut()
            .unwrap()
            .driver
            .events
            .extend([5., 10., 0., 0., 0., 0.]);
        let revision = crate::engine_frame::revision(&world, 7, race).unwrap();
        for _ in 0..3 {
            let source = super::super::command_multiplayer(
                &mut world,
                7,
                race,
                r#"{"op":"map-item-place","anchor":[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16]}"#,
            )
            .unwrap();
            let reply: serde_json::Value = serde_json::from_str(&source).unwrap();
            assert_eq!(reply["projection"]["kind"], "snapshot");
            assert_eq!(
                reply["result"],
                serde_json::json!([
                    1., 3., -2., 4., 5., 7., -6., 8., 9., 11., -10., 12., 13., 15., -14., 16.
                ])
            );
            assert_eq!(
                crate::engine_frame::revision(&world, 7, race).unwrap(),
                revision
            );
            assert_eq!(
                reply["projection"]["events"]["mapEffects"],
                serde_json::json!([])
            );
            assert_eq!(
                world
                    .get::<Lifecycle>(entity)
                    .unwrap()
                    .multiplayer
                    .as_ref()
                    .unwrap()
                    .driver
                    .events
                    .len(),
                6
            );
        }
        let frame = run(&mut world, |params| {
            params.with_driver(7, race, |driver| driver.observe_frame())
        })
        .unwrap();
        let projection =
            crate::race_frame::project_driver(&mut world, 7, race, &frame, 0., 0.).unwrap();
        assert_eq!(
            projection["events"]["mapEffects"],
            serde_json::json!([[5., 10., 0., 0., 0., 0.]])
        );
        let delivered = crate::engine_frame::revision(&world, 7, race).unwrap();
        assert_eq!(delivered.simulation, revision.simulation + 1);
        crate::race_frame::seal_delivery(&mut world, 7, race).unwrap();
        let read = super::super::command_multiplayer(
            &mut world,
            7,
            race,
            r#"{"op":"map-item-place","anchor":[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16]}"#,
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&read).unwrap()["projection"]["kind"],
            "snapshot"
        );
        assert_eq!(
            crate::engine_frame::revision(&world, 7, race).unwrap(),
            delivered
        );
        assert!(!crate::race_frame::acknowledge(
            &mut world,
            7,
            race,
            delivered.generation,
            delivered.simulation + 1,
            true
        ));
        assert!(crate::race_frame::acknowledge(
            &mut world,
            7,
            race,
            delivered.generation,
            delivered.simulation,
            true
        ));
        core::in_world(&mut world, core::reset);
    }
    #[test]
    fn requested_native_observation_keeps_lifecycle_driver_and_clock_resident() {
        let (mut world, race, entity) = fixture();
        let before = {
            let life = world.get::<Lifecycle>(entity).unwrap();
            (
                life as *const Lifecycle as usize,
                &life.clock as *const Clock as usize,
                life.driver.as_ref().unwrap().frame_storage_address() as usize,
            )
        };
        world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .driver
            .as_mut()
            .unwrap()
            .events
            .extend([5., 10., 3., -0., 1., 2.]);
        let mut access = SystemState::<SimulationParams>::new(&mut world);
        for time in [0., 17., 17., 0.] {
            let mut params = access.get_mut(&mut world);
            let out = params
                .control(
                    7,
                    race,
                    &ControlFrame {
                        kind: ControlKind::RestoreObservation,
                        now: time,
                        flag: false,
                        observation_time: time,
                        acknowledged: 0,
                        allow_countdown: false,
                    },
                )
                .unwrap();
            assert_eq!(out.time.to_bits(), time.to_bits());
            assert_eq!(out.life[0], 5.);
            let (_, life) = params.owners.rows.get(entity).unwrap();
            assert_eq!(
                (
                    life as *const Lifecycle as usize,
                    &life.clock as *const Clock as usize,
                    life.driver.as_ref().unwrap().frame_storage_address() as usize
                ),
                before
            );
            assert!(life.driver.as_ref().unwrap().events.is_empty());
            if time == 0. && out.driver.effects.len() == 1 {
                assert_eq!(out.driver.effects[0][3].to_bits(), (-0f64).to_bits());
            }
            drop(params);
            access.apply(&mut world);
        }
        // Paused simulation still executes its actual lifecycle/route/clock
        // phase, but cannot accidentally enter an extra physics step.
        for time in [0., 17., 0.] {
            let mut params = access.get_mut(&mut world);
            let out = params
                .advance(
                    7,
                    race,
                    &InputFrame {
                        now: time,
                        cancel: false,
                        acknowledged: 0,
                        edges: Default::default(),
                    },
                )
                .unwrap();
            assert_eq!(out.life[0], 5.);
            let (_, life) = params.owners.rows.get(entity).unwrap();
            assert_eq!(
                (
                    life as *const Lifecycle as usize,
                    &life.clock as *const Clock as usize,
                    life.driver.as_ref().unwrap().frame_storage_address() as usize
                ),
                before
            );
            drop(params);
            access.apply(&mut world);
        }
        assert!(world.get::<crate::engine_frame::Frame>(entity).is_some());
        core::in_world(&mut world, core::reset);
    }
    #[test]
    fn failed_native_driver_observation_keeps_partial_events_and_the_same_component() {
        let (mut world, race, entity) = fixture();
        let address = world.get::<Lifecycle>(entity).unwrap() as *const Lifecycle as usize;
        {
            let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
            let driver = life.driver.as_mut().unwrap();
            driver.events.push(1.);
            driver.affect_basis = Some([2.; 16]);
        }
        let mut access =
            SystemState::<(crate::race_lifecycle::DriverParams, core::KernelParams)>::new(
                &mut world,
            );
        let (mut owners, mut kernel) = access.get_mut(&mut world);
        let (_, mut life) = owners.rows.get_mut(entity).unwrap();
        let result = resident::control(
            &mut life,
            &mut kernel,
            &ControlFrame {
                kind: ControlKind::RestoreObservation,
                now: 0.,
                flag: false,
                observation_time: 0.,
                acknowledged: 0,
                allow_countdown: false,
            },
            None,
            false,
        );
        assert_eq!(
            result.err().unwrap().to_string(),
            "Invalid native Driver event rows"
        );
        assert_eq!(&*life as *const Lifecycle as usize, address);
        assert_eq!(life.driver.as_ref().unwrap().events.len(), 25);
        assert_eq!(life.clock.state[0], 5.);
        assert_eq!(owners.sessions.indexed_entity(7, race), Some(entity));
        drop((owners, kernel));
        access.apply(&mut world);
        assert_eq!(
            world.get::<Lifecycle>(entity).unwrap() as *const Lifecycle as usize,
            address
        );
        core::in_world(&mut world, core::reset);
    }
    #[test]
    fn multiplayer_start_boost_window_uses_the_scheduled_clock_and_excludes_early_start() {
        let (mut world, _, entity) = fixture();
        let driver = world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .driver
            .take()
            .unwrap();
        for early in [false, true] {
            let mut config = serde_json::json!({
                "capabilities": {"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null},
                "localId": "player"
            });
            if early {
                config["randomAbility"] = serde_json::json!({"draws":{"player":"early-start"}});
            }
            let mut multi = core::with_kernel(&mut world, |kernel| {
                crate::race_multiplayer::Driving::new_with(kernel, driver.clone(), &config)
            })
            .unwrap();
            assert!(!multi.early_booster_window(0.));
            multi.schedule(20_000.75).unwrap();
            let start = multi.start_at();
            assert!(!multi.early_booster_window(start - 101.));
            for time in [start - 100., start, start + 100.9] {
                assert_eq!(multi.early_booster_window(time), !early, "time={time}");
            }
            assert!(!multi.early_booster_window(start + 101.));
        }
        core::in_world(&mut world, core::reset);
    }

    #[test]
    fn multiplayer_advance_fuses_chords_and_gates_post_finish_commands() {
        let (mut world, _race, entity) = fixture();
        let driver = world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .driver
            .take()
            .unwrap();
        let multi = core::with_kernel(&mut world, |kernel| {
            crate::race_multiplayer::Driving::new_with(
            kernel,
                driver,
                &serde_json::json!({"capabilities":{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}}),
            )
        })
        .unwrap();
        world.get_mut::<Lifecycle>(entity).unwrap().multiplayer = Some(multi);

        let mut access = SystemState::<(
            crate::race_lifecycle::DriverParams,
            core::KernelParams,
            crate::race_modes::ModeParams,
        )>::new(&mut world);
        {
            let (mut owners, mut kernel, mut modes) = access.get_mut(&mut world);
            let (_, mut life) = owners.rows.get_mut(entity).unwrap();
            let mut mode_frame = modes.frame();
            let reply = advance_multiplayer(
                &mut life,
                &mut kernel,
                &mut mode_frame,
                &InputFrame::decode(&[100., 0., 0., 0., 1., 4., 1.], true).unwrap(),
                None,
            )
            .unwrap();
            assert_eq!(reply.input[4], 1.);
        }
        access.apply(&mut world);
        let drift_dir =
            core::in_world(&mut world, || core::buffer(1, 0, 0, 227, 1, None)).unwrap()[0];
        assert_eq!(drift_dir, 1.);

        world
            .get_mut::<Lifecycle>(entity)
            .unwrap()
            .multiplayer
            .as_mut()
            .unwrap()
            .life
            .state = 3;
        core::in_world(&mut world, || {
            core::buffer(1, 0, 0, 227, 1, Some(&[0.])).unwrap();
        });
        {
            let (mut owners, mut kernel, mut modes) = access.get_mut(&mut world);
            let (_, mut life) = owners.rows.get_mut(entity).unwrap();
            let mut mode_frame = modes.frame();
            let finished_reply = advance_multiplayer(
                &mut life,
                &mut kernel,
                &mut mode_frame,
                &InputFrame::decode(&[200., 0., 0., 1., 1.], true).unwrap(),
                None,
            )
            .unwrap();
            assert_eq!(finished_reply.input[8], -1.);
        }
        access.apply(&mut world);
        let post_finish_dir =
            core::in_world(&mut world, || core::buffer(1, 0, 0, 227, 1, None)).unwrap()[0];
        assert_eq!(post_finish_dir, 0.);
        core::in_world(&mut world, core::reset);
    }
    #[test]
    fn rule_advance_reorders_without_using_booster_when_throttle_is_released() {
        check_driver_edges(false, [14., 6.]);
    }

    #[test]
    fn rule_advance_consumes_one_booster_with_throttle_held() {
        check_driver_edges(true, [14., -1.]);
    }

    fn configured_rule() -> (World, u32) {
        let (mut world, race, entity) = fixture();
        crate::race_frame::configure(
            &mut world,
            7,
            race,
            r#"{"slotCount":2,"bodyScale":1,"surfaces":[""]}"#,
        )
        .unwrap();
        super::super::configure_capabilities(
            &mut world,
            7,
            race,
            r#"{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}"#,
        )
        .unwrap();
        let rule_handle = crate::race_modes::create(
            &mut world,
            "time-attack-lifecycle",
            r#"{"previousBestMs":null}"#,
        )
        .unwrap();
        super::super::configure_rule(
            &mut world,
            7,
            race,
            &serde_json::json!({
                "handle": rule_handle,
                "config": {},
                "surfaces": [""],
                "deferAdmission": false
            })
            .to_string(),
        )
        .unwrap();
        {
            let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
            let driver = life.driver.as_mut().unwrap();
            driver.set_collision_effect_scale([1.; 3]);
            driver.configure_body_scale(1.).unwrap();
        }
        core::in_world(&mut world, || {
            assert_eq!(core::batch(&[46], &[1., 1., 0.]).unwrap(), vec![0.]);
            // Two slots, team boosters enabled. Words 309 and 310 are durations.
            core::buffer(1, 0, 0, 308, 3, Some(&[2., 1000., 1000.])).unwrap();
            core::buffer(1, 0, 0, 293, 1, Some(&[1.])).unwrap();
            core::buffer(1, 0, 0, 240, 2, Some(&[6., 14.])).unwrap();
            // No previous swap. A zero timestamp would start the 350 ms cooldown.
            core::buffer(1, 0, 0, 117, 1, Some(&[-1.])).unwrap();
        });
        run(&mut world, |params| {
            params.with_driver(7, race, |driver| driver.synchronize_clock(10000., false))
        })
        .unwrap();
        (world, race)
    }

    fn advance_rule(world: &mut World, race: u32, words: &[f64]) -> FrameResult {
        let input = InputFrame::decode(words, false).unwrap();
        run(world, |params| params.advance(7, race, &input)).unwrap()
    }

    fn finish_countdown(world: &mut World, race: u32, countdown: &FrameResult) -> f64 {
        assert_eq!(countdown.life[0], 1.);
        let start = countdown.life[2] - countdown.time;
        // The countdown emits at most one cue per advance.
        for remaining in [6000., 3000., 2000., 1000.] {
            advance_rule(world, race, &[start - remaining, 0., 0.]);
        }
        let racing = advance_rule(world, race, &[start, 0., 0.]);
        assert_eq!(racing.life[0], 2.);
        start
    }

    #[test]
    fn rule_rejects_retired_commands_and_accepts_reset_on_the_input_timeline() {
        let (mut world, race) = configured_rule();
        for command in RETIRED_COMMANDS {
            let err = super::super::command_rule(&mut world, 7, race, command).unwrap_err();
            assert_eq!(err.to_string(), "Unregistered native Rule gameplay command");
        }
        let countdown = advance_rule(&mut world, race, &[0., 0., 0., 11., 1.]);
        assert_eq!(countdown.driver.reset_phase, 0.);
        let start = finish_countdown(&mut world, race, &countdown);
        let reset = advance_rule(
            &mut world,
            race,
            &[start + 16., 0., 0., f64::NEG_INFINITY, 11., 1., start + 8.],
        );
        assert_ne!(reset.driver.reset_phase, 0.);
        core::in_world(&mut world, core::reset);
    }

    fn check_driver_edges(throttle: bool, expected_slots: [f64; 2]) {
        let (mut world, race) = configured_rule();
        let countdown = advance_rule(&mut world, race, &[0., 0., 0.]);
        // Stay outside the start boost window when testing ordinary boosters.
        let at = finish_countdown(&mut world, race, &countdown) + 112.;
        let forward = f64::from(throttle);
        let out = advance_rule(
            &mut world,
            race,
            &[at, 0., 0., 0., 1., 2., forward, 4., 1., 5., 1., 6., 1.],
        );
        assert_eq!(out.input[4], 1.);
        let drift_dir =
            core::in_world(&mut world, || core::buffer(1, 0, 0, 227, 1, None)).unwrap()[0];
        assert_eq!(drift_dir, 1.);
        // Only a held throttle permits the driver to consume the front booster.
        let slots = core::in_world(&mut world, || core::buffer(1, 0, 0, 240, 2, None)).unwrap();
        assert_eq!(slots, expected_slots);

        // A following empty frame must not replay any of the pressed keys.
        advance_rule(&mut world, race, &[at + 16., 0., 0.]);
        let slots = core::in_world(&mut world, || core::buffer(1, 0, 0, 240, 2, None)).unwrap();
        assert_eq!(slots, expected_slots);
        core::in_world(&mut world, core::reset);
    }
}

/// A dedicated solo owner never queries replay fleets, AI or mode entities.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct SoloAccess(
    SystemState<(
        super::super::DriverParams<'static, 'static>,
        core::KernelParams<'static, 'static>,
        Query<'static, 'static, &'static mut grid::RaceField>,
    )>,
);

#[cfg(not(target_arch = "wasm32"))]
impl SoloAccess {
    pub(crate) fn new(world: &mut World) -> Self {
        Self(SystemState::new(world))
    }
    pub(crate) fn advance(
        &mut self,
        world: &mut World,
        session: u32,
        race: u32,
        input: &InputFrame,
        wrong_way: bool,
    ) -> Result<crate::RolloutFrame, RuntimeError> {
        let (mut owners, mut kernel, mut fields) = self.0.get_mut(world);
        let entity = owners.entity(session, race)?;
        let (_, mut life) = owners
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        if !life.is_ordinary_solo() || life.ai.is_some() || life.recording.is_some() {
            return Err(error("Training requires a solo race without recording"));
        }
        let mut field = fields
            .get_mut(entity)
            .map_err(|_| error("Missing race field"))?;
        field.primary_frame().wrong_way = wrong_way;
        field
            .drive(
                &mut life,
                &mut kernel,
                input,
                resident::trial(|_, _, _, _, _, _| Err("Unexpected training fleet")),
            )
            .map_err(error)?;
        Ok(*field.primary_frame())
    }
}

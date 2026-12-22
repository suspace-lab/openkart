//! Resident Story/License phases. All owners are borrowed from explicit
//! mode/replay/physics parameters; Driver and lifecycle never leave their Entity.
use super::super::resident::{self, RaceRules, State, WorldStep};
use super::*;
use crate::lifecycle_rules::{
    CheckpointSurface, DriverStoryFrame, KnockoutRow, LessonDisplay, PursuitFrame, Story,
    StoryFrame,
};
use crate::race_ai::AiAccess;
use crate::race_modes::{LessonAction, LessonObservation, ModeKernel};
use crate::race_multiplayer::item_authority::{
    AuthorityConfig, ItemAuthority, ItemBody, ItemCommandFrame,
};
use crate::story_item_authority::{ItemDriver, LicenseSurfaceInput, StageSurfaceSample};
use openkart_simulation::race_driver::DriverKernel;
fn numerical<T>(run: impl FnOnce() -> Result<T, &'static str>) -> Result<T, RuntimeError> {
    run().map_err(error)
}
fn wire_number(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.
    }
}
pub(crate) struct Rules<'a, 'm, 'w, 's, 'r, 'rs> {
    pub(crate) modes: &'a mut crate::race_modes::ModeFrame<'m, 'w, 's>,
    pub(crate) replay: &'a mut crate::replay_runtime::ReplayParams<'r, 'rs>,
}
impl Rules<'_, '_, '_, '_, '_, '_> {
    fn update_story<K: core::Kernel, R>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        run: impl FnOnce(&mut Story, &mut ModeKernel<'_, '_, '_, '_, K>) -> Result<R, RuntimeError>,
    ) -> Result<R, RuntimeError> {
        let handle = life
            .rule
            .as_ref()
            .ok_or_else(|| error("Missing native race rule"))?
            .config
            .handle;
        let (state, result) = self.modes.with_story_rule(driver.kernel(), handle, run)?;
        state.copy_clock(&mut life.state).map_err(error)?;
        life.rule.as_mut().unwrap().state = Some(state);
        Ok(result)
    }
    fn refresh_story<K: core::Kernel, R>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        run: impl FnOnce(&mut Story) -> Result<R, RuntimeError>,
    ) -> Result<R, RuntimeError> {
        self.update_story(life, driver, |story, context| {
            story.refresh_resident(context)?;
            run(story)
        })
    }
    fn frame<K: core::Kernel>(
        &mut self,
        life: &State<'_>,
        driver: &mut DriverKernel<'_, K>,
        raw: f64,
        input: &[f64],
        sensors: bool,
    ) -> Result<DriverStoryFrame, RuntimeError> {
        let (route, total, body, crashes, speed, left_course) = numerical(|| {
            Ok((
                driver.route()?,
                driver.kernel().buffer(3, 5, 0, 122, 1, None)?[0],
                driver.kernel().buffer(1, 0, 0, 0, 3, None)?,
                driver.kernel().buffer(1, 0, 0, 49, 1, None)?[0],
                driver.kernel().buffer(1, 0, 0, 84, 1, None)?[0],
                driver.kernel().physics(|phase| Ok(phase.left_course()))?,
            ))
        })?;
        let number = |value: f64| value.is_finite().then_some(value);
        let observed_lap = number(route[1]);
        let mut result = DriverStoryFrame {
            timing: StoryFrame {
                raw_now: number(raw).unwrap_or(0.),
                progress: observed_lap.unwrap_or(0.),
                lap: observed_lap.unwrap_or(0.),
                threshold: number(total).unwrap_or(0.),
                laps: number(total).unwrap_or(0.),
                crash_count: number(crashes),
            },
            observed_lap,
            observation: LessonObservation::from_driver(
                left_course,
                input[0] > 0.,
                input[1] > 0.,
                speed,
                input[2],
            ),
            speed_booster_used: numerical(|| driver.has_used_speed_booster())?,
            knockout: None,
            pursuit: None,
        };
        let rule = life.rule.as_ref().unwrap();
        if sensors && rule.bindings.knockout != 0 {
            if rule.config.ghosts.is_empty() {
                return Err(error("Native knockout has no bound replay routes"));
            }
            let mut rows = vec![];
            for ghost in &rule.config.ghosts {
                let state = self
                    .replay
                    .route_state(ghost.handle, driver.kernel())
                    .ok_or_else(|| error("Native knockout route missing"))?;
                rows.push((ghost.id, state[1], state[4]));
            }
            rows.push((0, route[1], route[4]));
            let state = rule.state.as_ref();
            let ranked = crate::replay_runtime::rank_rows(
                &rows
                    .iter()
                    .filter(|(id, _, _)| !state.is_some_and(|state| state.retired(*id)))
                    .map(|(id, _, distance)| (*id, 0., *distance))
                    .collect::<Vec<_>>(),
            );
            result.knockout = Some(
                rows.iter()
                    .map(|(id, lap, _)| KnockoutRow {
                        id: Some(f64::from(*id)),
                        lap: number(*lap),
                        rank: Some(f64::from(
                            ranked
                                .iter()
                                .find(|row| row.0 == *id)
                                .map_or(0, |row| row.2 - 1),
                        )),
                    })
                    .collect(),
            );
        }
        if sensors && rule.bindings.pursuit != 0 {
            let handle = rule
                .config
                .pursuit_ghost
                .ok_or_else(|| error("Native pursuit replay binding missing"))?;
            let effective = life.effective(core::number_word(raw));
            let base = life
                .word(2)
                .wrapping_sub(rule.bindings.offset as i32 as u32);
            self.replay.advance_route(
                handle,
                effective.wrapping_sub(base).wrapping_add(7000) as f64,
                driver.kernel(),
            )?;
            let state = self
                .replay
                .route_state(handle, driver.kernel())
                .ok_or_else(|| error("Native pursuit route missing"))?;
            let opponent = self
                .replay
                .route_pose(handle)
                .ok_or_else(|| error("Native pursuit pose missing"))?;
            let ranks = crate::replay_runtime::rank_rows(&[(1, 0., state[4]), (0, 0., route[4])]);
            result.pursuit = Some(PursuitFrame {
                local_rank: ranks.iter().find(|row| row.0 == 0).unwrap().2 - 1,
                local_finished: route[1] > total,
                opponent_finished: state[1] > total,
                opponent_valid: true,
                collision_count: 0,
                local_position: [body[0], -body[2], body[1]],
                opponent_position: [opponent[0], -opponent[2], opponent[1]],
            });
        }
        Ok(result)
    }
    fn actions<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        list: Vec<StoryAction>,
    ) -> Result<(), RuntimeError> {
        for action in list {
            match &action {
                StoryAction::ReadyCamera => driver.camera_mode = 0,
                StoryAction::SwitchDriveCamera => driver.camera_mode = 1,
                StoryAction::SwitchSurroundCamera => driver.camera_mode = 2,
                StoryAction::ReleaseRace { start_at_ms } => numerical(|| {
                    driver.motion_lock(false)?;
                    if let Some(ai) = life.ai.as_mut() {
                        let start = start_at_ms
                            .is_finite()
                            .then_some(*start_at_ms)
                            .ok_or("Invalid start action")?;
                        ai.schedule_start(start as u32)?;
                    }
                    Ok(())
                })?,
                StoryAction::Finish { .. } => {
                    numerical(|| driver.motion_lock(true))?;
                    let won = life
                        .rule
                        .as_ref()
                        .unwrap()
                        .state
                        .as_ref()
                        .and_then(|state| state.passed)
                        == Some(true);
                    driver.finish_motion = if won { 12 } else { 13 };
                    self.refresh_story(life, driver, Story::accept_story)?;
                }
                StoryAction::LicenseLesson {
                    effect:
                        LessonDisplay::Lock {
                            action: LessonAction::SetMotionLock { locked },
                            ..
                        },
                } => {
                    numerical(|| driver.motion_lock(*locked))?;
                    // The resident Driver consumes the instruction. Host
                    // notifications carry presentation work only.
                    continue;
                }
                _ => {}
            }
            life.rule.as_mut().unwrap().actions.push(action);
        }
        Ok(())
    }
    pub(crate) fn result_view<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
    ) -> Result<FrameResult, RuntimeError> {
        self.result_view_kind(life, driver, time, false)
    }
    fn result_view_kind<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
        read_only: bool,
    ) -> Result<FrameResult, RuntimeError> {
        let mut out = numerical(|| {
            if read_only {
                resident::read_view(life.clock, driver, time)
            } else {
                resident::view(life.clock, driver, time, &[])
            }
        })?;
        let observed_epoch = self.refresh_story(life, driver, |story| Ok(story.elapsed_epoch()))?;
        out.life = life.state;
        let epoch = observed_epoch.map(f64::from).unwrap_or(life.state[2]);
        out.elapsed = if life.state[3] != 0. {
            life.state[4]
        } else if life.word(0) == 1 && observed_epoch.is_none() {
            0.
        } else {
            (time - epoch).max(0.)
        };
        Ok(out)
    }
    fn step_clock<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        input: &InputFrame,
    ) -> Result<WorldStep, RuntimeError> {
        if let Some(pending) = life.rule.as_ref().unwrap().pending_frame.as_ref() {
            return Ok(WorldStep {
                raw: pending.raw,
                effective: pending.time,
                origin: life.origin,
                countdown: None,
            });
        }
        if !life.rule.as_ref().unwrap().admitted {
            return Err(error("Native Rule dispatchers are not admitted"));
        }
        let bindings = self.refresh_story(life, driver, |story| Ok(story.driver_bindings()))?;
        let rule = life.rule.as_mut().unwrap();
        rule.bindings = bindings;
        rule.actions.clear();
        let raw = life.execute(10, &[input.now, 1.])?.0;
        let effective =
            self.refresh_story(life, driver, |story| story.effective_time(wire_number(raw)))?;
        if !effective.is_finite() {
            return Err(error("Native rule effective clock missing"));
        }
        Ok(WorldStep {
            raw,
            effective,
            origin: life.origin,
            countdown: None,
        })
    }

    fn begin_frame<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        input_frame: &InputFrame,
        step: &WorldStep,
        timed: bool,
    ) -> Result<PreparedFrame, RuntimeError> {
        let raw = step.raw;
        let time = step.effective;
        PreparedFrame::start(driver, input_frame, time, timed)?;
        let previous_phase = life.word(0);
        let input = life.input.controls();
        let before = self.frame(life, driver, raw, &input, false)?;
        let deferred = life.word(0) == 2;
        let before_lap = before.observed_lap;
        if !deferred {
            let emitted = self.update_story(life, driver, |story, context| {
                story.step_resident(context, before, true)
            })?;
            self.actions(life, driver, emitted)?;
        }
        let frame = PreparedFrame {
            raw,
            time,
            before_lap,
            deferred,
            cancel: input_frame.cancel,
            timed,
            dispatched_driving_command: false,
        };
        frame.ready(life.clock, driver, previous_phase)?;
        Ok(frame)
    }

    pub(crate) fn pause<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        raw: f64,
        control: &ControlFrame,
    ) -> Result<(), RuntimeError> {
        let emitted = self.refresh_story(life, driver, |story| {
            story.pause_story(wire_number(raw), control.allow_countdown)
        })?;
        if !emitted.is_empty() {
            resident::cancel(life.clock, driver, control.flag)?;
            self.actions(life, driver, emitted)?;
        }
        Ok(())
    }
    pub(crate) fn restart<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
    ) -> Result<(), RuntimeError> {
        let rule = life.rule.as_mut().unwrap();
        let scenario_id = rule.bindings.ai as u32;
        if scenario_id != 0 {
            rule.scenario = Some(self.modes.restart_scenario(scenario_id, driver.kernel())?);
        }
        let emitted = self.refresh_story(life, driver, Story::reset_story)?;
        self.actions(life, driver, emitted)
    }
    pub(crate) fn command<K: core::Kernel>(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        command: &Value,
        item_participants: &ItemParticipants,
    ) -> Result<(FrameResult, Value), RuntimeError> {
        if life.rule.is_none() {
            return Err(error("Native rule is not configured"));
        }
        let input = life.input.command(0, &[]).map_err(error)?;
        let op = command["op"]
            .as_str()
            .ok_or_else(|| error("Missing native gameplay command"))?;
        let mut value = Value::Null;
        match op {
            "frame-begin" => {
                if life.rule.as_ref().unwrap().pending_frame.is_some() {
                    return Err(error("Native item frame already pending"));
                }
                let now = command["now"]
                    .as_f64()
                    .ok_or_else(|| error("Native frame time missing"))?;
                let ack = command["acknowledgements"]
                    .as_u64()
                    .filter(|v| *v <= 63)
                    .ok_or_else(|| error("Invalid native frame acknowledgement"))?;
                let input = InputFrame {
                    now,
                    cancel: command["cancelled"].as_bool().unwrap_or(false),
                    acknowledged: ack as u32,
                    edges: Default::default(),
                };
                let sample = self.step_clock(life, driver, &input)?;
                let prepared = self.begin_frame(
                    life,
                    driver,
                    &input,
                    &sample,
                    command["timedInput"].as_bool().unwrap_or(false),
                )?;
                value = json!({"time":prepared.time,"active":![4,5].contains(&life.word(0))});
                life.rule.as_mut().unwrap().pending_frame = Some(prepared);
            }
            "item-authority-configure" => {
                let rule = life.rule.as_mut().unwrap();
                if rule.item_authority.is_some() {
                    return Err(error("Native item authority already configured"));
                }
                let config = AuthorityConfig::from_wire(&command["config"]).map_err(error)?;
                rule.item_authority = Some(ItemAuthority::from_config(config).map_err(error)?);
            }
            "item-authority" => {
                let phase = life.word(0);
                numerical(|| {
                    let words = driver.kernel().buffer(1, 0, 0, 0, 18, None)?;
                    let body = ItemBody::from_words(&words);
                    let owner = life
                        .rule
                        .as_mut()
                        .unwrap()
                        .item_authority
                        .as_mut()
                        .ok_or("Native item authority missing")?;
                    let request = owner.decode_command(command, &item_participants.poses)?;

                    value = owner.apply_request(
                        request,
                        driver,
                        ItemCommandFrame {
                            input: &input[16..24],
                            phase,
                            body,
                            poses: &item_participants.poses,
                            peers: &item_participants.peers,
                            number_hypot3: crate::race_transfer::number_hypot3,
                        },
                        |reply| {
                            serde_json::to_value(reply)
                                .map_err(|_| "Invalid native item authority reply")
                        },
                    )?;
                    if crate::race_frame::read_only_command(command) {
                        return Ok(());
                    }
                    let mut mode = driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
                    mode[0] = 1.;
                    mode[10] = 0.;
                    if let Some(target) = owner.target_position(&item_participants.peers) {
                        mode[10] = 1.;
                        mode[11..14].copy_from_slice(&target);
                    }
                    driver.kernel().buffer(1, 4, 0, 0, 64, Some(&mode))?;
                    Ok(())
                })?;
            }
            "item-driver" => numerical(|| {
                let mut mode = driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
                mode[0] = 1.;
                mode[20] = command["itemRace"].as_bool().unwrap_or(false) as u8 as f64;
                driver.kernel().buffer(1, 4, 0, 0, 64, Some(&mode))?;
                Ok(())
            })?,
            "driving-command" => {
                if let Some(pending) = life.rule.as_mut().unwrap().pending_frame.as_mut() {
                    pending.dispatched_driving_command = true;
                }
                let kind = command["command"]["kind"].as_str().unwrap_or("");
                let code = match kind {
                    "drift-start" => 0,
                    "drift-stop" => 1,
                    "forward-down" => 2,
                    "forward-up" => 3,
                    "reverse-down" => 4,
                    "reverse-up" => 5,
                    "use-item-or-booster" => 6,
                    "reorder-items" => 7,
                    "reset" => 8,
                    "instant-acceleration" => 9,
                    _ => 10,
                };
                let time = life
                    .rule
                    .as_ref()
                    .unwrap()
                    .pending_frame
                    .as_ref()
                    .map_or(command["time"].as_f64().unwrap_or(0.), |p| p.time);
                let window = self.refresh_story(life, driver, |story| {
                    story.booster_window(wire_number(time))
                })?;
                let requested = numerical(|| {
                    driver.driving_command(
                        code,
                        command["command"]["direction"].as_f64().unwrap_or(0.),
                        &input[16..24],
                        window,
                        life.input.forward_reverse_swapped(),
                    )
                })?;
                if requested {
                    resident::reset(life, driver, true, &mut Vec::new())?;
                }
            }
            _ => {
                value = numerical(|| {
                    crate::race_multiplayer::driver_command_native(
                        driver,
                        None,
                        &command,
                        &input[16..24],
                    )
                })?
                .ok_or_else(|| error("Unregistered native Rule gameplay command"))?
            }
        }
        let time = life
            .rule
            .as_ref()
            .unwrap()
            .pending_frame
            .as_ref()
            .map_or(command["observationTime"].as_f64().unwrap_or(0.), |p| {
                p.time
            });
        Ok((
            self.result_view_kind(
                life,
                driver,
                time,
                crate::race_frame::read_only_command(command),
            )?,
            value,
        ))
    }
}

type Surface = (
    f64,
    openkart_simulation::race_driver::RouteEvent,
    f64,
    f64,
    Vec<f64>,
);

impl<K: core::Kernel> RaceRules<K> for Rules<'_, '_, '_, '_, '_, '_> {
    type Error = RuntimeError;
    type Events = Vec<Surface>;
    // A time limit, lesson or pursuit can finish without a physical gate.
    const GATE_FINISH: bool = false;
    const OBSERVE_BEFORE_RECORDING: bool = false;
    fn sample(
        &mut self,
        life: &mut Lifecycle,
        kernel: &mut K,
        input: &InputFrame,
    ) -> Result<WorldStep, RuntimeError> {
        let (mut life, driver) = resident::split(life)?;
        self.step_clock(&mut life, &mut driver.with_kernel(kernel), input)
    }
    fn prepare(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        input_frame: &InputFrame,
        step: &WorldStep,
        _: &mut Vec<[f64; 5]>,
    ) -> Result<PreparedFrame, RuntimeError> {
        let pending = life
            .rule
            .as_mut()
            .ok_or("Missing rule binding for this driver")?
            .pending_frame
            .take();
        if pending
            .as_ref()
            .is_some_and(|frame| frame.dispatched_driving_command)
            && !input_frame.edges.is_empty()
        {
            return Err(error("Prepared native frame cannot repeat input edges"));
        }
        if let Some(frame) = pending {
            Ok(frame)
        } else {
            self.begin_frame(
                life,
                driver,
                input_frame,
                step,
                input_frame.has_timed_edges(),
            )
        }
    }
    fn prepare_input(
        &mut self,
        life: &mut State<'_>,
        input_frame: &InputFrame,
        prepared: &PreparedFrame,
    ) -> Result<bool, RuntimeError> {
        let time = prepared.time;
        if !prepared.dispatched_driving_command {
            if let Some(auth) = life.rule.as_mut().unwrap().item_authority.as_mut() {
                auth.advance_input_edges(&input_frame.edges, time);
            }
        }
        let host_item_commands = life
            .rule
            .as_ref()
            .unwrap()
            .item_authority
            .as_ref()
            .is_some_and(|auth| !auth.effects_only());
        let scenario_id = life.rule.as_ref().unwrap().bindings.ai as u32;
        if scenario_id != 0 {
            self.modes.validate_scenario(scenario_id)?;
        }
        let coins_id = life.rule.as_ref().unwrap().bindings.coins as u32;
        if coins_id != 0 {
            self.modes.validate_coins(coins_id)?;
        }
        Ok(host_item_commands)
    }
    fn booster_window(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
    ) -> Result<bool, RuntimeError> {
        self.refresh_story(life, driver, |story| story.booster_window(time))
    }
    fn judge(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        prepared: &PreparedFrame,
        input: &[f64],
        events: Vec<Surface>,
        _: &mut Vec<[f64; 5]>,
    ) -> Result<(), RuntimeError> {
        let raw = prepared.raw;
        let deferred = prepared.deferred;
        let scenario_id = life.rule.as_ref().unwrap().bindings.ai as u32;
        if scenario_id != 0 {
            let observed = self
                .modes
                .scenario_observation(scenario_id, driver.kernel());
            life.rule.as_mut().unwrap().scenario = Some(observed?);
        }
        let checkpoint = life.rule.as_ref().unwrap().bindings.checkpoint as u32;
        let phase = life.word(0);
        for (event_time, event, lap, speed, point) in events {
            let authority = life.rule.as_ref().unwrap().bindings.item_authority as u32;
            if authority != 0 {
                let input = LicenseSurfaceInput {
                    tag: &event.tag,
                    phase,
                    position: [point[0], -point[2], point[1]],
                    stage: StageSurfaceSample {
                        at: event_time,
                        start_position: driver.initial_position(),
                    },
                    driver: ItemDriver {
                        interaction: driver.interaction,
                        scales: driver.collision_scale(),
                    },
                };
                let events = self
                    .modes
                    .license_item_surface(driver.kernel(), authority, input)?;
                life.rule.as_mut().unwrap().service_events.extend(events);
            }
            if checkpoint != 0 && event.tag.starts_with("checkPoint") {
                let elapsed = if life.state[3] != 0. {
                    life.state[4]
                } else {
                    (event_time - life.state[2]).max(0.)
                };
                self.modes.checkpoint_surface(
                    checkpoint,
                    CheckpointSurface {
                        tag: &event.tag,
                        lap: if life.word(0) == 2 {
                            wire_number(lap)
                        } else {
                            -1.
                        },
                        speed: speed.is_finite().then_some(speed),
                        elapsed: elapsed.is_finite().then_some(elapsed),
                    },
                )?;
            }
            if event.tag.starts_with("event:") {
                self.refresh_story(life, driver, |story| story.surface(&event.tag))?;
            }
        }
        let after = self.frame(life, driver, raw, input, deferred)?;
        if life.word(0) == 2 || after.observed_lap != prepared.before_lap {
            let emitted = self.update_story(life, driver, |story, context| {
                story.step_resident(context, after, false)
            })?;
            self.actions(life, driver, emitted)?;
        }
        Ok(())
    }
    fn result(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
        _: &[[f64; 5]],
    ) -> Result<FrameResult, RuntimeError> {
        self.result_view(life, driver, time)
    }
    fn segment(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
        input: &[f64],
        events: &mut Vec<Surface>,
    ) -> core::Result<()> {
        let scenario_id = life.rule.as_ref().unwrap().bindings.ai as u32;
        let coins_id = life.rule.as_ref().unwrap().bindings.coins as u32;
        let phase = life.word(0);
        let base = life.word(2);
        let passed = life
            .rule
            .as_ref()
            .unwrap()
            .state
            .as_ref()
            .and_then(|state| state.passed);
        let finished = life.state[3] != 0.;
        let ai = &mut life.ai;
        let warp = &mut life.warp;
        let mode_access = std::cell::RefCell::new(&mut *self.modes);
        driver.coordinator_with_handlers(
            time,
            input,
            |stage, driver| {
                if scenario_id != 0 {
                    mode_access.borrow_mut().scenario_hook_kernel(
                        scenario_id,
                        stage,
                        time as u32,
                        base,
                        phase,
                        passed,
                        driver,
                    )?;
                }
                if let Some(ai) = ai.as_mut() {
                    resident::fleet_hook(
                        ai,
                        stage,
                        time,
                        driver,
                        |ai, stage, time, active, half, driver| {
                            mode_access
                                .borrow_mut()
                                .hook(ai, stage, time, active, half, driver)
                        },
                    )?;
                }
                Ok(())
            },
            |event, driver| {
                if let Some(warp) = warp.as_mut() {
                    warp.surface_native(event, driver, time, finished)?;
                }
                if scenario_id != 0 {
                    mode_access.borrow_mut().scenario_surface_kernel(
                        scenario_id,
                        &event.tag,
                        time as u32,
                    )?;
                }
                events.push((
                    time,
                    event.clone(),
                    driver.route()?[1],
                    driver.kernel().buffer(1, 0, 0, 89, 1, None)?[0],
                    driver.kernel().buffer(1, 0, 0, 0, 3, None)?,
                ));
                Ok(())
            },
            |_| Ok(()),
            |stage, driver| {
                if coins_id != 0 {
                    mode_access.borrow_mut().coins_hook_kernel(
                        coins_id,
                        stage,
                        time as u32,
                        phase,
                        driver,
                    )?;
                }
                Ok(())
            },
        )
    }
}

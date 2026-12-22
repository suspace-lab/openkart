//! A single driver step for ordinary races and scripted objectives. Clock, Driver, AI, warp and
//! recorder fields stay in their owning ECS component for the complete phase.
use super::{
    input_timeline::{AcceptedEdge, InputTimeline},
    *,
};
use openkart_simulation::race_driver::DriverKernel;
/// Disjoint references to the resident session fields used by rule phases.
/// The Driver reference is returned separately, so numerical work never removes
/// either the lifecycle component or its Driver to satisfy a World borrow.
pub(super) struct State<'a> {
    pub clock: &'a mut Clock,
    pub ai: &'a mut Option<crate::race_ai::Fleet>,
    pub rule: &'a mut Option<RuleBinding>,
    pub warp: &'a mut Option<SessionWarp>,
    pub recording: &'a mut Option<crate::recording::BoundRecorder>,
}
impl std::ops::Deref for State<'_> {
    type Target = Clock;
    fn deref(&self) -> &Clock {
        self.clock
    }
}
impl std::ops::DerefMut for State<'_> {
    fn deref_mut(&mut self) -> &mut Clock {
        self.clock
    }
}
pub(super) fn split(life: &mut Lifecycle) -> Result<(State<'_>, &mut Driver), &'static str> {
    let Lifecycle {
        clock,
        driver,
        recording,
        ai,
        rule,
        warp,
        ..
    } = life;
    let driver = driver.as_mut().ok_or("Native race is unconfigured")?;
    Ok((
        State {
            clock,
            ai,
            rule,
            warp,
            recording,
        },
        driver,
    ))
}
fn emit_actions<K: core::Kernel>(
    life: &mut Clock,
    ai: &mut Option<crate::race_ai::Fleet>,
    driver: &mut DriverKernel<'_, K>,
    rows: &[[f64; 5]],
    actions: &mut Vec<[f64; 5]>,
) -> Result<(), &'static str> {
    for action in rows {
        match action[0] as u32 {
            1 => driver.camera_mode = 0,
            5 => driver.camera_mode = 1,
            6 => {
                driver.motion_lock(false)?;
                if let Some(ai) = ai.as_mut() {
                    ai.schedule_start(action[1] as u32)?;
                }
            }
            8 => {
                driver.motion_lock(true)?;
                driver.finish_motion = life.finish_outcome().rider_motion();
                life.command(5, &[])?;
            }
            9 => driver.camera_mode = 2,
            _ => {}
        }
        actions.push(*action);
    }
    Ok(())
}
pub(super) fn reset<K: core::Kernel>(
    life: &mut State<'_>,
    driver: &mut DriverKernel<'_, K>,
    manual: bool,
    actions: &mut Vec<[f64; 5]>,
) -> Result<(), &'static str> {
    if life.word(0) == 2 && life.word(3) == 0 && driver.request_reset(manual)? {
        if let Some(rule) = life.rule.as_mut() {
            rule.note_reset();
        } else {
            actions.push([17., 0., 0., 0., 0.]);
        }
    }
    Ok(())
}
pub(super) fn view<K: core::Kernel>(
    life: &mut Clock,
    driver: &mut DriverKernel<'_, K>,
    time: f64,
    actions: &[[f64; 5]],
) -> Result<FrameResult, &'static str> {
    view_with_consumption(life, driver, time, actions, true)
}
pub(super) fn read_view<K: core::Kernel>(
    life: &mut Clock,
    driver: &mut DriverKernel<'_, K>,
    time: f64,
) -> Result<FrameResult, &'static str> {
    view_with_consumption(life, driver, time, &[], false)
}
fn view_with_consumption<K: core::Kernel>(
    life: &mut Clock,
    driver: &mut DriverKernel<'_, K>,
    time: f64,
    actions: &[[f64; 5]],
    consume: bool,
) -> Result<FrameResult, &'static str> {
    let input = life.input.snapshot();
    let driver = if consume {
        driver.observe_frame()?
    } else {
        driver.read_frame()?
    };
    // Elapsed evaluation remains after the consuming Driver observation.
    let elapsed = life.execute(12, &[time])?.0;
    Ok(FrameResult {
        time,
        origin: life.origin,
        low_speed: life.low_speed,
        life: life.state,
        input,
        elapsed,
        actions: actions.to_vec(),
        driver,
    })
}
/// One clock sample for a complete grid. Countdown actions are evaluated once
/// and applied to each car (including the motion unlock on GO).
pub(super) struct WorldStep {
    pub(super) raw: f64,
    pub(super) effective: f64,
    pub(super) origin: Option<f64>,
    pub(super) countdown: Option<(u32, [f64; 3], Vec<[f64; 5]>)>,
}

impl WorldStep {
    pub(super) fn sample(clock: &mut Clock, now: f64) -> core::Result<Self> {
        let raw = clock.execute(10, &[now, 1.])?.0;
        let effective = clock.execute(4, &[raw])?.0;
        let previous = clock.word(0);
        let countdown = if previous <= 1 {
            let actions = clock.execute(2, &[raw, 0., 0., 0., 0.])?.1;
            Some((
                previous,
                [clock.state[0], clock.state[1], clock.state[2]],
                actions,
            ))
        } else {
            None
        };
        Ok(Self {
            raw,
            effective,
            origin: clock.origin,
            countdown,
        })
    }
}

/// The race controls the order of the frame. A rule supplies its own clock
/// projection, judgement, surface listeners and presentation result.
pub(super) trait RaceRules<K: core::Kernel> {
    type Error: From<&'static str>;
    type Events: Default;
    const GATE_FINISH: bool;
    const OBSERVE_BEFORE_RECORDING: bool;
    fn sample(
        &mut self,
        life: &mut Lifecycle,
        kernel: &mut K,
        input: &InputFrame,
    ) -> Result<WorldStep, Self::Error>;
    fn prepare(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        input: &InputFrame,
        step: &WorldStep,
        actions: &mut Vec<[f64; 5]>,
    ) -> Result<PreparedFrame, Self::Error>;
    fn prepare_input(
        &mut self,
        _life: &mut State<'_>,
        _input: &InputFrame,
        _frame: &PreparedFrame,
    ) -> Result<bool, Self::Error> {
        Ok(false)
    }
    fn booster_window(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
    ) -> Result<bool, Self::Error>;
    fn segment(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
        input: &[f64],
        events: &mut Self::Events,
    ) -> core::Result<()>;
    fn judge(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        frame: &PreparedFrame,
        input: &[f64],
        events: Self::Events,
        actions: &mut Vec<[f64; 5]>,
    ) -> Result<(), Self::Error>;
    fn result(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
        actions: &[[f64; 5]],
    ) -> Result<FrameResult, Self::Error>;
}

#[derive(Clone)]
pub(super) struct PreparedFrame {
    pub(super) raw: f64,
    pub(super) time: f64,
    pub(super) before_lap: Option<f64>,
    pub(super) deferred: bool,
    pub(super) cancel: bool,
    pub(super) timed: bool,
    pub(super) dispatched_driving_command: bool,
}

impl PreparedFrame {
    pub(super) fn start<K: core::Kernel>(
        driver: &mut DriverKernel<'_, K>,
        input: &InputFrame,
        time: f64,
        timed: bool,
    ) -> core::Result<()> {
        driver.events.clear();
        driver.gauge_full = false;
        driver.acknowledge(input.acknowledged)?;
        if !timed {
            driver.update_moving_roads(time)?;
        }
        Ok(())
    }
    pub(super) fn ready<K: core::Kernel>(
        &self,
        clock: &mut Clock,
        driver: &mut DriverKernel<'_, K>,
        previous: u32,
    ) -> core::Result<()> {
        if self.cancel {
            cancel(clock, driver, clock.word(0) == 5)?;
        }
        if self.timed && previous == 1 && clock.word(0) == 2 {
            let start = clock.word(2).min(self.time as u32);
            if driver.input_interval_start(self.time as u32)? < start {
                driver.synchronize_clock(start as f64, true)?;
            }
        }
        if !self.timed && !matches!(clock.word(0), 4 | 5) {
            driver.reset_tick(self.time)?;
        }
        Ok(())
    }
}

pub(super) struct TimeTrial<F>(F);
pub(super) fn trial<K: core::Kernel, F>(hook: F) -> TimeTrial<F>
where
    F: FnMut(
        &mut crate::race_ai::Fleet,
        u32,
        u32,
        bool,
        [f64; 2],
        &mut DriverKernel<'_, K>,
    ) -> core::Result<()>,
{
    TimeTrial(hook)
}
impl<K: core::Kernel, F> RaceRules<K> for TimeTrial<F>
where
    F: FnMut(
        &mut crate::race_ai::Fleet,
        u32,
        u32,
        bool,
        [f64; 2],
        &mut DriverKernel<'_, K>,
    ) -> core::Result<()>,
{
    type Error = &'static str;
    type Events = ();
    const GATE_FINISH: bool = true;
    const OBSERVE_BEFORE_RECORDING: bool = true;
    fn sample(
        &mut self,
        life: &mut Lifecycle,
        _: &mut K,
        input: &InputFrame,
    ) -> core::Result<WorldStep> {
        WorldStep::sample(&mut life.clock, input.now)
    }
    fn prepare(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        input: &InputFrame,
        shared: &WorldStep,
        actions: &mut Vec<[f64; 5]>,
    ) -> core::Result<PreparedFrame> {
        let clock = &mut life.clock;
        clock.origin = shared.origin;
        let time = shared.effective;
        let timed = input.has_timed_edges();
        PreparedFrame::start(driver, input, time, timed)?;
        let (lap, total) = driver.lap_progress()?;
        let previous_phase;
        if let Some((prior, state, frame)) = shared.countdown.as_ref() {
            previous_phase = *prior;
            clock.state[..3].copy_from_slice(state);
            emit_actions(clock, life.ai, driver, frame, actions)?;
        } else {
            previous_phase = clock.word(0);
            let (_, frame) = clock.execute(2, &[shared.raw, lap, lap, total, total])?;
            emit_actions(clock, life.ai, driver, &frame, actions)?;
        }
        let frame = PreparedFrame {
            raw: shared.raw,
            time,
            before_lap: Some(lap),
            deferred: false,
            cancel: input.cancel,
            timed,
            dispatched_driving_command: false,
        };
        frame.ready(clock, driver, previous_phase)?;
        Ok(frame)
    }
    fn booster_window(
        &mut self,
        life: &mut State<'_>,
        _: &mut DriverKernel<'_, K>,
        time: f64,
    ) -> core::Result<bool> {
        Ok(life.execute(6, &[time])?.0 != 0.)
    }
    fn segment(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
        input: &[f64],
        _: &mut (),
    ) -> core::Result<()> {
        let finished = life.state[3] != 0.;
        let local_finish = finished.then_some(core::number_word(life.state[4]));
        let ai = &mut life.ai;
        let warp = &mut life.warp;
        driver.coordinator_with_surfaces(
            time,
            input,
            |stage, driver| {
                if let Some(ai) = ai.as_mut() {
                    ai.set_local_finish(local_finish);
                    fleet_hook(ai, stage, time, driver, &mut self.0)?;
                }
                Ok(())
            },
            |event, driver| {
                if let Some(warp) = warp.as_mut() {
                    warp.surface_native(event, driver, time, finished)?;
                }
                Ok(())
            },
        )
    }
    fn judge(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        prepared: &PreparedFrame,
        _: &[f64],
        _: (),
        actions: &mut Vec<[f64; 5]>,
    ) -> core::Result<()> {
        let (after, total) = driver.lap_progress()?;
        if Some(after) != prepared.before_lap {
            let (_, frame) = life.execute(2, &[prepared.raw, after, after, total, total])?;
            emit_actions(life.clock, life.ai, driver, &frame, actions)?;
        }
        Ok(())
    }
    fn result(
        &mut self,
        life: &mut State<'_>,
        driver: &mut DriverKernel<'_, K>,
        time: f64,
        actions: &[[f64; 5]],
    ) -> core::Result<FrameResult> {
        view(life.clock, driver, time, actions)
    }
}

pub(super) fn fleet_hook<K: core::Kernel>(
    ai: &mut crate::race_ai::Fleet,
    stage: u32,
    time: f64,
    driver: &mut DriverKernel<'_, K>,
    hook: impl FnOnce(
        &mut crate::race_ai::Fleet,
        u32,
        u32,
        bool,
        [f64; 2],
        &mut DriverKernel<'_, K>,
    ) -> core::Result<()>,
) -> core::Result<()> {
    let half = driver.kernel().buffer(1, 0, 0, 257, 2, None)?;
    let scale = driver.collision_scale();
    hook(
        ai,
        stage,
        time as u32,
        driver.interaction && driver.reset_phase != 1. && driver.reset_phase != 2.,
        [
            (half[0] * scale[0]) as f32 as f64,
            (half[1] * scale[1]) as f32 as f64,
        ],
        driver,
    )
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(super) fn solo<K: core::Kernel, R: RaceRules<K>>(
    life: &mut Lifecycle,
    kernel: &mut K,
    input: &InputFrame,
    mut rules: R,
) -> Result<FrameResult, R::Error> {
    let step = rules.sample(life, kernel, input)?;
    advance(life, kernel, input, &step, &mut rules)
}

pub(super) fn cancel<K: core::Kernel>(
    clock: &mut Clock,
    driver: &mut DriverKernel<'_, K>,
    flag: bool,
) -> core::Result<()> {
    clock.input.command(3, &[])?;
    driver.cancel(flag)
}

pub(super) fn advance<K: core::Kernel, R: RaceRules<K>>(
    life: &mut Lifecycle,
    kernel: &mut K,
    input: &InputFrame,
    shared: &WorldStep,
    rules: &mut R,
) -> Result<FrameResult, R::Error> {
    let (mut life, driver) = split(life)?;
    driver.begin_gate_step();
    let mut driver = driver.with_kernel(kernel);
    let mut actions = Vec::new();
    let frame = rules.prepare(&mut life, &mut driver, input, shared, &mut actions)?;
    let time = frame.time;
    if matches!(life.word(0), 4 | 5) {
        if frame.timed {
            driver.update_moving_roads(time)?;
        }
        driver.synchronize_clock(time, driver.check_framerate)?;
    } else {
        let item_commands = rules.prepare_input(&mut life, input, &frame)?;
        let cancelled = frame.cancel || input.cancel;
        let mut timeline =
            InputTimeline::new(input, &mut driver, time as u32, frame.timed && !cancelled)?;
        let mut events = R::Events::default();
        let segment = |rules: &mut R,
                       life: &mut State<'_>,
                       driver: &mut DriverKernel<'_, K>,
                       at: f64,
                       events: &mut R::Events| {
            if frame.timed {
                driver.update_moving_roads(at)?;
                driver.reset_tick(at)?;
            }
            life.input.set_item_reversal(driver.item_reversal(at));
            let controls = life.input.controls();
            rules.segment(life, driver, at, &controls, events)
        };
        while let Some(scheduled) =
            timeline.next(false, |now| life.edge_time(now, input.now, time as u32))
        {
            let at = scheduled.at;
            if scheduled.advance {
                segment(rules, &mut life, &mut driver, at as f64, &mut events)?;
                timeline.record(&driver);
            }
            life.input
                .set_item_reversal(driver.item_reversal(at.into()));
            let Some(applied) = AcceptedEdge::apply(life.clock, scheduled.edge)? else {
                break;
            };
            if applied.map_press {
                driver.map_press((scheduled.edge.action as u32).min(2), at as f64);
            }
            for (code, direction, buttons) in applied.commands(item_commands) {
                let window = rules.booster_window(&mut life, &mut driver, at as f64)?;
                if driver.driving_command(
                    code,
                    direction,
                    buttons,
                    window,
                    life.input.forward_reverse_swapped(),
                )? {
                    reset(&mut life, &mut driver, true, &mut actions)?;
                }
            }
        }
        life.input.set_item_reversal(driver.item_reversal(time));
        let racing = life.word(0) == 2 && !cancelled;
        life.input.auto_boost(&mut driver, racing)?;
        let controls = life.input.controls();
        if timeline.needs_tail() {
            segment(rules, &mut life, &mut driver, time, &mut events)?;
            timeline.record(&driver);
        } else {
            driver.input(&controls)?;
        }
        timeline.publish(&mut driver);
        rules.judge(
            &mut life,
            &mut driver,
            &frame,
            &controls,
            events,
            &mut actions,
        )?;
        driver.mode_inventory()?;
        if life.word(0) == 2 {
            if driver.automatic_reset()? {
                reset(&mut life, &mut driver, false, &mut actions)?;
            }
            let active = driver.low_speed(&controls)?;
            if life.execute(13, &[time, active as u8 as f64])?.0 >= 4294967296. {
                reset(&mut life, &mut driver, false, &mut actions)?;
            }
        }
    }
    let finished = life.state[3] != 0.;
    // Time trial feedback consumes the driver's one-shot effects before the
    // recorder and warp tick. Script verdicts are read after those effects.
    let snapshot = if R::OBSERVE_BEFORE_RECORDING {
        Some(rules.result(&mut life, &mut driver, time, &actions)?)
    } else {
        None
    };
    if (2..=3).contains(&life.word(0)) {
        if let Some(recorder) = life.recording.as_ref() {
            if finished {
                let finish = life.state[4];
                crate::recording::finish(
                    recorder,
                    driver.recording_sample(finish + 7000.)?,
                    finish,
                )?;
            } else {
                let elapsed = core::number_word(time)
                    .wrapping_sub(life.word(2))
                    .wrapping_add(7000);
                crate::recording::advance_from_start(
                    recorder,
                    driver.recording_sample(elapsed as f64)?,
                    7000.,
                )?;
            }
        }
    }
    if let Some(warp) = life.warp.as_mut() {
        warp.tick_native(&mut driver, time, finished)?;
    } else if let Some(snapshot) = snapshot {
        return Ok(snapshot);
    }
    rules.result(&mut life, &mut driver, time, &actions)
}

/// Control commands share acknowledgement, input cancellation and vehicle
/// state. Only the pause verdict, restart objective and result are rule-owned.
pub(super) fn control<K: core::Kernel>(
    life: &mut Lifecycle,
    kernel: &mut K,
    control: &ControlFrame,
    mut rules: Option<rule_driver::native::Rules<'_, '_, '_, '_, '_, '_>>,
    field_running: bool,
) -> Result<FrameResult, RuntimeError> {
    let (mut life, driver) = split(life)?;
    let mut driver = driver.with_kernel(kernel);
    if let Some(binding) = life.rule.as_mut() {
        if rules.is_none() {
            return Err(error("Missing control rules"));
        }
        binding.discard_pending();
    }
    if control.kind == ControlKind::RestoreObservation {
        if rules.is_some() {
            return Err(error("Invalid native rule control"));
        }
        return Ok(view(
            life.clock,
            &mut driver,
            control.observation_time,
            &[],
        )?);
    }
    driver.events.clear();
    driver.acknowledge(control.acknowledged)?;
    let mut actions = Vec::new();
    match control.kind {
        ControlKind::Pause => {
            let raw = life.execute(10, &[control.now, 0.])?.0;
            if let Some(rules) = rules.as_mut() {
                rules.pause(&mut life, &mut driver, raw, control)?;
            } else {
                let frame = life.toggle_pause(
                    core::number_word(raw),
                    control.allow_countdown,
                    field_running,
                );
                if !frame.is_empty() {
                    cancel(life.clock, &mut driver, control.flag)?;
                    emit_actions(life.clock, life.ai, &mut driver, &frame, &mut actions)?;
                }
            }
        }
        ControlKind::Cancel => cancel(life.clock, &mut driver, control.flag)?,
        ControlKind::Reset => reset(&mut life, &mut driver, control.flag, &mut actions)?,
        ControlKind::Restart => {
            life.input.command(3, &[])?;
            if let Some(warp) = life.warp.as_mut() {
                warp.reset_native(&mut driver)?;
            }
            driver.restart()?;
            if let Some(rules) = rules.as_mut() {
                rules.restart(&mut life, &mut driver)?;
            } else {
                let (_, frame) = life.execute(1, &[])?;
                emit_actions(life.clock, life.ai, &mut driver, &frame, &mut actions)?;
            }
        }
        ControlKind::RestoreObservation => unreachable!(),
    }
    if let Some(mut rules) = rules {
        return rules.result(&mut life, &mut driver, control.observation_time, &actions);
    }
    Ok(view(
        life.clock,
        &mut driver,
        control.observation_time,
        &actions,
    )?)
}

#[cfg(test)]
mod timed_input_tests {
    use super::*;

    fn drive(
        world: &mut World,
        frames: &[&[f64]],
        later: bool,
        paused_ms: u32,
    ) -> ([f64; 18], f64, [f64; 24]) {
        core::in_world(world, || {
            core::prepare();
            assert_eq!(
                core::batch(&[1, 46, 51], &[1., 1., 1., 1., 0., 1., 2., 0., 0., 0., 0.]).unwrap(),
                [0.; 3]
            );
            let floor = [
                -100., 0., -100., -100., 0., 300., 300., 0., -100., 0., 1., 0.,
            ];
            core::buffer(0, 0, 0, 0, floor.len(), Some(&floor)).unwrap();
            assert_eq!(core::batch(&[43], &[]).unwrap(), [0.]);
            let section = [1000., 0., 2., 0., 0., 0., 0., 0.];
            let route = [
                0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 1000., 0., 0., 1., 0., 1., 0.,
            ];
            core::buffer(3, 0, 0, 0, section.len(), Some(&section)).unwrap();
            core::buffer(3, 1, 0, 0, route.len(), Some(&route)).unwrap();
            let mut kart = [0.; 512];
            kart[..18].copy_from_slice(&[
                0., 0.45, 0., 0., 0., 25., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 1., 0.,
            ]);
            for (offset, value) in [
                (88, 9.8),
                (119, 1.),
                (230, 10000. - paused_ms as f64),
                (256, 100.),
                (257, 0.5),
                (258, 0.7),
                (282, 10.),
                (283, 60.),
                (284, 1.),
                (285, 1.),
                (288, 1.),
                (292, 1000.),
                (308, 2.),
                (341, 1000.),
                (342, u8::from(later) as f64),
            ] {
                kart[offset] = value;
            }
            core::buffer(1, 0, 0, 0, kart.len(), Some(&kart)).unwrap();
            let mut packet = [0.; 38];
            packet[6..10].copy_from_slice(&[1., 1., 1., 0.5]);
            packet[18..21].fill(1.);
            packet[23..26].fill(1.);
            let mut driver = Driver::new(&packet, 0, None).unwrap();
            driver.configure_capabilities(r#"{"surfaces":[""],"events":[],"movingRoadId":null,"railCaptureDistance":null}"#).unwrap();
            let mut life = Lifecycle::new(None, true);
            life.driver = Some(driver);
            life.clock.origin = Some(0.);
            life.clock.set(0, 2);
            life.clock.set(8, paused_ms);
            life.clock
                .input
                .command(10, &[u8::from(later) as f64])
                .unwrap();
            let mut last = None;
            for words in frames {
                let frame = InputFrame::decode(words, false).unwrap();
                last = Some(
                    solo(
                        &mut life,
                        &mut core::LegacyKernel,
                        &frame,
                        trial(|_, _, _, _, _, _| Ok(())),
                    )
                    .unwrap(),
                );
            }
            let view = last.unwrap();
            let body = core::buffer(1, 0, 0, 0, 18, None)
                .unwrap()
                .try_into()
                .unwrap();
            core::reset();
            (body, view.driver.elapsed, view.input)
        })
    }

    #[test]
    fn timestamped_steering_matches_explicit_short_native_frames_bit_for_bit() {
        const TIMED: f64 = f64::NEG_INFINITY;
        let mut world = World::new();
        for (release, opposite) in [(0., 0.), (1., 1.)] {
            for (later, pause) in [(false, 0), (true, 615)] {
                let timed = drive(
                    &mut world,
                    &[&[16., 0., 0., TIMED, 0., 1., 3., opposite, release, 9.]],
                    later,
                    pause,
                );
                let explicit = drive(
                    &mut world,
                    &[
                        &[3., 0., 0.],
                        &[9., 0., 0., 0., 1.],
                        &[16., 0., 0., opposite, release],
                    ],
                    later,
                    pause,
                );
                let folded = drive(
                    &mut world,
                    &[&[16., 0., 0., 0., 1., opposite, release]],
                    later,
                    pause,
                );
                assert_eq!(timed.0.map(f64::to_bits), explicit.0.map(f64::to_bits));
                assert_eq!(timed.1, 16.);
                assert_eq!(timed.2, explicit.2);
                assert!(timed.0[7].is_finite());
                assert_ne!(timed.0[7], 0., "timed steering produces yaw");
                assert_ne!(
                    timed.0[7], folded.0[7],
                    "the leading steering interval matters"
                );
            }
        }
    }

    #[test]
    fn frame_end_edges_have_no_retroactive_yaw() {
        let mut world = World::new();
        let no_input = drive(&mut world, &[&[16., 0., 0.]], false, 0);
        let at_end = drive(
            &mut world,
            &[&[16., 0., 0., f64::NEG_INFINITY, 1., 1., 17.]],
            false,
            0,
        );
        assert_eq!(at_end.0.map(f64::to_bits), no_input.0.map(f64::to_bits));
        assert_eq!(at_end.1, 16.);
        assert_ne!(at_end.2, no_input.2);
    }
}

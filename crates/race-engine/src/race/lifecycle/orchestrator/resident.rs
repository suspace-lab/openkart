//! Native resident ordinary-session algorithms. Clock, Driver, AI, warp and
//! recorder fields stay in their owning ECS component for the complete phase.
use super::{input_timeline::InputTimeline, *};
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
    let driver = driver.as_mut().ok_or("Native rule Driver missing")?;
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
pub(super) fn emit<K: core::Kernel>(
    life: &mut Clock,
    ai: &mut Option<crate::race_ai::Fleet>,
    driver: &mut DriverKernel<'_, K>,
    response: &[f64],
    actions: &mut Vec<[f64; 5]>,
) -> Result<(), &'static str> {
    emit_actions(life, ai, driver, response[16..].as_chunks::<5>().0, actions)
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
    life: &Clock,
    driver: &mut DriverKernel<'_, K>,
    manual: bool,
    actions: &mut Vec<[f64; 5]>,
) -> Result<(), &'static str> {
    if life.word(0) == 2 && life.word(3) == 0 && driver.request_reset(manual)? {
        actions.push([17., 0., 0., 0., 0.]);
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
pub(super) struct StepTime {
    raw: f64,
    pub(super) effective: f64,
    origin: Option<f64>,
    countdown: Option<(u32, [f64; 3], Vec<[f64; 5]>)>,
}

impl StepTime {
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

pub(super) fn advance<K: core::Kernel>(
    life: &mut Lifecycle,
    kernel: &mut K,
    input_frame: &InputFrame,
    shared: Option<&StepTime>,
    mut ai_hook: impl FnMut(
        &mut crate::race_ai::Fleet,
        u32,
        u32,
        bool,
        [f64; 2],
        &mut DriverKernel<'_, K>,
    ) -> Result<(), &'static str>,
) -> Result<FrameResult, &'static str> {
    let Lifecycle {
        clock,
        driver,
        recording,
        ai,
        warp,
        ..
    } = life;
    let raw_driver = driver.as_mut().ok_or("Native race is unconfigured")?;
    if shared.is_some() {
        // Clear once per world step. Timed edges can run several route jobs.
        raw_driver.begin_gate_step();
    }
    let mut driver = raw_driver.with_kernel(kernel);
    let result = (|| {
        driver.events.clear();
        driver.gauge_full = false;
        driver.acknowledge(input_frame.acknowledged)?;
        let (raw, time) = if let Some(sample) = shared {
            clock.origin = sample.origin;
            (sample.raw, sample.effective)
        } else {
            let raw = clock.execute(10, &[input_frame.now, 1.])?.0;
            (raw, clock.execute(4, &[raw])?.0)
        };
        let timed = input_frame.has_timed_edges();
        if !timed {
            driver.update_moving_roads(time)?;
        }
        let previous_phase;
        let (lap, total) = driver.lap_progress()?;
        // Ordinary TimeAttackLifecycle judges before physics. Other lifecycle
        // classes have a separate capability and cannot enter this handler.
        let mut actions = Vec::new();
        if let Some((prior, state, frame)) = shared.and_then(|s| s.countdown.as_ref()) {
            previous_phase = *prior;
            clock.state[..3].copy_from_slice(state);
            emit_actions(clock, ai, &mut driver, frame, &mut actions)?;
        } else {
            previous_phase = clock.word(0);
            let (_, frame) = clock.execute(2, &[raw, lap, lap, total, total])?;
            emit_actions(clock, ai, &mut driver, &frame, &mut actions)?;
        }
        if input_frame.cancel {
            clock.input.command(3, &[])?;
            driver.cancel(clock.word(0) == 5)?;
        }
        if clock.word(0) == 5 || clock.word(0) == 4 {
            if timed {
                driver.update_moving_roads(time)?;
            }
            driver.synchronize_clock(time, driver.check_framerate)?;
            return view(clock, &mut driver, time, &actions);
        }
        if timed && previous_phase == 1 && clock.word(0) == 2 {
            let start = clock.word(2).min(time as u32);
            let previous = driver.input_interval_start(time as u32)?;
            if previous < start {
                driver.synchronize_clock(start as f64, true)?;
            }
        }
        if !timed {
            driver.reset_tick(time)?;
        }
        let local_finish = (clock.state[3] != 0.).then_some(core::number_word(clock.state[4]));
        let finished = local_finish.is_some();
        let mut advance = |driver: &mut DriverKernel<'_, K>,
                           ai: &mut Option<crate::race_ai::Fleet>,
                           warp: &mut Option<SessionWarp>,
                           time: f64,
                           input: &[f64]| {
            if timed {
                driver.update_moving_roads(time)?;
                driver.reset_tick(time)?;
            }
            driver.coordinator_with_surfaces(
                time,
                input,
                |phase, driver| {
                    if let Some(ai) = ai.as_mut() {
                        ai.set_local_finish(local_finish);
                        let half = driver.kernel().buffer(1, 0, 0, 257, 2, None)?;
                        let local_half = [
                            (half[0] * driver.collision_scale()[0]) as f32 as f64,
                            (half[1] * driver.collision_scale()[1]) as f32 as f64,
                        ];
                        ai_hook(
                            ai,
                            phase,
                            time as u32,
                            driver.interaction
                                && driver.reset_phase != 1.
                                && driver.reset_phase != 2.,
                            local_half,
                            driver,
                        )?;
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
        };
        let mut timeline = InputTimeline::new(input_frame, &mut driver, time as u32, true)?;
        for &edge in &input_frame.edges {
            let at = timeline.edge_time(edge, |now| {
                clock.edge_time(now, input_frame.now, time as u32)
            });
            if timeline.before(at) {
                let input = clock.input.controls();
                advance(&mut driver, ai, warp, at as f64, &input)?;
                timeline.record(&driver);
            }
            let press = clock.input.map_press(edge.action, edge.down);
            let response = clock.input.command_inline(12, &edge.words())?;
            if response[0] != 0. {
                break;
            }
            if press {
                driver.map_press(edge.action as u32, at as f64);
            }
            for command in response[24..].chunks_exact(3) {
                let window = clock.execute(6, &[at as f64])?.0 != 0.;
                if driver.driving_command(
                    command[0] as u32,
                    command[1],
                    &response[16..24],
                    window,
                    clock.input.forward_reverse_swapped(),
                )? {
                    reset(clock, &mut driver, true, &mut actions)?;
                }
            }
        }
        let racing = clock.word(0) == 2 && !input_frame.cancel;
        clock.input.auto_boost(&mut driver, racing)?;
        let input = clock.input.controls();
        if timeline.needs_tail() {
            advance(&mut driver, ai, warp, time, &input)?;
            timeline.record(&driver);
        } else {
            driver.input(&input)?;
        }
        timeline.publish(&mut driver);
        let (after, _) = driver.lap_progress()?;
        if after != lap {
            let (_, frame) = clock.execute(2, &[raw, after, after, total, total])?;
            emit_actions(clock, ai, &mut driver, &frame, &mut actions)?;
        }
        driver.mode_inventory()?;
        if clock.word(0) == 2 {
            if driver.automatic_reset()? {
                reset(clock, &mut driver, false, &mut actions)?;
            }
            let active = driver.low_speed(&input)?;
            let low = clock.execute(13, &[time, active as u8 as f64])?.0;
            if low >= 4294967296. {
                reset(clock, &mut driver, false, &mut actions)?;
            }
        }
        view(clock, &mut driver, time, &actions)
    })();
    let result = result.and_then(|snapshot| {
        if (2..=3).contains(&clock.word(0)) {
            if let Some(recording) = &recording {
                let time = core::number_word(snapshot.time)
                    .wrapping_sub(clock.word(2))
                    .wrapping_add(7000);
                if clock.state[3] != 0. {
                    let finish = clock.state[4];
                    crate::recording::finish(
                        recording,
                        driver.recording_sample(finish + 7000.)?,
                        finish,
                    )?;
                } else {
                    crate::recording::advance_from_start(
                        recording,
                        driver.recording_sample(time as f64)?,
                        7000.,
                    )?;
                }
            }
        }
        if let Some(warp) = warp.as_mut() {
            warp.tick_native(&mut driver, snapshot.time, clock.state[3] != 0.)?;
            return view(clock, &mut driver, snapshot.time, &snapshot.actions);
        }
        Ok(snapshot)
    });
    result
}

pub(super) fn control<K: core::Kernel>(
    life: &mut Lifecycle,
    kernel: &mut K,
    control: &ControlFrame,
) -> Result<FrameResult, &'static str> {
    let Lifecycle {
        clock,
        driver,
        ai,
        warp,
        ..
    } = life;
    let raw_driver = driver.as_mut().ok_or("Native race is unconfigured")?;
    let mut driver = raw_driver.with_kernel(kernel);
    let result = (|| {
        if control.kind == ControlKind::RestoreObservation {
            return view(clock, &mut driver, control.observation_time, &[]);
        }
        driver.events.clear();
        driver.acknowledge(control.acknowledged)?;
        let mut actions = Vec::new();
        match control.kind {
            ControlKind::Pause => {
                let raw = clock.command(10, &[control.now, 0.])?[0];
                let frame =
                    clock.command(3, &[raw, if control.allow_countdown { 1. } else { 0. }])?;
                if frame.len() > 16 {
                    clock.input.command(3, &[])?;
                    driver.cancel(control.flag)?;
                    emit(clock, ai, &mut driver, &frame, &mut actions)?;
                }
            }
            ControlKind::Cancel => {
                clock.input.command(3, &[])?;
                driver.cancel(control.flag)?;
            }
            ControlKind::Reset => reset(clock, &mut driver, control.flag, &mut actions)?,
            ControlKind::Restart => {
                clock.input.command(3, &[])?;
                if let Some(warp) = warp {
                    warp.reset_native(&mut driver)?;
                }
                driver.restart()?;
                let frame = clock.command(1, &[])?;
                emit(clock, ai, &mut driver, &frame, &mut actions)?;
            }
            ControlKind::RestoreObservation => unreachable!(),
        }
        view(clock, &mut driver, control.observation_time, &actions)
    })();
    result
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
                    advance(
                        &mut life,
                        &mut core::LegacyKernel,
                        &frame,
                        None,
                        |_, _, _, _, _, _| Ok(()),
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

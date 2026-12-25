//! Original TimeAttackLifecycle state machine, scoped to the existing App session.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use openkart_race_hud::finish::FinishOutcome;
use openkart_race_hud::presentation::{CountdownDisplay, HudTiming};
use openkart_simulation::app_runtime as core;
use std::collections::BTreeMap;
pub mod orchestrator;
pub use orchestrator as closed;
pub mod practice;

pub const STATE: usize = 15;
pub const GRID_COUNTDOWN_MS: u32 = 3000;
/// Effective ordinary-race time at the first sample of each generation.
pub(crate) const INITIAL_EFFECTIVE_TIME_MS: f64 = 10_000.;
/// Disable records for the entire admitted race, including its retries.
pub const RESTRICT_RACE_RECORDS: u32 = 21;
pub const SET_RACE_RECORD_TARGET: u32 = 22;

/// Both clocks use inclusive endpoints computed separately in unsigned milliseconds.
/// A zero start is unscheduled. A wrapped endpoint leaves the interval empty.
pub(crate) fn in_start_boost_window(start_ms: u32, now_ms: u32) -> bool {
    const HALF_WINDOW_MS: u32 = 100;
    start_ms != 0
        && now_ms <= start_ms.wrapping_add(HALF_WINDOW_MS)
        && now_ms >= start_ms.wrapping_sub(HALF_WINDOW_MS)
}

/// The lifecycle remains resident on the race Entity. Clock/input and native
/// driver owners are borrowed separately during simulation; none is detached.
#[derive(Component)]
#[cfg_attr(not(target_arch = "wasm32"), require(closed::grid::RaceField))]
pub struct Lifecycle {
    pub(crate) clock: Clock,
    driver: Option<openkart_simulation::race_driver::Driver>,
    recording: Option<crate::recording::BoundRecorder>,
    ai: Option<crate::race_ai::Fleet>,
    multiplayer: Option<crate::race_multiplayer::Driving>,
    rule: Option<closed::RuleBinding>,
    warp: Option<closed::SessionWarp>,
}
impl Lifecycle {
    pub(crate) fn is_ordinary_solo(&self) -> bool {
        self.multiplayer.is_none() && self.rule.is_none()
    }

    pub(crate) fn menu_phases(&self) -> (u32, u32) {
        (self.clock.word(0), self.clock.resume_phase)
    }

    pub(crate) fn pause_command(
        &self,
        intent: openkart_race_hud::presentation::PauseIntent,
        field_running: bool,
    ) -> Option<openkart_race_hud::presentation::PauseCommand> {
        use openkart_race_hud::presentation::{PauseCommand, PauseIntent};

        if self.multiplayer.is_some() || self.rule.is_some() {
            return (intent == PauseIntent::Escape).then_some(PauseCommand::Leave);
        }
        // A personal finish does not end the shared driving menu.
        let phase = match self.clock.word(0) {
            3 | 4 if field_running => 2,
            phase => phase,
        };
        openkart_race_hud::presentation::pause_command(phase, intent)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn frame_display(
        &self,
        time: u32,
    ) -> Result<
        (
            crate::race_frame_presentation::FrameStage,
            Option<openkart_rules::warp::WarpView>,
            HudTiming,
        ),
        RuntimeError,
    > {
        use crate::race_frame_presentation::FrameStage;
        if let Some(multiplayer) = &self.multiplayer {
            let phase = multiplayer.life.state;
            let time = f64::from(time);
            let timing = HudTiming {
                phase: if phase == 5 { 4 } else { phase },
                time_ms: time,
                elapsed_ms: multiplayer.elapsed(time).into(),
                paused: false,
                resetting: multiplayer.driver.reset_phase != 0.,
                countdown: CountdownDisplay::from_lifecycle(
                    phase,
                    multiplayer.life.countdown_step,
                    multiplayer.start_at(),
                    time,
                ),
            };
            return Ok((
                FrameStage::from_multiplayer(phase)?,
                Some(multiplayer.warp_view_at(time)),
                timing,
            ));
        }
        let resetting = self
            .driver
            .as_ref()
            .is_some_and(|driver| driver.reset_phase != 0.);
        let timing = self.clock.hud_timing(time, resetting);
        let warp = self
            .warp
            .as_ref()
            .map(|warp| warp.state.view(timing.time_ms as u32));
        Ok((FrameStage::from_phase(timing.phase)?, warp, timing))
    }

    pub(crate) fn historical_hud_timing(&self, time_ms: f64) -> Result<HudTiming, RuntimeError> {
        let clock = &self.clock;
        if !self.is_ordinary_solo()
            || clock.word(0) != 5
            || clock.resume_phase != 2
            || clock.word(3) != 0
        {
            return Err(RuntimeError::message(
                "Historical HUD requires a paused ordinary driving race",
            ));
        }
        Ok(HudTiming {
            // The resident clock is paused; the captured observation is
            // from driving, including the authored GO tail.
            phase: clock.resume_phase,
            time_ms,
            elapsed_ms: clock.elapsed(time_ms),
            paused: true,
            resetting: false,
            countdown: CountdownDisplay::from_lifecycle(
                clock.resume_phase,
                clock.word(1),
                clock.state[2],
                time_ms,
            ),
        })
    }

    pub(crate) fn ordinary_finish_frame(&self) -> Option<openkart_race_hud::finish::FinishFrame> {
        use openkart_race_hud::{
            finish::{FinishFrame, FinishStage},
            orchestrator::RaceResults,
        };

        if self.multiplayer.is_some() || self.rule.is_some() || self.word(3) == 0 {
            return None;
        }
        let phase = self.word(0);
        let previous = self.clock.previous_best();
        let elapsed = self.state[4];
        let results = (phase == 4).then(|| RaceResults {
            finish_ms: elapsed,
            whole_race_best_ms: self.clock.result_best(elapsed),
        });
        let record_at_ms = if results.is_some()
            && self.clock.records.eligible()
            && previous.is_none_or(|best| elapsed.round() < best.round())
        {
            self.clock.result_started_at.map(f64::from)
        } else {
            None
        };
        Some(FinishFrame {
            stage: FinishStage::from_race(true, phase),
            finish_at_ms: Some(self.state[3]),
            results,
            record_at_ms,
            lifecycle_complete: self.word(11) != 0,
        })
    }

    pub(crate) fn ordinary_finish_outcome(&self) -> Option<FinishOutcome> {
        (self.is_ordinary_solo() && self.clock.word(3) != 0).then(|| self.clock.finish_outcome())
    }

    fn has_driver(&self) -> bool {
        self.driver.is_some() || self.multiplayer.is_some()
    }
    pub(crate) fn new(best: Option<f64>, skip: bool) -> Self {
        Self {
            clock: Clock::new(best, skip),
            driver: None,
            recording: None,
            ai: None,
            multiplayer: None,
            rule: None,
            warp: None,
        }
    }
}

#[cfg(test)]
#[test]
fn ordinary_finish_plan_uses_lifecycle_time_and_keeps_assisted_best() {
    use openkart_race_hud::finish::FinishStage;
    let mut life = Lifecycle::new(Some(62_000.), false);
    life.set(0, 3);
    life.set(3, 76_000);
    life.set(4, 59_000);
    let running = life.ordinary_finish_frame().unwrap();
    assert_eq!(
        (running.stage, running.finish_at_ms),
        (FinishStage::Finish, Some(76_000.))
    );
    assert!(running.results.is_none());
    life.command(2, &[79_002., 3., 3., 2., 2.]).unwrap();
    let results = life.ordinary_finish_frame().unwrap();
    assert_eq!(results.record_at_ms, Some(79_002.));
    assert_eq!(results.results.unwrap().whole_race_best_ms, 59_000.);
    life.command(20, &[1.]).unwrap();
    let assisted = life.ordinary_finish_frame().unwrap();
    assert_eq!(assisted.record_at_ms, None);
    assert_eq!(assisted.results.unwrap().whole_race_best_ms, 62_000.);
    life.command(2, &[84_002., 3., 3., 2., 2.]).unwrap();
    assert!(life.ordinary_finish_frame().unwrap().lifecycle_complete);
    life.command(1, &[]).unwrap();
    assert!(life.ordinary_finish_frame().is_none());
}

#[cfg(test)]
#[test]
fn result_retry_uses_the_committed_target() {
    let mut life = Lifecycle::new(Some(62_000.), false);
    life.command(1, &[]).unwrap();
    life.command(SET_RACE_RECORD_TARGET, &[59_000.]).unwrap();
    life.set(0, 3);
    life.set(3, 76_000);
    life.set(4, 60_000);
    life.command(2, &[79_002., 3., 3., 2., 2.]).unwrap();
    let finish = life.ordinary_finish_frame().unwrap();
    assert_eq!(finish.results.unwrap().whole_race_best_ms, 59_000.);
    assert_eq!(finish.record_at_ms, None);
}

#[cfg(test)]
#[test]
fn restricted_race_keeps_results_but_cannot_claim_a_record_after_retry() {
    let mut life = Lifecycle::new(None, false);
    life.command(RESTRICT_RACE_RECORDS, &[]).unwrap();
    life.command(1, &[]).unwrap();
    assert_eq!(life.command(20, &[0.]).unwrap()[0], 0.);

    life.set(0, 3);
    life.set(3, 76_000);
    life.set(4, 59_000);
    let record = life.command(2, &[79_002., 3., 3., 2., 2.]).unwrap();
    assert_eq!(&record[1 + STATE..], &[13., 59_000., -1., 0., 0.]);
    let frame = life.ordinary_finish_frame().unwrap();
    assert_eq!(frame.record_at_ms, None);
    let results = frame.results.unwrap();
    assert_eq!(results.finish_ms, 59_000.);
    assert_eq!(results.whole_race_best_ms, 0.);
}

#[cfg(test)]
#[test]
fn ordinary_finish_cue_uses_one_native_edge_and_preserves_record_eligibility() {
    use openkart_race_hud::finish::{ResultMusic, ResultMusicBank};

    for (best, assisted, outcome, motion, prefix) in [
        (Some(6_000.), false, FinishOutcome::BeatTarget, 12, "008_"),
        (Some(5_000.), false, FinishOutcome::MissedTarget, 13, "009_"),
        (None, true, FinishOutcome::BeatTarget, 12, "008_"),
    ] {
        let mut life = Lifecycle::new(best, false);
        if assisted {
            life.command(20, &[1.]).unwrap();
        }
        for attempt in 0..2 {
            assert!(life.ordinary_finish_outcome().is_none());
            life.set(0, 2);
            life.set(1, 4);
            life.set(2, 17_000);
            let actions = life.command(2, &[22_000., 4., 4., 3., 3.]).unwrap();
            let events = &actions[1 + STATE..];
            assert_eq!(
                events.chunks_exact(5).map(|row| row[0]).collect::<Vec<_>>(),
                [8., 9., 10.]
            );
            assert_eq!(events[11] != 0., outcome == FinishOutcome::BeatTarget);
            let plan = life
                .ordinary_finish_outcome()
                .unwrap()
                .cue(ResultMusicBank::Numbered);
            assert_eq!(plan.rider_motion, motion);
            assert_eq!(
                plan.music,
                ResultMusic::Numbered {
                    directory: "sound_/bgm/main",
                    prefix,
                    extension: "ogg"
                }
            );
            assert_eq!(
                life.ordinary_finish_outcome()
                    .unwrap()
                    .cue(ResultMusicBank::Classic)
                    .music,
                ResultMusic::Exact {
                    path: if motion == 12 {
                        "sound_/bgm/main/game_win.ogg"
                    } else {
                        "sound_/bgm/main/game_lose.ogg"
                    }
                }
            );
            life.command(5, &[]).unwrap();
            assert_eq!(
                life.command(2, &[22_000., 4., 4., 3., 3.]).unwrap().len(),
                1 + STATE
            );
            assert_eq!(
                life.ordinary_finish_outcome()
                    .unwrap()
                    .cue(ResultMusicBank::Numbered),
                plan
            );
            life.command(2, &[25_001., 4., 4., 3., 3.]).unwrap();
            assert_eq!(
                life.ordinary_finish_frame().unwrap().record_at_ms.is_some(),
                motion == 12 && (!assisted || attempt == 1)
            );
            life.command(1, &[]).unwrap();
        }
    }
}
// Compatibility readers address the same clock/input owner. Native simulation
// destructures Lifecycle and borrows its Clock and Driver disjointly.
impl std::ops::Deref for Lifecycle {
    type Target = Clock;
    fn deref(&self) -> &Clock {
        &self.clock
    }
}
impl std::ops::DerefMut for Lifecycle {
    fn deref_mut(&mut self) -> &mut Clock {
        &mut self.clock
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordEligibility {
    Eligible,
    Assisted,
    Restricted,
}

impl RecordEligibility {
    fn eligible(self) -> bool {
        self == Self::Eligible
    }
}

#[derive(Clone)]
pub struct Clock {
    pub(crate) state: [f64; STATE],
    records: RecordEligibility,
    input: crate::race_input::Input,
    origin: Option<f64>,
    low_speed: u32,
    /// Restore each driver's own countdown, racing or finish phase.
    resume_phase: u32,
    result_started_at: Option<u32>,
    coordinator: crate::race_coordinator::Coordinator,
}
impl Clock {
    fn new(best: Option<f64>, skip: bool) -> Self {
        let mut state = [0.; STATE];
        state[12] = best.unwrap_or(0.);
        state[13] = best.is_some() as u8 as f64;
        state[14] = skip as u8 as f64;
        Self {
            state,
            records: RecordEligibility::Eligible,
            input: Default::default(),
            origin: None,
            low_speed: 0,
            resume_phase: 2,
            result_started_at: None,
            coordinator: Default::default(),
        }
    }
    fn word(&self, i: usize) -> u32 {
        core::number_word(self.state[i])
    }
    fn previous_best(&self) -> Option<f64> {
        (self.state[13] != 0.).then_some(self.state[12])
    }
    fn finish_outcome(&self) -> FinishOutcome {
        FinishOutcome::against_best(self.state[4], self.previous_best())
    }
    fn result_best(&self, elapsed: f64) -> f64 {
        let previous = self.previous_best();
        if self.records.eligible() {
            previous.map_or(elapsed, |best| best.min(elapsed))
        } else {
            previous.unwrap_or_default()
        }
    }
    fn set(&mut self, i: usize, v: u32) {
        self.state[i] = v as f64;
    }
    fn effective(&self, raw: u32) -> u32 {
        let pause = if self.word(0) == 5 && self.word(9) != 0 {
            raw.wrapping_sub(self.word(9))
        } else {
            0
        };
        raw.wrapping_sub(self.word(8).wrapping_add(pause))
    }
    fn raw_clock(&self, now: f64) -> f64 {
        now - self.origin.unwrap_or(now) + INITIAL_EFFECTIVE_TIME_MS
    }
    fn raw_time(&self, now: f64) -> u32 {
        core::number_word(self.raw_clock(now))
    }
    fn elapsed(&self, time: f64) -> f64 {
        if self.word(3) != 0 {
            self.state[4]
        } else if self.word(0) == 1 {
            0.
        } else {
            (time - self.state[2]).max(0.)
        }
    }
    fn hud_timing(&self, frame_time: u32, resetting: bool) -> HudTiming {
        let phase = self.word(0);
        let paused = phase == 5;
        let time_ms = f64::from(if paused && self.word(9) != 0 {
            self.effective(self.word(9))
        } else {
            frame_time
        });
        HudTiming {
            phase,
            time_ms,
            elapsed_ms: if phase == 0 {
                0.
            } else {
                self.elapsed(time_ms)
            },
            paused,
            resetting,
            countdown: CountdownDisplay::from_lifecycle(
                if paused { self.resume_phase } else { phase },
                self.word(1),
                self.state[2],
                time_ms,
            ),
        }
    }
    fn edge_time(&self, event_at: f64, frame_at: f64, effective_end: u32) -> u32 {
        // Keep the same integer boundaries as the frame clock. Subtracting
        // from its effective endpoint also preserves the applied pause offset.
        let age = self.raw_clock(frame_at).trunc() - self.raw_clock(event_at).trunc();
        effective_end.saturating_sub(age as u32)
    }
    fn lap(&mut self, now: u32, lap: u32) -> bool {
        if lap != self.word(6).wrapping_add(1) {
            return false;
        }
        let completed = self.word(6) != 0;
        if completed {
            let elapsed = now.wrapping_sub(self.word(7));
            self.set(
                5,
                if self.word(5) == 0 {
                    elapsed
                } else {
                    self.word(5).min(elapsed)
                },
            );
        }
        self.set(7, now);
        self.set(6, lap);
        completed
    }
    fn countdown(&mut self, now: u32, actions: &mut Vec<[f64; 5]>) {
        let step = self.word(1);
        let start = self.word(2);
        let offset = match step {
            0 => 6000,
            1 => 3000,
            2 => 2000,
            3 => 1000,
            4 => 0,
            _ => return,
        };
        if now < start.wrapping_sub(offset) {
            return;
        }
        self.set(1, (step + 1).min(4));
        match step {
            0 => actions.push([3., 0., 0., 0., 0.]),
            1 => {
                actions.push([4., 3., 0., 0., 0.]);
                actions.push([5., 0., 0., 0., 0.]);
            }
            2 | 3 => actions.push([4., (4 - step) as f64, 0., 0., 0.]),
            _ => {
                self.set(0, 2);
                actions.push([6., start as f64, 0., 0., 0.]);
                actions.push([7., 0., 0., 0., 0.]);
            }
        }
    }
    pub fn command(&mut self, op: u32, args: &[f64]) -> Result<Vec<f64>, &'static str> {
        let (result, actions) = self.execute(op, args)?;
        let mut out = Vec::with_capacity(1 + STATE + actions.len() * 5);
        out.push(result);
        out.extend(self.state);
        out.extend(actions.into_iter().flatten());
        Ok(out)
    }

    fn toggle_pause(
        &mut self,
        raw: u32,
        allow_countdown: bool,
        field_running: bool,
    ) -> Vec<[f64; 5]> {
        let phase = self.word(0);
        if phase == 5 {
            self.set(8, self.word(8).wrapping_add(raw.wrapping_sub(self.word(9))));
            self.set(9, 0);
            self.set(0, self.resume_phase);
            vec![[16., 0., 0., 0., 0.]]
        } else if phase == 2
            || phase == 1 && allow_countdown
            || matches!(phase, 3 | 4) && field_running
        {
            self.resume_phase = phase;
            self.set(0, 5);
            self.set(9, raw);
            vec![[15., 0., 0., 0., 0.]]
        } else {
            Vec::new()
        }
    }

    // Resident frames consume the scalar or actions directly. Only protocol
    // callers need the state copied into a contiguous reply.
    fn execute(&mut self, op: u32, args: &[f64]) -> Result<(f64, Vec<[f64; 5]>), &'static str> {
        let count = match op {
            0 | 1 | 5 | RESTRICT_RACE_RECORDS => 0,
            20 => args.len().min(1),
            10 | 11 | 13 => 2,
            12 | 14 | SET_RACE_RECORD_TARGET => 1,
            2 => 5,
            3 => {
                if !(args.len() == 1 || args.len() == 2 && (args[1] == 0. || args[1] == 1.)) {
                    return Err("Invalid race lifecycle arguments");
                }
                args.len()
            }
            4 | 6 => 1,
            7 => 2,
            8 => STATE + 2,
            _ => return Err("Unknown race lifecycle operation"),
        };
        if args.len() != count || args.iter().any(|v| !v.is_finite()) {
            return Err("Invalid race lifecycle arguments");
        }
        if op == 8
            && (![2., 5.].contains(&args[0])
                || args[3] != 0.
                || args[..STATE].iter().any(|v| *v < 0.)
                || args[..12]
                    .iter()
                    .any(|v| *v > u32::MAX as f64 || v.fract() != 0.)
                || args[13..STATE].iter().any(|v| *v != 0. && *v != 1.))
        {
            return Err("Invalid practice lifecycle snapshot");
        }
        let mut actions = vec![];
        if op == 20 && (args.len() > 1 || args.first().is_some_and(|v| *v != 0. && *v != 1.)) {
            return Err("Invalid record eligibility state");
        }
        let mut result = 0.;
        let arg = |i: usize| core::number_word(args[i]);
        match op {
            0 => {}
            1 => {
                if self.records == RecordEligibility::Assisted {
                    self.records = RecordEligibility::Eligible;
                }
                self.result_started_at = None;
                self.state[..12].fill(0.);
                self.origin = None;
                self.low_speed = 0;
                if self.state[14] == 0. {
                    actions.push([1., 0., 0., 0., 0.]);
                }
            }
            2 => {
                let raw = arg(0);
                if self.word(0) == 5 {
                    if self.word(9) != 0 {
                        self.set(8, self.word(8).wrapping_add(raw.wrapping_sub(self.word(9))));
                    }
                    self.set(9, raw);
                } else {
                    let now = raw.wrapping_sub(self.word(8));
                    match self.word(0) {
                        0 => {
                            self.set(0, 1);
                            self.set(
                                2,
                                now.wrapping_add(if self.state[14] != 0. {
                                    GRID_COUNTDOWN_MS
                                } else {
                                    7000
                                }),
                            );
                            if self.state[14] != 0. {
                                self.set(1, 1);
                                actions.push([3., 0., 0., 0., 0.]);
                                actions.push([2., now as f64, 0., 0., 0.]);
                                self.countdown(now, &mut actions);
                            } else {
                                actions.push([
                                    2.,
                                    self.word(2).wrapping_sub(3000) as f64,
                                    0.,
                                    0.,
                                    0.,
                                ]);
                            }
                        }
                        1 => self.countdown(now, &mut actions),
                        2 => {
                            let completed = self.lap(now, arg(2));
                            if self.word(1) == 4 && args[1] > args[3] && self.word(3) == 0 {
                                self.set(3, now);
                                self.set(4, now.wrapping_sub(self.word(2)));
                                actions.push([8., self.state[4], 0., 0., 0.]);
                                actions.push([9., 0., 0., 0., 0.]);
                                actions.push([
                                    10.,
                                    f64::from(self.finish_outcome() == FinishOutcome::BeatTarget),
                                    0.,
                                    0.,
                                    0.,
                                ]);
                            } else if completed {
                                if arg(2) == arg(4) {
                                    if self.word(10) == 0 {
                                        self.set(10, 1);
                                        actions.push([11., 0., 0., 0., 0.]);
                                    }
                                } else if arg(2) > 1 {
                                    actions.push([12., args[2], 0., 0., 0.]);
                                }
                            }
                        }
                        3 if now > self.word(3).wrapping_add(3000) => {
                            self.set(0, 4);
                            self.result_started_at = Some(now);
                            let elapsed = self.state[4];
                            let previous = self.previous_best();
                            actions.push([
                                13.,
                                elapsed,
                                previous.unwrap_or(-1.),
                                self.result_best(elapsed),
                                f64::from(
                                    self.records.eligible()
                                        && previous
                                            .is_none_or(|best| elapsed.round() < best.round()),
                                ),
                            ]);
                        }
                        4 if self.word(11) == 0 && now > self.word(3).wrapping_add(8000) => {
                            self.set(11, 1);
                            actions.push([14., 0., 0., 0., 0.]);
                        }
                        _ => {}
                    }
                }
            }
            3 => {
                let allow_countdown = args.get(1).copied().unwrap_or(0.) != 0.;
                actions = self.toggle_pause(arg(0), allow_countdown, false);
            }
            4 => result = self.effective(arg(0)) as f64,
            5 => {
                if self.word(0) == 2 && self.word(3) != 0 {
                    self.set(0, 3);
                }
            }
            6 => result = in_start_boost_window(self.word(2), arg(0)) as u8 as f64,
            7 => result = self.lap(arg(0), arg(1)) as u8 as f64,
            8 => {
                self.result_started_at = None;
                self.state.copy_from_slice(&args[..STATE]);
                self.resume_phase = 2;
                self.set(0, 5);
                self.set(3, 0);
                self.set(4, 0);
                self.set(11, 0);
                self.set(9, arg(STATE + 1));
                self.set(8, self.word(9).wrapping_sub(arg(STATE)));
            }
            10 => {
                if args[1] != 0. {
                    self.origin.get_or_insert(args[0]);
                }
                result = self.raw_time(args[0]) as f64;
            }
            11 => {
                self.origin = if args[0] != 0. { Some(args[1]) } else { None };
            }
            12 => result = self.elapsed(args[0]),
            13 => {
                let time = arg(0);
                let mut reset = false;
                if args[1] == 0. {
                    self.low_speed = 0;
                } else {
                    if self.low_speed == 0 {
                        self.low_speed = time;
                    }
                    if time as f64 - self.low_speed as f64 > 2000. {
                        self.low_speed = 0;
                        reset = true;
                    }
                }
                result = self.low_speed as f64 + if reset { 4294967296. } else { 0. };
            }
            14 => {
                self.low_speed = arg(0);
            }
            20 => {
                if let Some(&value) = args
                    .first()
                    .filter(|_| self.records != RecordEligibility::Restricted)
                {
                    self.records = if value == 0. {
                        RecordEligibility::Eligible
                    } else {
                        RecordEligibility::Assisted
                    };
                }
                result = f64::from(self.records.eligible());
            }
            RESTRICT_RACE_RECORDS => {
                self.records = RecordEligibility::Restricted;
            }
            SET_RACE_RECORD_TARGET => {
                if !(0. ..=f64::from(u32::MAX)).contains(&args[0]) {
                    return Err("Invalid race record target");
                }
                self.state[12] = args[0];
                self.state[13] = f64::from(args[0] > 0.);
            }
            _ => unreachable!(),
        }
        Ok((result, actions))
    }
}
#[derive(Resource, Default)]
pub struct Sessions {
    next: u32,
    entries: BTreeMap<u32, RaceHandle>,
}
/// A cold reservation precedes any road/kart bootstrap writes. Views and
/// clock-only lifecycles may coexist; the numerical columns have one Driver.
// Claiming a driver must not move the large lifecycle and frame columns
// into a second table. This marker is only queried by entity on admission.
#[derive(Component)]
#[component(storage = "SparseSet")]
struct DrivingClaim;

pub(crate) fn claim_driving(world: &mut World, session: u32, race: u32) -> core::Result<()> {
    let owner = world
        .get_resource::<crate::simulation::Owner>()
        .ok_or("Stale simulation session")?;
    if !owner.active || owner.generation != session {
        return Err("Stale simulation session");
    }
    let entity = race_entity(world, session, race).ok_or("Stale native race")?;
    let life = world.get::<Lifecycle>(entity).ok_or("Stale native race")?;
    if life.has_driver() {
        return Err("Native race already configured");
    }
    if iter(world).any(|(id, generation, life)| {
        generation == session
            && id != race
            && (life.has_driver()
                || race_entity(world, session, id)
                    .is_some_and(|entity| world.get::<DrivingClaim>(entity).is_some()))
    }) {
        return Err("Simulation already has a driving owner");
    }
    world.entity_mut(entity).insert(DrivingClaim);
    Ok(())
}
impl Sessions {
    pub(crate) fn indexed_entity(&self, session: u32, race: u32) -> Option<Entity> {
        let handle = self.entries.get(&race)?;
        (handle.session == session).then_some(handle.entity)
    }
}
/// Observation borrows the actual owner components. Draining each consumable
/// edge remains an explicit method at its original projection phase.
#[derive(SystemParam)]
pub(crate) struct ObservationOwnerParams<'w, 's> {
    simulation: Res<'w, crate::simulation::Owner>,
    sessions: Res<'w, Sessions>,
    rows: Query<'w, 's, (&'static RaceIdentity, &'static mut Lifecycle)>,
}
pub(crate) type DriverParams<'w, 's> = ObservationOwnerParams<'w, 's>;
impl ObservationOwnerParams<'_, '_> {
    pub(crate) fn has_driver(&self, session: u32) -> bool {
        self.sessions.entries.iter().any(|(race, handle)| {
            handle.session == session
                && self.rows.get(handle.entity).is_ok_and(|(identity, life)| {
                    identity.session == session && identity.handle == *race && life.has_driver()
                })
        })
    }
    pub(crate) fn route_presentation(
        &self,
        session: u32,
    ) -> Option<openkart_simulation::race_driver::RoutePresentation> {
        self.sessions.entries.iter().find_map(|(race, handle)| {
            if handle.session != session {
                return None;
            }
            let (identity, life) = self.rows.get(handle.entity).ok()?;
            if identity.session != session || identity.handle != *race {
                return None;
            }
            Some(life.driver.as_ref()?.route_presentation)
        })
    }
    pub(crate) fn giant_scale(&self, session: u32, race: u32) -> Option<[f64; 3]> {
        let entity = self.sessions.indexed_entity(session, race)?;
        let (identity, life) = self.rows.get(entity).ok()?;
        if identity.session != session || identity.handle != race {
            return None;
        }
        Some(life.multiplayer.as_ref()?.giant.as_ref()?.scale())
    }
    pub(crate) fn warp_active_or_pending(&self, session: u32, race: u32) -> bool {
        let Some(entity) = self.sessions.indexed_entity(session, race) else {
            return false;
        };
        let Ok((identity, life)) = self.rows.get(entity) else {
            return false;
        };
        if identity.session != session || identity.handle != race {
            return false;
        }
        if let Some(m) = life.multiplayer.as_ref() {
            m.warp.phase != 0 || !m.warp_actions.is_empty()
        } else if let Some(w) = life.warp.as_ref() {
            w.active_or_pending()
        } else {
            false
        }
    }

    pub(crate) fn validate(&self, session: u32) -> Result<(), RuntimeError> {
        if self.simulation.active && self.simulation.generation == session {
            Ok(())
        } else {
            Err(error("Stale simulation session"))
        }
    }
    fn entity(&self, session: u32, race: u32) -> Result<Entity, RuntimeError> {
        if !self.simulation.active || self.simulation.generation != session {
            return Err(error("Stale simulation session"));
        }
        let handle = self
            .sessions
            .entries
            .get(&race)
            .ok_or_else(|| error("Stale native race"))?;
        if handle.session != session {
            return Err(error("Foreign native race"));
        }
        let (identity, _) = self
            .rows
            .get(handle.entity)
            .map_err(|_| error("Stale native race"))?;
        if identity.session != session || identity.handle != race {
            return Err(error("Stale native race"));
        }
        Ok(handle.entity)
    }
    pub(crate) fn take_expired(
        &mut self,
        session: u32,
        race: u32,
    ) -> Result<Vec<u32>, RuntimeError> {
        let entity = self.entity(session, race)?;
        let (_, mut life) = self
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        let driver = if let Some(multi) = &mut life.multiplayer {
            &mut multi.driver
        } else {
            life.driver
                .as_mut()
                .ok_or_else(|| error("Native race is unconfigured"))?
        };
        Ok(driver.take_expired_event_effects())
    }
    pub(crate) fn collision_scale(
        &self,
        session: u32,
        race: u32,
    ) -> Result<[f64; 3], RuntimeError> {
        let entity = self.entity(session, race)?;
        let (_, life) = self
            .rows
            .get(entity)
            .map_err(|_| error("Stale native race"))?;
        let driver = if let Some(multi) = &life.multiplayer {
            &multi.driver
        } else {
            life.driver
                .as_ref()
                .ok_or_else(|| error("Native race is unconfigured"))?
        };
        Ok(driver.collision_scale())
    }
    pub(crate) fn rule_observation(
        &mut self,
        session: u32,
        race: u32,
    ) -> Result<Option<serde_json::Value>, RuntimeError> {
        let entity = self.entity(session, race)?;
        let (_, mut life) = self
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        Ok(closed::rule_observation_owner(&mut life))
    }
    pub(crate) fn rule_sideband(
        &mut self,
        session: u32,
        race: u32,
        generation: u32,
        cached: Option<&closed::RuleObservationCache>,
    ) -> Result<closed::RuleSidebandObservation, RuntimeError> {
        let entity = self.entity(session, race)?;
        let (_, mut life) = self
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        Ok(closed::observe_resident_sideband(
            &mut life, generation, cached,
        ))
    }
    pub(crate) fn with_driver<K: core::Kernel, T>(
        &mut self,
        session: u32,
        race: u32,
        kernel: &mut K,
        run: impl FnOnce(&mut openkart_simulation::race_driver::DriverKernel<'_, K>) -> core::Result<T>,
    ) -> Result<T, RuntimeError> {
        let entity = self.entity(session, race)?;
        let (_, mut life) = self
            .rows
            .get_mut(entity)
            .map_err(|_| error("Stale native race"))?;
        let driver = if let Some(multi) = life.multiplayer.as_mut() {
            &mut multi.driver
        } else {
            life.driver
                .as_mut()
                .ok_or_else(|| error("Native race is unconfigured"))?
        };
        run(&mut driver.with_kernel(kernel)).map_err(error)
    }
    pub(crate) fn ai_pose(
        &self,
        session: u32,
        actor: u32,
        modes: &crate::race_modes::ModeParams<'_, '_>,
    ) -> Option<([f64; 3], [[f64; 3]; 3])> {
        for (race, handle) in &self.sessions.entries {
            if handle.session != session {
                continue;
            }
            let Ok((identity, life)) = self.rows.get(handle.entity) else {
                continue;
            };
            if identity.session != session || identity.handle != *race {
                continue;
            }
            if let Some(id) = closed::owner_scenario(life) {
                return modes.scenario_pose(id, actor);
            }
        }
        for (race, handle) in &self.sessions.entries {
            if handle.session != session {
                continue;
            }
            let Ok((identity, life)) = self.rows.get(handle.entity) else {
                continue;
            };
            if identity.session != session || identity.handle != *race {
                continue;
            }
            let fleet = life
                .ai
                .as_ref()
                .or_else(|| life.multiplayer.as_ref()?.ai.as_ref());
            if let Some(pose) = fleet.and_then(|fleet| modes.ai_pose(fleet, actor)) {
                return Some(pose);
            }
        }
        None
    }
    pub(crate) fn driving_effects_active(&self, session: u32) -> bool {
        self.sessions.entries.iter().any(|(race, handle)| {
            handle.session == session
                && self.rows.get(handle.entity).is_ok_and(|(identity, life)| {
                    identity.handle == *race && life.clock.state[0] == 2.
                })
        })
    }
    pub(crate) fn lamp_inputs(&mut self, session: u32) -> Option<(bool, bool)> {
        for (race, handle) in &self.sessions.entries {
            if handle.session != session {
                continue;
            }
            let Ok((identity, mut life)) = self.rows.get_mut(handle.entity) else {
                continue;
            };
            if identity.session != session || identity.handle != *race {
                continue;
            }
            let input = life.clock.input.command(0, &[]).ok()?;
            return Some((input[16] != 0., input[17] != 0.));
        }
        None
    }
    pub(crate) fn ai_actor_input(
        &mut self,
        session: u32,
        actor: u32,
        time: u32,
        modes: &mut crate::race_modes::ModeParams<'_, '_>,
    ) -> Option<[f64; 64]> {
        for (race, handle) in &self.sessions.entries {
            if handle.session != session {
                continue;
            }
            let Ok((identity, life)) = self.rows.get(handle.entity) else {
                continue;
            };
            if identity.session != session || identity.handle != *race {
                continue;
            }
            if let Some(id) = closed::owner_scenario(life) {
                return modes.scenario_actor_input(id, actor, time);
            }
        }
        for (race, handle) in &self.sessions.entries {
            if handle.session != session {
                continue;
            }
            let Ok((identity, mut life)) = self.rows.get_mut(handle.entity) else {
                continue;
            };
            if identity.session != session || identity.handle != *race {
                continue;
            }
            let life = &mut *life;
            let fleet = life
                .ai
                .as_mut()
                .or_else(|| life.multiplayer.as_mut()?.ai.as_mut());
            if let Some(fleet) = fleet {
                return modes.ai_actor_input(fleet, actor, time);
            }
        }
        None
    }
}
#[derive(Component, Clone, Copy)]
pub struct RaceIdentity {
    pub session: u32,
    pub handle: u32,
}
#[derive(Clone, Copy)]
struct RaceHandle {
    session: u32,
    entity: Entity,
}

/// ABI handles never recycle; the indexed Entity additionally validates its
/// generation and identity, so a reused ECS slot cannot revive an old handle.
pub fn race_entity(world: &World, session: u32, race: u32) -> Option<Entity> {
    let entry = world.get_resource::<Sessions>()?.entries.get(&race)?;
    if entry.session != session {
        return None;
    }
    let identity = world.get::<RaceIdentity>(entry.entity)?;
    (identity.session == session && identity.handle == race).then_some(entry.entity)
}
pub fn read(world: &World, session: u32, race: u32) -> Option<&Lifecycle> {
    world.get::<Lifecycle>(race_entity(world, session, race)?)
}
fn read_mut(world: &mut World, session: u32, race: u32) -> Option<Mut<'_, Lifecycle>> {
    let entity = race_entity(world, session, race)?;
    world.get_mut::<Lifecycle>(entity)
}
/// A simulation session admits only one driving owner (claim_driving).
pub(crate) fn audio_driver(world: &World) -> Option<(u32, u32, bool)> {
    let owner = world.get_resource::<crate::simulation::Owner>()?;
    iter(world).find_map(|(race, session, life)| {
        if session != owner.generation || !owner.active {
            return None;
        }
        let driver = life
            .multiplayer
            .as_ref()
            .map(|multi| &multi.driver)
            .or(life.driver.as_ref())?;
        Some((session, race, driver.visual_scale_mode() != 0))
    })
}

fn iter(world: &World) -> impl Iterator<Item = (u32, u32, &Lifecycle)> {
    world
        .get_resource::<Sessions>()
        .into_iter()
        .flat_map(|s| s.entries.iter())
        .filter_map(move |(id, entry)| {
            read(world, entry.session, *id).map(|life| (*id, entry.session, life))
        })
}
fn find_race(world: &World, session: u32, predicate: impl Fn(&Lifecycle) -> bool) -> Option<u32> {
    iter(world)
        .find(|(_, generation, life)| *generation == session && predicate(life))
        .map(|(id, _, _)| id)
}
pub fn has_native(world: &World, session: u32) -> bool {
    find_race(world, session, Lifecycle::has_driver).is_some()
}

pub(crate) fn route_presentation(
    world: &World,
    session: u32,
) -> Option<openkart_simulation::race_driver::RoutePresentation> {
    let race = find_race(world, session, |life| life.driver.is_some())?;
    Some(
        read(world, session, race)?
            .driver
            .as_ref()?
            .route_presentation,
    )
}
fn resolve(
    world: &World,
    session: u32,
    race: u32,
    stale: &str,
    foreign: &str,
) -> Result<Entity, RuntimeError> {
    let entry = world
        .get_resource::<Sessions>()
        .and_then(|s| s.entries.get(&race))
        .ok_or_else(|| error(stale))?;
    if entry.session != session {
        return Err(error(foreign));
    }
    race_entity(world, session, race)
        .filter(|entity| world.get::<Lifecycle>(*entity).is_some())
        .ok_or_else(|| error(stale))
}
/// Read Driver-owned fields directly from the resident lifecycle component.
/// This scope has no Core/TLS access: cross-domain numerical commands must use
/// the explicitly exclusive command path until their full query context moves.
pub(crate) fn inspect_driver<T>(
    world: &World,
    session: u32,
    race: u32,
    run: impl FnOnce(&openkart_simulation::race_driver::Driver) -> Result<T, &'static str>,
) -> Result<T, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let entity = resolve(
        world,
        session,
        race,
        "Stale native race",
        "Foreign native race",
    )?;
    let life = world.get::<Lifecycle>(entity).unwrap();
    let driver = if let Some(multi) = life.multiplayer.as_ref() {
        &multi.driver
    } else {
        life.driver
            .as_ref()
            .ok_or_else(|| error("Native race is unconfigured"))?
    };
    run(driver).map_err(error)
}
/// Mutate only local Driver fields, retaining the lifecycle on its Entity.
/// Used for observation edge draining/body-scale configuration, never for
/// numerical simulation, scene callbacks or route continuations.
pub(crate) fn edit_driver_local<T>(
    world: &mut World,
    session: u32,
    race: u32,
    run: impl FnOnce(&mut openkart_simulation::race_driver::Driver) -> Result<T, &'static str>,
) -> Result<T, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let entity = resolve(
        world,
        session,
        race,
        "Stale native race",
        "Foreign native race",
    )?;
    let mut life = world.get_mut::<Lifecycle>(entity).unwrap();
    let life = &mut *life;
    let driver = if let Some(multi) = life.multiplayer.as_mut() {
        &mut multi.driver
    } else {
        life.driver
            .as_mut()
            .ok_or_else(|| error("Native race is unconfigured"))?
    };
    run(driver).map_err(error)
}
/// Cold registration only: constructing Driver/AI owners still needs the legacy
/// constructor's explicit World scope. Native advance/control/warp/rule/network
/// and observation phases borrow the resident Lifecycle through DriverParams.
/// Cold Result failures restore the same authoritative component.
fn with_lifecycle<T>(
    world: &mut World,
    session: u32,
    race: u32,
    stale: &str,
    foreign: &str,
    run: impl FnOnce(&mut World, &mut Lifecycle) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let entity = resolve(world, session, race, stale, foreign)?;
    let mut life = world
        .entity_mut(entity)
        .take::<Lifecycle>()
        .ok_or_else(|| error(stale))?;
    let result = run(world, &mut life);
    world.entity_mut(entity).insert(life);
    result
}
// Optimization note (lifecycle-cold-construction): native requested simulation uses
// resident Query fields and typed KernelParams. The remaining selected-component
// extraction is restricted to cold constructor/registration callbacks, where
// legacy constructors can spawn their actual asset/AI owners. Removing this
// constructor bridge is NOT_MEASURED; preserve cold failure cleanup, identity,
// cancellation and registration order without reintroducing a hot World scope.
fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
pub fn create(
    world: &mut World,
    session: u32,
    best: &[f64],
    skip: bool,
) -> Result<u32, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if best.len() > 1 || best.iter().any(|v| !v.is_finite() || *v < 0.) {
        return Err(error("Invalid previous race result"));
    }
    let id = {
        let mut sessions = world.resource_mut::<Sessions>();
        if sessions.entries.len() >= 32 {
            return Err(error("Race session budget"));
        }
        let id = sessions
            .next
            .checked_add(1)
            .ok_or_else(|| error("Race session handle budget"))?;
        sessions.next = id;
        id
    };
    let entity = world
        .spawn((
            RaceIdentity {
                session,
                handle: id,
            },
            crate::ecs_ownership::race_scope(session, id),
            Lifecycle::new(best.first().copied(), skip),
            crate::engine_frame::Frame::default(),
        ))
        .id();
    world
        .resource_mut::<Sessions>()
        .entries
        .insert(id, RaceHandle { session, entity });
    Ok(id)
}
pub fn command(
    world: &mut World,
    session: u32,
    id: u32,
    op: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if (15..=19).contains(&op) {
        return practice::command(world, session, id, op, values);
    }
    let entity = resolve(
        world,
        session,
        id,
        "Stale race session",
        "Foreign race session",
    )?;
    if op == 9 {
        if !values.is_empty() {
            return Err(error("Race disposal arguments"));
        }
        practice::release_race(world, session, id);
        crate::race_modes::release_race(world, session, id);
        world.resource_mut::<Sessions>().entries.remove(&id);
        world.despawn(entity);
        crate::race_frame::release(world, session, id);
        crate::engine_frame::release(world, session, id);
        crate::ecs_ownership::release_race(world, session, id);
        core::flush_entity_retirements(world);
        return Ok(vec![]);
    }
    world
        .get_mut::<Lifecycle>(entity)
        .unwrap()
        .command(op, values)
        .map_err(error)
}
pub fn input_command(
    world: &mut World,
    session: u32,
    id: u32,
    op: u32,
    args: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let entity = resolve(world, session, id, "Stale race input", "Foreign race input")?;
    world
        .get_mut::<Lifecycle>(entity)
        .unwrap()
        .input
        .command(op, args)
        .map_err(error)
}
pub fn coordinator_command(
    world: &mut World,
    session: u32,
    id: u32,
    op: u32,
    args: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let entity = resolve(
        world,
        session,
        id,
        "Stale race coordinator",
        "Foreign race coordinator",
    )?;
    world
        .get_mut::<Lifecycle>(entity)
        .unwrap()
        .coordinator
        .command(op, args)
        .map_err(error)
}
pub fn clear(world: &mut World) {
    practice::clear(world);
    let entries = std::mem::take(&mut world.resource_mut::<Sessions>().entries);
    for (race, entry) in entries {
        crate::race_modes::release_race(world, entry.session, race);
        world.despawn(entry.entity);
        crate::ecs_ownership::release_race(world, entry.session, race);
    }
    core::flush_entity_retirements(world);
}

#[cfg(test)]
mod countdown_pause {
    use super::{Clock, Lifecycle};

    #[test]
    fn start_boost_window_includes_both_endpoints_and_keeps_clock_word_limits() {
        let mut clock = Clock::new(None, false);
        for (start, now, expected) in [
            (0, 0., false),
            (10_000, 9899., false),
            (10_000, 9900., true),
            (10_000, 10_000., true),
            (10_000, 10_100.9, true),
            (10_000, 10_101., false),
            (100, 0., true),
            (99, 99., false),
            (u32::MAX - 100, f64::from(u32::MAX), true),
            (u32::MAX - 99, f64::from(u32::MAX), false),
        ] {
            clock.state[2] = f64::from(start);
            let (result, _) = clock.execute(6, &[now]).unwrap();
            assert_eq!(result != 0., expected, "start={start}, now={now}");
        }
    }

    #[test]
    fn menu_pause_during_countdown_returns_to_countdown() {
        let mut clock = Clock::new(None, false);
        clock.command(2, &[0., 0., 0., 0., 0.]).unwrap();
        assert_eq!(clock.state[0], 1.);
        clock.command(3, &[1000., 1.]).unwrap();
        assert_eq!(clock.state[0], 5.);
        clock.command(3, &[1600.]).unwrap();
        assert_eq!(clock.state[0], 1.);
    }

    #[test]
    fn countdown_stays_running_without_the_menu_flag() {
        let mut clock = Clock::new(None, false);
        clock.command(2, &[0., 0., 0., 0., 0.]).unwrap();
        clock.command(3, &[1000.]).unwrap();
        assert_eq!(clock.state[0], 1.);
    }

    #[test]
    fn hud_countdown_retains_its_anchor_and_effective_time_in_menu_pause() {
        let mut clock = Clock::new(None, false);
        for time in [10000., 11000., 14000.] {
            clock.command(2, &[time, 0., 0., 0., 0.]).unwrap();
        }
        let started = clock.hud_timing(14500, false);
        assert_eq!(started.countdown.control_start_ms, Some(14000.));
        assert_eq!(started.countdown.seconds_remaining, 3);
        clock.command(3, &[14500., 1.]).unwrap();
        let paused = clock.hud_timing(15900, false);
        assert!(paused.paused);
        assert_eq!(paused.time_ms, started.time_ms);
        assert_eq!(paused.countdown, started.countdown);
        assert_eq!(paused.elapsed_ms, 0.);
        clock.command(3, &[16000.]).unwrap();
        let resumed = clock.hud_timing(15500, false);
        assert!(!resumed.paused);
        assert_eq!(resumed.countdown.control_start_ms, Some(14000.));
        assert_eq!(resumed.countdown.seconds_remaining, 2);
    }

    #[test]
    fn only_an_unfinished_field_can_pause_a_personal_finish() {
        use openkart_race_hud::presentation::{PauseCommand, PauseIntent};
        for phase in [3, 4] {
            let mut life = Lifecycle::new(None, false);
            life.clock.set(0, phase);
            life.clock.set(3, 15_000);
            assert_eq!(life.pause_command(PauseIntent::Escape, false), None);
            assert!(life.clock.toggle_pause(16_000, true, false).is_empty());
            assert_eq!(life.clock.word(0), phase);
            assert_eq!(
                life.pause_command(PauseIntent::Escape, true),
                Some(PauseCommand::Pause)
            );
            life.clock.toggle_pause(16_000, true, true);
            assert_eq!(life.clock.word(0), 5);
            assert_eq!(life.clock.effective(30_000), 16_000);
            life.clock.toggle_pause(30_000, true, true);
            assert_eq!(life.clock.word(0), phase);
            assert_eq!(life.clock.word(3), 15_000);
            assert_eq!(life.clock.effective(30_016), 16_016);
        }
    }

    #[test]
    fn racing_pause_still_resumes_racing() {
        let mut clock = Clock::new(None, false);
        clock.state[0] = 2.;
        clock.command(3, &[10.]).unwrap();
        assert_eq!(clock.state[0], 5.);
        clock.command(3, &[20.]).unwrap();
        assert_eq!(clock.state[0], 2.);
    }

    #[test]
    fn historical_hud_projects_captured_driving_time_without_rebasing_the_live_clock() {
        let mut race = Lifecycle::new(None, false);
        for time in [10000., 11000., 14000., 15000., 16000., 17000.] {
            race.clock.command(2, &[time, 1., 1., 3., 3.]).unwrap();
        }
        let selected = 20219.;
        let checkpoint = race.clock.state;
        assert!(race.historical_hud_timing(selected).is_err());
        race.clock.command(3, &[22285.]).unwrap();
        let phase_before = race.clock.hud_timing(23000, false);
        assert_eq!((phase_before.phase, phase_before.elapsed_ms), (5, 5285.));

        let historical = race.historical_hud_timing(selected).unwrap();
        assert!(historical.paused);
        assert_eq!(
            (historical.phase, historical.time_ms, historical.elapsed_ms),
            (2, selected, 3219.)
        );
        assert_eq!(historical.countdown.control_start_ms, Some(14000.));
        assert!(!historical.countdown.visible);
        let go_tail = race.historical_hud_timing(17050.).unwrap();
        assert_eq!(
            go_tail.countdown.scene_start(go_tail.time_ms, 3200.),
            Some(14000.)
        );
        assert_eq!(historical.countdown.scene_start(selected, 3200.), None);
        assert_eq!(race.clock.hud_timing(23000, false), phase_before);

        race.clock.command(3, &[23685.]).unwrap();
        let cancelled = race.clock.hud_timing(22285, false);
        assert_eq!((cancelled.phase, cancelled.elapsed_ms), (2, 5285.));
        assert!(!cancelled.paused);

        // The practice restore uses the existing clock command before the
        // browser accepts the restored observation and resumes driving.
        let mut words = checkpoint.to_vec();
        words.extend([selected, 26865.]);
        race.clock.command(8, &words).unwrap();
        race.clock.command(3, &[26865.]).unwrap();
        let confirmed = race.clock.hud_timing(selected as u32, false);
        assert_eq!((confirmed.phase, confirmed.elapsed_ms), (2, 3219.));
        assert!(!confirmed.paused);

        race.clock.set(3, 25000);
        race.clock.command(3, &[25500.]).unwrap();
        assert!(race.historical_hud_timing(selected).is_err());
    }
}

// Optimization note (m5-lifecycle-packets): preserve host uint32 wrap and the original
// one-countdown-cue-per-tick ordering. A larger native driving tick can fuse
// effective-time/tick/actions without changing callback order. Gains NOT_MEASURED;
// require wrap, pause/rewind, equal records, result callbacks and whole-frame A/B.

/// Validate without allocating a request slot or temporarily swapping core TLS.
pub(crate) fn validate_frame_owner(
    world: &World,
    session: u32,
    race: u32,
) -> Result<Entity, RuntimeError> {
    crate::simulation::validate(world, session)?;
    let entity = resolve(
        world,
        session,
        race,
        "Stale EngineFrame race",
        "Foreign EngineFrame race",
    )?;
    let life = world.get::<Lifecycle>(entity).unwrap();
    if !life.has_driver() {
        return Err(error("EngineFrame race is unconfigured"));
    }
    Ok(entity)
}

#[cfg(test)]
mod entity_tests;

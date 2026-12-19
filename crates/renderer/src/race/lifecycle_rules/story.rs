//! Story, license and time-attack orchestration with borrowed gameplay owners.
mod phases;
use super::*;
use openkart_rules::lesson::{LicenseObjective, LicenseObjectiveObservation};

// Optimization note (lifecycle-callback-continuations): callbacks retain exact original
// synchronous seams, including nested bounded reentry and field setters. Rust
// emits one effect at a time rather than guessing callback observations; typed
// effect batches are NOT_MEASURED. Require independent order/state/rank/pause,
// failed callbacks, release/reentry and CPU/full-frame GPU A/B before merging.
#[derive(Default)]
pub(super) struct StoryFlags {
    checkpoint_failed: bool,
    checkpoint_complete: bool,
    knockout_failed: bool,
    knockout_complete: bool,
    pursuit_failed: bool,
    pursuit_complete: bool,
    ai_failed: bool,
    goals_met: bool,
    pub(super) magnet_used: bool,
    shield_blocked: bool,
    devil_encountered: bool,
    water_sequence_entered: bool,
    speed_booster_used: bool,
    slots_reordered: bool,
    item_changed: bool,
    pub(super) coins_used: usize,
    pub(super) targets: Vec<TargetFlags>,
}

impl StoryFlags {
    pub(super) fn targets(wire: &Value) -> Vec<TargetFlags> {
        wire.as_array()
            .into_iter()
            .flatten()
            .map(|row| TargetFlags {
                damage: boolean_or_false(&row["damage"]),
                hit: boolean_or_false(&row["hit"]),
                struck: boolean_or_false(&row["struck"]),
            })
            .collect()
    }

    pub(super) fn magnet_used(wire: &Value) -> bool {
        wire.as_array()
            .is_some_and(|items| items.iter().any(|value| value.as_f64() == Some(5.)))
    }

    pub(super) fn coins_used(wire: &Value) -> usize {
        wire.as_array()
            .into_iter()
            .flatten()
            .filter(|value| value.as_bool() == Some(true))
            .count()
    }

    pub(super) fn from_wire(flags: &Value) -> Self {
        Self {
            checkpoint_failed: boolean_or_false(&flags["checkpointFailed"]),
            checkpoint_complete: boolean_or_false(&flags["checkpointComplete"]),
            knockout_failed: boolean_or_false(&flags["knockoutFailed"]),
            knockout_complete: boolean_or_false(&flags["knockoutComplete"]),
            pursuit_failed: boolean_or_false(&flags["pursuitFailed"]),
            pursuit_complete: boolean_or_false(&flags["pursuitComplete"]),
            ai_failed: boolean_or_false(&flags["aiFailed"]),
            goals_met: boolean_or_false(&flags["goalsMet"]),
            magnet_used: Self::magnet_used(&flags["itemUses"]),
            shield_blocked: boolean_or_false(&flags["shieldBlocked"]),
            devil_encountered: boolean_or_false(&flags["devilEncountered"]),
            water_sequence_entered: boolean_or_false(&flags["waterSequenceEntered"]),
            speed_booster_used: boolean_or_false(&flags["speedBoosterUsed"]),
            slots_reordered: boolean_or_false(&flags["slotsReordered"]),
            item_changed: boolean_or_false(&flags["itemChanged"]),
            coins_used: Self::coins_used(&flags["coinsUsed"]),
            targets: Self::targets(&flags["targets"]),
        }
    }
    pub(super) fn objective_observation(&self) -> LicenseObjectiveObservation<'_> {
        LicenseObjectiveObservation {
            targets: &self.targets,
            magnet_used: self.magnet_used,
            shield_blocked: self.shield_blocked,
            devil_encountered: self.devil_encountered,
            water_sequence_entered: self.water_sequence_entered,
            speed_booster_used: self.speed_booster_used,
            slots_reordered: self.slots_reordered,
            item_changed: self.item_changed,
            goals_met: self.goals_met,
        }
    }
}

#[derive(Clone, Default, PartialEq)]
struct LinkedModes {
    checkpoint: Option<CheckpointSnapshot>,
    knockout: Option<KnockoutSnapshot>,
    pursuit: Option<ChallengerSnapshot>,
    ai: Option<crate::scenario_ai::ScenarioInfo>,
    items: Option<crate::story_item_authority::LicenseFlags>,
    coins: Option<crate::license_coins::CoinObservation>,
}

#[derive(Default)]
pub(super) struct LinkedFrame {
    pub(super) raw_now: f64,
    pub(super) knockout: Option<KnockoutUpdate>,
    pub(super) pursuit: Option<Result<ChallengerSample, &'static str>>,
}

pub(crate) struct DriverStoryFrame {
    pub timing: StoryFrame,
    pub observed_lap: Option<f64>,
    pub observation: LessonObservation,
    pub speed_booster_used: bool,
    pub knockout: Option<Vec<KnockoutRow>>,
    pub pursuit: Option<PursuitFrame>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct StorySnapshot {
    clock: [f64; 15],
    pub passed: Option<bool>,
    route_hints: Vec<StoryAction>,
    lesson: Option<Lesson>,
    modes: LinkedModes,
}

impl StorySnapshot {
    pub(crate) fn copy_clock(&self, target: &mut [f64; 15]) -> Result<(), &'static str> {
        let has_best = self.clock[13] != 0. && self.clock[12].is_finite();
        for (index, value) in self.clock.into_iter().enumerate() {
            target[index] = match index {
                10 | 11 | 14 => (value != 0.) as u8 as f64,
                12 if !has_best => 0.,
                13 => has_best as u8 as f64,
                _ if value.is_finite() => value,
                _ => return Err("Invalid native rule clock"),
            };
        }
        Ok(())
    }

    pub(crate) fn retired(&self, id: u32) -> bool {
        self.modes
            .knockout
            .as_ref()
            .is_some_and(|state| state.retired.contains(&(id as usize)))
    }

    pub(crate) fn wire(&self) -> Value {
        story_wire(
            &self.clock,
            self.passed,
            &self.route_hints,
            self.lesson.as_ref(),
            &self.modes,
        )
    }
}

fn story_wire(
    clock: &[f64; 15],
    passed: Option<bool>,
    route_hints: &[StoryAction],
    lesson: Option<&Lesson>,
    modes: &LinkedModes,
) -> Value {
    json!({
        "phase": clock[0],
        "countdownSubstate": clock[1],
        "startAtMs": clock[2],
        "finishAtMs": clock[3],
        "finishElapsedMs": clock[4],
        "bestLapMs": clock[5],
        "lapState": {"bestLapMs": clock[5], "timedLap": clock[6], "lapStartedAtMs": clock[7]},
        "pausedTotalMs": clock[8],
        "pauseAnchorRawMs": clock[9],
        "finalLapShown": clock[10] != 0.,
        "returnedToReady": clock[11] != 0.,
        "previousBestMs": (clock[13] != 0.).then_some(clock[12]),
        "skipIntro": clock[14] != 0.,
        "passed": passed,
        "routeHints": route_hints,
        "lessonState": lesson,
        "checkpointState": modes.checkpoint,
        "knockoutState": modes.knockout,
        "pursuitState": modes.pursuit,
        "aiState": modes.ai,
        "itemState": modes.items,
        "coinState": modes.coins,
    })
}

impl LinkedFrame {
    pub(super) fn from_wire(frame: &Value, config: &StoryConfig) -> Self {
        Self {
            raw_now: number_or_zero(&frame["rawNowMs"]),
            knockout: (config.knockout != 0 && !frame["knockoutRows"].is_null()).then(|| {
                KnockoutUpdate::read(
                    number_or_zero(&frame["routeProgress"]),
                    &frame["knockoutRows"],
                )
            }),
            pursuit: (config.pursuit != 0 && !frame["pursuit"].is_null())
                .then(|| ChallengerSample::read_linked_pursuit(&frame["pursuit"])),
        }
    }
}

pub(crate) struct Story {
    kind: StoryKind,
    life: crate::race_lifecycle::Lifecycle,
    config: StoryConfig,
    objective: Option<LicenseObjective>,
    passed: Option<bool>,
    route_hints: Vec<StoryAction>,
    lesson_state: Option<Lesson>,
    linked_modes: LinkedModes,
}

pub(super) struct StoryInit {
    pub(super) kind: StoryKind,
    pub(super) config: StoryConfig,
    objective: Option<LicenseObjective>,
    pub(super) previous_best: Option<f64>,
    pub(super) skip_intro: bool,
}

impl StoryInit {
    pub(super) fn read(kind: &str, v: &Value) -> Result<Self, RuntimeError> {
        let limit = number_or_zero(&v["timeLimit"]);
        if limit < 0. || limit > u32::MAX as f64 || limit.fract() != 0. {
            return Err(err("Invalid story time limit"));
        }
        let collision = number_or_zero(&v["collisionLimit"]);
        if collision < 0. || collision.fract() != 0. {
            return Err(err("Invalid story collision limit"));
        }
        let sum = v["checkpointValues"]
            .as_array()
            .into_iter()
            .flatten()
            .try_fold(limit, |sum, value| {
                value
                    .as_f64()
                    .map(|v| sum + v)
                    .ok_or_else(|| err("Invalid checkpoint time"))
            })?;
        if sum > u32::MAX as f64 {
            return Err(err("Checkpoint time limit overflow"));
        }
        let kind = StoryKind::from_name(kind);
        Ok(Self {
            kind,
            previous_best: if kind == StoryKind::TimeAttack {
                v["previousBestMs"].as_f64()
            } else {
                None
            },
            skip_intro: kind == StoryKind::TimeAttack && boolean_or_false(&v["skipIntro"]),
            config: StoryConfig::from_wire(v),
            objective: serde::Deserialize::deserialize(&v["objective"]).map_err(err)?,
        })
    }
}

impl Story {
    pub(super) fn rule_phase(&self) -> u32 {
        if self.life.state[0].is_finite() {
            self.life.state[0] as u32
        } else {
            0
        }
    }

    pub(super) fn new(init: StoryInit) -> Self {
        Self {
            kind: init.kind,
            life: crate::race_lifecycle::Lifecycle::new(init.previous_best, init.skip_intro),
            config: init.config,
            objective: init.objective,
            passed: None,
            route_hints: vec![],
            lesson_state: None,
            linked_modes: LinkedModes::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn from_wire(kind: &str, wire: &Value) -> Result<Self, RuntimeError> {
        StoryInit::read(kind, wire).map(Self::new)
    }
    pub(super) fn offset(&self) -> f64 {
        self.config.offset
    }
    pub(super) fn limit(&self) -> f64 {
        self.config.limit()
    }
    pub(super) fn replay(&self) -> Option<u32> {
        let start = tick(self.life.state[2]);
        if self.offset() != 0. && start != 0 {
            Some(start.wrapping_sub(self.offset() as i32 as u32))
        } else {
            None
        }
    }
    fn elapsed_at(&self) -> u32 {
        if self.config.pursuit_escape {
            tick(self.life.state[2])
        } else {
            self.replay().unwrap_or(tick(self.life.state[2]))
        }
    }
    pub(super) fn info(&self) -> StoryInfo {
        StoryInfo {
            offset: self.offset(),
            replay_at_ms: self.replay(),
            elapsed_at_ms: self.elapsed_epoch(),
            current_time_limit: self.limit(),
        }
    }
    pub(super) fn snapshot(&self) -> Value {
        story_wire(
            &self.life.state,
            self.passed,
            &self.route_hints,
            self.lesson_state.as_ref(),
            &self.linked_modes,
        )
    }
    pub(crate) fn diagnostics(&self) -> StorySnapshot {
        StorySnapshot {
            clock: self.life.state,
            passed: self.passed,
            route_hints: self.route_hints.clone(),
            lesson: self.lesson_state.clone(),
            modes: self.linked_modes.clone(),
        }
    }
    pub(crate) fn elapsed_epoch(&self) -> Option<u32> {
        if self.config.pursuit_escape {
            None
        } else {
            self.replay()
        }
    }
    pub(crate) fn driver_bindings(&self) -> DriverRuleBindings {
        self.config.driver_bindings()
    }
    pub(crate) fn refresh_resident<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
    ) -> Result<(), RuntimeError> {
        self.refresh_links(world, LinkedFrame::default())
    }
    pub(crate) fn step_resident<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        frame: DriverStoryFrame,
        prelude: bool,
    ) -> Result<Vec<StoryAction>, RuntimeError> {
        let links = if prelude {
            LinkedFrame::default()
        } else {
            LinkedFrame {
                raw_now: frame.timing.raw_now,
                knockout: if self.config.knockout == 0 {
                    None
                } else {
                    frame.knockout.map(|rows| KnockoutUpdate {
                        lap: frame.timing.progress,
                        rows: (2..=8).contains(&rows.len()).then_some(rows),
                    })
                },
                pursuit: if self.config.pursuit == 0 {
                    None
                } else {
                    frame.pursuit.map(ChallengerSample::from_driver)
                },
            }
        };
        self.refresh_links(world, links)?;
        let flags = self.linked_flags(StoryFlags {
            speed_booster_used: frame.speed_booster_used,
            ..Default::default()
        });
        self.step_frame(world, &frame.timing, &frame.observation, &flags, prelude)
    }
    pub(crate) fn reset_story(&mut self) -> Result<Vec<StoryAction>, RuntimeError> {
        self.passed = None;
        self.route_hints.clear();
        self.lesson_state = None;
        Ok(self.base(1, &[])?.1)
    }
    pub(crate) fn pause_story(
        &mut self,
        time: f64,
        allow_countdown: bool,
    ) -> Result<Vec<StoryAction>, RuntimeError> {
        Ok(self.base(3, &[time, allow_countdown as u8 as f64])?.1)
    }
    pub(crate) fn effective_time(&mut self, time: f64) -> Result<f64, RuntimeError> {
        Ok(self.base(4, &[time])?.0)
    }
    pub(crate) fn accept_story(&mut self) -> Result<(), RuntimeError> {
        self.base(5, &[])?;
        Ok(())
    }
    pub(crate) fn booster_window(&mut self, time: f64) -> Result<bool, RuntimeError> {
        Ok(self.base(6, &[time])?.0 != 0.)
    }
    fn base(&mut self, op: u32, args: &[f64]) -> Result<(f64, Vec<StoryAction>), RuntimeError> {
        let reply = self.life.command(op, args).map_err(err)?;
        let mut actions = vec![];
        for a in reply[16..].chunks_exact(5) {
            let action = match a[0] as u32 {
                1 => StoryAction::ReadyCamera,
                2 => StoryAction::ScheduleStartEffect {
                    at_ms: ActionTime::Clock(a[1]),
                },
                3 => StoryAction::CountdownPrepare,
                4 => StoryAction::CountdownNumber { value: a[1] },
                5 => StoryAction::SwitchDriveCamera,
                6 => StoryAction::ReleaseRace { start_at_ms: a[1] },
                7 => StoryAction::CountdownGo,
                8 => StoryAction::Finish {
                    elapsed_ms: ActionTime::Clock(a[1]),
                },
                9 => StoryAction::SwitchSurroundCamera,
                10 => StoryAction::PlayResultBgm {
                    beat_target: a[1] != 0.,
                },
                11 => StoryAction::FinalLap,
                12 => StoryAction::Lap { value: a[1] },
                13 => StoryAction::ShowResult {
                    elapsed_ms: a[1],
                    previous_best_ms: if a[2] < 0. { None } else { Some(a[2]) },
                    best_ms: a[3],
                    is_new_record: a[4] != 0.,
                },
                14 => StoryAction::ReturnToReady,
                15 => StoryAction::PauseRace,
                16 => StoryAction::ResumeRace,
                _ => return Err(err("Unknown shared lifecycle action")),
            };
            actions.push(action);
        }
        Ok((reply[0], actions))
    }
    pub(super) fn finish(&mut self, now: u32, elapsed: u32, passed: bool) -> Vec<StoryAction> {
        self.passed = Some(passed);
        self.life.state[3] = now as f64;
        self.life.state[4] = elapsed as f64;
        vec![
            StoryAction::Finish {
                elapsed_ms: ActionTime::Word(elapsed),
            },
            StoryAction::SwitchSurroundCamera,
            StoryAction::PlayResultBgm {
                beat_target: passed,
            },
        ]
    }
    pub(super) fn refresh_links<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        frame: LinkedFrame,
    ) -> Result<(), RuntimeError> {
        let checkpoint = self.config.checkpoint;
        if checkpoint != 0 {
            let Owner::Checkpoint(owner) = world.linked_rule(checkpoint)? else {
                return Err(err("Foreign native checkpoint binding"));
            };
            self.config.set_checkpoint_bonus(owner.bonus);
            self.linked_modes.checkpoint = Some(owner.diagnostics());
        }
        let knockout = self.config.knockout;
        if knockout != 0 {
            let Owner::Knockout(owner) = world.linked_rule(knockout)? else {
                return Err(err("Foreign native knockout binding"));
            };
            if let Some(update) = frame.knockout {
                owner.apply_update(update, false)?;
            }
            self.linked_modes.knockout = Some(owner.diagnostics());
        }
        let coins = self.config.coins;
        if coins != 0 {
            self.linked_modes.coins = Some(world.coin_observation(coins)?);
        }
        let items = self.config.item_authority;
        if items != 0 {
            self.linked_modes.items = Some(world.license_item_flags(items)?);
        }
        let ai = self.config.ai;
        if ai != 0 {
            self.linked_modes.ai = Some(world.scenario_info(ai)?);
        }
        let pursuit = self.config.pursuit;
        if pursuit != 0 {
            let sample = frame.pursuit.transpose().map_err(err)?;
            let Owner::Challenger(owner) = world.linked_rule(pursuit)? else {
                return Err(err("Foreign native pursuit binding"));
            };
            if let Some(sample) = sample {
                let start = self.replay().unwrap_or(tick(self.life.state[2]));
                let time = self.base(4, &[frame.raw_now])?.0;
                owner.advance_linked(tick(time), start, &sample)?;
            }
            self.linked_modes.pursuit = Some(owner.diagnostics());
        }
        Ok(())
    }
    pub(super) fn linked_flags(&self, mut flags: StoryFlags) -> StoryFlags {
        if let Some(state) = &self.linked_modes.checkpoint {
            flags.checkpoint_failed = state.failed;
            flags.checkpoint_complete = state.complete;
        }
        if let Some(state) = &self.linked_modes.knockout {
            flags.knockout_failed = state.failed;
            flags.knockout_complete = state.complete;
        }
        if let Some(state) = &self.linked_modes.coins {
            flags.coins_used = state.used_count();
        }
        if let Some(state) = &self.linked_modes.items {
            flags.targets.clear();
            flags
                .targets
                .extend(state.targets.iter().copied().map(Option::unwrap_or_default));
            flags.magnet_used = state.item_uses.contains(&5);
            flags.shield_blocked = state.shield_blocked.unwrap_or_default();
            flags.devil_encountered = state.devil_encountered.unwrap_or_default();
            flags.water_sequence_entered = state.water_sequence_entered.unwrap_or_default();
            flags.slots_reordered = state.slots_reordered.unwrap_or_default();
            flags.item_changed = state.item_changed.unwrap_or_default();
        }
        if let Some(state) = &self.linked_modes.ai {
            flags.ai_failed = state.failed;
            flags.goals_met = state.goals_met;
        }
        if let Some(state) = &self.linked_modes.pursuit {
            flags.pursuit_failed = state.current_state == 4;
            flags.pursuit_complete = state.current_state == 3;
        }
        flags
    }
    pub(super) fn command<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        wire: &Value,
    ) -> Result<Value, RuntimeError> {
        StoryStatePatch::read(&wire["patch"]).apply(&mut self.life.state, &mut self.passed);
        self.config.apply(StoryConfigPatch::read(&wire["config"]));
        let request = StoryRequest::read(wire, &self.config);
        self.apply(world, request).map(|reply| json!(reply))
    }

    pub(super) fn apply<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        request: StoryRequest<'_>,
    ) -> Result<StoryReply<'_>, RuntimeError> {
        self.refresh_links(world, request.links)?;
        let flags = self.linked_flags(request.flags);
        match request.command {
            StoryCommand::LapReset => {
                self.life.state[5..8].fill(0.);
                Ok(StoryReply::Empty)
            }
            StoryCommand::LapCapture => Ok(StoryReply::Lap([
                self.life.state[5],
                self.life.state[6],
                self.life.state[7],
            ])),
            StoryCommand::LapRestore(values) => {
                let values = values.ok_or_else(|| err("Invalid lap state"))?;
                for (slot, value) in self.life.state[5..8].iter_mut().zip(values) {
                    *slot = value.ok_or_else(|| err("Invalid lap value"))?;
                }
                Ok(StoryReply::Empty)
            }
            StoryCommand::Countdown { step, start, time } => {
                if !(0. ..=4.).contains(&step) || step.fract() != 0. {
                    return Ok(StoryReply::Empty);
                }
                self.life.state[0] = 1.;
                self.life.state[1] = step;
                self.life.state[2] = start;
                let actions = self.base(2, &[time, 0., 0., 0., 0.])?.1;
                let fired = actions.iter().filter_map(StoryAction::countdown).collect();
                Ok(StoryReply::Countdown {
                    next: CountdownStep {
                        step: self.life.state[1],
                    },
                    fired,
                })
            }
            StoryCommand::Beat if self.kind == StoryKind::TimeAttack => Ok(StoryReply::Boolean(
                self.life.state[13] == 0. || self.life.state[4] < self.life.state[12],
            )),
            StoryCommand::Beat => Ok(StoryReply::Boolean(self.passed == Some(true))),
            StoryCommand::Reset => self.reset_story().map(StoryReply::Actions),
            StoryCommand::Info => Ok(StoryReply::Info(self.info())),
            StoryCommand::Bindings => Ok(StoryReply::Bindings(self.config.bindings())),
            StoryCommand::Plan { raw_now } => {
                let now = self.base(4, &[raw_now])?.0;
                Ok(StoryReply::Plan(StoryPlan {
                    racing: self.life.state[0] == 2.,
                    now,
                    start: self.life.state[2],
                    replay: self.replay(),
                    phase: self.life.state[0],
                }))
            }
            StoryCommand::Pause {
                time,
                allow_countdown,
            } => self
                .pause_story(time, allow_countdown)
                .map(StoryReply::Actions),
            StoryCommand::Effective(time) => self.effective_time(time).map(StoryReply::Time),
            StoryCommand::Booster(time) => self.booster_window(time).map(StoryReply::Boolean),
            StoryCommand::Accept => self.accept_story().map(|()| StoryReply::Empty),
            StoryCommand::Lap { time, lap } => {
                Ok(StoryReply::Boolean(self.base(7, &[time, lap])?.0 != 0.))
            }
            StoryCommand::Capture { allow_paused } => {
                if (self.life.state[0] != 2. && !(allow_paused && self.life.state[0] == 5.))
                    || self.life.state[3] != 0.
                {
                    return Err(err("Only unfinished racing frames can rewind"));
                }
                Ok(StoryReply::Capture(self.life.state))
            }
            StoryCommand::Restore(values) => {
                self.base(8, &values.map_err(err)?)?;
                Ok(StoryReply::Empty)
            }
            StoryCommand::Racing {
                time,
                frame,
                observation,
            } => self
                .racing(world, time, &frame, &observation, &flags)
                .map(StoryReply::Actions),
            StoryCommand::Accepted(time) => Ok(StoryReply::Actions(self.accepted(time, &flags))),
            StoryCommand::AcceptsSurface(tag) => Ok(StoryReply::Boolean(
                tag.strip_prefix("event:").is_some_and(|name| {
                    !name.is_empty()
                        && name.bytes().all(|c| c.is_ascii_alphabetic())
                        && self.config.hints.contains_key(name)
                }),
            )),
            StoryCommand::Surface(tag) => self.surface(tag).map(StoryReply::Boolean),
            StoryCommand::Step {
                frame,
                observation,
                prelude,
            } => self
                .step_frame(world, &frame, &observation, &flags, prelude)
                .map(StoryReply::Actions),
            StoryCommand::Unknown => Err(err("Unknown story lifecycle operation")),
        }
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    #[test]
    fn linked_story_reads_checkpoint_knockout_and_coins_through_resident_owners() {
        use crate::race_modes::{create, invoke, LegacyModeContext};

        let mut world = World::new();
        let checkpoint = create(
            &mut world,
            "story-checkpoint",
            r#"{"kind":"TimeAttack","values":[7,9],"laps":2}"#,
        )
        .unwrap();
        let knockout = create(
            &mut world,
            "story-knockout",
            r#"{"kind":"lap","count":2,"laps":2}"#,
        )
        .unwrap();
        let coins = create(
            &mut world,
            "license-coins",
            r#"{"positions":[[0,0,0],[10,0,0]],"radius":2,"eatenLifeMs":100}"#,
        )
        .unwrap();
        invoke(
            &mut world,
            checkpoint,
            &json!({"op":"bind","surfaces":["checkPoint1"]}),
        )
        .unwrap();
        invoke(
            &mut world,
            checkpoint,
            &json!({"op":"surface","tag":"checkPoint1","lap":1,"elapsedMs":50,"speed":500}),
        )
        .unwrap();
        for (stage, time) in [(4, 50), (3, 51)] {
            invoke(
                &mut world,
                coins,
                &json!({"op":"diagnostic-hook","stage":stage,"time":time,"phase":2,"position":[0,0,0]}),
            )
            .unwrap();
        }
        let mut story = Story::from_wire(
            "story-lifecycle",
            &json!({
                "checkpointHandle": checkpoint, "knockoutHandle": knockout,
                "coinsHandle": coins, "checkpointKind": "TimeAttack", "timeLimit": 100,
            }),
        )
        .unwrap();
        let frame = LinkedFrame::from_wire(
            &json!({
                "routeProgress": 2, "knockoutRows": [{"id": 0, "lap": 2}, {"id": 1, "lap": 1}],
            }),
            &story.config,
        );
        story
            .refresh_links(&mut LegacyModeContext(&mut world), frame)
            .unwrap();
        let checkpoint_state = invoke(&mut world, checkpoint, &json!({"op":"snapshot"}))
            .unwrap()
            .0;
        let knockout_state = invoke(&mut world, knockout, &json!({"op":"snapshot"}))
            .unwrap()
            .0;
        assert_eq!(story.snapshot()["checkpointState"], checkpoint_state);
        assert_eq!(story.snapshot()["knockoutState"], knockout_state);
        assert_eq!(story.snapshot()["coinState"], json!({"used":[true,false]}));
        assert_eq!(story.linked_flags(StoryFlags::default()).coins_used, 1);
        assert_eq!(knockout_state["retired"], json!([1]));
        assert_eq!(story.config.limit(), 107.);
        assert_eq!(json!(story.config.bindings())["checkpointBonus"], json!(7.));
    }

    #[test]
    fn linked_story_item_flags_preserve_missing_targets_and_used_item_codes() {
        use crate::race_modes::{create, invoke, LegacyModeContext};

        let mut world = World::new();
        let targets = create(
            &mut world,
            "license-targets",
            r#"{"sources":[{"name":"target1","transform":{"position":[0,0,0],"basis":[[1,0,0],[0,1,0],[0,0,1]]}}]}"#,
        )
        .unwrap();
        let config = json!({"slots": 1, "players": [
            {"id":"local"},
            {"id":"ai-0", "targetHandle":targets, "targetIndex":0},
            {"id":"ai-1", "targetHandle":targets, "targetIndex":1}
        ]});
        let items = create(&mut world, "story-item-authority", &config.to_string()).unwrap();
        invoke(&mut world, targets, &json!({"op":"strike","index":0})).unwrap();
        invoke(
            &mut world,
            items,
            &json!({"op":"license-event","event":{"action":"cast","playerId":"local","item":5}}),
        )
        .unwrap();
        let mut story =
            Story::from_wire("story-lifecycle", &json!({"itemAuthorityHandle":items})).unwrap();
        story
            .refresh_links(&mut LegacyModeContext(&mut world), LinkedFrame::default())
            .unwrap();

        let public = invoke(&mut world, items, &json!({"op":"flags"})).unwrap().1;
        assert_eq!(
            public,
            json!({"targets":[{"damage":true,"hit":true,"struck":true},null],"itemUses":[5]})
        );
        assert_eq!(story.snapshot()["itemState"], public);
        let flags = story.linked_flags(StoryFlags::default());
        assert!(flags.magnet_used);
        assert_eq!(flags.targets.len(), 2);
        assert!(flags.targets[0].hit && !flags.targets[1].hit);
    }

    #[test]
    fn resident_driver_frames_match_public_rule_actions_and_clock() {
        use crate::race_modes::LegacyModeContext;

        for kind in [
            "story-lifecycle",
            "license-lifecycle",
            "time-attack-lifecycle",
        ] {
            let config = json!({"offset":350,"timeLimit":30000,"previousBestMs":12000});
            let mut resident = Story::from_wire(kind, &config).unwrap();
            let mut public = Story::from_wire(kind, &config).unwrap();
            let mut resident_world = World::new();
            let mut public_world = World::new();

            for (now, lap, prelude) in [
                (200., 0., true),
                (5000., 0., true),
                (7000., 1., true),
                (10000., 1., false),
                (15000., 2., false),
                (18000., 3., false),
                (24000., 3., false),
            ] {
                let frame = json!({
                    "rawNowMs":now,"routeProgress":lap,"currentLap":lap,"finishThreshold":2.,
                    "totalLaps":2.,"crashCount":1.,
                    "observation":{"forward":1.,"reverse":0.,"steer":-0.5,"forwardSpeed":75.,"leftCourse":false}
                });
                let expected = public
                    .command(
                        &mut LegacyModeContext(&mut public_world),
                        &json!({
                            "op": if prelude { "prelude" } else { "tick" }, "frame": frame,
                        }),
                    )
                    .unwrap();
                let actions = resident
                    .step_resident(
                        &mut LegacyModeContext(&mut resident_world),
                        DriverStoryFrame {
                            timing: StoryFrame {
                                raw_now: now,
                                progress: lap,
                                lap,
                                threshold: 2.,
                                laps: 2.,
                                crash_count: Some(1.),
                            },
                            observed_lap: Some(lap),
                            observation: LessonObservation::from_driver(
                                false, true, false, 75., -0.5,
                            ),
                            speed_booster_used: false,
                            knockout: None,
                            pursuit: None,
                        },
                        prelude,
                    )
                    .unwrap();
                assert_eq!(json!(actions), expected, "{kind} at {now}");
                let mut clock = [0.; 15];
                resident.diagnostics().copy_clock(&mut clock).unwrap();
                assert_eq!(clock, public.life.state, "{kind} at {now}");
                assert_eq!(
                    resident.diagnostics().wire(),
                    public.snapshot(),
                    "{kind} at {now}"
                );
            }
        }
    }

    #[test]
    fn typed_story_phase_matches_the_public_snapshot_conversion() {
        let mut owner = Owner::new("story-lifecycle", &json!({})).unwrap();
        for phase in [
            0.,
            2.,
            2.75,
            -1.,
            f64::from(u32::MAX) + 1.,
            f64::INFINITY,
            f64::NAN,
        ] {
            let Owner::Story(story) = &mut owner else {
                unreachable!()
            };
            story.life.state[0] = phase;
            assert_eq!(
                owner.rule_phase(),
                number_or_zero(&owner.snapshot()["phase"]) as u32
            );
        }
    }
}
#[cfg(test)]
mod license_contact_tests {
    use super::*;
    #[test]
    fn forbidden_contact_wins_over_simultaneous_exam_success() {
        let mut world = bevy::prelude::World::new();
        for exam in [
            "00", "03", "04", "11", "13", "14", "16", "31", "33", "34", "42",
        ] {
            let mut life = Story::from_wire(
                "license-lifecycle",
                &json!({"examId":exam,"timeLimit":10000}),
            )
            .unwrap();
            life.life.state[0] = 2.;
            life.life.state[2] = 1000.;
            let frame = json!({"routeProgress":2,"finishThreshold":1,"currentLap":2,"totalLaps":1,"observation":{"leftCourse":true}});
            let flags =
                json!({"goalsMet":true,"targets":[{"damage":true,"hit":true}],"itemUses":[5]});
            let actions = life
                .command(
                    &mut crate::race_modes::LegacyModeContext(&mut world),
                    &json!({"op":"racing","time":2000,"frame":frame,"flags":flags}),
                )
                .unwrap();
            assert_eq!(life.passed, Some(false), "{exam}");
            assert_eq!(
                actions,
                json!([
                    {"kind":"finish","elapsedMs":1000},
                    {"kind":"switch-surround-camera"},
                    {"kind":"play-result-bgm","beatTarget":false}
                ])
            );
        }
    }
    #[test]
    fn continuous_rocket_exam_finishes_on_targets_without_magnet_or_finish_line() {
        let mut world = bevy::prelude::World::new();
        let mut life = Story::from_wire(
            "license-lifecycle",
            &json!({"objective":{"criterion":"damage-targets","finishEarly":true},"timeLimit":27000}),
        )
        .unwrap();
        life.life.state[0] = 2.;
        life.life.state[2] = 1000.;
        let actions = life
            .command(
                &mut crate::race_modes::LegacyModeContext(&mut world),
                &json!({"op":"racing","time":2000,
                    "frame":{"routeProgress":0,"finishThreshold":1,"observation":{"leftCourse":false}},
                    "flags":{"targets":[{"damage":true,"hit":true}],"itemUses":[]}
                }),
            )
            .unwrap();
        assert_eq!(life.passed, Some(true));
        assert_eq!(actions[0]["kind"], "finish");
    }

    #[test]
    fn school_drift_requires_inventory_boost_and_course_finish() {
        for (used, lap, passed) in [
            (false, 2., Some(false)),
            (true, 1., None),
            (true, 2., Some(true)),
        ] {
            let mut world = World::new();
            let mut story = Story::from_wire(
                "license-lifecycle",
                &json!({"objective":{"criterion":"speed-booster-use"},"timeLimit":25000}),
            )
            .unwrap();
            story.life.state[0] = 2.;
            story.life.state[2] = 1000.;
            story
                .step_resident(
                    &mut crate::race_modes::LegacyModeContext(&mut world),
                    DriverStoryFrame {
                        timing: StoryFrame {
                            raw_now: 2000.,
                            progress: lap,
                            lap,
                            threshold: 1.,
                            laps: 1.,
                            crash_count: None,
                        },
                        observed_lap: Some(lap),
                        observation: LessonObservation::from_driver(false, true, false, 8., 0.),
                        speed_booster_used: used,
                        knockout: None,
                        pursuit: None,
                    },
                    false,
                )
                .unwrap();
            assert_eq!(story.passed, passed);
        }
    }

    #[test]
    fn school_slot_change_requires_confirmed_reorder_and_timely_finish() {
        for (reordered, now, progress, passed) in [
            (false, 6400, 2., Some(false)),
            (true, 6400, 1., None),
            (true, 6400, 2., Some(true)),
            (true, 6401, 2., Some(false)),
        ] {
            let mut world = World::new();
            let mut story = Story::from_wire(
                "license-lifecycle",
                &json!({"objective":{"criterion":"slot-reorder"},"timeLimit":5400}),
            )
            .unwrap();
            story.life.state[0] = 2.;
            story.life.state[2] = 1000.;
            story.linked_modes.items = Some(crate::story_item_authority::LicenseFlags {
                targets: vec![],
                item_uses: vec![5],
                shield_blocked: None,
                devil_encountered: None,
                water_sequence_entered: None,
                slots_reordered: Some(reordered),
                item_changed: None,
            });
            let flags = story.linked_flags(StoryFlags::default());
            story
                .racing(
                    &mut crate::race_modes::LegacyModeContext(&mut world),
                    now,
                    &StoryFrame {
                        raw_now: f64::from(now),
                        progress,
                        lap: progress,
                        threshold: 1.,
                        laps: 1.,
                        crash_count: None,
                    },
                    &LessonObservation::from_driver(false, true, false, 8., 0.),
                    &flags,
                )
                .unwrap();
            assert_eq!(story.passed, passed);
        }
    }
}

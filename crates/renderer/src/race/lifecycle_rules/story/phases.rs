//! Story driving, finish, and settlement transitions.
use super::*;

impl Story {
    pub(in crate::race::lifecycle_rules) fn racing<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        now: u32,
        frame: &StoryFrame,
        observation: &LessonObservation,
        flags: &StoryFlags,
    ) -> Result<Vec<StoryAction>, RuntimeError> {
        let lesson = self.config.lesson as u32;
        // Failure must precede the lesson, targets, team winner and route
        // finish. The resident driver supplies this before automatic reset.
        if self.kind == StoryKind::License && observation.left_course {
            return Ok(self.finish(now, now.wrapping_sub(tick(self.life.state[2])), false));
        }
        if self.kind == StoryKind::License && lesson != 0 {
            let (state, planned) = world.advance_lesson(lesson, now, observation)?;
            self.lesson_state = Some(state);
            let mut actions = vec![];
            for action in planned {
                match action {
                    LessonAction::ObjectiveComplete => actions.extend(self.finish(
                        now,
                        now.wrapping_sub(tick(self.life.state[2])),
                        true,
                    )),
                    LessonAction::DriveCamera => actions.push(StoryAction::SwitchDriveCamera),
                    _ => actions.push(StoryAction::lesson(action)),
                }
            }
            return Ok(actions);
        }
        let meets_objective = self
            .objective
            .as_ref()
            .is_none_or(|objective| objective.completed(flags.objective_observation()));
        let signed_elapsed = now as f64 - self.life.state[2];
        if self
            .objective
            .as_ref()
            .is_some_and(|objective| objective.finish_early)
            && meets_objective
            && signed_elapsed <= self.limit()
        {
            return Ok(self.finish(now, now.wrapping_sub(tick(self.life.state[2])), true));
        }
        let elapsed = now.wrapping_sub(self.elapsed_at());
        let crash = self.config.collision_limit;
        if crash != 0. {
            let count = frame
                .crash_count
                .ok_or_else(|| err("Missing authoritative story crash count"))?;
            if count < 0. || count.fract() != 0. || count > 9007199254740991. {
                return Err(err("Invalid authoritative story crash count"));
            }
        }
        let failed = crash > 0. && frame.crash_count.unwrap_or(0.) >= crash
            || flags.checkpoint_failed
            || flags.knockout_failed
            || flags.pursuit_failed
            || flags.ai_failed
            || !self.config.has_pursuit && self.limit() > 0. && elapsed as f64 > self.limit();
        let actions = if failed
            || flags.checkpoint_complete
            || flags.knockout_complete
            || flags.pursuit_complete
            || frame.progress > frame.threshold
        {
            self.finish(now, elapsed, !failed && meets_objective)
        } else {
            let completed = self.base(7, &[now as f64, frame.lap])?.0 != 0.;
            let mut out = vec![];
            if completed {
                if frame.lap == frame.laps {
                    if self.life.state[10] == 0. {
                        self.life.state[10] = 1.;
                        out.push(StoryAction::FinalLap);
                    }
                } else if frame.lap > 1. {
                    out.push(StoryAction::Lap { value: frame.lap });
                }
            }
            out
        };
        Ok(actions)
    }
    pub(in crate::race::lifecycle_rules) fn accepted(
        &mut self,
        now: u32,
        flags: &StoryFlags,
    ) -> Vec<StoryAction> {
        if self.life.state[11] != 0. || now <= tick(self.life.state[3]).wrapping_add(5000) {
            return vec![];
        }
        self.life.state[0] = 4.;
        self.life.state[11] = 1.;
        vec![StoryAction::StoryResult {
            passed: self.passed,
            elapsed_ms: self.life.state[4],
            collected_lucci: (self.kind == StoryKind::License).then_some(flags.coins_used),
        }]
    }
    pub(crate) fn surface(&mut self, tag: &str) -> Result<bool, RuntimeError> {
        let parts = tag.split(':').collect::<Vec<_>>();
        if parts.len() != 4
            || parts[0] != "event"
            || parts[1].is_empty()
            || !parts[1].bytes().all(|c| c.is_ascii_alphabetic())
            || !["in", "out"].contains(&parts[2])
            || !["next", "prev"].contains(&parts[3])
        {
            return Ok(false);
        }
        let name = self.config.hints.get(parts[1]);
        let Some(name) = name else {
            return Ok(false);
        };
        if self.life.state[0] == 2. {
            if self.route_hints.len() >= 8 {
                return Err(err("P872 direction hint capacity"));
            }
            let hint = if parts[2] == "in" {
                RouteHint::ShowAction { name: name.clone() }
            } else {
                RouteHint::ClearActions
            };
            self.route_hints.push(StoryAction::hint(hint));
        }
        Ok(true)
    }

    pub(super) fn step_frame<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        timing: &StoryFrame,
        observation: &LessonObservation,
        flags: &StoryFlags,
        prelude: bool,
    ) -> Result<Vec<StoryAction>, RuntimeError> {
        if !prelude && self.kind == StoryKind::TimeAttack {
            return Ok(self.base(2, &timing.timing())?.1);
        }
        if prelude && self.life.state[0] == 2. {
            return Ok(Vec::new());
        }
        if self.kind == StoryKind::License && self.config.lesson != 0. && self.life.state[0] == 0. {
            self.life.state[0] = 2.;
            self.life.state[2] = timing.raw_now;
            return Ok(Vec::new());
        }
        let phase = tick(self.life.state[0]);
        let now = self.base(4, &[timing.raw_now])?.0 as u32;
        let mut actions = if phase == 2 {
            self.racing(world, now, timing, observation, flags)?
        } else if phase == 3 {
            self.accepted(now, flags)
        } else {
            self.base(2, &timing.timing())?.1
        };
        if phase == 0 && self.offset() != 0. {
            let offset = self.offset() as i32 as u32;
            self.life.state[2] = tick(self.life.state[2]).wrapping_add(offset) as f64;
            for action in &mut actions {
                if let StoryAction::ScheduleStartEffect { at_ms } = action {
                    let base = match at_ms {
                        ActionTime::Clock(value) => tick(*value),
                        ActionTime::Word(value) => *value,
                    };
                    *at_ms = ActionTime::Word(base.wrapping_add(offset));
                }
            }
        }
        if self.kind == StoryKind::License {
            if actions
                .iter()
                .any(|action| matches!(action, StoryAction::Finish { .. }))
            {
                self.route_hints.clear();
            } else {
                actions.append(&mut self.route_hints);
            }
        }
        Ok(actions)
    }
}

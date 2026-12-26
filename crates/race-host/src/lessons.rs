//! Local single-driver lessons. The caller supplies a private directory per rider.
//! The grid owns simulation, lap crossings and time. No room mode is registered.
mod catalog;
mod progress;
use crate::{
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::Action,
    InputEdge, PreparedRace, RaceCheckpoint, RaceOptions, Region, WorldSession,
};
pub use catalog::{list, Course, Id, Kind};
use openkart_rules::lesson::{
    course::{CourseDecision, CourseFrame},
    Lesson, LessonAction, LessonObservation, LessonProfile, LicenseObjective,
    LicenseObjectiveObservation,
};
pub use progress::Progress;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub passed: bool,
    pub elapsed_ms: u32,
}

#[derive(Default)]
struct Attempt {
    driving: Option<Lesson>,
    locked: bool,
    previous: Action,
    hint: Option<&'static str>,
    changed: bool,
    result: Option<Verdict>,
}

impl Attempt {
    fn new(course: &Course) -> Self {
        let driving = (course.kind == Kind::Driving).then(|| {
            Lesson::new(match course.key {
                Id::Exam(_) => LessonProfile::Classic,
                Id::School(_) => LessonProfile::P3563,
            })
        });
        Self {
            locked: driving.is_some(),
            driving,
            ..Default::default()
        }
    }

    fn update(
        &mut self,
        course: &Course,
        elapsed: u32,
        finished: bool,
        driver: LessonObservation,
    ) -> Result<Vec<LessonAction>, String> {
        let frame = CourseFrame {
            left_course: driver.left_course,
            has_lesson: self.driving.is_some(),
            now_ms: elapsed,
            limit_ms: course.limit_ms.unwrap_or_default().into(),
            checkpoint_complete: finished,
            ..Default::default()
        };
        let objective = (course.kind == Kind::ChangeItem).then(LicenseObjective::item_change);
        let mut cues = Vec::new();
        match frame.decide(
            objective.as_ref(),
            LicenseObjectiveObservation {
                item_changed: self.changed,
                ..Default::default()
            },
        )? {
            CourseDecision::Continue => {}
            CourseDecision::Finish { passed, elapsed_ms } => {
                self.result = Some(Verdict { passed, elapsed_ms })
            }
            CourseDecision::AdvanceLesson { elapsed_ms } => {
                let lesson = self.driving.as_mut().ok_or("Missing driving lesson")?;
                cues = lesson.advance(elapsed_ms, &driver);
                for cue in &cues {
                    match cue {
                        LessonAction::SetMotionLock { locked } => self.locked = *locked,
                        LessonAction::ObjectiveComplete => {
                            self.result = Some(Verdict {
                                passed: true,
                                elapsed_ms,
                            })
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(cues)
    }
}

pub struct Session {
    hints: Vec<Option<&'static str>>,
    course: Course,
    world: WorldSession,
    initial: RaceCheckpoint,
    attempt: Attempt,
    directory: PathBuf,
    progress: Progress,
}

pub struct Frame {
    pub driver: openkart_race_engine::RolloutFrame,
    pub cues: Vec<LessonAction>,
    pub verdict: Option<Verdict>,
}

const DRIVER: ParticipantId = ParticipantId(1);

pub(crate) fn action_name(surface: &str) -> Option<&'static str> {
    Some(match surface.strip_prefix("event:")? {
        "turnLeft" => "\u{c88c}\u{d68c}\u{c804}",
        "turnRight" => "\u{c6b0}\u{d68c}\u{c804}",
        "slow" | "slowRight" => "\u{c2ac}\u{b85c}\u{c6b0}",
        "driftLeft" => "\u{c88c}\u{b4dc}\u{b9ac}\u{d504}\u{d2b8}",
        "driftRight" => "\u{c6b0}\u{b4dc}\u{b9ac}\u{d504}\u{d2b8}",
        "booster" => "\u{bd80}\u{c2a4}\u{d130}\u{c544}\u{c774}\u{cf58}",
        _ => return None,
    })
}

impl Session {
    pub fn enter(
        data: &Path,
        directory: &Path,
        key: Id,
        kart: &str,
        character: &str,
    ) -> Result<Self, String> {
        let course = list(data)?
            .into_iter()
            .find(|c| c.key == key)
            .ok_or("Unknown course for this pack")?;
        if course.kind == Kind::Unsupported {
            return Err("Unsupported course objective".into());
        }
        let progress = Progress::read(directory).map_err(|e| e.to_string())?;
        let mut options = RaceOptions::new(course.laps);
        if let Id::Exam(id) = key {
            use crate::SpeedGrade;
            options.speed = match id >> 4 {
                0 => SpeedGrade::Rookie,
                1 => SpeedGrade::Beginner,
                2 => SpeedGrade::L3,
                3 => SpeedGrade::L2,
                4 => SpeedGrade::L1,
                _ => return Err("Unknown exam speed group".into()),
            };
        }
        let mut race =
            PreparedRace::load(data, &course.track, kart, character, options, Region::Cn)?;
        if let crate::RaceSource::Legacy(pack) = &mut race.0.source {
            pack.preparation
                .as_mut()
                .ok_or("Missing lesson preparation")?
                .lesson_hints = true;
        }
        let roster = Roster::new(
            RaceId(1),
            vec![Entry {
                participant: DRIVER,
                vehicle: VehicleId(1),
                slot: 0,
            }],
        )?;
        let mut world = race.world_session(
            roster,
            Policy {
                ahead: 0,
                hold_steps: 1,
            },
            None,
        )?;
        // The grid can only snapshot committed poses. Establish a neutral
        // countdown frame before accepting the first lesson input.
        world.advance(&[StepInput::from_edges(
            world.roster().race(),
            DRIVER,
            0,
            0,
            Action::default(),
            &[],
        )?])?;
        let initial = world.checkpoint()?;
        let hints = match &race.0.source {
            crate::RaceSource::Legacy(pack) => pack
                .preparation
                .as_ref()
                .and_then(|p| p.lesson_surfaces())
                .ok_or("Missing lesson route")?
                .map(action_name)
                .collect(),
            _ => return Err("Missing lesson pack".into()),
        };
        Ok(Self {
            hints,
            attempt: Attempt::new(&course),
            course,
            world,
            initial,
            directory: directory.into(),
            progress,
        })
    }

    pub fn course(&self) -> &Course {
        &self.course
    }
    pub fn progress(&self) -> &Progress {
        &self.progress
    }
    pub fn verdict(&self) -> Option<Verdict> {
        self.attempt.result
    }
    /// Single active slot and remaining replacement cards for the change lesson.
    pub fn inventory(&self) -> Option<(&'static str, u8)> {
        (self.course.kind == Kind::ChangeItem).then_some(if self.attempt.changed {
            ("magnet", 0)
        } else {
            ("timeBomb", 1)
        })
    }

    pub fn retry(&mut self) -> Result<(), String> {
        self.world.restore(&self.initial)?;
        self.attempt = Attempt::new(&self.course);
        Ok(())
    }

    /// Retry persistence without replaying a simulation step after an I/O error.
    pub fn save(&mut self) -> Result<(), String> {
        if let Some(Verdict {
            passed: true,
            elapsed_ms,
        }) = self.verdict()
        {
            self.progress = Progress::complete(&self.directory, &self.course, elapsed_ms)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The local grid supplies its own boundary contact on each committed frame.
    #[cfg(feature = "desktop")]
    pub(crate) fn advance_local(
        &mut self,
        action: Action,
        change_pressed: bool,
    ) -> Result<Frame, String> {
        self.advance(action, change_pressed, false)
    }

    /// change_pressed is the item-change edge, distinct from the slot-swap button.
    /// left_course may additionally report a boundary violation from the caller.
    pub fn advance(
        &mut self,
        action: Action,
        change_pressed: bool,
        left_course: bool,
    ) -> Result<Frame, String> {
        if self.verdict().is_some() {
            return Err("Lesson finished".into());
        }
        let action = if self.attempt.locked {
            Action::default()
        } else {
            action
        };
        let step = u64::from(self.world.steps());
        let mut edges = [InputEdge::default(); 8];
        let input = StepInput::from_edges(
            self.world.roster().race(),
            DRIVER,
            step,
            step,
            action,
            action.edges(self.attempt.previous, &mut edges),
        )?;
        let driver = self.world.advance(&[input])?[0];
        self.accept_driver(driver, action, change_pressed, left_course)
    }

    fn accept_driver(
        &mut self,
        driver: crate::RolloutFrame,
        action: Action,
        change_pressed: bool,
        left_course: bool,
    ) -> Result<Frame, String> {
        // Resolve the boundary before scoring this same step or persisting a finish.
        let left_course = driver.left_course || left_course;
        self.attempt.previous = action;
        let mut cues = Vec::new();
        if driver.phase >= 2 || left_course {
            if driver.phase == 2 && change_pressed && self.course.kind == Kind::ChangeItem {
                self.attempt.changed = true;
            }
            let speed = driver
                .velocity
                .iter()
                .zip(driver.forward)
                .map(|(v, f)| v * f)
                .sum();
            let obs = LessonObservation::from_driver(
                left_course,
                action.forward,
                action.brake,
                speed,
                f64::from(action.left as u8) - f64::from(action.right as u8),
            );
            cues = self.attempt.update(
                &self.course,
                driver.finish_ms.unwrap_or(driver.elapsed_ms) as u32,
                driver.finish_ms.is_some(),
                obs,
            )?;
            if self.course.kind != Kind::Driving {
                let hint = self
                    .hints
                    .get(driver.section as usize)
                    .copied()
                    .flatten()
                    .filter(|_| self.verdict().is_none());
                if hint != self.attempt.hint {
                    self.attempt.hint = hint;
                    cues.push(match hint {
                        Some(name) => LessonAction::ShowAction {
                            name,
                            at_ms: driver.time_ms as u32,
                        },
                        None => LessonAction::ClearActions,
                    });
                }
            }
            self.save()?;
        }
        Ok(Frame {
            driver,
            cues,
            verdict: self.verdict(),
        })
    }
}

#[cfg(test)]
mod tests;

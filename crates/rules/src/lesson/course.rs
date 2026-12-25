//! Verdict for a course frame. The caller owns the lesson, clock and finish effects.
use super::{LicenseObjective, LicenseObjectiveObservation};
use crate::wire::tick;

#[cfg_attr(test, derive(Default))]
pub struct CourseFrame {
    pub left_course: bool,
    pub has_lesson: bool,
    pub now_ms: u32,
    pub start_ms: f64,
    pub elapsed_origin_ms: u32,
    pub limit_ms: f64,
    pub collision_limit: f64,
    pub crash_count: Option<f64>,
    pub has_pursuit: bool,
    pub checkpoint_failed: bool,
    pub checkpoint_complete: bool,
    pub knockout_failed: bool,
    pub knockout_complete: bool,
    pub pursuit_failed: bool,
    pub pursuit_complete: bool,
    pub ai_failed: bool,
    pub progress: f64,
    pub threshold: f64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CourseDecision {
    Continue,
    AdvanceLesson { elapsed_ms: u32 },
    Finish { passed: bool, elapsed_ms: u32 },
}

impl CourseFrame {
    pub fn decide(
        &self,
        objective: Option<&LicenseObjective>,
        observation: LicenseObjectiveObservation<'_>,
    ) -> Result<CourseDecision, &'static str> {
        use CourseDecision::*;
        // Leaving the course precedes even a lesson or immediate objective win.
        let since_start = self.now_ms.wrapping_sub(tick(self.start_ms));
        if self.left_course {
            return Ok(Finish {
                passed: false,
                elapsed_ms: since_start,
            });
        }
        if self.has_lesson {
            return Ok(AdvanceLesson {
                elapsed_ms: since_start,
            });
        }
        let met = objective.is_none_or(|o| o.completed(observation));
        // Early completion uses signed time from launch, before the ordinary
        // crash check. Ordinary elapsed time may include a replay offset.
        if objective.is_some_and(|o| o.finish_early)
            && met
            && self.now_ms as f64 - self.start_ms <= self.limit_ms
        {
            return Ok(Finish {
                passed: true,
                elapsed_ms: since_start,
            });
        }
        let elapsed_ms = self.now_ms.wrapping_sub(self.elapsed_origin_ms);
        let crashed = if self.collision_limit != 0. {
            let count = self
                .crash_count
                .ok_or("Missing authoritative story crash count")?;
            if count < 0. || count.fract() != 0. || count > 9007199254740991. {
                return Err("Invalid authoritative story crash count");
            }
            self.collision_limit > 0. && count >= self.collision_limit
        } else {
            false
        };
        let failed = crashed
            || self.checkpoint_failed
            || self.knockout_failed
            || self.pursuit_failed
            || self.ai_failed
            || !self.has_pursuit && self.limit_ms > 0. && elapsed_ms as f64 > self.limit_ms;
        if failed
            || self.checkpoint_complete
            || self.knockout_complete
            || self.pursuit_complete
            || self.progress > self.threshold
        {
            Ok(Finish {
                passed: !failed && met,
                elapsed_ms,
            })
        } else {
            Ok(Continue)
        }
    }
}

#[cfg(test)]
mod tests;

//! Verdict for a course frame. The caller owns the lesson, clock and finish effects.
use super::{LicenseObjective, LicenseObjectiveObservation};
use crate::wire::tick;

/// Early decisions use launch time. Ordinary finishes also include the replay lead.
pub fn elapsed_origin(start_ms: u32, offset_ms: i32) -> u32 {
    if start_ms == 0 {
        0
    } else {
        start_ms.wrapping_sub(offset_ms as u32)
    }
}

/// The caller owns the pending result. Taking it prevents a second publication.
pub fn take_result<T>(pending: &mut Option<T>, finished_ms: u32, now_ms: u32) -> Option<T> {
    if now_ms > finished_ms.wrapping_add(5000) {
        pending.take()
    } else {
        None
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RouteHint<'a> {
    Show(&'a str),
    Clear,
}

/// Both travel directions use the same registered course hints.
pub fn route_hint<'a>(
    tag: &str,
    hints: &'a std::collections::BTreeMap<String, String>,
) -> Option<RouteHint<'a>> {
    let mut parts = tag.split(':');
    let (Some("event"), Some(key), Some(edge), Some("next" | "prev"), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let name = hints.get(key)?;
    match edge {
        "in" => Some(RouteHint::Show(name)),
        "out" => Some(RouteHint::Clear),
        _ => None,
    }
}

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
    pub checkpoint_failed: bool,
    pub checkpoint_complete: bool,
    pub knockout_failed: bool,
    pub knockout_complete: bool,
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
            || self.ai_failed
            || self.limit_ms > 0. && elapsed_ms as f64 > self.limit_ms;
        if failed
            || self.checkpoint_complete
            || self.knockout_complete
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

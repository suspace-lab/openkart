//! Single-opponent story objectives. The caller owns sampling and the clock.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Tracing,
    Escape,
}

/// Live route progress. Parallel branches can share a sequence number.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Progress {
    pub lap: i32,
    pub sequence: u32,
    pub local_distance: f32,
}

/// In a single-recording story both cars have the same ranking identity.
/// A perfect tie therefore does not put the local driver behind.
pub fn local_rank(local: Progress, opponent: Progress) -> u32 {
    u32::from(local < opponent)
}

#[derive(Clone, Copy)]
pub struct Frame {
    /// Unpaused milliseconds since the local start, once per simulation update.
    pub local_ms: u32,
    /// The transition from countdown runs only the post-world checks.
    pub just_started: bool,
    pub local_finished: bool,
    /// Zero is first. Tracing reads the saved rank, escape reads the refreshed rank.
    pub rank_before: u32,
    pub rank_after: u32,
    /// Post-world positions in the same coordinate system. Only an empty
    /// opponent slot gives None, irrespective of whether the replay is drawn.
    pub local_position: [f32; 3],
    pub opponent_position: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Overtook,
    Escaped,
    FinishLine,
    Timeout,
    LostContact,
    Caught,
}

impl Reason {
    pub fn passed(self) -> bool {
        matches!(self, Self::Overtook | Self::Escaped | Self::FinishLine)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub reason: Reason,
    pub local_ms: u32,
    /// Signed because the local driver can start before the recording.
    pub since_base_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Finish(Verdict),
    Publish(Verdict),
}

pub struct Pursuit {
    mode: Mode,
    max_distance_m: f32,
    start_offset_ms: i32,
    duration_ms: u32,
    failure_latched: bool,
    verdict: Option<Verdict>,
    published: bool,
}

impl Pursuit {
    /// A positive offset delays the local start. A zero duration disables expiry.
    pub fn new(mode: Mode, max_distance_m: u32, start_offset_ms: i32, duration_ms: u32) -> Self {
        Self {
            mode,
            max_distance_m: max_distance_m as f32,
            start_offset_ms,
            duration_ms,
            failure_latched: false,
            verdict: None,
            published: false,
        }
    }

    pub fn start_offset_ms(&self) -> i32 {
        self.start_offset_ms
    }

    pub fn max_distance_m(&self) -> f32 {
        self.max_distance_m
    }

    /// Deadline on the local clock, shared with the mission display.
    pub fn limit_ms(&self) -> Option<i64> {
        let offset = i64::from(self.start_offset_ms);
        (self.duration_ms != 0).then(|| {
            i64::from(self.duration_ms)
                + match self.mode {
                    Mode::Tracing => -offset,
                    Mode::Escape => offset.abs(),
                }
        })
    }

    pub fn reset(&mut self) {
        self.failure_latched = false;
        self.verdict = None;
        self.published = false;
    }

    pub fn advance(&mut self, frame: Frame) -> Event {
        let local_ms = frame.local_ms;
        if let Some(verdict) = self.verdict {
            if !self.published && local_ms.saturating_sub(verdict.local_ms) > 5000 {
                self.published = true;
                return Event::Publish(verdict);
            }
            return Event::None;
        }

        let since_base_ms = i64::from(local_ms) + i64::from(self.start_offset_ms);
        if !frame.just_started {
            // A previous post-world failure overrides even a newly earned win.
            let reason = if self
                .limit_ms()
                .is_some_and(|limit| i64::from(local_ms) > limit)
            {
                Reason::Timeout
            } else if self.failure_latched {
                match self.mode {
                    Mode::Tracing => Reason::LostContact,
                    Mode::Escape => Reason::Caught,
                }
            } else if self.mode == Mode::Tracing && frame.rank_before == 0 {
                Reason::Overtook
            } else if frame.local_finished {
                Reason::FinishLine
            } else {
                return self.after_world(frame, since_base_ms);
            };
            return self.finish(reason, local_ms, since_base_ms);
        }
        self.after_world(frame, since_base_ms)
    }

    fn after_world(&mut self, frame: Frame, since_base_ms: i64) -> Event {
        let Some(opponent) = frame.opponent_position else {
            return Event::None;
        };
        let beyond = distance_m(frame.local_position, opponent) > self.max_distance_m;
        match self.mode {
            Mode::Tracing => self.failure_latched |= beyond,
            Mode::Escape => {
                // Losing the lead can set the flag even on a successful escape.
                // Only a still-running race consumes it on the next update.
                let event = if beyond {
                    self.finish(Reason::Escaped, frame.local_ms, since_base_ms)
                } else {
                    Event::None
                };
                self.failure_latched |= frame.rank_after != 0 && since_base_ms > 0;
                return event;
            }
        }
        Event::None
    }

    fn finish(&mut self, reason: Reason, local_ms: u32, since_base_ms: i64) -> Event {
        let verdict = Verdict {
            reason,
            local_ms,
            since_base_ms,
        };
        self.verdict = Some(verdict);
        Event::Finish(verdict)
    }
}

pub fn distance_m(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [x, y, z] = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    ((x * x + y * y) + z * z).sqrt() / 8.0
}

#[cfg(test)]
mod tests;

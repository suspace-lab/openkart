//! Single-opponent story objectives. The caller owns sampling, ranks and the clock.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Tracing,
    Escape,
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
pub struct Verdict {
    pub passed: bool,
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
            let won =
                frame.local_finished || (self.mode == Mode::Tracing && frame.rank_before == 0);
            let expired = self.duration_ms != 0
                && match self.mode {
                    Mode::Tracing => since_base_ms > i64::from(self.duration_ms),
                    Mode::Escape => {
                        i64::from(local_ms)
                            > i64::from(self.duration_ms) + i64::from(self.start_offset_ms).abs()
                    }
                };
            // A previous post-world failure overrides even a newly earned win.
            let failed = expired || self.failure_latched;
            if failed || won {
                return self.finish(!failed, local_ms, since_base_ms);
            }
        }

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
                    self.finish(true, local_ms, since_base_ms)
                } else {
                    Event::None
                };
                self.failure_latched |= frame.rank_after != 0 && since_base_ms > 0;
                return event;
            }
        }
        Event::None
    }

    fn finish(&mut self, passed: bool, local_ms: u32, since_base_ms: i64) -> Event {
        let verdict = Verdict {
            passed,
            local_ms,
            since_base_ms,
        };
        self.verdict = Some(verdict);
        Event::Finish(verdict)
    }
}

fn distance_m(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [x, y, z] = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    ((x * x + y * y) + z * z).sqrt() / 8.0
}

#[cfg(test)]
mod tests;

//! Map desktop wall time to the most recent accepted surface acquisition.
//! Rendering after acquisition varies in cost even at steady display cadence.
use super::{PauseCommand, SimulationClock};
use std::time::{Duration, Instant};

// Absorb small wake-up delays without accumulating drift. Rebase after
// loading or a missed frame so we never request a burst of catch-up draws.
pub(crate) fn hosted_deadline(due: Instant, now: Instant, interval: Duration) -> Instant {
    if now.saturating_duration_since(due) > interval / 4 {
        now + interval
    } else {
        due + interval
    }
}

pub(super) struct FramePacing {
    sample: Instant,
    offset: Option<Duration>,
    correction: (Duration, Duration),
}

impl FramePacing {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            sample: now,
            offset: None,
            correction: Default::default(),
        }
    }

    // Losing focus during countdown cancels input without pausing the
    // lifecycle. Forget the filter, preserving the wall interval in that case.
    pub(super) fn discontinue(&mut self) {
        self.offset = None;
        self.correction = Default::default();
    }

    pub(super) fn pause_transition(&mut self, command: Option<PauseCommand>, now: Instant) {
        if matches!(command, Some(PauseCommand::Pause | PauseCommand::Resume)) {
            *self = Self::new(now);
        }
    }

    // Estimate the end of the draw from the acquisition plus a smoothed
    // rendering cost. Only the phase is filtered. Time spent waiting for
    // the surface or for the next event is always counted in full.
    pub(super) fn presented(&mut self, acquired: Option<Instant>, now: Instant) {
        let Some(cost) = acquired.and_then(|at| now.checked_duration_since(at)) else {
            self.discontinue();
            return;
        };
        let Some(previous) = self.offset else {
            self.offset = Some(cost);
            return;
        };
        // A stall or a discontinuous workload change gets the wall clock,
        // including the entire difference from the previous projected time.
        if previous.abs_diff(cost) > Duration::from_millis(8) {
            self.discontinue();
            return;
        }
        let filtered = (previous * 15 + cost) / 16;
        self.offset = Some(filtered);
        self.correction = (filtered, cost);
    }

    fn project(&self, now: Instant) -> Instant {
        let (filtered, cost) = self.correction;
        (now - cost + filtered).max(self.sample)
    }

    // Keyboard events use the same projection until the next presentation.
    pub(super) fn elapsed_ms(&self, now: Instant) -> f64 {
        self.project(now).duration_since(self.sample).as_secs_f64() * 1000.
    }

    // Wait only for the oldest edge. Later input must never move this deadline.
    // Neither the projected clock nor the actual input timestamps are advanced here.
    pub(super) fn input_deadline(
        &self,
        now: Instant,
        clock: &SimulationClock,
        event_ms: f64,
    ) -> Option<Instant> {
        let step = SimulationClock::SUBSTEP_MS;
        let due = ((event_ms - clock.sim_ms()) / step).ceil() * step;
        if due <= 0. || due > clock.max_frame_advance_ms() {
            return None;
        }
        let remaining = due - (clock.accumulator_ms() + self.elapsed_ms(now));
        if remaining <= 0. || remaining > step {
            return None;
        }
        // Round up so the timer cannot land just short of a complete substep.
        Some(now + Duration::from_nanos((remaining * 1e6).ceil() as u64))
    }

    pub(super) fn advance(&mut self, now: Instant) -> f64 {
        let next = self.project(now);
        let elapsed = next.duration_since(self.sample);
        self.sample = next;
        self.correction = Default::default();
        elapsed.as_secs_f64() * 1000.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Desktop, DesktopOptions, RaceDisplayEvent};

    #[test]
    fn hosted_cadence_absorbs_timer_jitter_and_rebases_after_stalls() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let interval = Duration::from_millis(16);
        let next = super::hosted_deadline(start, at(1), interval);
        assert_eq!(next, at(16));
        assert_eq!(super::hosted_deadline(next, at(18), interval), at(32));
        assert_eq!(super::hosted_deadline(next, at(200), interval), at(216));
    }

    #[test]
    fn hosted_overrun_does_not_sleep_another_frame() {
        let start = Instant::now();
        let interval = Duration::from_secs_f64(1. / 120.);
        let due = super::hosted_deadline(start, start, interval);
        let end = start + Duration::from_millis(9);
        assert_eq!(due.saturating_duration_since(end), Duration::ZERO);
        let following = super::hosted_deadline(due, end, interval);
        assert_eq!(following, start + interval * 2);
    }

    #[test]
    fn short_tap_is_consumed_in_order_at_the_first_complete_step() {
        let start = Instant::now();
        let mut pacing = FramePacing::new(start);
        let mut clock = SimulationClock::new();
        let mut input = super::super::DesktopInput::new(Default::default());
        let key = super::super::KeyCode::ArrowLeft;
        let at = |us| start + Duration::from_micros(us);
        clock.accumulate(pacing.advance(at(10_750)));
        for (us, down) in [(11_250, true), (11_750, false)] {
            let now = at(us);
            let time = clock.event_time_ms(pacing.elapsed_ms(now), true);
            if down {
                input.press(key, false, time);
            } else {
                input.release(key, time);
            }
            let first = input.pending_edges[0].event_at_ms;
            assert_eq!(pacing.input_deadline(now, &clock, first), Some(at(12_000)));
        }
        assert_eq!(pacing.input_deadline(at(12_000), &clock, 11.25), None);
        let end = clock.accumulate(pacing.advance(at(12_000))).unwrap();
        let edges = input.take_edges_through(end);
        assert_eq!(edges.len(), 2);
        assert!(edges[0].down && !edges[1].down);
        assert_eq!(edges[1].event_at_ms - edges[0].event_at_ms, 0.5);
    }

    #[test]
    fn ready_input_and_catch_up_never_delay_a_redraw() {
        let start = Instant::now();
        let pacing = FramePacing::new(start);
        let clock = SimulationClock::with_max_frame_advance(500.);
        for (us, event) in [(0, 0.), (2000, 2.), (3500, 1.), (500_100, 500.1)] {
            let now = start + Duration::from_micros(us);
            assert_eq!(pacing.input_deadline(now, &clock, event), None);
        }
    }

    #[test]
    fn window_cadence_tracks_acquisition_and_keeps_subframe_input_order() {
        let start = Instant::now();
        let mut pacing = FramePacing::new(start);
        let mut clock = SimulationClock::new();
        let mut at = start;
        for period in [7, 12, 20] {
            for frame in 0..32 {
                at += Duration::from_millis(period);
                let end = at + Duration::from_millis(if frame % 2 == 0 { 3 } else { 6 });
                pacing.presented(Some(at), end);
                let press = clock.event_time_ms(pacing.elapsed_ms(end), true);
                let draw = end + Duration::from_micros(500);
                let release = clock.event_time_ms(pacing.elapsed_ms(draw), true);
                let dt = pacing.advance(draw);
                if frame != 0 {
                    assert!((dt - period as f64).abs() < 0.25);
                }
                clock.accumulate(dt);
                assert!((release - press - 0.5).abs() < 1e-9);
                assert!((release - clock.sim_ms() - clock.accumulator_ms()).abs() < 1e-9);
            }
        }
        // Removing the projection pays back the remaining phase difference.
        pacing.presented(None, at + Duration::from_millis(8));
        let raw = at + Duration::from_millis(10);
        clock.accumulate(pacing.advance(raw));
        assert!(
            (clock.sim_ms() + clock.accumulator_ms()
                - raw.duration_since(start).as_millis() as f64)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn nonwindow_and_stalls_preserve_wall_time_and_bounded_catch_up() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pacing = FramePacing::new(start);
        let mut clock = SimulationClock::new();
        for ms in [3, 7, 20] {
            pacing.presented(None, at(ms));
            clock.accumulate(pacing.advance(at(ms)));
            assert_eq!(clock.sim_ms() + clock.accumulator_ms(), ms as f64);
        }
        pacing.presented(Some(at(30)), at(33));
        clock.accumulate(pacing.advance(at(33)));
        pacing.presented(Some(at(40)), at(740));
        assert_eq!(clock.accumulate(pacing.advance(at(740))), Some(532.));
        assert_eq!(clock.accumulator_ms(), 208.);
        assert_eq!(clock.accumulate(pacing.advance(at(752))), Some(752.));
    }

    #[test]
    fn pause_resume_and_recovery_start_fresh_intervals() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pacing = FramePacing::new(start);
        pacing.presented(Some(at(10)), at(13));
        pacing.advance(at(13));
        pacing.pause_transition(Some(PauseCommand::Pause), at(15));
        pacing.pause_transition(Some(PauseCommand::Resume), at(1015));
        pacing.presented(Some(at(1025)), at(1031));
        assert_eq!(pacing.advance(at(1031)), 16.);
        // A held surface retry repeats the observation and rebases after acceptance.
        pacing = FramePacing::new(at(1500));
        assert_eq!(pacing.advance(at(1503)), 3.);
    }

    #[test]
    fn losing_and_regaining_focus_clears_phase_without_losing_countdown_time() {
        let mut app = Desktop::new(None, DesktopOptions::new(800, 600), None, None).unwrap();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        app.pacing = FramePacing::new(start);
        app.pacing.presented(Some(at(10)), at(13));
        app.pacing.advance(at(13));
        app.pacing.presented(Some(at(20)), at(26));
        app.activity(RaceDisplayEvent::FocusChanged { focused: false })
            .unwrap();
        assert!(app.pacing.offset.is_none());
        app.activity(RaceDisplayEvent::FocusChanged { focused: true })
            .unwrap();
        assert_eq!(app.pacing.advance(at(33)), 20.);
    }
}

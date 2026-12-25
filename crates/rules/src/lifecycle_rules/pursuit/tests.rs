use super::{
    distance_m, local_rank, Event, Frame, Mode, Mode::*, Progress, Pursuit, Reason, Reason::*,
    Verdict,
};

fn race(mode: Mode) -> Pursuit {
    Pursuit::new(mode, 20, 0, 60_000)
}

fn frame(meters: f32) -> Frame {
    Frame {
        local_ms: 3000,
        just_started: false,
        local_finished: false,
        rank_before: 1,
        rank_after: 0,
        local_position: [0.; 3],
        opponent_position: Some([meters * 8., 0., 0.]),
    }
}

fn finish(reason: Reason, local_ms: u32, since_base_ms: i64) -> Event {
    Event::Finish(Verdict {
        reason,
        local_ms,
        since_base_ms,
    })
}

fn check_distance(position: [f32; 3], expected_m: f32, beyond: bool) {
    let mut sample = frame(0.);
    sample.opponent_position = Some(position);
    assert_eq!(distance_m(sample.local_position, position), expected_m);
    for mode in [Tracing, Escape] {
        let mut game = race(mode);
        let event = game.advance(sample);
        assert_eq!(game.failure_latched, mode == Tracing && beyond);
        if mode == Escape && beyond {
            assert_eq!(event, finish(Escaped, 3000, 3000));
        } else {
            assert_eq!(event, Event::None);
        }
    }
}

#[test]
fn zero_and_vertical_limit_are_in_range() {
    check_distance([0.; 3], 0., false);
    check_distance([0., 160., 0.], 20., false);
    check_distance([0., 0., 160.], 20., false);
}

#[test]
fn only_the_next_float_above_the_limit_is_outside() {
    check_distance([160_f32.next_down(), 0., 0.], 20_f32.next_down(), false);
    check_distance([160., 0., 0.], 20., false);
    check_distance([160_f32.next_up(), 0., 0.], 20_f32.next_up(), true);
}

#[test]
fn distance_rounds_in_single_precision_before_comparing() {
    assert!(160_f64.hypot(0.02) / 8. > 20.);
    check_distance([160., 0.02, 0.], 20., false);
}

#[test]
fn only_an_empty_slot_skips_post_world_checks() {
    // Rendering visibility is deliberately absent from the input contract.
    for mode in [Tracing, Escape] {
        let mut game = race(mode);
        let mut sample = frame(21.);
        sample.rank_after = 1;
        sample.opponent_position = None;
        assert_eq!(game.advance(sample), Event::None);
        assert!(!game.failure_latched);

        sample.local_ms += 16;
        sample.opponent_position = Some([168., 0., 0.]);
        let event = game.advance(sample);
        assert_eq!(
            event,
            if mode == Escape {
                finish(Escaped, 3016, 3016)
            } else {
                Event::None
            }
        );
        assert!(game.failure_latched);
    }
}

#[test]
fn tracing_first_place_needs_no_history_and_skips_distance() {
    let mut game = race(Tracing);
    let mut sample = frame(21.);
    sample.rank_before = 0;
    sample.rank_after = 1;
    assert_eq!(game.advance(sample), finish(Overtook, 3000, 3000));
    assert!(!game.failure_latched);
}

#[test]
fn tracing_reads_the_refreshed_lead_on_the_next_step() {
    let mut game = race(Tracing);
    let mut sample = frame(20.);
    assert_eq!(game.advance(sample), Event::None);
    assert!(!game.failure_latched);
    sample.rank_before = sample.rank_after;
    sample.local_ms += 1;
    assert_eq!(game.advance(sample), finish(Overtook, 3001, 3001));
}

#[test]
fn tracing_lost_contact_overrides_a_new_lead_even_after_recovery() {
    let mut game = race(Tracing);
    assert_eq!(game.advance(frame(21.)), Event::None);
    assert!(game.failure_latched);
    let mut sample = frame(20.);
    sample.rank_before = 0;
    sample.local_ms += 37;
    assert_eq!(game.advance(sample), finish(LostContact, 3037, 3037));
}

#[test]
fn escape_losing_the_lead_only_counts_strictly_after_the_shared_start() {
    for local_ms in [1999, 2000, 2001] {
        let mut game = Pursuit::new(Escape, 20, -2000, 60_000);
        let mut sample = frame(20.);
        sample.local_ms = local_ms;
        sample.rank_before = 0;
        sample.rank_after = 1;
        assert_eq!(game.advance(sample), Event::None);
        assert_eq!(game.failure_latched, local_ms > 2000);
        sample.local_ms = 2010;
        sample.rank_after = 0;
        let event = game.advance(sample);
        assert_eq!(
            event,
            if local_ms > 2000 {
                finish(Caught, 2010, 10)
            } else {
                Event::None
            }
        );
    }
}

#[test]
fn escape_wins_even_when_the_refreshed_rank_latches_failure() {
    let mut game = race(Escape);
    let mut sample = frame(21.);
    sample.rank_before = 0;
    sample.rank_after = 1;
    assert_eq!(game.advance(sample), finish(Escaped, 3000, 3000));
    assert!(game.failure_latched);
    sample.local_ms += 1;
    assert_eq!(game.advance(sample), Event::None);
    sample.local_ms = 8001;
    assert_eq!(
        game.advance(sample),
        Event::Publish(Verdict {
            reason: Escaped,
            local_ms: 3000,
            since_base_ms: 3000
        })
    );
}

#[test]
fn escape_cannot_win_after_a_previous_loss_of_rank() {
    let mut game = race(Escape);
    let mut sample = frame(20.);
    sample.rank_after = 1;
    assert_eq!(game.advance(sample), Event::None);
    assert!(game.failure_latched);
    let mut recovered = frame(21.);
    recovered.local_ms += 1;
    assert_eq!(game.advance(recovered), finish(Caught, 3001, 3001));
}

#[test]
fn crossing_precedes_distance_and_rank_but_not_timeout_or_pending_failure() {
    for mode in [Tracing, Escape] {
        // Without the crossing, tracing would lose contact and escape would
        // lose first place without already winning on distance.
        let mut sample = frame(if mode == Tracing { 21. } else { 20. });
        sample.rank_after = 1;
        sample.local_finished = true;
        let mut game = race(mode);
        assert_eq!(game.advance(sample), finish(FinishLine, 3000, 3000));
        assert!(!game.failure_latched);

        let mut late = Pursuit::new(mode, 20, 0, 2999);
        assert_eq!(late.advance(sample), finish(Timeout, 3000, 3000));
        let mut pending = race(mode);
        let previous = Frame {
            local_finished: false,
            local_ms: 2999,
            ..sample
        };
        assert_eq!(pending.advance(previous), Event::None);
        assert!(pending.failure_latched);
        assert_eq!(
            pending.advance(sample),
            finish(
                if mode == Tracing { LostContact } else { Caught },
                3000,
                3000
            )
        );
    }
}

#[test]
fn tracing_deadline_includes_the_recording_head_start() {
    for local_ms in [105409, 105410, 105411] {
        let mut game = Pursuit::new(Tracing, 20, 1000, 106410);
        let mut sample = frame(10.);
        sample.rank_before = 0;
        sample.local_ms = local_ms;
        assert_eq!(
            game.advance(sample),
            finish(
                if local_ms <= 105410 {
                    Overtook
                } else {
                    Timeout
                },
                local_ms,
                i64::from(local_ms) + 1000
            )
        );
    }
}

#[test]
fn escape_deadline_allows_the_local_head_start() {
    for local_ms in [103779, 103780, 103781] {
        let mut game = Pursuit::new(Escape, 20, -2000, 101780);
        let mut sample = frame(21.);
        sample.local_ms = local_ms;
        assert_eq!(
            game.advance(sample),
            finish(
                if local_ms <= 103780 { Escaped } else { Timeout },
                local_ms,
                i64::from(local_ms) - 2000
            )
        );
    }
}

#[test]
fn both_results_publish_once_strictly_after_five_seconds() {
    for passed in [true, false] {
        let mut game = Pursuit::new(Escape, 20, -2000, if passed { 2000 } else { 999 });
        let mut sample = frame(21.);
        let verdict = Verdict {
            reason: if passed { Escaped } else { Timeout },
            local_ms: 3000,
            since_base_ms: 1000,
        };
        assert_eq!(game.advance(sample), Event::Finish(verdict));
        for delay in [4999, 5000, 5001, 5002] {
            sample.local_ms = 3000 + delay;
            let expected = if delay == 5001 {
                Event::Publish(verdict)
            } else {
                Event::None
            };
            assert_eq!(game.advance(sample), expected);
        }
    }
}

#[test]
fn launch_runs_only_post_world_checks_and_retry_clears_the_result() {
    let mut game = Pursuit::new(Tracing, 30, 1000, 60_000);
    let mut sample = frame(31.);
    sample.just_started = true;
    sample.local_ms = 0;
    sample.rank_before = 0;
    assert_eq!(game.advance(sample), Event::None);
    assert!(game.failure_latched);
    sample.just_started = false;
    sample.local_ms = 1;
    assert_eq!(game.advance(sample), finish(LostContact, 1, 1001));
    sample.local_ms = 5002;
    assert!(matches!(game.advance(sample), Event::Publish(_)));
    game.reset();
    assert!(!game.failure_latched);
    sample.local_ms = 1;
    assert_eq!(game.advance(sample), finish(Overtook, 1, 1001));
    sample.local_ms = 5002;
    assert!(matches!(game.advance(sample), Event::Publish(_)));
}

#[test]
fn active_rank_uses_raw_lap_then_sequence_then_single_precision_progress() {
    let grid = Progress {
        lap: 0,
        sequence: 19,
        local_distance: 80.,
    };
    let first = Progress {
        lap: 1,
        sequence: 0,
        local_distance: 0.,
    };
    assert_eq!(local_rank(grid, first), 1);
    assert_eq!(local_rank(first, grid), 0);
    assert_eq!(
        local_rank(
            grid,
            Progress {
                sequence: 18,
                local_distance: 300.,
                ..grid
            }
        ),
        0
    );
    assert_eq!(
        local_rank(
            grid,
            Progress {
                local_distance: 80_f32.next_up(),
                ..grid
            }
        ),
        1
    );
    assert_eq!(local_rank(grid, grid), 0);
    assert_eq!(
        local_rank(
            first,
            Progress {
                local_distance: -0.,
                ..first
            }
        ),
        0
    );
}

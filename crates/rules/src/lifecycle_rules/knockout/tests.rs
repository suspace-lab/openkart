use super::{Knockout, KnockoutMode};

fn race(mode: KnockoutMode, count: usize) -> Knockout {
    Knockout::new(mode, count, 3).unwrap()
}

#[test]
fn roster_bounds_and_lap_count_are_validated_at_creation() {
    for count in [1, 9] {
        assert!(Knockout::new(KnockoutMode::Lap, count, 1).is_err());
    }
    assert!(Knockout::new(KnockoutMode::Rank, 2, 0).is_err());
    let mut ko = race(KnockoutMode::Rank, 8);
    ko.update_from_progress(&[(1., 10.); 8]).unwrap();
    assert!(!ko.complete() && !ko.failed() && ko.retired().is_empty());
    let mut progress = [(1., 10.); 8];
    progress[0].1 = 11.;
    ko.update_from_progress(&progress).unwrap();
    assert_eq!(ko.retired(), [7, 6, 5, 4, 3, 2, 1]);
    assert!(ko.complete());
}

#[test]
fn rank_ties_favor_recordings_then_the_higher_slot() {
    let mut ko = race(KnockoutMode::Rank, 3);
    ko.update_from_progress(&[(1., 100.); 3]).unwrap();
    assert!(!ko.complete && !ko.failed && ko.retired.is_empty());

    // Even a one-unit lead beats both recordings. The report keeps their order.
    ko.update_from_progress(&[(1., 101.), (1., 100.), (1., 100.)])
        .unwrap();
    assert!(ko.complete && !ko.failed);
    assert_eq!(ko.retired(), [2, 1]);
}

#[test]
fn rank_compacts_active_places_and_ignores_retired_finishers() {
    let mut ko = race(KnockoutMode::Rank, 4);
    ko.update_from_progress(&[(1., 30.), (1., 10.), (1., 40.), (1., 20.)])
        .unwrap();
    assert_eq!(ko.retired(), [3, 1]);
    assert!(!ko.complete && !ko.failed);

    // Slot 1 crossed the line and slot 3 is ahead of the remaining opponent.
    // Neither takes a place or triggers the opponent-finished failure.
    ko.update_from_progress(&[(2., 60.), (4., 200.), (2., 40.), (2., 50.)])
        .unwrap();
    assert_eq!(ko.retired(), [3, 1, 2]);
    assert!(ko.complete && !ko.failed);
}

#[test]
fn rank_checks_local_finish_before_opponent_finish_and_resets_on_retry() {
    let mut ko = race(KnockoutMode::Rank, 2);
    ko.update_from_progress(&[(3., 90.), (4., 100.)]).unwrap();
    assert!(ko.failed && !ko.complete);
    ko.update_from_progress(&[(4., 110.), (4., 100.)]).unwrap();
    assert!(ko.failed && !ko.complete);

    ko.reset();
    ko.update_from_progress(&[(4., 110.), (4., 110.)]).unwrap();
    assert!(ko.complete && !ko.failed);
    assert!(ko.retired.is_empty());
}

#[test]
fn lap_retires_only_the_last_active_racer_at_each_threshold() {
    let mut ko = race(KnockoutMode::Lap, 3);
    ko.update_from_progress(&[(2., 100.), (1., 0.), (1., 90.)])
        .unwrap();
    assert!(ko.retired.is_empty());
    ko.update_from_progress(&[(2., 100.), (1., 0.), (2., 110.)])
        .unwrap();
    assert_eq!(ko.retired, [1]);
    assert_eq!(ko.threshold, 2.);

    ko.update_from_progress(&[(3., 200.), (1., 0.), (2., 110.)])
        .unwrap();
    assert_eq!(ko.retired, [1, 2]);
    assert!(!ko.complete && !ko.failed);
    ko.update_from_progress(&[(4., 300.), (1., 0.), (2., 110.)])
        .unwrap();
    assert!(ko.complete);

    ko.reset();
    assert!(ko.retired.is_empty());
    assert_eq!(ko.threshold, 1.);
    ko.update_from_progress(&[(1., 100.), (2., 110.), (2., 120.)])
        .unwrap();
    assert!(ko.failed && !ko.complete);
}

#[test]
fn progress_requires_a_complete_roster_and_integer_laps() {
    let mut ko = race(KnockoutMode::Rank, 2);
    assert!(ko.update_from_progress(&[]).is_err());
    assert!(ko.update_from_progress(&[(1., 0.)]).is_err());
    assert!(ko.update_from_progress(&[(1., 0.), (1.5, 1.)]).is_err());
    assert!(!ko.failed && !ko.complete && ko.retired.is_empty());
}

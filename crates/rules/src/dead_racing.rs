//! Dead Racing rules shared by the native race and the room service.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Forward,
    Reverse,
}

impl Side {
    pub fn from_start_slot(slot: u8) -> Option<Self> {
        match slot {
            0..=3 => Some(Self::Forward),
            4..=7 => Some(Self::Reverse),
            _ => None,
        }
    }
}

/// Both starting banks must be equally populated, with at least two
/// drivers on each side. Team membership comes from the frozen roster.
pub fn valid_teams(ids: impl IntoIterator<Item = u8>) -> bool {
    let mut counts = [0; 2];
    for id in ids {
        let index = match id {
            1 => 0,
            2 => 1,
            _ => return false,
        };
        counts[index] += 1;
        if counts[index] > 4 {
            return false;
        }
    }
    counts[0] >= 2 && counts[0] == counts[1]
}

pub const TARGET_DELAY_MS: f64 = 5_000.;
pub const TEAM_WARNING_MS: f64 = 3_000.;

// The stage clears the targeting gate on the first frame at or after
// start + 5000 ms.
pub fn targets_enabled(start: f64, now: f64) -> bool {
    now >= start + TARGET_DELAY_MS
}

// The warning is visible from receipt through 3000 ms and clears strictly
// after the warning window ends.
pub fn team_warning_visible(received: f64, now: f64) -> bool {
    now >= received && now <= received + TEAM_WARNING_MS
}

// Squared distance and forward dot are evaluated as f32, the first equal
// candidate is kept, and rivals are filtered by side before selecting the
// nearest one.
pub fn approach_distance(position: [f64; 3], forward: [f64; 3], opponent: [f64; 3]) -> Option<f32> {
    let delta: [f32; 3] = std::array::from_fn(|i| (opponent[i] as f32) - (position[i] as f32));
    let d = delta.map(f64::from);
    let distance = d.iter().map(|x| x * x).sum::<f64>() as f32;
    let front = d.into_iter().zip(forward).map(|(a, b)| a * b).sum::<f64>() as f32;
    (distance < 17_500. && front > -2.).then_some(distance)
}

// Uses the absolute stage tick for the crash alpha.
pub fn crash_alpha(crash: f64, now: f64) -> u8 {
    if now < crash || now - crash >= TEAM_WARNING_MS {
        return 0;
    }
    (now as u32 % 255) as u8
}

/// Authoritative rows are already ranked. The first finished team wins.
pub fn first_ranked_winner(first: Option<(u8, Option<u32>)>) -> Option<u8> {
    match first {
        Some((team @ 1..=2, Some(_))) => Some(team),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_balanced_red_and_blue_fields_can_start() {
        for pairs in 2..=4 {
            assert!(valid_teams([2, 1].into_iter().cycle().take(pairs * 2)));
        }
        for ids in [
            &[1, 2][..],
            &[1, 1, 1, 2],
            &[1, 1, 2, 3],
            &[1, 1, 2, 2, 1],
            &[1, 2, 1, 2, 1, 2, 1, 2, 1, 2],
        ] {
            assert!(!valid_teams(ids.iter().copied()));
        }
    }

    #[test]
    fn clocks_and_start_banks_follow_the_documented_boundaries() {
        assert!(!targets_enabled(100., 5_099.5));
        assert!(targets_enabled(100., 5_100.));
        assert!(!team_warning_visible(100., 99.));
        assert!(team_warning_visible(100., 100.));
        assert!(team_warning_visible(100., 3_100.));
        assert!(!team_warning_visible(100., 3_100.5));
        assert_eq!(Side::from_start_slot(3), Some(Side::Forward));
        assert_eq!(Side::from_start_slot(4), Some(Side::Reverse));
        assert_eq!(Side::from_start_slot(8), None);
        assert_eq!(
            approach_distance([0.; 3], [0., 1., 0.], [3., 4., 0.]),
            Some(25.)
        );
        assert_eq!(
            approach_distance([0.; 3], [0., 1., 0.], [0., -2., 0.]),
            None
        );
        assert_eq!(
            approach_distance([0.; 3], [0., 1., 0.], [0., 140., 0.]),
            None
        );
        assert_eq!(crash_alpha(100., 3_099.), 39);
        assert_eq!(crash_alpha(100., 3_100.), 0);
    }
}

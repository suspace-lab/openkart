//! Project the authoritative receipt into the camera's driver order and the result list.
use crate::{RolloutFrame, TeamScore};
use openkart_race_hud::finish::FinishOutcome;

#[derive(Debug)]
pub(crate) struct Row {
    pub slot: usize,
    pub rank: Option<u8>,
    pub team: Option<u8>,
    pub name: String,
    pub finish: Option<f64>,
}

impl Row {
    fn outcome(&self, winning_team: Option<u8>) -> FinishOutcome {
        let won = match self.team {
            Some(team) => Some(team) == winning_team && self.rank.is_some(),
            None => self.rank == Some(1),
        };
        if won {
            FinishOutcome::BeatTarget
        } else {
            FinishOutcome::MissedTarget
        }
    }
}

/// The camera driver moves to row zero. Other seats retain grid order.
pub(crate) fn grid_slot(focus: usize, row: usize) -> usize {
    match row {
        0 => focus,
        i if i <= focus => i - 1,
        i => i,
    }
}

/// Frames are camera-first, everything else stays in grid order. Discard
/// solo record gestures before the verified result, even for an early finisher.
fn project(
    frames: &mut [RolloutFrame],
    focus: usize,
    ranks: Option<&[Option<u8>]>,
    teams: Option<&[u8]>,
    names: &[String],
    winner: Option<u8>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for (i, frame) in frames.iter_mut().enumerate() {
        let slot = grid_slot(focus, i);
        let mut motion = 0;
        if let Some(ranks) = ranks {
            let row = Row {
                slot,
                rank: ranks[slot],
                team: teams.map(|ids| ids[slot]),
                name: names[slot].clone(),
                finish: frame.finish_ms,
            };
            motion = row.outcome(winner).rider_motion();
            rows.push(row);
        }
        if let Some(pose) = &mut frame.rider {
            pose.finish_motion = motion;
        }
    }
    rows.sort_by_key(|r| (r.rank.unwrap_or(u8::MAX), r.slot));
    rows
}

#[derive(Default)]
pub(crate) struct Results {
    pub rows: Vec<Row>,
    pub scores: Vec<TeamScore>,
    pub slot: Option<usize>,
    pub age_ms: f64,
}

impl Results {
    pub const SLIDE_MS: f64 = 250.;

    pub(super) fn advance(&mut self, elapsed_ms: f64) {
        let end = f64::from(openkart_race_hud::character_motion::RESULT_MOTION_MS) + Self::SLIDE_MS;
        self.age_ms = (self.age_ms + elapsed_ms).min(end);
    }

    pub(super) fn accept(
        &mut self,
        frames: &mut [RolloutFrame],
        ranks: Option<&[Option<u8>]>,
        feed: &crate::session::feed::Subscription,
        names: &[String],
    ) -> Option<FinishOutcome> {
        let focus = feed.slot.unwrap_or(0);
        let winner = TeamScore::winner(&feed.status.scores);
        let rows = project(frames, focus, ranks, feed.teams(), names, winner);
        if rows.is_empty() {
            return None;
        }
        let outcome = rows
            .iter()
            .find(|r| r.slot == focus)
            .unwrap()
            .outcome(winner);
        self.rows = rows;
        self.scores.clone_from(&feed.status.scores);
        self.slot = feed.slot;
        self.age_ms = 0.;
        Some(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_race_engine::RiderPose;

    fn driver(time: Option<f64>) -> RolloutFrame {
        RolloutFrame {
            rider: Some(RiderPose {
                resetting: false,
                visible: true,
                visual_mode: 0,
                scale: [1.; 3],
                secondary: [1.; 3],
                finish_motion: 12,
                affect: None,
                pose_revision: 0,
            }),
            finish_ms: time,
            best_lap_ms: time.unwrap_or(0.) / 2.,
            ..Default::default()
        }
    }

    #[test]
    fn result_order_and_gestures_follow_receipt_even_when_camera_is_last() {
        let names = ["A", "B", "B", "D"].map(str::to_owned);
        let mut frames = [
            driver(None),
            driver(Some(2345.)),
            driver(Some(2345.)),
            driver(None),
        ];
        let motions = |frames: &[RolloutFrame; 4]| frames.map(|f| f.rider.unwrap().finish_motion);
        assert!(project(&mut frames, 3, None, None, &[], None).is_empty());
        assert_eq!(motions(&frames), [0; 4]);
        let ranks = [Some(2), Some(1), None, None];
        let rows = project(&mut frames, 3, Some(&ranks), None, &names, None);
        assert_eq!(
            rows.iter().map(|r| r.slot).collect::<Vec<_>>(),
            [1, 0, 2, 3]
        );
        assert_eq!(motions(&frames), [13, 13, 12, 13]);
        assert_eq!(rows[0].name, "B");
        assert_eq!(rows[3].finish, None);
        // A speed team can beat the first finisher on points. A retired
        // teammate still gets a retirement gesture, never a finish time.
        let teams = [2, 1, 1, 2];
        project(&mut frames, 3, Some(&ranks), Some(&teams), &names, Some(2));
        assert_eq!(motions(&frames), [13, 12, 13, 13]);
    }

    #[test]
    fn watching_eight_retirements_has_no_winner_or_invented_times() {
        let mut frames = [driver(None); 8];
        let names = (1..=8).map(|i| format!("Player {i}")).collect::<Vec<_>>();
        let rows = project(
            &mut frames,
            0,
            Some(&[None; 8]),
            Some(&[1, 2, 1, 2, 1, 2, 1, 2]),
            &names,
            None,
        );
        assert_eq!(rows.len(), 8);
        assert!(rows
            .iter()
            .all(|row| row.finish.is_none() && row.outcome(None) == FinishOutcome::MissedTarget));
        assert!(frames.iter().all(|f| f.rider.unwrap().finish_motion == 13));
    }
}

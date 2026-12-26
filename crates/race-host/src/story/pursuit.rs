//! Sample the single recording on the same simulation revision as the player.
use super::{route_progress, GhostSampler, NativeSession, RaceEngine, Report};
use openkart_rules::lifecycle_rules::pursuit::{
    distance_m, local_rank, Event, Frame, Progress, Pursuit, Reason,
};

pub(super) struct StoryPursuit {
    pub(super) rules: Pursuit,
    pub(super) sampler: GhostSampler,
    previous_rank: Option<u32>,
}

impl StoryPursuit {
    pub(super) fn new(rules: Pursuit, sampler: GhostSampler) -> Self {
        Self {
            rules,
            sampler,
            previous_rank: None,
        }
    }

    #[cfg(feature = "desktop")]
    pub(super) fn reset(&mut self) -> Result<(), String> {
        self.previous_rank = None;
        self.rules.reset();
        self.sampler.reset()
    }

    pub(super) fn update<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
        report: &mut Report,
        time: f64,
    ) -> Result<bool, String> {
        // Countdown and GO can both read zero. Only the first racing
        // observation supplies the rank for the next pre-world check.
        if session.last.phase != 2 && !session.last.finished {
            return Ok(false);
        }
        // Loading a pursuit requires a recording. Its first actor occupies
        // slot one throughout the race, including the local head start.
        let route = route_progress(session, 0, &mut self.sampler, time)?;
        let [x, y, z] = self.sampler.sample(time)?.position;
        let obs = &session.last;
        let local_position = obs.position.map(|v| v as f32);
        let opponent_position = [x as f32, z as f32, -y as f32];
        let sequences = &session
            .story_track
            .as_ref()
            .ok_or("Missing story track")?
            .sequences;
        let progress = |lap, section: usize, distance: f64| -> Result<Progress, String> {
            let sequence = sequences
                .get(section)
                .copied()
                .flatten()
                .ok_or("missing story section sequence")?;
            Ok(Progress {
                lap,
                sequence,
                local_distance: distance as f32,
            })
        };
        let rank_after = local_rank(
            progress(obs.route_lap, obs.section as usize, obs.local_distance)?,
            progress(route[1] as i32, route[0] as usize, route[2])?,
        );
        let previous = self.previous_rank.replace(rank_after);
        report.lead_m = Some((obs.continuous_distance - route[4]) / 8.);
        report.distance_m = Some(distance_m(local_position, opponent_position).into());
        let event = self.rules.advance(Frame {
            local_ms: time as u32,
            just_started: previous.is_none(),
            local_finished: obs.finished,
            rank_before: previous.unwrap_or(rank_after),
            rank_after,
            local_position,
            opponent_position: Some(opponent_position),
        });
        // The desktop and headless loops already own result presentation.
        let Event::Finish(verdict) = event else {
            return Ok(false);
        };
        let reason = match verdict.reason {
            Reason::Overtook => "overtook",
            Reason::Escaped => "escaped",
            Reason::FinishLine => "finishLine",
            Reason::Timeout => "timeout",
            Reason::LostContact => "lostContact",
            Reason::Caught => "caught",
        };
        let passed = verdict.reason.passed();
        report.record(passed, reason, verdict.local_ms);
        report.finish_since_base_ms = passed.then_some(verdict.since_base_ms);
        Ok(!obs.finished)
    }
}

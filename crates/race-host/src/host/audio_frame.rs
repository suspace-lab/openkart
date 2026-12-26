use super::session::FrameObservation;
use openkart_race_hud::finish::FinishOutcome;
/// One frame of audio-relevant simulation state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioFrame {
    pub speed: f64,
    pub speed_kmh: f64,
    pub drifting: bool,
    pub draft_active: bool,
    pub slipstream_charging: bool,
    pub transforming: bool,
    pub pressed: bool,
    pub focus: usize,
    /// Active magnetic locks as (owner, cast, target).
    pub magnets: Vec<(usize, u64, usize)>,
    pub boost_state: u32,
    pub dual_boost: u32,
    pub charger: bool,
    pub exceed: bool,
    pub time_ms: u32,
    pub race_generation: u32,
    pub finish_outcome: Option<FinishOutcome>,
    pub finish_count_second: Option<u32>,
    pub room_first_crossing: Option<bool>,
    pub wrong_way_since: Option<f64>,
    pub collision: f64,
    pub landing_strength: Option<f64>,
    pub steering_collision: f64,
    pub road_sound: Option<String>,
    pub countdown_step: u32,
    pub phase: u32,
    pub lap: u32,
    pub total_laps: u32,
    pub finished: bool,
    pub retired: bool,
    pub paused: bool,
    pub reset: bool,
}

impl AudioFrame {
    pub(crate) fn retire(&mut self) {
        // Switch only the sound mix to results. A retirement has no finish-line FX.
        self.phase = 4;
        self.retired = true;
        self.finished = true;
        self.wrong_way_since = None;
        self.finish_outcome = Some(FinishOutcome::MissedTarget);
    }

    pub fn from_observation(obs: &FrameObservation, total_laps: u32) -> Self {
        Self {
            speed: obs.speed_kmh.max(0.0),
            speed_kmh: obs.speed_kmh.max(0.0),
            drifting: false,
            draft_active: obs.dashboard.draft_on,
            time_ms: obs.time_ms as u32,
            race_generation: obs.revision.generation,
            finish_outcome: obs.finish_outcome,
            wrong_way_since: obs.wrong_way_since,
            countdown_step: obs.countdown_step,
            phase: obs.phase,
            paused: obs.phase == 5,
            lap: obs.lap,
            total_laps,
            finished: obs.finished,
            ..Self::default()
        }
    }
}

#[cfg(any(feature = "desktop", test))]
impl AudioFrame {
    pub(crate) fn read_magnets(
        &mut self,
        view: &openkart_rules::race_items::ItemView,
        focus: usize,
    ) {
        self.focus = focus;
        self.magnets.clear();
        for lock in &view.active {
            if lock.item == openkart_rules::race_items::Item::Magnet
                && lock.phase == "use"
                && lock.at <= view.now
                && view.now < lock.until
                && lock.owner != lock.target
                && lock.target < view.slots.len()
                && lock.owner < view.slots.len()
                && (focus == lock.owner || focus == lock.target)
            {
                self.magnets.push((lock.owner, lock.cast, lock.target));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_rules::race_items::{Item, ItemView, Visible};

    #[test]
    fn magnet_tracks_only_live_locks_for_the_listener() {
        let mut view = ItemView {
            now: 10,
            slots: vec![Default::default(); 3],
            active: vec![Visible {
                cast: 42,
                item: Item::Magnet,
                phase: "use".into(),
                owner: 0,
                target: 1,
                at: 10,
                until: 40,
                flight: None,
                ground: None,
                from: [0.; 3],
            }],
            ..Default::default()
        };
        let mut frame = AudioFrame::default();
        frame.read_magnets(&view, 0);
        assert_eq!(frame.magnets, [(0, 42, 1)]);
        frame.read_magnets(&view, 2);
        assert!(frame.magnets.is_empty());
        frame.read_magnets(&view, 1);
        assert_eq!(frame.magnets, [(0, 42, 1)]);
        view.slots.truncate(1);
        frame.read_magnets(&view, 0);
        assert!(frame.magnets.is_empty());
        view.slots.push(Default::default());
        view.now = 40;
        frame.read_magnets(&view, 0);
        assert!(frame.magnets.is_empty());
        view.now = 20;
        view.active.clear();
        frame.read_magnets(&view, 0);
        assert!(frame.magnets.is_empty());
    }
}

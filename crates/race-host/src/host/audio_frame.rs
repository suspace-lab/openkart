use super::session::FrameObservation;
use openkart_race_hud::finish::FinishOutcome;
/// One frame of audio-relevant simulation state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioFrame {
    pub speed: f64,
    pub speed_kmh: f64,
    pub drifting: bool,
    pub boost_state: u32,
    pub dual_boost: u32,
    pub charger: bool,
    pub exceed: bool,
    pub time_ms: u32,
    pub race_generation: u32,
    pub finish_outcome: Option<FinishOutcome>,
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
    pub paused: bool,
    pub reset: bool,
}

impl AudioFrame {
    pub fn from_observation(obs: &FrameObservation, total_laps: u32) -> Self {
        Self {
            speed: obs.speed_kmh.max(0.0),
            speed_kmh: obs.speed_kmh.max(0.0),
            drifting: false,
            time_ms: obs.time_ms as u32,
            race_generation: obs.revision.generation,
            finish_outcome: obs.finish_outcome,
            wrong_way_since: obs.wrong_way_since,
            countdown_step: obs.countdown_step,
            phase: obs.phase,
            lap: obs.lap,
            total_laps,
            finished: obs.finished,
            ..Self::default()
        }
    }
}

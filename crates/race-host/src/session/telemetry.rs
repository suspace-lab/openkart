use crate::{host::FrameObservation, Race};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Default)]
pub struct Topics {
    pub hud: Option<u8>,
    pub wheels: Option<u8>,
    pub edges: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub host: &'static str,
    pub input_source: &'static str,
    pub control_used: bool,
}

impl Default for Origin {
    fn default() -> Self {
        Self {
            host: "desktop",
            input_source: "local",
            control_used: false,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settlement {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<&'static str>,
    pub race_metadata: Option<Box<crate::host::ghost::RecordMetadata>>,
    pub eligibility: bool,
    pub save_attempted: bool,
    pub record_saved: bool,
    pub ghost_saved: bool,
    pub new_record: bool,
    pub reason_code: &'static str,
    pub finish_ms: f64,
    pub results_ready: bool,
    #[serde(flatten)]
    pub origin: Origin,
}
impl Settlement {
    pub(crate) fn new(race: &Race, f: &FrameObservation, scripted: bool) -> Self {
        Self {
            recording: None,
            race_metadata: race
                .legacy()
                .ok()
                .and_then(|l| l.competition.record_metadata())
                .cloned()
                .map(Box::new),
            eligibility: race.eligible_by_rules,
            save_attempted: false,
            record_saved: false,
            ghost_saved: false,
            new_record: false,
            reason_code: if scripted {
                "scripted"
            } else if !race.eligible_by_rules {
                "ineligible"
            } else if !race.recording_allowed {
                "recordsOff"
            } else {
                "noRecording"
            },
            finish_ms: f.results.map_or(f.elapsed_ms, |r| r.finish_ms),
            results_ready: scripted,
            origin: race.origin,
        }
    }

    pub(crate) fn record(
        &mut self,
        result: &Result<Option<crate::host::ghost::SavedBest>, String>,
    ) {
        self.save_attempted = !matches!(result, Ok(None));
        self.reason_code = match result {
            Ok(Some(saved)) => {
                self.record_saved = saved.record_written;
                self.new_record = saved.new_record;
                self.ghost_saved = saved.ghost_saved;
                if saved.ghost_error.is_some() {
                    "ghostFailed"
                } else if self.new_record {
                    "newRecord"
                } else {
                    "notFaster"
                }
            }
            Ok(None) => "noRecording",
            Err(_) => "saveFailed",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub edge_seq: u64,
    pub logical_action: Option<&'static str>,
    pub down: Option<bool>,
    pub clear_reason: Option<&'static str>,
    pub held_mask: u8,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hud {
    pub phase_name: Option<&'static str>,
    pub countdown_step: u32,
    pub countdown_start_sim_ms: Option<f64>,
    pub countdown_remaining_ms: Option<f64>,
    pub go_sim_ms: Option<f64>,
    pub lap: u32,
    pub laps: u32,
    pub best_lap_ms: Option<f64>,
    pub gauge_ratio: f64,
    pub gauge_full: bool,
    pub small_boost_ready: Option<bool>,
}

impl Hud {
    pub(super) fn read(f: &FrameObservation, sim_ms: f64, laps: u32) -> Self {
        use openkart_race_hud::presentation::COUNTDOWN_MS;
        let start = f
            .countdown_start_ms
            .map(|start| sim_ms + (start - f.time_ms));
        let go = start.map(|s| s + COUNTDOWN_MS);
        Self {
            phase_name: if f.finished && f.phase == 2 {
                Some("finished")
            } else {
                [
                    "initializing",
                    "countdown",
                    "racing",
                    "finished",
                    "results",
                    "paused",
                ]
                .get(f.phase as usize)
                .copied()
            },
            countdown_step: f.countdown_step,
            countdown_start_sim_ms: start,
            countdown_remaining_ms: go.map(|g| (g - sim_ms).clamp(0., COUNTDOWN_MS)),
            go_sim_ms: go,
            lap: f.lap,
            laps,
            best_lap_ms: (f.best_lap_ms > 0.).then_some(f.best_lap_ms),
            gauge_ratio: f.gauge_ratio,
            gauge_full: f.gauge_full,
            small_boost_ready: f.small_boost_ready,
        }
    }
}

pub(super) fn due(last: &mut Option<f64>, now: f64, hz: Option<u8>) -> bool {
    if hz.is_some_and(|hz| last.is_none_or(|t| now - t >= 1000. / f64::from(hz))) {
        *last = Some(now);
        true
    } else {
        false
    }
}

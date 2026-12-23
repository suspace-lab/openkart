//! Timing and visible stages of the race finish presentation.
use crate::orchestrator::RaceResults;
use crate::{format_classic_time, format_race_time, AttributeKind, HudStyle, NodePatch};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FinishStage {
    Racing,
    Finish,
    Results,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishOutcome {
    BeatTarget,
    MissedTarget,
}

impl FinishOutcome {
    pub fn against_best(elapsed_ms: f64, previous_best_ms: Option<f64>) -> Self {
        if previous_best_ms.is_none_or(|best| elapsed_ms < best) {
            Self::BeatTarget
        } else {
            Self::MissedTarget
        }
    }

    pub fn rider_motion(self) -> u32 {
        match self {
            Self::BeatTarget => 12,
            Self::MissedTarget => 13,
        }
    }

    pub fn cue(self, bank: ResultMusicBank) -> FinishCue {
        let music = match (bank, self) {
            (ResultMusicBank::Classic, Self::BeatTarget) => ResultMusic::Exact {
                path: "sound_/bgm/main/game_win.ogg",
            },
            (ResultMusicBank::Classic, Self::MissedTarget) => ResultMusic::Exact {
                path: "sound_/bgm/main/game_lose.ogg",
            },
            (ResultMusicBank::Numbered, outcome) => ResultMusic::Numbered {
                directory: "sound_/bgm/main",
                prefix: if outcome == Self::BeatTarget {
                    "008_"
                } else {
                    "009_"
                },
                extension: "ogg",
            },
        };
        FinishCue {
            rider_motion: self.rider_motion(),
            music,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResultMusicBank {
    Classic,
    #[serde(alias = "p3563")]
    Numbered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "lookup", rename_all = "camelCase")]
pub enum ResultMusic {
    Exact {
        path: &'static str,
    },
    Numbered {
        directory: &'static str,
        prefix: &'static str,
        extension: &'static str,
    },
}

/// Resource and pose selection for the existing one-shot lifecycle actions.
/// Reading the selection does not consume or emit an audio or animation edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishCue {
    pub rider_motion: u32,
    pub music: ResultMusic,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishFrame {
    pub stage: FinishStage,
    pub finish_at_ms: Option<f64>,
    pub results: Option<RaceResults>,
    pub record_at_ms: Option<f64>,
    pub lifecycle_complete: bool,
}

impl Default for FinishFrame {
    fn default() -> Self {
        Self {
            stage: FinishStage::Racing,
            finish_at_ms: None,
            results: None,
            record_at_ms: None,
            lifecycle_complete: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FinishNodes {
    pub banner: Option<u32>,
    pub panel: Option<u32>,
    pub times: Option<u32>,
    pub record: Option<u32>,
    pub time: [Option<u32>; 3],
    pub best: [Option<u32>; 3],
}

impl FinishFrame {
    pub fn patches(self, nodes: FinishNodes, style: HudStyle) -> Vec<NodePatch> {
        let mut rows = Vec::new();
        let mut push = |node, kind, value| {
            if let Some(node) = node {
                rows.push(NodePatch { node, kind, value });
            }
        };
        let results = self.results.filter(|_| self.stage == FinishStage::Results);
        let record = self.record_at_ms.filter(|_| results.is_some());
        for (node, visible) in [
            (nodes.banner, self.stage == FinishStage::Finish),
            (nodes.panel, results.is_some()),
            (nodes.times, results.is_some()),
            (nodes.record, record.is_some()),
        ] {
            push(node, AttributeKind::Visible, visible.to_string());
        }
        for (node, start) in [(nodes.banner, self.finish_at_ms), (nodes.record, record)] {
            if let Some(start) = start {
                push(node, AttributeKind::ControlStartMs, start.to_string());
            }
        }
        if let Some(result) = results {
            let format_time = match style {
                HudStyle::Classic => format_classic_time,
                HudStyle::Modern => format_race_time,
            };
            for (nodes, time) in [
                (nodes.time, result.finish_ms),
                (nodes.best, result.whole_race_best_ms),
            ] {
                for (node, text) in nodes.into_iter().zip(format_time(time)) {
                    push(node, AttributeKind::Text, text);
                }
            }
        }
        rows
    }

    pub fn classic_action_start(self, time: f64, duration: f64) -> Option<f64> {
        self.finish_at_ms.filter(|&start| {
            self.stage == FinishStage::Finish && (start..start + duration).contains(&time)
        })
    }
}

impl FinishStage {
    pub fn from_race(finished: bool, phase: u32) -> Self {
        match (finished, phase) {
            (false, _) => Self::Racing,
            (true, 4..) => Self::Results,
            (true, _) => Self::Finish,
        }
    }
}

/// Teardown is gated by what has actually reached the surface and mixer.
#[derive(Default)]
pub struct FinishPresentation {
    frame_pending: bool,
    results_presented: bool,
}

impl FinishPresentation {
    /// The first finish pose was produced by the driving clock.
    pub fn stage_finish_event(&mut self) {
        self.frame_pending = true;
    }

    /// Stage one visible frame. A retry reuses the staged lifecycle and pose,
    /// while a delayed redraw can advance by at most one frame's budget.
    pub fn stage_frame(&mut self, visible: bool, elapsed_ms: f64, budget_ms: f64) -> Option<f64> {
        if !visible || self.frame_pending {
            return None;
        }
        self.frame_pending = true;
        Some(elapsed_ms.min(budget_ms))
    }

    pub fn presented(
        &mut self,
        stage: FinishStage,
        lifecycle_complete: bool,
        cue_complete: bool,
    ) -> bool {
        self.frame_pending = false;
        self.results_presented |= stage == FinishStage::Results;
        self.results_presented && lifecycle_complete && cue_complete
    }

    pub fn can_dismiss(&self, lifecycle_complete: bool, outputs_ready: bool) -> bool {
        self.results_presented && lifecycle_complete && outputs_ready
    }
}

/// Finish and warp use the same rounded target and 375 ms reveal.
pub fn letterbox_height(height: f64, elapsed: f64) -> f64 {
    ((height * 0.09375 + 0.5).floor() * (elapsed / 375.).clamp(0., 1.) + 0.5).floor()
}

/// The original action window starts one complete authored duration before timeout.
pub fn countdown_start(deadline: f64, duration: f64) -> f64 {
    deadline - duration
}

//! Multiplayer countdown, finish, and result publication rules.
use crate::wire::{boolean_or_nonzero, err, number_or_zero, text_or_empty, tick};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lifecycle {
    pub state: u32,
    pub start_at_ms: u32,
    pub finished_elapsed_ms: u32,
    pub finish_signal_at_ms: u32,
    pub race_over_at_ms: u32,
    pub countdown_step: u32,
    pub raceover_shown: bool,
    pub last_announced_lap: u32,
    #[serde(default)]
    pub pending_finish_effect: bool,
}
pub enum LifecycleCommand {
    Reset,
    Timing {
        time: u32,
        signal: TimingSignal,
        finish_window_active: bool,
    },
    Authoritative {
        elapsed_ms: f64,
    },
    Update {
        time: u32,
        progress: f64,
        total: f64,
        result_roster_ready: bool,
    },
}

pub enum TimingSignal {
    Start,
    Finish,
    RaceOver,
}

impl LifecycleCommand {
    pub fn from_wire(command: &Value) -> Result<Self, String> {
        match text_or_empty(&command["op"]) {
            "reset" => Ok(Self::Reset),
            "timing" => Ok(Self::Timing {
                time: tick(number_or_zero(&command["atMs"]))
                    .wrapping_sub(tick(number_or_zero(&command["offset"]))),
                signal: match number_or_zero(&command["kind"]) as u32 {
                    1 => TimingSignal::Start,
                    3 => TimingSignal::Finish,
                    _ => TimingSignal::RaceOver,
                },
                finish_window_active: boolean_or_nonzero(&command["finishWindowActive"]),
            }),
            "authoritative" => Ok(Self::Authoritative {
                elapsed_ms: number_or_zero(&command["elapsedMs"]),
            }),
            "update" => Ok(Self::Update {
                time: tick(number_or_zero(&command["nowMs"])),
                progress: number_or_zero(&command["routeProgress"]),
                total: number_or_zero(&command["routeTotal"]),
                result_roster_ready: boolean_or_nonzero(&command["resultRosterReady"]),
            }),
            _ => Err(err("Unknown multiplayer lifecycle command")),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinishOutcome {
    Finish,
    Winner,
}

#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
pub enum LifecycleTimestamp {
    Relative(u32),
    Host(f64),
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum LifecycleAction {
    FinishEffect {
        at_ms: LifecycleTimestamp,
    },
    ForcedFinish,
    AuthoritativeFinish {
        elapsed_ms: f64,
        outcome: FinishOutcome,
    },
    SwitchSurroundCamera,
    FinalLap,
    Lap {
        value: f64,
    },
    NaturalFinish {
        elapsed_ms: u32,
        outcome: FinishOutcome,
    },
    Raceover {
        at_ms: LifecycleTimestamp,
    },
    PublishResult,
    PrepareCountdown,
    StartEffect {
        at_ms: LifecycleTimestamp,
    },
    SwitchDriveCamera,
    Countdown {
        step: u32,
    },
    ReleaseRace {
        start_at_ms: LifecycleTimestamp,
    },
    CountGo,
}

impl LifecycleAction {
    pub fn use_host_clock(&mut self, origin: f64) {
        let timestamp = match self {
            Self::FinishEffect { at_ms }
            | Self::Raceover { at_ms }
            | Self::StartEffect { at_ms } => at_ms,
            Self::ReleaseRace { start_at_ms } => start_at_ms,
            _ => return,
        };
        if let LifecycleTimestamp::Relative(time) = *timestamp {
            *timestamp = LifecycleTimestamp::Host(f64::from(time) + origin);
        }
    }
}

impl Lifecycle {
    pub fn apply(
        &mut self,
        command: LifecycleCommand,
    ) -> Result<Vec<LifecycleAction>, &'static str> {
        let mut out = vec![];
        match command {
            LifecycleCommand::Reset => {
                *self = Self {
                    last_announced_lap: 1,
                    ..Default::default()
                };
            }
            LifecycleCommand::Timing {
                time,
                signal,
                finish_window_active,
            } => match signal {
                TimingSignal::Start => {
                    self.start_at_ms = time;
                    if self.state == 0 {
                        self.state = 1;
                    }
                }
                TimingSignal::Finish => {
                    self.finish_signal_at_ms = time;
                    self.pending_finish_effect = finish_window_active && self.state == 1;
                    if finish_window_active && self.state == 2 {
                        out.push(LifecycleAction::FinishEffect {
                            at_ms: LifecycleTimestamp::Relative(time),
                        });
                    }
                }
                TimingSignal::RaceOver => {
                    self.race_over_at_ms = time;
                    self.pending_finish_effect = false;
                    if self.state == 2 || self.state == 1 {
                        self.state = 3;
                        out.push(LifecycleAction::ForcedFinish);
                    }
                }
            },
            LifecycleCommand::Authoritative {
                elapsed_ms: elapsed,
            } => {
                if elapsed < 0. || elapsed > u32::MAX as f64 || elapsed.fract() != 0. {
                    return Err("Invalid authoritative finish time.");
                }
                if self.state != 5 {
                    self.finished_elapsed_ms = elapsed as u32;
                    if self.state != 3 {
                        self.state = 3;
                        out.push(LifecycleAction::AuthoritativeFinish {
                            elapsed_ms: elapsed,
                            outcome: FinishOutcome::Finish,
                        });
                        out.push(LifecycleAction::SwitchSurroundCamera);
                    }
                }
            }
            LifecycleCommand::Update {
                time,
                progress,
                total,
                result_roster_ready,
            } => match self.state {
                1 => {
                    out = self.countdown(time);
                }
                2 => {
                    if progress > self.last_announced_lap as f64 && progress <= total {
                        self.last_announced_lap = progress as u32;
                        out.push(if progress == total {
                            LifecycleAction::FinalLap
                        } else {
                            LifecycleAction::Lap { value: progress }
                        });
                    } else if self.countdown_step == 4
                        && time >= self.start_at_ms
                        && progress > total
                    {
                        self.finished_elapsed_ms = time.wrapping_sub(self.start_at_ms);
                        self.state = 3;
                        out.push(LifecycleAction::NaturalFinish {
                            elapsed_ms: self.finished_elapsed_ms,
                            outcome: if self.finish_signal_at_ms != 0 {
                                FinishOutcome::Finish
                            } else {
                                FinishOutcome::Winner
                            },
                        });
                        out.push(LifecycleAction::SwitchSurroundCamera);
                    }
                }
                3 => {
                    if self.race_over_at_ms != 0 && time >= self.race_over_at_ms {
                        if !self.raceover_shown {
                            out.push(LifecycleAction::Raceover {
                                at_ms: LifecycleTimestamp::Relative(self.race_over_at_ms),
                            });
                            self.race_over_at_ms = self.race_over_at_ms.wrapping_add(3000);
                            self.raceover_shown = true;
                        } else if result_roster_ready {
                            self.state = 5;
                            out.push(LifecycleAction::PublishResult);
                        }
                    }
                }
                5 => out.push(LifecycleAction::PublishResult),
                _ => {}
            },
        }
        Ok(out)
    }
    fn countdown(&mut self, time: u32) -> Vec<LifecycleAction> {
        let offset = match self.countdown_step {
            0 => 6000,
            1 => 3000,
            2 => 2000,
            3 => 1000,
            4 => 0,
            _ => return vec![],
        };
        if time < self.start_at_ms.wrapping_sub(offset) {
            return vec![];
        }
        let step = self.countdown_step;
        self.countdown_step = (step + 1).min(4);
        match step {
            0 => vec![LifecycleAction::PrepareCountdown],
            1 => vec![
                LifecycleAction::StartEffect {
                    at_ms: LifecycleTimestamp::Relative(self.start_at_ms.wrapping_sub(3000)),
                },
                LifecycleAction::SwitchDriveCamera,
                LifecycleAction::Countdown { step: 1 },
            ],
            2 => vec![LifecycleAction::Countdown { step: 2 }],
            3 => vec![LifecycleAction::Countdown { step: 3 }],
            _ => {
                self.state = 2;
                let mut out = vec![
                    LifecycleAction::ReleaseRace {
                        start_at_ms: LifecycleTimestamp::Relative(self.start_at_ms),
                    },
                    LifecycleAction::CountGo,
                ];
                if self.pending_finish_effect {
                    out.push(LifecycleAction::FinishEffect {
                        at_ms: LifecycleTimestamp::Relative(self.finish_signal_at_ms),
                    });
                }
                self.pending_finish_effect = false;
                out
            }
        }
    }
}

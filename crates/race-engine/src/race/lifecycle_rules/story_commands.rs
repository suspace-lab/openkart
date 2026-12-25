use super::story_types::Bindings;
use super::{
    boolean_or_false, number_or_zero, text_or_empty, tick, KnockoutUpdate, LessonObservation,
    StoryAction, StoryConfig, StoryFlags, StoryFrame,
};
use serde::Serialize;
use serde_json::Value;

struct PreviousBestPatch {
    time_ms: f64,
    present: bool,
}

pub(super) struct StoryStatePatch {
    phase: Option<f64>,
    countdown_substate: Option<f64>,
    start: Option<f64>,
    finish: Option<f64>,
    finish_elapsed: Option<f64>,
    best_lap: Option<f64>,
    timed_lap: Option<f64>,
    lap_started: Option<f64>,
    paused_total: Option<f64>,
    pause_anchor_raw: Option<f64>,
    final_lap_shown: Option<bool>,
    returned_to_ready: Option<bool>,
    skip_intro: Option<bool>,
    previous_best: Option<PreviousBestPatch>,
    passed: Option<Option<bool>>,
}

impl StoryStatePatch {
    pub(super) fn read(wire: &Value) -> Self {
        let clock = |key| wire.get(key).map(|_| number_or_zero(&wire[key]));
        let flag = |key| wire.get(key).map(|_| boolean_or_false(&wire[key]));
        Self {
            phase: clock("phase"),
            countdown_substate: clock("countdownSubstate"),
            start: clock("startAtMs"),
            finish: clock("finishAtMs"),
            finish_elapsed: clock("finishElapsedMs"),
            best_lap: clock("bestLapMs"),
            timed_lap: clock("timedLap"),
            lap_started: clock("lapStartedAtMs"),
            paused_total: clock("pausedTotalMs"),
            pause_anchor_raw: clock("pauseAnchorRawMs"),
            final_lap_shown: flag("finalLapShown"),
            returned_to_ready: flag("returnedToReady"),
            skip_intro: flag("skipIntro"),
            previous_best: wire.get("previousBestMs").map(|value| PreviousBestPatch {
                time_ms: value.as_f64().unwrap_or(0.),
                present: !value.is_null(),
            }),
            passed: wire.get("passed").map(Value::as_bool),
        }
    }

    pub(super) fn apply(self, clock: &mut [f64; 15], passed: &mut Option<bool>) {
        for (index, value) in [
            self.phase,
            self.countdown_substate,
            self.start,
            self.finish,
            self.finish_elapsed,
            self.best_lap,
            self.timed_lap,
            self.lap_started,
            self.paused_total,
            self.pause_anchor_raw,
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = value {
                clock[index] = value;
            }
        }
        for (index, flag) in [
            (10, self.final_lap_shown),
            (11, self.returned_to_ready),
            (14, self.skip_intro),
        ] {
            if let Some(flag) = flag {
                clock[index] = flag as u8 as f64;
            }
        }
        if let Some(best) = self.previous_best {
            clock[13] = best.present as u8 as f64;
            clock[12] = best.time_ms;
        }
        if let Some(value) = self.passed {
            *passed = value;
        }
    }
}

pub(super) enum StoryCommand<'a> {
    LapReset,
    LapCapture,
    LapRestore(Option<[Option<f64>; 3]>),
    Countdown {
        step: f64,
        start: f64,
        time: f64,
    },
    Beat,
    Reset,
    Info,
    Bindings,
    Plan {
        raw_now: f64,
    },
    Pause {
        time: f64,
        allow_countdown: bool,
    },
    Effective(f64),
    Booster(f64),
    Accept,
    Lap {
        time: f64,
        lap: f64,
    },
    Capture {
        allow_paused: bool,
    },
    Restore(Result<Vec<f64>, &'static str>),
    Racing {
        time: u32,
        frame: StoryFrame,
        observation: LessonObservation,
    },
    Accepted(u32),
    AcceptsSurface(&'a str),
    Surface(&'a str),
    Step {
        frame: StoryFrame,
        observation: LessonObservation,
        prelude: bool,
    },
    Unknown,
}

pub(super) struct StoryRequest<'a> {
    pub knockout: Option<KnockoutUpdate>,
    pub flags: StoryFlags,
    pub command: StoryCommand<'a>,
}

impl<'a> StoryRequest<'a> {
    pub(super) fn read(wire: &'a Value, config: &StoryConfig) -> Self {
        let op = text_or_empty(&wire["op"]);
        let time = number_or_zero(&wire["time"]);
        let frame = &wire["frame"];
        let knockout = (matches!(op, "tick" | "racing")
            && config.knockout != 0
            && !frame["knockoutRows"].is_null())
        .then(|| {
            KnockoutUpdate::read(
                number_or_zero(&frame["routeProgress"]),
                &frame["knockoutRows"],
            )
        });
        let command = match op {
            "lap-reset" => StoryCommand::LapReset,
            "lap-capture" => StoryCommand::LapCapture,
            "lap-restore" => StoryCommand::LapRestore(
                wire["state"]
                    .as_array()
                    .filter(|rows| rows.len() == 3)
                    .map(|rows| {
                        std::array::from_fn(|index| {
                            rows[index].as_f64().filter(|value| value.is_finite())
                        })
                    }),
            ),
            "countdown-step" => StoryCommand::Countdown {
                step: number_or_zero(&wire["step"]),
                start: number_or_zero(&wire["startMs"]),
                time,
            },
            "beat" => StoryCommand::Beat,
            "reset" => StoryCommand::Reset,
            "info" => StoryCommand::Info,
            "bindings" => StoryCommand::Bindings,
            "plan" => StoryCommand::Plan {
                raw_now: number_or_zero(&frame["rawNowMs"]),
            },
            "pause" => StoryCommand::Pause {
                time,
                allow_countdown: boolean_or_false(&wire["allowCountdown"]),
            },
            "effective" => StoryCommand::Effective(time),
            "booster" => StoryCommand::Booster(time),
            "accept" => StoryCommand::Accept,
            "lap" => StoryCommand::Lap {
                time,
                lap: number_or_zero(&wire["lap"]),
            },
            "capture" => StoryCommand::Capture {
                allow_paused: boolean_or_false(&wire["allowPaused"]),
            },
            "restore" => StoryCommand::Restore(restore_values(wire)),
            "racing" => StoryCommand::Racing {
                time: tick(time),
                frame: StoryFrame::from_wire(frame),
                observation: LessonObservation::from_wire(&frame["observation"]),
            },
            "accepted" => StoryCommand::Accepted(tick(time)),
            "accepts-surface" => StoryCommand::AcceptsSurface(text_or_empty(&wire["surface"])),
            "surface" => StoryCommand::Surface(text_or_empty(&wire["tag"])),
            "tick" | "prelude" => StoryCommand::Step {
                frame: StoryFrame::from_wire(frame),
                observation: LessonObservation::from_wire(&frame["observation"]),
                prelude: op == "prelude",
            },
            _ => StoryCommand::Unknown,
        };
        Self {
            knockout,
            flags: StoryFlags::from_wire(&wire["flags"]),
            command,
        }
    }
}

fn restore_values(wire: &Value) -> Result<Vec<f64>, &'static str> {
    let mut values: Vec<f64> = wire["state"]
        .as_array()
        .ok_or("Missing lifecycle snapshot")?
        .iter()
        .map(|value| value.as_f64().ok_or("Invalid lifecycle snapshot"))
        .collect::<Result<_, _>>()?;
    values.extend([
        number_or_zero(&wire["effectiveTime"]),
        number_or_zero(&wire["rawTime"]),
    ]);
    Ok(values)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoryInfo {
    pub offset: f64,
    pub replay_at_ms: Option<u32>,
    pub elapsed_at_ms: Option<u32>,
    pub current_time_limit: f64,
}

#[derive(Serialize)]
pub(super) struct CountdownStep {
    pub step: f64,
}

#[derive(Serialize)]
pub(super) struct StoryPlan {
    pub racing: bool,
    pub now: f64,
    pub start: f64,
    pub replay: Option<u32>,
    pub phase: f64,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum StoryReply<'a> {
    Empty,
    Boolean(bool),
    Time(f64),
    Lap([f64; 3]),
    Capture([f64; 15]),
    Countdown {
        next: CountdownStep,
        fired: Vec<&'static str>,
    },
    Info(StoryInfo),
    Plan(StoryPlan),
    Bindings(&'a Bindings),
    Actions(Vec<StoryAction>),
}

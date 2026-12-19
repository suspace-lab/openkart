use crate::wire::{err, number_or_zero, text_or_empty, tick};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
struct WarpVector {
    x: f64,
    y: f64,
    z: f64,
}

impl From<[f64; 3]> for WarpVector {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Self { x, y, z }
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
pub struct WarpFrame {
    position: WarpVector,
    forward: WarpVector,
    up: WarpVector,
}

impl WarpFrame {
    pub fn from_words([x, y, z, fx, fy, fz, ux, uy, uz]: [f64; 9]) -> Self {
        Self {
            position: [x, y, z].into(),
            forward: [fx, fy, fz].into(),
            up: [ux, uy, uz].into(),
        }
    }

    pub fn words(self) -> [f64; 9] {
        let Self {
            position,
            forward,
            up,
        } = self;
        [
            position.x, position.y, position.z, forward.x, forward.y, forward.z, up.x, up.y, up.z,
        ]
        .map(|value| if value.is_finite() { value } else { 0. })
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
enum WarpAdjustment {
    Enabled(bool),
    Number(f64),
}

impl WarpAdjustment {
    fn enabled(&self) -> bool {
        match *self {
            Self::Enabled(value) => value,
            Self::Number(value) => value != 0.,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    in_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_time: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_fov_adjust: Option<WarpAdjustment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_fov_base: Option<f64>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum WarpAction {
    Teleport {
        frame: Option<WarpFrame>,
        #[serde(rename = "clearMotion")]
        clear_motion: bool,
    },
    StartWarpPresentation,
    FreezeCamera,
    ResetDriveCamera,
    FinishWarpPresentation,
    FinishWarpLetterbox,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Warp {
    pub phase: u32,
    pub start_ms: u32,
    // A null frame on the legacy command still starts the timeline.
    pub destination: Option<Option<WarpFrame>>,
    pub config: Option<WarpSettings>,
    pub fairy_fov_factor_value: f32,
    pub fairy_camera_reset_pending: bool,
    pub warp_finish_notified: bool,
    #[serde(skip)]
    pub follow_reset_pending: bool,
}
pub enum WarpCommand {
    Reset,
    Enter {
        frame: Option<WarpFrame>,
        now: u32,
        config: Option<WarpSettings>,
    },
    IgnoreEnter,
    Tick(u32),
    View(u32),
}

impl WarpCommand {
    pub fn from_wire(command: &Value, idle: bool) -> Result<Self, String> {
        let now = tick(number_or_zero(&command["time"]));
        match text_or_empty(&command["op"]) {
            "reset" => Ok(Self::Reset),
            "enter" if text_or_empty(&command["tag"]) == "warpnext:in:next" && idle => {
                Ok(Self::Enter {
                    frame: serde::Deserialize::deserialize(&command["frame"]).map_err(err)?,
                    now,
                    config: serde::Deserialize::deserialize(&command["config"]).map_err(err)?,
                })
            }
            "enter" => Ok(Self::IgnoreEnter),
            "tick" => Ok(Self::Tick(now)),
            "view" => Ok(Self::View(now)),
            _ => Err(err("Unknown warp command")),
        }
    }
}

#[derive(Serialize)]
pub struct WarpView {
    pub ratio: f64,
    visible: bool,
    pub blocks: bool,
    fov: Option<f32>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum WarpReply {
    Actions(Vec<WarpAction>),
    View(WarpView),
}

impl Warp {
    pub fn reset(&mut self) {
        *self = Self {
            fairy_fov_factor_value: 1.,
            ..Default::default()
        };
    }

    pub fn enter(
        &mut self,
        frame: Option<WarpFrame>,
        now: u32,
        config: Option<WarpSettings>,
    ) -> Vec<WarpAction> {
        if self.phase != 0 {
            return Vec::new();
        }
        self.start_ms = now;
        self.destination = Some(frame);
        let fairy = config
            .as_ref()
            .is_some_and(|value| value.in_type.as_deref() == Some("fairy"));
        self.config = config;
        if fairy {
            self.phase = 6;
            self.fairy_camera_reset_pending = true;
            vec![WarpAction::Teleport {
                frame,
                clear_motion: false,
            }]
        } else {
            self.phase = 1;
            vec![WarpAction::StartWarpPresentation]
        }
    }

    pub fn tick(&mut self, now: u32) -> Vec<WarpAction> {
        let Some(frame) = self.destination else {
            return Vec::new();
        };
        let elapsed = now.wrapping_sub(self.start_ms);
        let mut out = Vec::new();
        if self.phase == 6 {
            if let Some(config) = &self.config {
                if config.out_type.as_deref() == Some("fairy") {
                    if elapsed as f64 > config.out_time.unwrap_or(0.) {
                        self.reset();
                    } else {
                        if config
                            .out_fov_adjust
                            .as_ref()
                            .is_some_and(WarpAdjustment::enabled)
                        {
                            self.fairy_fov_factor_value =
                                (elapsed as f32 as f64 / config.out_fov_base.unwrap_or(0.)) as f32;
                        }
                        if self.fairy_camera_reset_pending {
                            self.fairy_camera_reset_pending = false;
                            self.follow_reset_pending = true;
                            out.push(WarpAction::ResetDriveCamera);
                        }
                    }
                }
            }
        } else if self.phase == 1 && elapsed >= 500 {
            self.phase = 2;
            out.push(WarpAction::FreezeCamera);
        } else if self.phase == 2 && elapsed >= 2500 {
            self.phase = 3;
        } else if self.phase == 3 && elapsed >= 3000 {
            self.phase = 4;
            out.push(WarpAction::Teleport {
                frame,
                clear_motion: true,
            });
        } else if self.phase == 4 {
            if elapsed >= 4000 && !self.warp_finish_notified {
                self.warp_finish_notified = true;
                out.push(WarpAction::FinishWarpPresentation);
            }
            if elapsed >= 4375 {
                self.reset();
                out.push(WarpAction::FinishWarpLetterbox);
            }
        }
        out
    }

    pub fn apply(&mut self, command: WarpCommand) -> WarpReply {
        match command {
            WarpCommand::Reset => {
                self.reset();
                WarpReply::Actions(Vec::new())
            }
            WarpCommand::Enter { frame, now, config } => {
                WarpReply::Actions(self.enter(frame, now, config))
            }
            WarpCommand::IgnoreEnter => WarpReply::Actions(Vec::new()),
            WarpCommand::Tick(now) => WarpReply::Actions(self.tick(now)),
            WarpCommand::View(now) => WarpReply::View(self.view(now)),
        }
    }

    pub fn view(&self, now: u32) -> WarpView {
        let elapsed = now.wrapping_sub(self.start_ms);
        let ratio = if self.phase < 1 || self.phase > 4 {
            0.
        } else if elapsed < 375 {
            elapsed as f64 / 375.
        } else if elapsed < 4000 {
            1.
        } else if elapsed < 4375 {
            1. - (elapsed - 4000) as f64 / 375.
        } else {
            0.
        };
        WarpView {
            ratio,
            visible: self.phase != 1 || elapsed >= 500 || elapsed % 200 < 100,
            blocks: (1..=4).contains(&self.phase),
            fov: (self.phase == 6).then_some(self.fairy_fov_factor_value),
        }
    }
}

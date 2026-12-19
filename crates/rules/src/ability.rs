use crate::wire::{boolean_or_nonzero, err, number_or_zero, text_or_empty};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ability {
    pub id: String,
    pub held: bool,
    pub pending: bool,
    pub ready_at: f64,
    pub disposed: bool,
    pub notice: Option<AbilityNotice>,
}

#[derive(Serialize)]
pub struct AbilityNotice {
    text: &'static str,
    until: f64,
}

pub enum AbilityCommand {
    Press {
        time: f64,
        pressed: bool,
        allowed: bool,
    },
    Result {
        time: f64,
        success: bool,
    },
    Settle {
        time: f64,
        result: Option<bool>,
    },
    Cancel {
        dispose: bool,
    },
    Ready(f64),
    Label(f64),
}

impl AbilityCommand {
    pub fn from_wire(command: &Value) -> Result<Self, String> {
        let time = number_or_zero(&command["time"]);
        match text_or_empty(&command["op"]) {
            "press" => Ok(Self::Press {
                time,
                pressed: boolean_or_nonzero(&command["pressed"]),
                allowed: boolean_or_nonzero(&command["allowed"]),
            }),
            "result" => Ok(Self::Result {
                time,
                success: boolean_or_nonzero(&command["success"]),
            }),
            "settle" => Ok(Self::Settle {
                time,
                result: (!command["result"].is_null())
                    .then(|| boolean_or_nonzero(&command["result"])),
            }),
            "cancel" => Ok(Self::Cancel { dispose: false }),
            "dispose" => Ok(Self::Cancel { dispose: true }),
            "ready" => Ok(Self::Ready(time)),
            "label" => Ok(Self::Label(time)),
            _ => Err(err("Unknown ability command")),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AbilityActivation {
    BoostPad,
    Teleport,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum AbilityReply {
    Empty,
    Activate(AbilityActivation),
    Ready(bool),
    Label(String),
}

impl Ability {
    pub fn apply(&mut self, command: AbilityCommand) -> Result<AbilityReply, String> {
        match command {
            AbilityCommand::Press {
                time,
                pressed,
                allowed,
            } => {
                if self.disposed {
                    return Ok(AbilityReply::Empty);
                }
                if !time.is_finite() || time < 0. {
                    return Err(err("Invalid ability action time."));
                }
                if !pressed {
                    self.held = false;
                    return Ok(AbilityReply::Empty);
                }
                if !self.held {
                    self.held = true;
                    if allowed && !self.pending && time >= self.ready_at {
                        return Ok(AbilityReply::Activate(if self.id == "boost-pad" {
                            AbilityActivation::BoostPad
                        } else {
                            AbilityActivation::Teleport
                        }));
                    }
                }
            }
            AbilityCommand::Result { time, success } => {
                if self.id == "boost-pad" {
                    self.pending = success;
                } else if success {
                    self.ready_at = time + 20000.;
                    self.notice = None;
                } else {
                    self.notice = Some(AbilityNotice {
                        text: "Checkpoint unavailable",
                        until: time + 1500.,
                    });
                }
            }
            AbilityCommand::Settle { time, result } => {
                if let Some(success) = result.filter(|_| !self.disposed && self.pending) {
                    self.pending = false;
                    if success {
                        self.ready_at = time + 8000.;
                    }
                }
            }
            AbilityCommand::Cancel { dispose } => {
                self.held = false;
                self.pending = false;
                self.notice = None;
                if dispose {
                    self.disposed = true;
                }
            }
            AbilityCommand::Ready(time) => {
                return Ok(AbilityReply::Ready(
                    !self.disposed && !self.pending && time.is_finite() && time >= self.ready_at,
                ));
            }
            AbilityCommand::Label(time) => {
                let text = if self.id == "boost-pad" {
                    "Boost Pad"
                } else {
                    "Teleport"
                };
                let seconds = ((self.ready_at - time).max(0.) / 1000.).ceil();
                return Ok(AbilityReply::Label(if seconds > 0. {
                    format!("{text} · {seconds}s")
                } else if self
                    .notice
                    .as_ref()
                    .is_some_and(|notice| time < notice.until)
                {
                    format!("{text} · Checkpoint unavailable")
                } else {
                    text.into()
                }));
            }
        }
        Ok(AbilityReply::Empty)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RandomAbilityIdentity {
    #[serde(skip_serializing_if = "Option::is_none")]
    ruleset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spatial_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draws: Option<BTreeMap<String, String>>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RandomAbility {
    pub local_ability: String,
    pub local_id: String,
    pub identity: Option<RandomAbilityIdentity>,
    pub last_elapsed_ms: f64,
    pub interval_index: f64,
    pub disposed: bool,
    pub gauge_elapsed_ms: Option<f64>,
    pub gauge_active: bool,
}
impl RandomAbility {
    pub fn draws(&self) -> Option<&BTreeMap<String, String>> {
        self.identity.as_ref()?.draws.as_ref()
    }

    pub fn ability_for(&self, id: &str) -> Option<&str> {
        self.draws()?.get(id).map(String::as_str)
    }

    pub fn contact(&self, id: &str) -> Result<bool, &'static str> {
        let other = self
            .ability_for(id)
            .filter(|_| id != self.local_id)
            .ok_or("Collision target is not in this race's ability roster.")?;
        Ok(!self.disposed
            && self.local_ability != "ghost"
            && other != "ghost"
            && self.local_ability != "collision-immunity")
    }

    pub fn update(&mut self, elapsed: f64, allowed: bool) -> Result<bool, &'static str> {
        if self.disposed {
            return Ok(false);
        }
        if !elapsed.is_finite() || elapsed < self.last_elapsed_ms {
            return Err("Invalid or regressing race ability clock.");
        }
        self.last_elapsed_ms = elapsed;
        let interval = (elapsed / 8000.).floor();
        let grant =
            interval > self.interval_index && allowed && self.local_ability == "nitro-station";
        if interval > self.interval_index {
            self.interval_index = interval;
        }
        Ok(grant)
    }

    pub fn gauge(&mut self, elapsed: f64, allowed: bool) -> Result<f64, &'static str> {
        if self.disposed {
            return Ok(0.);
        }
        if !elapsed.is_finite()
            || elapsed < 0.
            || self.gauge_elapsed_ms.is_some_and(|value| elapsed < value)
        {
            return Err("Invalid or regressing race gauge clock.");
        }
        let delta = self.gauge_elapsed_ms.map_or(0., |value| elapsed - value);
        let active = allowed && self.gauge_active;
        self.gauge_elapsed_ms = Some(elapsed);
        self.gauge_active = allowed;
        Ok(
            if self.local_ability == "auto-gauge" && active && delta > 0. {
                (delta / 1000. * 0.14).min(1.)
            } else {
                0.
            },
        )
    }

    pub fn apply(
        &mut self,
        command: RandomAbilityCommand<'_>,
    ) -> Result<RandomAbilityReply, &'static str> {
        match command {
            RandomAbilityCommand::Dispose => {
                self.disposed = true;
                Ok(RandomAbilityReply::Empty)
            }
            RandomAbilityCommand::Contact(id) => {
                Ok(RandomAbilityReply::Accepted(self.contact(id)?))
            }
            RandomAbilityCommand::Update { elapsed, allowed } => {
                Ok(RandomAbilityReply::Accepted(self.update(elapsed, allowed)?))
            }
            RandomAbilityCommand::Gauge { .. } if self.disposed => {
                Ok(RandomAbilityReply::NoGauge(0))
            }
            RandomAbilityCommand::Gauge { elapsed, allowed } => {
                Ok(RandomAbilityReply::Gauge(self.gauge(elapsed, allowed)?))
            }
        }
    }
}

pub enum RandomAbilityCommand<'a> {
    Dispose,
    Contact(&'a str),
    Update { elapsed: f64, allowed: bool },
    Gauge { elapsed: f64, allowed: bool },
}

impl<'a> RandomAbilityCommand<'a> {
    pub fn from_wire(value: &'a Value) -> Result<Self, &'static str> {
        match text_or_empty(&value["op"]) {
            "dispose" => Ok(Self::Dispose),
            "contact" => Ok(Self::Contact(text_or_empty(&value["id"]))),
            "update" => Ok(Self::Update {
                elapsed: number_or_zero(&value["elapsedMs"]),
                allowed: boolean_or_nonzero(&value["allowed"]),
            }),
            "gauge" => Ok(Self::Gauge {
                elapsed: number_or_zero(&value["elapsedMs"]),
                allowed: boolean_or_nonzero(&value["allowed"]),
            }),
            _ => Err("Unknown random ability command"),
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum RandomAbilityReply {
    Empty,
    Accepted(bool),
    NoGauge(u32),
    Gauge(f64),
}

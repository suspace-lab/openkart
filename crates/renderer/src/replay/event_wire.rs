//! Typed reliable effect and progress snapshots. Unknown wire fields remain
//! opaque for diagnostic/notification round trips and never enter simulation.
use super::rank::{RankCapture, RankProgress};
use serde::ser::{Error, SerializeMap};
use serde::{Serialize, Serializer};
use serde_json::{value::RawValue, Number, Value};
use std::collections::BTreeMap;

#[derive(PartialEq)]
pub(super) enum WireIdentity {
    Absent,
    Identifier(String),
    Revision(Number),
    Flag(bool),
    Extension(Box<str>),
}

impl WireIdentity {
    pub(super) fn read(value: &Value) -> Self {
        match value {
            Value::Null => Self::Absent,
            Value::String(id) => Self::Identifier(id.clone()),
            Value::Number(number) => Self::Revision(number.clone()),
            Value::Bool(flag) => Self::Flag(*flag),
            Value::Array(_) | Value::Object(_) => {
                let mut extension = value.clone();
                normalize_extension(&mut extension);
                Self::Extension(extension.to_string().into_boxed_str())
            }
        }
    }
}

fn normalize_extension(value: &mut Value) {
    match value {
        // Legacy comparisons equate both floating zero signs and distinguish
        // floating zero from integer zero.
        Value::Number(number) if number.is_f64() && number.as_f64() == Some(0.) => {
            *number = Number::from_f64(0.).expect("finite zero");
        }
        Value::Array(values) => values.iter_mut().for_each(normalize_extension),
        Value::Object(fields) => {
            fields.sort_keys();
            fields.values_mut().for_each(normalize_extension);
        }
        _ => {}
    }
}

fn number(value: &Value, key: &str) -> Option<Number> {
    value.get(key)?.as_number().cloned()
}

fn vector<const N: usize>(value: &Value, key: &str) -> Option<[Number; N]> {
    value
        .get(key)?
        .as_array()?
        .iter()
        .map(|component| component.as_number().cloned())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

fn extension(value: &Value) -> Box<RawValue> {
    RawValue::from_string(value.to_string()).expect("serialized wire value")
}

#[derive(Serialize)]
#[serde(
    tag = "action",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum MagnetAction {
    Begin { target_id: String },
    End,
}

#[derive(Serialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum MapAction {
    Begin { anchor: Box<[Number; 16]> },
    End,
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
enum Effect {
    Magnet {
        at_ms: Number,
        instance: Number,
        #[serde(flatten)]
        action: MagnetAction,
    },
    MapItem {
        at_ms: Number,
        item: Number,
        #[serde(flatten)]
        action: MapAction,
    },
    Scale {
        at_ms: Number,
        start: [Number; 3],
        target: Number,
    },
    Flatten {
        at_ms: Number,
        mode: Number,
    },
    ScaleReset {
        at_ms: Number,
    },
    DeadRacingCrash {
        at_ms: Number,
    },
}

impl Effect {
    fn from_wire(value: &Value) -> Option<Self> {
        let fields = value.as_object()?.len();
        let at_ms = number(value, "atMs")?;
        let action = value["action"].as_str();
        let effect = match (value["kind"].as_str()?, fields) {
            ("magnet", 4 | 5) => {
                let action = match (action, fields) {
                    (Some("begin"), 5) => MagnetAction::Begin {
                        target_id: value["targetId"].as_str()?.to_owned(),
                    },
                    (Some("end"), 4) => MagnetAction::End,
                    _ => return None,
                };
                Self::Magnet {
                    at_ms,
                    instance: number(value, "instance")?,
                    action,
                }
            }
            ("map-item", 4 | 5) => {
                let action = match (action, fields) {
                    (Some("begin"), 5) => MapAction::Begin {
                        anchor: Box::new(vector(value, "anchor")?),
                    },
                    (Some("end"), 4) => MapAction::End,
                    _ => return None,
                };
                Self::MapItem {
                    at_ms,
                    item: number(value, "item")?,
                    action,
                }
            }
            ("scale", 4) => Self::Scale {
                at_ms,
                start: vector(value, "start")?,
                target: number(value, "target")?,
            },
            ("flatten", 3) => Self::Flatten {
                at_ms,
                mode: number(value, "mode")?,
            },
            ("scale-reset", 2) => Self::ScaleReset { at_ms },
            ("dead-racing-crash", 2) => Self::DeadRacingCrash { at_ms },
            _ => return None,
        };
        Some(effect)
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum EffectWire {
    Known(Effect),
    Extension(Box<RawValue>),
}

#[derive(Serialize)]
#[serde(transparent)]
pub(super) struct EffectPayload(EffectWire);

impl EffectPayload {
    pub(super) fn from_wire(value: &Value) -> Self {
        Self(Effect::from_wire(value).map_or_else(
            || EffectWire::Extension(extension(value)),
            EffectWire::Known,
        ))
    }

    pub(super) fn stamped(mut self, tick: u32) -> StampedEffect {
        if let EffectWire::Known(effect) = &mut self.0 {
            let at_ms = match effect {
                Effect::Magnet { at_ms, .. }
                | Effect::MapItem { at_ms, .. }
                | Effect::Scale { at_ms, .. }
                | Effect::Flatten { at_ms, .. }
                | Effect::ScaleReset { at_ms }
                | Effect::DeadRacingCrash { at_ms } => at_ms,
            };
            *at_ms = tick.into();
        }
        StampedEffect {
            payload: self,
            tick,
        }
    }
}

pub(super) struct StampedEffect {
    payload: EffectPayload,
    tick: u32,
}

impl Serialize for StampedEffect {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.payload.0 {
            EffectWire::Known(effect) => effect.serialize(serializer),
            EffectWire::Extension(wire) => {
                // The queue accepted a numeric timestamp on this object. Keep
                // unknown fields in their original form when publishing it.
                let fields: BTreeMap<String, &RawValue> =
                    serde_json::from_str(wire.get()).map_err(S::Error::custom)?;
                let mut output = serializer.serialize_map(Some(fields.len()))?;
                for (key, value) in fields {
                    if key == "atMs" {
                        output.serialize_entry(&key, &self.tick)?;
                    } else {
                        output.serialize_entry(&key, value)?;
                    }
                }
                output.end()
            }
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RaceProgress {
    distance: Number,
    lap: Number,
    #[serde(skip_serializing_if = "Option::is_none")]
    finish_elapsed_ms: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_sequence: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_distance: Option<Option<Number>>,
}

impl RaceProgress {
    fn from_wire(value: &Value) -> Option<Self> {
        let progress = Self {
            distance: number(value, "distance")?,
            lap: number(value, "lap")?,
            finish_elapsed_ms: number(value, "finishElapsedMs"),
            section_sequence: number(value, "sectionSequence"),
            section_distance: value.get("sectionDistance").and_then(|distance| {
                if distance.is_null() {
                    Some(None)
                } else {
                    distance.as_number().cloned().map(Some)
                }
            }),
        };
        let fields = 2
            + usize::from(progress.finish_elapsed_ms.is_some())
            + usize::from(progress.section_sequence.is_some())
            + usize::from(progress.section_distance.is_some());
        (value.as_object()?.len() == fields).then_some(progress)
    }
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum ProgressWire {
    Known(RaceProgress),
    Extension(Box<RawValue>),
}

#[derive(Clone, Serialize)]
#[serde(transparent)]
pub(super) struct Progress {
    wire: ProgressWire,
    #[serde(skip)]
    finished: bool,
    #[serde(skip)]
    pub(super) rank: RankCapture,
}

impl Progress {
    pub(super) fn from_packet(value: &super::codec::MotionProgress) -> Self {
        Self {
            wire: ProgressWire::Known(RaceProgress {
                distance: Number::from_f64(value.distance).expect("finite decoded race distance"),
                lap: value.lap.into(),
                finish_elapsed_ms: value.finish_elapsed_ms.map(Number::from),
                section_sequence: value
                    .section
                    .as_ref()
                    .map(|section| section.section_sequence.into()),
                section_distance: value
                    .section
                    .as_ref()
                    .map(|section| Number::from_f64(section.section_distance)),
            }),
            finished: value.finish_elapsed_ms.is_some(),
            rank: RankCapture::Current(RankProgress::from_packet(value)),
        }
    }

    pub(super) fn from_wire(value: &Value) -> Self {
        Self {
            wire: RaceProgress::from_wire(value).map_or_else(
                || ProgressWire::Extension(extension(value)),
                ProgressWire::Known,
            ),
            finished: value.get("finishElapsedMs").is_some(),
            rank: RankCapture::from_wire(value),
        }
    }

    pub(super) fn finished(&self) -> bool {
        self.finished
    }
}

use super::codec::KinematicMotion;
use super::control::IncomingState;
use super::display::ActorDisplay;
use super::{error, ghost, input, newer, number, remote, timeline, Answer};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue, Number, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

fn wire(value: &Value) -> Box<RawValue> {
    RawValue::from_string(value.to_string()).expect("serialized observation value")
}

#[derive(Serialize)]
struct FleetFrameWire<'a, T> {
    sequence: u32,
    time: f64,
    payload: &'a T,
}

fn fleet_frame_wire<T: Serialize>(sequence: u32, time: f64, payload: &T) -> Box<RawValue> {
    serde_json::to_string(&FleetFrameWire {
        sequence,
        time,
        payload,
    })
    .and_then(RawValue::from_string)
    .expect("serializable fleet observation frame")
}

fn finite_coordinates<const N: usize>(values: [f64; N]) -> Option<[f64; N]> {
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

#[derive(PartialEq)]
enum ResetEpoch {
    None,
    Number(Number),
    Text(String),
    Flag(bool),
    Sequence(Vec<Self>),
    Object(BTreeMap<String, Self>),
}
impl ResetEpoch {
    fn from_wire(value: &Value) -> Self {
        match value {
            Value::Null => Self::None,
            Value::Number(value) => Self::Number(value.clone()),
            Value::String(value) => Self::Text(value.clone()),
            Value::Bool(value) => Self::Flag(*value),
            Value::Array(values) => Self::Sequence(values.iter().map(Self::from_wire).collect()),
            Value::Object(values) => Self::Object(
                values
                    .iter()
                    .map(|(key, value)| (key.clone(), Self::from_wire(value)))
                    .collect(),
            ),
        }
    }
}

pub(super) struct Frame {
    sequence: f64,
    display_sequence: u32,
    time: f64,
    time_wire: Number,
    position: Option<[f64; 3]>,
    quaternion: Option<[f64; 4]>,
    velocity: Option<[f64; 3]>,
    reset: ResetEpoch,
    view: [f64; 3],
    physics_state: u32,
    accelerating: bool,
    dual: bool,
    presentation: IncomingState,
    telemetry: Option<ObservedTelemetry>,
    wire: Box<RawValue>,
}

type RawFields<'a> = BTreeMap<String, &'a RawValue>;

fn raw_fields(value: &RawValue) -> RawFields<'_> {
    serde_json::from_str(value.get()).expect("observation record is an object")
}

fn raw_object(value: &RawValue) -> bool {
    value.get().trim_start().starts_with('{')
}

#[derive(Deserialize)]
struct LiveFrameWire<'a> {
    #[serde(borrow)]
    payload: RawFields<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordedScale<'a> {
    #[serde(borrow)]
    visual_scale: Option<&'a RawValue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectedCharger<'a> {
    #[serde(flatten)]
    fields: RawFields<'a>,
    remaining_ms: f64,
    active: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectedTelemetry<'a> {
    #[serde(flatten)]
    fields: RawFields<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charger: Option<ProjectedCharger<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    time_ms: Option<f64>,
    #[serde(skip)]
    stamp: f64,
}

impl<'a> ProjectedTelemetry<'a> {
    fn visual_scale(&self) -> Option<&'a RawValue> {
        let map_state = self
            .fields
            .get("mapState")
            .copied()
            .filter(|value| raw_object(value))?;
        let scale: RecordedScale<'a> = serde_json::from_str(map_state.get()).ok()?;
        scale.visual_scale.filter(|value| raw_object(value))
    }

    fn delay_for_live_frame(&mut self) {
        self.fields.remove("timeMs");
        self.time_ms = Some(self.stamp + 150.);
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum LiveScale<'a> {
    Override(Box<RawValue>),
    Recorded(&'a RawValue),
    Unit { x: u8, y: u8, z: u8 },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LivePayload<'a> {
    #[serde(flatten)]
    fields: RawFields<'a>,
    visual_scale: LiveScale<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveObservation<'a> {
    time_ms: f64,
    x: f64,
    y: f64,
    z: f64,
    quaternion: Quaternion,
    status: u32,
    live: LivePayload<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_mask: Option<&'a RawValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    telemetry: Option<ProjectedTelemetry<'a>>,
}

struct ObservedTelemetry {
    stamp: Option<f64>,
    charge: Option<Option<f64>>,
    object: bool,
    wire: Box<RawValue>,
}

impl ObservedTelemetry {
    fn read(value: &Value) -> Option<Self> {
        (!value.is_null()).then(|| Self {
            stamp: value["timeMs"].as_f64(),
            charge: (value["charger"]["active"] == true)
                .then(|| value["charger"]["remainingMs"].as_f64()),
            object: value.is_object(),
            wire: wire(value),
        })
    }

    fn project(&self, time: f64) -> Option<ProjectedTelemetry<'_>> {
        let stamp = self.stamp.expect("accepted observation telemetry time");
        if stamp.partial_cmp(&time).is_none_or(|order| order.is_gt()) {
            return None;
        }
        let mut fields = raw_fields(&self.wire);
        let charger = self.charge.map(|charge| {
            let remaining = timeline::charger_remaining(
                charge.expect("active observation charger time"),
                stamp,
                time,
            );
            let mut charger = raw_fields(
                fields
                    .remove("charger")
                    .expect("active observation charger"),
            );
            charger.remove("remainingMs");
            charger.remove("active");
            ProjectedCharger {
                fields: charger,
                remaining_ms: remaining,
                active: remaining > 0.,
            }
        });
        Some(ProjectedTelemetry {
            fields,
            charger,
            time_ms: None,
            stamp,
        })
    }
}
impl Frame {
    pub(super) fn from_packet(sequence: u32, time: f64, packet: &KinematicMotion) -> Option<Self> {
        let presentation = packet.presentation.as_ref()?;
        let animation = presentation.animation?;
        let presentation_state = IncomingState::from_packet(presentation);
        let display = presentation_state.display;
        Some(Self {
            sequence: f64::from(sequence),
            display_sequence: sequence,
            time,
            time_wire: Number::from_f64(time).expect("validated observation time"),
            position: finite_coordinates(packet.position),
            quaternion: finite_coordinates(packet.quaternion),
            velocity: finite_coordinates(packet.linear_velocity),
            reset: packet
                .reset_started_at
                .map_or(ResetEpoch::None, |tick| ResetEpoch::Number(tick.into())),
            view: [
                display.motion.forward_speed.unwrap_or(0.),
                display.motion.raw_steer.unwrap_or(0.),
                display.animation.display_speed.unwrap_or(0.),
            ],
            physics_state: animation.physics_state.into(),
            accelerating: presentation.instant_acceleration_active,
            dual: animation.dual_mode != 0,
            presentation: presentation_state,
            telemetry: None,
            wire: fleet_frame_wire(sequence, time, packet),
        })
    }

    pub(super) fn from_fleet_wire(sequence: u32, time: f64, payload: &Value) -> Option<Self> {
        if !payload["presentation"]["animation"].is_object() {
            return None;
        }
        Some(Self::from_wire_payload(
            payload,
            sequence.into(),
            sequence,
            Number::from_f64(time).expect("validated fleet motion clock"),
            None,
            fleet_frame_wire(sequence, time, payload),
        ))
    }

    fn from_wire(mut value: Value, sequence: f64, time: f64) -> Self {
        if value["telemetry"].is_object() {
            value["telemetry"]["timeMs"] = json!(time);
        }
        Self::from_wire_payload(
            &value["payload"],
            sequence,
            value["sequence"].as_u64().unwrap_or(0) as u32,
            value["time"]
                .as_number()
                .expect("validated observation time")
                .clone(),
            ObservedTelemetry::read(&value["telemetry"]),
            wire(&value),
        )
    }

    fn from_wire_payload(
        payload: &Value,
        sequence: f64,
        display_sequence: u32,
        time_wire: Number,
        telemetry: Option<ObservedTelemetry>,
        wire: Box<RawValue>,
    ) -> Self {
        let presentation = &payload["presentation"];
        let animation = &presentation["animation"];
        Self {
            sequence,
            display_sequence,
            time: time_wire.as_f64().expect("validated observation time"),
            time_wire,
            position: remote::array(&payload["position"]).ok(),
            quaternion: remote::array(&payload["quaternion"]).ok(),
            velocity: remote::array(&payload["linearVelocity"]).ok(),
            reset: ResetEpoch::from_wire(&payload["resetStartedAt"]),
            view: [
                presentation["forwardSpeed"].as_f64().unwrap_or(0.),
                presentation["rawSteer"].as_f64().unwrap_or(0.),
                animation["displaySpeedKmh"].as_f64().unwrap_or(0.),
            ],
            physics_state: animation["physicsState"].as_u64().unwrap_or(0) as u32,
            accelerating: presentation["instantAccelerationActive"] == true,
            dual: animation["dualMode"].as_f64().unwrap_or(0.) != 0.,
            presentation: IncomingState::from_wire(presentation),
            telemetry,
            wire,
        }
    }

    fn live_fields(&self) -> RawFields<'_> {
        let LiveFrameWire { payload } =
            serde_json::from_str(self.wire.get()).expect("serializable observation payload");
        payload
    }
}

#[derive(Serialize)]
struct Quaternion {
    w: f64,
    x: f64,
    y: f64,
    z: f64,
}
impl From<[f64; 4]> for Quaternion {
    fn from([w, x, y, z]: [f64; 4]) -> Self {
        Self { w, x, y, z }
    }
}

#[derive(Clone)]
pub(super) struct Sample {
    frame: Arc<Frame>,
    pub(super) time: f64,
    pub(super) position: [f64; 3],
    pub(super) quaternion: [f64; 4],
}
impl Sample {
    pub(super) fn sequence(&self) -> u32 {
        self.frame.display_sequence
    }
    pub(super) fn presentation(&self) -> &IncomingState {
        &self.frame.presentation
    }
    pub(super) fn velocity(&self) -> Option<[f64; 3]> {
        self.frame.velocity
    }

    fn live(
        &self,
        read_scale: impl FnOnce() -> Result<Option<Box<RawValue>>, String>,
    ) -> Result<LiveObservation<'_>, String> {
        let time = self.time;
        if !time.is_finite() {
            return Err(error("Missing replay sample time"));
        }
        let mut status = openkart_simulation::app_runtime::runtime_status(
            self.frame.physics_state,
            false,
            self.frame.accelerating,
            None,
        );
        if self.frame.dual {
            status |= 4096;
        }
        let mut fields = self.frame.live_fields();
        let mut telemetry = self
            .frame
            .telemetry
            .as_ref()
            .filter(|telemetry| telemetry.object)
            .and_then(|telemetry| telemetry.project(time));
        let override_scale = read_scale()?;
        let visual_scale = if let Some(scale) = override_scale {
            LiveScale::Override(scale)
        } else if let Some(scale) = telemetry
            .as_ref()
            .and_then(ProjectedTelemetry::visual_scale)
        {
            LiveScale::Recorded(scale)
        } else {
            LiveScale::Unit { x: 1, y: 1, z: 1 }
        };
        fields.remove("visualScale");
        let input_mask = telemetry
            .as_ref()
            .and_then(|telemetry| telemetry.fields.get("inputMask").copied());
        if let Some(telemetry) = telemetry.as_mut() {
            telemetry.delay_for_live_frame();
        }
        let [x, y, z] = self.position;
        Ok(LiveObservation {
            time_ms: time,
            x,
            y,
            z,
            quaternion: Quaternion::from(self.quaternion),
            status,
            live: LivePayload {
                fields,
                visual_scale,
            },
            input_mask,
            telemetry,
        })
    }

    fn publish(&self) -> Value {
        json!({"frame":self.frame.wire,"time":self.time,"position":self.position,"quaternion":Quaternion::from(self.quaternion)})
    }
}

#[derive(Default)]
pub(super) struct Observation {
    frames: Vec<Arc<Frame>>,
    current: Option<Sample>,
    pub(super) sample_time: Option<f64>,
}
impl Observation {
    fn receive(&mut self, frame: Value) -> Answer {
        if !frame["payload"]["presentation"]["animation"].is_object() {
            return Ok(json!(false));
        }
        let sequence = number(&frame, "sequence")?;
        let time = number(&frame, "time")?;
        Ok(json!(self.retain_frame(sequence, time, || {
            Frame::from_wire(frame, sequence, time)
        })))
    }

    pub(super) fn receive_frame(&mut self, frame: Option<Frame>) {
        if let Some(frame) = frame {
            self.retain_frame(frame.sequence, frame.time, || frame);
        }
    }

    fn retain_frame(&mut self, sequence: f64, time: f64, read: impl FnOnce() -> Frame) -> bool {
        if let Some(last) = self.frames.last() {
            if !newer(sequence, last.sequence) || time < last.time {
                return false;
            }
            if time - last.time > 2000. {
                self.frames.clear();
            }
        }
        self.frames.push(Arc::new(read()));
        if self.frames.len() > 8 {
            self.frames.remove(0);
        }
        true
    }

    fn sample(&mut self, time: f64, finished: bool) -> Result<bool, String> {
        let Some(last) = self.frames.last() else {
            return Ok(false);
        };
        if !finished && time - last.time > 2000. {
            return Ok(false);
        }
        let target = (time - 150.).max(0.);
        let first = &self.frames[0];
        if target < first.time {
            return Ok(false);
        }
        let mut left = first;
        let mut right = first;
        for frame in &self.frames {
            if frame.time <= target {
                left = frame;
            } else {
                right = frame;
                break;
            }
            right = left;
        }
        let missing = || error("Invalid remote motion snapshot");
        let p = left.position.ok_or_else(missing)?;
        let q = right.position.ok_or_else(missing)?;
        let elapsed = right.time - left.time;
        let distance =
            openkart_simulation::app_runtime::hypot3(std::array::from_fn(|i| p[i] - q[i]));
        let amount = if elapsed > 0. && distance < 100. && left.reset == right.reset {
            ((target - left.time) / elapsed).clamp(0., 1.)
        } else {
            0.
        };
        let qa = left.quaternion.ok_or_else(missing)?;
        let qb = right.quaternion.ok_or_else(missing)?;
        let quaternion = ghost::three_slerp(qa, qb, amount);
        let position = std::array::from_fn(|axis| p[axis] + (q[axis] - p[axis]) * amount);
        self.current = Some(Sample {
            frame: Arc::clone(left),
            time: target,
            position,
            quaternion,
        });
        self.sample_time = Some(time);
        Ok(true)
    }

    pub(super) fn sample_frame(
        &mut self,
        time: f64,
        finished: bool,
    ) -> Result<Option<&Sample>, String> {
        if self.sample(time, finished)? {
            Ok(self.current.as_ref())
        } else {
            Ok(None)
        }
    }

    pub(super) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        let time = a.first().copied().unwrap_or(0.);
        match op {
            0 => self.receive(input(text)?),
            1 => self
                .sample_frame(time, a.get(1).copied().unwrap_or(0.) != 0.)
                .map(|sample| sample.map_or(Value::Null, Sample::publish)),
            2 => Ok(json!(self
                .frames
                .iter()
                .map(|frame| &frame.wire)
                .collect::<Vec<_>>())),
            4 => Ok(json!(self.frames.last().map(|frame| &frame.time_wire))),
            5 => {
                let Some(sample) = self.current.as_ref() else {
                    return Ok(Value::Null);
                };
                Ok(json!(sample
                    .frame
                    .telemetry
                    .as_ref()
                    .and_then(|telemetry| telemetry.project(time))))
            }
            6 => {
                let Some(sample) =
                    self.sample_frame(time, a.get(1).copied().unwrap_or(0.) != 0.)?
                else {
                    return Ok(Value::Null);
                };
                let live = sample.live(|| {
                    if text.is_empty() {
                        return Ok(None);
                    }
                    let scale = input(text)?;
                    Ok(scale.is_object().then(|| wire(&scale)))
                })?;
                Ok(json!(live))
            }
            3 => {
                self.frames.clear();
                self.current = None;
                self.sample_time = None;
                Ok(Value::Null)
            }
            _ => Err(error("Invalid observation operation")),
        }
    }

    pub(super) fn actor_display(&self) -> Option<ActorDisplay> {
        Some(self.current.as_ref()?.frame.presentation.display)
    }

    pub(super) fn view_details(&self) -> Option<[f64; 3]> {
        Some(self.current.as_ref()?.frame.view)
    }

    pub(super) fn camera(&self, time: f64) -> Option<([f64; 3], [[f64; 3]; 3], [f64; 3])> {
        if self.sample_time != Some(time) {
            return None;
        }
        let sample = self.current.as_ref()?;
        if !sample
            .position
            .iter()
            .chain(&sample.quaternion)
            .all(|value| value.is_finite())
        {
            return None;
        }
        let basis = openkart_simulation::kart_basis::basis(sample.quaternion);
        Some((
            sample.position,
            std::array::from_fn(|i| std::array::from_fn(|j| basis[j][i])),
            sample.frame.velocity?,
        ))
    }

    pub(super) fn pose(&self) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let (position, basis, _) = self.camera(self.sample_time?)?;
        Some((position, basis))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_projection_preserves_the_recorded_scale_and_telemetry_fields() {
        let mut observation = Observation::default();
        let frame = json!({"sequence":1,"time":100,"payload":{
            "position":[1,0,0],"quaternion":[1,0,0,0],"presentation":{"animation":{}},
            "visualScale":{"ignored":true},"extension":{"position":-0.}},
            "telemetry":{"inputMask":null,"mapState":{"visualScale":{"x":2,"opaque":true}},
                "charger":{"active":true,"remainingMs":250,"auxiliary":7}}});
        assert_eq!(observation.receive(frame).unwrap(), json!(true));

        let live = observation.command(6, &[320.], "null").unwrap();
        assert_eq!(live["live"]["visualScale"], json!({"x":2,"opaque":true}));
        assert_eq!(
            live["live"]["extension"].to_string(),
            r#"{"position":-0.0}"#
        );
        assert_eq!(live.get("inputMask"), Some(&Value::Null));
        assert_eq!(live["telemetry"]["timeMs"], json!(250.));
        assert_eq!(
            live["telemetry"]["charger"],
            json!({"active":true,"remainingMs":180.,"auxiliary":7})
        );
        let override_frame = observation.command(6, &[320.], r#"{"z":-0.0}"#).unwrap();
        assert_eq!(
            override_frame["live"]["visualScale"].to_string(),
            r#"{"z":-0.0}"#
        );
        assert_eq!(
            observation.command(5, &[175.], "").unwrap()["timeMs"],
            json!(100.)
        );
    }

    #[test]
    fn legacy_reset_extensions_keep_interpolation_boundaries() {
        let left = json!({"epoch": [7, {"origin": -0.0}], "active": true});
        let cases = [
            (json!({"active": true, "epoch": [7, {"origin": 0.0}]}), 10.),
            (json!({"active": true, "epoch": [7, {"origin": 0}]}), 0.),
            (json!({"active": true, "epoch": [8, {"origin": 0.0}]}), 0.),
        ];
        for (right, expected) in cases {
            let mut observation = Observation::default();
            for (sequence, time, x, reset) in [(1, 100, 0, &left), (2, 200, 20, &right)] {
                let packet = json!({"sequence":sequence,"time":time,"payload":{
                    "position":[x,0,0],"quaternion":[1,0,0,0],"linearVelocity":[0,0,0],
                    "presentation":{"animation":{}},"resetStartedAt":reset
                }});
                assert_eq!(observation.receive(packet).unwrap(), json!(true));
            }
            let sample = observation.sample_frame(300., false).unwrap().unwrap();
            assert_eq!(sample.position, [expected, 0., 0.]);
        }
    }
}

use super::codec::{MotionAnimation, MotionPresentation};
use super::display::{ActorDisplay, MotionDisplay};
use super::{error, input, newer, Answer};
use serde::{Serialize, Serializer};
use serde_json::{json, value::RawValue, Number, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
fn numeric(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.)
}
fn wrap(v: f64) -> u32 {
    let n = v.trunc() % 4294967296.;
    if n < 0. {
        (n + 4294967296.) as u32
    } else {
        n as u32
    }
}
#[derive(Default)]
pub(super) struct Latency {
    pending: Option<(String, f64)>,
    acknowledged: bool,
    sent: f64,
    replied: f64,
    latest: Option<f64>,
}
impl Latency {
    fn state(&self) -> Value {
        json!({"pending":self.pending.as_ref().map(|(id,tick)|json!({"id":id,"tick":tick})),"acknowledged":self.acknowledged,"sent":self.sent,"replied":self.replied,"latest":self.latest})
    }
    fn clear(&mut self) {
        self.pending = None;
        self.acknowledged = false;
        self.sent = 0.;
        self.replied = 0.;
        self.latest = None;
    }
    fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        let tick = a.first().copied().unwrap_or(0.).trunc();
        match op {
            0 => Ok(self.state()),
            1 => {
                if !self.acknowledged {
                    self.latest = None;
                }
                self.acknowledged = false;
                self.pending = Some((text.to_owned(), tick));
                self.sent += 1.;
                Ok(Value::Null)
            }
            2 => {
                if let Some((id, sent)) = &self.pending {
                    if id == text && tick >= *sent {
                        self.latest = Some(wrap(tick - sent) as f64);
                        self.acknowledged = true;
                        self.replied += 1.;
                        self.pending = None;
                    }
                }
                Ok(Value::Null)
            }
            3 => {
                if self.pending.as_ref().is_some_and(|(id, _)| id == text) {
                    self.pending = None;
                    self.latest = None;
                    self.acknowledged = false;
                }
                Ok(Value::Null)
            }
            4 => {
                if self.sent != 0. && self.replied != 0. {
                    self.clear();
                }
                Ok(Value::Null)
            }
            5 => {
                self.clear();
                Ok(Value::Null)
            }
            7 => Ok(self
                .latest
                .zip(a.first().copied())
                .map(|(local, remote)| json!(local + remote))
                .unwrap_or(Value::Null)),
            6 => Ok(json!(newer(
                a.first().copied().unwrap_or(0.),
                a.get(1).copied().unwrap_or(0.)
            ))),
            _ => Err(error("Invalid latency operation")),
        }
    }
}
#[derive(Clone, Serialize)]
#[serde(untagged)]
pub(super) enum OriginalPresentation {
    Packet(MotionPresentation),
    Wire(LegacyPresentation),
}

#[derive(Clone, Serialize)]
#[serde(transparent)]
pub(super) struct LegacyPresentation {
    original: LegacyWord,
    #[serde(skip)]
    fields: Arc<PresentationFields>,
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum LegacyWord {
    Null,
    Flag(bool),
    Number(Number),
    Text(String),
    #[serde(serialize_with = "serialize_shared_raw")]
    Compound(Arc<RawValue>),
}

impl LegacyWord {
    fn from_wire(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(flag) => Self::Flag(*flag),
            Value::Number(number) => Self::Number(number.clone()),
            Value::String(text) => Self::Text(text.clone()),
            Value::Array(_) | Value::Object(_) => Self::Compound(Arc::from(
                RawValue::from_string(value.to_string()).expect("serialized presentation value"),
            )),
        }
    }
}

fn serialize_shared_raw<S: Serializer>(
    raw: &Arc<RawValue>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    raw.as_ref().serialize(serializer)
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum DisplayWord<T> {
    Packet(T),
    Legacy(Option<LegacyWord>),
}

impl<T> DisplayWord<T> {
    fn from_wire(wire: &Value, key: &str) -> Self {
        Self::Legacy(wire.get(key).map(LegacyWord::from_wire))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CameraReply {
    state_code: DisplayWord<u8>,
    action8: DisplayWord<bool>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MotionFields {
    forward_speed: DisplayWord<f64>,
    raw_steer: DisplayWord<f64>,
    tire_transient: DisplayWord<f64>,
    booster_state: DisplayWord<u8>,
    instant_acceleration_active: DisplayWord<bool>,
    motorcycle: DisplayWord<bool>,
    visual_scale_mode: DisplayWord<u8>,
}

impl MotionFields {
    fn from_wire(wire: &Value) -> Self {
        Self {
            forward_speed: DisplayWord::from_wire(wire, "forwardSpeed"),
            raw_steer: DisplayWord::from_wire(wire, "rawSteer"),
            tire_transient: DisplayWord::from_wire(wire, "tireTransient"),
            booster_state: DisplayWord::from_wire(wire, "boosterState"),
            instant_acceleration_active: DisplayWord::from_wire(wire, "instantAccelerationActive"),
            motorcycle: DisplayWord::from_wire(wire, "motorcycle"),
            visual_scale_mode: DisplayWord::from_wire(wire, "visualScaleMode"),
        }
    }
}

#[derive(Clone)]
struct PresentationFields {
    front_lamp: DisplayWord<bool>,
    rear_lamp: DisplayWord<bool>,
    animation: Option<DisplayWord<MotionAnimation>>,
    motion: MotionFields,
    collision_strength: DisplayWord<f64>,
}

impl PresentationFields {
    fn from_packet(packet: &MotionPresentation) -> Self {
        Self {
            front_lamp: DisplayWord::Packet(packet.front_lamp),
            rear_lamp: DisplayWord::Packet(packet.rear_lamp),
            animation: packet.animation.map(DisplayWord::Packet),
            collision_strength: DisplayWord::Packet(packet.collision_strength),
            motion: MotionFields {
                forward_speed: DisplayWord::Packet(packet.forward_speed),
                raw_steer: DisplayWord::Packet(packet.raw_steer),
                tire_transient: DisplayWord::Packet(packet.tire_transient),
                booster_state: DisplayWord::Packet(packet.booster_state),
                instant_acceleration_active: DisplayWord::Packet(
                    packet.instant_acceleration_active,
                ),
                motorcycle: DisplayWord::Packet(packet.motorcycle),
                visual_scale_mode: DisplayWord::Packet(packet.visual_scale_mode),
            },
        }
    }

    fn from_wire(wire: &Value) -> Self {
        Self {
            front_lamp: DisplayWord::from_wire(wire, "frontLamp"),
            rear_lamp: DisplayWord::from_wire(wire, "rearLamp"),
            animation: wire
                .get("animation")
                .map(|value| DisplayWord::Legacy(Some(LegacyWord::from_wire(value)))),
            motion: MotionFields::from_wire(wire),
            collision_strength: DisplayWord::from_wire(wire, "collisionStrength"),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublishedMotion {
    #[serde(flatten)]
    fields: MotionFields,
    collision_strength: DisplayWord<f64>,
    item_aiming: bool,
    landing_trigger: bool,
    collision_hit: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PublishedPresentation {
    front_lamp: DisplayWord<bool>,
    rear_lamp: DisplayWord<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    animation: Option<DisplayWord<MotionAnimation>>,
    motion: PublishedMotion,
}

#[derive(Clone)]
pub(super) struct IncomingState {
    original: OriginalPresentation,
    pub(super) display: ActorDisplay,
    landing: f64,
    collision: f64,
}

impl IncomingState {
    pub(super) fn from_packet(packet: &MotionPresentation) -> Self {
        Self {
            original: OriginalPresentation::Packet(*packet),
            display: ActorDisplay::from_packet(packet),
            landing: packet.landing_sequence.into(),
            collision: packet.collision_sequence.into(),
        }
    }

    pub(super) fn from_wire(wire: &Value) -> Self {
        Self {
            original: OriginalPresentation::Wire(LegacyPresentation {
                original: LegacyWord::from_wire(wire),
                fields: Arc::new(PresentationFields::from_wire(wire)),
            }),
            display: ActorDisplay::from_wire(wire),
            landing: numeric(wire, "landingSequence"),
            collision: numeric(wire, "collisionSequence"),
        }
    }

    pub(super) fn into_wire(self) -> OriginalPresentation {
        self.original
    }

    pub(super) fn camera(&self) -> CameraReply {
        match &self.original {
            OriginalPresentation::Packet(packet) => CameraReply {
                state_code: DisplayWord::Packet(packet.booster_state),
                action8: DisplayWord::Packet(packet.instant_acceleration_active),
            },
            OriginalPresentation::Wire(wire) => CameraReply {
                state_code: wire.fields.motion.booster_state.clone(),
                action8: wire.fields.motion.instant_acceleration_active.clone(),
            },
        }
    }

    fn publish(&self, motion: MotionDisplay) -> PublishedPresentation {
        let fields = match &self.original {
            OriginalPresentation::Packet(packet) => PresentationFields::from_packet(packet),
            OriginalPresentation::Wire(wire) => wire.fields.as_ref().clone(),
        };
        PublishedPresentation {
            front_lamp: fields.front_lamp,
            rear_lamp: fields.rear_lamp,
            animation: fields.animation,
            motion: PublishedMotion {
                fields: fields.motion,
                collision_strength: fields.collision_strength,
                item_aiming: motion.item_aiming.unwrap_or(false),
                landing_trigger: motion.landing,
                collision_hit: motion.collision,
            },
        }
    }
}

#[derive(Default)]
pub(super) struct Incoming {
    state: Option<IncomingState>,
    landing: f64,
    collision: f64,
    landing_pending: bool,
    collision_pending: bool,
}
impl Incoming {
    pub(super) fn receive_state(&mut self, state: IncomingState) {
        if newer(state.landing, self.landing) {
            self.landing_pending = true;
            self.landing = state.landing;
        }
        if newer(state.collision, self.collision) {
            self.collision_pending = true;
            self.collision = state.collision;
        }
        self.state = Some(state);
    }

    pub(super) fn take_motion(&mut self) -> Option<MotionDisplay> {
        let mut motion = self.state.as_ref()?.display.motion;
        motion.item_aiming = Some(motion.item_aiming.unwrap_or(false));
        motion.landing = std::mem::take(&mut self.landing_pending);
        motion.collision = std::mem::take(&mut self.collision_pending);
        Some(motion)
    }

    pub(super) fn publish_motion(&mut self) -> Option<PublishedPresentation> {
        let motion = self.take_motion()?;
        self.state.as_ref().map(|state| state.publish(motion))
    }

    fn command(&mut self, op: u32, _a: &[f64], text: &str) -> Answer {
        match op {
            0 => {
                self.receive_state(IncomingState::from_wire(&input(text)?));
                Ok(Value::Null)
            }
            1 => Ok(json!(self.publish_motion())),
            2 => Ok(json!(self.state.as_ref().map(IncomingState::camera))),
            3 => Ok(
                json!({"state":self.state.as_ref().map(|state| &state.original),"landing":self.landing,
                "collision":self.collision,"landingPending":self.landing_pending,"collisionPending":self.collision_pending}),
            ),
            _ => Err(error("Invalid incoming presentation operation")),
        }
    }
}
struct OutgoingMotion {
    fields: MotionFields,
    animation: Option<LegacyWord>,
    item_aiming: bool,
    landing: bool,
    collision: Option<f64>,
    front_lamp: bool,
    rear_lamp: bool,
}

impl OutgoingMotion {
    fn from_wire(wire: &Value) -> Self {
        let motion = &wire["motion"];
        let controls = &wire["controls"];
        Self {
            fields: MotionFields::from_wire(motion),
            animation: wire.get("animation").map(LegacyWord::from_wire),
            item_aiming: motion["itemAiming"].as_bool().unwrap_or(false),
            landing: motion["landingTrigger"] == true,
            collision: (motion["collisionHit"] == true)
                .then(|| numeric(motion, "collisionStrength")),
            front_lamp: numeric(controls, "forward") != 0.,
            rear_lamp: numeric(controls, "reverse") != 0.,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OutgoingPresentation {
    #[serde(flatten)]
    fields: MotionFields,
    #[serde(skip_serializing_if = "Option::is_none")]
    animation: Option<LegacyWord>,
    item_aiming: bool,
    front_lamp: bool,
    rear_lamp: bool,
    collision_strength: f64,
    landing_sequence: u32,
    collision_sequence: u32,
}

#[derive(Default, Serialize)]
pub(super) struct Outgoing {
    landing: u32,
    collision: u32,
    strength: f64,
}
impl Outgoing {
    fn publish(&mut self, motion: OutgoingMotion) -> OutgoingPresentation {
        if motion.landing {
            self.landing = self.landing.wrapping_add(1);
        }
        if let Some(strength) = motion.collision {
            self.collision = self.collision.wrapping_add(1);
            self.strength = strength;
        }
        OutgoingPresentation {
            fields: motion.fields,
            animation: motion.animation,
            item_aiming: motion.item_aiming,
            front_lamp: motion.front_lamp,
            rear_lamp: motion.rear_lamp,
            collision_strength: self.strength,
            landing_sequence: self.landing,
            collision_sequence: self.collision,
        }
    }

    fn command(&mut self, op: u32, _a: &[f64], text: &str) -> Answer {
        match op {
            0 => Ok(json!(self.publish(OutgoingMotion::from_wire(&input(text)?)))),
            1 => Ok(json!(self)),
            _ => Err(error("Invalid outgoing presentation operation")),
        }
    }
}
pub(super) struct Budget {
    client: bool,
    buckets: BTreeMap<String, (f64, f64)>,
}
impl Budget {
    fn rules(&self, category: &str) -> Result<(f64, f64), String> {
        let (cr, cb, sr, sb) = match category {
            "maintenance" => (2., 4., 4., 16.),
            "race" => (20., 4., 30., 64.),
            "signaling" => (4., 4., 8., 64.),
            "operation" => (5., 4., 10., 64.),
            _ => return Err(error("Invalid control category")),
        };
        Ok(if self.client { (cr, cb) } else { (sr, sb) })
    }
    fn command(&mut self, op: u32, a: &[f64], category: &str) -> Answer {
        let (rate, burst) = self.rules(category)?;
        let now = a.first().copied().unwrap_or(0.);
        let b = self
            .buckets
            .entry(category.to_owned())
            .or_insert((burst, now));
        b.0 = burst.min(b.0 + (now - b.1).max(0.) * rate / 1000.);
        b.1 = now;
        match op {
            0 => Ok(json!(b.0)),
            1 => Ok(json!(if b.0 >= 1. {
                0.
            } else {
                ((1. - b.0) * 1000. / rate).ceil()
            })),
            2 => {
                let taken = b.0 >= 1.;
                if taken {
                    b.0 -= 1.;
                }
                Ok(json!(taken))
            }
            _ => Err(error("Invalid control budget operation")),
        }
    }
}
pub(super) enum Control {
    Latency(Latency),
    Incoming(Incoming),
    Outgoing(Outgoing),
    Budget(Budget),
}
impl Control {
    pub(super) fn new(a: &[f64], text: &str) -> Result<Self, String> {
        Ok(match a.first().copied().unwrap_or(0.) as u32 {
            1 => Self::Latency(Latency::default()),
            2 => Self::Incoming(Incoming::default()),
            3 => Self::Outgoing(Outgoing::default()),
            4 => Self::Budget(Budget {
                client: text == "client",
                buckets: BTreeMap::new(),
            }),
            _ => return Err(error("Invalid network control owner")),
        })
    }
    pub(super) fn incoming(&self) -> Option<ActorDisplay> {
        match self {
            Self::Incoming(v) => v.state.as_ref().map(|state| state.display),
            _ => None,
        }
    }
    pub(super) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        match self {
            Self::Latency(v) => v.command(op, a, text),
            Self::Incoming(v) => v.command(op, a, text),
            Self::Outgoing(v) => v.command(op, a, text),
            Self::Budget(v) => v.command(op, a, text),
        }
    }
}
// Optimization note (network-event-state): retain sequence wrapping, pending event flags,
// token buckets and observation timing. Message batching gains NOT_MEASURED; require
// duplicate/order/reconnect/pacing and independent CPU/full-frame GPU A/B first.

// Same existing client rule supplies the pending race allowance.
pub(super) fn race_pending_budget(timeout: f64) -> f64 {
    Budget {
        client: true,
        buckets: BTreeMap::new(),
    }
    .rules("race")
    .unwrap()
    .0 * timeout
        / 1000.
}

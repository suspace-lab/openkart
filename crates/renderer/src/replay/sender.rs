use super::{
    cadence::{CadencePositions, CadenceTransport},
    codec::MotionCollision,
    error, input,
    local::KinematicPose,
    Answer,
};
use crate::RuntimeErrorExt;
use bevy::prelude::*;
use serde::Serialize;
use serde_json::{json, value::RawValue, Value};

pub(super) struct Sender {
    session: u32,
    race: u32,
    clock: u32,
    cadence: Option<u32>,
    fleet: Option<u32>,
    ai: Vec<(String, u32)>,
    player: String,
    last: Option<f64>,
    latest: Option<LatestFrame>,
    now: Option<f64>,
    pending: Option<PendingObservation>,
    prepared: Option<PreparedMotion>,
}
struct LatestFrame {
    now: f64,
    suspended: bool,
    values: FrameValues,
}

struct FrameValues {
    presentation: Option<Box<RawValue>>,
    progress: Option<Box<RawValue>>,
    reset_started_at: Option<Result<f64, ()>>,
    animated: bool,
}

impl FrameValues {
    fn from_wire(values: &Value) -> Result<Self, String> {
        // The sender only needs the animation shape. Keep additional fields
        // from the caller intact for the encoder at the transport boundary.
        let presentation = values.get("presentation").filter(|value| value.is_object());
        let progress = values.get("progress").filter(|value| value.is_object());
        let object = |value: Option<&Value>| {
            value
                .map(serde_json::value::to_raw_value)
                .transpose()
                .map_err(|_| error("Invalid replay/network JSON"))
        };
        Ok(Self {
            presentation: object(presentation)?,
            progress: object(progress)?,
            reset_started_at: values
                .get("resetStartedAt")
                .map(|value| value.as_f64().ok_or(())),
            animated: presentation.is_some_and(|value| value["animation"].is_object()),
        })
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutgoingMotion {
    #[serde(flatten)]
    pose: KinematicPose,
    #[serde(skip_serializing_if = "Option::is_none")]
    presentation: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    race_progress: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collision: Option<MotionCollision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reset_started_at: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    routing: Option<OutgoingRouting>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutgoingRouting {
    motion_mode: f64,
    observed_player_id: Box<RawValue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PendingObservation {
    now_ms: f64,
    payload: OutgoingMotion,
}

struct PreparedMotion {
    payload: OutgoingMotion,
    mask: Option<u32>,
    mode: f64,
    ready: bool,
}

fn diagnostic_text(value: crate::RuntimeError) -> String {
    value.into_message()
}
impl Sender {
    pub(super) fn new(world: &mut World, text: &str) -> Result<Self, String> {
        let v = input(text)?;
        let id = |key: &str| {
            v[key]
                .as_u64()
                .map(|id| id as u32)
                .ok_or_else(|| error("Missing native outgoing motion owner"))
        };
        let session = id("session")?;
        let race = id("race")?;
        let clock = id("clock")?;
        if !super::is_motion_clock(world, clock) {
            return Err(error("Foreign outgoing motion clock"));
        }
        crate::race_lifecycle::closed::with_driver(world, session, race, |_| Ok(()))
            .map_err(diagnostic_text)?;
        Ok(Self {
            session,
            race,
            clock,
            cadence: v["cadence"].as_u64().map(|id| id as u32),
            fleet: v["fleet"].as_u64().map(|id| id as u32),
            ai: v["ai"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| {
                    Some((
                        row["id"].as_str()?.to_owned(),
                        row["actor"].as_u64()? as u32,
                    ))
                })
                .collect(),
            player: v["playerId"].as_str().unwrap_or("").to_owned(),
            last: None,
            latest: None,
            now: None,
            pending: None,
            prepared: None,
        })
    }
    // Frame inputs are resident metadata; position and collision always come
    // from the same current Driver, including between ordinary send buckets.
    fn payload(
        &self,
        access: &mut impl super::io::Access,
        now: f64,
        suspended: bool,
        values: &FrameValues,
    ) -> Result<(OutgoingMotion, bool), String> {
        let tick = access.motion_tick(self.clock, now.trunc())?;
        let source = access.source(self.session, self.race, tick, suspended)?;
        let full = values.presentation.is_some() && values.progress.is_some();
        let reset_started_at = values
            .reset_started_at
            .map(|reset| {
                let reset = reset.map_err(|_| error("Invalid motion clock"))?;
                access.motion_tick(self.clock, reset)
            })
            .transpose()?;
        Ok((
            OutgoingMotion {
                pose: source.payload,
                presentation: values.presentation.clone(),
                race_progress: values.progress.clone(),
                collision: full.then_some(source.collision),
                reset_started_at,
                routing: None,
            },
            full && values.animated,
        ))
    }
    pub(super) fn command(
        &mut self,
        access: &mut impl super::io::Access,
        op: u32,
        a: &[f64],
        text: &str,
    ) -> Answer {
        match op {
            0 => {
                self.pending = None;
                self.prepared = None;
                let now = a.first().copied().unwrap_or(f64::NAN);
                if !now.is_finite() || now < 0. {
                    return Err(error("Invalid outgoing motion clock"));
                }
                let bucket = (now / 64.).floor();
                if self.last.is_some_and(|last| bucket < last) {
                    return Err(error("Outgoing motion clock moved backwards"));
                }
                if !text.is_empty() {
                    self.latest = Some(LatestFrame {
                        now,
                        suspended: a.get(1) == Some(&1.),
                        values: FrameValues::from_wire(&input(text)?)?,
                    });
                }
                if self.last == Some(bucket) {
                    return Ok(json!(false));
                }
                self.last = Some(bucket);
                self.now = Some(now);
                Ok(json!(true))
            }
            1 => {
                let v = input(text)?;
                let now = self
                    .now
                    .ok_or_else(|| error("Missing outgoing motion frame"))?;
                let observation = v["observation"] == true;
                let recipients = v["recipients"] != false;
                if !recipients && !observation {
                    return Ok(Value::Null);
                }
                let (mode, position) = access.sender_observation(self.session, self.race)?;
                if ![0., 1., 2., 3., 5., 6.].contains(&mode) {
                    return Err(format!("Unknown multiplayer motion state {}", mode));
                }
                let suspended = a.first() == Some(&1.);
                let reset = v.get("resetStartedAt");
                let mask = if let Some(cadence) = self.cadence {
                    let transport = CadenceTransport::from_wire(&v);
                    let mut positions = CadencePositions::from_sender(position, transport);
                    let web = |p: [f64; 3]| [p[0], p[2], crate::actor_math::f(-p[1])];
                    if let Some(fleet) = self.fleet {
                        for (id, p, _) in access.fleet_item_poses(fleet) {
                            positions.insert(id, web(p));
                        }
                    }
                    for (id, actor) in &self.ai {
                        if let Some((p, _)) = access.ai_pose(self.session, *actor) {
                            positions.insert(id.as_str(), web(p));
                        }
                    }
                    let args = [
                        now.trunc(),
                        mode,
                        (suspended || reset.is_some()) as u8 as f64,
                    ];
                    Some(access.recipient_mask(cadence, &args, &positions, || {
                        positions.compatibility_wire()
                    })?)
                } else {
                    None
                };
                if mask == Some(0) && !observation {
                    return Ok(Value::Null);
                }
                let values = FrameValues::from_wire(&v)?;
                let (payload, ready) = self.payload(access, now, suspended, &values)?;
                if observation {
                    self.pending = Some(PendingObservation {
                        now_ms: now,
                        payload: payload.clone(),
                    });
                }
                if !recipients || mask == Some(0) {
                    return Ok(Value::Null);
                }
                if self.cadence.is_some() {
                    self.prepared = Some(PreparedMotion {
                        payload,
                        mask,
                        mode,
                        ready,
                    });
                    return Ok(json!({"routing":true,"ready":ready}));
                }
                Ok(json!({"payload":payload,"mask":mask,"routing":false}))
            }
            6 => {
                let Some(frame) = self.latest.as_ref() else {
                    return Ok(Value::Null);
                };
                let (mode, _) = access.sender_observation(self.session, self.race)?;
                if ![0., 1., 2., 3., 5., 6.].contains(&mode) {
                    return Err(format!("Unknown multiplayer motion state {}", mode));
                }
                let (payload, ready) =
                    self.payload(access, frame.now, frame.suspended, &frame.values)?;
                if self.cadence.is_some() {
                    self.prepared = Some(PreparedMotion {
                        payload,
                        mask: None,
                        mode,
                        ready,
                    });
                    return Ok(json!({"routing":true,"ready":ready}));
                }
                Ok(json!({"payload":payload,"mask":null,"routing":false}))
            }
            2 => Ok(json!(
                a.get(1) == Some(&1.)
                    && self
                        .pending
                        .as_ref()
                        .is_some_and(|pending| Some(pending.now_ms) == a.first().copied())
            )),
            3 => {
                let pending = self.pending.take();
                Ok(pending
                    .filter(|pending| {
                        a.get(1) == Some(&1.) && Some(pending.now_ms) == a.first().copied()
                    })
                    .map(|pending| json!(pending.payload))
                    .unwrap_or(Value::Null))
            }
            4 => Ok(json!({"lastBucket":self.last,"pendingObservation":self.pending})),
            5 => {
                let v = input(text)?;
                let Some(mut prepared) = self.prepared.take() else {
                    return Ok(Value::Null);
                };
                if v["cancel"] == true {
                    return Ok(Value::Null);
                }
                if !prepared.ready {
                    return Err(error("Distance cadence requires full race motion"));
                }
                let observed_player_id = match v.get("observedPlayerId").filter(|id| !id.is_null())
                {
                    Some(id) => serde_json::value::to_raw_value(id),
                    None => serde_json::value::to_raw_value(&self.player),
                }
                .map_err(|_| error("Invalid replay/network JSON"))?;
                prepared.payload.routing = Some(OutgoingRouting {
                    motion_mode: prepared.mode,
                    observed_player_id,
                });
                Ok(json!({"payload":prepared.payload,"mask":prepared.mask,"routing":false}))
            }
            _ => Err(error("Invalid outgoing motion operation")),
        }
    }
}
// Optimization note (motion-sender-transport): source, clock, cadence, peer poses,
// bucket/backwards guard and pending spectator payload are resident. host
// transport readiness and selected camera ID remain observations. Typed outbound
// bytes/ring gains NOT_MEASURED; require packet/error/order/observation/f32 A/B.

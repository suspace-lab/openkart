use super::cadence::CadenceMotion;
use super::codec::{MotionPacket, MotionPayload, MotionScale};
use super::control::{CameraReply, IncomingState, OriginalPresentation, PublishedPresentation};
use super::event_wire::{EffectPayload, Progress};
use super::observation::{Frame as ObservationFrame, Sample};
use super::rank::MagnetRankRow;
use super::remote::{RelayPose, Remote, Snapshot};
use super::scale::{self, ScaleEffect};
use super::{error, input, newer, safe};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(super) struct ContactFootprint {
    mass: Option<f64>,
    half_width: Option<f64>,
    half_length: Option<f64>,
}

impl ContactFootprint {
    fn from_wire(value: &Value) -> Self {
        Self {
            mass: value["mass"].as_f64(),
            half_width: value["halfWidth"].as_f64(),
            half_length: value["halfLength"].as_f64(),
        }
    }

    fn dimensions(&self) -> Result<[f64; 3], String> {
        match (self.mass, self.half_width, self.half_length) {
            (Some(mass), Some(half_width), Some(half_length)) => {
                Ok([mass, half_width, half_length])
            }
            _ => Err(error("Invalid numeric field")),
        }
    }

    pub(super) fn half_extents(&self) -> Result<[f64; 2], String> {
        match (self.half_width, self.half_length) {
            (Some(half_width), Some(half_length)) => Ok([half_width, half_length]),
            _ => Err(error("Invalid numeric field")),
        }
    }
}

#[derive(Default)]
pub(crate) struct FleetAdvance {
    pub(crate) locked: bool,
    pub(crate) bypass: bool,
    pub(crate) locks: BTreeMap<String, bool>,
}

impl FleetAdvance {
    fn from_wire(value: &Value) -> Self {
        Self {
            locked: value["locked"] == true,
            bypass: value["bypass"] == true,
            locks: value["locks"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, lock)| lock.as_bool().map(|lock| (id.clone(), lock)))
                .collect(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Peer {
    pub motion: u32,
    pub scale: u32,
    pub presentation: u32,
    pub observation: Option<u32>,
    pub observation_presentation: Option<u32>,
    observation_sequence: Option<u32>,
    pub giant: Option<u32>,
    pub(super) footprint: ContactFootprint,
    slot: u32,
    sequence: Option<u32>,
    received: Option<f64>,
    pub(super) reset: Option<f64>,
    progress: Option<Progress>,
}
pub(super) trait Access {
    fn remote(&self, id: u32) -> Result<&Remote, String>;
    fn visual_scale(&self, id: u32) -> Result<[f64; 3], String>;
    fn observation_sample(&mut self, id: u32, time: f64) -> Result<Option<Sample>, String>;
    fn observation_display(
        &mut self,
        id: u32,
        state: Option<&IncomingState>,
    ) -> Result<Option<PublishedPresentation>, String>;
    fn contact_scale(&self, id: u32, player: &str, roundtrip: Option<f64>) -> Result<f64, String>;
    fn apply_update(&mut self, update: FleetUpdate) -> Result<(), String>;
    fn record_arrival(&mut self, id: u32, player: &str, time: f64) -> Result<(), String>;
    fn record_sequence(&mut self, id: u32, sequence: u32) -> Result<(), String>;
    fn receive_observation(
        &mut self,
        id: u32,
        frame: Option<ObservationFrame>,
    ) -> Result<(), String>;
    fn receive_pose(
        &mut self,
        id: u32,
        snapshot: Result<Snapshot, String>,
        tick: f64,
        received: f64,
    ) -> Result<bool, String>;
    fn receive_cadence(
        &mut self,
        id: u32,
        player: &str,
        route: CadenceMotion<'_>,
    ) -> Result<(), String>;
    fn receive_presentation(&mut self, id: u32, presentation: &IncomingState)
        -> Result<(), String>;
    fn giant_scale(&self, id: u32) -> Option<[f64; 3]>;
}
#[derive(Clone, Copy)]
struct MotionHeader<'a> {
    room: Option<&'a str>,
    race: Option<&'a str>,
    player: Option<&'a str>,
    sequence: u32,
    tick: f64,
}

impl<'a> MotionHeader<'a> {
    fn from_wire(wire: &'a Value) -> Self {
        Self {
            room: wire["roomId"].as_str(),
            race: wire["raceId"].as_str(),
            player: wire["playerId"].as_str(),
            sequence: wire["sequence"].as_u64().unwrap_or(0) as u32,
            tick: wire["payload"]["tick"].as_f64().unwrap_or(f64::NAN),
        }
    }

    fn from_packet(packet: &'a MotionPacket) -> Self {
        Self {
            room: Some(&packet.header.room_id),
            race: Some(&packet.header.race_id),
            player: Some(&packet.header.player_id),
            sequence: packet.header.sequence,
            tick: match &packet.payload {
                MotionPayload::Kinematic(value) => f64::from(value.tick),
                MotionPayload::Legacy(value) => f64::from(value.tick),
            },
        }
    }
}

struct MotionUpdate<'a> {
    snapshot: Result<Snapshot, String>,
    kinematic: bool,
    observation: Option<ObservationFrame>,
    presentation: Option<IncomingState>,
    reset: Option<f64>,
    progress: Option<Progress>,
    cadence: CadenceMotion<'a>,
}

impl<'a> MotionUpdate<'a> {
    fn from_wire(payload: &'a Value, sequence: u32, tick: f64, observed: bool) -> Self {
        let snapshot = Snapshot::from_wire(payload);
        if payload["kind"] != "kinematic" {
            return Self::legacy(snapshot);
        }
        Self {
            snapshot,
            kinematic: true,
            observation: observed
                .then(|| ObservationFrame::from_fleet_wire(sequence, tick, payload))
                .flatten(),
            presentation: payload.get("presentation").map(IncomingState::from_wire),
            reset: payload
                .get("resetStartedAt")
                .map(|at| at.as_f64().unwrap_or(f64::NAN)),
            progress: payload.get("raceProgress").map(Progress::from_wire),
            cadence: CadenceMotion::from_wire(payload),
        }
    }

    fn from_packet(payload: &'a MotionPayload, sequence: u32, tick: f64, observed: bool) -> Self {
        let snapshot = Snapshot::from_packet(payload);
        let MotionPayload::Kinematic(payload) = payload else {
            return Self::legacy(snapshot);
        };
        Self {
            snapshot,
            kinematic: true,
            observation: observed
                .then(|| ObservationFrame::from_packet(sequence, tick, payload))
                .flatten(),
            presentation: payload
                .presentation
                .as_ref()
                .map(IncomingState::from_packet),
            reset: payload.reset_started_at.map(f64::from),
            progress: payload.race_progress.as_ref().map(Progress::from_packet),
            cadence: CadenceMotion {
                target: payload
                    .routing
                    .as_ref()
                    .map(|route| route.observed_player_id.as_str()),
                mode: payload
                    .routing
                    .as_ref()
                    .map(|route| route.motion_mode.into()),
                resetting: payload.reset_started_at.is_some(),
            },
        }
    }

    fn legacy(snapshot: Result<Snapshot, String>) -> Self {
        Self {
            snapshot,
            kinematic: false,
            observation: None,
            presentation: None,
            reset: None,
            progress: None,
            cadence: CadenceMotion::default(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TimedEffect {
    player_id: String,
    effect: EffectPayload,
    at_ms: f64,
}
enum QueuedEffect {
    Magnet(TimedEffect),
    Map(TimedEffect),
    DeadRacingCrash(TimedEffect),
    Scale(TimedEffect, Result<ScaleEffect, String>),
}
impl QueuedEffect {
    fn from_wire(stamp: EffectStamp, wire: &Value) -> Self {
        let timed = TimedEffect {
            player_id: stamp.player_id,
            at_ms: stamp.at_ms,
            effect: EffectPayload::from_wire(wire),
        };
        match wire["kind"].as_str() {
            Some("magnet") => Self::Magnet(timed),
            Some("map-item") => Self::Map(timed),
            Some("dead-racing-crash") => Self::DeadRacingCrash(timed),
            _ => Self::Scale(timed, scale::from_wire(wire)),
        }
    }

    fn effect(&self) -> &TimedEffect {
        match self {
            Self::Magnet(effect)
            | Self::Map(effect)
            | Self::DeadRacingCrash(effect)
            | Self::Scale(effect, _) => effect,
        }
    }
}

struct EffectFrame<'a> {
    room: Option<&'a str>,
    race: Option<&'a str>,
    player: Option<&'a str>,
    sequence: f64,
    tick: f64,
}

impl<'a> EffectFrame<'a> {
    fn from_wire(wire: &'a Value, effect: &Value) -> Self {
        Self {
            room: wire["roomId"].as_str(),
            race: wire["raceId"].as_str(),
            player: wire["playerId"].as_str(),
            sequence: wire["sequence"].as_f64().unwrap_or(0.),
            tick: effect["atMs"].as_f64().unwrap_or(f64::NAN),
        }
    }
}

struct EffectStamp {
    player_id: String,
    at_ms: f64,
}

struct RosterFrame<'a> {
    room: Option<&'a str>,
    race: Option<&'a str>,
    members: BTreeSet<&'a str>,
    local_present: bool,
}

impl<'a> RosterFrame<'a> {
    fn from_wire(wire: &'a Value) -> Self {
        let members = wire["members"].as_array();
        Self {
            room: wire["roomId"].as_str(),
            race: wire["race"]["raceId"].as_str(),
            members: members
                .into_iter()
                .flatten()
                .filter_map(|member| member["playerId"].as_str())
                .collect(),
            local_present: members.is_some_and(|rows| {
                rows.iter()
                    .any(|member| member["playerId"] == wire["localId"])
            }),
        }
    }
}

pub(super) enum FleetUpdate {
    Motion {
        owner: u32,
        locked: bool,
        bypass: bool,
        time: f64,
    },
    ScaleClock {
        owner: u32,
        time: f64,
    },
    ScaleEffect {
        owner: u32,
        effect: ScaleEffect,
        time: f64,
    },
}

pub(super) struct Events {
    room: String,
    race: String,
    peers: BTreeMap<String, Peer>,
    order: Vec<String>,
    departed: BTreeSet<String>,
    offset: Option<f64>,
    effects: BTreeMap<String, f64>,
    giants: BTreeMap<String, f64>,
    pending: Vec<QueuedEffect>,
    maps: Vec<TimedEffect>,
    magnets: Vec<TimedEffect>,
    dead_racing_crashes: Vec<TimedEffect>,
    cadence: Option<u32>,
    giant_finished: bool,
    collision_order: Vec<String>,
    pub(super) relay: bool,
    frame_time: f64,
}
fn id(v: &Value, k: &str) -> Result<String, String> {
    v[k].as_str()
        .map(str::to_owned)
        .ok_or_else(|| error("Invalid remote fleet identity"))
}
fn handle(v: &Value, k: &str) -> Result<u32, String> {
    v[k].as_u64()
        .map(|v| v as u32)
        .ok_or_else(|| error("Missing resident remote owner"))
}
pub(super) fn clock(offset: f64, tick: f64, time: f64) -> Result<f64, String> {
    if !safe(tick) || !(0. ..=4294967295.).contains(&tick) || !time.is_finite() || time < 0. {
        return Err(error("Invalid motion clock"));
    }
    let cycle = ((time + offset - tick) / 4294967296. + 0.5).floor();
    let local = (tick + cycle * 4294967296. - offset).trunc();
    if !safe(local) {
        return Err(error("Invalid expanded motion clock"));
    }
    Ok(local)
}
#[derive(Serialize)]
struct WebBasis {
    right: MotionScale,
    forward: MotionScale,
    up: MotionScale,
}

fn motion_coordinates([x, y, z]: [f64; 3]) -> MotionScale {
    MotionScale { x, y, z }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CollisionDiagnostic<'a> {
    id: &'a str,
    contact_revision: Option<u64>,
    position: [f64; 3],
    rotation: [MotionScale; 3],
    velocity: [f64; 3],
    angular_velocity: [f64; 3],
    collision: super::remote::MotionCollision,
    scale: f64,
}

fn basis_web(b: [[f64; 3]; 3]) -> WebBasis {
    let f = crate::actor_math::f;
    WebBasis {
        right: motion_coordinates([b[0][0], b[2][0], f(-b[1][0])]),
        forward: motion_coordinates([f(-b[0][1]), f(-b[2][1]), b[1][1]]),
        up: motion_coordinates([b[0][2], b[2][2], f(-b[1][2])]),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WebPose {
    #[serde(flatten)]
    basis: WebBasis,
    position: MotionScale,
    velocity: MotionScale,
    #[serde(skip_serializing_if = "Option::is_none")]
    visual_scale: Option<MotionScale>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MotionReceipt<'a> {
    id: String,
    sequence: u32,
    accepted: bool,
    received_at: Option<f64>,
    reset_started_at: Option<f64>,
    progress: Option<&'a Progress>,
    presentation: Option<OriginalPresentation>,
}

#[derive(Serialize)]
struct EffectQueues<'a> {
    effects: &'a BTreeMap<String, f64>,
    giants: &'a BTreeMap<String, f64>,
    pending: Vec<&'a TimedEffect>,
    maps: &'a [TimedEffect],
    magnets: &'a [TimedEffect],
    departed: &'a BTreeSet<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ObservationReply {
    at_ms: f64,
    presentation: Option<PublishedPresentation>,
    pose: WebPose,
    camera: CameraReply,
}

#[derive(Serialize)]
#[serde(untagged)]
enum FleetReply<'a> {
    Empty,
    Flag(bool),
    Motion(Option<MotionReceipt<'a>>),
    Pose(Option<WebPose>),
    Observation(ObservationReply),
    EffectQueues(EffectQueues<'a>),
    DrainedEffects(Vec<TimedEffect>),
    CollisionOrder(&'a [String]),
    CollisionDiagnostics(Vec<CollisionDiagnostic<'a>>),
    FreshRows(Vec<FreshRow<'a>>),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FreshRow<'a> {
    id: &'a str,
    progress: Option<&'a Progress>,
    pose: Option<WebPose>,
    speed_kmh: Option<f64>,
}

impl FreshRow<'_> {
    pub(super) fn into_magnet(self) -> MagnetRankRow {
        MagnetRankRow {
            id: self.id.to_owned(),
            position: self
                .pose
                .map(|pose| [pose.position.x, pose.position.y, pose.position.z]),
            capture: self
                .progress
                .map_or_else(Default::default, |progress| progress.rank),
        }
    }
}

impl WebPose {
    fn from_remote(pose: &RelayPose, display: bool) -> Result<Self, String> {
        validate_pose_vector(pose.position)?;
        validate_pose_vector(pose.velocity)?;
        if pose.rotation.iter().flatten().any(|v| !v.is_finite()) {
            return Err(error("Invalid numeric field"));
        }
        let web = |[x, y, z]: [f64; 3]| {
            motion_coordinates([
                x,
                z,
                if display {
                    -y
                } else {
                    crate::actor_math::f(-y)
                },
            ])
        };
        Ok(Self {
            basis: basis_web(pose.rotation),
            position: web(pose.position),
            velocity: web(pose.velocity),
            visual_scale: None,
        })
    }
}

fn validate_pose_vector(vector: [f64; 3]) -> Result<(), String> {
    if vector.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(error("Invalid remote motion snapshot"))
    }
}

impl Events {
    pub(super) fn take_dead_racing_crashes(&mut self) -> Vec<(String, f64)> {
        std::mem::take(&mut self.dead_racing_crashes)
            .into_iter()
            .map(|event| (event.player_id, event.at_ms))
            .collect()
    }

    pub(super) fn pose_handles(&self) -> Vec<(String, u32)> {
        self.order
            .iter()
            .filter(|id| !self.departed.contains(*id))
            .filter_map(|id| self.peers.get(id).map(|p| (id.clone(), p.motion)))
            .collect()
    }
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let v = input(text)?;
        let mut peers = BTreeMap::new();
        let mut order = Vec::new();
        for p in v["peers"]
            .as_array()
            .ok_or_else(|| error("Missing remote peer handles"))?
        {
            let id = id(p, "id")?;
            if peers.contains_key(&id) {
                return Err(error("Duplicate remote identity"));
            }
            order.push(id.clone());
            peers.insert(
                id.clone(),
                Peer {
                    motion: handle(p, "motion")?,
                    scale: handle(p, "scale")?,
                    presentation: handle(p, "presentation")?,
                    observation: p["observation"].as_u64().map(|v| v as u32),
                    observation_presentation: p["observationPresentation"]
                        .as_u64()
                        .map(|v| v as u32),
                    observation_sequence: None,
                    giant: p["giant"].as_u64().map(|v| v as u32),
                    footprint: ContactFootprint::from_wire(&p["parameters"]),
                    slot: p["slot"].as_u64().unwrap_or(order.len() as u64) as u32,
                    sequence: None,
                    received: None,
                    reset: None,
                    progress: None,
                },
            );
        }
        let mut collision_order = order.clone();
        collision_order.sort_by_key(|id| peers[id].slot);
        Ok(Self {
            room: id(&v, "roomId")?,
            race: id(&v, "raceId")?,
            peers,
            order,
            departed: BTreeSet::new(),
            offset: None,
            effects: BTreeMap::new(),
            giants: BTreeMap::new(),
            pending: Vec::new(),
            maps: Vec::new(),
            magnets: Vec::new(),
            dead_racing_crashes: Vec::new(),
            cadence: v["cadence"].as_u64().map(|v| v as u32),
            giant_finished: false,
            collision_order,
            relay: v["relay"] == true,
            frame_time: 0.,
        })
    }
    pub(super) fn dependent_ids(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .peers
            .values()
            .flat_map(|p| [p.motion, p.scale])
            .collect();
        if let Some(id) = self.cadence {
            out.push(id);
        }
        out.sort();
        out.dedup();
        out
    }
    pub(super) fn departed_for_motion(&self, motion: u32) -> bool {
        self.peers
            .iter()
            .any(|(id, peer)| peer.motion == motion && self.departed.contains(id))
    }
    pub(super) fn motion_handle(&self, id: &str) -> Option<u32> {
        self.peers.get(id).map(|peer| peer.motion)
    }
    pub(super) fn peers(&self) -> impl Iterator<Item = &Peer> {
        self.peers.values()
    }
    fn collision_diagnostics<'a, 'request>(
        &'a self,
        roundtrip: Option<f64>,
        order: impl Iterator<Item = &'request str>,
        access: &impl Access,
    ) -> Result<Vec<CollisionDiagnostic<'a>>, String> {
        let mut rows = Vec::new();
        for id in order {
            let Some((id, peer)) = self.peers.get_key_value(id) else {
                continue;
            };
            if self.departed.contains(id) {
                continue;
            }
            let remote = access.remote(peer.motion)?;
            let Some(contact) = remote.contact(self.frame_time, self.relay) else {
                continue;
            };
            if remote.previous_contact_tick().is_none() {
                continue;
            }
            let scale = self
                .cadence
                .map(|cadence| access.contact_scale(cadence, id, roundtrip))
                .transpose()?
                .filter(|scale| scale.is_finite())
                .unwrap_or(1.);
            rows.push(CollisionDiagnostic {
                id,
                contact_revision: contact.revision,
                position: contact.pose.position,
                rotation: contact.pose.rotation.map(motion_coordinates),
                velocity: contact.pose.velocity,
                angular_velocity: contact.pose.angular,
                collision: contact.collision,
                scale: scale * contact.confidence,
            });
        }
        Ok(rows)
    }
    pub(super) fn frame_rows(
        &self,
        roundtrip: Option<f64>,
        read_motion: impl Fn(u32, f64, bool) -> Result<Option<super::remote::Contact>, String>,
        read_scale: impl Fn(u32, &str, Option<f64>) -> Result<f64, String>,
    ) -> Result<Vec<super::FleetCollision>, String> {
        let mut contacts = Vec::new();
        for id in &self.collision_order {
            if self.departed.contains(id) {
                continue;
            }
            let peer = &self.peers[id];
            let Some(contact) = read_motion(peer.motion, self.frame_time, self.relay)? else {
                continue;
            };
            let scale = self
                .cadence
                .map(|cadence| read_scale(cadence, id, roundtrip))
                .transpose()?
                .unwrap_or(1.);
            contacts.push((id, peer, contact, scale));
        }
        contacts
            .into_iter()
            .map(|(id, peer, contact, scale)| {
                let pose = contact.pose;
                if pose
                    .rotation
                    .iter()
                    .flatten()
                    .any(|value| !value.is_finite())
                {
                    return Err(error("Invalid numeric field"));
                }
                if pose
                    .position
                    .iter()
                    .chain(&pose.velocity)
                    .chain(&pose.angular)
                    .any(|value| !value.is_finite())
                {
                    return Err(error("Invalid remote motion snapshot"));
                }
                let scale_x = contact
                    .collision
                    .scale_x
                    .ok_or_else(|| error("Invalid numeric field"))?;
                let scale_y = contact
                    .collision
                    .scale_y
                    .ok_or_else(|| error("Invalid numeric field"))?;
                let [mass, half_width, half_length] = peer.footprint.dimensions()?;
                Ok(super::FleetCollision {
                    contact_revision: contact.revision,
                    id: id.clone(),
                    position: pose.position,
                    basis_rows: pose.rotation,
                    velocity: pose.velocity,
                    angular_velocity: pose.angular,
                    scale_x,
                    scale_y,
                    contact_scale: scale * contact.confidence,
                    mass,
                    half_width,
                    half_length,
                    giant: peer.giant,
                })
            })
            .collect()
    }
    fn scoped_player<'a>(
        &self,
        room: Option<&str>,
        race: Option<&str>,
        player: Option<&'a str>,
    ) -> Option<&'a str> {
        if self.offset.is_none() || room != Some(&self.room) || race != Some(&self.race) {
            return None;
        }
        player.filter(|id| self.peers.contains_key(*id) && !self.departed.contains(*id))
    }

    fn effect_stamp(
        &mut self,
        frame: EffectFrame<'_>,
        time: f64,
    ) -> Result<Option<EffectStamp>, String> {
        let Some(id) = self.scoped_player(frame.room, frame.race, frame.player) else {
            return Ok(None);
        };
        let previous = *self.effects.get(id).unwrap_or(&0.);
        if frame.sequence <= previous {
            return Ok(None);
        }
        if frame.sequence != previous + 1. {
            return Err(error("Remote effect sequence is incomplete"));
        }
        // A bad clock still consumes the accepted reliable sequence.
        self.effects.insert(id.to_owned(), frame.sequence);
        let at_ms = clock(self.offset.unwrap(), frame.tick, time.trunc())?;
        Ok(Some(EffectStamp {
            player_id: id.to_owned(),
            at_ms,
        }))
    }

    fn apply_roster(&mut self, frame: RosterFrame<'_>) -> bool {
        if frame.room != Some(&self.room) || frame.race != Some(&self.race) || !frame.local_present
        {
            return false;
        }
        for id in &self.order {
            if !frame.members.contains(id.as_str()) {
                self.departed.insert(id.clone());
            }
        }
        true
    }
    pub(super) fn receive_packet<'a>(
        &'a mut self,
        access: &mut impl Access,
        packet: &MotionPacket,
        time: f64,
    ) -> Result<impl Serialize + 'a, String> {
        let header = MotionHeader::from_packet(packet);
        self.receive_motion(access, header, time, |tick, observed| {
            MotionUpdate::from_packet(&packet.payload, header.sequence, tick, observed)
        })
    }
    fn receive_motion<'a, 'packet>(
        &'a mut self,
        access: &mut impl Access,
        header: MotionHeader<'_>,
        time: f64,
        read_update: impl FnOnce(f64, bool) -> MotionUpdate<'packet>,
    ) -> Result<Option<MotionReceipt<'a>>, String> {
        let Some(id) = header
            .player
            .filter(|id| self.peers.contains_key(*id) && !self.departed.contains(*id))
        else {
            return Ok(None);
        };
        if self.offset.is_none()
            || header.room != Some(&self.room)
            || header.race != Some(&self.race)
        {
            return Ok(None);
        }
        let sequence = header.sequence;
        let peer = self.peers.get_mut(id).unwrap();
        if peer
            .sequence
            .is_some_and(|previous| !newer(sequence as f64, previous as f64))
        {
            return Ok(None);
        }
        let time = time.trunc();
        let tick = clock(self.offset.unwrap(), header.tick, time)?;
        if tick <= 0. || time <= 0. {
            return Ok(None);
        }
        let observation_owner = peer
            .observation
            .filter(|_| tick <= time + 1000. && time - tick <= 2000.);
        let update = read_update(tick, observation_owner.is_some());
        if let Some(owner) = observation_owner.filter(|_| update.kinematic) {
            access.receive_observation(owner, update.observation)?;
        }
        if let Some(cadence) = self.cadence {
            access.record_arrival(cadence, id, time)?;
        }
        let accepted = access.receive_pose(peer.motion, update.snapshot, tick, time)?;
        if let Some(cadence) = self.cadence {
            access.receive_cadence(cadence, id, update.cadence)?;
        }
        peer.sequence = Some(sequence);
        if let Some(presentation) = &update.presentation {
            access.receive_presentation(peer.presentation, presentation)?;
        }
        if accepted {
            access.record_sequence(peer.motion, sequence)?;
            peer.received = Some(time);
            peer.reset = update
                .reset
                .map(|at| clock(self.offset.unwrap(), at, time))
                .transpose()?;
            if let Some(progress) = update.progress {
                peer.progress = Some(progress);
            }
        }
        Ok(Some(MotionReceipt {
            id: id.to_owned(),
            sequence,
            accepted,
            received_at: peer.received,
            reset_started_at: peer.reset,
            progress: peer.progress.as_ref(),
            presentation: update.presentation.map(IncomingState::into_wire),
        }))
    }
    pub(super) fn advance_with(
        &mut self,
        time: f64,
        options: FleetAdvance,
        access: &mut impl FnMut(FleetUpdate) -> Result<(), String>,
    ) -> Result<(), String> {
        self.frame_time = time;
        if self.offset.is_none() {
            return Ok(());
        }
        let mut blocked = BTreeSet::new();
        let mut index = 0;
        while index < self.pending.len() {
            let event = self.pending[index].effect();
            let at = event.at_ms;
            if blocked.contains(&event.player_id) || at > time {
                blocked.insert(event.player_id.clone());
                index += 1;
                continue;
            }
            let effect = self.pending.remove(index);
            if self.departed.contains(&effect.effect().player_id) {
                continue;
            }
            match effect {
                QueuedEffect::Magnet(effect) => self.magnets.push(effect),
                QueuedEffect::Map(effect) => self.maps.push(effect),
                QueuedEffect::DeadRacingCrash(effect) => self.dead_racing_crashes.push(effect),
                QueuedEffect::Scale(timed, effect) => {
                    let owner = self.peers[&timed.player_id].scale;
                    access(FleetUpdate::ScaleClock { owner, time: at })?;
                    access(FleetUpdate::ScaleEffect {
                        owner,
                        effect: effect?,
                        time: at,
                    })?;
                }
            }
        }
        for id in &self.order {
            let peer = &self.peers[id];
            let locked = options.locks.get(id).copied().unwrap_or(options.locked);
            access(FleetUpdate::Motion {
                owner: peer.motion,
                locked,
                bypass: options.bypass,
                time,
            })?;
            access(FleetUpdate::ScaleClock {
                owner: peer.scale,
                time,
            })?;
        }
        Ok(())
    }
    fn raw_pose(peer: &Peer, access: &impl Access, pose: &RelayPose) -> Result<WebPose, String> {
        let mut result = WebPose::from_remote(pose, false)?;
        result.visual_scale = Some(motion_coordinates(
            match peer.giant.and_then(|id| access.giant_scale(id)) {
                Some(scale) => scale,
                None => access.visual_scale(peer.scale)?,
            },
        ));
        Ok(result)
    }
    fn pose(
        &self,
        access: &impl Access,
        id: &str,
        display: bool,
    ) -> Result<Option<WebPose>, String> {
        let Some(peer) = self.peers.get(id) else {
            return Ok(None);
        };
        let remote = access.remote(peer.motion)?;
        let rendered = if display {
            remote
                .display_pose()
                .map(|pose| WebPose::from_remote(pose, true))
                .transpose()?
        } else {
            None
        };
        let raw = remote
            .observation_pose()
            .map(|pose| Self::raw_pose(peer, access, &pose))
            .transpose()?;
        Ok(match rendered {
            Some(mut pose) => {
                pose.visual_scale = raw.and_then(|pose| pose.visual_scale);
                Some(pose)
            }
            None => raw,
        })
    }
    fn visible(&self, access: &impl Access, id: &str, time: f64) -> Result<bool, String> {
        let Some(peer) = self.peers.get(id) else {
            return Ok(false);
        };
        let eligible = access.remote(peer.motion)?.eligible();
        let reset = peer.reset.is_none_or(|start| {
            time - start > 2000. || (((time - start).max(0.) as u32) / 100) % 2 == 0
        });
        Ok(
            (eligible || openkart_simulation::app_runtime::number_word(time.trunc()) % 200 >= 100)
                && reset,
        )
    }
    pub(super) fn fresh_rows(
        &self,
        access: &impl Access,
        time: f64,
    ) -> Result<Vec<FreshRow<'_>>, String> {
        let mut out = Vec::new();
        for id in &self.order {
            let peer = &self.peers[id];
            let Some(received) = peer.received else {
                continue;
            };
            if self.departed.contains(id)
                || time - received > 1000.
                || time < received
                || peer.progress.as_ref().is_some_and(Progress::finished)
                || peer.reset.is_some()
            {
                continue;
            }
            let (pose, speed_kmh) = match access.remote(peer.motion)?.observation_pose() {
                Some(raw) => {
                    validate_pose_vector(raw.velocity)?;
                    let speed = core_hypot(raw.velocity) * 3.6;
                    (Some(Self::raw_pose(peer, access, &raw)?), Some(speed))
                }
                None => (None, None),
            };
            out.push(FreshRow {
                id,
                progress: peer.progress.as_ref(),
                pose,
                speed_kmh,
            });
        }
        Ok(out)
    }

    pub(super) fn command<'a>(
        &'a mut self,
        access: &mut impl Access,
        op: u32,
        a: &[f64],
        text: &str,
    ) -> Result<impl Serialize + 'a, String> {
        let time = a.first().copied().unwrap_or(0.);
        match op {
            17 => Ok(FleetReply::CollisionOrder(&self.collision_order)),
            0 => {
                if self.offset.is_some() || !time.is_finite() {
                    return Err(error("Remote fleet clock already bound or released"));
                }
                self.offset = Some(time);
                Ok(FleetReply::Empty)
            }
            1 => {
                let wire = input(text)?;
                let header = MotionHeader::from_wire(&wire);
                self.receive_motion(access, header, time, |tick, observed| {
                    MotionUpdate::from_wire(&wire["payload"], header.sequence, tick, observed)
                })
                .map(FleetReply::Motion)
            }
            2 => {
                let wire = input(text)?;
                let effect = &wire["effect"];
                if let Some(stamp) =
                    self.effect_stamp(EffectFrame::from_wire(&wire, effect), time)?
                {
                    self.pending.push(QueuedEffect::from_wire(stamp, effect));
                }
                Ok(FleetReply::Empty)
            }
            3 => {
                self.advance_with(
                    time,
                    FleetAdvance::from_wire(&input(text)?),
                    &mut |update| access.apply_update(update),
                )?;
                Ok(FleetReply::Empty)
            }
            4 => Ok(FleetReply::Flag(
                self.apply_roster(RosterFrame::from_wire(&input(text)?)),
            )),
            5 => Ok(FleetReply::DrainedEffects(std::mem::take(
                &mut self.magnets,
            ))),
            6 => Ok(FleetReply::DrainedEffects(std::mem::take(&mut self.maps))),
            7 => Ok(FleetReply::EffectQueues(EffectQueues {
                effects: &self.effects,
                giants: &self.giants,
                pending: self.pending.iter().map(QueuedEffect::effect).collect(),
                maps: &self.maps,
                magnets: &self.magnets,
                departed: &self.departed,
            })),
            8 | 19 => self.pose(access, text, op == 19).map(FleetReply::Pose),
            9 => self.fresh_rows(access, time).map(FleetReply::FreshRows),
            10 => {
                let requested = input(text)?;
                let order = requested["order"]
                    .as_array()
                    .ok_or_else(|| error("Missing collision peer order"))?
                    .iter()
                    .filter_map(Value::as_str);
                self.collision_diagnostics(a.get(1).copied(), order, access)
                    .map(FleetReply::CollisionDiagnostics)
            }
            15 => {
                if self.departed.contains(text) {
                    return Ok(FleetReply::Empty);
                }
                let Some(peer) = self.peers.get_mut(text) else {
                    return Ok(FleetReply::Empty);
                };
                let (Some(observation), Some(presentation)) =
                    (peer.observation, peer.observation_presentation)
                else {
                    return Ok(FleetReply::Empty);
                };
                let Some(sample) = access.observation_sample(observation, time)? else {
                    return Ok(FleetReply::Empty);
                };
                let sequence = sample.sequence();
                let changed = peer.observation_sequence != Some(sequence);
                let display = access
                    .observation_display(presentation, changed.then(|| sample.presentation()))?;
                if changed {
                    peer.observation_sequence = Some(sequence);
                }
                validate_pose_vector(sample.position)?;
                let velocity = sample
                    .velocity()
                    .ok_or_else(|| error("Invalid remote motion snapshot"))?;
                if sample.quaternion.iter().any(|value| !value.is_finite()) {
                    return Err(error("Invalid remote motion snapshot"));
                }
                let basis = openkart_simulation::kart_basis::basis(sample.quaternion);
                let web = |[x, y, z]: [f64; 3]| motion_coordinates([x, z, -y]);
                let pose = WebPose {
                    basis: basis_web(basis),
                    position: web(sample.position),
                    velocity: web(velocity),
                    visual_scale: Some(motion_coordinates(access.visual_scale(peer.scale)?)),
                };
                Ok(FleetReply::Observation(ObservationReply {
                    at_ms: sample.time,
                    presentation: display,
                    pose,
                    camera: sample.presentation().camera(),
                }))
            }
            11 => self.visible(access, text, time).map(FleetReply::Flag),
            12 => {
                let peer = self.peers.get(text);
                let start = peer.and_then(|p| p.reset);
                Ok(FleetReply::Flag(start.is_none_or(|start| {
                    time - start > 2000. || (((time - start).max(0.) as u32) / 100) % 2 == 0
                })))
            }
            13 => {
                self.giant_finished = true;
                Ok(FleetReply::Empty)
            }
            14 => {
                let v = input(text)?;
                let player = self.scoped_player(
                    v["roomId"].as_str(),
                    v["raceId"].as_str(),
                    v["playerId"].as_str(),
                );
                let Some(id) = player.filter(|_| !self.giant_finished) else {
                    return Ok(FleetReply::Flag(false));
                };
                let id = id.to_owned();
                let previous = self.giants.get(&id).copied().unwrap_or(0.);
                let seq = v["sequence"].as_f64().unwrap_or(0.);
                if seq <= previous {
                    return Ok(FleetReply::Flag(false));
                }
                let main = v["main"].as_f64().unwrap_or(0.);
                let extra = v["extra"].as_f64().unwrap_or(0.);
                let before_main = a.get(1).copied().unwrap_or(0.);
                let before_extra = a.get(2).copied().unwrap_or(0.);
                let next = (before_main + before_extra + 1.) % 7.;
                let valid = if v["status"] == 1 {
                    main == before_main && extra == before_extra
                } else {
                    main == next.min(4.) && extra == (next - 4.).max(0.)
                };
                if seq != previous + 1. || !valid {
                    return Err(error("Missing or invalid giant state sequence"));
                }
                self.giants.insert(id, seq);
                Ok(FleetReply::Flag(true))
            }
            _ => Err(error("Invalid remote fleet operation")),
        }
    }
}
fn core_hypot(v: [f64; 3]) -> f64 {
    openkart_simulation::app_runtime::hypot3(v)
}
// Optimization note (remote-fleet-snapshots): reliable queues, scope, sequence and remote
// frame scheduling remain resident; host callbacks receive owned observations.
// Borrowed view/batched presentation gains NOT_MEASURED; prove per-player barriers,
// departures, short-packet progress retention, locks/errors and CPU/GPU A/B first.

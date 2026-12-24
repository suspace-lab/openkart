//! Replay and network state shares the renderer App and its lifecycle.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::ecs::{
    system::{SystemParam, SystemState},
    world::WorldId,
};
use bevy::prelude::*;
use openkart_rules::item_presentation::ItemPoseRow;
use serde_json::{json, Value};
use std::collections::BTreeMap;
mod cadence;
mod codec;
mod control;
mod display;
use display::{ActorDisplay, MotionDisplay};
mod event_wire;
mod events;
mod fleet;
pub(crate) mod io;
mod live;
pub(crate) mod local;
mod observation;
use observation::Observation;
mod peer;
mod policy;
mod rank;
pub(crate) use rank::{MagnetRankRow, RankCapture, RankFinishes, RankProgress, RankSample};
mod remote;
mod routes;
mod scale;
mod sender;
pub(crate) use events::FleetAdvance;
pub use fleet::{initialize as initialize_fleets, FleetFrame, ReplayParams};

mod client;
use openkart_replay::{error, ghost, input, krdata, ksv, timeline, Answer};
pub(crate) fn number(v: &Value, k: &str) -> Result<f64, String> {
    v[k].as_f64().ok_or_else(|| error("Invalid numeric field"))
}
pub(crate) fn newer(a: f64, b: f64) -> bool {
    let d = (a as u32).wrapping_sub(b as u32);
    d > 0 && d < 2147483648
}
pub(crate) fn safe(v: f64) -> bool {
    v.is_finite() && v.fract() == 0. && v.abs() <= 9007199254740991.
}
#[derive(Resource, Default)]
pub(in crate::replay) struct Owners {
    pub(super) next: u32,
    pub(super) entries: BTreeMap<u32, Owner>,
    pub(super) links: BTreeMap<u32, NativeLink>,
    pub(super) sources: BTreeMap<u32, SourceLink>,
}
#[derive(Clone, Copy)]
pub(in crate::replay) struct SourceLink {
    pub(super) timeline: u32,
    pub(super) lead: f64,
}
#[derive(Clone, Copy)]
pub(in crate::replay) struct NativeLink {
    pub(super) scale: u32,
    pub(super) giant: Option<u32>,
    pub(super) presentation: u32,
}
pub(in crate::replay) enum Owner {
    Clock(Clock),
    Ghost(ghost::Ghost),
    Observation(Observation),
    Server(Server),
    MotionClock(f64),
    Remote(remote::Remote),
    Codec(codec::Codec),
    Timeline(timeline::Timeline),
    Ksv,
    Control(control::Control),
    Cadence(cadence::Cadence),
    Routes(RouteHandle),
    Scale(scale::Scale),
    Events(FleetHandle),
    Rank(rank::Rank),
    Live(live::Live),
    Policy(IoHandle),
    Sender(IoHandle),
    Peer(peer::Peers),
    Client(client::Client),
}
#[derive(Clone, Copy)]
pub(in crate::replay) struct FleetHandle {
    pub(super) entity: Entity,
    pub(super) world: WorldId,
}
#[derive(Component)]
pub(in crate::replay) struct FleetState {
    pub(super) id: u32,
    pub(super) world: WorldId,
    pub(super) events: events::Events,
}
#[derive(Clone, Copy)]
pub(in crate::replay) struct RouteHandle {
    pub(super) entity: Entity,
    pub(super) world: WorldId,
    pub(super) actor: u32,
    pub(super) session: u32,
}
#[derive(Component)]
pub(in crate::replay) struct RouteState {
    pub(super) id: u32,
    pub(super) world: WorldId,
    pub(super) route: routes::Routes,
}

#[derive(Clone, Copy)]
pub(in crate::replay) struct IoHandle {
    pub(super) entity: Entity,
    pub(super) world: WorldId,
}
#[derive(Component)]
pub(in crate::replay) struct PolicyState {
    pub(super) id: u32,
    pub(super) world: WorldId,
    pub(super) policy: policy::Policy,
}
#[derive(Component)]
pub(in crate::replay) struct SenderState {
    pub(super) id: u32,
    pub(super) world: WorldId,
    pub(super) sender: sender::Sender,
}

pub(super) struct Clock {
    duration: f64,
    position: f64,
    anchor: f64,
    stopped: bool,
    speed: f64,
    revision: u32,
}
impl Clock {
    fn read(&mut self, time: f64) -> f64 {
        if !self.stopped {
            self.position = self
                .duration
                .min(self.position + (time - self.anchor).max(0.) * self.speed);
        }
        self.anchor = time;
        if self.position == self.duration {
            self.stopped = true;
        }
        self.position
    }
    fn command(&mut self, op: u32, a: &[f64]) -> Answer {
        let time = *a
            .first()
            .ok_or_else(|| error("Missing replay clock time"))?;
        match op {
            0 => {
                self.read(time);
            }
            1 => {
                self.read(time);
                self.stopped = true;
            }
            2 => {
                let rate = *a
                    .get(1)
                    .ok_or_else(|| error("Unsupported playback speed"))?;
                if ![0.25, 0.5, 1.].contains(&rate) {
                    return Err(error("Unsupported playback speed"));
                }
                self.read(time);
                self.speed = rate;
                self.stopped = self.position == self.duration;
            }
            3 => {
                let position = *a.get(1).ok_or_else(|| error("Invalid playback position"))?;
                if !position.is_finite() {
                    return Err(error("Invalid playback position"));
                }
                self.position = position.max(0.).min(self.duration);
                self.anchor = time;
                self.revision = self.revision.wrapping_add(1);
            }
            _ => return Err(error("Invalid replay clock operation")),
        };
        Ok(
            json!({"position":self.position,"anchor":self.anchor,"stopped":self.stopped,"speed":self.speed,"revision":self.revision}),
        )
    }
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerSample {
    offset_ms: f64,
    round_trip_ms: f64,
    sampled_at: f64,
}

#[derive(Default)]
pub(super) struct Server {
    samples: Vec<ServerSample>,
}
impl Server {
    fn command(&mut self, op: u32, a: &[f64]) -> Answer {
        match op {
            0 => {
                if a.len() != 3 {
                    return Err(error("Invalid server clock sample"));
                }
                let (sent, tick, received) = (a[0], a[1], a[2]);
                if a.iter().any(|v| !v.is_finite() || *v < 0.)
                    || received < sent
                    || received - sent > 10000.
                    || received
                        < self
                            .samples
                            .last()
                            .map(|sample| sample.sampled_at)
                            .unwrap_or(0.)
                {
                    return Ok(json!(false));
                }
                self.samples
                    .retain(|sample| received - sample.sampled_at <= 30000.);
                self.samples.push(ServerSample {
                    offset_ms: tick - (sent + received) / 2.,
                    round_trip_ms: received - sent,
                    sampled_at: received,
                });
                if self.samples.len() > 8 {
                    self.samples.remove(0);
                }
                Ok(json!(true))
            }
            1 => {
                let now = a.first().copied().unwrap_or(f64::NAN);
                if !now.is_finite() || now < 0. {
                    return Ok(Value::Null);
                }
                let mut best: Option<&ServerSample> = None;
                for sample in &self.samples {
                    if now >= sample.sampled_at
                        && now - sample.sampled_at <= 30000.
                        && best
                            .is_none_or(|previous| sample.round_trip_ms <= previous.round_trip_ms)
                    {
                        best = Some(sample);
                    }
                }
                Ok(json!(best))
            }
            2 => {
                self.samples.clear();
                Ok(Value::Null)
            }
            3 => Ok(json!(self.samples)),
            _ => Err(error("Invalid server clock operation")),
        }
    }
}

pub fn create(world: &mut World, kind: u32, a: &[f64], text: &str) -> Result<u32, RuntimeError> {
    let route_actor = if kind == 12 {
        Some(
            (8..128u32)
                .find(|actor| {
                    !world.get_resource::<Owners>().is_some_and(|owners| {
                        owners
                            .entries
                            .values()
                            .any(|v| matches!(v,Owner::Routes(r)if r.actor==*actor))
                    })
                })
                .ok_or_else(|| {
                    RuntimeError::message("Native replay route actor capacity exceeded")
                })?,
        )
    } else {
        None
    };
    let mut pending_fleet = None;
    let mut pending_route = None;
    let mut pending_policy = None;
    let mut pending_sender = None;
    let owner = match kind {
        1 => {
            if a.len() != 2 || !a[0].is_finite() || a[0] <= 0. {
                return Err(RuntimeError::message("Invalid replay duration"));
            }
            Owner::Clock(Clock {
                duration: a[0],
                anchor: a[1],
                position: 0.,
                stopped: true,
                speed: 1.,
                revision: 0,
            })
        }
        2 => Owner::Ghost(ghost::Ghost::new(a).map_err(|e| RuntimeError::message(&e))?),
        3 => Owner::Observation(Observation::default()),
        4 => Owner::Server(Server::default()),
        5 => {
            if a.len() != 1 || !a[0].is_finite() {
                return Err(RuntimeError::message("Invalid motion clock mapping"));
            }
            Owner::MotionClock(a[0])
        }
        6 => Owner::Remote(remote::Remote::new(a).map_err(|e| RuntimeError::message(&e))?),
        7 => Owner::Codec(codec::Codec::new(text).map_err(|e| RuntimeError::message(&e))?),
        8 => Owner::Timeline(timeline::Timeline::new(text).map_err(|e| RuntimeError::message(&e))?),
        11 => Owner::Cadence(cadence::Cadence::new(text).map_err(|e| RuntimeError::message(&e))?),
        12 => {
            let route = routes::Routes::new(world, route_actor.unwrap(), a, text)
                .map_err(|e| RuntimeError::message(&e))?;
            let (session, actor) = route.binding();
            pending_route = Some(route);
            Owner::Routes(RouteHandle {
                entity: Entity::PLACEHOLDER,
                world: world.id(),
                actor,
                session,
            })
        }
        14 => Owner::Scale(scale::Scale::new(a.first().copied().unwrap_or(1.))),
        15 => Owner::Rank(rank::Rank::new(a, text).map_err(|e| RuntimeError::message(&e))?),
        16 => Owner::Live(live::Live::new(text).map_err(|e| RuntimeError::message(&e))?),
        17 => {
            pending_policy =
                Some(policy::Policy::new(text).map_err(|e| RuntimeError::message(&e))?);
            Owner::Policy(IoHandle {
                entity: Entity::PLACEHOLDER,
                world: world.id(),
            })
        }
        20 => Owner::Client(client::Client::new(text).map_err(|e| RuntimeError::message(&e))?),
        19 => Owner::Peer(peer::Peers::new()),
        18 => {
            pending_sender =
                Some(sender::Sender::new(world, text).map_err(|e| RuntimeError::message(&e))?);
            Owner::Sender(IoHandle {
                entity: Entity::PLACEHOLDER,
                world: world.id(),
            })
        }
        13 => {
            pending_fleet = Some(events::Events::new(text).map_err(|e| RuntimeError::message(&e))?);
            Owner::Events(FleetHandle {
                entity: Entity::PLACEHOLDER,
                world: world.id(),
            })
        }
        9 => Owner::Ksv,
        10 => {
            Owner::Control(control::Control::new(a, text).map_err(|e| RuntimeError::message(&e))?)
        }
        _ => {
            let _ = text;
            return Err(RuntimeError::message("Invalid replay/network owner kind"));
        }
    };
    if !world.contains_resource::<Owners>() {
        world.insert_resource(Owners::default());
    }
    let mut owners = world.resource_mut::<Owners>();
    owners.next = owners
        .next
        .checked_add(1)
        .filter(|id| *id < 0x80000000)
        .ok_or_else(|| RuntimeError::message("Replay/network handle budget"))?;
    let id = owners.next;
    if let Some(events) = pending_fleet.as_ref() {
        for peer in events.peers() {
            if !matches!(owners.entries.get(&peer.motion), Some(Owner::Remote(_)))
                || !matches!(owners.entries.get(&peer.scale), Some(Owner::Scale(_)))
                || !matches!(
                    owners.entries.get(&peer.presentation),
                    Some(Owner::Control(_))
                )
                || peer.observation.is_some_and(|id| {
                    !matches!(owners.entries.get(&id), Some(Owner::Observation(_)))
                })
            {
                return Err(RuntimeError::message("Foreign resident remote owner"));
            }
        }
        for peer in events.peers() {
            owners.links.insert(
                peer.motion,
                NativeLink {
                    scale: peer.scale,
                    giant: peer.giant,
                    presentation: peer.presentation,
                },
            );
            if let Some(observation) = peer.observation {
                if let Some(presentation) = peer.observation_presentation {
                    owners.links.insert(
                        observation,
                        NativeLink {
                            scale: peer.scale,
                            giant: None,
                            presentation,
                        },
                    );
                }
            }
        }
    }
    drop(owners);
    let owner = if let Some(events) = pending_fleet {
        let identity = world.id();
        let entity = world
            .spawn(FleetState {
                id,
                world: identity,
                events,
            })
            .id();
        Owner::Events(FleetHandle {
            entity,
            world: identity,
        })
    } else if let Some(route) = pending_route {
        let identity = world.id();
        let (session, actor) = route.binding();
        let entity = world
            .spawn(RouteState {
                id,
                world: identity,
                route,
            })
            .id();
        Owner::Routes(RouteHandle {
            entity,
            world: identity,
            actor,
            session,
        })
    } else if let Some(policy) = pending_policy {
        let identity = world.id();
        let entity = world
            .spawn(PolicyState {
                id,
                world: identity,
                policy,
            })
            .id();
        Owner::Policy(IoHandle {
            entity,
            world: identity,
        })
    } else if let Some(sender) = pending_sender {
        let identity = world.id();
        let entity = world
            .spawn(SenderState {
                id,
                world: identity,
                sender,
            })
            .id();
        Owner::Sender(IoHandle {
            entity,
            world: identity,
        })
    } else {
        owner
    };
    world.resource_mut::<Owners>().entries.insert(id, owner);
    Ok(id)
}
pub fn command(
    world: &mut World,
    id: u32,
    op: u32,
    a: &[f64],
    text: &str,
) -> Result<String, RuntimeError> {
    if (7..=10).contains(&op)
        && world
            .get_resource::<Owners>()
            .is_some_and(|owners| matches!(owners.entries.get(&id), Some(Owner::Ghost(_))))
    {
        let mut owners = world.resource_mut::<Owners>();
        if op == 7 {
            if a.len() != 2
                || !matches!(owners.entries.get(&(a[0] as u32)), Some(Owner::Timeline(_)))
            {
                return Err(RuntimeError::message(
                    "Replay source requires same-App timeline",
                ));
            }
            owners.sources.insert(
                id,
                SourceLink {
                    timeline: a[0] as u32,
                    lead: a[1],
                },
            );
            return Ok("null".to_owned());
        }
        let link = owners
            .sources
            .get(&id)
            .copied()
            .ok_or_else(|| RuntimeError::message("Missing resident replay source binding"))?;
        if op == 10 {
            let Some(Owner::Ghost(ghost)) = owners.entries.get(&id) else {
                unreachable!()
            };
            return serde_json::to_string(&ghost.source_stamps(link.lead))
                .map_err(|_| RuntimeError::message("Replay source stamp output error"));
        }
        let time = a
            .first()
            .copied()
            .ok_or_else(|| RuntimeError::message("Invalid replay sample"))?;
        let mut pair = None;
        let mut sample = {
            let Some(Owner::Ghost(ghost)) = owners.entries.get_mut(&id) else {
                unreachable!()
            };
            if op == 9 {
                let local = (time - link.lead).max(0.);
                let before = ((time - 100.).max(0.) - link.lead).max(0.);
                pair = Some(
                    ghost
                        .command(
                            3,
                            &[local, before, time.min(100.) / 1000., time, link.lead],
                            text,
                        )
                        .map_err(|s| RuntimeError::message(&s))?,
                );
            }
            ghost
                .source_sample(time, link.lead, text, op == 9 || a.get(1) == Some(&1.))
                .map_err(|s| RuntimeError::message(&s))?
        };
        let Some(Owner::Timeline(timeline)) = owners.entries.get(&link.timeline) else {
            return Err(RuntimeError::message("Released resident replay timeline"));
        };
        let frame = timeline
            .sample(time - link.lead)
            .map_err(|s| RuntimeError::message(&s))?;
        if let Some(mask) = frame.input_mask {
            sample["inputMask"] = json!(mask);
        }
        if let Some(mut telemetry) = frame.telemetry {
            telemetry.time_ms += link.lead;
            sample["telemetry"] = json!(telemetry);
        }
        let value = if let Some(pair) = pair {
            json!({"sample":sample,"body":pair["body"],"speedKmh":pair["speedKmh"]})
        } else {
            sample
        };
        return serde_json::to_string(&value)
            .map_err(|_| RuntimeError::message("Replay source output error"));
    }
    if world
        .get_resource::<Owners>()
        .is_some_and(|owners| matches!(owners.entries.get(&id), Some(Owner::Events(_))))
    {
        let giants = fleet::giant_scales(world, id);
        let value = if op == 18 {
            fleet::with_routes(world, |params, kernel| {
                params.presentation(id, a, text, kernel)
            })?
        } else {
            fleet::with_params(world, |params| params.command(id, op, a, text, &giants))?
        };
        return serde_json::to_string(&value)
            .map_err(|_| RuntimeError::message("Remote fleet output error"));
    }
    if world
        .get_resource::<Owners>()
        .is_some_and(|owners| matches!(owners.entries.get(&id), Some(Owner::Routes(_))))
    {
        let value = fleet::with_routes(world, |params, kernel| {
            params.route_command(id, op, a, text, kernel)
        })?;
        return serde_json::to_string(&value)
            .map_err(|_| RuntimeError::message("Native replay route output error"));
    }
    if world.get_resource::<Owners>().is_some_and(|owners| {
        matches!(
            owners.entries.get(&id),
            Some(Owner::Policy(_) | Owner::Sender(_))
        )
    }) {
        let policy = world
            .resource::<Owners>()
            .entries
            .get(&id)
            .is_some_and(|owner| matches!(owner, Owner::Policy(_)));
        let value = io::with_params(world, |replay, drivers, modes, kernel| {
            replay.network_command(id, op, a, text, drivers, modes, kernel)
        })?;
        return serde_json::to_string(&value).map_err(|_| {
            RuntimeError::message(if policy {
                "Race network policy output error"
            } else {
                "Outgoing motion output error"
            })
        });
    }
    let mut owners = world
        .get_resource_mut::<Owners>()
        .ok_or_else(|| RuntimeError::message("Missing replay/network owner"))?;
    let owner = owners
        .entries
        .get_mut(&id)
        .ok_or_else(|| RuntimeError::message("Released replay/network owner"))?;
    let value = match owner {
        Owner::Clock(v) => v.command(op, a),
        Owner::Ghost(v) => v.command(op, a, text),
        Owner::Observation(v) => v.command(op, a, text),
        Owner::Server(v) => v.command(op, a),
        Owner::Remote(v) => v.command(op, a, text),
        Owner::Codec(v) => v.command(op, a, text),
        Owner::Timeline(v) => v.command(op, a, text),
        Owner::Ksv => ksv_command(op, a, text),
        Owner::Control(v) => v.command(op, a, text),
        Owner::Cadence(v) => v.command(op, a, text),
        Owner::Routes(_) => Err(error("Native replay route access rejected")),
        Owner::Scale(v) => scale::command(v, op, a, text),
        Owner::Rank(v) => v.command(op, a, text),
        Owner::Live(v) => v.command(op, a, text),
        Owner::Policy(_) => Err(error("Race network policy access rejected")),
        Owner::Sender(_) => Err(error("Outgoing motion access rejected")),
        Owner::Peer(v) => v.command(op, a, text),
        Owner::Client(v) => v.command(op, a, text),
        Owner::Events(_) => Err(error("Remote fleet access rejected")),
        Owner::MotionClock(offset) => motion_clock_command(*offset, op, a),
    }
    .map_err(|e| RuntimeError::message(&e))?;
    serde_json::to_string(&value).map_err(|_| RuntimeError::message("Replay/network output error"))
}
pub(crate) fn ksv_command(op: u32, words: &[f64], text: &str) -> Answer {
    if op >= 4 {
        krdata::command(op, words, crate::canonical_zlib::compress)
    } else {
        ksv::command(op, words, text)
    }
}
pub(crate) fn rank_utility(op: u32, config: &str, text: &str) -> Answer {
    match op {
        0 => rank::utility(&input(config)?, 0, &[], text),
        1 => rank::live_samples(&input(text)?),
        _ => Err(error("Invalid stateless ranking operation")),
    }
}
pub(crate) fn motion_identities(bytes: &[u8]) -> Answer {
    codec::identities(bytes)
}
pub(crate) fn motion_decode(bytes: &[u8], header_only: bool) -> Value {
    let Some(packet) = codec::decode_packet(bytes) else {
        return Value::Null;
    };
    if header_only {
        json!(packet.header)
    } else {
        json!(packet)
    }
}
pub(crate) fn fleet_receive_bytes(
    world: &mut World,
    id: u32,
    time: f64,
    bytes: &[u8],
) -> Result<Value, RuntimeError> {
    let Some(packet) = codec::decode_packet(bytes) else {
        return Ok(Value::Null);
    };
    fleet::with_params(world, |params| params.receive(id, time, &packet))
}
pub(super) fn is_motion_clock(world: &World, id: u32) -> bool {
    world
        .get_resource::<Owners>()
        .is_some_and(|owners| matches!(owners.entries.get(&id), Some(Owner::MotionClock(_))))
}

fn motion_tick(offset: f64, value: f64) -> Result<u32, String> {
    let tick = (value + offset).trunc();
    if !value.is_finite() || value < 0. || !safe(tick) || tick < 0. {
        Err(error("Invalid motion clock"))
    } else {
        Ok((tick % 4294967296.) as u32)
    }
}

fn motion_clock_command(offset: f64, op: u32, a: &[f64]) -> Answer {
    let time = a.get(1).copied().unwrap_or(0.);
    let value = a.first().copied().unwrap_or(f64::NAN);
    if op == 0 {
        motion_tick(offset, value).map(|tick| json!(tick))
    } else if op == 1 {
        if !safe(value) || !(0. ..=4294967295.).contains(&value) || !time.is_finite() || time < 0. {
            Err(error("Invalid motion clock"))
        } else {
            let cycles = ((time + offset - value) / 4294967296. + 0.5).floor();
            let local = (value + cycles * 4294967296. - offset).trunc();
            if !safe(local) {
                Err(error("Invalid expanded motion clock"))
            } else {
                Ok(json!(local))
            }
        }
    } else {
        Err(error("Invalid motion clock operation"))
    }
}
pub fn remove(world: &mut World, id: u32) -> bool {
    let Some(mut owners) = world.get_resource_mut::<Owners>() else {
        return false;
    };
    let Some(owner) = owners.entries.remove(&id) else {
        return false;
    };
    owners.links.remove(&id);
    owners.sources.remove(&id);
    owners.sources.retain(|_, link| link.timeline != id);
    let io = match &owner {
        Owner::Policy(handle) | Owner::Sender(handle) => Some(*handle),
        _ => None,
    };
    let route = if let Owner::Routes(handle) = &owner {
        Some(*handle)
    } else {
        None
    };
    let fleet = if let Owner::Events(handle) = owner {
        Some(handle)
    } else {
        None
    };
    drop(owners);
    if let Some(handle) = io {
        if handle.world == world.id() {
            world.despawn(handle.entity);
        }
    }
    if let Some(handle) = route {
        if handle.world == world.id() {
            world.despawn(handle.entity);
        }
    }
    if let Some(handle) = fleet {
        let peers = world
            .get::<FleetState>(handle.entity)
            .filter(|state| state.id == id && state.world == world.id())
            .map(|state| {
                state
                    .events
                    .peers()
                    .map(|peer| (peer.motion, peer.observation))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut owners = world.resource_mut::<Owners>();
        for (motion, observation) in peers {
            owners.links.remove(&motion);
            if let Some(observation) = observation {
                owners.links.remove(&observation);
            }
        }
        drop(owners);
        if handle.world == world.id() {
            world.despawn(handle.entity);
        }
    }
    true
}
// Optimization note (replay-network-residency): same-App owners retain authoritative
// clocks, sample history and integration. JSON snapshots preserve optional fields;
// batching/render handles have gains NOT_MEASURED. Verify independent bytes/errors,
// live ordering, seek/reset/release and CPU/full-frame GPU A/B before changing ABI.

/// Client coordinates; basis columns are right, back, up, matching actor_camera.
pub fn pose(world: &World, id: u32) -> Option<([f64; 3], [[f64; 3]; 3])> {
    let owners = world.get_resource::<Owners>()?;
    match owners.entries.get(&id)? {
        Owner::Ghost(v) => v.pose(),
        Owner::Remote(v) => v.pose(),
        Owner::Observation(v) => v.pose(),
        _ => None,
    }
}

pub fn stats(world: &World) -> Vec<f64> {
    let Some(owners) = world.get_resource::<Owners>() else {
        return vec![0.; 21];
    };
    let mut out = vec![0.; 21];
    for owner in owners.entries.values() {
        out[0] += 1.;
        out[match owner {
            Owner::Clock(_) => 1,
            Owner::Ghost(_) => 2,
            Owner::Observation(_) => 3,
            Owner::Server(_) => 4,
            Owner::MotionClock(_) => 5,
            Owner::Remote(_) => 6,
            Owner::Codec(_) => 7,
            Owner::Timeline(_) => 8,
            Owner::Ksv => 9,
            Owner::Control(_) => 10,
            Owner::Cadence(_) => 11,
            Owner::Routes(_) => 12,
            Owner::Scale(_) => 14,
            Owner::Events(_) => 13,
            Owner::Rank(_) => 15,
            Owner::Live(_) => 16,
            Owner::Policy(_) => 17,
            Owner::Sender(_) => 18,
            Owner::Peer(_) => 19,
            Owner::Client(_) => 20,
        }] += 1.;
    }
    out
}

/// Client-space body pose/velocity cached by the display sample; never resamples.
#[cfg(test)]
pub fn camera_sample(
    world: &World,
    id: u32,
    time: f64,
) -> Option<([f64; 3], [[f64; 3]; 3], [f64; 3])> {
    let owners = world.get_resource::<Owners>()?;
    camera_sample_entries(owners, id, time)
}
#[derive(SystemParam)]
pub(crate) struct ReplayReadParams<'w> {
    owners: Option<Res<'w, Owners>>,
}
pub(crate) type CameraParams<'w> = ReplayReadParams<'w>;
#[derive(SystemParam)]
pub(crate) struct ReplayRouteReadParams<'w, 's> {
    owners: Option<Res<'w, Owners>>,
    routes: Query<'w, 's, &'static RouteState>,
}
impl ReplayRouteReadParams<'_, '_> {
    pub(crate) fn environment(
        &self,
        session: u32,
        id: u32,
        time: u32,
    ) -> Option<openkart_simulation::race_driver::RoutePresentation> {
        let Owner::Routes(handle) = self.owners.as_deref()?.entries.get(&id)? else {
            return None;
        };
        let state = self.routes.get(handle.entity).ok()?;
        if handle.session != session || state.id != id || state.world != handle.world {
            return None;
        }
        state.route.environment_at(f64::from(time))
    }
}

pub(crate) fn validate_environment_route(
    world: &World,
    session: u32,
    id: u32,
) -> Result<(), RuntimeError> {
    let owner = world
        .get_resource::<Owners>()
        .and_then(|owners| owners.entries.get(&id));
    if matches!(owner, Some(Owner::Routes(handle)) if handle.session == session
        && handle.world == world.id() && world.get::<RouteState>(handle.entity).is_some_and(|state| state.id == id))
    {
        Ok(())
    } else {
        Err(RuntimeError::message(
            "Stale or foreign observed weather route",
        ))
    }
}
impl ReplayReadParams<'_> {
    pub(crate) fn actor_pose(
        &self,
        id: u32,
        modes: &crate::race_modes::ModeParams<'_, '_>,
        drivers: &crate::race_lifecycle::DriverParams<'_, '_>,
    ) -> Option<ActorPose> {
        actor_pose_entries(self.owners.as_deref()?, id, |id| {
            modes.giant_scale_with_driver(id, drivers)
        })
    }
    pub(crate) fn sample(&self, id: u32, time: f64) -> Option<([f64; 3], [[f64; 3]; 3], [f64; 3])> {
        camera_sample_entries(self.owners.as_deref()?, id, time)
    }
}
fn camera_sample_entries(
    owners: &Owners,
    id: u32,
    time: f64,
) -> Option<([f64; 3], [[f64; 3]; 3], [f64; 3])> {
    match owners.entries.get(&id)? {
        Owner::Ghost(v) => v.camera(time),
        Owner::Remote(v) => v.camera(),
        Owner::Observation(v) => v.camera(time),
        _ => None,
    }
}
#[derive(SystemParam)]
pub(crate) struct MutableReplayPresentationParams<'w> {
    owners: Option<ResMut<'w, Owners>>,
}
impl MutableReplayPresentationParams<'_> {
    pub(crate) fn actor_pose(
        &self,
        id: u32,
        modes: &crate::race_modes::ModeParams<'_, '_>,
        drivers: &crate::race_lifecycle::DriverParams<'_, '_>,
    ) -> Option<ActorPose> {
        actor_pose_entries(self.owners.as_deref()?, id, |id| {
            modes.giant_scale_with_driver(id, drivers)
        })
    }
    pub(crate) fn actor_input_mode(
        &mut self,
        id: u32,
        _time: u32,
        recorded: bool,
        modes: &crate::race_modes::ModeParams<'_, '_>,
        drivers: &crate::race_lifecycle::DriverParams<'_, '_>,
    ) -> Option<[f64; 64]> {
        actor_input_entries(self.owners.as_deref_mut()?, id, recorded, |id| {
            modes.giant_scale_with_driver(id, drivers)
        })
    }
    pub(crate) fn apply_actor_affect(
        &self,
        id: u32,
        input: &mut [f64; 64],
        affect: [f64; 16],
        modes: &crate::race_modes::ModeParams<'_, '_>,
        drivers: &crate::race_lifecycle::DriverParams<'_, '_>,
    ) -> Option<()> {
        let pose = self.actor_pose(id, modes, drivers)?;
        apply_pose_affect(&pose, input, affect);
        Some(())
    }
}

pub struct ActorPose {
    pub position: [f64; 3],
    pub basis: [[f64; 3]; 3],
    pub velocity: [f64; 3],
    pub status: u32,
    pub(crate) display: ActorDisplay,
    pub visual_scale: [f64; 3],
}
#[cfg(test)]
pub fn actor_pose(world: &World, id: u32) -> Option<ActorPose> {
    let owners = world.get_resource::<Owners>()?;
    actor_pose_entries(owners, id, |giant| {
        crate::race_modes::giant_scale(world, giant)
    })
}
fn actor_pose_entries(
    owners: &Owners,
    id: u32,
    giant_scale: impl Fn(u32) -> Option<[f64; 3]>,
) -> Option<ActorPose> {
    match owners.entries.get(&id)? {
        Owner::Ghost(v) => {
            let (position, basis, velocity, status, _time) = v.actor()?;
            Some(ActorPose {
                position,
                basis,
                velocity,
                status,
                display: v
                    .recorded_presentation()
                    .map(|presentation| ActorDisplay {
                        motion: MotionDisplay {
                            booster_state: Some(f64::from(presentation.booster_state)),
                            instant_acceleration: Some(presentation.instant_acceleration),
                            ..Default::default()
                        },
                        animation: display::AnimationDisplay {
                            physics_state: Some(f64::from(presentation.booster_state)),
                            display_speed: display::finite(presentation.speed_kmh),
                            ..Default::default()
                        },
                        ..Default::default()
                    })
                    .unwrap_or_default(),
                visual_scale: [1.; 3],
            })
        }
        Owner::Observation(v) => {
            let (position, basis, velocity) = v.camera(v.sample_time?)?;
            let display = v.actor_display()?;
            let scale = owners
                .links
                .get(&id)
                .and_then(|link| match owners.entries.get(&link.scale) {
                    Some(Owner::Scale(v)) => Some(v.visual()),
                    _ => None,
                })
                .unwrap_or([1.; 3]);
            // Retain the original fallible sample-time guard even though the
            // cached output no longer stores a second copy of this value.
            let _ = v.sample_time?;
            Some(ActorPose {
                position,
                basis,
                velocity,
                status: 0,
                display,
                visual_scale: scale,
            })
        }
        Owner::Remote(v) => {
            let (position, basis, velocity) = v.camera()?;
            let snapshot = v.snapshot();
            let display = owners
                .links
                .get(&id)
                .and_then(|link| match owners.entries.get(&link.presentation) {
                    Some(Owner::Control(v)) => v.incoming(),
                    _ => None,
                })
                .or_else(|| {
                    snapshot
                        .and_then(|snapshot| snapshot.presentation.as_ref())
                        .and_then(Option::as_ref)
                        .map(|value| value.display())
                })
                .unwrap_or_default();
            let linked = owners.links.get(&id).and_then(|link| {
                link.giant.and_then(&giant_scale).or_else(|| {
                    match owners.entries.get(&link.scale) {
                        Some(Owner::Scale(v)) => Some(v.visual()),
                        _ => None,
                    }
                })
            });
            let visual_scale = linked.unwrap_or_else(|| {
                snapshot
                    .and_then(|snapshot| snapshot.visual_scale.as_ref())
                    .map(|scale| {
                        [
                            scale.x.unwrap_or(1.),
                            scale.y.unwrap_or(1.),
                            scale.z.unwrap_or(1.),
                        ]
                    })
                    .unwrap_or([1.; 3])
            });
            Some(ActorPose {
                position,
                basis,
                velocity,
                status: 0,
                display,
                visual_scale,
            })
        }
        _ => None,
    }
}
pub struct ViewMotion {
    pub forward_speed: f64,
    pub raw_steer: f64,
    pub display_speed: f64,
    pub velocity: [f64; 3],
}
pub struct FleetCollision {
    pub id: String,
    pub position: [f64; 3],
    pub basis_rows: [[f64; 3]; 3],
    pub velocity: [f64; 3],
    pub angular_velocity: [f64; 3],
    pub scale_x: f64,
    pub scale_y: f64,
    pub contact_scale: f64,
    pub mass: f64,
    pub half_width: f64,
    pub half_length: f64,
    pub giant: Option<u32>,
}
pub(crate) fn fleet_magnet_rows(
    world: &mut World,
    id: u32,
    time: f64,
) -> Result<Vec<MagnetRankRow>, RuntimeError> {
    fleet::with_params(world, |params| params.magnet_rows(id, time))
}
/// Course position and basis from the resident motion owners without ticking.
pub fn fleet_item_poses(world: &World, id: u32) -> Vec<ItemPoseRow> {
    let Some(owners) = world.get_resource::<Owners>() else {
        return Vec::new();
    };
    let Some(fleet) = fleet::state(world, id) else {
        return Vec::new();
    };
    fleet
        .events
        .pose_handles()
        .into_iter()
        .filter_map(|(id, handle)| {
            let Owner::Remote(motion) = owners.entries.get(&handle)? else {
                return None;
            };
            let (position, basis) = motion.pose()?;
            Some((id, position, basis))
        })
        .collect()
}
fn view_motion_entries(owners: &mut Owners, id: u32) -> Option<ViewMotion> {
    match owners.entries.get_mut(&id)? {
        Owner::Ghost(v) => {
            let s = v.view_motion()?;
            Some(ViewMotion {
                forward_speed: s.forward_speed,
                raw_steer: s.raw_steer,
                display_speed: s.display_speed,
                velocity: s.velocity,
            })
        }
        Owner::Remote(v) => {
            let (_, _, velocity) = v.camera()?;
            let p = v
                .snapshot()
                .and_then(|snapshot| snapshot.presentation.as_ref())
                .and_then(Option::as_ref);
            Some(ViewMotion {
                forward_speed: p
                    .and_then(|presentation| presentation.forward_speed)
                    .unwrap_or(0.),
                raw_steer: p
                    .and_then(|presentation| presentation.raw_steer)
                    .unwrap_or(0.),
                display_speed: p
                    .and_then(|presentation| presentation.animation.as_ref())
                    .and_then(|animation| animation.display_speed_kmh)
                    .unwrap_or(0.),
                velocity: [velocity[0], velocity[2], -velocity[1]],
            })
        }
        Owner::Observation(v) => {
            let (_, _, velocity) = v.camera(v.sample_time?)?;
            let [forward_speed, raw_steer, display_speed] = v.view_details()?;
            Some(ViewMotion {
                forward_speed,
                raw_steer,
                display_speed,
                velocity: [velocity[0], velocity[2], -velocity[1]],
            })
        }
        _ => None,
    }
}

pub(in crate::replay) fn dependency_command(
    entries: &mut BTreeMap<u32, Owner>,
    id: u32,
    op: u32,
    a: &[f64],
    text: &str,
) -> Answer {
    match entries
        .get_mut(&id)
        .ok_or_else(|| error("Released resident remote owner"))?
    {
        Owner::MotionClock(offset) => motion_clock_command(*offset, op, a),
        Owner::Remote(v) => v.command(op, a, text),
        Owner::Scale(v) => scale::command(v, op, a, text),
        Owner::Observation(v) => v.command(op, a, text),
        Owner::Control(v) => v.command(op, a, text),
        Owner::Cadence(v) => v.command(op, a, text),
        _ => Err(error("Foreign resident remote owner")),
    }
}

#[cfg(test)]
pub fn actor_input_mode(
    world: &mut World,
    id: u32,
    _time: u32,
    recorded: bool,
) -> Option<[f64; 64]> {
    let giant = world
        .get_resource::<Owners>()?
        .links
        .get(&id)
        .and_then(|link| link.giant)
        .and_then(|giant| crate::race_modes::giant_scale(world, giant));
    let mut owners = world.get_resource_mut::<Owners>()?;
    actor_input_entries(&mut owners, id, recorded, |_| giant)
}
fn actor_input_entries(
    owners: &mut Owners,
    id: u32,
    recorded: bool,
    giant_scale: impl Fn(u32) -> Option<[f64; 3]>,
) -> Option<[f64; 64]> {
    let supported = match owners.entries.get(&id)? {
        Owner::Ghost(g) => !recorded || g.is_recorded(),
        Owner::Remote(_) | Owner::Observation(_) => true,
        _ => false,
    };
    if !supported {
        return None;
    }
    let pose = actor_pose_entries(owners, id, giant_scale)?;
    let derived = view_motion_entries(owners, id)?;
    let incoming = if let Some(link) = owners.links.get(&id) {
        match owners.entries.get_mut(&link.presentation) {
            Some(Owner::Control(control::Control::Incoming(owner))) => owner.take_motion(),
            _ => {
                let wire =
                    dependency_command(&mut owners.entries, link.presentation, 1, &[], "").ok()?;
                wire.is_object()
                    .then(|| MotionDisplay::from_wire(&wire["motion"]))
            }
        }
    } else {
        None
    };
    let p = incoming.unwrap_or(pose.display.motion);
    let animation = pose.display.animation;
    let status = pose.status;
    let ghost_state = if status & 8192 != 0 && status & 4096 == 0 {
        10
    } else {
        [0, 3, 4, 2, 18, 13, 14, 1][(status & 7) as usize]
    };
    let state = animation.physics_state.unwrap_or(ghost_state as f64);
    let dual = animation.dual_mode.unwrap_or_else(|| {
        let idle = status & 4096 != 0;
        let burst = status & 8192 != 0;
        if idle == burst {
            0.
        } else if idle {
            1.
        } else {
            3.
        }
    });
    let mut out = [0.; 64];
    out[0] = p.forward_speed.unwrap_or(derived.forward_speed);
    out[1] = p.raw_steer.unwrap_or(derived.raw_steer);
    out[2] = p.tire_transient.unwrap_or(0.);
    out[3] = p.booster_state.unwrap_or(state);
    out[4] = p.instant_acceleration.unwrap_or(status & 32768 != 0) as u8 as f64;
    out[5] = p.visual_scale_mode.unwrap_or(0.);
    out[6] = p.motorcycle as u8 as f64;
    out[7] = p.landing as u8 as f64;
    out[8] = p.collision_strength.unwrap_or(0.);
    out[10] = p.collision as u8 as f64;
    out[12..28].copy_from_slice(&presentation_matrix(&pose, crate::actor_math::ID));
    if !recorded {
        out[12..28].copy_from_slice(&openkart_rules::ghost_pose::plain_ghost_matrix(
            pose.position,
            pose.basis,
        ));
    }
    out[28..31].copy_from_slice(&if recorded {
        [pose.velocity[0], pose.velocity[2], -pose.velocity[1]]
    } else {
        derived.velocity
    });
    out[31..35].fill(0.5);
    out[38] = 2.;
    out[39] = 1.;
    out[40] = 1.;
    out[41] = 1.;
    out[42] = dual;
    out[43] = state;
    out[44] = animation.display_speed.unwrap_or(derived.display_speed);
    out[46] = 1.;
    let fallback_team = if !recorded {
        match owners.entries.get_mut(&id) {
            Some(Owner::Ghost(g)) => g.dual_team(state as u32),
            _ => false,
        }
    } else {
        false
    };
    out[47] = animation.dual_team.unwrap_or(fallback_team) as u8 as f64;
    out[48] = out[4];
    out[49] = p
        .item_aiming
        .map_or(0., |aiming| if aiming { 2. } else { 1. });
    Some(out)
}
fn presentation_matrix(pose: &ActorPose, affect: crate::actor_math::M) -> [f64; 16] {
    let f = crate::actor_math::f;
    let mut m = crate::actor_math::ID;
    for row in 0..3 {
        for column in 0..3 {
            m[row * 4 + column] = f(pose.basis[column][row]);
        }
    }
    let m = crate::actor_math::mul(m, affect.map(f));
    let [x, y, z] = pose.visual_scale;
    [
        f(m[0] * x),
        f(m[8] * x),
        -f(m[4] * x),
        0.,
        f(m[2] * y),
        f(m[10] * y),
        -f(m[6] * y),
        0.,
        -f(m[1] * z),
        -f(m[9] * z),
        f(m[5] * z),
        0.,
        pose.position[0],
        pose.position[2],
        f(-pose.position[1]),
        1.,
    ]
}
/// Read-only presentation update for resident item effects: no motion history,
/// sample, animation, pending event or wheel state is consumed a second time.
#[cfg(test)]
pub fn apply_actor_affect(
    world: &World,
    id: u32,
    input: &mut [f64; 64],
    affect: [f64; 16],
) -> Option<()> {
    let pose = actor_pose(world, id)?;
    apply_pose_affect(&pose, input, affect);
    Some(())
}
fn apply_pose_affect(pose: &ActorPose, input: &mut [f64; 64], affect: [f64; 16]) {
    let client: crate::actor_math::M = std::array::from_fn(|i| affect[(i % 4) * 4 + i / 4]);
    input[12..28].copy_from_slice(&presentation_matrix(pose, client));
}
// Optimization note (replay-actor-input): retain the exact legacy modelMount affine,
// recorded velocity and character/animation ordering. SIMD/transform fusion gains
// NOT_MEASURED; require model matrices, seek, rolling-only wheels, ghost flags,
// linked/affect admission and independent full-frame CPU/GPU A/B before extending.

pub use openkart_race_hud::rank::rank_rows;

#[cfg(test)]
mod presentation_tests {
    use super::*;
    fn fixture() -> (World, u32) {
        let mut world = World::new();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        world.init_resource::<crate::race_modes::ModeOwners>();
        world.init_resource::<crate::simulation::Owner>();
        let id = create(
            &mut world,
            2,
            &[
                0., 0., 0., -0., 10000., 0., 0., 0., 4., 1., 10., 20., 50., 10000., 0., 0., 0.,
                8192.,
            ],
            "",
        )
        .unwrap();
        command(&mut world, id, 3, &[100., 0., 0.1, 100., 0.], "native").unwrap();
        (world, id)
    }
    #[test]
    fn typed_presentation_preserves_cached_pose_and_repeated_derive_consume_order() {
        let (mut legacy, id) = fixture();
        let (mut resident, resident_id) = fixture();
        assert_eq!(id, resident_id);
        let mut access = SystemState::<(
            MutableReplayPresentationParams,
            crate::race_modes::ModeParams,
            crate::race_lifecycle::DriverParams,
        )>::new(&mut resident);
        let mut affect = [0.; 16];
        for diagonal in [0, 5, 10, 15] {
            affect[diagonal] = 1.;
        }
        affect[12] = -0.;
        affect[13] = 2.;
        affect[14] = -3.;
        for recorded in [true, false, true, false] {
            let expected_pose = actor_pose(&legacy, id).unwrap();
            let mut expected = actor_input_mode(&mut legacy, id, 100, recorded).unwrap();
            apply_actor_affect(&legacy, id, &mut expected, affect).unwrap();
            let (mut replay, modes, drivers) = access.get_mut(&mut resident);
            let pose = replay.actor_pose(id, &modes, &drivers).unwrap();
            assert_eq!(
                pose.position.map(f64::to_bits),
                expected_pose.position.map(f64::to_bits)
            );
            assert_eq!(
                pose.velocity.map(f64::to_bits),
                expected_pose.velocity.map(f64::to_bits)
            );
            let mut actual = replay
                .actor_input_mode(id, 100, recorded, &modes, &drivers)
                .unwrap();
            replay
                .apply_actor_affect(id, &mut actual, affect, &modes, &drivers)
                .unwrap();
            assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
        }
        let expected = camera_sample(&legacy, id, 100.).unwrap();
        let mut camera = SystemState::<CameraParams>::new(&mut resident);
        let actual = camera.get(&resident).sample(id, 100.).unwrap();
        assert_eq!(actual.0.map(f64::to_bits), expected.0.map(f64::to_bits));
        assert_eq!(actual.2.map(f64::to_bits), expected.2.map(f64::to_bits));
        assert!(camera.get(&resident).sample(id, 99.).is_none());
    }
}

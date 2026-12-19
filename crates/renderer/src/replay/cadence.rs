use super::{error, input, Answer};
use crate::actor_math::f;
use serde::Serialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

struct CadenceRoom<'a> {
    race: Option<&'a str>,
    slots: BTreeMap<&'a str, u32>,
    loaded: BTreeSet<&'a str>,
}

impl<'a> CadenceRoom<'a> {
    fn from_wire(value: &'a Value) -> Self {
        let race = &value["race"];
        let mut slots = BTreeMap::new();
        for member in value["members"].as_array().into_iter().flatten() {
            if let Some(id) = member["playerId"].as_str() {
                slots
                    .entry(id)
                    .or_insert_with(|| member["slot"].as_u64().unwrap_or(0) as u32);
            }
        }
        Self {
            race: race["raceId"].as_str(),
            slots,
            loaded: race["loadedIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect(),
        }
    }
}

struct CadenceFrame {
    time: f64,
    mode: u32,
    suspended: bool,
}

impl CadenceFrame {
    fn from_words(words: &[f64]) -> Result<Self, String> {
        let &[time, mode, suspended] = words else {
            return Err(error("Invalid distance cadence frame"));
        };
        Ok(Self {
            time,
            mode: mode as u32,
            suspended: suspended != 0.,
        })
    }
}

#[derive(Clone, Copy, Serialize)]
struct CadencePosition {
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
}

impl CadencePosition {
    fn from_wire(value: &Value) -> Self {
        Self {
            x: value["x"].as_f64(),
            y: value["y"].as_f64(),
            z: value["z"].as_f64(),
        }
    }

    fn from_position([x, y, z]: [f64; 3]) -> Self {
        // Match the old JSON projection of nonfinite position components.
        let finite = |value: f64| value.is_finite().then_some(value);
        Self {
            x: finite(x),
            y: finite(y),
            z: finite(z),
        }
    }

    fn relay_distance(self, other: Self) -> f64 {
        openkart_simulation::app_runtime::hypot3([
            self.x.unwrap_or(0.) - other.x.unwrap_or(0.),
            self.y.unwrap_or(0.) - other.y.unwrap_or(0.),
            self.z.unwrap_or(0.) - other.z.unwrap_or(0.),
        ])
    }

    fn direct_distance_squared(self, other: Self) -> f64 {
        let x = f(f(self.x.unwrap_or(f64::NAN)) - f(other.x.unwrap_or(f64::NAN)));
        let z = f(f(-self.z.unwrap_or(f64::NAN)) - f(-other.z.unwrap_or(f64::NAN)));
        let y = f(f(self.y.unwrap_or(f64::NAN)) - f(other.y.unwrap_or(f64::NAN)));
        f(f(f(x * x) + f(z * z)) + f(y * y))
    }
}

/// The legacy bridge retains the complete transport fields, including entries
/// the resident sampler ignores. Resident decisions read only the typed fields.
pub(super) struct CadenceTransport<'a> {
    direct: &'a Value,
    relay: &'a Value,
    direct_slots: BTreeSet<u64>,
    uses_relay: bool,
}

impl<'a> CadenceTransport<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        let direct = &wire["direct"];
        let relay = &wire["relay"];
        Self {
            direct,
            relay,
            direct_slots: direct
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .collect(),
            uses_relay: *relay == true,
        }
    }
}

pub(super) struct CadencePositions<'a> {
    local: CadencePosition,
    peers: BTreeMap<Cow<'a, str>, CadencePosition>,
    transport: CadenceTransport<'a>,
}

impl<'a> CadencePositions<'a> {
    fn new(local: CadencePosition, transport: CadenceTransport<'a>) -> Self {
        Self {
            local,
            peers: BTreeMap::new(),
            transport,
        }
    }

    fn from_wire(value: &'a Value) -> Self {
        let mut positions = Self::new(
            CadencePosition::from_wire(&value["position"]),
            CadenceTransport::from_wire(value),
        );
        positions.peers = value["positions"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, position)| {
                (
                    Cow::Borrowed(id.as_str()),
                    CadencePosition::from_wire(position),
                )
            })
            .collect();
        positions
    }

    pub(super) fn from_sender(local: [f64; 3], transport: CadenceTransport<'a>) -> Self {
        Self::new(CadencePosition::from_position(local), transport)
    }

    pub(super) fn insert(&mut self, id: impl Into<Cow<'a, str>>, position: [f64; 3]) {
        self.peers
            .insert(id.into(), CadencePosition::from_position(position));
    }

    pub(super) fn compatibility_wire(&self) -> String {
        json!({"position":self.local,"positions":self.peers,"direct":self.transport.direct,"relay":self.transport.relay})
            .to_string()
    }
}

struct Peer {
    slot: u32,
    fixed: bool,
    tier: u32,
    collision: u32,
    loaded: bool,
    last: u32,
    gap: u32,
    target: Option<String>,
    mode: Option<u32>,
    resetting: bool,
}
#[derive(Default)]
pub(super) struct CadenceMotion<'a> {
    pub(super) target: Option<&'a str>,
    pub(super) mode: Option<u32>,
    pub(super) resetting: bool,
}

impl<'a> CadenceMotion<'a> {
    pub(super) fn from_wire(payload: &'a Value) -> Self {
        if payload["kind"] != "kinematic" {
            return Self::default();
        }
        Self {
            target: payload["routing"]["observedPlayerId"].as_str(),
            mode: payload["routing"]["motionMode"]
                .as_u64()
                .map(|mode| mode as u32),
            resetting: payload.get("resetStartedAt").is_some(),
        }
    }
}

pub(super) struct Cadence {
    local: String,
    race: String,
    special: bool,
    peers: BTreeMap<String, Peer>,
    order: Vec<String>,
    last: f64,
    mode: Option<u32>,
    suspended: Option<bool>,
    disposed: bool,
}
impl Cadence {
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let v = input(text)?;
        let local = v["localId"]
            .as_str()
            .ok_or_else(|| error("Distance cadence requires local identity"))?
            .to_owned();
        let race = v["race"]["raceId"].as_str().unwrap_or("").to_owned();
        let mut peers = BTreeMap::new();
        let mut order = Vec::new();
        for member in v["race"]["roster"]
            .as_array()
            .ok_or_else(|| error("Distance cadence requires roster"))?
        {
            let id = member["playerId"].as_str().unwrap_or("").to_owned();
            if id == local {
                continue;
            }
            let equipped = member["equipment"]["itemIds"]["12"]
                .as_u64()
                .filter(|n| *n <= 65535)
                .ok_or_else(|| error("Distance cadence requires frozen participant equipment"))?;
            if peers.contains_key(&id) {
                return Err(error(
                    "Distance cadence requires frozen participant equipment",
                ));
            }
            let fixed = equipped != 0;
            order.push(id.clone());
            peers.insert(
                id,
                Peer {
                    slot: member["slot"].as_u64().unwrap_or(0) as u32,
                    fixed,
                    tier: if fixed { 1 } else { 2 },
                    collision: 0,
                    loaded: false,
                    last: 0,
                    gap: 0,
                    target: None,
                    mode: None,
                    resetting: false,
                },
            );
        }
        Ok(Self {
            local,
            race,
            special: v["special"] == true,
            peers,
            order,
            last: 0.,
            mode: None,
            suspended: None,
            disposed: false,
        })
    }
    fn clear(&mut self) {
        self.disposed = true;
        self.peers.clear();
        self.order.clear();
    }
    fn room(&mut self, room: CadenceRoom<'_>) {
        if self.disposed {
            return;
        }
        if room.race != Some(&self.race) || !room.slots.contains_key(self.local.as_str()) {
            self.clear();
            return;
        }
        self.peers.retain(|id, peer| {
            let Some(&slot) = room.slots.get(id.as_str()) else {
                return false;
            };
            if peer.slot != slot {
                peer.slot = slot;
                peer.tier = if peer.fixed { 1 } else { 2 };
                peer.collision = 0;
            }
            peer.loaded = room.loaded.contains(id.as_str());
            true
        });
        self.order.retain(|id| self.peers.contains_key(id));
    }

    fn select(&mut self, frame: CadenceFrame, positions: &CadencePositions<'_>) -> u32 {
        let CadenceFrame {
            time,
            mode,
            suspended,
        } = frame;
        let mut level = 0;
        for candidate in 1..=5 {
            let divisor = 2f64.powi(candidate + 5);
            if (self.last / divisor).floor() == (time / divisor).floor() {
                level = (candidate - 1) as u32;
                break;
            }
            level = candidate as u32;
        }
        let previous_tick = self.last;
        self.last = time;
        let changed = self.mode != Some(mode) || self.suspended != Some(suspended);
        self.mode = Some(mode);
        self.suspended = Some(suspended);
        if positions.transport.uses_relay {
            let mut mask = 0u32;
            for id in &self.order {
                let Some(peer) = self.peers.get(id).filter(|peer| peer.loaded) else {
                    continue;
                };
                let target = peer.target.as_ref().and_then(|id| self.peers.get(id));
                let other = if peer.target.as_deref() == Some(&self.local) {
                    Some(positions.local)
                } else if target.is_some_and(|peer| peer.loaded) {
                    peer.target
                        .as_deref()
                        .and_then(|id| positions.peers.get(id).copied())
                } else {
                    positions.peers.get(id.as_str()).copied()
                };
                let distance = other.map_or(0., |other| positions.local.relay_distance(other));
                let interval = if self.special
                    || peer.fixed
                    || changed
                    || suspended
                    || mode != 0
                    || peer.mode != Some(0)
                    || peer.resetting
                    || distance < 60.
                {
                    64.
                } else if distance < 100. {
                    128.
                } else {
                    256.
                };
                if (previous_tick / interval).floor() != (time / interval).floor() {
                    mask |= 1u32.wrapping_shl(peer.slot);
                }
                self.peers.get_mut(id).unwrap().collision = 0;
            }
            return mask;
        }
        if level == 0 {
            return 0;
        }
        let mut mask = 0u32;
        for id in &self.order {
            let Some(peer) = self.peers.get(id) else {
                continue;
            };
            if !peer.loaded {
                continue;
            }
            let target = peer.target.as_ref().and_then(|id| self.peers.get(id));
            let observed = if peer.target.as_deref() == Some(&self.local) {
                Some(positions.local)
            } else if target.is_some_and(|p| p.loaded) {
                peer.target
                    .as_deref()
                    .and_then(|id| positions.peers.get(id).copied())
            } else {
                None
            };
            let force = self.special
                || mode != 0
                || suspended
                || changed
                || peer.mode != Some(0)
                || peer.resetting
                || observed.is_none()
                || (peer.target.as_deref() != Some(&self.local)
                    && target.is_none_or(|p| p.mode != Some(0) || p.resetting));
            let peer = self.peers.get_mut(id).unwrap();
            if force {
                mask |= 1u32.wrapping_shl(peer.slot);
                peer.collision = 0;
                continue;
            }
            if peer.tier > level {
                continue;
            }
            mask |= 1u32.wrapping_shl(peer.slot);
            if peer.fixed {
                continue;
            }
            let distance = positions.local.direct_distance_squared(observed.unwrap());
            let direct = positions
                .transport
                .direct_slots
                .contains(&u64::from(peer.slot));
            peer.tier = if distance < 1600. && direct {
                1
            } else if distance < 3600. {
                2
            } else if distance < 10000. {
                3
            } else {
                4
            };
            peer.collision = peer.tier;
        }
        mask
    }
    pub(super) fn receive_motion(&mut self, id: &str, motion: CadenceMotion<'_>) {
        if let Some(peer) = self.peers.get_mut(id).filter(|_| !self.disposed) {
            peer.target = motion.target.map(str::to_owned);
            peer.mode = motion.mode;
            peer.resetting = motion.resetting;
        }
    }

    pub(super) fn contact_scale(&self, id: &str, roundtrip: Option<f64>) -> f64 {
        let Some(peer) = self.peers.get(id).filter(|_| !self.disposed) else {
            return 1.;
        };
        if peer.collision != 1 || f(peer.gap as f64) <= 180. || roundtrip.is_none_or(|v| v > 100.) {
            1.
        } else {
            f(0.5f64.powf(f(f(f(peer.gap as f64) - f(180.)) * f(0.025))))
        }
    }

    pub(super) fn record_arrival(&mut self, id: &str, time: f64) {
        if let Some(peer) = self.peers.get_mut(id).filter(|_| !self.disposed) {
            let tick = time.trunc() as u32;
            peer.gap = if peer.last != 0 {
                tick.wrapping_sub(peer.last)
            } else {
                0
            };
            peer.last = tick;
        }
    }

    pub(super) fn recipient_mask(
        &mut self,
        args: &[f64],
        positions: &CadencePositions<'_>,
    ) -> Result<u32, String> {
        if self.disposed {
            return Ok(0);
        }
        let frame = CadenceFrame::from_words(args)?;
        Ok(self.select(frame, positions))
    }

    pub(super) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        match op {
            0 => {
                self.room(CadenceRoom::from_wire(&input(text)?));
                Ok(Value::Null)
            }
            1 => {
                self.record_arrival(text, a.first().copied().unwrap_or(0.));
                Ok(Value::Null)
            }
            2 => {
                let v = input(text)?;
                self.receive_motion(
                    v["id"].as_str().unwrap_or(""),
                    CadenceMotion::from_wire(&v["payload"]),
                );
                Ok(Value::Null)
            }
            3 => {
                let value = input(text)?;
                if self.disposed {
                    return Ok(json!(0));
                }
                let frame = CadenceFrame::from_words(a)?;
                Ok(json!(
                    self.select(frame, &CadencePositions::from_wire(&value))
                ))
            }
            4 => Ok(json!(self.contact_scale(text, a.first().copied()))),
            5 => {
                self.clear();
                Ok(Value::Null)
            }
            6 => Ok(json!({"ids":self.order,"disposed":self.disposed})),
            _ => Err(error("Invalid distance cadence operation")),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sender_positions_preserve_missing_components_and_last_source() {
        let direct = json!([1, 2.0, -1, "3"]);
        let relay = json!(1);
        let wire = json!({"direct":direct,"relay":relay});
        let mut positions = CadencePositions::from_sender(
            [-0., f64::INFINITY, 0.],
            CadenceTransport::from_wire(&wire),
        );
        positions.insert("peer".to_owned(), [19., 21., 23.]);
        positions.insert("peer", [f64::NAN, -0., 3.]);

        assert!(positions.local.x.unwrap().is_sign_negative());
        assert!(positions.local.y.is_none());
        assert!(positions.peers["peer"].x.is_none());
        assert!(positions.peers["peer"].y.unwrap().is_sign_negative());
        assert_eq!(positions.peers["peer"].z, Some(3.));
        assert_eq!(positions.transport.direct_slots, BTreeSet::from([1]));
        assert!(!positions.transport.uses_relay);
        assert_eq!(
            positions.compatibility_wire(),
            json!({"position":{"x":-0.,"y":null,"z":0.},
                "positions":{"peer":{"x":null,"y":-0.,"z":3.}},
                "direct":direct,"relay":relay})
            .to_string()
        );
    }

    #[test]
    fn frozen_equipment_uses_protocol_object_keys() {
        for (equipped, fixed) in [(0, false), (42, true)] {
            let source = json!({"localId":"local","race":{"raceId":"race","roster":[
                {"playerId":"local"},
                {"playerId":"peer","slot":1,"equipment":{"itemIds":{"12":equipped}}}
            ]}});
            let mut cadence = Cadence::new(&source.to_string()).unwrap();
            assert_eq!(cadence.peers["peer"].fixed, fixed);
            assert_eq!(cadence.peers["peer"].tier, if fixed { 1 } else { 2 });
            cadence
                .command(
                    0,
                    &[],
                    &json!({"race":{"raceId":"race","loadedIds":["local","peer"]},
                "members":[{"playerId":"local"},{"playerId":"peer","slot":1}]})
                    .to_string(),
                )
                .unwrap();
            assert_eq!(
                cadence
                    .command(3, &[64., 0., 0.], r#"{"position":{"x":0,"y":0,"z":0}}"#)
                    .unwrap(),
                json!(2)
            );
            assert!(cadence.peers["peer"].loaded);
        }
        for ids in [
            json!({}),
            json!({"12":-1}),
            json!({"12":65536}),
            json!({"12":"0"}),
            json!(vec![0; 13]),
        ] {
            let source = json!({"localId":"local","race":{"roster":[{"playerId":"peer","equipment":{"itemIds":ids}}]}});
            assert!(Cadence::new(&source.to_string()).is_err());
        }
    }
    #[test]
    fn recipient_masks_keep_room_order_and_missing_position_semantics() {
        let mut cadence = Cadence::new(
            r#"{"localId":"local","race":{"raceId":"race","roster":[
                {"playerId":"local"},
                {"playerId":"first","slot":7,"equipment":{"itemIds":{"12":0}}},
                {"playerId":"second","slot":2,"equipment":{"itemIds":{"12":0}}}
            ]}}"#,
        )
        .unwrap();
        cadence
            .command(
                0,
                &[],
                r#"{"race":{"raceId":"race","loadedIds":["first","second"]},"members":[
                    {"playerId":"local"},
                    {"playerId":"first","slot":4294967297},
                    {"playerId":"first","slot":5},
                    {"playerId":"second","slot":2}
                ]}"#,
            )
            .unwrap();
        for (id, target) in [("first", "second"), ("second", "local")] {
            cadence.receive_motion(
                id,
                CadenceMotion {
                    target: Some(target),
                    mode: Some(0),
                    resetting: false,
                },
            );
        }

        let direct =
            r#"{"position":{"x":0,"y":0,"z":0},"positions":{"second":null},"direct":[1,2]}"#;
        assert_eq!(cadence.command(3, &[64., 0., 0.], direct).unwrap(), 6);
        assert_eq!(cadence.command(3, &[128., 0., 0.], direct).unwrap(), 6);
        assert_eq!(cadence.peers["first"].collision, 4);
        assert_eq!(cadence.peers["second"].collision, 1);
        assert_eq!(cadence.command(3, &[192., 0., 0.], direct).unwrap(), 4);

        let relay = r#"{"position":{},"positions":{"second":{"x":100}},"relay":true}"#;
        assert_eq!(cadence.command(3, &[256., 0., 0.], relay).unwrap(), 6);
        assert_eq!(cadence.command(3, &[320., 0., 0.], relay).unwrap(), 4);
        assert_eq!(cadence.peers["first"].collision, 0);

        cadence
            .command(
                0,
                &[],
                r#"{"race":{"raceId":"race","loadedIds":["first"]},"members":[
                    {"playerId":"local"},{"playerId":"first","slot":1}
                ]}"#,
            )
            .unwrap();
        let relay = r#"{"positions":{"first":{"x":59}},"relay":true}"#;
        assert_eq!(cadence.command(3, &[384., 0., 0.], relay).unwrap(), 2);
        assert_eq!(
            cadence.command(6, &[], "").unwrap(),
            json!({"ids":["first"],"disposed":false})
        );

        cadence
            .command(0, &[], r#"{"race":{"raceId":"race"}}"#)
            .unwrap();
        assert_eq!(cadence.command(3, &[], "{}").unwrap(), 0);
        assert!(cadence.command(3, &[], "{").is_err());
    }
}
// Optimization note (distance-cadence-callbacks): callback snapshots retain app transport
// availability and unknown target semantics. Resident peer pose bindings can remove
// these DTOs; gains NOT_MEASURED. Verify masks, tiers, wrap/gaps, departures and
// independent CPU/full-frame GPU A/B before replacing callback observations.

use super::{
    error,
    event_wire::EffectPayload,
    events, input,
    scale::{self, Scale, ScaleEffect},
    Answer,
};
use serde::Serialize;
use serde_json::{json, value::RawValue, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PendingEvent {
    event: Box<RawValue>,
    at_ms: f64,
    #[serde(skip)]
    player_id: Option<String>,
    #[serde(skip)]
    effect: PendingEffect,
}

enum PendingEffect {
    Magnet(EffectPayload),
    Map(EffectPayload),
    Scale(Result<ScaleEffect, String>),
}

impl PendingEvent {
    fn from_wire(event: &Value, offset: f64, time: f64) -> Result<Self, String> {
        let effect = &event["effect"];
        let at_ms = events::clock(offset, effect["atMs"].as_f64().unwrap_or(f64::NAN), time)?;
        let effect = match effect["kind"].as_str() {
            Some("magnet") => PendingEffect::Magnet(EffectPayload::from_wire(effect)),
            Some("map-item") => PendingEffect::Map(EffectPayload::from_wire(effect)),
            _ => PendingEffect::Scale(scale::from_wire(effect)),
        };
        Ok(Self {
            event: RawValue::from_string(event.to_string()).expect("serialized replay event"),
            at_ms,
            player_id: event["playerId"].as_str().map(str::to_owned),
            effect,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PresentedEffect {
    player_id: String,
    effect: EffectPayload,
    at_ms: f64,
}

pub(super) struct Live {
    room: String,
    race: String,
    roster: BTreeSet<String>,
    active: BTreeSet<String>,
    offset: f64,
    origin: Option<f64>,
    server_origin: Option<f64>,
    sequences: BTreeMap<String, f64>,
    pending: Vec<PendingEvent>,
    maps: Vec<PresentedEffect>,
    magnets: Vec<PresentedEffect>,
    scales: BTreeMap<String, Scale>,
}
impl Live {
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let v = input(text)?;
        let ids = |key: &str| {
            v[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect()
        };
        Ok(Self {
            room: v["roomId"].as_str().unwrap_or("").to_owned(),
            race: v["raceId"].as_str().unwrap_or("").to_owned(),
            roster: ids("roster"),
            active: ids("active"),
            offset: v["offset"].as_f64().unwrap_or(0.),
            origin: None,
            server_origin: None,
            sequences: BTreeMap::new(),
            pending: Vec::new(),
            maps: Vec::new(),
            magnets: Vec::new(),
            scales: BTreeMap::new(),
        })
    }
    pub(super) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        match op {
            12 => {
                if self.origin.is_none() {
                    if let Some(start) = a.first() {
                        self.server_origin = Some(start - 6000.);
                        self.origin = Some(start - 6000. - self.offset);
                    }
                }
                Ok(json!({"origin":self.origin,"serverOrigin":self.server_origin}))
            }
            13 => Ok(json!(self
                .origin
                .map(|origin| (a[0] - origin).max(0.))
                .unwrap_or(0.))),
            14 => {
                if let Some(origin) = self.server_origin {
                    let mut out = json!({"startAtMs":6150});
                    if a.first() == Some(&0.) && a.len() > 1 {
                        out["finishDeadlineMs"] = json!(a[1] - origin + 150.);
                    }
                    Ok(out)
                } else {
                    Ok(Value::Null)
                }
            }
            15 => Ok(json!((a[0] - 150.).max(0.))),
            16 => Ok(self
                .server_origin
                .zip(a.first())
                .map(|(origin, at)| json!(at - origin + 150.))
                .unwrap_or(Value::Null)),
            17 => {
                let code = if a[0] != 0. {
                    0
                } else if self.origin.is_none() {
                    1
                } else if a.len() <= 2 {
                    2
                } else {
                    let latest = a[2..].iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    if a[1] - latest > 2000. {
                        3
                    } else {
                        4
                    }
                };
                Ok(json!(code))
            }
            8 => {
                let packet = input(text)?;
                let id = packet["playerId"].as_str().unwrap_or("");
                if packet["roomId"] != self.room
                    || packet["raceId"] != self.race
                    || !self.active.contains(id)
                    || !self.roster.contains(id)
                    || packet["payload"]["kind"] != "kinematic"
                    || !packet["payload"]["presentation"]["animation"].is_object()
                {
                    return Ok(Value::Null);
                }
                Ok(packet["payload"]["tick"].clone())
            }
            9 => {
                let time = events::clock(self.offset, a[0], a[1])? - a[2];
                Ok(json!({"time":time,"nonnegative":time>=0.}))
            }
            10 => Ok(json!(a[0] <= a[1] + 1000.)),
            11 => Ok(json!(a[1] - a[0] <= 2000.)),
            0 => {
                let v = input(text)?;
                let id = v["playerId"].as_str().unwrap_or("");
                if v["roomId"] != self.room
                    || v["raceId"] != self.race
                    || !self.active.contains(id)
                    || !self.roster.contains(id)
                {
                    return Ok(json!(false));
                }
                let sequence = v["sequence"].as_f64().unwrap_or(0.);
                let previous = *self.sequences.get(id).unwrap_or(&0.);
                if sequence <= previous {
                    return Ok(json!(false));
                }
                if sequence != previous + 1. {
                    return Err(error("Spectator effect sequence has a gap"));
                }
                self.sequences.insert(id.to_owned(), sequence);
                self.pending.push(PendingEvent::from_wire(
                    &v,
                    self.offset,
                    a.first().copied().unwrap_or(0.),
                )?);
                Ok(json!(true))
            }
            1 => {
                let time = a[0].max(0.) - 150.;
                let time = time.max(0.);
                let origin = a[1];
                let mut blocked = BTreeSet::new();
                let mut pending = Vec::new();
                for row in std::mem::take(&mut self.pending) {
                    let id = row.player_id.as_deref().unwrap_or("");
                    if !self.active.contains(id) {
                        continue;
                    }
                    let at = row.at_ms - origin;
                    if at > time || blocked.contains(id) {
                        blocked.insert(id.to_owned());
                        pending.push(row);
                        continue;
                    }
                    match row.effect {
                        PendingEffect::Magnet(effect) => self.magnets.push(PresentedEffect {
                            player_id: id.to_owned(),
                            effect,
                            at_ms: at,
                        }),
                        PendingEffect::Map(effect) => self.maps.push(PresentedEffect {
                            player_id: id.to_owned(),
                            effect,
                            at_ms: at,
                        }),
                        PendingEffect::Scale(effect) => {
                            let scale = self
                                .scales
                                .entry(id.to_owned())
                                .or_insert_with(|| Scale::new(1.));
                            scale.update(at);
                            scale.receive(effect?, at);
                        }
                    }
                }
                self.pending = pending;
                for scale in self.scales.values_mut() {
                    scale.update(time);
                }
                Ok(Value::Null)
            }
            2 => Ok(
                json!({"sequences":self.sequences,"pending":self.pending,"maps":self.maps,"magnets":self.magnets}),
            ),
            3 => {
                let v = input(text)?;
                self.active = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect();
                self.pending.retain(|row| {
                    row.player_id
                        .as_ref()
                        .is_some_and(|id| self.active.contains(id))
                });
                self.maps.retain(|row| self.active.contains(&row.player_id));
                self.scales.retain(|id, _| self.active.contains(id));
                Ok(Value::Null)
            }
            4 => {
                let v = input(text)?;
                let sequences = v["sequences"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(id, value)| value.as_f64().map(|n| (id.clone(), n)))
                    .collect();
                let mut pending = Vec::new();
                for packet in v["magnets"].as_array().into_iter().flatten() {
                    let mut event = packet.clone();
                    event["roomId"] = json!(self.room);
                    event["raceId"] = json!(self.race);
                    pending.push(PendingEvent::from_wire(&event, self.offset, a[0])?);
                }
                self.sequences = sequences;
                self.pending.extend(pending);
                Ok(Value::Null)
            }
            5 => Ok(json!(std::mem::take(&mut self.magnets))),
            6 => Ok(json!(std::mem::take(&mut self.maps))),
            7 => Ok(self
                .scales
                .get(text)
                .map(|scale| {
                    let s = scale.visual();
                    json!({"x":s[0],"y":s[1],"z":s[2]})
                })
                .unwrap_or(Value::Null)),
            _ => Err(error("Invalid live replay operation")),
        }
    }
}
// Optimization note (live-replay-events): preserve original per-player blocking/order
// across reliable effects while using the shared resident scale curves. A heap
// scheduler may reduce scans; gains NOT_MEASURED, require out-of-order, wrap,
// snapshot, departure and CPU/full-frame GPU A/B before changing this contract.

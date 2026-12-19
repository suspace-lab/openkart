use super::event_wire::{EffectPayload, StampedEffect, WireIdentity};
use super::{error, input, Answer};
use serde::Serialize;
use serde_json::{json, Value};
#[derive(Clone, Copy)]
struct DriverBinding {
    session: u32,
    race: u32,
}

struct TeamPacket {
    team: WireIdentity,
    sequence: f64,
    target: f64,
}

impl TeamPacket {
    fn from_wire(wire: &Value) -> Self {
        Self {
            team: WireIdentity::read(&wire["team"]),
            sequence: wire["sequence"].as_f64().unwrap_or(f64::NAN),
            target: wire["target"].as_f64().unwrap_or(f64::NAN),
        }
    }
}

#[derive(Serialize)]
struct TeamReceipt {
    accepted: bool,
    native: bool,
}

struct EffectFlush {
    in_race: bool,
    reliable: bool,
}

impl EffectFlush {
    fn from_wire(wire: &Value) -> Self {
        Self {
            in_race: wire["phase"] == "countdown" || wire["phase"] == "racing",
            reliable: wire["reliable"] == true,
        }
    }
}

#[derive(Serialize)]
struct SequencedEffect {
    effect: StampedEffect,
    sequence: f64,
}

#[derive(Serialize)]
struct SequencedPacket<'a> {
    packet: &'a Value,
    sequence: f64,
}

struct FinishInput {
    natural: bool,
    giant: bool,
}

impl FinishInput {
    fn from_wire(wire: &Value) -> Self {
        Self {
            natural: wire["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|action| action["kind"] == "natural-finish"),
            giant: wire["giant"] == true,
        }
    }
}

#[derive(Serialize)]
struct FinishFence {
    fence: u8,
}

#[derive(Serialize)]
struct TeamCharge {
    amount: f64,
    sequence: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PolicySnapshot<'a> {
    team_enabled: bool,
    team_sequence: f64,
    team_sent_sequence: f64,
    team_charge: f64,
    team_sent_at: Option<f64>,
    effect_sequence: f64,
    giant_sequence: f64,
    finish_reported: bool,
    giant_cleared: bool,
    pending_effects: &'a [PendingEffect],
}

#[derive(Serialize)]
#[serde(transparent)]
struct PendingEffect {
    wire: EffectPayload,
    #[serde(skip)]
    at: Option<f64>,
}

impl PendingEffect {
    fn read(value: &Value) -> Self {
        Self {
            wire: EffectPayload::from_wire(value),
            at: value["atMs"].as_f64(),
        }
    }
}

pub(super) struct Policy {
    team_enabled: bool,
    team: WireIdentity,
    team_sequence: f64,
    team_sent_sequence: f64,
    team_charge: f64,
    team_sent_at: f64,
    effect_sequence: f64,
    giant_sequence: f64,
    finish_reported: bool,
    giant_cleared: bool,
    pending: Vec<PendingEffect>,
    driver: Option<DriverBinding>,
    clock: Option<u32>,
}
impl Policy {
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let v = input(text)?;
        Ok(Self {
            team_enabled: v["mode"] == "team"
                && v["gameType"] != 4
                && v["infinite"] != true
                && v["drivingMode"] != "grip",
            team: WireIdentity::read(&v["team"]),
            team_sequence: 0.,
            team_sent_sequence: 0.,
            team_charge: 0.,
            team_sent_at: f64::NEG_INFINITY,
            effect_sequence: 0.,
            giant_sequence: 0.,
            finish_reported: false,
            giant_cleared: false,
            pending: Vec::new(),
            driver: None,
            clock: None,
        })
    }
    fn state(&self) -> PolicySnapshot<'_> {
        PolicySnapshot {
            team_enabled: self.team_enabled,
            team_sequence: self.team_sequence,
            team_sent_sequence: self.team_sent_sequence,
            team_charge: self.team_charge,
            team_sent_at: self.team_sent_at.is_finite().then_some(self.team_sent_at),
            effect_sequence: self.effect_sequence,
            giant_sequence: self.giant_sequence,
            finish_reported: self.finish_reported,
            giant_cleared: self.giant_cleared,
            pending_effects: &self.pending,
        }
    }

    fn flush_effects(
        &mut self,
        access: &impl super::io::Access,
        request: EffectFlush,
    ) -> Result<Vec<SequencedEffect>, String> {
        let pending = std::mem::take(&mut self.pending);
        if !request.in_race {
            return Ok(Vec::new());
        }
        if !pending.is_empty() && (!request.reliable || self.clock.is_none()) {
            return Err(error("Missing reliable race effect channel"));
        }
        let mut out = Vec::new();
        for effect in pending {
            let at = effect.at.ok_or_else(|| error("Invalid motion clock"))?;
            let tick = access.motion_tick(self.clock.unwrap(), at)?;
            self.effect_sequence += 1.;
            out.push(SequencedEffect {
                effect: effect.wire.stamped(tick),
                sequence: self.effect_sequence,
            });
        }
        Ok(out)
    }

    fn receive_team(
        &mut self,
        access: &mut impl super::io::Access,
        packet: TeamPacket,
        allowed: bool,
    ) -> Result<TeamReceipt, String> {
        if self.team != packet.team || packet.sequence <= self.team_sequence || !allowed {
            return Ok(TeamReceipt {
                accepted: false,
                native: false,
            });
        }
        self.team_sequence = packet.sequence;
        if let Some(binding) = self.driver {
            access.enqueue_team_target(binding.session, binding.race, packet.target)?;
        }
        Ok(TeamReceipt {
            accepted: true,
            native: self.driver.is_some(),
        })
    }

    fn claim_finish(&mut self, input: FinishInput) -> Option<FinishFence> {
        if !input.natural || self.finish_reported {
            return None;
        }
        self.finish_reported = true;
        let fence =
            (if self.effect_sequence > 0. { 1 } else { 0 }) + (if input.giant { 2 } else { 0 });
        Some(FinishFence { fence })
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
                if a.len() != 2 {
                    return Err(error("Invalid network Driver binding"));
                }
                let session = a[0] as u32;
                let race = a[1] as u32;
                access.validate_driver(session, race)?;
                self.driver = Some(DriverBinding { session, race });
                Ok(Value::Null)
            }
            1 => {
                let id = a
                    .first()
                    .copied()
                    .ok_or_else(|| error("Missing network effect clock"))?
                    as u32;
                if !access.is_motion_clock(id) {
                    return Err(error("Foreign network effect clock"));
                }
                self.clock = Some(id);
                Ok(Value::Null)
            }
            2 => {
                self.pending.push(PendingEffect::read(&input(text)?));
                Ok(Value::Null)
            }
            3 => Ok(json!(
                self.flush_effects(access, EffectFlush::from_wire(&input(text)?))?
            )),
            4 => {
                let packets = input(text)?;
                let packets = packets
                    .as_array()
                    .ok_or_else(|| error("Invalid giant packet queue"))?;
                let mut out = Vec::new();
                for packet in packets {
                    self.giant_sequence += 1.;
                    out.push(SequencedPacket {
                        packet,
                        sequence: self.giant_sequence,
                    });
                }
                Ok(json!(out))
            }
            5 => Ok(json!(self.receive_team(
                access,
                TeamPacket::from_wire(&input(text)?),
                a.first() == Some(&1.)
            )?)),
            6 => Ok(json!(
                self.claim_finish(FinishInput::from_wire(&input(text)?))
            )),
            7 => {
                let v = input(text)?;
                let clear =
                    !self.giant_cleared && (a.first() == Some(&5.) || v["phase"] == "finished");
                if clear {
                    self.giant_cleared = true;
                }
                Ok(json!(clear))
            }
            8 => {
                self.finish_reported = true;
                Ok(Value::Null)
            }
            9 => {
                if !self.team_enabled {
                    return Ok(Value::Null);
                }
                let charge = if let Some(binding) = self.driver {
                    access.consume_team_charge(binding.session, binding.race)?
                } else {
                    a.get(2).copied().unwrap_or(0.)
                };
                self.team_charge = crate::actor_math::f(self.team_charge + charge);
                let time = a[0];
                if a[1] != 2. || !(self.team_charge > 0.) || !(time - self.team_sent_at >= 100.) {
                    return Ok(Value::Null);
                }
                let amount = self.team_charge;
                self.team_charge = 0.;
                self.team_sent_at = time;
                self.team_sent_sequence += 1.;
                Ok(json!(TeamCharge {
                    amount,
                    sequence: self.team_sent_sequence
                }))
            }
            10 => Ok(json!(self.state())),
            11 => {
                self.team_charge = 0.;
                self.pending.clear();
                Ok(Value::Null)
            }
            _ => Err(error("Invalid race network policy operation")),
        }
    }
}
// Optimization note (race-network-io-plan): f32 coalescing, monotonic reliable sequence
// counters and finish fences remain resident; transport promises stay at host
// I/O. A typed shared outbound ring may remove snapshots. Gains NOT_MEASURED;
// require reordered receipts, 100ms edges, authority/finish/error and CPU A/B.

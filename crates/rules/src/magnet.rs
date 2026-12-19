use crate::wire::{boolean_or_nonzero, number_or_zero, text_or_empty, tick};
use serde::Serialize;
use serde_json::Value;

pub fn position(value: &Value) -> [f64; 3] {
    [
        number_or_zero(&value["x"]),
        number_or_zero(&value["y"]),
        number_or_zero(&value["z"]),
    ]
}

#[derive(Clone, Copy)]
pub struct MagnetBody {
    position: Vector,
    forward: Vector,
    right: Vector,
}

impl MagnetBody {
    pub fn aim(self, target: [f64; 3]) -> f32 {
        aim(self, Vector::new(target))
    }

    pub fn from_words(words: &[f64]) -> Self {
        // The former driver adapter encoded nonfinite body components as null.
        // Keep that admission behavior while reading the borrowed words directly.
        let lane = |start| {
            let number = |index: usize| {
                let value = words[index];
                if value.is_finite() {
                    value
                } else {
                    0.
                }
            };
            Vector::new([number(start), number(start + 1), number(start + 2)])
        };
        Self {
            position: lane(0),
            forward: lane(12),
            right: lane(9),
        }
    }
    pub fn from_command(body: &Value) -> Self {
        Self {
            position: Vector::new(position(&body["position"])),
            forward: Vector::new(position(&body["forward"])),
            right: Vector::new(position(&body["right"])),
        }
    }
}

#[derive(Clone)]
pub struct MagnetPeer {
    id: Option<String>,
    position: [f64; 3],
}

impl MagnetPeer {
    pub fn id(&self) -> &str {
        self.id.as_deref().unwrap_or("")
    }
    pub fn from_command(peer: &Value) -> Self {
        Self {
            id: peer["id"].as_str().map(str::to_owned),
            position: position(&peer["position"]),
        }
    }
    pub fn from_commands(peers: &Value) -> Vec<Self> {
        peers
            .as_array()
            .into_iter()
            .flatten()
            .map(Self::from_command)
            .collect()
    }

    pub fn new(id: String, position: [f64; 3]) -> Self {
        Self {
            id: Some(id),
            position,
        }
    }
}

#[derive(Clone, Copy, Default, Serialize)]
pub struct Vector {
    x: f32,
    y: f32,
    z: f32,
}
impl Vector {
    fn new([x, y, z]: [f64; 3]) -> Self {
        Self {
            x: x as f32,
            y: y as f32,
            z: z as f32,
        }
    }
    fn sub(self, b: Self) -> Self {
        Self {
            x: self.x - b.x,
            y: self.y - b.y,
            z: self.z - b.z,
        }
    }
}
// Keep staged f32 products and f64 sqrt rounding in this order; alternative
// glam/SIMD/FMA formulations change aim lock and force thresholds. Compare
// exact force/lock events and bounded CPU behavior before changing this code.
fn aim(body: MagnetBody, target: Vector) -> f32 {
    let d = target.sub(body.position);
    let dot = |v: Vector| (d.x * v.x + d.z * v.z) + d.y * v.y;
    let forward = dot(body.forward);
    let side = dot(body.right).abs();
    if !(forward > 3. && forward < 300.) {
        return 1.;
    }
    let width = (forward * 0.00333_f32) * 10. + 10.;
    if side < width {
        side / width
    } else {
        1.
    }
}
fn force(position: Vector, target: Vector) -> Vector {
    let x = target.x - position.x;
    let z = (-target.z) - (-position.z);
    let y = target.y - position.y;
    let distance = (((x * x + z * z) + y * y) as f64).sqrt() as f32;
    if !(distance > 0.) || !distance.is_finite() {
        return Vector {
            x: 0.,
            y: 0.,
            z: -0.,
        };
    }
    Vector {
        x: (x / distance) * 4000.,
        y: (y / distance) * 4000.,
        z: -((z / distance) * 4000.),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum MagnetPhase {
    Aim,
    Use,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MagnetState {
    phase: MagnetPhase,
    pub locked: bool,
    instance: u32,
    at_ms: f64,
    pub target_id: Option<String>,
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
#[serde(rename_all = "camelCase")]
pub struct MagnetEvent {
    kind: &'static str,
    at_ms: u32,
    instance: u32,
    #[serde(flatten)]
    action: MagnetAction,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Magnet {
    pub state: Option<MagnetState>,
    next_instance: u32,
    misfire: bool,
    events: Vec<MagnetEvent>,
}

impl MagnetState {
    fn peer<'a>(&self, peers: &'a [MagnetPeer]) -> Option<&'a MagnetPeer> {
        peers
            .iter()
            .find(|peer| Some(peer.id()) == self.target_id.as_deref())
    }
}

impl Magnet {
    pub fn target_position(&self, peers: &[MagnetPeer]) -> Option<[f64; 3]> {
        let state = self
            .state
            .as_ref()
            .filter(|state| state.phase == MagnetPhase::Use)?;
        Some(state.peer(peers)?.position)
    }
    pub fn aiming(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.phase == MagnetPhase::Aim)
    }
    pub fn aiming_or_using(&self) -> bool {
        self.state.is_some()
    }
    pub fn start_authoritative_use(&mut self, time: f64, target_id: Option<&str>, instance: u32) {
        self.state = Some(MagnetState {
            phase: MagnetPhase::Use,
            at_ms: time,
            target_id: target_id.map(str::to_owned),
            locked: true,
            instance,
        });
    }
    pub fn cancel(&mut self, time: f64) {
        if let Some(state) = self
            .state
            .take()
            .filter(|state| state.phase == MagnetPhase::Use)
        {
            self.events.push(MagnetEvent {
                kind: "magnet",
                at_ms: tick(time),
                instance: state.instance,
                action: MagnetAction::End,
            });
        }
    }
    pub fn update(&mut self, time: f64, body: MagnetBody, peers: &[MagnetPeer]) {
        let Some(state) = &mut self.state else {
            return;
        };
        if state.phase == MagnetPhase::Use {
            if time < state.at_ms || time - state.at_ms >= 3000. || state.peer(peers).is_none() {
                self.cancel(time);
            }
            return;
        }
        let mut target = state.peer(peers);
        let mut score = target.map_or(1., |peer| aim(body, Vector::new(peer.position)));
        for peer in peers {
            let candidate = aim(body, Vector::new(peer.position));
            if candidate < score {
                target = Some(peer);
                score = candidate;
            }
        }
        state.target_id = if score < 1. {
            target.map(|peer| peer.id().to_owned())
        } else {
            None
        };
        state.locked = score < 0.5;
    }
    pub fn press(
        &mut self,
        time: f64,
        body: MagnetBody,
        peers: &[MagnetPeer],
        available: bool,
        down: bool,
        consumed: bool,
    ) -> Result<bool, &'static str> {
        if !available {
            self.cancel(time);
            return Ok(false);
        }
        if down {
            if self.state.is_some() {
                return Ok(true);
            }
            if !consumed {
                return Ok(false);
            }
            self.next_instance = self
                .next_instance
                .checked_add(1)
                .ok_or("Magnet instance exhausted")?;
            self.state = Some(MagnetState {
                phase: MagnetPhase::Aim,
                locked: false,
                instance: self.next_instance,
                at_ms: time,
                target_id: None,
            });
            self.update(time, body, peers);
            return Ok(true);
        }
        if !self.aiming() {
            return Ok(false);
        }
        self.update(time, body, peers);
        if let Some(state) = self.state.as_mut().filter(|state| state.locked) {
            if let Some(target_id) = state.target_id.clone() {
                state.phase = MagnetPhase::Use;
                state.at_ms = time;
                self.events.push(MagnetEvent {
                    kind: "magnet",
                    at_ms: tick(time),
                    instance: state.instance,
                    action: MagnetAction::Begin { target_id },
                });
                return Ok(true);
            }
        }
        self.cancel(time);
        self.misfire = true;
        Ok(true)
    }
    pub fn select(body: MagnetBody, peers: &[MagnetPeer]) -> Option<&str> {
        let mut selected = None;
        let mut score = 1.;
        for peer in peers {
            let candidate = aim(body, Vector::new(peer.position));
            if candidate < score {
                score = candidate;
                selected = peer.id.as_deref();
            }
        }
        selected
    }
    pub fn apply(&mut self, command: MagnetCommand<'_>) -> Result<MagnetReply, &'static str> {
        match command {
            MagnetCommand::AuthoritativeUse {
                time,
                target_id,
                instance,
            } => self.start_authoritative_use(time, target_id, instance),
            MagnetCommand::Target { body, peers } => {
                return Ok(MagnetReply::Target(
                    Self::select(body, &peers).map(str::to_owned),
                ))
            }
            MagnetCommand::Press {
                time,
                body,
                peers,
                available,
                down,
                consumed,
            } => {
                return Ok(MagnetReply::Pressed(
                    self.press(time, body, &peers, available, down, consumed)?,
                ));
            }
            MagnetCommand::Update { time, body, peers } => self.update(time, body, &peers),
            MagnetCommand::Cancel(time) => self.cancel(time),
            MagnetCommand::Force { origin, peers } => {
                let force = self
                    .target_position(&peers)
                    .map_or(Vector::default(), |target| {
                        force(Vector::new(origin), Vector::new(target))
                    });
                return Ok(MagnetReply::Force(force));
            }
            MagnetCommand::Misfire => {
                return Ok(MagnetReply::Misfire(std::mem::take(&mut self.misfire)))
            }
            MagnetCommand::Effects => {
                return Ok(MagnetReply::Effects(std::mem::take(&mut self.events)))
            }
            MagnetCommand::Inventory(rank) => {
                return Ok(MagnetReply::Inventory(if rank > 1. { 5 } else { 6 }))
            }
        }
        Ok(MagnetReply::Empty)
    }
}

pub enum MagnetCommand<'a> {
    AuthoritativeUse {
        time: f64,
        target_id: Option<&'a str>,
        instance: u32,
    },
    Target {
        body: MagnetBody,
        peers: Vec<MagnetPeer>,
    },
    Press {
        time: f64,
        body: MagnetBody,
        peers: Vec<MagnetPeer>,
        available: bool,
        down: bool,
        consumed: bool,
    },
    Update {
        time: f64,
        body: MagnetBody,
        peers: Vec<MagnetPeer>,
    },
    Cancel(f64),
    Force {
        origin: [f64; 3],
        peers: Vec<MagnetPeer>,
    },
    Misfire,
    Effects,
    Inventory(f64),
}

impl<'a> MagnetCommand<'a> {
    pub fn from_wire(value: &'a Value) -> Result<Self, &'static str> {
        let time = number_or_zero(&value["time"]);
        let body = || MagnetBody::from_command(&value["body"]);
        let peers = || MagnetPeer::from_commands(&value["peers"]);
        match text_or_empty(&value["op"]) {
            "authoritative-use" => Ok(Self::AuthoritativeUse {
                time,
                target_id: value["targetId"].as_str(),
                instance: number_or_zero(&value["instance"]) as u32,
            }),
            "target" => Ok(Self::Target {
                body: body(),
                peers: peers(),
            }),
            "press" => Ok(Self::Press {
                time,
                body: body(),
                peers: peers(),
                available: boolean_or_nonzero(&value["available"]),
                down: boolean_or_nonzero(&value["down"]),
                consumed: boolean_or_nonzero(&value["consumed"]),
            }),
            "update" => Ok(Self::Update {
                time,
                body: body(),
                peers: peers(),
            }),
            "cancel" => Ok(Self::Cancel(time)),
            "force" => Ok(Self::Force {
                origin: position(&value["position"]),
                peers: peers(),
            }),
            "misfire" => Ok(Self::Misfire),
            "effects" => Ok(Self::Effects),
            "inventory" => Ok(Self::Inventory(number_or_zero(&value["rank"]))),
            _ => Err("Unknown magnet command"),
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum MagnetReply {
    Empty,
    Target(Option<String>),
    Pressed(bool),
    Force(Vector),
    Misfire(bool),
    Effects(Vec<MagnetEvent>),
    Inventory(u32),
}

//! Authoritative item-game client boundary. Service messages remain
//! authoritative; this owner orders them and owns local gates/timers/geometry.
use crate::wire::{number_or_zero, text_or_empty};
type Result<T> = core::Result<T>;
use crate::item_presentation::{
    self, ItemPresentation, ParticipantPoseCache, ParticipantPoseEntry, ReticleProjection,
};
use crate::magnet::{Magnet, MagnetBody, MagnetPeer, MagnetState};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeMap;
pub mod geometry;
mod inputs;
mod wire;
use inputs::RecoveryProfile;
use openkart_simulation::{
    app_runtime as core,
    race_driver::{Driver, DriverKernel, HitRecoveryProfile, RecoveryGrades},
};
use wire::{AcceptedEvent, ItemAction, ItemCommand, MapSource};

const GROUNDED_SLOT: usize = 222;

/// Resolve the target once during vehicle assembly. Classic mappings predate
/// profile labels but already use the single extension switch.
pub fn hit_recovery_profile(
    label: Option<&str>,
    classic: bool,
    extended: bool,
) -> HitRecoveryProfile {
    use RecoveryProfile::*;
    match label.and_then(RecoveryProfile::from_label) {
        Some(RecoveryV1) => HitRecoveryProfile::Early,
        Some(RecoveryV1Extended) => HitRecoveryProfile::EarlyExtended,
        Some(RecoveryV2) => HitRecoveryProfile::Mid,
        Some(RecoveryV2Extended) => HitRecoveryProfile::MidExtended,
        None if classic && extended => HitRecoveryProfile::EarlyExtended,
        None if classic => HitRecoveryProfile::Early,
        _ => HitRecoveryProfile::Late,
    }
}

/// A shared hit command can reach vehicles of different driving generations.
/// Only the special bombs have a separate late-generation gate. Their recovery
/// may be implicit (no independent duration row).
pub fn landing_boost(item: u32, authored_ms: Option<u32>) -> Option<(u32, RecoveryGrades)> {
    use RecoveryProfile::*;
    let threshold = |profiles: &[RecoveryProfile]| {
        profiles
            .iter()
            .position(|p| p.accepts_hit(item, false))
            .map(|i| i as u8)
    };
    let late = threshold(&[RecoveryV3, RecoveryV3Extended, RecoveryV3More])?;
    if matches!(item, 13 | 27 | 34) {
        Some((
            authored_ms.unwrap_or(0),
            RecoveryGrades {
                early: threshold(&[RecoveryV1, RecoveryV1Extended]),
                mid: threshold(&[RecoveryV2, RecoveryV2Extended]),
                late: Some(late),
            },
        ))
    } else {
        Some((authored_ms?, RecoveryGrades::uniform(late)))
    }
}

fn fround(v: f64) -> f64 {
    v as f32 as f64
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Participant {
    player_id: String,
    team: Option<u32>,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum RoomMode {
    #[default]
    Individual,
    Team,
}

#[derive(Deserialize)]
struct Definition {
    #[serde(default)]
    states: Vec<StateTiming>,
}
#[derive(Deserialize)]
struct StateTiming {
    #[serde(default)]
    name: String,
    #[serde(default)]
    life: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorityConfig {
    local_id: String,
    room_id: String,
    race_id: String,
    members: Vec<Participant>,
    roster: Vec<Participant>,
    definitions: BTreeMap<String, Definition>,
    cubes: Vec<[f64; 3]>,
    #[serde(default)]
    radius: f64,
    #[serde(default)]
    effects_only: bool,
    #[serde(default)]
    recovery_profile: RecoveryProfile,
    #[serde(default)]
    mode: RoomMode,
    fleet: Option<u32>,
    license_targets: Option<u32>,
    #[serde(default, deserialize_with = "read_start_pose")]
    start_pose: Option<ItemPose>,
    cube_eaten: Option<f64>,
}
#[derive(Clone, Copy)]
struct ItemPose {
    position: [f64; 3],
    basis: [[f64; 3]; 3],
    z_up_position: [f64; 3],
}

#[derive(Clone, Copy)]
pub struct ItemBody {
    aim: MagnetBody,
    position: Option<[f64; 3]>,
}

impl ItemBody {
    pub fn from_words(words: &[f64]) -> Self {
        let position = std::array::from_fn(|i| {
            let word = words[i];
            if word.is_finite() {
                word
            } else {
                0.
            }
        });
        Self {
            aim: MagnetBody::from_words(words),
            position: Some(position),
        }
    }

    pub fn position(self) -> [f64; 3] {
        self.position.unwrap_or_default()
    }

    #[cfg(test)]
    fn read(wire: &Value) -> Self {
        let position = &wire["position"];
        Self {
            aim: MagnetBody::from_command(wire),
            position: position.is_object().then(|| {
                [
                    number_or_zero(&position["x"]),
                    number_or_zero(&position["y"]),
                    number_or_zero(&position["z"]),
                ]
            }),
        }
    }
}

pub struct ParticipantPose {
    id: String,
    pose: Option<ItemPose>,
}

#[derive(Default)]
pub struct ItemParticipants {
    pub poses: Vec<ParticipantPose>,
    pub peers: Vec<MagnetPeer>,
}

pub type ItemPoseRow = (String, [f64; 3], [[f64; 3]; 3]);

impl ItemParticipants {
    pub fn from_native(rows: Vec<ItemPoseRow>) -> Self {
        let mut poses = Vec::with_capacity(rows.len());
        let mut peers = Vec::with_capacity(rows.len());
        for (id, position, basis) in rows {
            let z_up_position = [position[0], position[2], -position[1]];
            // The former JSON adapter turned nonfinite words into null. A
            // malformed anchor stays unavailable, while aim falls back per lane.
            let pose = position
                .iter()
                .chain(basis.iter().flatten())
                .all(|word| word.is_finite())
                .then_some(ItemPose {
                    position,
                    basis,
                    z_up_position,
                });
            peers.push(MagnetPeer::new(
                id.clone(),
                z_up_position.map(|value| if value.is_finite() { value } else { 0. }),
            ));
            poses.push(ParticipantPose { id, pose });
        }
        Self { poses, peers }
    }
}

pub struct ItemCommandFrame<'a> {
    pub input: &'a [f64],
    pub phase: u32,
    pub body: ItemBody,
    pub poses: &'a [ParticipantPose],
    pub peers: &'a [MagnetPeer],
    pub number_hypot3: fn(f64, f64, f64) -> f64,
}

fn read_start_pose<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<ItemPose>, D::Error> {
    let pose = Value::deserialize(deserializer)?;
    Ok(ItemAuthority::parse_pose_entry(&pose))
}
#[derive(Clone, Copy)]
struct ActiveStun {
    event: u32,
    item: u32,
    at: f64,
    until: f64,
}
struct EffectWindow {
    at: f64,
    until: f64,
}
struct RemoteAffect {
    player: String,
    effect: u32,
    scene: u32,
    node: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthorityStatus<'a> {
    now: f64,
    sequence: f64,
    using: bool,
    collecting: bool,
    aim: Option<f64>,
    magnet: &'a Option<MagnetState>,
    ufo_until: f64,
    devil_until: f64,
    stun_until: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EffectAnchor {
    handle: u32,
    anchor: [f64; 16],
    world_matrix: [f64; 16],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiProjectile {
    event_id: u32,
    position: [f64; 3],
}

#[derive(Serialize)]
pub struct AuthorityReply<'a> {
    value: CommandResult<'a>,
    state: AuthorityStatus<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum CommandResult<'a> {
    NoValue,
    Flag(bool),
    Escape(Option<inputs::EscapeCandidate>),
    Matrix([f64; 16]),
    Accepted(AcceptedEvent<'a>),
    Rejected {
        accepted: bool,
    },
    Target(Option<&'a str>),
    Prepared(f64),
    Use {
        request: Option<geometry::UseRequest<'a>>,
    },
    Released {
        #[serde(rename = "targetId")]
        target_id: String,
    },
    Effect(SpawnedEffect),
    Slots(Vec<i32>),
    Reticle(ReticleProjection),
    Render(RenderResult<'a>),
    Update(UpdateResult<'a>),
}

#[derive(Serialize)]
struct SpawnedEffect {
    handle: u32,
    at: f64,
    until: f64,
    anchor: [f64; 16],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RenderResult<'a> {
    expired: Vec<u32>,
    visible: Vec<u32>,
    audio_triggers: Vec<u32>,
    anchors: Vec<EffectAnchor>,
    eaten: Vec<bool>,
    selected: Option<&'a str>,
    aim_view: &'a Option<MagnetState>,
    visible_slots: Vec<i32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateResult<'a> {
    cube: Option<usize>,
    steering_inverted: bool,
    stun_ended: bool,
    magnet: &'a Option<MagnetState>,
    aim_view: &'a Option<MagnetState>,
    ai_projectiles: Vec<AiProjectile>,
    post_locked: bool,
}
pub struct ItemAuthority {
    config: AuthorityConfig,
    sequence: f64,
    now: f64,
    clock: Option<f64>,
    using: bool,
    prepared_item: Option<i32>,
    collecting: bool,
    predicted: BTreeMap<u32, f64>,
    retry_on_exit: std::collections::BTreeSet<u32>,
    reordered: bool,
    aim: Option<f64>,
    eaten: BTreeMap<u32, f64>,
    ufo_hits: BTreeMap<u32, f64>,
    ufo_area_until: f64,
    ufo_drag: Option<f64>,
    devil_until: f64,
    magnet: Magnet,
    stun_until: Option<f64>,
    stun: Option<ActiveStun>,
    recovery_armed: Option<u32>,
    inputs: inputs::Inputs,
    effects: BTreeMap<u32, EffectWindow>,
    next_effect: u32,
    remote_affects: Vec<RemoteAffect>,
    slot_lock: Option<Vec<f64>>,
    presentation: ItemPresentation,
}
impl AuthorityConfig {
    pub fn from_wire(config: &Value) -> Result<Self> {
        Self::deserialize(config).map_err(|_| "Invalid native item authority bindings")
    }
}

pub struct ItemRequest<'wire> {
    command: ItemCommand<'wire>,
    time: f64,
}

impl ItemAuthority {
    pub fn stats(&self) -> [f64; 6] {
        [
            self.eaten.len() as f64,
            self.effects.len() as f64,
            self.remote_affects.len() as f64,
            self.using as u8 as f64,
            self.collecting as u8 as f64,
            self.stun_until.is_some() as u8 as f64,
        ]
    }
    #[cfg(test)]
    fn new(config: &Value) -> Result<Self> {
        Self::from_config(AuthorityConfig::from_wire(config)?)
    }

    pub fn from_config(config: AuthorityConfig) -> Result<Self> {
        if !config.radius.is_finite()
            || config.radius < 0.
            || config
                .cubes
                .iter()
                .flatten()
                .any(|value| !value.is_finite())
        {
            return Err("Invalid native item authority bindings");
        }
        Ok(Self {
            config,
            sequence: 0.,
            now: 0.,
            clock: None,
            slot_lock: None,
            using: false,
            prepared_item: None,
            collecting: false,
            predicted: BTreeMap::new(),
            retry_on_exit: Default::default(),
            reordered: false,
            aim: None,
            eaten: BTreeMap::new(),
            ufo_hits: BTreeMap::new(),
            ufo_area_until: 0.,
            ufo_drag: None,
            devil_until: 0.,
            magnet: Magnet::default(),
            stun_until: None,
            stun: None,
            recovery_armed: None,
            inputs: Default::default(),
            effects: BTreeMap::new(),
            next_effect: 0,
            remote_affects: vec![],
            presentation: ItemPresentation::new(),
        })
    }
    pub fn license_targets(&self) -> Option<u32> {
        self.config.license_targets
    }
    pub fn fleet(&self) -> Option<u32> {
        self.config.fleet
    }
    fn life(&self, item: f64, name: &str) -> f64 {
        self.config
            .definitions
            .get(&(item as u32).to_string())
            .and_then(|definition| definition.states.iter().find(|state| state.name == name))
            .map_or(0., |state| state.life)
    }
    fn local(&self) -> &str {
        &self.config.local_id
    }
    fn parse_pose_entry(pose: &Value) -> Option<ItemPose> {
        if pose["position"].is_array() {
            let position = <[f64; 3]>::deserialize(&pose["position"]).ok()?;
            let basis = <[[f64; 3]; 3]>::deserialize(&pose["basis"]).ok()?;
            let z_up_position = [position[0], position[2], -position[1]];
            Some(ItemPose {
                position,
                basis,
                z_up_position,
            })
        } else if pose["position"].is_object()
            && pose["right"].is_object()
            && pose["forward"].is_object()
            && pose["up"].is_object()
        {
            let p = &pose["position"];
            let r = &pose["right"];
            let f = &pose["forward"];
            let u = &pose["up"];
            let z_up_position = [
                number_or_zero(&p["x"]),
                number_or_zero(&p["y"]),
                number_or_zero(&p["z"]),
            ];
            let position = [z_up_position[0], -z_up_position[2], z_up_position[1]];
            let basis = [
                [
                    number_or_zero(&r["x"]),
                    -number_or_zero(&r["z"]),
                    number_or_zero(&r["y"]),
                ],
                [
                    -number_or_zero(&f["x"]),
                    number_or_zero(&f["z"]),
                    -number_or_zero(&f["y"]),
                ],
                [
                    number_or_zero(&u["x"]),
                    -number_or_zero(&u["z"]),
                    number_or_zero(&u["y"]),
                ],
            ];
            Some(ItemPose {
                position,
                basis,
                z_up_position,
            })
        } else {
            None
        }
    }
    fn pose_cache<K: core::Kernel>(
        &self,
        driver: &mut DriverKernel<'_, K>,
        poses: &[ParticipantPose],
        body: ItemBody,
    ) -> Result<ParticipantPoseCache> {
        let mut cache = ParticipantPoseCache {
            poses: BTreeMap::new(),
            fallback_upright: item_presentation::identity_mat4(),
            fallback_raw: item_presentation::identity_mat4(),
        };
        if let Some(ItemPose {
            position: pos,
            basis,
            ..
        }) = self.config.start_pose
        {
            cache.fallback_upright = Driver::kart_anchor_from_client(pos, basis, true);
            cache.fallback_raw = Driver::kart_anchor_from_client(pos, basis, false);
        }
        let local_upright = driver.kart_anchor(true)?;
        let local_raw = driver.kart_anchor(false)?;
        let local_z_up = body
            .position
            .unwrap_or([local_raw[12], local_raw[14], -local_raw[13]]);
        cache.poses.insert(
            self.local().to_string(),
            ParticipantPoseEntry {
                anchor_upright: local_upright,
                anchor_raw: local_raw,
                z_up_position: local_z_up,
                present: true,
            },
        );
        let members = &self.config.members;
        for peer in poses {
            let peer_id = peer.id.as_str();
            if peer_id.is_empty() || peer_id == self.local() {
                continue;
            }
            if let Some(ItemPose {
                position: pos,
                basis,
                z_up_position: z_up_pos,
            }) = peer.pose
            {
                let present = members.iter().any(|member| member.player_id == peer_id);
                cache.poses.insert(
                    peer_id.to_string(),
                    ParticipantPoseEntry {
                        anchor_upright: Driver::kart_anchor_from_client(pos, basis, true),
                        anchor_raw: Driver::kart_anchor_from_client(pos, basis, false),
                        z_up_position: z_up_pos,
                        present,
                    },
                );
            }
        }
        Ok(cache)
    }

    #[cfg(test)]
    fn read_poses(wire: &Value) -> Vec<ParticipantPose> {
        wire.as_array()
            .into_iter()
            .flatten()
            .map(|row| ParticipantPose {
                id: text_or_empty(&row["id"]).to_owned(),
                pose: Self::parse_pose_entry(row),
            })
            .collect()
    }
    fn current_slots<K: core::Kernel>(&self, driver: &mut DriverKernel<'_, K>) -> Result<Vec<i32>> {
        let capacity = get_kernel(driver, 0, 308, 1)?[0] as usize;
        if capacity == 0 || capacity > 8 {
            return Ok(vec![]);
        }
        let raw = get_kernel(driver, 0, 240, capacity)?;
        Ok(raw.into_iter().map(|v| v as i32).collect())
    }
    fn peers(&self, all: &[MagnetPeer]) -> Vec<MagnetPeer> {
        let local_team = self
            .config
            .roster
            .iter()
            .find(|member| member.player_id == self.local())
            .map(|member| member.team);
        self.config
            .roster
            .iter()
            .filter(|member| {
                member.player_id != self.local()
                    && self
                        .config
                        .members
                        .iter()
                        .any(|present| present.player_id == member.player_id)
                    && (self.config.mode != RoomMode::Team || Some(member.team) != local_team)
            })
            .filter_map(|member| {
                all.iter()
                    .find(|peer| peer.id() == member.player_id)
                    .cloned()
            })
            .collect()
    }
    pub fn remote_affect(&self, player: &str, time: f64) -> Option<(u32, u32, f64)> {
        self.remote_affects.iter().find_map(|binding| {
            let window = self.effects.get(&binding.effect)?;
            if binding.player == player && time >= window.at && time < window.until {
                Some((binding.scene, binding.node, time - window.at))
            } else {
                None
            }
        })
    }
    pub fn target_position(&self, all: &[MagnetPeer]) -> Option<[f64; 3]> {
        self.magnet.target_position(&self.peers(all))
    }
    /// UFO target factor: 4^(main hits + active area hit), 1 when none is active.
    fn ufo_factor(&mut self, time: f64) -> f64 {
        self.ufo_hits.retain(|_, until| time < *until);
        if time >= self.ufo_area_until {
            self.ufo_area_until = 0.;
        }
        let count = self.ufo_hits.len() as i32 + (self.ufo_area_until > time) as i32;
        fround(4f64.powi(count))
    }
    fn ufo_hit<K: core::Kernel>(
        &mut self,
        driver: &mut DriverKernel<'_, K>,
        frost: f64,
        event: u32,
        until: f64,
        area: bool,
    ) -> Result<()> {
        if self.ufo_drag.is_none() {
            self.ufo_drag = Some(get_kernel(driver, 0, 73, 1)?[0] / frost);
        }
        if area {
            self.ufo_area_until = until;
        } else {
            self.ufo_hits.insert(event, until);
        }
        Ok(())
    }
    fn state(&self) -> AuthorityStatus<'_> {
        AuthorityStatus {
            now: self.now,
            sequence: self.sequence,
            using: self.using,
            collecting: self.collecting,
            aim: self.aim,
            magnet: &self.magnet.state,
            ufo_until: self
                .ufo_hits
                .values()
                .copied()
                .fold(self.ufo_area_until, f64::max),
            devil_until: self.devil_until,
            stun_until: self.stun_until,
        }
    }
    fn arm_recovery(&mut self) {
        if let Some(stun) = self.stun {
            self.arm_hit_recovery(stun.event, stun.item, stun.at, stun.until, false);
        }
    }
    fn arm_hit_recovery(
        &mut self,
        event: u32,
        item: u32,
        hit_at: f64,
        ready_at: f64,
        on_map: bool,
    ) {
        let profile = self.config.recovery_profile;
        if self.recovery_armed == Some(event) || !profile.accepts_hit(item, on_map) {
            return;
        }
        self.start_hit_recovery(
            event,
            hit_at,
            ready_at,
            self.life(item as f64, "AfterBoost"),
        );
    }
    fn start_hit_recovery(&mut self, event: u32, hit_at: f64, ready_at: f64, life: f64) {
        let profile = self.config.recovery_profile;
        let input_from = if profile.tracks_hit_input() {
            hit_at
        } else {
            ready_at
        };
        self.inputs.recovery.start(ready_at, life, input_from);
        self.recovery_armed = Some(event);
    }
    fn cancel_hit_recovery(&mut self, event: u32) {
        if self.config.recovery_profile.tracks_hit_input() && self.recovery_armed == Some(event) {
            self.inputs.recovery = Default::default();
        }
    }
    pub fn effects_only(&self) -> bool {
        self.config.effects_only
    }
    pub fn advance_input_edges(&mut self, edges: &[crate::input_edge::InputEdge], time: f64) {
        if self.stun_until.is_some_and(|until| time >= until) {
            self.arm_recovery();
        }
        if !self.effects_only() {
            for edge in edges {
                self.inputs.edge(edge.action as u32, edge.down != 0., time);
            }
        }
    }
    #[cfg(test)]
    fn command_kernel<K: core::Kernel>(
        &mut self,
        command: &Value,
        driver: &mut DriverKernel<'_, K>,
        input: &[f64],
        phase: u32,
        body: &Value,
    ) -> Result<Value> {
        self.command_with_body(
            command,
            driver,
            ItemCommandFrame {
                input,
                phase,
                body: ItemBody::read(body),
                poses: &Self::read_poses(&command["_itemPoses"]),
                peers: &MagnetPeer::from_commands(&command["_peers"]),
                number_hypot3: test_hypot3,
            },
        )
    }

    pub fn decode_command<'wire>(
        &self,
        wire: &'wire Value,
        poses: &[ParticipantPose],
    ) -> Result<ItemRequest<'wire>> {
        Ok(ItemRequest {
            time: number_or_zero(&wire["time"]),
            command: ItemCommand::read(wire, &self.config, self.sequence, poses)?,
        })
    }

    pub fn apply_request<K: core::Kernel, T>(
        &mut self,
        request: ItemRequest<'_>,
        driver: &mut DriverKernel<'_, K>,
        frame: ItemCommandFrame<'_>,
        publish: impl FnOnce(AuthorityReply<'_>) -> Result<T>,
    ) -> Result<T> {
        let peers = self.peers(frame.peers);
        let reply = self.apply_command(
            request.command,
            driver,
            ItemCommandFrame {
                peers: &peers,
                ..frame
            },
            request.time,
        )?;
        publish(reply)
    }

    #[cfg(test)]
    fn command_with_body<K: core::Kernel>(
        &mut self,
        wire: &Value,
        driver: &mut DriverKernel<'_, K>,
        frame: ItemCommandFrame<'_>,
    ) -> Result<Value> {
        let request = self.decode_command(wire, frame.poses)?;
        self.apply_request(request, driver, frame, |reply| {
            serde_json::to_value(reply).map_err(|_| "Invalid native item authority reply")
        })
    }

    fn reply<'a>(&'a self, value: CommandResult<'a>) -> AuthorityReply<'a> {
        AuthorityReply {
            value,
            state: self.state(),
        }
    }

    fn apply_command<'a, K: core::Kernel>(
        &'a mut self,
        command: ItemCommand<'a>,
        driver: &mut DriverKernel<'_, K>,
        frame: ItemCommandFrame<'a>,
        time: f64,
    ) -> Result<AuthorityReply<'a>> {
        let ItemCommandFrame {
            input,
            phase,
            body,
            poses,
            peers,
            number_hypot3,
        } = frame;
        let aim_body = body.aim;
        let mut result = CommandResult::NoValue;
        match command {
            ItemCommand::Input(edges) => {
                if self.stun_until.is_some_and(|until| time >= until) {
                    self.arm_recovery();
                }
                if !self.effects_only() {
                    for (action, down) in edges? {
                        self.inputs.edge(action, down, time);
                    }
                }
            }
            ItemCommand::EscapeCandidate => {
                if phase == 2 && !self.config.effects_only {
                    result = CommandResult::Escape(self.inputs.candidate(time));
                }
            }
            ItemCommand::RecoveryStart {
                at,
                life,
                input_from,
            } => {
                let profile = self.config.recovery_profile;
                let input_from = input_from
                    .filter(|&time| profile.tracks_hit_input() && time <= at)
                    .unwrap_or(at);
                self.inputs.recovery.start(at, life, input_from);
                if profile.tracks_hit_input() {
                    self.recovery_armed = None;
                }
            }
            ItemCommand::StunEnd { event, recover } => {
                self.inputs.remove(event);
                if self.stun.is_some_and(|row| row.event == event) {
                    if recover {
                        self.arm_recovery();
                    } else {
                        self.cancel_hit_recovery(event);
                    }
                    self.stun = None;
                    self.stun_until = None;
                }
            }
            ItemCommand::ReleaseEffect(handle) => {
                self.effects.remove(&handle);
                self.presentation.release_effect(handle);
                self.remote_affects
                    .retain(|binding| binding.effect != handle);
            }
            ItemCommand::Anchor(request) => {
                let anchor = if let Some(position) = request.position {
                    let p = position?;
                    [
                        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., p[0], p[1], p[2], 1.,
                    ]
                } else if request.player == self.local() {
                    driver.kart_anchor(request.upright)?
                } else {
                    let ItemPose {
                        position, basis, ..
                    } = match request.remote {
                        Some(pose) => pose.ok_or("Missing native item remote pose")?,
                        None => self
                            .config
                            .start_pose
                            .ok_or("Native item fallback pose missing")?,
                    };
                    Driver::kart_anchor_from_client(position, basis, request.upright)
                };
                result = CommandResult::Matrix(anchor);
            }
            ItemCommand::BindEffect(binding) => self.remote_affects.push(binding),
            ItemCommand::RemoteBasis(player) => {
                if let Some((scene, node, elapsed)) = self.remote_affect(player, time) {
                    result = CommandResult::Matrix(
                        driver
                            .kernel()
                            .scene_sample_authored_motion(scene, node, elapsed)?,
                    );
                }
            }

            ItemCommand::Clock(offset) => self.clock = Some(offset),
            ItemCommand::Room { members, mode } => {
                self.config.members = members;
                self.config.mode = mode;
            }
            ItemCommand::Receive(receipt) => {
                let Some(receipt) = receipt else {
                    return Ok(self.reply(CommandResult::Rejected { accepted: false }));
                };
                let own = receipt.own;
                let event = receipt.event;
                self.sequence = event.sequence;
                let at = self.clock.map_or(event.time, |offset| event.time - offset);
                let item = event.item;
                let action = event.action;
                let kit_count = event.kit_balance(own);
                let frost = driver.local_item_frost_factor();
                // Animal booster 31 shares the normal booster entry.
                if own && action == ItemAction::Cast && (item == 6. || item == 31.) {
                    let mut controls = input.to_vec();
                    controls[0] = 1.;
                    driver.input(&controls)?;
                    driver.kernel().command(27, 0., 0)?;
                }
                // Super shield and siren: 3000ms item boost (kernel op 91).
                if own
                    && !self.config.effects_only
                    && action == ItemAction::Cast
                    && (item == 18. || item == 24.)
                {
                    driver.input(input)?;
                    driver
                        .kernel()
                        .command(91, input[0], (item == 24.) as u32)?;
                }
                if own && !self.config.effects_only {
                    let inventory = event
                        .inventory
                        .ok_or("Missing authoritative item inventory")?;
                    let capacity = get_kernel(driver, 0, 308, 1)?[0] as usize;
                    let slots = inventory
                        .slots
                        .filter(|_| inventory.count == capacity)
                        .ok_or("Invalid authoritative item inventory")?;
                    put_kernel(driver, 0, 240, &slots)?;
                    let deadlines = (0..slots.len())
                        .map(|index| {
                            let deadline = event.deadlines.get(index).copied().unwrap_or(0.);
                            if deadline == 0. {
                                0.
                            } else {
                                self.clock.map_or(deadline, |offset| deadline - offset)
                            }
                        })
                        .collect();
                    self.presentation.slots.set_deadlines(deadlines);
                    if action == ItemAction::Reorder {
                        self.reordered = true;
                    }
                }
                if action == ItemAction::Collect {
                    let life = self
                        .config
                        .cube_eaten
                        .ok_or("Missing cube eaten lifetime")?;
                    let cube = event.cube;
                    self.predicted.remove(&cube);
                    self.eaten.insert(cube, at + life);
                }
                let local_target = event.local_target;
                if local_target
                    && action == ItemAction::Hit
                    && item == 25.
                    && matches!(event.source, MapSource::None)
                {
                    let life = self.life(item, "Affect");
                    driver.kernel().physics(|p| {
                        let velocity = p.body().velocity;
                        p.force_zone(at, life, velocity);
                        Ok(())
                    })?;
                }
                if local_target && action == ItemAction::Escape {
                    self.inputs.remove(event.event_id);
                    self.cancel_hit_recovery(event.event_id);
                }
                if local_target && action == ItemAction::Hit {
                    if let MapSource::Index(map) = event.source {
                        let life = self.life(item, "Affect");
                        self.inputs.begin(
                            item as u32,
                            event.event_id,
                            at,
                            life,
                            Some(map),
                            if event.escape_affect {
                                "EscapeAffect"
                            } else {
                                ""
                            },
                        );
                        if !event.escape_affect || !self.config.recovery_profile.tracks_hit_input()
                        {
                            self.arm_hit_recovery(event.event_id, item as u32, at, at + life, true);
                            if self.config.recovery_profile == RecoveryProfile::Classic
                                && self.recovery_armed == Some(event.event_id)
                            {
                                put_kernel(driver, 0, GROUNDED_SLOT, &[0.])?;
                            }
                        }
                    }
                }
                let mut ufo_cleared = false;
                if action == ItemAction::Cast && item == 12. && local_target {
                    ufo_cleared = self.ufo_factor(at) != 1.;
                    self.ufo_hits.clear();
                    self.ufo_area_until = 0.;
                    if let Some(drag) = self.ufo_drag.take() {
                        put_kernel(driver, 0, 73, &[fround(drag * frost)])?;
                    }
                }
                if event.area_ufo && local_target {
                    let life = self.life(item, "AreaAffect");
                    self.ufo_hit(driver, frost, event.event_id, at + life, true)?;
                    // itemBrakeUntilSpeed (runtime slot 93): 60 km/h in m/s.
                    put_kernel(driver, 0, 32 + 93, &[fround(60. / fround(3.6))])?;
                }
                if action == ItemAction::Cast && item == 5. && own {
                    self.magnet
                        .start_authoritative_use(at, event.first_target, event.event_id);
                }
                if action == ItemAction::Hit && local_target {
                    if item == 2. {
                        self.devil_until = at + self.life(item, "Affect");
                    }
                    if (item == 3. || item == 26.) && !event.area_ufo {
                        let life = receipt.affect_life.unwrap_or(self.life(item, "Affect"));
                        self.ufo_hit(driver, frost, event.event_id, at + life, false)?;
                    }
                }
                result = CommandResult::Accepted(AcceptedEvent {
                    kit_count,
                    accepted: true,
                    at,
                    own,
                    use_life: self.life(item, "Use"),
                    affect_life: self.life(item, "Affect"),
                    magnet: &self.magnet.state,
                    ufo_cleared,
                    steering_inverted: (action == ItemAction::Hit && local_target && item == 2.)
                        .then_some(true),
                });
            }
            ItemCommand::Target => {
                result = CommandResult::Target(Magnet::select(aim_body, peers));
            }
            ItemCommand::PrepareUse => {
                let item = get_kernel(driver, 0, 240, 1)?[0];
                if self.using
                    || phase != 2
                    || get_kernel(driver, 1, 14, 1)?[0] != 0.
                    || self.presentation.post_locks.blocked(time)
                    || !self.presentation.slots.is_ready(0, time)
                    || item < 0.
                    || (item == 6. || item == 31.) && input[0] <= 0.
                {
                    return Ok(self.reply(CommandResult::NoValue));
                }
                self.using = true;
                self.prepared_item = Some(item as i32);
                result = CommandResult::Prepared(item);
            }
            ItemCommand::Use(target) => {
                if (self.using && self.prepared_item.is_none())
                    || phase != 2
                    || get_kernel(driver, 1, 14, 1)?[0] != 0.
                    || self.presentation.post_locks.blocked(time)
                    || !self.presentation.slots.is_ready(0, time)
                {
                    return Ok(self.reply(CommandResult::Use { request: None }));
                }
                let item = get_kernel(driver, 0, 240, 1)?[0];
                if item < 0. || (item == 6. || item == 31.) && input[0] <= 0. {
                    return Ok(self.reply(CommandResult::Use { request: None }));
                }
                self.using = true;
                let target = target
                    .or_else(|| Magnet::select(aim_body, peers))
                    .unwrap_or("");
                if let Some(prepared) = self.prepared_item.take() {
                    if item as i32 != prepared {
                        return Err("Native item changed while release resources loaded");
                    }
                }
                let request = geometry::request(
                    driver,
                    item as i32,
                    self.life(item, "Use"),
                    self.config.radius,
                    target,
                )?;
                result = CommandResult::Use {
                    request: Some(request),
                };
            }
            ItemCommand::UseDone => {
                self.using = false;
                self.prepared_item = None;
            }
            ItemCommand::CollectDone => self.collecting = false,
            ItemCommand::CollectPredict(cube) => {
                let until = time + self.config.cube_eaten.unwrap_or_default();
                self.predicted.insert(cube, until);
                self.eaten.insert(cube, until);
            }
            ItemCommand::CollectReject(cube) => {
                if self.predicted.remove(&cube).is_some() {
                    self.eaten.remove(&cube);
                }
                self.retry_on_exit.insert(cube);
            }
            ItemCommand::ConsumeReorder => {
                result = CommandResult::Flag(self.reordered);
                self.reordered = false;
            }
            ItemCommand::Reorder => {
                if !self.using
                    && !self.presentation.post_locks.blocked(time)
                    && self.presentation.slots.is_ready(0, time)
                    && self.presentation.slots.is_ready(1, time)
                {
                    self.using = true;
                    result = CommandResult::Flag(true);
                } else {
                    result = CommandResult::Flag(false);
                }
            }
            ItemCommand::AimBegin(requested) => {
                let item = get_kernel(driver, 0, 240, 1)?[0];
                let accepted = !self.config.effects_only
                    && !self.using
                    && self.aim.is_none()
                    && phase == 2
                    && get_kernel(driver, 1, 14, 1)?[0] == 0.
                    && !self.presentation.post_locks.blocked(time)
                    && self.presentation.slots.is_ready(0, time)
                    && [5., 7., 32.].contains(&item)
                    && item == requested;
                if accepted {
                    self.aim = Some(item);
                    self.presentation.aim_confirmed = false;
                    let _ = self
                        .presentation
                        .aiming
                        .press(time, aim_body, peers, true, true, true);
                }
                result = CommandResult::Flag(accepted);
            }
            ItemCommand::AimConfirm => {
                self.presentation.aim_confirmed = self.aim.is_some();
                result = CommandResult::Flag(self.presentation.aim_confirmed);
            }
            ItemCommand::AimRelease => {
                if self.aim.is_some() {
                    self.presentation.aiming.update(time, aim_body, peers);
                }
                let target_id = self
                    .presentation
                    .aiming
                    .state
                    .as_ref()
                    .and_then(|s| {
                        if s.locked {
                            s.target_id.as_deref()
                        } else {
                            None
                        }
                    })
                    .unwrap_or("")
                    .to_string();
                self.aim = None;
                self.presentation.aim_confirmed = false;
                self.presentation.aiming.cancel(time);
                result = CommandResult::Released { target_id };
            }
            ItemCommand::Cancel => {
                self.aim = None;
                self.presentation.aim_confirmed = false;
                self.presentation.aiming.cancel(time);
            }
            ItemCommand::StunBegin(stun) => {
                if driver.item_contact_state()?.0 {
                    self.stun_until = Some(stun.until);
                    self.stun = Some(ActiveStun {
                        event: stun.event,
                        item: stun.item,
                        at: stun.at,
                        until: stun.until,
                    });
                    self.recovery_armed = None;
                    self.inputs
                        .begin(stun.item, stun.event, stun.at, stun.life, None, stun.phase);
                    let profile = self.config.recovery_profile;
                    if profile == RecoveryProfile::Classic {
                        self.inputs.recovery = Default::default();
                        // Mines and full rocket, dynamite and MovingUfo hits
                        // stamp the forward edge during Affect. AffectSmall only
                        // releases the driving suppression.
                        if [17, 45].contains(&stun.item)
                            || (stun.affect == "Affect"
                                && ([7, 32, 33].contains(&stun.item)
                                    || matches!(stun.item_class, "dynamite" | "movingUfo")))
                        {
                            let life = stun
                                .after_boost_life
                                .unwrap_or_else(|| self.life(stun.item as f64, "AfterBoost"));
                            put_kernel(driver, 0, GROUNDED_SLOT, &[0.])?;
                            self.start_hit_recovery(stun.event, stun.at, stun.until, life);
                        } else {
                            self.recovery_armed = Some(stun.event);
                        }
                    } else if profile.tracks_hit_input() {
                        self.inputs.recovery = Default::default();
                        if stun.phase == "EscapeAffect" {
                            self.recovery_armed = Some(stun.event);
                        } else {
                            self.arm_recovery();
                        }
                    }
                    result = CommandResult::Flag(true);
                } else {
                    result = CommandResult::Flag(false);
                }
            }
            ItemCommand::Effect(effect) => {
                let at = effect.at;
                let until = effect.until;
                self.next_effect = self
                    .next_effect
                    .checked_add(1)
                    .ok_or("Item effect generation exhausted")?;
                let handle = self.next_effect;
                self.effects.insert(handle, EffectWindow { at, until });
                let mut record = effect.record?;
                record.handle = handle;
                let anchor = record.anchor;
                self.presentation.spawn_effect(record);
                result = CommandResult::Effect(SpawnedEffect {
                    handle,
                    at,
                    until,
                    anchor,
                });
            }
            ItemCommand::UpdateEffect(patch) => {
                let updated = self
                    .presentation
                    .update_effect(patch.handle, |effect| patch.apply(effect));
                result = CommandResult::Flag(updated);
            }
            ItemCommand::MovingUfoSpawn(state) => {
                self.presentation.spawn_moving_ufo(state);
                result = CommandResult::Flag(true);
            }
            ItemCommand::MovingUfoRemove(event) => {
                self.presentation.remove_moving_ufo(event);
                result = CommandResult::Flag(true);
            }
            ItemCommand::PostLockEnter { event, at, life } => {
                self.presentation.post_locks.enter(event, at, life)?;
                let blocked = self.presentation.post_locks.blocked(time);
                if blocked != self.presentation.post_lock_applied {
                    self.slot_lock(driver, blocked)?;
                    self.presentation.post_lock_applied = blocked;
                }
                result = CommandResult::Flag(blocked);
            }
            ItemCommand::ResetPickup => {
                self.presentation.slots.reset();
                result = CommandResult::Flag(true);
            }
            ItemCommand::VisibleSlots => {
                let slots = self.current_slots(driver)?;
                result = CommandResult::Slots(self.presentation.slots.visible_slots(&slots, time));
            }
            ItemCommand::SlotReady(index) => {
                result = CommandResult::Flag(self.presentation.slots.is_ready(index, time));
            }
            ItemCommand::ProjectReticle(request) => {
                let poses = self.pose_cache(driver, poses, body)?;
                self.presentation.sync_poses(time, poses);
                let proj = self.presentation.project_target_reticle(
                    request.target,
                    request.phase,
                    &request.world_inverse,
                    &request.projection,
                    request.width,
                    request.height,
                );
                result = CommandResult::Reticle(proj);
            }
            ItemCommand::Render => {
                let profile = self.config.recovery_profile;
                if !self.config.effects_only
                    && (profile != RecoveryProfile::Classic
                        || (phase == 2 && driver.item_contact_state()?.0))
                    && self.inputs.recovery.update(
                        time,
                        get_kernel(driver, 0, GROUNDED_SLOT, 1)?[0] != 0.,
                        profile,
                    )
                {
                    driver.item_recovery_boost()?;
                }
                let poses = self.pose_cache(driver, poses, body)?;
                let (mut expired, visible, audio_triggers, anchors) = {
                    let frame = self.presentation.evaluate_before_view(time, poses);
                    let anchors: Vec<_> = frame
                        .anchors
                        .iter()
                        .map(|&(handle, anchor, world_matrix)| EffectAnchor {
                            handle,
                            anchor,
                            world_matrix,
                        })
                        .collect();
                    (
                        frame.expired.clone(),
                        frame.visible.clone(),
                        frame.audio_triggers.clone(),
                        anchors,
                    )
                };
                for (id, window) in &self.effects {
                    if time >= window.until && !expired.contains(id) {
                        expired.push(*id);
                    }
                }
                for id in &expired {
                    self.effects.remove(id);
                }
                self.remote_affects
                    .retain(|binding| self.effects.contains_key(&binding.effect));
                let visible_slots = self
                    .current_slots(driver)
                    .map(|slots| self.presentation.slots.visible_slots(&slots, time))
                    .unwrap_or_default();
                result = CommandResult::Render(RenderResult {
                    expired,
                    visible,
                    audio_triggers,
                    anchors,
                    eaten: (0..self.config.cubes.len())
                        .map(|i| {
                            self.eaten
                                .get(&(i as u32))
                                .is_some_and(|until| *until > time)
                        })
                        .collect(),
                    selected: self.aim.and_then(|_| Magnet::select(aim_body, peers)),
                    aim_view: if self.presentation.aim_confirmed {
                        &self.presentation.aiming.state
                    } else {
                        &self.magnet.state
                    },
                    visible_slots,
                });
            }
            ItemCommand::Update { steering } => {
                self.now = time;
                self.magnet.update(time, aim_body, peers);
                if self.aim.is_some() {
                    self.presentation.aiming.update(time, aim_body, peers);
                }
                let post_locked = if !self.config.effects_only {
                    let blocked = self.presentation.post_locks.blocked(time);
                    if blocked != self.presentation.post_lock_applied {
                        self.slot_lock(driver, blocked)?;
                        self.presentation.post_lock_applied = blocked;
                    }
                    blocked
                } else {
                    false
                };
                let poses = self.pose_cache(driver, poses, body)?;
                let ai_projectiles: Vec<_> = self
                    .presentation
                    .advance_projectiles(time, poses)
                    .iter()
                    .map(|&(event_id, position)| AiProjectile { event_id, position })
                    .collect();
                if let Some(drag) = self.ufo_drag {
                    let frost = driver.local_item_frost_factor();
                    let factor = self.ufo_factor(time);
                    put_kernel(driver, 0, 73, &[fround(drag * factor * frost)])?;
                    if factor == 1. {
                        self.ufo_drag = None;
                    }
                }
                let ended = self.stun_until.is_some_and(|until| time >= until);
                if ended {
                    self.arm_recovery();
                    self.stun_until = None;
                }
                let steering = steering.unwrap_or(time < self.devil_until);
                let mut cube = None;
                if !self.config.effects_only
                    && !self.collecting
                    && phase == 2
                    && get_kernel(driver, 1, 14, 1)?[0] == 0.
                {
                    let p = get_kernel(driver, 0, 0, 3)?;
                    let radius = self.config.radius;
                    for (index, values) in self.config.cubes.iter().enumerate() {
                        let distance =
                            number_hypot3(p[0] - values[0], -p[2] - values[1], p[1] - values[2]);
                        let index_id = index as u32;
                        if distance > radius {
                            self.retry_on_exit.remove(&index_id);
                            continue;
                        }
                        if self.retry_on_exit.contains(&index_id)
                            || self.predicted.contains_key(&index_id)
                            || self.eaten.get(&index_id).is_some_and(|until| *until > time)
                        {
                            continue;
                        }
                        if distance <= radius {
                            cube = Some(index);
                            self.collecting = true;
                            break;
                        }
                    }
                }
                result = CommandResult::Update(UpdateResult {
                    cube,
                    steering_inverted: steering,
                    stun_ended: ended,
                    magnet: &self.magnet.state,
                    aim_view: &self.presentation.aiming.state,
                    ai_projectiles,
                    post_locked,
                });
            }
            ItemCommand::PostLock(blocked) => {
                self.slot_lock(driver, blocked)?;
                self.presentation.post_lock_applied = blocked;
            }
            ItemCommand::Dispose => {
                self.using = false;
                self.prepared_item = None;
                self.collecting = false;
                self.reordered = false;
                self.predicted.clear();
                self.retry_on_exit.clear();
                self.eaten.clear();
                self.remote_affects.clear();
                self.devil_until = 0.;
                self.recovery_armed = None;
                self.inputs = Default::default();
                self.stun = None;
                self.stun_until = None;
                put_kernel(driver, 0, 125, &[0.])?;
                self.slot_lock(driver, false)?;
                self.ufo_hits.clear();
                self.ufo_area_until = 0.;
                if let Some(drag) = self.ufo_drag.take() {
                    let frost = driver.local_item_frost_factor();
                    put_kernel(driver, 0, 73, &[fround(drag * frost)])?;
                }
                self.magnet.cancel(self.now);
                self.effects.clear();
                self.presentation.dispose(self.now);
                self.aim = None;
            }
        }
        Ok(self.reply(result))
    }
    // The runtime owns the existing infected/post-effect clock. Store only the
    // flags required to undo its display lock; no second inventory or timer.
    fn slot_lock<K: core::Kernel>(
        &mut self,
        driver: &mut DriverKernel<'_, K>,
        blocked: bool,
    ) -> Result<()> {
        if blocked {
            let count = get_kernel(driver, 0, 308, 1)?[0] as usize;
            if !(1..=3).contains(&count) {
                return Err("Invalid native slot lock capacity");
            }
            if self.slot_lock.is_none() {
                self.slot_lock = Some(get_kernel(driver, 0, 245, count)?);
            }
            put_kernel(driver, 0, 245, &vec![1.; count])?;
        } else if let Some(saved) = &self.slot_lock {
            put_kernel(driver, 0, 245, saved)?;
            self.slot_lock = None;
        }
        Ok(())
    }
}

// These helpers keep the existing numerical column contract while the caller
// explicitly supplies the actual component context; no legacy World is chosen.
fn get_kernel<K: core::Kernel>(
    driver: &mut DriverKernel<'_, K>,
    kind: u32,
    offset: usize,
    count: usize,
) -> Result<Vec<f64>> {
    driver.kernel().buffer(1, kind, 0, offset, count, None)
}
fn put_kernel<K: core::Kernel>(
    driver: &mut DriverKernel<'_, K>,
    kind: u32,
    offset: usize,
    values: &[f64],
) -> Result<()> {
    driver
        .kernel()
        .buffer(1, kind, 0, offset, values.len(), Some(values))
        .map(|_| ())
}

#[cfg(test)]
fn test_hypot3(x: f64, y: f64, z: f64) -> f64 {
    core::hypot3([x, y, z])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_item_poses_preserve_legacy_anchors_and_magnet_fallback() {
        let basis = [[1., -0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let rows = vec![
            ("peer".into(), [12., -0., -3.], basis),
            ("broken".into(), [f64::INFINITY, 2., 3.], basis),
            ("broken".into(), [5., 6., 7.], basis),
        ];
        let wire = json!(rows
            .iter()
            .map(|(id, position, basis)| json!({"id":id,"position":position,"basis":basis}))
            .collect::<Vec<_>>());
        let participants = ItemParticipants::from_native(rows);
        let legacy = ItemAuthority::read_poses(&wire);
        for (native, old) in participants.poses.iter().zip(&legacy) {
            assert_eq!(native.id, old.id);
            assert_eq!(
                native.pose.map(|pose| pose.z_up_position.map(f64::to_bits)),
                old.pose.map(|pose| pose.z_up_position.map(f64::to_bits))
            );
        }

        let mut owner = ItemAuthority::new(&json!({
            "localId":"local","roomId":"r","raceId":"x","cubes":[],"definitions":{},
            "members":[{"playerId":"peer"},{"playerId":"broken"}],
            "roster":[{"playerId":"peer"},{"playerId":"broken"}],
            "startPose":{"position":{"x":9,"y":4,"z":2},"right":{"x":1},"forward":{"z":-1},"up":{"y":1}}
        })).unwrap();
        owner.magnet.start_authoritative_use(0., Some("broken"), 1);
        assert_eq!(
            owner.target_position(&participants.peers),
            Some([0., 3., -2.])
        );

        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(
                openkart_simulation::track::track_configure(1, 2, 0, 0, 0, 0),
                0
            );
            let mut raw = Driver::new(&[0.; 38], 0, None)?;
            let mut kernel = core::LegacyKernel;
            let mut driver = raw.with_kernel(&mut kernel);
            for (player, upright) in [("peer", false), ("missing", true), ("broken", false)] {
                let command = json!({"action":"anchor","player":player,"upright":upright});
                let native = owner.command_with_body(
                    &command,
                    &mut driver,
                    ItemCommandFrame {
                        input: &[0.; 8],
                        phase: 2,
                        body: ItemBody::from_words(&[0.; 18]),
                        poses: &participants.poses,
                        peers: &participants.peers,
                        number_hypot3: test_hypot3,
                    },
                );
                let mut legacy_command = command;
                legacy_command["_itemPoses"] = wire.clone();
                let old =
                    owner.command_kernel(&legacy_command, &mut driver, &[0.; 8], 2, &json!({}));
                assert_eq!(native, old);
                match player {
                    "missing" => assert_eq!(native?["value"][12], 9.),
                    "broken" => assert_eq!(native, Err("Missing native item remote pose")),
                    _ => assert_eq!(native?["value"][12], 12.),
                }
            }
            Ok::<(), &'static str>(())
        })
        .unwrap();
    }

    #[test]
    fn dispose_releases_pending_resources_and_all_transient_gates() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world,||{
            core::prepare();assert_eq!(openkart_simulation::track::track_configure(1,2,0,0,0,0),0);
            core::buffer(1,0,0,73,1,Some(&[1.]))?;
            let mut raw=Driver::new(&[0.;38],0,None)?;let mut kernel=core::LegacyKernel;let mut driver=raw.with_kernel(&mut kernel);
            let mut o=ItemAuthority::new(&json!({"localId":"a","roomId":"r","raceId":"x","roster":[],"members":[],"cubes":[],"radius":1,"definitions":{}}))?;
            o.using=true;o.prepared_item=Some(8);o.collecting=true;o.reordered=true;
            o.predicted.insert(0,2000.);o.retry_on_exit.insert(0);o.eaten.insert(0,2000.);
            o.remote_affects.push(RemoteAffect {player:"ai-0".into(),effect:1,scene:2,node:3});o.devil_until=2000.;o.recovery_armed=Some(1);
            let reply=o.command_kernel(&json!({"action":"dispose"}),&mut driver,&[0.;8],2,&json!({}))?;
            assert_eq!(reply["state"]["using"],false);assert_eq!(reply["state"]["collecting"],false);
            assert_eq!(o.stats(),[0.;6]);assert!(o.prepared_item.is_none()&&o.predicted.is_empty()&&o.retry_on_exit.is_empty());
            assert!(!o.reordered&&o.devil_until==0.&&o.recovery_armed.is_none());
            Ok::<(), &'static str>(())
        }).unwrap();
    }
    #[test]
    fn native_item_edges_escape_and_before_draw_recovery_share_the_driver() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world,||{
            core::prepare();assert_eq!(openkart_simulation::track::track_configure(1,2,0,0,0,0),0);
            core::buffer(1,0,0,308,1,Some(&[2.]))?;
            let mut raw=Driver::new(&[0.;38],0,None)?;let mut kernel=core::LegacyKernel;let mut driver=raw.with_kernel(&mut kernel);
            let mut owner=ItemAuthority::new(&json!({"localId":"a","roomId":"r","raceId":"x","roster":[],"members":[],"cubes":[],"radius":1,"definitions":{"17":{"states":[{"name":"AfterBoost","life":3000}]},"37":{"states":[{"name":"Affect","life":2000}]}}}))?;
            assert_eq!(driver.item_contact_state()?,(true,false));driver.map_item_affect(true,true)?;assert_eq!(driver.item_contact_state()?,(true,true));driver.map_item_affect(false,true)?;assert_eq!(driver.item_contact_state()?,(false,true));driver.map_item_affect(false,false)?;driver.map_item_affect(true,false)?;
            let mut call=|value:Value,driver:&mut DriverKernel<'_,core::LegacyKernel>|owner.command_kernel(&value,driver,&[0.;8],2,&json!({}));
            call(json!({"action":"stun-begin","item":17,"eventId":7,"at":8000,"life":2000,"until":10000}),&mut driver)?;
            call(json!({"action":"input","time":10000,"transitions":[{"action":2,"down":true}]}),&mut driver)?;
            assert_eq!(call(json!({"action":"update","time":10000}),&mut driver)?["value"]["stunEnded"],true);
            call(json!({"action":"stun-end","eventId":7,"recover":true}),&mut driver)?;
            driver.input(&[1.,0.,0.,0.,0.])?;
            put_kernel(&mut driver,0,222,&[1.])?;call(json!({"action":"render","time":10000}),&mut driver)?;
            assert_eq!(get_kernel(&mut driver,1,35,1)?,vec![1.]);assert_eq!(get_kernel(&mut driver,0,67,2)?,vec![1.,1000.]);
            put_kernel(&mut driver,0,68,&[900.])?;call(json!({"action":"render","time":10500}),&mut driver)?;assert_eq!(get_kernel(&mut driver,0,68,1)?,vec![1000.]);
            put_kernel(&mut driver,0,68,&[900.])?;call(json!({"action":"render","time":10501}),&mut driver)?;assert_eq!(get_kernel(&mut driver,0,68,1)?,vec![900.]);
            call(json!({"action":"stun-begin","item":4,"eventId":8,"at":18000,"life":2000,"until":20000}),&mut driver)?;
            for _ in 0..7{call(json!({"action":"input","time":18100,"transitions":[{"action":0,"down":true},{"action":1,"down":false}]}),&mut driver)?;}
            assert!(call(json!({"action":"escape-candidate","time":18999}),&mut driver)?["value"].is_null());
            assert_eq!(call(json!({"action":"escape-candidate","time":19000}),&mut driver)?["value"],json!({"item":4,"eventId":8,"strokes":7}));
            call(json!({"action":"stun-end","eventId":8}),&mut driver)?;
            call(json!({"action":"clock","offsetMs":0}),&mut driver)?;
            call(json!({"action":"receive","event":{"roomId":"r","raceId":"x","playerId":"a","sequence":1,"eventId":9,"action":"hit","item":37,"mapItem":3,"targets":["a"],"slots":[-1,-1],"atMs":20000}}),&mut driver)?;
            for _ in 0..11{call(json!({"action":"input","time":20100,"transitions":[{"action":1,"down":true}]}),&mut driver)?;}
            assert_eq!(call(json!({"action":"escape-candidate","time":21000}),&mut driver)?["value"],json!({"item":37,"eventId":9,"strokes":11,"mapItem":3}));
            put_kernel(&mut driver,0,125,&[16.])?;call(json!({"action":"dispose"}),&mut driver)?;assert_eq!(get_kernel(&mut driver,0,125,1)?,vec![0.]);
            assert!(call(json!({"action":"escape-candidate","time":21000}),&mut driver)?["value"].is_null());
            Ok::<(), &'static str>(())
        }).unwrap();
    }
    #[test]
    fn classic_landing_recovery_uses_the_hit_edge_only_for_eligible_affects() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(openkart_simulation::track::track_configure(1, 2, 0, 0, 0, 0), 0);
            core::buffer(1, 0, 0, 308, 1, Some(&[2.]))?;
            let mut raw = Driver::new(&[0.; 38], 0, None)?;
            let mut kernel = core::LegacyKernel;
            let mut driver = raw.with_kernel(&mut kernel);
            let mut owner = ItemAuthority::new(&json!({
                "localId":"a", "roomId":"r", "raceId":"x", "roster":[], "members":[],
                "cubes":[], "recoveryProfile":"classic", "definitions":{
                    "17":{"states":[{"name":"Affect","life":1000},{"name":"AfterBoost","life":3000}]}
                }
            }))?;
            let mut command = |driver: &mut DriverKernel<'_, core::LegacyKernel>, value: Value| {
                owner.command_kernel(&value, driver, &[0.; 8], 2, &json!({}))
            };
            for (index, (item, class, affect, recover, key_offset, expected)) in [
                (7, "rocket", "Affect", true, -250., true),
                (32, "goldRocket", "Affect", true, -251., false),
                (33, "guideRocket", "Affect", false, -200., false),
                (7, "rocket", "AffectSmall", true, -200., false),
                (0, "dynamite", "Affect", true, -200., true),
                (0, "movingUfo", "Affect", true, -200., true),
                (4, "waterFly", "Affect", true, -200., false),
                (9, "waterBomb", "Affect", true, -200., false),
                (37, "waterMine", "Affect", true, -200., false),
                (45, "duckMine", "Affect", true, -200., true),
            ].into_iter().enumerate() {
                let event = index + 1;
                let at = event as f64 * 5000.;
                let until = at + 1000.;
                let landing = until + 100.;
                put_kernel(&mut driver, 0, GROUNDED_SLOT, &[1.])?;
                command(&mut driver, json!({"action":"stun-begin", "eventId":event,
                    "item":item, "itemClass":class, "affect":affect,
                    "at":at,"until":until,"life":1000,"afterBoostLife":3000}))?;
                if expected {
                    assert_eq!(get_kernel(&mut driver, 0, GROUNDED_SLOT, 1)?, [0.]);
                }
                command(&mut driver, json!({"action":"input", "time":landing + key_offset,
                    "transitions":[{"action":2,"down":true}]}))?;
                command(&mut driver, json!({"action":"stun-end", "eventId":event, "recover":recover}))?;
                driver.input(&[1.,0.,0.,0.,0.])?;
                put_kernel(&mut driver, 0, GROUNDED_SLOT, &[0.])?;
                put_kernel(&mut driver, 0, 68, &[0.])?;
                command(&mut driver, json!({"action":"render", "time":until}))?;
                assert_eq!(get_kernel(&mut driver, 0, 68, 1)?, [0.]);
                put_kernel(&mut driver, 0, GROUNDED_SLOT, &[1.])?;
                for (time, boosted) in [(landing, expected), (landing + 500., expected), (landing + 501., false)] {
                    put_kernel(&mut driver, 0, 68, &[0.])?;
                    command(&mut driver, json!({"action":"render", "time":time}))?;
                    assert_eq!(get_kernel(&mut driver, 0, 68, 1)?, [if boosted { 1000. } else { 0. }],
                        "item {item} ({class}) {affect} at {time}");
                }
            }
            command(&mut driver, json!({"action":"clock","offsetMs":0}))?;
            command(&mut driver, json!({"action":"receive","event":{
                "roomId":"r","raceId":"x","playerId":"a","sequence":1,"eventId":50,
                "action":"hit","item":17,"mapItem":0,"targets":["a"],"slots":[-1,-1],"atMs":60000
            }}))?;
            assert_eq!(get_kernel(&mut driver, 0, GROUNDED_SLOT, 1)?, [0.]);
            command(&mut driver, json!({"action":"input","time":60850,
                "transitions":[{"action":2,"down":true}]}))?;
            driver.map_item_affect(false, true)?;
            put_kernel(&mut driver, 0, GROUNDED_SLOT, &[1.])?;
            command(&mut driver, json!({"action":"render","time":61000}))?;
            assert_eq!(get_kernel(&mut driver, 0, 68, 1)?, [0.]);
            driver.map_item_affect(false, false)?;
            command(&mut driver, json!({"action":"render","time":61100}))?;
            assert_eq!(get_kernel(&mut driver, 0, 68, 1)?, [1000.]);
            put_kernel(&mut driver, 0, GROUNDED_SLOT, &[1.])?;
            let hidden = command(&mut driver, json!({"action":"receive","event":{
                "roomId":"r","raceId":"x","playerId":"a","sequence":2,"eventId":51,
                "action":"hit","item":17,"mapItem":0,"mapKind":"mineHidden",
                "targets":["a"],"slots":[-1,-1],"atMs":62000
            }}))?;
            assert_eq!(hidden["value"]["accepted"], true);
            assert_eq!(get_kernel(&mut driver, 0, GROUNDED_SLOT, 1)?, [1.]);
            command(&mut driver, json!({"action":"dispose"}))?;
            put_kernel(&mut driver, 0, 68, &[0.])?;
            command(&mut driver, json!({"action":"render","time":62100}))?;
            assert_eq!(get_kernel(&mut driver, 0, 68, 1)?, [0.]);
            Ok::<(), &'static str>(())
        }).unwrap();
    }
    #[test]
    fn recovery_v3_more_arms_an_accepted_time_bomb_and_only_requests_one_boost() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(
                openkart_simulation::track::track_configure(1, 2, 0, 0, 0, 0),
                0
            );
            for (profile, expected) in [
                ("recovery-v3", 0.),
                ("recovery-v3-extended", 0.),
                ("recovery-v3-more", 1.),
            ] {
                let mut raw = Driver::new(&[0.; 38], 0, None)?;
                let mut kernel = core::LegacyKernel;
                let mut driver = raw.with_kernel(&mut kernel);
                put_kernel(&mut driver, 0, 67, &[0., 0.])?;
                put_kernel(&mut driver, 1, 35, &[0.])?;
                let mut owner = ItemAuthority::new(&json!({
                    "localId":"a", "roomId":"r", "raceId":"x", "roster":[], "members":[],
                    "cubes":[], "definitions":{}, "recoveryProfile":profile,
                }))?;
                let mut call = |value: Value, driver: &mut DriverKernel<'_, core::LegacyKernel>| {
                    owner.command_kernel(&value, driver, &[0.; 8], 2, &json!({}))
                };
                assert_eq!(
                    call(
                        json!({"action":"stun-begin","item":13,"eventId":7,
                    "at":8000,"life":2000,"until":10000}),
                        &mut driver
                    )?["value"],
                    true
                );
                call(
                    json!({"action":"input","time":8500,
                    "transitions":[{"action":2,"down":true}]}),
                    &mut driver,
                )?;
                driver.input(&[1.,0.,0.,0.,0.])?;
                put_kernel(&mut driver, 0, 222, &[1.])?;
                call(json!({"action":"render","time":9999}), &mut driver)?;
                assert_eq!(get_kernel(&mut driver, 1, 35, 1)?, [0.]);
                call(
                    json!({"action":"stun-end","eventId":7,"recover":true}),
                    &mut driver,
                )?;
                call(json!({"action":"render","time":10000}), &mut driver)?;
                assert_eq!(get_kernel(&mut driver, 1, 35, 1)?, [expected]);
                put_kernel(&mut driver, 0, 68, &[900.])?;
                call(json!({"action":"render","time":10001}), &mut driver)?;
                assert_eq!(get_kernel(&mut driver, 0, 68, 1)?, [900.]);
            }
            Ok::<(), &'static str>(())
        })
        .unwrap();
    }
    #[test]
    fn ufo_and_local_effects_share_native_drag_and_ignore_host_factor() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(openkart_simulation::track::track_configure(1, 2, 0, 0, 0, 0), 0);
            core::buffer(1, 0, 0, 73, 1, Some(&[3.]))?;
            let mut driver = Driver::new(&[0.; 38], 0, None)?;
            let mut kernel = core::LegacyKernel;
            let mut driver = driver.with_kernel(&mut kernel);
            let mut owner = ItemAuthority::new(&json!({"localId":"a","roomId":"r","raceId":"x","roster":[],"members":[],"definitions":{},"cubes":[],"radius":1}))?;
            driver.local_item_hit("frost", 1, 200., None)?;
            owner.ufo_hit(&mut driver, 2., 10, 500., false)?;
            driver.local_item_hit("tombStone", 2, 300., None)?;
            for (time, expected) in [(150.,144.), (200.,72.), (300.,12.), (500.,3.)] {
                owner.command_kernel(&json!({"action":"update","time":time,"frost":999}), &mut driver, &[0.;8], 2, &json!({}))?;
                driver.local_item_update(time)?;
                assert_eq!(get_kernel(&mut driver, 0, 73, 1)?[0], expected);
            }
            driver.local_item_hit("frost", 3, 1000., None)?;
            owner.ufo_hit(&mut driver, 2., 11, 900., false)?;
            owner.command_kernel(&json!({"action":"update","time":700,"frost":999}), &mut driver, &[0.;8], 2, &json!({}))?;
            assert_eq!(get_kernel(&mut driver, 0, 73, 1)?[0], 24.);
            owner.command_kernel(&json!({"action":"dispose","frost":999}), &mut driver, &[0.;8], 2, &json!({}))?;
            driver.dispose_local_items()?;
            assert_eq!(get_kernel(&mut driver, 0, 73, 1)?[0], 3.);
            Ok::<(), &'static str>(())
        }).unwrap();
    }
    #[test]
    fn ufo_effects_stack_and_expire() {
        let mut a = ItemAuthority::new(&json!({"localId":"a","roomId":"r","raceId":"x","roster":[],"members":[],"definitions":{},"cubes":[],"radius":1})).unwrap();
        assert_eq!(a.ufo_factor(0.), 1.);
        a.ufo_hits.insert(1, 100.);
        a.ufo_hits.insert(2, 50.);
        a.ufo_area_until = 80.;
        assert_eq!(a.ufo_factor(10.), 64.);
        assert_eq!(a.ufo_factor(60.), 16.);
        assert_eq!(a.ufo_factor(90.), 4.);
        assert_eq!(a.ufo_factor(100.), 1.);
        assert!(a.ufo_hits.is_empty());
    }
    #[test]
    fn item_presentation_ecs_drives_slots_post_lock_projectiles_audio_and_reticle() {
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            assert_eq!(openkart_simulation::track::track_configure(1, 2, 0, 0, 0, 0), 0);
            core::buffer(1, 0, 0, 308, 1, Some(&[2.]))?;
            let mut raw = Driver::new(&[0.; 38], 0, None)?;
            let mut kernel = core::LegacyKernel;
            let mut driver = raw.with_kernel(&mut kernel);
            let mut owner = ItemAuthority::new(&json!({
                "localId": "a",
                "roomId": "r",
                "raceId": "x",
                "mode": "individual",
                "roster": [{"playerId": "a"}, {"playerId": "b"}],
                "members": [{"playerId": "a"}, {"playerId": "b"}],
                "cubes": [],
                "radius": 1,
                "cubeEaten": 2000,
                "definitions": {}
            }))?;
            let body = json!({
                "position": {"x": 0.0, "y": 0.0, "z": 0.0},
                "forward": {"x": 0.0, "y": 0.0, "z": -1.0},
                "right": {"x": 1.0, "y": 0.0, "z": 0.0}
            });
            let peers = json!([{"id": "b", "position": {"x": 0.0, "y": 0.0, "z": -50.0}}]);
            let item_poses = json!([{
                "id": "b",
                "position": [0.0, 50.0, 0.0],
                "basis": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            }]);

            // 1. Receive slots with slotReadyAt -> gates prepare-use & visible-slots
            owner.command_kernel(
                &json!({
                    "action": "receive",
                    "time": 1000,
                    "event": {
                        "roomId": "r",
                        "raceId": "x",
                        "playerId": "a",
                        "sequence": 1,
                        "eventId": 1,
                        "action": "collect",
                        "item": 7,
                        "cube": 0,
                        "targets": [],
                        "slots": [7, -1],
                        "slotReadyAt": [1500, 0],
                        "atMs": 1000
                    }
                }),
                &mut driver,
                &[0.; 8],
                2,
                &body,
            )?;
            let vis_early = owner.command_kernel(&json!({"action": "visible-slots", "time": 1500}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(vis_early["value"], json!([-1, -1]));
            let prep_early = owner.command_kernel(&json!({"action": "prepare-use", "time": 1499}), &mut driver, &[0.; 8], 2, &body)?;
            assert!(prep_early["value"].is_null());
            let vis_ready = owner.command_kernel(&json!({"action": "visible-slots", "time": 1501}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(vis_ready["value"], json!([7, -1]));

            // 2. Post-lock window automatically locks/unlocks kernel slots on update
            owner.command_kernel(
                &json!({"action": "post-lock-enter", "time": 2000, "eventId": 2, "at": 2000, "life": 5000}),
                &mut driver,
                &[0.; 8],
                2,
                &body,
            )?;
            assert_eq!(get_kernel(&mut driver, 0, 245, 2)?, vec![1., 1.]);
            let upd_locked = owner.command_kernel(&json!({"action": "update", "time": 4999, "_peers": peers, "_itemPoses": item_poses}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(upd_locked["value"]["postLocked"], true);
            let upd_unlocked = owner.command_kernel(&json!({"action": "update", "time": 5000, "_peers": peers, "_itemPoses": item_poses}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(upd_unlocked["value"]["postLocked"], false);
            assert_eq!(get_kernel(&mut driver, 0, 245, 2)?, vec![0., 0.]);

            // 3. Aim begin/confirm/update/reticle/release using same-World peers
            let aim_ok = owner.command_kernel(&json!({"action": "aim-begin", "time": 5100, "item": 7, "_peers": peers}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(aim_ok["value"], true);
            owner.command_kernel(&json!({"action": "aim-confirm", "time": 5100}), &mut driver, &[0.; 8], 2, &body)?;
            owner.command_kernel(&json!({"action": "update", "time": 5150, "_peers": peers, "_itemPoses": item_poses}), &mut driver, &[0.; 8], 2, &body)?;
            let rel = owner.command_kernel(&json!({"action": "aim-release", "time": 5200, "_peers": peers}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(rel["value"]["targetId"], "b");

            // 4. Effect registration (follow + rocket + movingUfo) -> batched render + one-shot audioTriggers
            let fx = owner.command_kernel(
                &json!({
                    "action": "effect",
                    "time": 6000,
                    "at": 6000,
                    "life": 1000,
                    "eventId": 10,
                    "player": "b",
                    "mode": "follow",
                    "upright": true,
                    "hasAudio": true
                }),
                &mut driver,
                &[0.; 8],
                2,
                &body,
            )?;
            let handle = fx["value"]["handle"].as_u64().unwrap();
            let r1 = owner.command_kernel(&json!({"action": "render", "time": 6100, "_peers": peers, "_itemPoses": item_poses}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(r1["value"]["audioTriggers"], json!([handle]));
            assert_eq!(r1["value"]["visible"], json!([handle]));
            assert_eq!(r1["value"]["anchors"][0]["anchor"][13], 50.0);
            let r2 = owner.command_kernel(&json!({"action": "render", "time": 6200, "_peers": peers, "_itemPoses": item_poses}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(r2["value"]["audioTriggers"], json!([]));

            // 5. Static explosion & rolling bomb update-effect preserve world anchors across render
            let exp_anchor = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 12., 34., 5., 1.];
            let exp = owner.command_kernel(
                &json!({
                    "action": "effect",
                    "time": 6200,
                    "at": 6200,
                    "life": 1000,
                    "eventId": 11,
                    "player": "b",
                    "mode": "static",
                    "position": [12.0, 34.0, 5.0],
                    "anchor": exp_anchor,
                    "inWorld": true
                }),
                &mut driver,
                &[0.; 8],
                2,
                &body,
            )?;
            let exp_handle = exp["value"]["handle"].as_u64().unwrap();
            owner.command_kernel(
                &json!({
                    "action": "update-effect",
                    "time": 6200,
                    "handle": exp_handle,
                    "anchor": exp_anchor,
                    "upright": false,
                    "inWorld": true
                }),
                &mut driver,
                &[0.; 8],
                2,
                &body,
            )?;
            let roll = owner.command_kernel(
                &json!({
                    "action": "effect",
                    "time": 6200,
                    "at": 6200,
                    "life": 1000,
                    "eventId": 12,
                    "player": "b",
                    "mode": "follow",
                    "upright": true
                }),
                &mut driver,
                &[0.; 8],
                2,
                &body,
            )?;
            let roll_handle = roll["value"]["handle"].as_u64().unwrap();
            let roll_anchor = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 77., 88., 9., 1.];
            owner.command_kernel(
                &json!({
                    "action": "update-effect",
                    "time": 6200,
                    "handle": roll_handle,
                    "mode": "static",
                    "anchor": roll_anchor,
                    "inWorld": true
                }),
                &mut driver,
                &[0.; 8],
                2,
                &body,
            )?;
            let r3 = owner.command_kernel(&json!({"action": "render", "time": 6250, "_peers": peers, "_itemPoses": item_poses}), &mut driver, &[0.; 8], 2, &body)?;
            let anchors = r3["value"]["anchors"].as_array().unwrap();
            let exp_out = anchors.iter().find(|row| row["handle"].as_u64() == Some(exp_handle)).unwrap();
            assert_eq!(exp_out["anchor"], json!(exp_anchor));
            let roll_out = anchors.iter().find(|row| row["handle"].as_u64() == Some(roll_handle)).unwrap();
            assert_eq!(roll_out["anchor"], json!(roll_anchor));

            // 6. Dispose clears all presentation entities and timers
            owner.command_kernel(&json!({"action": "dispose", "time": 6300}), &mut driver, &[0.; 8], 2, &body)?;
            assert_eq!(owner.presentation.active_effect_count(), 0);
            assert_eq!(owner.presentation.active_ufo_count(), 0);
            Ok::<(), &'static str>(())
        }).unwrap();
    }
}

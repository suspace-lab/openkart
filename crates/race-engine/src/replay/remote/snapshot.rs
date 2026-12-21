use super::{error, f};
use crate::replay::codec::{self, MotionPayload};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Number, Value};

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::replay) struct Snapshot {
    pub(super) position: Vec<f64>,
    pub(super) quaternion: [f64; 4],
    pub(super) linear_velocity: Vec<f64>,
    pub(super) angular_velocity: Vec<f64>,
    #[serde(rename = "vector5C")]
    pub(super) vector_5c: Vec<f64>,
    #[serde(rename = "vector68")]
    pub(super) vector_68: Vec<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tick: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flags: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secondary_quaternion: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) collision: Option<MotionCollision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    race_progress: Option<MotionProgress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    routing: Option<MotionRouting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) visual_scale: Option<VisualScale>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "present"
    )]
    pub(in crate::replay) presentation: Option<Option<Presentation>>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "present"
    )]
    pub(super) reset_started_at: Option<Option<Number>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scalar74: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scalar78: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "word7C")]
    word_7c: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "byte7E")]
    byte_7e: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    word80: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    word84: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scalar88: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "scalar8C")]
    scalar_8c: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    byte90: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    word94: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    byte98: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "word9C")]
    word_9c: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "byteA0")]
    byte_a0: Option<u64>,
}

impl Snapshot {
    pub(in crate::replay) fn from_wire(wire: &Value) -> Result<Self, String> {
        if wire["kind"] != "kinematic" && wire["flags"][1].as_u64().unwrap_or(0) & 7 != 0 {
            return Err(error("Special remote motion is not supported"));
        }
        let snapshot: Self =
            Self::deserialize(wire).map_err(|_| error("Invalid remote motion snapshot"))?;
        snapshot.checked()
    }

    pub(in crate::replay) fn from_packet(packet: &MotionPayload) -> Result<Self, String> {
        let snapshot = match packet {
            MotionPayload::Legacy(p) => {
                if p.flags[1] & 7 != 0 {
                    return Err(error("Special remote motion is not supported"));
                }
                Self {
                    position: p.position.to_vec(),
                    quaternion: p.quaternion,
                    linear_velocity: p.linear_velocity.to_vec(),
                    angular_velocity: p.angular_velocity.to_vec(),
                    vector_5c: p.vector_5c.to_vec(),
                    vector_68: p.vector_68.to_vec(),
                    tick: Some(p.tick.into()),
                    flags: Some(p.flags.to_vec()),
                    secondary_quaternion: p.secondary_quaternion.map(|value| value.to_vec()),
                    scalar74: p.scalar74,
                    scalar78: p.scalar78,
                    word_7c: Some(p.word_7c.into()),
                    byte_7e: Some(p.byte_7e.into()),
                    word80: Some(p.word80.into()),
                    word84: Some(p.word84.into()),
                    scalar88: Some(p.scalar88),
                    scalar_8c: Some(p.scalar_8c),
                    byte90: Some(p.byte90.into()),
                    word94: Some(p.word94.into()),
                    byte98: Some(p.byte98.into()),
                    word_9c: Some(p.word_9c.into()),
                    byte_a0: Some(p.byte_a0.into()),
                    ..Self::default()
                }
            }
            MotionPayload::Kinematic(p) => Self {
                position: p.position.to_vec(),
                quaternion: p.quaternion,
                linear_velocity: p.linear_velocity.to_vec(),
                angular_velocity: p.angular_velocity.to_vec(),
                vector_5c: p.vector_5c.to_vec(),
                vector_68: p.vector_68.to_vec(),
                kind: Some(p.kind.to_owned()),
                tick: Some(p.tick.into()),
                collision: p.collision.as_ref().map(|collision| MotionCollision {
                    active: Some(collision.active),
                    scale_x: Some(collision.scale_x),
                    scale_y: Some(collision.scale_y),
                }),
                race_progress: p.race_progress.as_ref().map(|progress| MotionProgress {
                    distance: Some(progress.distance),
                    lap: Some(progress.lap.into()),
                    finish_elapsed_ms: progress.finish_elapsed_ms.map(u64::from),
                    section_sequence: progress
                        .section
                        .as_ref()
                        .map(|section| section.section_sequence.into()),
                    section_distance: progress
                        .section
                        .as_ref()
                        .map(|section| section.section_distance)
                        .filter(|distance| distance.is_finite()),
                }),
                routing: p.routing.as_ref().map(|routing| MotionRouting {
                    motion_mode: Some(routing.motion_mode.into()),
                    observed_player_id: Some(routing.observed_player_id.clone()),
                }),
                visual_scale: p.visual_scale.as_ref().map(|scale| VisualScale {
                    x: Some(scale.x),
                    y: Some(scale.y),
                    z: Some(scale.z),
                }),
                reset_started_at: p.reset_started_at.map(|at| Some(at.into())),
                presentation: p
                    .presentation
                    .as_ref()
                    .map(|value| Some(Presentation::from_packet(value))),
                ..Self::default()
            },
        };
        snapshot.checked()
    }

    fn checked(self) -> Result<Self, String> {
        if [
            self.position.as_slice(),
            &self.quaternion,
            &self.linear_velocity,
            &self.angular_velocity,
            &self.vector_5c,
            &self.vector_68,
        ]
        .into_iter()
        .flatten()
        .any(|value| !f(*value).is_finite())
        {
            return Err(error("Invalid remote motion snapshot"));
        }
        let length = self.quaternion.iter().fold(0., |sum, v| f(sum + f(v * v)));
        if !length.is_finite() || length <= 0. {
            return Err(error("Invalid remote motion snapshot"));
        }
        Ok(self)
    }

    pub(super) fn is_kinematic(&self) -> bool {
        self.kind.as_deref() == Some("kinematic")
    }

    pub(super) fn eligible(&self) -> bool {
        if self.is_kinematic() {
            self.collision
                .as_ref()
                .and_then(|collision| collision.active)
                == Some(true)
        } else {
            self.flags
                .as_ref()
                .and_then(|flags| flags.first())
                .copied()
                .unwrap_or(0)
                & 1
                != 0
        }
    }
}

pub(super) fn vector(values: &[f64]) -> Result<[f64; 3], String> {
    values
        .try_into()
        .map_err(|_| error("Invalid remote motion snapshot"))
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::replay) struct MotionCollision {
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) scale_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) scale_y: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MotionProgress {
    #[serde(skip_serializing_if = "Option::is_none")]
    distance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lap: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finish_elapsed_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_sequence: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_distance: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MotionRouting {
    #[serde(skip_serializing_if = "Option::is_none")]
    motion_mode: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    observed_player_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::replay) struct VisualScale {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) z: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::replay) struct Presentation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) forward_speed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) raw_steer: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) collision_strength: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) animation: Option<Animation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    booster_state: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    visual_scale_mode: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tire_transient: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    landing_sequence: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collision_sequence: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instant_acceleration_active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    front_lamp: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rear_lamp: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    motorcycle: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    item_aiming: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    landing_trigger: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collision_hit: Option<bool>,
}

impl Presentation {
    pub(in crate::replay) fn display(&self) -> super::super::display::ActorDisplay {
        use super::super::display::{finite, ActorDisplay, AnimationDisplay, MotionDisplay};
        ActorDisplay {
            motion: MotionDisplay {
                forward_speed: self.forward_speed.and_then(finite),
                raw_steer: self.raw_steer.and_then(finite),
                tire_transient: self.tire_transient.and_then(finite),
                booster_state: self.booster_state.and_then(finite),
                instant_acceleration: self.instant_acceleration_active,
                visual_scale_mode: self.visual_scale_mode.and_then(finite),
                motorcycle: self.motorcycle.unwrap_or(false),
                landing: self.landing_trigger.unwrap_or(false),
                collision: self.collision_hit.unwrap_or(false),
                collision_strength: self.collision_strength.and_then(finite),
                item_aiming: self.item_aiming,
            },
            animation: self.animation.as_ref().map_or_else(
                AnimationDisplay::default,
                |animation| AnimationDisplay {
                    physics_state: animation.physics_state.and_then(finite),
                    dual_mode: animation.dual_mode.and_then(finite),
                    display_speed: animation.display_speed_kmh.and_then(finite),
                    dual_team: animation.dual_team,
                    charger_active: animation.charger_active.unwrap_or(false),
                    charger_duration: None,
                },
            ),
            front_lamp: self.front_lamp.unwrap_or(false),
            rear_lamp: self.rear_lamp.unwrap_or(false),
        }
    }

    pub(in crate::replay) fn from_packet(value: &codec::MotionPresentation) -> Self {
        Self {
            forward_speed: Some(value.forward_speed),
            raw_steer: Some(value.raw_steer),
            collision_strength: Some(value.collision_strength),
            booster_state: Some(value.booster_state.into()),
            visual_scale_mode: Some(value.visual_scale_mode.into()),
            tire_transient: Some(value.tire_transient),
            landing_sequence: Some(value.landing_sequence.into()),
            collision_sequence: Some(value.collision_sequence.into()),
            instant_acceleration_active: Some(value.instant_acceleration_active),
            front_lamp: Some(value.front_lamp),
            rear_lamp: Some(value.rear_lamp),
            motorcycle: Some(value.motorcycle),
            item_aiming: Some(value.item_aiming),
            landing_trigger: None,
            collision_hit: None,
            animation: value.animation.as_ref().map(|value| Animation {
                physics_state: Some(value.physics_state.into()),
                dual_booster_state: Some(value.dual_booster_state.into()),
                dual_mode: Some(value.dual_mode.into()),
                dual_team: Some(value.dual_team),
                charger_active: Some(value.charger_active),
                display_speed_kmh: Some(value.display_speed_kmh),
                dual_ready_remaining_ms: Some(value.dual_ready_remaining_ms),
            }),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::replay) struct Animation {
    #[serde(skip_serializing_if = "Option::is_none")]
    physics_state: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dual_booster_state: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dual_mode: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dual_team: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charger_active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::replay) display_speed_kmh: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dual_ready_remaining_ms: Option<f64>,
}

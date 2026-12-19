use super::{error, input, Answer};
use serde_json::{json, Value};
use std::collections::BTreeMap;
fn uint(v: &Value, max: u64, message: &str) -> Result<u64, String> {
    v.as_u64()
        .filter(|v| *v <= max)
        .ok_or_else(|| error(message))
}
fn float(v: &Value) -> Result<f64, String> {
    v.as_f64()
        .filter(|v| (*v as f32).is_finite())
        .ok_or_else(|| error("Invalid motion float"))
}
fn id(v: &str) -> Result<[u8; 16], String> {
    let b = v.as_bytes();
    if b.len() != 36 || [8, 13, 18, 23].iter().any(|i| b[*i] != b'-') {
        return Err(error("Invalid motion identity"));
    }
    let h = v.replace('-', "");
    let mut a = [0; 16];
    for i in 0..16 {
        a[i] = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16)
            .map_err(|_| error("Invalid motion identity"))?;
    }
    Ok(a)
}
fn identity(a: &[u8]) -> String {
    let h = a.iter().map(|v| format!("{v:02x}")).collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}
fn u(a: &[u8], o: usize, n: usize) -> u64 {
    let mut b = [0; 8];
    b[..n].copy_from_slice(&a[o..o + n]);
    u64::from_le_bytes(b)
}
fn fl(a: &[u8], o: usize) -> f64 {
    f32::from_le_bytes(a[o..o + 4].try_into().unwrap()) as f64
}
fn f64at(a: &[u8], o: usize) -> f64 {
    f64::from_le_bytes(a[o..o + 8].try_into().unwrap())
}
fn wire_vector<const N: usize>(value: &Value, shape: &str) -> Result<[f64; N], String> {
    let values = value
        .as_array()
        .filter(|values| values.len() == N)
        .ok_or_else(|| error(shape))?;
    let mut output = [0.; N];
    for (index, value) in values.iter().enumerate() {
        output[index] = float(value)?;
    }
    Ok(output)
}

fn wire_presentation(value: &Value) -> Option<MotionPresentation> {
    let animation = if value["animation"].is_object() {
        let animation = &value["animation"];
        let dual_mode = uint(&animation["dualMode"], 3, "").ok()? as u8;
        let display_speed_kmh = float(&animation["displaySpeedKmh"]).ok()?;
        let dual_ready_remaining_ms = float(&animation["dualReadyRemainingMs"]).ok()?;
        if ![0, 1, 3].contains(&dual_mode) || display_speed_kmh < 0. || dual_ready_remaining_ms < 0.
        {
            return None;
        }
        Some(MotionAnimation {
            physics_state: uint(&animation["physicsState"], 255, "").ok()? as u8,
            dual_mode,
            dual_booster_state: uint(&animation["dualBoosterState"], 255, "").ok()? as u8,
            dual_team: animation["dualTeam"].as_bool()?,
            charger_active: animation["chargerActive"].as_bool()?,
            display_speed_kmh,
            dual_ready_remaining_ms,
        })
    } else {
        None
    };
    Some(MotionPresentation {
        forward_speed: float(&value["forwardSpeed"]).ok()?,
        raw_steer: float(&value["rawSteer"]).ok()?,
        tire_transient: float(&value["tireTransient"]).ok()?,
        collision_strength: float(&value["collisionStrength"]).ok()?,
        booster_state: uint(&value["boosterState"], 255, "").ok()? as u8,
        visual_scale_mode: uint(&value["visualScaleMode"], 3, "").ok()? as u8,
        front_lamp: value["frontLamp"].as_bool()?,
        rear_lamp: value["rearLamp"].as_bool()?,
        motorcycle: value["motorcycle"].as_bool()?,
        instant_acceleration_active: value["instantAccelerationActive"].as_bool()?,
        item_aiming: value["itemAiming"] == true,
        landing_sequence: uint(&value["landingSequence"], u32::MAX as u64, "").ok()? as u32,
        collision_sequence: uint(&value["collisionSequence"], u32::MAX as u64, "").ok()? as u32,
        animation,
    })
}

fn wire_progress(value: &Value) -> Option<MotionProgress> {
    let distance = value["distance"]
        .as_f64()
        .filter(|distance| distance.is_finite())?;
    let lap = uint(&value["lap"], u16::MAX as u64, "").ok()? as u32;
    let finish_elapsed_ms = if value["finishElapsedMs"].is_null() {
        None
    } else {
        Some(uint(&value["finishElapsedMs"], u32::MAX as u64 - 1, "").ok()? as u32)
    };
    Some(MotionProgress {
        distance,
        lap,
        finish_elapsed_ms,
        section: None,
    })
}

fn wire_collision(value: &Value) -> Option<MotionCollision> {
    let scale_x = float(&value["scaleX"]).ok()?;
    let scale_y = float(&value["scaleY"]).ok()?;
    if (scale_x as f32) <= 0. || (scale_y as f32) <= 0. {
        return None;
    }
    Some(MotionCollision {
        active: value["active"].as_bool()?,
        scale_x,
        scale_y,
    })
}

fn wire_routing(value: &Value) -> Option<MotionRouting> {
    let motion_mode = value["motionMode"].as_i64()?;
    if ![0, 1, 2, 3, 5, 6].contains(&motion_mode) {
        return None;
    }
    let player = value["observedPlayerId"].as_str()?;
    id(player).ok()?;
    Some(MotionRouting {
        motion_mode: motion_mode as u8,
        observed_player_id: player.to_owned(),
    })
}

fn wire_scale(value: &Value) -> Option<MotionScale> {
    Some(MotionScale {
        x: float(&value["x"]).ok()?,
        y: float(&value["y"]).ok()?,
        z: float(&value["z"]).ok()?,
    })
}

fn wire_kinematic(value: &Value) -> Result<KinematicMotion, String> {
    let tick = uint(&value["tick"], u32::MAX as u64, "Invalid motion tick")? as u32;
    let presentation_source = &value["presentation"];
    let progress_source = &value["raceProgress"];
    let mut race_progress = if progress_source.is_object() {
        if !presentation_source.is_object() {
            return Err(error("Invalid race progress"));
        }
        Some(wire_progress(progress_source).ok_or_else(|| error("Invalid race progress"))?)
    } else {
        None
    };
    let reset_started_at = if value["resetStartedAt"].is_null() {
        None
    } else {
        if race_progress.is_none() {
            return Err(error("Invalid reset start"));
        }
        let start = uint(
            &value["resetStartedAt"],
            u32::MAX as u64,
            "Invalid reset start",
        )? as u32;
        if tick.wrapping_sub(start) > 2000 {
            return Err(error("Invalid reset start"));
        }
        Some(start)
    };
    let collision = if value["collision"].is_object() {
        if race_progress.is_none() {
            return Err(error("Invalid motion collision state"));
        }
        Some(
            wire_collision(&value["collision"])
                .ok_or_else(|| error("Invalid motion collision state"))?,
        )
    } else {
        None
    };
    let animated = presentation_source["animation"].is_object();
    if animated && collision.is_none() {
        return Err(error("Kart animation requires collision format"));
    }
    let routing = if value["routing"].is_object() {
        if !animated {
            return Err(error("Invalid motion routing"));
        }
        Some(wire_routing(&value["routing"]).ok_or_else(|| error("Invalid motion routing"))?)
    } else {
        None
    };
    let visual_scale = if value["visualScale"].is_object() {
        if !animated {
            return Err(error("Invalid motion visual scale"));
        }
        Some(
            wire_scale(&value["visualScale"])
                .ok_or_else(|| error("Invalid motion visual scale"))?,
        )
    } else {
        None
    };
    let vector_error = "Invalid kinematic vector";
    let position = wire_vector(&value["position"], vector_error)?;
    let quaternion = wire_vector(&value["quaternion"], vector_error)?;
    let linear_velocity = wire_vector(&value["linearVelocity"], vector_error)?;
    let angular_velocity = wire_vector(&value["angularVelocity"], vector_error)?;
    let vector_5c = wire_vector(&value["vector5C"], vector_error)?;
    let vector_68 = wire_vector(&value["vector68"], vector_error)?;
    let presentation = if presentation_source.is_object() {
        Some(
            wire_presentation(presentation_source)
                .ok_or_else(|| error("Invalid motion presentation"))?,
        )
    } else {
        None
    };
    if let Some(progress) = &mut race_progress {
        if !progress_source["sectionSequence"].is_null() {
            progress.section = Some(MotionSection {
                section_sequence: uint(
                    &progress_source["sectionSequence"],
                    u32::MAX as u64,
                    "Invalid motion dword",
                )? as u32,
                section_distance: float(&progress_source["sectionDistance"])?,
            });
        }
    }
    Ok(KinematicMotion {
        kind: "kinematic",
        tick,
        position,
        quaternion,
        linear_velocity,
        angular_velocity,
        vector_5c,
        vector_68,
        presentation,
        race_progress,
        collision,
        reset_started_at,
        routing,
        visual_scale,
    })
}

fn write_floats(bytes: &mut [u8], offset: usize, fields: &[f64]) {
    for (index, value) in fields.iter().enumerate() {
        let start = offset + index * 4;
        bytes[start..start + 4].copy_from_slice(&(*value as f32).to_le_bytes());
    }
}

fn kinematic_body_size(format: u8, section: bool) -> usize {
    let bytes = [0, 0, 80, 108, 124, 128, 137, 149, 166, 161, 178][format as usize];
    bytes + if section { 8 } else { 0 }
}

impl KinematicMotion {
    fn format(&self) -> u8 {
        if self.visual_scale.is_some() {
            if self.routing.is_some() {
                10
            } else {
                9
            }
        } else if self.routing.is_some() {
            8
        } else if self
            .presentation
            .as_ref()
            .is_some_and(|presentation| presentation.animation.is_some())
        {
            7
        } else if self.collision.is_some() {
            6
        } else if self.reset_started_at.is_some() {
            5
        } else if self.race_progress.is_some() {
            4
        } else if self.presentation.is_some() {
            3
        } else {
            2
        }
    }

    fn section(&self) -> Option<&MotionSection> {
        self.race_progress.as_ref()?.section.as_ref()
    }

    fn encode(&self, format: u8) -> Vec<u8> {
        let mut bytes = vec![0; kinematic_body_size(format, self.section().is_some())];
        bytes[..4].copy_from_slice(&self.tick.to_le_bytes());
        write_floats(&mut bytes, 4, &self.position);
        write_floats(&mut bytes, 16, &self.quaternion);
        write_floats(&mut bytes, 32, &self.linear_velocity);
        write_floats(&mut bytes, 44, &self.angular_velocity);
        write_floats(&mut bytes, 56, &self.vector_5c);
        write_floats(&mut bytes, 68, &self.vector_68);

        if let Some(presentation) = &self.presentation {
            write_floats(
                &mut bytes,
                80,
                &[
                    presentation.forward_speed,
                    presentation.raw_steer,
                    presentation.tire_transient,
                    presentation.collision_strength,
                ],
            );
            bytes[96] = presentation.booster_state;
            bytes[97] = presentation.visual_scale_mode;
            bytes[98] = u8::from(presentation.front_lamp)
                | u8::from(presentation.rear_lamp) << 1
                | u8::from(presentation.motorcycle) << 2
                | u8::from(presentation.instant_acceleration_active) << 3
                | u8::from(presentation.item_aiming) << 4;
            bytes[100..104].copy_from_slice(&presentation.landing_sequence.to_le_bytes());
            bytes[104..108].copy_from_slice(&presentation.collision_sequence.to_le_bytes());
            if let Some(animation) = &presentation.animation {
                bytes[137] = animation.physics_state;
                bytes[138] = animation.dual_mode;
                bytes[139] = animation.dual_booster_state;
                bytes[140] =
                    u8::from(animation.dual_team) | u8::from(animation.charger_active) << 1;
                write_floats(
                    &mut bytes,
                    141,
                    &[
                        animation.display_speed_kmh,
                        animation.dual_ready_remaining_ms,
                    ],
                );
            }
        }
        if let Some(progress) = &self.race_progress {
            bytes[108..116].copy_from_slice(&progress.distance.to_le_bytes());
            bytes[116..120].copy_from_slice(&progress.lap.to_le_bytes());
            bytes[120..124]
                .copy_from_slice(&progress.finish_elapsed_ms.unwrap_or(u32::MAX).to_le_bytes());
        }
        if let Some(start) = self.reset_started_at {
            bytes[124..128].copy_from_slice(&start.to_le_bytes());
        }
        if let Some(collision) = &self.collision {
            write_floats(&mut bytes, 128, &[collision.scale_x, collision.scale_y]);
            bytes[136] =
                u8::from(collision.active) | u8::from(self.reset_started_at.is_some()) << 1;
        }
        if let Some(routing) = &self.routing {
            bytes[149] = routing.motion_mode;
            bytes[150..166].copy_from_slice(
                &id(&routing.observed_player_id).expect("validated motion identity"),
            );
        }
        if let Some(scale) = &self.visual_scale {
            let offset = if self.routing.is_some() { 166 } else { 149 };
            write_floats(&mut bytes, offset, &[scale.x, scale.y, scale.z]);
        }
        if let Some(section) = self.section() {
            let length = bytes.len();
            bytes[length - 8..length - 4].copy_from_slice(&section.section_sequence.to_le_bytes());
            write_floats(&mut bytes, length - 4, &[section.section_distance]);
        }
        bytes
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct KinematicMotion {
    pub(super) kind: &'static str,
    pub(super) tick: u32,
    pub(super) position: [f64; 3],
    pub(super) quaternion: [f64; 4],
    pub(super) linear_velocity: [f64; 3],
    pub(super) angular_velocity: [f64; 3],
    #[serde(rename = "vector5C")]
    pub(super) vector_5c: [f64; 3],
    #[serde(rename = "vector68")]
    pub(super) vector_68: [f64; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) presentation: Option<MotionPresentation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) race_progress: Option<MotionProgress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) collision: Option<MotionCollision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) reset_started_at: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) routing: Option<MotionRouting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) visual_scale: Option<MotionScale>,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MotionPresentation {
    pub(super) forward_speed: f64,
    pub(super) raw_steer: f64,
    pub(super) tire_transient: f64,
    pub(super) collision_strength: f64,
    pub(super) booster_state: u8,
    pub(super) visual_scale_mode: u8,
    pub(super) front_lamp: bool,
    pub(super) rear_lamp: bool,
    pub(super) motorcycle: bool,
    pub(super) instant_acceleration_active: bool,
    pub(super) item_aiming: bool,
    pub(super) landing_sequence: u32,
    pub(super) collision_sequence: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) animation: Option<MotionAnimation>,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MotionAnimation {
    pub(super) physics_state: u8,
    pub(super) dual_mode: u8,
    pub(super) dual_booster_state: u8,
    pub(super) dual_team: bool,
    pub(super) charger_active: bool,
    pub(super) display_speed_kmh: f64,
    pub(super) dual_ready_remaining_ms: f64,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MotionProgress {
    pub(super) distance: f64,
    pub(super) lap: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) finish_elapsed_ms: Option<u32>,
    #[serde(flatten)]
    pub(super) section: Option<MotionSection>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MotionSection {
    pub(super) section_sequence: u32,
    pub(super) section_distance: f64,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MotionCollision {
    pub(super) active: bool,
    pub(super) scale_x: f64,
    pub(super) scale_y: f64,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MotionRouting {
    pub(super) motion_mode: u8,
    pub(super) observed_player_id: String,
}

#[derive(serde::Serialize)]
pub(super) struct MotionScale {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) z: f64,
}

fn finite_vector<const N: usize>(bytes: &[u8], offset: usize) -> Option<[f64; N]> {
    let vector = std::array::from_fn(|i| fl(bytes, offset + i * 4));
    vector.iter().all(|n| n.is_finite()).then_some(vector)
}

fn decode_presentation(bytes: &[u8], animated: bool) -> Option<MotionPresentation> {
    if bytes[98] > 31 || bytes[99] != 0 || bytes[97] > 3 {
        return None;
    }
    let [forward_speed, raw_steer, tire_transient, collision_strength] = finite_vector(bytes, 80)?;
    let flags = bytes[98];
    let animation = if animated {
        let [display_speed_kmh, dual_ready_remaining_ms] = finite_vector(bytes, 141)?;
        if bytes[140] > 3
            || ![0, 1, 3].contains(&bytes[138])
            || display_speed_kmh < 0.
            || dual_ready_remaining_ms < 0.
        {
            return None;
        }
        Some(MotionAnimation {
            physics_state: bytes[137],
            dual_mode: bytes[138],
            dual_booster_state: bytes[139],
            dual_team: bytes[140] & 1 != 0,
            charger_active: bytes[140] & 2 != 0,
            display_speed_kmh,
            dual_ready_remaining_ms,
        })
    } else {
        None
    };
    Some(MotionPresentation {
        forward_speed,
        raw_steer,
        tire_transient,
        collision_strength,
        booster_state: bytes[96],
        visual_scale_mode: bytes[97],
        front_lamp: flags & 1 != 0,
        rear_lamp: flags & 2 != 0,
        motorcycle: flags & 4 != 0,
        instant_acceleration_active: flags & 8 != 0,
        item_aiming: flags & 16 != 0,
        landing_sequence: u(bytes, 100, 4) as u32,
        collision_sequence: u(bytes, 104, 4) as u32,
        animation,
    })
}

fn decode_kinematic(bytes: &[u8], format: u8, section: bool) -> Option<KinematicMotion> {
    let has_presentation = format >= 3;
    let has_progress = format >= 4;
    let has_collision = format >= 6;
    let has_animation = format >= 7;
    let has_routing = format == 8 || format == 10;
    let has_scale = format >= 9;
    let mut has_reset = format == 5;
    if bytes.len() != kinematic_body_size(format, section) {
        return None;
    }

    let tick = u(bytes, 0, 4) as u32;
    let position = finite_vector(bytes, 4)?;
    let quaternion = finite_vector(bytes, 16)?;
    let linear_velocity = finite_vector(bytes, 32)?;
    let angular_velocity = finite_vector(bytes, 44)?;
    let vector_5c = finite_vector(bytes, 56)?;
    let vector_68 = finite_vector(bytes, 68)?;
    let presentation = if has_presentation {
        Some(decode_presentation(bytes, has_animation)?)
    } else {
        None
    };
    let race_progress = if has_progress {
        let distance = f64at(bytes, 108);
        let lap = u(bytes, 116, 4) as u32;
        if !distance.is_finite() || lap > u16::MAX as u32 {
            return None;
        }
        let finish = u(bytes, 120, 4) as u32;
        Some(MotionProgress {
            distance,
            lap,
            finish_elapsed_ms: (finish != u32::MAX).then_some(finish),
            section: section.then(|| MotionSection {
                section_sequence: u(bytes, bytes.len() - 8, 4) as u32,
                section_distance: fl(bytes, bytes.len() - 4),
            }),
        })
    } else {
        None
    };
    let collision = if has_collision {
        let flags = bytes[136];
        if flags > 3 {
            return None;
        }
        has_reset = flags & 2 != 0;
        if !has_reset && u(bytes, 124, 4) != 0 {
            return None;
        }
        let [scale_x, scale_y] = finite_vector(bytes, 128)?;
        if scale_x <= 0. || scale_y <= 0. {
            return None;
        }
        Some(MotionCollision {
            active: flags & 1 != 0,
            scale_x,
            scale_y,
        })
    } else {
        None
    };
    let reset_started_at = if has_reset {
        let start = u(bytes, 124, 4) as u32;
        if tick.wrapping_sub(start) > 2000 {
            return None;
        }
        Some(start)
    } else {
        None
    };
    let routing = if has_routing {
        let motion_mode = bytes[149];
        if ![0, 1, 2, 3, 5, 6].contains(&motion_mode) {
            return None;
        }
        Some(MotionRouting {
            motion_mode,
            observed_player_id: identity(&bytes[150..166]),
        })
    } else {
        None
    };
    let visual_scale = if has_scale {
        let [x, y, z] = finite_vector(bytes, if has_routing { 166 } else { 149 })?;
        Some(MotionScale { x, y, z })
    } else {
        None
    };
    Some(KinematicMotion {
        kind: "kinematic",
        tick,
        position,
        quaternion,
        linear_velocity,
        angular_velocity,
        vector_5c,
        vector_68,
        presentation,
        race_progress,
        collision,
        reset_started_at,
        routing,
        visual_scale,
    })
}
fn legacy_bytes(flags: &[u64]) -> usize {
    113 + if flags[1] & 7 != 0 { 16 } else { 0 }
        + if flags[0] & 4 != 0 { 4 } else { 0 }
        + if flags[0] & 8 != 0 { 4 } else { 0 }
}
fn motion_byte(value: &Value) -> Result<u8, String> {
    uint(value, u8::MAX as u64, "Invalid motion byte").map(|value| value as u8)
}

fn motion_word(value: &Value) -> Result<u16, String> {
    uint(value, u16::MAX as u64, "Invalid motion word").map(|value| value as u16)
}

fn motion_dword(value: &Value) -> Result<u32, String> {
    uint(value, u32::MAX as u64, "Invalid motion dword").map(|value| value as u32)
}

fn wire_legacy(value: &Value) -> Result<LegacyMotion, String> {
    let flags = value["flags"]
        .as_array()
        .filter(|flags| flags.len() == 3)
        .ok_or_else(|| error("Invalid motion flags"))?;
    let flags = [
        motion_byte(&flags[0])? as u64,
        motion_byte(&flags[1])? as u64,
        motion_byte(&flags[2])? as u64,
    ];
    let vector_error = "Missing motion vector";
    Ok(LegacyMotion {
        tick: motion_dword(&value["tick"])?,
        flags,
        position: wire_vector(&value["position"], vector_error)?,
        quaternion: wire_vector(&value["quaternion"], vector_error)?,
        secondary_quaternion: if flags[1] & 7 != 0 {
            Some(wire_vector(&value["secondaryQuaternion"], vector_error)?)
        } else {
            None
        },
        linear_velocity: wire_vector(&value["linearVelocity"], vector_error)?,
        angular_velocity: wire_vector(&value["angularVelocity"], vector_error)?,
        vector_5c: wire_vector(&value["vector5C"], vector_error)?,
        vector_68: wire_vector(&value["vector68"], vector_error)?,
        scalar74: if flags[0] & 4 != 0 {
            Some(float(&value["scalar74"])?)
        } else {
            None
        },
        scalar78: if flags[0] & 8 != 0 {
            Some(float(&value["scalar78"])?)
        } else {
            None
        },
        word_7c: motion_word(&value["word7C"])?,
        byte_7e: motion_byte(&value["byte7E"])?,
        word80: motion_dword(&value["word80"])?,
        word84: motion_dword(&value["word84"])?,
        scalar88: float(&value["scalar88"])?,
        scalar_8c: float(&value["scalar8C"])?,
        byte90: motion_byte(&value["byte90"])?,
        word94: motion_dword(&value["word94"])?,
        byte98: motion_byte(&value["byte98"])?,
        word_9c: motion_dword(&value["word9C"])?,
        byte_a0: motion_byte(&value["byteA0"])?,
    })
}

struct LegacyWriter<'a> {
    bytes: &'a mut [u8],
    offset: usize,
}

impl LegacyWriter<'_> {
    fn floats(&mut self, values: &[f64]) {
        write_floats(self.bytes, self.offset, values);
        self.offset += 4 * values.len();
    }

    fn word(&mut self, value: &[u8]) {
        self.bytes[self.offset..self.offset + value.len()].copy_from_slice(value);
        self.offset += value.len();
    }
}

impl LegacyMotion {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![0; legacy_bytes(&self.flags)];
        let mut body = LegacyWriter {
            bytes: &mut bytes,
            offset: 0,
        };
        body.word(&self.tick.to_le_bytes());
        body.word(&self.flags.map(|flag| flag as u8));
        body.floats(&self.position);
        body.floats(&self.quaternion);
        if let Some(secondary) = &self.secondary_quaternion {
            body.floats(secondary);
        }
        body.floats(&self.linear_velocity);
        body.floats(&self.angular_velocity);
        body.floats(&self.vector_5c);
        body.floats(&self.vector_68);
        for scalar in [self.scalar74, self.scalar78].into_iter().flatten() {
            body.floats(&[scalar]);
        }
        body.word(&self.word_7c.to_le_bytes());
        body.word(&[self.byte_7e]);
        body.word(&self.word80.to_le_bytes());
        body.word(&self.word84.to_le_bytes());
        body.floats(&[self.scalar88, self.scalar_8c]);
        body.word(&[self.byte90]);
        body.word(&self.word94.to_le_bytes());
        body.word(&[self.byte98]);
        body.word(&self.word_9c.to_le_bytes());
        body.word(&[self.byte_a0]);
        bytes
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LegacyMotion {
    pub(super) tick: u32,
    pub(super) flags: [u64; 3],
    pub(super) position: [f64; 3],
    pub(super) quaternion: [f64; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) secondary_quaternion: Option<[f64; 4]>,
    pub(super) linear_velocity: [f64; 3],
    pub(super) angular_velocity: [f64; 3],
    #[serde(rename = "vector5C")]
    pub(super) vector_5c: [f64; 3],
    #[serde(rename = "vector68")]
    pub(super) vector_68: [f64; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) scalar74: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) scalar78: Option<f64>,
    #[serde(rename = "word7C")]
    pub(super) word_7c: u16,
    #[serde(rename = "byte7E")]
    pub(super) byte_7e: u8,
    pub(super) word80: u32,
    pub(super) word84: u32,
    pub(super) scalar88: f64,
    #[serde(rename = "scalar8C")]
    pub(super) scalar_8c: f64,
    pub(super) byte90: u8,
    pub(super) word94: u32,
    pub(super) byte98: u8,
    #[serde(rename = "word9C")]
    pub(super) word_9c: u32,
    #[serde(rename = "byteA0")]
    pub(super) byte_a0: u8,
}

struct LegacyBody<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl LegacyBody<'_> {
    fn floats<const N: usize>(&mut self) -> Option<[f64; N]> {
        let values = finite_vector(self.bytes, self.offset)?;
        self.offset += 4 * N;
        Some(values)
    }

    fn float(&mut self) -> Option<f64> {
        let [value] = self.floats()?;
        Some(value)
    }

    fn word(&mut self, size: usize) -> u64 {
        let value = u(self.bytes, self.offset, size);
        self.offset += size;
        value
    }
}

fn decode_legacy(bytes: &[u8]) -> Option<LegacyMotion> {
    if !(113..=137).contains(&bytes.len()) {
        return None;
    }
    let flags = [bytes[4] as u64, bytes[5] as u64, bytes[6] as u64];
    if bytes.len() != legacy_bytes(&flags) {
        return None;
    }
    let mut body = LegacyBody { bytes, offset: 7 };
    Some(LegacyMotion {
        tick: u(bytes, 0, 4) as u32,
        flags,
        position: body.floats()?,
        quaternion: body.floats()?,
        secondary_quaternion: if flags[1] & 7 != 0 {
            Some(body.floats()?)
        } else {
            None
        },
        linear_velocity: body.floats()?,
        angular_velocity: body.floats()?,
        vector_5c: body.floats()?,
        vector_68: body.floats()?,
        scalar74: if flags[0] & 4 != 0 {
            Some(body.float()?)
        } else {
            None
        },
        scalar78: if flags[0] & 8 != 0 {
            Some(body.float()?)
        } else {
            None
        },
        word_7c: body.word(2) as u16,
        byte_7e: body.word(1) as u8,
        word80: body.word(4) as u32,
        word84: body.word(4) as u32,
        scalar88: body.float()?,
        scalar_8c: body.float()?,
        byte90: body.word(1) as u8,
        word94: body.word(4) as u32,
        byte98: body.word(1) as u8,
        word_9c: body.word(4) as u32,
        byte_a0: body.word(1) as u8,
    })
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MotionHeader {
    pub(super) room_id: String,
    pub(super) race_id: String,
    pub(super) player_id: String,
    pub(super) sequence: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) recipient_mask: Option<u8>,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(super) enum MotionPayload {
    Legacy(LegacyMotion),
    Kinematic(KinematicMotion),
}

#[derive(serde::Serialize)]
pub(super) struct MotionPacket {
    #[serde(flatten)]
    pub(super) header: MotionHeader,
    pub(super) payload: MotionPayload,
}
pub(super) struct Codec {
    header: [u8; 56],
    sent_sequence: u32,
    received: BTreeMap<String, f64>,
}
impl Codec {
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let mut header = [0; 56];
        header[..2].copy_from_slice(&19277u16.to_le_bytes());
        if !text.is_empty() {
            let p = input(text)?;
            for (i, k) in ["roomId", "raceId", "playerId"].iter().enumerate() {
                header[4 + i * 16..20 + i * 16].copy_from_slice(&id(p[k]
                    .as_str()
                    .ok_or_else(|| error("Invalid motion identity"))?)?);
            }
        }
        Ok(Self {
            header,
            sent_sequence: 0,
            received: BTreeMap::new(),
        })
    }

    fn encode_wire(&self, sequence: f64, mask: f64, text: &str) -> Result<Vec<u8>, String> {
        let payload = input(text)?;
        if !super::safe(sequence) || !(0. ..=4294967295.).contains(&sequence) {
            return Err(error("Invalid motion sequence"));
        }
        if !super::safe(mask) || !(0. ..=255.).contains(&mask) {
            return Err(error("Invalid recipient mask"));
        }
        let (format, body) = if payload["kind"] == "kinematic" {
            let motion = wire_kinematic(&payload)?;
            let format = motion.format();
            let flags = format | if motion.section().is_some() { 128 } else { 0 };
            (flags, motion.encode(format))
        } else {
            (1, wire_legacy(&payload)?.encode())
        };
        let mut bytes = self.header.to_vec();
        bytes[2] = format;
        bytes[3] = mask as u8;
        bytes[52..56].copy_from_slice(&(sequence as u32).to_le_bytes());
        bytes.extend(body);
        Ok(bytes)
    }

    pub(super) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        match op {
            8 => {
                let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
                identities(&bytes)
            }
            2 => {
                let sequence = self.sent_sequence.wrapping_add(1);
                let bytes =
                    self.encode_wire(f64::from(sequence), a.first().copied().unwrap_or(0.), text)?;
                Ok(json!({"sequence":sequence,"bytes":bytes}))
            }
            3 => {
                let sequence = a.first().copied().unwrap_or(f64::NAN);
                if !super::safe(sequence) || !(0. ..=4294967295.).contains(&sequence) {
                    return Err(error("Invalid motion sequence"));
                }
                self.sent_sequence = sequence as u32;
                Ok(Value::Null)
            }
            4 => Ok(json!(self.sent_sequence)),
            5 => {
                let sequence = a.first().copied().unwrap_or(f64::NAN);
                if self
                    .received
                    .get(text)
                    .is_some_and(|previous| !super::newer(sequence, *previous))
                {
                    return Ok(json!(false));
                }
                self.received.insert(text.to_owned(), sequence);
                Ok(json!(true))
            }
            6 => {
                self.received.clear();
                Ok(Value::Null)
            }

            0 => self
                .encode_wire(
                    a.first().copied().unwrap_or(f64::NAN),
                    a.get(1).copied().unwrap_or(0.),
                    text,
                )
                .map(|bytes| json!(bytes)),
            1 => {
                if a.iter()
                    .any(|v| v.fract() != 0. || !(0. ..=255.).contains(v))
                {
                    return Ok(Value::Null);
                }
                let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
                Ok(decode_packet(&bytes).map_or(Value::Null, |packet| json!(packet)))
            }
            _ => Err(error("Invalid protocol operation")),
        }
    }
}
pub(super) fn identities(bytes: &[u8]) -> Answer {
    if bytes.len() < 52 {
        return Err(error("Motion header is incomplete"));
    }
    Ok(json!((0..3)
        .map(|i| identity(&bytes[4 + i * 16..20 + i * 16]))
        .collect::<Vec<_>>()))
}

pub(super) fn decode_packet(bytes: &[u8]) -> Option<MotionPacket> {
    // Format 10 carries 178 body bytes plus optional 8-byte
    // section progress, in addition to the 56-byte header.
    if !(136..=242).contains(&bytes.len()) {
        return None;
    }
    let format = bytes[2] & 127;
    let section = bytes[2] & 128 != 0;
    if u(bytes, 0, 2) != 19277 || !(1..=10).contains(&format) || (section && format < 4) {
        return None;
    }
    let payload = if format == 1 {
        MotionPayload::Legacy(decode_legacy(&bytes[56..])?)
    } else {
        MotionPayload::Kinematic(decode_kinematic(&bytes[56..], format, section)?)
    };
    Some(MotionPacket {
        header: MotionHeader {
            room_id: identity(&bytes[4..20]),
            race_id: identity(&bytes[20..36]),
            player_id: identity(&bytes[36..52]),
            sequence: u(bytes, 52, 4) as u32,
            recipient_mask: (bytes[3] != 0).then_some(bytes[3]),
        },
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOTION: &str = r#"{"kind":"kinematic","tick":17,"position":[-0.0,2.5,3],
        "quaternion":[1,0,0,0],"linearVelocity":[1,0,0],"angularVelocity":[0,0,0],
        "vector5C":[0,0,0],"vector68":[0,0,0]}"#;

    #[test]
    fn motion_plan_matches_direct_bytes_and_commits_only_on_request() {
        let mut codec = Codec::new("").unwrap();
        let last = f64::from(u32::MAX);
        codec.command(3, &[last], "").unwrap();

        let direct = codec.command(0, &[0., 172.], MOTION).unwrap();
        let plan = codec.command(2, &[172.], MOTION).unwrap();
        assert_eq!(plan, json!({"sequence":0,"bytes":direct}));
        assert_eq!(codec.command(2, &[172.], MOTION).unwrap(), plan);
        assert_eq!(codec.command(4, &[], "").unwrap(), json!(u32::MAX));

        let bytes: Vec<u8> = serde_json::from_value(direct).unwrap();
        let packet = decode_packet(&bytes).unwrap();
        assert_eq!(packet.header.sequence, 0);
        assert_eq!(packet.header.recipient_mask, Some(172));
        let MotionPayload::Kinematic(motion) = packet.payload else {
            panic!("expected the kinematic packet");
        };
        assert_eq!(motion.position[0].to_bits(), (-0.0_f64).to_bits());

        codec.command(3, &[0.], "").unwrap();
        assert_eq!(codec.command(2, &[], MOTION).unwrap()["sequence"], 1);
    }

    #[test]
    fn motion_plan_keeps_validation_order_and_sequence_on_error() {
        let mut codec = Codec::new("").unwrap();
        codec.command(3, &[7.], "").unwrap();
        assert_eq!(
            codec.command(0, &[-1., 256.], "{").unwrap_err(),
            error("invalid replay JSON")
        );
        assert_eq!(
            codec.command(0, &[-1., 256.], MOTION).unwrap_err(),
            error("Invalid motion sequence")
        );
        assert_eq!(
            codec.command(2, &[256.], MOTION).unwrap_err(),
            error("Invalid recipient mask")
        );
        assert_eq!(codec.command(4, &[], "").unwrap(), json!(7));
    }
}

// Optimization note (network-wire-codec): preserve the existing ten formats, little-endian
// offsets and f32 writes. Receive cursors retain exact per-player wrap/dedup and
// caller-owned race-scope reset; a typed byte/sequence ring is a candidate, with
// retry/rollover/stale-scope/callback-order risks. Gains NOT_MEASURED; prove malformed
// packet rejection, every optional section, identity/time/order and CPU A/B first.

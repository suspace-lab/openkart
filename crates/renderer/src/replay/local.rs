//! Network semantic extraction from the existing same-App Driver; no DTO writeback.
use super::codec::MotionCollision;
use crate::actor_math::f;
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::{app_runtime::Result, kart_basis, race_driver::Driver};
use serde::Serialize;
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct KinematicPose {
    kind: &'static str,
    tick: f64,
    position: [f64; 3],
    quaternion: [f64; 4],
    linear_velocity: [f64; 3],
    angular_velocity: [f64; 3],
    #[serde(rename = "vector5C")]
    vector_5c: [f64; 3],
    #[serde(rename = "vector68")]
    vector_68: [f64; 3],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceMotion {
    forward_speed: f64,
    raw_steer: f64,
    tire_transient: f64,
    booster_state: f64,
    instant_acceleration_active: bool,
    motorcycle: bool,
    visual_scale_mode: u8,
    collision_strength: f64,
    landing_trigger: bool,
    collision_hit: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceAnimation {
    physics_state: f64,
    display_speed_kmh: f64,
    dual_mode: f64,
    dual_booster_state: f64,
    dual_ready_remaining_ms: f64,
    dual_team: bool,
    charger_active: bool,
}

#[derive(Serialize)]
pub(super) struct MotionSource {
    pub(super) payload: KinematicPose,
    motion: SourceMotion,
    animation: SourceAnimation,
    pub(super) collision: MotionCollision,
    mode: u32,
}

pub(super) fn source_with_kernel<K: openkart_simulation::app_runtime::Kernel>(
    driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    tick: f64,
    suspended: bool,
    controls: [f64; 3],
) -> Result<MotionSource> {
    if tick.fract() != 0. || !tick.is_finite() || tick < 0. || tick > 4294967295. {
        return Err("Invalid motion tick");
    }
    let (driver, kernel) = driver.parts();
    kernel.physics(|phase| {
        source_values(driver, tick, suspended, controls, phase.values(), |slot| {
            phase.flags()[slot] != 0
        })
    })
}
fn source_values(
    driver: &Driver,
    tick: f64,
    suspended: bool,
    controls: [f64; 3],
    values: &[f64],
    flag: impl Fn(usize) -> bool,
) -> Result<MotionSource> {
    let n = |slot: usize| values[32 + slot];
    let mode = n(63) as u32;
    if ![0, 1, 2, 3, 5, 6].contains(&mode) {
        return Err("Native network source has unsupported motion mode");
    }
    let q = kart_basis::quaternion(kart_basis::body_basis(&values));
    let client = |offset: usize| {
        [
            f(values[offset]),
            f(-values[offset + 2]),
            f(values[offset + 1]),
        ]
    };
    let zero = [0.; 3];
    let special = mode != 0;
    let payload = KinematicPose {
        kind: "kinematic",
        tick,
        position: client(0),
        quaternion: q,
        linear_velocity: if suspended { zero } else { client(3) },
        angular_velocity: if suspended { zero } else { client(6) },
        vector_5c: if suspended || special {
            zero
        } else {
            client(128)
        },
        vector_68: if suspended || special {
            zero
        } else {
            client(131)
        },
    };
    let scale_mode = driver.visual_scale_mode().into();
    let [scale_x, scale_y, _] = driver.frame_collision_shape();
    let state = n(35);
    Ok(MotionSource {
        payload,
        motion: SourceMotion {
            forward_speed: n(52),
            raw_steer: controls[2],
            tire_transient: n(25),
            booster_state: state,
            instant_acceleration_active: flag(6),
            motorcycle: values[281] != 0.,
            visual_scale_mode: scale_mode,
            collision_strength: n(59),
            landing_trigger: flag(22),
            collision_hit: flag(25),
        },
        animation: SourceAnimation {
            physics_state: state,
            display_speed_kmh: n(57),
            dual_mode: n(37),
            dual_booster_state: n(38),
            dual_ready_remaining_ms: n(84).trunc().max(0.),
            dual_team: state == 4. || (state == 10. && flag(11)),
            charger_active: flag(17),
        },
        collision: MotionCollision {
            active: driver.interaction,
            scale_x,
            scale_y,
        },
        mode,
    })
}
pub(super) fn sender_observation_with_kernel<K: openkart_simulation::app_runtime::Kernel>(
    driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
) -> Result<(f64, [f64; 3])> {
    driver.kernel().physics(|phase| {
        let values = phase.values();
        Ok((values[95], [values[0], values[1], values[2]]))
    })
}

pub fn read(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
) -> std::result::Result<String, RuntimeError> {
    if values.len() != 5 || values.iter().any(|v| !v.is_finite()) {
        return Err(RuntimeError::message(
            "Invalid native network source packet",
        ));
    }
    let value = super::io::with_params(world, |_replay, drivers, _modes, kernel| {
        drivers.with_driver(session, race, kernel, |driver| {
            source_with_kernel(
                driver,
                values[0],
                values[1] != 0.,
                values[2..5].try_into().unwrap(),
            )
        })
    })?;
    serde_json::to_value(value)
        .and_then(|value| serde_json::to_string(&value))
        .map_err(|_| RuntimeError::message("Native network source output error"))
}
// Optimization note (network-driver-controls): read all numerical/semantic source state
// directly from the Driver and shared buffers. Three control observations retain
// the existing capture timing; direct input-resource binding gains NOT_MEASURED.
// Prove input-before-packet, hit/landing ack, force, locks and CPU/GPU A/B first.

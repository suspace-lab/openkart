//! Native audio input extraction. The host supplies source liveness.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub struct Road {
    volume0: f64,
    volume100: f64,
    spacing: bool,
    length: f64,
    sample_rate: f64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    triangles: Vec<i32>,
    roads: Vec<Road>,
    #[serde(default)]
    available: u32,
    #[serde(default = "default_policy")]
    policy: u32,
    #[serde(default)]
    charge_boost_by_speed: f64,
}
fn default_policy() -> u32 {
    8
}
#[derive(Resource, Default)]
struct Owners(BTreeMap<(u32, u32), Config>);
pub fn configure(
    world: &mut World,
    session: u32,
    race: u32,
    source: &str,
) -> Result<(), RuntimeError> {
    crate::simulation::validate(world, session)?;
    if source.len() > 8_000_000 {
        return Err(RuntimeError::message("Audio resource budget"));
    }
    let config: Config = serde_json::from_str(source)
        .map_err(|_| RuntimeError::message("Invalid audio resources"))?;
    if config.available > 63
        || config.policy > 31
        || !config.charge_boost_by_speed.is_finite()
        || config
            .triangles
            .iter()
            .any(|id| *id < -1 || *id >= config.roads.len() as i32)
        || config.roads.iter().any(|r| {
            ![r.volume0, r.volume100, r.length, r.sample_rate]
                .iter()
                .all(|v| v.is_finite())
                || r.sample_rate <= 0.
                || r.length < 0.
        })
    {
        return Err(RuntimeError::message("Invalid audio resource binding"));
    }
    crate::race_lifecycle::inspect_driver(world, session, race, |_| Ok(()))?;
    world.init_resource::<Owners>();
    world
        .resource_mut::<Owners>()
        .0
        .insert((session, race), config);
    Ok(())
}
pub fn frame(
    world: &mut World,
    session: u32,
    race: u32,
    host: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    if ![4, 5].contains(&host.len())
        || host.iter().any(|v| !v.is_finite())
        || ![0., 1.].contains(&host[1])
        || ![0., 1.].contains(&host[3])
    {
        return Err(RuntimeError::message("Invalid audio host state"));
    }
    crate::race_lifecycle::inspect_driver(world, session, race, |_| Ok(()))?;
    let core::physics::AudioInput {
        speed,
        collision,
        steering,
        state,
        dual,
        drifting,
        triangle,
        charger,
        exceed,
        animation,
        landing,
        landing_strength,
    } = crate::physics_observation::audio(world).map_err(RuntimeError::message)?;
    let config = world
        .get_resource::<Owners>()
        .and_then(|v| v.0.get(&(session, race)))
        .ok_or_else(|| RuntimeError::message("Unbound native audio resources"))?;
    let index = if triangle >= 0. {
        config
            .triangles
            .get(triangle as usize)
            .copied()
            .unwrap_or(-1)
    } else {
        -1
    };
    let road = (index >= 0).then(|| &config.roads[index as usize]);
    let values = [
        host[0],
        speed,
        collision,
        steering,
        state,
        dual,
        drifting,
        index as f64,
        road.map_or(0., |r| r.volume0),
        road.map_or(0., |r| r.volume100),
        road.map_or(0., |r| r.spacing as u8 as f64),
        road.map_or(0., |r| r.length),
        road.map_or(1., |r| r.sample_rate),
        host[1],
        host[2],
        host[3],
        charger as f64,
        exceed as f64,
        host.get(4).copied().unwrap_or(0.0),
        config.available as f64,
        config.policy as f64,
        animation,
        config.charge_boost_by_speed,
        landing as f64,
        landing_strength,
        0.,
    ];
    let mut out = vec![index as f64];
    out.extend(crate::presentation_rules::sound(
        world, session, 0, &values,
    )?);
    Ok(out)
}
pub fn clear(world: &mut World) {
    world.remove_resource::<Owners>();
}
// PARITY-LOCK(audio-mixer-number): Math.log/pow primitive imports preserve the
// existing Number results and AudioParam thresholds. Native libm/vector tables
// may remove two imports (NOT_MEASURED); exhaustively prove 10001 attenuation
// bins, f32 boundary inputs, mute/reentry and CPU A/B before replacing them.
pub fn audio_gain(volume: f64, group: f64, enabled: bool) -> f64 {
    let rounded = if enabled {
        (volume * group) as f32 as f64
    } else {
        0.
    };
    let attenuation = if rounded == 0. {
        -10000.
    } else {
        (-((crate::number_math::log((1. / rounded) as f32 as f64) as f32 as f64) * 1000.) as f32
            as f64)
            .trunc()
    };
    if (-10000. ..=0.).contains(&attenuation) {
        crate::number_math::pow(10., attenuation / 2000.)
    } else {
        f64::NAN
    }
}

//! Native read-only physics access. The cached SystemParam declares exactly
//! Kart/Step read dependencies and does not move either authoritative component.
use bevy::prelude::*;
use openkart_simulation::app_runtime::{number_word, physics, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HudObservation {
    pub speed_kmh: f64,
    pub main_ratio: f64,
    pub team_ratio: f64,
    pub team_booster: bool,
    pub team_full_at_ms: Option<u32>,
}

#[derive(Resource)]
struct Access(physics::ReadContext);
#[derive(Resource)]
struct AudioAccess(physics::AudioContext);

pub(crate) fn read<R>(
    world: &mut World,
    run: impl FnOnce(physics::PhysicsRead<'_>) -> Result<R>,
) -> Result<R> {
    if !world.contains_resource::<Access>() {
        let access = physics::ReadContext::new(world);
        world.insert_resource(Access(access));
    }
    world.resource_scope(|world, mut access: Mut<Access>| access.0.read(world, run))
}

pub(crate) fn snapshot(world: &mut World) -> Result<([f64; 512], [u8; 36])> {
    read(world, |physics| Ok((*physics.numbers(), *physics.flags())))
}

pub(crate) fn charger(world: &mut World) -> Result<(bool, f64)> {
    read(world, |physics| {
        physics
            .charger()
            .map(|value| (value.active, value.duration))
    })
}

pub(crate) fn slots(world: &mut World) -> Result<Vec<f64>> {
    read(world, |physics| {
        let slots = physics.slots()?;
        // Only the external HUD slot ABI is numeric. Native observation and
        // charger consumers use the borrowed semantic result directly.
        let mut out = Vec::with_capacity(4 + slots.items.len() * 2);
        out.extend([
            0.,
            0.,
            slots.window_visible as u8 as f64,
            slots.items.len() as f64,
        ]);
        out.extend_from_slice(slots.items);
        out.extend_from_slice(slots.disabled);
        Ok(out)
    })
}

pub(crate) fn hud(world: &mut World) -> Result<HudObservation> {
    read(world, |physics| {
        let a = physics.numbers();
        let flags = physics.flags();
        let n = |slot: usize| a[32 + slot];
        let unlimited = (a[292].max(1.) as f32 as f64) == 1.;
        Ok(HudObservation {
            speed_kmh: n(57),
            main_ratio: a[223],
            team_ratio: if unlimited { 0. } else { n(4) },
            team_booster: !unlimited && a[293] != 0.,
            team_full_at_ms: (flags[5] != 0).then(|| number_word(n(83))),
        })
    })
}

pub(crate) fn driving_events(world: &mut World) -> Result<(bool, u32)> {
    read(world, |physics| Ok(physics.driving_events()))
}

pub(crate) fn audio(world: &mut World) -> Result<physics::AudioInput> {
    extract_audio(world, false)
}

pub(crate) fn host_audio(world: &mut World) -> Result<Vec<f64>> {
    let (charging, active, pressed) = crate::race_lifecycle::audio_driver(world)
        .map(|(session, race, pressed)| {
            let (charging, active) = crate::race_slipstream::audio_draft(world, session, race);
            (charging, active, pressed)
        })
        .unwrap_or_default();
    let mut words = audio_words(&extract_audio(world, true)?);
    words.extend([charging, active, pressed].map(|flag| f64::from(u8::from(flag))));
    Ok(words)
}

fn extract_audio(world: &mut World, placements: bool) -> Result<physics::AudioInput> {
    if !world.contains_resource::<AudioAccess>() {
        let access = physics::AudioContext::new(world);
        world.insert_resource(AudioAccess(access));
    }
    world.resource_scope(|world, mut access: Mut<AudioAccess>| {
        if placements {
            access.0.extract_with_placement_sounds(world)
        } else {
            access.0.extract_and_acknowledge(world)
        }
    })
}

/// Stable numeric layout for the host audio adapter: speed, collision,
/// steering collision, physics state, dual boost state, drifting, primary
/// wheel triangle, charger flag, exceed flag, animation slot, landing flag,
/// and landing shock strength.
pub(crate) fn audio_words(input: &physics::AudioInput) -> Vec<f64> {
    vec![
        input.speed,
        input.collision,
        input.steering,
        input.state,
        input.dual,
        input.drifting,
        input.triangle,
        input.charger as f64,
        input.exceed as f64,
        input.animation,
        input.landing as f64,
        input.landing_strength,
    ]
}

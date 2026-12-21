//! Process FactorRegistry and scene weather/lens effects in the existing App.
//! Clocks and the CRT stream are shared across camera/light/drift/weather owners.
pub(crate) mod events;
pub use events::EventSceneFrame;
mod balloon;
#[cfg(feature = "desktop")]
pub(crate) use balloon::wire_indices as balloon_wire_indices;
pub use balloon::SharedBalloon;
mod coating;
mod decoration;
pub(crate) mod headband;
#[cfg(feature = "desktop")]
pub(crate) use decoration::DecorationParams;
mod particle;
pub use coating::CoatingFrame;
pub use particle::SharedParticle;
pub type SharedTail = std::sync::Arc<std::sync::Mutex<crate::lamp_fx::Tail>>;
use openkart_race_hud::sine;
pub(crate) mod weather;
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use std::collections::BTreeMap;
pub use weather::{Body, WeatherDraw, WeatherInput};
pub(crate) fn is_numeric_space(c: char) -> bool {
    matches!(c,'\u{9}'..='\u{d}'|'\u{20}'|'\u{a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}')
}
fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
pub(crate) fn f(v: f64) -> f64 {
    (v as f32) as f64
}
fn uint(v: f64) -> u32 {
    if !v.is_finite() {
        0
    } else {
        v.trunc().rem_euclid(4294967296.) as u32
    }
}
pub(crate) use crate::number_math::{cos as angle_cos, sin as angle_sin, tan as angle_tan};
#[derive(Clone, Copy, Default)]
pub(crate) struct Light {
    random: u32,
    active: bool,
    mode: u32,
    transitioning: bool,
    pulses: u32,
    completed: u32,
    rate: f64,
    current: f64,
    target: f64,
}
#[derive(Clone, Copy, Default)]
pub(crate) struct Shake {
    random: u32,
    anchor: u32,
    count: u32,
    duration_anchor: u32,
    sample: [f64; 3],
    giant_tag: u32,
    giant: f64,
}
#[derive(Clone, Copy, Default)]
pub(crate) struct Wave {
    anchor: u32,
    enabled: bool,
}
pub(crate) enum Owner {
    Random(f64),
    Anchor(u32),
    Sample([f64; 3]),
    Light(Light),
    Shake(Shake),
    Wave(Wave),
    Weather(weather::Weather),
    Lens(weather::Lens),
    Event(events::State),
    Lamp(crate::lamp_fx::Lamp),
    Tail(SharedTail),
    Coating(coating::Clock),
    Balloon(SharedBalloon),
    Decoration(decoration::Decoration),
    Particle(SharedParticle),
}
#[derive(Resource, Default)]
pub(crate) struct FxOwners {
    next: u32,
    pub(crate) owners: BTreeMap<u32, Owner>,
    event_drivers: BTreeMap<u32, (u32, usize)>,
    balloons: BTreeMap<u32, std::sync::Weak<std::sync::Mutex<balloon::Balloon>>>,
    particles: BTreeMap<u32, std::sync::Weak<std::sync::Mutex<particle::Particle>>>,
    tails: BTreeMap<u32, std::sync::Weak<std::sync::Mutex<crate::lamp_fx::Tail>>>,
}
fn resource(world: &mut World) -> Mut<'_, FxOwners> {
    world.init_resource::<FxOwners>();
    world.resource_mut::<FxOwners>()
}
fn random(owners: &mut FxOwners, id: u32) -> Result<u32, RuntimeError> {
    let Some(Owner::Random(seed)) = owners.owners.get_mut(&id) else {
        return Err(error("Process CRT random owner missing"));
    };
    Ok(next_random(seed))
}
fn next_random(seed: &mut f64) -> u32 {
    let value = 214013_u32.wrapping_mul(uint(*seed)).wrapping_add(2531011);
    *seed = value as f64;
    (value >> 16) & 32767
}

#[cfg(test)]
pub fn random_state(world: &World, id: u32) -> Result<u32, RuntimeError> {
    world
        .get_resource::<FxOwners>()
        .ok_or_else(|| error("Process CRT random owner missing"))?
        .random_state(id)
}

impl FxOwners {
    pub(crate) fn next_driving_random(&mut self, id: u32) -> Result<u32, RuntimeError> {
        random(self, id)
    }
    /// Single-owner hot reducers borrow the existing row without removing it.
    /// Resolve the row first so disposed-owner errors keep their ABI priority.
    fn with_local_owner<R>(
        &mut self,
        id: u32,
        run: impl FnOnce(&mut Owner) -> Result<R, RuntimeError>,
    ) -> Result<R, RuntimeError> {
        let owner = self
            .owners
            .get_mut(&id)
            .ok_or_else(|| error("Process FX owner disposed"))?;
        run(owner)
    }

    pub(crate) fn random_state(&self, id: u32) -> Result<u32, RuntimeError> {
        match self.owners.get(&id) {
            Some(Owner::Random(value)) => Ok(uint(*value)),
            _ => Err(error("Process CRT random owner missing")),
        }
    }
    /// Borrow the actual factor and CRT row together. Iterating references
    /// avoids evacuating either owner or copying its mutable state. Validation
    /// of the random binding remains lazy at the exact first RNG invocation.
    // Optimization note (factor-row-lookup): the reference scan keeps both BTreeMap
    // owners resident and preserves lazy RNG failures. A typed arena with
    // disjoint indexed rows can remove this lookup scan; NOT_MEASURED. Retain
    // exact CRT draws, self-alias rejection, hidden/pause/repeat and failed
    // weather prefixes before replacing this storage boundary.
    fn with_random_factor<R>(
        &mut self,
        id: u32,
        run: impl FnOnce(
            &mut Owner,
            &mut dyn FnMut(u32) -> Result<u32, RuntimeError>,
        ) -> Result<R, RuntimeError>,
    ) -> Result<R, RuntimeError> {
        let random_id = match self.owners.get(&id) {
            Some(Owner::Light(value)) => value.random,
            Some(Owner::Weather(value)) => value.random,
            Some(_) => 0,
            None => return Err(error("Process FX owner disposed")),
        };
        let mut factor = None;
        let mut stream = None;
        for (key, value) in &mut self.owners {
            if *key == id {
                factor = Some(value);
            } else if *key == random_id {
                stream = Some(value);
            }
        }
        let mut next = |requested| {
            if requested != random_id {
                return Err(error("Process CRT random owner missing"));
            }
            match stream.as_deref_mut() {
                Some(Owner::Random(seed)) => Ok(next_random(seed)),
                _ => Err(error("Process CRT random owner missing")),
            }
        };
        run(factor.unwrap(), &mut next)
    }
    pub(crate) fn route_environment(
        &mut self,
        ids: [u32; 4],
        route: openkart_simulation::race_driver::RoutePresentation,
        rain_on_start: bool,
        flash: bool,
    ) -> Result<(), RuntimeError> {
        if flash {
            let Some(Owner::Light(light)) = self.owners.get_mut(&ids[0]) else {
                return Err(error("Race light owner missing"));
            };
            light.active = true;
        }
        for (id, enabled) in [
            (ids[1], route.rain.unwrap_or(rain_on_start)),
            (ids[2], route.snow.unwrap_or(true)),
        ] {
            if id != 0 {
                let Some(Owner::Weather(weather)) = self.owners.get_mut(&id) else {
                    return Err(error("Race weather owner missing"));
                };
                weather.set_enabled(enabled);
            }
        }
        if ids[3] != 0 {
            let Some(Owner::Lens(lens)) = self.owners.get_mut(&ids[3]) else {
                return Err(error("Race lens owner missing"));
            };
            lens.set_enabled(route.lens);
        }
        Ok(())
    }
    pub(crate) fn reset_observed_environment(
        &mut self,
        ids: [u32; 8],
        seed: u32,
        rain_on_start: bool,
    ) -> Result<(), RuntimeError> {
        self.set_random_state(ids[0], seed)?;
        let Some(Owner::Light(light)) = self.owners.get_mut(&ids[1]) else {
            return Err(error("Race light owner missing"));
        };
        *light = Light { random: ids[0], ..Default::default() };
        for (id, enabled) in [(ids[4], rain_on_start), (ids[5], true)] {
            if id != 0 {
                let Some(Owner::Weather(weather)) = self.owners.get_mut(&id) else {
                    return Err(error("Race weather owner missing"));
                };
                weather.reset(enabled);
            }
        }
        if ids[6] != 0 {
            let Some(Owner::Lens(lens)) = self.owners.get_mut(&ids[6]) else {
                return Err(error("Race lens owner missing"));
            };
            lens.reset();
        }
        Ok(())
    }
    pub(crate) fn reset_race(
        &mut self,
        ids: [u32; 8],
        seed: u32,
        rain_on_start: bool,
        route: openkart_simulation::race_driver::RoutePresentation,
    ) -> Result<(), RuntimeError> {
        if ids[0] != 0 {
            self.set_random_state(ids[0], seed)?;
        }
        if ids[1] != 0 {
            let Some(Owner::Light(light)) = self.owners.get_mut(&ids[1]) else {
                return Err(error("Race light owner missing"));
            };
            *light = Light {
                random: ids[0],
                ..Default::default()
            };
        }
        if ids[2] != 0 {
            let (random, anchor) = match self.owners.get(&ids[2]) {
                Some(Owner::Shake(shake)) => (shake.random, shake.anchor),
                _ => return Err(error("Expected camera shake owner")),
            };
            self.owners.insert(
                ids[2],
                Owner::Shake(Shake {
                    random,
                    anchor,
                    ..Default::default()
                }),
            );
            anchor_set(self, anchor, 0)?;
        }
        if ids[3] != 0 {
            let anchor = match self.owners.get(&ids[3]) {
                Some(Owner::Wave(wave)) => wave.anchor,
                _ => return Err(error("Expected camera wave owner")),
            };
            self.owners.insert(
                ids[3],
                Owner::Wave(Wave {
                    anchor,
                    ..Default::default()
                }),
            );
            anchor_set(self, anchor, 0)?;
        }
        if ids[4] != 0 {
            let Some(Owner::Weather(weather)) = self.owners.get_mut(&ids[4]) else {
                return Err(error("Race rain owner missing"));
            };
            weather.reset(route.rain.unwrap_or(rain_on_start));
        }
        if ids[5] != 0 {
            let Some(Owner::Weather(weather)) = self.owners.get_mut(&ids[5]) else {
                return Err(error("Race snow owner missing"));
            };
            weather.reset(route.snow.unwrap_or(true));
        }
        if ids[6] != 0 {
            let Some(Owner::Lens(lens)) = self.owners.get_mut(&ids[6]) else {
                return Err(error("Race lens owner missing"));
            };
            lens.reset();
            lens.set_enabled(route.lens);
        }
        if ids[7] != 0 {
            let Some(Owner::Sample(sample)) = self.owners.get_mut(&ids[7]) else {
                return Err(error("Camera shake sample owner missing"));
            };
            *sample = [0.; 3];
        }
        Ok(())
    }
    pub(crate) fn light_update(&mut self, id: u32) -> Result<f64, RuntimeError> {
        self.with_random_factor(id, |value, next| match value {
            Owner::Light(value) => light_step(value, next),
            _ => Err(error("Expected LightFactor owner")),
        })
    }
    pub(crate) fn weather_frame(
        &mut self,
        id: u32,
        input: WeatherInput,
    ) -> Result<WeatherDraw, RuntimeError> {
        self.with_random_factor(id, |value, next| match value {
            Owner::Weather(value) => value.update(input, &mut |id| next(id)),
            _ => Err(error("Expected native weather owner")),
        })
    }
    pub(crate) fn lens_frame(
        &mut self,
        id: u32,
        projection: [f64; 16],
        view: [f64; 16],
        width: f64,
        height: f64,
    ) -> Result<WeatherDraw, RuntimeError> {
        match self.owners.get_mut(&id) {
            Some(Owner::Lens(value)) => Ok(value.update(projection, view, width, height)),
            Some(_) => Err(error("Expected native lens owner")),
            None => Err(error("Process FX owner disposed")),
        }
    }

    pub(crate) fn set_random_state(&mut self, id: u32, state: u32) -> Result<(), RuntimeError> {
        match self.owners.get_mut(&id) {
            Some(Owner::Random(v)) => {
                *v = state as f64;
                Ok(())
            }
            _ => Err(error("Process CRT random owner missing")),
        }
    }
}
fn anchor_get(o: &FxOwners, id: u32) -> Result<u32, RuntimeError> {
    match o.owners.get(&id) {
        Some(Owner::Anchor(v)) => Ok(*v),
        _ => Err(error("Process camera anchor missing")),
    }
}
fn anchor_set(o: &mut FxOwners, id: u32, value: u32) -> Result<(), RuntimeError> {
    match o.owners.get_mut(&id) {
        Some(Owner::Anchor(v)) => {
            *v = value;
            Ok(())
        }
        _ => Err(error("Process camera anchor missing")),
    }
}
pub fn create(
    world: &mut World,
    kind: &str,
    values: &[f64],
    text: &str,
) -> Result<u32, RuntimeError> {
    let get = |i| values.get(i).copied().unwrap_or(0.);
    let owner = match kind {
        "random" => Owner::Random(if text == "clock" {
            uint((get(0) / 1000.).trunc()) as f64
        } else {
            get(0)
        }),
        "anchor" => Owner::Anchor(uint(get(0))),
        "sample" => Owner::Sample([get(0), get(1), get(2)]),
        "light" => Owner::Light(Light {
            random: uint(get(0)),
            ..Default::default()
        }),
        "shake" => Owner::Shake(Shake {
            random: uint(get(0)),
            anchor: uint(get(1)),
            ..Default::default()
        }),
        "wave" => Owner::Wave(Wave {
            anchor: uint(get(0)),
            ..Default::default()
        }),
        "rain" | "snow" => Owner::Weather(weather::Weather::new(
            kind == "rain",
            uint(get(0)),
            get(1) != 0.,
        )),
        "lamp-flare" => Owner::Lamp(crate::lamp_fx::Lamp::new(text)?),
        "tail-lamp" => Owner::Tail(std::sync::Arc::new(std::sync::Mutex::new(
            crate::lamp_fx::Tail::new(text)?,
        ))),
        "coating-clock" => Owner::Coating(coating::Clock::new(values)),
        "balloon" => Owner::Balloon(std::sync::Arc::new(std::sync::Mutex::new(
            balloon::Balloon::new(values)?,
        ))),
        "decoration" => Owner::Decoration(decoration::Decoration::new(values)?),
        "particle-modification" => Owner::Particle(std::sync::Arc::new(std::sync::Mutex::new(
            particle::Particle::new(values)?,
        ))),
        "event-effects" if text == "resident-visuals" => Owner::Event(events::State::resident()),
        "event-effects" => Owner::Event(events::State::new()),
        "lens" => Owner::Lens(weather::Lens::new([get(0), get(1), get(2)])),
        _ => return Err(error("Unknown native process FX kind")),
    };
    let mut owners = resource(world);
    match &owner {
        Owner::Light(v) => {
            if !matches!(owners.owners.get(&v.random), Some(Owner::Random(_))) {
                return Err(error("Process CRT random owner missing"));
            }
        }
        Owner::Shake(v) => {
            if !matches!(owners.owners.get(&v.random), Some(Owner::Random(_))) {
                return Err(error("Process CRT random owner missing"));
            }
            anchor_get(&owners, v.anchor)?;
        }
        Owner::Wave(v) => {
            anchor_get(&owners, v.anchor)?;
        }
        Owner::Weather(v) => {
            if !matches!(owners.owners.get(&v.random), Some(Owner::Random(_))) {
                return Err(error("Process CRT random owner missing"));
            }
        }
        _ => {}
    }
    owners.next = owners
        .next
        .checked_add(1)
        .ok_or_else(|| error("Process FX handle space exhausted"))?;
    let id = owners.next;
    owners.balloons.retain(|_, v| v.strong_count() != 0);
    owners.particles.retain(|_, v| v.strong_count() != 0);
    owners.tails.retain(|_, v| v.strong_count() != 0);
    if let Owner::Balloon(value) = &owner {
        owners.balloons.insert(id, std::sync::Arc::downgrade(value));
    }
    if let Owner::Particle(value) = &owner {
        owners
            .particles
            .insert(id, std::sync::Arc::downgrade(value));
    }
    if let Owner::Tail(value) = &owner {
        owners.tails.insert(id, std::sync::Arc::downgrade(value));
    }
    owners.owners.insert(id, owner);
    Ok(id)
}
pub fn drop_owner(world: &mut World, id: u32) -> bool {
    if let Ok(flight) = headband_owner_checked(world, id) {
        *flight.lock().unwrap_or_else(|e| e.into_inner()) = Default::default();
    }
    // Cold disposal removes only this writer's leases, even when scenes/views
    // outlive the ProcessFX owner. Stale cleanup cannot clear a new writer.
    for mut columns in world
        .query::<&mut openkart_simulation::app_runtime::SceneColumns>()
        .iter_mut(world)
    {
        columns.instance().release_pose_owner(id);
    }
    let mut owners = resource(world);
    owners.event_drivers.retain(|_, (owner, _)| *owner != id);
    let removed = owners.owners.remove(&id).is_some();
    owners.balloons.retain(|_, v| v.strong_count() != 0);
    owners.particles.retain(|_, v| v.strong_count() != 0);
    owners.tails.retain(|_, v| v.strong_count() != 0);
    removed
}
pub(crate) fn headband_owner(world: &World, id: u32) -> Result<headband::Shared, RuntimeError> {
    headband_owner_checked(world, id).map_err(error)
}
pub(crate) fn headband_owner_checked(
    world: &World,
    id: u32,
) -> Result<headband::Shared, &'static str> {
    match world
        .get_resource::<FxOwners>()
        .and_then(|owners| owners.owners.get(&id))
    {
        Some(Owner::Decoration(value)) if value.kind == 2 => Ok(value.flight.clone()),
        _ => Err("Head band owner missing"),
    }
}
/// Typed socket admission must select the exact four scene owners whose clocks
/// and reset callbacks the existing Decoration state machine will advance.
pub(crate) fn validate_headband_bindings(
    world: &World,
    id: u32,
    bindings: &[[u32; 3]],
) -> Result<(), &'static str> {
    let Some(Owner::Decoration(value)) = world
        .get_resource::<FxOwners>()
        .and_then(|owners| owners.owners.get(&id))
    else {
        return Err("Head band owner missing");
    };
    if value.kind != 2 {
        return Err("Head band owner missing");
    }
    if !value.bound || bindings.len() != 4 || value.scenes.as_slice() != bindings {
        return Err("Head band source/slot owner mismatch");
    }
    Ok(())
}
pub fn count(world: &World) -> usize {
    world.get_resource::<FxOwners>().map_or(0, |v| {
        v.owners
            .values()
            .filter(|owner| {
                !matches!(
                    owner,
                    Owner::Balloon(_) | Owner::Particle(_) | Owner::Tail(_)
                )
            })
            .count()
            + v.balloons
                .values()
                .filter(|value| value.strong_count() != 0)
                .count()
            + v.tails
                .values()
                .filter(|value| value.strong_count() != 0)
                .count()
            + v.particles
                .values()
                .filter(|value| value.strong_count() != 0)
                .count()
    })
}
impl FxOwners {
    fn with_owner<T>(
        &mut self,
        id: u32,
        run: impl FnOnce(&mut Owner, &mut FxOwners) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        let mut owner = self
            .owners
            .remove(&id)
            .ok_or_else(|| error("Process FX owner disposed"))?;
        let result = run(&mut owner, self);
        self.owners.insert(id, owner);
        result
    }
}
fn with_owner<T>(
    world: &mut World,
    id: u32,
    run: impl FnOnce(&mut Owner, &mut FxOwners) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    resource(world).with_owner(id, run)
}

fn light_step(
    v: &mut Light,
    next: &mut (impl FnMut(u32) -> Result<u32, RuntimeError> + ?Sized),
) -> Result<f64, RuntimeError> {
    if !v.active {
        return Ok(1.);
    }
    if v.transitioning {
        v.current = f(f(f(v.target - v.current) * v.rate) + v.current);
        if v.current < 0.5 {
            v.mode = 1
        }
        if v.current <= 0.2 || v.current >= 1. {
            v.transitioning = false;
            if v.pulses >= v.completed {
                v.completed += 1
            } else {
                v.active = false;
                v.pulses = 0;
                v.completed = 0
            }
        }
    } else if next(v.random)? % 100 >= 5 {
        v.mode = 0
    } else {
        v.mode = 1;
        v.transitioning = true;
        v.target = if v.current <= 0. { 0. } else { 1. };
        v.current = 1.;
        if v.pulses == 0 {
            v.pulses = next(v.random)? % 4 + 2;
            v.completed = 0
        }
        let value = next(v.random)? % 100;
        v.rate = if v.target > 0. {
            f(0.01)
        } else {
            f(f(f(0.01) * value as f64) + f(0.003))
        };
        if value == 0 {
            v.rate = f(0.01)
        }
    }
    Ok(if !v.active || v.mode == 0 {
        1.
    } else if v.mode == 1 {
        2.
    } else {
        4.
    })
}
pub(crate) fn shake_parameters(parameter: &str) -> Option<(f64, f64)> {
    let p = parameter.strip_prefix("shake")?;
    let (a, b) = p.split_once(',')?;
    if a.is_empty() || b.is_empty() || !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((
        a.parse().unwrap_or(f64::INFINITY),
        b.parse().unwrap_or(f64::INFINITY),
    ))
}
fn shake_step(
    v: &mut Shake,
    o: &mut FxOwners,
    time: f64,
    parameter: &str,
    sample_id: u32,
) -> Result<[f64; 3], RuntimeError> {
    if v.giant_tag == 1 || v.giant_tag == 0 && v.count == 0 {
        return Ok([0.; 3]);
    }
    let now = uint(time);
    let parsed = shake_parameters(parameter);
    let divisor = f(if let Some((a, _)) = parsed {
        f(a * f(-90.)) + f(10000.)
    } else if v.giant_tag == 3 {
        v.giant
    } else {
        800.
    });
    let duration = f(parsed.map(|v| v.1).unwrap_or(2100.));
    let mut anchor = anchor_get(o, v.anchor)?;
    if anchor == 0 {
        anchor = now;
        anchor_set(o, v.anchor, now)?
    }
    let mut sample = if sample_id == 0 {
        v.sample
    } else {
        match o.owners.get(&sample_id) {
            Some(Owner::Sample(s)) => *s,
            _ => return Err(error("Camera shake sample owner missing")),
        }
    };
    if now.wrapping_sub(anchor) > 10 && anchor != 0 {
        anchor_set(o, v.anchor, 0)?;
        for value in &mut sample {
            *value = (random(o, v.random)? % 1000) as f64 - 500.
        }
        if sample_id == 0 {
            v.sample = sample
        } else if let Some(Owner::Sample(s)) = o.owners.get_mut(&sample_id) {
            *s = sample
        }
    }
    let mut elapsed = now.wrapping_sub(v.duration_anchor);
    if duration > 0. && (v.duration_anchor == 0 || f(elapsed as f64) > duration) {
        v.duration_anchor = now;
        elapsed = 0
    }
    let mut out = [0.; 3];
    if v.giant_tag == 3 {
        let fade = if duration > 0. {
            (duration - elapsed as f64) / duration
        } else {
            1.
        };
        for i in 0..3 {
            out[i] = f(sample[i] / divisor * fade)
        }
    } else {
        let fade = if duration > 0. {
            f(f(duration - f(elapsed as f64)) / duration)
        } else {
            f(1.)
        };
        for i in 0..3 {
            out[i] = f(f(f(sample[i]) / divisor) * fade)
        }
    }
    Ok([out[0], out[2], if out[1] == 0. { 0. } else { f(-out[1]) }])
}
pub fn shake_update(
    world: &mut World,
    id: u32,
    time: f64,
    surface: &str,
    sample_id: u32,
) -> Result<[f64; 3], RuntimeError> {
    with_owner(world, id, |v, o| match v {
        Owner::Shake(v) => shake_step(v, o, time, surface, sample_id),
        _ => Err(error("Expected camera shake owner")),
    })
}
pub(crate) fn wave_parameters(parameter: &str) -> Option<[f64; 4]> {
    let p = parameter
        .strip_prefix("wave")?
        .trim_end_matches(is_numeric_space);
    let parts: Vec<_> = p.split(',').collect();
    if parts.len() != 4
        || parts
            .iter()
            .any(|s| s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some(std::array::from_fn(|i| {
        parts[i].parse().unwrap_or(f64::INFINITY)
    }))
}
fn wave_step(
    v: &mut Wave,
    o: &mut FxOwners,
    time: f64,
    parameter: &str,
    body: Body,
    mut position: [f64; 3],
    axis_gate: bool,
) -> Result<[f64; 3], RuntimeError> {
    if !v.enabled {
        return Ok(position);
    }
    let p = wave_parameters(parameter);
    let mode = p.map(|p| uint(p[0])).unwrap_or(0);
    let amplitude = f(p.map(|p| f(p[1] / f(1000.)) * f(3.)).unwrap_or(0.13));
    let frequency = f(p.map(|p| p[2]).unwrap_or(8.));
    let duration = p.map(|p| f(p[3])).unwrap_or(0.);
    let now = uint(time);
    let mut anchor = anchor_get(o, v.anchor)?;
    if anchor == 0 {
        anchor = now;
        anchor_set(o, v.anchor, now)?
    }
    let elapsed = now.wrapping_sub(anchor);
    if duration != 0. && duration <= f(elapsed as f64) {
        anchor_set(o, v.anchor, 0)?;
        return Ok(position);
    }
    if axis_gate && mode > 2 {
        return Ok(position);
    }
    let angle = f(f(f(f(6.2831802) * f(elapsed as f64)) / f(1000.)) * frequency);
    let sine = f(sine::native_sine(angle)?);
    let remaining = if duration == 0. {
        None
    } else {
        Some(f(duration - f(elapsed as f64)))
    };
    let mut apply = |axis: [f64; 3], sine: f64| {
        for i in 0..3 {
            let mut offset = f(f(axis[i] * sine) * amplitude);
            if let Some(r) = remaining {
                offset = f(f(offset * r) / duration)
            }
            position[i] = f(position[i] + offset)
        }
    };
    if mode <= 1 {
        apply(body.right, sine)
    }
    if mode == 0 || mode == 2 {
        apply(body.up, sine)
    }
    if mode == 0 {
        apply(body.forward, f(-sine))
    }
    Ok(position)
}
pub fn wave_update(
    world: &mut World,
    id: u32,
    time: f64,
    surface: &str,
    body: Body,
    position: [f64; 3],
    axis_gate: bool,
) -> Result<[f64; 3], RuntimeError> {
    with_owner(world, id, |v, o| match v {
        Owner::Wave(v) => wave_step(v, o, time, surface, body, position, axis_gate),
        _ => Err(error("Expected camera wave owner")),
    })
}
#[cfg(test)]
pub fn lens_frame(
    world: &mut World,
    id: u32,
    projection: [f64; 16],
    view: [f64; 16],
    width: f64,
    height: f64,
) -> Result<WeatherDraw, RuntimeError> {
    resource(world).lens_frame(id, projection, view, width, height)
}

pub fn read_text(world: &World, id: u32, op: u32) -> Result<String, RuntimeError> {
    match (
        world
            .get_resource::<FxOwners>()
            .and_then(|fx| fx.owners.get(&id)),
        op,
    ) {
        (Some(Owner::Lamp(lamp)), 0) => lamp.config_json(),
        (Some(Owner::Tail(tail)), op @ (0 | 6)) => {
            let tail = tail.lock().map_err(|_| error("Tail owner poisoned"))?;
            if op == 0 {
                tail.projection_json()
            } else {
                tail.records_json()
            }
        }
        _ => Err(error("Unknown process FX text observation")),
    }
}

pub fn command(
    world: &mut World,
    id: u32,
    op: u32,
    values: &[f64],
    text: &str,
) -> Result<Vec<f64>, RuntimeError> {
    let get = |i| values.get(i).copied().unwrap_or(0.);
    if id == 0 && op == 128 {
        return Ok(particle::converge(values));
    }
    if id == 0 && op == 129 {
        return Ok(particle::enabled(values));
    }
    #[cfg(feature = "desktop")]
    if matches!(
        world
            .get_resource::<FxOwners>()
            .and_then(|v| v.owners.get(&id)),
        Some(Owner::Decoration(_))
    ) {
        return decoration_command(world, id, op, values, text);
    }
    if id == 0 && (120..=127).contains(&op) {
        return balloon::compute(op, values);
    }
    if id == 0 && op == 107 {
        return coating::copy_packet(values);
    }
    if id == 0 && op == 108 {
        return Ok(vec![coating::tick(get(0), get(1) != 0.)?]);
    }
    if id == 0 && (110..=114).contains(&op) {
        return events::compute(op, values, text);
    }
    if id == 0 && op == 101 {
        let mut lens = weather::Lens::new([0.; 3]);
        lens.positions(get(0), get(1), get(2), get(3));
        return Ok(lens.positions.iter().map(|v| *v as f64).collect());
    }
    if id == 0 && op == 102 {
        let mut data = weather::lens_uv();
        data.extend(weather::quad_indices(10, true).map(f64::from));
        return Ok(data);
    }
    if id == 0 && op == 103 {
        let count = uint(get(0)) as usize;
        if count > 16384 {
            return Err(error("Process quad index budget"));
        }
        return Ok(weather::quad_indices(count, false).map(f64::from).collect());
    }
    if id == 0 && op == 106 {
        return Ok(vec![f(get(0)), f(get(2)), f(-get(1))]);
    }
    if id == 0 && op == 104 {
        let source: serde_json::Value =
            serde_json::from_str(text).map_err(|_| error("Invalid lens owner projection"))?;
        let position = openkart_resources::track_summary::projected_lens_position(&source)
            .map_err(|reason| error(&reason))?;
        return Ok(position.map(Vec::from).unwrap_or_default());
    }
    if id == 0 && op == 105 {
        return validate_texture(values, text);
    }
    if id == 0 && op == 100 {
        return Ok(surface_mask(
            world,
            uint(get(0)),
            uint(get(1)),
            uint(get(2)),
            text,
            uint(get(3)),
        )?
        .to_vec());
    }
    with_owner(world, id, |owner, o| {
        Ok(match owner {
            Owner::Random(v) => match op {
                0 => {
                    let value = 214013_u32.wrapping_mul(uint(*v)).wrapping_add(2531011);
                    *v = value as f64;
                    vec![(value >> 16 & 32767) as f64]
                }
                1 => vec![*v],
                2 => {
                    *v = get(0);
                    vec![]
                }
                _ => return Err(error("Unknown CRT random operation")),
            },
            Owner::Anchor(v) => match op {
                0 => vec![*v as f64],
                1 => {
                    *v = uint(get(0));
                    vec![]
                }
                _ => return Err(error("Unknown camera anchor operation")),
            },
            Owner::Sample(v) => match op {
                0 => v.to_vec(),
                1 => {
                    *v = [get(0), get(1), get(2)];
                    vec![]
                }
                _ => return Err(error("Unknown camera sample operation")),
            },
            Owner::Light(v) => match op {
                0 => {
                    v.active = true;
                    vec![]
                }
                1 => vec![light_step(v, &mut |id| random(o, id))?],
                2 => vec![
                    v.active as u8 as f64,
                    v.mode as f64,
                    v.transitioning as u8 as f64,
                    v.pulses as f64,
                    v.completed as f64,
                    v.rate,
                    v.current,
                    v.target,
                ],
                3 => {
                    let value = get(1);
                    match uint(get(0)) {
                        0 => v.active = value != 0.,
                        1 => v.mode = uint(value),
                        2 => v.transitioning = value != 0.,
                        3 => v.pulses = uint(value),
                        4 => v.completed = uint(value),
                        5 => v.rate = value,
                        6 => v.current = value,
                        7 => v.target = value,
                        _ => return Err(error("Unknown light factor field")),
                    }
                    vec![]
                }
                _ => return Err(error("Unknown light factor operation")),
            },
            Owner::Shake(v) => match op {
                0 => {
                    v.count += 1;
                    anchor_set(o, v.anchor, 0)?;
                    vec![]
                }
                1 => {
                    if v.count > 0 {
                        v.count -= 1
                    }
                    if get(0) != 0. || v.count == 0 {
                        v.count = 0;
                        anchor_set(o, v.anchor, 0)?
                    }
                    vec![]
                }
                2 => {
                    let tag = uint(get(0));
                    if (tag == 3) != (v.giant_tag == 3) {
                        anchor_set(o, v.anchor, 0)?
                    }
                    v.giant_tag = tag;
                    v.giant = get(1);
                    vec![]
                }
                3 => {
                    let out = shake_step(v, o, get(0), text, uint(get(1)))?;
                    let sample = if get(1) == 0. {
                        v.sample
                    } else {
                        match o.owners.get(&uint(get(1))) {
                            Some(Owner::Sample(s)) => *s,
                            _ => return Err(error("Camera shake sample owner missing")),
                        }
                    };
                    out.into_iter().chain(sample).collect()
                }
                4 => vec![
                    v.count as f64,
                    v.duration_anchor as f64,
                    v.sample[0],
                    v.sample[1],
                    v.sample[2],
                    v.giant_tag as f64,
                    v.giant,
                    anchor_get(o, v.anchor)? as f64,
                ],
                6 => {
                    v.giant_tag = uint(get(0));
                    v.giant = get(1);
                    vec![]
                }
                5 => {
                    match uint(get(0)) {
                        0 => v.count = uint(get(1)),
                        1 => v.duration_anchor = uint(get(1)),
                        2 | 3 | 4 => v.sample[uint(get(0)) as usize - 2] = get(1),
                        _ => return Err(error("Unknown camera shake field")),
                    }
                    vec![]
                }
                _ => return Err(error("Unknown camera shake operation")),
            },
            Owner::Wave(v) => match op {
                0 => {
                    v.enabled = true;
                    anchor_set(o, v.anchor, 0)?;
                    vec![]
                }
                1 => {
                    v.enabled = false;
                    anchor_set(o, v.anchor, 0)?;
                    vec![]
                }
                2 => {
                    if values.len() < 14 {
                        return Err(error("Camera wave packet too short"));
                    }
                    let body = Body {
                        right: [get(1), get(2), get(3)],
                        up: [get(4), get(5), get(6)],
                        forward: [get(7), get(8), get(9)],
                        ..Default::default()
                    };
                    wave_step(
                        v,
                        o,
                        get(0),
                        text,
                        body,
                        [get(10), get(11), get(12)],
                        get(13) != 0.,
                    )?
                    .to_vec()
                }
                3 => vec![v.enabled as u8 as f64, anchor_get(o, v.anchor)? as f64],
                4 => {
                    v.enabled = get(0) != 0.;
                    vec![]
                }
                _ => return Err(error("Unknown camera wave operation")),
            },
            Owner::Weather(v) => match op {
                0 => {
                    v.reset(get(0) != 0.);
                    vec![]
                }
                1 => {
                    v.set_enabled(get(0) != 0.);
                    vec![]
                }
                2 => {
                    if values.len() < 36 {
                        return Err(error("Weather frame packet too short"));
                    }
                    let body = Body {
                        position: [get(4), get(5), get(6)],
                        right: [get(7), get(8), get(9)],
                        forward: [get(10), get(11), get(12)],
                        up: [get(13), get(14), get(15)],
                        state: uint(get(3)),
                    };
                    let input = WeatherInput {
                        time: uint(get(0)),
                        width: get(1),
                        height: get(2),
                        body,
                        camera_view: std::array::from_fn(|i| get(16 + i)),
                        camera_position: [get(32), get(33), get(34)],
                        mirror: get(35) != 0.,
                    };
                    v.update(input, &mut |id| random(o, id))?;
                    v.snapshot()
                }
                3 => v.snapshot(),
                4 => v.state(),
                6 => vec![v.needs_update(uint(get(0)), get(1) != 0.)? as u8 as f64],
                5 => {
                    v.set_field(uint(get(0)), get(1))?;
                    vec![]
                }
                _ => return Err(error("Unknown weather effect operation")),
            },
            Owner::Event(v) => return v.command(op, values, text),
            Owner::Lamp(v) => return v.command(op, values, text),
            Owner::Tail(v) => {
                return v
                    .lock()
                    .map_err(|_| error("Tail owner poisoned"))?
                    .command(op, values, text)
            }
            Owner::Coating(v) => return v.command(op, values),
            Owner::Balloon(v) => {
                return v
                    .lock()
                    .map_err(|_| error("Balloon owner poisoned"))?
                    .command(op, values)
            }
            Owner::Decoration(_) => return Err(error("Decoration command dispatch")),
            Owner::Particle(v) => {
                return v
                    .lock()
                    .map_err(|_| error("Particle owner poisoned"))?
                    .command(op, values)
            }
            Owner::Lens(v) => match op {
                0 => {
                    v.reset();
                    vec![]
                }
                1 => {
                    v.set_enabled(get(0) != 0.);
                    vec![]
                }
                2 => {
                    if values.len() < 34 {
                        return Err(error("Lens frame packet too short"));
                    }
                    v.update(
                        std::array::from_fn(|i| get(i)),
                        std::array::from_fn(|i| get(i + 16)),
                        get(32),
                        get(33),
                    );
                    v.snapshot()
                }
                3 => v.snapshot(),
                5 => {
                    v.point = [get(0), get(1), get(2)];
                    vec![]
                }
                6 => vec![v.enabled as u8 as f64, v.visible as u8 as f64],
                4 => {
                    v.positions(get(0), get(1), get(2), get(3));
                    v.snapshot()
                }
                _ => return Err(error("Unknown lens effect operation")),
            },
        })
    })
}
pub(crate) fn camera_surface_transition(
    world: &mut World,
    shake: u32,
    wave: u32,
    previous: &str,
    current: &str,
) -> Result<(), RuntimeError> {
    for (tag, suffix) in [(previous, "out"), (current, "in")] {
        if (shake != 0 && shake_parameters(tag).is_some()) || (wave != 0 && wave_parameters(tag).is_some()) {
            surface_mask(world, 0, shake, wave, &format!("{tag}:{suffix}:next"), 2)?;
        }
    }
    Ok(())
}

fn surface_mask(
    world: &mut World,
    light: u32,
    shake: u32,
    wave: u32,
    tag: &str,
    mask: u32,
) -> Result<[f64; 4], RuntimeError> {
    let base = tag
        .strip_suffix(":in:next")
        .or_else(|| tag.strip_suffix(":in:prev"))
        .or_else(|| tag.strip_suffix(":out:next"))
        .or_else(|| tag.strip_suffix(":out:prev"))
        .unwrap_or(tag);
    let entering = tag.contains(":in:");
    if mask & 1 != 0 && base == "flash" {
        command(world, light, 0, &[], "")?;
        return Ok([1., -1., -1., -1.]);
    }
    if mask & 2 != 0 && base == "lensflare" {
        return Ok([1., -1., -1., entering as u8 as f64]);
    }
    if mask & 4 != 0 && (base == "norain" || base == "rail, norain") {
        return Ok([1., tag.contains(":out:") as u8 as f64, -1., -1.]);
    }
    if mask & 4 != 0 && base == "nosnow" {
        return Ok([1., -1., tag.contains(":out:") as u8 as f64, -1.]);
    }
    if mask & 2 != 0 && shake_parameters(base).is_some() {
        command(
            world,
            shake,
            if entering { 0 } else { 1 },
            if entering { &[] } else { &[1.] },
            "",
        )?;
        return Ok([1., -1., -1., -1.]);
    }
    if mask & 2 != 0 && wave_parameters(base).is_some() {
        command(world, wave, if entering { 0 } else { 1 }, &[], "")?;
        return Ok([1., -1., -1., -1.]);
    }
    Ok([0., -1., -1., -1.])
}
// Optimization note (process-fx-compat): host object-shaped snapshots support the explicit
// Three/reference path and diagnostics. The production NativeWorld reads these
// same App owners directly; no per-frame host numeric packet is required there.
// Packed/SIMD FX is NOT_MEASURED; require exact shared RNG, pause/restart/reentry,
// mirror, failure/disposal and independent CPU/GPU evidence before replacement.

pub(crate) fn validate_texture(values: &[f64], source: &str) -> Result<Vec<f64>, RuntimeError> {
    use serde_json::Value;
    let value: Value =
        serde_json::from_str(source).map_err(|_| error("Invalid process texture metadata"))?;
    let s = |n: &str| value[n].as_str().unwrap_or("");
    let kind = s("kind");
    let phase = s("phase");
    let count = value["count"].as_u64().unwrap_or(0);
    let number = |i| values.get(i).copied().unwrap_or(f64::NAN);
    if phase == "source" {
        if kind == "lensSE" {
            if count != 1
                || s("sourceKind") != "rho"
                || s("sourceName").to_lowercase() != "etc.rho"
                || s("containerId") != "rho:etc.rho"
                || value["absenceAuthoritative"] != true
            {
                return Err(error("SE lens flare requires one complete etc.rho archive"));
            }
        } else {
            let path = match kind {
                "rain" => "etc_/rain.png",
                "snow" => "theme_/ice/texture/snow.png",
                _ => "etc_/lensFlare.png",
            };
            if count != 1 {
                return Err(error(&format!(
                    "{} exact source count must be {}1, got {}",
                    path,
                    if kind == "lens" { " " } else { "" },
                    count
                )));
            }
            if kind == "snow" && s("sourceName").to_lowercase() != "theme_ice.rho" {
                return Err(error(
                    "theme_/ice/texture/snow.png must come from theme_ice.rho",
                ));
            }
            if kind == "lens"
                && (s("sourceKind") != "rho5"
                    || s("sourceName") != "DataPack1_00001.rho5"
                    || s("containerId") != "rho5:datapack1")
            {
                return Err(error(
                    "etc_/lensFlare.png must come from the selected P3528 DataPack1",
                ));
            }
        }
    }
    if phase == "hash"
        && kind == "snow"
        && s("hash") != "1688e1d0cc36f0b19ca1f4e49771c006cc318704e7f2897ca362cbd543d48d23"
    {
        return Err(error(&format!("Unexpected snow.png SHA-256 {}", s("hash"))));
    }
    if phase == "image" {
        if kind == "lensSE" {
            if number(0) != 256.
                || number(1) != 256.
                || values.len() != 5
                || values[2..].iter().any(|n| !n.is_finite())
            {
                return Err(error("Invalid SE lens flare size or coordinates"));
            }
        } else if kind == "snow" && (number(0) != 32. || number(1) != 128.) {
            return Err(error(&format!(
                "Expected snow.png dimensions 32x128, got {}x{}",
                number(0),
                number(1)
            )));
        } else if kind == "lens" && (number(0) != 256. || number(1) != 256.) {
            return Err(error(&format!(
                "Expected etc_/lensFlare.png dimensions 256x256, got {}x{}",
                number(0),
                number(1)
            )));
        }
    }
    Ok(vec![1.])
}
pub fn validate_kind(world: &World, id: u32, kind: &str) -> Result<(), RuntimeError> {
    let owner = world
        .get_resource::<FxOwners>()
        .and_then(|o| o.owners.get(&id))
        .ok_or_else(|| error("Process FX owner disposed"))?;
    let valid = matches!(
        (owner, kind),
        (Owner::Random(_), "random")
            | (Owner::Anchor(_), "anchor")
            | (Owner::Sample(_), "sample")
            | (Owner::Light(_), "light")
            | (Owner::Shake(_), "shake")
            | (Owner::Wave(_), "wave")
            | (Owner::Lens(_), "lens")
            | (Owner::Event(_), "event-effects")
            | (Owner::Lamp(_), "lamp-flare")
            | (Owner::Tail(_), "tail-lamp")
            | (Owner::Coating(_), "coating-clock")
            | (Owner::Balloon(_), "balloon")
            | (Owner::Decoration(_), "decoration")
            | (Owner::Particle(_), "particle-modification")
    ) || matches!((owner,kind),(Owner::Weather(v),"rain")if v.is_rain())
        || matches!((owner,kind),(Owner::Weather(v),"snow")if !v.is_rain());
    if valid {
        Ok(())
    } else {
        Err(error("Native process FX owner kind mismatch"))
    }
}

pub(crate) fn contains_owner(world: &World, id: u32) -> bool {
    world.get_resource::<FxOwners>().is_some_and(|owners| owners.owners.contains_key(&id))
}

pub(crate) fn light_evidence(world: &World, id: u32) -> Option<[f64; 3]> {
    match world.get_resource::<FxOwners>()?.owners.get(&id)? {
        Owner::Light(value) => Some([f64::from(value.active), value.mode.into(), value.current]),
        _ => None,
    }
}

pub(crate) fn with_event_audio<T>(
    world: &mut World,
    id: u32,
    run: impl FnOnce(&mut events::State) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    resource(world).with_local_owner(id, |owner| match owner {
        Owner::Event(state) => run(state),
        _ => Err(error("Expected event effect audio owner")),
    })
}

impl FxOwners {
    pub(crate) fn event_scenes(&self, owner: u32) -> Result<Vec<EventSceneFrame>, RuntimeError> {
        match self.owners.get(&owner) {
            Some(Owner::Event(state)) => Ok(state.active_scenes()),
            _ => Err(error("Event effect owner disposed")),
        }
    }
}
pub fn event_templates(world: &World, owner: u32) -> Result<Vec<u32>, RuntimeError> {
    match world
        .get_resource::<FxOwners>()
        .and_then(|o| o.owners.get(&owner))
    {
        Some(Owner::Event(state)) => Ok(state.template_ids()),
        _ => Err(error("Event effect owner disposed")),
    }
}
pub fn bind_event_owner(world: &mut World, owner: u32, session: u32) -> Result<(), RuntimeError> {
    crate::simulation::validate(world, session)?;
    let mut all = resource(world);
    match all.owners.get(&owner) {
        Some(Owner::Event(state)) => state.bindable()?,
        _ => return Err(error("Event effect owner disposed")),
    }
    if let Some((bound, count)) = all.event_drivers.get_mut(&session) {
        if *bound != owner {
            return Err(error(
                "Numerical session already has another event effect owner",
            ));
        }
        *count += 1;
    } else {
        all.event_drivers.insert(session, (owner, 1));
    }
    Ok(())
}
pub fn unbind_event_owner(world: &mut World, owner: u32, session: u32) {
    let mut all = resource(world);
    if let Some((bound, count)) = all.event_drivers.get_mut(&session) {
        if *bound == owner {
            if *count > 1 {
                *count -= 1
            } else {
                all.event_drivers.remove(&session);
            }
        }
    }
}
impl FxOwners {
    pub(crate) fn event_driver_frame(
        &mut self,
        session: u32,
        triggers: &[(u32, f64)],
        expired: &[u32],
    ) -> Result<bool, RuntimeError> {
        let Some((owner, _)) = self.event_drivers.get(&session).copied() else {
            return Ok(false);
        };
        match self.owners.get_mut(&owner) {
            Some(Owner::Event(state)) => {
                state.enqueue_driver(triggers, expired)?;
                Ok(true)
            }
            _ => Err(error("Bound event effect owner disposed")),
        }
    }
}

impl FxOwners {
    pub(crate) fn lamp_frame(
        &mut self,
        id: u32,
        time: f64,
        camera: [f64; 3],
        attachments: &[[f64; 16]],
        enabled: bool,
        front: bool,
        rear: bool,
    ) -> Result<Vec<crate::lamp_fx::LampSprite>, RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Lamp(state) => state.frame(time, camera, attachments, enabled, front, rear),
            _ => Err(error("Expected lamp flare owner")),
        })
    }
}

impl FxOwners {
    pub(crate) fn tail_frame(
        &mut self,
        id: u32,
        time: f64,
        state: f64,
        root: &[f64; 16],
        attachments: &[[f64; 16]],
        camera: [f64; 3],
    ) -> Result<Vec<WeatherDraw>, RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Tail(value) => value
                .lock()
                .map_err(|_| error("Tail owner poisoned"))?
                .frame(time, state, root, attachments, camera),
            _ => Err(error("Expected tail lamp owner")),
        })
    }
}

pub fn tail_stats(world: &World, id: u32) -> Result<[f64; 3], RuntimeError> {
    match world
        .get_resource::<FxOwners>()
        .and_then(|all| all.owners.get(&id))
    {
        Some(Owner::Tail(value)) => Ok(value
            .lock()
            .map_err(|_| error("Tail owner poisoned"))?
            .stats()),
        _ => Err(error("Expected tail lamp owner")),
    }
}
pub fn tail_reset(world: &mut World, id: u32) -> Result<(), RuntimeError> {
    resource(world).tail_reset(id)
}
impl FxOwners {
    pub(crate) fn tail_reset(&mut self, id: u32) -> Result<(), RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Tail(value) => {
                value
                    .lock()
                    .map_err(|_| error("Tail owner poisoned"))?
                    .reset();
                Ok(())
            }
            _ => Err(error("Expected tail lamp owner")),
        })
    }
}

impl FxOwners {
    pub(crate) fn lamp_frozen(
        &mut self,
        id: u32,
        camera: [f64; 3],
    ) -> Result<Vec<crate::lamp_fx::LampSprite>, RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Lamp(value) => Ok(value.frozen(camera)),
            _ => Err(error("Expected lamp flare owner")),
        })
    }
}

impl FxOwners {
    pub(crate) fn tail_snapshot(&mut self, id: u32) -> Result<Vec<WeatherDraw>, RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Tail(value) => Ok(value
                .lock()
                .map_err(|_| error("Tail owner poisoned"))?
                .snapshot()),
            _ => Err(error("Expected tail lamp owner")),
        })
    }
}

impl FxOwners {
    pub(crate) fn coating_frame(
        &mut self,
        id: u32,
        time: f64,
        leases: &[u32],
    ) -> Result<Vec<CoatingFrame>, RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Coating(value) => value.frame(time, leases),
            _ => Err(error("Expected coating clock owner")),
        })
    }
    pub(crate) fn bind_coating_draw(&mut self, id: u32) -> Result<(), RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Coating(value) => value.bind(),
            _ => Err(error("Expected coating clock owner")),
        })
    }
    pub(crate) fn unbind_coating_draw(&mut self, id: u32) -> Result<(), RuntimeError> {
        self.with_local_owner(id, |owner| match owner {
            Owner::Coating(value) => value.unbind(),
            _ => Err(error("Expected coating clock owner")),
        })
    }
}
pub fn unbind_coating_draw(world: &mut World, id: u32) -> Result<(), RuntimeError> {
    resource(world).unbind_coating_draw(id)
}

#[cfg(feature = "desktop")]
fn decoration_command(
    world: &mut World,
    id: u32,
    op: u32,
    values: &[f64],
    text: &str,
) -> Result<Vec<f64>, RuntimeError> {
    decoration::with_params(world, |params| params.command(id, op, values, text))
}

pub fn balloon_owner(world: &World, id: u32) -> Result<SharedBalloon, RuntimeError> {
    match world
        .get_resource::<FxOwners>()
        .and_then(|owners| owners.owners.get(&id))
    {
        Some(Owner::Balloon(value)) => Ok(value.clone()),
        _ => Err(error("Expected balloon owner")),
    }
}
/// Explicit particle API owns lifecycle. Attachment collection only observes
/// visibility; World never invents an update/activation phase for this owner.
pub fn particle_owner(world: &World, id: u32) -> Result<SharedParticle, RuntimeError> {
    match world
        .get_resource::<FxOwners>()
        .and_then(|owners| owners.owners.get(&id))
    {
        Some(Owner::Particle(value)) => Ok(value.clone()),
        _ => Err(error("Particle modification owner missing")),
    }
}
pub fn tail_owner(world: &World, id: u32) -> Result<SharedTail, RuntimeError> {
    match world
        .get_resource::<FxOwners>()
        .and_then(|owners| owners.owners.get(&id))
    {
        Some(Owner::Tail(value)) => Ok(value.clone()),
        _ => Err(error("Expected tail lamp owner")),
    }
}

#[cfg(test)]
mod resident_tests;

//! Play1S state and camera; the existing M2 scene and Port consume every frame.
use crate::{actor_math::f, world_scene};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
use serde::Deserialize;
use std::collections::BTreeMap;
fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    stop: bool,
    #[serde(rename = "loop")]
    looped: bool,
    play_tick_ms: u32,
    delayed_play_ms: u32,
    near: f64,
    far: f64,
    position: [f64; 3],
    #[serde(default = "default_fov")]
    field_of_view_degrees: u32,
    #[serde(default)]
    projection: Option<[f64; 16]>,
}
fn default_fov() -> u32 {
    90
}
fn projection(config: &Config, width: f64, height: f64) -> [f64; 16] {
    if let Some(value) = config.projection {
        return value;
    }
    let near = f(config.near);
    let far = f(config.far);
    let depth = f(far / f(far - near));
    let mut value = [0.; 16];
    if config.field_of_view_degrees == 75 {
        let aspect = f(f(height) / f(width));
        let scale = 0.7673262357711792;
        value[0] = f(1. / scale);
        value[5] = f(1. / f(scale * aspect));
    } else {
        let aspect = f(f(width) / f(height));
        let scale = 1.0000011920928955;
        value[0] = scale;
        value[5] = f(scale / aspect);
    }
    value[10] = depth;
    value[11] = f(-f(depth * near));
    value[14] = 1.;
    value
}
fn valid_projection(config: &Config) -> bool {
    let Some(value) = config.projection else {
        return true;
    };
    let near = f(config.near);
    let far = f(config.far);
    let depth = f(far / f(far - near));
    value
        .iter()
        .all(|v| v.is_finite() && (*v as f32).is_finite())
        && value[0] > 0.
        && value[5] > 0.
        && value[14] == 1.
        && (value[10] as f32).to_bits() == (depth as f32).to_bits()
        && (value[11] as f32).to_bits() == (f(-f(depth * near)) as f32).to_bits()
        && value
            .iter()
            .enumerate()
            .all(|(i, v)| matches!(i, 0 | 5 | 6 | 10 | 11 | 14) || *v == 0.)
}
#[derive(Clone)]
struct Panel {
    config: Config,
    session: u32,
    time: u32,
    playing: bool,
    serial: u64,
    start: u32,
    duration: u32,
    delayed: u32,
    cycle: bool,
    view: [f64; 12],
    dirty: bool,
    camera: Option<([f64; 2], [f64; 53])>,
}
#[derive(Resource, Default)]
pub struct Panels(BTreeMap<u32, Panel>);
#[cfg(target_os = "macos")]
impl Panels {
    pub(crate) fn views(&self, session: u32) -> impl Iterator<Item = u32> + '_ {
        self.0
            .iter()
            .filter_map(move |(&id, panel)| (panel.session == session).then_some(id))
    }
}
pub fn stats(world: &World) -> serde_json::Value {
    let panels = world.get_resource::<Panels>();
    serde_json::json!({"panels":panels.map_or(0,|v|v.0.len()),"projectionOverrides":panels.map_or(0,|v|v.0.values().filter(|p|p.config.projection.is_some()).count())})
}
pub fn create(world: &mut World, id: u32, source: &str, time: f64) -> Result<(), RuntimeError> {
    if !time.is_finite() || time < 0. || source.len() > 16384 {
        return Err(error("Invalid panel source"));
    }
    let config: Config =
        serde_json::from_str(source).map_err(|_| error("Invalid panel binding"))?;
    if config.position.iter().any(|v| !v.is_finite())
        || config.position[0] != 0.
        || config.position[1] >= 0.
        || !config.near.is_finite()
        || !config.far.is_finite()
        || config.near <= 0.
        || config.far <= config.near
        || ![75, 90].contains(&config.field_of_view_degrees)
        || !valid_projection(&config)
    {
        return Err(error("Unsupported panel camera"));
    }

    let m = crate::world_scene::get_model(world, id).ok_or_else(|| error("Stale panel model"))?;
    if m.instance.sources.len() != 1
        || m.instance.race_enabled
        || m.instance.role.is_hud_scene()
        || m.instance.role.is_hud_portrait()
    {
        return Err(error("Foreign panel model"));
    }
    let session = m.session;
    crate::simulation::validate(world, session)?;
    let cy = f(config.position[1]);
    let cz = f(config.position[2]);
    let length = (cy * cy + cz * cz).sqrt();
    let ny = f(cy / length);
    let nz = f(cz / length);
    let mut view = [
        1.,
        0.,
        0.,
        -0.,
        0.,
        nz,
        f(-ny),
        f(-f(f(nz * cy) + f(f(-ny) * cz))),
        0.,
        f(-ny),
        f(-nz),
        f(f(ny * cy) + f(nz * cz)),
    ];
    if config.field_of_view_degrees == 75 {
        // The V1/Xun final consumer adds literal +0 at these Number seams.
        view[3] = 0.;
        view[7] += 0.;
        view[10] += 0.;
    }
    let tick = core::number_word(time);
    let mut p = Panel {
        delayed: if config.delayed_play_ms == 0 { 0 } else { tick },
        config,
        session,
        time: tick,
        playing: false,
        serial: 0,
        start: 0,
        duration: 0,
        cycle: false,
        view,
        dirty: true,
        camera: None,
    };
    if !p.config.stop {
        start(&mut p, 0., 0, tick)?;
    }
    world.init_resource::<Panels>();
    if world.resource::<Panels>().0.len() >= 256 || world.resource::<Panels>().0.contains_key(&id) {
        return Err(error("Panel owner budget"));
    }
    apply(world, id, &p)?;
    crate::world_scene::get_model_mut(world, id)
        .unwrap()
        .instance
        .role = crate::world_scene::ViewRole::HudScene;
    world.resource_mut::<Panels>().0.insert(id, p);
    Ok(())
}
fn start(p: &mut Panel, duration: f64, source: u32, time: u32) -> Result<(), RuntimeError> {
    p.serial = p
        .serial
        .checked_add(1)
        .filter(|v| *v <= 9_007_199_254_740_991)
        .ok_or_else(|| error("Panel serial overflow"))?;
    p.playing = true;
    p.start = time.wrapping_sub(source);
    // Match the original literal-zero test before uint32 conversion: nonzero
    // fractions and multiples of 2^32 can convert to zero without a fallback.
    p.duration = if duration == 0. {
        p.config.play_tick_ms
    } else {
        core::number_word(duration)
    };
    if p.config.looped {
        p.cycle = true;
    }
    Ok(())
}
fn apply(world: &mut World, id: u32, p: &Panel) -> Result<(), RuntimeError> {
    if p.playing {
        if p.config.looped {
            world_scene::command(world, id, 2, 0, 0.)?;
        }
        world_scene::command(world, id, 1, p.start, p.duration as f64)
    } else {
        world_scene::command(world, id, 3, 1, 0.)
    }
}
pub fn validate(world: &World, id: u32) -> Result<(), RuntimeError> {
    let p = world
        .get_resource::<Panels>()
        .and_then(|p| p.0.get(&id))
        .ok_or_else(|| error("Stale panel"))?;
    crate::simulation::validate(world, p.session)?;
    if !world
        .resource::<crate::views::Handles>()
        .models
        .contains_key(&id)
    {
        return Err(error("Stale panel model"));
    }
    Ok(())
}
pub fn command(
    world: &mut World,
    id: u32,
    op: u32,
    time: f64,
    duration: f64,
    source: f64,
) -> Result<(), RuntimeError> {
    if op > 3 || [time, duration, source].iter().any(|v| !v.is_finite()) || time < 0. {
        return Err(error("Invalid panel command"));
    }
    validate(world, id)?;
    let old = world.resource::<Panels>().0[&id].clone();
    let mut p = old.clone();
    let tick = core::number_word(time);
    if op == 0 {
        p.time = tick;
        p.dirty = true;
    }
    match op {
        0 => {
            if p.delayed != 0 && tick.wrapping_sub(p.delayed) > p.config.delayed_play_ms {
                start(&mut p, 0., 0, tick)?;
                p.delayed = 0;
            }
        }
        1 => start(&mut p, duration, core::number_word(source), tick)?,
        2 => p.playing = false,
        3 => {
            p.playing = false;
            p.serial = 0;
            p.start = 0;
            p.duration = 0;
            p.cycle = false;
            p.delayed = if p.config.delayed_play_ms == 0 {
                0
            } else {
                tick
            };
            p.time = tick;
            if !p.config.stop {
                start(&mut p, 0., 0, tick)?;
            }
        }
        _ => unreachable!(),
    }
    if op == 3 || p.serial != old.serial || p.playing != old.playing {
        apply(world, id, &p)?;
    }
    world.resource_mut::<Panels>().0.insert(id, p);
    Ok(())
}
pub fn prepare(world: &mut World, id: u32, width: f64, height: f64) -> Result<(), RuntimeError> {
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.
        || height <= 0.
        || width * height > 1024. * 1024.
    {
        return Err(error("Panel camera dimensions"));
    }
    validate(world, id)?;
    crate::world_scene::get_model_mut(world, id)
        .unwrap()
        .view
        .viewport = [width, height];
    let mut p = world.resource_mut::<Panels>().0.remove(&id).unwrap();
    let result = (|| {
        let camera = if let Some((size, c)) = p.camera.filter(|v| v.0 == [width, height]) {
            let _ = size;
            c
        } else {
            let projection = projection(&p.config, width, height);
            let c = crate::hud_scene::panel(p.view, projection);
            p.camera = Some(([width, height], c));
            c
        };
        let result = if p.dirty || !crate::world_scene::model(world, id)?.view.sealed {
            world_scene::frame(world, id, p.time as f64, &camera)
        } else {
            // A paint/resize reprojects the last update; it must not advance
            // PRS after play/stop or run an independent scene update loop.

            let model = crate::world_scene::get_model_mut(world, id).unwrap();
            for draw in model.view.uniforms.chunks_exact_mut(64) {
                for i in 0..16 {
                    draw[i] = camera[i] as f32;
                }
            }
            model.view.revision = model.view.revision.wrapping_add(1);
            Ok(())
        };
        if result.is_ok() {
            p.dirty = false;
        }
        result
    })();
    world.resource_mut::<Panels>().0.insert(id, p);
    result
}
pub fn state(world: &World, id: u32) -> Result<Vec<f64>, RuntimeError> {
    validate(world, id)?;
    let p = &world.resource::<Panels>().0[&id];
    Ok(vec![
        p.playing as u8 as f64,
        p.serial as f64,
        p.start as f64,
        p.duration as f64,
        p.delayed as f64,
        if p.cycle { 0. } else { -1. },
    ])
}
pub fn remove(world: &mut World, id: u32) -> Result<(), RuntimeError> {
    world
        .get_resource_mut::<Panels>()
        .and_then(|mut p| p.0.remove(&id))
        .ok_or_else(|| error("Stale panel"))?;
    if let Some(m) = crate::world_scene::get_model_mut(world, id) {
        m.instance.role = crate::world_scene::ViewRole::World;
    }
    Ok(())
}
// Optimization note (panel-binding-camera): retain the closed target-axis/75/90-degree
// camera and original Number/f32 order. Bevy projection helpers/other camera
// families need authored bindings and ULP/pixel/lifecycle A/B; NOT_MEASURED.

#[cfg(test)]
mod projection_tests {
    use super::*;
    fn config() -> Config {
        serde_json::from_str(r#"{"stop":false,"loop":true,"playTickMs":0,"delayedPlayMs":0,"near":1,"far":1000,"position":[0,-4,0],"fieldOfViewDegrees":90}"#).unwrap()
    }
    #[test]
    fn final_binding_projection_reaches_the_native_camera() {
        let mut c = config();
        let mut expected = projection(&c, 256., 256.);
        expected[0] = 2.;
        expected[5] = 2.;
        expected[6] = -0.0078125;
        c.projection = Some(expected);
        assert!(valid_projection(&c));
        let actual = projection(&c, 256., 256.);
        assert_eq!(actual, expected);
        let camera =
            crate::hud_scene::panel([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.], actual);
        assert_eq!(camera[0], 2.);
        assert_eq!(camera[5], 2.);
        assert_eq!(camera[9], -0.0078125);
        c.projection = None;
        assert_ne!(projection(&c, 256., 256.)[0], 2.);
    }
    #[test]
    fn invalid_overrides_do_not_fall_back_to_a_default_camera() {
        for (index, value) in [
            (0, 0.),
            (5, -1.),
            (6, f64::NAN),
            (6, 1e40),
            (10, 3.),
            (11, -10.),
            (14, 0.),
            (15, 1.),
        ] {
            let mut c = config();
            let mut p = projection(&c, 256., 256.);
            p[index] = value;
            c.projection = Some(p);
            assert!(!valid_projection(&c));
        }
    }
}

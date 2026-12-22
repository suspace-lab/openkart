//! HUD models borrow the admitted race session and the existing M2 consumer.
use crate::{actor_camera as a, actor_math::f, world_scene};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_race_hud::minimap::{
    self as map_math, MinimapSmoothing, MinimapSource, Vec3 as MapVec,
};
use openkart_simulation::app_runtime as core;
use serde::Deserialize;
use std::collections::BTreeMap;
mod flag_minimap;
mod ht_boost;
fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Camera {
    node: usize,
    mode: u32,
    fov: f64,
    near: f64,
    far: f64,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    kind: String,
    views: Vec<u32>,
    cameras: Vec<Camera>,
    #[serde(default)]
    widget: u32,
    #[serde(default)]
    charge: usize,
    #[serde(default)]
    pose: Vec<f64>,
    #[serde(default)]
    hide: bool,
    #[serde(default)]
    gauge: String,
    #[serde(default)]
    projection: Vec<f64>,
    #[serde(default)]
    marker: usize,
    #[serde(default)]
    other: usize,
    #[serde(default = "one")]
    participants: usize,
    #[serde(default)]
    map_node: usize,
    #[serde(default)]
    raw_scale: bool,
    #[serde(default)]
    ht: Option<ht_boost::Config>,
    #[serde(default)]
    flag: Option<flag_minimap::Config>,
}
fn one() -> usize {
    1
}
type MarkerBody = ([f64; 3], [[f64; 3]; 3]);
struct Group {
    config: Config,
    projections: Vec<[f64; 16]>,
    session: u32,
    initialized: bool,
    full: bool,
    requested: bool,
    has_frame: bool,
    smoothing: Option<MinimapSmoothing>,
    snapshot: Vec<f64>,
    marker_handles: Vec<u32>,
    marker_tints: Vec<f64>,
    marker_poses: Vec<Option<MarkerBody>>,
    ht: Option<ht_boost::Binding>,
    flag_input: Option<flag_minimap::Input>,
    last_team_full: Option<u32>,
}
#[derive(Resource, Default)]
pub struct Groups(BTreeMap<u32, Group>);
pub fn create(world: &mut World, session: u32, json: &str) -> Result<u32, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if json.len() > 32768 {
        return Err(error("HUD configuration budget"));
    }
    let c: Config = serde_json::from_str(json).map_err(|_| error("Invalid HUD configuration"))?;
    let n = c.views.len();
    if !(1..=9).contains(&c.participants) {
        return Err(error("HUD participant budget"));
    }
    if c.kind == "action" && n != 1
        || !matches!(c.kind.as_str(), "minimap" | "boost" | "action" | "ht-boost")
        || (c.kind == "ht-boost") != c.ht.is_some()
        || n == 0
        || n > 3
        || c.views
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != n
    {
        return Err(error("Invalid HUD family"));
    }
    if c.kind == "minimap"
        && (n != 2
            || c.projection.len() != 5
            || c.projection.iter().any(|v| !v.is_finite())
            || c.projection[4] <= 0.
            || !(1..=9).contains(&c.participants))
        || c.kind != "minimap" && c.cameras.len() != n
        || c.kind == "boost"
            && (n < 2
                || c.widget == 0
                || c.pose.len() != 15
                || c.pose.iter().any(|v| !v.is_finite())
                || !matches!(c.gauge.as_str(), "" | "main" | "team"))
        || c.kind != "boost" && !c.gauge.is_empty()
    {
        return Err(error("Invalid HUD bindings"));
    }

    for (i, id) in c.views.iter().enumerate() {
        let m = crate::world_scene::get_model(world, *id).ok_or_else(|| error("Stale HUD view"))?;
        if m.session != session
            || m.instance.sources.len() != 1
            || m.instance.role.is_hud_portrait()
            || m.instance.role.is_hud_scene()
            || m.instance.race_enabled
        {
            return Err(error("Foreign HUD view"));
        }
        let nodes = m.instance.sources[0].parents.len();
        if c.kind == "minimap" {
            if i == 1 && (c.marker >= nodes || c.other >= nodes || c.marker == c.other) {
                return Err(error("HUD marker binding"));
            }
        } else {
            let cam = &c.cameras[i];
            if cam.node >= nodes
                || cam.mode > 1
                || [cam.fov, cam.near, cam.far].iter().any(|v| !v.is_finite())
                || cam.fov <= 0.
                || cam.near <= 0.
                || cam.far <= cam.near
            {
                return Err(error("HUD camera binding"));
            }
        }
        if i == 0 && c.kind == "boost" && c.charge >= nodes {
            return Err(error("HUD charge binding"));
        }
    }
    let projections = c.cameras.iter().map(projection).collect();
    let id = c.views[0];
    world.init_resource::<Groups>();
    if world.resource::<Groups>().0.len() >= 128 {
        return Err(error("HUD group budget"));
    }
    if world.resource::<Groups>().0.contains_key(&id) {
        return Err(error("Duplicate HUD group"));
    }
    let boost_state = if c.kind == "boost" {
        crate::ui_widgets::command(world, 18, &[c.widget as f64])?
    } else {
        vec![0.; 2]
    };
    let ht = if c.kind == "ht-boost" {
        Some(ht_boost::bind(world, &c)?)
    } else {
        None
    };
    if c.kind == "minimap" {
        let m = crate::world_scene::get_model_mut(world, c.views[1]).unwrap();
        let belongs = |node: usize, root: usize| {
            let mut p = node as i32;
            while p >= 0 {
                if p as usize == root {
                    return true;
                }
                p = m.instance.sources[0].parents[p as usize];
            }
            false
        };
        let local = m
            .instance
            .draws
            .iter()
            .enumerate()
            .filter(|(_, d)| belongs(d.node, c.marker))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let other = m
            .instance
            .draws
            .iter()
            .enumerate()
            .filter(|(_, d)| belongs(d.node, c.other))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if local.is_empty()
            || other.is_empty()
            || m.instance.draws.len() + other.len() * c.participants.saturating_sub(2) > 4096
        {
            return Err(error("HUD marker draw binding/budget"));
        }
        m.instance.sources[0].enabled[c.marker] = 1.;
        m.instance.sources[0].enabled[c.other] = 1.;
        for i in local {
            m.instance.draws[i].hud_marker = Some(0);
        }
        for &i in &other {
            m.instance.draws[i].hud_marker = Some(1);
        }
        for slot in 2..c.participants {
            for &i in &other {
                let mut draw = m.instance.draws[i].clone();
                draw.hud_marker = Some(slot);
                m.instance.draws.push(draw);
            }
        }
        m.instance.hud_markers = (0..c.participants.max(2))
            .map(|i| world_scene::HudMarker {
                root: if i == 0 { c.marker } else { c.other },
                matrix: [0.; 16],
                visible: false,
                tint: None,
            })
            .collect();
    }
    if c.kind == "minimap" && c.raw_scale {
        let source = scene(world, c.views[0])?;
        let mut local = with_scene(world, source, |scene| {
            scene.serialized(c.map_node * 16, 16, None)
        })?;
        let input = with_scene(world, source, |scene| {
            scene.motion(c.map_node * 32, 15, None)
        })?;
        for col in 0..3 {
            let scale = f(input[12 + col] / f(c.projection[4]));
            for row in 0..3 {
                local[col * 4 + row] = input[3 + row * 3 + col] * scale;
            }
        }
        with_scene(world, source, |scene| {
            scene
                .serialized(c.map_node * 16, 16, Some(&local))
                .map(|_| ())
        })?;
    }
    flag_minimap::bind(world, &c)?;
    for view in &c.views {
        let model = world_scene::get_model_mut(world, *view).unwrap();
        model.instance.role = crate::world_scene::ViewRole::HudScene;
    }
    let mut marker_handles = vec![u32::MAX; c.participants];
    marker_handles[0] = 0;
    world.resource_mut::<Groups>().0.insert(
        id,
        Group {
            marker_handles,
            marker_tints: vec![-1.; c.participants],
            marker_poses: vec![None; c.participants],
            config: c,
            projections,
            session,
            initialized: false,
            full: boost_state[0] != 0.,
            requested: boost_state[1] != 0.,
            has_frame: false,
            smoothing: None,
            snapshot: vec![],
            ht,
            flag_input: None,
            last_team_full: None,
        },
    );
    Ok(id)
}
fn scene(world: &World, view: u32) -> Result<u32, RuntimeError> {
    crate::world_scene::get_model(world, view)
        .map(|m| m.instance.sources[0].scene)
        .ok_or_else(|| error("Stale HUD source"))
}
fn with_scene<T>(
    world: &mut World,
    source: u32,
    body: impl FnOnce(&mut core::SceneInstance<'_>) -> Result<T, &'static str>,
) -> Result<T, RuntimeError> {
    let entity = world
        .get_resource::<core::SceneIndex>()
        .and_then(|index| index.entity(source))
        .ok_or_else(|| error("Stale HUD source"))?;
    let mut columns = world
        .get_mut::<core::SceneColumns>(entity)
        .ok_or_else(|| error("Stale HUD source"))?;
    body(&mut columns.instance()).map_err(error)
}
pub(crate) fn panel(view: [f64; 12], p: [f64; 16]) -> [f64; 53] {
    let mut c = [0.; 53];
    for r in 0..4 {
        for col in 0..4 {
            c[col * 4 + r] = if r == 2 {
                p[r * 4 + col] * 2. - p[12 + col]
            } else {
                p[r * 4 + col]
            };
        }
    }
    let mut v = [0.; 16];
    for r in 0..3 {
        for col in 0..4 {
            v[col * 4 + r] = view[r * 4 + col];
        }
    }
    v[15] = 1.;
    c[16..32].copy_from_slice(&v);
    c[32..48].copy_from_slice(&core::matrix_inverse(v));
    c[48..52].copy_from_slice(&[1., 1., 1., 800.]);
    c
}
fn camera(
    world: &mut World,
    view: u32,
    time: f64,
    config: &Camera,
    cached: &[f64; 16],
) -> Result<[f64; 53], RuntimeError> {
    let source = scene(world, view)?;
    let m = with_scene(world, source, |scene| {
        scene.sample(config.node as u32, time)
    })?;
    let mut v = [0.; 12];
    for (i, (offset, sign)) in [(0, -1.), (8, 1.), (4, -1.)].into_iter().enumerate() {
        for j in 0..3 {
            v[i * 4 + j] = f(sign * m[offset + j]);
        }
        v[i * 4 + 3] =
            f(-sign * (m[offset] * m[12] + m[offset + 1] * m[13] + m[offset + 2] * m[14]));
    }
    Ok(panel(v, *cached))
}
fn projection(config: &Camera) -> [f64; 16] {
    // PARITY-LOCK(hud-camera-number-tan): cold V8 tan retains original FOV
    // rounding. Native libm NOT_MEASURED; verify ULP/pixels before replacing.
    let angle = f(config.fov * f(0.008726639673113823));
    let tangent = crate::number_math::tan(angle);
    let near = f(config.near);
    let far = f(config.far);
    let mut p = [0.; 16];
    if config.mode == 0 {
        let w = f(tangent);
        let h = f(w * f(0.75));
        let d = f(far / f(far - near));
        p[0] = f(1. / w);
        p[5] = f(1. / h);
        p[10] = d;
        p[11] = f(-f(d * near));
        p[14] = 1.;
    } else {
        let size = tangent * f(323.22100830078125);
        let w = f(size);
        let h = f(size * f(0.75));
        p[0] = f(2. / w);
        p[5] = f(2. / h);
        p[10] = f(1. / f(far - near));
        p[11] = f(near / f(near - far));
        p[15] = 1.;
    }
    p
}

fn charge(world: &mut World, g: &Group, ratio: f64) -> Result<(), RuntimeError> {
    let c = &g.config;
    let source = scene(world, c.views[0])?;
    let p = &c.pose;
    let scale = [f(p[12] * f(ratio + ratio)), p[13], p[14]];
    let mut m = [0.; 16];
    for r in 0..3 {
        for col in 0..3 {
            m[col * 4 + r] = p[r * 3 + col] * scale[col];
        }
        m[12 + r] = p[9 + r];
    }
    m[15] = 1.;
    with_scene(world, source, |scene| {
        scene.serialized(c.charge * 16, 16, Some(&m)).map(|_| ())
    })?;
    Ok(())
}
fn neg(v: f64) -> f64 {
    if v == 0. {
        0.
    } else {
        f(-v)
    }
}
fn marker_body(
    world: &mut World,
    session: u32,
    id: u32,
) -> Result<Option<([f64; 3], [[f64; 3]; 3])>, RuntimeError> {
    if id == u32::MAX {
        return Ok(None);
    }
    if id & 0x80000000 != 0 {
        return Ok(crate::race_lifecycle::closed::ai_pose(
            world,
            session,
            id & 0x7fffffff,
        ));
    }
    if id != 0 {
        return Ok(crate::replay_runtime::pose(world, id));
    }
    let body = core::buffer_in_world(world, 1, 0, 0, 0, 18, None).map_err(error)?;
    let client = |at| a::client(body[at..at + 3].try_into().unwrap());
    Ok(Some((
        client(0),
        [client(9), client(12).map(neg), client(15)],
    )))
}
fn marker_matrix(source: &[f64], position: [f64; 3], columns: [[f64; 3]; 3]) -> [f64; 16] {
    let pos = [
        f(f(source[0] * 0.5) + f(position[0] - source[2])),
        f(f(source[1] * 0.5) + f(position[1] - source[3])),
        f(0.2),
    ];
    let forward = a::norm([neg(columns[1][0]), neg(columns[1][1]), 0.]);
    let right = a::norm(a::cross(forward, [0., 0., 1.]));
    let up = a::norm(a::cross(right, forward));
    let mut matrix = [0.; 16];
    matrix[..3].copy_from_slice(&right);
    matrix[4..7].copy_from_slice(&forward);
    matrix[8..11].copy_from_slice(&up);
    matrix[12..15].copy_from_slice(&pos);
    matrix[15] = 1.;
    matrix
}
pub fn markers(
    world: &mut World,
    id: u32,
    handles: &[u32],
    tints: &[f64],
) -> Result<(), RuntimeError> {
    driver_markers(world, id, handles, tints, &[])
}

/// Keep the original replay handles and local marker ABI. Display-only
/// drivers supply typed poses after those handles in the same admitted HUD.
pub(crate) fn driver_markers(
    world: &mut World,
    id: u32,
    handles: &[u32],
    tints: &[f64],
    drivers: &[Option<openkart_race_hud::scene::MarkerPose>],
) -> Result<(), RuntimeError> {
    validate(world, id)?;
    let mut groups = world.resource_mut::<Groups>();
    let group = groups.0.get_mut(&id).unwrap();
    let tint_count = handles.len() * 2;
    if group.config.kind != "minimap"
        || handles.is_empty()
        || handles.len() + drivers.len() > group.config.participants
        || drivers.iter().flatten().any(|d| {
            [d.position, d.right, d.forward, d.up]
                .iter()
                .flatten()
                .any(|v| !v.is_finite())
        })
        || (tints.len() != tint_count && tints.len() != tint_count + 12)
        || tints[..tint_count]
            .chunks_exact(2)
            .any(|row| row[0] != 0. && row[0] != 1.)
        || tints.len() > tint_count
            && (handles[0] != 0 || tints[tint_count..].iter().any(|v| !v.is_finite()))
    {
        return Err(error("HUD marker semantic bindings"));
    }
    // The optional local pose is a selected display sample, never a Driver
    // write. Keep the established world-to-client basis and f32 order here.
    let body = |pos, right, forward, up| {
        (
            a::client(pos),
            [a::client(right), a::client(forward).map(neg), a::client(up)],
        )
    };
    let selected = if tints.len() > tint_count {
        let v = &tints[tint_count..];
        let xyz = |at| v[at..at + 3].try_into().unwrap();
        Some(body(xyz(0), xyz(3), xyz(6), xyz(9)))
    } else {
        None
    };
    // Presence is separate from the Number: -1 is a valid white ARGB tint.
    // Match the original shader's bitwise channels, including signed colors,
    // fractional/NaN values, rather than restricting callers to RGB integers.
    group.marker_handles.fill(u32::MAX);
    group.marker_tints.fill(-1.);
    group.marker_handles[..handles.len()].copy_from_slice(handles);
    group.marker_poses.fill(None);
    group.marker_poses[0] = selected;
    for (i, d) in drivers.iter().enumerate() {
        let slot = i + handles.len();
        group.marker_poses[slot] = d.map(|d| body(d.position, d.right, d.forward, d.up));
    }
    for (target, row) in group
        .marker_tints
        .iter_mut()
        .zip(tints[..tint_count].chunks_exact(2))
    {
        if row[0] != 0. {
            *target = (core::number_word(row[1]) & 0xffffff) as f64;
        }
    }
    Ok(())
}
pub fn flag(world: &mut World, id: u32, source: &str) -> Result<(), RuntimeError> {
    flag_minimap::accept(world, id, source)
}
fn minimap(world: &mut World, g: &mut Group, time: u32) -> Result<[f64; 53], RuntimeError> {
    if g.config.flag.is_some() {
        return flag_minimap::prepare(world, g, time);
    }
    let (position, columns) = match g.marker_poses[0] {
        Some(pose) => pose,
        None => marker_body(world, g.session, g.marker_handles[0])?
            .ok_or_else(|| error("HUD local marker pose unavailable"))?,
    };
    let source = &g.config.projection;
    let projection = MinimapSource {
        canvas_width: source[0],
        canvas_height: source[1],
        center_x: source[2],
        center_y: source[3],
        scale: source[4],
    };
    let basis = std::array::from_fn(|r| MapVec::new(columns[0][r], columns[1][r], columns[2][r]));
    let frame = map_math::update_client_frame(
        g.smoothing,
        time,
        &projection,
        MapVec::new(position[0], position[1], position[2]),
        basis,
        f(0.2),
    )
    .map_err(|e| error(&e))?;
    g.smoothing = Some(frame.smoothing);
    let marker = frame.marker_matrix;
    {
        let mut markers = vec![];
        for i in 0..g.config.participants {
            let pose = if i == 0 {
                Some((position, columns))
            } else if let Some(pose) = g.marker_poses[i] {
                Some(pose)
            } else {
                marker_body(world, g.session, g.marker_handles[i])?
            };
            let matrix = if i == 0 {
                Some(marker)
            } else {
                pose.map(|(position, columns)| marker_matrix(source, position, columns))
            };
            markers.push((matrix, g.marker_tints[i]));
        }
        let model = crate::world_scene::get_model_mut(world, g.config.views[1]).unwrap();
        for (i, (matrix, tint)) in markers.into_iter().enumerate() {
            let marker = &mut model.instance.hud_markers[i];
            marker.visible = matrix.is_some();
            marker.matrix = matrix.unwrap_or_default();
            marker.tint = if tint < 0. {
                None
            } else {
                Some(core::number_word(tint))
            };
        }
    }
    let c = panel(frame.view, map_math::minimap_projection());
    g.snapshot.clear();
    g.snapshot.extend_from_slice(&marker);
    g.snapshot.extend_from_slice(&c);
    Ok(c)
}
fn update_boost(
    world: &mut World,
    g: &mut Group,
    views: &[u32],
    tick: u32,
    time: f64,
    ratio: f64,
) -> Result<(), RuntimeError> {
    if !g.initialized {
        for v in views {
            world_scene::command(world, *v, 0, tick, 0.)?;
        }
        g.initialized = true;
    }
    charge(world, g, ratio)?;
    let selected = usize::from(g.full);
    if g.requested {
        world_scene::command(world, views[1], 1, tick, 0.)?;
    }
    if views.len() > 2 {
        let c = camera(
            world,
            views[2],
            time,
            &g.config.cameras[2],
            &g.projections[2],
        )?;
        world_scene::frame(world, views[2], time, &c)?;
    }
    let mut c = camera(
        world,
        views[selected],
        time,
        &g.config.cameras[selected],
        &g.projections[selected],
    )?;
    world_scene::frame(world, views[selected], time, &c)?;
    let state = crate::ui_widgets::command(world, 15, &[g.config.widget as f64, tick as f64])?;
    g.full = state[0] != 0.;
    g.requested = false;
    if state[4] != 0. {
        if g.config.hide {
            charge(world, g, 0.)?;
        }
        world_scene::command(world, views[0], 1, tick, 0.)?;
        c = camera(
            world,
            views[0],
            time,
            &g.config.cameras[0],
            &g.projections[0],
        )?;
        world_scene::frame(world, views[0], time, &c)?;
    }
    g.snapshot.clear();
    g.snapshot.extend_from_slice(&c);
    Ok(())
}

pub fn command(
    world: &mut World,
    id: u32,
    op: u32,
    time: f64,
    value: f64,
) -> Result<(), RuntimeError> {
    if !time.is_finite() || time < 0. || !value.is_finite() || op > 4 {
        return Err(error("Invalid HUD command"));
    }
    world.init_resource::<Groups>();
    let mut g = world
        .resource_mut::<Groups>()
        .0
        .remove(&id)
        .ok_or_else(|| error("Stale HUD group"))?;
    let result = (|| {
        crate::simulation::validate(world, g.session)?;
        let tick = core::number_word(time);
        let mut ids = [0; 3];
        let n = g.config.views.len();
        ids[..n].copy_from_slice(&g.config.views);
        let views = &ids[..n];
        match op {
            1 => {
                if g.ht.is_some() {
                    return Err(error("HT playback belongs to its native frame"));
                }
                for v in views {
                    world_scene::command(world, *v, 0, tick, 0.)?;
                    world_scene::command(world, *v, 1, tick, 0.)?;
                }
            }
            2 => {
                if g.ht.is_some() {
                    return ht_boost::request(world, &mut g, value);
                } else if g.config.kind != "boost" {
                    return Err(error("HUD full command family"));
                }
                crate::ui_widgets::command(world, 14, &[g.config.widget as f64])?;
                g.full = true;
                g.requested = true;
            }
            3 => {
                for v in views {
                    world_scene::command(world, *v, 0, 0, 0.)?;
                }
                if g.config.kind == "boost" {
                    crate::ui_widgets::command(world, 16, &[g.config.widget as f64])?;
                    charge(world, &g, 0.)?;
                } else if g.ht.is_some() {
                    ht_boost::reset(world, &mut g)?;
                }
                g.initialized = false;
                g.full = false;
                g.requested = false;
                g.has_frame = false;
                g.smoothing = None;
                g.flag_input = None;
                g.last_team_full = None;
            }
            0 => {
                if g.ht.is_some() {
                    return Err(error("HT updates require both gauge inputs"));
                }
                if g.config.kind == "minimap" {
                    let c = minimap(world, &mut g, tick)?;
                    for v in views {
                        world_scene::frame(world, *v, time, &c)?;
                    }
                } else if g.config.kind == "boost" {
                    update_boost(world, &mut g, views, tick, time, value)?;
                } else {
                    let c = camera(
                        world,
                        views[0],
                        time,
                        &g.config.cameras[0],
                        &g.projections[0],
                    )?;
                    world_scene::frame(world, views[0], time, &c)?;
                    g.snapshot.clear();
                    g.snapshot.extend_from_slice(&c);
                }
                g.has_frame = true;
            }
            4 => {
                let hud = crate::race_lifecycle::closed::hud_observation(world, g.session)?;
                if g.ht.is_some() {
                    ht_boost::frame(
                        world,
                        &mut g,
                        time,
                        hud.main_ratio,
                        hud.team_ratio,
                        hud.team_full_at_ms.map_or(-1., f64::from),
                    )?;
                } else if g.config.kind == "boost" {
                    let ratio = if g.config.gauge == "team" {
                        if let Some(event) = hud.team_full_at_ms {
                            if g.last_team_full != Some(event) {
                                crate::ui_widgets::command(world, 14, &[g.config.widget as f64])?;
                                g.full = true;
                                g.requested = true;
                                g.last_team_full = Some(event);
                            }
                        }
                        hud.team_ratio
                    } else {
                        hud.main_ratio
                    };
                    update_boost(world, &mut g, views, tick, time, ratio)?;
                    g.has_frame = true;
                } else {
                    return Err(error("HUD native observation family"));
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    })();
    world.resource_mut::<Groups>().0.insert(id, g);
    result
}
/// Typed HT observation on the same HUD owner. Validate the complete input
/// before touching either gauge, widget, authored pose or source clock.
pub fn ht_frame(
    world: &mut World,
    id: u32,
    time: f64,
    main: f64,
    team: f64,
    team_full_at_ms: f64,
) -> Result<(), RuntimeError> {
    ht_boost::validate_frame(time, main, team, team_full_at_ms).map_err(error)?;
    validate(world, id)?;
    let mut g = world
        .resource_mut::<Groups>()
        .0
        .remove(&id)
        .ok_or_else(|| error("Stale HT HUD group"))?;
    let result = ht_boost::frame(world, &mut g, time, main, team, team_full_at_ms);
    world.resource_mut::<Groups>().0.insert(id, g);
    result
}
pub fn draws(
    world: &World,
    id: u32,
    channel: u32,
    session: Option<u32>,
) -> Result<Vec<u32>, RuntimeError> {
    let g = world
        .get_resource::<Groups>()
        .and_then(|r| r.0.get(&id))
        .ok_or_else(|| error("Stale HUD intent"))?;
    if Some(g.session) != session || channel > 1 {
        return Err(error("Foreign HUD intent"));
    }
    if !g.has_frame {
        return Ok(vec![]);
    }
    let v = &g.config.views;
    if channel == 1 {
        return if g.config.kind == "boost" && v.len() > 2 {
            Ok(vec![v[2], 0])
        } else {
            Ok(vec![])
        };
    }
    Ok(if g.ht.is_some() {
        ht_boost::draws(g)
    } else if g.config.kind == "minimap" {
        vec![v[0], 0, v[1]]
    } else if g.config.kind == "boost" {
        vec![v[usize::from(g.full)], 0]
    } else {
        vec![v[0], 0]
    })
}
pub fn remove(world: &mut World, id: u32) -> Result<(), RuntimeError> {
    let g = world
        .get_resource_mut::<Groups>()
        .and_then(|mut r| r.0.remove(&id))
        .ok_or_else(|| error("Stale HUD group"))?;
    for v in &g.config.views {
        if let Some(m) = world_scene::get_model_mut(world, *v) {
            m.instance.role = crate::world_scene::ViewRole::World;
            m.instance.hud_markers.clear();
        }
    }
    Ok(())
}
pub fn state(world: &World, id: u32) -> Result<Vec<f64>, RuntimeError> {
    let group = world
        .get_resource::<Groups>()
        .and_then(|r| r.0.get(&id))
        .ok_or_else(|| error("Stale HUD state"))?;
    let mut snapshot = group.snapshot.clone();
    if group.config.kind == "minimap" {
        if let Some(model) = crate::world_scene::get_model(world, group.config.views[1]) {
            for marker in model
                .instance
                .hud_markers
                .iter()
                .skip(1)
                .take(group.config.participants.saturating_sub(1))
            {
                snapshot.push(if marker.visible { 1. } else { 0. });
                snapshot.push(marker.tint.map_or(-1., |v| v as f64));
                snapshot.extend(marker.matrix);
            }
        }
        if group.config.flag.is_some() {
            if let Some(model) = crate::world_scene::get_model(world, group.config.views[1]) {
                if let Some(marker) = model.instance.hud_markers.last() {
                    snapshot.push(marker.visible as u8 as f64);
                    snapshot.extend(marker.matrix);
                }
            }
        }
    }
    Ok(snapshot)
}

// Projection is cached at binding creation. The selected-camera snapshot reuses
// storage and the frame's existing sample, including full/ended transitions.
pub fn validate(world: &World, id: u32) -> Result<(), RuntimeError> {
    let group = world
        .get_resource::<Groups>()
        .and_then(|r| r.0.get(&id))
        .ok_or_else(|| error("Stale HUD group"))?;
    crate::simulation::validate(world, group.session)?;
    if group.config.views.iter().any(|id| {
        !world
            .resource::<crate::views::Handles>()
            .models
            .contains_key(id)
    }) {
        return Err(error("Stale HUD view"));
    }
    Ok(())
}

#[cfg(test)]
mod rewind_tests {
    use super::*;

    // Finite authored .1s input: a real raw node hierarchy, camera and one
    // triangle. The charge PRS is deliberately nonidentity and has no PRS
    // controller. This is injected asset input, never a mocked HUD/camera.
    #[derive(Default)]
    struct BoostAsset(Vec<u8>);
    impl BoostAsset {
        fn u8(&mut self, value: u8) {
            self.0.push(value);
        }
        fn u16(&mut self, value: u16) {
            self.0.extend(value.to_le_bytes());
        }
        fn u32(&mut self, value: u32) {
            self.0.extend(value.to_le_bytes());
        }
        fn f(&mut self, value: f32) {
            self.0.extend(value.to_le_bytes());
        }
        fn floats(&mut self, values: &[f32]) {
            for value in values {
                self.f(*value);
            }
        }
        fn object(&mut self, stamp: u32, id: u16) {
            self.u16(0x47aa);
            self.u32(stamp);
            self.u16(id);
        }
        fn head(&mut self, stamp: u32, id: u16, children: u32) {
            self.object(stamp, id);
            self.u32(0);
            self.u32(children);
        }
        fn tail(&mut self, charge: bool) {
            if charge {
                self.floats(&[0., 1., 0., -1., 0., 0., 0., 0., 1., 7., 8., 9., 2., 3., 4.]);
            } else {
                self.floats(&[1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1., 1.]);
            }
            self.floats(&[-1., -1., -1., 1., 1., 1.]);
            self.u8(0);
            self.u32(0);
            self.floats(&[-1., -1., -1., 1., 1., 1., 1.]);
            self.u8(1);
            for _ in 0..12 {
                self.u8(0);
            }
        }
    }
    fn boost_asset() -> crate::asset_resources::ResourceAsset {
        let mut w = BoostAsset::default();
        w.head(0x0e07033c, 1, 2);
        w.head(0x0cf20300, 2, 0);
        w.tail(false);
        w.u8(0);
        w.f(45.);
        w.u8(0);
        w.f(1.);
        w.u8(0);
        w.f(1000.);
        w.u8(0);
        w.head(0x10d40382, 3, 0);
        w.tail(true);
        w.f(0.25);
        w.u16(0x27aa);
        w.u16(200);
        w.u16(3);
        w.u8(1);
        w.floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
        w.u8(1);
        w.floats(&[0., 0., 1., 0., 0., 1., 0., 0., 1.]);
        w.u8(0);
        w.u16(1);
        w.floats(&[0., 0., 1., 0., 0., 1.]);
        w.u8(0);
        w.u16(3);
        w.u16(0);
        w.u16(1);
        w.u16(2);
        w.tail(false);
        crate::asset_resources::ResourceAsset::new("track", &w.0).unwrap()
    }

    #[test]
    fn selected_boost_updates_only_the_preview_scene_and_keeps_live_uniforms() {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        let session = crate::simulation::begin(&mut world).unwrap();
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        world.init_resource::<crate::gpu_publication::Queue>();
        let asset = boost_asset();
        let views = (0..4)
            .map(|_| {
                let view = crate::views::create_view(&mut world).unwrap();
                world_scene::create(&mut world, view, session, false).unwrap();
                world_scene::raw_source(
                    &mut world,
                    view,
                    &asset,
                    &[
                        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.,
                    ],
                    &[],
                )
                .unwrap();
                view
            })
            .collect::<Vec<_>>();
        let mut bind = |views: &[u32]| {
            let widget = crate::ui_widgets::command(&mut world, 13, &[1000.]).unwrap()[0] as u32;
            let group = create(
                &mut world,
                session,
                &serde_json::json!({
                    "kind":"boost","views":views,"widget":widget,"charge":2,
                    "cameras":[{"node":1,"mode":0,"fov":45.,"near":1.,"far":1000.},
                        {"node":1,"mode":0,"fov":45.,"near":1.,"far":1000.}],
                    "pose":[0.,1.,0.,-1.,0.,0.,0.,0.,1.,7.,8.,9.,2.,3.,4.]
                })
                .to_string(),
            )
            .unwrap();
            (group, widget)
        };
        let (live_group, live_widget) = bind(&views[..2]);
        let (preview_group, preview_widget) = bind(&views[2..]);
        let physics = |world: &mut World| {
            let (numbers, flags) = crate::physics_observation::snapshot(world).unwrap();
            (numbers.map(f64::to_bits), flags)
        };
        let before = physics(&mut world);
        // Independent fixed results for the finite authored basis. The x-axis
        // length is three at 3/4 charge and one at 1/4; Y/Z and translation
        // retain their authored values. No expected is sampled from the owner.
        let current = [
            0., -3., 0., 0., 3., 0., 0., 0., 0., 0., 4., 0., 7., 8., 9., 1.,
        ];
        let historical = [
            0., -1., 0., 0., 3., 0., 0., 0., 0., 0., 4., 0., 7., 8., 9., 1.,
        ];
        let mut first_uniforms = None;
        let mut historical_uniforms = None;
        for (index, time, ratio, expected) in [
            (0, 3000., 0.75, current),
            (1, 1000., 0.25, historical),
            (2, 1000., 0.25, historical),
            (3, 3000., 0.75, current),
        ] {
            let (group, view) = if index == 1 || index == 2 {
                (preview_group, views[2])
            } else {
                (live_group, views[0])
            };
            command(&mut world, group, 0, time, ratio).unwrap();
            let model = world_scene::get_model(&world, view).unwrap();
            let source = model.instance.sources[0].scene;
            let authored = with_scene(&mut world, source, |scene| {
                scene.serialized(2 * 16, 16, None)
            })
            .unwrap();
            assert_eq!(
                authored, expected,
                "selected ratio changes actual serialized charge pose"
            );
            let model = world_scene::get_model(&world, view).unwrap();
            assert_eq!(model.instance.draws.len(), 1);
            assert_eq!(model.view.uniforms.len(), 64);
            let uniforms = model.view.uniforms[16..32].to_vec();
            assert_eq!(
                model.view.draw_world[0], expected,
                "native preparation publishes the same charge pose"
            );
            if index == 0 {
                first_uniforms = Some(uniforms.clone());
            } else if index == 1 || index == 2 {
                let live = world_scene::get_model(&world, views[0]).unwrap();
                assert_eq!(live.view.draw_world[0], current);
                assert_eq!(
                    &live.view.uniforms[16..32],
                    first_uniforms.as_ref().unwrap()
                );
                assert_ne!(
                    uniforms,
                    first_uniforms.as_ref().unwrap().as_slice(),
                    "history affects actual GPU model-view columns"
                );
                if index == 1 {
                    historical_uniforms = Some(uniforms.clone());
                } else {
                    assert_eq!(
                        uniforms,
                        historical_uniforms.as_ref().unwrap().as_slice(),
                        "repeat history keeps exact prepared columns"
                    );
                }
            } else {
                assert_eq!(
                    uniforms,
                    first_uniforms.as_ref().unwrap().as_slice(),
                    "cancel returns to current native output"
                );
            }
            assert_eq!(
                physics(&mut world),
                before,
                "HUD selection cannot restore or step any physical word/flag"
            );
        }
        for (group, widget) in [(preview_group, preview_widget), (live_group, live_widget)] {
            remove(&mut world, group).unwrap();
            crate::ui_widgets::command(&mut world, 17, &[widget as f64]).unwrap();
        }
        for view in views {
            world_scene::dispose(&mut world, view).unwrap();
        }
        assert!(world.resource::<Groups>().0.is_empty());
        assert!(world.resource::<crate::views::Handles>().models.is_empty());
        assert_eq!(crate::ui_widgets::stats(&world), vec![0., 0., 0.]);
    }

    #[test]
    fn selected_minimap_pose_reaches_native_marker_and_camera_without_restoring_physics() {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        let session = crate::simulation::begin(&mut world).unwrap();
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::race_lifecycle::Sessions>();
        world.init_resource::<crate::gpu_publication::Queue>();
        let views = (0..2)
            .map(|_| {
                let view = crate::views::create_view(&mut world).unwrap();
                world_scene::create(&mut world, view, session, false).unwrap();
                view
            })
            .collect::<Vec<_>>();
        // Finite injected asset admission, then the real markers -> HUD command
        // -> world preparation -> state path. No archive, host or GPU claim.
        world_scene::get_model_mut(&mut world, views[1])
            .unwrap()
            .instance
            .hud_markers = (0..2)
            .map(|root| world_scene::HudMarker {
                root,
                matrix: [0.; 16],
                visible: false,
                tint: None,
            })
            .collect();
        let config: Config = serde_json::from_value(serde_json::json!({
            "kind":"minimap","views":views,"cameras":[],
            "projection":[512.,256.,6.,7.,2.],"marker":0,"other":1,"participants":2
        }))
        .unwrap();
        let id = views[0];
        world.init_resource::<Groups>();
        world.resource_mut::<Groups>().0.insert(
            id,
            Group {
                config,
                projections: vec![],
                session,
                initialized: false,
                full: false,
                requested: false,
                has_frame: false,
                smoothing: None,
                snapshot: vec![],
                marker_handles: vec![0, u32::MAX],
                marker_tints: vec![-1.; 2],
                marker_poses: vec![None; 2],
                ht: None,
                flag_input: None,
                last_team_full: None,
            },
        );
        let physics = |world: &mut World| {
            let (numbers, flags) = crate::physics_observation::snapshot(world).unwrap();
            (numbers.map(f64::to_bits), flags)
        };
        let before = physics(&mut world);
        markers(&mut world, id, &[0], &[0., 0.]).unwrap();
        command(&mut world, id, 0, 3000., 0.).unwrap();
        let live = state(&world, id).unwrap();
        let selected = [
            1.,
            0x123456 as f64,
            20.,
            4.,
            30.,
            1.,
            0.,
            0.,
            0.,
            0.,
            1.,
            0.,
            1.,
            0.,
        ];
        command(&mut world, id, 3, 0., 0.).unwrap();
        assert!(draws(&world, id, 0, Some(session)).unwrap().is_empty());
        let peer = openkart_race_hud::scene::MarkerPose {
            position: [30., 4., 30.],
            right: [1., 0., 0.],
            forward: [0., 0., 1.],
            up: [0., 1., 0.],
        };
        assert!(
            driver_markers(&mut world, id, &[0], &selected, &[Some(peer), Some(peer)]).is_err()
        );
        driver_markers(&mut world, id, &[0], &selected, &[Some(peer)]).unwrap();
        command(&mut world, id, 0, 1000., 0.).unwrap();
        let historical = state(&world, id).unwrap();
        assert_eq!(historical.len(), 69 + 18);
        assert_eq!(&historical[12..15], &[270., 91., f(0.2)]);
        assert_ne!(
            &historical[12..15],
            &live[12..15],
            "selected pose changes the real marker"
        );
        assert_ne!(
            &historical[32..48],
            &live[32..48],
            "camera follows the same historical body"
        );
        let marker = &world_scene::get_model(&world, views[1])
            .unwrap()
            .instance
            .hud_markers[0];
        assert_eq!(marker.matrix.as_slice(), &historical[..16]);
        assert_eq!(marker.tint, Some(0x123456));
        assert!(marker.visible);
        let other = &world_scene::get_model(&world, views[1])
            .unwrap()
            .instance
            .hud_markers[1];
        assert!(other.visible);
        assert_ne!(other.matrix[12], marker.matrix[12]);
        driver_markers(&mut world, id, &[0], &selected, &[None]).unwrap();
        command(&mut world, id, 0, 1000., 0.).unwrap();
        let markers_now = &world_scene::get_model(&world, views[1])
            .unwrap()
            .instance
            .hud_markers;
        assert!(markers_now[0].visible);
        assert!(!markers_now[1].visible);
        driver_markers(&mut world, id, &[0], &selected, &[Some(peer)]).unwrap();
        command(&mut world, id, 0, 1000., 0.).unwrap();
        assert_eq!(
            state(&world, id).unwrap(),
            historical,
            "repeat timestamp is stable"
        );
        assert_eq!(
            physics(&mut world),
            before,
            "browse cannot write any physical word/flag"
        );
        command(&mut world, id, 3, 0., 0.).unwrap();
        markers(&mut world, id, &[0], &[0., 0.]).unwrap();
        command(&mut world, id, 0, 3000., 0.).unwrap();
        assert_eq!(
            state(&world, id).unwrap(),
            live,
            "legacy current input removes the historical override"
        );
        assert_eq!(
            physics(&mut world),
            before,
            "cancel cannot restore physical state"
        );
        remove(&mut world, id).unwrap();
        assert!(world.resource::<Groups>().0.is_empty());
        assert!(world_scene::get_model(&world, views[1])
            .unwrap()
            .instance
            .hud_markers
            .is_empty());
    }
}

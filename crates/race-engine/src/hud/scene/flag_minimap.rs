//! Flag's authored fixed orthographic minimap is part of the ordinary HUD
//! group. Markers read resident poses; Go's flag position is a readonly input.
use super::*;
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub marker: usize,
    pub points: Vec<[f64; 3]>,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Input {
    position: [f64; 3],
    available: bool,
    ended: bool,
    carrier: Option<u32>,
}
fn translation(position: [f64; 3], source: &[f64], depth: f64) -> [f64; 16] {
    let mut out = [0.; 16];
    out[0] = 1.;
    out[5] = 1.;
    out[10] = 1.;
    out[15] = 1.;
    out[12] = position[0] - source[2];
    out[13] = position[1] - source[3];
    out[14] = depth;
    out
}
fn fixed_camera(source: &[f64]) -> [f64; 53] {
    let half_width = source[0] / (2. * source[4]);
    let half_height = source[1] / (2. * source[4]);
    let mut out = [0.; 53];
    out[0] = 1. / half_width;
    out[5] = 1. / half_height;
    out[10] = -2. / 255.;
    out[14] = -257. / 255.;
    out[15] = 1.;
    for start in [16, 32] {
        for diagonal in [0, 5, 10, 15] {
            out[start + diagonal] = 1.;
        }
    }
    out[30] = -128.;
    out[46] = 128.;
    out[48..52].copy_from_slice(&[half_width * 2., half_height * 2., 1., 256.]);
    out
}
pub(super) fn bind(world: &mut World, c: &super::Config) -> Result<(), RuntimeError> {
    let Some(flag) = &c.flag else { return Ok(()) };
    if c.kind != "minimap"
        || c.raw_scale
        || flag.points.is_empty()
        || flag.points.len() > 8192
        || flag.points.iter().flatten().any(|v| !v.is_finite())
        || c.projection[0] <= 0.
        || c.projection[1] <= 0.
    {
        return Err(error("Flag minimap resource projection"));
    }
    let extent = |axis: usize| {
        flag.points
            .iter()
            .map(|p| p[axis].abs())
            .fold(0f64, f64::max)
    };
    let extent = [extent(0), extent(1)];
    if extent.iter().any(|v| *v <= 0.) {
        return Err(error("Flag minimap plane extent"));
    }
    let m = world_scene::get_model_mut(world, c.views[1]).unwrap();
    if flag.marker >= m.instance.sources[0].parents.len()
        || flag.marker == c.marker
        || flag.marker == c.other
    {
        return Err(error("Flag marker source identity"));
    }
    let belongs = |node: usize| {
        let mut at = node as i32;
        while at >= 0 {
            if at as usize == flag.marker {
                return true;
            }
            at = m.instance.sources[0].parents[at as usize];
        }
        false
    };
    let draws = m
        .instance
        .draws
        .iter()
        .enumerate()
        .filter(|(_, d)| belongs(d.node))
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    if draws.is_empty() {
        return Err(error("Flag marker has no authored draw"));
    }
    let slot = m.instance.hud_markers.len();
    for draw in draws {
        m.instance.draws[draw].hud_marker = Some(slot);
    }
    m.instance.sources[0].enabled[flag.marker] = 1.;
    m.instance.hud_markers.push(world_scene::HudMarker {
        root: flag.marker,
        matrix: [0.; 16],
        visible: false,
        tint: None,
    });
    let source = scene(world, c.views[0])?;
    let motion = with_scene(world, source, |s| s.motion(c.map_node * 32, 15, None))?;
    let scale = [
        c.projection[0] / (2. * c.projection[4]) / extent[0],
        c.projection[1] / (2. * c.projection[4]) / extent[1],
        1.,
    ];
    let mut matrix = [0.; 16];
    for col in 0..3 {
        for row in 0..3 {
            matrix[col * 4 + row] = motion[3 + row * 3 + col] * scale[col];
        }
    }
    matrix[12..15].copy_from_slice(&motion[..3]);
    matrix[15] = 1.;
    with_scene(world, source, |s| {
        s.serialized(c.map_node * 16, 16, Some(&matrix)).map(|_| ())
    })?;
    Ok(())
}
pub(super) fn accept(world: &mut World, id: u32, text: &str) -> Result<(), RuntimeError> {
    validate(world, id)?;
    if text.len() > 1024 {
        return Err(error("Flag minimap input budget"));
    }
    let input: Option<Input> =
        serde_json::from_str(text).map_err(|_| error("Flag minimap input"))?;
    if input
        .as_ref()
        .is_some_and(|v| v.position.iter().any(|p| !p.is_finite()) || v.carrier == Some(0x80000000))
    {
        return Err(error("Flag minimap pose"));
    }
    let mut groups = world.resource_mut::<Groups>();
    let g = groups.0.get_mut(&id).unwrap();
    if g.config.flag.is_none() {
        return Err(error("Flag minimap not bound"));
    }
    g.flag_input = input;
    Ok(())
}
pub(super) fn prepare(
    world: &mut World,
    g: &mut Group,
    _time: u32,
) -> Result<[f64; 53], RuntimeError> {
    let mut markers = Vec::with_capacity(g.config.participants + 1);
    for index in 0..g.config.participants {
        let pose = if index == 0 {
            match g.marker_local_pose {
                Some(p) => Some(p),
                None => marker_body(world, g.session, g.marker_handles[0])?,
            }
        } else {
            marker_body(world, g.session, g.marker_handles[index])?
        };
        markers.push(pose.map(|(position, _)| translation(position, &g.config.projection, 2.)));
    }
    let flag = if let Some(input) = &g.flag_input {
        if !input.available || input.ended {
            None
        } else if let Some(carrier) = input.carrier {
            marker_body(world, g.session, carrier)?
                .map(|(position, _)| translation(position, &g.config.projection, 3.))
        } else {
            Some(translation(input.position, &g.config.projection, 3.))
        }
    } else {
        None
    };
    let m = world_scene::get_model_mut(world, g.config.views[1]).unwrap();
    for (index, matrix) in markers.iter().enumerate() {
        let marker = &mut m.instance.hud_markers[index];
        marker.visible = matrix.is_some();
        if let Some(matrix) = matrix {
            marker.matrix = *matrix;
        }
        marker.tint =
            (g.marker_tints[index] >= 0.).then(|| core::number_word(g.marker_tints[index]));
    }
    let marker = m.instance.hud_markers.last_mut().unwrap();
    marker.visible = flag.is_some();
    if let Some(matrix) = flag {
        marker.matrix = matrix;
    }
    let camera = fixed_camera(&g.config.projection);
    g.snapshot.clear();
    g.snapshot.extend(markers[0].unwrap_or([0.; 16]));
    g.snapshot.extend(camera);
    Ok(camera)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flag_points_are_native_client_projection_and_fixed_camera() {
        let p = [400., 300., 25., -40., 2.];
        let m = translation([30., -20., 99.], &p, 3.);
        assert_eq!(&m[12..15], &[5., 20., 3.]);
        let camera = fixed_camera(&p);
        assert_eq!(camera[0], 0.01);
        assert_eq!(camera[5], 1. / 75.);
        assert_eq!(camera[30], -128.);
        assert_eq!(camera[46], 128.);
    }
}

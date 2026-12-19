//! Composition and visibility transitions for the retained rewind overview.

use serde::{Deserialize, Serialize};

const LOOKBACK_MS: f64 = 4000.;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RewindOverviewInput {
    pub position: [f64; 3],
    pub frames: Vec<OverviewPoint>,
    pub direction: [f64; 2],
    pub viewport: [f64; 2],
    pub fov_degrees: f64,
    pub kart_length: f64,
    #[serde(default)]
    pub echoes: Vec<OverviewEcho>,
    pub anchor_point_id: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewPoint {
    pub time_ms: f64,
    pub position: [f64; 3],
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewEcho {
    pub time_ms: f64,
    pub point_id: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindOverviewComposition {
    pub position: [f64; 3],
    pub target: [f64; 3],
    pub up: [f64; 3],
    pub aspect: f64,
    pub near: f64,
    pub far: f64,
    pub echo_indices: Vec<usize>,
    pub append_anchor: bool,
}

pub fn compose(
    selected_ms: f64,
    input: &RewindOverviewInput,
) -> Result<RewindOverviewComposition, &'static str> {
    let [width, height] = input.viewport;
    if ![
        selected_ms,
        width,
        height,
        input.kart_length,
        input.fov_degrees,
    ]
    .into_iter()
    .all(f64::is_finite)
        || width <= 0.
        || height <= 0.
        || input.kart_length <= 0.
        || !(0. < input.fov_degrees && input.fov_degrees < 180.)
    {
        return Err("Invalid rewind overview projection");
    }
    let [dx, dz] = input.direction;
    let length = dx.hypot(dz);
    if !length.is_finite() || length <= 0. {
        return Err("Invalid rewind overview direction");
    }
    if !input.position.into_iter().all(f64::is_finite) {
        return Err("Invalid rewind overview position");
    }
    let up = [dx / length, 0., dz / length];
    let aspect = width / height;
    let window = selected_ms - LOOKBACK_MS..=selected_ms;
    let mut min = input.position;
    let mut max = input.position;
    for frame in input
        .frames
        .iter()
        .filter(|frame| window.contains(&frame.time_ms))
    {
        for (axis, point) in frame.position.into_iter().enumerate() {
            if !point.is_finite() {
                return Err("Invalid rewind overview frame position");
            }
            min[axis] = min[axis].min(point);
            max[axis] = max[axis].max(point);
        }
    }
    let target = std::array::from_fn(|axis| (min[axis] + max[axis]) / 2.);
    let span_x = max[0] - min[0];
    let span_z = max[2] - min[2];
    let view_width = up[2].abs() * span_x + up[0].abs() * span_z;
    let view_height = up[0].abs() * span_x + up[2].abs() * span_z;
    let padding = input.kart_length * 2.;
    let tangent = (input.fov_degrees * std::f64::consts::PI / 360.).tan();
    let altitude = ((view_height / 2. + padding) / tangent)
        .max((view_width / 2. + padding) / (tangent * aspect));
    let position = [target[0], max[1] + altitude, target[2]];
    let near = (altitude / 1000.).max(0.1);
    let far = altitude + max[1] - min[1] + span_x.max(span_z) + padding;
    if !position
        .into_iter()
        .chain(target)
        .chain([aspect, near, far])
        .all(f64::is_finite)
    {
        return Err("Invalid rewind overview camera bounds");
    }
    let echo_indices = input
        .echoes
        .iter()
        .enumerate()
        .filter(|(_, echo)| {
            window.contains(&echo.time_ms) && Some(echo.point_id) != input.anchor_point_id
        })
        .map(|(index, _)| index)
        .collect();
    Ok(RewindOverviewComposition {
        position,
        target,
        up,
        aspect,
        near,
        far,
        echo_indices,
        append_anchor: input.anchor_point_id.is_some(),
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RewindOverviewPaintState {
    generation: Option<u32>,
}

impl RewindOverviewPaintState {
    pub fn enter(&mut self, generation: u32) -> bool {
        self.generation.replace(generation) != Some(generation)
    }

    pub fn hide(&mut self) -> bool {
        self.generation.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_composes_only_the_selected_history_and_uses_the_mirror_aspect() {
        let mut input = RewindOverviewInput {
            position: [10., 4., 12.],
            frames: vec![
                OverviewPoint {
                    time_ms: 999.,
                    position: [-1000., -1000., -1000.],
                },
                OverviewPoint {
                    time_ms: 1000.,
                    position: [0., 0., 0.],
                },
                OverviewPoint {
                    time_ms: 5001.,
                    position: [1000., 1000., 1000.],
                },
            ],
            direction: [0., 2.],
            viewport: [800., 400.],
            fov_degrees: 60.,
            kart_length: 2.,
            echoes: vec![
                OverviewEcho {
                    time_ms: 1000.,
                    point_id: 2,
                },
                OverviewEcho {
                    time_ms: 2000.,
                    point_id: 5,
                },
                OverviewEcho {
                    time_ms: 5001.,
                    point_id: 6,
                },
            ],
            anchor_point_id: Some(5),
        };
        let plan = compose(5000., &input).unwrap();
        assert_eq!(plan.target, [5., 2., 6.]);
        assert_eq!(plan.up, [0., 0., 1.]);
        assert_eq!(plan.aspect, 2.);
        assert!((plan.position[1] - (4. + 10. / (std::f64::consts::PI / 6.).tan())).abs() < 1e-12);
        assert!((plan.far - (plan.position[1] + 16.)).abs() < 1e-12);
        assert_eq!(plan.near, 0.1);
        assert_eq!(plan.echo_indices, [0]);
        assert!(plan.append_anchor);
        input.direction = [1., 0.];
        let rotated = compose(5000., &input).unwrap();
        assert!(rotated.position[1] < plan.position[1]);
        assert_eq!(rotated.up, [1., 0., 0.]);
        input.viewport = [400., 800.];
        assert!(compose(5000., &input).unwrap().position[1] > plan.position[1]);
        input.direction = [0., 0.];
        assert!(compose(5000., &input).is_err());
    }

    #[test]
    fn overview_enters_once_and_resets_once_on_cancel_or_confirmation() {
        let mut state = RewindOverviewPaintState::default();
        for generation in [2, 2, 3] {
            assert!(!state.hide());
            assert!(state.enter(generation));
            assert!(!state.enter(generation));
            assert!(state.hide());
            assert!(!state.hide());
        }
        assert!(state.enter(3));
        assert!(state.enter(4));
    }
}

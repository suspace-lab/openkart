//! Presentation of the main view. The inset has a separate time window and clip.
use super::{FramePass, NormalRaceFrame};
use crate::{race_lifecycle, BevyRenderer, RuntimeError, RuntimeErrorExt};
use bevy::prelude::{Component, Entity, World};
use openkart_race_hud::solo::HistoricalFrame;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_ECHOES: usize = 501;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    wall_time_ms: f64,
    waiting: bool,
    visible: bool,
    movement: Option<Movement>,
    trail: Option<Trail>,
}

impl Request {
    pub(super) fn blocks_touch(&self) -> bool {
        self.waiting || self.movement.is_some()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Movement {
    from_ms: f64,
    target_ms: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Trail {
    #[serde(default)]
    history: Vec<Point>,
    #[serde(default)]
    landings: Vec<Point>,
    anchor_point_id: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Point {
    time_ms: f64,
    point_id: Option<u32>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrailDraw {
    echo_indices: Vec<usize>,
    append_anchor: bool,
}

impl Trail {
    fn draw(&self, preview_time: Option<f64>) -> Result<TrailDraw, RuntimeError> {
        if self.history.len() > MAX_ECHOES || self.landings.len() > MAX_ECHOES {
            return Err(RuntimeError::message(
                "Rewind trail exceeds the history budget",
            ));
        }
        let mut draw = TrailDraw {
            append_anchor: self.anchor_point_id.is_some(),
            ..Default::default()
        };
        let Some(time) = preview_time else {
            return Ok(draw);
        };
        let stride = self.history.len().div_ceil(32).max(1);
        let points = self.history.iter().enumerate().step_by(stride).chain(
            self.landings
                .iter()
                .enumerate()
                .map(|(i, point)| (self.history.len() + i, point)),
        );
        let mut slots = HashMap::new();
        let mut echoes = Vec::new();
        for (index, point) in points {
            if !point.time_ms.is_finite() || point.time_ms < 0. {
                return Err(RuntimeError::message("Invalid rewind echo time"));
            }
            let key = point.point_id.map_or(point.time_ms, f64::from);
            let key = if key == 0. { 0 } else { key.to_bits() };
            let slot = *slots.entry(key).or_insert(echoes.len());
            if slot == echoes.len() {
                echoes.push((index, point));
            } else {
                echoes[slot] = (index, point);
            }
        }
        echoes.sort_by(|(_, a), (_, b)| a.time_ms.total_cmp(&b.time_ms));
        draw.echo_indices = echoes
            .into_iter()
            .filter_map(|(index, point)| {
                (point.time_ms < time
                    && (self.anchor_point_id.is_none() || point.point_id != self.anchor_point_id))
                    .then_some(index)
            })
            .collect();
        if draw.echo_indices.len() + usize::from(draw.append_anchor) > MAX_ECHOES {
            return Err(RuntimeError::message(
                "Rewind trail exceeds the echo budget",
            ));
        }
        Ok(draw)
    }
}

#[derive(Clone, Copy, Component)]
pub(super) struct BorderMotion {
    last_ms: Option<f64>,
    visible: bool,
    draw: BorderDraw,
}

impl Default for BorderMotion {
    fn default() -> Self {
        Self {
            last_ms: None,
            visible: false,
            draw: BorderDraw {
                phase: 0.,
                direction: -1,
                opacity: 0.,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct BorderDraw {
    phase: f64,
    direction: i8,
    opacity: f64,
}

impl BorderMotion {
    fn update(
        &mut self,
        visible: bool,
        movement: Option<&Movement>,
        now: f64,
    ) -> Option<BorderDraw> {
        let elapsed = self.last_ms.map_or(0., |last| (now - last).max(0.) / 1000.);
        if visible && !self.visible {
            self.draw.direction = -1;
        }
        let mut speed = 0.;
        if visible {
            speed = 0.55;
            if let Some(movement) = movement.filter(|motion| motion.from_ms != motion.target_ms) {
                self.draw.direction = if movement.target_ms > movement.from_ms {
                    1
                } else {
                    -1
                };
                speed = 2.75;
            }
        }
        self.draw.phase = (self.draw.phase + elapsed * speed * f64::from(self.draw.direction))
            % std::f64::consts::TAU;
        let fade = if visible { elapsed } else { -elapsed };
        self.draw.opacity = (self.draw.opacity + fade / 0.18).clamp(0., 1.);
        self.last_ms = Some(self.last_ms.map_or(now, |last| now.max(last)));
        self.visible = visible;
        (self.draw.opacity > 0.).then_some(self.draw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race_frame_presentation::{FrameCapabilities, FrameSettings, FrameStage};
    use openkart_race_hud::presentation::HudTiming;
    use serde_json::json;

    #[test]
    fn main_echoes_keep_the_full_past_and_draw_the_anchor_once() {
        let trail = Trail {
            history: vec![
                Point {
                    time_ms: 200.,
                    point_id: Some(10),
                },
                Point {
                    time_ms: 3900.,
                    point_id: Some(11),
                },
                Point {
                    time_ms: 8000.,
                    point_id: Some(12),
                },
                Point {
                    time_ms: 9000.,
                    point_id: Some(13),
                },
            ],
            landings: vec![
                Point {
                    time_ms: 3900.,
                    point_id: Some(11),
                },
                Point {
                    time_ms: 8100.,
                    point_id: None,
                },
            ],
            anchor_point_id: Some(11),
        };
        let plan = trail.draw(Some(8100.)).unwrap();
        assert_eq!(
            plan.echo_indices,
            [0, 2],
            "old echoes survive and the selected instant is excluded"
        );
        assert!(plan.append_anchor);
        let hidden = trail.draw(None).unwrap();
        assert!(hidden.echo_indices.is_empty() && hidden.append_anchor);
        let mut unanchored = trail;
        unanchored.anchor_point_id = None;
        assert_eq!(unanchored.draw(Some(8000.)).unwrap().echo_indices, [0, 4]);
        let dense = Trail {
            history: (0..65)
                .map(|i| Point {
                    time_ms: f64::from(i),
                    point_id: None,
                })
                .collect(),
            landings: vec![Point {
                time_ms: 6.,
                point_id: None,
            }],
            anchor_point_id: None,
        };
        let plan = dense.draw(Some(10.)).unwrap();
        assert_eq!(plan.echo_indices, [0, 3, 65, 9]);
        assert_eq!(
            order([0.; 3], &[1., 0., 1., 0., 0., 4., -1., 0., 1.]).unwrap(),
            [1, 0, 2]
        );
    }

    #[test]
    fn main_feedback_uses_wall_time_and_fades_on_cancel_and_confirm() {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<race_lifecycle::Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let history = HistoricalFrame {
            time_ms: 3219.,
            animation_time_ms: 4100.,
        };
        let live_time = std::cell::Cell::new(5285.);
        let sample =
            |world: &mut World, stage, now, selected: Option<HistoricalFrame>, movement| {
                let frame = NormalRaceFrame::plan(
                    stage,
                    None,
                    600,
                    FrameCapabilities {
                        surface_ready: true,
                        rewind_trail: true,
                        rewind_feedback: true,
                        native_ui: true,
                        ..Default::default()
                    },
                    FrameSettings::default(),
                    HudTiming {
                        time_ms: selected.map_or(live_time.get(), |sample| sample.time_ms),
                        ..Default::default()
                    },
                    None,
                );
                let request = Request {
                    wall_time_ms: now,
                    waiting: selected.is_some(),
                    visible: selected.is_some(),
                    movement,
                    trail: None,
                };
                let (entity, motion, plan) =
                    plan(world, session, race, &frame, selected, request).unwrap();
                world.entity_mut(entity).insert(motion);
                plan
            };
        let begin = sample(&mut world, FrameStage::Driving, 1000., Some(history), None);
        assert!(begin.hint_visible);
        assert!(begin.border.is_none());
        assert!(!begin.retain_pass(&FramePass::RewindTrail));
        assert!(!begin.retain_pass(&FramePass::RewindFeedback));
        let drawn = sample(
            &mut world,
            FrameStage::Driving,
            1180.,
            Some(history),
            Some(Movement {
                from_ms: 4100.,
                target_ms: 3219.,
            }),
        );
        let before = drawn.border.unwrap();
        assert_eq!(before.opacity, 1.);
        assert!((before.phase + 0.495).abs() < 1e-12);
        assert_eq!(before.direction, -1);
        assert!(drawn.retain_pass(&FramePass::RewindFeedback));
        assert_eq!(
            serde_json::to_value(drawn).unwrap()["hudSample"],
            json!({
                "source":"historical","timeMs":3219.,"animationTimeMs":4100.
            })
        );
        let same = sample(
            &mut world,
            FrameStage::Driving,
            1180.,
            Some(history),
            Some(Movement {
                from_ms: 3219.,
                target_ms: 4200.,
            }),
        );
        assert_eq!(same.border.unwrap().phase, before.phase);
        assert_eq!(same.border.unwrap().direction, 1);
        let cancel = sample(&mut world, FrameStage::Driving, 1270., None, None);
        assert!(!cancel.hint_visible);
        assert_eq!(cancel.border.unwrap().opacity, 0.5);
        assert_eq!(cancel.hud_sample.source, "live");
        assert_eq!(cancel.hud_sample.time_ms, 5285.);
        let hidden = sample(&mut world, FrameStage::Driving, 1360., None, None);
        assert!(hidden.border.is_none());

        sample(&mut world, FrameStage::Driving, 1500., Some(history), None);
        sample(&mut world, FrameStage::Driving, 1680., Some(history), None);
        crate::engine_frame::commit(&mut world, session, race, true).unwrap();
        live_time.set(history.time_ms);
        let confirm = sample(&mut world, FrameStage::Driving, 1770., None, None);
        assert_eq!(
            confirm.border.unwrap().opacity,
            0.5,
            "confirmed history keeps the exit fade across generations"
        );
        assert_eq!(confirm.hud_sample.source, "live");
        assert_eq!(confirm.hud_sample.time_ms, 3219.);
        let retry = sample(&mut world, FrameStage::Ready, 1800., None, None);
        assert!(retry.border.is_none());
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HudSample {
    source: &'static str,
    time_ms: f64,
    animation_time_ms: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Plan {
    trail: TrailDraw,
    border: Option<BorderDraw>,
    hint_visible: bool,
    hud_sample: HudSample,
}

impl Plan {
    pub(super) fn retain_pass(&self, pass: &FramePass) -> bool {
        match pass {
            FramePass::RewindTrail => {
                !self.trail.echo_indices.is_empty() || self.trail.append_anchor
            }
            FramePass::RewindFeedback => self.border.is_some(),
            _ => true,
        }
    }
}

pub(super) fn plan(
    world: &World,
    session: u32,
    race: u32,
    frame: &NormalRaceFrame,
    historical: Option<HistoricalFrame>,
    request: Request,
) -> Result<(Entity, BorderMotion, Plan), RuntimeError> {
    let entity = race_lifecycle::race_entity(world, session, race)
        .filter(|_| {
            race_lifecycle::read(world, session, race).is_some_and(|life| life.is_ordinary_solo())
        })
        .ok_or_else(|| {
            RuntimeError::message("Rewind presentation requires an ordinary solo race")
        })?;
    if !request.wall_time_ms.is_finite()
        || request.wall_time_ms < 0.
        || request.movement.as_ref().is_some_and(|motion| {
            [motion.from_ms, motion.target_ms]
                .into_iter()
                .any(|time| !time.is_finite() || time < 0.)
        })
    {
        return Err(RuntimeError::message("Invalid rewind presentation clock"));
    }
    let time_ms = frame.hud.timing.time_ms;
    let hud_sample = HudSample {
        source: if historical.is_some() {
            "historical"
        } else {
            "live"
        },
        time_ms,
        animation_time_ms: historical.map_or(time_ms, |sample| sample.animation_time_ms),
    };
    let trail = request
        .trail
        .as_ref()
        .filter(|_| frame.passes.contains(&FramePass::RewindTrail))
        .map(|trail| {
            trail.draw(
                historical
                    .filter(|_| request.visible)
                    .map(|sample| sample.time_ms),
            )
        })
        .transpose()?
        .unwrap_or_default();
    let can_feedback = frame.passes.contains(&FramePass::RewindFeedback);
    let (motion, border) = if can_feedback {
        let mut motion = world
            .get::<BorderMotion>(entity)
            .copied()
            .unwrap_or_default();
        let border = motion.update(
            request.visible,
            request.movement.as_ref(),
            request.wall_time_ms,
        );
        (motion, border)
    } else {
        (BorderMotion::default(), None)
    };
    let hint_visible = can_feedback
        && request.waiting
        && frame
            .passes
            .iter()
            .any(|pass| matches!(pass, FramePass::NativeUi { .. }));
    Ok((
        entity,
        motion,
        Plan {
            trail,
            border,
            hint_visible,
            hud_sample,
        },
    ))
}

fn order(camera: [f64; 3], positions: &[f64]) -> Result<Vec<u32>, RuntimeError> {
    if positions.len() % 3 != 0
        || positions.len() > MAX_ECHOES * 3
        || !camera
            .into_iter()
            .chain(positions.iter().copied())
            .all(f64::is_finite)
    {
        return Err(RuntimeError::message("Invalid rewind trail positions"));
    }
    let mut order = positions
        .chunks_exact(3)
        .enumerate()
        .map(|(index, position)| {
            let distance: f64 = position
                .iter()
                .zip(camera)
                .map(|(value, eye)| (value - eye).powi(2))
                .sum();
            (index as u32, distance)
        })
        .collect::<Vec<_>>();
    order.sort_by(|(_, a), (_, b)| b.total_cmp(a));
    Ok(order.into_iter().map(|(index, _)| index).collect())
}

impl BevyRenderer {
    /// Sort the selected trail actors after the actual view camera is observed.
    /// Supply one packed XYZ array, including the anchor when requested.
    pub fn normal_race_rewind_trail_order(
        &self,
        camera: &[f64],
        positions: &[f64],
    ) -> Result<Vec<u32>, RuntimeError> {
        let camera = camera
            .try_into()
            .map_err(|_| RuntimeError::message("Invalid rewind trail camera"))?;
        order(camera, positions)
    }
}

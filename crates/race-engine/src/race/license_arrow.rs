//! P872 ChallengeStage / ChallengeL1Stage guidance on the race clock.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::math::{DMat3, DMat4, DQuat, DVec3};
use openkart_simulation::app_runtime::route::{GuidanceGate, GuidanceRoute};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::race_modes::ModeContext;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Configuration {
    arrow: bool,
    target_arrow: bool,
    goal_arrow: bool,
    disappear_arrow_idx: Option<usize>,
    targets: Option<u32>,
}

#[derive(Deserialize)]
struct Frame {
    time: u32,
    position: [f64; 3],
    forward: [f64; 3],
}

#[derive(Clone, Copy)]
struct Pose {
    position: DVec3,
    rotation: DQuat,
    scale: f64,
}

pub(crate) struct Owner {
    config: Configuration,
    hidden: bool,
    target_completed: bool,
    previous: Option<(u32, Pose)>,
}

fn err(message: impl ToString) -> RuntimeError {
    RuntimeError::message(&message.to_string())
}

fn client(world: [f64; 3]) -> DVec3 {
    DVec3::new(world[0], -world[2], world[1])
}

fn orientation(forward: DVec3, right: DVec3) -> DQuat {
    let right = right
        .try_normalize()
        .or_else(|| forward.cross(DVec3::Y).try_normalize())
        .unwrap_or(DVec3::X);
    DQuat::from_mat3(&DMat3::from_cols(right, forward, right.cross(forward)))
}

impl Owner {
    pub(crate) fn new(config: &Value) -> Result<Self, RuntimeError> {
        let config: Configuration = serde_json::from_value(config.clone()).map_err(err)?;
        if !(config.arrow || config.target_arrow || config.goal_arrow)
            || config.target_arrow && config.targets.is_none_or(|id| id == 0)
        {
            return Err(err("Invalid license guidance binding"));
        }
        Ok(Self {
            config,
            hidden: false,
            target_completed: false,
            previous: None,
        })
    }

    fn reset(&mut self) {
        self.hidden = false;
        self.target_completed = false;
        self.previous = None;
    }

    pub(crate) fn command(
        &mut self,
        context: &mut impl ModeContext,
        cmd: &Value,
    ) -> Result<Value, RuntimeError> {
        match cmd["op"].as_str() {
            Some("reset") => {
                self.reset();
                Ok(Value::Null)
            }
            Some("update") => {
                let frame: Frame = serde_json::from_value(cmd.clone()).map_err(err)?;
                let route = context.guidance_route().map_err(err)?;
                let target = if self.config.target_arrow && !self.target_completed {
                    context
                        .guidance_target(self.config.targets.unwrap())
                        .map_err(err)?
                } else {
                    None
                };
                Ok(self.update(frame, route, target))
            }
            _ => Err(err("Unknown license arrow command")),
        }
    }

    fn update(&mut self, frame: Frame, route: GuidanceRoute, target: Option<[f64; 3]>) -> Value {
        if self.config.target_arrow && target.is_none() {
            self.target_completed = true;
        }
        let goal = self.config.goal_arrow || self.target_completed;
        let next: GuidanceGate = if goal { route.finish } else { route.next };
        let target_position = target
            .map(DVec3::from_array)
            .unwrap_or_else(|| client(next.center));
        let kart = client(frame.position);
        let kart_forward = client(frame.forward).normalize_or_zero();
        let forward = client(next.forward).normalize_or_zero();
        let delta = target_position - kart;
        let distance = delta.length();
        if !goal && target.is_none() && self.config.disappear_arrow_idx == Some(route.section) {
            self.hidden = true;
        }
        if self.hidden {
            return json!({"visible": false, "section": route.section});
        }

        let beacon = target.is_some()
            || goal
            || (route.lap >= route.laps
                && distance < 50.
                && delta.dot(forward) > 0.8 * distance
                && kart_forward.dot(forward) > 0.5);
        let desired = if beacon {
            Pose {
                position: target_position + DVec3::Z * (12. + f64::from(frame.time % 250) * 0.024),
                rotation: orientation(DVec3::Z, forward.cross(DVec3::Z)),
                scale: 2.,
            }
        } else {
            let forward = (-delta).try_normalize().unwrap_or(DVec3::Y);
            Pose {
                position: kart + kart_forward * 3. + DVec3::Z * 4.,
                rotation: orientation(forward, forward.cross(DVec3::Z)),
                scale: 0.5,
            }
        };
        let pose = if let Some((time, previous)) = self.previous {
            let alpha = (f64::from(frame.time.saturating_sub(time)) / 100.).min(1.);
            let rotation = if previous.rotation.dot(desired.rotation) < 0. {
                -desired.rotation
            } else {
                desired.rotation
            };
            Pose {
                position: previous.position.lerp(desired.position, alpha),
                rotation: previous.rotation.slerp(rotation, alpha),
                scale: previous.scale + (desired.scale - previous.scale) * alpha,
            }
        } else {
            desired
        };
        self.previous = Some((frame.time, pose));
        let matrix = DMat4::from_scale_rotation_translation(
            DVec3::splat(pose.scale),
            pose.rotation,
            pose.position,
        );
        json!({
            "visible": true,
            "section": route.section,
            "pointsTo": if target.is_some() { "target" } else if goal { "finish" } else { "route" },
            "matrix": crate::race_item_presentation::place_world_matrix(matrix.to_cols_array()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(center: [f64; 3]) -> GuidanceGate {
        GuidanceGate {
            center,
            forward: [0., 0., -1.],
        }
    }

    fn route(section: usize, lap: u32) -> GuidanceRoute {
        GuidanceRoute {
            section,
            lap,
            laps: 2,
            next: gate([0., 0., -30.]),
            finish: gate([40., 5., -100.]),
        }
    }

    fn frame(time: u32) -> Frame {
        Frame {
            time,
            position: [0., 0., 0.],
            forward: [0., 0., -1.],
        }
    }

    fn component(value: &Value, index: usize) -> f64 {
        value["matrix"][index].as_f64().unwrap()
    }

    #[test]
    fn preserved_struck_target_switches_to_finish_with_interpolation_and_attempt_reset() {
        let mut owner = Owner::new(&json!({
            "arrow":false,"goalArrow":true,"targetArrow":true,"targets":9
        }))
        .unwrap();
        let target = owner.update(frame(1000), route(0, 1), Some([8., 10., 2.]));
        assert_eq!(target["pointsTo"], "target");
        assert_eq!(component(&target, 12), 8.);
        assert_eq!(component(&target, 13), 14.);
        let switch = owner.update(frame(1050), route(0, 1), None);
        assert_eq!(switch["pointsTo"], "finish");
        assert!((component(&switch, 12) - 24.).abs() < 1e-8);
        let finish = owner.update(frame(1150), route(0, 1), None);
        assert!((component(&finish, 12) - 40.).abs() < 1e-8);
        owner.reset();
        assert_eq!(
            owner.update(frame(500), route(0, 1), Some([7., 9., 1.]))["pointsTo"],
            "target"
        );
    }

    #[test]
    fn route_arrow_hides_at_the_section_edge_until_reset() {
        let mut owner = Owner::new(&json!({
            "arrow":true,"goalArrow":false,"targetArrow":false,"disappearArrowIdx":10
        }))
        .unwrap();
        let lead = owner.update(frame(1000), route(9, 1), None);
        assert_eq!(lead["pointsTo"], "route");
        assert_eq!(component(&lead, 13), 4.);
        assert_eq!(component(&lead, 14), -3.);
        assert_eq!(
            owner.update(frame(1050), route(10, 1), None)["visible"],
            false
        );
        assert_eq!(
            owner.update(frame(1100), route(11, 1), None)["visible"],
            false
        );
        owner.reset();
        let beacon = owner.update(frame(500), route(0, 2), None);
        assert_eq!(beacon["visible"], true);
        assert_eq!(component(&beacon, 13), 12.);
        assert_eq!(component(&beacon, 14), -30.);
    }
}

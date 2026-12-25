use crate::ai::{f, State, V};
use serde::{ser::SerializeMap, Serialize, Serializer};
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioInfo {
    pub(super) contacts: u32,
    pub failed: bool,
    pub goals_met: bool,
    pub(super) protected: bool,
    pub(super) cleared_ufo: bool,
    pub(super) winner: Option<String>,
    pub(super) finishes: Vec<(String, u32)>,
    pub(super) hits: BTreeSet<String>,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioObservation {
    pub(super) index: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) ex: bool,
    pub position: V,
    pub(super) rotation: [V; 3],
    pub(super) velocity: V,
    pub speed: f64,
    pub(super) state: ScenarioState,
    pub(super) boost_at: Option<u32>,
    pub(super) previous_position: V,
    pub(super) contact_at: Option<u32>,
    pub(super) force_stop: bool,
    pub item_right: [f64; 3],
    pub item_up: [f64; 3],
    pub item_active: bool,
    pub route_actor: u32,
    pub body: ActorBody,
    pub route: RouteObservation,
}

impl ScenarioObservation {
    /// Deterministic native observation used by cross-crate observation fixtures.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn test_fixture() -> Self {
        Self {
            index: 0,
            ex: false,
            position: V::new(0., 0., 0.),
            rotation: [V::default(); 3],
            velocity: V::new(0., 0., 0.),
            speed: 0.,
            state: ScenarioState {
                extended: None,
                boosting: false,
                contact: None,
                affect_basis: None,
            },
            boost_at: None,
            previous_position: V::new(0., 0., 0.),
            contact_at: None,
            force_stop: false,
            item_right: [1., 0., 0.],
            item_up: [0., 1., 0.],
            item_active: false,
            route_actor: 0,
            body: ActorBody {
                position: [0.; 3],
                matrix: [0.; 9],
                half: [0.; 3],
            },
            route: RouteObservation {
                section: 0.,
                lap: 0.,
                local_distance: 0.,
                completed_distance: 0.,
                distance: 0.,
                reset_aux68: 0.,
                reset_aux74: 0.,
                reset_aux80: 0.,
                reset_aux8c: 0.,
            },
        }
    }
}

#[derive(Serialize)]
pub(super) struct ScenarioPose {
    pub position: V,
    pub right: V,
    pub forward: V,
    pub up: V,
}

impl ScenarioPose {
    pub(super) fn read(position: V, rows: [[f64; 3]; 3]) -> Self {
        Self {
            position: V::new(position.x, position.z, f(-position.y)),
            right: V::new(rows[0][0], rows[2][0], f(-rows[1][0])),
            forward: V::new(f(-rows[0][1]), f(-rows[2][1]), rows[1][1]),
            up: V::new(rows[0][2], rows[2][2], f(-rows[1][2])),
        }
    }
}

#[derive(Serialize)]
struct ScenarioQuaternion {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ScenarioSample {
    #[serde(flatten)]
    pub position: V,
    quaternion: ScenarioQuaternion,
    pub time_ms: u32,
    pub status: u8,
}

impl ScenarioSample {
    pub(super) fn read(position: V, [w, x, y, z]: [f64; 4], time: u32, boosted: bool) -> Self {
        Self {
            position,
            quaternion: ScenarioQuaternion { x, y, z, w },
            time_ms: time,
            status: if boosted { 1 } else { 0 },
        }
    }
}

#[cfg(test)]
mod pose_wire_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pose_and_sample_keep_legacy_coordinates_and_boost_time() {
        let position = V::new(-0.0, 3.5, 4.25);
        let basis = [[0., 0.5, 0.], [-0.0, 0., 1.], [0.5, -0.0, 0.]];
        let pose = json!(ScenarioPose::read(position, basis));
        assert_eq!(
            pose,
            json!({
                "position":{"x":-0.0,"y":4.25,"z":-3.5},
                "right":{"x":0.,"y":0.5,"z":0.},
                "forward":{"x":-0.5,"y":0.,"z":0.},
                "up":{"x":0.,"y":0.,"z":-1.}
            })
        );
        assert_eq!(
            pose["position"]["x"].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        for (boosted, time, status) in [(false, 4000, 0), (true, 4000, 1)] {
            let sample = json!(ScenarioSample::read(
                position,
                [0.5, -0.0, 0.75, 0.25],
                time,
                boosted
            ));
            assert_eq!(
                sample,
                json!({
                    "x":-0.0,"y":3.5,"z":4.25,
                    "quaternion":{"x":-0.0,"y":0.75,"z":0.25,"w":0.5},
                    "timeMs":time,"status":status
                })
            );
            assert_eq!(
                sample["quaternion"]["x"].as_f64().unwrap().to_bits(),
                (-0.0_f64).to_bits()
            );
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct ScenarioState {
    pub(super) extended: Option<State>,
    pub(super) boosting: bool,
    pub(super) contact: Option<super::Contact>,
    pub(super) affect_basis: Option<Option<[f64; 16]>>,
}

impl Serialize for ScenarioState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_map(None)?;
        if let Some(state) = &self.extended {
            fields.serialize_entry("position", &state.position)?;
            fields.serialize_entry("previousPosition", &state.previous_position)?;
            fields.serialize_entry("matrix", &state.matrix)?;
            fields.serialize_entry("up", &state.up)?;
            fields.serialize_entry("velocity", &state.velocity)?;
            fields.serialize_entry("direction", &state.direction)?;
            fields.serialize_entry("pathIndex", &state.path_index)?;
            fields.serialize_entry("speed", &state.speed)?;
            fields.serialize_entry("grounded", &state.grounded)?;
            fields.serialize_entry("cornerFactor", &state.corner_factor)?;
            fields.serialize_entry("steering", &state.steering)?;
            fields.serialize_entry("lateral", &0.0f64)?;
            fields.serialize_entry("lateralDecay", &state.lateral_decay)?;
            fields.serialize_entry("contacting", &self.contact.is_some())?;
            fields.serialize_entry(
                "contactDeadline",
                &self
                    .contact
                    .filter(|c| c.started != 0)
                    .map_or(0, |c| c.started.wrapping_add(super::Contact::EX_MS)),
            )?;
            fields.serialize_entry(
                "contactDirection",
                &self.contact.map_or_else(V::default, |c| c.direction),
            )?;
            fields.serialize_entry("contactStrength", &self.contact.map_or(0., |c| c.strength))?;
            fields.serialize_entry("forceStop", &state.force_stop)?;
            fields.serialize_entry("suppressTurnStatus", &false)?;
            fields.serialize_entry("turn", &state.turn)?;
            fields.serialize_entry("turning", &state.turning)?;
            fields.serialize_entry("left", &state.left)?;
            fields.serialize_entry("turnStartedAt", &state.turn_started_at)?;
            fields.serialize_entry("turnOffset", &state.turn_offset)?;
            fields.serialize_entry("status", &state.status)?;
            fields.serialize_entry("surfaceDeadline", &state.surface_deadline)?;
            fields.serialize_entry("surfaceFactor", &state.surface_factor)?;
            fields.serialize_entry("boosting", &self.boosting)?;
            fields.serialize_entry("slopeAccumulator", &state.slope_accumulator)?;
            fields.serialize_entry("easedFactor", &1.0f64)?;
            fields.serialize_entry("accelerationEasedFactor", &state.acceleration_eased_factor)?;
        }
        if let Some(basis) = self.affect_basis {
            fields.serialize_entry("mapItemAffectBasis", &basis)?;
        }
        fields.end()
    }
}

#[derive(Clone, PartialEq, Serialize)]
pub struct ActorBody {
    pub position: [f64; 3],
    pub matrix: [f64; 9],
    pub half: [f64; 3],
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteObservation {
    section: f64,
    pub lap: f64,
    local_distance: f64,
    completed_distance: f64,
    pub distance: f64,
    reset_aux68: f64,
    reset_aux74: f64,
    reset_aux80: f64,
    #[serde(rename = "resetAux8C")]
    reset_aux8c: f64,
}

impl RouteObservation {
    pub(crate) fn read(words: &[f64]) -> Self {
        Self {
            section: words[0],
            lap: words[1],
            local_distance: words[2],
            completed_distance: words[3],
            distance: words[4],
            reset_aux68: words[5],
            reset_aux74: words[6],
            reset_aux80: words[7],
            reset_aux8c: words[8],
        }
    }
}

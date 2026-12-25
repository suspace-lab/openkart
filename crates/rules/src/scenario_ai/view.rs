use crate::ai::{State, V};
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
    pub ex: bool,
    pub position: V,
    pub rotation: [V; 3],
    pub velocity: V,
    pub speed: f64,
    pub(super) state: ScenarioState,
    pub(super) boost_at: Option<u32>,
    pub(super) previous_position: V,
    pub contact_at: Option<u32>,
    pub(super) force_stop: bool,
    pub item_right: [f64; 3],
    pub item_up: [f64; 3],
    pub item_active: bool,
    pub route_actor: u32,
    pub body: ActorBody,
    pub route: RouteObservation,
}

impl ScenarioObservation {
    pub fn kart_anchor(&self, upright: bool) -> [f64; 16] {
        openkart_simulation::race_driver::Driver::kart_anchor_from_client(
            self.position.values(),
            self.rotation.map(V::values),
            upright,
        )
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn acceleration_eased_factor(&self) -> Option<f64> {
        self.state
            .extended
            .as_ref()
            .map(|s| s.acceleration_eased_factor)
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn boosting(&self) -> bool {
        self.state.boosting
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

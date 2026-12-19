use super::effect_wire::OpaqueReply;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

#[derive(Clone)]
pub(super) struct ItemDefinition {
    pub(super) name: Option<String>,
    pub(super) id: Option<i32>,
    pub(super) states: Vec<ItemState>,
}

impl ItemDefinition {
    pub(super) fn state(&self, name: &str) -> Option<&ItemState> {
        self.states.iter().find(|state| state.name == name)
    }
}

impl<'de> Deserialize<'de> for ItemDefinition {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let definition = Value::deserialize(deserializer)?;
        let states = definition["states"]
            .as_array()
            .into_iter()
            .flatten()
            .map(ItemState::read)
            .collect();
        Ok(Self {
            name: definition["name"].as_str().map(str::to_owned),
            id: definition["id"].as_i64().map(|id| id as i32),
            states,
        })
    }
}

#[derive(Clone)]
pub(super) struct ItemState {
    pub(super) name: String,
    pub(super) life: f64,
    pub(super) size: f64,
    // The public `state` query exposes the entire authored row. The item
    // authority uses only the named fields and never traverses this payload.
    pub(super) wire: OpaqueReply,
}

impl ItemState {
    fn read(wire: &Value) -> Self {
        Self {
            name: wire["name"].as_str().unwrap_or("").into(),
            life: wire["life"].as_f64().unwrap_or(0.),
            size: wire["size"].as_f64().unwrap_or(0.),
            wire: OpaqueReply::retain(wire),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct GearDefinitions {
    pub(super) balloon_cooldown: f64,
}

impl<'de> Deserialize<'de> for GearDefinitions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let definition = Value::deserialize(deserializer)?;
        let balloon_cooldown = definition["balloon"]["states"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| matches!(row["name"].as_str(), Some("Affect" | "Reborn")))
            .map(|row| row["life"].as_f64().unwrap_or(0.))
            .sum();
        Ok(Self { balloon_cooldown })
    }
}

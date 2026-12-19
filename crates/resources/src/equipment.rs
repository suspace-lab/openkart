//! Pack-relative race equipment selectors shared by native and web hosts.
use crate::parameters::{
    ClassicProgression, ExceedChange, XunParts, XunProgressionSelection, Xv1PartSelection,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum EquipmentItem {
    Id(u16),
    Name(String),
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RaceEquipmentSelection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kart_item_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factory_abilities: Option<Vec<u16>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classic_progression: Option<ClassicProgression>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xun_progression: Option<XunProgressionSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_v1_parts: Option<Xv1PartSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xun_parts: Option<XunParts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exceed: Option<ExceedSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flying_pet_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skid_mark_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_booster_effect12_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_tail_lamp_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_coating_id: Option<EquipmentItem>,
}

impl RaceEquipmentSelection {
    pub fn has_cosmetics(&self) -> bool {
        self.skid_mark_id.is_some()
            || self.parts_booster_effect12_id.is_some()
            || self.parts_tail_lamp_id.is_some()
            || self.parts_coating_id.is_some()
    }

    pub fn uses_explicit_build(&self) -> bool {
        self.factory_abilities
            .as_ref()
            .is_some_and(|slots| !slots.is_empty())
            || self.classic_progression.is_some()
            || self.xun_progression.is_some()
            || self.x_v1_parts.is_some()
            || self.xun_parts.is_some()
            || self.exceed.is_some()
            || self.pet_id.is_some()
            || self.flying_pet_id.is_some()
            || (self.kart_item_id.is_some() && !self.has_cosmetics())
    }

    /// Overlay only supplied slots, so a one-off selection leaves other slots equipped.
    pub fn overlay(self, other: Self) -> Self {
        Self {
            kart_item_id: other.kart_item_id.or(self.kart_item_id),
            factory_abilities: other.factory_abilities.or(self.factory_abilities),
            classic_progression: other.classic_progression.or(self.classic_progression),
            xun_progression: other.xun_progression.or(self.xun_progression),
            x_v1_parts: other.x_v1_parts.or(self.x_v1_parts),
            xun_parts: other.xun_parts.or(self.xun_parts),
            exceed: other.exceed.or(self.exceed),
            pet_id: other.pet_id.or(self.pet_id),
            flying_pet_id: other.flying_pet_id.or(self.flying_pet_id),
            skid_mark_id: other.skid_mark_id.or(self.skid_mark_id),
            parts_booster_effect12_id: other
                .parts_booster_effect12_id
                .or(self.parts_booster_effect12_id),
            parts_tail_lamp_id: other.parts_tail_lamp_id.or(self.parts_tail_lamp_id),
            parts_coating_id: other.parts_coating_id.or(self.parts_coating_id),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExceedSelection {
    pub upgrade_level: u8,
    pub change: ExceedChange,
}

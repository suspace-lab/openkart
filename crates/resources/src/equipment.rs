//! Pack-relative race equipment selectors shared by native and web hosts.
pub mod catalog;

use crate::parameters::{
    ClassicProgression, ExceedChange, XunProgressionSelection, Xv1PartSelection,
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
    #[serde(alias = "kartId", skip_serializing_if = "Option::is_none")]
    pub kart_item_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factory_abilities: Option<Vec<u16>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classic_progression: Option<ClassicProgression>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classic_coating_slot: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xun_progression: Option<XunProgressionSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_v1_parts: Option<Xv1PartSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xun_parts: Option<PerformancePartSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plant_parts: Option<PerformancePartSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exceed: Option<ExceedSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flying_pet_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plate_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decal_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uniform_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goggle_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_band_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_phone_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hand_gear_l_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balloon_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aura_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rid_color_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub special_kit_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rp_lucci_bonus_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skid_mark_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_booster_effect12_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_tail_lamp_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_tail_lamp12_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_coating_id: Option<EquipmentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_coating12_id: Option<EquipmentItem>,
}

impl RaceEquipmentSelection {
    pub fn has_cosmetics(&self) -> bool {
        self.color_id.is_some()
            || self.plate_id.is_some()
            || self.decal_id.is_some()
            || self.uniform_id.is_some()
            || self.goggle_id.is_some()
            || self.head_band_id.is_some()
            || self.head_phone_id.is_some()
            || self.hand_gear_l_id.is_some()
            || self.balloon_id.is_some()
            || self.aura_id.is_some()
            || self.skid_mark_id.is_some()
            || self.parts_booster_effect12_id.is_some()
            || self.parts_tail_lamp_id.is_some()
            || self.parts_tail_lamp12_id.is_some()
            || self.parts_coating_id.is_some()
            || self.parts_coating12_id.is_some()
            || self.classic_coating_slot.is_some()
    }

    pub fn uses_explicit_build(&self) -> bool {
        self.factory_abilities
            .as_ref()
            .is_some_and(|slots| !slots.is_empty())
            || self.classic_progression.is_some()
            || self.xun_progression.is_some()
            || self.x_v1_parts.is_some()
            || self.xun_parts.is_some()
            || self.plant_parts.is_some()
            || self.exceed.is_some()
            || self.pet_id.is_some()
            || self.flying_pet_id.is_some()
            || (self.kart_item_id.is_some() && !self.has_cosmetics())
    }

    /// Overlay only supplied slots, so a one-off selection leaves other slots equipped.
    pub fn overlay(self, other: Self) -> Self {
        let lamp = overlay_category_slots(
            [self.parts_tail_lamp_id, self.parts_tail_lamp12_id],
            [other.parts_tail_lamp_id, other.parts_tail_lamp12_id],
        );
        let classic_coating_slot = other.classic_coating_slot.or_else(|| {
            if other.parts_coating_id.is_some() || other.parts_coating12_id.is_some() {
                None
            } else {
                self.classic_coating_slot
            }
        });
        let coating = overlay_category_slots(
            if other.classic_coating_slot.is_some() {
                [None, None]
            } else {
                [self.parts_coating_id, self.parts_coating12_id]
            },
            [other.parts_coating_id, other.parts_coating12_id],
        );
        let [parts_tail_lamp_id, parts_tail_lamp12_id] = lamp;
        let [parts_coating_id, parts_coating12_id] = coating;
        Self {
            kart_item_id: other.kart_item_id.or(self.kart_item_id),
            character_id: other.character_id.or(self.character_id),
            factory_abilities: other.factory_abilities.or(self.factory_abilities),
            classic_progression: other.classic_progression.or(self.classic_progression),
            classic_coating_slot,
            xun_progression: other.xun_progression.or(self.xun_progression),
            x_v1_parts: other.x_v1_parts.or(self.x_v1_parts),
            xun_parts: other.xun_parts.or(self.xun_parts),
            plant_parts: other.plant_parts.or(self.plant_parts),
            exceed: other.exceed.or(self.exceed),
            pet_id: other.pet_id.or(self.pet_id),
            flying_pet_id: other.flying_pet_id.or(self.flying_pet_id),
            color_id: other.color_id.or(self.color_id),
            plate_id: other.plate_id.or(self.plate_id),
            decal_id: other.decal_id.or(self.decal_id),
            uniform_id: other.uniform_id.or(self.uniform_id),
            goggle_id: other.goggle_id.or(self.goggle_id),
            head_band_id: other.head_band_id.or(self.head_band_id),
            head_phone_id: other.head_phone_id.or(self.head_phone_id),
            hand_gear_l_id: other.hand_gear_l_id.or(self.hand_gear_l_id),
            balloon_id: other.balloon_id.or(self.balloon_id),
            aura_id: other.aura_id.or(self.aura_id),
            rid_color_id: other.rid_color_id.or(self.rid_color_id),
            special_kit_id: other.special_kit_id.or(self.special_kit_id),
            rp_lucci_bonus_id: other.rp_lucci_bonus_id.or(self.rp_lucci_bonus_id),
            skid_mark_id: other.skid_mark_id.or(self.skid_mark_id),
            parts_booster_effect12_id: other
                .parts_booster_effect12_id
                .or(self.parts_booster_effect12_id),
            parts_tail_lamp_id,
            parts_tail_lamp12_id,
            parts_coating_id,
            parts_coating12_id,
        }
    }
}

fn overlay_category_slots(
    lower: [Option<EquipmentItem>; 2],
    higher: [Option<EquipmentItem>; 2],
) -> [Option<EquipmentItem>; 2] {
    if higher.iter().any(Option::is_some) {
        higher
    } else {
        lower
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PerformancePartSelection {
    pub engine: Option<EquipmentItem>,
    pub handle: Option<EquipmentItem>,
    pub wheel: Option<EquipmentItem>,
    pub booster: Option<EquipmentItem>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExceedSelection {
    pub upgrade_level: u8,
    pub change: ExceedChange,
}

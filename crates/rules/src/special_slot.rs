//! Independent AI team skill identities shared by the story authority and the
//! receiver of room events. Ordinary item slot IDs use a separate table.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Skill {
    Shield = 1,
    Dynamite,
    Hammer,
    SuperMagnet,
    Silence,
    Press,
}

impl TryFrom<u8> for Skill {
    type Error = &'static str;

    fn try_from(id: u8) -> Result<Self, Self::Error> {
        match id {
            1 => Ok(Self::Shield),
            2 => Ok(Self::Dynamite),
            3 => Ok(Self::Hammer),
            4 => Ok(Self::SuperMagnet),
            5 => Ok(Self::Silence),
            6 => Ok(Self::Press),
            _ => Err("Invalid AI team skill"),
        }
    }
}

impl From<Skill> for u8 {
    fn from(skill: Skill) -> Self {
        skill as Self
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillSource {
    Kit,
    Pet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillEvent {
    pub special_id: Skill,
    pub skill_source: SkillSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kit_count: Option<u8>,
}

impl SkillEvent {
    pub fn after_cast(self) -> Self {
        Self {
            kit_count: None,
            ..self
        }
    }

    pub fn kit_balance(self) -> Option<u8> {
        (self.skill_source == SkillSource::Kit && self.special_id != Skill::Press)
            .then_some(self.kit_count)
            .flatten()
            .filter(|&count| count <= 2)
    }
}

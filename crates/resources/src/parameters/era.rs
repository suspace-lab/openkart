//! Driving policy is independent of the archive layout and the kart's hardware.
use crate::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Era {
    /// Resolved by the host once the pack and speed are known.
    #[default]
    Auto,
    /// Preserve the original per-vehicle controls and pack-specific stock policy.
    Peak,
    Origin,
    Classic,
    // Keep the previous wire spellings readable in existing share tokens.
    #[serde(rename = "wide-pack", alias = "evolution")]
    Evolution,
    #[serde(rename = "wide", alias = "evolution-plus")]
    EvolutionPlus,
    #[serde(rename = "dual", alias = "adaptive")]
    Adaptive,
    Modern,
}

impl Era {
    pub const ALIASES: [(&'static str, Self); 3] = [
        ("evolution", Self::Evolution),
        ("evolution-plus", Self::EvolutionPlus),
        ("adaptive", Self::Adaptive),
    ];

    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Peak,
        Self::Origin,
        Self::Classic,
        Self::Evolution,
        Self::EvolutionPlus,
        Self::Adaptive,
        Self::Modern,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Peak => "peak",
            Self::Origin => "origin",
            Self::Classic => "classic",
            Self::Evolution => "wide-pack",
            Self::EvolutionPlus => "wide",
            Self::Adaptive => "dual",
            Self::Modern => "modern",
        }
    }

    pub fn resolve(self, grade: f64) -> Result<Self> {
        if !grade.is_finite() || grade.fract() != 0. || !(0. ..=9.).contains(&grade) {
            return Err(format!("unsupported driving camera grade {grade}"));
        }
        Ok(match (self, grade as u8) {
            (Self::Auto, _) => return Err("resolve auto by speed before selecting controls".into()),
            (Self::Peak, 0..=2) => Self::Origin,
            (Self::Peak, 3) => Self::Classic,
            (Self::Peak, 4..=5) => Self::EvolutionPlus,
            (Self::Peak, 6..=7) => Self::Adaptive,
            (Self::Peak, _) => Self::Modern,
            _ => self,
        })
    }

    pub fn classic_physics(self) -> bool {
        matches!(self, Self::Origin | Self::Classic)
    }

    pub(super) fn camera(self) -> f64 {
        match self {
            Self::Origin | Self::Classic => 0.,
            Self::Evolution | Self::EvolutionPlus => 1.,
            Self::Adaptive => 2.,
            Self::Modern => 3.,
            Self::Auto | Self::Peak => unreachable!("resolve era before selecting a camera"),
        }
    }

    pub(super) fn input(self) -> &'static str {
        match self {
            Self::Origin => "default",
            Self::Classic => "p1141",
            Self::Evolution | Self::EvolutionPlus | Self::Adaptive | Self::Modern => "p1141-later",
            Self::Auto | Self::Peak => unreachable!("resolve era before selecting controls"),
        }
    }
}

impl std::str::FromStr for Era {
    type Err = String;
    fn from_str(value: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|era| era.as_str() == value)
            .or_else(|| {
                Self::ALIASES
                    .into_iter()
                    .find(|(alias, _)| *alias == value)
                    .map(|(_, era)| era)
            })
            .ok_or_else(|| {
                format!(
                    "unknown era {value:?}, expected {}",
                    Self::ALL.map(Self::as_str).join(", ")
                )
            })
    }
}

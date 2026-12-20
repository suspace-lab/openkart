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
    WidePack,
    Wide,
    Dual,
    Modern,
}

impl Era {
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Peak,
        Self::Origin,
        Self::Classic,
        Self::WidePack,
        Self::Wide,
        Self::Dual,
        Self::Modern,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Peak => "peak",
            Self::Origin => "origin",
            Self::Classic => "classic",
            Self::WidePack => "wide-pack",
            Self::Wide => "wide",
            Self::Dual => "dual",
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
            (Self::Peak, 4..=5) => Self::Wide,
            (Self::Peak, 6..=7) => Self::Dual,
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
            Self::WidePack | Self::Wide => 1.,
            Self::Dual => 2.,
            Self::Modern => 3.,
            Self::Auto | Self::Peak => unreachable!("resolve era before selecting a camera"),
        }
    }

    pub(super) fn input(self) -> &'static str {
        match self {
            Self::Origin => "default",
            Self::Classic => "p1141",
            Self::WidePack | Self::Wide | Self::Dual | Self::Modern => "p1141-later",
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
            .ok_or_else(|| {
                format!(
                    "unknown era {value:?}, expected {}",
                    Self::ALL.map(Self::as_str).join(", ")
                )
            })
    }
}

//! Normal-race composition from the resident lifecycle and available encoders.
#[cfg(feature = "desktop")]
use crate::RuntimeErrorExt;
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Antialiasing {
    #[default]
    Off,
    Fxaa,
    Smaa,
}

impl Antialiasing {
    pub fn enabled(self) -> bool {
        self != Self::Off
    }
}

#[cfg(feature = "desktop")]
include!("race_frame_presentation/desktop.rs");

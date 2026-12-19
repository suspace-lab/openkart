//! Vehicle configuration consumed by the native kart contact and draft owners.
use crate::kart::layout::{kart_word, RuntimeField};

// Appended to the vehicle configuration; older ABI 3 packets zero these words.
pub const CONFIG_OFFSET: usize = 351;
pub const CONFIG_LEN: usize = 4;
pub const DRAFT_TICK: usize = kart_word::DRAFT_TICK;
pub const DRAFT_SCALE: usize = RuntimeField::DraftAccelerationScale.word();

#[derive(Clone, Copy)]
pub struct Parameters {
    pub ordinary_balance: f64,
    pub charger_balance: f64,
    pub draft_multiplier: f64,
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            ordinary_balance: 1.,
            charger_balance: 1.,
            draft_multiplier: 1.,
        }
    }
}

impl Parameters {
    pub fn encode(self) -> [f64; CONFIG_LEN] {
        [
            1.,
            self.ordinary_balance,
            self.charger_balance,
            self.draft_multiplier,
        ]
    }

    pub fn decode(words: &[f64]) -> Option<Self> {
        match words {
            [1., ordinary_balance, charger_balance, draft_multiplier] => Some(Self {
                ordinary_balance: *ordinary_balance,
                charger_balance: *charger_balance,
                draft_multiplier: *draft_multiplier,
            }),
            _ => None,
        }
    }
}

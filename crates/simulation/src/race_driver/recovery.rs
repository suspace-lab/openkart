//! Landing window shared by placed mines and item authority.
#[derive(Clone, Default)]
pub struct Recovery {
    at: Option<f64>,
    input_from: f64,
    life: f64,
    land: Option<f64>,
    key: Option<f64>,
}
impl Recovery {
    pub(crate) fn update_map(&mut self, time: f64, values: &[f64]) -> bool {
        let extension = if values[super::EXTENDED_RECOVERY] != 0. {
            2000.
        } else {
            0.
        };
        self.update(
            time,
            values[super::kart_word::GROUNDED] != 0.,
            extension,
            true,
        )
    }
    pub(super) fn active(&self) -> bool {
        self.at.is_some()
    }
    pub fn start(&mut self, at: f64, life: f64, input_from: f64) {
        *self = Self {
            at: Some(at),
            input_from,
            life,
            ..Default::default()
        };
    }
    pub fn forward(&mut self, time: f64) {
        if self.at.is_some() && time >= self.input_from {
            self.key = Some(time);
        }
    }
    pub fn update(&mut self, time: f64, grounded: bool, extension: f64, consume: bool) -> bool {
        let Some(at) = self.at else { return false };
        if time < at {
            return false;
        }
        if self.life > 0. && time >= at + self.life {
            *self = Self::default();
            return false;
        }
        if self.land.is_none() && grounded {
            self.land = Some(time);
        }
        let Some(land) = self.land else { return false };
        let end = land + 500. + extension;
        if time > end {
            *self = Self::default();
            return false;
        }
        let accepted = self
            .key
            .is_some_and(|key| key >= land - 250. - extension && key <= land + 100. + extension);
        // Profiles newer than Classic clear recovery on acceptance or at the
        // landing-window end.
        if consume && (accepted || time == end) {
            *self = Self::default();
        }
        accepted
    }
}

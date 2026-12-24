//! Landing window shared by placed mines and dynamic item hits.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum HitRecoveryProfile {
    Late = 0,
    Early = 1,
    Mid = 2,
    EarlyExtended = 3,
    MidExtended = 4,
}

/// A missing grade disables the hit for that generation, even with an extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryGrades {
    pub early: Option<u8>,
    pub mid: Option<u8>,
    pub late: Option<u8>,
}
impl RecoveryGrades {
    pub fn uniform(grade: u8) -> Self {
        Self {
            early: Some(grade),
            mid: Some(grade),
            late: Some(grade),
        }
    }

    pub fn accepts(self, values: &[f64]) -> bool {
        use HitRecoveryProfile::*;
        // Early and mid profiles only recognize their original switch. A newer
        // chassis can carry the independent More flag even on an older ruleset.
        let (required, grade) = match values[super::HIT_RECOVERY_PROFILE] as u8 {
            v if v == Early as u8 => (self.early, 0.),
            v if v == EarlyExtended as u8 => (self.early, 1.),
            v if v == Mid as u8 => (self.mid, 0.),
            v if v == MidExtended as u8 => (self.mid, 1.),
            _ => (self.late, values[super::EXTENDED_RECOVERY]),
        };
        required.is_some_and(|min| grade >= f64::from(min))
    }
}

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

#[test]
fn landing_accepts_both_key_boundaries_and_consumes_once() {
    for extension in [0., 2000.] {
        for (offset, accepted) in [
            (-251. - extension, false),
            (-250. - extension, true),
            (100. + extension, true),
            (101. + extension, false),
        ] {
            let mut recovery = Recovery::default();
            recovery.start(12000., 0., 9000.);
            let press = 12000. + offset;
            if offset < 0. {
                recovery.forward(press);
            }
            assert_eq!(
                recovery.update(12000., true, extension, true),
                offset < 0. && accepted
            );
            if offset > 0. {
                recovery.forward(press);
                assert_eq!(recovery.update(press, true, extension, true), accepted);
            }
            assert!(!recovery.update(12000. + offset.max(0.) + 1., true, extension, true));
        }
    }
}

#[test]
fn repeated_recovery_ends_after_the_inclusive_landing_window() {
    let mut recovery = Recovery::default();
    recovery.start(10000., 3000., 10000.);
    recovery.forward(10750.);
    assert!(!recovery.update(10750., false, 0., false));
    assert!(recovery.update(11000., true, 0., false));
    assert!(recovery.update(11500., true, 0., false));
    assert!(!recovery.update(11501., true, 0., false));
}

//! Vehicle recovery profile selection and per-item landing boost thresholds.
//! The driver owns the live input and landing windows.
use openkart_simulation::race_driver::{HitRecoveryProfile, RecoveryGrades};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RecoveryProfile {
    #[default]
    Legacy,
    Classic,
    RecoveryV1,
    RecoveryV1Extended,
    RecoveryV2,
    RecoveryV2Extended,
    RecoveryV3,
    RecoveryV3Extended,
    RecoveryV3More,
}

impl RecoveryProfile {
    /// Decode semantic, parameter-mapping, and era-compatible recovery profile labels.
    pub(crate) fn from_label(value: &str) -> Option<Self> {
        match value {
            "legacy" => Some(Self::Legacy),
            "classic" | "p872" => Some(Self::Classic),
            "recovery-v1" | "early" | "p1616" => Some(Self::RecoveryV1),
            "recovery-v1-extended" | "early-extended" | "p1616-extended" => {
                Some(Self::RecoveryV1Extended)
            }
            "recovery-v2" | "mid" | "p2626" => Some(Self::RecoveryV2),
            "recovery-v2-extended" | "mid-extended" | "p2626-extended" => {
                Some(Self::RecoveryV2Extended)
            }
            "recovery-v3" | "late" | "p3563" => Some(Self::RecoveryV3),
            "recovery-v3-extended" | "late-extended" | "p3563-extended" => {
                Some(Self::RecoveryV3Extended)
            }
            "recovery-v3-more" | "late-more" | "p3563-more" => Some(Self::RecoveryV3More),
            _ => None,
        }
    }

    pub(crate) fn tracks_hit_input(self) -> bool {
        self != Self::Legacy
    }

    pub(crate) fn accepts_hit(self, item: u32, on_map: bool) -> bool {
        if !on_map && matches!(item, 4 | 9 | 37) {
            return self.extension_ms() > 0.;
        }
        if matches!(self, Self::RecoveryV1 | Self::RecoveryV1Extended) {
            // Waterwork-class hits require the extended profile; item identifiers
            // follow the documented item table.
            let extended = self == Self::RecoveryV1Extended;
            return if on_map {
                [17, 45].contains(&item) || (extended && item == 37)
            } else {
                [7, 17, 32, 33, 45].contains(&item)
                    || (extended && [13, 19, 21, 22, 27, 28, 29, 34, 35].contains(&item))
            };
        }
        let later_recovery = matches!(
            self,
            Self::RecoveryV3 | Self::RecoveryV3Extended | Self::RecoveryV3More
        );
        if on_map {
            [17, 45].contains(&item) || (later_recovery && item == 37)
        } else {
            [7, 17, 32, 33, 45].contains(&item)
                || (later_recovery && item == 29)
                || (self == Self::RecoveryV2Extended && item == 27)
                || (self == Self::RecoveryV3More && [13, 27, 34].contains(&item))
        }
    }

    pub(crate) fn extension_ms(self) -> f64 {
        if matches!(
            self,
            Self::RecoveryV1Extended
                | Self::RecoveryV2Extended
                | Self::RecoveryV3Extended
                | Self::RecoveryV3More
        ) {
            2000.
        } else {
            0.
        }
    }
}

/// Resolve the target once during vehicle assembly. Classic mappings predate
/// profile labels but already use the single extension switch.
pub fn hit_recovery_profile(
    label: Option<&str>,
    classic: bool,
    extended: bool,
) -> HitRecoveryProfile {
    use RecoveryProfile::*;
    match label.and_then(RecoveryProfile::from_label) {
        Some(RecoveryV1) => HitRecoveryProfile::Early,
        Some(RecoveryV1Extended) => HitRecoveryProfile::EarlyExtended,
        Some(RecoveryV2) => HitRecoveryProfile::Mid,
        Some(RecoveryV2Extended) => HitRecoveryProfile::MidExtended,
        None if classic && extended => HitRecoveryProfile::EarlyExtended,
        None if classic => HitRecoveryProfile::Early,
        _ => HitRecoveryProfile::Late,
    }
}

/// A shared hit command can reach vehicles of different driving generations.
/// Only the special bombs have a separate late-generation gate. Their recovery
/// may be implicit (no independent duration row).
pub fn landing_boost(item: u32, authored_ms: Option<u32>) -> Option<(u32, RecoveryGrades)> {
    use RecoveryProfile::*;
    let threshold = |profiles: &[RecoveryProfile]| {
        profiles
            .iter()
            .position(|p| p.accepts_hit(item, false))
            .map(|i| i as u8)
    };
    let late = threshold(&[RecoveryV3, RecoveryV3Extended, RecoveryV3More])?;
    if matches!(item, 13 | 27 | 34) {
        Some((
            authored_ms.unwrap_or(0),
            RecoveryGrades {
                early: threshold(&[RecoveryV1, RecoveryV1Extended]),
                mid: threshold(&[RecoveryV2, RecoveryV2Extended]),
                late: Some(late),
            },
        ))
    } else {
        Some((authored_ms?, RecoveryGrades::uniform(late)))
    }
}

#[test]
fn landing_boost_preserves_duration_and_vehicle_gates() {
    assert_eq!(landing_boost(7, None), None);
    assert_eq!(
        landing_boost(7, Some(850)),
        Some((850, RecoveryGrades::uniform(0)))
    );
    assert_eq!(
        landing_boost(37, Some(600)),
        Some((600, RecoveryGrades::uniform(1)))
    );
    assert_eq!(landing_boost(8, Some(600)), None);
    for (id, mid) in [(13, None), (27, Some(1)), (34, None)] {
        let grades = RecoveryGrades {
            early: Some(1),
            mid,
            late: Some(2),
        };
        assert_eq!(landing_boost(id, None), Some((0, grades)));
        assert_eq!(landing_boost(id, Some(900)), Some((900, grades)));
    }
}

#[test]
fn hit_recovery_profile_prefers_the_label_over_the_vehicle_fallback() {
    use HitRecoveryProfile::*;
    assert_eq!(hit_recovery_profile(None, true, true), EarlyExtended);
    assert_eq!(hit_recovery_profile(None, true, false), Early);
    assert_eq!(hit_recovery_profile(None, false, true), Late);
    assert_eq!(hit_recovery_profile(Some("recovery-v2"), true, true), Mid);
}

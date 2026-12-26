//! Vehicle recovery profile selection and per-item landing boost thresholds.
//! The driver owns the live input and landing windows.
use openkart_simulation::race_driver::{HitRecoveryProfile, RecoveryGrades};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RecoveryProfile {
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

const MORE_HITS: [u32; 6] = [13, 27, 34, 118, 119, 121];

impl RecoveryProfile {
    /// Decode semantic, parameter-mapping, and era-compatible recovery profile labels.
    fn from_label(value: &str) -> Option<Self> {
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

    fn accepts_hit(self, item: u32) -> bool {
        if matches!(item, 4 | 9 | 37) {
            return self.extended();
        }
        if matches!(self, Self::RecoveryV1 | Self::RecoveryV1Extended) {
            // Waterwork-class hits require the extended profile; item identifiers
            // follow the documented item table.
            return matches!(item, 7 | 17 | 32 | 33 | 45)
                || (self == Self::RecoveryV1Extended
                    && matches!(item, 13 | 19 | 21 | 22 | 27 | 28 | 29 | 34 | 35));
        }
        let later_recovery = matches!(
            self,
            Self::RecoveryV3 | Self::RecoveryV3Extended | Self::RecoveryV3More
        );
        [7, 17, 32, 33, 45].contains(&item)
            || (later_recovery && item == 29)
            || (self == Self::RecoveryV2Extended && item == 27)
            || (self == Self::RecoveryV3More && MORE_HITS.contains(&item))
    }

    fn extended(self) -> bool {
        matches!(
            self,
            Self::RecoveryV1Extended
                | Self::RecoveryV2Extended
                | Self::RecoveryV3Extended
                | Self::RecoveryV3More
        )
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
/// Special bombs and fly variants have generation-specific gates. Only the bombs
/// allow an implicit zero duration when the recovery row is missing.
pub fn landing_boost(item: u32, authored_ms: Option<u32>) -> Option<(u32, RecoveryGrades)> {
    use RecoveryProfile::*;
    let threshold = |profiles: &[RecoveryProfile]| {
        profiles
            .iter()
            .position(|p| p.accepts_hit(item))
            .map(|i| i as u8)
    };
    let late = threshold(&[RecoveryV3, RecoveryV3Extended, RecoveryV3More])?;
    if MORE_HITS.contains(&item) {
        Some((
            match item {
                13 | 27 | 34 => authored_ms.unwrap_or(0),
                _ => authored_ms?,
            },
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

#[test]
fn water_hits_and_special_bombs_keep_their_vehicle_thresholds() {
    use RecoveryProfile::*;
    for profile in [
        Classic,
        RecoveryV1,
        RecoveryV1Extended,
        RecoveryV2,
        RecoveryV2Extended,
        RecoveryV3,
        RecoveryV3Extended,
        RecoveryV3More,
    ] {
        assert!(profile.accepts_hit(7));
        let extended = matches!(
            profile,
            RecoveryV1Extended | RecoveryV2Extended | RecoveryV3Extended | RecoveryV3More
        );
        for item in [4, 9, 37] {
            assert_eq!(
                profile.accepts_hit(item),
                extended,
                "{profile:?} item {item}"
            );
        }
    }
    for item in [13, 27] {
        assert!(!RecoveryV1.accepts_hit(item));
        assert!(RecoveryV1Extended.accepts_hit(item));
    }
}

#[test]
fn mapped_vehicle_grades_select_the_driver_recovery_profile() {
    use HitRecoveryProfile::*;
    use RecoveryProfile::*;
    for grade in 0..=9 {
        for (extension, more) in [(false, false), (true, false), (false, true)] {
            let input = serde_json::json!({
                "parameters": {
                    "mass":100., "useTransformBooster":0., "motorcycleType":0.,
                    "useExtendedAfterBooster": u8::from(extension),
                    "useExtendedAfterBoosterMore":u8::from(more),
                    "draftTick":2000., "draftMulAccelFactor":1.02, "teamBoosterTime":3000.
                },
                "presentation":{"autoChargeLowSpeed":0., "driftGaugeReset":false, "wheelPosition":0.8},
                "engineGrade":7., "resourceVersion":"p3553", "drivingGrade":grade
            });
            let mapping = openkart_resources::parameters::apply("kartMapping", &input).unwrap();
            let label = mapping["itemRecoveryProfile"].as_str();
            let profile = match grade {
                4 | 5 if extension => Some(RecoveryV1Extended),
                4 | 5 => Some(RecoveryV1),
                6 | 7 if extension => Some(RecoveryV2Extended),
                6 | 7 => Some(RecoveryV2),
                8 | 9 if more => Some(RecoveryV3More),
                8 | 9 if extension => Some(RecoveryV3Extended),
                8 | 9 => Some(RecoveryV3),
                _ => None,
            };
            assert_eq!(
                label.map(|v| RecoveryProfile::from_label(v).unwrap()),
                profile,
                "grade {grade}"
            );
            let expected = match grade {
                4 | 5 if extension => EarlyExtended,
                4 | 5 => Early,
                6 | 7 if extension => MidExtended,
                6 | 7 => Mid,
                _ => Late,
            };
            assert_eq!(
                hit_recovery_profile(label, false, extension),
                expected,
                "grade {grade} {label:?}"
            );
        }
    }
}

#[test]
fn fly_variants_require_the_late_more_grade_on_the_actual_hit() {
    use super::Item::*;
    let grades = RecoveryGrades {
        early: None,
        mid: None,
        late: Some(2),
    };
    for (item, id) in [
        (SnowWaterFly, 118),
        (InfectedWaterFly, 119),
        (WaterbombFly, 121),
    ] {
        assert_eq!(item.hit_id(), id);
        assert_eq!(landing_boost(id, None), None, "hit {id}");
        for life in [0, 2000] {
            assert_eq!(landing_boost(id, Some(life)), Some((life, grades)));
        }
    }
    assert_eq!(landing_boost(120, Some(2000)), None);
}

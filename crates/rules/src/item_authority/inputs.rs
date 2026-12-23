//! Input edges, escape counters and after-hit landing windows belong to Rust.
use openkart_simulation::race_driver::WaterEscape;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RecoveryProfile {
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
    pub(super) fn from_label(value: &str) -> Option<Self> {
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

    pub(super) fn tracks_hit_input(self) -> bool {
        self != Self::Legacy
    }

    pub(super) fn accepts_hit(self, item: u32, on_map: bool) -> bool {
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

    fn extension_ms(self) -> f64 {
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

impl<'de> Deserialize<'de> for RecoveryProfile {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::from_label(&value).ok_or_else(|| {
            serde::de::Error::unknown_variant(
                &value,
                &[
                    "legacy",
                    "classic",
                    "recovery-v1",
                    "recovery-v1-extended",
                    "recovery-v2",
                    "recovery-v2-extended",
                    "recovery-v3",
                    "recovery-v3-extended",
                    "recovery-v3-more",
                ],
            )
        })
    }
}

#[derive(Default)]
pub(super) struct Recovery(openkart_simulation::race_driver::Recovery);
impl Recovery {
    pub fn start(&mut self, at: f64, life: f64, input_from: f64) {
        self.0.start(at, life, input_from);
    }
    pub fn forward(&mut self, time: f64) {
        self.0.forward(time);
    }
    pub fn update(&mut self, time: f64, grounded: bool, profile: RecoveryProfile) -> bool {
        let consume = !matches!(profile, RecoveryProfile::Legacy | RecoveryProfile::Classic);
        self.0
            .update(time, grounded, profile.extension_ms(), consume)
    }
}
struct Stroke {
    rule: WaterEscape,
    item: u32,
    event: u32,
    at: f64,
    life: f64,
    count: u32,
    map: Option<u32>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EscapeCandidate {
    item: u32,
    event_id: u32,
    strokes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    map_item: Option<u32>,
}

#[derive(Default)]
pub(super) struct Inputs {
    pub recovery: Recovery,
    strokes: Vec<Stroke>,
}
impl Inputs {
    pub fn begin(
        &mut self,
        item: u32,
        event: u32,
        at: f64,
        life: f64,
        map: Option<u32>,
        phase: &str,
    ) {
        self.remove(event);
        let Some(rule) = WaterEscape::for_item(item) else {
            return;
        };
        if life > 0. && !["EscapeAffect", "Affect"].contains(&phase) {
            self.strokes.push(Stroke {
                rule,
                item,
                event,
                at,
                life,
                count: 0,
                map,
            });
        }
    }
    pub fn remove(&mut self, event: u32) {
        self.strokes.retain(|row| row.event != event);
    }
    pub fn edge(&mut self, action: u32, down: bool, time: f64) {
        if !down {
            return;
        }
        if action == 2 {
            self.recovery.forward(time);
        }
        if action == 0 || action == 1 {
            for row in &mut self.strokes {
                row.count = (row.count + 1).min(row.rule.presses());
            }
        }
    }
    pub fn candidate(&mut self, time: f64) -> Option<EscapeCandidate> {
        self.strokes.retain(|row| time < row.at + row.life);
        self.strokes
            .iter()
            .find(|row| {
                row.count >= row.rule.presses()
                    && time >= row.at + f64::from(row.rule.delay_ms(row.life as u32))
            })
            .map(|row| EscapeCandidate {
                item: row.item,
                event_id: row.event,
                strokes: row.count,
                map_item: row.map,
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn escape_uses_down_edges_threshold_delay_and_instance() {
        let mut v = Inputs::default();
        v.begin(4, 10, 10000., 2000., None, "");
        for _ in 0..7 {
            v.edge(0, false, 10100.);
        }
        assert!(v.candidate(11000.).is_none());
        for _ in 0..6 {
            v.edge(0, true, 10100.);
        }
        assert!(v.candidate(11000.).is_none());
        v.edge(1, true, 10101.);
        assert!(v.candidate(10999.).is_none());
        assert_eq!(
            json!(v.candidate(11000.)),
            json!({"item":4,"eventId":10,"strokes":7})
        );
        v.remove(10);
        v.begin(20, 11, 10000., 2000., Some(3), "");
        for _ in 0..11 {
            v.edge(1, true, 10100.);
        }
        assert!(v.candidate(11249.).is_none());
        assert_eq!(v.candidate(11250.).unwrap().map_item, Some(3));
        assert!(v.candidate(12000.).is_none());
        v.begin(37, 12, 13000., 2000., Some(4), "EscapeAffect");
        assert!(v.strokes.is_empty());
    }
    #[test]
    fn fly_payload_escape_is_distinct_from_the_carrier() {
        for (item, presses, delay) in [(120, 7, 500), (121, 11, 750)] {
            let mut inputs = Inputs::default();
            inputs.begin(item, 42, 1000., 1000., None, "");
            let earliest = 1000. + f64::from(delay);
            for i in 1..presses {
                inputs.edge(i % 2, true, 1000. + f64::from(i));
            }
            assert!(inputs.candidate(earliest - 1.).is_none());
            inputs.edge(0, true, earliest - 1.);
            assert!(inputs.candidate(earliest - 1.).is_none());
            let candidate = inputs.candidate(earliest).unwrap();
            assert_eq!((candidate.item, candidate.strokes), (item, presses));
            assert!(inputs.candidate(2000.).is_none());
        }
    }
    #[test]
    fn recovery_preserves_inclusive_key_window_and_refreshes_until_land_plus_500() {
        let profile = RecoveryProfile::Legacy;
        for (offset, allowed) in [(-251., false), (-250., true), (100., true), (101., false)] {
            let mut v = Recovery::default();
            v.start(10000., 3000., 10000.);
            if offset < 0. {
                v.forward(11000. + offset);
            }
            assert_eq!(v.update(11000., true, profile), offset < 0. && allowed);
            if offset >= 0. {
                v.forward(11000. + offset);
            }
            assert_eq!(v.update(11101., true, profile), allowed);
            assert_eq!(v.update(11500., true, profile), allowed);
            assert!(!v.update(11501., true, profile));
        }
        let mut v = Recovery::default();
        v.start(10000., 0., 10000.);
        assert!(!v.update(11000., false, profile));
        v.forward(11000.);
        assert!(v.update(11000., true, profile));
        assert!(v.update(11500., true, profile));
        assert!(!v.update(11501., true, profile));
    }

    #[test]
    fn extended_recovery_accepts_both_inclusive_key_edges_once() {
        for profile in [
            RecoveryProfile::RecoveryV1Extended,
            RecoveryProfile::RecoveryV2Extended,
            RecoveryProfile::RecoveryV3More,
        ] {
            for (offset, accepted) in [
                (-2251., false),
                (-2250., true),
                (2100., true),
                (2101., false),
            ] {
                let mut recovery = Recovery::default();
                recovery.start(12000., 0., 9000.);
                let at = 12000. + offset;
                if offset < 0. {
                    recovery.forward(at);
                }
                assert_eq!(
                    recovery.update(12000., true, profile),
                    offset < 0. && accepted
                );
                if offset > 0. {
                    recovery.forward(at);
                    assert_eq!(recovery.update(at, true, profile), accepted);
                }
                assert!(!recovery.update(14501., true, profile));
            }
        }
    }

    #[test]
    fn standard_water_hits_require_vehicle_recovery_across_profiles() {
        use RecoveryProfile::*;
        for (profile, enabled) in [
            (Classic, false),
            (RecoveryV1, false),
            (RecoveryV1Extended, true),
            (RecoveryV2, false),
            (RecoveryV2Extended, true),
            (RecoveryV3, false),
            (RecoveryV3Extended, true),
            (RecoveryV3More, true),
        ] {
            assert!(profile.accepts_hit(7, false));
            assert_eq!(profile.accepts_hit(37, false), enabled);
            for id in [4, 9] {
                assert_eq!(profile.accepts_hit(id, false), enabled);
                assert!(!profile.accepts_hit(id, true));
            }
        }
    }

    #[test]
    fn waterwork_recovery_requires_extension_with_ordinary_hits_unchanged() {
        for profile in [
            RecoveryProfile::RecoveryV1,
            RecoveryProfile::RecoveryV1Extended,
        ] {
            let extended = profile == RecoveryProfile::RecoveryV1Extended;
            assert!(profile.accepts_hit(7, false));
            assert!(profile.accepts_hit(17, true));
            assert_eq!(profile.accepts_hit(13, false), extended);
            assert_eq!(profile.accepts_hit(27, false), extended);
            assert_eq!(profile.accepts_hit(37, true), extended);
            assert!(!profile.accepts_hit(8, true));

            let mut recovery = Recovery::default();
            recovery.start(10000., 0., 9000.);
            recovery.forward(10000.);
            assert!(recovery.update(11000., true, profile) == extended);
            recovery.forward(11001.);
            assert!(recovery.update(11001., true, profile) != extended);
            assert!(!recovery.update(11002., true, profile));
        }
    }

    #[test]
    fn recovery_profiles_accept_semantic_labels() {
        let decode = |label: &str| -> RecoveryProfile {
            serde_json::from_value(serde_json::Value::String(label.into())).unwrap()
        };
        assert_eq!(decode("legacy"), RecoveryProfile::Legacy);
        assert_eq!(decode("classic"), RecoveryProfile::Classic);
        assert_eq!(decode("recovery-v1"), RecoveryProfile::RecoveryV1);
        assert_eq!(
            decode("recovery-v1-extended"),
            RecoveryProfile::RecoveryV1Extended
        );
        assert_eq!(decode("recovery-v2"), RecoveryProfile::RecoveryV2);
        assert_eq!(
            decode("recovery-v2-extended"),
            RecoveryProfile::RecoveryV2Extended
        );
        assert_eq!(decode("recovery-v3"), RecoveryProfile::RecoveryV3);
        assert_eq!(
            decode("recovery-v3-extended"),
            RecoveryProfile::RecoveryV3Extended
        );
        assert_eq!(decode("recovery-v3-more"), RecoveryProfile::RecoveryV3More);
        // Parameter-mapping producer labels & era-compatible aliases round-trip cleanly.
        assert_eq!(decode("p872"), RecoveryProfile::Classic);
        assert_eq!(decode("early"), RecoveryProfile::RecoveryV1);
        assert_eq!(decode("p1616"), RecoveryProfile::RecoveryV1);
        assert_eq!(decode("early-extended"), RecoveryProfile::RecoveryV1Extended);
        assert_eq!(decode("p1616-extended"), RecoveryProfile::RecoveryV1Extended);
        assert_eq!(decode("mid"), RecoveryProfile::RecoveryV2);
        assert_eq!(decode("p2626"), RecoveryProfile::RecoveryV2);
        assert_eq!(decode("mid-extended"), RecoveryProfile::RecoveryV2Extended);
        assert_eq!(decode("p2626-extended"), RecoveryProfile::RecoveryV2Extended);
        assert_eq!(decode("late"), RecoveryProfile::RecoveryV3);
        assert_eq!(decode("p3563"), RecoveryProfile::RecoveryV3);
        assert_eq!(decode("late-extended"), RecoveryProfile::RecoveryV3Extended);
        assert_eq!(decode("p3563-extended"), RecoveryProfile::RecoveryV3Extended);
        assert_eq!(decode("late-more"), RecoveryProfile::RecoveryV3More);
        assert_eq!(decode("p3563-more"), RecoveryProfile::RecoveryV3More);
    }

    #[test]
    fn producer_kart_mapping_recovery_labels_round_trip_for_every_driving_grade() {
        let mapped = |driving_grade: Option<f64>, extended: bool, more: bool, resource: &str, engine_grade: f64| {
            let input = serde_json::json!({
                "parameters": {
                    "mass": 100.0,
                    "useTransformBooster": 0.0,
                    "motorcycleType": 0.0,
                    "useExtendedAfterBooster": if extended { 1.0 } else { 0.0 },
                    "useExtendedAfterBoosterMore": if more { 1.0 } else { 0.0 },
                    "draftTick": 2000.0,
                    "draftMulAccelFactor": 1.02,
                    "teamBoosterTime": 3000.0
                },
                "presentation": {
                    "autoChargeLowSpeed": 0.0,
                    "driftGaugeReset": false,
                    "wheelPosition": 0.8
                },
                "engineGrade": engine_grade,
                "resourceVersion": resource,
                "drivingGrade": driving_grade.unwrap_or(7.0)
            });
            openkart_resources::parameters::apply("kartMapping", &input).unwrap()
        };
        for grade in 0..=9 {
            let g = grade as f64;
            let out = mapped(Some(g), false, false, "p3553", 7.0);
            let label = out["itemRecoveryProfile"].as_str();
            let expected = match grade {
                4 | 5 => Some(RecoveryProfile::RecoveryV1),
                6 | 7 => Some(RecoveryProfile::RecoveryV2),
                8 | 9 => Some(RecoveryProfile::RecoveryV3),
                _ => None,
            };
            match (label, expected) {
                (Some(label), Some(expected)) => {
                    let decoded: RecoveryProfile = serde_json::from_value(serde_json::Value::String(label.into())).unwrap();
                    assert_eq!(decoded, expected, "grade {grade} label {label}");
                }
                (None, None) => {}
                _ => panic!("grade {grade} label {:?} expected {:?}", label, expected),
            }
        }
        // Extended and more recovery producers also round-trip into the consumer.
        for (driving_grade, extended, more, resource, expected) in [
            (4.0, true, false, "p3553", RecoveryProfile::RecoveryV1Extended),
            (6.0, true, false, "p3553", RecoveryProfile::RecoveryV2Extended),
            (8.0, true, false, "p3553", RecoveryProfile::RecoveryV3Extended),
            (8.0, false, true, "p3553", RecoveryProfile::RecoveryV3More),
        ] {
            let out = mapped(Some(driving_grade), extended, more, resource, 7.0);
            let label = out["itemRecoveryProfile"].as_str().unwrap();
            let decoded: RecoveryProfile =
                serde_json::from_value(serde_json::Value::String(label.into())).unwrap();
            assert_eq!(decoded, expected, "grade {driving_grade} label {label}");
        }
        // Input profile producer values stay aligned with the host consumer.
        for (grade, expected) in [
            (0.0, "default"),
            (1.0, "default"),
            (2.0, "default"),
            (3.0, "p1141"),
            (4.0, "p1141-later"),
            (7.0, "p1141-later"),
            (9.0, "p1141-later"),
        ] {
            let out = mapped(Some(grade), false, false, "p3553", 7.0);
            assert_eq!(out["inputProfile"], serde_json::json!(expected), "grade {grade}");
        }
    }
}

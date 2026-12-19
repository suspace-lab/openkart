//! Scalar lens policy shared by the native driving camera and offline tests.

use crate::f;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrivingLens {
    Classic,
    Standard,
    Wide,
    Adaptive,
}

impl DrivingLens {
    pub fn from_code(code: f64) -> Option<Self> {
        match code {
            0. => Some(Self::Classic),
            1. => Some(Self::Standard),
            2. => Some(Self::Wide),
            3. => Some(Self::Adaptive),
            _ => None,
        }
    }

    pub fn targets(self, aspect: f64, adaptive: bool) -> [f64; 4] {
        if self != Self::Adaptive && !adaptive {
            return [75., 110., 125., 130.];
        }
        let ratio = f(1. / aspect.max(4. / 3.));
        let half = 0.00872664_f32 as f64;
        [59.840443_f32, 93.93292, 110.47179, 116.25797].map(|vertical| {
            let vertical = vertical as f64;
            let tangent = f(f(vertical * half).tan());
            f(f(f(tangent / ratio).atan()) / half)
        })
    }

    pub fn advance(self, current: f64, targets: [f64; 4], frame: LensFrame) -> f64 {
        let state = frame.physics_state;
        let classic = self == Self::Classic;
        let active = if classic {
            (1..=4).contains(&state)
        } else {
            (1..=11).contains(&state) || frame.action_8
        };

        let [base, boost, rail_boost, surface_boost] = targets;
        let (target, duration) = if matches!(frame.motion_mode, 2 | 3) {
            if active {
                (rail_boost, 900.)
            } else {
                (boost, 500.)
            }
        } else if active {
            // Classic waits only for regular/team boost while a transform is
            // entering; Standard also waits in the overlapping states 3..9.
            let waits = frame.transform_entering
                && match self {
                    Self::Classic => matches!(state, 3 | 4),
                    Self::Standard => (3..=9).contains(&state),
                    Self::Wide | Self::Adaptive => false,
                };
            (if waits { base } else { boost }, 1000.)
        } else if (13..=16).contains(&state) {
            (surface_boost, 300.)
        } else {
            (base, 1500.)
        };
        // Round the delta fraction, both interpolated products and their sum
        // independently before publishing the field of view.
        let fraction = f(f(frame.delta_ms as f64) / duration).min(1.);
        f(f(f(1. - fraction) * current) + f(target * fraction))
    }
}

#[derive(Clone, Copy, Default)]
pub struct LensFrame {
    pub delta_ms: u32,
    pub motion_mode: u32,
    pub physics_state: u32,
    pub action_8: bool,
    pub transform_entering: bool,
}

/// Keep interpolation progress when the display changes its target angles.
pub fn rebase_lens(current: f64, previous: [f64; 4], targets: [f64; 4]) -> f64 {
    let mut slot = 0;
    while slot < 2 && current > previous[slot + 1] {
        slot += 1;
    }
    let ratio = (current - previous[slot]) / (previous[slot + 1] - previous[slot]);
    f(targets[slot] + ratio * (targets[slot + 1] - targets[slot]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_lens_matches_original_transform_and_rail_vectors() {
        let data: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/classic-lens-vectors.json"))
                .unwrap();
        let lens = DrivingLens::Classic;
        let targets = lens.targets(4. / 3., false);
        let ticks: Vec<u32> = data["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tick| tick.as_u64().unwrap() as u32)
            .collect();
        for sample in data["cases"].as_array().unwrap() {
            let mut value = targets[0];
            let mut previous = ticks[0];
            for (index, row) in sample["frames"].as_array().unwrap().iter().enumerate() {
                let tick = ticks[index];
                if index > 0 {
                    value = lens.advance(
                        value,
                        targets,
                        LensFrame {
                            delta_ms: tick.wrapping_sub(previous),
                            motion_mode: sample["motionMode"].as_u64().unwrap() as u32,
                            physics_state: sample["webState"].as_u64().unwrap() as u32,
                            transform_entering: sample["animationSlot"].as_u64() == Some(1),
                            ..Default::default()
                        },
                    );
                }
                previous = tick;
                let expected = row["fov"].as_f64().unwrap();
                assert!((value - expected).abs() < 0.00004, "{sample:?}");
            }
        }
    }

    const RESOLUTIONS: [(u32, u32); 5] = [
        (800, 600),
        (1024, 768),
        (1280, 720),
        (1600, 900),
        (1920, 1080),
    ];
    const LENSES: [(&str, DrivingLens); 5] = [
        ("classic", DrivingLens::Classic),
        ("classic-hd", DrivingLens::Classic),
        ("standard", DrivingLens::Standard),
        ("wide", DrivingLens::Wide),
        ("adaptive", DrivingLens::Adaptive),
    ];
    const FIXED: [f64; 4] = [75., 110., 125., 130.];

    fn expected_targets(lens: DrivingLens, aspect: f64, adaptive: bool) -> [f64; 4] {
        if lens != DrivingLens::Adaptive && !adaptive {
            return FIXED;
        }
        let clamped = aspect.max(4. / 3.);
        let ratio = f(1. / clamped);
        let half = 0.00872664_f32 as f64;
        [59.840443_f32, 93.93292, 110.47179, 116.25797].map(|vertical| {
            let vertical = vertical as f64;
            let tangent = f(f(vertical * half).tan());
            f(f(f(tangent / ratio).atan()) / half)
        })
    }

    fn frame(
        delta_ms: u32,
        motion_mode: u32,
        physics_state: u32,
        action_8: bool,
        transform_entering: bool,
    ) -> LensFrame {
        LensFrame {
            delta_ms,
            motion_mode,
            physics_state,
            action_8,
            transform_entering,
        }
    }

    fn interp(current: f64, target: f64, delta_ms: u32, duration: f64) -> f64 {
        let fraction = f(f(delta_ms as f64) / duration).min(1.);
        f(f(f(1. - fraction) * current) + f(target * fraction))
    }

    #[test]
    fn profile_targets_cover_declared_resolutions_aspect_rules_and_adaptive_fov() {
        let four_three = expected_targets(DrivingLens::Adaptive, 4. / 3., false);
        let wide = expected_targets(DrivingLens::Adaptive, 16. / 9., false);
        // 4:3 targets start near 75° and 16:9 targets near 91.31° across the
        // active/alternate/boost table.
        assert!((four_three[0] - 75.00001525878906).abs() < 1e-9);
        assert!((four_three[1] - 110.00001525878906).abs() < 1e-9);
        assert!((four_three[2] - 125.00001525878906).abs() < 1e-9);
        assert!((four_three[3] - 130.00003051757812).abs() < 1e-9);
        assert!((wide[0] - 91.30853271484375).abs() < 1e-9);
        assert!((wide[1] - 124.58710479736328).abs() < 1e-9);
        assert!((wide[2] - 137.34617614746094).abs() < 1e-9);
        assert!((wide[3] - 141.44744873046875).abs() < 1e-9);
        // Aspect clamp below 4:3 keeps the 4:3 target.
        for aspect in [1., 3. / 4., 0.5] {
            assert_eq!(
                DrivingLens::Adaptive.targets(aspect, false),
                DrivingLens::Adaptive.targets(4. / 3., false),
                "clamped aspect {aspect}"
            );
            for lens in [
                DrivingLens::Classic,
                DrivingLens::Standard,
                DrivingLens::Wide,
            ] {
                assert_eq!(
                    lens.targets(aspect, true),
                    DrivingLens::Adaptive.targets(aspect, true)
                );
            }
        }
        // Same aspect across declared resolutions gives identical targets.
        for (name, lens) in LENSES {
            for adaptive in [false, true] {
                let mut by_aspect: [Option<[f64; 4]>; 2] = [None, None];
                for (width, height) in RESOLUTIONS {
                    let aspect = width as f64 / height as f64;
                    let targets = lens.targets(aspect, adaptive);
                    assert_eq!(
                        targets,
                        expected_targets(lens, aspect, adaptive),
                        "{name}/{width}x{height}/adaptive={adaptive}"
                    );
                    let slot = usize::from(aspect > 4. / 3.);
                    if let Some(previous) = by_aspect[slot] {
                        assert_eq!(
                            targets, previous,
                            "{name}: same aspect must hold across sizes"
                        );
                    } else {
                        by_aspect[slot] = Some(targets);
                    }
                    // Non-Adaptive, non-adaptive keeps the fixed horizontal targets.
                    if lens != DrivingLens::Adaptive && !adaptive {
                        assert_eq!(targets, FIXED, "{name} fixed lens");
                    }
                }
            }
        }
        assert_eq!(DrivingLens::from_code(0.), Some(DrivingLens::Classic));
        assert_eq!(DrivingLens::from_code(1.), Some(DrivingLens::Standard));
        assert_eq!(DrivingLens::from_code(2.), Some(DrivingLens::Wide));
        assert_eq!(DrivingLens::from_code(3.), Some(DrivingLens::Adaptive));
        for code in [-1., 4., 0.5, f64::NAN] {
            assert_eq!(DrivingLens::from_code(code), None);
        }
    }

    #[test]
    fn camera_state_matrix_matches_documented_targets_durations_and_transform_wait() {
        for (name, lens) in LENSES {
            for (width, height) in RESOLUTIONS {
                let aspect = width as f64 / height as f64;
                let t = lens.targets(aspect, false);
                let [base, active, alt_active, boost] = t;
                let start = lens.targets(16. / 9., true);
                // Normal drive / recovery, normal boost and team boost (state 4).
                assert_eq!(
                    lens.advance(base, t, frame(1500, 0, 0, false, false)),
                    base,
                    "{name}/{width}x{height} drive"
                );
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 1, false, false)),
                    active,
                    "{name}/{width}x{height} state1"
                );
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 3, false, false)),
                    active,
                    "{name} state3"
                );
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 4, false, false)),
                    active,
                    "{name} team boost"
                );
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 5, false, false)),
                    if lens == DrivingLens::Classic {
                        base
                    } else {
                        active
                    },
                    "{name} state5"
                );
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 11, false, false)),
                    if lens == DrivingLens::Classic {
                        base
                    } else {
                        active
                    },
                    "{name} state11"
                );
                assert_eq!(
                    lens.advance(base, t, frame(300, 0, 13, false, false)),
                    boost,
                    "{name} surface boost 13"
                );
                assert_eq!(
                    lens.advance(base, t, frame(300, 0, 16, false, false)),
                    boost,
                    "{name} surface boost 16"
                );
                assert_eq!(
                    lens.advance(base, t, frame(1500, 0, 18, false, false)),
                    base,
                    "{name} countdown state18"
                );
                // Halfway interpolation order / durations 1000, 1500, 300, 900, 500.
                assert_eq!(
                    lens.advance(base, t, frame(500, 0, 3, false, false)),
                    interp(base, active, 500, 1000.),
                    "{name} boost interpolation"
                );
                assert_eq!(
                    lens.advance(active, t, frame(750, 0, 0, false, false)),
                    interp(active, base, 750, 1500.),
                    "{name} recovery interpolation"
                );
                assert_eq!(
                    lens.advance(base, t, frame(150, 0, 13, false, false)),
                    interp(base, boost, 150, 300.),
                    "{name} surface boost interpolation"
                );
                // Rail modes 2/3 choose altActive with 900ms when active, else active 110 with 500ms.
                for motion_mode in [2, 3] {
                    assert_eq!(
                        lens.advance(base, t, frame(450, motion_mode, 3, false, false)),
                        interp(base, alt_active, 450, 900.),
                        "{name} rail active"
                    );
                    assert_eq!(
                        lens.advance(base, t, frame(250, motion_mode, 0, false, false)),
                        interp(base, active, 250, 500.),
                        "{name} rail inactive"
                    );
                }
                // action8 is ignored by the classic lens and active for later lenses.
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 0, true, false)),
                    if lens == DrivingLens::Classic {
                        base
                    } else {
                        active
                    },
                    "{name} action8"
                );
                assert_eq!(
                    lens.advance(base, t, frame(900, 2, 0, true, false)),
                    if lens == DrivingLens::Classic {
                        interp(base, active, 900, 500.)
                    } else {
                        interp(base, alt_active, 900, 900.)
                    },
                    "{name} rail action8"
                );
                // Standard waits for entering transforms in states 3..9, classic only
                // in states 3 and 4, and the wide/adaptive lenses never wait.
                for state in [3, 4, 7, 9] {
                    let waits = match lens {
                        DrivingLens::Classic => state == 3 || state == 4,
                        DrivingLens::Standard => (3..=9).contains(&state),
                        DrivingLens::Wide | DrivingLens::Adaptive => false,
                    };
                    assert_eq!(
                        lens.advance(base, t, frame(1000, 0, state, false, true)),
                        if waits || lens == DrivingLens::Classic {
                            base
                        } else {
                            active
                        },
                        "{name} transform state {state}"
                    );
                }
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 1, false, true)),
                    active,
                    "{name} transform state1"
                );
                assert_eq!(
                    lens.advance(base, t, frame(1000, 0, 10, false, true)),
                    if lens == DrivingLens::Classic {
                        base
                    } else {
                        active
                    },
                    "{name} transform state10"
                );
                // Adaptive FOV uses the same aspect-derived target table for every profile.
                assert_eq!(
                    lens.advance(start[0], start, frame(1000, 0, 3, false, false)),
                    start[1],
                    "{name} adaptive target"
                );
            }
        }
    }

    #[test]
    fn rebase_lens_preserves_progress_and_clamps_boundaries_between_adjacent_targets() {
        let previous = DrivingLens::Adaptive.targets(4. / 3., false);
        let targets = DrivingLens::Adaptive.targets(16. / 9., false);
        for current in [
            previous[0],
            previous[0] + (previous[1] - previous[0]) * 0.5,
            previous[1],
            previous[1] + (previous[2] - previous[1]) * 0.25,
            previous[2],
            previous[2] + (previous[3] - previous[2]) * 0.75,
            previous[3],
        ] {
            let mut slot = 0;
            while slot < 2 && current > previous[slot + 1] {
                slot += 1;
            }
            let ratio = (current - previous[slot]) / (previous[slot + 1] - previous[slot]);
            let expected = f(targets[slot] + ratio * (targets[slot + 1] - targets[slot]));
            assert_eq!(
                rebase_lens(current, previous, targets),
                expected,
                "current {current}"
            );
            // Rebasing back through the same targets restores the exact original value.
            let restored = rebase_lens(expected, targets, previous);
            assert!(
                (restored - current).abs() < 5e-5,
                "roundtrip {current} -> {restored}"
            );
        }
        // Fixed-target profiles only rebase when adaptive/aspect changes the table.
        let fixed = [75., 110., 125., 130.];
        assert_eq!(rebase_lens(80., fixed, fixed), 80.);
    }

    #[test]
    fn enter_complete_and_exit_preserve_each_profile_delay() {
        for lens in [
            DrivingLens::Classic,
            DrivingLens::Standard,
            DrivingLens::Wide,
            DrivingLens::Adaptive,
        ] {
            let targets = lens.targets(4. / 3., false);
            let entering = LensFrame {
                delta_ms: 1000,
                physics_state: 3,
                transform_entering: true,
                ..Default::default()
            };
            let held = lens.advance(targets[0], targets, entering);
            let waits = matches!(lens, DrivingLens::Classic | DrivingLens::Standard);
            assert_eq!(held, targets[if waits { 0 } else { 1 }]);
            let completed = lens.advance(
                held,
                targets,
                LensFrame {
                    transform_entering: false,
                    ..entering
                },
            );
            assert_eq!(completed, targets[1]);
            let restored = lens.advance(
                completed,
                targets,
                LensFrame {
                    delta_ms: 1500,
                    ..Default::default()
                },
            );
            assert_eq!(restored, targets[0]);
        }
    }
}

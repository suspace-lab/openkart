//! Branch capability selected from the exact published f32 fog-mode word.
//! Parameters, arithmetic and fallback shader behavior remain unchanged.

/// The shader compares against these three exact f32 values. All other values
/// take its original zero-fog branch, including signed zero and NaN.
pub(super) fn mode(value: f32) -> u32 {
    if value == 1. {
        1
    } else if value == 2. {
        2
    } else if value == 3. {
        3
    } else {
        0
    }
}

/// Independent CPU-producer oracle. Production hints use the most common
/// actual published f32 mode, including per-source sky/disable decisions.
#[cfg(test)]
pub(super) fn expected(material_fog_disabled: f64, scene_fog_mode: f64) -> u32 {
    if material_fog_disabled != 0. {
        0
    } else {
        mode(scene_fog_mode as f32)
    }
}

/// The other immutable material kinds return before evaluating fog.
pub(super) fn consumes_fog(kind: u32) -> bool {
    matches!(kind, 0 | 1 | 5 | 7 | 8 | 9)
}

/// A complete expanded row is required. In particular, never classify an
/// initial material or an unvalidated/partial publication as a current draw.
pub(super) fn matches(expected_mode: u32, expanded: &[f32]) -> bool {
    expected_mode <= 3 && expanded.len() == 128 && mode(expanded[55]) == expected_mode
}

/// Draw-identity-indexed family selection. The caller stages every draw in the
/// current visible publication and calls `accept` only after its parameter-bank
/// writes succeed. Hidden slots are not read until that draw is staged again.
pub(super) struct Selection {
    accepted: Vec<usize>,
    staged: Vec<usize>,
}
impl Selection {
    pub(super) fn new(draw_count: usize) -> Self {
        Self {
            accepted: vec![0; draw_count],
            staged: vec![0; draw_count],
        }
    }
    pub(super) fn stage(&mut self, draw: usize, expected: Option<u32>, expanded: &[f32]) {
        self.staged[draw] = usize::from(expected.is_some_and(|value| matches(value, expanded)));
    }
    pub(super) fn accepted(&self, draw: usize) -> usize {
        self.accepted[draw]
    }
    pub(super) fn accept(&mut self) {
        std::mem::swap(&mut self.accepted, &mut self.staged);
    }
}

// Optimization note (world-fog-capabilities): a staged-word guard can select one
// prebuilt fog family while animated fog changes keep the generic fallback.
// Texture combination, UV controllers and colors remain uniform-driven;
// broader specialization has gain NOT_MEASURED. Preserve original f32 fog
// formulas and compare all modes, sky/disabled fog, retry/recovery, cold
// pipeline count and independent full-frame CPU/GPU before wider admission.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_mode_uses_exact_comparisons_including_nan_and_signed_zero() {
        for value in [0., -0., -1., 4., f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            assert_eq!(mode(value), 0);
        }
        for (value, expected) in [(1., 1), (2., 2), (3., 3)] {
            assert_eq!(mode(value), expected);
            assert_eq!(mode(f32::from_bits(value.to_bits() + 1)), 0);
            assert_eq!(mode(f32::from_bits(value.to_bits() - 1)), 0);
        }
    }

    #[test]
    fn expected_casts_the_mode_after_the_original_f64_disable_check() {
        let close_to_one = 0.999999999_f64;
        assert_ne!(close_to_one, 1.);
        assert_eq!(close_to_one as f32, 1.);
        assert_eq!(expected(0., close_to_one), 1);
        assert_eq!(expected(-0., 3.00000001), 3);
        assert_eq!(expected(0., 1.00001), 0);
        // A tiny nonzero f64 may become zero as f32, but the producer checks
        // disable before that cast and must still publish disabled fog.
        assert_eq!(f64::MIN_POSITIVE as f32, 0.);
        assert_eq!(expected(f64::MIN_POSITIVE, 3.), 0);
        assert_eq!(expected(-1., 3.), 0);
        assert_eq!(expected(f64::NAN, 3.), 0);
        assert_eq!(expected(0., f64::NAN), 0);
    }

    #[test]
    fn every_dynamic_mode_is_checked_against_the_complete_current_row() {
        let mut row = [0.; 128];
        for current in [3., 0., 1., 2., 3., -0., f32::NAN] {
            row[55] = current;
            for expected in 0..=3 {
                assert_eq!(matches(expected, &row), expected == mode(current));
            }
        }
        assert!(!matches(4, &row));
        assert!(!matches(u32::MAX, &row));
        assert!(!matches(0, &[]));
        assert!(!matches(0, &row[..55]));
        assert!(!matches(0, &row[..56]));
        assert!(!matches(0, &row[..127]));
        assert!(!matches(0, &[0.; 129]));
    }

    #[test]
    fn color_density_distance_and_other_controls_do_not_freeze_their_values() {
        let mut row = [0.; 128];
        row[55] = 3.;
        let original = row;
        for index in [36, 40, 41, 42, 43, 48, 49, 52, 53, 54, 56, 57, 58, 59] {
            row[index] = f32::from_bits(0x7fc00041);
            assert!(matches(3, &row));
            assert!(!matches(0, &row));
            row[index] = original[index];
        }
        assert_eq!(row, original);
    }

    #[test]
    fn only_materials_reaching_the_fog_expression_consume_a_family() {
        for kind in 0..=10 {
            assert_eq!(consumes_fog(kind), [0, 1, 5, 7, 8, 9].contains(&kind));
        }
        assert!(!consumes_fog(u32::MAX));
    }

    #[test]
    fn selection_keeps_accepted_modes_on_failure_and_tracks_draw_identity_on_retry() {
        let mut selection = Selection::new(3);
        let mut row = [0.; 128];
        row[55] = 1.;
        selection.stage(2, Some(1), &row);
        selection.stage(0, Some(1), &row);
        // A later failure does not expose either newly staged decision.
        assert_eq!((selection.accepted(0), selection.accepted(2)), (0, 0));
        // The same publication can retry without accepting the failed attempt.
        selection.stage(2, Some(1), &row);
        selection.stage(0, Some(1), &row);
        selection.accept();
        assert_eq!((selection.accepted(0), selection.accepted(2)), (1, 1));

        for current in [2., 0., f32::NAN, 1.] {
            row[55] = current;
            let old = selection.accepted(2);
            selection.stage(2, Some(1), &row);
            assert_eq!(selection.accepted(2), old);
            selection.accept();
            assert_eq!(selection.accepted(2), usize::from(current == 1.));
        }

        // Reordered visible draws use their actual IDs, never dense-slot order.
        row[55] = 1.;
        selection.stage(2, Some(1), &row);
        row[55] = 2.;
        selection.stage(0, Some(1), &row);
        selection.accept();
        assert_eq!((selection.accepted(0), selection.accepted(2)), (0, 1));
        // A formerly hidden draw is classified when it enters the publication.
        row[55] = 1.;
        selection.stage(1, Some(1), &row);
        assert_eq!(selection.accepted(1), 0);
        selection.accept();
        assert_eq!(selection.accepted(1), 1);
        // No prebuilt family or a malformed row always selects generic.
        selection.stage(1, None, &row);
        selection.stage(2, Some(1), &row[..55]);
        selection.accept();
        assert_eq!((selection.accepted(1), selection.accepted(2)), (0, 0));
    }
}

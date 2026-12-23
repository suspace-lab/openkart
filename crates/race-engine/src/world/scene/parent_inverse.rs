//! Source-owned memoization of one pure parent inverse, without scene handles.
type Matrix = [f64; 16];

#[derive(Clone, Default)]
pub(super) struct ParentInverse {
    last: Option<([u64; 16], Matrix)>,
}

impl ParentInverse {
    pub(super) fn resolve(
        &mut self,
        parent: Matrix,
        inverse: impl FnOnce(Matrix) -> Matrix,
    ) -> (Matrix, bool) {
        let finite = parent.iter().all(|value| value.is_finite());
        let key = parent.map(f64::to_bits);
        if finite {
            if let Some((previous, value)) = &self.last {
                if *previous == key {
                    return (*value, true);
                }
            }
        }
        let value = inverse(parent);
        self.last = if finite && value.iter().all(|value| value.is_finite()) {
            Some((key, value))
        } else {
            None
        };
        (value, false)
    }
}

// PARITY-LOCK(source-parent-inverse): cache only the last finite input/output
// by all original word bits, after the sky parent translation is published.
// Camera products, hierarchy, controllers and callbacks still run every time;
// nonfinite inputs/results keep the original inverse call and clear the cache.
// Other cross-source caching, approximate transforms and native SIMD have gain
// NOT_MEASURED; require signed-zero/inverse bits, moving parents/sky, rewind,
// cloning, failed-frame retries and independent image/CPU/GPU A/B first.

// PARITY-LOCK(view-local-parent-basis): rejected native52b4 shared the last
// exact finite parent/billboard basis on the stack for one view invocation.
// It hit 608/1152 requests while retaining per-source inverse history, but the
// bounded full-frame CPU P50 changed GL +4.7% / GPU backend -4.6%, with GL P95 +6.7%.
// All behavior/topology/release gates passed; neither hit rate nor GPU query
// variation proves a CPU gain. Keep original arithmetic and the source-owned
// inverse memo. See docs/PERFORMANCE.md; any retry requires exact
// IEEE/alias/hidden/rewind/failure/image and independent CPU/GPU A/B again.

#[cfg(test)]
mod tests {
    use super::super::core;
    use super::{Matrix, ParentInverse};
    const IDENTITY: Matrix = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];

    fn determinant(e: &[f64], n: usize) -> f64 {
        if n == 1 {
            return e[0];
        }
        let mut value = 0.;
        for column in 0..n {
            let mut minor = [0.; 9];
            let mut next = 0;
            for c in 0..n {
                if c == column {
                    continue;
                }
                for row in 1..n {
                    minor[next] = e[c * n + row];
                    next += 1;
                }
            }
            value += (if column % 2 == 1 { -1. } else { 1. })
                * e[column * n]
                * determinant(&minor[..next], n - 1);
        }
        value
    }

    // Independent old uncached inverse expression, preserving every original
    // accumulation and branch. The production function is passed separately.
    fn old_inverse(e: Matrix) -> Matrix {
        let det = determinant(&e, 4);
        if det == 0.0 {
            return [0.; 16];
        }
        let mut out = [0.; 16];
        for column in 0..4 {
            for row in 0..4 {
                let mut minor = [0.; 9];
                let mut next = 0;
                for c in 0..4 {
                    if c == row {
                        continue;
                    }
                    for r in 0..4 {
                        if r != column {
                            minor[next] = e[c * 4 + r];
                            next += 1;
                        }
                    }
                }
                out[column * 4 + row] =
                    (if (column + row) % 2 == 1 { -1. } else { 1. }) * determinant(&minor, 3) / det;
            }
        }
        out
    }
    fn exact(actual: Matrix, expected: Matrix) {
        assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
    }
    fn resolve(cache: &mut ParentInverse, parent: Matrix, calls: &mut usize) -> (Matrix, bool) {
        cache.resolve(parent, |matrix| {
            *calls += 1;
            core::matrix_inverse(matrix)
        })
    }

    #[test]
    fn original_inverse_bits_match_on_misses_and_repeated_finite_hits() {
        let values = [
            0.,
            -0.,
            1.,
            -1.,
            0.1,
            -0.3,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            1e-150,
            -1e150,
        ];
        let mut cases = vec![IDENTITY, [0.; 16], [-0.; 16]];
        for seed in 0..256 {
            cases.push(std::array::from_fn(|i| {
                values[(seed + i * 3) % values.len()]
            }));
        }
        let mut random = 0x9374_6db9_dfa2_815bu64;
        for _ in 0..256 {
            cases.push(std::array::from_fn(|_| {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                (random >> 11) as f64 / (1u64 << 53) as f64 * 20. - 10.
            }));
        }
        for parent in cases {
            let mut cache = ParentInverse::default();
            let mut calls = 0;
            let (first, hit) = resolve(&mut cache, parent, &mut calls);
            assert!(!hit);
            exact(first, old_inverse(parent));
            let (second, hit) = resolve(&mut cache, parent, &mut calls);
            exact(second, old_inverse(parent));
            let cacheable =
                parent.iter().all(|v| v.is_finite()) && first.iter().all(|v| v.is_finite());
            assert_eq!(hit, cacheable);
            assert_eq!(calls, if cacheable { 1 } else { 2 });
        }
    }

    #[test]
    fn every_parent_word_and_signed_zero_participate_in_the_key() {
        for index in 0..16 {
            for (base, replacement) in [
                (IDENTITY, f64::from_bits(IDENTITY[index].to_bits() ^ 1)),
                ([0.; 16], -0.),
            ] {
                let mut cache = ParentInverse::default();
                let mut calls = 0;
                resolve(&mut cache, base, &mut calls);
                let mut changed = base;
                changed[index] = replacement;
                let (value, hit) = resolve(&mut cache, changed, &mut calls);
                assert!(!hit, "word {index}");
                assert_eq!(calls, 2);
                exact(value, old_inverse(changed));
            }
        }
    }

    #[test]
    fn nonfinite_parents_and_finite_parents_with_nonfinite_inverse_never_cache() {
        let mut cases = vec![];
        for special in [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::from_bits(0x7ff8_0000_0000_0042),
            f64::from_bits(0xfff8_0000_0000_0042),
        ] {
            for index in 0..16 {
                let mut parent = IDENTITY;
                parent[index] = special;
                cases.push(parent);
            }
        }
        let mut overflowing_inverse = IDENTITY;
        overflowing_inverse[0] = f64::MIN_POSITIVE * 0.25;
        assert!(old_inverse(overflowing_inverse)
            .iter()
            .any(|v| !v.is_finite()));
        cases.push(overflowing_inverse);
        for parent in cases {
            let mut cache = ParentInverse::default();
            let mut calls = 0;
            resolve(&mut cache, IDENTITY, &mut calls);
            for _ in 0..2 {
                let mut computed = None;
                let (value, hit) = cache.resolve(parent, |matrix| {
                    calls += 1;
                    let inverse = core::matrix_inverse(matrix);
                    computed = Some(inverse);
                    inverse
                });
                assert!(!hit);
                assert!(cache.last.is_none());
                // The cache must preserve even NaN bits from this exact call.
                exact(value, computed.unwrap());
                // Independent floating-point calculations can produce different
                // NaN signs or payloads. Keep every other word bit-exact.
                for (actual, expected) in value.into_iter().zip(old_inverse(parent)) {
                    if expected.is_nan() {
                        assert!(actual.is_nan());
                    } else {
                        assert_eq!(actual.to_bits(), expected.to_bits());
                    }
                }
            }
            assert_eq!(calls, 3);
            assert!(!resolve(&mut cache, IDENTITY, &mut calls).1);
        }
    }

    #[test]
    fn rewinds_and_failed_frame_retries_depend_only_on_the_current_parent_bits() {
        let mut cache = ParentInverse::default();
        let mut calls = 0;
        let mut previous = None;
        for time in [100., 200., 200., 50., 300., 300., 100., 100.] {
            let mut parent = IDENTITY;
            parent[12] = time;
            let (value, hit) = resolve(&mut cache, parent, &mut calls);
            exact(value, old_inverse(parent));
            assert_eq!(hit, previous == Some(time));
            // A later source/controller may reject the frame. The cached pure
            // result can still be reused on an exact same-parent retry.
            assert!(resolve(&mut cache, parent, &mut calls).1);
            previous = Some(time);
        }
        assert_eq!(calls, 5);
    }

    #[test]
    fn cloned_sources_own_independent_pure_entries_without_handle_or_clock_state() {
        let mut original = ParentInverse::default();
        let mut calls = 0;
        resolve(&mut original, IDENTITY, &mut calls);
        let mut clone = original.clone();
        assert!(resolve(&mut clone, IDENTITY, &mut calls).1);
        let mut changed = IDENTITY;
        changed[13] = 5.;
        assert!(!resolve(&mut clone, changed, &mut calls).1);
        assert!(resolve(&mut original, IDENTITY, &mut calls).1);
        assert!(!resolve(&mut original, changed, &mut calls).1);
        assert_eq!(calls, 3);
    }

    #[test]
    fn sky_translation_is_keyed_after_override_and_camera_product_still_changes() {
        let mut cache = ParentInverse::default();
        let mut calls = 0;
        let mut previous = None;
        for (translation, rotation) in [(1., 1.), (1., 2.), (2., 2.), (-0., 2.), (0., 2.), (0., 3.)]
        {
            let mut camera = IDENTITY;
            camera[0] = rotation;
            camera[12] = translation;
            let mut parent = IDENTITY;
            parent[12..15].copy_from_slice(&camera[12..15]);
            let (inverse, hit) = resolve(&mut cache, parent, &mut calls);
            assert_eq!(hit, previous == Some(translation.to_bits()));
            exact(
                core::matrix_multiply(inverse, camera),
                core::matrix_multiply(old_inverse(parent), camera),
            );
            previous = Some(translation.to_bits());
        }
        assert_eq!(calls, 4);
    }
}

//! Exact packed-uniform staging shared by the GPU owner and focused contract tests.
// This is the original ordered texture/UV inheritance operation; keep its
// stack copy before the writes so aliased source/destination rows remain valid.
#[cfg(test)]
pub(super) fn inherit_texture_uniforms(uniforms: &mut [f32], source: usize, target: usize) {
    let uv: [f32; 5] = uniforms[source * 64 + 36..source * 64 + 41]
        .try_into()
        .unwrap();
    uniforms[target * 64 + 36..target * 64 + 41].copy_from_slice(&uv);
    uniforms[target * 64 + 49] = uniforms[source * 64 + 49];
}

/// Resolve all ordered texture bindings before expanding any row. A repeated
/// draw keeps its last inherited source, exactly as the original in-place
/// inheritance pass; its dense slot is assigned only on its first occurrence.
pub(super) fn prepare_dense_uniforms(
    order: &[usize],
    texture: impl Fn(usize) -> i32,
    resolved: &mut [usize],
    inherited: &mut [usize],
    slots: &mut [usize],
    draws: &mut Vec<usize>,
) -> Result<(), &'static str> {
    slots.fill(usize::MAX);
    draws.clear();
    let mut previous = None;
    for &draw in order {
        let texture = texture(draw);
        inherited[draw] = usize::MAX;
        if texture == -2 {
            let (source, texture) = previous.ok_or("Inherited texture has no preceding binding")?;
            resolved[draw] = texture;
            inherited[draw] = source;
        } else if texture >= 0 {
            resolved[draw] = texture as usize;
            previous = Some((draw, texture as usize));
        } else {
            resolved[draw] = usize::MAX;
        }
        if slots[draw] == usize::MAX {
            slots[draw] = draws.len();
            draws.push(draw);
        }
    }
    Ok(())
}

/// Copy only a published base row. Positive texture sources were never mutated
/// by the old inheritance pass, so these six original words are the exact final
/// inherited values even when an inherited draw occurs more than once.
pub(super) fn uniform_base_row(values: &[f32], draw: usize, inherited: usize) -> [f32; 64] {
    let mut row: [f32; 64] = values[draw * 64..draw * 64 + 64].try_into().unwrap();
    if inherited != usize::MAX {
        row[36..41].copy_from_slice(&values[inherited * 64 + 36..inherited * 64 + 41]);
        row[49] = values[inherited * 64 + 49];
    }
    row
}

/// Truncation forgets CPU tail bytes while the GPU retains them. Any active
/// prefix size change must republish in full, including zero-valued regrowth.
pub(super) fn uniform_prefix_current(current: bool, old_words: usize, new_words: usize) -> bool {
    current && old_words == new_words
}

// f32 equality would erase -0 and treat every NaN as dirty. GPU publication
// compares original bits, retaining exact packed bytes and 4-byte write alignment.
pub(super) fn stage_uniform_row(
    values: &mut [f32],
    at: usize,
    row: &[f32; 128],
    changed: &mut Option<std::ops::Range<usize>>,
) {
    let previous = &mut values[at..at + row.len()];
    if bytemuck::cast_slice::<f32, u8>(previous) == bytemuck::cast_slice::<f32, u8>(row) {
        return;
    }
    let first = previous
        .iter()
        .zip(row)
        .position(|(a, b)| a.to_bits() != b.to_bits())
        .unwrap();
    let last = previous
        .iter()
        .zip(row)
        .rposition(|(a, b)| a.to_bits() != b.to_bits())
        .unwrap()
        + 1;
    previous.copy_from_slice(row);
    match changed {
        Some(range) => {
            range.start = range.start.min(at + first);
            range.end = range.end.max(at + last);
        }
        None => *changed = Some(at + first..at + last),
    }
}

#[cfg(test)]
pub(super) fn uniform_upload_range(
    current: bool,
    words: usize,
    changed: Option<std::ops::Range<usize>>,
) -> Option<std::ops::Range<usize>> {
    if !current && words != 0 {
        Some(0..words)
    } else {
        changed
    }
}

#[cfg(test)]
mod uniform_publication_tests {
    use super::{inherit_texture_uniforms, stage_uniform_row, uniform_upload_range};

    fn original_rows(
        order: &[usize],
        textures: &[i32],
        values: &[f32],
    ) -> Result<(Vec<f32>, Vec<usize>), &'static str> {
        let mut output = values.to_vec();
        let mut resolved = vec![usize::MAX; textures.len()];
        let mut previous = None;
        for &draw in order {
            let texture = textures[draw];
            if texture == -2 {
                let (source, texture) =
                    previous.ok_or("Inherited texture has no preceding binding")?;
                resolved[draw] = texture;
                inherit_texture_uniforms(&mut output, source, draw);
            } else if texture >= 0 {
                resolved[draw] = texture as usize;
                previous = Some((draw, texture as usize));
            } else {
                resolved[draw] = usize::MAX;
            }
        }
        Ok((output, resolved))
    }

    #[test]
    fn dense_rows_match_old_final_rows_with_duplicate_reordered_and_hidden_draws() {
        use super::{prepare_dense_uniforms, uniform_base_row};
        let textures = [2, -2, 5, -2, -1, 9];
        let mut values = (0..textures.len() * 64)
            .map(|v| v as f32 + 0.25)
            .collect::<Vec<_>>();
        values[2 * 64 + 37] = -0.;
        values[2 * 64 + 49] = -0.;
        values[1 * 64 + 15] = f32::from_bits(0x7fc01234);
        let before = values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        for order in [
            vec![0, 1, 2, 1, 4, 3, 0],
            vec![2, 0, 2, 1, 2, 1, 0, 3, 3, 1],
            vec![5, 4, 3, 2, 1],
        ] {
            let (old, expected_resolved) = original_rows(&order, &textures, &values).unwrap();
            let mut resolved = vec![usize::MAX; textures.len()];
            let mut inherited = vec![usize::MAX; textures.len()];
            let mut slots = vec![usize::MAX; textures.len()];
            let mut draws = Vec::new();
            prepare_dense_uniforms(
                &order,
                |draw| textures[draw],
                &mut resolved,
                &mut inherited,
                &mut slots,
                &mut draws,
            )
            .unwrap();
            assert!(
                draws.len() <= textures.len(),
                "duplicates cannot exceed sealed GPU capacity"
            );
            assert_eq!(resolved, expected_resolved);
            for &draw in &order {
                let row = uniform_base_row(&values, draw, inherited[draw]);
                assert_eq!(
                    row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    old[draw * 64..draw * 64 + 64]
                        .iter()
                        .map(|v| v.to_bits())
                        .collect::<Vec<_>>()
                );
                assert_eq!(draws[slots[draw]], draw);
            }
            for (slot, &draw) in draws.iter().enumerate() {
                assert_eq!(slots[draw], slot);
            }
            assert_eq!(
                values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                before,
                "public source rows stay untouched"
            );
        }
        assert_eq!(
            uniform_base_row(&values, 2, 2)
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            values[128..192]
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn all_texture_errors_precede_any_expanded_row_error() {
        use super::prepare_dense_uniforms;
        let order = [0, 1];
        let textures = [-1, -2];
        let expected = original_rows(&order, &textures, &vec![0.; 128]).unwrap_err();
        let mut resolved = vec![usize::MAX; 2];
        let mut inherited = resolved.clone();
        let mut slots = resolved.clone();
        let mut draws = Vec::new();
        let result = prepare_dense_uniforms(
            &order,
            |draw| textures[draw],
            &mut resolved,
            &mut inherited,
            &mut slots,
            &mut draws,
        )
        .and_then(|()| Err::<(), _>("Coating matrix actor"));
        assert_eq!(result, Err(expected));
        // A nontextured row does not clear the preceding positive binding.
        prepare_dense_uniforms(
            &[0, 1, 2],
            |draw| [7, -1, -2][draw],
            &mut vec![usize::MAX; 3],
            &mut vec![usize::MAX; 3],
            &mut vec![usize::MAX; 3],
            &mut draws,
        )
        .unwrap();
    }

    #[test]
    fn dense_prefix_shape_changes_republish_zero_regrowth_and_mapping_commits_late() {
        use super::{prepare_dense_uniforms, uniform_prefix_current};
        let mut gpu = vec![0f32; 3 * 128];
        let mut staged = Vec::new();
        let mut current = false;
        let mut accepted_slots = vec![usize::MAX; 3];
        let mut accepted_order = Vec::new();
        let mut slots = accepted_slots.clone();
        let mut resolved = slots.clone();
        let mut inherited = slots.clone();
        let mut draws = Vec::new();
        for (step, order) in [vec![0, 1, 2], vec![0], vec![0, 2], vec![2, 0]]
            .iter()
            .enumerate()
        {
            prepare_dense_uniforms(
                order,
                |_| 0,
                &mut resolved,
                &mut inherited,
                &mut slots,
                &mut draws,
            )
            .unwrap();
            let words = draws.len() * 128;
            let was_current = uniform_prefix_current(current, staged.len(), words);
            current = false;
            staged.resize(words, 0.);
            let mut changed = None;
            for (slot, &draw) in draws.iter().enumerate() {
                let mut row = [0f32; 128];
                if draw != 2 || step == 0 {
                    row[0] = (draw + 1) as f32;
                }
                stage_uniform_row(&mut staged, slot * 128, &row, &mut changed);
            }
            if step == 2 {
                assert_eq!(
                    changed, None,
                    "new zero CPU row does not reveal old nonzero GPU tail"
                );
                assert!(!was_current);
            }
            let range = uniform_upload_range(was_current, words, changed);
            if step == 3 {
                let old_slots = accepted_slots.clone();
                let old_order = accepted_order.clone();
                // Reject after CPU staging. No accepted offset mapping moves.
                assert_eq!(accepted_slots, old_slots);
                assert_eq!(accepted_order, old_order);
                assert_eq!(
                    uniform_upload_range(current, words, None),
                    Some(0..words),
                    "identical retry still republishes after a rejected stage"
                );
            }
            if let Some(range) = range {
                gpu[range.clone()].copy_from_slice(&staged[range]);
            }
            accepted_slots.clone_from(&slots);
            accepted_order.clone_from(order);
            current = true;
            for &draw in &accepted_order {
                let offset = accepted_slots[draw] * 128;
                assert_eq!(
                    gpu[offset],
                    if draw == 2 && step != 0 {
                        0.
                    } else {
                        (draw + 1) as f32
                    }
                );
            }
        }
        assert!(!uniform_prefix_current(true, 256, 0));
        assert!(!uniform_prefix_current(true, 0, 128));
    }

    #[test]
    fn texture_inheritance_copies_only_authored_words_and_keeps_bits() {
        let mut values = vec![17.; 128];
        values[36..41].copy_from_slice(&[1.25, -0., -3.5, 0., 8.]);
        values[49] = -0.;
        inherit_texture_uniforms(&mut values, 0, 1);
        let expected = [
            1.25f32.to_bits(),
            0x8000_0000,
            (-3.5f32).to_bits(),
            0,
            8f32.to_bits(),
        ];
        assert_eq!(
            values[100..105]
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(values[113].to_bits(), 0x8000_0000);
        assert_eq!(values[99], 17.);
        assert_eq!(values[105], 17.);
        assert_eq!(values[112], 17.);
        assert_eq!(values[114], 17.);
        let before = values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        inherit_texture_uniforms(&mut values, 1, 1);
        assert_eq!(
            values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            before
        );
    }

    #[test]
    fn bitwise_rows_keep_negative_zero_and_nan_payloads() {
        let mut image = vec![0.; 128];
        let mut row = [0.; 128];
        let mut span = None;
        stage_uniform_row(&mut image, 0, &row, &mut span);
        assert_eq!(span, None);

        row[3] = -0.;
        row[7] = f32::from_bits(0x7fc0_1234);
        stage_uniform_row(&mut image, 0, &row, &mut span);
        assert_eq!(span, Some(3..8));
        assert_eq!(image[3].to_bits(), 0x8000_0000);
        assert_eq!(image[7].to_bits(), 0x7fc0_1234);

        span = None;
        stage_uniform_row(&mut image, 0, &row, &mut span);
        assert_eq!(span, None, "same NaN bits are an unchanged GPU row");
        row[7] = f32::from_bits(0x7fc0_4321);
        stage_uniform_row(&mut image, 0, &row, &mut span);
        assert_eq!(span, Some(7..8));
        assert_eq!(image[7].to_bits(), 0x7fc0_4321);
    }

    #[test]
    fn invisible_rows_zero_and_disjoint_changes_share_one_span() {
        let mut image = vec![0.; 384];
        image[128 + 2] = 3.;
        image[128 + 127] = -0.;
        let mut span = None;
        stage_uniform_row(&mut image, 128, &[0.; 128], &mut span);
        assert_eq!(span, Some(130..256));
        assert!(image[128..256].iter().all(|v| v.to_bits() == 0));

        let mut row = [0.; 128];
        row[1] = 9.;
        stage_uniform_row(&mut image, 256, &row, &mut span);
        assert_eq!(span, Some(130..258));
        assert_eq!(image[257], 9.);
        assert_eq!(image[0], 0.);
    }

    #[test]
    fn failed_staging_retry_republishes_full_image() {
        let mut staged = vec![0.; 256];
        let mut row = [0.; 128];
        row[13] = -2.5;
        let mut span = None;
        stage_uniform_row(&mut staged, 128, &row, &mut span);
        assert_eq!(span, Some(141..142));
        // A later capacity/owner error prevents this attempt's queue write.
        // Retrying sees equal staged bytes, while the GPU still has zeros.
        span = None;
        stage_uniform_row(&mut staged, 128, &row, &mut span);
        assert_eq!(span, None);
        let retry = uniform_upload_range(false, staged.len(), span).unwrap();
        assert_eq!(retry, 0..256);
        let mut gpu = vec![0.; 256];
        gpu[retry.clone()].copy_from_slice(&staged[retry]);
        let mut expected = vec![0.; 256];
        expected[141] = -2.5;
        assert_eq!(gpu, expected);
        assert_eq!(uniform_upload_range(true, staged.len(), None), None);
        assert_eq!(uniform_upload_range(false, 0, None), None);
    }
}

//! ABI34 grouped HUD scope. Admission and GPU preparation use the same
//! validator before expanding row18 into ordered view/depth-clear commands.
//! The viewport payload preserves authored XY and depth when scissor clips it.
use std::borrow::Cow;

/// Validate every grouped HUD row before borrowing Main World or taking any UI
/// snapshots. An invalid later row cannot partially consume an earlier intent.
pub fn validate_frame_rows(commands: &[u32], floats: &[f32]) -> Result<(), &'static str> {
    if commands.len() % 40 != 0 {
        return Err("Invalid retained UI frame rows");
    }
    for row in commands.chunks_exact(40).filter(|row| row[0] == 18) {
        validate(row, floats)?;
    }
    Ok(())
}

pub fn validate(row: &[u32], floats: &[f32]) -> Result<(), &'static str> {
    if row.len() != 40 || row[0] != 18 {
        return Err("Invalid HUD intent row");
    }
    if row[7] > 1 {
        return Err("Foreign HUD intent");
    }
    if !matches!(row[8], 0 | 2)
        || row[8] == 0 && row[9] != 0
        || row[10..].iter().any(|value| *value != 0)
    {
        return Err("HUD viewport scope");
    }
    if row[8] == 2 {
        let offset = row[9] as usize;
        let end = offset.checked_add(6).ok_or("Cropped HUD parameters")?;
        let values = floats.get(offset..end).ok_or("Cropped HUD parameters")?;
        crate::panel_viewport::transform([row[3], row[4], row[5], row[6]], values)?;
    } else if row[5] == 0 || row[6] == 0 {
        return Err("Invalid HUD viewport");
    }
    Ok(())
}

/// The Port's actual CPU lowering. Group identity has already been resolved by
/// Main World. Keep its view/depth-clear order and the original payload offset;
/// do not recrop the viewport or rewrite the caller's float buffer.
pub fn expand(
    row: &[u32; 40],
    floats: &mut Cow<'_, [f32]>,
    target: [u32; 2],
    views: &[u32],
    rows: &mut Vec<[u32; 40]>,
) -> Result<(), &'static str> {
    validate(row, floats)?;
    if views.len() > 4 {
        return Err("HUD draw budget");
    }
    let added = views.iter().filter(|view| **view == 0).count() * 4;
    let end = floats
        .len()
        .checked_add(added)
        .ok_or("HUD clear payload budget")?;
    u32::try_from(end).map_err(|_| "HUD clear payload budget")?;
    for view in views {
        let mut draw = [0; 40];
        if *view == 0 {
            let at = floats.len();
            floats.to_mut().extend_from_slice(&[0.; 4]);
            draw[..8].copy_from_slice(&[0, row[1], 2, at as u32, 0, 0, target[0], target[1]]);
        } else {
            draw[..7].copy_from_slice(&[11, row[1], *view, row[3], row[4], row[5], row[6]]);
            if row[8] == 2 {
                draw[7] = row[9];
                draw[8] = 2;
            }
        }
        rows.push(draw);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command() -> [u32; 40] {
        let mut row = [0; 40];
        row[..10].copy_from_slice(&[18, 4, 7, 200, 0, 400, 124, 0, 2, 3]);
        row
    }

    const VALUES: [f32; 9] = [19., 23., 29., 200., -76., 400., 200., 0.25, 0.75];

    #[test]
    fn cropped_hud_accepts_original_viewport_at_nonzero_offset() {
        assert_eq!(validate(&command(), &VALUES), Ok(()));
    }

    #[test]
    fn ordinary_hud_needs_no_viewport_payload() {
        let mut row = command();
        row[8] = 0;
        row[9] = 0;
        assert_eq!(validate(&row, &[]), Ok(()));
        row[9] = 1;
        assert_eq!(validate(&row, &VALUES), Err("HUD viewport scope"));
    }

    #[test]
    fn channel_and_plain_empty_scope_reject_before_group_lookup() {
        let mut row = command();
        row[7] = 2;
        assert_eq!(validate(&row, &VALUES), Err("Foreign HUD intent"));
        row[7] = 0;
        row[8] = 0;
        row[9] = 0;
        row[5] = 0;
        assert_eq!(validate(&row, &[]), Err("Invalid HUD viewport"));
        row[5] = 10;
        row[6] = 0;
        assert_eq!(validate(&row, &[]), Err("Invalid HUD viewport"));
    }

    #[test]
    fn unknown_flags_reserved_fields_and_wrong_rows_are_rejected() {
        for flag in [1, 3, 4, u32::MAX] {
            let mut row = command();
            row[8] = flag;
            assert_eq!(validate(&row, &VALUES), Err("HUD viewport scope"));
        }
        for column in 10..40 {
            let mut row = command();
            row[column] = 1;
            assert_eq!(validate(&row, &VALUES), Err("HUD viewport scope"));
        }
        assert_eq!(
            validate(&command()[..39], &VALUES),
            Err("Invalid HUD intent row")
        );
        let mut row = command();
        row[0] = 11;
        assert_eq!(validate(&row, &VALUES), Err("Invalid HUD intent row"));
    }

    #[test]
    fn missing_or_overflowing_payload_is_rejected_without_indexing() {
        for offset in [4, 9, 10, u32::MAX - 5, u32::MAX] {
            let mut row = command();
            row[9] = offset;
            assert_eq!(validate(&row, &VALUES), Err("Cropped HUD parameters"));
        }
        assert_eq!(
            validate(&command(), &VALUES[..8]),
            Err("Cropped HUD parameters")
        );
    }

    #[test]
    fn nonfinite_invalid_depth_empty_and_negative_scopes_are_rejected() {
        for column in 3..9 {
            for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut values = VALUES;
                values[column] = invalid;
                assert!(validate(&command(), &values).is_err());
            }
        }
        for (column, value) in [(5, 0.), (6, -1.), (7, -0.1), (8, 1.1), (7, 0.8)] {
            let mut values = VALUES;
            values[column] = value;
            assert_eq!(
                validate(&command(), &values),
                Err("Invalid cropped panel viewport")
            );
        }
        let mut values = VALUES;
        values[3] = 600.;
        assert_eq!(
            validate(&command(), &values),
            Err("Empty cropped panel viewport")
        );
        let mut row = command();
        row[5] = 0;
        assert_eq!(
            validate(&row, &VALUES),
            Err("Invalid cropped panel viewport")
        );
    }

    #[test]
    fn frame_admission_checks_late_rows_and_truncation_before_snapshots() {
        let first = command();
        let mut last = command();
        last[39] = 1;
        let commands = [first, last].concat();
        assert_eq!(
            validate_frame_rows(&commands, &VALUES),
            Err("HUD viewport scope")
        );
        assert_eq!(
            validate_frame_rows(&commands[..79], &VALUES),
            Err("Invalid retained UI frame rows")
        );
        assert!(validate_frame_rows(&[first, first].concat(), &VALUES).is_ok());
    }

    #[test]
    fn grouped_lowering_preserves_nonzero_payload_depth_and_clear_order() {
        let mut floats = Cow::Borrowed(VALUES.as_slice());
        let mut rows = vec![];
        expand(&command(), &mut floats, [800, 600], &[31, 0, 47], &mut rows).unwrap();
        assert_eq!(
            rows.iter().map(|row| row[0]).collect::<Vec<_>>(),
            [11, 0, 11]
        );
        assert_eq!(&rows[0][..9], &[11, 4, 31, 200, 0, 400, 124, 3, 2]);
        assert_eq!(&rows[1][..8], &[0, 4, 2, 9, 0, 0, 800, 600]);
        assert_eq!(&rows[2][..9], &[11, 4, 47, 200, 0, 400, 124, 3, 2]);
        assert_eq!(&floats[..9], &VALUES);
        assert_eq!(&floats[9..], &[0.; 4]);
        assert_eq!(VALUES.len(), 9, "caller storage remains independent");
        for row in [rows[0], rows[2]] {
            let values = &floats[row[7] as usize..row[7] as usize + 6];
            assert_eq!(&values[4..], &[0.25, 0.75]);
            let transform =
                crate::panel_viewport::transform([row[3], row[4], row[5], row[6]], values).unwrap();
            assert!((transform[1] - 200. / 124.).abs() < 1e-6);
        }
    }

    #[test]
    fn failed_group_lowering_is_atomic_and_plain_draws_do_not_borrow_depth() {
        let mut floats = Cow::Borrowed(VALUES.as_slice());
        let mut rows = vec![[7; 40]];
        let mut invalid = command();
        invalid[8] = 1;
        assert!(expand(&invalid, &mut floats, [800, 600], &[31, 0], &mut rows).is_err());
        assert!(expand(&command(), &mut floats, [800, 600], &[31; 5], &mut rows).is_err());
        assert_eq!(rows, vec![[7; 40]]);
        assert!(matches!(floats, Cow::Borrowed(_)));
        let mut plain = command();
        plain[8] = 0;
        plain[9] = 0;
        expand(&plain, &mut floats, [800, 600], &[31], &mut rows).unwrap();
        assert_eq!(&rows[1][7..], &[0; 33]);
        assert!(matches!(floats, Cow::Borrowed(_)));
    }
}

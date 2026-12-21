//! ABI34 caller-owned ranges, checked before retained-intent expansion.
//! Generated clear, corner and UI data cannot extend caller address spaces.
use super::rewind_path;
fn range(at: u32, count: Option<usize>, length: usize) -> bool {
    count
        .and_then(|count| (at as usize).checked_add(count))
        .is_some_and(|end| end <= length)
}
pub(crate) fn validate(
    commands: &[u32],
    floats: usize,
    bytes: usize,
    semantics: usize,
    quad_stride: usize,
    program: impl Fn(u32) -> Result<(usize, usize), String>,
) -> Result<(), String> {
    if commands.len() % 40 != 0 {
        return Err("Invalid original frame rows".into());
    }
    for row in commands.chunks_exact(40) {
        let valid = match row[0] {
            0 => range(row[3], Some(4), floats),
            1 | 15 | rewind_path::DRAW => {
                let depth = if row[0] == 1 { 6 } else { 2 };
                if !range(row[20], Some(depth), floats) {
                    false
                } else {
                    let (uniform_bytes, semantic_values) = program(row[2])?;
                    if row[0] != 1 || row[33] != 0 {
                        range(row[19], semantic_values.checked_mul(8), semantics)
                            && (row[0] != rewind_path::DRAW
                                || range(
                                    row[35],
                                    rewind_path::sample_words(row[36] as usize)
                                        .map(|words| words * 8),
                                    semantics,
                                ))
                    } else {
                        range(row[19], Some(uniform_bytes), bytes)
                    }
                }
            }
            3 | 8 => range(row[2], Some(row[3] as usize), floats),
            4 | 9 => range(row[2], (row[3] as usize).checked_mul(4), bytes),
            5 => range(
                row[6],
                (row[7] as usize).checked_mul(row[5] as usize),
                bytes,
            ),
            11 if row[8] == 1 => range(row[7], Some(2), floats),
            11 if row[8] == 2 => range(row[7], Some(6), floats),
            12 if row[7] <= 1 => range(
                row[4],
                (row[3] as usize).checked_mul(quad_stride),
                if row[7] == 0 { bytes } else { semantics },
            ),
            13 | 14 => range(row[3], Some(6 * 8), semantics),
            18 if row[8] == 2 => range(row[9], Some(6), floats),
            19 => {
                range(row[2], (row[3] as usize).checked_mul(12), floats)
                    && range(row[7], Some(1), floats)
            }
            _ => true,
        };
        if !valid {
            return Err("Original frame input range".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(values: &[u32]) -> [u32; 40] {
        let mut row = [0; 40];
        row[..values.len()].copy_from_slice(values);
        row
    }
    fn check(
        commands: &[u32],
        floats: usize,
        bytes: usize,
        semantics: usize,
    ) -> Result<(), String> {
        validate(commands, floats, bytes, semantics, 128, |_| Ok((64, 6)))
    }
    #[test]
    fn retained_clear_cannot_extend_the_callers_float_address_space() {
        let hud = row(&[18, 4, 7, 0, 0, 20, 20, 0, 2, 0]);
        for bad in [
            row(&[0, 4, 2, 6]),
            row(&[8, 9, 6, 4]),
            row(&[11, 4, 31, 0, 0, 20, 20, 6, 1]),
        ] {
            let commands = [hud, bad].concat();
            assert!(check(&commands, 6, 256, 0).is_err());
            assert!(
                check(&commands, 10, 256, 0).is_ok(),
                "expanded length would hide invalid input"
            );
        }
    }
    #[test]
    fn corner_expansion_cannot_rescue_later_depth_or_viewport_reads() {
        let corners = row(&[19, 9, 0, 1, 0, 3, 5, 12]);
        for bad in [
            row(&[19, 9, 13, 1, 0, 3, 5, 12]),
            row(&[19, 9, 0, 1, 0, 3, 5, 13]),
            row(&[11, 4, 31, 0, 0, 20, 20, 13, 2]),
        ] {
            assert!(check(&[corners, bad].concat(), 13, 256, 0).is_err());
            assert!(check(&[corners, bad].concat(), 33, 256, 0).is_ok());
        }
    }
    #[test]
    fn retained_ui_cannot_supply_semantics_for_original_commands() {
        let retained = row(&[17, 4, 8, 0, 1]);
        let mut uniform = row(&[1, 4, 9]);
        uniform[33] = 1;
        let mut native = row(&[15, 4, 9]);
        native[33] = 1;
        for bad in [
            row(&[12, 4, 6, 1, 0, 0, 0, 1]),
            row(&[13, 4, 0, 0]),
            row(&[14, 4, 3, 0]),
            uniform,
            native,
        ] {
            assert!(check(&[retained, bad].concat(), 6, 256, 0).is_err());
            assert!(check(&[retained, bad].concat(), 6, 256, 128).is_ok());
        }
    }
    #[test]
    fn exact_boundaries_and_independent_byte_domains_remain_valid() {
        let mut raw = row(&[1, 4, 9]);
        raw[19] = 192;
        raw[20] = 2;
        let commands = [
            raw,
            row(&[8, 9, 0, 8]),
            row(&[9, 9, 224, 8]),
            row(&[5, 6, 0, 0, 0, 8, 224, 4]),
            row(&[12, 4, 6, 2, 0]),
            row(&[12, 4, 6, 1, 0, 0, 0, 1]),
            row(&[14, 4, 3, 80]),
            row(&[11, 4, 31, 0, 0, 20, 20, 6, 1]),
        ]
        .concat();
        assert!(check(&commands, 8, 256, 128).is_ok());
        assert!(check(&commands, 7, 256, 128).is_err());
        assert!(check(&commands, 8, 255, 128).is_err());
        assert!(check(&commands, 8, 256, 127).is_err());
    }
    #[test]
    fn overflow_and_incomplete_rows_reject_without_program_access() {
        for bad in [
            row(&[8, 9, u32::MAX, 4]),
            row(&[9, 9, u32::MAX, u32::MAX]),
            row(&[12, 4, 6, u32::MAX, u32::MAX, 0, 0, 1]),
            row(&[19, 9, 0, u32::MAX, 0, 3, 5, 0]),
        ] {
            assert!(validate(&bad, 64, 256, 128, 128, |_| panic!(
                "no program in these commands"
            ))
            .is_err());
        }
        assert!(check(&[0; 39], 64, 256, 128).is_err());
    }
}

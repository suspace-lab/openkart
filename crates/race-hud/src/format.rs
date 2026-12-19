//! Race HUD text formatting shared by native and web hosts.

/// Formats elapsed/best milliseconds into `[min, sec, centis]` with the
/// classic authored widths (unpadded minutes).
pub fn format_classic_time(ms: f64) -> [String; 3] {
    let total = if ms.is_finite() && ms > 0.0 { ms } else { 0.0 };
    let whole = total.floor() as u64;
    let minutes = whole / 60_000;
    let seconds = (whole / 1000) % 60;
    let centis = (whole % 1000) / 10;
    [
        minutes.to_string(),
        format!("{seconds:02}"),
        format!("{centis:02}"),
    ]
}

/// Modern time-attack timing controller uses two-digit minutes for all three
/// parts (`timeDigits` pads each formatted component to two characters).
pub fn format_race_time(ms: f64) -> [String; 3] {
    let [minutes, seconds, centis] = format_classic_time(ms);
    [
        format!("{minutes:0>2}"),
        format!("{seconds:0>2}"),
        format!("{centis:0>2}"),
    ]
}

/// Exact `mqSpeedText` port for the modern digital speedometer and RPM bar.
pub fn mq_speed_text(speed_kmh: f64) -> (String, String) {
    let speed = if speed_kmh.is_finite() {
        speed_kmh
    } else {
        0.0
    };
    let kmh = speed.trunc() as i64;
    let ratio = (speed as f32 * (19.0_f32 / 350.0_f32)) as f32 as f64;
    let count = ratio.trunc() as i64 as u32 as usize;
    let filled = if count < 15 { '1' } else { '2' };
    let mut gauge = String::with_capacity(19);
    for i in 0..19 {
        gauge.push(if i < count { filled } else { '0' });
    }
    (format!("{kmh:0>3}"), gauge)
}

/// Classic/HT `kmh` CharPanel formatting: truncate then zero-pad to 3 chars.
pub fn format_speed_text(speed_kmh: f64) -> String {
    let kmh = if speed_kmh.is_finite() {
        speed_kmh.trunc() as i64
    } else {
        0
    };
    format!("{kmh:0>3}")
}

/// Ordinal suffix for rank badges.
pub fn rank_suffix(rank: u32) -> &'static str {
    match rank % 100 {
        11..=13 => "th",
        _ => match rank % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    }
}

/// Authored `st` glyph sheet (`fontStr "1230"`) selects the ordinal suffix by
/// a single glyph code: `1`→st, `2`→nd, `3`→rd, `0`→th.
pub fn rank_suffix_code(rank: u32) -> &'static str {
    match rank % 100 {
        11..=13 => "0",
        _ => match rank % 10 {
            1 => "1",
            2 => "2",
            3 => "3",
            _ => "0",
        },
    }
}

/// Classic `myrank` binding stores `rank - 1` because the authored glyph sheet
/// starts at one.
pub fn classic_rank_digit(rank: u32) -> String {
    rank.saturating_sub(1).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_and_modern_time_formatting_match_authored_widths() {
        assert_eq!(format_classic_time(0.0), ["0", "00", "00"]);
        assert_eq!(format_classic_time(61_230.0), ["1", "01", "23"]);
        assert_eq!(format_race_time(61_230.0), ["01", "01", "23"]);
        assert_eq!(format_race_time(-5.0), ["00", "00", "00"]);
        assert_eq!(format_race_time(6_000_000.0), ["100", "00", "00"]);
    }

    #[test]
    fn mq_speed_text_matches_original_gauge_segments() {
        assert_eq!(
            mq_speed_text(0.0),
            ("000".into(), "0000000000000000000".into())
        );
        assert_eq!(
            mq_speed_text(100.0),
            ("100".into(), "1111100000000000000".into())
        );
        assert_eq!(
            mq_speed_text(300.0),
            ("300".into(), "2222222222222222000".into())
        );
        assert_eq!(format_speed_text(42.9), "042");
    }

    #[test]
    fn rank_bindings_follow_ordinal_and_classic_rules() {
        for (rank, suffix, code) in [
            (1, "st", "1"),
            (2, "nd", "2"),
            (3, "rd", "3"),
            (4, "th", "0"),
            (5, "th", "0"),
            (6, "th", "0"),
            (7, "th", "0"),
            (8, "th", "0"),
        ] {
            assert_eq!(rank_suffix(rank), suffix);
            assert_eq!(rank_suffix_code(rank), code);
        }
        assert_eq!(rank_suffix_code(11), "0");
        assert_eq!(rank_suffix_code(21), "1");
        assert_eq!(rank_suffix(11), "th");
        assert_eq!(rank_suffix(21), "st");
        assert_eq!(classic_rank_digit(1), "0");
        assert_eq!(classic_rank_digit(4), "3");
        assert_eq!(classic_rank_digit(0), "0");
    }
}

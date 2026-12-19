//! Shared CSS color parsing for NativeUI solid, fill, and text requests.

/// Parses a CSS color string into normalized RGBA components in `0.0..=1.0`.
///
/// Supports CSS named colors (`white`, `black`, `transparent`, etc.),
/// hexadecimal notation (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`), and
/// functional `rgb(...)` / `rgba(...)` notation where RGB channels are in
/// `0..=255` (or `0%..=100%`) and alpha is in `0.0..=1.0` (or `0%..=100%`).
pub fn parse_css_color(style: &str) -> Result<[f64; 4], String> {
    let trimmed = style.trim();
    if trimmed.is_empty() {
        return Err("empty CSS color".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rgba8) = named_css_color(&lower) {
        return Ok(rgba8_to_unit(rgba8));
    }
    if let Some(hex) = lower.strip_prefix('#') {
        return parse_hex_color(hex, style);
    }
    if let Some(body) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_rgb_functional(body, style);
    }
    Err(format!("unsupported CSS color: \"{trimmed}\""))
}

/// Parses a CSS color string into 8-bit RGBA channels (`0..=255`), scaling
/// CSS alpha `0.0..=1.0` to `0..=255`.
pub fn parse_css_color_rgba8(style: &str) -> Result<[u8; 4], String> {
    let unit = parse_css_color(style)?;
    Ok(unit_to_rgba8(unit))
}

/// Converts normalized `0.0..=1.0` RGBA channels into `0..=255` bytes.
pub fn unit_to_rgba8(color: [f64; 4]) -> [u8; 4] {
    [
        (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn rgba8_to_unit(rgba: [u8; 4]) -> [f64; 4] {
    [
        f64::from(rgba[0]) / 255.0,
        f64::from(rgba[1]) / 255.0,
        f64::from(rgba[2]) / 255.0,
        f64::from(rgba[3]) / 255.0,
    ]
}

fn parse_hex_color(hex: &str, original: &str) -> Result<[f64; 4], String> {
    if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid hex CSS color: \"{}\"", original.trim()));
    }
    let bytes = hex.as_bytes();
    let nibble = |b: u8| -> u8 {
        match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => 10 + (b - b'a'),
            _ => unreachable!(),
        }
    };
    let rgba8 = match bytes.len() {
        3 => [
            nibble(bytes[0]) * 17,
            nibble(bytes[1]) * 17,
            nibble(bytes[2]) * 17,
            255,
        ],
        4 => [
            nibble(bytes[0]) * 17,
            nibble(bytes[1]) * 17,
            nibble(bytes[2]) * 17,
            nibble(bytes[3]) * 17,
        ],
        6 => [
            (nibble(bytes[0]) << 4) | nibble(bytes[1]),
            (nibble(bytes[2]) << 4) | nibble(bytes[3]),
            (nibble(bytes[4]) << 4) | nibble(bytes[5]),
            255,
        ],
        8 => [
            (nibble(bytes[0]) << 4) | nibble(bytes[1]),
            (nibble(bytes[2]) << 4) | nibble(bytes[3]),
            (nibble(bytes[4]) << 4) | nibble(bytes[5]),
            (nibble(bytes[6]) << 4) | nibble(bytes[7]),
        ],
        _ => unreachable!(),
    };
    Ok(rgba8_to_unit(rgba8))
}

fn parse_rgb_functional(body: &str, original: &str) -> Result<[f64; 4], String> {
    let (rgb_tokens, alpha_token): (Vec<&str>, Option<&str>) = if body.contains(',') {
        let parts: Vec<&str> = body.split(',').map(str::trim).collect();
        match parts.len() {
            3 => (parts, None),
            4 => (parts[..3].to_vec(), Some(parts[3])),
            _ => {
                return Err(format!(
                    "invalid rgb/rgba CSS color: \"{}\"",
                    original.trim()
                ));
            }
        }
    } else if let Some((rgb_part, alpha_part)) = body.split_once('/') {
        let rgb_parts: Vec<&str> = rgb_part.split_whitespace().collect();
        let alpha = alpha_part.trim();
        if rgb_parts.len() != 3 || alpha.is_empty() {
            return Err(format!(
                "invalid rgb/rgba CSS color: \"{}\"",
                original.trim()
            ));
        }
        (rgb_parts, Some(alpha))
    } else {
        let parts: Vec<&str> = body.split_whitespace().collect();
        if parts.len() != 3 {
            return Err(format!(
                "invalid rgb/rgba CSS color: \"{}\"",
                original.trim()
            ));
        }
        (parts, None)
    };

    let r = parse_rgb_channel(rgb_tokens[0], original)?;
    let g = parse_rgb_channel(rgb_tokens[1], original)?;
    let b = parse_rgb_channel(rgb_tokens[2], original)?;
    let a = match alpha_token {
        Some(tok) => parse_alpha_channel(tok, original)?,
        None => 1.0,
    };
    Ok([r, g, b, a])
}

fn parse_rgb_channel(token: &str, original: &str) -> Result<f64, String> {
    if let Some(pct) = token.strip_suffix('%') {
        let v = parse_finite_f64(pct, original)?;
        Ok((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v = parse_finite_f64(token, original)?;
        Ok((v / 255.0).clamp(0.0, 1.0))
    }
}

fn parse_alpha_channel(token: &str, original: &str) -> Result<f64, String> {
    if let Some(pct) = token.strip_suffix('%') {
        let v = parse_finite_f64(pct, original)?;
        Ok((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v = parse_finite_f64(token, original)?;
        Ok(v.clamp(0.0, 1.0))
    }
}

fn parse_finite_f64(token: &str, original: &str) -> Result<f64, String> {
    let v = token
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("invalid numeric channel in CSS color: \"{}\"", original.trim()))?;
    if !v.is_finite() {
        return Err(format!(
            "non-finite channel in CSS color: \"{}\"",
            original.trim()
        ));
    }
    Ok(v)
}

fn named_css_color(name: &str) -> Option<[u8; 4]> {
    let rgb = match name {
        "transparent" => return Some([0, 0, 0, 0]),
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "lime" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" | "aqua" => [0, 255, 255],
        "magenta" | "fuchsia" => [255, 0, 255],
        "silver" => [192, 192, 192],
        "gray" | "grey" => [128, 128, 128],
        "maroon" => [128, 0, 0],
        "olive" => [128, 128, 0],
        "green" => [0, 128, 0],
        "purple" => [128, 0, 128],
        "teal" => [0, 128, 128],
        "navy" => [0, 0, 128],
        "orange" => [255, 165, 0],
        "orangered" => [255, 69, 0],
        "darkorange" => [255, 140, 0],
        "gold" => [255, 215, 0],
        "pink" => [255, 192, 203],
        "lightpink" => [255, 182, 193],
        "hotpink" => [255, 105, 180],
        "deeppink" => [255, 20, 147],
        "crimson" => [220, 20, 60],
        "coral" => [255, 127, 80],
        "tomato" => [255, 99, 71],
        "salmon" => [250, 128, 114],
        "brown" => [165, 42, 42],
        "darkred" => [139, 0, 0],
        "firebrick" => [178, 34, 34],
        "darkgreen" => [0, 100, 0],
        "forestgreen" => [34, 139, 34],
        "seagreen" => [46, 139, 87],
        "limegreen" => [50, 205, 50],
        "lightgreen" => [144, 238, 144],
        "yellowgreen" => [154, 205, 50],
        "darkblue" => [0, 0, 139],
        "mediumblue" => [0, 0, 205],
        "royalblue" => [65, 105, 225],
        "dodgerblue" => [30, 144, 255],
        "deepskyblue" => [0, 191, 255],
        "skyblue" => [135, 206, 235],
        "lightblue" => [173, 216, 230],
        "steelblue" => [70, 130, 180],
        "cornflowerblue" => [100, 149, 237],
        "midnightblue" => [25, 25, 112],
        "darkcyan" => [0, 139, 139],
        "lightcyan" => [224, 255, 255],
        "turquoise" => [64, 224, 208],
        "indigo" => [75, 0, 130],
        "violet" => [238, 130, 238],
        "darkviolet" => [148, 0, 211],
        "darkmagenta" => [139, 0, 139],
        "plum" => [221, 160, 221],
        "orchid" => [218, 112, 214],
        "lavender" => [230, 230, 250],
        "darkgray" | "darkgrey" => [169, 169, 169],
        "dimgray" | "dimgrey" => [105, 105, 105],
        "lightgray" | "lightgrey" => [211, 211, 211],
        "gainsboro" => [220, 220, 220],
        "whitesmoke" => [245, 245, 245],
        "slategray" | "slategrey" => [112, 128, 144],
        "lightslategray" | "lightslategrey" => [119, 136, 153],
        "darkslategray" | "darkslategrey" => [47, 79, 79],
        "lightyellow" => [255, 255, 224],
        "khaki" => [240, 230, 140],
        "beige" => [245, 245, 220],
        "ivory" => [255, 255, 240],
        "snow" => [255, 250, 250],
        "wheat" => [245, 222, 179],
        "tan" => [210, 180, 140],
        "chocolate" => [210, 105, 30],
        "sienna" => [160, 82, 45],
        "peru" => [205, 133, 63],
        "goldenrod" => [218, 165, 32],
        "rebeccapurple" => [102, 51, 153],
        _ => return None,
    };
    Some([rgb[0], rgb[1], rgb[2], 255])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: [f64; 4], expected: [f64; 4]) {
        for i in 0..4 {
            assert!(
                (actual[i] - expected[i]).abs() < 1e-6,
                "channel {i}: actual={} expected={}",
                actual[i],
                expected[i]
            );
        }
    }

    #[test]
    fn parses_rgba_alpha_in_unit_range_not_255() {
        assert_close(parse_css_color("rgba(255, 0, 0, 1)").unwrap(), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(
            parse_css_color_rgba8("rgba(255, 0, 0, 1)").unwrap(),
            [255, 0, 0, 255]
        );

        assert_close(
            parse_css_color("rgba(255, 0, 0, 0.5)").unwrap(),
            [1.0, 0.0, 0.0, 0.5],
        );
        assert_eq!(
            parse_css_color_rgba8("rgba(255, 0, 0, 0.5)").unwrap(),
            [255, 0, 0, 128]
        );

        assert_close(parse_css_color("rgba(255, 0, 0, 0)").unwrap(), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            parse_css_color_rgba8("rgba(255, 0, 0, 0)").unwrap(),
            [255, 0, 0, 0]
        );
    }

    #[test]
    fn parses_named_colors_case_insensitively() {
        assert_close(parse_css_color("white").unwrap(), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(parse_css_color_rgba8("WHITE").unwrap(), [255, 255, 255, 255]);

        assert_close(parse_css_color("black").unwrap(), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(parse_css_color_rgba8("Black").unwrap(), [0, 0, 0, 255]);

        assert_close(parse_css_color("transparent").unwrap(), [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(parse_css_color_rgba8("transparent").unwrap(), [0, 0, 0, 0]);
    }

    #[test]
    fn parses_hex_and_rgb_variants() {
        assert_eq!(parse_css_color_rgba8("#f08").unwrap(), [255, 0, 136, 255]);
        assert_eq!(parse_css_color_rgba8("#f08c").unwrap(), [255, 0, 136, 204]);
        assert_eq!(parse_css_color_rgba8("#112233").unwrap(), [0x11, 0x22, 0x33, 255]);
        assert_eq!(
            parse_css_color_rgba8("#11223380").unwrap(),
            [0x11, 0x22, 0x33, 0x80]
        );
        assert_eq!(parse_css_color_rgba8("rgb(12, 34, 56)").unwrap(), [12, 34, 56, 255]);
        assert_eq!(
            parse_css_color_rgba8("rgb(255 0 128 / 0.5)").unwrap(),
            [255, 0, 128, 128]
        );
        assert_eq!(
            parse_css_color_rgba8("rgba(100%, 0%, 50%, 50%)").unwrap(),
            [255, 0, 128, 128]
        );
    }

    #[test]
    fn rejects_invalid_css_colors_loudly() {
        assert!(parse_css_color("").is_err());
        assert!(parse_css_color("not-a-color").is_err());
        assert!(parse_css_color("#12345").is_err());
        assert!(parse_css_color("rgba(255, 0)").is_err());
    }
}

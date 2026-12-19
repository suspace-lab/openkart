//! Numeric helpers for authored UI layouts.

#[cfg(all(target_arch = "wasm32", feature = "wasm-js-math"))]
pub fn min(a: f64, b: f64) -> f64 {
    js_sys::Math::min(a, b)
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm-js-math")))]
pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() || b.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else if a < b {
        a
    } else {
        b
    }
}

#[cfg(all(target_arch = "wasm32", feature = "wasm-js-math"))]
pub fn max(a: f64, b: f64) -> f64 {
    js_sys::Math::max(a, b)
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm-js-math")))]
pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_positive() || b.is_sign_positive() {
            0.0
        } else {
            -0.0
        }
    } else if a > b {
        a
    } else {
        b
    }
}

#[cfg(all(target_arch = "wasm32", feature = "wasm-js-math"))]
pub fn round(x: f64) -> f64 {
    js_sys::Math::round(x)
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm-js-math")))]
pub fn round(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() || x == 0.0 {
        return x;
    }
    if x < 0.0 && x >= -0.5 {
        return -0.0;
    }
    if x > 0.0 && x < 0.5 {
        return 0.0;
    }
    let f = x.floor();
    if x - f >= 0.5 {
        f + 1.0
    } else {
        f
    }
}

#[cfg(all(target_arch = "wasm32", feature = "wasm-js-math"))]
pub fn sin(x: f64) -> f64 {
    js_sys::Math::sin(x)
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm-js-math")))]
pub fn sin(x: f64) -> f64 {
    x.sin()
}

#[cfg(all(target_arch = "wasm32", feature = "wasm-js-math"))]
pub fn cos(x: f64) -> f64 {
    js_sys::Math::cos(x)
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm-js-math")))]
pub fn cos(x: f64) -> f64 {
    x.cos()
}

pub(crate) fn is_layout_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

pub fn parse_number(s: &str) -> f64 {
    let t = s.trim_matches(is_layout_whitespace);
    if t.is_empty() {
        return 0.0;
    }
    if t == "Infinity" || t == "+Infinity" {
        return f64::INFINITY;
    }
    if t == "-Infinity" {
        return f64::NEG_INFINITY;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() {
                return f64::NAN;
            }
            let mut n = 0.0_f64;
            for c in digits.chars() {
                let Some(d) = c.to_digit(radix) else {
                    return f64::NAN;
                };
                n = n * radix as f64 + d as f64;
            }
            return n;
        }
    }
    if !t
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'+' | b'-' | b'e' | b'E'))
    {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

pub fn number_word(value: f64) -> u32 {
    if !value.is_finite() || value == 0.0 {
        return 0;
    }
    let n = value.trunc() % 4294967296.0;
    if n < 0.0 {
        (n + 4294967296.0) as u32
    } else {
        n as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_max_propagate_nan_and_preserve_signed_zero() {
        assert!(min(f64::NAN, 1.0).is_nan());
        assert!(min(1.0, f64::NAN).is_nan());
        assert!(max(f64::NAN, 1.0).is_nan());
        assert!(max(1.0, f64::NAN).is_nan());

        let mz = min(0.0, -0.0);
        assert_eq!(mz, 0.0);
        assert!(mz.is_sign_negative());

        let mz2 = min(-0.0, 0.0);
        assert!(mz2.is_sign_negative());

        let pz = min(0.0, 0.0);
        assert!(pz.is_sign_positive());

        let xpz = max(0.0, -0.0);
        assert_eq!(xpz, 0.0);
        assert!(xpz.is_sign_positive());

        let xmz = max(-0.0, -0.0);
        assert!(xmz.is_sign_negative());
    }

    #[test]
    fn round_handles_edge_cases_and_signed_zero() {
        assert!(round(f64::NAN).is_nan());
        assert_eq!(round(f64::INFINITY), f64::INFINITY);
        assert_eq!(round(f64::NEG_INFINITY), f64::NEG_INFINITY);

        let nz = round(-0.0);
        assert_eq!(nz, 0.0);
        assert!(nz.is_sign_negative());

        let half_neg = round(-0.5);
        assert_eq!(half_neg, 0.0);
        assert!(half_neg.is_sign_negative());

        let small_neg = round(-0.25);
        assert_eq!(small_neg, 0.0);
        assert!(small_neg.is_sign_negative());

        assert_eq!(round(-0.5000000000000001), -1.0);
        assert_eq!(round(-1.5), -1.0);
        assert_eq!(round(-1.5000000000000002), -2.0);
        assert_eq!(round(0.49999999999999994), 0.0);
        assert!(round(0.49999999999999994).is_sign_positive());
        assert_eq!(round(0.5), 1.0);
        assert_eq!(round(1.5), 2.0);
    }

    #[test]
    fn parse_number_handles_hex_whitespace_infinity_and_invalid() {
        assert_eq!(parse_number(""), 0.0);
        assert_eq!(parse_number("\u{feff}\u{00a0}\t\n "), 0.0);
        assert_eq!(parse_number("  0x10 \u{3000}"), 16.0);
        assert_eq!(parse_number("0Xff"), 255.0);
        assert_eq!(parse_number("0b1010"), 10.0);
        assert_eq!(parse_number("0o17"), 15.0);
        assert_eq!(parse_number("Infinity"), f64::INFINITY);
        assert_eq!(parse_number("+Infinity"), f64::INFINITY);
        assert_eq!(parse_number("-Infinity"), f64::NEG_INFINITY);
        assert!(parse_number("-0").is_sign_negative());
        assert_eq!(parse_number(".5"), 0.5);
        assert_eq!(parse_number("1e-2"), 0.01);
        assert!(parse_number("inf").is_nan());
        assert!(parse_number("infinity").is_nan());
        assert!(parse_number("NaN").is_nan());
        assert!(parse_number("-0x10").is_nan());
        assert!(parse_number("0x").is_nan());
        assert!(parse_number("abc").is_nan());
    }

    #[test]
    fn number_word_wraps_to_u32() {
        assert_eq!(number_word(f64::NAN), 0);
        assert_eq!(number_word(-0.0), 0);
        assert_eq!(number_word(-1.0), u32::MAX);
        assert_eq!(number_word(4294967296.0 + 42.9), 42);
    }
}

//! Numeric color grammar and the bounded 256-entry result cache.
//! Named color parsing is a host capability; results commit only after that
//! lookup succeeds, preserving callback/reentry and failure ordering.
use super::Compute;
use crate::numeric;

pub(super) fn whitespace(c: char) -> bool {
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

fn number(s: &str) -> f64 {
    numeric::parse_number(s)
}

fn numeric(s: &str) -> Option<Vec<f64>> {
    if s == "transparent" {
        return Some(vec![0.; 4]);
    }
    if let Some(hex) = s.strip_prefix('#') {
        if matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            let expanded = if hex.len() <= 4 {
                hex.chars().flat_map(|c| [c, c]).collect::<String>()
            } else {
                hex.to_owned()
            };
            return Some(
                (0..4)
                    .map(|i| {
                        if i == 3 && expanded.len() == 6 {
                            255.
                        } else {
                            u8::from_str_radix(&expanded[i * 2..i * 2 + 2], 16).unwrap() as f64
                        }
                    })
                    .collect(),
            );
        }
    }
    let lower = s.to_ascii_lowercase();
    let body = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))?
        .strip_suffix(')')?;
    let parts = body
        .split(',')
        .map(|p| p.trim_matches(whitespace))
        .collect::<Vec<_>>();
    if !(parts.len() == 3 || parts.len() == 4)
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit() || c == b'.'))
    {
        return None;
    }
    Some(vec![
        number(parts[0]),
        number(parts[1]),
        number(parts[2]),
        numeric::round(number(parts.get(3).copied().unwrap_or("1")) * 255.),
    ])
}

pub(super) fn run(c: &mut Compute, v: &[f64], input: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() % 2 != 0 || v.is_empty() {
        return Err("Invalid UI color packet".into());
    }
    let key = input
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect::<Vec<_>>();
    let result = match v[0] as u32 {
        0 => {
            if let Some(value) = c.text_colors.get(&key) {
                let mut out = vec![1.];
                out.extend(value);
                out
            } else if let Some(value) = numeric(&String::from_utf16_lossy(&key)) {
                let mut out = vec![2.];
                out.extend(value);
                out
            } else {
                vec![0.]
            }
        }
        1 => {
            let clear = c.text_colors.len() >= 256;
            if clear {
                c.text_colors.clear();
            }
            c.text_colors.insert(key, v[1..].to_vec());
            vec![if clear { 1. } else { 0. }]
        }
        2 => {
            c.text_colors.clear();
            vec![]
        }
        3 => {
            c.text_colors.insert(key, v[1..].to_vec());
            vec![]
        }
        4 => vec![if c.text_colors.remove(&key).is_some() {
            1.
        } else {
            0.
        }],
        5 => {
            let string = String::from_utf16_lossy(&key);
            let text = string.trim_matches(whitespace);
            let values = if text.is_empty() {
                vec![0.]
            } else {
                text.split(whitespace)
                    .filter(|v| !v.is_empty())
                    .map(number)
                    .collect::<Vec<_>>()
            };
            if values.len() == 4 {
                vec![1., values[1], values[2], values[3], values[0] / 255.]
            } else {
                vec![0.]
            }
        }
        6 => vec![c.text_colors.len() as f64],
        _ => return Err("Unknown UI color command".into()),
    };
    Ok(result.into_iter().flat_map(f64::to_le_bytes).collect())
}
// The color parser keeps the restricted numeric grammar, invalid-token NaN
// behavior and clear-at-256 cache; keep lexical, reentry and cache ordering
// unchanged.

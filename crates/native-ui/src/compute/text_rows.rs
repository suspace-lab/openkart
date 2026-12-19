//! Original NativeUI label rows and glyph positions, borrowing the same font
//! registry. Pinned FreeType alpha/metric generation remains a host capability.
use super::{integer, Compute, Font};

fn words(input: &[u8]) -> Result<Vec<u16>, String> {
    if input.len() % 2 != 0 {
        return Err("Invalid UI UTF16 packet".into());
    }
    Ok(input
        .chunks_exact(2)
        .map(|v| u16::from_le_bytes(v.try_into().unwrap()))
        .collect())
}

fn output(values: Vec<f64>) -> Vec<u8> {
    values.into_iter().flat_map(f64::to_le_bytes).collect()
}

fn codes(units: &[u16], stop: bool) -> Vec<u32> {
    let mut result = vec![];
    let mut at = 0;
    while at < units.len() {
        let first = units[at];
        if stop && first == 0 {
            break;
        }
        let value = if (0xd800..=0xdbff).contains(&first)
            && at + 1 < units.len()
            && (0xdc00..=0xdfff).contains(&units[at + 1])
        {
            at += 1;
            0x10000 + ((first as u32 - 0xd800) << 10) + units[at] as u32 - 0xdc00
        } else {
            first as u32
        };
        result.push(value);
        at += 1;
    }
    result
}

fn whitespace(c: char) -> bool {
    super::text_colors::whitespace(c)
}

fn bits(units: &[u16]) -> u32 {
    String::from_utf16_lossy(units)
        .split(|c: char| whitespace(c) || c.is_ascii_punctuation())
        .fold(0, |v, token| {
            v | match token {
                "left" => 1,
                "right" => 2,
                "hcenter" => 4,
                "top" => 16,
                "bottom" => 32,
                "vcenter" => 64,
                "center" => 68,
                _ => 0,
            }
        })
}

fn origin(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    used: f64,
    text_height: f64,
    bits: u32,
) -> [f64; 2] {
    [
        (x + if bits & 4 != 0 {
            ((width - used) / 2.).floor()
        } else if bits & 2 != 0 {
            width - used
        } else {
            0.
        })
        .floor(),
        // Native Label vertical alignment skips centring when the authored
        // rectangle is no taller than the text.
        (y + if bits & 0x10 != 0 || height <= text_height {
            0.
        } else if bits & 32 != 0 {
            height - text_height
        } else if bits & 64 != 0 {
            ((height - text_height) / 2.).floor()
        } else {
            0.
        })
        .floor(),
    ]
}

fn measure(c: &Compute, id: u32, units: &[u16]) -> Result<f64, String> {
    let mut width = 0.;
    for code in codes(units, false) {
        width += c.advance(id, code)? as f64;
    }
    Ok(width)
}

pub(super) fn run(c: &mut Compute, v: &[f64], input: &[u8]) -> Result<Vec<u8>, String> {
    let mode = v
        .first()
        .copied()
        .ok_or_else(|| "Missing UI text command".to_string())? as u32;
    if mode == 8 {
        if v.len() != 3 {
            return Err("Invalid caret origin".into());
        }
        return Ok(output(vec![v[1] + v[2]]));
    }
    if mode == 10 {
        let id = integer(
            v.get(1)
                .copied()
                .ok_or_else(|| "Missing font diagnostics".to_string())?,
            u32::MAX as usize,
        )? as u32;
        return match c.fonts.get(&id) {
            Some(Font::Face {
                advances,
                glyphs,
                advance_leases,
                ..
            }) => Ok(output(vec![
                advances.len() as f64,
                glyphs.len() as f64,
                advance_leases.len() as f64,
            ])),
            _ => Err("Not a native face".into()),
        };
    }
    if mode == 7 {
        if v.len() != 2 {
            return Err("Invalid glyph lease release".into());
        }
        c.end_advances(integer(v[1], u32::MAX as usize)? as u32);
        return Ok(vec![]);
    }
    if mode == 3 {
        if v.len() != 4 {
            return Err("Invalid glyph size".into());
        }
        return Ok(output(vec![v[1] * v[3], v[2] * v[3]]));
    }
    let units = words(input)?;
    if mode == 11 {
        if v.len() != 7
            || integer(v[3], 1024 * 1024)? != units.len()
            || v[2] < 0.
            || v[4] < 0.
            || ![0., 1.].contains(&v[5])
            || ![0., 1.].contains(&v[6])
        {
            return Err("Invalid wrapped text measurement".into());
        }
        let id = integer(v[1], u32::MAX as usize)? as u32;
        let literal = v[5] == 1.;
        let include_text = v[6] == 1.;
        let text =
            codes(&units, false)
                .into_iter()
                .map(|code| if !literal && code == 124 { 10 } else { code });
        let mut rows = 1;
        let mut wrapped = if include_text {
            vec![Vec::new()]
        } else {
            Vec::new()
        };
        crate::tree_paint::wrap_rows(
            text,
            10,
            32,
            v[2],
            false,
            |code| c.advance(id, code).map(|advance| advance as f64),
            |symbol| match symbol {
                Some(code) if include_text => wrapped.last_mut().unwrap().push(code),
                Some(_) => (),
                None => {
                    rows += 1;
                    if include_text {
                        wrapped.push(Vec::new());
                    }
                }
            },
        )?;
        let mut result = vec![rows as f64 * v[4]];
        for row in wrapped {
            result.push(row.len() as f64);
            result.extend(row.into_iter().map(f64::from));
        }
        return Ok(output(result));
    }
    if mode == 6 {
        if v.len() != 3 || integer(v[2], 1024 * 1024)? != units.len() {
            return Err("Invalid glyph lease".into());
        }
        c.begin_advances(
            integer(v[1], u32::MAX as usize)? as u32,
            codes(&units, true),
        )?;
        return Ok(vec![]);
    }
    if mode == 9 {
        let b = bits(&units);
        return Ok(output(vec![if b & 4 != 0 {
            1.
        } else if b & 2 != 0 {
            2.
        } else {
            0.
        }]));
    }
    if mode == 5 {
        return Ok(output(vec![
            units.iter().position(|c| *c == 0).unwrap_or(units.len()) as f64,
        ]));
    }
    if mode == 4 {
        if v.len() != 5 || integer(v[4], 1024 * 1024)? != units.len() {
            return Err("Invalid glyph positions".into());
        }
        let id = integer(v[1], u32::MAX as usize)? as u32;
        let mut offset = 0.;
        let mut out = vec![];
        for code in codes(&units, true) {
            let width = c.advance(id, code)? as f64;
            out.extend([code as f64, offset, width, v[2] + offset * v[3]]);
            offset += width;
        }
        return Ok(output(out));
    }
    if v.len() != 11 {
        return Err("Invalid label row packet".into());
    }
    let id = integer(v[1], u32::MAX as usize)? as u32;
    let text_len = integer(v[8], 1024 * 1024)?;
    let prefix_len = integer(v[9], 1024 * 1024)?;
    let align_len = integer(v[10], 1024 * 1024)?;
    if units.len() != text_len + prefix_len + align_len {
        return Err("Invalid label UTF16 shape".into());
    }
    let text = &units[..text_len];
    let prefix = &units[text_len..text_len + prefix_len];
    let align = bits(&units[text_len + prefix_len..]);
    let literal = v[7] != 0.;
    if mode == 0 {
        let lines = text
            .split(|c| *c == 10 || !literal && *c == 124)
            .collect::<Vec<_>>();
        let mut y = origin(0., v[4], 0., v[6], 0., lines.len() as f64 * v[2], align)[1];
        let mut out = vec![lines.len() as f64];
        for line in lines {
            out.extend([y, line.len() as f64]);
            out.extend(line.iter().map(|v| *v as f64));
            y += v[2];
        }
        return Ok(output(out));
    }
    let split = literal && !prefix.is_empty() && text.starts_with(prefix);
    if mode == 1 {
        let mut request = codes(text, false);
        if split {
            request.extend(codes(prefix, false));
        }
        c.begin_advances(id, request.clone())?;
        return Ok(output(
            request
                .into_iter()
                .filter(|v| *v != 0)
                .map(|v| v as f64)
                .collect(),
        ));
    }
    if mode != 2 {
        return Err("Unknown label command".into());
    }
    let used = measure(c, id, text)?;
    let xy = origin(v[3], v[4], v[5], v[2], used, v[2], align);
    let width = if split { measure(c, id, prefix)? } else { 0. };
    let first = if split { prefix } else { &[] };
    let suffix = if split { &text[prefix.len()..] } else { text };
    let mut out = vec![
        xy[0],
        xy[1],
        used,
        width,
        xy[0] + width,
        used - width,
        first.len() as f64,
        suffix.len() as f64,
    ];
    out.extend(first.iter().chain(suffix).map(|v| *v as f64));
    Ok(output(out))
}
// Keep per-line glyph capability calls and draw ordering; immutable advances
// belong to the pinned font owner. Batch or shaping changes must preserve
// UTF-16 prefix splits, callback phases and cached FreeType behavior for long
// text and reentry.

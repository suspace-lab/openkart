//! Authored road string grammar. Prefixes parse as authored decimal numbers,
//! character indices follow UTF-16 code units, and values round to f32.
//! Non-ASCII surface identifiers are literal track-format tokens from
//! user-supplied track files and are intentionally preserved.
use crate::{is_unicode_space, parse_decimal_number, rounded as f, ResourceFloat, Result};
use serde_json::{json, Value};

fn value(number: f64) -> Value {
    ResourceFloat((number as f32).to_bits()).into()
}
fn number(text: &str) -> f64 {
    let bytes = text.trim_start_matches(is_unicode_space).as_bytes();
    let mut at = 0;
    if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        at += 1;
    }
    let start = at;
    while bytes.get(at).is_some_and(u8::is_ascii_digit) {
        at += 1;
    }
    let mut digits = at - start;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        digits += at - start;
    }
    if digits == 0 {
        return 0.;
    }
    if matches!(bytes.get(at), Some(b'e') | Some(b'E')) {
        let exponent = at;
        at += 1;
        if matches!(bytes.get(at), Some(b'+') | Some(b'-')) {
            at += 1;
        }
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        if at == start {
            at = exponent;
        }
    }
    let parsed = std::str::from_utf8(&bytes[..at])
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(f64::NAN);
    if parsed.is_finite() {
        f(parsed)
    } else {
        0.
    }
}
fn code(units: &[u16], index: f64) -> f64 {
    let index = if index.is_nan() { 0. } else { index.trunc() };
    if !index.is_finite() || index < 0. || index >= units.len() as f64 {
        f64::NAN
    } else {
        units[index as usize] as f64
    }
}
fn jump(units: &[u16], whole: f64, fraction: f64) -> f64 {
    let a = f(f(code(units, whole) - 48.) * f(20.));
    let b = f(f(code(units, fraction) - 48.) * f(2.));
    f(a + b)
}
fn slice_number(units: &[u16], start: usize, end: usize) -> f64 {
    number(&String::from_utf16_lossy(
        &units[start.min(units.len())..end.min(units.len())],
    ))
}
fn decode(surface: &str, auxiliary: &Value) -> Value {
    let units = surface.encode_utf16().collect::<Vec<_>>();
    let len = units.len();
    let at = |i: usize| units.get(i).copied();
    let mut kind = 0;
    let mut strength = 0.;
    let mut forward = 0.;
    let mut valid = false;
    let mut target = auxiliary.clone();
    let mut auxiliary_target = true;
    if surface.starts_with("BH") && at(4) == Some(46) {
        kind = 1;
        strength = slice_number(&units, 3, 6);
        target = json!({"x":value(slice_number(&units,7,10)),"y":value(slice_number(&units,15,18)),"z":value(f(-slice_number(&units,11,14)))});
        auxiliary_target = false;
    } else if surface.starts_with("MZ") && at(4) == Some(46) {
        kind = 2;
        strength = slice_number(&units, 3, 6);
        target = json!({"x":value(slice_number(&units,7,10)),"y":0,"z":value(f(-slice_number(&units,11,14)))});
        auxiliary_target = false;
    } else if len == 5 && surface.starts_with("BS") && at(3) == Some(46) {
        kind = 3;
        strength = f(f(
            f(f(code(&units, 2.) - 48.) * 10000.) + f(f(code(&units, 4.) - 48.) * 1000.)
        ) * 3.);
    } else if len >= 5 && surface.starts_with("JM") {
        kind = 4;
        if len == 9 && at(3) == Some(46) && at(5) == Some(47) && at(7) == Some(46) {
            strength = jump(&units, 2., 4.);
            forward = jump(&units, 6., 8.);
            valid = true;
        } else if at(3) == Some(46) {
            strength = jump(&units, 2., 4.);
            forward = strength;
            valid = true;
        }
    } else if surface.starts_with("DJ") {
        kind = 5;
        let tail = String::from_utf16_lossy(&units[2.min(len)..]);
        let parts = tail.split('/').collect::<Vec<_>>();
        if parts.len() >= 3 {
            target = json!({"x":value(number(parts[0])),"y":value(number(parts[2])),"z":value(f(-number(parts[1])))});
            valid = true;
            auxiliary_target = false;
        }
    }
    json!({"kind":kind,"strength":value(strength),"forward":value(forward),"valid":valid,"target":target,"targetIsAuxiliary":auxiliary_target})
}
pub fn run(operation: &str, input: &Value) -> Result<Value> {
    if operation == "roadNumber" {
        return Ok(
            json!({"value":value(number(input["text"].as_str().ok_or("Road number text missing")?))}),
        );
    }
    if operation == "jumpRoad" {
        let units = input["text"]
            .as_str()
            .ok_or("Road jump text missing")?
            .encode_utf16()
            .collect::<Vec<_>>();
        let index = |name: &str| {
            input[name]
                .as_str()
                .and_then(parse_decimal_number)
                .unwrap_or(f64::NAN)
        };
        return Ok(json!({"value":value(jump(&units,index("whole"),index("fraction")))}));
    }
    let surface = input["surface"].as_str().ok_or("Road surface missing")?;
    let decoded = decode(surface, &input["auxiliary"]);
    if operation == "decodeRoad" {
        return Ok(decoded);
    }
    if operation != "encodeRoad" {
        return Err("Unsupported road grammar operation".into());
    }
    let units = surface.encode_utf16().collect::<Vec<_>>();
    let len = units.len();
    let at = |i: usize| units.get(i).copied();
    let kind = decoded["kind"].as_u64().unwrap_or(0);
    let tag = if surface.is_empty() {
        0
    } else if surface == "리셋" {
        1
    } else if kind == 3 {
        2
    } else if surface.starts_with("MR") {
        3
    } else if surface.starts_with("HW") {
        4
    } else if kind == 1 {
        5
    } else if kind == 2 {
        6
    } else if kind == 4 {
        7
    } else if kind == 5 {
        8
    } else if surface == "slip" {
        9
    } else if surface == "dirt" {
        10
    } else if surface == "bcharge" {
        11
    } else if len == 5 && surface.starts_with("DF") && at(3) == Some(46) {
        12
    } else if surface == "점프" {
        13
    } else {
        14
    };
    let drag = if tag == 12 {
        f(f(code(&units, 2.) - 48.) + f(f(code(&units, 4.) - 48.) * f(0.1)))
    } else {
        1.
    };
    Ok(json!([
        tag,
        decoded["strength"],
        if input["movable"] == true { 1 } else { 0 },
        if input["rail"].as_str().is_some_and(|s| !s.is_empty()) {
            1
        } else {
            0
        },
        decoded["forward"],
        if decoded["valid"] == true { 1 } else { 0 },
        decoded["target"]["x"],
        decoded["target"]["y"],
        decoded["target"]["z"],
        value(drag),
        // Keep authored failure contact independent of the ordinary road kind.
        // `retire` has no numerical force; both it and reset must be observed
        // by the license owner before automatic recovery moves the kart.
        if matches!(surface, "retire" | "리셋") {
            1
        } else {
            0
        },
        0
    ]))
}

#[cfg(test)]
mod contact_tests {
    use super::*;
    #[test]
    fn authored_failure_contact_does_not_change_the_road_force_kind() {
        for (surface, kind, forbidden) in [
            ("retire", 14, 1),
            ("리셋", 1, 1),
            ("pit", 14, 0),
            ("", 0, 0),
            ("slip", 9, 0),
        ] {
            let row = run(
                "encodeRoad",
                &json!({"surface":surface,"auxiliary":{},"movable":false}),
            )
            .unwrap();
            assert_eq!(row[0], kind);
            assert_eq!(row[10], forbidden);
            assert_eq!(row.as_array().unwrap().len(), 12);
        }
    }
}
// Authored road numbers accept a numeric prefix and index characters by UTF-16
// code unit. Each nested value rounds to f32 at its authored step so accepted
// malformed tags and negative zero remain stable.

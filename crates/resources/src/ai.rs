//! AI XML, frozen server packet and KAP resource numerics.
use crate::{
    is_unicode_space, parse_decimal_number, rounded as f, text_xml_root, ResourceFloat, Result,
};
use serde_json::{json, Value};

fn val(v: f64) -> Value {
    ResourceFloat((v as f32).to_bits()).into()
}
fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == name)?["value"]
        .as_str()
}
fn children<'a>(node: &'a Value, name: &str) -> Vec<&'a Value> {
    node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|node| node["name"] == name)
        .collect()
}
fn positive(node: &Value, name: &str) -> Result<f64> {
    let number = attr(node, name)
        .filter(|s| !s.trim_matches(is_unicode_space).is_empty())
        .and_then(parse_decimal_number)
        .map(f)
        .filter(|v| v.is_finite() && *v > 0.)
        .ok_or_else(|| format!("invalid AI parameter {name}"))?;
    Ok(number)
}
pub fn parameters(bytes: &[u8]) -> Result<Value> {
    let root = &text_xml_root(bytes, false)?;
    let settings = children(root, "setting");
    if root["name"] != "basicAi" || settings.len() != 1 {
        return Err("AI parameters require a unique setting element".into());
    }
    let node = settings[0];
    let corner = positive(node, "conerLow")?;
    let down = positive(node, "collideSpeedDown")?;
    let gap = positive(node, "boosterCheckGap")?;
    if corner > 1. || down > 1. || gap.fract() != 0. || gap > 9007199254740991. {
        return Err("AI parameter value out of range".into());
    }
    Ok(
        json!({"acceleration":val(positive(node,"accel")?),"collideFactor":val(positive(node,"collideFactor")?),"cornerLow":val(corner),"speedFactor":val(positive(node,"speedVal")?),"boosterCheckGap":val(gap),"collideSpeedDown":val(down),"collideMass":val(positive(node,"collideMass")?),"channels":{"S4":val(positive(node,"S4")?),"S7":val(positive(node,"S7")?)}}),
    )
}
pub fn target_ranks(bytes: &[u8], riders: u32) -> Result<Value> {
    if !(2..=8).contains(&riders) {
        return Err("invalid AI rider count".into());
    }
    let root = &text_xml_root(bytes, false)?;
    let target = children(root, "targetRank");
    let item = target
        .first()
        .map(|node| children(node, "item"))
        .unwrap_or_default();
    let sets = item
        .first()
        .map(|node| children(node, "rankSet"))
        .unwrap_or_default();
    let ranks = sets
        .get(riders as usize - 2)
        .map(|node| children(node, "rank"))
        .unwrap_or_default();
    if ranks.len() != riders as usize - 1 {
        return Err("AI target-rank table is incomplete".into());
    }
    ranks
        .iter()
        .map(|node| {
            let rank = attr(node, "lv")
                .filter(|s| !s.trim_matches(is_unicode_space).is_empty())
                .and_then(parse_decimal_number)
                .filter(|v| v.is_finite() && v.fract() == 0. && *v >= 0. && *v < (riders as f64))
                .ok_or("invalid AI target rank")?;
            Ok(rank.into())
        })
        .collect::<Result<Vec<Value>>>()
        .map(Value::Array)
}
pub fn freeze(input: &Value) -> Result<Value> {
    let packet = input["packet"]
        .as_array()
        .ok_or("invalid frozen AI parameters")?;
    let mut p = Vec::new();
    for value in packet {
        let value = value
            .as_f64()
            .filter(|v| f(*v).is_finite() && *v > 0.)
            .ok_or("invalid frozen AI parameters")?;
        p.push(value)
    }
    let parameters = &input["parameters"];
    let channel = input["channel"]
        .as_str()
        .ok_or("invalid frozen AI parameters")?;
    let factor = parameters["channels"][channel]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or("invalid frozen AI parameters")?;
    let target = input["targetRank"]
        .as_f64()
        .filter(|v| v.is_finite() && v.fract() == 0. && (0. ..=7.).contains(v))
        .ok_or("invalid frozen AI parameters")?;
    if p.len() < 4 {
        return Err("invalid AI speed or booster duration".into());
    }
    let speed_factor = parameters["speedFactor"].as_f64().unwrap_or(f64::NAN);
    let speed = f(f(f(f(p[0]) * f(p[1])) * speed_factor) * factor);
    let duration = f(p[2]).trunc();
    if !speed.is_finite() || speed <= 0. || duration < 1. || duration > u32::MAX as f64 {
        return Err("invalid AI speed or booster duration".into());
    }
    let mut out = parameters.clone();
    out["baseSpeed"] = val(speed);
    out["boosterDuration"] = duration.into();
    out["boosterAccelerationMultiplier"] = val(f(p[3]));
    out["targetRank"] = target.into();
    Ok(out)
}
fn word(bytes: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..offset + 4)
            .ok_or("AI route point array out of bounds")?
            .try_into()
            .unwrap(),
    ))
}

pub struct PathPoint {
    pub position: [f64; 3],
    pub direction: [f64; 3],
}

pub struct AiPath {
    pub header_byte: u8,
    pub points: Vec<PathPoint>,
    pub lap_markers: Vec<usize>,
}

/// Decode KAP coordinates once, keeping the authored f32 rounding and signed zero.
pub fn decode_path(bytes: &[u8], expected: u32) -> Result<AiPath> {
    if bytes.len() < 4 || word(bytes, 0)? as usize != bytes.len() - 4 {
        return Err("invalid AI route container length".into());
    }
    let data = openkart_archive::krdata::decode(&bytes[4..])?;
    let hash = |name: &str| openkart_archive::checksum(name.as_bytes(), 0);
    if data.len() < 21
        || word(&data, 0)? != hash("AiPathHeader")
        || word(&data, 9)? != hash("AiPath")
    {
        return Err("invalid AI route object identity".into());
    }
    let track = word(&data, 4)?;
    if track != expected {
        return Err("AI route does not match track identity".into());
    }
    let count = word(&data, 13)? as usize;
    let marker = count
        .checked_mul(12)
        .and_then(|n| n.checked_add(17))
        .ok_or("AI route point array out of bounds")?;
    if marker.checked_add(4).is_none_or(|end| end > data.len()) {
        return Err("AI route point array out of bounds".into());
    }
    let mut positions = Vec::with_capacity(count);
    for i in 0..count {
        let p = std::array::from_fn::<_, 3, _>(|axis| {
            f32::from_bits(word(&data, 17 + i * 12 + axis * 4).unwrap()) as f64
        });
        if p.iter().any(|v| !v.is_finite()) {
            return Err("invalid AI route coordinate".into());
        }
        positions.push(p)
    }
    let markers = word(&data, marker)? as usize;
    if markers
        .checked_mul(2)
        .and_then(|n| n.checked_add(marker + 4))
        != Some(data.len())
    {
        return Err("invalid AI lap-marker length".into());
    }
    let mut laps = Vec::with_capacity(markers);
    for i in 0..markers {
        let m = i16::from_le_bytes(
            data[marker + 4 + i * 2..marker + 6 + i * 2]
                .try_into()
                .unwrap(),
        );
        if m < 0
            || m as usize >= count
            || laps.last().is_some_and(|previous| (m as usize) < *previous)
        {
            return Err("invalid AI lap-marker range".into());
        }
        laps.push(m as usize)
    }
    let mut points = Vec::with_capacity(count);
    for i in 0..count {
        let direction = if i + 1 == count {
            [0.; 3]
        } else {
            let d = std::array::from_fn::<_, 3, _>(|axis| {
                f(positions[i + 1][axis] - positions[i][axis])
            });
            let length = f(f(f(f(d[0] * d[0]) + f(d[1] * d[1])) + f(d[2] * d[2])).sqrt());
            if length == 0. {
                d
            } else {
                d.map(|v| f(v / length))
            }
        };
        if direction.iter().any(|v| !v.is_finite()) {
            return Err("invalid AI route direction".into());
        }
        points.push(PathPoint {
            position: positions[i],
            direction,
        });
    }
    Ok(AiPath {
        header_byte: data[8],
        points,
        lap_markers: laps,
    })
}

/// JSON projection for resource inspection.
pub fn path(bytes: &[u8], expected: u32) -> Result<Value> {
    let path = decode_path(bytes, expected)?;
    let v = |p: [f64; 3]| json!({"x":val(p[0]),"y":val(p[1]),"z":val(p[2])});
    let points: Vec<_> = path
        .points
        .iter()
        .map(|p| json!({"position":v(p.position),"direction":v(p.direction)}))
        .collect();
    Ok(
        json!({"trackHash":expected,"headerByte":path.header_byte,"points":points,"lapMarkers":path.lap_markers}),
    )
}
// AI parameter and route calculations round each staged product, square root
// and division to f32. UTF-16 name hashing and KRData decoding are shared with
// the archive layer; keep these rounding points explicit so route headings and
// frozen speeds stay deterministic across platforms.

#[cfg(test)]
mod tests {
    use super::*;

    fn kap(last: i16, x: f32) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(openkart_archive::checksum(b"AiPathHeader", 0).to_le_bytes());
        data.extend(42u32.to_le_bytes());
        data.push(7);
        data.extend(openkart_archive::checksum(b"AiPath", 0).to_le_bytes());
        data.extend(19u32.to_le_bytes());
        for i in 0..19 {
            let position = if i == 0 { [x, 0., 0.] } else { [3., 4., 0.] };
            data.extend(position.into_iter().flat_map(f32::to_le_bytes));
        }
        data.extend(2u32.to_le_bytes());
        data.extend(0i16.to_le_bytes());
        data.extend(last.to_le_bytes());
        let mut bytes = (data.len() as u32 + 6).to_le_bytes().to_vec();
        bytes.extend([83, 0]);
        bytes.extend(openkart_archive::checksum(&data, 0).to_le_bytes());
        bytes.extend(data);
        bytes
    }

    #[test]
    fn kap_keeps_signed_zero_rounded_directions_and_lap_markers() {
        let bytes = kap(18, -0.);
        let decoded = decode_path(&bytes, 42).unwrap();
        assert_eq!(decoded.points.len(), 19);
        assert_eq!(decoded.points[0].position[0].to_bits(), (-0.0f64).to_bits());
        assert_eq!(
            decoded.points[0].direction,
            [0.6f32 as f64, 0.8f32 as f64, 0.]
        );
        assert_eq!(decoded.points[1].direction, [0.; 3]);
        assert_eq!(decoded.points[18].direction, [0.; 3]);
        assert_eq!(decoded.lap_markers, [0, 18]);

        let report = path(&bytes, 42).unwrap();
        assert_eq!(report["trackHash"], 42);
        assert_eq!(report["headerByte"], 7);
        assert_eq!(report["lapMarkers"], json!([0, 18]));
        assert_eq!(report["points"][0]["direction"]["x"], 0.6f32 as f64);
        assert!(decode_path(&bytes, 43).is_err());
        assert!(decode_path(&bytes[1..], 42).is_err());
        assert!(decode_path(&kap(19, 0.), 42).is_err());
        assert!(decode_path(&kap(18, f32::INFINITY), 42).is_err());
    }
}

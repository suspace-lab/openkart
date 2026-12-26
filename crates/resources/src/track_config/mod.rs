//! Cold track configuration semantics. XML parsing and byte I/O are outside
//! this owner; attribute selection, validation and f32 conversion are native.
use crate::{parse_decimal_number, resource_number, track_admission, track_summary, Result};
use serde_json::{json, Value};

mod advertisements;
mod flag_course;
pub use advertisements::theme_directories as advertisement_theme_directories;
pub use advertisements::{
    p2626_advertisement_directories, p3563_advertisement_directories, P2626_ADVERTISEMENT_CONFIG,
    P3563_ADVERTISEMENT_COMMON, P3563_ADVERTISEMENT_GENERAL,
};
pub(crate) use flag_course::{
    read_graph as flag_course_from_asset, read_parsed as flag_course_from_track,
};

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn attr<'a>(node: &'a Value, name: &str, exact: bool) -> Result<Option<&'a str>> {
    let mut found = None;
    for a in list(&node["attributes"]) {
        let n = text(&a["name"]);
        if n == name {
            if exact && found.is_some() {
                return Err(format!(
                    "{} contains duplicate {} attribute",
                    text(&node["name"]),
                    name
                ));
            }
            found = Some(text(&a["value"]));
            if !exact {
                break;
            }
        }
    }
    Ok(found)
}
fn boolean(node: &Value, name: &str) -> Result<bool> {
    match attr(node, name, true)? {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(v) => Err(format!(
            "{} {}={} is not an exact boolean",
            text(&node["name"]),
            name,
            v
        )),
    }
}
fn find<'a>(root: &'a Value, filename: &str) -> Result<Option<&'a Value>> {
    if root["name"] != "trackInfo" {
        return Err(format!(
            "track config root must be trackInfo, got {}",
            text(&root["name"])
        ));
    }
    let mut found = None;
    for child in list(&root["children"]) {
        if attr(child, "filename", true)? == Some(filename) {
            if found.is_some() {
                return Err(format!("track config filename={} is not unique", filename));
            }
            found = Some(child)
        }
    }
    if found.is_some_and(|v| v["name"] != "track") {
        return Err(format!(
            "matched node for filename={} is not track",
            filename
        ));
    }
    Ok(found)
}
fn child<'a>(track: Option<&'a Value>, filename: &str, name: &str) -> Result<Option<&'a Value>> {
    let mut found = None;
    if let Some(track) = track {
        for c in list(&track["children"]) {
            if c["name"] == name {
                if found.is_some() {
                    return Err(format!(
                        "track config filename={} contains duplicate {}",
                        filename, name
                    ));
                }
                found = Some(c)
            }
        }
    }
    Ok(found)
}
fn numeric(value: &Value) -> f64 {
    resource_number(value).unwrap_or(0.)
}
fn number(s: &str) -> f64 {
    parse_decimal_number(s).unwrap_or(f64::NAN)
}
fn display(n: f64) -> String {
    ryu_js::Buffer::new().format(n).to_owned()
}
fn float(n: f64) -> Value {
    let n = n as f32;
    if n.is_finite() {
        json!(n as f64)
    } else {
        json!({"$float32":n.to_bits()})
    }
}
fn rail_float(node: &Value, name: &str, fallback: f64) -> f64 {
    let value = attr(node, name, false)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .map(number)
        .filter(|n| n.is_finite())
        .unwrap_or(fallback);
    (value as f32) as f64
}
fn defaults() -> Value {
    let factor = 3.5999999046325684_f32;
    json!({"minVelocity":(50_f32/factor)as f64,"maxVelocity":(300_f32/factor)as f64,"accelFactor":1.,"resistFactor":1.,"gravityFactor":0.5})
}
pub fn run(operation: &str, input: &Value) -> Result<Value> {
    if operation.starts_with("admission") {
        return track_admission::run(operation, input);
    }
    let node = &input["node"];
    let name = text(&input["name"]);
    let filename = text(&input["filename"]);
    let root = &input["root"];
    Ok(match operation {
        "p2626Advertisements" => json!(p2626_advertisement_directories(root, text(&input["theme"]))?),
        "flagCourse" => json!(flag_course::read(input)?),
        op if op.starts_with("road") => return track_summary::rules(op, input),
        "exactAttribute" => attr(node, name, true)?
            .map(Value::from)
            .unwrap_or(Value::Null),
        "exactBoolean" => json!(boolean(node, name)?),
        "railFloat" => float(rail_float(node, name, numeric(&input["fallback"]))),
        "railVelocity" => float(
            (rail_float(node, name, numeric(&input["fallback"])) as f32 / 3.5999999046325684_f32)
                as f64,
        ),
        "rail" => {
            if text(&root["name"]).split('\0').next() != Some("railList") {
                return Err("rail.bml root is not a railList element".into());
            }
            let defaults = defaults();
            let mut records = Vec::new();
            for c in list(&root["children"]) {
                if text(&c["name"]).split('\0').next() != Some("rail") {
                    continue;
                }
                let mut v = defaults.clone();
                v["id"] = attr(c, "id", false)?.unwrap_or("").into();
                for n in ["minVelocity", "maxVelocity"] {
                    v[n] = float(
                        (rail_float(c, n, defaults[n].as_f64().unwrap()) as f32
                            / 3.5999999046325684_f32) as f64,
                    )
                }
                for (n, d) in [
                    ("accelFactor", 1.),
                    ("resistFactor", 1.),
                    ("gravityFactor", 0.5),
                ] {
                    v[n] = float(rail_float(c, n, d))
                }
                records.push(v)
            }
            json!({"records":records,"defaultConfig":defaults})
        }
        "selectRail" => list(&input["config"]["records"])
            .iter()
            .position(|r| r["id"] == input["id"])
            .map(|index| json!({"index":index}))
            .unwrap_or(Value::Null),
        "findTrack" => find(root, filename)?
            .map(|found| {
                json!(list(&root["children"])
                    .iter()
                    .position(|v| std::ptr::eq(v, found))
                    .unwrap())
            })
            .unwrap_or(Value::Null),
        "findWarp" => {
            let track = find(root, filename)?;
            let warp = child(track, filename, "warp")?;
            if let (Some(track), Some(warp)) = (track, warp) {
                json!({"track":list(&root["children"]).iter().position(|v|std::ptr::eq(v,track)).unwrap(),"warp":list(&track["children"]).iter().position(|v|std::ptr::eq(v,warp)).unwrap()})
            } else {
                Value::Null
            }
        }
        "warpEntryDuration" => json!(if child(find(root, filename)?, filename, "warp")?
            .map(|v| attr(v, "inType", true))
            .transpose()?
            .flatten()
            == Some("fairy")
        {
            10.
        } else {
            4.
        }),
        "warp" => {
            let Some(warp) = child(find(root, filename)?, filename, "warp")? else {
                return Ok(Value::Null);
            };
            let time = number(attr(warp, "outTime", true)?.unwrap_or("0"));
            let fov = number(attr(warp, "outFovBase", true)?.unwrap_or("0"));
            if !time.is_finite() || time.fract() != 0. || !(0. ..=4294967295.).contains(&time) {
                return Err(format!("warp outTime={} is not a u32", display(time)));
            }
            if !fov.is_finite() {
                return Err(format!(
                    "warp outFovBase={} is not a finite float",
                    display(fov)
                ));
            }
            let mut value = json!({"outTime":time as u32,"outFovAdjust":boolean(warp,"outFovAdjust")?,"outFovBase":float(fov)});
            for n in ["inType", "outType"] {
                if let Some(v) = attr(warp, n, true)? {
                    value[n] = v.into()
                }
            }
            value
        }
        "snow" => json!(filename == "track_xmas" || filename == "track_xmas_rvs"),
        "weather" => {
            let snow = filename == "track_xmas" || filename == "track_xmas_rvs";
            let track = if root.is_null() && input["authoritativeAbsence"] == true {
                None
            } else {
                find(root, filename)?
            };
            let rain = child(track, filename, "rainEffect")?;
            let lightning = input
                .get("lightningEffect")
                .filter(|node| node["name"] == "LightningEffect")
                .or(child(track, filename, "LightningEffect")?);
            let enabled = rain
                .map(|v| boolean(v, "enable"))
                .transpose()?
                .unwrap_or(false);
            let start = rain
                .map(|v| boolean(v, "onStart"))
                .transpose()?
                .unwrap_or(false);
            let mut v =
                json!({"rainEnabled":enabled,"rainOnStart":enabled&&start,"snowEnabled":snow});
            if let Some(lightning) = lightning {
                let raw = attr(lightning, "rainVolume", true)?;
                let volume = raw.map(number).unwrap_or(0.2) as f32;
                if !volume.is_finite() {
                    return Err(format!(
                        "LightningEffect rainVolume={} is not a finite float",
                        raw.unwrap_or("undefined")
                    ));
                }
                if let Some(rect) = attr(lightning, "uvRect", true)? {
                    let values = rect.split_whitespace().map(number).collect::<Vec<_>>();
                    if values.len() != 4 || !values.iter().all(|n| n.is_finite()) {
                        return Err("LightningEffect uvRect requires four finite values".into());
                    }
                    v["lightningUvRect"] = json!(values);
                }
                v["lightningSound"] = lightning["text"].clone();
                v["rainVolume"] = json!(volume as f64)
            }
            v
        }
        _ => return Err("Unknown native track configuration operation".into()),
    })
}
// The XML projection preserves identity-compatible output for configuration
// consumers, including duplicate/first-attribute and null-name rules, the rail
// double fallback conversion, and the established error ordering.

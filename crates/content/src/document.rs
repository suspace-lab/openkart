use super::*;
use serde::{
    de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor},
    Deserialize,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

// First pass walks tokens without materializing any JSON object.
#[derive(Clone, Copy)]
struct Scan(u8);
impl<'de> DeserializeSeed<'de> for Scan {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Scan {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON value")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> std::result::Result<(), A::Error> {
        if self.0 == 64 {
            return Err(de::Error::custom("depth limit"));
        }
        let mut keys = BTreeSet::new();
        while let Some(k) = m.next_key::<String>()? {
            if !keys.insert(k) {
                return Err(de::Error::custom("duplicate member"));
            }
            m.next_value_seed(Scan(self.0 + 1))?;
        }
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> std::result::Result<(), A::Error> {
        if self.0 == 64 {
            return Err(de::Error::custom("depth limit"));
        }
        while a.next_element_seed(Scan(self.0 + 1))?.is_some() {}
        Ok(())
    }
    fn visit_bool<E>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
}
pub(crate) fn json(bytes: &[u8]) -> Result<Value> {
    let mut d = serde_json::Deserializer::from_slice(bytes);
    Scan(0)
        .deserialize(&mut d)
        .and_then(|_| d.end())
        .map_err(|e| {
            err(
                if e.to_string().starts_with("depth limit") {
                    LIMIT
                } else {
                    DOC
                },
                e.to_string(),
            )
        })?;
    serde_json::from_slice(bytes).map_err(|e| err(DOC, e.to_string()))
}

pub(crate) fn path(s: &str) -> Result<()> {
    let valid = s.len() <= 240
        && s.split('/').count() <= 12
        && s.split('/').all(|p| {
            let stem = p.split('.').next().unwrap();
            p.len() <= 96
                && p.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
                && !p.ends_with('.')
                && !matches!(stem, "con" | "prn" | "aux" | "nul")
                && !(stem.len() == 4
                    && (stem.starts_with("com") || stem.starts_with("lpt"))
                    && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        });
    check(valid, BAD_PATH, "Expected a safe lowercase relative path")
}
/// Qualified selectors are logical package keys, never filesystem paths.
pub fn qualified_id(value: &str) -> bool {
    value
        .split_once('/')
        .is_some_and(|(package, id)| pattern("packageId", package) && pattern("id", id))
}

fn pattern(role: &str, s: &str) -> bool {
    let id = |v: &str| {
        v.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && v.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'-'
                    || (role == "id" && b == b'_')
            })
    };
    match role {
        "id" => s.len() <= 48 && id(s),
        "packageId" => {
            s.len() <= 96
                && (2..=6).contains(&s.split('.').count())
                && s.split('.').all(|v| v.len() <= 31 && id(v))
        }
        "version" => {
            s.split('.').count() == 3
                && s.split('.').all(|v| {
                    (1..=5).contains(&v.len())
                        && (v == "0" || !v.starts_with('0'))
                        && v.bytes().all(|b| b.is_ascii_digit())
                })
        }
        "digest" => {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        }
        "text" => {
            !s.trim().is_empty()
                && s.chars().count() <= 128
                && !s.bytes().any(|b| b < 32 || b == 127)
        }
        "locale" => matches!(
            s.as_bytes(),
            [b'a'..=b'z', b'a'..=b'z'] | [b'a'..=b'z', b'a'..=b'z', b'-', b'A'..=b'Z', b'A'..=b'Z']
        ),
        "png" | "wav" | "glb" | "json" => s.rsplit_once('.').is_some_and(|(_, ext)| ext == role),
        _ => false,
    }
}
static SCHEMA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../docs/content-v1/schema.json")).unwrap()
});

// Only the vocabulary of the bundled source definitions is accepted.
// The package anyOf is checked after typing.
fn validate(v: &mut Value, s: &Value, role: &str, p: &str) -> Result<()> {
    let invalid = || err(DOC, format!("Expected {role}")).at(p);
    if let Some(r) = s["$ref"].as_str() {
        let name = r.strip_prefix("#/$defs/").unwrap();
        validate(v, &SCHEMA["$defs"][name], name, p)?;
        if s.get("pattern").is_some() && !pattern(role, v.as_str().unwrap()) {
            return Err(invalid());
        }
        return Ok(());
    }
    if let Some(choices) = s["enum"].as_array() {
        return choices.contains(v).then_some(()).ok_or_else(invalid);
    }
    if let Some(c) = s.get("const") {
        if v != c && !(c.is_number() && v.as_f64() == c.as_f64()) {
            return Err(invalid());
        }
        return Ok(());
    }
    match s["type"].as_str().unwrap() {
        "object" => {
            let obj = v.as_object_mut().ok_or_else(invalid)?;
            if role == "name" && obj.len() > 16 {
                return Err(invalid());
            }
            for key in s["required"].as_array().unwrap() {
                let k = key.as_str().unwrap();
                if !obj.contains_key(k) {
                    return Err(err(DOC, "Missing required field").at(&format!("{p}/{k}")));
                }
            }
            for (k, x) in obj {
                let ptr = format!("{p}/{}", k.replace('~', "~0").replace('/', "~1"));
                let sub = if role == "name" && pattern("locale", k) {
                    &s["additionalProperties"]
                } else {
                    s["properties"]
                        .get(k)
                        .ok_or_else(|| err(DOC, "Unknown field").at(&ptr))?
                };
                validate(x, sub, k, &ptr)?;
            }
        }
        "array" => {
            let a = v.as_array_mut().ok_or_else(invalid)?;
            if a.len() < s["minItems"].as_u64().unwrap_or(0) as usize {
                return Err(invalid());
            }
            if a.len() > s["maxItems"].as_u64().unwrap() as usize {
                return Err(err(
                    if matches!(role, "ids" | "dependencies" | "frames" | "sections") {
                        LIMIT
                    } else {
                        DOC
                    },
                    "Too many array items",
                )
                .at(p));
            }
            let mut seen = BTreeSet::new();
            for (i, x) in a.iter_mut().enumerate() {
                let ptr = format!("{p}/{i}");
                validate(
                    x,
                    s["prefixItems"].get(i).unwrap_or(&s["items"]),
                    role,
                    &ptr,
                )?;
                if s["uniqueItems"] == true {
                    let key = match role {
                        "dependencies" => x["id"].to_string(),
                        "ids" => x.to_string(),
                        _ => format!(
                            "{:?}",
                            x.as_array()
                                .unwrap()
                                .iter()
                                .map(|n| n.as_f64().unwrap() + 0.)
                                .collect::<Vec<_>>()
                        ),
                    };
                    if !seen.insert(key) {
                        return Err(err(
                            if matches!(role, "ids" | "dependencies") {
                                "duplicate_id"
                            } else {
                                DOC
                            },
                            "Repeated item",
                        )
                        .at(&ptr));
                    }
                }
            }
        }
        "integer" | "number" => {
            let n = v.as_f64().ok_or_else(invalid)?;
            if n < s["minimum"].as_f64().unwrap() || n > s["maximum"].as_f64().unwrap() {
                return Err(invalid());
            }
            if s["type"] == "integer" {
                if n.fract() != 0. {
                    return Err(invalid());
                }
                *v = Value::from(n as u64)
            }
        }
        "string" => {
            let t = v.as_str().ok_or_else(invalid)?;
            if role == "path" {
                path(t).map_err(|e| e.at(p))?
            } else if !pattern(role, t) {
                return Err(invalid());
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
pub(crate) fn parse<T: de::DeserializeOwned>(bytes: &[u8], role: &str) -> Result<T> {
    let mut v = json(bytes)?;
    let defs = &SCHEMA["$defs"];
    if let Some(tag) = v["schema"].as_str() {
        if tag != defs[role]["properties"]["schema"]["const"] {
            let known = defs
                .as_object()
                .unwrap()
                .values()
                .any(|s| s["properties"]["schema"]["const"] == tag);
            return Err(err(
                if known { DOC } else { "unsupported_schema" },
                "Unexpected schema tag",
            )
            .at("#/schema"));
        }
    }
    if role == "route" {
        if let Some(sections) = v["sections"].as_array() {
            let expanded = sections
                .iter()
                .map(|s| 1 + s["frames"].as_array().map_or(0, Vec::len))
                .sum::<usize>();
            check(expanded <= 65_536, LIMIT, "Too many expanded frames")
                .map_err(|e| e.at("#/sections"))?;
        }
    }
    validate(&mut v, &defs[role], role, "#")?;
    serde_json::from_value(v).map_err(|e| err(DOC, e.to_string()))
}

type Names = BTreeMap<String, String>;

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Package {
    pub schema: String,
    pub id: String,
    pub version: String,
    pub name: Names,
    pub author: String,
    pub license: String,
    pub dependencies: Vec<Dependency>,
    pub tracks: Vec<String>,
    pub karts: Vec<String>,
    pub characters: Vec<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Dependency {
    pub id: String,
    pub version: String,
    pub sha256: String,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Track {
    pub schema: String,
    pub id: String,
    pub name: Names,
    pub laps: u8,
    pub scene: String,
    pub collision: String,
    pub route: String,
    pub preview: Option<String>,
    pub minimap: Option<String>,
    pub music: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Kart {
    pub schema: String,
    pub id: String,
    pub name: Names,
    pub model: String,
    pub physics: String,
    pub attachments: String,
    pub engine_sound: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Character {
    pub schema: String,
    pub id: String,
    pub name: Names,
    pub model: String,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Physics {
    pub schema: String,
    pub profile: String,
    pub mass_kg: f64,
    pub half_width_m: f64,
    pub half_length_m: f64,
    pub forward_force_n: f64,
    pub drag_factor: f64,
    pub max_steer_deg: f64,
    pub brake_force_n: Option<f64>,
    pub reverse_force_n: Option<f64>,
    pub boost_slots: Option<u8>,
    pub boost_ms: Option<u32>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attachments {
    pub schema: String,
    pub seat: [f64; 3],
    pub wheels: [[f64; 3]; 4],
    pub exhausts: Vec<[f64; 3]>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Route {
    pub schema: String,
    pub sections: Vec<Section>,
    pub spawns: Vec<[f32; 3]>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Section {
    pub gate_width: f32,
    pub frames: Vec<Frame>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Frame {
    pub position: [f32; 3],
    pub forward: [f32; 3],
}

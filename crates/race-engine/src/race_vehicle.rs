//! Cold resource and renderer bindings for a local race vehicle. Hosts resolve
//! the ordered pack paths, supply bytes and map authored objects to actor nodes.
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub fn skid_mark_texture(id: Option<&str>) -> Result<SurfaceTexture, String> {
    if let Some(id) = id {
        if id.is_empty()
            || !id
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
        {
            return Err(format!("Invalid equipped skid mark resource ID {id:?}"));
        }
    }
    let paths = match id {
        Some(id) => ["stuff2_", "stuff"]
            .into_iter()
            .flat_map(|folder| {
                ["png", "tga", "kng"]
                    .map(|extension| format!("{folder}/skidMark/texture/{id}.{extension}"))
            })
            .collect(),
        None => vec!["effect/skidMark/skidMark.png".into()],
    };
    Ok(SurfaceTexture {
        paths,
        effect: SurfaceEffect::Skid,
        // Equipped art follows the PNG payload rule and can vary in size.
        size: if id.is_some() { [0, 0] } else { [64, 32] },
        require_unique_source: id.is_some(),
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurfaceEffect {
    Shadow,
    Skid,
    Smoke,
    AdditiveSmoke,
    ZetAir,
    Exhaust,
    CrashSpark,
    CrashCloud,
    TailLamp,
    LampFlare,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceTexture {
    pub paths: Vec<String>,
    pub effect: SurfaceEffect,
    pub size: [u32; 2],
    /// Check all canonical candidates across the mounted packs.
    pub require_unique_source: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoadDust {
    pub triangle: usize,
    pub name: String,
    pub speed: f64,
}

impl RoadDust {
    pub fn from_declaration(triangle: usize, road: &Value) -> Self {
        let attr = |key: &str| {
            road["attributes"]
                .as_array()?
                .iter()
                .find(|row| row["name"] == key)?["value"]
                .as_str()
        };
        let speed = attr("dustVel")
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .unwrap_or(155.);
        Self {
            triangle,
            name: attr("dust").unwrap_or_default().into(),
            speed: f64::from(speed),
        }
    }
}

#[cfg(feature = "desktop")]
include!("race_vehicle/desktop.rs");

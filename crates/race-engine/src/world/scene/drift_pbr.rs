//! Opt-in UE4 next-gen PBR, IBL, local sun shadow, and HDR bloom configuration.
//!
//! Classic P872–P3563 scenes keep `SceneInstance::drift_pbr = None`, incurring
//! zero extra bind-group entries, shaders, textures, or render passes.
use super::error;
use crate::RuntimeError;
use bevy::prelude::*;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialMapSlots {
    #[serde(default = "neg_one")]
    pub normal_orm: i32,
    #[serde(default = "neg_one")]
    pub l1_or_detail: i32,
    /// Octahedral local reflection capture, or -1 to use the scene sky IBL.
    #[serde(default = "neg_one")]
    pub reflection: i32,
    #[serde(default = "neg_one")]
    pub emissive: i32,
    #[serde(default)]
    pub emissive_strength: f32,
    #[serde(default)]
    pub depth_bias: bool,
    /// Linear foliage transmission tint RGB and authored strength.
    #[serde(default)]
    pub subsurface: Option<[f32; 4]>,
}

const fn neg_one() -> i32 {
    -1
}
const fn default_sun_dir() -> [f32; 3] {
    [0.449, 0.818, 0.359]
}
const fn default_sun_color() -> [f32; 3] {
    [1.68, 1.55, 1.38]
}
const fn default_fog_color_density() -> [f32; 4] {
    [0.64, 0.79, 0.92, 0.00038]
}
const fn default_fog_start_meters() -> f32 {
    28.0
}
const fn default_fog_height_inscatter() -> [f32; 4] {
    [0.014, 0.0, 8.0, 0.42]
}
const fn default_exposure_bloom() -> [f32; 4] {
    [1.12, 2.15, 0.28, 1.2]
}
const fn default_water_wind() -> [f32; 4] {
    [0.035, 0.022, 0.28, 1.0]
}
const fn default_shadow_radius() -> f32 {
    14.0
}
const fn neutral_color_grade() -> [f32; 2] {
    [1.0; 2]
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftPbrConfig {
    #[serde(default)]
    pub ibl_texture: Option<usize>,
    #[serde(default = "default_sun_dir")]
    pub sun_direction: [f32; 3],
    #[serde(default = "default_sun_color")]
    pub sun_color: [f32; 3],
    /// UE world XYZ, irradiance pre-scaled by the stationary SkyLight color and intensity.
    #[serde(default)]
    pub sky_diffuse_sh: Option<[[f32; 4]; 7]>,
    #[serde(default = "default_fog_start_meters")]
    pub fog_start_meters: f32,
    /// `[fogR, fogG, fogB, baseDensity]` with display-encoded RGB.
    #[serde(default = "default_fog_color_density")]
    pub fog_color_density: [f32; 4],
    /// `[heightFalloff, baseHeightY, sunInscatterExp, sunInscatterIntensity]`.
    #[serde(default = "default_fog_height_inscatter")]
    pub fog_height_inscatter: [f32; 4],
    /// `[outdoorExposure, tunnelExposure, bloomIntensity, bloomThreshold]`.
    #[serde(default = "default_exposure_bloom")]
    pub exposure_bloom: [f32; 4],
    /// Total width of the bloom transition in exposed scene-linear units.
    #[serde(default)]
    pub bloom_knee: f32,
    /// AP1 contrast around 18% gray and saturation.
    #[serde(default = "neutral_color_grade")]
    pub color_grade: [f32; 2],
    /// Maximum scene-linear attenuation from opaque depth contact occlusion.
    #[serde(default)]
    pub contact_occlusion: f32,
    /// `[waveSpeedX, waveSpeedZ, waveFrequency, windStrength]`.
    #[serde(default = "default_water_wind")]
    pub water_wind: [f32; 4],
    /// Half-extent in meters of the player-centered 2048x2048 sun shadow frustum (`0` disables).
    #[serde(default = "default_shadow_radius")]
    pub shadow_radius: f32,
    /// Optional `[minX, minY, minZ, maxX, maxY, maxZ, featherMeters]` tunnel volumes for camera auto-exposure.
    #[serde(default)]
    pub tunnel_boxes: Vec<[f32; 7]>,
    /// Optional per-material secondary textures, indexed by material slot.
    #[serde(default)]
    pub material_maps: Vec<MaterialMapSlots>,
}

impl DriftPbrConfig {
    pub fn validate(
        &self,
        texture_count: usize,
        material_count: usize,
    ) -> Result<(), &'static str> {
        let all_finite = |s: &[f32]| s.iter().all(|v| v.is_finite());
        if !all_finite(&self.sun_direction)
            || !all_finite(&self.sun_color)
            || self
                .sky_diffuse_sh
                .iter()
                .flatten()
                .any(|row| !all_finite(row))
            || !all_finite(&self.fog_color_density)
            || !all_finite(&self.fog_height_inscatter)
            || !all_finite(&self.exposure_bloom)
            || !all_finite(&self.water_wind)
            || !self.fog_start_meters.is_finite()
            || self.fog_start_meters < 0.0
            || !self.shadow_radius.is_finite()
            || !(0.0..=250.0).contains(&self.shadow_radius)
            || self.exposure_bloom[0] <= 0.0
            || self.exposure_bloom[1] <= 0.0
            || !(0.0..=2.0).contains(&self.exposure_bloom[2])
            || self.exposure_bloom[3] <= 0.0
            || !(0.0..=self.exposure_bloom[3] * 2.0).contains(&self.bloom_knee)
            || !(0.5..=2.0).contains(&self.color_grade[0])
            || !(0.0..=2.0).contains(&self.color_grade[1])
            || !(0.0..=0.5).contains(&self.contact_occlusion)
        {
            return Err("Invalid Drift PBR numeric parameter");
        }
        if let Some(ibl) = self.ibl_texture {
            if ibl >= texture_count {
                return Err("Drift PBR IBL texture out of bounds");
            }
        }
        if self.tunnel_boxes.len() > 32
            || self
                .tunnel_boxes
                .iter()
                .any(|b| !all_finite(b) || b[3] < b[0] || b[4] < b[1] || b[5] < b[2] || b[6] < 0.0)
        {
            return Err("Invalid Drift PBR tunnel volume");
        }
        if self.material_maps.len() > material_count {
            return Err("Drift PBR material_maps exceeds material count");
        }
        for map in &self.material_maps {
            if map
                .subsurface
                .is_some_and(|tint| tint.iter().any(|v| !v.is_finite() || *v < 0.0))
            {
                return Err("Invalid Drift foliage transmission tint");
            }
            if !map.emissive_strength.is_finite()
                || map.emissive_strength < 0.0
                || (map.emissive_strength > 0.0 && map.emissive < 0)
            {
                return Err("Invalid Drift emissive texture or strength");
            }
            for slot in [
                map.normal_orm,
                map.l1_or_detail,
                map.reflection,
                map.emissive,
            ] {
                if slot < -1 || (slot >= 0 && (slot as usize) >= texture_count) {
                    return Err("Drift PBR secondary texture slot out of bounds");
                }
            }
        }
        Ok(())
    }

    /// Evaluate smooth camera exposure at `(cx, cy, cz)`, blending toward `tunnelExposure`
    /// inside authored underground/tunnel volumes.
    pub fn evaluate_exposure(&self, camera_pos: [f32; 3]) -> f32 {
        let outdoor = self.exposure_bloom[0];
        let tunnel = self.exposure_bloom[1];
        let mut max_weight = 0.0_f32;
        for b in &self.tunnel_boxes {
            let feather = b[6].max(1.0);
            let dx = (b[0] - camera_pos[0]).max(0.0).max(camera_pos[0] - b[3]);
            let dy = (b[1] - camera_pos[1]).max(0.0).max(camera_pos[1] - b[4]);
            let dz = (b[2] - camera_pos[2]).max(0.0).max(camera_pos[2] - b[5]);
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist < feather {
                let t = 1.0 - (dist / feather).clamp(0.0, 1.0);
                let smooth = t * t * (3.0 - 2.0 * t);
                max_weight = max_weight.max(smooth);
            }
        }
        outdoor + (tunnel - outdoor) * max_weight
    }
}

pub fn drift_pbr(world: &mut World, view: u32, config_json: &str) -> Result<(), RuntimeError> {
    let parsed: DriftPbrConfig =
        serde_json::from_str(config_json).map_err(|_| error("Invalid Drift PBR JSON"))?;
    let model =
        crate::world_scene::get_model(world, view).ok_or_else(|| error("Stale Drift PBR view"))?;
    crate::simulation::validate(world, model.session)?;
    if model.instance.role.is_hud_scene() || model.instance.role.is_hud_portrait() {
        return Err(error("Drift PBR cannot attach to a HUD view"));
    }
    parsed
        .validate(model.assets.textures.len(), model.instance.materials.len())
        .map_err(error)?;
    let model = crate::world_scene::get_native_model_mut(world, view).unwrap();
    if model.view.sealed {
        return Err(error("Drift PBR view already sealed"));
    }
    model.instance.drift_pbr = Some(Arc::new(parsed));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_pbr_validates_slots_and_blends_tunnel_exposure() {
        let cfg = DriftPbrConfig {
            ibl_texture: Some(2),
            sun_direction: default_sun_dir(),
            sun_color: default_sun_color(),
            sky_diffuse_sh: None,
            fog_start_meters: default_fog_start_meters(),
            fog_color_density: default_fog_color_density(),
            fog_height_inscatter: default_fog_height_inscatter(),
            exposure_bloom: [1.1, 2.2, 0.3, 0.75],
            bloom_knee: 0.5,
            color_grade: [1.06, 1.12],
            contact_occlusion: 0.26,
            water_wind: default_water_wind(),
            shadow_radius: 40.0,
            tunnel_boxes: vec![[100.0, -10.0, 200.0, 180.0, 20.0, 320.0, 16.0]],
            material_maps: vec![MaterialMapSlots {
                normal_orm: 1,
                l1_or_detail: -1,
                reflection: 2,
                emissive: -1,
                emissive_strength: 0.0,
                depth_bias: false,
                subsurface: None,
            }],
        };
        assert!(cfg.validate(3, 2).is_ok());
        assert!(cfg.validate(2, 2).is_err());
        assert!(cfg.validate(3, 0).is_err());
        assert!((cfg.evaluate_exposure([0.0, 0.0, 0.0]) - 1.1).abs() < 1e-5);
        assert!((cfg.evaluate_exposure([140.0, 5.0, 260.0]) - 2.2).abs() < 1e-5);
        let edge = cfg.evaluate_exposure([92.0, 5.0, 260.0]);
        assert!(edge > 1.1 && edge < 2.2);
    }
}

//! Shared live/replay track presentation resource and view assembly.
use crate::{
    process_fx, race_vehicle, resources::ResourceAsset, world_scene, BevyRenderer, RuntimeError,
    RuntimeErrorExt,
};
use openkart_resources::{image_codecs, track_config};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EnvironmentImage {
    Rain,
    Snow,
    Lens,
}

impl EnvironmentImage {
    pub fn path(self, modern: bool) -> &'static str {
        match self {
            Self::Rain if modern => "etc_/rain.png",
            Self::Rain => "etc/rain.png",
            Self::Snow => "theme_/ice/texture/snow.png",
            Self::Lens if modern => "etc_/lensFlare.png",
            Self::Lens => "etc/lensFlare.png",
        }
    }

    pub fn validate_source(
        self,
        modern: bool,
        kind: &str,
        name: &str,
        container: &str,
        authoritative: bool,
    ) -> Result<(), RuntimeError> {
        let effect = match self {
            Self::Rain => "rain",
            Self::Snow => "snow",
            Self::Lens if modern => "lens",
            Self::Lens => "lensSE",
        };
        process_fx::validate_texture(
            &[],
            &json!({
                "kind":effect, "phase":"source", "count":1, "sourceKind":kind,
                "sourceName":name, "containerId":container, "absenceAuthoritative":authoritative,
            })
            .to_string(),
        )?;
        Ok(())
    }

    /// Preserve the modern Web fingerprint contract.
    pub fn decode(self, bytes: &[u8]) -> Result<([u32; 13], Vec<u8>), String> {
        self.decode_for_layout(true, bytes)
    }

    /// Seasonal P872 and modern packs have distinct authentic snow textures.
    /// The caller must also validate the exact archive owner.
    pub fn decode_for_layout(
        self,
        modern: bool,
        bytes: &[u8],
    ) -> Result<([u32; 13], Vec<u8>), String> {
        if self == Self::Snow {
            let hash = format!("{:x}", Sha256::digest(bytes));
            validate_snow_hash(modern, &hash)?;
        }
        let (width, height, pixels) = image_codecs::decode_png(bytes)?;
        let kind = match self {
            Self::Rain => "rain",
            Self::Snow => "snow",
            Self::Lens => "lens",
        };
        process_fx::validate_texture(
            &[width.into(), height.into()],
            &json!({"kind":kind,"phase":"image"}).to_string(),
        )
        .map_err(|err| err.to_string())?;
        Ok((
            [
                0,
                width,
                height,
                1,
                1000,
                1000,
                1006,
                1006,
                0,
                0,
                width,
                height,
                pixels.len() as u32,
            ],
            pixels,
        ))
    }
}

fn validate_snow_hash(modern: bool, hash: &str) -> Result<(), String> {
    if modern {
        process_fx::validate_texture(
            &[],
            &json!({"kind":"snow","phase":"hash","hash":hash}).to_string(),
        )
        .map_err(|err| err.to_string())?;
    } else if hash != "50fdd2aaf1ded8670bf25d0217aa75cbd5a63131bbb6d2bac21f70fe4d1dc871" {
        return Err(format!("Unexpected classic snow.png SHA-256 {hash}"));
    }
    Ok(())
}

pub(crate) fn track_config_stem(model_name: &str) -> &str {
    let filename = model_name
        .rsplit_once('.')
        .map_or(model_name, |(stem, _)| stem);
    filename.strip_suffix("_rvs").unwrap_or(filename)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceEnvironmentPlan {
    pub rain: bool,
    pub rain_on_start: bool,
    pub snow: bool,
    pub lens: Option<[f64; 3]>,
    pub shake: bool,
    pub wave: bool,
    pub rain_volume: Option<f64>,
    /// Authored atlas bounds only. The flash schedule is independent.
    pub lightning_uv_rect: Option<[f64; 4]>,
    pub lightning_sound: Option<String>,
}

impl RaceEnvironmentPlan {
    /// The admitted project course has no classic weather texture or lens
    /// binding. Its real section tags still select camera effects, and the
    /// common environment owner supplies light, route flashes and Charger.
    pub fn from_drift_sections(surfaces: &[String]) -> Self {
        let (shake, wave) = section_camera_effects(surfaces);
        Self {
            rain: false,
            rain_on_start: false,
            snow: false,
            lens: None,
            shake,
            wave,
            lightning_sound: None,
            rain_volume: None,
            lightning_uv_rect: None,
        }
    }

    pub fn from_track(
        track: &ResourceAsset,
        model_name: &str,
        config: Option<&Value>,
        authoritative_absence: bool,
        surfaces: &[String],
    ) -> Result<Self, String> {
        let display = serde_json::from_str::<Value>(
            &track
                .track_data("display", -1, false, false)
                .map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        Self::from_display(
            &display,
            model_name,
            config,
            authoritative_absence,
            surfaces,
        )
    }

    fn from_display(
        display: &Value,
        model_name: &str,
        config: Option<&Value>,
        authoritative_absence: bool,
        surfaces: &[String],
    ) -> Result<Self, String> {
        let filename = track_config_stem(model_name);
        if config.is_none() && !authoritative_absence {
            return Err(format!(
                "{model_name}: weather requires authoritative track config absence"
            ));
        }
        let weather = track_config::run(
            "weather",
            &json!({"root":config, "filename":filename,
            "authoritativeAbsence":authoritative_absence,"lightningEffect":display["lightningEffect"]}),
        )?;
        let lens = if display["lensFlarePosition"].is_null() {
            None
        } else {
            let [x, y, z]: [f64; 3] = serde_json::from_value(display["lensFlarePosition"].clone())
                .map_err(|err| format!("{model_name}: lens position: {err}"))?;
            Some([x as f32 as f64, z as f32 as f64, -y as f32 as f64])
        };
        let (shake, wave) = section_camera_effects(surfaces);
        Ok(Self {
            rain: weather["rainEnabled"] == true,
            rain_on_start: weather["rainOnStart"] == true,
            snow: weather["snowEnabled"] == true,
            lens,
            shake,
            wave,
            rain_volume: weather["rainVolume"].as_f64(),
            lightning_uv_rect: serde_json::from_value(weather["lightningUvRect"].clone())
                .map_err(|error| error.to_string())?,
            lightning_sound: weather["lightningSound"].as_str().map(str::to_owned),
        })
    }

    pub fn images(&self) -> impl Iterator<Item = EnvironmentImage> {
        [
            self.rain.then_some(EnvironmentImage::Rain),
            self.snow.then_some(EnvironmentImage::Snow),
            self.lens.is_some().then_some(EnvironmentImage::Lens),
        ]
        .into_iter()
        .flatten()
    }
}

fn section_camera_effects(surfaces: &[String]) -> (bool, bool) {
    (
        surfaces
            .iter()
            .any(|surface| process_fx::shake_parameters(surface).is_some()),
        surfaces
            .iter()
            .any(|surface| process_fx::wave_parameters(surface).is_some()),
    )
}

impl BevyRenderer {
    /// Attach live environment owners after vehicle/Charger registration and before sealing.
    /// The textures must be supplied in plan.images() order. All newly created owners are view-owned.
    pub fn map_race_environment(
        &mut self,
        view: u32,
        plan: &RaceEnvironmentPlan,
        textures: &[u32],
        seed: u32,
        axis_gate: bool,
    ) -> Result<(), RuntimeError> {
        self.attach_race_environment(view, plan, textures, seed, axis_gate, None)
    }

    /// Bind replay weather to an existing Rust route and the sampled actor pose.
    /// The route's replay resources must be seeded before the first draw.
    pub fn map_observed_race_environment(
        &mut self,
        view: u32,
        plan: &RaceEnvironmentPlan,
        textures: &[u32],
        seed: u32,
        subject: u32,
        route: u32,
    ) -> Result<(), RuntimeError> {
        self.attach_race_environment(view, plan, textures, seed, false, Some((subject, route)))
    }

    pub fn map_observed_race_environment_subject(
        &mut self,
        view: u32,
        subject: u32,
        route: u32,
    ) -> Result<(), RuntimeError> {
        world_scene::effects_owner::observed_environment_subject(
            &mut *self.main_world()?,
            view,
            subject,
            route,
        )
    }

    fn attach_race_environment(
        &mut self,
        view: u32,
        plan: &RaceEnvironmentPlan,
        textures: &[u32],
        seed: u32,
        axis_gate: bool,
        observed: Option<(u32, u32)>,
    ) -> Result<(), RuntimeError> {
        if textures.len() != plan.images().count() {
            return Err(RuntimeError::message(
                "Race environment texture coverage missing",
            ));
        }
        let mut world = self.main_world()?;
        let session = world_scene::effects_owner::validate_race_environment_view(&world, view)?;
        if let Some((subject, route)) = observed {
            if subject == 0 {
                return Err(RuntimeError::message(
                    "Observed environment subject missing",
                ));
            }
            crate::replay_runtime::validate_environment_route(&world, session, route)?;
        }
        let draws = if textures.is_empty() {
            Vec::new()
        } else {
            race_vehicle::register_effect_draws(&mut world, view, |model, source| {
                plan.images()
                    .zip(textures)
                    .map(|(image, &texture)| {
                        let lens = image == EnvironmentImage::Lens;
                        let geometry = world_scene::reserve_clip_geometry(
                            model,
                            if lens { "lens" } else { "weather" },
                        )?;
                        let material = world_scene::material(
                            model,
                            &[
                                texture.into(),
                                1.,
                                4.,
                                0.,
                                0.,
                                8.,
                                0.,
                                1.,
                                1.,
                                1.,
                                1.,
                                1.,
                                1.,
                                1.,
                                0.,
                                0.,
                                0.,
                                1.,
                                1.,
                                0.,
                                1.,
                                if lens { 3. } else { 5. },
                                if lens { 2. } else { 6. },
                                4.,
                                0.,
                                if lens { 2. } else { 0. },
                                if lens { 4. } else { 3. },
                                0.,
                                0.,
                                0.,
                                1.,
                                0.,
                            ],
                        )?;
                        let draw = model.view.public_draws.len() as u32;
                        world_scene::draw(
                            model,
                            &[
                                source.into(),
                                0.,
                                geometry.into(),
                                material.into(),
                                0.,
                                0.,
                                -1000.,
                                1.,
                                0.,
                            ],
                        )?;
                        Ok([geometry.into(), draw.into()])
                    })
                    .collect::<Result<Vec<[f64; 2]>, _>>()
            })?
        };
        let mut owners = Vec::new();
        let mut owner = |world: &mut bevy::prelude::World, kind, values: &[f64]| {
            let id = process_fx::create(world, kind, values, "")?;
            owners.push(id);
            Ok::<_, RuntimeError>(id)
        };
        let result = (|| {
            let random = owner(&mut world, "random", &[seed.into()])?;
            let light = owner(&mut world, "light", &[random.into()])?;
            let mut ids = [random, light, 0, 0, 0, 0, 0, 0];
            if observed.is_none() && (plan.shake || plan.wave) {
                let anchor = owner(&mut world, "anchor", &[0.])?;
                if plan.shake {
                    ids[2] = owner(&mut world, "shake", &[random.into(), anchor.into()])?;
                    ids[7] = owner(&mut world, "sample", &[0.; 3])?;
                }
                if plan.wave {
                    ids[3] = owner(&mut world, "wave", &[anchor.into()])?;
                }
            }
            let mut bindings = [-1., -1., -1., -1., -1., -1., f64::from(axis_gate), 0., 0.];
            if let Some((subject, _)) = observed {
                bindings[7] = 1.;
                bindings[8] = subject.into();
            }
            for (image, draw) in plan.images().zip(draws) {
                let (index, id) = match image {
                    EnvironmentImage::Rain => (
                        0,
                        owner(
                            &mut world,
                            "rain",
                            &[random.into(), f64::from(plan.rain_on_start)],
                        )?,
                    ),
                    EnvironmentImage::Snow => (1, owner(&mut world, "snow", &[random.into()])?),
                    EnvironmentImage::Lens => (2, owner(&mut world, "lens", &plan.lens.unwrap())?),
                };
                ids[4 + index] = id;
                bindings[2 * index..2 * index + 2].copy_from_slice(&draw);
            }
            world_scene::effects_owner::race_environment(
                &mut world,
                view,
                &ids,
                &bindings,
                plan.rain_on_start,
                observed.map(|(_, route)| route),
                seed,
            )
        })();
        if result.is_ok() {
            world_scene::get_native_model_mut(&mut world, view)
                .unwrap()
                .instance
                .owned_effects
                .extend(owners);
        } else {
            for id in owners {
                process_fx::drop_owner(&mut world, id);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_av_weather_keeps_rain_switch_independent() {
        let display = json!({"lightningEffect":{"name":"LightningEffect","attributes":[{"name":"uvRect","value":"0 0 64 64"},{"name":"rainVolume","value":"0.5"}]}});
        let plan =
            RaceEnvironmentPlan::from_display(&display, "track.1s", None, true, &[]).unwrap();
        assert_eq!(plan.lightning_uv_rect, Some([0., 0., 64., 64.]));
        assert_eq!(plan.rain_volume, Some(0.5));
        assert!(!plan.rain && !plan.rain_on_start);
    }

    #[test]
    fn drift_admits_authored_section_camera_effects_with_no_classic_images() {
        let standard = RaceEnvironmentPlan::from_drift_sections(&[String::new()]);
        assert!(!standard.shake && !standard.wave);
        let authored = RaceEnvironmentPlan::from_drift_sections(&[
            "shake15,8".into(),
            "wave10,20,30,40".into(),
        ]);
        assert!(authored.shake && authored.wave);
        assert!(!authored.rain && !authored.snow && authored.lens.is_none());
        assert!(authored.lightning_sound.is_none());
        assert_eq!(authored.images().count(), 0);
        assert!(!RaceEnvironmentPlan::from_drift_sections(&["shake,".into()]).shake);
    }

    #[test]
    fn snow_fingerprints_are_pinned_to_their_original_layouts() {
        let classic = "50fdd2aaf1ded8670bf25d0217aa75cbd5a63131bbb6d2bac21f70fe4d1dc871";
        let modern = "1688e1d0cc36f0b19ca1f4e49771c006cc318704e7f2897ca362cbd543d48d23";
        assert!(validate_snow_hash(false, classic).is_ok());
        assert!(validate_snow_hash(true, modern).is_ok());
        assert!(validate_snow_hash(false, modern).is_err());
        assert!(validate_snow_hash(true, classic).is_err());
        assert!(EnvironmentImage::Snow
            .validate_source(false, "rho", "etc.rho", "rho:etc.rho", true)
            .is_err());
    }

    #[test]
    fn seasonal_model_admission_is_independent_of_rain_and_rejects_untrusted_absence() {
        let display = json!({"lensFlarePosition":[1.,2.,3.]});
        let plan = RaceEnvironmentPlan::from_display(
            &display,
            "track_xmas_rvs.1s",
            None,
            true,
            &["nosnow".into(), "wave1,1,1,1".into()],
        )
        .unwrap();
        assert_eq!(
            plan.images().collect::<Vec<_>>(),
            [EnvironmentImage::Snow, EnvironmentImage::Lens]
        );
        assert_eq!(plan.lens, Some([1., 3., -2.]));
        assert!(plan.wave);
        assert!(
            !RaceEnvironmentPlan::from_display(&display, "track.1s", None, true, &[])
                .unwrap()
                .snow
        );
        assert!(
            RaceEnvironmentPlan::from_display(&display, "track_xmas.1s", None, false, &[]).is_err()
        );
        assert!(EnvironmentImage::Snow
            .decode(b"synthetic unrelated image")
            .unwrap_err()
            .contains("SHA-256"));
    }
}

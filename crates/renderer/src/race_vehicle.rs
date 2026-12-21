//! Cold resource and renderer bindings for a local race vehicle. Hosts resolve
//! the ordered pack paths, supply bytes and map authored objects to actor nodes.
use crate::{resources::ResourceAsset, world_scene, BevyRenderer, RuntimeError, RuntimeErrorExt};
use openkart_resources::{image_codecs, resource_number, skid_metadata::actor_attachments};
use openkart_simulation::app_runtime as core;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
mod speed;
pub use speed::{zet_air_texture, BoostBlurLayer, BoostBlurPlan};
mod driving;
pub use driving::{
    DrivingFxAssets, DrivingFxPlan, DrivingSceneKind, DrivingScenePlan, DrivingSceneSource,
    LampTexturePlan, RoadDust,
};

pub const BOOSTER_WAVE_KIND: u8 = 5;
pub const Z7_HEAD_WAVE_PATH: &str = "effect/boosterWave/effect_zero.1s";

const PARENT: [f64; 17] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.,
];
pub(crate) const KART_CHANNELS: [&str; 55] = [
    "mod0", "mod1", "mod1a", "mod1a1", "mod1a2", "mod1a3", "mod1a4", "mod1b", "mod1b1", "mod1b2",
    "mod1b3", "mod1b4", "mod1c", "mod1c1", "mod1c2", "mod1d", "mod1d1", "mod1d2", "mod2", "mod2a",
    "mod2a1", "mod2a2", "mod2a3", "mod2a4", "mod2b", "mod2b1", "mod2b2", "mod2b3", "mod2b4",
    "mod2c", "mod2c1", "mod2c2", "mod2d", "mod2d1", "mod2d2", "mod3", "mod3a", "mod3a1", "mod3b",
    "mod3b1", "mod4", "mod4a", "mod4a1", "mod4b", "mod4b1", "mod5", "mod5a", "mod5a1", "mod5b",
    "mod5b1", "mod6", "mod6a", "mod6a1", "mod6b", "mod6b1",
];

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

impl SurfaceTexture {
    pub fn resolve<'a, T>(
        &'a self,
        mut read: impl FnMut(&str) -> Result<Option<T>, String>,
    ) -> Result<(&'a str, T), String> {
        let mut selected = None;
        for path in &self.paths {
            let Some(source) = read(path)? else { continue };
            if !self.require_unique_source {
                return Ok((path, source));
            }
            if let Some((previous, _)) = selected {
                return Err(format!("Ambiguous race texture: {previous} and {path}"));
            }
            selected = Some((path.as_str(), source));
        }
        selected.ok_or_else(|| format!("Missing race texture {}", self.paths.join(" or ")))
    }

    /// Decode the original PNG and return the shared map_texture descriptor.
    pub fn decode(&self, bytes: &[u8]) -> Result<([u32; 13], Vec<u8>), String> {
        let (width, height, mut rgba) = image_codecs::decode_png(bytes)?;
        if self.size != [0, 0] && self.size != [width, height]
            && !(self.effect == SurfaceEffect::Skid && [width, height] == [64, 64])
        {
            return Err(format!(
                "Expected {:?} effect texture, got {width}x{height}",
                self.size
            ));
        }
        let shadow = self.effect == SurfaceEffect::Shadow;
        if shadow {
            for pixel in rgba.chunks_exact_mut(4) {
                let alpha = ((255 - pixel[1]) >> 4) * 17;
                pixel.copy_from_slice(&[34, 34, 34, alpha]);
            }
        }
        let lamp = self.effect == SurfaceEffect::LampFlare;
        let linear = lamp || self.effect == SurfaceEffect::TailLamp;
        let wrap = if shadow || lamp { 1001 } else { 1000 };
        let mag = if shadow || linear { 1006 } else { 1003 };
        Ok((
            [
                0,
                width,
                height,
                1,
                wrap,
                wrap,
                if linear { 1006 } else { 1003 },
                mag,
                1,
                0,
                width,
                height,
                rgba.len() as u32,
            ],
            rgba,
        ))
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowPlan {
    pub object: u16,
    pub rectangle: [f64; 4],
    pub texture: SurfaceTexture,
}

struct ContactShadowAppearance {
    opacity: f64,
    lift: f32,
}

impl ContactShadowAppearance {
    fn new(drift_pbr: bool) -> Self {
        if drift_pbr {
            // The authored visual road can sit above collision. This lift is
            // additional to the normal offset in the contact projection.
            Self {
                opacity: 0.55,
                lift: 0.015,
            }
        } else {
            Self { opacity: 1., lift: 0. }
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftPlan {
    pub width: f64,
    pub points: Vec<[f64; 3]>,
    /// Wire order of the six entries in map_race_fx.
    pub textures: [SurfaceTexture; 6],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoosterPlan {
    pub object: u16,
    pub paths: Vec<String>,
    pub kind: u8,
    pub scale_booster: bool,
    flags: u8,
}

impl BoosterPlan {
    pub fn scene_variant(&self, scene: &ResourceAsset) -> Result<ResourceAsset, RuntimeError> {
        if !self.scale_booster {
            return scene.retain();
        }
        let root = scene
            .graph
            .root_id()
            .ok_or_else(|| RuntimeError::message("Booster scene root missing"))?;
        scene.scene_variant(
            &json!({
                "roots": [root], "boosterScale": true,
                "invisible": [], "matrixOnly": [], "alpha": [], "z": [], "poses": [],
            })
            .to_string(),
        )
    }

    pub fn texture_directories(&self, selected_path: &str) -> Vec<String> {
        let directory = selected_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut dirs = vec![directory.to_owned()];
        if selected_path == "effect/booster/dark/boosterPlay.1s" {
            dirs.push("effect/booster/8soon".into());
        } else if selected_path == "effect/boosterFlare/dark/boosterPlay.1s" {
            dirs.push("effect/boosterFlare/8soon".into());
        }
        dirs.extend([
            "theme_/common/texture".into(),
            "theme/common/texture".into(),
        ]);
        dirs
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KartAnimationPlan {
    /// Each slot falls back to the common clip. Stop at the first missing slot.
    pub paths: [[String; 2]; 7],
    pub objects: Vec<Option<u16>>,
    p872_transform: bool,
    custom_transform_on_dual: bool,
    auto_charge: bool,
    charge_speed: f64,
    transform_time: f64,
}

impl KartAnimationPlan {
    pub fn actor_config(&self, clips: &[i32], actor_node: impl Fn(u16) -> Option<u32>) -> Value {
        if clips.iter().all(|clip| *clip < 0) {
            return Value::Null;
        }
        let poses: Vec<_> = self
            .objects
            .iter()
            .map(|object| {
                object.and_then(|object| actor_node(object).map(|node| [u32::from(object), node]))
            })
            .collect();
        json!({
            "clips": clips,
            "poses": poses,
            "p872Transform": self.p872_transform,
            "customTransformOnDual": self.custom_transform_on_dual,
            "isTransformAutoCharge": self.auto_charge,
            "autoChargeLowSpeed": self.charge_speed,
            "transformTime": self.transform_time,
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceVehiclePlan {
    pub root: u16,
    pub shadow: Option<ShadowPlan>,
    pub drift: Option<DriftPlan>,
    pub boosters: Vec<BoosterPlan>,
    pub animation: KartAnimationPlan,
}

#[derive(Default)]
pub struct RaceVehicleOptions<'a> {
    pub grade: u16,
    pub single_rear_wheel: bool,
    pub shadow_disabled: bool,
    /// Resource ID of an equipped skid mark. Empty selects the original mark.
    pub skid_mark: Option<&'a str>,
    /// Resolved exceed table override when the vehicle uses an equipped exceed type.
    pub exceed_wave: Option<&'a str>,
}

impl RaceVehiclePlan {
    pub fn surfaces(&self) -> impl Iterator<Item = &SurfaceTexture> {
        self.shadow
            .iter()
            .map(|shadow| &shadow.texture)
            .chain(self.drift.iter().flat_map(|drift| &drift.textures))
    }

    /// Bind after admitting the driver and any participants in the view.
    pub fn bind(
        &self,
        renderer: &mut BevyRenderer,
        view: u32,
        surfaces: &[EffectDraw],
        boosters: &[BoosterSource],
        seed: u32,
        actor_node: impl Fn(u16) -> Option<u32>,
    ) -> Result<(), RuntimeError> {
        let mut draws = surfaces;
        let shadow = if let Some(plan) = &self.shadow {
            let (mesh, rest) = draws
                .split_first()
                .ok_or_else(|| RuntimeError::message("Race shadow draw missing"))?;
            draws = rest;
            let node = actor_node(plan.object)
                .ok_or_else(|| RuntimeError::message("Race shadow root missing from actor"))?;
            Some(plan.binding(*mesh, node))
        } else {
            None
        };
        let fx = self
            .drift
            .as_ref()
            .map(|drift| {
                let meshes = draws
                    .try_into()
                    .map_err(|_| RuntimeError::message("Race drift draws missing"))?;
                drift.binding(seed, meshes, boosters, actor_node)
            })
            .transpose()?;
        if let Some(values) = shadow {
            bind_contact_shadow(&mut *renderer.main_world()?, view, &values)?;
        }
        if let Some(values) = fx {
            renderer.map_race_fx(view, &values)?;
        }
        Ok(())
    }

    pub fn from_model(
        kart: &ResourceAsset,
        kart_directory: &str,
        visual: &Value,
        options: RaceVehicleOptions<'_>,
    ) -> Result<Self, String> {
        let root = kart.graph.root_id().ok_or("Race vehicle root missing")?;
        let metadata = actor_attachments(&kart.graph)?;
        let object = |name: &str| {
            metadata
                .nodes_by_name()
                .find(|(candidate, _)| *candidate == name)
                .map(|(_, id)| id)
        };
        let shadow = metadata
            .simple_shadow(root)
            .filter(|_| !options.shadow_disabled)
            .map(|rectangle| ShadowPlan {
                object: root,
                rectangle,
                texture: SurfaceTexture {
                    paths: vec![format!("{kart_directory}/shadow.png")],
                    effect: SurfaceEffect::Shadow,
                    size: [64, 64],
                    require_unique_source: false,
                },
            });
        let skid_mark = options.skid_mark.filter(|id| !id.is_empty());
        let skid_geometry = metadata.skid_geometry();
        if skid_mark.is_some() && skid_geometry.is_none() {
            return Err("Equipped skid mark requires authored rear-wheel geometry".into());
        }
        let drift = if let Some((width, mut points)) = skid_geometry {
            if options.single_rear_wheel {
                points.truncate(1);
            }
            Some(DriftPlan {
                width,
                points,
                textures: drift_textures(skid_mark)?,
            })
        } else {
            None
        };
        let animation = KartAnimationPlan {
            paths: std::array::from_fn(|index| {
                let name = format!("f0{index}.1s");
                [
                    format!("{kart_directory}/{name}"),
                    format!("kart_/common/{name}"),
                ]
            }),
            objects: KART_CHANNELS.iter().map(|name| object(name)).collect(),
            p872_transform: options.grade <= 3,
            custom_transform_on_dual: visual["customTransformOnDual"] == true,
            auto_charge: visual["isTransformAutoCharge"] == true,
            charge_speed: resource_number(&visual["autoChargeLowSpeed"]).unwrap_or(0.),
            transform_time: resource_number(&visual["transformTime"]).unwrap_or(0.),
        };
        let boosters = booster_plans(root, object, visual, options);
        Ok(Self {
            root,
            shadow,
            drift,
            boosters,
            animation,
        })
    }
}

pub fn skid_mark_texture(id: Option<&str>) -> Result<SurfaceTexture, String> {
    if let Some(id) = id {
        if id.is_empty() || !id.chars().all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-')) {
            return Err(format!("Invalid equipped skid mark resource ID {id:?}"));
        }
    }
    let paths = match id {
        Some(id) => ["stuff2_", "stuff"].into_iter().flat_map(|folder| {
            ["png", "tga", "kng"].map(|extension| format!("{folder}/skidMark/texture/{id}.{extension}"))
        }).collect(),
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

fn drift_textures(equipped: Option<&str>) -> Result<[SurfaceTexture; 6], String> {
    let smoke = |name: &str, height, additive| SurfaceTexture {
        paths: vec![format!("effect/drift/{name}.png")],
        effect: if additive {
            SurfaceEffect::AdditiveSmoke
        } else {
            SurfaceEffect::Smoke
        },
        size: [128, height],
        require_unique_source: false,
    };
    Ok([
        skid_mark_texture(equipped)?,
        smoke("drift", 64, false),
        smoke("drift2", 64, false),
        smoke("drift3", 64, true),
        smoke("drift007", 128, false),
        smoke("drift005", 128, true),
    ])
}

fn booster_plans(
    root: u16,
    object: impl Fn(&str) -> Option<u16>,
    visual: &Value,
    options: RaceVehicleOptions<'_>,
) -> Vec<BoosterPlan> {
    let mut plans = Vec::new();
    let custom = &visual["customDualBooster"];
    let stock_transform = visual["customTransformOnDual"] != true;
    for (index, attachment) in visual["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .enumerate()
    {
        let Some(node) = attachment.as_str().and_then(&object) else {
            continue;
        };
        let Some(family_type) = visual["boosterTypes"][index]
            .as_str()
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let family_type = if family_type.starts_with("12main2") {
            visual["partsBoosterEffect12"].as_str().unwrap_or(family_type)
        } else {
            family_type
        };
        let mut add = |kind, family_type: &str, names: &[&str]| {
            for (family, is_booster) in [("booster", true), ("boosterFlare", false)] {
                let flags = (u8::from(is_booster) << 1)
                    | (u8::from(stock_transform) << 2)
                    | (u8::from(index < 2) << 3);
                plans.push(BoosterPlan {
                    object: node,
                    kind,
                    flags,
                    scale_booster: true,
                    paths: names
                        .iter()
                        .map(|name| format!("effect/{family}/{family_type}/{name}.1s"))
                        .collect(),
                });
            }
        };
        for (kind, name) in [(1, "booster"), (2, "boosterTeam"), (3, "boosterPlay")] {
            add(kind, family_type, &[name]);
        }
        if options.grade > 6
            && (custom.is_null()
                || custom["attachments"]
                    .as_array()
                    .is_some_and(|slots| slots.contains(attachment)))
        {
            let family_type = custom["type"].as_str().unwrap_or(family_type);
            if matches!(options.grade, 8 | 9) {
                add(8, family_type, &["boosterDualIdle_S", "boosterDualIdle"]);
                add(9, family_type, &["boosterDual_S", "boosterDual"]);
                add(10, family_type, &["boosterDualIdle_T"]);
                add(11, family_type, &["boosterDual_T"]);
            } else {
                add(8, family_type, &["boosterDualIdle"]);
                add(9, family_type, &["boosterDual"]);
            }
        }
    }
    let wave = |key: &str| {
        visual[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("effect")
    };
    for (kind, name) in [
        (4, "effect"),
        (BOOSTER_WAVE_KIND, wave("boosterWaveType")),
        (6, wave("driftBoostEffectType")),
    ] {
        let mut paths = vec![format!("effect/boosterWave/{name}.1s")];
        if name != "effect" {
            paths.push("effect/boosterWave/effect.1s".into());
        }
        plans.push(BoosterPlan {
            object: root,
            paths,
            kind,
            scale_booster: false,
            flags: 0,
        });
    }
    if let Some(name) = options
        .exceed_wave
        .or_else(|| visual["exceedWaveType"].as_str())
        .filter(|s| !s.is_empty() && matches!(options.grade, 7..=9))
    {
        plans.push(BoosterPlan {
            object: root,
            paths: vec![format!("effect/boosterWave/{name}.1s")],
            kind: 7,
            scale_booster: false,
            flags: 0,
        });
    }
    plans
}

/// Public mesh handles used by map_race_shadow/map_race_fx.
#[derive(Clone, Copy, Default)]
pub struct EffectDraw {
    pub geometry: u32,
    pub draw: u32,
}

/// A raw booster source uploaded in the same view as the driver.
pub struct BoosterSource {
    pub attachment: u16,
    pub source: u32,
    pub scene: u32,
    pub kind: u8,
    pub local: [f64; 16],
    flags: u8,
}

impl BoosterPlan {
    pub fn source_binding(
        &self,
        path: &str,
        source: u32,
        scene: u32,
        local: [f64; 16],
    ) -> BoosterSource {
        let head = self.kind == BOOSTER_WAVE_KIND && path.eq_ignore_ascii_case(Z7_HEAD_WAVE_PATH);
        BoosterSource {
            attachment: self.object,
            source,
            scene,
            kind: self.kind,
            local,
            flags: self.flags | u8::from(head),
        }
    }
}

impl ShadowPlan {
    pub fn binding(&self, mesh: EffectDraw, actor_node: u32) -> [f64; 8] {
        let [a, b, c, d] = self.rectangle;
        [
            mesh.geometry.into(),
            mesh.draw.into(),
            actor_node.into(),
            a,
            b,
            c,
            d,
            1.,
        ]
    }
}

fn bind_contact_shadow(
    world: &mut bevy::prelude::World,
    view: u32,
    binding: &[f64],
) -> Result<(), RuntimeError> {
    let model = world_scene::get_model(world, view)
        .ok_or_else(|| RuntimeError::message("Stale shadow view"))?;
    let appearance = ContactShadowAppearance::new(model.instance.drift_pbr.is_some());
    world_scene::view_prepare::race_shadow(world, view, binding, appearance.lift)
}

impl DriftPlan {
    /// Seed before the four authored span draws. Share the resulting state and
    /// preserve their order before handing ownership to the resident drift FX.
    pub fn binding(
        &self,
        mut seed: u32,
        meshes: [EffectDraw; 6],
        boosters: &[BoosterSource],
        actor_node: impl Fn(u16) -> Option<u32>,
    ) -> Result<Vec<f64>, RuntimeError> {
        let random = std::array::from_fn::<_, 4, _>(|_| {
            seed = seed.wrapping_mul(214013).wrapping_add(2531011);
            ((seed >> 16) & 32767) as f32 / 32767.
        });
        let mut values = vec![
            seed.into(),
            (-0.2_f32 * random[0]).into(),
            (0.2_f32 * random[2]).into(),
            self.width,
            self.points.len() as f64,
        ];
        values.extend(self.points.iter().flatten().copied());
        for mesh in meshes {
            values.extend([f64::from(mesh.geometry), f64::from(mesh.draw)]);
        }
        values.push(boosters.len() as f64);
        append_boosters(&mut values, boosters, actor_node)?;
        Ok(values)
    }
}

fn append_boosters(
    values: &mut Vec<f64>,
    boosters: &[BoosterSource],
    actor_node: impl Fn(u16) -> Option<u32>,
) -> Result<(), RuntimeError> {
    for row in boosters {
        let node = actor_node(row.attachment)
            .ok_or_else(|| RuntimeError::message("Race booster attachment missing from actor"))?;
        values.extend([
            f64::from(row.source),
            f64::from(row.kind),
            f64::from(node),
            f64::from(row.scene),
            f64::from(row.flags),
        ]);
        values.extend(row.local);
    }
    Ok(())
}

impl RaceVehiclePlan {
    /// Bind per-actor visual effects without requiring a live race or physics owner.
    pub(crate) fn bind_replay(
        &self,
        renderer: &mut BevyRenderer,
        view: u32,
        actor: u32,
        surfaces: &[EffectDraw],
        boosters: &[BoosterSource],
        actor_node: impl Fn(u16) -> Option<u32>,
        stamps: &[f64],
        offset: f64,
    ) -> Result<(), RuntimeError> {
        if self.drift.is_none() && boosters.is_empty() {
            return Ok(());
        }
        let drift = self
            .drift
            .as_ref()
            .map(|plan| {
                let meshes = surfaces
                    .try_into()
                    .map_err(|_| RuntimeError::message("Missing replay drift surfaces"))?;
                plan.binding(actor, meshes, &[], &actor_node)
            })
            .transpose()?;
        let mut rows = Vec::new();
        append_boosters(&mut rows, boosters, actor_node)?;
        let mut world = renderer.main_world()?;
        let actor = actor as usize;
        let nodes = world_scene::actor(&world, view, actor)?.matrices.len();
        world_scene::edit(&mut world, view, |model| {
            crate::race_fx::RecordedFx::bind(
                model,
                actor,
                nodes,
                &rows,
                drift.as_deref(),
                stamps,
                offset,
            )
        })
    }
}

impl BevyRenderer {
    /// Register surface draws before the actor is admitted to this view. The
    /// view owns the identity scene and its buffers until remove_view.
    pub fn map_race_vehicle_surfaces(
        &mut self,
        view: u32,
        textures: &[(SurfaceEffect, u32)],
    ) -> Result<Vec<EffectDraw>, RuntimeError> {
        if textures.is_empty() {
            return Ok(Vec::new());
        }
        let mut world = self.main_world()?;
        register_surfaces(&mut world, view, textures)
    }

    pub fn map_race_vehicle_booster(
        &mut self,
        view: u32,
        plan: &BoosterPlan,
        selected_path: &str,
        variant: &ResourceAsset,
        textures: &[f64],
    ) -> Result<BoosterSource, RuntimeError> {
        let mut world = self.main_world()?;
        let source = world_scene::get_model(&world, view)
            .ok_or_else(|| RuntimeError::message("Stale race effects view"))?
            .instance
            .sources
            .len();
        let scene = world_scene::raw_source(&mut world, view, variant, &PARENT, textures)?;
        Ok(plan.source_binding(
            selected_path,
            source as u32,
            scene,
            crate::actor_math::wide(crate::actor_math::ID),
        ))
    }
}

fn register_surfaces(
    world: &mut bevy::prelude::World,
    view: u32,
    textures: &[(SurfaceEffect, u32)],
) -> Result<Vec<EffectDraw>, RuntimeError> {
    register_effect_draws(world, view, |model, source| {
        textures
            .iter()
            .map(|&(effect, texture)| surface_draw(model, source, effect, texture))
            .collect()
    })
}

pub(crate) fn register_effect_draws<T>(
    world: &mut bevy::prelude::World,
    view: u32,
    add: impl FnOnce(&mut world_scene::ModelMut<'_>, u32) -> Result<T, &'static str>,
) -> Result<T, RuntimeError> {
    let scene =
        core::scenes::create(world, [1, 0, 0, 0, 0], true).map_err(RuntimeError::message)?;
    let result = (|| {
        let mut input = [0.; 32];
        input[..15].copy_from_slice(&[0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1., 1., 1.]);
        for (kind, values) in [
            (0, &[-1., 0., 0., -1., -1., 0., 0., 0., 0., 0., 0., 0.][..]),
            (2, &[1., 1., 1., 0., 0., 0., 1., 0.]),
            (3, &input[..]),
            (4, &PARENT[..16]),
            (10, &[2., 0., 0., 0., 0., 0., 0.]),
        ] {
            core::buffer_in_world(world, 4, kind, scene, 0, values.len(), Some(values))
                .map_err(RuntimeError::message)?;
        }
        core::scenes::seal(world, scene).map_err(RuntimeError::message)?;
        world_scene::edit(world, view, |model| {
            let counts = (
                model.instance.geometries.len(),
                model.instance.materials.len(),
                model.instance.sources.len(),
                model.instance.draws.len(),
                model.view.public_draws.len(),
            );
            let added = world_scene::source_internal(model, scene, &PARENT, &[-1., 1., -1., 0., 0.], true)
                .and_then(|source| add(model, source));
            if added.is_ok() {
                model.instance.owned_scenes.push(scene);
            } else {
                model.instance.geometries.truncate(counts.0);
                model.instance.materials.truncate(counts.1);
                model.instance.sources.truncate(counts.2);
                model.instance.draws.truncate(counts.3);
                model.view.public_draws.truncate(counts.4);
            }
            added
        })
    })();
    if result.is_err() {
        core::scenes::dispose(world, scene);
    }
    result
}

fn surface_draw(
    model: &mut world_scene::ModelMut<'_>,
    source: u32,
    effect: SurfaceEffect,
    texture: u32,
) -> Result<EffectDraw, &'static str> {
    if matches!(effect, SurfaceEffect::Exhaust | SurfaceEffect::CrashSpark | SurfaceEffect::CrashCloud
        | SurfaceEffect::TailLamp | SurfaceEffect::LampFlare)
    {
        return driving::draw_surface(model, source, effect, texture);
    }
    let shadow = effect == SurfaceEffect::Shadow;
    let wind = effect == SurfaceEffect::ZetAir;
    let smoke = matches!(effect, SurfaceEffect::Smoke | SurfaceEffect::AdditiveSmoke);
    let geometry = if shadow {
        let vertices: Vec<_> = [[0., 0.], [1., 0.], [0., 1.], [1., 1.]]
            .into_iter()
            .flat_map(|[u, v]| [0., 0., 0., u, v, 1., 1., 1., 1.])
            .collect();
        world_scene::geometry(model, &vertices, &[0, 1, 2, 2, 1, 3])?
    } else if wind {
        world_scene::geometry(model, &[0.; 300 * 9], &(0..300).collect::<Vec<_>>())?
    } else {
        world_scene::reserve_drift_geometry(model, !smoke)?
    };
    let alpha = if shadow { 1. / 255. } else { 0. };
    let dst_blend = if effect == SurfaceEffect::AdditiveSmoke {
        2.
    } else {
        6.
    };
    let mut values = [
        texture.into(),
        1.,
        4.,
        1.,
        f64::from(shadow),
        7.,
        alpha,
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
        5.,
        dst_blend,
        4.,
        0.,
        2.,
        0.,
        0.,
        0.,
        0.,
        1.,
        0.,
    ];
    if shadow {
        values[13] = ContactShadowAppearance::new(model.instance.drift_pbr.is_some()).opacity;
    }
    if wind {
        values[13] = 175. / 255.;
        values[31] = 2. + 6. * 16.;
    }
    let material = world_scene::material(model, &values)?;
    let draw = model.view.public_draws.len() as u32;
    let bias = if smoke || wind { 0. } else { 2000. };
    world_scene::draw(
        model,
        &[
            source.into(),
            0.,
            geometry.into(),
            material.into(),
            0.,
            0.,
            bias,
            1.,
            f64::from(smoke || wind),
        ],
    )?;
    Ok(EffectDraw { geometry, draw })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equipped_skid_changes_only_the_first_drift_texture_and_requires_one_exact_source() {
        let factory = drift_textures(None).unwrap();
        let equipped = drift_textures(Some("fixture_Δ")).unwrap();
        let unequipped = drift_textures(None).unwrap();
        let stock = serde_json::to_value(&factory).unwrap();
        let custom = serde_json::to_value(&equipped).unwrap();
        assert_eq!(stock, serde_json::to_value(unequipped).unwrap());
        assert_eq!(
            stock.as_array().unwrap()[1..],
            custom.as_array().unwrap()[1..]
        );

        let skid = &equipped[0];
        let selected = "stuff/skidMark/texture/fixture_Δ.kng";
        assert_eq!(custom[0]["effect"], "skid");
        assert_eq!(custom[0]["requireUniqueSource"], true);
        assert_eq!(skid.paths.len(), 6);
        assert_eq!(
            skid.resolve(|path| Ok((path == selected).then_some(27))).unwrap(),
            (selected, 27)
        );
        assert!(skid
            .resolve(|path| Ok(path.ends_with(".png").then_some(27)))
            .unwrap_err()
            .contains("Ambiguous"));
        assert!(skid
            .resolve(|_| Ok(None::<()>))
            .unwrap_err()
            .contains("Missing"));
        assert!(drift_textures(Some("../fixture")).is_err());

        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![77; 64 * 64 * 4])
            .unwrap();
        let (layout, pixels) = skid.decode(&png).unwrap();
        assert_eq!(&layout[1..3], &[64, 64]);
        assert_eq!(&layout[4..8], &[1000, 1000, 1003, 1003]);
        assert_eq!(pixels, vec![77; 64 * 64 * 4]);
        assert!(skid.decode(b"unsupported image format").is_err());
    }

    #[test]
    fn surface_draws_use_dynamic_storage_and_retire_their_scene() {
        let mut world = bevy::prelude::World::new();
        world.insert_resource(crate::simulation::Owner {
            generation: 1,
            active: true,
            ..Default::default()
        });
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::gpu_publication::Queue>();
        core::in_world(&mut world, core::prepare);
        for (drift_pbr, opacity, lift) in [(false, 1., 0.), (true, 0.55, 0.015)] {
            assert_shadow_surface(&mut world, drift_pbr, opacity, lift);
        }
    }

    fn assert_shadow_surface(world: &mut bevy::prelude::World, drift_pbr: bool, opacity: f64, lift: f32) {
        let view = crate::views::create_view(world).unwrap();
        world_scene::create(world, view, 1, false).unwrap();
        if drift_pbr {
            world_scene::drift_pbr(world, view, "{}").unwrap();
        }
        world_scene::edit(world, view, |model| {
            world_scene::texture(
                model,
                &[0, 1, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 1, 1, 4],
                &[255; 4],
            )
        })
        .unwrap();
        let effects = [
            SurfaceEffect::Shadow,
            SurfaceEffect::Skid,
            SurfaceEffect::AdditiveSmoke,
        ];
        let registration = effects.map(|effect| (effect, 0));
        let draws = register_surfaces(world, view, &registration).unwrap();
        world_scene::append_actor(
            world,
            view,
            crate::actor_model::actor_component_tests::actor(),
        )
        .unwrap();
        let shadow = ShadowPlan {
            object: 7,
            rectangle: [1., -1., -1., 1.],
            texture: SurfaceTexture {
                paths: vec![],
                effect: SurfaceEffect::Shadow,
                size: [64, 64],
                require_unique_source: false,
            },
        }
        .binding(draws[0], 0);
        bind_contact_shadow(world, view, &shadow).unwrap();
        let model = world_scene::get_model(world, view).unwrap();
        assert_eq!(model.instance.race_shadow.unwrap().lift, lift);
        assert_eq!(model.view.public_draws.len(), 3);
        for (draw, effect) in draws.into_iter().zip(effects) {
            let geometry = &model.instance.geometries[draw.geometry as usize];
            let draw = &model.instance.draws[model.view.public_draws[draw.draw as usize]];
            assert!(geometry.dynamic && draw.transparent);
            assert_eq!(draw.count, 0);
            assert_eq!(
                draw.phase,
                u32::from(effect == SurfaceEffect::AdditiveSmoke)
            );
            if effect == SurfaceEffect::Shadow {
                assert_eq!(&geometry.indices[..], &[0, 1, 2, 2, 1, 3]);
                assert_eq!(model.instance.materials[draw.material].values[13], opacity);
            } else {
                assert!(geometry.vertex_capacity > 0);
                assert_eq!(model.instance.materials[draw.material].values[13], 1.);
            }
        }
        let scene = model.instance.owned_scenes[0];
        // Legacy packets carry their own source placement and must not get
        // the shared lift, including on Drift views.
        world_scene::view_prepare::race_shadow(world, view, &shadow, 0.).unwrap();
        assert_eq!(
            world_scene::get_model(world, view).unwrap().instance.race_shadow.unwrap().lift,
            0.
        );
        assert!(core::scenes::matrix(world, scene, 0).is_some());
        world_scene::dispose(world, view).unwrap();
        assert!(core::scenes::matrix(world, scene, 0).is_none());
    }

    #[test]
    fn selects_family_and_animation_bindings_from_authored_names() {
        let visual = openkart_resources::vehicle::presentation(&json!({"body":{"attributes":[
            {"name":"Port0","value":"mod2a1"}, {"name":"BoosterType0","value":"fictional"},
            {"name":"BoosterWaveType","value":"effect_zero"}
        ]}}))
        .unwrap();
        let plans = booster_plans(
            1,
            |name| (name == "mod2a1").then_some(41),
            &visual,
            RaceVehicleOptions {
                grade: 8,
                ..Default::default()
            },
        );
        let flame = &plans[0];
        assert_eq!(flame.object, 41);
        assert_eq!(flame.paths, ["effect/booster/fictional/booster.1s"]);
        assert_eq!(flame.flags, 14);
        assert!(plans.iter().any(|plan| plan.paths
            == [
                "effect/booster/fictional/boosterDual_S.1s",
                "effect/booster/fictional/boosterDual.1s"
            ]));
        let wave = plans.iter().find(|plan| plan.kind == 5).unwrap();
        let root_pose = crate::actor_math::wide(crate::actor_math::ID);
        let wave = wave.source_binding(&wave.paths[0], 3, 7, root_pose);
        assert_eq!((wave.attachment, wave.flags), (1, 1));
        let config = DriftPlan {
            width: 0.25,
            points: vec![[1., 2., 0.]],
            textures: drift_textures(None).unwrap(),
        }
        .binding(0, [EffectDraw::default(); 6], &[wave], |object| {
            (object == 1).then_some(11)
        })
        .unwrap();
        assert_eq!(&config[3..8], &[0.25, 1., 1., 2., 0.]);
        assert_eq!(&config[20..26], &[1., 3., 5., 11., 7., 1.]);
        assert_eq!(&config[26..], &root_pose);
    }
}

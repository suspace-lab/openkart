//! Pack-backed, race-independent scenes. No race lifecycle or records.
use super::*;
use crate::{AssetKind, Catalog, RacePack};
pub(super) use scene_assets::scene_settings_or_default;
pub(crate) use scene_assets::ReplayEngine;
use std::path::Path;

// The race world and viewer share asset defaults without needing a renderer or audio device.
mod scene_assets {
    use super::scene_settings;
    use openkart_resources::{asset_graph::SceneSettings, AssetGraph};
    use serde_json::Value;

    pub(crate) fn scene_settings_or_default(graph: &AssetGraph) -> SceneSettings {
        scene_settings(graph).unwrap_or_else(|reason| {
            eprintln!("Track scene settings unavailable: {reason}; using default environment");
            SceneSettings::default()
        })
    }

    pub(crate) enum ReplayEngine {
        Archive { engine: String, grade: u16 },
        Content(openkart_content::Pcm),
    }

    impl ReplayEngine {
        pub(super) fn archive(presentation: &Value, grade: u16) -> Self {
            // An empty engine name still selects the common archive sounds.
            Self::Archive {
                engine: presentation["engineSound"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                grade,
            }
        }

        pub(crate) fn content(
            sound: openkart_content::Result<Option<openkart_content::Pcm>>,
        ) -> Result<Self, &'static str> {
            sound
                .map_err(|err| err.code)?
                .map(Self::Content)
                .ok_or("no engine sound configured")
        }
    }
}

pub struct Scene {
    pub(crate) view: u32,
    pub(crate) target: u32,
    bounds: [[f64; 3]; 2],
    top: bool,
    rigid: bool,
    rider: Option<([u32; 2], [[f64; 4]; 4])>,
    look: Option<RaceWorldLook>,
    pub(crate) replay_audio: Vec<ReplayEngine>,
    pub(crate) pitch: f64,
    transform_preview: bool,
    transform_custom: bool,
    preview_fx: bool,
}

pub fn render_preview(
    mut pack: RacePack,
    catalog: &Catalog,
    kind: AssetKind,
    id: &str,
    size: [u32; 2],
    output: &Path,
) -> Result<String, String> {
    let mut client = pack.take_client()?;
    preview(size, output, |gpu, session| {
        Scene::load(gpu, session, &mut client, catalog, kind, id, None)
    })
}
pub fn render_model_preview(
    model: &openkart_content::ModelData,
    top: bool,
    size: [u32; 2],
    output: &Path,
) -> Result<String, String> {
    preview(size, output, |gpu, session| {
        Scene::rigid(gpu, session, Some(model), None, top, false)
    })
}
fn preview(
    size: [u32; 2],
    output: &Path,
    load: impl FnOnce(&mut BevyRenderer, u32) -> Result<Scene, String>,
) -> Result<String, String> {
    if size.iter().any(|n| !(1..=4096).contains(n)) {
        return Err("invalid preview size".into());
    }
    let mut gpu = pollster::block_on(BevyRenderer::offscreen(size, false)).map_err(msg)?;
    let session = gpu.simulation_begin().map_err(msg)?;
    let scene = load(&mut gpu, session)?;
    scene.draw(&mut gpu, 0., 0.55, 1., true, None, None)?;
    gpu.save_presented_png(scene.target, output).map_err(msg)?;
    Ok(gpu.backend())
}

impl<'a> PendingView<'a> {
    fn preview(renderer: &'a mut BevyRenderer, session: u32) -> Result<Self, String> {
        let size = renderer.surface_size();
        let pending = Self::new(renderer, size)?;
        let view = pending.view;
        pending
            .renderer
            .map_create(view, session, false)
            .map_err(msg)?;
        pending.renderer.map_world_depth16(view).map_err(msg)?;
        Ok(pending)
    }
}

impl<'a, 'b> TextureUploader<'a, 'b> {
    fn for_preview(
        pending: &'a mut PendingView<'_>,
        client: &'a mut Client<'b>,
    ) -> Result<(Self, u32), String> {
        let view = pending.view;
        let mut uploader = Self {
            client,
            renderer: pending.renderer,
            view,
            resident: HashMap::new(),
            plate_loaded: false,
            plate: None,
        };
        let (toon, _) = uploader.required(
            &["etc_/toon.png".into(), "etc/toon.png".into()],
            TextureSampler::clamp_linear(),
        )?;
        uploader.renderer.map_toon(view, toon).map_err(msg)?;
        Ok((uploader, toon))
    }
}

impl Scene {
    pub fn load(
        gpu: &mut BevyRenderer,
        session: u32,
        client: &mut Client<'_>,
        catalog: &Catalog,
        kind: AssetKind,
        id: &str,
        chase: Option<&GhostPlayback>,
    ) -> Result<Self, String> {
        if !catalog.entries(kind).iter().any(|e| e.id == id) {
            return Err("unknown asset".into());
        }
        let top = matches!(kind, AssetKind::Track);
        let (path, bytes) = match kind {
            AssetKind::Kart => client.read_kart(id)?,
            AssetKind::Character => client.read_character(id)?,
            AssetKind::Track => {
                let track = client.read_track(id)?;
                (track.path, track.bytes)
            }
        };
        let root = parent(&path)?;
        let graph = if top {
            crate::parse_track(&bytes)?
        } else {
            crate::parse_model(&bytes, "model")?
        };
        let look = chase.map(|_| RaceWorldLook::from_scene(&scene_settings_or_default(&graph)));
        let asset = ResourceAsset::from_graph(graph, bytes.len()).map_err(msg)?;

        let mut pending = PendingView::preview(gpu, session)?;
        let view = pending.view;
        let (mut uploader, toon) = TextureUploader::for_preview(&mut pending, client)?;
        let mut replay_audio = Vec::new();
        let bounds = if top {
            let dirs = track_texture_directories(uploader.client, root, id, false)?;
            let mut missing = BTreeSet::new();
            if let Some(look) = &look {
                uploader.renderer.map_gpu_skin(view, true).map_err(msg)?;
                if let Some(fog) = look.fog {
                    uploader.renderer.map_fog(view, &fog).map_err(msg)?;
                }
                uploader.skydome(root, &dirs, &mut missing)?;
            }
            let bindings = uploader.scene_bindings(&asset, &dirs, &mut missing)?;
            let scene = uploader
                .renderer
                .map_raw_source(view, &asset, &CLIENT_TO_WORLD_TRACK, &bindings)
                .map_err(msg)?;
            if let Some(replay) = chase {
                replay_audio = uploader.replay_drivers(catalog, replay, toon)?;
            }
            if chase.is_none() && uploader.client.is_p219() {
                uploader
                    .renderer
                    .initial_track_bounds(&asset, scene)
                    .map_err(msg)?
            } else {
                asset.display_bounds().map_err(msg)?
            }
        } else {
            let paint = catalog.actor_paint(kind, id);
            let (body, _) = if matches!(kind, AssetKind::Kart) {
                let (shared, secondary) = uploader.client.kart_model_layers(root)?;
                let (mask, details, overlay) = uploader.kart_layers(root, shared.as_deref())?;
                uploader.layered_actor_with_plate(
                    &mask,
                    &details,
                    Some(&overlay),
                    paint,
                    None,
                    secondary,
                )?
            } else {
                let details = ["1.png", "body.dds", "body.tga"].map(|f| format!("{root}/{f}"));
                uploader.layered_actor(&format!("{root}/0.png"), &details, None, paint)?
            };
            let (face, clips, motions) = if matches!(kind, AssetKind::Character) {
                let split = ["f00_1.png", "f00_1.tga"].map(|f| format!("{root}/{f}"));
                let face = if uploader.client.find_first(&split)?.is_some() {
                    uploader
                        .layered_actor(&format!("{root}/f00_0.png"), &split, None, paint)?
                        .0
                } else {
                    uploader
                        .required(
                            &["f00_0.png", "f00.png", "f00_0.tga", "f00.tga"]
                                .map(|f| format!("{root}/{f}")),
                            TextureSampler::repeat_linear(),
                        )?
                        .0
                };
                let (clips, motions, _, _) =
                    openkart_race_hud::character_motion::bind_character(root, 0, |path| {
                        uploader
                            .client
                            .find(path)?
                            .map(|bytes| {
                                ResourceAsset::new("characterAnimation", &bytes).map_err(msg)
                            })
                            .transpose()
                    })?;
                (face, clips, motions)
            } else {
                (body, Vec::new(), Vec::new())
            };
            uploader.renderer.map_gpu_skin(view, true).map_err(msg)?;
            uploader
                .renderer
                .display_model(view, &asset, [toon, body, face], &clips, &motions)
                .map_err(msg)?
        };
        Ok(Self {
            view,
            target: pending.commit(),
            bounds,
            top,
            rigid: false,
            rider: None,
            look,
            replay_audio,
            pitch: 0.29,
            transform_preview: false,
            transform_custom: false,
            preview_fx: false,
        })
    }

    pub(crate) fn rigid(
        gpu: &mut BevyRenderer,
        session: u32,
        model: Option<&openkart_content::ModelData>,
        driver: Option<&(
            openkart_content::ModelData,
            openkart_content::ModelData,
            [f64; 3],
        )>,
        top: bool,
        chase: bool,
    ) -> Result<Self, String> {
        let pending = PendingView::preview(gpu, session)?;
        let view = pending.view;
        let gpu = &mut *pending.renderer;
        let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        let mut instance =
            |asset: &openkart_content::ModelData, offset: [f64; 3]| -> Result<u32, String> {
                for p in asset
                    .nodes
                    .iter()
                    .flat_map(|n| &n.primitives)
                    .flat_map(|p| &p.positions)
                {
                    for i in 0..3 {
                        let v = f64::from(p[i]) + offset[i];
                        bounds[0][i] = bounds[0][i].min(v);
                        bounds[1][i] = bounds[1][i].max(v);
                    }
                }
                let parts = crate::desktop::content::upload(gpu, view, asset, &mut || Ok(()))
                    .map_err(msg)?;
                gpu.content_instance(view, &parts).map_err(msg)
            };
        if let Some(asset) = model {
            instance(asset, [0.; 3])?;
        }
        let rider = if let Some((kart, character, seat)) = driver {
            let roots = [instance(kart, [0.; 3])?, instance(character, *seat)?];
            let seat = openkart_content::SceneData::seat_transform(*seat);
            let identity = openkart_content::SceneData::seat_transform([0.; 3]);
            gpu.rigid_replay_pose(
                view,
                roots,
                seat,
                identity.as_flattened().try_into().unwrap(),
                true,
            )
            .map_err(msg)?;
            Some((roots, seat))
        } else {
            None
        };
        Ok(Self {
            view,
            target: pending.commit(),
            bounds,
            top,
            rigid: true,
            rider,
            look: chase.then(|| RaceWorldLook::from_scene(&Default::default())),
            replay_audio: Vec::new(),
            pitch: 0.29,
            transform_preview: false,
            transform_custom: false,
            preview_fx: false,
        })
    }

    pub fn is_chase(&self) -> bool {
        self.look.is_some()
    }

    fn display_camera(&self, [w, h]: [f64; 2], yaw: f64, zoom: f64, panel: bool) -> [f64; 53] {
        let [min, max] = self.bounds;
        let center = std::array::from_fn(|i| 0.5 * (min[i] + max[i]));
        let [dx, dy, dz]: [f64; 3] = std::array::from_fn(|i| 0.5 * (max[i] - min[i]));
        let aspect = w / h;
        let radius = dx.hypot(dy).hypot(dz);
        let (direction, span) = if self.top {
            (
                [0., 1., 0.],
                dx.max(
                    dz * aspect
                        * if panel {
                            h / (h - 110.).max(h * 0.5)
                        } else {
                            1.
                        },
                ),
            )
        } else {
            let pitch = self.pitch;
            let right = dx * yaw.cos().abs() + dz * yaw.sin().abs();
            let depth = dx * yaw.sin().abs() + dz * yaw.cos().abs();
            (
                [
                    yaw.sin() * pitch.cos(),
                    pitch.sin(),
                    yaw.cos() * pitch.cos(),
                ],
                right.max((dy * pitch.cos() + depth * pitch.sin()) * aspect),
            )
        };
        let depth = if self.top { dy } else { radius };
        let distance = (span * 3.05 + depth) / zoom;
        openkart_race_engine::display_camera(center, direction, distance, aspect, depth * 1.1)
    }

    pub fn draw(
        &self,
        gpu: &mut BevyRenderer,
        time: f64,
        yaw: f64,
        zoom: f64,
        still: bool,
        overlay: Option<&crate::viewer::Panel>,
        chase: Option<&crate::viewer::ChaseFrame>,
    ) -> Result<(), String> {
        let size = gpu.surface_size();
        let [w, h] = size.map(f64::from);
        let camera = if let Some(look) = &self.look {
            if let Some(chase) = chase {
                let mut camera = chase.camera;
                camera[30] = w / h;
                camera[31] = look.camera_far;
                let actors = if let Some((roots, seat)) = self.rider {
                    let (pose, visible) = chase.rigid;
                    gpu.rigid_replay_pose(self.view, roots, seat, pose, visible)
                        .map_err(msg)?;
                    &[][..]
                } else {
                    &chase.actors[..]
                };
                gpu.map_follow_prepare(self.view, time as u32, &camera, actors, "", &[w, h])
                    .map_err(msg)?;
            }
            None
        } else {
            let camera = self.display_camera([w, h], yaw, zoom, overlay.is_some());
            if self.transform_preview && self.preview_fx {
                gpu.map_preview_fx_command(self.view, 0, &[3., 0., 0., 0., time])
                    .map_err(msg)?;
            }
            let transform_input = if self.transform_preview {
                let mut input = [0.; 64];
                // Actor input layout (race/sample.rs, actor/model/*.rs):
                // [0] forward speed, [3] booster animation state,
                // [28..31] velocity (wheel roll/exhaust), [31..35] wheel
                // compression [0..1], [35] wheel steer, [38] wheels enabled
                // (1 = full), [40..41] visibility override, [42] dual mode,
                // [43] physics/animation state, [44] display speed km/h,
                // [45] forced transform slot, [46] kart animation policy.
                input[0] = 30.;
                input[3] = 3.;
                input[28..31].copy_from_slice(&[0., 0., 30.]);
                input[31..35].fill(0.5);
                input[38] = 1.;
                input[40] = 1.;
                input[41] = 1.;
                input[42] = if self.transform_custom { 1. } else { 0. };
                input[43] = 3.;
                input[44] = 320.;
                input[46] = 1.;
                Some(input)
            } else {
                None
            };
            let default_input = [0.; 64];
            let inputs: &[f64] = if self.top || self.rigid {
                &[]
            } else if let Some(input) = &transform_input {
                &input[..]
            } else {
                &default_input[..]
            };
            gpu.map_actor_prepare(self.view, time, &camera, inputs, &[w, h])
                .map_err(msg)?;
            Some(camera)
        };
        let mut commands = Vec::new();
        for pass in [
            FramePass::Clear,
            FramePass::World {
                depth_resolve: true,
            },
        ] {
            commands.extend(pass.port_row(self.target, self.view, size).unwrap());
        }
        let mut bytes = vec![0; 256];
        if let Some(panel) = overlay {
            panel.draw(
                self.target,
                camera.as_ref(),
                size,
                &mut commands,
                &mut bytes,
            )?;
        }
        gpu.port_frame(
            time,
            &commands,
            if still {
                &[0.; 4]
            } else if let Some(look) = &self.look {
                &look.clear_color
            } else {
                &[0.06, 0.1, 0.16, 1.]
            },
            &bytes,
            self.target,
            &[],
            if still { 4 } else { 0 },
        )
        .map_err(msg)?;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Display {
    pub kart: String,
    pub character: String,
    pub color: Option<u32>,
    pub uniform_id: Option<u16>,
    pub plate_id: Option<u16>,
    pub decal_id: Option<u16>,
    #[serde(default)]
    pub pet_id: Option<u16>,
    #[serde(default)]
    pub flying_pet_id: Option<u16>,
    #[serde(default)]
    pub balloon_id: Option<u16>,
    #[serde(default)]
    pub head_band_id: Option<u16>,
    #[serde(default)]
    pub goggle_id: Option<u16>,
    #[serde(default)]
    pub hand_gear_l_id: Option<u16>,
    #[serde(default)]
    pub head_phone_id: Option<u16>,
    #[serde(default)]
    pub aura_id: Option<u16>,
    #[serde(default)]
    pub wrap_id: Option<String>,
    #[serde(default)]
    pub tail_light_id: Option<String>,
    #[serde(default)]
    pub exhaust_id: Option<String>,
    #[serde(default)]
    pub transform_preview: bool,
}

/// Split a prefixed parts selector such as `partsCoating12:3` / `3` into its
/// optional ItemTable tag and catalog selector.
fn split_parts_selector(value: &str) -> Result<(Option<&str>, crate::EquipmentItem), String> {
    let value = value.trim();
    if let Some((tag, id)) = value.rsplit_once(':') {
        let id: u16 = id
            .trim()
            .parse()
            .map_err(|_| format!("invalid equipment item {value}"))?;
        return Ok((Some(tag.trim()), crate::EquipmentItem::Id(id)));
    }
    if let Ok(id) = value.parse::<u16>() {
        return Ok((None, crate::EquipmentItem::Id(id)));
    }
    Ok((None, crate::EquipmentItem::Name(value.to_owned())))
}

/// Resolve each decoration slot independently if the combined selection has
/// an unavailable item, rather than failing the entire showroom.
fn showroom_decorations(
    client: &mut Client<'_>,
    character: &str,
    selection: &crate::RaceEquipmentSelection,
) -> Vec<crate::host::cosmetics::RiderDecoration> {
    use crate::host::cosmetics;
    match cosmetics::resolve_decorations(client, character, selection) {
        Ok(mounts) => mounts,
        Err(error) => {
            eprintln!(
                "openkart: warning: rider decorations unavailable ({error}); resolving each slot"
            );
            let slots = [
                (
                    "balloon",
                    crate::RaceEquipmentSelection {
                        balloon_id: selection.balloon_id.clone(),
                        ..Default::default()
                    },
                ),
                (
                    "goggle",
                    crate::RaceEquipmentSelection {
                        goggle_id: selection.goggle_id.clone(),
                        ..Default::default()
                    },
                ),
                (
                    "headBand",
                    crate::RaceEquipmentSelection {
                        head_band_id: selection.head_band_id.clone(),
                        ..Default::default()
                    },
                ),
                (
                    "headPhone",
                    crate::RaceEquipmentSelection {
                        head_phone_id: selection.head_phone_id.clone(),
                        ..Default::default()
                    },
                ),
                (
                    "handGearL",
                    crate::RaceEquipmentSelection {
                        hand_gear_l_id: selection.hand_gear_l_id.clone(),
                        ..Default::default()
                    },
                ),
                (
                    "aura",
                    crate::RaceEquipmentSelection {
                        aura_id: selection.aura_id.clone(),
                        ..Default::default()
                    },
                ),
            ];
            let mut mounts = Vec::new();
            for (slot, part) in slots {
                if !part.has_cosmetics() {
                    continue;
                }
                match cosmetics::resolve_decorations(client, character, &part) {
                    Ok(rows) => mounts.extend(rows),
                    Err(error) => eprintln!(
                        "openkart: warning: rider decoration {slot} unavailable: {error}; skipping"
                    ),
                }
            }
            mounts
        }
    }
}

fn showroom_pet_model(
    client: &mut Client<'_>,
    kart: &str,
    slot: openkart_resources::equipment::catalog::EquipmentSlot,
    kind: &str,
    id: Option<u16>,
) -> Result<Option<crate::host::race_equipment::RacePetModel>, String> {
    let Some(id) = id else { return Ok(None) };
    let token = |name: &str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
    };
    let catalog = crate::host::cosmetics::equipment_catalog(client)?;
    let item = catalog.select(slot, &crate::EquipmentItem::Id(id), 0., kart)?;
    let name = item
        .row
        .attr("name")
        .filter(|name| token(name))
        .filter(|_| item.id != 0)
        .ok_or_else(|| format!("{kind} item {id} is unavailable in this pack"))?;
    let path = format!("{kind}_/{name}/param.bml");
    let bytes = client
        .find(&path)?
        .ok_or_else(|| format!("missing {kind} model definition {path}"))?;
    let definition = crate::host::bootstrap::parse_pack_table_root(&path, &bytes)?;
    let mut folders = vec![format!("{kind}_/{name}")];
    for folder in crate::host::bootstrap::table_attr(&definition, "addModelFolder")
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
    {
        if !token(folder) {
            return Err(format!("invalid {kind} model folder {folder}"));
        }
        folders.push(format!("{kind}_/{folder}"));
    }
    let sound_folder = crate::host::bootstrap::table_attr(&definition, "petSound")
        .filter(|folder| token(folder))
        .map(str::to_owned);
    Ok(Some(crate::host::race_equipment::RacePetModel {
        id: item.id,
        folders,
        sound_folder,
    }))
}

fn decoration_mount_error(error: &str) -> bool {
    error.contains("decoration")
        || error.contains("requires a visible rider")
        || error.contains("attachment is incompatible with the model")
        || error.contains("balloon requires rear-wheel mounts")
        || error.contains("Missing flying pet effect driver")
        || error.contains("Missing flying pet driver")
}

impl Scene {
    pub fn dispose(self, gpu: &mut BevyRenderer) {
        let _ = gpu.remove_view(self.view);
        let _ = gpu.port_remove(2, self.target);
    }

    pub fn garage(
        gpu: &mut BevyRenderer,
        session: u32,
        client: &mut Client<'_>,
        catalog: &Catalog,
        display: Display,
    ) -> Result<Self, String> {
        for (kind, id) in [
            (AssetKind::Kart, &display.kart),
            (AssetKind::Character, &display.character),
        ] {
            if !catalog.entries(kind).iter().any(|r| &r.id == id) {
                return Err("unknown asset".into());
            }
        }
        let paint = display
            .color
            .map(|id| catalog.palette_color(id).ok_or("unknown color"))
            .transpose()?;
        let paints = [
            paint.or_else(|| catalog.actor_paint(AssetKind::Kart, &display.kart)),
            paint.or_else(|| catalog.actor_paint(AssetKind::Character, &display.character)),
        ];
        Self::display_actor(gpu, session, client, display, paints, catalog.modern_pack())
    }

    fn display_actor(
        gpu: &mut BevyRenderer,
        session: u32,
        client: &mut Client<'_>,
        display: Display,
        [kart_paint, rider_paint]: [Option<ActorPaint>; 2],
        modern: bool,
    ) -> Result<Self, String> {
        use crate::host::race_pet::{FlyingPetAssets, OrdinaryPetAssets, SeatPets};
        use crate::{host::cosmetics, EquipmentItem, RaceEquipmentSelection};
        use openkart_race_engine::race_vehicle::{DrivingFxAssets, DrivingFxPlan, SurfaceEffect};
        let Display {
            kart,
            character,
            plate_id,
            decal_id,
            uniform_id,
            pet_id,
            flying_pet_id,
            balloon_id,
            head_band_id,
            goggle_id,
            hand_gear_l_id,
            head_phone_id,
            aura_id,
            wrap_id,
            tail_light_id,
            exhaust_id,
            transform_preview,
            ..
        } = display;
        let (kp, kb) = client.read_kart(&kart)?;
        let (cp, mut cb) = client.read_character(&character)?;
        let root = parent(&kp)?;
        let character_root = parent(&cp)?;
        let costume = uniform_id
            .map(|id| cosmetics::resolve_uniform(client, &character, &cp, &EquipmentItem::Id(id)))
            .transpose()?
            .flatten();
        if let Some(c) = &costume {
            cb = client.find(&c.model)?.ok_or("missing costume")?;
        }
        let graph = crate::parse_model(&kb, "model").map_err(|e| e.to_string())?;
        let mut selection = RaceEquipmentSelection {
            plate_id: plate_id.map(EquipmentItem::Id),
            decal_id: decal_id.map(EquipmentItem::Id),
            pet_id: pet_id.map(EquipmentItem::Id),
            flying_pet_id: flying_pet_id.map(EquipmentItem::Id),
            balloon_id: balloon_id.map(EquipmentItem::Id),
            head_band_id: head_band_id.map(EquipmentItem::Id),
            goggle_id: goggle_id.map(EquipmentItem::Id),
            hand_gear_l_id: hand_gear_l_id.map(EquipmentItem::Id),
            head_phone_id: head_phone_id.map(EquipmentItem::Id),
            aura_id: aura_id.map(EquipmentItem::Id),
            ..Default::default()
        };
        if let Some(value) = wrap_id {
            let (tag, item) = split_parts_selector(&value)?;
            match tag {
                Some(tag) if tag.eq_ignore_ascii_case("partsCoating12") => {
                    selection.parts_coating12_id = Some(item);
                }
                Some(tag) if tag.eq_ignore_ascii_case("partsCoating") => {
                    selection.parts_coating_id = Some(item);
                }
                Some(tag) => return Err(format!("unknown wrap item category {tag}")),
                None => selection.parts_coating_id = Some(item),
            }
        }
        if let Some(value) = tail_light_id {
            let (tag, item) = split_parts_selector(&value)?;
            match tag {
                Some(tag) if tag.eq_ignore_ascii_case("partsTailLamp12") => {
                    selection.parts_tail_lamp12_id = Some(item);
                }
                Some(tag) if tag.eq_ignore_ascii_case("partsTailLamp") => {
                    selection.parts_tail_lamp_id = Some(item);
                }
                Some(tag) => return Err(format!("unknown tail light item category {tag}")),
                None => selection.parts_tail_lamp_id = Some(item),
            }
        }
        if let Some(value) = exhaust_id {
            let (tag, item) = split_parts_selector(&value)?;
            match tag {
                Some(tag)
                    if tag.eq_ignore_ascii_case("partsBoosterEffect12")
                        || tag.eq_ignore_ascii_case("partsBoosterEffect") =>
                {
                    selection.parts_booster_effect12_id = Some(item);
                }
                Some(tag) => return Err(format!("unknown exhaust item category {tag}")),
                None => selection.parts_booster_effect12_id = Some(item),
            }
        }
        let grade = client.kart_animation_and_grade(&kart)?.grade.unwrap_or(0.);
        let (mut options, mut presentation, vehicle_grade) =
            crate::host::bootstrap::ghost_driver(client, root, modern)?;
        let resolved = cosmetics::resolve(client, root, &graph, &selection, grade)?;
        if let Some(color) = resolved.tail_light.as_deref() {
            for field in [
                "tailLampColorSource",
                "teamTailLampColorSource",
                "shortTrailTailLampColorSource",
            ] {
                presentation[field] = color.into();
            }
        }
        if let Some(effect) = resolved.exhaust.as_deref() {
            presentation["partsBoosterEffect12"] = effect.into();
        }
        let transform_custom = presentation["customTransformOnDual"] == true;
        let character_item = crate::host::bootstrap::character_item_identity(client, &character)?;
        options.disable_character_root = client.disable_character_root(character_item);
        let layers = CharacterLayers::read(client, character_root, options.disable_character_root)?;
        let ordinary_pet = showroom_pet_model(
            client,
            &kart,
            openkart_resources::equipment::catalog::EquipmentSlot::Pet,
            "pet",
            pet_id,
        )?;
        let flying_pet = showroom_pet_model(
            client,
            &kart,
            openkart_resources::equipment::catalog::EquipmentSlot::FlyingPet,
            "flyingPet",
            flying_pet_id,
        )?;
        let shared = client.shared_kart_folder(root, presentation["addModelFolder"].as_str())?;
        let mounts = showroom_decorations(client, &character, &selection);
        let attachment_nodes: Vec<Option<u16>> = {
            let metadata = openkart_resources::skid_metadata::actor_attachments(&graph)
                .map_err(|error| error.to_string())?;
            (0..8)
                .map(|index| {
                    presentation["attachments"][index]
                        .as_str()
                        .and_then(|wanted| {
                            metadata
                                .nodes_by_name()
                                .find(|(name, _)| *name == wanted)
                                .map(|(_, node)| node)
                        })
                })
                .collect()
        };
        let k = ResourceAsset::from_graph(graph, kb.len()).map_err(msg)?;
        let c = ResourceAsset::new("model", &cb).map_err(msg)?;
        let mut bounds = BevyRenderer::kart_bounds(&k).map_err(msg)?;
        let kart_length = bounds[1][2] - bounds[0][2];
        bounds[1][1] += 0.32 * kart_length;
        let accessory_expansion = if selection.balloon_id.is_some() {
            0.14
        } else if selection.flying_pet_id.is_some() {
            0.12
        } else if selection.pet_id.is_some() || selection.aura_id.is_some() {
            0.08
        } else {
            0.0
        };
        if accessory_expansion > 0. {
            bounds[1][1] += accessory_expansion * kart_length;
        }
        let mut effects = vehicle_effects(
            &k,
            root,
            shared.as_deref(),
            &presentation,
            vehicle_grade,
            options.motorcycle,
            resolved.skid_mark.as_deref(),
        )?;
        effects.shadow = None;
        effects.drift = None;
        if !transform_preview {
            effects.boosters.clear();
        } else {
            effects
                .boosters
                .retain(|r| r.kind != openkart_race_engine::race_vehicle::BOOSTER_WAVE_KIND);
        }
        let mut pending = PendingView::preview(gpu, session)?;
        let view = pending.view;
        pending.renderer.map_gpu_skin(view, true).map_err(msg)?;
        let (mut uploader, toon) = TextureUploader::for_preview(&mut pending, client)?;
        if let Some(index) = resolved.wrap {
            let (width, height, rgba) = cosmetics::read_coating_texture(uploader.client, index)?;
            let coating_mounts: [String; 8] = std::array::from_fn(|i| {
                presentation["attachments"][i + 8]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            });
            options.coating = Some(
                uploader
                    .renderer
                    .map_driver_coating(view, index, [width, height], &rgba, coating_mounts)
                    .map_err(msg)?,
            );
        }
        let appearance = uploader.driver_appearance(
            root,
            layers,
            kart_paint,
            rider_paint,
            resolved.plate_path.as_deref(),
            resolved.decal_path.as_deref(),
            costume.as_ref(),
            options,
            &presentation,
        )?;
        let [body, suit, face] = appearance.textures;
        let mut missing = BTreeSet::new();
        let (_surfaces, boosters, kart_clips) =
            uploader.race_vehicle_resources(&effects, shared.as_deref(), &mut missing, true)?;
        let pets = SeatPets::new(&ordinary_pet, &flying_pet, false);
        let ordinary = uploader.ordinary_pet(&pets)?;
        let flying = uploader.flying_pet(&pets, flying_pet.is_some())?;
        let ordinary_models = ordinary.as_ref().map(OrdinaryPetAssets::models);
        let flying_models = flying.as_ref().map(FlyingPetAssets::models);
        let clip_refs: Vec<&ResourceAsset> = appearance.clips.iter().collect();
        let mut decoration_missing = BTreeSet::new();
        let mut mounted: Option<(u32, std::collections::BTreeMap<u16, u32>, u32)> = None;
        let mut last_error: Option<String> = None;
        let decoration_count = mounts.len();
        let mut masks: Vec<u32> = (0..(1u32 << decoration_count)).collect();
        masks.sort_by_key(|mask| {
            (
                std::cmp::Reverse(mask.count_ones()),
                std::cmp::Reverse(*mask),
            )
        });
        for mask in masks {
            let mut decorations = Vec::new();
            for (index, mount) in mounts.iter().enumerate() {
                if mask & (1 << index) == 0 {
                    continue;
                }
                match uploader.driver_decorations(
                    std::iter::once(mount),
                    kart_paint,
                    &mut decoration_missing,
                ) {
                    Ok(rows) => decorations.extend(rows),
                    Err(error) => eprintln!(
                        "openkart: warning: decoration {:?} unavailable: {error}; skipping",
                        mount.slot
                    ),
                }
            }
            match uploader.renderer.map_equipped_race_driver(
                view,
                &k,
                &c,
                &clip_refs,
                &appearance.motions,
                [toon, body, suit, face],
                &appearance.options,
                Some((&effects.animation, &kart_clips)),
                ordinary_models.as_ref(),
                flying_models.as_ref(),
                None,
                &decorations,
            ) {
                Ok(value) => {
                    mounted = Some(value);
                    break;
                }
                Err(error) => {
                    let error = msg(error);
                    if mask == 0 || !decoration_mount_error(&error) {
                        return Err(error);
                    }
                    eprintln!(
                        "openkart: warning: decoration mount unavailable ({error}); skipping incompatible decoration"
                    );
                    last_error = Some(error);
                }
            }
        }
        let (actor, nodes, driver_root) = match mounted {
            Some(value) => value,
            None => {
                return Err(last_error.unwrap_or_else(|| "decoration mount failed".into()));
            }
        };
        uploader
            .renderer
            .start_race_decorations(view, false)
            .map_err(msg)?;
        if transform_preview {
            match DrivingFxPlan::from_model(&k, &presentation, vehicle_grade, Vec::new(), 0) {
                Ok(plan) => {
                    if !plan.tail_nodes.is_empty() {
                        if let Some(texture) = plan
                            .textures
                            .iter()
                            .find(|texture| texture.effect == SurfaceEffect::TailLamp)
                        {
                            let result = (|| -> Result<(), String> {
                                let (_, layout, rgba) =
                                    read_vehicle_texture(uploader.client, texture)?;
                                let slot = uploader
                                    .renderer
                                    .map_texture(view, &layout[..], &rgba[..])
                                    .map_err(msg)?;
                                let textures =
                                    vec![(SurfaceEffect::TailLamp, slot); plan.tail_nodes.len()];
                                let draws = uploader
                                    .renderer
                                    .map_race_vehicle_surfaces(view, &textures)
                                    .map_err(msg)?;
                                let assets = DrivingFxAssets {
                                    tails: draws,
                                    ..Default::default()
                                };
                                uploader
                                    .renderer
                                    .map_local_driving_fx(
                                        view,
                                        &k,
                                        &plan,
                                        &assets,
                                        &[(actor, driver_root)],
                                        |object: u16| nodes.get(&object).copied(),
                                        0.,
                                        0,
                                    )
                                    .map_err(msg)
                            })();
                            if let Err(error) = result {
                                eprintln!(
                                    "openkart: warning: tail lamp preview unavailable: {error}"
                                );
                            }
                        }
                    }
                }
                Err(error) => {
                    eprintln!("openkart: warning: tail lamp plan unavailable: {error}")
                }
            }
        }
        let mut preview_fx = false;
        if transform_preview && !boosters.is_empty() {
            let mut rows = Vec::new();
            let mut source_at = 0usize;
            let attachment_index = |object: u16| -> Option<usize> {
                (0..8).find(|&index| attachment_nodes.get(index).copied().flatten() == Some(object))
            };
            for request in &effects.boosters {
                let mut selected = None;
                for path in &request.paths {
                    if uploader.client.find(path)?.is_some() {
                        selected = Some(path.as_str());
                        break;
                    }
                }
                let Some(selected) = selected else { continue };
                let Some(source) = boosters.get(source_at) else {
                    break;
                };
                source_at += 1;
                let Some(node) = nodes.get(&source.attachment).copied() else {
                    eprintln!(
                        "openkart: warning: booster attachment {} missing from actor",
                        source.attachment
                    );
                    continue;
                };
                let head = request.kind == openkart_race_engine::race_vehicle::BOOSTER_WAVE_KIND
                    && selected == openkart_race_engine::race_vehicle::Z7_HEAD_WAVE_PATH;
                let family = selected.starts_with("effect/booster/");
                let primary = attachment_index(request.object).is_some_and(|index| index < 2);
                // Preview FX rejects the stock-transform flag bit (4); only
                // head, family, and primary-port flags apply here.
                let flags = u32::from(head) | (u32::from(family) << 1) | (u32::from(primary) << 3);
                rows.extend([
                    f64::from(source.source),
                    f64::from(source.kind),
                    f64::from(node),
                    f64::from(source.scene),
                    f64::from(flags),
                ]);
                rows.extend(source.local);
            }
            if !rows.is_empty() {
                let config = serde_json::json!({
                    "actor": 0,
                    "booster": rows,
                    "garage": true,
                    "tail": null,
                });
                uploader
                    .renderer
                    .map_preview_fx(view, &config.to_string())
                    .map_err(msg)?;
                preview_fx = true;
            }
        }
        Ok(Self {
            view,
            target: pending.commit(),
            bounds,
            top: false,
            rigid: false,
            rider: None,
            look: None,
            replay_audio: Vec::new(),
            pitch: 0.29,
            transform_preview,
            transform_custom,
            preview_fx,
        })
    }
}

impl TextureUploader<'_, '_> {
    fn replay_drivers(
        &mut self,
        catalog: &Catalog,
        replay: &GhostPlayback,
        toon: u32,
    ) -> Result<Vec<ReplayEngine>, String> {
        let metadata = replay.recorded_metadata();
        let mut drivers = Vec::with_capacity(replay.drivers().len());
        let mut audio = Vec::with_capacity(drivers.capacity());
        for (index, (stamps, player)) in replay.drivers().enumerate() {
            let recorded = metadata.as_ref().filter(|_| index == 0);
            let (driver, engine) = self
                .replay_driver(catalog, player, recorded, toon, stamps)
                .map_err(|err| {
                    format!(
                        "KSV rider {} unavailable: {err}. Try --view overview",
                        index + 1
                    )
                })?;
            drivers.push(driver);
            audio.push(engine);
        }
        self.renderer
            .map_replay_drivers(self.view, &drivers, replay.time_offset_ms())
            .map_err(msg)?;
        Ok(audio)
    }

    fn replay_driver<'a>(
        &mut self,
        catalog: &Catalog,
        player: &Value,
        recorded: Option<&crate::host::ghost::RecordMetadata>,
        toon: u32,
        stamps: &'a [f64],
    ) -> Result<(openkart_race_engine::ReplayDriver<'a>, ReplayEngine), String> {
        let equipment = crate::host::ghost::ReplayEquipment::new(player, recorded, None);
        let item = |field: &str| equipment.item(field);
        let resolve = |kind: AssetKind, fallback: Option<&str>| {
            if let Some(id) = item(kind.label()) {
                return catalog.resolve_item(kind, &crate::EquipmentItem::Id(id));
            }
            let name = fallback
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("Missing recorded {}", kind.label()))?;
            catalog.resolve(kind, name)
        };
        let kart = resolve(AssetKind::Kart, recorded.map(|m| m.kart.as_str()))?;
        let character = resolve(AssetKind::Character, recorded.map(|m| m.character.as_str()))?;
        let (kp, kb) = self.client.read_kart(&kart)?;
        let (cp, cb) = self.client.read_character(&character)?;
        let root = parent(&kp)?;
        let (mut options, mut presentation, grade) =
            crate::host::bootstrap::ghost_driver(self.client, root, catalog.modern_pack())?;
        let audio = ReplayEngine::archive(&presentation, grade);
        // Only OpenKart's optional first-rider metadata identifies these
        // cosmetics. Never assign a meaning to the opaque KSV equipment slots.
        let gear = recorded.and_then(|m| m.equipment.as_deref());
        let selection = crate::RaceEquipmentSelection {
            balloon_id: item("balloon")
                .map(crate::EquipmentItem::Id)
                .or_else(|| gear.and_then(|g| g.balloon_id.clone())),
            aura_id: gear.and_then(|g| g.aura_id.clone()),
            skid_mark_id: gear.and_then(|g| g.skid_mark_id.clone()),
            parts_booster_effect12_id: gear.and_then(|g| g.parts_booster_effect12_id.clone()),
            ..Default::default()
        };
        let graph = crate::parse_model(&kb, "model")?;
        let cosmetics =
            crate::host::cosmetics::resolve(self.client, root, &graph, &selection, grade.into())?;
        if let Some(effect) = cosmetics.exhaust {
            presentation["partsBoosterEffect12"] = effect.into();
        }
        let model = ResourceAsset::from_graph(graph, kb.len()).map_err(msg)?;
        let shared = self
            .client
            .shared_kart_folder(root, presentation["addModelFolder"].as_str())?;
        let mut effects = vehicle_effects(
            &model,
            root,
            shared.as_deref(),
            &presentation,
            grade,
            options.motorcycle,
            cosmetics.skid_mark.as_deref(),
        )?;
        // KSV doesn't contain road contacts for the collision-projected shadow.
        effects.shadow = None;
        if !stamps.chunks_exact(9).any(|row| row[8] as u32 & 0x80 != 0) {
            effects.drift = None;
        }
        if !stamps
            .chunks_exact(9)
            .any(|row| row[8] as u32 & 0xa007 != 0)
        {
            effects.boosters.clear();
        }
        let (surfaces, boosters, clips) =
            self.race_vehicle_resources(&effects, shared.as_deref(), &mut BTreeSet::new(), true)?;
        let paint = |field, kind, name: &str| {
            item(field)
                .and_then(|id| catalog.palette_color(id.into()))
                .or_else(|| catalog.actor_paint(kind, name))
        };
        let kart_paint = paint("kartPaint", AssetKind::Kart, &kart);
        let mounts =
            crate::host::cosmetics::resolve_decorations(self.client, &character, &selection)?;
        let decorations =
            self.driver_decorations(mounts.iter(), kart_paint, &mut BTreeSet::new())?;
        options.disable_character_root =
            self.client.disable_character_root(equipment.character_id());
        let layers =
            CharacterLayers::read(self.client, parent(&cp)?, options.disable_character_root)?;
        let appearance = self.driver_appearance(
            root,
            layers,
            kart_paint,
            paint("characterColor", AssetKind::Character, &character),
            None,
            None,
            None,
            options,
            &presentation,
        )?;
        let [body, suit, face] = appearance.textures;
        Ok((
            openkart_race_engine::ReplayDriver {
                kart: model,
                character: ResourceAsset::new("model", &cb).map_err(msg)?,
                clips: appearance.clips,
                motions: appearance.motions,
                textures: [toon, body, suit, face],
                options: appearance.options,
                kart_clips: clips,
                decorations,
                effects,
                boosters,
                surfaces,
                stamps,
            },
            audio,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_engine_keeps_the_grade_even_for_common_sounds() {
        use serde_json::json;
        for (presentation, expected) in [
            (json!({"engineSound": "custom"}), "custom"),
            (json!({"engineSound": 42}), ""),
            (json!({}), ""),
        ] {
            let ReplayEngine::Archive { engine, grade } = ReplayEngine::archive(&presentation, 7)
            else {
                panic!("expected an archive engine");
            };
            assert_eq!((engine.as_str(), grade), (expected, 7));
        }
    }

    #[test]
    #[ignore = "requires an isolated offscreen GPU process"]
    fn failed_preview_upload_releases_handles_for_retry() -> Result<(), String> {
        use openkart_content::{MeshNode, ModelData, Primitive};

        let mut gpu = pollster::block_on(BevyRenderer::offscreen([64, 64], false)).map_err(msg)?;
        let session = gpu.simulation_begin().map_err(msg)?;
        let free = gpu.port_free_image_slots().map_err(msg)?;
        // Upload a real mesh before the second primitive requests a missing texture.
        let triangle = Primitive {
            positions: vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            normals: vec![[0., 0., 1.]; 3],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let mut missing = Primitive::default();
        missing.material.image = Some(0);
        let mut model = ModelData {
            nodes: vec![MeshNode {
                name: "preview".into(),
                primitives: vec![triangle, missing],
            }],
            ..Default::default()
        };
        // Exceed the renderer's 64-view budget if any failed attempt leaks a view.
        for _ in 0..65 {
            let result = Scene::rigid(&mut gpu, session, Some(&model), None, false, false);
            assert_eq!(result.err().as_deref(), Some("Missing content texture"));
            assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
        }

        model.nodes[0].primitives.pop();
        let scene = Scene::rigid(&mut gpu, session, Some(&model), None, false, false)?;
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free - 1);
        scene.draw(&mut gpu, 0., 0.55, 1., true, None, None)?;
        scene.dispose(&mut gpu);
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
        gpu.simulation_end(session).map_err(msg)
    }

    #[test]
    fn dangling_environment_uses_defaults_but_valid_camera_settings_survive() {
        use serde_json::json;
        let mut graph = openkart_resources::AssetGraph {
            root: json!({"root":{"trackObjects":[{"name":"track","property":{"$field":42}}]}}),
            objects: Default::default(),
            fields: Default::default(),
            road_records: Default::default(),
            base: None,
        };
        assert!(matches!(
            scene_settings(&graph),
            Err("Asset graph field reference is dangling")
        ));
        let fallback = scene_settings_or_default(&graph);
        assert_eq!(serde_json::to_value(&fallback).unwrap(), json!({}));
        assert_eq!(
            RaceWorldLook::from_scene(&fallback).camera_far,
            RaceWorldLook::from_scene(&Default::default()).camera_far
        );
        graph.root["root"]["trackObjects"][0]["property"] = json!({
            "children":[{"name":"camera","attributes":[{"name":"far","value":"250"}]}]
        });
        let settings = scene_settings_or_default(&graph);
        assert_eq!(settings.camera_far, Some(250.));
        assert_eq!(RaceWorldLook::from_scene(&settings).camera_far, 250.);
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P219_DATA and an offscreen GPU"]
    fn p219_missing_kart_texture_does_not_leak_the_preview() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P219_DATA").map_err(|e| e.to_string())?;
        let (mut pack, catalog) =
            RacePack::discover(Path::new(&data), crate::Region::Cn, &mut |_| {})?;
        let mut client = pack.take_client()?;
        let mut gpu = pollster::block_on(BevyRenderer::offscreen([64, 64], false)).map_err(msg)?;
        let session = gpu.simulation_begin().map_err(msg)?;
        let free = gpu.port_free_image_slots().map_err(msg)?;
        let mut load = |gpu: &mut BevyRenderer, id: &str| {
            Scene::load(
                gpu,
                session,
                &mut client,
                &catalog,
                AssetKind::Kart,
                id,
                None,
            )
        };
        let error = load(&mut gpu, "mine1").err().expect("missing kart texture");
        assert!(error.contains("Missing actor texture kart/mine1/0.png"));
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
        let scene = load(&mut gpu, "superJuniorT1")?;
        scene.draw(&mut gpu, 0., 0.55, 1., true, None, None)?;
        scene.dispose(&mut gpu);
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
        gpu.simulation_end(session).map_err(msg)
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P219_DATA and an offscreen GPU"]
    fn p219_track_and_kart_previews() -> Result<(), String> {
        // Disposing the offscreen Bevy app ends its process-wide lifetime.
        const CASE: &str = "OPENKART_TEST_P219_PREVIEW_CASE";
        let cases = [
            (AssetKind::Track, "desert_I03"),
            (AssetKind::Track, "ice_I02"),
            (AssetKind::Track, "village_C005"),
            (AssetKind::Kart, "superJuniorT1"),
            (AssetKind::Kart, "mine1"),
        ];
        let Some(case) = std::env::var_os(CASE) else {
            for (_, id) in cases {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--ignored",
                        "--exact",
                        std::thread::current().name().unwrap(),
                    ])
                    .env(CASE, id)
                    .status()
                    .map_err(|e| e.to_string())?;
                assert!(status.success(), "{id}");
            }
            return Ok(());
        };
        let (kind, id) = cases.into_iter().find(|(_, id)| case == *id).unwrap();
        let dir = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P219_DATA").unwrap());
        let output = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (pack, catalog) = RacePack::discover(&dir, crate::Region::Cn, &mut |_| {})?;
        let path = output.path().join(format!("{id}.png"));
        let preview = render_preview(pack, &catalog, kind, id, [96, 96], &path);
        if id == "mine1" {
            assert!(preview
                .unwrap_err()
                .contains("Missing actor texture kart/mine1/0.png"));
            assert!(!path.exists());
            return Ok(());
        }
        preview?;
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let (size, pixels) = decode_image("preview.png", &bytes)?;
        assert_eq!(size, [96, 96]);
        assert!(pixels.chunks_exact(4).any(|p| p[3] != 0), "{id}");
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA and an offscreen GPU"]
    fn replay_riders_keep_their_own_character_layers() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let (mut pack, catalog) =
            RacePack::discover(Path::new(&data), crate::Region::Cn, &mut |_| {})?;
        let mut client = pack.take_client()?;
        let mut gpu = pollster::block_on(BevyRenderer::offscreen([64, 64], false)).map_err(msg)?;
        let session = gpu.simulation_begin().map_err(msg)?;
        let mut pending = PendingView::preview(&mut gpu, session)?;
        let (mut uploader, toon) = TextureUploader::for_preview(&mut pending, &mut client)?;
        for (id, hidden) in [(84, true), (274, false)] {
            let player = serde_json::json!({"equipment": {"kart": 849, "character": id}});
            let (driver, _) = uploader.replay_driver(&catalog, &player, None, toon, &[0.; 9])?;
            assert_eq!(driver.options.disable_character_root, hidden);
            if !hidden {
                let faces = driver
                    .options
                    .face_textures
                    .iter()
                    .map(|row| row[0])
                    .collect::<Vec<_>>();
                assert_eq!(faces, [1, 2, 3]);
            }
        }
        Ok(())
    }

    #[test]
    fn display_deserializes_optional_equipment_and_parts_selectors() {
        let minimal: Display =
            serde_json::from_value(serde_json::json!({"kart": "practice", "character": "dao"}))
                .unwrap();
        assert_eq!(minimal.pet_id, None);
        assert_eq!(minimal.wrap_id, None);
        assert!(!minimal.transform_preview);

        let full: Display = serde_json::from_value(serde_json::json!({
            "kart": "practice",
            "character": "dao",
            "color": 3,
            "uniformId": 10,
            "plateId": 20,
            "decalId": 30,
            "petId": 40,
            "flyingPetId": 50,
            "balloonId": 60,
            "headBandId": 70,
            "goggleId": 80,
            "handGearLId": 90,
            "headPhoneId": 100,
            "auraId": 110,
            "wrapId": "partsCoating12:5",
            "tailLightId": "partsTailLamp12:7",
            "exhaustId": "partsBoosterEffect12:9",
            "transformPreview": true
        }))
        .unwrap();
        assert_eq!(full.pet_id, Some(40));
        assert_eq!(full.flying_pet_id, Some(50));
        assert_eq!(full.aura_id, Some(110));
        assert_eq!(full.wrap_id.as_deref(), Some("partsCoating12:5"));
        assert!(full.transform_preview);

        assert!(serde_json::from_value::<Display>(serde_json::json!({
            "kart": "practice",
            "character": "dao",
            "unknownField": 1
        }))
        .is_err());

        let (tag, item) = split_parts_selector("partsCoating12:5").unwrap();
        assert_eq!(tag, Some("partsCoating12"));
        assert!(matches!(item, crate::EquipmentItem::Id(5)));
        let (tag, item) = split_parts_selector("12").unwrap();
        assert_eq!(tag, None);
        assert!(matches!(item, crate::EquipmentItem::Id(12)));
        assert!(split_parts_selector("partsCoating12:notanumber").is_err());
    }
}

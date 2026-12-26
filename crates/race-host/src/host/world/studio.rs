//! Pack-backed, race-independent scenes. No race lifecycle or records.
use super::*;
use crate::viewer::ReplayEngine;
use crate::{AssetKind, Catalog, RacePack};
use std::path::Path;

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
        let look =
            chase.map(|_| RaceWorldLook::from_scene(&scene_settings(&graph).unwrap_or_default()));
        let asset = ResourceAsset::from_graph(graph, bytes.len()).map_err(msg)?;

        let [w, h] = gpu.surface_size();
        let target = gpu
            .port_image(w, h, &[1001, 1001, 1006, 1006], &[], true)
            .map_err(msg)?;
        let view = gpu.create_view().map_err(msg)?;
        gpu.map_create(view, session, false).map_err(msg)?;
        gpu.map_world_depth16(view).map_err(msg)?;
        let mut uploader = TextureUploader {
            client,
            renderer: gpu,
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
            uploader
                .renderer
                .map_raw_source(view, &asset, &CLIENT_TO_WORLD_TRACK, &bindings)
                .map_err(msg)?;
            if let Some(replay) = chase {
                replay_audio = uploader.replay_drivers(catalog, replay, toon)?;
            }
            asset.display_bounds().map_err(msg)?
        } else {
            let paint = catalog.actor_paint(kind, id);
            let (mask, details, overlay) = if matches!(kind, AssetKind::Kart) {
                let shared = uploader.client.shared_model_folder(root)?;
                let (mask, details, overlay) = uploader.kart_layers(root, shared.as_deref())?;
                (mask, details, Some(overlay))
            } else {
                let details = ["1.png", "body.dds", "body.tga"].map(|f| format!("{root}/{f}"));
                (format!("{root}/0.png"), details.to_vec(), None)
            };
            let (body, _) = uploader.layered_actor(&mask, &details, overlay.as_deref(), paint)?;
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
            target,
            bounds,
            top,
            rigid: false,
            rider: None,
            look,
            replay_audio,
            pitch: 0.29,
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
        let [w, h] = gpu.surface_size();
        let view = gpu.create_view().map_err(msg)?;
        let result = (|| {
            gpu.map_create(view, session, false).map_err(msg)?;
            gpu.map_world_depth16(view).map_err(msg)?;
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
            let target = gpu
                .port_image(w, h, &[1001, 1001, 1006, 1006], &[], true)
                .map_err(msg)?;
            Ok(Self {
                view,
                target,
                bounds,
                top,
                rigid: true,
                rider,
                look: chase.then(|| RaceWorldLook::from_scene(&Default::default())),
                replay_audio: Vec::new(),
                pitch: 0.29,
            })
        })();
        if result.is_err() {
            let _ = gpu.remove_view(view);
        }
        result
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
            gpu.map_actor_prepare(
                self.view,
                time,
                &camera,
                if self.top || self.rigid {
                    &[]
                } else {
                    &[0.; 64]
                },
                &[w, h],
            )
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
        Self::garage_with_rider_paint(gpu, session, client, catalog, display, None)
    }

    pub(crate) fn garage_with_rider_paint(
        gpu: &mut BevyRenderer,
        session: u32,
        client: &mut Client<'_>,
        catalog: &Catalog,
        display: Display,
        rider_paint: Option<ActorPaint>,
    ) -> Result<Self, String> {
        use crate::{host::cosmetics, EquipmentItem, RaceEquipmentSelection};
        let Display {
            kart,
            character,
            color,
            plate_id,
            decal_id,
            uniform_id,
        } = display;
        for (kind, id) in [(AssetKind::Kart, &kart), (AssetKind::Character, &character)] {
            if !catalog.entries(kind).iter().any(|r| &r.id == id) {
                return Err("unknown asset".into());
            }
        }
        let paint = color
            .map(|id| catalog.palette_color(id).ok_or("unknown color"))
            .transpose()?;
        let (kp, kb) = client.read_kart(&kart)?;
        let (cp, mut cb) = client.read_character(&character)?;
        let costume = uniform_id
            .map(|id| cosmetics::resolve_uniform(client, &character, &cp, &EquipmentItem::Id(id)))
            .transpose()?
            .flatten();
        if let Some(c) = &costume {
            cb = client.find(&c.model)?.ok_or("missing costume")?;
        }
        let graph = crate::parse_model(&kb, "model").map_err(|e| e.to_string())?;
        let selection = RaceEquipmentSelection {
            plate_id: plate_id.map(EquipmentItem::Id),
            decal_id: decal_id.map(EquipmentItem::Id),
            ..Default::default()
        };
        let grade = client.kart_animation_and_grade(&kart)?.grade.unwrap_or(0.);
        let cosmetics = cosmetics::resolve(client, parent(&kp)?, &graph, &selection, grade)?;
        let k = ResourceAsset::from_graph(graph, kb.len()).map_err(msg)?;
        let c = ResourceAsset::new("model", &cb).map_err(msg)?;
        let mut bounds = BevyRenderer::kart_bounds(&k).map_err(msg)?;
        bounds[1][1] += 0.32 * (bounds[1][2] - bounds[0][2]);
        let [w, h] = gpu.surface_size();
        let view = gpu.create_view().map_err(msg)?;
        let result = (|| {
            gpu.map_create(view, session, false).map_err(msg)?;
            gpu.map_world_depth16(view).map_err(msg)?;
            gpu.map_gpu_skin(view, true).map_err(msg)?;
            let mut u = TextureUploader {
                client,
                renderer: gpu,
                view,
                resident: HashMap::new(),
                plate_loaded: false,
                plate: None,
            };
            let (toon, _) = u.required(
                &["etc_/toon.png".into(), "etc/toon.png".into()],
                TextureSampler::clamp_linear(),
            )?;
            u.renderer.map_toon(view, toon).map_err(msg)?;
            let appearance = u.driver_appearance(
                parent(&kp)?,
                parent(&cp)?,
                paint.or_else(|| catalog.actor_paint(AssetKind::Kart, &kart)),
                rider_paint
                    .or(paint)
                    .or_else(|| catalog.actor_paint(AssetKind::Character, &character)),
                cosmetics.plate_path.as_deref(),
                cosmetics.decal_path.as_deref(),
                costume.as_ref(),
                Default::default(),
                &Value::Null,
            )?;
            let [body, suit, face] = appearance.textures;
            gpu.map_driver_actor(
                view,
                &k,
                &c,
                &appearance.clips.iter().collect::<Vec<_>>(),
                &appearance.motions,
                [toon, body, suit, face],
                &appearance.options,
            )
            .map_err(msg)?;
            let target = gpu
                .port_image(w, h, &[1001, 1001, 1006, 1006], &[], true)
                .map_err(msg)?;
            Ok(Self {
                view,
                target,
                bounds,
                top: false,
                rigid: false,
                rider: None,
                look: None,
                replay_audio: Vec::new(),
                pitch: 0.29,
            })
        })();
        if result.is_err() {
            let _ = gpu.remove_view(view);
        }
        result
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
        let equipment = &player["equipment"];
        let item = |field: &str| {
            equipment[field]
                .as_i64()
                .and_then(|id| i16::try_from(id).ok())
                .map(|id| id as u16)
                .filter(|id| *id != 0)
        };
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
        let (options, mut presentation, grade) =
            crate::host::bootstrap::ghost_driver(self.client, root, catalog.modern_pack())?;
        let audio = ReplayEngine::Archive {
            engine: presentation["engineSound"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            grade,
        };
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
        let mut effects = vehicle_effects(
            &model,
            root,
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
        let shared = shared_kart_folder(root, presentation["addModelFolder"].as_str())?;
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
        let appearance = self.driver_appearance(
            root,
            parent(&cp)?,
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

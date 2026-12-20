//! Pack-backed, race-independent scenes. No race lifecycle or records.
use super::*;
use crate::{AssetKind, Catalog, RacePack};
use std::path::Path;

pub struct Scene {
    pub(crate) view: u32,
    pub(crate) target: u32,
    bounds: [[f64; 3]; 2],
    top: bool,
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
    if size.iter().any(|n| !(1..=4096).contains(n)) {
        return Err("invalid preview size".into());
    }
    let mut client = pack.take_client()?;
    let mut gpu = pollster::block_on(BevyRenderer::offscreen(size, false)).map_err(msg)?;
    let session = gpu.simulation_begin().map_err(msg)?;
    let scene = Scene::load(&mut gpu, session, &mut client, catalog, kind, id)?;
    scene.draw(&mut gpu, 0., 0.55, 1., true, None)?;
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
        let asset = ResourceAsset::new(if top { "track" } else { "model" }, &bytes).map_err(msg)?;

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
        let bounds = if top {
            let dirs = track_texture_directories(uploader.client, root, id, false)?;
            let bindings = uploader.scene_bindings(&asset, &dirs, &mut BTreeSet::new())?;
            uploader
                .renderer
                .map_raw_source(view, &asset, &CLIENT_TO_WORLD_TRACK, &bindings)
                .map_err(msg)?;
            asset.display_bounds().map_err(msg)?
        } else {
            let paint = catalog.actor_paint(kind, id);
            let details = ["1.png", "body.dds", "body.tga"].map(|f| format!("{root}/{f}"));
            let overlay = matches!(kind, AssetKind::Kart).then(|| format!("{root}/2.png"));
            let (body, _) = uploader.layered_actor(
                &format!("{root}/0.png"),
                &details,
                overlay.as_deref(),
                paint,
            )?;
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
            pitch: 0.29,
        })
    }

    pub fn draw(
        &self,
        gpu: &mut BevyRenderer,
        time: f64,
        yaw: f64,
        zoom: f64,
        still: bool,
        overlay: Option<&crate::viewer::Panel>,
    ) -> Result<(), String> {
        let size = gpu.surface_size();
        let [w, h] = size.map(f64::from);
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
                        * if overlay.is_some() {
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
        let camera =
            openkart_renderer::display_camera(center, direction, distance, aspect, depth * 1.1);
        gpu.map_actor_prepare(
            self.view,
            time,
            &camera,
            if self.top { &[] } else { &[0.; 64] },
            &[w, h],
        )
        .map_err(msg)?;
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
            panel.draw(self.target, &camera, size, &mut commands, &mut bytes)?;
        }
        gpu.port_frame(
            time,
            &commands,
            if still {
                &[0.; 4]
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
                paint.or_else(|| catalog.actor_paint(AssetKind::Character, &character)),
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
                pitch: 0.29,
            })
        })();
        if result.is_err() {
            let _ = gpu.remove_view(view);
        }
        result
    }
}

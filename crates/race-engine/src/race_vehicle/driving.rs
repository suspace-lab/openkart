//! Cold stock vehicle effects assembled for the shared vehicle scheduler.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DrivingSceneKind {
    Crash,
    Landing,
    Dust,
    Draft,
    DraftBurst,
    Charger,
}

#[derive(Debug, Serialize)]
pub struct DrivingScenePlan {
    pub kind: DrivingSceneKind,
    pub instances: usize,
    pub path: String,
    pub dust_name: Option<String>,
}

impl DrivingScenePlan {
    pub fn texture_directories(&self) -> Vec<String> {
        let directory = self.path.rsplit_once('/').map_or("", |(dir, _)| dir);
        vec![
            directory.into(),
            "theme_/common/texture".into(),
            "theme/common/texture".into(),
        ]
    }
}

#[derive(Debug, Serialize)]
pub struct LampTexturePlan {
    pub node: u16,
    pub slot: usize,
    pub texture: SurfaceTexture,
    config: Value,
}

pub struct DrivingFxPlan {
    pub root: u16,
    pub textures: Vec<SurfaceTexture>,
    pub scenes: Vec<DrivingScenePlan>,
    pub lamp_xml: Option<String>,
    pub tail_nodes: Vec<u16>,
    exhaust_ports: Vec<[f64; 3]>,
    tail: crate::lamp_fx::Projection,
    lamp_nodes: [Option<u16>; 4],
    roads: Vec<RoadDust>,
}

impl DrivingFxPlan {
    pub fn short_trail_nodes(&self) -> &[u16] {
        &self.tail_nodes[self.tail.normal_record_count..]
    }

    pub fn from_model(
        kart: &ResourceAsset,
        visual: &Value,
        grade: u16,
        roads: Vec<RoadDust>,
        live_peers: usize,
    ) -> Result<Self, String> {
        if live_peers > 7 {
            return Err("Too many live driving FX peers".into());
        }
        let root = kart.graph.root_id().ok_or("Driving FX kart root missing")?;
        let metadata = actor_attachments(&kart.graph)?;
        let attachment = |slot: usize| {
            let name = visual["attachments"][slot].as_str()?;
            metadata
                .nodes_by_name()
                .find(|(candidate, _)| *candidate == name)
                .map(|(_, node)| node)
        };
        let exhaust_ports: Vec<_> = (0..2)
            .filter_map(attachment)
            .filter_map(|object| metadata.exhaust_offset(root, object))
            .collect();
        let lamp_nodes = std::array::from_fn(|slot| attachment(slot + 12));
        let lamp_type = visual["lampFlareType"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or("default");
        let lamp_xml = (lamp_type != "none" && lamp_nodes.iter().any(Option::is_some))
            .then(|| format!("effect/lampFlare/{lamp_type}/lampFlare.bml"));
        let mut tail = crate::lamp_fx::project(visual, "live");
        let mut tail_nodes = vec![];
        tail.records.retain(|record| {
            if let Some(node) = attachment(record.attachment_slot as usize) {
                tail_nodes.push(node);
                true
            } else {
                false
            }
        });
        tail.normal_record_count = tail
            .records
            .iter()
            .filter(|record| record.source == "tail-lamp")
            .count();

        let mut textures = vec![
            zet_air_texture(),
            surface(
                SurfaceEffect::CrashSpark,
                "effect/crash/crash2.png",
                [32, 32],
            ),
            surface(
                SurfaceEffect::CrashCloud,
                "effect/crash/crash1.png",
                [64, 64],
            ),
        ];
        if !exhaust_ports.is_empty() {
            textures.push(surface(
                SurfaceEffect::Exhaust,
                "effect/exhaust/exhaust.png",
                [64, 64],
            ));
        }
        if !tail_nodes.is_empty() {
            textures.push(surface(
                SurfaceEffect::TailLamp,
                "effect/tailLamp/tailLamp0.png",
                [0, 0],
            ));
        }
        let mut scenes = vec![
            scene(DrivingSceneKind::Crash, "effect/crash/crash.1s"),
            scene(DrivingSceneKind::Landing, "effect/shockWave/effect.1s"),
        ];
        // A peer can draft even when the focus kart cannot.
        if live_peers != 0 || (6..=9).contains(&grade) {
            for mut draft in [
                scene(DrivingSceneKind::Draft, "effect/draft/effect.1s"),
                scene(
                    DrivingSceneKind::DraftBurst,
                    "effect/draft/slipstream_EF.1s",
                ),
            ] {
                draft.instances = live_peers + 1;
                scenes.push(draft);
            }
        }
        if grade == 9 {
            let launcher = "\u{ce74}\u{d2b8}\u{bc14}\u{b514}\u{cc28}\u{c800}\u{bc1c}\u{b3d9}";
            scenes.push(scene(
                DrivingSceneKind::Charger,
                &format!("effect/charger/{launcher}.1s"),
            ));
        }
        for name in roads
            .iter()
            .map(|row| row.name.as_str())
            .filter(|name| !name.is_empty())
            .collect::<std::collections::BTreeSet<_>>()
        {
            scenes.push(DrivingScenePlan {
                kind: DrivingSceneKind::Dust,
                instances: 1,
                path: format!("effect/dust/{name}.1s"),
                dust_name: Some(name.into()),
            });
        }
        Ok(Self {
            root,
            textures,
            scenes,
            lamp_xml,
            tail_nodes,
            exhaust_ports,
            tail,
            lamp_nodes,
            roads,
        })
    }

    pub fn lamp_textures(&self, bytes: &[u8]) -> Result<Vec<LampTexturePlan>, RuntimeError> {
        let xml_path = self
            .lamp_xml
            .as_deref()
            .ok_or_else(|| RuntimeError::message("No lamp configuration requested"))?;
        let directory = xml_path.rsplit_once('/').unwrap().0;
        let xml = ResourceAsset::new("binaryXml", bytes)?;
        let config = crate::lamp_fx::parse_lamp(&xml.graph.root)?;
        self.lamp_nodes
            .iter()
            .enumerate()
            .filter_map(|(slot, node)| node.map(|node| (slot, node)))
            .map(|(slot, node)| {
                let config = config["slots"][slot].clone();
                let name = config["texture"]
                    .as_str()
                    .ok_or_else(|| RuntimeError::message("Lamp sprite texture missing"))?;
                let texture = surface(
                    SurfaceEffect::LampFlare,
                    &format!("{directory}/{name}.png"),
                    [0, 0],
                );
                Ok(LampTexturePlan {
                    node,
                    slot,
                    texture,
                    config,
                })
            })
            .collect()
    }
}

fn scene(kind: DrivingSceneKind, path: &str) -> DrivingScenePlan {
    DrivingScenePlan {
        kind,
        instances: 1,
        path: path.into(),
        dust_name: None,
    }
}

fn surface(effect: SurfaceEffect, path: &str, size: [u32; 2]) -> SurfaceTexture {
    SurfaceTexture {
        require_unique_source: false,
        paths: vec![path.into()],
        effect,
        size,
    }
}

#[derive(Default)]
pub struct DrivingFxAssets {
    pub wind: Option<EffectDraw>,
    pub exhaust: Option<EffectDraw>,
    pub collision: Option<[EffectDraw; 2]>,
    pub tails: Vec<EffectDraw>,
    pub lamps: Vec<(LampTexturePlan, EffectDraw)>,
    pub scenes: Vec<DrivingSceneSource>,
}

impl DrivingFxAssets {
    fn bind_drafts(&self, mounts: &[(u32, u32)], focus: Value) -> Result<Value, RuntimeError> {
        let mut rows = vec![focus];
        let sources = |kind| {
            self.scenes
                .iter()
                .filter(|s| s.kind == kind)
                .collect::<Vec<_>>()
        };
        let charges = sources(DrivingSceneKind::Draft);
        let bursts = sources(DrivingSceneKind::DraftBurst);
        if charges.is_empty() && bursts.is_empty() {
            return Ok(Value::Array(rows));
        }
        if charges.len() != mounts.len() || (!bursts.is_empty() && bursts.len() != mounts.len()) {
            return Err(RuntimeError::message(
                "Draft scenes do not match live vehicles",
            ));
        }
        for (index, &(actor, root)) in mounts.iter().enumerate() {
            let mut draft = json!({"charge":charges[index].placement()});
            if let Some(burst) = bursts.get(index) {
                draft["burst"] = burst.placement();
            }
            if index == 0 {
                rows[0]["driving"]["draft"] = draft;
            } else {
                rows.push(json!({"actor":actor,"pose":0,"root":root,"lamp":0,"tail":0,
                    "lamps":[],"tails":[],"driving":{"draft":draft}}));
            }
        }
        Ok(Value::Array(rows))
    }

    pub fn wants_scene(&self, kind: DrivingSceneKind) -> bool {
        match kind {
            DrivingSceneKind::Crash => self.collision.is_some(),
            DrivingSceneKind::DraftBurst => self
                .scenes
                .iter()
                .any(|scene| scene.kind == DrivingSceneKind::Draft),
            _ => true,
        }
    }
}

pub struct DrivingSceneSource {
    kind: DrivingSceneKind,
    source: usize,
    scene: u32,
    dust_name: Option<String>,
    trail_nodes: Vec<usize>,
}

impl DrivingSceneSource {
    fn placement(&self) -> Value {
        json!({"source":self.source,"local":self.local()})
    }

    fn local(&self) -> &[f64] {
        const CLIENT_ROTATION: [f64; 16] = [
            1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
        ];
        match self.kind {
            DrivingSceneKind::Crash | DrivingSceneKind::Landing | DrivingSceneKind::Dust => {
                &CLIENT_ROTATION
            }
            _ => &PARENT[..16],
        }
    }
}

impl BevyRenderer {
    /// Register one authored mutable scene and retain its clock with the view.
    pub fn map_driving_scene(
        &mut self,
        view: u32,
        plan: &DrivingScenePlan,
        asset: &ResourceAsset,
        textures: &[f64],
    ) -> Result<DrivingSceneSource, RuntimeError> {
        let trail_nodes = if plan.kind == DrivingSceneKind::Dust {
            let manifest: Value = serde_json::from_str(&asset.scene_requirements()?)
                .map_err(|error| RuntimeError::message(&error.to_string()))?;
            manifest["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| row["parent"] == 0)
                .filter_map(|row| row["node"].as_u64().map(|node| node as usize))
                .collect()
        } else {
            Vec::new()
        };
        let mut world = self.main_world()?;
        let source = world_scene::get_model(&world, view)
            .ok_or_else(|| RuntimeError::message("Stale driving FX view"))?
            .instance
            .sources
            .len();
        let scene = world_scene::raw_source(&mut world, view, asset, &PARENT, textures)?;
        Ok(DrivingSceneSource {
            kind: plan.kind,
            source,
            scene,
            dust_name: plan.dust_name.clone(),
            trail_nodes,
        })
    }

    pub fn map_local_driving_fx(
        &mut self,
        view: u32,
        kart: &ResourceAsset,
        plan: &DrivingFxPlan,
        assets: &DrivingFxAssets,
        mounts: &[(u32, u32)],
        actor_node: impl Fn(u16) -> Option<u32>,
        charger_ms: f64,
        seed: u32,
    ) -> Result<(), RuntimeError> {
        let mut world = self.main_world()?;
        let &(actor, root) = mounts
            .first()
            .ok_or_else(|| RuntimeError::message("Missing focus vehicle"))?;
        let mut owners = Vec::new();
        let mut owner = |world: &mut bevy::prelude::World, kind: &str, value: &Value| {
            let id =
                crate::process_fx::create(world, kind, &[f64::from(seed)], &value.to_string())?;
            owners.push(id);
            Ok::<_, RuntimeError>(id)
        };
        let result = (|| {
            let node = |object| {
                actor_node(object).ok_or_else(|| {
                    RuntimeError::message("Driving FX attachment missing from player actor")
                })
            };
            let meshes = |mesh: EffectDraw| json!({"geometry":mesh.geometry,"draw":mesh.draw});
            let bind = |mesh: EffectDraw, node| json!({"geometry":mesh.geometry,"draw":mesh.draw,"node":node});
            let mut driving = json!({});
            if let Some(wind) = assets.wind {
                driving["wind"] = meshes(wind);
                driving["wind"]["random"] = owner(&mut world, "random", &Value::Null)?.into();
            }
            if let Some(exhaust) = assets.exhaust {
                driving["exhaust"] = meshes(exhaust);
                driving["exhaust"]["root"] = root.into();
                driving["exhaust"]["ports"] = json!(plan.exhaust_ports);
                driving["exhaust"]["random"] = owner(&mut world, "random", &Value::Null)?.into();
            }
            let search = |kind| assets.scenes.iter().find(|scene| scene.kind == kind);
            if let (Some(scene), Some([spark, cloud])) =
                (search(DrivingSceneKind::Crash), assets.collision)
            {
                driving["crash"] = scene.placement();
                driving["crash"]["spark"] = meshes(spark);
                driving["crash"]["cloud"] = meshes(cloud);
                driving["crash"]["random"] = owner(&mut world, "random", &Value::Null)?.into();
            }
            if let Some(scene) = search(DrivingSceneKind::Landing) {
                driving["landing"] = scene.placement();
            }
            let dust: Vec<_> = assets.scenes.iter().filter(|scene| scene.kind == DrivingSceneKind::Dust)
                .map(|scene| json!({"source":scene.source,"local":scene.local(),"name":scene.dust_name,"nodes":scene.trail_nodes}))
                .collect();
            if !dust.is_empty() {
                driving["dust"] = json!({"scenes":dust,"roads":plan.roads});
            }
            let (tail, tails) = if assets.tails.is_empty() {
                (0, Vec::new())
            } else {
                if assets.tails.len() != plan.tail_nodes.len() {
                    return Err(RuntimeError::message(
                        "Tail draw count differs from the authored projection",
                    ));
                }
                let tail = owner(
                    &mut world,
                    "tail-lamp",
                    &json!({"projection":plan.tail,"presentation":"driving"}),
                )?;
                let tails = assets
                    .tails
                    .iter()
                    .zip(&plan.tail_nodes)
                    .map(|(&mesh, &object)| Ok(bind(mesh, node(object)?)))
                    .collect::<Result<Vec<_>, RuntimeError>>()?;
                (tail, tails)
            };
            let (lamp, lamps) = if assets.lamps.is_empty() {
                (0, Vec::new())
            } else {
                let sources: Vec<_> = assets.lamps.iter().map(|(plan, _)| {
                    json!({"slot":plan.slot,"config":plan.config,"asset":kart.handle(),"node":plan.node})
                }).collect();
                let lamp = owner(&mut world, "lamp-flare", &json!({"bindings":sources}))?;
                let lamps = assets
                    .lamps
                    .iter()
                    .map(|(plan, mesh)| Ok(bind(*mesh, node(plan.node)?)))
                    .collect::<Result<Vec<_>, RuntimeError>>()?;
                (lamp, lamps)
            };
            let focus = json!({"actor":actor,"pose":0,"root":root,"lamp":lamp,"tail":tail,
                "lamps":lamps,"tails":tails,"driving":driving});
            let config = assets.bind_drafts(mounts, focus)?;
            if let Some(charger) = search(DrivingSceneKind::Charger) {
                let mut binding = vec![
                    -1.,
                    -1.,
                    -1.,
                    -1.,
                    -1.,
                    -1.,
                    0.,
                    0.,
                    0.,
                    -23.,
                    0.,
                    0.,
                    charger.source as f64,
                    root.into(),
                    charger.scene.into(),
                    charger_ms.trunc().max(1.),
                ];
                binding.extend(&PARENT[..16]);
                binding.push(1.);
                world_scene::effects(&mut world, view, &[0; 8], &binding)?;
            }
            world_scene::vehicle_sources(&mut world, view, &config.to_string())
        })();
        if result.is_ok() {
            world_scene::get_native_model_mut(&mut world, view)
                .unwrap()
                .instance
                .owned_effects
                .extend(owners);
        } else {
            for id in owners {
                crate::process_fx::drop_owner(&mut world, id);
            }
        }
        result
    }
}

pub(super) fn draw_surface(
    model: &mut world_scene::ModelMut<'_>,
    source: u32,
    effect: SurfaceEffect,
    texture: u32,
) -> Result<EffectDraw, &'static str> {
    let (geometry, shader, phase, bias, src, dst) = match effect {
        SurfaceEffect::TailLamp => (
            world_scene::reserve_clip_geometry(model, "tail")?,
            6.,
            1.,
            0.,
            5.,
            2.,
        ),
        SurfaceEffect::LampFlare => {
            let vertices: Vec<_> = [
                [-0.5, -0.5, 0., 0.],
                [0.5, -0.5, 1., 0.],
                [0.5, 0.5, 1., 1.],
                [-0.5, 0.5, 0., 1.],
            ]
            .into_iter()
            .flat_map(|[x, y, u, v]| [x, y, 0., u, v, 1., 1., 1., 1.])
            .collect();
            (
                world_scene::geometry(model, &vertices, &[0, 1, 2, 0, 2, 3])?,
                5.,
                0.,
                -1000.,
                3.,
                2.,
            )
        }
        SurfaceEffect::Exhaust | SurfaceEffect::CrashSpark | SurfaceEffect::CrashCloud => {
            let exhaust = effect == SurfaceEffect::Exhaust;
            let quads = if exhaust { 10 } else { 50 };
            let indices: Vec<u32> = (0..quads)
                .flat_map(|quad| {
                    let order = if exhaust {
                        [0, 1, 2, 1, 3, 2]
                    } else {
                        [0, 1, 2, 2, 1, 3]
                    };
                    order.map(|index| quad * 4 + index)
                })
                .collect();
            let verts = vec![0.; quads as usize * 4 * 9];
            (
                world_scene::geometry(model, &verts, &indices)?,
                6.,
                0.,
                0.,
                5.,
                6.,
            )
        }
        _ => return Err("Unknown driving surface"),
    };
    let values = [
        texture.into(),
        1.,
        4.,
        f64::from(shader == 5.),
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
        src,
        dst,
        4.,
        0.,
        if shader == 5. { 0. } else { 2. },
        shader,
        0.,
        0.,
        0.,
        1.,
        0.,
    ];
    let material = world_scene::material(model, &values)?;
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
            bias,
            1.,
            phase,
        ],
    )?;
    Ok(EffectDraw { geometry, draw })
}

#[test]
fn draft_scenes_bind_once_in_focus_order_without_copying_local_effects() {
    let mounts = [(0, 1), (3, 2), (2, 5)];
    let focus = json!({"actor":0,"root":1,"driving":{"wind":{}}});
    let mut assets = DrivingFxAssets::default();
    assert_eq!(
        assets.bind_drafts(&mounts, focus.clone()).unwrap(),
        json!([focus])
    );
    for (kind, base) in [
        (DrivingSceneKind::Draft, 12),
        (DrivingSceneKind::DraftBurst, 20),
    ] {
        for i in 0..mounts.len() {
            assets.scenes.push(DrivingSceneSource {
                kind,
                source: base + i,
                scene: 100 + i as u32,
                dust_name: None,
                trail_nodes: vec![],
            });
        }
        let rows = assets.bind_drafts(&mounts, focus.clone()).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), mounts.len());
        for (i, (actor, root)) in mounts.iter().copied().enumerate() {
            let row = &rows[i];
            assert_eq!(row["actor"], actor);
            assert_eq!(row["root"], root);
            assert_eq!(row["driving"]["wind"].is_object(), i == 0);
            let draft = &row["driving"]["draft"];
            assert_eq!(draft["charge"]["source"], 12 + i);
            if kind == DrivingSceneKind::Draft {
                assert!(draft.get("burst").is_none());
            } else {
                assert_eq!(draft["burst"]["source"], 20 + i);
            }
        }
    }
    assets.scenes.pop();
    assert!(assets.bind_drafts(&mounts, focus).is_err());
}

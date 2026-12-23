use super::*;
use openkart_race_hud::assets::{resolve, scene_texture, Requirement};
use openkart_race_hud::scene::{
    classic_widget_duration_ms, SceneCamera, SceneConfig, CLASSIC_BOOST_ASSETS,
    HT_WIDGET_DURATION_MS, MINIMAP_NODES, MINIMAP_SCENES, MODERN_BOOST_ASSETS,
};

fn hud_variant(
    asset: &ResourceAsset,
    roots: &[u16],
    invisible: &[u16],
) -> Result<ResourceAsset, String> {
    asset
        .scene_variant(
            &json!({
                "roots": roots,
                "invisible": invisible,
                "matrixOnly": [],
                "alpha": [],
                "z": [],
                "poses": [],
            })
            .to_string(),
        )
        .map_err(msg)
}

pub(super) fn load_minimap_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    track_root: &str,
    proj: MinimapProjection,
    window_rect: [f64; 4],
    local_tint: Option<u32>,
    ghost_count: usize,
) -> Result<MinimapHud, String> {
    let pack = client.resource_version()?.to_owned();
    let (path, asset) = load_scene(client, &pack, "minimap", MINIMAP_SCENES)?;
    let manifest =
        scene_manifest(&asset).map_err(|err| scene_error(&pack, "minimap", &path, err))?;

    let find_object = |name: &str| -> Result<u16, String> {
        manifest
            .nodes
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.object)
            .ok_or_else(|| format!("minimap node {name} not found"))
    };
    let [map, local, other] = MINIMAP_NODES;
    let object = |name| find_object(name).map_err(|err| scene_error(&pack, "minimap", &path, err));
    let map_obj = object(map)?;
    let local_obj = object(local)?;
    let other_obj = object(other)?;

    let map_variant = hud_variant(&asset, &[map_obj], &[])?;
    let spot_variant = hud_variant(&asset, &[local_obj, other_obj], &[])?;

    let map_manifest: SceneManifest =
        serde_json::from_str(&map_variant.scene_requirements().map_err(msg)?)
            .map_err(|e| e.to_string())?;
    let spot_manifest: SceneManifest =
        serde_json::from_str(&spot_variant.scene_requirements().map_err(msg)?)
            .map_err(|e| e.to_string())?;

    let compiled_index = |m: &SceneManifest, obj: u16, label: &str| -> Result<usize, String> {
        m.nodes
            .iter()
            .find(|node| node.object == obj)
            .map(|node| node.node)
            .ok_or_else(|| format!("minimap compiled {label} index missing"))
    };
    let map_compiled_idx = compiled_index(&map_manifest, map_obj, "map")?;
    let local_compiled_idx = compiled_index(&spot_manifest, local_obj, "local marker")?;
    let other_compiled_idx = compiled_index(&spot_manifest, other_obj, "other marker")?;

    let common = ["stage_/common".to_owned(), "stage/common".to_owned()];
    let map_view = load_scene_view(
        renderer,
        client,
        session,
        &map_variant,
        &path,
        &map_manifest,
        &[track_root.to_owned(), common[0].clone(), common[1].clone()],
    )?;
    let spot_view = load_scene_view(
        renderer,
        client,
        session,
        &spot_variant,
        &path,
        &spot_manifest,
        &[common[0].clone(), common[1].clone(), track_root.to_owned()],
    )
    .inspect_err(|_| {
        let _ = renderer.remove_view(map_view);
    })?;

    let config = SceneConfig::Minimap {
        views: [map_view, spot_view],
        nodes: [map_compiled_idx, local_compiled_idx, other_compiled_idx],
        ghost_count,
        projection: [
            proj.canvas_width,
            proj.canvas_height,
            proj.center_x,
            proj.center_y,
            proj.scale,
        ],
    }
    .port_config();
    let group_id = renderer
        .hud_scene_create(session, &config.to_string())
        .map_err(msg)
        .inspect_err(|_| {
            let _ = renderer.remove_view(spot_view);
            let _ = renderer.remove_view(map_view);
        })?;
    Ok(MinimapHud {
        group_id,
        views: [map_view, spot_view],
        window_rect,
        local_tint,
    })
}

fn scene_value_f64(value: &Value) -> Result<f64, String> {
    if let Some(number) = value.as_f64() {
        return Ok(number);
    }
    if let Some(bits) = value["$float32"].as_u64() {
        return u32::try_from(bits)
            .map(|word| f64::from(f32::from_bits(word)))
            .map_err(|_| "Invalid scene float word".to_string());
    }
    Err("Missing scene number".into())
}

fn vec3_value(value: &Value) -> Result<[f64; 3], String> {
    let array = value.as_array().ok_or("Missing scene vector")?;
    if array.len() < 3 {
        return Err("Short scene vector".into());
    }
    Ok([
        scene_value_f64(&array[0])?,
        scene_value_f64(&array[1])?,
        scene_value_f64(&array[2])?,
    ])
}

fn scene_manifest(asset: &ResourceAsset) -> Result<SceneManifest, String> {
    serde_json::from_str(&asset.scene_requirements().map_err(msg)?)
        .map_err(|err| format!("scene manifest: {err}"))
}

fn scene_error(pack: &str, component: &str, path: &str, reason: String) -> String {
    openkart_race_hud::assets::AssetError {
        pack: pack.into(),
        component: component.into(),
        path: path.into(),
        reason,
    }
    .to_string()
}

fn load_scene(
    client: &mut Client<'_>,
    pack: &str,
    component: &str,
    paths: &[&str],
) -> Result<(String, ResourceAsset), String> {
    let candidates = paths
        .iter()
        .map(|path| (*path).to_owned())
        .collect::<Vec<_>>();
    let loaded = client.find_ui(&candidates).and_then(|found| {
        found
            .map(|(path, bytes)| {
                ResourceAsset::new("scene", &bytes)
                    .map(|asset| (path.clone(), asset))
                    .map_err(|err| format!("{path}: {err}"))
            })
            .transpose()
    });
    resolve(
        Requirement::Required,
        pack,
        component,
        &paths.join(" | "),
        loaded,
    )
    .map_err(|err| err.to_string())?
    .ok_or_else(|| scene_error(pack, component, &paths.join(" | "), "missing scene".into()))
}

pub(super) fn load_classic_start(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
) -> Result<ClassicAction, String> {
    load_classic_action(
        renderer,
        client,
        session,
        "countdown",
        &["stage_/common/action/start@zz.1s"],
    )
}

pub(super) fn load_classic_finish(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
) -> Result<ClassicAction, String> {
    load_classic_action(
        renderer,
        client,
        session,
        "finish",
        openkart_race_hud::assets::CLASSIC_FINISH_SCENES,
    )
}

pub(super) fn load_feedback_action(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    name: &str,
) -> Option<ClassicAction> {
    let localized = format!("stage_/common/action/{name}@zz.1s");
    let cn = format!("stage_/common/action/{name}@cn.1s");
    let plain = format!("stage_/common/action/{name}.1s");
    let paths = if name == "wrongway" {
        [&*plain, &*localized, &*cn]
    } else {
        [&*localized, &*cn, &*plain]
    };
    match load_classic_action(renderer, client, session, name, &paths) {
        Ok(action) => Some(action),
        Err(error) => {
            eprintln!("race action {name} unavailable: {error}");
            None
        }
    }
}

fn load_classic_action(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    component: &str,
    paths: &[&str],
) -> Result<ClassicAction, String> {
    let pack = client.resource_version()?.to_owned();
    let dir = "stage_/common/action";
    let (path, asset) = load_scene(client, &pack, component, paths)?;
    let manifest = scene_manifest(&asset)?;
    let camera = scene_camera(&manifest)?;
    let view = load_scene_view(
        renderer,
        client,
        session,
        &asset,
        &path,
        &manifest,
        &[dir.into()],
    )?;
    let config = SceneConfig::Action {
        view,
        camera: &camera,
    }
    .port_config();
    let group = match renderer.hud_scene_create(session, &config.to_string()) {
        Ok(group) => group,
        Err(err) => {
            let _ = renderer.remove_view(view);
            return Err(msg(err));
        }
    };
    Ok(ClassicAction {
        view,
        group,
        duration: manifest.duration,
        started_at: None,
    })
}

pub(super) struct ClassicAction {
    view: u32,
    group: u32,
    duration: f64,
    started_at: Option<f64>,
}

impl ClassicAction {
    pub(super) fn update_start(
        &mut self,
        renderer: &mut BevyRenderer,
        presentation: HudPresentation,
    ) -> Result<(), String> {
        let timing = presentation.timing;
        let now = timing.time_ms;
        let start = timing
            .countdown
            .scene_start(now, self.duration)
            .filter(|_| presentation.screen_visible);
        self.update(renderer, now, start)
    }

    pub(super) fn update_finish(
        &mut self,
        renderer: &mut BevyRenderer,
        presentation: HudPresentation,
    ) -> Result<(), String> {
        let now = presentation.timing.time_ms;
        let start = presentation
            .finish
            .and_then(|finish| finish.classic_action_start(now, self.duration));
        self.update(renderer, now, start)
    }

    pub(super) fn update_feedback(
        &mut self,
        renderer: &mut BevyRenderer,
        now: f64,
        start: Option<f64>,
    ) -> Result<(), String> {
        self.update(
            renderer,
            now,
            start.filter(|&start| now >= start && now < start + self.duration),
        )
    }

    fn update(
        &mut self,
        renderer: &mut BevyRenderer,
        now: f64,
        start: Option<f64>,
    ) -> Result<(), String> {
        let Some(start) = start else {
            self.started_at = None;
            return Ok(());
        };
        if self.started_at != Some(start) {
            renderer
                .hud_scene_command(self.group, 1, start, 0.)
                .map_err(msg)?;
            self.started_at = Some(start);
        }
        renderer
            .hud_scene_command(self.group, 0, now, 0.)
            .map_err(msg)
    }

    pub(super) fn emit(&self, target: u32, layout: &DisplayLayout, commands: &mut Vec<u32>) {
        if self.started_at.is_some() {
            openkart_race_hud::commands::emit_scene(
                target,
                self.group,
                layout.physical.map(|value| value as u32),
                openkart_race_hud::commands::classic_action_rect(layout),
                commands,
            );
        }
    }

    pub(super) fn dispose(self, renderer: &mut BevyRenderer) {
        let _ = renderer.hud_scene_remove(self.group);
        let _ = renderer.remove_view(self.view);
    }
}

fn scene_camera(manifest: &SceneManifest) -> Result<SceneCamera, String> {
    let camera = manifest
        .authored_camera
        .as_ref()
        .ok_or("scene has no authored camera")?;
    let node = manifest
        .nodes
        .iter()
        .find(|node| node.object == camera.object)
        .ok_or("authored camera node is not compiled")?;
    Ok(SceneCamera {
        node: node.node,
        projection_mode: camera.projection_mode.unwrap_or(0),
        fov: scene_value_f64(
            camera
                .field_of_view_degrees
                .as_ref()
                .ok_or("camera fov missing")?,
        )?,
        near: scene_value_f64(camera.near_clip.as_ref().ok_or("camera near missing")?)?,
        far: scene_value_f64(camera.far_clip.as_ref().ok_or("camera far missing")?)?,
    })
}

fn scene_node_pose(asset: &ResourceAsset, object: u16) -> Result<Vec<f64>, String> {
    let projection = asset.projection().map_err(msg)?;
    let value: Value =
        serde_json::from_str(&projection).map_err(|err| format!("scene projection: {err}"))?;
    let node = &value["objects"][object.to_string()];
    if node.is_null() {
        return Err(format!("scene object {object} missing from projection"));
    }
    let pose = &node["nativePose"];
    let source = if pose.is_object() { pose } else { node };
    let transform = source["transform"]
        .as_array()
        .or_else(|| source["basis"].as_array())
        .ok_or("scene node transform missing")?;
    if transform.len() < 3 {
        return Err("scene node transform rows missing".into());
    }
    let mut out = Vec::with_capacity(15);
    for row in transform.iter().take(3) {
        out.extend(vec3_value(row)?);
    }
    out.extend(vec3_value(&source["position"])?);
    out.extend(vec3_value(&source["scale"])?);
    Ok(out)
}

fn hidden_subtree_objects(manifest: &SceneManifest, names: &[&str]) -> Vec<u16> {
    let mut hidden = BTreeSet::new();
    let mut objects = Vec::new();
    for node in &manifest.nodes {
        let parent_hidden = node.parent >= 0 && hidden.contains(&(node.parent as usize));
        if parent_hidden || names.contains(&node.name.as_str()) {
            hidden.insert(node.node);
            objects.push(node.object);
        }
    }
    objects
}

fn load_scene_view(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    variant: &ResourceAsset,
    scene_path: &str,
    manifest: &SceneManifest,
    directories: &[String],
) -> Result<u32, String> {
    let view = renderer.create_view().map_err(msg)?;
    let result = (|| {
        renderer.map_create(view, session, false).map_err(msg)?;
        let bindings =
            upload_hud_textures(renderer, client, view, manifest, scene_path, directories)?;
        renderer
            .map_raw_source(view, variant, &IDENTITY_PARENT, &bindings)
            .map_err(msg)?;
        Ok::<(), String>(())
    })();
    if let Err(error) = result {
        let _ = renderer.remove_view(view);
        return Err(error);
    }
    Ok(view)
}

fn finish_boost(
    renderer: &mut BevyRenderer,
    views: Vec<u32>,
    widgets: Vec<u32>,
    result: Result<u32, String>,
) -> Result<BoostHud, String> {
    match result {
        Ok(group_id) => Ok(BoostHud {
            group_id,
            views,
            widgets,
        }),
        Err(error) => {
            for widget in widgets.into_iter().rev() {
                let _ = renderer.ui_widget_command(17, &[f64::from(widget)]);
            }
            for view in views.into_iter().rev() {
                let _ = renderer.remove_view(view);
            }
            Err(error)
        }
    }
}

fn load_classic_boost_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    diagnostics: bool,
) -> Result<BoostHud, String> {
    let mut views = Vec::new();
    let mut widgets = Vec::new();
    let result = build_classic_boost(
        renderer,
        client,
        session,
        diagnostics,
        &mut views,
        &mut widgets,
    );
    finish_boost(renderer, views, widgets, result)
}

fn build_classic_boost(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    diagnostics: bool,
    views: &mut Vec<u32>,
    widgets: &mut Vec<u32>,
) -> Result<u32, String> {
    let descriptor = &CLASSIC_BOOST_ASSETS;
    let pack = client.resource_version()?.to_owned();
    let directories = descriptor
        .texture_roots
        .iter()
        .map(|path| (*path).to_owned())
        .collect::<Vec<_>>();
    let mut cameras = Vec::new();
    let mut charge_node = None;
    let mut charge_pose = None;
    let mut duration_ms = 1000u32;
    for (index, path) in descriptor.scenes.iter().enumerate() {
        let (path, asset) = load_scene(client, &pack, "classic boost", &[*path])?;
        let contextual = |err| scene_error(&pack, "classic boost", &path, err);
        let manifest = scene_manifest(&asset).map_err(contextual)?;
        let root = manifest
            .root_object
            .ok_or_else(|| contextual("root object missing".into()))?;
        let variant = hud_variant(&asset, &[root], &[])?;
        let variant_manifest = scene_manifest(&variant).map_err(contextual)?;
        cameras.push(scene_camera(&variant_manifest).map_err(contextual)?);
        if index == 0 {
            let node = variant_manifest
                .nodes
                .iter()
                .find(|node| node.name == descriptor.charge_nodes[0])
                .ok_or_else(|| contextual("charge node missing".into()))?;
            charge_node = Some(node.node);
            charge_pose = Some(scene_node_pose(&variant, node.object).map_err(contextual)?);
        } else {
            duration_ms = classic_widget_duration_ms(variant_manifest.duration);
        }
        views.push(load_scene_view(
            renderer,
            client,
            session,
            &variant,
            &path,
            &variant_manifest,
            &directories,
        )?);
    }
    let widget_values = renderer
        .ui_widget_command(13, &[f64::from(duration_ms)])
        .map_err(msg)?;
    let widget = widget_values
        .first()
        .copied()
        .ok_or("boost widget allocation failed")? as u32;
    widgets.push(widget);
    let config = SceneConfig::ClassicBoost {
        views,
        cameras: &cameras,
        widget,
        charge: charge_node.ok_or("classic boost charge node missing")?,
        pose: &charge_pose.ok_or("classic boost charge pose missing")?,
    }
    .port_config();
    let group_id = renderer
        .hud_scene_create(session, &config.to_string())
        .map_err(msg)?;
    if diagnostics {
        eprintln!("classic boost hud views={views:?} duration={duration_ms}");
    }
    Ok(group_id)
}

fn load_ht_boost_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    diagnostics: bool,
) -> Result<BoostHud, String> {
    let mut views = Vec::new();
    let mut widgets = Vec::new();
    let result = build_ht_boost(
        renderer,
        client,
        session,
        diagnostics,
        &mut views,
        &mut widgets,
    );
    finish_boost(renderer, views, widgets, result)
}

fn build_ht_boost(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    diagnostics: bool,
    views: &mut Vec<u32>,
    widgets: &mut Vec<u32>,
) -> Result<u32, String> {
    let descriptor = &MODERN_BOOST_ASSETS;
    let pack = client.resource_version()?.to_owned();
    let directories = descriptor
        .texture_roots
        .iter()
        .map(|path| (*path).to_owned())
        .collect::<Vec<_>>();
    let mut cameras = Vec::new();
    let mut marker_node = None;
    let mut fill_node = None;
    for (index, path) in descriptor.scenes.iter().enumerate() {
        let (path, asset) = load_scene(client, &pack, "modern boost", &[*path])?;
        let contextual = |err| scene_error(&pack, "modern boost", &path, err);
        let manifest = scene_manifest(&asset).map_err(contextual)?;
        let root = manifest
            .root_object
            .ok_or_else(|| contextual("root object missing".into()))?;
        let hidden = if index == 0 {
            hidden_subtree_objects(&manifest, descriptor.hidden_charge_nodes)
        } else {
            Vec::new()
        };
        let variant = hud_variant(&asset, &[root], &hidden)?;
        let variant_manifest = scene_manifest(&variant).map_err(contextual)?;
        cameras.push(scene_camera(&variant_manifest).map_err(contextual)?);
        if index == 0 {
            let lookup = |name: &str| -> Result<usize, String> {
                variant_manifest
                    .nodes
                    .iter()
                    .find(|node| node.name == name)
                    .map(|node| node.node)
                    .ok_or_else(|| contextual(format!("boost node {name} missing")))
            };
            marker_node = Some(lookup(descriptor.charge_nodes[0])?);
            fill_node = Some(lookup(descriptor.charge_nodes[1])?);
        }
        views.push(load_scene_view(
            renderer,
            client,
            session,
            &variant,
            &path,
            &variant_manifest,
            &directories,
        )?);
    }
    let widget0 = renderer
        .ui_widget_command(13, &[f64::from(HT_WIDGET_DURATION_MS)])
        .map_err(msg)?
        .first()
        .copied()
        .ok_or("HT boost widget allocation failed")? as u32;
    widgets.push(widget0);
    let widget1 = renderer
        .ui_widget_command(13, &[f64::from(HT_WIDGET_DURATION_MS)])
        .map_err(msg)?
        .first()
        .copied()
        .ok_or("HT boost widget allocation failed")? as u32;
    widgets.push(widget1);
    let config = SceneConfig::ModernBoost {
        views,
        cameras: &cameras,
        widgets: [widget0, widget1],
        marker: marker_node.ok_or("HT boost marker missing")?,
        fill: fill_node.ok_or("HT boost fill missing")?,
    }
    .port_config();
    let group_id = renderer
        .hud_scene_create(session, &config.to_string())
        .map_err(msg)?;
    if diagnostics {
        eprintln!("HT boost hud views={views:?}");
    }
    Ok(group_id)
}

pub(super) fn load_boost_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    modern_layout: bool,
    diagnostics: bool,
) -> Result<Option<BoostHud>, String> {
    if modern_layout {
        load_ht_boost_hud(renderer, client, session, diagnostics).map(Some)
    } else {
        load_classic_boost_hud(renderer, client, session, diagnostics).map(Some)
    }
}

fn upload_hud_textures(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    view: u32,
    manifest: &SceneManifest,
    scene_path: &str,
    directories: &[String],
) -> Result<Vec<f64>, String> {
    let mut bindings = Vec::new();
    let pack = client.resource_version()?.to_owned();
    let mut cache: HashMap<(String, TextureSampler), Option<u32>> = HashMap::new();
    for b in &manifest.textures {
        let sampler = b.sampler();
        let Some(name) = b.name.as_deref().filter(|n| !n.is_empty()) else {
            continue;
        };
        let key = (name.to_owned(), sampler);
        let slot = if let Some(&cached) = cache.get(&key) {
            cached
        } else {
            let stem = name.replace('\\', "/");
            let file = stem.rsplit('/').next().unwrap_or(&stem);
            let mut candidates = Vec::new();
            for dir in directories {
                if std::path::Path::new(file).extension().is_some() {
                    candidates.push(format!("{dir}/{file}"));
                } else {
                    for ext in ["dds", "png", "tga"] {
                        candidates.push(format!("{dir}/{file}.{ext}"));
                    }
                }
            }
            let texture = client.find_ui(&candidates).and_then(|found| {
                found
                    .map(|(path, bytes)| {
                        decode_texture(&path, &bytes).map_err(|err| format!("{path}: {err}"))
                    })
                    .transpose()
            });
            let uploaded = resolve(
                scene_texture(b.name.as_deref()),
                &pack,
                scene_path,
                &candidates.join(" | "),
                texture,
            )
            .map_err(|err| err.to_string())?
            .map(|decoded| {
                let (layout, payload) = pack_texture(&decoded, sampler);
                renderer.map_texture(view, &layout, &payload).map_err(msg)
            })
            .transpose()?;
            cache.insert(key, uploaded);
            uploaded
        };
        if let Some(slot) = slot {
            bindings.push(f64::from(b.node));
            bindings.push(f64::from(slot));
        }
    }
    Ok(bindings)
}

pub(crate) fn panel_view(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    path: &str,
    dir: &str,
) -> Result<u32, String> {
    timed_panel_view(renderer, client, session, path, &[dir.to_owned()]).map(|(view, _)| view)
}
pub(crate) fn timed_panel_view(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    path: &str,
    directories: &[String],
) -> Result<(u32, f64), String> {
    let pack = client.resource_version()?.to_owned();
    let (path, asset) = load_scene(client, &pack, "dashboard panel", &[path])?;
    let manifest = scene_manifest(&asset)?;
    load_scene_view(
        renderer,
        client,
        session,
        &asset,
        &path,
        &manifest,
        directories,
    )
    .map(|view| (view, manifest.duration))
}

/// Authored HUD geometry with a borrowed world target in its texture-less
/// renderpanel material. The camera and the animated frame share one scene.
pub(crate) struct InsetPanel {
    pub view: u32,
    scene: u32,
    camera: SceneCamera,
}
impl InsetPanel {
    pub fn load(
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        session: u32,
        path: &str,
        image: u32,
    ) -> Result<Self, String> {
        let pack = client.resource_version()?.to_owned();
        let (path, asset) = load_scene(client, &pack, "race inset", &[path])?;
        let manifest = scene_manifest(&asset)?;
        // Line is the off-camera 1920x1080 layout guide (unshipped bg texture).
        let hidden = manifest
            .nodes
            .iter()
            .filter(|n| n.name == "Line" || n.name.ends_with("_hq"))
            .map(|n| n.name.as_str())
            .collect::<Vec<_>>();
        let hidden = hidden_subtree_objects(&manifest, &hidden);
        let asset = if hidden.is_empty() {
            asset
        } else {
            hud_variant(
                &asset,
                &[manifest.root_object.ok_or("Inset scene root missing")?],
                &hidden,
            )?
        };
        let mut manifest = scene_manifest(&asset)?;
        let camera = scene_camera(&manifest)?;
        let node = manifest
            .nodes
            .iter()
            .find(|n| n.name == "renderpanel_Geom")
            .ok_or("Missing inset renderpanel")?
            .node;
        manifest.textures.retain(|b| {
            b.node as usize != node && !hidden.contains(&manifest.nodes[b.node as usize].object)
        });
        let view = renderer.create_view().map_err(msg)?;
        let result = (|| {
            renderer.map_create(view, session, false).map_err(msg)?;
            let mut bindings = upload_hud_textures(
                renderer,
                client,
                view,
                &manifest,
                &path,
                &["stage_/common/cut".into(), "stage_/common".into()],
            )?;
            let slot = renderer.map_target_texture(view, image).map_err(msg)?;
            bindings.extend([node as f64, slot.into()]);
            let scene = renderer
                .map_raw_source(view, &asset, &IDENTITY_PARENT, &bindings)
                .map_err(msg)?;
            Ok(Self {
                view,
                scene,
                camera,
            })
        })();
        result.inspect_err(|_| {
            let _ = renderer.remove_view(view);
        })
    }
    pub fn prepare(
        &self,
        renderer: &mut BevyRenderer,
        elapsed: u32,
        [w, h]: [u32; 2],
    ) -> Result<(), RuntimeError> {
        let c = &self.camera;
        renderer.map_classic_prepare(
            self.view,
            elapsed.into(),
            self.scene,
            c.node as u32,
            &[
                c.projection_mode as f64,
                c.fov,
                c.near,
                c.far,
                w.into(),
                h.into(),
                1.,
            ],
        )
    }
}

use super::super::{inventory::children, parent};
use super::{Inventory, Item, Rig, Vehicle};
use crate::{
    assets::{shared_kart_folder, table_attr, Client},
    host::{
        audio::{vehicle_audio_snapshot, verify_vehicle_audio},
        bootstrap::{equipment_configuration, parse_xml_bytes, vehicle_tachometer},
        textures::{
            compose_layered_actor, decode_image, load_common_plate, load_fixed_plate,
            scene_texture_candidates,
        },
        world::{read_kart_clips, read_vehicle_texture, vehicle_effects},
    },
    RaceMode,
};
use openkart_race_engine::{race_vehicle::DrivingFxPlan, resources::ResourceAsset};
use openkart_resources::skid_metadata::actor_attachments;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MOUNTS: [&str; 17] = [
    "Port0",
    "Port1",
    "FirePort0",
    "FirePort1",
    "FirePort2",
    "FirePort3",
    "FirePort4",
    "FirePort5",
    "ExtWheel0",
    "ExtWheel1",
    "ExtSteer0",
    "ExtSteer1",
    "Lamp0",
    "Lamp1",
    "Lamp2",
    "Lamp3",
    "BalloonPort",
];
fn inventory_fields(vehicle: &mut Vehicle, node: &Value) {
    let tag = node["name"].as_str().unwrap_or_default();
    vehicle.fields.insert((tag.into(), String::new()));
    for attr in node["attributes"].as_array().into_iter().flatten() {
        if let Some(key) = attr["name"].as_str() {
            vehicle.fields.insert((tag.into(), key.into()));
        }
    }
    for child in children(node) {
        inventory_fields(vehicle, child);
    }
}

fn find_body(root: &Value) -> Option<&Value> {
    if root["name"]
        .as_str()
        .is_some_and(|name| name.eq_ignore_ascii_case("BodyParam"))
    {
        Some(root)
    } else {
        children(root).find(|node| {
            node["name"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("BodyParam"))
        })
    }
}

fn active(value: Option<&str>) -> bool {
    value.is_some_and(|v| !matches!(v.trim(), "" | "0" | "false"))
}

fn expected_hud(body: &Value, grade: u16) -> Option<String> {
    let folder = table_attr(body, "TachometerName").unwrap_or_default();
    let kind = table_attr(body, "TachometerType").unwrap_or_default();
    match (kind, folder, grade) {
        ("NineTacho", "" | "nine디셉티콘" | "nine오토봇", _) => Some("nine".into()),
        ("MqTacho" | "", "디셉티콘" | "오토봇", _) => Some(format!("mq/{folder}")),
        ("XGenTacho", "", _) | ("", "", 7) => Some("dual".into()),
        ("V1GenTacho", "", _) | ("", "", 8) => Some("v1".into()),
        ("XunGenTacho", "", _) | ("", "", 9) => Some("xun".into()),
        ("NineTacho" | "Tacho1" | "XGenTacho" | "V1GenTacho" | "XunGenTacho", f, _)
        | ("", f, 7..=9)
            if !f.is_empty() =>
        {
            Some(f.into())
        }
        _ => None,
    }
}

fn scan_short_trails(
    definition: Option<&Value>,
    visual: &Value,
    nodes: &BTreeMap<&str, u16>,
    driving: &DrivingFxPlan,
    report: &mut Vehicle,
) {
    for trail in definition.into_iter().flat_map(children).filter(|node| {
        node["name"].as_str().is_some_and(|n| {
            n.eq_ignore_ascii_case("ShortTrail") || n.eq_ignore_ascii_case("ShortTrailParam")
        })
    }) {
        let size = table_attr(trail, "TailLampSize")
            .and_then(openkart_resources::parse_decimal_number)
            .unwrap_or_default();
        if size <= 0. {
            continue;
        }
        for slot in 0..17 {
            let key = format!("trailPort{slot}");
            if let Some(name) = table_attr(trail, &key).filter(|name| !name.is_empty()) {
                // ShortTrail can only target one of the named BodyParam slots.
                // A model node outside that table is not a source of trails.
                if visual["attachments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|attachment| attachment.as_str() == Some(name))
                    && nodes
                        .get(name)
                        .is_none_or(|id| !driving.short_trail_nodes().contains(id))
                {
                    report.issue("short-trail-unbound", &key, name);
                }
            }
        }
    }
}

fn open_scene(
    client: &mut Client<'_>,
    path: &str,
    scene: &ResourceAsset,
    directories: &[String],
    report: &mut Vehicle,
    textures: &mut BTreeMap<String, Result<(), String>>,
) -> Result<(), String> {
    report.opened.insert(path.into());
    let manifest: Value =
        serde_json::from_str(&scene.scene_requirements().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    for entry in manifest["textures"].as_array().into_iter().flatten() {
        let Some(name) = entry["name"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let candidates = scene_texture_candidates(name, directories, true);
        let result = (|| {
            for candidate in &candidates {
                if let Some(decoded) = textures.get(candidate) {
                    decoded.clone()?;
                    return Ok(candidate.clone());
                }
                if let Some(bytes) = client.find(candidate)? {
                    let decoded = decode_image(candidate, &bytes).map(|_| ());
                    textures.insert(candidate.clone(), decoded.clone());
                    decoded?;
                    return Ok(candidate.clone());
                }
            }
            Err(format!("{path} → {name}"))
        })();
        report.observe("effect-texture", name, result);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct PackCache {
    audio: BTreeMap<String, Result<(), String>>,
    textures: BTreeMap<String, Result<(), String>>,
    surfaces: BTreeMap<String, Result<String, String>>,
    effects: BTreeMap<String, Result<BTreeSet<String>, String>>,
    missing_effects: BTreeSet<String>,
    common_plate: Option<Option<([u32; 2], Vec<u8>)>>,
    rider_clips: BTreeMap<u8, (Vec<ResourceAsset>, Vec<[i32; 5]>, Vec<[i32; 5]>)>,
}

pub(super) fn scan(
    client: &mut Client<'_>,
    inventory: &Inventory,
    item: &Item,
    rig: &Rig,
    rider: &ResourceAsset,
    rider_root: &str,
    audio: &[String],
    cache: &mut PackCache,
    report: &mut Vehicle,
) -> Result<(), String> {
    let parameter = client.find_parameter(&rig.root)?;
    let definition = parameter
        .as_ref()
        .map(|(path, bytes)| parse_xml_bytes(path, bytes))
        .transpose()?;
    let empty = Value::Null;
    let body = definition.as_ref().and_then(find_body).unwrap_or(&empty);
    if let Some((path, _)) = &parameter {
        report.opened.insert(path.clone());
    }
    if let Some(definition) = &definition {
        inventory_fields(report, definition);
    }
    let (words, _, visual, grade, rear, options, _) = equipment_configuration(
        client,
        &rig.root,
        &rig.graph,
        RaceMode::TimeAttack,
        [&inventory.base, &inventory.local],
        &Default::default(),
        None,
    )?;
    let item_grade = item
        .attr("engineGrade")
        .and_then(|n| n.parse().ok())
        .unwrap_or(grade);
    let hud = vehicle_tachometer(&visual, grade);
    report.hud = hud.as_deref().unwrap_or("经典默认").into();
    let actual_hud = hud.as_deref().and_then(|path| {
        path.strip_prefix("gui_/tachometer/")
            .and_then(|p| p.strip_suffix("/tacho.bml"))
            .map(str::to_owned)
            .or_else(|| {
                path.strip_prefix("stage_/speedIndiGame/tachometer")
                    .and_then(|p| p.strip_suffix(".bml"))
                    .map(|p| format!("mq/{p}"))
            })
    });
    let expected = expected_hud(body, item_grade);
    if actual_hud != expected {
        report.issue(
            "hud-owner",
            expected.as_deref().unwrap_or("classic"),
            format!("实际 {}", report.hud),
        );
    }
    if let Some(path) = hud {
        let result = client.find(&path)?.map_or_else(
            || Err(format!("缺少 {path}")),
            |bytes| {
                crate::assets::parse_pack_document(&bytes)
                    .map(|_| path.clone())
                    .ok_or_else(|| format!("无法解析 {path}"))
            },
        );
        report.observe("hud-resource", &path, result);
    }

    let declared_engine = table_attr(body, "EngineSound").unwrap_or_default();
    let configured_engine = visual["engineSound"].as_str().unwrap_or_default();
    if configured_engine != declared_engine {
        report.issue(
            "engine-owner",
            declared_engine,
            format!("实际 {configured_engine}"),
        );
    }
    for (cue, actual) in vehicle_audio_snapshot(audio, configured_engine, grade) {
        let expected = format!("sound_/fx/kart/engine_{declared_engine}/{cue}.ogg");
        let specific = audio.iter().any(|p| p.eq_ignore_ascii_case(&expected));
        if specific
            && actual
                .as_deref()
                .is_none_or(|p| !p.eq_ignore_ascii_case(&expected))
        {
            report.issue("audio-owner", cue, format!("{expected} → {actual:?}"));
        }
        if cue == "motor" && !declared_engine.is_empty() && !specific {
            report.issue(
                "audio-authored-missing",
                cue,
                format!("{expected} → {actual:?}"),
            );
        }
        if let Some(path) = actual {
            let decoded = cache
                .audio
                .entry(path.clone())
                .or_insert_with(|| verify_vehicle_audio(client, &path))
                .clone();
            report.observe("audio-decode", &path, decoded.map(|()| path.clone()));
            report.audio.push(format!("{cue}={path}"));
        } else if matches!(
            cue,
            "motor" | "booster" | "boosterStart" | "dualBooster" | "charger" | "exceed"
        ) {
            report.issue("audio-missing", cue, format!("分组 {configured_engine}"));
        }
    }

    let shared = shared_kart_folder(&rig.root, visual["addModelFolder"].as_str())?;
    let plate =
        visual["fixedPlateModel"]
            .as_str()
            .and_then(|name| match load_fixed_plate(client, name) {
                Ok(Some(plate)) => Some(plate),
                Ok(None) => {
                    report.issue("fixed-plate", name, "缺少固定车牌图");
                    None
                }
                Err(error) => {
                    report.issue("fixed-plate", name, error);
                    None
                }
            });
    let layers =
        |root: &str| ["1.png", "body.dds", "body.tga"].map(|file| format!("{root}/{file}"));
    let mut detail = layers(&rig.root).to_vec();
    if let Some(shared) = &shared {
        detail.extend(layers(shared));
    }
    let mut masks = [format!("{}/0.png", rig.root), format!("{}/2.png", rig.root)];
    if let Some(shared) = &shared {
        for (candidate, file) in masks.iter_mut().zip(["0.png", "2.png"]) {
            if let Some((path, _)) =
                client.find_first(&[candidate.clone(), format!("{shared}/{file}")])?
            {
                *candidate = path;
            }
        }
    }
    let common_plate = cache
        .common_plate
        .get_or_insert_with(|| load_common_plate(client));
    let secondary = ["secondColorSource", "secondHighColorSource"].map(|field| {
        visual[field]
            .as_str()
            .and_then(crate::discovery::parse_argb)
            .unwrap_or(0)
    });
    report.observe(
        "body-texture",
        "layered",
        compose_layered_actor(
            client,
            &masks[0],
            &detail,
            Some(&masks[1]),
            None,
            plate.as_ref().or(common_plate.as_ref()),
            Some(secondary),
        )
        .map(|(_, _, path)| path),
    );

    let metadata = actor_attachments(&rig.graph)?;
    let nodes: BTreeMap<_, _> = metadata.nodes_by_name().collect();
    let mut options = options;
    if let std::collections::btree_map::Entry::Vacant(entry) =
        cache.rider_clips.entry(options.character_animation_type)
    {
        let (clips, motions, award, _) = openkart_race_hud::character_motion::bind_character(
            rider_root,
            options.character_animation_type,
            |path| {
                client
                    .find(path)?
                    .map(|bytes| {
                        ResourceAsset::new("characterAnimation", &bytes)
                            .map_err(|error| error.to_string())
                    })
                    .transpose()
            },
        )?;
        entry.insert((clips, motions, award));
    }
    let (clips, motions, award) = &cache.rider_clips[&options.character_animation_type];
    options.award_motions.clone_from(award);
    let refs: Vec<_> = clips.iter().collect();
    let plan = vehicle_effects(&rig.model, &rig.root, &visual, grade, rear, None)?;
    let driving = DrivingFxPlan::from_model(&rig.model, &visual, grade, vec![], 0)?;
    let mut kart_clips = Vec::new();
    match read_kart_clips(client, &plan.animation.paths, shared.as_deref()) {
        Ok(clips) => {
            for (path, clip) in clips {
                report.opened.insert(path);
                kart_clips.push(clip);
            }
        }
        Err(error) => report.issue("animation", "clips", error),
    }
    let linked = crate::assets::kart_presentation_from_tables(
        &item.name,
        [&inventory.base, &inventory.local].map(|table| Ok(Some(table))),
    )?
    .linked_character;
    let linked_assets = linked.as_ref().and_then(|linked| {
        let loaded = (|| {
            let (path, bytes) = client.read_character(&linked.name)?;
            let model = ResourceAsset::new("model", &bytes).map_err(|error| error.to_string())?;
            report.opened.insert(path.clone());
            let (clips, motions, paths) =
                openkart_race_hud::character_motion::bind_linked(parent(&path), |path| {
                    client
                        .find(path)?
                        .map(|bytes| {
                            ResourceAsset::new("characterAnimation", &bytes)
                                .map_err(|error| error.to_string())
                        })
                        .transpose()
                })?;
            report.opened.extend(paths);
            Ok::<_, String>((model, clips, motions))
        })();
        match loaded {
            Ok(assets) => Some(assets),
            Err(error) => {
                report.issue("linked-rider", &linked.name, error);
                None
            }
        }
    });
    let linked_refs: Vec<_> = linked_assets
        .iter()
        .flat_map(|(_, clips, _)| clips)
        .collect();
    let linked_actor =
        linked_assets
            .as_ref()
            .zip(linked.as_ref())
            .map(
                |((model, _, motions), linked)| openkart_race_engine::DriverLinkedCharacter {
                    model,
                    clips: &linked_refs,
                    motions,
                    body_texture: 5,
                    face_texture: 6,
                    face_textures: &[],
                    always: linked.always,
                },
            );
    let actor = openkart_race_engine::driver_vehicle_snapshot(
        &rig.model,
        rider,
        &refs,
        motions,
        &options,
        (&plan.animation, &kart_clips),
        linked_actor.as_ref(),
    );
    let mut bound = BTreeMap::new();
    let mut animation = Value::Null;
    let mut extra_wheels = [false; 4];
    match actor {
        Ok(actor) => {
            animation = actor["models"][0]["animation"].clone();
            // Four options, then seven words per steering handle and stock wheel.
            let mut index = 4 + 7 * 5;
            for present in &mut extra_wheels {
                *present = actor["wheels"][index].as_f64() == Some(1.);
                index += 1 + 7 * usize::from(*present);
            }
            let hide = active(item.attr("hideChar")) || active(item.attr("alwaysLinkCharacter"));
            if actor["riderMountVisible"] != !hide {
                report.issue("ability", "hidden-rider-mount", "骑手挂点可见性与声明不符");
            }
            if linked_actor.is_some() && actor["linked"].is_null() {
                report.issue("ability", "linked-rider", "未装配联动骑手过渡");
            }
            for binding in actor["models"][0]["nodes"]
                .as_array()
                .ok_or("missing kart bindings")?
            {
                if let (Some(id), Some(node)) = (binding[0].as_u64(), binding[1].as_u64()) {
                    bound.insert(id as u16, node as u32);
                }
            }
        }
        Err(error) => report.issue("actor", "assemble", error.to_string()),
    }
    let mut declared_nodes = BTreeSet::new();
    if let Some(root) = rig
        .graph
        .root_id()
        .and_then(|id| rig.graph.model_node_view(id))
    {
        for (index, name) in [
            (1, "Handle"),
            (2, "Wheel0"),
            (3, "Wheel1"),
            (4, "Wheel2"),
            (5, "Wheel3"),
            (6, "RiderSeat"),
        ] {
            if let Some(id) = root.child(index) {
                report.mounts.insert(name.into());
                if !bound.contains_key(&id) {
                    report.issue("mount-unbound", name, format!("对象 {id}"));
                }
            }
        }
    }
    for (slot, key) in MOUNTS.iter().enumerate() {
        let name = visual["attachments"][slot].as_str().unwrap_or_default();
        let authored = table_attr(body, key).filter(|v| !v.is_empty());
        if authored.is_some() {
            report.mounts.insert((*key).into());
        }
        if let Some(expected) = authored.filter(|s| *s != name) {
            report.issue("mount-mapping", key, format!("{expected} → {name}"));
        }
        let Some(&id) = nodes.get(name) else {
            if let Some(name) = authored {
                report.issue("mount-absent", key, name);
            }
            continue;
        };
        declared_nodes.insert(id);
        report.mounts.insert((*key).into());
        if !bound.contains_key(&id) {
            report.issue("mount-unbound", key, name);
        }
        if slot < 8
            && plan.drift.is_some()
            && !plan.boosters.iter().any(|p| p.object == id && p.kind == 1)
        {
            report.issue("booster-unbound", key, name);
        }
        // The wheel owner rotates the rigid mesh at child zero. Animated
        // group mounts do not qualify even when the named parent exists.
        if (8..12).contains(&slot)
            && rig
                .graph
                .model_node_view(id)
                .and_then(|node| node.child(0))
                .and_then(|child| rig.graph.model_node_view(child))
                .is_some_and(|child| child.class() == "ReToonRigid")
            && !extra_wheels[slot - 8]
        {
            report.issue("wheel-unbound", key, name);
        }
        if (14..16).contains(&slot)
            && visual["tailLampSize"]
                .as_f64()
                .is_some_and(|size| size > 0.)
            && !driving.tail_nodes.contains(&id)
        {
            report.issue("tail-unbound", key, name);
        }
        if (12..16).contains(&slot)
            && visual["lampFlareType"] != "none"
            && driving.lamp_xml.is_none()
        {
            report.issue("lamp-unbound", key, name);
        }
    }
    scan_short_trails(definition.as_ref(), &visual, &nodes, &driving, report);
    for (name, id) in &nodes {
        if name.is_empty() || declared_nodes.contains(id) {
            continue;
        }
        if rig
            .graph
            .model_node_view(*id)
            .is_some_and(|node| node.class() != "Relement")
        {
            continue;
        }
        report.mounts.insert((*name).into());
        if !bound.contains_key(id) {
            report.issue("node-unbound", name, format!("对象 {id}"));
        }
    }

    for [own, _] in &plan.animation.paths {
        for path in [
            Some(own.clone()),
            shared
                .as_ref()
                .map(|root| format!("{root}/{}", own.rsplit('/').next().unwrap())),
        ]
        .into_iter()
        .flatten()
        {
            if !report.opened.contains(&path) && client.find(&path)?.is_some() {
                report.inventory_probes.insert(path.to_ascii_lowercase());
                // An own clip takes precedence over the corresponding shared clip.
                if !report.opened.contains(own) {
                    report.issue(
                        "animation-unopened",
                        path.rsplit('/').next().unwrap(),
                        &path,
                    );
                }
            }
        }
    }
    for (name, id) in &nodes {
        if name.starts_with("mod") && !name.eq_ignore_ascii_case("model") {
            report.capabilities.insert("变形节点".into());
            if !animation["poses"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|p| p[0].as_u64() == Some(u64::from(*id)))
            {
                report.issue("animation-unbound", name, "未进入变形通道");
            }
        }
    }
    for texture in plan.surfaces().chain(&driving.textures) {
        let subject = texture.paths.join(" | ");
        let selected = cache
            .surfaces
            .entry(subject.clone())
            .or_insert_with(|| read_vehicle_texture(client, texture).map(|(path, _, _)| path))
            .clone();
        report.observe("surface", &subject, selected);
    }
    if let Some(path) = &driving.lamp_xml {
        match client.find(path)? {
            Some(bytes) => {
                report.opened.insert(path.clone());
                match driving.lamp_textures(&bytes) {
                    Ok(lamps) => {
                        for lamp in lamps {
                            report.observe(
                                "lamp-texture",
                                &lamp.texture.paths.join(" | "),
                                read_vehicle_texture(client, &lamp.texture)
                                    .map(|(path, _, _)| path),
                            );
                        }
                    }
                    Err(error) => report.issue("lamp-definition", path, error.to_string()),
                }
            }
            None => report.issue("lamp-definition", path, "缺少光效定义"),
        }
    }
    for request in &driving.scenes {
        use openkart_race_engine::race_vehicle::DrivingSceneKind;
        if !matches!(request.kind, DrivingSceneKind::Charger) {
            continue;
        }
        let path = &request.path;
        let resources = cache.effects.entry(path.clone()).or_insert_with(|| {
            let bytes = client.find(path)?.ok_or_else(|| format!("缺少 {path}"))?;
            let asset = ResourceAsset::new("scene", &bytes).map_err(|error| error.to_string())?;
            let mut effect = Vehicle::default();
            open_scene(
                client,
                path,
                &asset,
                &request.texture_directories(),
                &mut effect,
                &mut cache.textures,
            )?;
            if effect.issues.is_empty() {
                Ok(effect.opened)
            } else {
                Err(effect
                    .issues
                    .values()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "))
            }
        });
        match resources {
            Ok(paths) => report.opened.extend(paths.iter().cloned()),
            Err(error) => report.issue("charger-scene", path, error.as_str()),
        }
    }
    for request in plan
        .boosters
        .iter()
        .filter(|b| !matches!(b.kind, 2 | 3 | 10 | 11))
    {
        let key = request.paths.join(" | ");
        if plan.drift.is_none() {
            if request.kind == 1 {
                report.issue("booster-gated", &key, "缺少漂移几何时运行时跳过喷气资源");
            }
            continue;
        }
        let mut selected = None;
        for path in &request.paths {
            if cache.missing_effects.contains(path) {
                continue;
            }
            if let Some(present) = cache.effects.get(path) {
                selected = Some((path, present.clone()));
                break;
            }
            if let Some(bytes) = client.find(path)? {
                let mut effect = Vehicle::default();
                let resources = ResourceAsset::new("scene", &bytes)
                    .and_then(|asset| request.scene_variant(&asset))
                    .map_err(|err| err.to_string())
                    .and_then(|asset| {
                        open_scene(
                            client,
                            path,
                            &asset,
                            &request.texture_directories(path),
                            &mut effect,
                            &mut cache.textures,
                        )
                    });
                let resources = resources.and_then(|()| {
                    if effect.issues.is_empty() {
                        Ok(effect.opened)
                    } else {
                        Err(effect
                            .issues
                            .values()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", "))
                    }
                });
                cache.effects.insert(path.clone(), resources.clone());
                selected = Some((path, resources));
                break;
            }
            cache.missing_effects.insert(path.clone());
        }
        match selected {
            None => report.issue(
                "booster-resource",
                &key,
                "运行时生成的候选均缺失，需核对该家族是否要求此分支",
            ),
            Some((path, Err(error))) => report.issue("booster-scene", path, error),
            Some((path, Ok(resources))) => {
                if path != &request.paths[0] && matches!(request.kind, 5 | 6) {
                    report.issue("booster-fallback", &request.paths[0], path);
                }
                report.opened.extend(resources);
            }
        }
    }
    if active(item.attr("hideChar")) {
        report.capabilities.insert("隐藏骑手".into());
        if !options.hide_character {
            report.issue("ability", "hidden-rider", "运行时未隐藏骑手");
        }
    }
    if active(item.attr("linkCharacterId")) {
        report.capabilities.insert("联动骑手".into());
    }
    for (key, capability) in [
        ("TransformTime", "定时变形"),
        ("autoChargeLowSpeed", "速度充能"),
        ("dualTransLowSpeed", "双喷阈值"),
        ("instAccelGaugeLength", "瞬加"),
        ("chargerSystemBoosterUseCount", "Charger"),
        ("defaultExceedType", "Exceed"),
    ] {
        if active(table_attr(body, key)) {
            report.capabilities.insert(capability.into());
        }
    }
    if options.motorcycle {
        report.capabilities.insert("摩托".into());
    }
    if matches!(grade, 7..=9) {
        report.capabilities.insert("双喷（代际）".into());
    }
    if grade == 9 {
        report.capabilities.insert("Charger（代际）".into());
    }
    if item_grade == 4
        && expected.as_deref() == Some("ht")
        && table_attr(body, "TachometerName") == Some("ht")
    {
        report.capabilities.insert("HT 专用仪表".into());
    }
    use openkart_simulation::{simulate_driving_probe, DrivingProbe};
    let verify = |report: &mut Vehicle, name: &str, passed: bool| {
        if !passed {
            report.issue("ability", name, "无头模拟未观察到对应能力");
        }
    };
    if report.capabilities.contains("双喷（代际）") {
        // Slot 325 is the desktop bootstrap's dual-enable word. The classifier
        // probe seeds a boost window, so verify the enable bit separately.
        verify(
            report,
            "dual",
            words[325] != 0. && simulate_driving_probe(&words, DrivingProbe::DualClassifier) >= 2.,
        );
    }
    if active(table_attr(body, "chargerSystemUseTime")) {
        // The original type-5 material-car race profiles disable Charger
        // despite the conflicting BodyParam group.
        let material_charger_disabled = matches!(
            (item.attr("id"), item.name.as_str()),
            (Some("1527"), "rarePartsXUN_EX") | (Some("1566"), "LegendPartsXUN_EX")
        ) && table_attr(body, "defaultExceedType") == Some("5");
        verify(
            report,
            "charger",
            (simulate_driving_probe(&words, DrivingProbe::ChargerDuration) > 1000.)
                != material_charger_disabled,
        );
    }
    if active(table_attr(body, "instAccelGaugeLength")) {
        verify(
            report,
            "instant",
            [
                DrivingProbe::InstantGripCharge,
                DrivingProbe::InstantBoostCharge,
                DrivingProbe::InstantWallCharge,
            ]
            .into_iter()
            .any(|probe| simulate_driving_probe(&words, probe) > 100.),
        );
    }
    if active(table_attr(body, "UseTransformBooster")) {
        report.capabilities.insert("变形喷气".into());
        // The renderer owns transform selection, while the kernel consumes the
        // resulting transformed acceleration state.
        verify(
            report,
            "transform",
            !animation.is_null()
                && simulate_driving_probe(&words, DrivingProbe::TransformAcceleration).is_finite(),
        );
    }
    if (7..=9).contains(&grade)
        && active(table_attr(body, "ExceedWaveType"))
        && !plan.boosters.iter().any(|p| p.kind == 7)
    {
        report.issue("ability", "exceed", "未选择专用 Exceed 波形");
    }
    Ok(())
}

#[test]
fn original_pack_vehicle_short_trail_scan_requires_the_short_trail_binding() -> Result<(), String> {
    let Some(path) = std::env::var_os("OPENKART_TEST_P3563_DATA") else {
        return Ok(());
    };
    let mut client = Client::open(std::path::Path::new(&path))?;
    let rig = super::super::read_rig(&mut client, 1636, "whiteKnightXUN")?;
    let (path, bytes) = client
        .find_parameter(&rig.root)?
        .ok_or("missing BodyParam")?;
    let definition = Some(parse_xml_bytes(&path, &bytes)?);
    let mut parameters = crate::host::bootstrap::load_kart_parameter_tree(&mut client, &rig.root)?;
    let metadata = actor_attachments(&rig.graph)?;
    let nodes: BTreeMap<_, _> = metadata.nodes_by_name().collect();

    let stock = openkart_resources::vehicle::presentation(&parameters)?;
    assert!(stock["shortTrailTailLampSize"].as_f64().unwrap_or(0.) > 0.);
    assert_eq!(
        stock["shortTrailAttachmentSlots"],
        serde_json::json!([2, 5])
    );
    let mut report = Vehicle::default();
    let plan = DrivingFxPlan::from_model(&rig.model, &stock, 9, vec![], 0)?;
    scan_short_trails(definition.as_ref(), &stock, &nodes, &plan, &mut report);
    assert!(report.issues.is_empty());

    // Add a normal tail lamp at the same node as the first short trail.
    let attributes = parameters["body"]["attributes"].as_array_mut().unwrap();
    attributes.retain(|attr| attr["name"] != "Lamp2");
    attributes.push(serde_json::json!({"name": "Lamp2", "value": "mod1a1"}));
    let visual = openkart_resources::vehicle::presentation(&parameters)?;
    let plan = DrivingFxPlan::from_model(&rig.model, &visual, 9, vec![], 0)?;
    assert!(plan.short_trail_nodes().contains(&nodes["mod1a1"]));
    scan_short_trails(definition.as_ref(), &visual, &nodes, &plan, &mut report);
    assert!(report.issues.is_empty());

    let mut without_first_short_trail = visual.clone();
    without_first_short_trail["shortTrailAttachmentSlots"] = serde_json::json!([5]);
    let broken = DrivingFxPlan::from_model(&rig.model, &without_first_short_trail, 9, vec![], 0)?;
    assert!(broken.tail_nodes.contains(&nodes["mod1a1"]));
    scan_short_trails(definition.as_ref(), &visual, &nodes, &broken, &mut report);
    assert_eq!(
        report.issues.keys().collect::<Vec<_>>(),
        vec!["short-trail-unbound:trailPort0"]
    );
    Ok(())
}

#[test]
fn contact_shadow_follows_the_declared_shared_model() -> Result<(), String> {
    let Some(data) = std::env::var_os("OPENKART_TEST_P3563_DATA") else {
        return Ok(());
    };
    let mut client = Client::open(std::path::Path::new(&data))?;
    let rig = super::super::read_rig(&mut client, 1284, "duck3R")?;
    let parameters = crate::host::bootstrap::load_kart_parameter_tree(&mut client, &rig.root)?;
    let mut visual = openkart_resources::vehicle::presentation(&parameters)?;
    assert_eq!(
        client.shared_model_folder(&rig.root)?.as_deref(),
        Some("kart_/duck3")
    );
    let shadow = |v: &Value| {
        let plan = vehicle_effects(&rig.model, &rig.root, v, 7, false, None)?;
        Ok::<_, String>(plan.shadow.ok_or("missing contact shadow")?.texture)
    };
    let texture = shadow(&visual)?;
    assert_eq!(
        texture.paths,
        ["kart_/duck3R/shadow.png", "kart_/duck3/shadow.png"]
    );
    assert_eq!(
        read_vehicle_texture(&mut client, &texture)?.0,
        texture.paths[1]
    );

    visual["addModelFolder"] = Value::Null;
    assert!(read_vehicle_texture(&mut client, &shadow(&visual)?).is_err());
    visual["addModelFolder"] = Value::from("../duck3");
    assert!(shadow(&visual).is_err());
    Ok(())
}

#[test]
fn original_pack_grid_draft_scenes_load_with_a_classic_focus() -> Result<(), String> {
    use openkart_race_engine::race_vehicle::DrivingSceneKind::{Draft, DraftBurst};
    let Some(data) = std::env::var_os("OPENKART_TEST_P3563_DATA") else {
        return Ok(());
    };
    let mut client = Client::open(std::path::Path::new(&data))?;
    let rig = super::super::read_rig(&mut client, 15, "cotton5")?;
    let parameters = crate::host::bootstrap::load_kart_parameter_tree(&mut client, &rig.root)?;
    let visual = openkart_resources::vehicle::presentation(&parameters)?;
    let solo = DrivingFxPlan::from_model(&rig.model, &visual, 0, vec![], 0)?;
    assert!(!solo
        .scenes
        .iter()
        .any(|s| matches!(s.kind, Draft | DraftBurst)));
    let grid = DrivingFxPlan::from_model(&rig.model, &visual, 0, vec![], 7)?;
    let mut report = Vehicle::default();
    let mut textures = BTreeMap::new();
    let mut kinds = Vec::new();
    for request in &grid.scenes {
        if !matches!(request.kind, Draft | DraftBurst) {
            assert_eq!(request.instances, 1);
            continue;
        }
        assert_eq!(request.instances, 8);
        kinds.push(request.kind);
        let bytes = client
            .find(&request.path)?
            .ok_or_else(|| request.path.clone())?;
        let scene = ResourceAsset::new("scene", &bytes).map_err(|err| err.to_string())?;
        open_scene(
            &mut client,
            &request.path,
            &scene,
            &request.texture_directories(),
            &mut report,
            &mut textures,
        )?;
    }
    assert_eq!(kinds, [Draft, DraftBurst]);
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert_eq!(textures.len(), 8);
    Ok(())
}

use crate::host::{
    audio::{self, resolve_audio_paths},
    bootstrap::{bootstrap_race, parse_xml_bytes},
    cosmetics::RaceCosmetics,
    session::NativeSession,
    world,
};
use crate::{assets::Client, RaceMode, SpeedGrade};
use openkart_race_engine::{
    race_course_audio::RaceCourseAudioPlan,
    race_environment::RaceEnvironmentPlan,
    race_frame_presentation::RaceWorldLook,
    race_track_events::{RaceTrackEventPlan, TRACK_EVENT_TEXTURE_ROOT},
    resources::ResourceAsset,
    HeadlessRaceHost,
};
use openkart_resources::{parse_track, track_admission, track_summary, AssetGraph};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn name(value: &Value) -> &str {
    value.as_str().unwrap_or_default().trim_end_matches('\0')
}

#[derive(Default)]
pub(super) struct Track {
    pub(super) types: BTreeSet<String>,
    pub(super) keys: BTreeSet<String>,
    pub(super) references: BTreeSet<String>,
    pub(super) issues: BTreeSet<(String, String)>,
}

impl Track {
    pub(super) fn issue(&mut self, category: &str, detail: impl Into<String>) {
        self.issues.insert((category.into(), detail.into()));
    }

    fn property(&mut self, owner: &str, parent: &str, node: &Value) {
        let tag = name(&node["name"]);
        if tag.is_empty() {
            return;
        }
        let path = format!("{parent}/{tag}");
        if matches!(
            tag,
            "effect" | "sound" | "gravity" | "scale" | "rain" | "snow" | "lightning"
        ) {
            self.types.insert(format!("{owner}{path}"));
        }
        for attr in rows(&node["attributes"]) {
            let key = name(&attr["name"]);
            self.keys.insert(format!("{owner}{path}/@{key}"));
            let value = name(&attr["value"]);
            if matches!(
                key,
                "type" | "surface" | "collision" | "sound" | "rail" | "movable"
            ) {
                self.types.insert(format!("{owner}{path}/@{key}={value}"));
            }
            if value.rsplit_once('.').is_some_and(|(_, extension)| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "1s" | "dds" | "png" | "tga" | "jpg" | "ogg" | "flac" | "wav" | "mp3"
                )
            }) {
                self.references.insert(value.replace('\\', "/"));
            }
        }
        if rows(&node["attributes"]).is_empty() {
            self.keys.insert(format!("{owner}{path}"));
        }
        for child in rows(&node["children"]) {
            self.property(owner, &path, child);
        }
    }

    fn inventory(&mut self, graph: &AssetGraph) -> Result<(), String> {
        for id in graph.object_ids() {
            let object = graph.object(id).ok_or("missing decoded object")?;
            let class = name(&object["kind"]);
            let scene_class = name(&object["className"]);
            let owner = if scene_class.is_empty() {
                class
            } else {
                scene_class
            };
            if class.starts_with("To") || class == "TrackObject" {
                self.types.insert(class.into());
            }
            for property in [&object["property"], &object["additionalProperty"]] {
                if property.is_null() {
                    continue;
                }
                let property = graph.resolve(property)?;
                if property["name"].is_string() {
                    self.property(owner, "", property);
                }
            }
        }
        Ok(())
    }
}

fn check_route(route: &Value) -> Result<usize, String> {
    let sections = rows(&route["sections"]);
    let index = |value: &Value| {
        value
            .as_u64()
            .map(|index| index as usize)
            .filter(|i| *i < sections.len())
    };
    let first = index(&route["firstSection"]).ok_or("missing first section")?;
    let last = index(&route["lastSection"]).ok_or("missing last section")?;
    let mut found = BTreeSet::new();
    let mut pending = vec![last];
    let mut finish = false;
    while let Some(id) = pending.pop() {
        if !found.insert(id) {
            continue;
        }
        let section = &sections[id];
        if rows(&section["frames"]).is_empty() {
            return Err(format!("section {id} has no frames"));
        }
        for edge in rows(&section["outgoing"]) {
            let next = index(&edge["section"]).ok_or("checkpoint targets a missing section")?;
            let gate = &edge["gate"];
            if rows(&gate["triangles"]).len() != 2 {
                return Err(format!("section {id} has an incomplete checkpoint"));
            }
            // Normal laps count on entry to the finish section. The optional
            // final flag can end the last lap early, but cannot start lap one.
            finish |= next == first;
            pending.push(next);
        }
    }
    // The route compiler retains terminal rows for each branch alternative.
    // It redirects the same gate to the shared join instead of driving into
    // these terminal rows.
    let aliases = sections
        .iter()
        .enumerate()
        .filter(|(id, section)| {
            if found.contains(id) || !rows(&section["outgoing"]).is_empty() {
                return false;
            }
            let incoming = rows(&section["incoming"]);
            !incoming.is_empty()
                && incoming.iter().all(|edge| {
                    let Some(source) =
                        index(&edge["section"]).filter(|source| found.contains(source))
                    else {
                        return false;
                    };
                    rows(&sections[source]["outgoing"]).iter().any(|out| {
                        edge["gateId"].is_u64()
                            && out["gateId"] == edge["gateId"]
                            && index(&out["section"]).is_some_and(|target| found.contains(&target))
                    })
                })
        })
        .count();
    if !finish || found.len() + aliases != sections.len() {
        return Err(format!(
            "checkpoint graph from grid reaches {}/{} sections with {aliases} branch terminal aliases, finish crossing={finish}",
            found.len(),
            sections.len()
        ));
    }
    Ok(aliases)
}

pub(super) fn scan(
    client: &mut Client<'_>,
    id: &str,
    laps: u32,
    speed: SpeedGrade,
    kart: &AssetGraph,
    kart_root: &str,
    audio_paths: &[String],
    track: &mut Track,
) -> Result<(), String> {
    let read = client.read_track(id)?;
    track.references.insert(read.path.clone());
    let root = read.path.rsplit_once('/').ok_or("missing track root")?.0;
    let graph = parse_track(&read.bytes)?;
    let mut config = None;
    for extension in ["bml", "xml"] {
        let path = format!("{root}/track.{extension}");
        if let Some(file) = client.find_exact(&path)? {
            let document = parse_xml_bytes(&path, &file.bytes)?;
            track.property("config", "", &document);
            if config.replace(document).is_some() {
                track.issue("config", "ambiguous authored track config");
            }
        }
    }
    track.inventory(&graph)?;
    let features = track_admission::runtime_features_for_track(&graph, "time-attack", root)?;
    for row in rows(&features["admissionLedger"]["records"]) {
        let kind = name(&row["occurrence"]["className"]);
        let reason = name(&row["reason"]);
        match name(&row["decision"]) {
            "block" => track.issue("admission", format!("{kind}: {reason}")),
            "omit" => {
                track.types.insert(format!("有意忽略 {kind}: {reason}"));
            }
            _ => {}
        }
    }
    let summary = track_summary::run(&graph, "runtimeSummary", None, false, true)?;
    for row in rows(&summary["collision"]["declarations"]) {
        track.property("collision", "", &row["road"]);
    }
    match check_route(&summary["route"]) {
        Ok(aliases) if aliases != 0 => {
            track
                .types
                .insert("有意忽略由同一检查门汇流覆盖的分支末行".into());
        }
        Ok(_) => {}
        Err(error) => track.issue("checkpoint", error),
    }
    for section in rows(&summary["route"]["sections"]) {
        track
            .types
            .insert(format!("section surface={}", name(&section["surface"])));
    }
    let directories =
        world::track_texture_directories(client, root, id.split(':').next().unwrap_or(id), false)?;
    let mut host = HeadlessRaceHost::new();
    let boot = bootstrap_race(
        &mut host,
        client,
        &std::sync::Arc::new(graph),
        read.bytes.len(),
        read.absence_authoritative,
        kart,
        root,
        kart_root,
        laps,
        speed,
        speed.driving_era(crate::Era::Auto),
        RaceMode::TimeAttack,
        0,
        true,
        None,
        None,
        None,
        None,
        &RaceCosmetics::default(),
        Some(&directories),
        true,
        None,
        None,
        &mut [],
    )?;
    if !boot.spawn_position.iter().all(|v| v.is_finite()) {
        track.issue("start", "invalid assembled spawn position");
    }
    if client.is_p3563()
        && id == "abyss_I02"
        && (boot.map_items.len() != 7
            || boot.map_items.iter().any(|item| {
                item.radius != Some(2.5)
                    || item.life[1..=3] != [60000., 2000., 1500.]
                    || !item.models.iter().any(|(phase, model)| {
                        *phase == 1 && model.path == "item/mine/item01_abyss.1s"
                    })
                    || !item
                        .affect
                        .as_ref()
                        .is_some_and(|(model, _)| model.path == "item/mine/fired02_abyss.1s")
            }))
    {
        return Err("abyss_I02 did not assemble the seven authored hidden mines".into());
    }
    // Read the route kernel buffer populated by bootstrap, including its final gate switch.
    let route_io = host
        .simulation_read(boot.session, 3, 5, 0, 120, 5)
        .map_err(|e| e.to_string())?;
    let route = &summary["route"];
    if route_io[0] != route["firstSection"].as_f64().unwrap_or(-1.)
        || route_io[1] != route["lastSection"].as_f64().unwrap_or(-1.)
        || route_io[2] != f64::from(laps)
        || route_io[4] != 1.
    {
        track.issue(
            "checkpoint",
            "route kernel lost start, finish, lap target, or final gate",
        );
    }
    scan_textures(client, &boot.track_variant, &directories, track)?;
    let sky_path = format!("{root}/{}", RaceWorldLook::SKYDOME_NAME);
    if let Some(bytes) = client.find(&sky_path)? {
        let sky = ResourceAsset::new("scene", &bytes).map_err(|e| e.to_string())?;
        let sky = RaceWorldLook::skydome_variant(&sky).map_err(|e| e.to_string())?;
        track.references.insert(sky_path);
        scan_textures(client, &sky, &directories, track)?;
    }
    let mut event_plan =
        RaceTrackEventPlan::from_admission(&boot.admitted_events).map_err(|e| e.to_string())?;
    let mut missing_event_templates = BTreeSet::new();
    for path in event_plan.paths() {
        if let Some(file) = client.find_exact(path)? {
            track.references.insert(path.to_owned());
            let event = ResourceAsset::new("track", &file.bytes).map_err(|e| e.to_string())?;
            scan_textures(client, &event, &[TRACK_EVENT_TEXTURE_ROOT.into()], track)?;
        } else {
            missing_event_templates.insert(path.clone());
            track.issue("optional event template absent", path);
        }
    }
    event_plan.omit_missing_templates(&missing_event_templates);
    for model in boot.map_items.iter().flat_map(|item| {
        item.models
            .iter()
            .map(|(_, model)| model)
            .chain(item.affect.iter().map(|(model, _)| model))
    }) {
        track.references.insert(model.path.clone());
        let model_root = model
            .path
            .rsplit_once('/')
            .ok_or("invalid map item model path")?
            .0;
        scan_textures(
            client,
            &model.asset,
            &[model_root.into(), "item/common".into()],
            track,
        )?;
    }
    let model = read
        .path
        .rsplit('/')
        .next()
        .ok_or("missing track model name")?;
    match RaceEnvironmentPlan::from_track(
        &boot.track_variant,
        model,
        config.as_ref(),
        read.absence_authoritative,
        &boot.section_surfaces,
    ) {
        Ok(environment) => {
            for (kind, enabled) in [
                ("rain", environment.rain),
                ("snow", environment.snow),
                ("lens", environment.lens.is_some()),
                ("shake", environment.shake),
                ("wave", environment.wave),
            ] {
                if enabled {
                    track.types.insert(format!("environment {kind}"));
                }
            }
            for image in environment.images() {
                let path = image.path(boot.modern_layout);
                track.references.insert(path.into());
                if let Some(file) = client.find_exact(path)? {
                    if let Err(error) = image.validate_source(
                        boot.modern_layout,
                        file.source_kind,
                        &file.source_name,
                        &file.container,
                        file.authoritative,
                    ) {
                        track.issue("environment", format!("{path}: {error}"));
                    }
                }
            }
            if let Some(sound) = environment
                .lightning_sound
                .as_ref()
                .filter(|name| !name.is_empty())
            {
                track.issue(
                    "environment audio",
                    format!("lightning sound declared without a playback request: {sound}"),
                );
            }
            let plan = RaceCourseAudioPlan::from_admission_with_effects(
                &boot.admitted_events,
                environment.rain,
                |index| event_plan.has_effect(index),
            )
            .and_then(|plan| {
                plan.with_placements(
                    &boot.course_sounds,
                    environment.rain_volume,
                    environment.rain_on_start,
                )
            })
            .map_err(|e| e.to_string())?;
            for request in plan.sounds() {
                match request.resolve(|path| client.find_exact(path))? {
                    Some((path, _)) => {
                        track.references.insert(path);
                    }
                    None => track.issue("course audio", &request.filename),
                }
            }
        }
        Err(error) => track.issue("environment", error),
    }
    scan_audio(
        client,
        id.split(':').next().unwrap_or(id),
        audio_paths,
        &boot.road_sounds,
        track,
    )?;
    let mut session = NativeSession::new(
        host,
        boot.session,
        boot.race,
        boot.laps,
        boot.spawn_position,
        boot.track_scene,
        boot.track_scene_nodes,
        boot.has_dynamic_track,
        boot.road_sounds,
    );
    session.begin()?;
    let start = session.advance(16.0, &[])?;
    if !start.position.iter().all(|v| v.is_finite()) || start.lap != 1 {
        track.issue("start", "first frame has invalid position or lap");
    }
    session.end();
    Ok(())
}

fn scan_audio(
    client: &mut Client<'_>,
    id: &str,
    entries: &[String],
    road_sounds: &[Option<String>],
    track: &mut Track,
) -> Result<(), String> {
    let mut issues = Vec::new();
    let metadata = audio::load_track_metadata(client, id, &mut issues);
    for issue in issues {
        track.issue("audio metadata", issue);
    }
    let paths = resolve_audio_paths(entries, id, &metadata);
    if paths.bgm_candidates.is_empty() {
        track.issue("bgm", "no audio candidate for the authored track theme");
    }
    for path in paths.bgm_candidates {
        client.find(&path)?;
        track.references.insert(path);
    }
    let sound_names: BTreeSet<_> = road_sounds.iter().flatten().collect();
    if !sound_names.is_empty() {
        let config = paths
            .road_config
            .as_deref()
            .map(|path| client.find(path))
            .transpose()?
            .flatten();
        let sound_paths = if let Some(bytes) = config {
            audio::resolve_road_sound_paths(entries, &audio::parse_road_sound_config(&bytes)?)
        } else {
            BTreeMap::new()
        };
        for sound in sound_names {
            if let Some(path) = sound_paths.get(sound) {
                client.find(path)?;
                track.references.insert(path.clone());
            } else {
                track.issue("road audio", sound);
            }
        }
    }
    Ok(())
}

fn scan_textures(
    client: &mut Client<'_>,
    asset: &ResourceAsset,
    directories: &[String],
    track: &mut Track,
) -> Result<(), String> {
    let manifest: Value =
        serde_json::from_str(&asset.scene_requirements().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let names: BTreeSet<_> = rows(&manifest["textures"])
        .iter()
        .map(|row| name(&row["name"]))
        .filter(|name| !name.is_empty())
        .collect();
    for texture in names {
        let explicit = directories != [TRACK_EVENT_TEXTURE_ROOT]
            || canonical(texture)
                .rsplit_once('/')
                .is_some_and(|(dir, _)| dir == TRACK_EVENT_TEXTURE_ROOT);
        let candidates =
            crate::host::textures::scene_texture_candidates(texture, directories, explicit);
        match client.find_first(&candidates)? {
            Some((path, _)) => {
                track.references.insert(path);
            }
            None => track.issue("texture", texture),
        }
    }
    Ok(())
}

pub(super) fn canonical(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

#[test]
fn track_sweep_lap_crossing_needs_a_connected_finish_gate() {
    use serde_json::json;

    let edge = |section| {
        json!({
            "section": section,
            "gate": {"triangles": [[[0, 0, 0], [1, 0, 0], [0, 0, 1]], [[1, 0, 0], [1, 0, 1], [0, 0, 1]]]},
        })
    };
    let mut route = json!({
        "firstSection": 0,
        "lastSection": 1,
        "sections": [
            {"frames": [{}], "outgoing": [edge(1)]},
            {"frames": [{}], "outgoing": [edge(0)]},
        ],
    });
    assert!(check_route(&route).is_ok());
    route["sections"][1]["outgoing"] = json!([]);
    assert!(check_route(&route)
        .unwrap_err()
        .contains("finish crossing=false"));
}

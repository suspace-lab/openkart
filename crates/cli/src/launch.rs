//! Resolve and admit a single request for preview, sharing, or execution.
mod assembly;
pub(crate) mod story_menu;

use super::{
    active_config_path, config, ensure_supported_mode, no_client_error, params, preflight, profile,
    room, session, write_summary, DesktopOptions, Profile, Race, RaceMode, RaceOptions, RacePack,
    RecordMode, ResolvedConfig, RunArgs, Vsync,
};
pub(super) use assembly::race_share;
use assembly::{add_local_player, load_race};
use config::{ensure_supported_ghost, Antialiasing};
use openkart_runtime::AntialiasingMode;
use std::path::Path;

pub(super) fn desktop_options(
    request: &config::RunRequest,
    antialiasing: Antialiasing,
) -> Result<DesktopOptions, String> {
    let controls = request.controls.active_bindings()?;
    let antialiasing = match antialiasing {
        Antialiasing::Off => AntialiasingMode::Off,
        Antialiasing::Fxaa => AntialiasingMode::Fxaa,
        Antialiasing::Smaa => AntialiasingMode::Smaa,
    };
    Ok(DesktopOptions {
        width: request.video.width,
        height: request.video.height,
        fullscreen: request.video.fullscreen,
        fps_limit: None,
        antialiasing,
        boost_blur: request.video.boost_blur,
        adaptive_fov: request.video.adaptive_fov,
        z7_head_effect: request.video.z7_head_effect,
        stress_mirror: request.video.stress_mirror,
        display_filter: request.video.display_filter,
        controls,
        audio: request.audio.clone(),
    })
}

pub(super) fn run_race(
    config_flag: Option<&Path>,
    args: RunArgs,
    remember: bool,
) -> Result<(), String> {
    launch_race(config_flag, args, Default::default(), None, remember)?
        .map_or(Ok(()), |r| r.written)
}

impl config::RunRequest {
    pub(super) fn admit(
        &mut self,
        args: &mut RunArgs,
        room_mode: Option<RaceMode>,
    ) -> Result<(), String> {
        if args.story.is_some() {
            self.mode = RaceMode::TimeAttack;
            self.ghost = openkart_runtime::GhostMode::Off;
            args.records = Some(RecordMode::Off);
        }
        self.mode = match room_mode {
            Some(mode) => mode,
            None => ensure_supported_mode(self.mode)?,
        };
        if args.local_player && self.mode != preflight::LOCAL_MODE {
            return Err(format!(
                "--local-player requires --mode {} (resolved {}). Both drivers use one loadout.",
                preflight::LOCAL_MODE.as_str(),
                self.mode.as_str()
            ));
        }
        ensure_supported_ghost(&self.ghost)
    }

    pub(super) fn options(&self, args: &RunArgs) -> RaceOptions {
        RaceOptions {
            laps: self.laps.unwrap_or(1),
            speed: self.speed.unwrap_or(openkart_runtime::SpeedGrade::Standard),
            era: args.era.unwrap_or(openkart_runtime::Era::Auto),
            mode: self.mode,
            ghost: self.ghost.clone(),
        }
    }
}

pub(super) fn records_policy(
    args: &RunArgs,
    ghost: &openkart_runtime::GhostMode,
) -> Result<openkart_runtime::Records, String> {
    use openkart_runtime::{GhostMode, Records};
    let off = args.records == Some(RecordMode::Off);
    let script = args.headless || args.screenshot.is_some();
    let enabled = !off && (!script || args.records == Some(RecordMode::Local));
    if !enabled && matches!(ghost, GhostMode::Best) {
        return Err("--ghost best requires --records local".into());
    }
    Ok(if !enabled || matches!(ghost, GhostMode::Path(_)) {
        Records::Disabled
    } else if script || args.local_player {
        Records::ReadOnly(args.records_dir.clone())
    } else {
        Records::ReadWrite(args.records_dir.clone())
    })
}

const DEFAULT_TICKS: u32 = 300;

pub(super) enum Preflight {
    Run,
    Share,
}

fn validate_capture(args: &RunArgs) -> Result<(), String> {
    if let Some(path) = &args.screenshot {
        match std::fs::symlink_metadata(path) {
            Ok(_) => return Err("--screenshot target already exists".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        if !path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .is_dir()
        {
            return Err("--screenshot requires an existing parent directory".into());
        }
    }
    Ok(())
}

pub(super) fn launch_race(
    config_flag: Option<&Path>,
    mut args: RunArgs,
    outputs: openkart_runtime::session::Outputs,
    preflight: Option<Preflight>,
    remember: bool,
) -> Result<Option<session::Receipt>, String> {
    let explicit = preflight::Explicit::from(&args);
    let mut yaml = None;
    let mut resolved = if args.one_shot {
        #[cfg(feature = "capture")]
        if args.fixture_capture.is_some() {
            return Err("--one-shot cannot capture fixtures".into());
        }
        if args.records.is_some_and(|r| r != RecordMode::Off)
            || args.ghost.as_deref().is_some_and(|g| g != "off")
        {
            return Err("--one-shot requires records and ghosts off".into());
        }
        args.records = Some(RecordMode::Off);
        args.ghost = Some("off".into());
        ResolvedConfig::from_file(Path::new(""), None)?
    } else {
        let path = active_config_path(config_flag)?;
        if matches!(preflight, Some(Preflight::Run)) {
            let text = config::config_text(&path)?;
            let file = text
                .as_deref()
                .map(|s| config::ConfigFile::parse(s, &path))
                .transpose()?;
            yaml = text
                .as_deref()
                .map(serde_yaml::from_str)
                .transpose()
                .map_err(|e| e.to_string())?;
            ResolvedConfig::from_file(&path, file.as_ref())?
        } else {
            ResolvedConfig::load(&path)?
        }
    };
    if args.client.is_none() && args.content.is_none() {
        args.content = resolved.content.clone();
    }
    if args.ticks == Some(0) {
        return Err("--ticks must be positive".into());
    }
    let check = preflight.is_some();
    let room_rules = if args.connect.is_some() {
        #[cfg(feature = "capture")]
        if args.fixture_capture.is_some() {
            return Err("Invitations cannot use capture fixtures".into());
        }
        if check
            || outputs.remote.is_some()
            || outputs.hosted.is_some()
            || outputs.observer.is_some()
        {
            return Err("Direct invitations require a native run window".into());
        }
        Some(room::configure(&mut args, &resolved)?)
    } else {
        None
    };
    let headless_requested = args.headless;
    if let Some(path) = &args.record {
        if matches!(preflight, Some(Preflight::Share)) {
            return Err("--record requires a live race".into());
        }
        // Check without creating files. Export still uses exclusive creation at finish.
        match path.symlink_metadata() {
            Ok(_) => return Err("--record target already exists; choose a new file".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot inspect --record target: {e}")),
        }
    }
    #[cfg(feature = "capture")]
    if let Some(path) = args.fixture_capture.clone() {
        if check || outputs.observer.is_some() || outputs.preview.is_some() {
            return Err("capture fixtures require a standalone run".into());
        }
        args.screenshot = Some(path);
        args.records = Some(RecordMode::Off);
    }
    validate_capture(&args)?;
    if args.ticks.is_some() && !headless_requested {
        return Err("--ticks requires --headless".into());
    }

    let profile = if let Some((_, rules, _)) = &room_rules {
        // Only the room supplies equipment. Keep local profiles and stored
        // loadouts out of both the renderer and the network worker.
        resolved.loadout = None;
        rules.equipment().map(|equipment| Profile {
            equipment,
            ..Profile::default()
        })
    } else {
        Profile::prepare(&mut args, &mut resolved)?
    };
    let mut request = args.request(&resolved)?;
    let mut story_store = None;
    let mut race_selection = None;
    let memory = if remember {
        let rider = if args.no_profile {
            None
        } else {
            args.profile.as_deref().or(resolved.profile.as_deref())
        };
        Some(crate::progress::directory(
            &resolved.config_path,
            rider,
            request
                .client
                .as_deref()
                .ok_or(crate::player_text("need_data"))?,
        )?)
    } else {
        None
    };
    if let Some(id) = &args.story {
        let checked = config::required_client(request.client.as_deref())?;
        let data = checked.as_path();
        if let Some(query) = id.strip_prefix("list:") {
            let (chapter, step) = query
                .split_once(':')
                .map_or((query, None), |(c, s)| (c, Some(s)));
            let mut menu = openkart_runtime::story::list(data, request.region, Some(chapter))?;
            if let Some(step) = step {
                menu.retain(|r| r["id"] == step);
                if menu.is_empty() {
                    return Err(format!(
                        "unknown story step; use --story list:{chapter} to list IDs"
                    ));
                }
            }
            write_summary(std::io::stdout().lock(), &menu)?;
            return Ok(None);
        }
        if id == "audit" {
            let audit = openkart_runtime::story::audit(data, request.region)?;
            write_summary(std::io::stdout().lock(), &audit)?;
            return Ok(None);
        }
        let interactive = matches!(id.as_str(), "play" | "resume");
        let mut chosen = id.clone();
        let live = !check
            && !args.headless
            && args.screenshot.is_none()
            && args.records != Some(RecordMode::Off)
            && outputs.observer.is_none()
            && outputs.remote.is_none()
            && outputs.hosted.is_none()
            && outputs.preview.is_none();
        if live && (interactive || id.contains(':')) {
            let rider = if args.no_profile {
                None
            } else {
                args.profile.as_deref().or(resolved.profile.as_deref())
            };
            story_store = Some(crate::progress::Store::new(
                &resolved.config_path,
                rider,
                data,
            )?);
        }
        if interactive {
            let saved = story_store
                .as_ref()
                .map(crate::progress::Store::story)
                .transpose()?
                .unwrap_or_default();
            if id == "resume" {
                chosen = saved.last.ok_or(crate::player_text("no_story"))?;
            } else {
                let Some(selection) = story_menu::Browser::default().choose(&saved, |ch| {
                    openkart_runtime::story::list(data, request.region, ch)
                })?
                else {
                    return Ok(None);
                };
                chosen = selection;
            }
        }
        let id = &chosen;
        args.story = Some(chosen.clone());
        if id != "sweep" && !id.contains(':') {
            let rows = openkart_runtime::story::list(
                request.client.as_deref().ok_or_else(no_client_error)?,
                request.region,
                (id != "list").then_some(id),
            )?;
            write_summary(std::io::stdout().lock(), &rows)?;
            return Ok(None);
        }
        if interactive && !check {
            eprintln!("{}", params::story_command(std::env::args_os(), data, id));
        }
        if check {
            return Err("story sessions cannot be shared as time trials".into());
        }
    }
    request.admit(
        &mut args,
        room_rules.as_ref().map(|(rules, _, _)| rules.mode()),
    )?;
    if outputs.remote.is_some() {
        args.records.get_or_insert(RecordMode::Off);
    }
    // Validate the requested mode before switching to CPU-only initialization.
    let launch_records = records_policy(&args, &request.ghost)?;
    let records = if check {
        openkart_runtime::Records::Disabled
    } else {
        launch_records.clone()
    };
    args.headless |= check;
    if let openkart_runtime::GhostMode::Path(path) = &request.ghost {
        openkart_runtime::host::ghost::GhostPlayback::from_file(path)?;
    }
    let antialiasing = request.video.antialiasing.ensure_supported()?;
    request.audio.ensure_supported()?;
    let client = args
        .content
        .clone()
        .or_else(|| request.client.clone())
        .ok_or_else(no_client_error)?;
    let profile = profile.as_ref();
    let prepared = params::prepare(&resolved, &client, &mut request, &mut args, profile)?;
    if args.story.as_deref() == Some("sweep") {
        if !args.headless || outputs.observer.is_some() {
            return Err("story sweep requires headless mode without observers".into());
        }
        let params::Prepared::Data(mut active) = prepared else {
            return Err("Missing story catalog".into());
        };
        for line in std::io::stdin().lines() {
            let id = line.map_err(|e| e.to_string())?;
            if id.is_empty() {
                continue;
            }
            args.story = Some(id.clone());
            let (pack, catalog) = match active.take() {
                Some(pair) => pair,
                None => RacePack::discover(&client, request.region, &mut |_| {})?,
            };
            let result = match load_race(
                params::Prepared::Data(Some((pack.for_story_sweep(), catalog.clone()))),
                &request,
                &resolved,
                &args,
                profile,
                openkart_runtime::Records::Disabled,
            ) {
                Ok((race, _, _)) => {
                    let (pack, result) = race.probe_story(args.ticks.unwrap_or(DEFAULT_TICKS));
                    active = Some((pack, catalog));
                    result
                }
                Err(e) => Err(e),
            };
            let row = match result {
                Ok(summary) => serde_json::json!({"mission":id,"run":summary}),
                Err(e) => serde_json::json!({"mission":id,"error":e}),
            };
            write_summary(std::io::stdout().lock(), &row)?;
        }
        return Ok(None);
    }
    let vsync = args.vsync != Some(Vsync::Off);
    let fps_limit = args.fps_limit.and_then(super::FpsLimit::rate);
    // Resolve exactly once before opening a window, keeping the pack for mounting.
    let load = || load_race(prepared, &request, &resolved, &args, profile, records);
    let summary = if args.headless {
        let sources = matches!(preflight, Some(Preflight::Run))
            .then(|| preflight::sources(&args, yaml.as_ref(), profile, explicit));
        let (mut race, mut share, selected_parts) = load()?;
        if let Some(preflight) = preflight {
            if matches!(preflight, Preflight::Share) {
                race.into_headless_session()?;
                println!("{}", share.token()?);
                return Ok(None);
            }
            // Use the same driver admission as desktop launch, including static grid checks.
            if !headless_requested {
                request.controls.active_bindings()?;
            }
            add_local_player(&mut race, &args)?;
            let reason = race.ineligible_reason().map(str::to_owned);
            race.into_headless_session()?;
            share.profile.nickname = profile::profile_nickname(args.nickname.as_deref())?;
            let report = serde_json::json!({
                "race": share,
                "dryRun": true,
                "sources": sources,
                "selectedParts": selected_parts,
                "scope": preflight::scope(&args,&share,&request.ghost,&launch_records),
                "records": "off",
                "officialPb": reason.is_none(),
                "pbDisabledReason": reason,
                "effectiveEra": openkart_runtime::SpeedGrade::parse(&share.speed)?.driving_era(share.era),
                "desktopVerified": false,
                "execution": {
                    "headless": headless_requested,
                    "ticks": headless_requested.then_some(args.ticks.unwrap_or(DEFAULT_TICKS)),
                    "localPlayer": args.local_player,
                    "recordRequested": args.record.is_some(),
                    "desktop": (!headless_requested).then(|| serde_json::json!({
                        "width": request.video.width,
                        "height": request.video.height,
                        "fullscreen": request.video.fullscreen,
                        "vsync": vsync,
                        "fpsLimit": fps_limit,
                        "controls": request.controls.active,
                    })),
                }
            });
            write_summary(std::io::stdout().lock(), &report)?;
            return Ok(None);
        }
        race.run_headless_observed(args.ticks.unwrap_or(DEFAULT_TICKS), outputs.observer)?
    } else {
        let mut options = desktop_options(&request, antialiasing)?;
        options.fps_limit = fps_limit;
        let screenshot = args.screenshot.clone();
        let (mut race, share, _) = load()?;
        if remember {
            let mut last = crate::progress::Selection::from(&share);
            last.ghost = args.ghost.as_deref().and_then(|value| match value {
                "best" => Some(true),
                "off" => Some(false),
                _ => None,
            });
            last.gear = args.menu_equipment.clone().unwrap_or_default();
            race_selection = Some(last);
        }
        #[cfg(feature = "capture")]
        if args.fixture_capture.is_some() {
            race.enable_capture_fixture();
        }
        race.record_to(args.record.clone());
        add_local_player(&mut race, &args)?;
        if let Some((rules, _, source)) = room_rules {
            room::attach(
                &mut race,
                &args,
                source.unwrap_or_else(|| openkart_direct::room::Source::legacy(client)),
                &share.track,
                rules,
            )?;
        } else if args.story.is_none() {
            race.set_share_command(args.share_command(&share)?);
        }
        match screenshot {
            #[cfg(feature = "capture")]
            Some(path) if args.fixture_offscreen => race.run_offscreen_fixture(options, path)?,
            screenshot => Race::run_desktop_observed_with_vsync(
                options,
                screenshot,
                move |_| Ok(race),
                outputs,
                vsync,
            )?,
        }
    };
    if let (Some(dir), Some(selection)) = (memory, race_selection) {
        if let Err(error) = selection.save(&dir) {
            eprintln!("{}: {error}", crate::player_text("remember_error"));
        }
    }
    if let Some(report) = &summary.story {
        record_story(story_store.as_ref(), report);
        if let Some(line) = story_result_line(report, summary.elapsed_ms) {
            eprintln!("{line}");
        }
    }
    Ok(Some(session::Receipt {
        outcome: summary.outcome,
        written: write_summary(std::io::stdout().lock(), &summary),
    }))
}

fn record_story(
    directory: Option<&crate::progress::Store>,
    report: &openkart_runtime::story::Report,
) {
    if let Some(dir) = directory {
        if let Err(error) = dir.record(&report.mission, report.passed == Some(true)) {
            eprintln!("{}: {error}", crate::player_text("save_error"));
        }
    }
}

fn story_result_line(report: &openkart_runtime::story::Report, elapsed_ms: u32) -> Option<String> {
    let status = if report.passed? { "Passed" } else { "Failed" };
    // The race clock can freeze at the line before the mission is decided.
    let decision_ms = report.finish_ms.unwrap_or(elapsed_ms);
    Some(format!("{status} · {decision_ms} ms"))
}

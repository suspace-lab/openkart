//! Content commands bypass ambient player profiles, records and legacy discovery.
use super::*;
use openkart_content::{Collection, Kind};

pub(super) fn list(
    root: &Path,
    kind: &ListKind,
    region: Region,
) -> Result<Vec<AssetEntry>, String> {
    let kind = match kind {
        ListKind::Tracks(_) => Kind::Track,
        ListKind::Karts(_) => Kind::Kart,
        ListKind::Characters(_) => Kind::Character,
        ListKind::Equipment { .. } => return Err("unsupported_feature: content equipment".into()),
    };
    let locale = match region {
        Region::Cn => "zh-CN",
        Region::Tw => "zh-TW",
        Region::Kr => "ko-KR",
        _ => "en",
    };
    let source = Collection::open(root).map_err(|e| e.to_string())?;
    Ok(source
        .catalog()
        .list(kind, locale)
        .into_iter()
        .map(|entry| AssetEntry {
            id: entry.id.into(),
            name: Some(entry.name.into()),
            aliases: vec![],
        })
        .collect())
}

pub(super) fn launch(
    root: &Path,
    mut args: RunArgs,
    preflight: Option<Preflight>,
) -> Result<Option<session::Receipt>, String> {
    let (track, kart, character, laps) = (
        args.track.take(),
        args.kart.take(),
        args.character.take(),
        args.laps.take(),
    );
    if laps.is_some_and(|n| !(1..=99).contains(&n)) {
        return Err("--content requires 1–99 laps".into());
    }
    let check = match preflight {
        Some(Preflight::Summary) => true,
        Some(_) => return Err("unsupported_feature: content supports plain check only".into()),
        None => false,
    };
    let desktop = !check && !args.headless;
    let local_player = std::mem::take(&mut args.local_player);
    if local_player && !desktop {
        return Err("--local-player requires a desktop time trial".into());
    }
    let connection = if let Some(addr) = args.connect.take() {
        if !desktop
            || local_player
            || laps.is_some()
            || args.rules.is_some()
            || track.is_none()
            || kart.is_none()
            || character.is_none()
            || args.screenshot.is_some()
        {
            return Err(
                "Content rooms require explicit selectors, authored laps and one desktop window"
                    .into(),
            );
        }
        Some((
            addr,
            args.invite.take().ok_or("missing invitation")?,
            args.pin.take().ok_or("missing server fingerprint")?,
        ))
    } else {
        None
    };
    let mut options = DesktopOptions::new(1280, 720);
    let mut screenshot = None;
    let vsync = !desktop || args.vsync.take() != Some(Vsync::Off);
    if desktop {
        validate_capture(&args)?;
        if args.ticks.is_some() {
            return Err("--ticks requires --headless".into());
        }
        screenshot = args.screenshot.take();
        options.width = args.width.take().unwrap_or(options.width);
        options.height = args.height.take().unwrap_or(options.height);
        options.fullscreen = std::mem::take(&mut args.fullscreen);
        args.windowed = false;
    }
    let mut ticks = 300;
    if !check {
        args.headless = false;
        ticks = args.ticks.take().unwrap_or(300);
        if ticks == 0 {
            return Err("--ticks must be positive".into());
        }
        if args.speed.take().is_some_and(|s| s != "standard")
            || args.mode.take().is_some_and(|s| s != "time-attack")
            || args
                .era
                .take()
                .is_some_and(|e| e != openkart_runtime::Era::Auto)
            || args.records.take().is_some_and(|r| r != RecordMode::Off)
            || args.ghost.take().is_some_and(|g| g != "off")
        {
            return Err("unsupported_feature: --content requires standard speed, time-attack, auto era, records off and ghost off".into());
        }
    }
    // Any new legacy option stays unavailable until explicitly supported here.
    if args != RunArgs::default() {
        return Err("unsupported_feature: incompatible options for --content".into());
    }
    if let Some((addr, file, pin)) = &connection {
        openkart_direct::room::prepare_reconnect(addr, file, pin)?;
    }
    let source = Collection::open(root).map_err(|e| e.to_string())?;
    let mut race = Race::prepare_content(
        &source,
        track.as_deref(),
        kart.as_deref(),
        character.as_deref(),
        laps,
    )?;
    if check {
        let ([track, kart, character], laps) = race.check_content()?;
        println!("track={track} kart={kart} character={character} laps={laps} records=off");
        return Ok(None);
    }
    if let Some((addr, file, pin)) = connection {
        room::attach_content(&mut race, root, &addr, &file, &pin)?;
    }
    if local_player {
        race.add_local_driver(openkart_runtime::ControlBindings::numeric_keypad())
            .map_err(|e| format!("--local-player requires two usable starting slots: {e}"))?;
    }
    let summary = if desktop {
        race.with_content_scene(&source)?
            .run_desktop_with_vsync(options, screenshot, vsync)?
    } else {
        race.run_headless(ticks)?
    };
    Ok(Some(session::Receipt {
        outcome: summary.outcome,
        written: write_summary(std::io::stdout().lock(), &summary),
    }))
}

#[cfg(test)]
#[test]
fn content_validate_is_offline_and_requires_a_directory() {
    use clap::Parser;
    assert!(Cli::try_parse_from(["openkart", "content", "validate"]).is_err());
    let cli = Cli::try_parse_from([
        "openkart", "--config", "ignored", "content", "validate", "tree",
    ])
    .unwrap();
    assert!(cli.validate().is_err());
}

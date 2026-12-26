//! Adapt static catalogs and numerical data to the player race loader.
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
        ListKind::Equipment { .. } => return Err("Missing equipment catalog".into()),
    };
    let source = Collection::open(root).map_err(|e| e.to_string())?;
    Ok(entries(&source, kind, region))
}

pub(super) fn entries(source: &Collection, kind: Kind, region: Region) -> Vec<AssetEntry> {
    let locale = match region {
        Region::Cn => "zh-CN",
        Region::Tw => "zh-TW",
        Region::Kr => "ko-KR",
        _ => "en",
    };
    source
        .catalog()
        .list(kind, locale)
        .into_iter()
        .map(|entry| AssetEntry {
            id: entry.id.into(),
            name: Some(entry.name.into()),
            aliases: vec![],
        })
        .collect()
}

fn selection(message: String) -> openkart_content::Error {
    openkart_content::Error {
        code: "invalid_selection",
        field: "--input".into(),
        message,
    }
}
fn missing(message: &str) -> openkart_content::Error {
    openkart_content::Error {
        code: "missing_capability",
        field: "profile".into(),
        message: message.into(),
    }
}

pub(super) fn load(
    source: &Collection,
    request: &config::RunRequest,
    resolved: &ResolvedConfig,
    args: &RunArgs,
    profile: Profile,
    per_race: RaceEquipmentSelection,
    mode: RaceMode,
    records: openkart_runtime::Records,
) -> Result<(Race, Share), openkart_content::Error> {
    let speed = request
        .speed
        .unwrap_or(openkart_runtime::SpeedGrade::Standard);
    let era = args.era.unwrap_or(openkart_runtime::Era::Auto);
    if args.parts.is_some() || args.level.is_some() {
        return Err(missing("Missing kart tuning catalog for parts or level"));
    }
    if args.p872_stock.is_some() || (profile.stock_exceed && !args.no_inherited_performance) {
        return Err(missing("Missing stock parameter table for override"));
    }
    #[cfg(feature = "capture-fixtures")]
    if args.fixture_capture.is_some() {
        return Err(missing("Capture fixture requires animated actor graphs"));
    }
    let options = RaceOptions {
        laps: request.laps.unwrap_or(1),
        speed,
        era,
        mode,
        ghost: request.ghost.clone(),
    };
    let mut race = Race::prepare_static_checked(
        source,
        request.track.as_deref(),
        request.kart.as_deref(),
        request.character.as_deref(),
        request.laps,
        options,
        records,
    )?;
    race.set_nickname(args.nickname.as_deref().unwrap_or_default())
        .map_err(selection)?;
    if args.connect.is_none() {
        race.check_content().map_err(selection)?;
    }
    let (ids, laps) = race.selection();
    let [track, kart, character] = ids.clone();
    let equipment = race_loadout(resolved, args, &kart, &profile, per_race).map_err(selection)?;
    if equipment != RaceEquipmentSelection::default() || args.rider_color.is_some() {
        return Err(missing(
            "Missing equipment catalog or paint palette for requested loadout",
        ));
    }
    let share = Share {
        track,
        laps: laps.try_into().map_err(|_| selection("zero laps".into()))?,
        region: request.region,
        speed: speed.as_str().into(),
        era,
        mode: mode.as_str().into(),
        profile: Profile {
            kart: Some(kart),
            character: Some(character),
            ..Default::default()
        },
    };
    let race = if args.headless {
        race
    } else {
        race.bind_scene(source)?
    };
    Ok((race, share))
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

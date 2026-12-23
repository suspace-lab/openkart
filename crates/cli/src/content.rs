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

pub(super) fn load(
    root: &Path,
    request: &config::RunRequest,
    resolved: &ResolvedConfig,
    args: &RunArgs,
    profile: Profile,
    per_race: RaceEquipmentSelection,
    mode: RaceMode,
    records: openkart_runtime::Records,
) -> Result<(Race, Share), String> {
    let source = Collection::open(root).map_err(|e| e.to_string())?;
    let speed = request
        .speed
        .unwrap_or(openkart_runtime::SpeedGrade::Standard);
    let era = args.era.unwrap_or(openkart_runtime::Era::Auto);
    if args.p872_stock.is_some() || profile.stock_exceed {
        return Err("Missing stock parameter table for override".into());
    }
    #[cfg(feature = "capture-fixtures")]
    if args.fixture_capture.is_some() {
        return Err("Capture fixture requires animated actor graphs".into());
    }
    let options = RaceOptions {
        laps: request.laps.unwrap_or(1),
        speed,
        era,
        mode,
        ghost: request.ghost.clone(),
    };
    let race = Race::prepare_static(
        &source,
        request.track.as_deref(),
        request.kart.as_deref(),
        request.character.as_deref(),
        request.laps,
        options,
        records,
    )?;
    if args.connect.is_none() {
        race.check_content()?;
    }
    let (ids, laps) = race.selection();
    let [track, kart, character] = ids.clone();
    let equipment = race_loadout(resolved, args, &kart, &profile, per_race)?;
    if equipment != RaceEquipmentSelection::default() || args.rider_color.is_some() {
        return Err("Missing equipment catalog or paint palette for requested loadout".into());
    }
    let share = Share {
        track,
        laps: laps.try_into().map_err(|_| "zero laps")?,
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
        race.with_content_scene(&source)?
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

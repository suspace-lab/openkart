//! Assemble drivers, race and portable selection from the prepared pack.
use crate::{
    config, content, kart_row, machine, matching_kart_rows, no_client_error, params, race_loadout,
    select_asset, select_kart_row, select_required, selection, AssetKind, EquipmentItem,
    KartChoice, Profile, Race, RaceEquipmentSelection, RaceOptions, RacePack, Region,
    ResolvedConfig, RunArgs, Share,
};

pub(super) fn add_local_player(race: &mut Race, args: &RunArgs) -> Result<(), String> {
    if args.local_player {
        race.add_local_driver(openkart_runtime::ControlBindings::numeric_keypad())
            .map_err(|e| format!("--local-player: {e}"))?;
    }
    Ok(())
}

pub(super) fn load_race(
    prepared: params::Prepared,
    request: &config::RunRequest,
    resolved: &ResolvedConfig,
    args: &RunArgs,
    profile: Option<&Profile>,
    records: openkart_runtime::Records,
) -> Result<(Race, Share, Option<serde_json::Value>), String> {
    let mut per_race = selection::per_race(args)?;
    let empty = Profile::default();
    let player = profile.unwrap_or(&empty);
    let progress = &mut |_: &str| {};
    let prepared = match prepared {
        params::Prepared::Data(pack) => pack,
        params::Prepared::Collection(source) => {
            return content::load(&source, request, resolved, args, player, per_race, records)
                .map(|(race, share)| (race, share, None))
                .map_err(|e| e.to_string());
        }
    };
    let client = request.client.as_deref().ok_or_else(no_client_error)?;
    let (mut pack, catalog) = match prepared {
        Some(pair) => pair,
        None => {
            let selectors = params::config_selectors(request, args, resolved, profile);
            RacePack::discover_for_race(client, request.region, selectors, progress)
                .map_err(|err| crate::config::pack_error(client, err))?
        }
    };
    let mut mission = args
        .story
        .as_deref()
        .map(|id| pack.story_mission(id))
        .transpose()?;
    let track = match &mission {
        Some(m) => m.resolve_track(&catalog)?,
        None => select_asset(&catalog, AssetKind::Track, request.track.as_deref(), client)?,
    };
    if let Some(m) = &mission {
        if !args.headless {
            eprintln!("{} — {}", m.report.title, m.report.goal);
        }
        selection::apply_mission(args, &mut per_race, m.kart, m.character)?;
    }
    let strict = profile.is_some();
    let choice = KartChoice::resolve(resolved, profile, args, &per_race);
    let kart = match choice.row() {
        Some(id) => catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?,
        _ => select_required(
            &catalog,
            AssetKind::Kart,
            request.kart.as_deref(),
            client,
            strict,
        )?,
    };
    if matches!(choice, KartChoice::Profile(_)) {
        if let Some(model) = &player.kart {
            if catalog.resolve(AssetKind::Kart, model)? != kart {
                return Err("profile kart and equipment.kartItemId disagree".into());
            }
        }
    }
    let single_race_character = per_race.character_id.is_some();
    let single_race_kart = per_race.kart_item_id.is_some();
    // The configured default, a model override and a row override all
    // select the same garage. Fixed missions and shares are self-contained.
    let selected;
    let player =
        if mission.is_none() && profile.is_some() && args.share.is_none() && !args.no_profile {
            let path = args.profile.as_deref().or(resolved.profile.as_deref());
            selected = machine::cars::race_player(
                player,
                path,
                &catalog,
                &kart,
                args.kart.is_some() || single_race_kart,
            )?;
            &selected
        } else {
            player
        };
    let mut equipment = race_loadout(resolved, args, &kart, player, per_race)?;
    if strict
        && args.kart.is_some()
        && !single_race_kart
        && equipment.kart_item_id.is_some_and(|id| {
            catalog
                .resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))
                .as_ref()
                != Ok(&kart)
        })
    {
        equipment.kart_item_id = None;
    }
    let tuning = args.parts.is_some() || args.level.is_some();
    let explicit = tuning || args.flying_pet.is_some();
    let menu_pet = args
        .menu_equipment
        .as_ref()
        .is_some_and(|gear| gear.has_pet());
    let mut selected_parts = None;
    if explicit || menu_pet || (strict && equipment.uses_explicit_build()) {
        let row = match equipment.kart_item_id {
            Some(row) => row,
            None if explicit => {
                select_kart_row(&kart, &matching_kart_rows(&mut pack, &kart)?, None)?
            }
            None => kart_row(&mut pack, &kart)?,
        };
        equipment.kart_item_id = Some(row);
        if tuning {
            let info = pack.tuning(&kart, row)?;
            selected_parts = machine::race_tuning(args, &info, &mut equipment)?;
        }
    }
    let character =
        match selection::character_item(args, player, single_race_character, &mut equipment) {
            Some(item) => catalog.resolve_item(AssetKind::Character, item)?,
            None => select_required(
                &catalog,
                AssetKind::Character,
                request.character.as_deref(),
                client,
                strict,
            )?,
        };
    if let Some(m) = &mut mission {
        m.test_drive = args.story_drive;
        m.test_idle = args.story_idle;
        pack.prepare_story_loadout(m, &kart, &mut equipment)?;
    }
    let share_equipment = equipment.clone();
    let region = pack.effective_region();
    let speed = match &mission {
        Some(m) => m.resolve_speed(&catalog, request.speed)?,
        None => catalog.resolve_speed(request.speed.map(|grade| grade.as_str()))?,
    };
    let laps = mission
        .as_ref()
        .map(|m| m.laps)
        .or(request.laps)
        .unwrap_or_else(|| catalog.default_laps(&track));
    let options = RaceOptions {
        laps,
        speed,
        ..request.options(args)
    };
    let pack = pack.with_records(records);
    let mut race = if args.connect.is_some() {
        Race::load_room_from_pack(
            pack,
            &track,
            &kart,
            &character,
            options.clone(),
            Some(equipment),
            progress,
        )?
    } else if let Some(m) = mission {
        m.load_race(
            pack,
            &kart,
            &character,
            options.clone(),
            equipment,
            args.p872_stock.as_deref(),
            progress,
        )?
    } else {
        Race::load_from_pack(
            pack,
            &track,
            &kart,
            &character,
            options.clone(),
            Some(equipment),
            args.p872_stock.as_deref(),
            progress,
        )?
    };
    if let Some(nickname) = args.nickname.as_deref() {
        race.set_nickname(nickname)?;
    }
    if let Some(warning) = race.physics_warning() {
        eprintln!("openkart: warning: {warning}");
    }
    if let Some(id) = args.rider_color {
        let paint = catalog
            .palette_color(id)
            .ok_or_else(|| format!("rider color {id} is unavailable in this client pack"))?;
        race.set_rider_paint(paint)?;
        race.set_rider_color_id(id)?;
    }
    let share = race_share(
        [track, kart, character],
        region,
        options,
        share_equipment,
        args.rider_color,
    )?;
    Ok((race, share, selected_parts))
}

// Preserve auto so changing the shared speed reselects the era.
pub(crate) fn race_share(
    [track, kart, character]: [String; 3],
    region: Region,
    options: RaceOptions,
    equipment: RaceEquipmentSelection,
    rider_color: Option<u32>,
) -> Result<Share, String> {
    Ok(Share {
        profile: Profile {
            kart: Some(kart),
            character: Some(character),
            rider_color,
            equipment,
            ..Default::default()
        },
        region,
        track,
        laps: options.laps.try_into().map_err(|_| "zero laps")?,
        speed: options.speed.as_str().into(),
        era: options.era,
        mode: options.mode.as_str().into(),
    })
}

use super::launch::records_policy;
use super::*;
use clap::Parser;

fn parse(argv: &[&str]) -> Cli {
    Cli::try_parse_from(argv).unwrap()
}

#[test]
fn explicit_equipment_requires_a_unique_row_and_profiles_prefer_a_matching_registration() {
    assert_eq!(select_kart_row("kart", &[54], None), Ok(54));
    assert!(select_kart_row("kart", &[], None)
        .unwrap_err()
        .contains("no equipment row"));
    let error = select_kart_row("kart", &[54, 89], None).unwrap_err();
    assert!(error.contains("--kart-item-id") && error.contains("[54, 89]"));
    assert_eq!(select_kart_row("kart", &[54, 89], Some(89)), Ok(89));
    assert_eq!(select_kart_row("kart", &[54, 89], Some(1)), Err(error));
    assert_eq!(select_kart_row("kart", &[54], Some(1)), Ok(54));
}

#[test]
fn one_shot_arguments_are_discoverable_and_exclude_saved_state() {
    let flags = [
        "--one-shot",
        "--client",
        "data",
        "--kart-item-id",
        "1603",
        "--parts",
        "top",
        "--level",
        "max",
        "--flying-pet",
        "130",
    ];
    for command in ["run", "session"] {
        let mut args = vec!["openkart", command];
        if command == "session" {
            args.extend(["--events-v1", "3"]);
        }
        args.extend(flags);
        assert!(parse(&args).validate().is_ok());
        for flag in ["--profile", "--record"] {
            assert!(Cli::try_parse_from(args.iter().copied().chain([flag, "explicit"])).is_ok());
        }
        for flag in ["--config", "--records-dir", "--plan"] {
            assert!(Cli::try_parse_from(args.iter().copied().chain([flag, "private"])).is_err());
        }
    }
    assert!(Cli::try_parse_from(["openkart", "run", "--dry-run", "--one-shot"]).is_err());
    assert!(Cli::try_parse_from([
        "openkart",
        "run",
        "--dry-run",
        "--one-shot",
        "--client",
        "data",
        "--content",
        "content"
    ])
    .is_err());
    for bad in [["--records", "local"], ["--ghost", "best"]] {
        let cli = Cli::try_parse_from(
            ["openkart", "run", "--dry-run"]
                .into_iter()
                .chain(flags)
                .chain(bad),
        )
        .unwrap();
        assert!(execute(cli).unwrap_err().contains("--one-shot"));
    }
    assert!(
        parse(&["openkart", "tune", "show", "--kart-item-id", "1603"])
            .validate()
            .is_ok()
    );
}

#[test]
fn one_shot_rejects_global_config_in_every_position_before_dispatch() {
    for path in [
        &["run", "--dry-run"][..],
        &["run"],
        &["session", "--events-v1=3"],
        &["share", "make"],
        &[],
    ] {
        for at in 0..=path.len() {
            let mut argv = vec!["openkart"];
            argv.extend_from_slice(&path[..at]);
            argv.extend(["--config", "broken.yaml"]);
            argv.extend_from_slice(&path[at..]);
            argv.extend(["--one-shot", "--client", "data"]);
            let error = match Cli::try_parse_from(&argv) {
                Ok(cli) => cli.validate().unwrap_err().to_string(),
                Err(e) => e.to_string(),
            };
            assert!(
                error.contains("--config") && error.contains("--one-shot"),
                "{argv:?}: {error}"
            );
        }
    }
}

#[test]
fn records_policy_is_independent_of_replay_and_never_writes_for_scripts() {
    use openkart_runtime::{GhostMode, Records};
    let mut args = RunArgs {
        records_dir: Some("isolated".into()),
        ..Default::default()
    };
    let root = args.records_dir.clone();
    assert_eq!(
        records_policy(&args, &GhostMode::Off).unwrap(),
        Records::ReadWrite(root.clone())
    );
    assert_eq!(
        records_policy(&args, &GhostMode::Best).unwrap(),
        Records::ReadWrite(root.clone())
    );
    assert_eq!(
        records_policy(&args, &GhostMode::Path("race.ksv".into())).unwrap(),
        Records::Disabled
    );
    args.local_player = true;
    for ghost in [GhostMode::Off, GhostMode::Best] {
        assert_eq!(
            records_policy(&args, &ghost).unwrap(),
            Records::ReadOnly(root.clone())
        );
    }
    args.local_player = false;
    for headless in [true, false] {
        args.headless = headless;
        args.screenshot = (!headless).then(|| "frame.png".into());
        for mode in [None, Some(RecordMode::Off)] {
            args.records = mode;
            assert_eq!(
                records_policy(&args, &GhostMode::Off).unwrap(),
                Records::Disabled
            );
            assert_eq!(
                records_policy(&args, &GhostMode::Best).unwrap_err(),
                "--ghost best requires --records local"
            );
        }
        args.records = Some(RecordMode::Local);
        assert_eq!(
            records_policy(&args, &GhostMode::Best).unwrap(),
            Records::ReadOnly(root.clone())
        );
    }
}

#[test]
fn era_is_a_validated_run_setting() {
    for era in openkart_runtime::Era::ALL {
        for args in [
            vec!["openkart", "--era", era.as_str()],
            vec!["openkart", "run", "--era", era.as_str()],
            vec![
                "openkart",
                "session",
                "--events-v1",
                "3",
                "--era",
                era.as_str(),
            ],
            vec!["openkart", "run", "--dry-run", "--era", era.as_str()],
        ] {
            let cli = parse(&args);
            cli.validate().unwrap();
            let run = match cli.command {
                Some(Command::Run { args: run, .. } | Command::Session { args: run, .. }) => run,
                None => cli.run,
                _ => panic!("unexpected command"),
            };
            assert_eq!(run.era, Some(era));
            assert_eq!(serde_json::to_value(era).unwrap(), era.as_str());
        }
    }
    for invalid in ["unknown", "AUTO"] {
        assert!(Cli::try_parse_from(["openkart", "run", "--era", invalid]).is_err());
    }
    assert!(execute(parse(&["openkart", "--era", "modern", "run"]))
        .unwrap_err()
        .contains("--era"));
}

#[test]
fn one_shot_share_preserves_the_selected_era_and_hides_the_pack() -> Result<(), String> {
    use openkart_runtime::Era;
    let config = ResolvedConfig::from_file(Path::new(""), None)?;
    let mut args = parse(&["openkart", "--one-shot", "--content", "private"]).run;
    let request = args.request(&config)?;
    let assemble = |options| {
        race_share(
            ["track", "kart", "driver"].map(String::from),
            Region::Cn,
            options,
            Default::default(),
            None,
        )
    };
    for era in [None, Some(Era::Auto), Some(Era::Origin)] {
        args.era = era;
        let share = assemble(request.options(&args))?;
        let token = share.token()?;
        assert_eq!(Share::decode(&token)?.era, era.unwrap_or(Era::Auto));
        assert_eq!(
            args.share_command(&share)?,
            format!("openkart run --one-shot --content CONTENT --share {token}")
        );
    }
    let mut invalid = request.options(&args);
    invalid.laps = 0;
    assert_eq!(assemble(invalid).unwrap_err(), "zero laps");
    Ok(())
}

#[test]
fn cosmetic_loadout_uses_cli_then_json_then_kart_and_default_config() {
    let config_path = Path::new("config.yaml");
    let file = config::ConfigFile::parse(
        "loadout:\n  default:\n    skidMarkId: 1\n    partsCoatingId: 60004\n  byKart:\n    TestVehicle:\n      skidMarkId: 2\n      partsTailLampId: 2\n",
        config_path,
    ).unwrap();
    let resolved = ResolvedConfig::from_file(config_path, Some(&file)).unwrap();
    let persistent = resolved.loadout.unwrap().for_kart("testVehicle").unwrap();
    assert_eq!(persistent.skid_mark_id, Some(EquipmentItem::Id(2)));
    let per_race =
        serde_json::from_str(r#"{"skidMarkId":"synthetic-stripe","partsBoosterEffect12Id":60003}"#)
            .unwrap();
    let cli = Cli::try_parse_from(["openkart", "--skid-mark", "4"]).unwrap();
    let final_selection = persistent
        .overlay(per_race)
        .overlay(cli.run.appearance.selection(None));
    assert_eq!(
        final_selection.skid_mark_id,
        Some(EquipmentItem::Name("4".into()))
    );
    assert_eq!(
        final_selection.parts_booster_effect12_id,
        Some(EquipmentItem::Id(60003))
    );
    assert_eq!(
        final_selection.parts_tail_lamp_id,
        Some(EquipmentItem::Id(2))
    );
    assert_eq!(
        final_selection.parts_coating_id,
        Some(EquipmentItem::Id(60004))
    );
    assert!(!final_selection.uses_explicit_build());
    let mixed = final_selection
        .overlay(serde_json::from_str(r#"{"kartItemId":60001,"flyingPetId":60002}"#).unwrap());
    assert!(mixed.uses_explicit_build());
    assert!(serde_json::from_str::<RaceEquipmentSelection>(r#"{"skidMarkIdd":1}"#).is_err());

    let manual = RaceEquipmentSelection {
        parts_coating_id: Some(EquipmentItem::Id(60004)),
        ..Default::default()
    };
    let classic = manual
        .clone()
        .overlay(serde_json::from_str(r#"{"classicCoatingSlot":2}"#).unwrap());
    assert_eq!(classic.classic_coating_slot, Some(2));
    assert!(classic.parts_coating_id.is_none());
    let manual = classic.overlay(manual);
    assert!(manual.classic_coating_slot.is_none());
    assert_eq!(manual.parts_coating_id, Some(EquipmentItem::Id(60004)));
}

#[test]
fn fps_limit_is_an_independent_native_window_option() {
    assert_eq!(parse(&["openkart", "--windowed"]).run.fps_limit, None);
    for rate in [60, 90, 120, 144, 180, 240, 300, 360] {
        let args = parse(&["openkart", "--fps-limit", &rate.to_string()]).run;
        assert_eq!(args.fps_limit.unwrap().rate().unwrap().get(), rate);
        assert_eq!(args.vsync, None);
    }
    let Some(Command::Run { args, .. }) = parse(&[
        "openkart",
        "run",
        "--fps-limit",
        "unlimited",
        "--vsync",
        "off",
    ])
    .command
    else {
        panic!()
    };
    assert_eq!(args.fps_limit.unwrap().rate(), None);
    assert_eq!(args.vsync, Some(Vsync::Off));
    for command in [
        "openkart run --fps-limit 0",
        "openkart run --fps-limit auto",
        "openkart run --headless --fps-limit 120",
        "openkart session --events-v1 4 --render-size 800x600 --fps-limit 120",
        "openkart session --events-v1 4 --render-fps 120 --fps-limit 120",
    ] {
        assert!(
            Cli::try_parse_from(command.split_whitespace()).is_err(),
            "{command}"
        );
    }
    for command in [
        "openkart session --events-v1 4 --fps-limit 120",
        "openkart replay play test.ksv --client Data --fps-limit 144",
        "openkart run --dry-run --fps-limit 120",
    ] {
        assert!(
            Cli::try_parse_from(command.split_whitespace()).is_ok(),
            "{command}"
        );
    }
}

#[test]
fn vsync_is_a_desktop_only_launch_option() {
    assert_eq!(parse(&["openkart", "--windowed"]).run.vsync, None);
    assert_eq!(
        parse(&["openkart", "--vsync", "off"]).run.vsync,
        Some(Vsync::Off)
    );
    let Some(Command::Run { args, .. }) = parse(&["openkart", "run", "--vsync", "on"]).command
    else {
        panic!()
    };
    assert_eq!(args.vsync, Some(Vsync::On));
    assert!(
        Cli::try_parse_from(["openkart", "session", "--events-v1", "4", "--vsync", "off"]).is_ok()
    );
    assert!(Cli::try_parse_from([
        "openkart", "replay", "play", "race.ksv", "--client", "Data", "--vsync", "off"
    ])
    .is_ok());
    assert!(Cli::try_parse_from(["openkart", "run", "--vsync", "auto"]).is_err());
    assert!(Cli::try_parse_from(["openkart", "run", "--headless", "--vsync", "off"]).is_err());
    assert!(Cli::try_parse_from([
        "openkart",
        "session",
        "--events-v1",
        "4",
        "--render-size",
        "800x600",
        "--vsync",
        "off"
    ])
    .is_err());
    assert!(parse(&["openkart", "run", "--dry-run", "--vsync", "off"])
        .validate()
        .is_ok());
}

#[test]
fn story_overrides_inherited_rules_and_only_rooms_admit_grid_modes() -> Result<(), String> {
    let config = ResolvedConfig::from_file(Path::new(""), None)?;
    let mut args = RunArgs::default();
    let mut request = args.request(&config)?;
    request.mode = RaceMode::ItemTeam;
    assert!(request.admit(&mut args, None).is_err());
    request.admit(&mut args, Some(RaceMode::SpeedTeam))?;
    assert_eq!(request.mode, RaceMode::SpeedTeam);

    args.story = Some("chapter:1".into());
    request.ghost = openkart_runtime::GhostMode::Best;
    request.admit(&mut args, None)?;
    assert_eq!(request.mode, RaceMode::TimeAttack);
    assert_eq!(request.ghost, openkart_runtime::GhostMode::Off);
    assert_eq!(args.records, Some(RecordMode::Off));
    Ok(())
}

#[test]
fn race_roster_options_require_a_compatible_desktop_run() {
    let room = [
        "openkart",
        "run",
        "--track",
        "track",
        "--connect",
        "127.0.0.1:4555",
        "--invite",
        "seat.json",
        "--pin",
        "abcd",
    ];
    assert!(parse(&room).validate().is_ok());
    assert!(Cli::try_parse_from(&room[..8]).is_err());
    for incompatible in ["--headless", "--local-player"] {
        assert!(Cli::try_parse_from(room.into_iter().chain([incompatible])).is_err());
    }
    assert!(Cli::try_parse_from(room.into_iter().chain(["--record", "race.ksv"])).is_err());
    assert!(parse(&["openkart", "run", "--local-player"])
        .validate()
        .is_ok());
    assert!(parse(&["openkart", "run", "--dry-run", "--local-player"])
        .validate()
        .is_ok());
    assert!(Cli::try_parse_from(["openkart", "check"]).is_err());
    for incompatible in [
        ["--plan", "plan.json"],
        ["--story", "list"],
        ["--screenshot", "shot.png"],
    ] {
        assert!(Cli::try_parse_from(
            ["openkart", "run", "--dry-run"]
                .into_iter()
                .chain(incompatible)
        )
        .is_err());
    }
    assert!(Cli::try_parse_from(room.into_iter().chain(["--dry-run"])).is_err());
}

#[test]
fn room_options_are_rejected_before_preflight_or_opening_session_channels() {
    let invitation = [
        "--track",
        "track",
        "--connect",
        "127.0.0.1:4555",
        "--invite",
        "seat.json",
        "--pin",
        "abcd",
    ];
    assert!(Cli::try_parse_from(
        ["openkart", "run"]
            .into_iter()
            .chain(invitation)
            .chain(["--profile", "player.json"])
    )
    .is_ok());
    for option in ["--rider-color", "--color", "--race-equipment"] {
        assert!(Cli::try_parse_from(
            ["openkart", "run"]
                .into_iter()
                .chain(invitation)
                .chain([option, "1"])
        )
        .is_err());
    }
    for selectors in [
        &["--kart", "box"][..],
        &["--character", "pilot"],
        &["--content", "root", "--kart", "box"],
        &["--content", "root", "--character", "pilot"],
    ] {
        let args = ["openkart", "run"]
            .into_iter()
            .chain(invitation)
            .chain(selectors.iter().copied());
        assert!(Cli::try_parse_from(args).unwrap().validate().is_err());
    }
    let content = ["openkart", "run"].into_iter().chain(invitation).chain([
        "--content",
        "root",
        "--kart",
        "box",
        "--character",
        "pilot",
    ]);
    assert!(Cli::try_parse_from(content.clone())
        .unwrap()
        .validate()
        .is_ok());
    assert!(Cli::try_parse_from(content.chain(["--laps", "2"])).is_err());
    let preview = ["openkart", "session", "--preview-v1", "endpoint"];
    let share = ["openkart", "share", "make"];
    for options in [&invitation[..], &["--local-player"]] {
        let cli = Cli::try_parse_from(share.iter().chain(options)).unwrap();
        assert_eq!(
            execute(cli).unwrap_err(),
            "share make accepts only race options"
        );
    }
    let session = Cli::try_parse_from(preview.into_iter().chain(invitation)).unwrap();
    assert_eq!(session.validate(), Err("--connect requires run"));

    let keyboard = ["openkart", "session", "--events-v1", "3", "--local-player"];
    assert!(parse(&keyboard).validate().is_ok());
    for options in [
        &["--control-v1", "4", "--input-v1", "5"][..],
        &["--host", "hosted"],
        &["--client", "Data", "--replay", "race.ksv"],
    ] {
        let cli = Cli::try_parse_from(keyboard.iter().chain(options)).unwrap();
        assert!(cli.validate().is_err());
    }
}

#[test]
fn top_level_shorthand_parses_run_flags() {
    let cli = parse(&[
        "openkart",
        "--client",
        "/packs/Data",
        "--track",
        "myTrack",
        "--kart",
        "myKart",
        "--character",
        "myDriver",
        "--laps",
        "5",
        "--speed",
        "S2",
        "--mode",
        "speed-solo",
        "--ghost",
        "best",
        "--controls",
        "wasd",
        "--width",
        "1600",
        "--height",
        "900",
        "--fullscreen",
        "--headless",
        "--ticks",
        "120",
    ]);
    assert!(cli.command.is_none());
    assert_eq!(cli.config_path, None);
    assert_eq!(cli.run.client, Some(PathBuf::from("/packs/Data")));
    assert_eq!(cli.run.track.as_deref(), Some("myTrack"));
    assert_eq!(cli.run.kart.as_deref(), Some("myKart"));
    assert_eq!(cli.run.character.as_deref(), Some("myDriver"));
    assert_eq!(cli.run.laps, Some(5));
    assert_eq!(cli.run.speed.as_deref(), Some("S2"));
    assert_eq!(cli.run.mode.as_deref(), Some("speed-solo"));
    assert_eq!(cli.run.ghost.as_deref(), Some("best"));
    assert_eq!(cli.run.controls.as_deref(), Some("wasd"));
    assert_eq!(cli.run.width, Some(1600));
    assert_eq!(cli.run.height, Some(900));
    assert!(cli.run.fullscreen);
    assert!(cli.run.headless);
    assert_eq!(cli.run.ticks, Some(120));
}

#[test]
fn explicit_run_subcommand_parses_the_same_flags() {
    let cli = parse(&[
        "openkart",
        "run",
        "--client",
        "/packs/Data",
        "--track",
        "myTrack",
        "--headless",
    ]);
    match cli.command {
        Some(Command::Run { args, .. }) => {
            assert_eq!(args.client, Some(PathBuf::from("/packs/Data")));
            assert_eq!(args.track.as_deref(), Some("myTrack"));
            assert!(args.headless);
            assert_eq!(args.laps, None);
        }
        other => panic!("expected run subcommand, got {other:?}"),
    }
}

#[test]
fn local_race_options_accept_a_nickname() {
    for command in [
        &[][..],
        &["run", "--story", "chapter:2:0"],
        &["session", "--events-v1", "3"],
    ] {
        let cli = Cli::try_parse_from(
            ["openkart"]
                .into_iter()
                .chain(command.iter().copied())
                .chain(["--nickname", "旅行者 雪"]),
        )
        .unwrap();
        cli.validate().unwrap();
        let args = match &cli.command {
            Some(Command::Run { args, .. } | Command::Session { args, .. }) => args,
            None => &cli.run,
            _ => unreachable!(),
        };
        assert_eq!(args.nickname.as_deref(), Some("旅行者 雪"));
    }
}

#[test]
fn nickname_overrides_require_a_local_race() {
    for args in [
        &[
            "run",
            "--connect",
            "127.0.0.1:4555",
            "--track",
            "track",
            "--invite",
            "seat.json",
            "--pin",
            "abcd",
        ][..],
        &["run", "--plan", "plan.json", "--content", "pack"],
        &["session", "--content", "pack", "--replay", "race.ksv"],
    ] {
        let error = Cli::try_parse_from(
            ["openkart"]
                .into_iter()
                .chain(args.iter().copied())
                .chain(["--nickname", "Snow Rider"]),
        )
        .unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        assert!(error.to_string().contains("--nickname"));
    }
    let cli = parse(&["openkart", "share", "make", "--nickname", "Snow Rider"]);
    assert_eq!(
        execute(cli),
        Err("share make accepts only race options".into())
    );
}

#[test]
fn global_config_flag_works_before_and_after_subcommands() {
    let before = parse(&["openkart", "--config", "/tmp/ok.yaml", "config", "show"]);
    assert_eq!(before.config_path, Some(PathBuf::from("/tmp/ok.yaml")));
    assert!(matches!(
        before.command,
        Some(Command::Config {
            command: ConfigCommand::Show
        })
    ));
    let after = parse(&["openkart", "config", "path", "--config", "/tmp/ok.yaml"]);
    assert_eq!(after.config_path, Some(PathBuf::from("/tmp/ok.yaml")));
    assert!(matches!(
        after.command,
        Some(Command::Config {
            command: ConfigCommand::Path
        })
    ));
}

#[test]
fn subcommand_globals_do_not_shadow_root_run_options() {
    for args in [
        &[
            "openkart", "tune", "show", "--kart", "sample", "--region", "cn", "--client", "Data",
        ][..],
        &["openkart", "list", "equipment", "--category", "skidMark"],
        &["openkart", "list", "--region", "cn", "tracks"],
        &["openkart", "list", "tracks", "--region", "cn"],
    ] {
        parse(args).validate().unwrap();
    }
    for args in [
        ["openkart", "--kart", "sample", "tune", "show"],
        ["openkart", "--client", "Data", "tune", "show"],
        ["openkart", "--region", "cn", "list", "tracks"],
    ] {
        assert!(parse(&args).validate().is_err());
    }
}

#[test]
fn parses_a_mixed_case_region_for_each_command() {
    let cli = parse(&["openkart", "run", "--region", "KR"]);
    assert!(
        matches!(cli.command, Some(Command::Run { args, .. }) if args.region == Some(Region::Kr))
    );
    for argv in [
        ["openkart", "list", "--region", "Tw", "tracks"],
        ["openkart", "list", "tracks", "--region", "Tw"],
    ] {
        assert!(matches!(
            parse(&argv).command,
            Some(Command::List {
                region: Some(Region::Tw),
                ..
            })
        ));
    }
    let cli = parse(&[
        "openkart", "config", "init", "--client", "Data", "--region", "EN",
    ]);
    assert!(matches!(
        cli.command,
        Some(Command::Config { command: ConfigCommand::Init(args) })
            if args.region == Some(Region::En)
    ));
    let error =
        Cli::try_parse_from(["openkart", "list", "karts", "--region", "unknown"]).unwrap_err();
    assert!(error.to_string().contains("invalid region"));
}

#[test]
fn player_subcommands_match_the_public_surface() {
    use clap::CommandFactory;
    let cli = Cli::command();
    for (name, expected) in [
        ("profile", &["edit", "init", "show", "use"][..]),
        ("tune", &["show"]),
        ("list", &["characters", "equipment", "karts", "tracks"]),
    ] {
        let mut commands = cli
            .find_subcommand(name)
            .unwrap()
            .get_subcommands()
            .map(|cmd| cmd.get_name())
            .collect::<Vec<_>>();
        commands.sort_unstable();
        assert_eq!(commands, expected);
    }
}

#[test]
fn list_subcommands_parse_client_search_and_json_flags() {
    for (name, expected) in [
        ("tracks", AssetKind::Track),
        ("karts", AssetKind::Kart),
        ("characters", AssetKind::Character),
    ] {
        let cli = parse(&[
            "openkart",
            "list",
            name,
            "--client",
            "/packs/Data",
            "--search",
            "hero",
            "--json",
        ]);
        match cli.command {
            Some(Command::List { kind, .. }) => {
                assert_eq!(kind.asset_kind(), Some(expected));
                let args = kind.args();
                assert_eq!(args.client, Some(PathBuf::from("/packs/Data")));
                assert_eq!(args.search.as_deref(), Some("hero"));
                assert!(args.json);
            }
            other => panic!("expected list subcommand, got {other:?}"),
        }
    }
}

#[test]
fn config_init_parses_all_options_and_requires_client() {
    let cli = parse(&[
        "openkart",
        "--config",
        "/tmp/ok.yaml",
        "config",
        "init",
        "--client",
        "/packs/Data",
        "--track",
        "myTrack",
        "--kart",
        "myKart",
        "--character",
        "myDriver",
        "--speed",
        "standard",
        "--mode",
        "time-attack",
        "--ghost",
        "off",
        "--controls",
        "wasd",
        "--width",
        "1440",
        "--height",
        "810",
        "--fullscreen",
        "--antialiasing",
        "fxaa",
    ]);
    match cli.command {
        Some(Command::Config {
            command: ConfigCommand::Init(args),
        }) => {
            assert_eq!(args.client, Some(PathBuf::from("/packs/Data")));
            assert_eq!(args.track.as_deref(), Some("myTrack"));
            assert_eq!(args.kart.as_deref(), Some("myKart"));
            assert_eq!(args.character.as_deref(), Some("myDriver"));
            assert_eq!(args.speed.as_deref(), Some("standard"));
            assert_eq!(args.mode.as_deref(), Some("time-attack"));
            assert_eq!(args.ghost.as_deref(), Some("off"));
            assert_eq!(args.controls.as_deref(), Some("wasd"));
            assert_eq!(args.width, Some(1440));
            assert_eq!(args.height, Some(810));
            assert!(args.fullscreen);
            assert_eq!(args.antialiasing.as_deref(), Some("fxaa"));
        }
        other => panic!("expected config init, got {other:?}"),
    }
    assert!(
        Cli::try_parse_from(["openkart", "config", "init"]).is_err(),
        "config init must require --client"
    );
}

#[test]
fn zero_laps_zero_ticks_and_removed_config_laps_are_rejected_by_clap() {
    assert!(Cli::try_parse_from(["openkart", "--laps", "0"]).is_err());
    assert!(Cli::try_parse_from(["openkart", "--headless", "--ticks", "0"]).is_err());
    assert!(Cli::try_parse_from(["openkart", "--width", "0"]).is_err());
    assert!(
        Cli::try_parse_from(["openkart", "config", "init", "--client", "/p", "--laps", "4"])
            .is_err()
    );
    assert!(
        Cli::try_parse_from(["openkart", "config", "init", "--client", "/p", "--width", "0"])
            .is_err()
    );
}

#[test]
fn filtering_matches_ids_and_display_names_case_insensitively() {
    let entries = vec![
        AssetEntry {
            aliases: Vec::new(),
            id: "alpha_R01".into(),
            name: Some("Alpha Speedway".into()),
        },
        AssetEntry {
            aliases: Vec::new(),
            id: "beta_I01".into(),
            name: None,
        },
    ];
    assert_eq!(filter_entries(&entries, None).len(), 2);
    assert_eq!(filter_entries(&entries, Some("")).len(), 2);
    let by_id = filter_entries(&entries, Some("ALPHA"));
    assert_eq!(by_id.len(), 1);
    assert_eq!(by_id[0].id, "alpha_R01");
    let by_name = filter_entries(&entries, Some("speedway"));
    assert_eq!(by_name.len(), 1);
    assert_eq!(by_name[0].id, "alpha_R01");
    let by_fallback_id = filter_entries(&entries, Some("BETA"));
    assert_eq!(by_fallback_id.len(), 1);
    assert_eq!(by_fallback_id[0].id, "beta_I01");
    assert!(filter_entries(&entries, Some("missing")).is_empty());
}

#[test]
fn list_rendering_is_aligned_and_falls_back_to_ids() {
    let entries = vec![
        AssetEntry {
            aliases: Vec::new(),
            id: "alpha_R01".into(),
            name: Some("Alpha Speedway".into()),
        },
        AssetEntry {
            aliases: Vec::new(),
            id: "b".into(),
            name: None,
        },
    ];
    let refs: Vec<&AssetEntry> = entries.iter().collect();
    assert_eq!(render_list(&refs), "alpha_R01  Alpha Speedway\nb\n");
}

#[test]
fn missing_client_error_points_to_both_setup_paths() {
    let error = no_client_error();
    assert!(error.contains("--client <PATH>"));
    assert!(error.contains("only if the player asks to save defaults"));
}

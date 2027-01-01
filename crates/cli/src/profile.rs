//! Desktop profiles wrap the shared equipment contract. No local paths in shares.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::{fs, num::NonZeroU32};

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub enum Format {
    #[default]
    #[serde(rename = "openkart.profile/1")]
    V1,
}

use crate::cache::FreeRace;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) progress: std::collections::BTreeMap<String, crate::progress::PackProgress>,
    // Read legacy files until the menu migrates them. Never applied to a direct run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) free_race: Option<FreeRace>,
    pub format: Format,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kart: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rider_color: Option<u32>,
    #[serde(default)]
    pub equipment: RaceEquipmentSelection,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stock_exceed: bool,
}

pub(super) fn legacy_json_error(e: serde_json::Error) -> String {
    use serde_json::error::Category;
    // Serde can quote private field names and values in its diagnostic.
    let reason = match e.classify() {
        Category::Io => "cannot read JSON",
        Category::Syntax => "invalid JSON syntax",
        Category::Eof => "incomplete JSON",
        Category::Data => "invalid JSON data",
    };
    format!("{reason} at line {} column {}", e.line(), e.column())
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(legacy_json_error))
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub(crate) fn profile_nickname(input: Option<&str>) -> Result<Option<String>, String> {
    input
        .filter(|name| !name.trim().is_empty())
        .map(|name| openkart_runtime::rider_nickname(name).map(str::to_owned))
        .transpose()
}

impl Profile {
    pub(crate) fn read_player(path: &Path) -> Result<Self, String> {
        let mut profile: Self = read(path)?;
        profile.nickname = profile_nickname(profile.nickname.as_deref())
            .map_err(|e| format!("Invalid nickname in {} ({e})", path.display()))?;
        Ok(profile)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let profile = Self::read_player(path)?;
        machine::cars::Snapshot::open(path)
            .and_then(|garage| garage.resolve(profile))
            .map_err(|e| e.message)
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("serializable profile");
        bytes.push(b'\n');
        bytes
    }

    pub(super) fn create(&self, path: &Path) -> Result<(), String> {
        machine::cars::init(path, self)
    }

    pub fn prepare(
        args: &mut RunArgs,
        config: &mut ResolvedConfig,
    ) -> Result<Option<Self>, String> {
        let selected = if let Some(token) = args.share.as_deref() {
            let share = Share::decode(token)?;
            config.loadout = None;
            config.track = Some(share.track);
            config.kart = None;
            config.character = None;
            config.region = share.region;
            config.speed = Some(openkart_runtime::SpeedGrade::parse(&share.speed)?);
            config.mode = RaceMode::parse(&share.mode)?;
            config.ghost = openkart_runtime::GhostMode::Off;
            args.laps.get_or_insert(share.laps.get());
            args.era.get_or_insert(share.era);
            Some(share.profile)
        } else if args.no_profile {
            None
        } else {
            args.profile
                .as_deref()
                .or(config.profile.as_deref())
                .map(if args.story.is_some() {
                    Self::read_player
                } else {
                    Self::load
                })
                .transpose()?
        };
        if args.no_loadout_defaults {
            config.loadout = None;
        }
        let Some(p) = &selected else { return Ok(None) };
        if args.story.is_none() {
            if p.stock_exceed && p.equipment.exceed.is_some() {
                return Err("profile: stockExceed conflicts with equipment.exceed".into());
            }
            args.rider_color = args.rider_color.or(p.rider_color);
        }
        if args.nickname.is_none() {
            args.nickname.clone_from(&p.nickname);
        }
        if let Some(kart) = &p.kart {
            config.kart = Some(kart.clone());
        }
        if let Some(character) = &p.character {
            config.character = Some(character.clone());
        }
        // Fail before opening a window when there is no lower layer that
        // could still supply the missing selector.
        // A story mission may supply both selectors after its pack has loaded.
        if args.story.is_none() && config.loadout.is_none() && args.race_equipment.is_none() {
            if args.kart.is_none()
                && args.kart_item_id.is_none()
                && config.kart.is_none()
                && p.equipment.kart_item_id.is_none()
            {
                return Err(format!(
                    "profile missing kart: set kart or pass --kart. {}",
                    crate::player_text("need_kart")
                ));
            }
            if args.character.is_none()
                && config.character.is_none()
                && p.equipment.character_id.is_none()
            {
                return Err(format!(
                    "profile missing character: set character or pass --character. {}",
                    crate::player_text("need_character")
                ));
            }
        }
        Ok(selected)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    pub profile: Profile,
    pub region: Region,
    pub track: String,
    pub laps: NonZeroU32,
    pub speed: String,
    pub era: openkart_runtime::Era,
    pub mode: String,
}

impl Share {
    pub fn command(&self) -> Result<String, String> {
        Ok(format!("openkart run --share {}", self.token()?))
    }

    pub(crate) fn token(&self) -> Result<String, String> {
        if !machine::race::portable_id(&self.track)
            || self
                .profile
                .kart
                .as_deref()
                .is_some_and(|id| !machine::race::portable_kart_id(id))
            || self
                .profile
                .character
                .as_deref()
                .is_some_and(|id| !machine::race::portable_id(id))
            || !machine::race::portable(&serde_json::json!([
                self.profile.equipment,
                self.mode,
                self.speed
            ]))
        {
            return Err("Share contains a nonportable identifier".into());
        }
        // A share transfers vehicle selections, not the local driver's name.
        let mut portable = self.clone();
        portable.profile.nickname = None;
        portable.profile.free_race = None;
        portable.profile.progress.clear();
        let encoded = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({"schema":"openkart.share/1","race":portable}))
                .map_err(|e| e.to_string())?,
        );
        if encoded.len() > 65536 {
            return Err("oversized share".into());
        }
        Ok(encoded)
    }
    pub(crate) fn decode(token: &str) -> Result<Self, String> {
        if token.len() > 65536 {
            return Err("oversized share".into());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|e| format!("invalid share: {e}"))?;
        #[derive(Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        struct Envelope {
            schema: String,
            race: Share,
        }
        // Validate before converting to a spec. Reserializing a positional
        // struct would otherwise hide the malformed input from the planner.
        let env: Envelope =
            machine::typed_object(&bytes, "--share").map_err(|_| "invalid --share object")?;
        if env.schema != "openkart.share/1" {
            return Err("unsupported share".into());
        }
        let mut race = env.race;
        race.profile.nickname = None;
        race.profile.free_race = None;
        race.profile.progress.clear();
        Ok(race)
    }
}

#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    /// Edit the player and garage. Use --dry-run to preview both files.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Edit(Box<machine::EditArgs>),
    /// Set or clear the default profile in an existing YAML file.
    #[command(after_help=include_str!("../help/profile-use.zh-CN.md"))]
    Use {
        /// Existing profile file.
        #[arg(long, required_unless_present = "clear", conflicts_with = "clear")]
        profile: Option<PathBuf>,
        /// Remove the default reference.
        #[arg(long)]
        clear: bool,
        /// Show the target without writing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Create a partial profile, optionally importing a legacy selection
    Init {
        /// Destination for a new profile JSON file.
        path: PathBuf,
        /// Display nickname to store.
        #[arg(long, value_name = "NAME")]
        nickname: Option<String>,
        /// Kart model ID to store.
        #[arg(long)]
        kart: Option<String>,
        /// Character model ID to store.
        #[arg(long)]
        character: Option<String>,
        /// JSON file containing the equipment object to import.
        #[arg(long)]
        race_equipment: Option<PathBuf>,
    },
    /// Display a file or the configured profile
    Show {
        /// Existing profile JSON file. Omit to use the configured profile.
        path: Option<PathBuf>,
    },
}
pub(super) fn execute(config: Option<&Path>, cmd: ProfileCommand) -> Result<(), machine::Failure> {
    use machine::Failure;
    use ProfileCommand::*;
    match cmd {
        Edit(args) => machine::edit(config, *args),
        Use {
            profile, dry_run, ..
        } => machine::select_profile(
            active_config_path(config).map_err(Failure::legacy)?,
            profile,
            dry_run,
        ),
        Init {
            path,
            nickname,
            kart,
            character,
            race_equipment,
        } => Profile {
            nickname: profile_nickname(nickname.as_deref()).map_err(Failure::legacy)?,
            kart,
            character,
            equipment: race_equipment
                .as_deref()
                .map(read)
                .transpose()
                .map_err(Failure::legacy)?
                .unwrap_or_default(),
            ..Default::default()
        }
        .create(&path)
        .map_err(Failure::legacy),
        Show { path } => {
            let path = match path {
                Some(p) => p,
                None => active_config_path(config)
                    .and_then(|path| ResolvedConfig::load(&path))
                    .map_err(Failure::legacy)?
                    .profile
                    .ok_or_else(|| Failure::legacy("no configured profile".into()))?,
            };
            let profile = Profile::load(&path).map_err(Failure::legacy)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&profile)
                    .map_err(|e| Failure::legacy(e.to_string()))?
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(flags: &[&str]) -> RunArgs {
        Cli::try_parse_from(["openkart"].into_iter().chain(flags.iter().copied()))
            .unwrap()
            .run
    }

    #[test]
    fn profile_is_versioned_strict_and_partial() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.json");
        let file = path.to_str().unwrap();
        assert!(Profile::load(&path).unwrap_err().contains(file));
        for bad in [
            "",
            r#"{"format":"openkart.profile/1","nickname":"#,
            r#"{}"#,
            r#"{"format":"unknown"}"#,
            r#"{"format":"openkart.profile/2"}"#,
            r#"{"format":"openkart.profile/1","format":"openkart.profile/1"}"#,
            r#"{"format":"openkart.profile/1","nickname":42}"#,
            r#"{"format":"openkart.profile/1","nickname":"A","nickname":"B"}"#,
            r#"{"format":"openkart.profile/1","vehicle":"test"}"#,
            r#"{"format":"openkart.profile/1","kart":"a","kart":"b"}"#,
            r#"{"format":"openkart.profile/1","equipment":{"unknown":1}}"#,
        ] {
            fs::write(&path, bad).unwrap();
            assert!(Profile::load(&path).unwrap_err().contains(file), "{bad}");
        }
        fs::write(&path, r#"{"format":"openkart.profile/1"}"#).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), Profile::default());
    }

    #[test]
    fn profile_json_errors_keep_only_the_path_category_and_position() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.json");
        let file = path.display();
        let io = fs::read(&path).unwrap_err();
        assert_eq!(Profile::load(&path).unwrap_err(), format!("{file}: {io}"));
        let head = r#"{"format":"openkart.profile/1","nickname":"TEST_NAME","#;
        for (tail, reason, column) in [
            (r#""TEST_FIELD\n\u001b":1}"#, "invalid JSON data", 20),
            (r#""stockExceed":"TEST_VALUE"}"#, "invalid JSON data", 26),
            (r#""kart":?}"#, "invalid JSON syntax", 8),
            (r#""kart":"#, "incomplete JSON", 7),
        ] {
            let input = format!("{head}\n{tail}");
            fs::write(&path, &input).unwrap();
            assert_eq!(
                Profile::load(&path).unwrap_err(),
                format!("{file}: {reason} at line 2 column {column}")
            );
            assert_eq!(fs::read(&path).unwrap(), input.as_bytes());
        }
    }

    #[test]
    fn profile_nicknames_trim_before_checking_utf8_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.json");
        let load = |name: Option<&str>| {
            let doc = serde_json::json!({"format":"openkart.profile/1","nickname":name});
            fs::write(&path, doc.to_string()).unwrap();
            Profile::load(&path)
        };
        // Mirror the seat profile cases, with blank names omitted from local saves.
        let limit = "🏁".repeat(32);
        for (raw, expected) in [
            (None, None),
            (Some(""), None),
            (Some(" \t\u{3000}\n"), None),
            (Some("\u{3000}雪  Racer\t"), Some("雪  Racer")),
            (Some(format!(" {limit} ").as_str()), Some(limit.as_str())),
        ] {
            let profile = load(raw).unwrap();
            assert_eq!(profile.nickname.as_deref(), expected);
            let saved: serde_json::Value = serde_json::from_slice(&profile.bytes()).unwrap();
            assert_eq!(
                saved.get("nickname"),
                expected.map(serde_json::Value::from).as_ref()
            );
        }
        for bad in ["A\nB", "A\tB", "A\0B", &format!("{limit}a")] {
            let error = load(Some(bad)).unwrap_err();
            assert!(error.contains("Invalid nickname") && error.contains("128 UTF-8 bytes"));
        }
    }

    #[test]
    fn profile_init_stores_a_normalized_nickname() {
        let dir = tempfile::tempdir().unwrap();
        let init = |file: &str, name: &str| {
            let path = dir.path().join(file);
            let cli = Cli::try_parse_from([
                "openkart",
                "profile",
                "init",
                path.to_str().unwrap(),
                "--nickname",
                name,
            ])
            .unwrap();
            (path, crate::execute(cli))
        };
        let (path, result) = init("player.json", "  旅行者 雪  ");
        result.unwrap();
        let saved: serde_json::Value = read(&path).unwrap();
        assert_eq!(saved["nickname"], "旅行者 雪");
        let (path, result) = init("blank.json", "   ");
        result.unwrap();
        assert_eq!(Profile::load(&path).unwrap().nickname, None);
        let (path, result) = init("invalid.json", "First\nSecond");
        assert!(result
            .unwrap_err()
            .contains("Nickname must be a single line"));
        assert!(!path.exists());
    }

    #[test]
    fn race_nickname_uses_cli_then_the_selected_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.json");
        let cfg_path = dir.path().join("config.yaml");
        fs::write(&cfg_path, "profile: player.json\n").unwrap();
        let prepare = |flags: &[&str]| {
            let mut config = ResolvedConfig::load(&cfg_path).unwrap();
            let mut args = args(&[&["--track", "test"][..], flags].concat());
            Profile::prepare(&mut args, &mut config)?;
            Ok::<_, String>(args.nickname)
        };
        let profile = r#"{"format":"openkart.profile/1","kart":"kart","character":"driver"}"#;
        fs::write(&path, profile).unwrap();
        assert_eq!(prepare(&[]).unwrap(), None);
        let mut profile: serde_json::Value = serde_json::from_str(profile).unwrap();
        profile["nickname"] = serde_json::json!("  旅行者  ");
        fs::write(&path, profile.to_string()).unwrap();
        assert_eq!(prepare(&[]).unwrap().as_deref(), Some("旅行者"));
        assert_eq!(
            prepare(&["--nickname", "Single Race"]).unwrap().as_deref(),
            Some("Single Race")
        );
        assert_eq!(prepare(&["--no-profile"]).unwrap(), None);
        profile["nickname"] = serde_json::json!("First\nSecond");
        fs::write(&path, profile.to_string()).unwrap();
        assert!(prepare(&[])
            .unwrap_err()
            .contains("Nickname must be a single line"));
    }

    #[test]
    fn config_relative_file_and_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.yaml");
        let path = dir.path().join("player.json");
        let p = Profile {
            kart: Some("test".into()),
            rider_color: Some(42),
            ..Default::default()
        };
        p.create(&path).unwrap();
        assert!(Profile::default().create(&path).is_err());
        fs::write(&cfg_path,"profile: player.json\nloadout:\n  default:\n    skidMarkId: base\n  byKart:\n    test:\n      plateId: plate\n").unwrap();
        let mut cfg = ResolvedConfig::load(&cfg_path).unwrap();
        assert_eq!(cfg.profile, Some(path));
        let mut flags = args(&["--rider-color", "43", "--skid-mark", "override"]);
        let selected = Profile::prepare(&mut flags, &mut cfg).unwrap().unwrap();
        assert_eq!(flags.rider_color, Some(43));
        assert_eq!(cfg.kart.as_deref(), Some("test"));
        let e = race_loadout(&cfg, &flags, "test", &selected, Default::default()).unwrap();
        assert_eq!(e.skid_mark_id, Some(EquipmentItem::Name("override".into())));
        assert_eq!(e.plate_id, Some(EquipmentItem::Name("plate".into())));
        assert!(Profile::prepare(&mut args(&["--no-profile"]), &mut cfg)
            .unwrap()
            .is_none());
    }

    #[test]
    fn shares_preserve_catalog_kart_owners_without_accepting_paths() {
        let mut share: Share = serde_json::from_value(serde_json::json!({
            "profile": {"format": "openkart.profile/1", "character": "driver"},
            "region": "cn", "track": "track", "laps": 1, "speed": "standard",
            "mode": "time-attack", "era":"auto"
        }))
        .unwrap();
        for model in ["kart/cotton_9th", "kart_/modelV1"] {
            share.profile.kart = Some(model.into());
            let decoded = Share::decode(&share.token().unwrap()).unwrap();
            assert_eq!(decoded.profile.kart.as_deref(), Some(model));
        }
        for model in [
            "kart/",
            "kart/../model",
            "kart_/a/b",
            "kart_/a\\b",
            "/kart/model",
            "home/model_1",
        ] {
            share.profile.kart = Some(model.into());
            assert!(share.token().is_err(), "{model}");
        }
        share.profile.kart = None;
        share.track = "kart/cotton_9th".into();
        assert!(share.token().is_err());
    }

    #[test]
    fn shared_era_round_trips_and_cli_overrides_it() {
        use openkart_runtime::{Era, SpeedGrade};
        let mut doc = serde_json::json!({
            "profile": {"format": "openkart.profile/1", "kart": "sample", "character": "driver"},
            "region": "en", "track": "track", "laps": 1, "speed": "s1",
            "mode": "time-attack", "era":"auto"
        });
        let token = |v: &serde_json::Value| {
            URL_SAFE_NO_PAD
                .encode(serde_json::json!({"schema":"openkart.share/1","race":v}).to_string())
        };
        assert_eq!(Share::decode(&token(&doc)).unwrap().era, Era::Auto);
        let mut oversized = Share::decode(&token(&doc)).unwrap();
        oversized.track = "x".repeat(65536);
        assert!(oversized.command().is_err());
        for invalid in ["unknown", "AUTO", ""] {
            doc["era"] = invalid.into();
            assert!(Share::decode(&token(&doc)).is_err());
        }
        for era in Era::ALL {
            doc["era"] = era.as_str().into();
            let command = Share::decode(&token(&doc)).unwrap().command().unwrap();
            let encoded = command.strip_prefix("openkart run --share ").unwrap();
            let mut cfg = ResolvedConfig::from_file(Path::new("config.yaml"), None).unwrap();
            let mut flags = args(&["--share", encoded, "--speed", "standard"]);
            Profile::prepare(&mut flags, &mut cfg).unwrap();
            assert_eq!(flags.era, Some(era));
            let request = cfg
                .with_cli_overrides(&CliOverrides {
                    speed: flags.speed.as_deref(),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(request.speed, Some(SpeedGrade::Standard));
            assert_eq!(
                request.speed.unwrap().driving_era(flags.era.unwrap()),
                if era == Era::Auto { Era::Modern } else { era }
            );
            for choice in [Era::Auto, Era::Classic] {
                let mut flags = args(&["--share", encoded, "--era", choice.as_str()]);
                Profile::prepare(&mut flags, &mut cfg).unwrap();
                assert_eq!(flags.era, Some(choice));
            }
        }
    }

    #[test]
    fn token_is_data_only_and_does_not_inherit_other_equipment() {
        let share = Share {
            profile: Profile {
                kart: Some("test".into()),
                character: Some("rider".into()),
                nickname: Some("Private Racing Name".into()),
                progress: [("private-pack".to_string(), Default::default())].into(),
                free_race: Some(FreeRace {
                    track: "local".into(),
                    laps: 3.try_into().unwrap(),
                    speed: "s1".into(),
                    ghost: Some(true),
                }),
                ..Default::default()
            },
            region: Region::En,
            track: "track:variant".into(),
            laps: NonZeroU32::new(7).unwrap(),
            speed: "standard".into(),
            era: openkart_runtime::Era::Modern,
            mode: "time-attack".into(),
        };
        let one_shot = args(&["--one-shot", "--client", "private-dir"]);
        let template = one_shot.share_command(&share).unwrap();
        assert!(!template.contains("private-dir"));
        let cli = Cli::try_parse_from(template.split_whitespace()).unwrap();
        cli.validate().unwrap();
        let Some(Command::Run { args: run, .. }) = cli.command else {
            panic!("expected run")
        };
        assert!(run.one_shot);
        assert_eq!(run.client.as_deref(), Some(Path::new("DATA")));
        let encoded = run.share.as_deref().unwrap();
        let raw = URL_SAFE_NO_PAD.decode(encoded).unwrap();
        assert!(!String::from_utf8(raw)
            .unwrap()
            .contains("Private Racing Name"));
        let decoded = Share::decode(encoded).unwrap();
        assert!(decoded.profile.nickname.is_none());
        assert!(decoded.profile.progress.is_empty() && decoded.profile.free_race.is_none());
        assert_eq!(decoded.token().unwrap(), share.token().unwrap());

        let command = share.command().unwrap();
        let token = command.strip_prefix("openkart run --share ").unwrap();
        assert!(token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')));
        let mut attack = serde_json::to_value(&share).unwrap();
        attack["client"] = "other".into();
        assert!(Share::decode(&URL_SAFE_NO_PAD.encode(attack.to_string())).is_err());
        let path = Path::new("config.yaml");
        let file=config::ConfigFile::parse("profile: missing.json\nloadout:\n  default:\n    petId: example\ndefaults:\n  ghost: private.ksv",path).unwrap();
        let mut cfg = ResolvedConfig::from_file(path, Some(&file)).unwrap();
        let mut flags = args(&["--share", token, "--laps", "9"]);
        Profile::prepare(&mut flags, &mut cfg).unwrap();
        assert!(cfg.loadout.is_none());
        assert_eq!(cfg.ghost, openkart_runtime::GhostMode::Off);
        assert_eq!(cfg.track, Some(share.track));
        assert_eq!(flags.laps, Some(9));
        assert_eq!(flags.era, Some(openkart_runtime::Era::Modern));
    }
}

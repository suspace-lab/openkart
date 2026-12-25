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

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub format: Format,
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

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

impl Profile {
    pub fn load(path: &Path) -> Result<Self, String> {
        read(path)
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("serializable profile");
        bytes.push(b'\n');
        bytes
    }

    pub(super) fn create(&self, path: &Path) -> Result<(), String> {
        machine::persist(path, &self.bytes(), None).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "profile already exists (use profile edit or choose a new path)".into()
            } else {
                format!("{}: {e}", path.display())
            }
        })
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
                .map(Self::load)
                .transpose()?
        };
        if args.no_loadout_defaults {
            config.loadout = None;
        }
        let Some(p) = &selected else { return Ok(None) };
        if p.stock_exceed && p.equipment.exceed.is_some() {
            return Err("profile: stockExceed conflicts with equipment.exceed".into());
        }
        args.rider_color = args.rider_color.or(p.rider_color);
        if let Some(kart) = &p.kart {
            config.kart = Some(kart.clone());
        }
        if let Some(character) = &p.character {
            config.character = Some(character.clone());
        }
        // Fail before opening a window when there is no lower layer that
        // could still supply the missing selector.
        if config.loadout.is_none() && args.race_equipment.is_none() {
            if args.kart.is_none()
                && args.kart_item_id.is_none()
                && config.kart.is_none()
                && p.equipment.kart_item_id.is_none()
            {
                return Err("profile missing kart: set kart or pass --kart".into());
            }
            if args.character.is_none()
                && config.character.is_none()
                && p.equipment.character_id.is_none()
            {
                return Err("profile missing character: set character or pass --character".into());
            }
        }
        Ok(selected)
    }
}

#[derive(Debug, Serialize, Deserialize)]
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
        let encoded = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({"schema":"openkart.share/1","race":self}))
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
        Ok(env.race)
    }
}

#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    /// Edit a profile in one transaction, optionally previewing the changes.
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
            kart,
            character,
            race_equipment,
        } => Profile {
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
        for bad in [
            r#"{}"#,
            r#"{"format":"unknown"}"#,
            r#"{"format":"openkart.profile/1","vehicle":"test"}"#,
            r#"{"format":"openkart.profile/1","kart":"a","kart":"b"}"#,
            r#"{"format":"openkart.profile/1","equipment":{"unknown":1}}"#,
        ] {
            assert!(serde_json::from_str::<Profile>(bad).is_err(), "{bad}");
        }
        let profile: Profile = serde_json::from_str(r#"{"format":"openkart.profile/1"}"#).unwrap();
        assert_eq!(profile, Profile::default());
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
        let decoded = Share::decode(encoded).unwrap();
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

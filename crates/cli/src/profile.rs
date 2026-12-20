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

    pub(super) fn snapshot(path: &Path) -> Result<(Self, Vec<u8>), String> {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let profile =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok((profile, bytes))
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub(super) fn create(&self, path: &Path) -> Result<(), String> {
        crate::profile_use::persist(path, &self.bytes()?, None).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "profile already exists (--force cannot replace it, use profile edit or choose a new path)".into()
            } else {
                format!("{}: {e}", path.display())
            }
        })
    }

    pub(super) fn save_changed(&self, path: &Path, original: &[u8]) -> Result<bool, String> {
        let changed =
            self != &serde_json::from_slice::<Self>(original).map_err(|e| e.to_string())?;
        let bytes = if changed {
            self.bytes()?
        } else {
            original.to_vec()
        };
        crate::profile_use::replace(path, original, &bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(changed)
    }

    fn edit(self, edits: Vec<String>, unset: bool) -> Result<Self, String> {
        let mut json = serde_json::to_value(self).map_err(|e| e.to_string())?;
        for edit in edits {
            let (key, value) = if unset {
                (edit.as_str(), None)
            } else {
                let (k, v) = edit.split_once('=').ok_or("expected FIELD=VALUE")?;
                (
                    k,
                    Some(
                        serde_json::from_str(v)
                            .unwrap_or_else(|_| serde_json::Value::String(v.to_owned())),
                    ),
                )
            };
            if !unset {
                match key.strip_prefix("equipment.").unwrap_or(key) {
                    "kart" => json["equipment"]["kartItemId"] = serde_json::Value::Null,
                    "kartItemId" | "kartId" => json["kart"] = serde_json::Value::Null,
                    "character" => json["equipment"]["characterId"] = serde_json::Value::Null,
                    "characterId" => json["character"] = serde_json::Value::Null,
                    "exceed" => json["stockExceed"] = false.into(),
                    "stockExceed" if value.as_ref().and_then(|v| v.as_bool()) == Some(true) => {
                        json["equipment"]["exceed"] = serde_json::Value::Null
                    }
                    _ => {}
                }
            }
            let (object, field) = match key {
                "kart" | "character" | "riderColor" | "stockExceed" => (&mut json, key),
                _ => (
                    &mut json["equipment"],
                    key.strip_prefix("equipment.").unwrap_or(key),
                ),
            };
            // Null still exercises serde's field-name validation before it is omitted.
            let field = if field == "kartId" {
                "kartItemId"
            } else {
                field
            };
            object[field] = value.unwrap_or_default();
            if unset && field == "stockExceed" {
                object[field] = false.into();
            }
        }
        serde_json::from_value(json).map_err(|e| e.to_string())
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
            config.ghost = if share.best {
                openkart_runtime::GhostMode::Best
            } else {
                openkart_runtime::GhostMode::Off
            };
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
            if args.kart.is_none() && config.kart.is_none() && p.equipment.kart_item_id.is_none() {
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
    #[serde(default = "legacy_share_era")]
    pub era: openkart_runtime::Era,
    pub mode: String,
    #[serde(default)]
    pub best: bool,
}

// Shares predating the era field always used the per-kart policy.
fn legacy_share_era() -> openkart_runtime::Era {
    openkart_runtime::Era::Peak
}

impl Share {
    pub fn command(&self) -> Result<String, String> {
        Ok(format!("openkart run --share {}", self.token()?))
    }

    pub(crate) fn token(&self) -> Result<String, String> {
        if !machine::race::portable(&serde_json::json!([
            self.track,
            self.profile.kart,
            self.profile.character,
            self.profile.equipment,
            self.mode,
            self.speed
        ])) {
            return Err("Share contains a nonportable identifier".into());
        }
        let mut race = serde_json::json!(self);
        race.as_object_mut().unwrap().remove("best");
        let encoded = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({"schema":"openkart.share/1","race":race}))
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
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Envelope {
            schema: String,
            race: Share,
        }
        if let Ok(env) = serde_json::from_slice::<Envelope>(&bytes) {
            if env.schema != "openkart.share/1" || env.race.best {
                return Err("unsupported share".into());
            }
            return Ok(env.race);
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid share: {e}"))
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
        path: PathBuf,
        #[arg(long)]
        kart: Option<String>,
        #[arg(long)]
        character: Option<String>,
        #[arg(long)]
        race_equipment: Option<PathBuf>,
        /// Deprecated. Use profile edit for existing files.
        #[arg(long)]
        force: bool,
    },
    /// Display a file or the configured profile
    Show { path: Option<PathBuf> },
    /// Edit FIELD=VALUE offline or verify appearance flags with a local pack
    #[command(hide = true)]
    Set {
        path: PathBuf,
        #[arg(value_name = "FIELD=VALUE")]
        edits: Vec<String>,
        #[command(flatten)]
        appearance: Appearance,
        #[arg(long)]
        client: Option<PathBuf>,
        #[arg(long)]
        region: Option<Region>,
        /// Skip final keyword confirmation
        #[arg(long)]
        bypass_param_confirm: bool,
    },
    /// Remove fields so lower-priority defaults apply again
    #[command(hide = true)]
    Unset {
        path: PathBuf,
        #[arg(required = true)]
        fields: Vec<String>,
    },
    /// Inspect the contents of a --share token without opening a pack
    #[command(hide = true)]
    Decode { token: String },
    /// Validate a run and print effective profile, PB eligibility and launch command
    #[command(mut_arg("screenshot", |a| a.hide(true)), mut_arg("headless", |a| a.hide(true)), mut_arg("ticks", |a| a.hide(true)))]
    #[command(hide = true)]
    Check {
        path: Option<PathBuf>,
        #[command(flatten)]
        args: RunArgs,
    },
}
pub(super) fn execute(config: Option<&Path>, cmd: ProfileCommand) -> Result<(), machine::Failure> {
    if matches!(
        cmd,
        ProfileCommand::Set { .. } | ProfileCommand::Unset { .. }
    ) {
        eprintln!(
            "Deprecated: migrate to profile edit --profile FILE with explicit selection changes."
        );
    }
    match cmd {
        ProfileCommand::Edit(args) => machine::edit(config, *args),
        cmd => legacy(config, cmd).map_err(machine::Failure::legacy),
    }
}

fn legacy(config: Option<&Path>, cmd: ProfileCommand) -> Result<(), String> {
    use ProfileCommand::*;
    match cmd {
        Edit(_) => unreachable!("handled by the direct edit entry point"),
        Use {
            profile, dry_run, ..
        } => crate::profile_use::select(&active_config_path(config)?, profile.as_deref(), dry_run),
        Init {
            path,
            kart,
            character,
            race_equipment,
            force: _,
        } => Profile {
            kart,
            character,
            equipment: race_equipment
                .as_deref()
                .map(read)
                .transpose()?
                .unwrap_or_default(),
            ..Default::default()
        }
        .create(&path),
        Show { path } => {
            let path = match path {
                Some(p) => p,
                None => ResolvedConfig::load(&active_config_path(config)?)?
                    .profile
                    .ok_or("no configured profile")?,
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&Profile::load(&path)?).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        Set {
            path,
            edits,
            appearance,
            client,
            region,
            bypass_param_confirm,
        } => {
            if edits.is_empty() && appearance.is_empty() {
                return Err("provide FIELD=VALUE or an appearance flag".into());
            }
            let (p, original) = Profile::snapshot(&path)?;
            let p = p.edit(edits, false)?;
            if appearance.is_empty() {
                p.save_changed(&path, &original).map(|_| ())
            } else {
                tune::edit_appearance(
                    config,
                    path,
                    (p, original),
                    client,
                    region,
                    appearance,
                    bypass_param_confirm,
                )
            }
        }
        Unset { path, fields } => {
            let (p, original) = Profile::snapshot(&path)?;
            p.edit(fields, true)?
                .save_changed(&path, &original)
                .map(|_| ())
        }
        Decode { token } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&Share::decode(&token)?).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        Check { path, mut args } => {
            if path.is_some() && (args.profile.is_some() || args.share.is_some() || args.no_profile)
            {
                return Err("choose one profile source".into());
            }
            args.profile = path.or(args.profile);
            args.headless = true;
            run_race(config, args, true)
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
        let mut profile: Profile =
            serde_json::from_str(r#"{"format":"openkart.profile/1"}"#).unwrap();
        profile = profile
            .edit(
                vec![
                    "character=rider".into(),
                    "skidMarkId=sample".into(),
                    "equipment.colorId=42".into(),
                ],
                false,
            )
            .unwrap();
        assert_eq!(profile.character.as_deref(), Some("rider"));
        assert_eq!(profile.equipment.color_id, Some(EquipmentItem::Id(42)));
        assert!(profile.clone().edit(vec!["invalid".into()], true).is_err());
        let cleared = profile.edit(vec!["skidMarkId".into()], true).unwrap();
        assert!(cleared.equipment.skid_mark_id.is_none());
        assert_eq!(cleared.equipment.color_id, Some(EquipmentItem::Id(42)));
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
    fn stale_legacy_edit_including_noop_preserves_new_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("player");
        Profile::default().create(&file).unwrap();
        let (mut profile, before) = Profile::snapshot(&file).unwrap();
        let newer = [before.as_slice(), b" "].concat();
        fs::write(&file, &newer).unwrap();
        for kart in [None, Some("sample".to_owned())] {
            profile.kart = kart;
            assert!(profile
                .save_changed(&file, &before)
                .unwrap_err()
                .contains("stale_revision"));
            assert_eq!(fs::read(&file).unwrap(), newer);
        }
    }

    #[test]
    fn shared_era_round_trips_and_cli_overrides_it() {
        use openkart_runtime::{Era, SpeedGrade};
        let mut doc = serde_json::json!({
            "profile": {"format": "openkart.profile/1", "kart": "sample", "character": "driver"},
            "region": "en", "track": "track", "laps": 1, "speed": "s1",
            "mode": "time-attack", "best": false
        });
        let token = |v: &serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        assert_eq!(Share::decode(&token(&doc)).unwrap().era, Era::Peak);
        let mut oversized = Share::decode(&token(&doc)).unwrap();
        oversized.track = "x".repeat(65536);
        assert!(oversized.command().is_err());
        for (old, canonical) in [
            ("evolution", "wide-pack"),
            ("evolution-plus", "wide"),
            ("adaptive", "dual"),
        ] {
            doc["era"] = old.into();
            let share = Share::decode(&token(&doc)).unwrap();
            assert_eq!(serde_json::to_value(share).unwrap()["era"], canonical);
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
            best: false,
        };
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

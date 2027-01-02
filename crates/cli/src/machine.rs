//! The versioned boundary. Legacy commands keep their own streams.
mod catalog;
mod compile;
mod contract;
mod garage;
pub(crate) mod race;
mod render;
mod replay;
pub(crate) mod settings;
pub(super) use garage::{edit, race_tuning, EditArgs};
mod documents;
pub(super) use documents::typed_object;
mod files;
use crate::Cli;
use clap::{Args, CommandFactory, Parser, Subcommand};
pub(crate) use files::{cars, migrate_player, persist, update_progress};
use serde_json::{json, Value};

use std::{
    ffi::OsString,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

// Run-only resets use the exact same field set as a saved garage reset.
pub(super) fn reset_build(
    equipment: crate::RaceEquipmentSelection,
) -> Result<crate::RaceEquipmentSelection, String> {
    let mut patch = compile::Patch::default();
    let base = crate::Profile {
        equipment,
        ..Default::default()
    };
    patch
        .reset()
        .and_then(|_| patch.finish(&base))
        .map(|(_, p)| p.equipment)
        .map_err(|e| e.message)
}

#[derive(Debug, Args)]
pub struct Transport {
    // Hide the player global. Only leaves that read YAML redeclare it.
    #[arg(long = "config", global = true, hide = true)]
    config_path: Option<PathBuf>,
    /// Emit one JSON value (default).
    #[arg(long, global = true)]
    json: bool,
    /// Never prompt (always enabled).
    #[arg(long, global = true)]
    non_interactive: bool,
}

#[derive(Debug, Subcommand)]
pub enum Machine {
    /// Validate offline content without player configuration.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Content {
        #[command(flatten)]
        transport: Transport,
        #[command(subcommand)]
        command: ContentCommand,
    },
    /// Discover commands, flags and JSON contracts offline. Try --command api.catalog.pack or --command session.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Schema {
        /// Dotted command path, e.g. api.profile.read.
        #[arg(long, value_name = "PATH")]
        command: Option<String>,
        /// Look up a versioned protocol offline.
        #[arg(long, conflicts_with = "command", value_name = "NAME/MAJOR")]
        protocol: Option<String>,
        #[command(flatten)]
        transport: Transport,
    },
    /// Non-interactive JSON APIs. Start with api catalog pack for speeds and modes. Profile reads and cross-kart tuning can use the active profile.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Api {
        #[command(flatten)]
        transport: Transport,
        #[command(subcommand)]
        command: Api,
    },
}
#[derive(Debug, Subcommand)]
pub enum ContentCommand {
    /// Check every loose file and exact leaf dependency.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Validate {
        /// Root of the loose content collection.
        dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum Api {
    /// Export static PNGs. For a live kart and character, use session --showroom.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Render {
        #[command(subcommand)]
        command: render::Render,
    },
    /// Plan and execute exact races.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Race {
        #[command(subcommand)]
        command: race::Api,
    },
    /// Portable race tokens.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Share {
        #[command(subcommand)]
        command: race::ShareApi,
    },
    /// Offline KSV metadata and poses.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Replay {
        #[command(subcommand)]
        command: replay::Api,
    },
    /// Query pack speeds, defaults, modes, assets and equipment without starting a race.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Catalog {
        #[command(subcommand)]
        command: catalog::CatalogApi,
    },
    /// Compile exact garage choices into a profile patch.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Tune {
        #[command(subcommand)]
        command: garage::TuneApi,
    },
    /// Explicit YAML files. No implicit settings.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Config {
        #[command(subcommand)]
        command: ConfigApi,
    },
    /// Read the active or specified profile. Writes require an explicit path.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Profile {
        #[command(subcommand)]
        command: ProfileApi,
    },
}

impl Machine {
    pub(super) fn accepts_config(&self) -> bool {
        matches!(
            self,
            Self::Api {
                command: Api::Config { .. }
                    | Api::Tune { .. }
                    | Api::Profile {
                        command: ProfileApi::Read { .. }
                    },
                ..
            }
        )
    }
}

#[derive(Debug, Args)]
pub struct CreateOptions {
    /// Complete document file, or - for bounded standard input.
    #[arg(long, value_name = "FILE")]
    input: PathBuf,
    /// Plan without writing or locking.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Args)]
pub struct Update {
    /// Require this exact revision, even for a no-op.
    #[arg(long, value_name = "REV")]
    if_revision: Option<String>,
    /// Plan without writing or locking.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Subcommand)]
pub enum ConfigApi {
    /// Apply a single openkart.config-patch/1 transaction.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Patch {
        /// Absolute path to the existing YAML file.
        #[arg(long = "config", value_name = "ABS")]
        config_path: PathBuf,
        /// openkart.config-patch/1 JSON file or - for standard input.
        #[arg(long)]
        input: PathBuf,
        #[command(flatten)]
        options: Update,
    },
    /// Read explicit YAML settings and their revision without following references.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Read {
        /// Explicit YAML file. Use an absolute path for writes.
        #[arg(long = "config", value_name = "FILE")]
        config_path: PathBuf,
    },
    /// Create YAML from explicit settings without opening a pack.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Create {
        /// Explicit YAML file. Use an absolute path for writes.
        #[arg(long = "config", value_name = "FILE")]
        config_path: PathBuf,
        #[command(flatten)]
        options: CreateOptions,
    },
    /// Change only the top-level profile reference in existing YAML.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    SetProfile {
        /// Explicit YAML file. Use an absolute path for writes.
        #[arg(long = "config", value_name = "FILE")]
        config_path: PathBuf,
        /// Existing profile file. Store its absolute path.
        #[arg(
            long,
            required_unless_present = "clear",
            conflicts_with = "clear",
            value_name = "FILE"
        )]
        profile: Option<PathBuf>,
        /// Remove the reference.
        #[arg(long)]
        clear: bool,
        #[command(flatten)]
        options: Update,
    },
}

// Read-only commands can follow the active profile. Mutations still require a target.
#[derive(Debug, Args)]
pub struct ProfileSource {
    /// Override the active profile and its garage. Takes priority over --config.
    #[arg(long, value_name = "FILE")]
    profile: Option<PathBuf>,
    /// YAML selecting the active profile. Defaults to OPENKART_CONFIG or ~/.openkart/config.yaml.
    #[arg(long = "config", value_name = "FILE")]
    config_path: Option<PathBuf>,
}

impl ProfileSource {
    fn resolve(&self) -> Result<PathBuf, Failure> {
        if let Some(path) = &self.profile {
            return Ok(path.clone());
        }
        let missing = || {
            Failure::new(
                3,
                "not_found",
                "No active profile. Use --profile FILE or configure a profile",
                Some("--profile"),
            )
        };
        let path = crate::active_config_path(self.config_path.as_deref()).map_err(|_| missing())?;
        // Apply the same file type, path and size checks as other machine reads.
        let invalid = || {
            Failure::new(
                4,
                "invalid_config",
                "Cannot read active profile settings",
                Some("--config"),
            )
        };
        if files::check(&path, "--config", false)?.is_none() {
            return Err(missing());
        }
        let bytes = files::input(&path, "--config", None)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        let config = crate::config::ConfigFile::parse(text, &path).map_err(|_| invalid())?;
        crate::ResolvedConfig::from_file(&path, Some(&config))
            .map_err(|_| invalid())?
            .profile
            .ok_or_else(missing)
    }
}

#[derive(Debug, Subcommand)]
pub enum ProfileApi {
    /// Read the active or specified profile, its selected garage build and revision.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Read {
        #[command(flatten)]
        source: ProfileSource,
    },
    /// Create a profile from JSON. Partial profiles are valid.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Create {
        /// Absolute path for the new profile JSON file.
        #[arg(long, value_name = "FILE")]
        profile: PathBuf,
        #[command(flatten)]
        options: CreateOptions,
    },
    /// Apply a typed set/unset patch to one profile offline.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Patch {
        /// Absolute path to the existing profile JSON file.
        #[arg(long, value_name = "FILE")]
        profile: PathBuf,
        /// openkart.profile-patch/1 JSON file or - for standard input.
        #[arg(long, value_name = "FILE")]
        input: PathBuf,
        #[command(flatten)]
        options: Update,
    },
}

// Codes belong to the protocol. Avoid deriving them from OS errors or messages.
const EXITS: [&str; 7] = [
    "success",
    "internal",
    "usage",
    "lookup",
    "validation",
    "conflict",
    "io",
];
#[derive(Debug)]
pub(super) struct Failure {
    status: u8,
    code: &'static str,
    pub(super) message: String,
    field: Option<String>,
    candidates: Vec<Value>,
    committed: bool,
}
impl Failure {
    fn new(
        status: u8,
        code: &'static str,
        message: impl Into<String>,
        field: Option<&'static str>,
    ) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            field: field.map(str::to_owned),
            candidates: vec![],
            committed: false,
        }
    }
    pub(super) fn usage(message: &str) -> Self {
        Self::new(2, "usage", message, None)
    }
    pub(super) fn legacy(message: String) -> Self {
        Self::new(1, "legacy", message, None)
    }
    fn report(self, command: Option<&str>) -> ExitCode {
        if let Some(command) = command {
            let mut error = json!({"schema":"openkart.error/1","command":command.split('.').collect::<Vec<_>>(),
                "code":self.code,"exitCode":self.status,"field":self.field,"message":self.message,
                "retryable":false,"committed":self.committed});
            if !self.candidates.is_empty() {
                error["candidates"] = json!(self.candidates);
            }
            let _ = writeln!(io::stderr().lock(), "{error}");
        } else {
            eprintln!("openkart: {}", self.message);
            for candidate in self.candidates {
                eprintln!("{candidate}");
            }
        }
        ExitCode::from(self.status)
    }
}

fn leaves(cmd: &clap::Command, path: &str, output: &mut Vec<Value>) {
    if !cmd.has_subcommands() {
        let protocol = matches!(path, "schema" | "content.validate") || path.starts_with("api.");
        let mut entry = json!({"path":path,"summary":cmd.get_about().map(ToString::to_string),"protocol":if protocol {"openkart.cli/1"}else{"legacy"}});
        if path == "session" {
            entry["eventSchema"] = json!(crate::session::SCHEMA);
        }
        output.push(entry);
    }
    for sub in cmd
        .get_subcommands()
        .filter(|s| s.get_name() != "help" && !s.is_hide_set())
    {
        let name = if path.is_empty() {
            sub.get_name().to_owned()
        } else {
            format!("{path}.{}", sub.get_name())
        };
        leaves(sub, &name, output)
    }
}

pub(super) fn command_tree() -> (clap::Command, Vec<Value>) {
    let mut root = Cli::command();
    root.build();
    let mut commands = Vec::new();
    leaves(&root, "", &mut commands);
    (root, commands)
}

fn schema(name: Option<&str>) -> Result<Value, Failure> {
    let (root, commands) = command_tree();
    let Some(path) = name else {
        return Ok(
            json!({"schema":"openkart.cli/1","version":env!("CARGO_PKG_VERSION"),
            "commands":commands,"exitCodes":EXITS,"errorSchema":"openkart.error/1"}),
        );
    };
    let Some(entry) = commands.iter().find(|e| e["path"] == path) else {
        let children = commands
            .iter()
            .filter_map(|entry| entry["path"].as_str())
            .filter(|name| {
                name.strip_prefix(path)
                    .is_some_and(|rest| rest.starts_with('.'))
            })
            .collect::<Vec<_>>();
        let hint = if children.is_empty() {
            "Unknown command path. Run openkart schema for valid paths".to_string()
        } else {
            format!("Choose a leaf command: {}", children.join(", "))
        };
        return Err(Failure::new(3, "not_found", hint, Some("--command")));
    };
    let machine = entry["protocol"] == "openkart.cli/1";
    let mut leaf = &root;
    for part in path.split('.') {
        leaf = leaf.find_subcommand(part).ok_or_else(|| {
            Failure::new(1, "internal_error", "Inconsistent command registry", None)
        })?;
    }
    let mut args = Vec::new();
    for arg in leaf.get_arguments() {
        let id = match arg.get_id().as_str() {
            "tune_kart_item_id" => "kart_item_id",
            other => other,
        };
        // Config commands require a path, while profile queries can use the active YAML.
        let explicit_config = id == "config_path" && path.starts_with("api.config.");
        if (arg.is_hide_set() && !explicit_config) || matches!(id, "help" | "version") {
            continue;
        }
        let name = arg
            .get_long()
            .map(|s| format!("--{s}"))
            .unwrap_or_else(|| id.to_owned());
        let equipment_input = id == "race_equipment" && path != "profile.init";
        let kind = if id == "render_fps" {
            "integer"
        } else if id == "rate" {
            "number"
        } else if (machine && id == "input") || equipment_input || id == "plan" {
            "pathOrStdin"
        } else if !arg.get_action().takes_values() {
            "boolean"
        } else if arg.get_value_parser().type_id()
            == clap::builder::ValueParser::path_buf().type_id()
        {
            "path"
        } else if matches!(
            id,
            "ticks"
                | "at_ms"
                | "rider"
                | "events_v1"
                | "control_v1"
                | "input_v1"
                | "width"
                | "height"
                | "laps"
                | "kart_item_id"
                | "flying_pet"
                | "rider_color"
                | "limit"
                | "offset"
        ) {
            "integer"
        } else {
            "string"
        };
        let mut field = json!({"name":name,"type":kind,"required":arg.is_required_set(),
            "repeatable":matches!(arg.get_action(),clap::ArgAction::Append)});
        if let Some(help) = arg.get_help() {
            field["description"] = json!(help.to_string());
        }
        // The CLI enum spans packs. Point launchers at the selected pack's choices.
        if matches!(path, "run" | "session" | "share.make") {
            let source = match id {
                "speed" => Some(("speeds", Some("defaultSpeed"))),
                "era" => Some(("eras", Some("defaultEra"))),
                "mode" => Some(("modes", None)),
                _ => None,
            };
            if let Some((values, default)) = source {
                field["valuesFrom"] = json!({"command":"api.catalog.pack","field":values});
                if let Some(key) = default {
                    field["valuesFrom"]["defaultField"] = json!(key);
                }
            }
        }
        if let Some(index) = arg.get_index() {
            field["position"] = json!(index);
        }
        let conflicts = crate::preflight::conflicts(leaf, arg);
        if !conflicts.is_empty() {
            field["conflictsWith"] = json!(conflicts);
        }
        let requires = match id {
            "events_scope" | "events_extra" | "events_hz" | "control_v1" => Some("--events-v1"),
            "input_v1" => Some("--control-v1"),
            "tier" => Some("--tunes"),
            "points" => Some("--skills"),
            "ticks" if matches!(path, "run" | "session") => Some("--headless"),
            _ => None,
        };
        if let Some(other) = requires {
            field["requires"] = json!([other]);
        }
        if id == "records" {
            field["default"] = json!("local");
            field["scriptDefault"] = json!("off");
            if path == "session" {
                field["controlledDefault"] = json!("off");
            }
        }
        if id == "mode" {
            field["enum"] = json!(crate::RaceMode::SUPPORTED)
        }
        if id == "speed" {
            field["enum"] = json!(openkart_runtime::SpeedGrade::ALL.map(|s| s.as_str()))
        }
        if id == "rider" {
            field["default"] = json!(0)
        }
        if id == "era" {
            field["default"] = json!(openkart_runtime::Era::Auto);
        }
        let choices = arg.get_possible_values();
        if !choices.is_empty() {
            field["enum"] = json!(choices.iter().map(|v| v.get_name()).collect::<Vec<_>>());
        }
        match id {
            "ticks" | "laps" | "width" | "height" | "at_ms" | "rider" | "rider_color"
            | "kart_item_id" | "flying_pet" => {
                field["minimum"] = json!(u32::from(matches!(
                    id,
                    "ticks" | "laps" | "width" | "height"
                )));
                field["maximum"] = json!(match id {
                    "width" | "height" => crate::config::MAX_WINDOW_SIZE,
                    "rider" => 7,
                    "kart_item_id" | "flying_pet" => u16::MAX.into(),
                    _ => u32::MAX,
                });
            }
            "render_fps" => {
                field["minimum"] = json!(15);
                field["maximum"] = json!(360);
            }
            "rate" => {
                field["minimum"] = json!(0.1);
                field["maximum"] = json!(8.);
            }
            "showroom" => {
                field["requiresOneOf"] = json!(["--client", "--content"]);
                field["requires"] = json!(["--kart", "--character", "--preview-v1", "--control-v1"])
            }
            "replay" | "plan" | "one_shot" => {
                field["requiresOneOf"] = json!(["--client", "--content"])
            }
            "race_equipment" if equipment_input => {
                field["protocol"] = json!("openkart.race-equipment/1");
                field["stdin"] = json!({"value":"-","maxBytes":files::LIMIT,"terminal":false});
            }
            _ => {}
        }
        if path.starts_with("api.catalog.") {
            match id {
                "limit" => {
                    let export = path.ends_with(".export");
                    field["default"] = json!(if export {
                        catalog::MAX_ITEMS
                    } else {
                        usize::from(catalog::PAGE_DEFAULT)
                    });
                    field["minimum"] = json!(1);
                    field["maximum"] = json!(if export {
                        catalog::MAX_ITEMS
                    } else {
                        usize::from(catalog::PAGE_LIMIT)
                    });
                }
                "offset" => {
                    field["default"] = json!(0);
                    field["minimum"] = json!(0);
                }
                "category" => {
                    field["enum"] = json!(crate::EquipmentSlot::ALL
                        .into_iter()
                        .flat_map(|s| s.categories().iter().map(|x| x.0))
                        .collect::<Vec<_>>())
                }
                _ => {}
            }
        }
        args.push(field);
    }
    let mut result = json!({"schema":"openkart.cli-command/1","command":path.split('.').collect::<Vec<_>>(),
        "protocol":entry["protocol"],"summary":entry["summary"],"flags":args});
    if matches!(path, "run" | "session" | "share.make") {
        result["oneShot"] = json!({"flag":"--one-shot","interactive":false,"records":"off","ghost":"off",
            "config":false,"profile":"explicitOnly","rememberedChoices":false});
        result["equipment"] = json!({"protocol":"openkart.race-equipment/1","row":"kartItemId",
            "rowInference":"uniqueOnly","inferRowFor":["--parts","--level","--flying-pet"],"parts":"top or SLOT=ID,...","level":"max or number"});
    }
    if path == "share.make" {
        result["stdout"] = json!({"format":"text","value":"shareToken","lines":1});
    } else if path == "share.decode" {
        result["stdout"] = json!({"format":"json","schema":"openkart.race-spec/1"});
    }
    if path == "run" {
        result["dryRun"] = json!({"flag":"--dry-run", "records":"off", "writes":[],
            "desktopVerified":false, "advancesTicks":false, "stdout":"json",
            "selectedParts":"itemId, tier and rarity by slot for --parts, otherwise null",
            "sources":"config status and winning input selectors before equipment resolution",
            "scope":"local drivers, sharing, KSV rider count and launch record access"});
        result["story"] = json!({"readOnly":["list","list:CHAPTER","list:CHAPTER:STEP"],
            "queryField":"querySelector","launchField":"levels[].launchSelector",
            "launch":"CHAPTER:STEP[:LEVEL]","defaultLevel":"0"});
        result["localPlayer"] = json!({"requiresMode":crate::preflight::LOCAL_MODE.as_str(),
            "drivers":crate::preflight::LOCAL_DRIVERS,"distinctLoadouts":crate::preflight::LOADOUTS,
            "shareable":false,"recordedRiders":crate::preflight::KSV_RIDERS});
        result["strictPlan"] = json!({"protocol":"openkart.cli/1","onlyFlags":["--client","--content","--plan"],
            "required":["--plan"],"exactlyOne":["--client","--content"],"inputSchema":"openkart.race-plan/1",
            "stdin":{"flag":"--plan","value":"-","maxBytes":files::LIMIT,"terminal":false},
            "outputSchema":"openkart.race-result/1","errorSchema":"openkart.error/1",
            "effects":{"reads":["pack","plan"],"writes":[],"records":"off","ghost":"off"}});
    }
    if matches!(
        path,
        "api.race.plan"
            | "api.race.simulate"
            | "api.race.capture"
            | "api.tune.compile"
            | "api.render.preview"
            | "replay.play"
    ) || path.starts_with("api.catalog.")
    {
        result["exactlyOne"] = json!(["--client", "--content"]);
    }
    if machine {
        result["interactive"] = json!(false);
        result["needsPack"] = json!(false);

        result["errorSchema"] = json!("openkart.error/1");
        result["error"] = json!({
            "type":"object",
            "required":["schema","exitCode","code","message","field","command","committed","retryable"],
            "properties":{
                "schema":{"const":"openkart.error/1"},
                "exitCode":{"type":"integer","minimum":1,"maximum":6},
                "code":{"type":"string"},
                "message":{"type":"string"},
                "field":{"type":["string","null"]},
                "command":{"type":"array","items":{"type":"string"}},
                "committed":{"type":"boolean"},
                "retryable":{"type":"boolean"}
            }
        });
        result["exitCodes"] = json!(EXITS);
        contract::describe(path, &mut result);
    } else if path == "update" {
        result["needsPack"] = json!(false);
        result["interactive"] = json!(false);
        result["effects"] = json!({"reads":["githubRelease","installedSkills"],
            "writes":["executable","direct-server","installedSkills"],"checkWrites":[],"skillsOnlyNetwork":false});
    } else if path == "session" {
        result["hosted"] = json!({"requires":["--events-v1","--preview-v1","--control-v1","--render-size","--render-fps"],"liveRequires":["--input-v1"],"noDriving":["--replay","--showroom"],"stability":"experimental"});
        result["eventStream"] = crate::session::contract();
        result["preview"] = crate::session::preview_contract();
        for name in ["control", "input", "hud", "edges", "wheels"] {
            result[name] = crate::session::protocol(&format!("openkart.{name}/1")).unwrap();
        }
        result["atLeastOne"] = json!(["--events-v1", "--preview-v1", "--replay"]);
        result["needsPack"] = json!(true);
    } else if path == "replay.play" {
        result["needsPack"] = json!(true);
        result["effects"] = json!({"reads":["file","pack"],"writes":[],"records":"off"});
    } else if path == "config.set" {
        let mut desc = json!({});
        contract::describe("api.config.patch", &mut desc);
        result["patch"] = desc["input"].take();
        result["output"] = desc["output"].take();
        result["jsonFlag"] = json!("--json");
        result["atLeastOne"] = json!(["--set", "--unset"]);
    } else if path == "profile.edit" {
        result["exactlyOne"] = json!(["--profile", "--default-profile"]);
        result["interactive"] = json!(false);
        result["effects"] = json!({"reads":["profile","garage"],"conditionalReads":["config","pack"],"writes":["profile","garage"],"dryRunWrites":[]});
        result["errorSchema"] = json!("openkart.error/1");
        result["outputSchemas"] = json!(["openkart.file-change/1"]);
        result["patch"] = contract::patch();
        let mut desc = json!({});
        contract::describe("api.profile.patch", &mut desc);
        result["output"] = desc["output"].take();
        result["output"]["properties"]["validation"] = json!({"enum":["offline","catalog"]});
        result["jsonFlag"] = json!("--json");
        result["candidates"] = json!({"maxItems":5,"items":{"required":["id","name","hintArgv"]}});
        result["exitCodes"] = json!(EXITS);
    } else if path == "profile.use" {
        result["effects"] = json!({"reads":["config"],"conditionalReads":["profile","garage"],"writes":["config"],"dryRunWrites":[]});
        result["exactlyOne"] = json!(["--profile", "--clear"]);
    }
    Ok(result)
}

fn validate_content(dir: &std::path::Path) -> Result<(), Failure> {
    if dir == std::path::Path::new("-") {
        return Err(Failure::new(
            2,
            "usage",
            "Expected a loose directory",
            Some("dir"),
        ));
    }
    let result = openkart_content::LooseSource::open(dir)
        .and_then(|s| s.discover())
        .and_then(|c| c.validate())
        .map_err(|e| {
            let mut failure = Failure::new(e.exit_code(), e.code, e.message, None);
            failure.field = (!e.field.is_empty()).then_some(e.field);
            failure
        })?;
    writeln!(
        io::stdout().lock(),
        "{}",
        serde_json::to_string(&result.report).unwrap()
    )
    .map_err(|_| Failure::new(6, "io_error", "Cannot write stdout", None))
}

fn emit(value: Value) -> Result<(), Failure> {
    writeln!(io::stdout().lock(), "{value}").map_err(|_| {
        let mut error = Failure::new(6, "io_error", "Cannot write stdout", None);
        error.committed = value["committed"] == true || value["artifact"].is_string();
        error
    })
}
pub(super) fn execute(command: Machine) -> Result<(), Failure> {
    let result = match command {
        Machine::Content {
            command: ContentCommand::Validate { dir },
            ..
        } => return validate_content(&dir),
        Machine::Schema {
            command, protocol, ..
        } => {
            if let Some(p) = protocol {
                contract::protocol(&p)?
            } else {
                schema(command.as_deref())?
            }
        }
        Machine::Api { command, .. } => files::execute(command)?,
    };
    emit(result)
}

// Before clap can report a parse failure, identify only the command path.
// In particular, "api" or "schema" as a value of --track is not a command.
fn protocol_path(argv: &[OsString]) -> Option<String> {
    let mut root = Cli::command();
    root.build();
    let mut cmd = &root;
    let mut path = vec![];
    let mut args = argv.iter().skip(1);
    while let Some(token) = args.next() {
        let Some(word) = token.to_str() else { break };
        if let Some(sub) = cmd.find_subcommand(word) {
            cmd = sub;
            path.push(cmd.get_name());
            continue;
        }
        let Some(flag) = word.strip_prefix("--") else {
            break;
        };
        let key = flag.split('=').next()?;
        let Some(arg) = cmd.get_arguments().find(|a| a.get_long() == Some(key)) else {
            break;
        };
        if !flag.contains('=') && arg.get_action().takes_values() {
            args.next();
        }
    }
    let dotted = path.join(".");
    match dotted.as_str() {
        "schema" | "api" | "content" | "content.validate" => Some(dotted),
        "run"
            if argv
                .iter()
                .any(|a| a == "--plan" || a.to_string_lossy().starts_with("--plan=")) =>
        {
            Some(dotted)
        }
        "profile.edit" | "config.set" if argv.iter().any(|a| a == "--json") => Some(dotted),
        _ if dotted.starts_with("api.") => Some(if cmd.has_subcommands() {
            "api".into()
        } else {
            dotted
        }),
        _ => None,
    }
}

pub fn run_cli() -> ExitCode {
    let mut argv: Vec<_> = std::env::args_os().collect();
    use std::io::IsTerminal;
    if argv.len() == 1
        && std::env::var_os("CI").is_none()
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && std::io::stderr().is_terminal()
    {
        argv.push("play".into());
    }
    // Allow the two transport switches before the machine command too.
    let prefix = argv
        .iter()
        .skip(1)
        .take_while(|s| *s == "--json" || *s == "--non-interactive")
        .count();
    if matches!(
        argv.get(1 + prefix).and_then(|s| s.to_str()),
        Some("api" | "schema" | "content")
    ) {
        argv[1..=1 + prefix].rotate_right(1);
    }
    if prefix > 0
        && argv.get(1 + prefix).is_some_and(|s| s == "profile")
        && argv.get(2 + prefix).is_some_and(|s| s == "edit")
    {
        argv[1..=2 + prefix].rotate_left(prefix);
    }
    let cli = match Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(error) => {
            let owned = protocol_path(&argv);
            let path = owned.as_deref();
            if path.is_none() || (error.exit_code() == 0 && !argv.iter().any(|s| s == "--json")) {
                let _ = error.print();
                return ExitCode::from(error.exit_code() as u8);
            }
            if error.exit_code() == 0 {
                return match schema(path.filter(|name| *name != "api")).and_then(emit) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(e) => e.report(path),
                };
            }
            let mut failure =
                Failure::usage("Invalid command arguments. Inspect openkart schema --json");
            // Only echo known flag names, never raw values or unknown options.
            use clap::error::{ContextKind, ContextValue};
            let flag = match error.get(ContextKind::InvalidArg) {
                Some(ContextValue::String(s)) => Some(s),
                Some(ContextValue::Strings(v)) => v.first(),
                _ => None,
            }
            .and_then(|s| s.split_whitespace().next());
            if let (Some(name), Some(path)) = (flag, path) {
                if let Ok(descriptor) = schema(Some(path)) {
                    if descriptor["flags"]
                        .as_array()
                        .is_some_and(|flags| flags.iter().any(|f| f["name"] == name))
                    {
                        failure.field = Some(name.to_owned())
                    }
                }
            }
            return failure.report(path);
        }
    };
    let owned = protocol_path(&argv);
    let command = owned.as_deref();
    // Propagated clap globals can otherwise silently replace a value supplied
    // on a different level. Check only after parsing and before any file I/O.
    let mut seen = std::collections::HashSet::new();
    for token in argv.iter().skip(1).take_while(|v| *v != "--") {
        let Some(name) = token.to_str().map(|s| s.split('=').next().unwrap()) else {
            continue;
        };
        if matches!(
            name,
            "--config"
                | "--json"
                | "--non-interactive"
                | "--region"
                | "--client"
                | "--content"
                | "--kart"
                | "--kart-item-id"
        ) && !seen.insert(name)
        {
            return Failure::usage(&format!("{name} must be specified only once")).report(command);
        }
    }
    if matches!(
        command,
        Some("run" | "api.race.plan" | "api.race.simulate" | "api.race.capture")
    ) {
        race::isolate_diagnostics()
    }
    // Keep the original flag spelling and all overrides for the generated run.
    if let Some(result) = crate::play::story_entry(&cli, &argv[1..]) {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => Failure::legacy(e).report(command),
        };
    }
    match crate::dispatch(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => e.report(command),
    }
}

pub(super) fn select_profile(
    path: PathBuf,
    profile: Option<PathBuf>,
    dry_run: bool,
) -> Result<(), Failure> {
    let absolute = std::path::absolute(&path).map_err(|e| Failure::legacy(e.to_string()))?;
    let value = files::update(
        absolute,
        files::Edit::SetProfile(profile.clone()),
        Update {
            if_revision: None,
            dry_run,
        },
    )?;
    let action = if value["changed"] == false {
        "Unchanged"
    } else if dry_run {
        "Would update"
    } else {
        "Updated"
    };
    println!(
        "{action} {} profile -> {}",
        path.display(),
        profile
            .as_deref()
            .and_then(std::path::Path::to_str)
            .unwrap_or("(clear)")
    );
    Ok(())
}

#[cfg(test)]
mod race_discovery {
    use super::*;

    #[test]
    fn bare_equipment_and_plan_streams_are_distinct() {
        let eq = contract::protocol("openkart.race-equipment/1").unwrap();
        let profile = contract::protocol("openkart.profile/1").unwrap();
        assert_eq!(
            eq["definition"],
            profile["definition"]["properties"]["equipment"]
        );
        let run = schema(Some("run")).unwrap();
        assert_eq!(run["protocol"], "legacy");
        assert_eq!(run["dryRun"]["advancesTicks"], false);
        assert_eq!(run["dryRun"]["writes"], json!([]));
        assert_eq!(run["localPlayer"]["requiresMode"], "time-attack");
        for (a, b) in [
            ("--share", "--local-player"),
            ("--local-player", "--share"),
            ("--one-shot", "--config"),
            ("--config", "--one-shot"),
        ] {
            let flag = run["flags"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["name"] == a)
                .unwrap();
            assert!(flag["conflictsWith"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == b));
        }
        assert_eq!(
            schema(Some("share.make")).unwrap()["stdout"]["format"],
            "text"
        );
        assert_eq!(
            schema(Some("share.decode")).unwrap()["stdout"]["format"],
            "json"
        );
        assert!(schema(Some("profile"))
            .unwrap_err()
            .message
            .contains("profile.edit"));
        assert!(schema(Some("check")).is_err());
        assert_eq!(
            run["strictPlan"]["onlyFlags"],
            json!(["--client", "--content", "--plan"])
        );
        assert_eq!(run["strictPlan"]["stdin"]["maxBytes"], files::LIMIT);
        for path in ["run", "session", "tune.show", "profile.init"] {
            let doc = schema(Some(path)).unwrap();
            let flag = |name: &str| {
                doc["flags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|f| f["name"] == name)
                    .unwrap()
            };
            if path == "profile.init" {
                assert_eq!(flag("--race-equipment")["type"], "path");
                continue;
            }
            assert_eq!(flag("--kart-item-id")["type"], "integer");
            if path != "tune.show" {
                assert_eq!(flag("--race-equipment")["protocol"], eq["protocol"]);
                assert_eq!(
                    flag("--one-shot")["requiresOneOf"],
                    json!(["--client", "--content"])
                );
                assert_eq!(doc["oneShot"]["records"], "off");
            }
        }
    }
}

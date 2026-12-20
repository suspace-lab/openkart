//! The versioned boundary. Legacy commands keep their own streams.
mod catalog;
mod compile;
mod contract;
mod garage;
pub(super) use garage::{edit, EditArgs};
mod documents;
mod files;
use crate::{Cli, Command};
use clap::{Args, CommandFactory, Parser, Subcommand};
use serde_json::{json, Value};

use std::{
    ffi::OsString,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Debug, Args)]
pub struct Transport {
    // Hide the player global. Only config leaves redeclare a required path.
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
    /// Discover implemented commands offline.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Schema {
        /// Dotted command path, e.g. api.profile.read.
        #[arg(long, value_name = "PATH")]
        command: Option<String>,
        #[command(flatten)]
        transport: Transport,
    },
    /// Exact operations with no implicit config or prompts.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Api {
        #[command(flatten)]
        transport: Transport,
        #[command(subcommand)]
        command: Api,
    },
}
#[derive(Debug, Subcommand)]
pub enum Api {
    /// Browse the explicit local pack without opening a race.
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
    /// Explicit profile files.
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
                command: Api::Config { .. },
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

#[derive(Debug, Subcommand)]
pub enum ProfileApi {
    /// Read a profile and its revision offline.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Read {
        /// Existing profile JSON file.
        #[arg(long, value_name = "FILE")]
        profile: PathBuf,
    },
    /// Create a profile from JSON. Partial profiles are valid.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Create {
        #[arg(long, value_name = "FILE")]
        profile: PathBuf,
        #[command(flatten)]
        options: CreateOptions,
    },
    /// Apply a typed set/unset patch to one profile offline.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Patch {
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
    field: Option<&'static str>,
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
            field,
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
        let protocol = path == "schema" || path.starts_with("api.");
        let mut entry =
            json!({"path":path,"protocol":if protocol {"openkart.cli/1"}else{"legacy"}});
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

fn schema(name: Option<&str>) -> Result<Value, Failure> {
    let mut root = Cli::command();
    root.build();
    let mut commands = Vec::new();
    leaves(&root, "", &mut commands);
    let Some(path) = name else {
        return Ok(
            json!({"schema":"openkart.cli/1","version":env!("CARGO_PKG_VERSION"),
            "commands":commands,"exitCodes":EXITS,"errorSchema":"openkart.error/1"}),
        );
    };
    let Some(entry) = commands.iter().find(|e| e["path"] == path) else {
        return Err(Failure::new(
            3,
            "not_found",
            "Unknown command path",
            Some("--command"),
        ));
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
        let id = arg.get_id().as_str();
        if (arg.is_hide_set() && id != "config_path")
            || matches!(id, "help" | "version")
            || (machine && id == "config_path" && !path.starts_with("api.config."))
        {
            continue;
        }
        let name = arg
            .get_long()
            .map(|s| format!("--{s}"))
            .unwrap_or_else(|| id.to_owned());
        let kind = if machine && id == "input" {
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
                | "events_v1"
                | "width"
                | "height"
                | "laps"
                | "kart_item_id"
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
        if let Some(index) = arg.get_index() {
            field["position"] = json!(index);
        }
        let conflicts = leaf
            .get_arg_conflicts_with(arg)
            .into_iter()
            .filter(|a| !a.is_hide_set() || a.get_id().as_str() == "config_path")
            .filter_map(|a| a.get_long().map(|long| format!("--{long}")))
            .collect::<Vec<_>>();
        if !conflicts.is_empty() {
            field["conflictsWith"] = json!(conflicts);
        }
        let requires = match id {
            "events_scope" => Some("--events-v1"),
            "tier" => Some("--tunes"),
            "points" => Some("--skills"),
            "ticks" if matches!(path, "run" | "session") => Some("--headless"),
            _ => None,
        };
        if let Some(other) = requires {
            field["requires"] = json!([other]);
        }
        if id == "records" {
            field["default"] = json!(if path == "profile.check" {
                "off"
            } else {
                "local"
            });
            field["scriptDefault"] = json!("off");
        }
        if id == "era" {
            field["default"] = json!(openkart_runtime::Era::Auto);
            field["acceptedAliases"] = json!(openkart_runtime::Era::ALIASES
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>());
        }
        let choices = arg.get_possible_values();
        if !choices.is_empty() {
            field["enum"] = json!(choices.iter().map(|v| v.get_name()).collect::<Vec<_>>());
        }
        if path.starts_with("api.catalog.") {
            match id {
                "limit" => {
                    let export = path.ends_with(".export");
                    field["default"] = json!(if export { catalog::MAX_ITEMS } else { 20 });
                    field["minimum"] = json!(1);
                    field["maximum"] = json!(if export { catalog::MAX_ITEMS } else { 100 });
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
        "protocol":entry["protocol"],"flags":args});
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
    } else if path == "session" {
        result["eventStream"] = crate::session::contract();
        result["preview"] = crate::session::preview_contract();
        result["atLeastOne"] = json!(["--events-v1", "--preview-v1"]);
        result["needsPack"] = json!(true);
    } else if path == "profile.edit" {
        result["exactlyOne"] = json!(["--profile", "--default-profile"]);
        result["interactive"] = json!(false);
        result["effects"] = json!({"reads":["profile"],"conditionalReads":["config","pack"],"writes":["profile"],"dryRunWrites":[]});
        result["errorSchema"] = json!("openkart.error/1");
        result["outputSchemas"] = json!(["openkart.file-change/1"]);
        result["patch"] = contract::patch();
        result["jsonFlag"] = json!("--json");
        result["candidates"] = json!({"maxItems":5,"items":{"required":["id","name","hintArgv"]}});
        result["exitCodes"] = json!(EXITS);
    } else if path == "profile.use" {
        result["exactlyOne"] = json!(["--profile", "--clear"]);
    }
    Ok(result)
}

fn emit(value: Value) -> Result<(), Failure> {
    writeln!(io::stdout().lock(), "{value}").map_err(|_| {
        let mut error = Failure::new(6, "io_error", "Cannot write stdout", None);
        error.committed = value["committed"] == true;
        error
    })
}
pub(super) fn execute(command: Machine) -> Result<(), Failure> {
    let result = match command {
        Machine::Schema { command, .. } => schema(command.as_deref())?,
        Machine::Api { command, .. } => files::execute(command)?,
    };
    emit(result)
}

// Before clap can report a parse failure, identify only the command path.
// In particular, "api" or "schema" as a value of --track is not a command.
fn protocol_path(argv: &[OsString]) -> Option<&'static str> {
    let root = Cli::command();
    let mut args = argv.iter().skip(1);
    while let Some(token) = args.next() {
        match token.to_str()? {
            "schema" => return Some("schema"),
            "profile" if argv.iter().any(|v| v == "--json") => {
                return (args.next()? == "edit").then_some("profile.edit");
            }
            "api" => {
                let mut words = args.filter(|x| *x != "--json" && *x != "--non-interactive");
                return Some(
                    match (
                        words.next().and_then(|s| s.to_str()),
                        words.next().and_then(|s| s.to_str()),
                    ) {
                        (Some("config"), Some("read")) => "api.config.read",
                        (Some("config"), Some("create")) => "api.config.create",
                        (Some("config"), Some("set-profile")) => "api.config.set-profile",
                        (Some("profile"), Some("read")) => "api.profile.read",
                        (Some("profile"), Some("create")) => "api.profile.create",
                        (Some("profile"), Some("patch")) => "api.profile.patch",
                        (Some("catalog"), Some("pack")) => "api.catalog.pack",
                        (Some("catalog"), Some("list")) => "api.catalog.list",
                        (Some("catalog"), Some("export")) => "api.catalog.export",
                        (Some("catalog"), Some("tuning")) => "api.catalog.tuning",
                        (Some("tune"), Some("compile")) => "api.tune.compile",
                        _ => "api",
                    },
                );
            }
            s => {
                let option = s.strip_prefix("--")?;
                let (key, inline) = option
                    .split_once('=')
                    .map_or((option, false), |(k, _)| (k, true));
                let flag = root.get_arguments().find(|a| a.get_long() == Some(key))?;
                if !inline && flag.get_action().takes_values() {
                    args.next()?;
                }
            }
        }
    }
    None
}

pub fn run_cli() -> ExitCode {
    let mut argv: Vec<_> = std::env::args_os().collect();
    // Allow the two transport switches before the machine command too.
    let prefix = argv
        .iter()
        .skip(1)
        .take_while(|s| *s == "--json" || *s == "--non-interactive")
        .count();
    if matches!(
        argv.get(1 + prefix).and_then(|s| s.to_str()),
        Some("api" | "schema")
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
            let path = protocol_path(&argv);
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
            if error.kind() == clap::error::ErrorKind::MissingRequiredArgument
                && path == Some("api.profile.read")
            {
                failure.field = Some("--profile");
            }
            return failure.report(path);
        }
    };
    let command = match &cli.command {
        Some(Command::Machine(Machine::Api { .. })) => protocol_path(&argv),
        Some(Command::Machine(Machine::Schema { .. })) => Some("schema"),
        Some(Command::Profile { .. }) => protocol_path(&argv),
        _ => None,
    };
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
                | "--kart"
                | "--kart-item-id"
        ) && !seen.insert(name)
        {
            return Failure::usage(&format!("{name} must be specified only once")).report(command);
        }
    }
    match crate::dispatch(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => e.report(command),
    }
}

//! The versioned, offline boundary. Legacy commands keep their own streams.
use crate::{Cli, Command, Profile};
use clap::{Args, CommandFactory, Parser, Subcommand};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Debug, Args)]
pub struct Transport {
    // Shadow the global player option so it does not appear in machine help.
    // Clap still propagates it to the root for rejection before dispatch.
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
    /// Explicit profile files.
    Profile {
        #[command(subcommand)]
        command: ProfileApi,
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
pub(super) struct Failure {
    status: u8,
    code: &'static str,
    pub(super) message: String,
    field: Option<&'static str>,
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
            let error = json!({"schema":"openkart.error/1","command":command.split('.').collect::<Vec<_>>(),
                "code":self.code,"exitCode":self.status,"field":self.field,"message":self.message,
                "retryable":false,"committed":false});
            let _ = writeln!(io::stderr().lock(), "{error}");
        } else {
            eprintln!("openkart: {}", self.message);
        }
        ExitCode::from(self.status)
    }
}

fn read_profile(path: &Path) -> Result<Value, Failure> {
    let field = Some("--profile");
    let io_error = |e: io::Error| match e.kind() {
        io::ErrorKind::NotFound => Failure::new(3, "not_found", "Profile file not found", field),
        _ => Failure::new(6, "io_error", "Cannot read profile", field),
    };
    if !fs::metadata(path).map_err(io_error)?.is_file() {
        return Err(Failure::new(
            5,
            "unsafe_target",
            "Expected a regular file",
            field,
        ));
    }
    let bytes = fs::read(path).map_err(io_error)?;
    let profile: Profile = serde_json::from_slice(&bytes).map_err(|e| {
        Failure::new(
            4,
            "invalid_document",
            format!(
                "Invalid profile at line {}, column {}",
                e.line(),
                e.column()
            ),
            field,
        )
    })?;
    let revision = format!("sha256:{:x}", Sha256::digest(&bytes));
    Ok(json!({"schema":"openkart.profile-read/1","revision":revision,"profile":profile}))
}

fn leaves(cmd: &clap::Command, path: &str, output: &mut Vec<Value>) {
    if !cmd.has_subcommands() {
        let protocol = matches!(path, "schema" | "api.profile.read");
        output.push(json!({"path":path,"protocol":if protocol {"openkart.cli/1"}else{"legacy"}}));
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
        if matches!(id, "help" | "version") || (machine && id == "config_path") {
            continue;
        }
        let name = arg
            .get_long()
            .map(|s| format!("--{s}"))
            .unwrap_or_else(|| id.to_owned());
        let kind = if !arg.get_action().takes_values() {
            "boolean"
        } else if arg.get_value_parser().type_id()
            == clap::builder::ValueParser::path_buf().type_id()
        {
            "path"
        } else if matches!(
            id,
            "ticks" | "width" | "height" | "laps" | "kart_item_id" | "rider_color"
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
            .filter_map(|a| a.get_long().map(|long| format!("--{long}")))
            .collect::<Vec<_>>();
        if !conflicts.is_empty() {
            field["conflictsWith"] = json!(conflicts);
        }
        let requires = match id {
            "tier" => Some("--tunes"),
            "points" => Some("--skills"),
            "ticks" if path == "run" => Some("--headless"),
            _ => None,
        };
        if let Some(other) = requires {
            field["requires"] = json!([other]);
        }
        let choices = arg.get_possible_values();
        if !choices.is_empty() {
            field["enum"] = json!(choices.iter().map(|v| v.get_name()).collect::<Vec<_>>());
        }
        args.push(field);
    }
    let mut result = json!({"schema":"openkart.cli-command/1","command":path.split('.').collect::<Vec<_>>(),
        "protocol":entry["protocol"],"flags":args});
    if machine {
        let read = path == "api.profile.read";
        result["interactive"] = json!(false);
        result["needsPack"] = json!(false);
        result["effects"] = json!({"reads":if read {vec!["profile"]}else{vec![]},"writes":[]});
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
        result["outputSchemas"] = if read {
            json!(["openkart.profile-read/1"])
        } else {
            json!(["openkart.cli/1", "openkart.cli-command/1"])
        };
        if read {
            result["output"] = json!({"type":"object","required":["schema","profile","revision"],
                "properties":{"schema":{"const":"openkart.profile-read/1"},"revision":{"type":"string"},
                "profile":{"type":"object","required":["format","equipment"],"properties":{
                    "format":{"const":"openkart.profile/1"},"equipment":{"type":"object"},
                    "kart":{"type":"string"},"character":{"type":"string"},"riderColor":{"type":"integer"},
                    "stockExceed":{"type":"boolean"}}}}});
        }
    } else if path == "profile.use" {
        result["exactlyOne"] = json!(["--profile", "--clear"]);
    }
    Ok(result)
}

fn emit(value: Value) -> Result<(), Failure> {
    writeln!(io::stdout().lock(), "{value}")
        .map_err(|_| Failure::new(6, "io_error", "Cannot write stdout", None))
}
pub(super) fn execute(command: Machine) -> Result<(), Failure> {
    let result = match command {
        Machine::Schema { command, .. } => schema(command.as_deref())?,
        Machine::Api {
            command:
                Api::Profile {
                    command: ProfileApi::Read { profile },
                },
            ..
        } => read_profile(&profile)?,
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
            "api" => {
                return Some(
                    if args
                        .filter(|x| *x != "--json" && *x != "--non-interactive")
                        .take(2)
                        .eq(["profile", "read"])
                    {
                        "api.profile.read"
                    } else {
                        "api"
                    },
                )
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
        Some(Command::Machine(Machine::Api { .. })) => Some("api.profile.read"),
        Some(Command::Machine(Machine::Schema { .. })) => Some("schema"),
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

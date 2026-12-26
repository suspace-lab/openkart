//! OpenKart command-line interface: persistent config, local-pack listing,
//! display-name resolution, and native/headless race execution.
pub mod config;
mod content;
mod machine;
pub use machine::run_cli;
mod params;
pub mod preflight;
mod profile;
mod profile_use;
mod room;
mod search;
mod selection;
mod session;
mod skills;
mod tune;

use profile::{Profile, Share};
use selection::{race_loadout, KartChoice};

use clap::{builder::TypedValueParser, Args, Parser, Subcommand};
use config::{
    active_config_path, ensure_supported_ghost, ensure_supported_mode, init_config, Antialiasing,
    CliOverrides, InitOptions, ResolvedConfig,
};
use openkart_runtime::{
    list_equipment, AntialiasingMode, AssetEntry, AssetKind, Catalog, DesktopOptions,
    EquipmentItem, EquipmentSlot, Race, RaceEquipmentSelection, RaceMode, RaceOptions, RacePack,
    Region,
};
use search::filter_entries;
use std::path::{Path, PathBuf};

/// Run an OpenKart race using a local Data pack.
#[derive(Debug, Parser)]
#[command(
    name = "openkart",
    version,
    about = "Run and explore OpenKart races using a local Data pack",
    mut_arg("plan",|a|a.hide(true)),
    arg_required_else_help = true
)]
pub struct Cli {
    /// YAML config for player commands and api config.
    #[arg(long = "config", global = true, value_name = "PATH")]
    pub config_path: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,

    /// Shorthand for `openkart run` when no subcommand is given
    #[command(flatten)]
    pub run: RunArgs,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(flatten)]
    Machine(machine::Machine),
    /// Read or install the bundled OpenKart agent skill offline.
    Skills {
        #[arg(long = "config", global = true, hide = true)]
        config_path: Option<PathBuf>,
        #[command(subcommand)]
        command: skills::Action,
    },
    /// Watch a local KSV without entering a race.
    Replay {
        #[command(subcommand)]
        command: Player,
    },
    /// Run a race from the local pack
    Run {
        /// Emit JSON without launching, advancing ticks or writing records. Inspect sources for inheritance, selectedParts for item IDs and tiers, and scope for live effects.
        #[arg(long, conflicts_with_all = ["story", "connect", "plan", "screenshot"])]
        dry_run: bool,
        #[command(flatten)]
        args: RunArgs,
    },
    /// Create or decode a portable race token.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Share {
        #[command(subcommand)]
        command: machine::race::PlayerShare,
    },
    /// Run a race with events, GPU preview or explicit desktop control.
    #[command(after_help = include_str!("../help/session.zh-CN.md"), mut_args(RunArgs::session_help))]
    Session {
        /// Decimal inherited write descriptor (Unix) or pipe handle (Windows).
        #[arg(long, value_name = "PIPE", required_unless_present_any = ["preview_v1", "replay"])]
        events_v1: Option<usize>,
        /// Dedicated native GPU preview endpoint. See docs/integration/preview.md.
        #[arg(long, value_name = "ENDPOINT", conflicts_with = "headless")]
        preview_v1: Option<String>,
        /// Lifecycle only, or lifecycle plus driving samples.
        #[arg(long, value_enum, default_value = "drive", requires = "events_v1")]
        events_scope: session::Scope,
        #[command(flatten)]
        channels: session::Channels,
        #[command(flatten)]
        args: RunArgs,
    },
    /// Inspect vehicle performance and appearance
    Tune(tune::TuneArgs),
    /// Manage player profiles
    Profile {
        #[command(subcommand)]
        command: profile::ProfileCommand,
    },
    /// List assets and cosmetic equipment in the local pack
    List {
        /// Pack resource locale (auto, cn, kr, tw, en, zz)
        #[arg(
            id = "list_region",
            long = "region",
            global = true,
            value_name = "REGION"
        )]
        region: Option<Region>,
        #[command(subcommand)]
        kind: ListKind,
    },
    /// Create, inspect, or locate the persistent config file
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

#[derive(Debug, Default, Clone, Copy, clap::ValueEnum)]
pub enum ReplayView {
    #[default]
    Chase,
    Overview,
}

impl From<ReplayView> for openkart_runtime::viewer::ReplayView {
    fn from(view: ReplayView) -> Self {
        match view {
            ReplayView::Chase => Self::Chase,
            ReplayView::Overview => Self::Overview,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Player {
    /// Play, pause, scrub and switch riders.
    #[command(after_help=include_str!("../help/session.zh-CN.md"))]
    Play {
        /// Local KSV replay file.
        file: PathBuf,
        /// Local Data directory containing aaa.pk.
        #[arg(long, required_unless_present = "content", conflicts_with = "content")]
        client: Option<PathBuf>,
        /// Loose or packed content v1 directory.
        #[arg(long, required_unless_present = "client")]
        content: Option<PathBuf>,
        /// Resource locale for names and item lookup.
        #[arg(long)]
        region: Option<Region>,
        /// Playback position in milliseconds.
        #[arg(long, default_value_t = 0)]
        at_ms: u32,
        /// Follow the selected rider or show the whole track.
        #[arg(long, value_enum, default_value = "chase")]
        view: ReplayView,
        /// Playback speed multiplier from 0.1 to 8.
        #[arg(long,default_value="1",value_parser=session::rate)]
        rate: f64,
        /// Desktop vertical sync (default on). Off may tear or fall back.
        #[arg(long, value_enum)]
        vsync: Option<Vsync>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum RecordMode {
    Local,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum Vsync {
    On,
    Off,
}

#[derive(Debug, Default, PartialEq, Args)]
pub struct RunArgs {
    /// Static content v1 directory (loose or packed). Use run --dry-run to validate.
    #[arg(
        long,
        value_name = "DIR",
        conflicts_with = "client",
        group = "race_source"
    )]
    pub content: Option<PathBuf>,
    /// Join a direct room in the native window. The invitation fixes the starting slot.
    #[arg(
        long, value_name = "HOST:PORT", requires_all = ["invite", "pin", "track"],
        conflicts_with_all = [
            "local_player", "story", "plan", "share", "headless", "screenshot",
            "profile", "race_equipment", "speed", "era", "laps",
            "mode", "ghost", "record", "records", "records_dir", "region", "p872_stock",
            "rider_color", "skid_mark", "exhaust", "tail_light", "wrap", "color", "plate", "decal"
        ]
    )]
    pub connect: Option<String>,
    /// Writable driver or spectator invitation. Keep this file private.
    #[arg(long, value_name = "FILE", requires = "connect")]
    pub invite: Option<PathBuf>,
    /// Server certificate fingerprint verified out of band.
    #[arg(long, value_name = "HEX", requires = "connect")]
    pub pin: Option<String>,
    /// Use the same rules file as the room.
    #[arg(long, value_name = "FILE", requires = "connect")]
    pub rules: Option<PathBuf>,
    /// Add a second driver on the numeric keypad (8/5/4/6, 7 drift, 9 boost, 0 reset). Both use the same kart, character and equipment. No independent second loadout.
    #[arg(long,conflicts_with_all=["story","headless","plan","share"])]
    pub local_player: bool,
    /// Read only with list, list:CHAPTER or list:CHAPTER:STEP. CHAPTER:STEP[:LEVEL] launches a mission. Use the returned selectors.
    #[arg(long,value_name="list[:CHAPTER[:STEP]]|play|audit|CHAPTER|CHAPTER:STEP[:LEVEL]", conflicts_with_all=["plan","share","track","laps","mode","ghost","record"])]
    pub story: Option<String>,
    /// Drive a local story test with steering inputs. Never writes competitive records.
    #[arg(long,requires_all=["story","headless"])]
    pub story_drive: bool,
    /// Observe a natural story result with no input.
    #[arg(long,requires_all=["story","headless"],conflicts_with="story_drive")]
    pub story_idle: bool,
    /// Use built-in settings and explicit race options. Requires --client or --content. Skip YAML, default profile, remembered choices, ghosts and PBs. Only use explicitly requested --profile or --record files.
    #[arg(long, requires = "race_source", conflicts_with_all = ["config_path","records_dir","story","connect","plan","screenshot"])]
    pub one_shot: bool,
    /// Use --plan FILE (or - for piped JSON, 1 MiB) with --client or --content. No config, ghosts or PBs.
    #[arg(long)]
    pub plan: Option<PathBuf>,
    /// Use this player profile instead of the configured profile. Swapping karts retains upgrades unless --no-inherited-performance is set
    #[arg(long, conflicts_with_all=["share","no_profile"])]
    pub profile: Option<PathBuf>,
    /// Ignore the configured profile
    #[arg(long, conflicts_with = "share")]
    pub no_profile: bool,
    /// Ignore YAML loadout.default and loadout.byKart
    #[arg(long)]
    pub no_loadout_defaults: bool,
    /// Ignore inherited kart upgrades for this race. Keep the driver, pets and cosmetics. Explicit race equipment still applies.
    #[arg(long, conflicts_with_all=["connect","plan","share","story"])]
    pub no_inherited_performance: bool,
    /// Replay a single race selection, without controls, display settings or a second driver. Use --one-shot with the same --client or --content to skip local settings and records.
    #[arg(long, value_name = "TOKEN")]
    pub share: Option<String>,
    /// Local Data directory containing aaa.pk and its archives
    #[arg(long, value_name = "PATH", group = "race_source")]
    pub client: Option<PathBuf>,
    /// Pack resource locale (auto, cn, kr, tw, en, zz)
    #[arg(long, value_name = "REGION")]
    pub region: Option<Region>,
    /// Track asset ID, localized name or keyword
    #[arg(long, value_name = "TRACK")]
    pub track: Option<String>,
    /// Kart asset ID, localized name or keyword
    #[arg(long, value_name = "KART")]
    pub kart: Option<String>,
    /// Character asset ID, localized name or keyword
    #[arg(long, value_name = "CHARACTER")]
    pub character: Option<String>,
    /// Primary local driver's display nickname (defaults to openkart).
    #[arg(long, value_name = "NAME", conflicts_with_all = ["connect", "plan"])]
    pub nickname: Option<String>,
    /// Skip the final keyword confirmation (ambiguous matches still require a choice)
    #[arg(long)]
    pub bypass_param_confirm: bool,
    /// ItemTable color ID for the selected rider's suit and portrait.
    #[arg(long, value_name = "ID")]
    pub rider_color: Option<u32>,
    /// Number of laps (CLI-only override; defaults to the track's authored lap count)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub laps: Option<u32>,
    /// Speed grade (standard, s0, s1, s2, s3, s4, s5, infinite, s8, beginner, l1, l2, l3, pro, rookie). Classic packs use cn-retro or kr-retro by region. Omit to auto-select.
    /// For regular infinite boost on modern packs, use --speed standard --mode infinite-boost. Reserve --speed infinite for extra-long boosts
    #[arg(long, value_name = "GRADE")]
    pub speed: Option<String>,
    #[arg(
        long,
        value_name = "ERA",
        help_heading = "Advanced overrides",
        help = concat!(
            "Compare handling, camera and stock across eras. Default: auto by speed.\n",
            include_str!("../help/era.zh-CN.md")
        ),
        value_parser = clap::builder::PossibleValuesParser::new(
            openkart_runtime::Era::ALL.map(openkart_runtime::Era::as_str)
        ).try_map(|s| s.parse::<openkart_runtime::Era>())
    )]
    pub era: Option<openkart_runtime::Era>,
    /// Race mode (time-attack, infinite-boost)
    #[arg(long, value_name = "MODE")]
    pub mode: Option<String>,
    /// Replay off, best or a .ksv path. Use --records off to disable PB access.
    #[arg(long, value_name = "GHOST")]
    pub ghost: Option<String>,
    /// Attempt a new KSV after the first completed live race. Only the primary driver is exported, even with two local drivers. Independent of personal bests.
    #[arg(long,value_name="FILE",conflicts_with_all=["headless","screenshot","plan"])]
    pub record: Option<PathBuf>,
    /// Local PB access. Desktop defaults to local, controlled sessions to off. Scripts and captures default to off and allow read-only local access. Preflight never opens PB files.
    #[arg(long, value_enum)]
    pub records: Option<RecordMode>,
    /// Isolate records under this directory instead of OPENKART_GHOST_DIR
    #[arg(long, value_name = "DIR")]
    pub records_dir: Option<PathBuf>,
    /// Named controls profile from the config file or built-ins
    #[arg(long, value_name = "PROFILE")]
    pub controls: Option<String>,
    /// Override window width in logical pixels
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=i64::from(config::MAX_WINDOW_SIZE)))]
    pub width: Option<u32>,
    /// Override window height in logical pixels
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=i64::from(config::MAX_WINDOW_SIZE)))]
    pub height: Option<u32>,
    /// Override the configured window to fullscreen
    #[arg(long, conflicts_with = "windowed")]
    pub fullscreen: bool,
    /// Override the configured window to windowed mode
    #[arg(long, conflicts_with = "fullscreen")]
    pub windowed: bool,
    /// Desktop vertical sync (default on). Off may tear or fall back.
    #[arg(long, value_enum, conflicts_with = "headless")]
    pub vsync: Option<Vsync>,
    /// Run a fixed-tick simulation with scripted throttle and no window
    #[arg(long)]
    pub headless: bool,
    /// Maximum number of headless ticks, including countdown (requires --headless)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub ticks: Option<u32>,
    /// Save one desktop PNG to a new file and exit (run only)
    #[arg(long, value_name = "PATH", conflicts_with = "headless")]
    pub screenshot: Option<PathBuf>,
    #[cfg(feature = "capture-fixtures")]
    #[arg(long, hide = true, conflicts_with_all = ["headless", "screenshot"])]
    pub fixture_capture: Option<PathBuf>,
    /// Authorized local legacy stock JSON
    #[arg(long = "legacy-stock", value_name = "PATH")]
    pub p872_stock: Option<PathBuf>,
    /// Catalog row for this race. Omit for a unique match when using --parts, --level or --flying-pet.
    #[arg(long, conflicts_with_all=["connect","story","plan","share"])]
    pub kart_item_id: Option<u16>,
    /// Xun parts for this race. Use top or engine=ID,handle=ID,wheel=ID,booster=ID. Replaces the whole set.
    #[arg(long, conflicts_with_all=["connect","story","plan","share"])]
    pub parts: Option<String>,
    /// Xun level number or max. Keeps existing research and skills, spends no additional points.
    #[arg(long, conflicts_with_all=["connect","story","plan","share"])]
    pub level: Option<String>,
    /// Flying pet item ID for this race. Discover with api catalog list --kind equipment --category flyingPet.
    #[arg(long, value_name="ID", conflicts_with_all=["connect","story","plan","share"])]
    pub flying_pet: Option<u16>,
    /// Bare equipment JSON for this race (schema --protocol openkart.race-equipment/1). Use kartItemId for performance or pets. Pipe with - (1 MiB).
    #[arg(long, value_name = "FILE|-")]
    pub race_equipment: Option<PathBuf>,
    #[command(flatten)]
    pub appearance: Appearance,
}

#[derive(Default, Clone, Debug, PartialEq, Args)]
pub struct Appearance {
    /// Skid mark item ID, localized name or keyword
    #[arg(long)]
    pub skid_mark: Option<String>,
    /// Boost exhaust item ID, localized name or keyword
    #[arg(long)]
    pub exhaust: Option<String>,
    /// Tail-light item ID, localized name or keyword
    #[arg(long)]
    pub tail_light: Option<String>,
    /// Coating item ID, localized name or keyword
    #[arg(long)]
    pub wrap: Option<String>,
    /// Kart and rider paint ID, localized name or keyword
    #[arg(long)]
    pub color: Option<String>,
    /// Plate ID, localized name or keyword
    #[arg(long)]
    pub plate: Option<String>,
    /// Kart decal ID, localized name or keyword
    #[arg(long)]
    pub decal: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum ListKind {
    /// List available tracks
    Tracks(ListArgs),
    /// List available karts
    Karts(ListArgs),
    /// List available characters
    Characters(ListArgs),
    /// List records in an original ItemTable equipment category
    Equipment {
        /// ItemTable tag such as plate, pet, goggle or partsEngine12
        #[arg(long)]
        category: EquipmentSlot,
        #[command(flatten)]
        args: ListArgs,
    },
}

impl ListKind {
    fn asset_kind(&self) -> Option<AssetKind> {
        match self {
            Self::Tracks(_) => Some(AssetKind::Track),
            Self::Karts(_) => Some(AssetKind::Kart),
            Self::Characters(_) => Some(AssetKind::Character),
            _ => None,
        }
    }

    fn args(&self) -> &ListArgs {
        match self {
            Self::Tracks(args)
            | Self::Karts(args)
            | Self::Characters(args)
            | Self::Equipment { args, .. } => args,
        }
    }
}

#[derive(Debug, Args)]
pub struct ListArgs {
    /// List assets from a loose or packed content v1 directory.
    #[arg(long, value_name = "DIR", conflicts_with = "client")]
    pub content: Option<PathBuf>,
    /// Local Data directory containing aaa.pk and its archives
    #[arg(long, value_name = "PATH")]
    pub client: Option<PathBuf>,
    /// Search IDs and names in character order, ignoring case and separators
    #[arg(long, value_name = "QUERY")]
    pub search: Option<String>,
    /// Print machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Apply multiple settings atomically.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Set(machine::settings::Set),
    /// Write a new config file (creates parent directories)
    #[command(after_help = include_str!("../help/config-init.zh-CN.md"))]
    Init(ConfigInitArgs),
    /// Print the effective config path and resolved values
    Show,
    /// Print the active config file path
    Path,
}

#[derive(Debug, Args)]
pub struct ConfigInitArgs {
    /// Default player profile JSON
    #[arg(long)]
    pub profile: Option<PathBuf>,
    /// Local Data directory containing aaa.pk and its archives
    #[arg(
        long,
        value_name = "PATH",
        required_unless_present = "content",
        conflicts_with = "content"
    )]
    pub client: Option<PathBuf>,
    /// Loose or packed content v1 collection
    #[arg(long, value_name = "PATH", required_unless_present = "client")]
    pub content: Option<PathBuf>,
    /// Pack resource locale (auto, cn, kr, tw, en, zz)
    #[arg(long, value_name = "REGION")]
    pub region: Option<Region>,
    /// Default track asset ID or display name
    #[arg(long, value_name = "TRACK")]
    pub track: Option<String>,
    /// Default kart asset ID or display name
    #[arg(long, value_name = "KART")]
    pub kart: Option<String>,
    /// Default character asset ID or display name
    #[arg(long, value_name = "CHARACTER")]
    pub character: Option<String>,
    /// Default speed grade (standard, s0, s1, s2, s3, s4, s5, infinite, s8, beginner, l1, l2, l3, pro, rookie, auto).
    /// For regular infinite boost on modern packs, use --speed standard --mode infinite-boost. Reserve --speed infinite for extra-long boosts
    #[arg(long, value_name = "GRADE")]
    pub speed: Option<String>,
    /// Default race mode (time-attack, infinite-boost)
    #[arg(long, value_name = "MODE")]
    pub mode: Option<String>,
    /// Default ghost replay: "off", "best", or a .ksv file path
    #[arg(long, value_name = "GHOST")]
    pub ghost: Option<String>,
    /// Default active controls profile
    #[arg(long, value_name = "PROFILE")]
    pub controls: Option<String>,
    /// Default window width in logical pixels
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=4096))]
    pub width: Option<u32>,
    /// Default window height in logical pixels
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=4096))]
    pub height: Option<u32>,
    /// Start the desktop window in fullscreen
    #[arg(long)]
    pub fullscreen: bool,
    /// Default antialiasing mode (off, fxaa, smaa)
    #[arg(long, value_name = "MODE")]
    pub antialiasing: Option<String>,
}

impl RunArgs {
    fn session_help(arg: clap::Arg) -> clap::Arg {
        match arg.get_id().as_str() {
            "plan" | "screenshot" | "connect" | "invite" | "pin" | "rules" => arg.hide(true),
            _ => arg,
        }
    }

    fn share_help(arg: clap::Arg) -> clap::Arg {
        match arg.get_id().as_str() {
            "vsync" | "ticks" | "headless" | "local_player" | "nickname" => arg.hide(true),
            "content" => arg,
            _ => Self::session_help(arg),
        }
    }

    fn source_placeholder(&self) -> (&'static str, &'static str) {
        if self.content.is_some() {
            ("--content", "CONTENT")
        } else {
            ("--client", "DATA")
        }
    }

    fn share_command(&self, share: &Share) -> Result<String, String> {
        if self.one_shot {
            // A copied command must not publish the player's local client path.
            let (source, placeholder) = self.source_placeholder();
            Ok(format!(
                "openkart run --one-shot {source} {placeholder} --share {}",
                share.token()?
            ))
        } else {
            share.command()
        }
    }

    fn has_execution_options(&self) -> bool {
        self.headless
            || self.ticks.is_some()
            || self.vsync.is_some()
            || self.screenshot.is_some()
            || self.local_player
            || self.connect.is_some()
            || self.nickname.is_some()
    }
}

impl Cli {
    // Root shorthand has no defaults other than absence and false. Check before
    // dispatch, including when the library is called without the CLI binary.
    fn validate(&self) -> Result<(), &'static str> {
        let run = match &self.command {
            Some(Command::Run { args, .. }) => args,
            _ => &self.run,
        };
        // Clap propagates a global placed before a subcommand only after
        // checking that subcommand's local conflicts.
        let one_shot = match &self.command {
            Some(
                Command::Session { args, .. }
                | Command::Share {
                    command: machine::race::PlayerShare::Make(args),
                },
            ) => args.one_shot,
            _ => run.one_shot,
        };
        if one_shot && self.config_path.is_some() {
            return Err("--config cannot be used with --one-shot");
        }
        if run.connect.is_some() && run.kart.is_some() != run.character.is_some() {
            return Err("Specify both room selectors or neither");
        }
        if run.plan.is_some() && run.content.is_none() && run.client.is_none() {
            return Err("--plan requires --client or --content");
        }
        if self.run.plan.is_some()
            || matches!(&self.command,Some(Command::Session { args, .. }) if args.plan.is_some())
        {
            return Err("--plan requires run");
        }
        match &self.command {
            Some(Command::Session { args, .. }) if args.connect.is_some() => {
                return Err("--connect requires run")
            }
            Some(Command::Session { args, channels, .. })
                if args.local_player && !channels.accepts_local_driver() =>
            {
                return Err("--local-player requires a live desktop race with keyboard input")
            }
            Some(Command::Session { args, .. }) if args.screenshot.is_some() => {
                return Err("session cannot use --screenshot")
            }
            _ => {}
        }
        if self.command.is_some() && self.run.era.is_some() {
            return Err("place --era after run or session");
        }
        if self.command.is_some() && self.run != RunArgs::default() {
            return Err("run options before a subcommand would be ignored. Move them after the matching command or remove the subcommand");
        }
        if self.config_path.is_some()
            && (matches!(&self.command, Some(Command::Machine(cmd)) if !cmd.accepts_config())
                || matches!(&self.command, Some(Command::Skills { .. })))
        {
            return Err("--config requires api config or a player command");
        }
        Ok(())
    }
}

pub fn execute(cli: Cli) -> Result<(), String> {
    dispatch(cli).map_err(|e| e.message)
}

fn viewer_source(
    client: Option<PathBuf>,
    content: Option<PathBuf>,
) -> Result<openkart_runtime::viewer::Source, machine::Failure> {
    use openkart_runtime::viewer::Source;
    match (client, content) {
        (Some(path), None) => Ok(Source::Client(path)),
        (None, Some(path)) => Ok(Source::Content(path)),
        _ => Err(machine::Failure::usage(
            "Viewer requires exactly one of --client or --content",
        )),
    }
}

fn dispatch(cli: Cli) -> Result<(), machine::Failure> {
    cli.validate().map_err(machine::Failure::usage)?;
    let Cli {
        config_path,
        command,
        run,
    } = cli;
    match command {
        Some(Command::Machine(command)) => return machine::execute(command),
        Some(Command::Skills { command, .. }) => skills::execute(command),
        Some(Command::Replay {
            command:
                Player::Play {
                    file,
                    client,
                    content,
                    region,
                    at_ms,
                    view,
                    rate,
                    vsync,
                },
        }) => openkart_runtime::viewer::run_with_vsync(
            viewer_source(client, content)?,
            region.unwrap_or_default(),
            openkart_runtime::viewer::Mode::Replay {
                file,
                at_ms,
                rate,
                view: view.into(),
            },
            Default::default(),
            vsync != Some(Vsync::Off),
        ),
        Some(Command::Session {
            events_v1,
            events_scope,
            preview_v1,
            channels,
            mut args,
        }) if channels.showroom || channels.replay.is_some() => {
            use openkart_runtime::viewer::Mode;
            let (client, region, kart, character, rider_color) = (
                args.client.take(),
                args.region.take(),
                args.kart.take(),
                args.character.take(),
                args.rider_color.take(),
            );
            let source = viewer_source(client, args.content.take())?;
            let mode = if let Some(file) = channels.replay.clone() {
                if kart.is_some() || character.is_some() || rider_color.is_some() {
                    return Err(machine::Failure::usage("Playback uses recorded riders"));
                }
                Mode::Replay {
                    file,
                    view: channels.view.unwrap_or_default().into(),
                    at_ms: channels.at_ms.unwrap_or(0),
                    rate: channels.rate.unwrap_or(1.),
                }
            } else {
                Mode::Showroom {
                    kart: kart.clone().unwrap(),
                    character: character.clone().unwrap(),
                    color: rider_color,
                }
            };
            let vsync = args.vsync.take() != Some(Vsync::Off);
            if args != RunArgs::default() || config_path.is_some() {
                return Err(machine::Failure::usage(
                    "Unexpected race or window options in viewer",
                ));
            }
            session::run(
                events_v1,
                events_scope,
                preview_v1,
                channels.topics().map_err(machine::Failure::usage)?,
                channels,
                false,
                |outputs| {
                    openkart_runtime::viewer::run_with_vsync(
                        source,
                        region.unwrap_or_default(),
                        mode,
                        outputs,
                        vsync,
                    )?;
                    Ok(session::Receipt {
                        outcome: openkart_runtime::Outcome::Quit,
                        written: Ok(()),
                    })
                },
            )
        }
        Some(Command::Session {
            events_v1,
            events_scope,
            channels,
            preview_v1,
            args,
        }) => session::run(
            events_v1,
            events_scope,
            preview_v1,
            channels.topics().map_err(machine::Failure::usage)?,
            channels,
            args.headless,
            |outputs| {
                launch_race(config_path.as_deref(), args, outputs, None)?
                    .ok_or_else(|| "missing race outcome".into())
            },
        ),
        Some(Command::Config {
            command: ConfigCommand::Set(args),
        }) => return machine::settings::player(config_path, args),
        Some(Command::Run {
            dry_run: true,
            args,
        }) => launch_race(
            config_path.as_deref(),
            args,
            Default::default(),
            Some(Preflight::Run),
        )
        .map(|_| ()),
        Some(Command::Run { args, .. }) if args.plan.is_some() => {
            return machine::race::run(args, config_path)
        }
        Some(Command::Share { command }) => {
            return machine::race::player(config_path.as_deref(), command)
        }
        Some(Command::Run { args, .. }) => run_race(config_path.as_deref(), args),
        Some(Command::Tune(args)) => tune::execute(config_path.as_deref(), args),
        Some(Command::Profile { command }) => {
            return profile::execute(config_path.as_deref(), command)
        }
        Some(Command::List { kind, region }) => run_list(config_path.as_deref(), &kind, region),
        Some(Command::Config { command }) => run_config(config_path.as_deref(), command),
        None => run_race(config_path.as_deref(), run),
    }
    .map_err(machine::Failure::legacy)
}

fn no_client_error() -> String {
    "no client pack configured: pass --client <PATH> or --content <PATH> for this invocation. \
     Use `openkart config init --client <PATH>` or `openkart config init --content <PATH>` \
     only if the player asks to save defaults."
        .to_owned()
}

fn run_config(config_flag: Option<&Path>, command: ConfigCommand) -> Result<(), String> {
    let path = active_config_path(config_flag)?;
    match command {
        ConfigCommand::Set(_) => unreachable!(),
        ConfigCommand::Path => {
            println!("{}", path.display());
            Ok(())
        }
        ConfigCommand::Show => {
            let resolved = ResolvedConfig::load(&path)?;
            print!("{}", resolved.show_yaml()?);
            Ok(())
        }
        ConfigCommand::Init(args) => {
            let options = InitOptions {
                profile: args.profile,
                client: args.client.unwrap_or_default(),
                content: args.content,
                region: args.region,
                track: args.track,
                kart: args.kart,
                character: args.character,
                speed: args.speed,
                mode: args.mode,
                ghost: args.ghost,
                controls: args.controls,
                width: args.width,
                height: args.height,
                fullscreen: Some(args.fullscreen).filter(|value| *value),
                antialiasing: args.antialiasing,
            };
            init_config(&path, &options)?;
            println!("wrote {}", path.display());
            Ok(())
        }
    }
}

fn run_list(
    config_flag: Option<&Path>,
    kind: &ListKind,
    region: Option<Region>,
) -> Result<(), String> {
    let args = kind.args();
    // With both selectors supplied, inspection needs no ambient player settings.
    let resolved = if config_flag.is_none()
        && region.is_some()
        && (args.client.is_some() || args.content.is_some())
    {
        ResolvedConfig::from_file(Path::new(""), None)?
    } else {
        ResolvedConfig::load(&active_config_path(config_flag)?)?
    };
    let region = region.unwrap_or(resolved.region);
    if let Some(root) = args
        .content
        .as_ref()
        .or(resolved.content.as_ref().filter(|_| args.client.is_none()))
    {
        return print_entries(args, &content::list(root, kind, region)?);
    }
    let client = args
        .client
        .clone()
        .or(resolved.client)
        .ok_or_else(no_client_error)?;
    let pack_error = |err| format!("cannot read local pack {}: {err}", client.display());
    let rows = if let ListKind::Equipment { category, .. } = kind {
        list_equipment(&client, region, *category).map_err(pack_error)?
    } else {
        let catalog = Catalog::load_with_region(&client, region).map_err(pack_error)?;
        catalog
            .entries(kind.asset_kind().expect("asset list kind"))
            .to_vec()
    };
    print_entries(args, &rows)
}
fn print_entries(args: &ListArgs, rows: &[AssetEntry]) -> Result<(), String> {
    let entries = filter_entries(rows, args.search.as_deref());
    if args.json {
        println!(
            "{}",
            serde_json::to_string(&entries).map_err(|err| err.to_string())?
        );
    } else {
        print!("{}", render_list(&entries));
    }
    Ok(())
}

fn render_list(entries: &[&AssetEntry]) -> String {
    let width = entries
        .iter()
        .map(|entry| entry.id.len())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for entry in entries {
        match &entry.name {
            Some(name) => out.push_str(&format!("{:<width$}  {name}\n", entry.id)),
            None => out.push_str(&format!("{}\n", entry.id)),
        }
    }
    out
}

fn run_race(config_flag: Option<&Path>, args: RunArgs) -> Result<(), String> {
    launch_race(config_flag, args, Default::default(), None)?.map_or(Ok(()), |r| r.written)
}

fn records_policy(
    args: &RunArgs,
    ghost: &openkart_runtime::GhostMode,
) -> Result<openkart_runtime::Records, String> {
    use openkart_runtime::{GhostMode, Records};
    let off = args.records == Some(RecordMode::Off);
    let script = args.headless || args.screenshot.is_some();
    let enabled = !off && (!script || args.records == Some(RecordMode::Local));
    if !enabled && matches!(ghost, GhostMode::Best) {
        return Err("--ghost best requires --records local".into());
    }
    Ok(if !enabled || matches!(ghost, GhostMode::Path(_)) {
        Records::Disabled
    } else if script || args.local_player {
        Records::ReadOnly(args.records_dir.clone())
    } else {
        Records::ReadWrite(args.records_dir.clone())
    })
}

const DEFAULT_TICKS: u32 = 300;

enum Preflight {
    Run,
    Share,
}

fn validate_capture(args: &RunArgs) -> Result<(), String> {
    if let Some(path) = &args.screenshot {
        match std::fs::symlink_metadata(path) {
            Ok(_) => return Err("--screenshot target already exists".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        if !path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .is_dir()
        {
            return Err("--screenshot requires an existing parent directory".into());
        }
    }
    Ok(())
}

fn launch_race(
    config_flag: Option<&Path>,
    mut args: RunArgs,
    outputs: openkart_runtime::session::Outputs,
    preflight: Option<Preflight>,
) -> Result<Option<session::Receipt>, String> {
    let explicit = preflight::Explicit::from(&args);
    let mut yaml = None;
    let mut resolved = if args.one_shot {
        #[cfg(feature = "capture-fixtures")]
        if args.fixture_capture.is_some() {
            return Err("--one-shot cannot capture fixtures".into());
        }
        if args.records.is_some_and(|r| r != RecordMode::Off)
            || args.ghost.as_deref().is_some_and(|g| g != "off")
        {
            return Err("--one-shot requires records and ghosts off".into());
        }
        args.records = Some(RecordMode::Off);
        args.ghost = Some("off".into());
        ResolvedConfig::from_file(Path::new(""), None)?
    } else {
        let path = active_config_path(config_flag)?;
        if matches!(preflight, Some(Preflight::Run)) {
            let text = config::config_text(&path)?;
            let file = text
                .as_deref()
                .map(|s| config::ConfigFile::parse(s, &path))
                .transpose()?;
            yaml = text
                .as_deref()
                .map(serde_yaml::from_str)
                .transpose()
                .map_err(|e| e.to_string())?;
            ResolvedConfig::from_file(&path, file.as_ref())?
        } else {
            ResolvedConfig::load(&path)?
        }
    };
    if args.client.is_none() && args.content.is_none() {
        args.content = resolved.content.clone();
    }
    if args.ticks == Some(0) {
        return Err("--ticks must be positive".into());
    }
    let check = preflight.is_some();
    let room_rules = if args.connect.is_some() {
        #[cfg(feature = "capture-fixtures")]
        if args.fixture_capture.is_some() {
            return Err("Invitations cannot use capture fixtures".into());
        }
        if check
            || outputs.remote.is_some()
            || outputs.hosted.is_some()
            || outputs.observer.is_some()
        {
            return Err("Direct invitations require a native run window".into());
        }
        Some(room::configure(&mut args)?)
    } else {
        None
    };
    let headless_requested = args.headless;
    if let Some(path) = &args.record {
        if matches!(preflight, Some(Preflight::Share)) {
            return Err("--record requires a live race".into());
        }
        // Check without creating files. Export still uses exclusive creation at finish.
        match path.symlink_metadata() {
            Ok(_) => return Err("--record target already exists; choose a new file".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot inspect --record target: {e}")),
        }
    }
    #[cfg(feature = "capture-fixtures")]
    if let Some(path) = args.fixture_capture.clone() {
        if check || outputs.observer.is_some() || outputs.preview.is_some() {
            return Err("capture fixtures require a standalone run".into());
        }
        args.screenshot = Some(path);
        args.records = Some(RecordMode::Off);
    }
    validate_capture(&args)?;
    if args.ticks.is_some() && !headless_requested {
        return Err("--ticks requires --headless".into());
    }

    let profile = if let Some((_, rules, _)) = &room_rules {
        // Only the room supplies equipment. Keep local profiles and stored
        // loadouts out of both the renderer and the network worker.
        resolved.loadout = None;
        rules.equipment().map(|equipment| Profile {
            equipment,
            ..Profile::default()
        })
    } else {
        Profile::prepare(&mut args, &mut resolved)?
    };
    let fullscreen = if args.fullscreen {
        Some(true)
    } else if args.windowed {
        Some(false)
    } else {
        None
    };
    let mut request = resolved.with_cli_overrides(&CliOverrides {
        client: args.client.as_deref(),
        region: args.region,
        track: args.track.as_deref(),
        kart: args.kart.as_deref(),
        character: args.character.as_deref(),
        laps: args.laps,
        speed: args.speed.as_deref(),
        mode: args.mode.as_deref(),
        ghost: args.ghost.as_deref(),
        controls: args.controls.as_deref(),
        width: args.width,
        height: args.height,
        fullscreen,
    })?;
    // Only the bound resource provider may supply mission scripts or room defaults.
    if args.content.is_some() {
        request.client = None;
    }
    if args.connect.is_some() {
        request.laps = args.laps;
    }
    if let Some(id) = &args.story {
        let data = request
            .client
            .as_deref()
            .ok_or("Missing mission catalog and scenario actors")?;
        if let Some(query) = id.strip_prefix("list:") {
            let (chapter, step) = query
                .split_once(':')
                .map_or((query, None), |(c, s)| (c, Some(s)));
            let mut menu = openkart_runtime::story::list(data, request.region, Some(chapter))?;
            if let Some(step) = step {
                menu.retain(|r| r["id"] == step);
                if menu.is_empty() {
                    return Err(format!(
                        "unknown story step; use --story list:{chapter} to list IDs"
                    ));
                }
            }
            write_summary(std::io::stdout().lock(), &menu)?;
            return Ok(None);
        }
        if id == "audit" {
            let audit = openkart_runtime::story::audit(data, request.region)?;
            write_summary(std::io::stdout().lock(), &audit)?;
            return Ok(None);
        }
        let mut chosen = id.clone();
        if chosen == "play" {
            let chapters = openkart_runtime::story::list(data, request.region, None)?;
            chosen = story_choice(&chapters, "chapter")?;
            let menu = openkart_runtime::story::list(data, request.region, Some(&chosen))?;
            chosen = format!("{}:{}", chosen, story_choice(&menu, "step")?);
        }
        let id = &chosen;
        args.story = Some(chosen.clone());
        if id != "sweep" && !id.contains(':') {
            let rows = openkart_runtime::story::list(
                request.client.as_deref().ok_or_else(no_client_error)?,
                request.region,
                (id != "list").then_some(id),
            )?;
            write_summary(std::io::stdout().lock(), &rows)?;
            return Ok(None);
        }
        if id != "sweep" && !check {
            eprintln!("{}", params::story_command(std::env::args_os(), data, id));
        }
        if check {
            return Err("story sessions cannot be shared as time trials".into());
        }
        request.mode = RaceMode::TimeAttack;
        request.ghost = openkart_runtime::GhostMode::Off;
        args.records = Some(RecordMode::Off);
    }
    let mode = if let Some((rules, _, _)) = &room_rules {
        rules.mode()
    } else {
        ensure_supported_mode(request.mode)?
    };
    if args.local_player && mode != preflight::LOCAL_MODE {
        return Err(format!(
            "--local-player requires --mode {} (resolved {}). Both drivers use one loadout.",
            preflight::LOCAL_MODE.as_str(),
            mode.as_str()
        ));
    }
    ensure_supported_ghost(&request.ghost)?;
    if outputs.remote.is_some() {
        args.records.get_or_insert(RecordMode::Off);
    }
    // Validate the requested mode before switching to CPU-only initialization.
    let launch_records = records_policy(&args, &request.ghost)?;
    let records = if check {
        openkart_runtime::Records::Disabled
    } else {
        launch_records.clone()
    };
    args.headless |= check;
    if let openkart_runtime::GhostMode::Path(path) = &request.ghost {
        openkart_runtime::host::ghost::GhostPlayback::from_file(path)?;
    }
    let antialiasing = request.video.antialiasing.ensure_supported()?;
    request.audio.ensure_supported()?;
    let client = args
        .content
        .clone()
        .or_else(|| request.client.clone())
        .ok_or_else(no_client_error)?;
    let prepared = params::prepare(
        &resolved.config_path,
        &client,
        &mut request,
        &mut args,
        default_kart_row(&resolved, profile.as_ref()),
    )?;
    if args.story.as_deref() == Some("sweep") {
        if !args.headless || outputs.observer.is_some() {
            return Err("story sweep requires headless mode without observers".into());
        }
        let params::Prepared::Data(mut active) = prepared else {
            return Err("Missing story catalog".into());
        };
        for line in std::io::stdin().lines() {
            let id = line.map_err(|e| e.to_string())?;
            if id.is_empty() {
                continue;
            }
            args.story = Some(id.clone());
            let (pack, catalog) = match active.take() {
                Some(pair) => pair,
                None => RacePack::discover(&client, request.region, &mut |_| {})?,
            };
            let result = match load_race(
                params::Prepared::Data(Some((pack.for_story_sweep(), catalog.clone()))),
                &request,
                &resolved,
                &args,
                profile.clone(),
                mode,
                openkart_runtime::Records::Disabled,
                &mut |_| {},
            ) {
                Ok((race, _, _)) => {
                    let (pack, result) = race.probe_story(args.ticks.unwrap_or(DEFAULT_TICKS));
                    active = Some((pack, catalog));
                    result
                }
                Err(e) => Err(e),
            };
            let row = match result {
                Ok(summary) => serde_json::json!({"mission":id,"run":summary}),
                Err(e) => serde_json::json!({"mission":id,"error":e}),
            };
            write_summary(std::io::stdout().lock(), &row)?;
        }
        return Ok(None);
    }
    let vsync = args.vsync != Some(Vsync::Off);
    let summary = if args.headless {
        let mut progress = |_: &str| {};
        let sources = matches!(preflight, Some(Preflight::Run))
            .then(|| preflight::sources(&args, yaml.as_ref(), profile.as_ref(), explicit));
        let (mut race, mut share, selected_parts) = load_race(
            prepared,
            &request,
            &resolved,
            &args,
            profile,
            mode,
            records,
            &mut progress,
        )?;
        if let Some(preflight) = preflight {
            if matches!(preflight, Preflight::Share) {
                race.into_headless_session()?;
                println!("{}", share.token()?);
                return Ok(None);
            }
            // Use the same driver admission as desktop launch, including static grid checks.
            if !headless_requested {
                request.controls.active_bindings()?;
            }
            add_local_player(&mut race, &args)?;
            let reason = race.ineligible_reason().map(str::to_owned);
            race.into_headless_session()?;
            share.profile.nickname = profile::profile_nickname(args.nickname.as_deref())?;
            let report = serde_json::json!({
                "race": share,
                "dryRun": true,
                "sources": sources,
                "selectedParts": selected_parts,
                "scope": preflight::scope(&args,&share,&request.ghost,&launch_records),
                "records": "off",
                "officialPb": reason.is_none(),
                "pbDisabledReason": reason,
                "effectiveEra": openkart_runtime::SpeedGrade::parse(&share.speed)?.driving_era(share.era),
                "desktopVerified": false,
                "execution": {
                    "headless": headless_requested,
                    "ticks": headless_requested.then_some(args.ticks.unwrap_or(DEFAULT_TICKS)),
                    "localPlayer": args.local_player,
                    "recordRequested": args.record.is_some(),
                    "desktop": (!headless_requested).then(|| serde_json::json!({
                        "width": request.video.width,
                        "height": request.video.height,
                        "fullscreen": request.video.fullscreen,
                        "vsync": vsync,
                        "controls": request.controls.active,
                    })),
                }
            });
            write_summary(std::io::stdout().lock(), &report)?;
            return Ok(None);
        }
        race.run_headless_observed(args.ticks.unwrap_or(DEFAULT_TICKS), outputs.observer)?
    } else {
        let controls = request.controls.active_bindings()?;
        let antialiasing = match antialiasing {
            Antialiasing::Off => AntialiasingMode::Off,
            Antialiasing::Fxaa => AntialiasingMode::Fxaa,
            Antialiasing::Smaa => AntialiasingMode::Smaa,
        };
        let options = DesktopOptions {
            width: request.video.width,
            height: request.video.height,
            fullscreen: request.video.fullscreen,
            antialiasing,
            boost_blur: request.video.boost_blur,
            adaptive_fov: request.video.adaptive_fov,
            z7_head_effect: request.video.z7_head_effect,
            stress_mirror: request.video.stress_mirror,
            display_filter: request.video.display_filter,
            controls,
            audio: request.audio.clone(),
        };
        let screenshot = args.screenshot.clone();
        // Resolve the actual drivers and grid before a window or GPU error can
        // mask a selection failure. Mount this same race, including its pack.
        let (mut race, share, _) = load_race(
            prepared,
            &request,
            &resolved,
            &args,
            profile,
            mode,
            records,
            &mut |_| {},
        )?;
        #[cfg(feature = "capture-fixtures")]
        if args.fixture_capture.is_some() {
            race.enable_capture_fixture();
        }
        race.record_to(args.record.clone());
        add_local_player(&mut race, &args)?;
        if let Some((rules, _, source)) = room_rules {
            room::attach(
                &mut race,
                &args,
                source.unwrap_or_else(|| openkart_direct::room::Source::legacy(client)),
                &share.track,
                rules,
            )?;
        } else if args.story.is_none() {
            race.set_share_command(args.share_command(&share)?);
        }
        Race::run_desktop_observed_with_vsync(
            options,
            screenshot,
            move |_| Ok(race),
            outputs,
            vsync,
        )?
    };
    if let Some(report) = &summary.story {
        if let Some(pass) = report.passed {
            eprintln!(
                "{} · {} ms",
                if pass { "Passed" } else { "Failed" },
                summary.elapsed_ms
            );
        }
    }
    Ok(Some(session::Receipt {
        outcome: summary.outcome,
        written: write_summary(std::io::stdout().lock(), &summary),
    }))
}

fn story_choice(rows: &[serde_json::Value], prompt: &str) -> Result<String, String> {
    for row in rows {
        eprintln!(
            "{}  {}",
            row["id"].as_str().unwrap_or_default(),
            row["title"].as_str().unwrap_or_default()
        );
    }
    eprintln!("Select {prompt} ID");
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let id = line.trim();
    if !rows.iter().any(|r| r["id"] == id) {
        return Err(format!("invalid selection {id}"));
    }
    Ok(id.to_owned())
}

fn write_summary(
    mut output: impl std::io::Write,
    summary: &impl serde::Serialize,
) -> Result<(), String> {
    let mut result = || -> std::io::Result<()> {
        serde_json::to_writer(&mut output, summary)?;
        output.write_all(b"\n")?;
        output.flush()
    };
    result().map_err(|e| format!("Operation completed but stdout summary delivery failed: {e}"))
}

// Parameter search and garage edits need the inherited row before a race exists.
fn default_kart_row(config: &ResolvedConfig, profile: Option<&Profile>) -> Option<u16> {
    KartChoice::inherited(config, profile).row()
}

fn add_local_player(race: &mut Race, args: &RunArgs) -> Result<(), String> {
    if args.local_player {
        race.add_local_driver(openkart_runtime::ControlBindings::numeric_keypad())
            .map_err(|e| format!("--local-player: {e}"))?;
    }
    Ok(())
}

fn load_race(
    prepared: params::Prepared,
    request: &config::RunRequest,
    resolved: &ResolvedConfig,
    args: &RunArgs,
    profile: Option<Profile>,
    mode: RaceMode,
    records: openkart_runtime::Records,
    progress: &mut dyn FnMut(&str),
) -> Result<(Race, Share, Option<serde_json::Value>), String> {
    let mut per_race = selection::per_race(args)?;
    let prepared = match prepared {
        params::Prepared::Data(pack) => pack,
        params::Prepared::Collection(source) => {
            return content::load(
                &source,
                request,
                resolved,
                args,
                profile.unwrap_or_default(),
                per_race,
                mode,
                records,
            )
            .map(|(race, share)| (race, share, None))
            .map_err(|e| e.to_string());
        }
    };
    let client = request.client.as_deref().ok_or_else(no_client_error)?;
    let (mut pack, catalog) = match prepared {
        Some(pair) => pair,
        None => {
            // Config-only runs can also have three literal selectors. Profile,
            // loadout and mission rows can still replace one of these IDs.
            let selectors = match (
                request.track.as_deref(),
                request.kart.as_deref(),
                request.character.as_deref(),
            ) {
                (Some(track), Some(kart), Some(character))
                    if args.story.is_none()
                        && args.race_equipment.is_none()
                        && profile.is_none()
                        && resolved.loadout.is_none() =>
                {
                    Some([track, kart, character])
                }
                _ => None,
            };
            RacePack::discover_for_race(client, request.region, selectors, progress)
                .map_err(|err| format!("cannot read local pack {}: {err}", client.display()))?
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
    let empty = Profile::default();
    let player = profile.as_ref().unwrap_or(&empty);
    let choice = KartChoice::resolve(resolved, profile.as_ref(), args, &per_race);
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
    let mut selected_parts = None;
    if args.parts.is_some() || args.level.is_some() || args.flying_pet.is_some() {
        let row = match equipment.kart_item_id {
            Some(row) => row,
            None => unique_kart_row(&kart, &matching_kart_rows(&mut pack, &kart)?)?,
        };
        equipment.kart_item_id = Some(row);
        if args.parts.is_some() || args.level.is_some() {
            let info = pack.tuning(&kart, row)?;
            selected_parts = machine::race_tuning(args, &info, &mut equipment)?;
        }
    }
    if strict && equipment.uses_explicit_build() && equipment.kart_item_id.is_none() {
        equipment.kart_item_id = Some(kart_row(&mut pack, &kart)?);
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
        pack.prepare_story_kart(m, &kart)?;
    }
    let share_equipment = equipment.clone();
    let region = pack.effective_region();
    let speed = catalog.resolve_speed(
        mission
            .as_ref()
            .and_then(|m| m.speed)
            .or(request.speed)
            .map(|grade| grade.as_str()),
    )?;
    let laps = mission
        .as_ref()
        .map(|m| m.laps)
        .or(request.laps)
        .unwrap_or_else(|| catalog.default_laps(&track));
    // Shares preserve auto so changing the shared speed reselects the era.
    let era = args.era.unwrap_or(openkart_runtime::Era::Auto);
    let options = RaceOptions {
        laps,
        speed,
        mode,
        era,
        ghost: request.ghost.clone(),
    };
    let mut race = if args.connect.is_some() {
        Race::load_room_from_pack(
            pack,
            &track,
            &kart,
            &character,
            options,
            Some(equipment),
            progress,
        )?
    } else {
        Race::load_from_pack(
            pack.with_records(records),
            &track,
            &kart,
            &character,
            options,
            Some(equipment),
            args.p872_stock.as_deref(),
            progress,
        )?
    };
    if let Some(m) = mission {
        race.attach_story(m)?;
    }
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
    let share = Share {
        profile: Profile {
            kart: Some(kart),
            character: Some(character),
            rider_color: args.rider_color,
            equipment: share_equipment,
            ..Default::default()
        },
        region,
        track,
        laps: laps.try_into().map_err(|_| "zero laps")?,
        speed: speed.as_str().into(),
        era,
        mode: mode.as_str().into(),
    };
    Ok((race, share, selected_parts))
}

fn select_required(
    catalog: &Catalog,
    kind: AssetKind,
    configured: Option<&str>,
    client: &Path,
    strict: bool,
) -> Result<String, String> {
    if strict && configured.is_none() {
        return Err(format!(
            "profile missing {}: supply --{} or set it in the profile or config",
            kind.label(),
            kind.label()
        ));
    }
    select_asset(catalog, kind, configured, client)
}

fn matching_kart_rows(pack: &mut RacePack, kart: &str) -> Result<Vec<u16>, String> {
    let catalog = pack.equipment_catalog()?;
    let rows = catalog
        .items(EquipmentSlot::Kart)?
        .into_iter()
        .filter(|r| {
            r.internal
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(kart))
        })
        .map(|r| r.id)
        .collect::<Vec<_>>();
    Ok(rows)
}

fn unique_kart_row(kart: &str, rows: &[u16]) -> Result<u16, String> {
    match rows {
        [id] => Ok(*id),
        [] => Err(format!("no equipment row for {kart}")),
        _ => Err(format!(
            "ambiguous kart {kart}; choose --kart-item-id from {rows:?}"
        )),
    }
}

fn kart_row(pack: &mut RacePack, kart: &str) -> Result<u16, String> {
    let rows = matching_kart_rows(pack, kart)?;
    if let Some((id, _)) = pack.registered_kart(kart)? {
        if rows.contains(&id) {
            return Ok(id);
        }
    }
    unique_kart_row(kart, &rows)
}

fn select_asset(
    catalog: &Catalog,
    kind: AssetKind,
    configured: Option<&str>,
    client: &Path,
) -> Result<String, String> {
    if let Some(value) = configured {
        return catalog.resolve(kind, value);
    }
    catalog
        .entries(kind)
        .first()
        .map(|entry| entry.id.clone())
        .ok_or_else(|| {
            format!(
                "no {} assets were found in {}; run `openkart list {} --client {}` to inspect the pack",
                kind.label(),
                client.display(),
                kind.plural(),
                client.display()
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(argv: &[&str]) -> Cli {
        Cli::try_parse_from(argv).unwrap()
    }

    #[test]
    fn tuning_only_infers_a_unique_row() {
        assert_eq!(unique_kart_row("kart", &[54]), Ok(54));
        assert!(unique_kart_row("kart", &[])
            .unwrap_err()
            .contains("no equipment row"));
        let error = unique_kart_row("kart", &[54, 89]).unwrap_err();
        assert!(error.contains("--kart-item-id") && error.contains("[54, 89]"));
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
                assert!(
                    Cli::try_parse_from(args.iter().copied().chain([flag, "explicit"])).is_ok()
                );
            }
            for flag in ["--config", "--records-dir", "--plan"] {
                assert!(
                    Cli::try_parse_from(args.iter().copied().chain([flag, "private"])).is_err()
                );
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
                assert!(records_policy(&args, &GhostMode::Best).is_err());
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
                    Some(Command::Run { args: run, .. } | Command::Session { args: run, .. }) => {
                        run
                    }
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
    fn cosmetic_loadout_uses_cli_then_json_then_kart_and_default_config() {
        let config_path = Path::new("config.yaml");
        let file = config::ConfigFile::parse(
            "loadout:\n  default:\n    skidMarkId: 1\n    partsCoatingId: 60004\n  byKart:\n    TestVehicle:\n      skidMarkId: 2\n      partsTailLampId: 2\n",
            config_path,
        ).unwrap();
        let resolved = ResolvedConfig::from_file(config_path, Some(&file)).unwrap();
        let persistent = resolved.loadout.unwrap().for_kart("testVehicle").unwrap();
        assert_eq!(persistent.skid_mark_id, Some(EquipmentItem::Id(2)));
        let per_race = serde_json::from_str(
            r#"{"skidMarkId":"synthetic-stripe","partsBoosterEffect12Id":60003}"#,
        )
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
            Cli::try_parse_from(["openkart", "session", "--events-v1", "4", "--vsync", "off"])
                .is_ok()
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
        for option in ["--rider-color", "--color", "--race-equipment", "--profile"] {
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
                "openkart", "tune", "show", "--kart", "sample", "--region", "cn", "--client",
                "Data",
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
        assert!(Cli::try_parse_from([
            "openkart", "config", "init", "--client", "/p", "--laps", "4"
        ])
        .is_err());
        assert!(Cli::try_parse_from([
            "openkart", "config", "init", "--client", "/p", "--width", "0"
        ])
        .is_err());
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
}

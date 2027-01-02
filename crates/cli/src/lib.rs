//! OpenKart command-line interface: persistent config, local-pack listing,
//! display-name resolution, and native/headless race execution.
mod cache;
pub mod config;
mod content;
mod launch;
mod lesson;
mod machine;
mod progress;
pub use machine::run_cli;
mod params;
mod play;
pub mod preflight;
mod profile;
mod profile_use;
mod room;
mod search;
mod selection;
mod session;
mod skills;
mod tune;
mod update;

use launch::{launch_race, race_share, run_race, Preflight};
use profile::{Profile, Share};
use selection::{race_loadout, KartChoice};

use clap::{builder::TypedValueParser, Args, Parser, Subcommand};
use config::{
    active_config_path, ensure_supported_mode, init_config, CliOverrides, InitOptions,
    ResolvedConfig,
};
use openkart_runtime::{
    list_equipment, AssetEntry, AssetKind, Catalog, DesktopOptions, EquipmentItem, EquipmentSlot,
    Race, RaceEquipmentSelection, RaceMode, RaceOptions, RacePack, Region,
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
    /// YAML config for player commands, api config, api profile read and api tune compile.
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
    /// Update OpenKart and installed skills from the latest stable GitHub release.
    Update(update::Args),
    /// Read or install the bundled OpenKart agent skill offline.
    Skills {
        #[arg(long = "config", global = true, hide = true)]
        config_path: Option<PathBuf>,
        #[command(subcommand)]
        command: skills::Action,
    },
    /// Guided terminal launcher. Print each generated command before executing it.
    Play {
        /// Use this Data directory for this session without saving it.
        #[arg(long)]
        client: Option<PathBuf>,
    },
    /// Inspect local lesson and story progress without starting a race.
    Progress(progress::Args),
    /// List or play a local license exam or driving school lesson.
    Lesson(lesson::Args),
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
        /// Remember track, kart, character, speed and laps after a local desktop race.
        #[arg(long, conflicts_with_all=["dry_run","headless","story","connect","plan","screenshot","one_shot","content","share","records","record"])]
        remember: bool,
        #[command(flatten)]
        args: RunArgs,
    },
    /// Create or decode a portable race token.
    #[command(after_help=include_str!("../help/machine.zh-CN.md"))]
    Share {
        #[command(subcommand)]
        command: machine::race::PlayerShare,
    },
    /// Stream a race, interactive 3D showroom or replay with GPU preview, events and control.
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
    /// List local assets and equipment. For available speed grades and defaults use api catalog pack.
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
        /// Native window frame cap (default unlimited). Vsync may limit FPS further.
        #[arg(long, value_enum, value_name = "FPS")]
        fps_limit: Option<FpsLimit>,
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

#[derive(Debug, Clone, Copy, PartialEq, clap::ValueEnum)]
#[repr(u32)]
pub enum FpsLimit {
    #[value(name = "60")]
    Fps60 = 60,
    #[value(name = "90")]
    Fps90 = 90,
    #[value(name = "120")]
    Fps120 = 120,
    #[value(name = "144")]
    Fps144 = 144,
    #[value(name = "180")]
    Fps180 = 180,
    #[value(name = "240")]
    Fps240 = 240,
    #[value(name = "300")]
    Fps300 = 300,
    #[value(name = "360")]
    Fps360 = 360,
    Unlimited = 0,
}

impl FpsLimit {
    fn rate(self) -> Option<std::num::NonZeroU32> {
        std::num::NonZeroU32::new(self as u32)
    }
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
            "race_equipment", "speed", "era", "laps",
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
    /// Read only with list, list:CHAPTER or list:CHAPTER:STEP. CHAPTER:STEP[:LEVEL] launches a mission. Use resume to replay the last desktop mission.
    #[arg(long,value_name="list[:CHAPTER[:STEP]]|play|resume|audit|CHAPTER|CHAPTER:STEP[:LEVEL]", conflicts_with_all=["plan","share","track","laps","mode","ghost","record"])]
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
    /// Use this profile and its garage, including with --one-shot. Model and row selectors load the destination kart’s own upgrades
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
    /// Speed grade. Query api catalog pack for speeds and defaultSpeed. Use auto for the pack default.
    /// Grades across packs: standard, s0, s1, s2, s3, s4, s5, infinite, s8, beginner, l1, l2, l3, pro, rookie. Classic packs use cn-retro or kr-retro by region.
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
    /// Native window frame cap (default unlimited). Vsync may limit FPS further.
    #[arg(long, value_enum, value_name = "FPS", conflicts_with = "headless")]
    pub fps_limit: Option<FpsLimit>,
    /// Run a fixed-tick simulation with scripted throttle and no window
    #[arg(long)]
    pub headless: bool,
    /// Maximum number of headless ticks, including countdown (requires --headless)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub ticks: Option<u32>,
    /// Save one desktop PNG to a new file and exit (run only)
    #[arg(long, value_name = "PATH", conflicts_with = "headless")]
    pub screenshot: Option<PathBuf>,
    #[cfg(feature = "capture")]
    #[arg(long, hide = true, conflicts_with_all = ["headless", "screenshot"])]
    pub fixture_capture: Option<PathBuf>,
    #[cfg(feature = "capture")]
    #[arg(long, hide = true, requires = "fixture_capture", conflicts_with_all = ["windowed", "fullscreen"])]
    pub fixture_offscreen: bool,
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
    #[arg(long, hide = true, conflicts_with_all=["race_equipment","connect","story","plan","share"])]
    pub menu_equipment: Option<play::Gear>,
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
    /// Include localized browser metadata for the interactive player.
    #[arg(long,hide=true,requires="json",conflicts_with_all=["search","content"])]
    pub menu_data: bool,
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
    /// Default speed grade (standard, s0, s1, s2, s3, s4, s5, infinite, s8, beginner, l1, l2, l3, pro, rookie, auto). Query api catalog pack for speeds and defaultSpeed.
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
    fn request(&self, resolved: &ResolvedConfig) -> Result<config::RunRequest, String> {
        let mut request = resolved.with_cli_overrides(&CliOverrides {
            client: self.client.as_deref(),
            region: self.region,
            track: self.track.as_deref(),
            kart: self.kart.as_deref(),
            character: self.character.as_deref(),
            laps: self.laps,
            speed: self.speed.as_deref(),
            mode: self.mode.as_deref(),
            ghost: self.ghost.as_deref(),
            controls: self.controls.as_deref(),
            width: self.width,
            height: self.height,
            fullscreen: (self.fullscreen || self.windowed).then_some(self.fullscreen),
        })?;
        // Only the bound resource provider may supply mission scripts or room defaults.
        if self.content.is_some() {
            request.client = None;
        }
        Ok(request)
    }

    fn session_help(arg: clap::Arg) -> clap::Arg {
        match arg.get_id().as_str() {
            "plan" | "screenshot" | "connect" | "invite" | "pin" | "rules" => arg.hide(true),
            _ => arg,
        }
    }

    fn share_help(arg: clap::Arg) -> clap::Arg {
        match arg.get_id().as_str() {
            "vsync" | "fps_limit" | "ticks" | "headless" | "local_player" | "nickname" => {
                arg.hide(true)
            }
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
            || self.fps_limit.is_some()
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
                || matches!(
                    &self.command,
                    Some(Command::Skills { .. } | Command::Update(_))
                ))
        {
            return Err("--config requires a player command, api config, api profile read or api tune compile");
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
        Some(Command::Update(args)) => update::run(args),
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
                    fps_limit,
                },
        }) => openkart_runtime::viewer::run_with_pacing(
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
            fps_limit.and_then(FpsLimit::rate),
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
            let fps_limit = args.fps_limit.take().and_then(FpsLimit::rate);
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
                    openkart_runtime::viewer::run_with_pacing(
                        source,
                        region.unwrap_or_default(),
                        mode,
                        outputs,
                        vsync,
                        fps_limit,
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
                launch_race(config_path.as_deref(), args, outputs, None, false)?
                    .ok_or_else(|| "missing race outcome".into())
            },
        ),
        Some(Command::Config {
            command: ConfigCommand::Set(args),
        }) => return machine::settings::player(config_path, args),
        Some(Command::Run {
            dry_run: true,
            args,
            ..
        }) => launch_race(
            config_path.as_deref(),
            args,
            Default::default(),
            Some(Preflight::Run),
            false,
        )
        .map(|_| ()),
        Some(Command::Run { args, .. }) if args.plan.is_some() => {
            return machine::race::run(args, config_path)
        }
        Some(Command::Share { command }) => {
            return machine::race::player(config_path.as_deref(), command)
        }
        Some(Command::Run { args, remember, .. }) => {
            run_race(config_path.as_deref(), args, remember)
        }
        Some(Command::Play { client }) => play::start(config_path.as_deref(), client),
        Some(Command::Progress(args)) => progress::show(config_path.as_deref(), args),
        Some(Command::Lesson(args)) => lesson::run(config_path.as_deref(), args),
        Some(Command::Tune(args)) => tune::execute(config_path.as_deref(), args),
        Some(Command::Profile { command }) => {
            return profile::execute(config_path.as_deref(), command)
        }
        Some(Command::List { kind, region }) => run_list(config_path.as_deref(), &kind, region),
        Some(Command::Config { command }) => run_config(config_path.as_deref(), command),
        None => run_race(config_path.as_deref(), run, false),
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
        return print_entries(kind, content::list(root, kind, region)?);
    }
    let client = args
        .client
        .clone()
        .or(resolved.client)
        .ok_or_else(no_client_error)?;
    let pack_error = |err| config::pack_error(&client, err);
    let rows = if let ListKind::Equipment { category, .. } = kind {
        list_equipment(&client, region, *category).map_err(pack_error)?
    } else {
        let (mut pack, catalog) =
            RacePack::discover(&client, region, &mut |_| {}).map_err(pack_error)?;
        let asset = kind.asset_kind().expect("asset list kind");
        let order = pack.display_order().map_err(pack_error)?;
        let rows = order.entries(&catalog, asset);
        if args.menu_data {
            let mut levels = std::collections::HashMap::<String, Vec<(u16, Option<u16>)>>::new();
            if matches!(asset, AssetKind::Kart) {
                let items = pack.equipment_catalog().map_err(pack_error)?;
                let (mut karts, _) = items.unique_items(EquipmentSlot::Kart);
                order.equipment(EquipmentSlot::Kart, &mut karts);
                for item in karts {
                    if let Some(model) = item.internal {
                        let rarity = item
                            .row
                            .attr("uniqueLevel")
                            .and_then(|v| v.trim().parse().ok());
                        levels
                            .entry(model.trim().to_ascii_lowercase())
                            .or_default()
                            .push((item.id, rarity));
                    }
                }
            }
            let groups = pack.menu_filters_for(asset, &rows);
            let menu: Vec<_> = rows
                .into_iter()
                .map(|entry| {
                    let mut tags = groups
                        .get(&entry.id.to_ascii_lowercase())
                        .cloned()
                        .unwrap_or_default();
                    // Even models missing from the item table belong to one
                    // bucket on each kart filter axis.
                    if asset == AssetKind::Kart {
                        for axis in ["mode", "series", "engine"] {
                            if !tags.iter().any(|(key, _)| *key == axis) {
                                tags.push((axis, "other".into()));
                            }
                        }
                    }
                    play::ui::Entry {
                        accent: None,
                        subtitle: None,
                        rarities: levels
                            .get(
                                &entry
                                    .id
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or(&entry.id)
                                    .to_ascii_lowercase(),
                            )
                            .cloned()
                            .unwrap_or_default(),
                        id: entry.id,
                        name: entry.name.unwrap_or_default(),
                        aliases: entry.aliases,
                        tags: tags.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
                        reason: None,
                    }
                })
                .collect();
            return write_summary(std::io::stdout().lock(), &menu);
        }
        rows
    };
    print_entries(kind, rows)
}
fn print_entries(kind: &ListKind, rows: Vec<AssetEntry>) -> Result<(), String> {
    let args = kind.args();
    let query = args.search.as_deref();
    let entries = filter_entries(&rows, query);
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
    Ok(pack
        .equipment_catalog()?
        .items(EquipmentSlot::Kart)?
        .into_iter()
        .filter(|r| {
            r.internal
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(kart))
        })
        .map(|r| r.id)
        .collect())
}

fn kart_row(pack: &mut RacePack, kart: &str) -> Result<u16, String> {
    let rows = matching_kart_rows(pack, kart)?;
    select_kart_row(kart, &rows, pack.registered_kart(kart)?.map(|(id, _)| id))
}

fn select_kart_row(kart: &str, rows: &[u16], registered: Option<u16>) -> Result<u16, String> {
    if let Some(id) = registered.filter(|id| rows.contains(id)) {
        return Ok(id);
    }
    match rows {
        [id] => Ok(*id),
        [] => Err(format!("no equipment row for {kart}")),
        _ => Err(format!(
            "ambiguous kart {kart}; choose --kart-item-id from {rows:?}"
        )),
    }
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
mod tests;

fn player_text(key: &str) -> &'static str {
    if let Some(word) = play::ui::translation(key) {
        return word;
    }
    use std::{collections::BTreeMap, sync::OnceLock};
    static TEXT: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    &TEXT.get_or_init(|| {
        serde_json::from_str(include_str!("player_text.json")).expect("valid player messages")
    })[key]
}

//! Path-free input provenance and the effects of launching the previewed race.
use super::{Profile, RunArgs, Share};
use openkart_runtime::{GhostMode, Records};
use serde_json::{json, Value};

/// A shared contract for the parser reference, schema and runtime diagnostics.
pub const LOCAL_MODE: openkart_runtime::RaceMode = openkart_runtime::RaceMode::TimeAttack;

// These flags can be filled from config or the share token before validation.
pub(super) struct Explicit {
    pack: bool,
    laps: bool,
    era: bool,
}

impl From<&RunArgs> for Explicit {
    fn from(args: &RunArgs) -> Self {
        Self {
            pack: args.client.is_some() || args.content.is_some(),
            laps: args.laps.is_some(),
            era: args.era.is_some(),
        }
    }
}

pub(super) fn sources(
    args: &RunArgs,
    yaml: Option<&serde_yaml::Value>,
    profile: Option<&Profile>,
    explicit: Explicit,
) -> Value {
    let shared = args.share.is_some();
    let config = if args.one_shot {
        "skipped"
    } else if yaml.is_some() {
        "loaded"
    } else {
        "absent"
    };
    let selected = if shared {
        "share"
    } else if args.profile.is_some() {
        "cli"
    } else if profile.is_some() {
        "yaml"
    } else {
        "none"
    };
    // Track the keys in the same snapshot that was deserialized. A supplied
    // value equal to a default is still an override.
    let has = |section: &str, key: &str| {
        yaml.and_then(|y| y.get(section))
            .and_then(|v| v.get(key))
            .is_some_and(|v| !v.is_null())
    };
    let selector = |cli: bool, from_profile: bool, key: &str| {
        if cli {
            "cli"
        } else if shared {
            "share"
        } else if from_profile {
            "profile"
        } else if has("defaults", key) {
            "yaml"
        } else {
            "default"
        }
    };
    let video = if yaml
        .and_then(|y| y.get("video"))
        .is_some_and(|v| !v.is_null())
    {
        "video"
    } else {
        "window"
    };
    let setting = |cli: bool, saved: bool| {
        if cli {
            "cli"
        } else if saved {
            "yaml"
        } else {
            "default"
        }
    };
    let region = if args.region.is_some() {
        "cli"
    } else if shared {
        "share"
    } else {
        setting(false, yaml.and_then(|v| v.get("region")).is_some())
    };
    json!({
        "config": config, "profile": selected,
        "pack": if explicit.pack { "cli" } else { "yaml" },
        "region": region,
        "track":selector(args.track.is_some(),false,"track"),
        "kartSelector":selector(args.kart.is_some(),profile.is_some_and(|p|p.kart.is_some()),"kart"),
        "characterSelector":selector(args.character.is_some(),profile.is_some_and(|p|p.character.is_some()),"character"),
        "mode":selector(args.mode.is_some(),false,"mode"),
        "speed":selector(args.speed.is_some(),false,"speed"),
        "laps":selector(explicit.laps,false,"laps"),
        "era":selector(explicit.era,false,"era"),
        "width":setting(args.width.is_some(),has(video,"width")),
        "height":setting(args.height.is_some(),has(video,"height")),
        "fullscreen":setting(args.windowed || args.fullscreen,has("video","fullscreen")),
        "vsync":setting(args.vsync.is_some(),false),
        "fpsLimit":setting(args.fps_limit.is_some(),false),
        "controls":setting(args.controls.is_some(),has("controls","active")),
    })
}

pub(super) const LOCAL_DRIVERS: u8 = 2;
pub(super) const LOADOUTS: u8 = 1;
pub(super) const KSV_RIDERS: u8 = 1;

pub(super) fn scope(args: &RunArgs, share: &Share, ghost: &GhostMode, live: &Records) -> Value {
    json!({
        "localDrivers": if args.local_player {LOCAL_DRIVERS} else {1},
        "distinctLoadouts":LOADOUTS,
        "ignoreInheritedPerformance":args.no_inherited_performance,
        "share": {
            "selectionPortable":share.token().is_ok(),
            "includesAllDrivers":!args.local_player,
            "includes":["track","region","profile","laps","mode","speed","era"],
            "excludes":["localPlayer","nickname","controls","video","records","ghost","record","paths"]
        },
        "recording": {
            "riders":if args.record.is_some() {KSV_RIDERS} else {0},
            "primaryOnly":true, "saved":false, "writeVerified":false
        },
        "launchRecords":match live {
            Records::Disabled => "off", Records::ReadOnly(_) => "readOnly", Records::ReadWrite(_) => "readWrite"
        },
        "ghost": match ghost { GhostMode::Off => "off", GhostMode::Best => "best", GhostMode::Path(_) => "file" },
        "personalBestChecked":false
    })
}

// Clap accepts conflicts declared on either side. Present both directions
// so a caller looking up just one flag sees the same restrictions.
pub fn conflicts(command: &clap::Command, arg: &clap::Arg) -> Vec<String> {
    let direct = command.get_arg_conflicts_with(arg);
    let mut flags: Vec<_> = command
        .get_arguments()
        .filter(|a| !a.is_hide_set() || a.get_id().as_str() == "config_path")
        .filter(|a| {
            direct.iter().any(|b| b.get_id() == a.get_id())
                || command
                    .get_arg_conflicts_with(a)
                    .iter()
                    .any(|b| b.get_id() == arg.get_id())
        })
        .filter_map(|a| a.get_long().map(|name| format!("--{name}")))
        .collect();
    flags.sort();
    flags.dedup();
    flags
}

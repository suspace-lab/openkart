//! Plans contain portable selectors only. The sole pack binding is argv.
use super::*;
use crate::{AssetKind, Profile, Race, RaceMode, RaceOptions, RunArgs, Share};
use openkart_runtime::{Era, GhostMode, Outcome, Records};
use serde::Deserialize;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
static DIAGNOSTICS: AtomicUsize = AtomicUsize::new(0);
pub(super) fn isolate_diagnostics() {
    openkart_runtime::install_diagnostic_sink(|_| {
        DIAGNOSTICS.fetch_add(1, Ordering::Relaxed);
    });
}

#[derive(Debug, Subcommand)]
pub enum Api {
    /// Resolve openkart.race-spec/1 against an explicit pack.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Plan {
        #[command(flatten)]
        pack: catalog::Pack,
        #[arg(long)]
        input: PathBuf,
    },
    /// Run a fixed script without records.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Simulate {
        #[arg(long)]
        client: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
        ticks: u32,
    },
    /// Save one new frame.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Capture {
        #[arg(long)]
        client: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long, value_name = "ABS")]
        screenshot: PathBuf,
    },
}
#[derive(Debug, Subcommand)]
pub enum ShareApi {
    /// Encode a portable plan.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Encode {
        #[arg(long)]
        input: PathBuf,
    },
    /// Decode a token envelope to a spec.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Decode {
        #[arg(long)]
        input: PathBuf,
    },
}
#[derive(Debug, Subcommand)]
pub enum PlayerShare {
    /// Preflight and print the portable token.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    #[command(mut_arg("vsync",|a|a.hide(true)),mut_arg("plan",|a|a.hide(true)),mut_arg("screenshot",|a|a.hide(true)),mut_arg("ticks",|a|a.hide(true)),mut_arg("headless",|a|a.hide(true)))]
    Make(RunArgs),
    /// Decode without a pack.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Decode { token: String },
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Spec {
    schema: String,
    track_id: String,
    kart_id: String,
    character_id: String,
    kart_item_id: Option<u16>,
    profile: Option<Profile>,
    speed: Option<String>,
    era: Option<Era>,
    mode: Option<String>,
    laps: Option<std::num::NonZeroU32>,
    ghost: Option<String>,
}
fn invalid() -> Failure {
    documents::invalid("--input")
}
fn stale() -> Failure {
    Failure::new(
        5,
        "stale_plan",
        "Plan differs from current resolution. Plan again",
        Some("--input"),
    )
}
fn read(path: &Path) -> Result<Value, Failure> {
    documents::strict_json(&files::input(path, "--input", None)?, "--input")
}
pub(crate) fn portable(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            !s.is_empty()
                && s.len() <= 256
                && !s.contains(['/', '\\'])
                && !s.contains("..")
                && !s.chars().any(char::is_control)
        }
        Value::Array(a) => a.iter().all(portable),
        Value::Object(o) => o.values().all(portable),
        _ => true,
    }
}
fn spec(v: &Value) -> Result<Spec, Failure> {
    for key in ["trackId", "kartId", "characterId"] {
        if !v[key].as_str().is_some_and(|s| !s.trim().is_empty()) {
            return Err(documents::invalid(key));
        }
    }
    let s: Spec = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    if s.schema != "openkart.race-spec/1"
        || !portable(&json!([
            s.track_id,
            s.kart_id,
            s.character_id,
            s.mode,
            s.speed
        ]))
    {
        return Err(invalid());
    }
    if s.ghost.as_deref().is_some_and(|g| g != "off") {
        return Err(Failure::new(
            4,
            "missing_dependency",
            "Offline plans require ghost off",
            Some("ghost"),
        ));
    }
    if let Some(p) = &s.profile {
        documents::profile(v["profile"].to_string().as_bytes(), "profile")?;
        if !portable(&json!(p.equipment))
            || p.kart.as_ref().is_some_and(|k| k != &s.kart_id)
            || p.character.as_ref().is_some_and(|c| c != &s.character_id)
            || p.equipment
                .kart_item_id
                .zip(s.kart_item_id)
                .is_some_and(|(a, b)| a != b)
        {
            return Err(invalid());
        }
    }
    Ok(s)
}
fn plan(pack: catalog::Pack, requested: Value) -> Result<(Value, Race), Failure> {
    let s = spec(&requested)?;
    let (snap, pack, cat) = catalog::load(&pack)?;
    for (kind, id, key) in [
        (AssetKind::Track, &s.track_id, "trackId"),
        (AssetKind::Kart, &s.kart_id, "kartId"),
        (AssetKind::Character, &s.character_id, "characterId"),
    ] {
        if !cat.entries(kind).iter().any(|e| e.id == *id) {
            return Err(Failure::new(
                3,
                "not_found",
                "Unknown exact asset ID",
                Some(key),
            ));
        }
    }
    let mut profile = s.profile.unwrap_or_default();
    let rows = snap.kart_rows(&s.kart_id);
    let row = match s.kart_item_id.or(profile.equipment.kart_item_id) {
        Some(id) if rows.contains(&id) => Some(id),
        None => match rows {
            [] => None,
            [id] => Some(*id),
            _ => {
                return Err(Failure::new(
                    4,
                    "ambiguous_kart",
                    "Specify kartItemId",
                    Some("kartItemId"),
                ))
            }
        },
        _ => {
            return Err(Failure::new(
                4,
                "invalid_selection",
                "Row does not match kart",
                Some("kartItemId"),
            ))
        }
    };
    profile.equipment.kart_item_id = row;
    if let Some(item) = profile.equipment.character_id.as_ref() {
        if cat.resolve_item(AssetKind::Character, item).as_ref() != Ok(&s.character_id) {
            return Err(invalid());
        }
    }
    let speed = cat
        .resolve_speed(s.speed.as_deref().filter(|s| *s != "auto"))
        .map_err(|_| documents::invalid("speed"))?;
    let era = s.era.unwrap_or(Era::Auto);
    let laps = s
        .laps
        .map_or_else(|| cat.default_laps(&s.track_id), |n| n.get());
    let mode = RaceMode::parse(s.mode.as_deref().unwrap_or("time-attack"))
        .and_then(crate::ensure_supported_mode)
        .map_err(|_| documents::invalid("mode"))?;
    let mut race = Race::load_from_pack(
        pack.with_records(Records::Disabled),
        &s.track_id,
        &s.kart_id,
        &s.character_id,
        RaceOptions {
            laps,
            speed,
            mode,
            era,
            ghost: GhostMode::Off,
        },
        Some(profile.equipment.clone()),
        None,
        &mut |_| {},
    )
    .map_err(|_| {
        Failure::new(
            4,
            "invalid_selection",
            "Cannot prepare race with this selection",
            Some("--input"),
        )
    })?;
    if let Some(id) = profile.rider_color {
        race.set_rider_paint(cat.palette_color(id).ok_or_else(invalid)?);
        race.set_rider_color_id(id)
    }
    let warning = race.physics_warning().is_some();
    let mut reasons = vec!["records_disabled"];
    if race.ineligible_reason().is_some() {
        reasons.push("ineligible_by_rules")
    }
    let row_source = if s.kart_item_id.is_some() {
        "requested"
    } else if requested["profile"]["equipment"]["kartItemId"].is_number() {
        "profile"
    } else {
        "catalog"
    };
    let rules_revision = catalog::digest(&(
        "race-rules/1",
        env!("CARGO_PKG_VERSION"),
        RaceMode::SUPPORTED,
        Era::ALL,
        &snap.info["eraBySpeed"],
    ));
    let mut doc = json!({
        "schema":"openkart.race-plan/1", "requested":requested,
        "resolved":{
            "region":snap.info["region"], "trackId":s.track_id, "kartId":s.kart_id,
            "kartItemId":row, "effectiveKartItemId":race.effective_kart_item_id(),
            "characterId":s.character_id, "profile":profile, "speed":speed.as_str(),
            "selectedEra":era, "effectiveEra":speed.driving_era(era),
            "mode":mode.as_str(), "laps":laps, "ghost":"off", "stockSource":race.stock_source()
        },
        "sources":{
            "trackId":"requested", "kartId":"requested", "characterId":"requested",
            "region":"binding", "kartItemId":row_source
        },
        "dependencies":["client"], "warnings":if warning{vec!["baseline_stock"]}else{vec![]},
        "eligibility":{
            "eligibleByRules":race.ineligible_reason().is_none(), "recordsPolicy":"off",
            "effectiveRecords":"off", "reasonCodes":reasons
        },
        "catalogRevision":snap.info["catalogRevision"], "rulesRevision":rules_revision,
        "scope":"packAndSelection"
    });
    for field in ["laps", "speed", "mode", "era"] {
        doc["sources"][field] = json!(if requested[field].is_null() {
            "default"
        } else {
            "requested"
        })
    }
    doc["planRevision"] = json!(catalog::digest(&doc));
    if doc.to_string().len() > files::LIMIT {
        return Err(invalid());
    }
    Ok((doc, race))
}
fn checked(v: &Value) -> Result<(), Failure> {
    if v["schema"] != "openkart.race-plan/1" {
        return Err(invalid());
    }
    let mut copy = v.clone();
    let revision = copy
        .as_object_mut()
        .unwrap()
        .remove("planRevision")
        .ok_or_else(stale)?;
    if revision != catalog::digest(&copy) {
        return Err(stale());
    }
    Ok(())
}
fn consume(
    client: PathBuf,
    input: PathBuf,
    ticks: Option<u32>,
    target: Option<PathBuf>,
) -> Result<Value, Failure> {
    if let Some(p) = &target {
        if !p.is_absolute() {
            return Err(Failure::usage("Absolute screenshot path required"));
        }
        if files::check(p, "--screenshot", true)?.is_some() {
            return Err(Failure::new(
                5,
                "already_exists",
                "Screenshot already exists",
                Some("--screenshot"),
            ));
        }
        if !p.parent().is_some_and(Path::is_dir) {
            return Err(Failure::new(
                6,
                "io_error",
                "Missing parent directory",
                Some("--screenshot"),
            ));
        }
    }
    let v = read(&input)?;
    checked(&v)?;
    let pack = catalog::Pack {
        client,
        region: v["resolved"]["region"].as_str().ok_or_else(stale)?.into(),
    };
    let (fresh, race) = plan(pack, v["requested"].clone()).map_err(|_| stale())?;
    if fresh != v {
        return Err(stale());
    }
    let (observer, events) = openkart_runtime::session::Observer::lifecycle();
    let summary = match ticks {
        Some(t) => race.run_headless_observed(t, Some(observer)),
        None => Race::run_desktop_observed(
            crate::DesktopOptions::new(
                crate::config::DEFAULT_WINDOW_WIDTH,
                crate::config::DEFAULT_WINDOW_HEIGHT,
            ),
            target.clone(),
            move |_| Ok(race),
            openkart_runtime::session::Outputs {
                remote: None,
                hosted: None,
                observer: Some(observer),
                preview: None,
            },
        ),
    }
    .map_err(|_| Failure::new(6, "execution_failed", "Race execution failed", None))?;
    if target.as_ref().is_some_and(|p| !p.is_file()) {
        return Err(Failure::new(
            6,
            "capture_failed",
            "No frame saved",
            Some("--screenshot"),
        ));
    }
    let progress = events
        .terminal()
        .map_err(|_| Failure::new(1, "internal_error", "Missing terminal counters", None))?
        .progress;
    let mut warnings = v["warnings"].clone();
    let count = DIAGNOSTICS.load(Ordering::Relaxed);
    if count > 0 {
        warnings
            .as_array_mut()
            .unwrap()
            .push(json!({"code":"host_diagnostics","count":count}))
    }
    let outcome = match summary.outcome {
        Outcome::Finished => "finished",
        Outcome::TickLimit => "tickLimit",
        Outcome::Quit => "quit",
    };
    Ok(json!({
        "schema":"openkart.race-result/1", "planRevision":v["planRevision"],
        "outcome":if target.is_some(){"captured"}else{outcome},
        "episode":progress.episode, "episodeAdvances":progress.episode_advances,
        "hostCalls":progress.host_calls, "elapsedMs":summary.elapsed_ms,
        "finishMs":(outcome=="finished").then_some(summary.elapsed_ms),
        "records":"off", "warnings":warnings, "artifact":target
    }))
}
pub(super) fn execute(cmd: Api) -> Result<Value, Failure> {
    match cmd {
        Api::Plan { pack, input } => plan(pack, read(&input)?).map(|(v, _)| v),
        Api::Simulate {
            client,
            input,
            ticks,
        } => consume(client, input, Some(ticks), None),
        Api::Capture {
            client,
            input,
            screenshot,
        } => consume(client, input, None, Some(screenshot)),
    }
}
pub(crate) fn run(mut args: RunArgs, config: Option<PathBuf>) -> Result<(), Failure> {
    let plan = args.plan.take().unwrap();
    let client = args.client.take().ok_or_else(invalid)?;
    if config.is_some() || args != RunArgs::default() {
        return Err(Failure::usage(
            "Strict run accepts only --plan and --client",
        ));
    }
    emit(consume(client, plan, None, None)?)
}
fn decode(token: &str) -> Result<Value, Failure> {
    let s = Share::decode(token.trim()).map_err(|_| invalid())?;
    let v = json!({"schema":"openkart.race-spec/1","trackId":s.track,"kartId":s.profile.kart,"characterId":s.profile.character,"kartItemId":s.profile.equipment.kart_item_id,"profile":s.profile,"laps":s.laps,"speed":s.speed,"era":s.era,"mode":s.mode,"ghost":"off"});
    spec(&v)?;
    Ok(v)
}
pub(super) fn share(cmd: ShareApi) -> Result<Value, Failure> {
    match cmd {
        ShareApi::Decode { input } => {
            let bytes = files::input(&input, "--input", None)?;
            let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?.trim();
            if text.starts_with('{') {
                let v: Value = documents::strict_json(&bytes, "--input")?;
                if v["schema"] != "openkart.share/1"
                    || v.as_object().is_none_or(|o| {
                        o.keys()
                            .any(|k| !matches!(k.as_str(), "schema" | "token" | "omitted"))
                    })
                {
                    return Err(invalid());
                }
                decode(v["token"].as_str().ok_or_else(invalid)?)
            } else {
                decode(text)
            }
        }
        ShareApi::Encode { input } => {
            let v = read(&input)?;
            checked(&v)?;
            spec(&v["requested"])?;
            let r = &v["resolved"];
            let mut profile: Profile =
                serde_json::from_value(r["profile"].clone()).map_err(|_| invalid())?;
            profile.kart = Some(r["kartId"].as_str().ok_or_else(invalid)?.into());
            profile.character = Some(r["characterId"].as_str().ok_or_else(invalid)?.into());
            let s:Share=serde_json::from_value(json!({"profile":profile,"track":r["trackId"],"region":r["region"],"speed":r["speed"],"mode":r["mode"],"era":r["selectedEra"],"laps":r["laps"]})).map_err(|_|invalid())?;
            let token = s.token().map_err(|_| invalid())?;
            decode(&token)?;
            Ok(json!({"schema":"openkart.share/1","token":token,"omitted":["client","records"]}))
        }
    }
}
pub(crate) fn player(config: Option<&Path>, command: PlayerShare) -> Result<(), Failure> {
    match command {
        PlayerShare::Decode { token } => emit(decode(&token)?),
        PlayerShare::Make(a) => {
            if a.headless
                || a.vsync.is_some()
                || a.plan.is_some()
                || a.screenshot.is_some()
                || a.ticks.is_some()
            {
                return Err(Failure::usage("share make accepts only race options"));
            }
            crate::launch_race(config, a, Default::default(), Some(crate::Preflight::Share))
                .map_err(Failure::legacy)?;
            Ok(())
        }
    }
}

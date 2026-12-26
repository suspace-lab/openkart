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

#[derive(Debug, Args)]
pub struct Binding {
    /// Local Data directory containing aaa.pk.
    #[arg(long, required_unless_present = "content", conflicts_with = "content")]
    client: Option<PathBuf>,
    /// Loose or packed content v1 directory.
    #[arg(long, required_unless_present = "client")]
    content: Option<PathBuf>,
}
#[derive(Debug, Subcommand)]
pub enum Api {
    /// Resolve openkart.race-spec/1 against an explicit pack.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Plan {
        #[command(flatten)]
        binding: Binding,
        /// Explicit locale for resolving the race specification.
        #[arg(long,value_parser=["cn","kr","tw","en","zz"])]
        region: String,
        /// Race specification JSON file or - for standard input.
        #[arg(long)]
        input: PathBuf,
    },
    /// Run a fixed script without records.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Simulate {
        #[command(flatten)]
        binding: Binding,
        /// Validated race plan JSON file or - for standard input.
        #[arg(long)]
        input: PathBuf,
        /// Maximum simulation steps, at least one.
        #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
        ticks: u32,
    },
    /// Save one new frame.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Capture {
        #[command(flatten)]
        binding: Binding,
        /// Validated race plan JSON file or - for standard input.
        #[arg(long)]
        input: PathBuf,
        /// Absolute path for a new PNG image.
        #[arg(long, value_name = "ABS")]
        screenshot: PathBuf,
    },
}
#[derive(Debug, Subcommand)]
pub enum ShareApi {
    /// Encode a portable plan.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Encode {
        /// Validated race plan JSON file or - for standard input.
        #[arg(long)]
        input: PathBuf,
    },
    /// Decode a token envelope to a spec.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Decode {
        /// Share token envelope JSON file or - for standard input.
        #[arg(long)]
        input: PathBuf,
    },
}
#[derive(Debug, Subcommand)]
pub enum PlayerShare {
    /// Preflight and print one plain-text token on stdout. Pass it directly to share decode or run --share.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    #[command(mut_args(RunArgs::share_help))]
    Make(RunArgs),
    /// Decode a plain-text token offline and print the race specification as JSON.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Decode {
        /// Portable token printed by share make.
        token: String,
    },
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
pub(crate) fn read_equipment(
    path: &Path,
    one_shot: bool,
) -> Result<crate::RaceEquipmentSelection, String> {
    let stdin = path == Path::new("-");
    let bytes = if stdin {
        files::input(path, "--input", None)
            .map_err(|_| "--race-equipment: pipe one JSON object up to 1 MiB")?
    } else {
        std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?
    };
    if stdin || one_shot {
        documents::typed_object(&bytes, "--race-equipment")
            .map_err(|_| "--race-equipment: expected a bare equipment object with named fields (schema --protocol openkart.race-equipment/1)".into())
    } else {
        // Legacy files can contain positional structs. Keep that decoder
        // separate from stdin and the explicitly isolated race protocol.
        serde_json::from_slice(&bytes).map_err(|err| format!("{}: {err}", path.display()))
    }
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
pub(crate) fn portable_id(id: &str) -> bool {
    portable(&json!(id)) || openkart_content::qualified_id(id)
}
// Some catalogs have two owners for the same model. Preserve exactly the
// two kart namespaces accepted by race selection, never arbitrary paths.
pub(crate) fn portable_kart_id(id: &str) -> bool {
    portable_id(id)
        || (id.len() <= 256
            && id
                .strip_prefix("kart/")
                .or_else(|| id.strip_prefix("kart_/"))
                .is_some_and(|model| {
                    !model.is_empty()
                        && model
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                }))
}
fn spec(v: &Value) -> Result<Spec, Failure> {
    for key in ["trackId", "kartId", "characterId"] {
        if !v[key].as_str().is_some_and(|s| !s.trim().is_empty()) {
            return Err(documents::invalid(key));
        }
    }
    let mut s: Spec = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    if s.schema != "openkart.race-spec/1"
        || !portable_id(&s.track_id)
        || !portable_kart_id(&s.kart_id)
        || !portable_id(&s.character_id)
        || !portable(&json!([s.mode, s.speed]))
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
    if let Some(p) = &mut s.profile {
        *p = documents::profile(v["profile"].to_string().as_bytes(), "profile")?;
        if p.equipment
            .kart_item_id
            .zip(s.kart_item_id)
            .is_some_and(|(a, b)| a != b)
        {
            return Err(documents::invalid("profile.equipment.kartItemId"));
        }
        if !portable(&json!(p.equipment))
            || p.kart.as_ref().is_some_and(|k| k != &s.kart_id)
            || p.character.as_ref().is_some_and(|c| c != &s.character_id)
        {
            return Err(invalid());
        }
    }
    Ok(s)
}
fn validate_progression(profile: &Profile) -> Result<(), Failure> {
    let equipment = &profile.equipment;
    let invalid = |kind: &str, (field, reason): (&str, String)| {
        let mut failure = Failure::new(4, "invalid_selection", reason, None);
        failure.field = Some(format!("profile.equipment.{kind}.{field}"));
        failure
    };
    if let Some(prog) = &equipment.xun_progression {
        prog.validate().map_err(|e| invalid("xunProgression", e))?;
    }
    if let Some(prog) = &equipment.classic_progression {
        prog.validate()
            .map_err(|e| invalid("classicProgression", e))?;
    }
    Ok(())
}

fn plan(
    binding: Binding,
    region: String,
    requested: Value,
) -> Result<(Value, Race, Option<openkart_content::Collection>), Failure> {
    let s = spec(&requested)?;
    if let Some(profile) = &s.profile {
        validate_progression(profile)?;
    }
    let collection = binding
        .content
        .as_ref()
        .map(|root| catalog::open_content(root))
        .transpose()?;
    let era = s.era.unwrap_or(Era::Auto);
    let mode = RaceMode::parse(s.mode.as_deref().unwrap_or("time-attack"))
        .and_then(crate::ensure_supported_mode)
        .map_err(|_| documents::invalid("mode"))?;
    let (mut race, profile, row, speed, laps, info, binding_name) = if let Some(source) =
        &collection
    {
        // Use the same adapter as interactive play, with no ambient settings.
        let config =
            crate::ResolvedConfig::from_file(Path::new(""), None).map_err(|_| invalid())?;
        let mut profile = s.profile.unwrap_or_default();
        profile.equipment.kart_item_id = s.kart_item_id.or(profile.equipment.kart_item_id);
        let args = RunArgs {
            headless: true,
            era: Some(era),
            rider_color: profile.rider_color,
            ..Default::default()
        };
        let request = config
            .with_cli_overrides(&crate::CliOverrides {
                track: Some(&s.track_id),
                kart: Some(&s.kart_id),
                character: Some(&s.character_id),
                laps: s.laps.map(|n| n.get()),
                speed: s.speed.as_deref(),
                mode: s.mode.as_deref(),
                region: Some(region.parse().map_err(|_| invalid())?),
                ..Default::default()
            })
            .map_err(|_| invalid())?;
        let (race, share) = crate::content::load(
            source,
            &request,
            &config,
            &args,
            profile.clone(),
            Default::default(),
            mode,
            Records::Disabled,
        )
        .map_err(catalog::content_error)?;
        if share.track != s.track_id
            || share.profile.kart.as_ref() != Some(&s.kart_id)
            || share.profile.character.as_ref() != Some(&s.character_id)
        {
            return Err(Failure::new(
                4,
                "invalid_selection",
                "Plan requires exact qualified asset IDs",
                Some("--input"),
            ));
        }
        let info = catalog::content_snapshot(source, region.parse().map_err(|_| invalid())?).info;
        (
            race,
            profile,
            None,
            openkart_runtime::SpeedGrade::Standard,
            share.laps.get(),
            info,
            "content",
        )
    } else {
        let pack = catalog::Pack {
            client: binding.client,
            content: None,
            region,
        };
        let (snap, mut pack, cat) = catalog::load(&pack)?;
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
        let row_error = |code, message| {
            let field = if s.kart_item_id.is_none() && profile.equipment.kart_item_id.is_some() {
                "profile.equipment.kartItemId"
            } else {
                "kartItemId"
            };
            let mut err = Failure::new(4, code, message, Some(field));
            err.candidates = rows
                .iter()
                .take(5)
                .map(|id| json!({"kartItemId":id}))
                .collect();
            err
        };
        let row = match s.kart_item_id.or(profile.equipment.kart_item_id) {
            Some(id) if rows.contains(&id) => Some(id),
            None => match rows {
                [] => None,
                [id] => Some(*id),
                _ => return Err(row_error("ambiguous_kart", "Specify kartItemId")),
            },
            _ => return Err(row_error("invalid_selection", "Row does not match kart")),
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
        let laps = s
            .laps
            .map_or_else(|| cat.default_laps(&s.track_id), |n| n.get());
        // Keep the cached catalog for safe diagnostics only on failure. Do not expose
        // raw host errors, which may include private paths or untrusted selectors.
        let equipment = pack.equipment_catalog().map_err(catalog::invalid_pack)?;
        let registered = pack
            .registered_kart(&s.kart_id)
            .map_err(catalog::invalid_pack)?;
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
            use crate::EquipmentSlot::*;
            let e = &profile.equipment;
            for (slot, choice, field) in [
                (FlyingPet, &e.flying_pet_id, "flyingPetId"),
                (Pet, &e.pet_id, "petId"),
                (Color, &e.color_id, "colorId"),
                (SkidMark, &e.skid_mark_id, "skidMarkId"),
                (
                    Exhaust,
                    &e.parts_booster_effect12_id,
                    "partsBoosterEffect12Id",
                ),
                (Wrap, &e.parts_coating12_id, "partsCoating12Id"),
                (Wrap, &e.parts_coating_id, "partsCoatingId"),
                (TailLight, &e.parts_tail_lamp12_id, "partsTailLamp12Id"),
                (TailLight, &e.parts_tail_lamp_id, "partsTailLampId"),
            ] {
                let Some(item) = choice else { continue };
                if registered.is_none() && slot.categories().iter().any(|(_, _, grade)| *grade != 0)
                {
                    continue;
                }
                let grade = registered.map_or(0., |(_, grade)| f64::from(grade));
                if equipment.select(slot, item, grade, &s.kart_id).is_err() {
                    let mut failure = Failure::new(
                        4,
                        "invalid_selection",
                        "Unknown, ambiguous or incompatible equipment item",
                        None,
                    );
                    failure.field = Some(format!("profile.equipment.{field}"));
                    return failure;
                }
            }
            Failure::new(
                4,
                "invalid_selection",
                "Cannot prepare race with this selection",
                Some("--input"),
            )
        })?;
        if let Some(id) = profile.rider_color {
            race.set_rider_paint(
                cat.palette_color(id)
                    .ok_or_else(|| documents::invalid("profile.riderColor"))?,
            )
            .map_err(|_| invalid())?;
            race.set_rider_color_id(id).map_err(|_| invalid())?;
        }
        (race, profile, row, speed, laps, snap.info, "client")
    };
    if let Some(name) = profile.nickname.as_deref() {
        race.set_nickname(name)
            .map_err(|_| documents::invalid("profile.nickname"))?;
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
        &info["eraBySpeed"],
    ));
    let mut doc = json!({
        "schema":"openkart.race-plan/1", "requested":requested,
        "resolved":{
            "region":info["region"], "trackId":s.track_id, "kartId":s.kart_id,
            "kartItemId":row, "effectiveKartItemId":race.effective_kart_item_id(),
            "characterId":s.character_id, "profile":profile, "speed":speed.as_str(),
            "selectedEra":era, "effectiveEra":speed.driving_era(era),
            "mode":mode.as_str(), "laps":laps, "ghost":"off", "stockSource":race.stock_source()
        },
        "sources":{
            "trackId":"requested", "kartId":"requested", "characterId":"requested",
            "region":"binding", "kartItemId":row_source
        },
        "dependencies":[binding_name], "warnings":if warning{vec!["baseline_stock"]}else{vec![]},
        "eligibility":{
            "eligibleByRules":race.ineligible_reason().is_none(), "recordsPolicy":"off",
            "effectiveRecords":"off", "reasonCodes":reasons
        },
        "catalogRevision":info["catalogRevision"], "rulesRevision":rules_revision,
        "scope":"packAndSelection"
    });
    for field in ["laps", "speed", "mode", "era"] {
        doc["sources"][field] = json!(if requested[field].is_null() {
            "default"
        } else {
            "requested"
        })
    }
    let gameplay = race.gameplay_digests().map_err(|_| {
        Failure::new(
            4,
            "invalid_selection",
            "Cannot resolve race inputs",
            Some("--input"),
        )
    })?;
    let resources = race.content_identity().map(|(pins, id)| {
        let leaves = pins
            .iter()
            .map(|p| (&p.id, &p.version, &p.sha256))
            .collect::<Vec<_>>();
        (leaves, id.resources, id.room_rules)
    });
    doc["selectionRevision"] = json!(catalog::digest(&(
        "race-selection/1",
        &doc["resolved"],
        gameplay,
        resources
    )));
    doc["planRevision"] = json!(catalog::digest(&doc));
    if doc.to_string().len() > files::LIMIT {
        return Err(invalid());
    }
    Ok((doc, race, collection))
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
    binding: Binding,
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
    let region = v["resolved"]["region"].as_str().ok_or_else(stale)?.into();
    let (fresh, mut race, collection) = plan(binding, region, v["requested"].clone())?;
    if fresh != v {
        return Err(stale());
    }
    if let (None, Some(source)) = (ticks, collection) {
        race = race.bind_scene(&source).map_err(catalog::content_error)?;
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
    .map_err(|_| {
        if target.is_some() {
            Failure::new(
                6,
                "capture_failed",
                "Unable to capture the race frame",
                Some("--screenshot"),
            )
        } else {
            Failure::new(6, "execution_failed", "Race execution failed", None)
        }
    })?;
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
        Api::Plan {
            binding,
            region,
            input,
        } => plan(binding, region, read(&input)?).map(|(v, _, _)| v),
        Api::Simulate {
            binding,
            input,
            ticks,
        } => consume(binding, input, Some(ticks), None),
        Api::Capture {
            binding,
            input,
            screenshot,
        } => consume(binding, input, None, Some(screenshot)),
    }
}
pub(crate) fn run(mut args: RunArgs, config: Option<PathBuf>) -> Result<(), Failure> {
    let plan = args.plan.take().unwrap();
    let binding = Binding {
        client: args.client.take(),
        content: args.content.take(),
    };
    if config.is_some() || args != RunArgs::default() {
        return Err(Failure::usage(
            "Strict run accepts only --plan and one of --client or --content",
        ));
    }
    emit(consume(binding, plan, None, None).map_err(|mut failure| {
        if failure.field.as_deref() == Some("--input") {
            failure.field = Some("--plan".into());
        }
        failure
    })?)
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
                documents::typed_object(r["profile"].to_string().as_bytes(), "resolved.profile")?;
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
            if a.plan.is_some() || a.has_execution_options() {
                return Err(Failure::usage("share make accepts only race options"));
            }
            crate::launch_race(config, a, Default::default(), Some(crate::Preflight::Share))
                .map_err(Failure::legacy)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_equipment_checks_nested_containers_without_changing_legacy_files() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("build.json");
        let token = |equipment: Value| {
            URL_SAFE_NO_PAD.encode(json!({"schema":"openkart.share/1","race":{
                "profile":{"format":"openkart.profile/1","kart":"vehicle","character":"driver","equipment":equipment},
                "region":"en","track":"course","mode":"time-attack","speed":"standard","laps":1,"era":"auto"
            }}).to_string())
        };
        for invalid in [
            json!({"xunParts":[30,29,28,27]}),
            json!({"xunProgression":[5,[[3,5],[4,5],[1,5]],4]}),
            json!({"xunProgression":{"level":5,"research":4,"skills":[[3,5],[4,5],[1,5]]}}),
        ] {
            std::fs::write(&path, invalid.to_string()).unwrap();
            let legacy = read_equipment(&path, false).unwrap();
            assert!(read_equipment(&path, true)
                .unwrap_err()
                .contains("--race-equipment"));
            let profile = json!({"format":"openkart.profile/1","equipment":invalid});
            assert!(documents::profile(profile.to_string().as_bytes(), "profile").is_err());
            let malformed = token(invalid);
            assert!(Share::decode(&malformed).is_err());
            let err = decode(&malformed).unwrap_err();
            assert_eq!(
                (err.status, err.code, err.committed),
                (4, "invalid_document", false)
            );
            assert_eq!(err.field.as_deref(), Some("--input"));
            let mut named = json!(legacy);
            named["kartId"] = json!(23);
            let spec = decode(&token(named)).unwrap();
            assert_eq!(spec["kartItemId"], 23);
            let mut expected = json!(legacy);
            expected["kartItemId"] = json!(23);
            assert_eq!(spec["profile"]["equipment"], expected);
            std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
            assert_eq!(read_equipment(&path, true).unwrap(), legacy);
        }
    }

    #[test]
    fn share_encode_checks_resolved_shape_before_serializing() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("plan.json");
        let mut plan = json!({
            "schema":"openkart.race-plan/1",
            "requested":{"schema":"openkart.race-spec/1","trackId":"course","kartId":"vehicle","characterId":"driver"},
            "resolved":{"trackId":"course","kartId":"vehicle","characterId":"driver","region":"en",
                "mode":"time-attack","speed":"standard","selectedEra":"auto","laps":1,
                "profile":{"format":"openkart.profile/1","equipment":{"xunParts":[30,29,28,27]}}}
        });
        plan["planRevision"] = json!(catalog::digest(&plan));
        std::fs::write(&input, plan.to_string()).unwrap();
        let err = share(ShareApi::Encode { input }).unwrap_err();
        assert_eq!((err.status, err.code), (4, "invalid_document"));
        assert_eq!(err.field.as_deref(), Some("resolved.profile"));
    }

    #[test]
    fn progression_errors_use_runtime_rules_and_spec_fields() {
        let base = json!({"level":5,"research":4,"skills":[
            {"id":3,"points":5},{"id":4,"points":5},{"id":1,"points":5}
        ]});
        let check = |value| {
            let profile: Profile = serde_json::from_value(json!({
                "format":"openkart.profile/1","equipment":{"xunProgression":value}
            }))
            .unwrap();
            validate_progression(&profile)
        };
        check(base.clone()).unwrap();
        for (path, value, field, message) in [
            ("/level", 6, "level", "level"),
            ("/level", 1, "skills", "budget"),
            ("/research", 1, "research", "research"),
            ("/skills/1/id", 3, "skills", "duplicate"),
        ] {
            let mut invalid = base.clone();
            *invalid.pointer_mut(path).unwrap() = json!(value);
            let err = check(invalid).unwrap_err();
            assert_eq!(
                (err.status, err.code, err.committed),
                (4, "invalid_selection", false)
            );
            assert_eq!(
                err.field.unwrap(),
                format!("profile.equipment.xunProgression.{field}")
            );
            assert!(err.message.contains(message));
        }
        let classic = serde_json::from_value(json!({"format":"openkart.profile/1",
            "equipment":{"classicProgression":{"level":0,"points":[1,0,0,0]}}}))
        .unwrap();
        assert_eq!(
            validate_progression(&classic).unwrap_err().field.as_deref(),
            Some("profile.equipment.classicProgression.points")
        );
    }
}

//! Compile local garage choices into the ordinary profile equipment fields.
use super::*;
use openkart_runtime::host::tuning::{Ability, Tuning};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Debug, Args)]
pub struct TuneArgs {
    // Keep clap's propagated globals separate from the root run shorthand.
    #[arg(
        id = "tune_client",
        long = "client",
        global = true,
        value_name = "CLIENT"
    )]
    client: Option<PathBuf>,
    #[arg(
        id = "tune_region",
        long = "region",
        global = true,
        value_name = "REGION"
    )]
    region: Option<Region>,
    #[arg(id = "tune_kart", long = "kart", global = true, value_name = "KART")]
    kart: Option<String>,
    /// Disambiguate models with multiple catalog rows
    #[arg(long, global = true)]
    kart_item_id: Option<u16>,
    #[command(subcommand)]
    command: TuneCommand,
}

#[derive(Debug, Subcommand)]
enum TuneCommand {
    /// Inspect local tuning keys, levels, slot locks and part choices
    Show {
        #[arg(long)]
        json: bool,
        #[arg(long,value_parser=["tunes","parts","skills","exceed","appearance"])]
        section: Option<String>,
    },
    /// Edit the vehicle in a profile (defaults to the configured file)
    #[command(after_help=include_str!("../help/tune-set.zh-CN.md"))]
    #[command(hide = true)]
    Set {
        path: Option<PathBuf>,
        #[command(flatten)]
        changes: Changes,
        /// Preview without prompts, saved choices or writes.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Default, Debug, Args)]
struct Changes {
    #[command(flatten)]
    appearance: Appearance,
    /// Skip final keyword confirmation (ambiguities still require a choice)
    #[arg(long)]
    bypass_param_confirm: bool,
    /// Comma-separated factory keys, names or groups, optionally KEY=TIER
    #[arg(long)]
    tunes: Option<String>,
    #[arg(long, requires = "tunes")]
    tier: Option<String>,
    /// Install the highest supported Xun parts (requires all four slots unlocked)
    #[arg(long,value_parser=["top"])]
    parts: Option<String>,
    /// Xun level or max
    #[arg(long)]
    level: Option<String>,
    /// Research selection or all
    #[arg(long)]
    research: Option<String>,
    /// Comma-separated Xun keys, names or IDs, optionally KEY=POINTS
    #[arg(long)]
    skills: Option<String>,
    #[arg(long, requires = "skills")]
    points: Option<String>,
    /// Retain the original type and suppress inherited Exceed changes
    #[arg(long,value_parser=["stock"])]
    exceed: Option<String>,
    /// Clear previous performance selections in this file first
    #[arg(long)]
    reset: bool,
}

impl Changes {
    fn performance(&self) -> bool {
        self.reset
            || self.tunes.is_some()
            || self.parts.is_some()
            || self.level.is_some()
            || self.research.is_some()
            || self.skills.is_some()
            || self.exceed.is_some()
    }
}

impl TuneArgs {
    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if let TuneCommand::Set { changes, .. } = &self.command {
            if self.kart.is_none()
                && self.kart_item_id.is_none()
                && changes.appearance.is_empty()
                && !changes.performance()
            {
                return Err(
                    "tune set requires a change, such as --kart, an appearance option or --reset",
                );
            }
        }
        Ok(())
    }
}

fn choices(
    input: &str,
    default: Option<&str>,
    options: &[Ability],
) -> Result<Vec<(u16, u16)>, String> {
    let mut seen = BTreeSet::new();
    input
        .split(',')
        .map(|s| {
            let (query, level) = s.split_once('=').unwrap_or((s, default.unwrap_or("max")));
            let query = query.trim().to_lowercase();
            if query.is_empty() {
                return Err("empty tuning key".into());
            }
            let rank = |a: &Ability| {
                let matches = [
                    a.id.to_string(),
                    a.key.to_lowercase(),
                    a.title.as_deref().unwrap_or_default().to_lowercase(),
                ];
                if matches.contains(&query) {
                    0
                } else if matches.iter().any(|s| s.contains(&query)) {
                    1
                } else {
                    2
                }
            };
            let best = options.iter().map(rank).min().unwrap_or(2);
            let hits = options
                .iter()
                .filter(|a| best < 2 && rank(a) == best)
                .collect::<Vec<_>>();
            let a = match hits.as_slice() {
                [one] => *one,
                [] => {
                    return Err(format!(
                        "unavailable tuning key {query:?}, use tune show --kart KART"
                    ))
                }
                _ => {
                    return Err(format!(
                        "ambiguous {query:?}, select an ID from {:?}",
                        hits.iter().map(|a| a.id).collect::<Vec<_>>()
                    ))
                }
            };
            if !seen.insert(a.id) {
                return Err(format!("duplicate selection {}", a.key));
            }
            let tier = match level.trim() {
                "max" => a.tiers.keys().next_back().copied(),
                s => s.parse().ok().filter(|id| a.tiers.contains_key(id)),
            }
            .ok_or_else(|| format!("invalid tier or points {level:?} for {}", a.key))?;
            Ok((a.id, tier))
        })
        .collect()
}

fn progression(changes: &Changes, info: &Tuning, previous: Value) -> Result<Value, String> {
    let max = info
        .budgets
        .len()
        .checked_sub(1)
        .filter(|n| *n > 0)
        .ok_or("no Xun level table for this vehicle")?;
    let level = match changes.level.as_deref() {
        Some("max") => max,
        Some(s) => s.parse().map_err(|_| "invalid level")?,
        None => previous["level"]
            .as_u64()
            .ok_or("set --level to allocate skills")? as usize,
    };
    let skills = match &changes.skills {
        Some(s) => choices(s, changes.points.as_deref(), &info.skills)?
            .into_iter()
            .map(|(id, points)| json!({"id":id,"points":points}))
            .collect(),
        None => previous["skills"].as_array().cloned().unwrap_or_default(),
    };
    let research = match changes.research.as_deref() {
        Some("all") => Some(4),
        Some(s) => Some(s.parse::<u64>().map_err(|_| "invalid research")?),
        None => previous["research"].as_u64(),
    };
    let (result, spent, budget) = compile_progression(info, level, skills, research)?;
    eprintln!("Xun skill points: {spent}/{budget}");
    Ok(result)
}

pub(super) fn compile_progression(
    info: &Tuning,
    level: usize,
    mut skills: Vec<Value>,
    research: Option<u64>,
) -> Result<(Value, u64, u16), String> {
    let budget = *info
        .budgets
        .get(level)
        .ok_or("level exceeds local maximum")?;
    if skills.len() > 3 {
        return Err("too many skills".into());
    }
    skills.resize(3, json!({"id":0,"points":0}));
    let spent: u64 = skills.iter().filter_map(|s| s["points"].as_u64()).sum();
    if spent > u64::from(budget) {
        return Err(format!("skills spend {spent} points, budget {budget}"));
    }
    let mut required = 0;
    for s in &skills {
        required |= match s["id"].as_u64() {
            Some(0..=3) => 0,
            Some(4..=6) => 1,
            Some(7..=9) => 2,
            _ => return Err("unsupported skill".into()),
        }
    }
    let research = research.unwrap_or(required + 1);
    if !(1..=4).contains(&research) || (research - 1) & required != required {
        return Err("skill row locked, choose --research all or an open row".into());
    }
    Ok((
        json!({"level":level,"skills":skills,"research":research}),
        spent,
        budget,
    ))
}

fn apply(p: &mut Profile, kart: Option<String>, t: &Tuning, c: &Changes) -> Result<(), String> {
    let e = &mut p.equipment;
    if c.reset {
        e.factory_abilities = None;
        e.xun_parts = None;
        e.xun_progression = None;
        e.classic_progression = None;
        e.classic_coating_slot = None;
        e.x_v1_parts = None;
        e.plant_parts = None;
        e.exceed = None;
        p.stock_exceed = false;
    }
    if let Some(tunes) = &c.tunes {
        let selected = choices(tunes, c.tier.as_deref(), &t.tunes)?;
        if selected.len() > t.sockets {
            return Err(format!("only {} factory sockets available", t.sockets));
        }
        e.factory_abilities = Some(
            selected
                .into_iter()
                .map(|(id, tier)| id * 100 + tier)
                .collect(),
        );
    }
    if c.parts.is_some() {
        if t.parts.len() != 4 {
            return Err("no full Xun part set available".into());
        }
        let mut parts = json!({});
        for (name, slot) in &t.parts {
            if slot.locked {
                return Err(format!("{name} slot locked"));
            }
            let best = slot
                .options
                .iter()
                .min_by_key(|p| (p.rarity, std::cmp::Reverse(p.tier)))
                .ok_or_else(|| format!("no eligible {name} part"))?;
            if slot
                .options
                .iter()
                .filter(|p| (p.rarity, p.tier) == (best.rarity, best.tier))
                .count()
                != 1
            {
                return Err(format!("ambiguous {name} tier"));
            }
            parts[name] = best.id.into();
        }
        e.xun_parts = Some(serde_json::from_value(parts).map_err(|e| e.to_string())?);
    }
    if c.level.is_some() || c.skills.is_some() || c.research.is_some() {
        let selection = progression(c, t, json!(e.xun_progression))?;
        e.xun_progression = Some(serde_json::from_value(selection).map_err(|e| e.to_string())?);
    }
    if c.exceed.is_some() {
        if t.stock_exceed.is_none() {
            return Err("no authored stock Exceed type".into());
        }
        p.stock_exceed = true;
        e.exceed = None;
    }
    *e = std::mem::take(e).overlay(c.appearance.selection(t.grade));
    // A vehicle borrowed for validation must not become a permanent choice.
    if let Some(kart) = kart {
        p.kart = Some(kart);
        if e.kart_item_id != Some(t.kart_item_id) {
            e.kart_item_id = None;
        }
    } else if !c.performance() {
        return Ok(());
    }
    let selected_row = e.kart_item_id.take();
    if e.uses_explicit_build() || (!c.reset && selected_row == Some(t.kart_item_id)) {
        e.kart_item_id = Some(t.kart_item_id);
    }
    Ok(())
}

fn print_summary(kart: &str, t: &Tuning) {
    println!("{kart}  (kartItemId {})", t.kart_item_id);
    if let Some(fixed) = &t.fixed {
        println!("Fixed factory abilities: {fixed}");
    } else if t.tunes.is_empty() {
        println!("No selectable factory abilities.");
    } else {
        println!("Factory sockets: {}", t.sockets);
    }
    for (name, options) in [("tune", &t.tunes), ("skill", &t.skills)] {
        for ability in options {
            let tiers = ability
                .tiers
                .iter()
                .map(|(id, value)| format!("{id}={value}"))
                .collect::<Vec<_>>()
                .join("  ");
            println!(
                "{name} {}  {}  {}  {tiers}",
                ability.id,
                ability.key,
                ability.title.as_deref().unwrap_or_default()
            );
        }
    }
    if !t.skills.is_empty() {
        println!("Skill budgets from level zero: {:?}", t.budgets);
    }
    for (name, slot) in &t.parts {
        let best = slot
            .options
            .iter()
            .min_by_key(|p| (p.rarity, std::cmp::Reverse(p.tier)));
        let state = if slot.locked {
            "locked".into()
        } else if let Some(part) = best {
            format!(
                "top {} {}",
                part.id,
                part.title.as_deref().unwrap_or_default()
            )
        } else {
            "no eligible part".into()
        };
        println!(
            "{name}: stock {}, {state}",
            slot.stock.map_or_else(|| "?".into(), |v| v.to_string())
        );
    }
    if let Some(id) = t.stock_exceed {
        println!("Exceed: stock {id}. Automatic changes unavailable. See --section exceed.");
    }
}

pub fn execute(config: Option<&Path>, args: TuneArgs) -> Result<(), String> {
    if matches!(args.command, TuneCommand::Set { .. }) {
        return Err("Use profile edit --profile FILE. resetPerformance must be a separate, exclusive change".into());
    }
    execute_with_profile(config, args, None)
}

pub(super) fn edit_appearance(
    config: Option<&Path>,
    path: PathBuf,
    profile: (Profile, Vec<u8>),
    client: Option<PathBuf>,
    region: Option<Region>,
    appearance: Appearance,
    bypass_param_confirm: bool,
) -> Result<(), String> {
    execute_with_profile(
        config,
        TuneArgs {
            client,
            region,
            kart: None,
            kart_item_id: None,
            command: TuneCommand::Set {
                path: Some(path),
                changes: Changes {
                    appearance,
                    bypass_param_confirm,
                    ..Default::default()
                },
                dry_run: false,
            },
        },
        Some(profile),
    )
}

fn execute_with_profile(
    config: Option<&Path>,
    args: TuneArgs,
    edited: Option<(Profile, Vec<u8>)>,
) -> Result<(), String> {
    let config = active_config_path(config)?;
    let cfg = ResolvedConfig::load(&config)?;
    let client = args.client.or(cfg.client).ok_or_else(no_client_error)?;
    let region = args.region.unwrap_or(cfg.region);
    let (mut pack, catalog) = RacePack::discover(&client, region, &mut |_| {})?;
    let path = match &args.command {
        TuneCommand::Set { path, .. } => path.as_ref().or(cfg.profile.as_ref()),
        TuneCommand::Show { .. } if args.kart.is_none() && args.kart_item_id.is_none() => {
            cfg.profile.as_ref()
        }
        _ => None,
    }
    .cloned();
    let (mut p, original) = match edited {
        Some(edited) => edited,
        None => path
            .as_ref()
            .map(|p| Profile::snapshot(p))
            .transpose()?
            .unwrap_or_default(),
    };
    let switch = args.kart.is_some() || args.kart_item_id.is_some();
    let row = args.kart_item_id.or_else(|| {
        args.kart
            .is_none()
            .then_some(p.equipment.kart_item_id)
            .flatten()
    });
    let kart = if let Some(query) = args.kart.or_else(|| {
        args.kart_item_id
            .is_none()
            .then(|| p.kart.clone())
            .flatten()
    }) {
        catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Name(query))?
    } else if let Some(id) = row {
        catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?
    } else {
        catalog.resolve(
            AssetKind::Kart,
            cfg.kart
                .as_deref()
                .ok_or("provide --kart or --kart-item-id")?,
        )?
    };
    let id = match row {
        Some(id) => id,
        None => kart_row(&mut pack, &kart)?,
    };
    let info = pack.tuning(&kart, id)?;
    match args.command {
        TuneCommand::Show { json, section } => {
            if !json && section.is_none() {
                print_summary(&kart, &info);
                println!("Appearance: use --section appearance for items by engine grade. Slot locks are checked on set.");
                return Ok(());
            }
            let mut view = json!(info);
            view["kart"] = kart.into();
            if !info.exceed_types.is_empty() {
                view["exceedChange"] = json!(
                    "Requires complete explicit fields. The type table alone is insufficient."
                );
            }
            if section.as_deref() == Some("appearance") || section.is_none() {
                view["appearance"] = Appearance::catalog(&mut pack, info.grade)?;
            }
            if let Some(section) = section {
                view.as_object_mut().unwrap().retain(|k, _| {
                    matches!(k.as_str(), "kart" | "kartItemId" | "grade")
                        || match section.as_str() {
                            "skills" => matches!(k.as_str(), "skills" | "budgets"),
                            "tunes" => matches!(k.as_str(), "tunes" | "fixed" | "sockets"),
                            "exceed" => k.to_lowercase().contains("exceed"),
                            _ => k == &section,
                        }
                });
            }
            if json {
                println!("{view}")
            } else {
                print!(
                    "{}",
                    serde_yaml::to_string(&view).map_err(|e| e.to_string())?
                )
            }
        }
        TuneCommand::Set {
            mut changes,
            dry_run,
            ..
        } => {
            let path = path
                .as_ref()
                .ok_or("provide a profile file or configure profile in YAML")?;
            let pending = changes.appearance.resolve(
                &mut pack,
                info.grade,
                &config,
                &client,
                region,
                changes.bypass_param_confirm,
                dry_run,
            )?;
            if args.kart_item_id.is_some() {
                p.equipment.kart_item_id = args.kart_item_id;
            }
            apply(&mut p, switch.then(|| kart.clone()), &info, &changes)?;
            // Bootstrap without starting a recorder. A partial profile can still
            // be edited before its rider is chosen.
            let track = select_asset(&catalog, AssetKind::Track, cfg.track.as_deref(), &client)?;
            let character = match (&p.character, &p.equipment.character_id) {
                (None, Some(item)) => catalog.resolve_item(AssetKind::Character, item)?,
                _ => select_asset(
                    &catalog,
                    AssetKind::Character,
                    p.character.as_deref().or(cfg.character.as_deref()),
                    &client,
                )?,
            };
            let mut build = p.equipment.clone();
            build.character_id = None;
            let options = RaceOptions {
                laps: catalog.default_laps(&track),
                speed: catalog.resolve_speed(cfg.speed.map(|s| s.as_str()))?,
                mode: cfg.mode,
                era: openkart_runtime::Era::Auto,
                ghost: openkart_runtime::GhostMode::Off,
            };
            let race = Race::load_from_pack(
                pack.with_records(openkart_runtime::Records::Disabled),
                &track,
                &kart,
                &character,
                options,
                Some(build),
                None,
                &mut |_| {},
            )?;
            let eligible = race.ineligible_reason().is_none();
            race.into_headless_session()?;
            eprintln!(
                "Profile alone: official PB {}, {}",
                if eligible { "eligible" } else { "disabled" },
                if p.equipment.uses_explicit_build() {
                    "requires --ghost off"
                } else {
                    "--ghost best allowed"
                }
            );
            finish_edit(path, &original, &p, dry_run, || pending.commit())?;
        }
    }
    Ok(())
}

// The one persistence boundary shared by tune set and profile appearance edits.
fn finish_edit(
    path: &Path,
    original: &[u8],
    p: &Profile,
    dry_run: bool,
    remember: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if dry_run {
        println!(
            "{}",
            serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?
        )
    } else {
        let changed = p.save_changed(path, original)?;
        let status = if changed { "Updated" } else { "Unchanged" };
        eprintln!(
            "{status} {}. Run profile check with your intended race flags.",
            path.display()
        );
        if let Err(error) = remember() {
            eprintln!("Warning: profile operation succeeded, but choices were not saved: {error}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn option(id: u16, key: &str) -> Ability {
        Ability {
            id,
            key: key.into(),
            title: Some(format!("sample-{id}")),
            tiers: [(1, 8.), (2, -3.)].into(),
        }
    }
    #[test]
    fn highest_authored_tier_and_unambiguous_keys() {
        let rows = [option(3, "speed-a"), option(7, "speed-b")];
        assert_eq!(
            choices("speed-a,sample-7=1", None, &rows).unwrap(),
            [(3, 2), (7, 1)]
        );
        for query in ["speed", "unknown", "speed-a,3", "3=0", "7=4", ""] {
            assert!(choices(query, None, &rows).is_err(), "{query}");
        }
    }
    #[test]
    fn preview_and_failed_saves_never_commit_choices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("player.json");
        let before = Profile::default();
        let after = Profile {
            kart: Some("example".into()),
            ..before.clone()
        };
        let snapshot = serde_json::to_vec(&before).unwrap();
        finish_edit(&path, &snapshot, &after, true, || {
            panic!("preview wrote choices")
        })
        .unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        finish_edit(&path, &snapshot, &after, false, || {
            panic!("failed edit wrote choices")
        })
        .unwrap_err();
        let path = dir.path().join("player.json");
        before.create(&path).unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        finish_edit(&path, &snapshot, &after, false, || {
            assert_eq!(Profile::load(&path)?, after);
            Err("simulated mapping error".into())
        })
        .unwrap();
        let compact = serde_json::to_vec(&after).unwrap();
        std::fs::write(&path, &compact).unwrap();
        finish_edit(&path, &compact, &after, false, || Ok(())).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), compact);
    }

    #[test]
    fn appearance_borrows_vehicle_and_respects_existing_row() {
        let t = Tuning {
            kart_item_id: 60123,
            ..Default::default()
        };
        let changes = Changes {
            appearance: Appearance {
                decal: Some("synthetic".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut p = Profile::default();
        apply(&mut p, None, &t, &changes).unwrap();
        assert_eq!(p.kart, None);
        assert_eq!(p.equipment.kart_item_id, None);
        p.equipment.kart_item_id = Some(t.kart_item_id);
        let before = p.clone();
        apply(&mut p, None, &t, &changes).unwrap();
        assert_eq!(p, before);
        apply(&mut p, Some("explicit".into()), &t, &changes).unwrap();
        assert_eq!(p.kart.as_deref(), Some("explicit"));
        assert_eq!(p.equipment.kart_item_id, Some(t.kart_item_id));
    }

    #[test]
    fn tuning_preserves_other_slots_and_enforces_limits() {
        let mut p = Profile {
            character: Some("driver".into()),
            ..Default::default()
        };
        p.equipment.skid_mark_id = Some(EquipmentItem::Name("stripe".into()));
        let original = p.equipment.clone();
        let mut t = Tuning {
            kart_item_id: 81,
            tunes: vec![option(2, "alpha")],
            sockets: 1,
            ..Default::default()
        };
        let c = Changes {
            tunes: Some("alpha".into()),
            ..Default::default()
        };
        apply(&mut p, None, &t, &c).unwrap();
        assert_eq!(p.equipment.skid_mark_id, original.skid_mark_id);
        assert_eq!(p.character.as_deref(), Some("driver"));
        assert_eq!(p.equipment.kart_item_id, Some(81));
        t.sockets = 0;
        assert!(apply(&mut p, None, &t, &c).is_err());
        apply(
            &mut p,
            None,
            &t,
            &Changes {
                reset: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p.equipment, original);
    }
    #[test]
    fn appearance_switches_categories_without_creating_a_performance_build() {
        let mut p = Profile::default();
        let mut t = Tuning {
            grade: Some(8),
            kart_item_id: 81,
            tunes: vec![option(2, "alpha")],
            sockets: 1,
            ..Default::default()
        };
        let mut c = Changes {
            appearance: Appearance {
                tail_light: Some("41".into()),
                wrap: Some("42".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        apply(&mut p, None, &t, &c).unwrap();
        assert_eq!(p.equipment.parts_tail_lamp_id, Some(EquipmentItem::Id(41)));
        assert_eq!(p.equipment.parts_coating_id, Some(EquipmentItem::Id(42)));
        assert!(!p.equipment.uses_explicit_build());
        assert!(p.equipment.kart_item_id.is_none());
        t.grade = Some(9);
        c.tunes = Some("alpha".into());
        apply(&mut p, None, &t, &c).unwrap();
        assert!(p.equipment.parts_tail_lamp_id.is_none() && p.equipment.parts_coating_id.is_none());
        assert!(p.equipment.uses_explicit_build());
        assert_eq!(p.equipment.kart_item_id, Some(t.kart_item_id));
        apply(
            &mut p,
            None,
            &t,
            &Changes {
                reset: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!p.equipment.uses_explicit_build());
        assert!(p.equipment.kart_item_id.is_none());
        assert_eq!(
            p.equipment.parts_tail_lamp12_id,
            Some(EquipmentItem::Id(41))
        );
        assert_eq!(p.equipment.parts_coating12_id, Some(EquipmentItem::Id(42)));
    }

    #[test]
    fn progression_derives_open_rows_pads_and_checks_budget() {
        let info = Tuning {
            budgets: vec![0, 3, 7],
            skills: vec![option(4, "alpha"), option(8, "beta")],
            ..Default::default()
        };
        let mut c = Changes {
            level: Some("max".into()),
            skills: Some("alpha,beta".into()),
            ..Default::default()
        };
        let result = progression(&c, &info, Value::Null).unwrap();
        assert_eq!(result["research"], 4);
        assert_eq!(result["skills"][2], json!({"id":0,"points":0}));
        c.research = Some("2".into());
        assert!(progression(&c, &info, Value::Null).is_err());
        c.research = None;
        c.level = Some("1".into());
        assert!(progression(&c, &info, Value::Null).is_err());
    }
}

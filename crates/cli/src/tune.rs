//! Compile local garage choices into the ordinary profile equipment fields.
use super::*;
use openkart_runtime::host::tuning::Tuning;
use serde_json::{json, Value};

#[derive(Debug, Args)]
pub struct TuneArgs {
    // Keep clap's propagated globals separate from the root run shorthand.
    /// Local Data directory containing aaa.pk.
    #[arg(
        id = "tune_client",
        long = "client",
        global = true,
        value_name = "CLIENT"
    )]
    client: Option<PathBuf>,
    /// Resource locale for names and item lookup.
    #[arg(
        id = "tune_region",
        long = "region",
        global = true,
        value_name = "REGION"
    )]
    region: Option<Region>,
    /// Use this profile and its garage instead of the configured profile.
    #[arg(
        id = "tune_profile",
        long = "profile",
        global = true,
        value_name = "FILE"
    )]
    profile: Option<PathBuf>,
    /// Kart model to inspect.
    #[arg(id = "tune_kart", long = "kart", global = true, value_name = "KART")]
    kart: Option<String>,
    /// Disambiguate models with multiple catalog rows
    #[arg(
        id = "tune_kart_item_id",
        long = "kart-item-id",
        global = true,
        value_name = "KART_ITEM_ID"
    )]
    kart_item_id: Option<u16>,
    #[command(subcommand)]
    command: TuneCommand,
}

#[derive(Debug, Subcommand)]
enum TuneCommand {
    /// Inspect local tuning keys, levels, slot locks and part choices
    Show {
        /// Print tuning data as JSON.
        #[arg(long)]
        json: bool,
        /// Limit output to one tuning table.
        #[arg(long,value_parser=["tunes","parts","skills","exceed","appearance"])]
        section: Option<String>,
    },
}
pub(crate) fn required_research(skills: &[Value]) -> Result<u64, String> {
    let mut required = 0;
    for s in skills {
        required |= match s["id"].as_u64() {
            Some(0..=3) => 0,
            Some(4..=6) => 1,
            Some(7..=9) => 2,
            _ => return Err("unsupported skill".into()),
        }
    }
    Ok(required)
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
    let required = required_research(&skills)?;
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

fn print_summary(kart: &str, row: u16, t: &Tuning) {
    println!("{kart}  (kartItemId {row})");
    if row != t.kart_item_id {
        println!("effectiveKartItemId {}", t.kart_item_id);
    }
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
    // Fully specified inspection has no dependencies on ambient player settings.
    // An explicit profile provides the selector independently of YAML.
    let cfg = if args.client.is_some()
        && args.region.is_some()
        && (args.profile.is_some()
            || (config.is_none() && (args.kart.is_some() || args.kart_item_id.is_some())))
    {
        ResolvedConfig::from_file(Path::new(""), None)?
    } else {
        ResolvedConfig::load(&active_config_path(config)?)?
    };
    let client = args.client.or(cfg.client).ok_or_else(no_client_error)?;
    let region = args.region.unwrap_or(cfg.region);
    let (mut pack, catalog) = RacePack::discover(&client, region, &mut |_| {})?;
    let path = args.profile.as_deref().or(cfg.profile.as_deref());
    let p = if args.kart_item_id.is_none() || args.profile.is_some() {
        path.map(Profile::load).transpose()?.unwrap_or_default()
    } else {
        Profile::default()
    };
    let row = args.kart_item_id.or(p.equipment.kart_item_id);
    let query = args
        .kart
        .as_ref()
        .or_else(|| p.kart.as_ref().filter(|_| args.kart_item_id.is_none()));
    let kart = if let Some(query) = query {
        catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Name(query.clone()))?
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
    let row = if args.kart_item_id.is_none() {
        machine::cars::race_player(&p, path, &catalog, &kart, args.kart.is_some())?
            .equipment
            .kart_item_id
    } else {
        row
    };
    let id = match row {
        Some(id) => id,
        None => kart_row(&mut pack, &kart)?,
    };
    let info = pack.tuning(&kart, id)?;
    match args.command {
        TuneCommand::Show { json, section } => {
            if !json && section.is_none() {
                print_summary(&kart, id, &info);
                println!("Appearance: use --section appearance for items by engine grade. Profile edits validate slot locks.");
                return Ok(());
            }
            let mut view = json!(info);
            view["kart"] = kart.into();
            // Tuning tables can be shared by multiple distinct inventory rows.
            view["kartItemId"] = id.into();
            view["effectiveKartItemId"] = info.kart_item_id.into();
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
                    matches!(
                        k.as_str(),
                        "kart" | "kartItemId" | "effectiveKartItemId" | "grade"
                    ) || match section.as_str() {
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
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progression_derives_open_rows_pads_and_checks_budget() {
        let info = Tuning {
            budgets: vec![0, 3, 7],
            ..Default::default()
        };
        let skills = vec![json!({"id":4,"points":2}), json!({"id":8,"points":2})];
        let (result, spent, budget) = compile_progression(&info, 2, skills.clone(), None).unwrap();
        assert_eq!((spent, budget), (4, 7));
        assert_eq!(result["research"], 4);
        assert_eq!(result["skills"][2], json!({"id":0,"points":0}));
        assert!(compile_progression(&info, 2, skills.clone(), Some(2)).is_err());
        assert!(compile_progression(&info, 1, skills, None).is_err());
    }
}

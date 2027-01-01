//! Direct player edits. No interactive resolver, remembered choices or race session.
use super::{
    catalog,
    compile::{self, Intent, Patch, Skill, Tune},
    documents, files, Failure, Update,
};
use crate::{
    active_config_path, params, search, Appearance, AssetEntry, AssetKind, Catalog, EquipmentSlot,
    Profile, RacePack, Region, ResolvedConfig,
};
use clap::{Args, Subcommand};
use openkart_runtime::host::tuning::{Ability, Tuning};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug, Subcommand)]
pub enum TuneApi {
    /// Compile without writing. Switching karts or resolving an unbound player uses the active garage unless --profile is supplied.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Compile {
        #[command(flatten)]
        pack: catalog::Pack,
        /// JSON file or - for bounded stdin.
        #[arg(long, value_name = "FILE")]
        input: PathBuf,
        #[command(flatten)]
        source: super::ProfileSource,
    },
}
pub(super) fn execute(command: TuneApi) -> Result<Value> {
    match command {
        TuneApi::Compile {
            pack,
            input,
            source,
        } => compile::execute(pack, &input, source),
    }
}

#[derive(Debug, Args)]
pub struct EditArgs {
    /// Existing profile file.
    #[arg(
        long,
        required_unless_present = "default_profile",
        conflicts_with = "default_profile"
    )]
    profile: Option<PathBuf>,
    /// Target the file referenced by YAML.
    #[arg(long)]
    default_profile: bool,
    /// Replace a profile field with a JSON value, repeat for multiple fields.
    #[arg(long, value_name = "PATH=JSON")]
    set: Vec<String>,
    /// Remove a profile field by path.
    #[arg(long, value_name = "PATH")]
    unset: Vec<String>,
    /// Store a display nickname, or pass an empty value to clear it.
    #[arg(long)]
    nickname: Option<String>,
    /// Local Data directory containing aaa.pk.
    #[arg(long)]
    client: Option<PathBuf>,
    /// Resource locale for names and item lookup.
    #[arg(long)]
    region: Option<Region>,
    /// Select a model by name or keyword.
    #[arg(long)]
    kart: Option<String>,
    /// Exact kart model ID.
    #[arg(long, conflicts_with = "kart")]
    kart_id: Option<String>,
    /// Numeric equipment row for the selected kart.
    #[arg(long)]
    kart_item_id: Option<u16>,
    /// Character name or keyword.
    #[arg(long)]
    character: Option<String>,
    /// Exact character model ID.
    #[arg(long, conflicts_with = "character")]
    character_id: Option<String>,
    /// Numeric rider color.
    #[arg(long)]
    rider_color: Option<u32>,
    #[command(flatten)]
    appearance: Appearance,
    /// Exact equipment ID for tire marks.
    #[arg(long, conflicts_with = "skid_mark")]
    skid_mark_id: Option<String>,
    /// Exact equipment ID for exhaust effects.
    #[arg(long, conflicts_with = "exhaust")]
    exhaust_id: Option<String>,
    /// Exact equipment ID for tail lights.
    #[arg(long, conflicts_with = "tail_light")]
    tail_light_id: Option<String>,
    /// Exact equipment ID for kart coating.
    #[arg(long, conflicts_with = "wrap")]
    wrap_id: Option<String>,
    /// Exact equipment ID for paint.
    #[arg(long, conflicts_with = "color")]
    color_id: Option<String>,
    /// Exact equipment ID for the license plate.
    #[arg(long, conflicts_with = "plate")]
    plate_id: Option<String>,
    /// Exact equipment ID for the decal.
    #[arg(long, conflicts_with = "decal")]
    decal_id: Option<String>,
    /// Clear performance and the classic coating slot.
    #[arg(long,conflicts_with_all=["tunes","parts","level","research","skills","exceed"])]
    reset_performance: bool,
    /// Comma-separated KEY[=TIER] choices.
    #[arg(long)]
    tunes: Option<String>,
    /// Default tier for tunes without an explicit tier, or max.
    #[arg(long, requires = "tunes")]
    tier: Option<String>,
    /// top or comma-separated SLOT=ID choices.
    #[arg(long)]
    parts: Option<String>,
    /// Level number or max.
    #[arg(long)]
    level: Option<String>,
    /// Research number or all.
    #[arg(long)]
    research: Option<String>,
    /// Comma-separated KEY[=POINTS] choices.
    #[arg(long)]
    skills: Option<String>,
    /// Default points for skills without an explicit value, or max.
    #[arg(long, requires = "skills")]
    points: Option<String>,
    /// Use the stock vehicle type.
    #[arg(long,value_parser=["stock"])]
    exceed: Option<String>,
    #[command(flatten)]
    options: Update,
    /// Include resolved context and the full replayable patch. Preserve any kartBindings.
    #[arg(long)]
    explain: bool,
    /// Emit the file-change protocol.
    #[arg(long)]
    json: bool,
    /// Always enabled.
    #[arg(long)]
    non_interactive: bool,
}

fn pick(entries: &[AssetEntry], q: &str, exact: bool, flag: &str) -> Result<String> {
    let query = q.trim();
    if query.is_empty() {
        return Err(Failure::usage("Empty selector"));
    }
    let mut hits = if exact {
        entries.iter().filter(|e| e.id == q).collect::<Vec<_>>()
    } else {
        let ranked = search::ranked(entries, query);
        let best = ranked.first().map(|(rank, _)| rank.0);
        ranked
            .into_iter()
            .take_while(|(rank, _)| Some(rank.0) == best)
            .map(|(_, e)| e)
            .collect()
    };
    hits.sort_by_key(|e| &e.id);
    hits.dedup_by_key(|e| &e.id);
    match hits.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => Err(Failure::new(
            3,
            "not_found",
            format!("No matching {flag}"),
            None,
        )),
        _ => {
            let mut err = Failure::new(3, "ambiguous", format!("Choose an exact {flag}"), None);
            err.candidates = hits
                .iter()
                .take(5)
                .map(|e| json!({"id":e.id,"name":e.name,"hintArgv":[flag,e.id]}))
                .collect();
            Err(err)
        }
    }
}

fn choose_abilities(
    s: &str,
    default: Option<&str>,
    options: &[Ability],
    flag: &str,
) -> Result<Vec<(u16, u16)>> {
    let mut selected = vec![];
    for part in s.split(',') {
        let (key, n) = part
            .split_once('=')
            .unwrap_or((part, default.unwrap_or("max")));
        let entries = options
            .iter()
            .flat_map(|a| {
                std::iter::once(&a.key)
                    .chain(a.title.iter())
                    .map(move |name| AssetEntry {
                        aliases: Vec::new(),
                        id: a.id.to_string(),
                        name: Some(name.clone()),
                    })
            })
            .collect::<Vec<_>>();
        let id = pick(
            &entries,
            key.trim(),
            key.trim().parse::<u16>().is_ok(),
            flag,
        )?;
        let a = options
            .iter()
            .find(|a| a.id.to_string() == id)
            .ok_or_else(compile::invalid)?;
        let tier = match n.trim() {
            "max" => a.tiers.keys().next_back().copied(),
            v => v.parse().ok(),
        }
        .ok_or_else(compile::invalid)?;
        selected.push((a.id, tier));
    }
    Ok(selected)
}

fn choose_parts(input: &str, t: &Tuning) -> Result<BTreeMap<String, u16>> {
    let mut parts = BTreeMap::new();
    if input == "top" {
        if t.parts.len() != 4 {
            return Err(compile::invalid());
        }
        for (name, slot) in &t.parts {
            let rank =
                |p: &openkart_runtime::host::tuning::Part| (p.rarity, std::cmp::Reverse(p.tier));
            let best = slot
                .options
                .iter()
                .map(rank)
                .min()
                .ok_or_else(compile::invalid)?;
            let hits = slot
                .options
                .iter()
                .filter(|p| rank(p) == best)
                .collect::<Vec<_>>();
            if hits.len() != 1 {
                let mut err = Failure::new(3, "ambiguous", "Choose exact parts", Some("--parts"));
                err.candidates=hits.iter().take(5).map(|p|json!({"id":p.id,"name":p.title,"hintArgv":["--parts",format!("{name}={}",p.id)]})).collect();
                return Err(err);
            }
            parts.insert(name.to_string(), hits[0].id);
        }
    } else {
        for part in input.split(',') {
            let (name, id) = part.split_once('=').ok_or_else(compile::invalid)?;
            if parts
                .insert(name.into(), id.parse().map_err(|_| compile::invalid())?)
                .is_some()
            {
                return Err(compile::invalid());
            }
        }
    }
    Ok(parts)
}

fn choose_level(input: &str, t: &Tuning) -> Result<u8> {
    if input == "max" {
        t.budgets
            .len()
            .checked_sub(1)
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(compile::invalid)
    } else {
        input.parse().map_err(|_| compile::invalid())
    }
}

/// Compile only the requested per-race fields. Keep all other inherited selectors
/// in their original form, including names and generation-qualified keys.
pub(crate) fn race_tuning(
    args: &crate::RunArgs,
    t: &Tuning,
    equipment: &mut crate::RaceEquipmentSelection,
) -> std::result::Result<Option<Value>, String> {
    let intent = Intent {
        parts: args
            .parts
            .as_deref()
            .map(|s| choose_parts(s, t))
            .transpose()
            .map_err(|e| {
                let mut message = format!("--parts: {}", e.message);
                for candidate in e.candidates {
                    message.push_str(&format!(" {candidate}"));
                }
                message
            })?,
        level: args
            .level
            .as_deref()
            .map(|s| choose_level(s, t))
            .transpose()
            .map_err(|_| "--level requires a supported Xun level or max")?,
        ..Default::default()
    };
    let mut base = Profile::default();
    if intent.level.is_some() {
        base.equipment
            .xun_progression
            .clone_from(&equipment.xun_progression);
    }
    let mut patch = Patch::default();
    intent.apply(&base, t, &mut patch).map_err(|e| e.message)?;
    let (_, after) = patch.finish(&base).map_err(|e| e.message)?;
    compile::validate(&after, t).map_err(|e| e.message)?;
    *equipment = std::mem::take(equipment).overlay(after.equipment);
    // Expose the validated item rows separately from the portable selectors.
    Ok(intent.parts.map(|parts| {
        let mut details = json!({});
        for (slot, id) in parts {
            if let Some(part) = t
                .parts
                .get(slot.as_str())
                .and_then(|s| s.options.iter().find(|p| p.id == id))
            {
                details[slot] = json!({"itemId":part.id, "tier":part.tier, "rarity":part.rarity});
            }
        }
        details
    }))
}

impl EditArgs {
    fn performance(&self) -> bool {
        self.tunes.is_some()
            || self.parts.is_some()
            || self.level.is_some()
            || self.research.is_some()
            || self.skills.is_some()
            || self.exceed.is_some()
    }
    fn intent(&self, t: &Tuning) -> Result<Intent> {
        let number = |s: &str| s.parse::<u8>().map_err(|_| compile::invalid());
        Ok(Intent {
            tunes: self
                .tunes
                .as_deref()
                .map(|s| {
                    choose_abilities(s, self.tier.as_deref(), &t.tunes, "--tunes")
                        .map(|l| l.into_iter().map(|(id, tier)| Tune { id, tier }).collect())
                })
                .transpose()?,
            skills: self
                .skills
                .as_deref()
                .map(|s| {
                    choose_abilities(s, self.points.as_deref(), &t.skills, "--skills").map(|l| {
                        l.into_iter()
                            .map(|(id, points)| Skill { id, points })
                            .collect()
                    })
                })
                .transpose()?,
            parts: self
                .parts
                .as_deref()
                .map(|s| choose_parts(s, t))
                .transpose()?,
            level: self
                .level
                .as_deref()
                .map(|s| choose_level(s, t))
                .transpose()?,
            research: self
                .research
                .as_deref()
                .map(|s| if s == "all" { Ok(4) } else { number(s) })
                .transpose()?,
            exceed: self.exceed.clone(),
            reset_performance: false,
        })
    }
    fn exact_appearance(&self) -> [Option<&str>; 7] {
        [
            self.skid_mark_id.as_deref(),
            self.exhaust_id.as_deref(),
            self.tail_light_id.as_deref(),
            self.wrap_id.as_deref(),
            self.color_id.as_deref(),
            self.plate_id.as_deref(),
            self.decal_id.as_deref(),
        ]
    }
    fn appearance_requested(&self) -> bool {
        !self.appearance.is_empty() || self.exact_appearance().iter().any(Option::is_some)
    }
    fn switch(&self) -> bool {
        self.kart.is_some() || self.kart_id.is_some() || self.kart_item_id.is_some()
    }

    fn vehicle(
        &self,
        pack: &mut RacePack,
        cat: &Catalog,
        p: &Profile,
        garage: &mut files::cars::Snapshot,
        cfg: Option<&ResolvedConfig>,
    ) -> Result<(String, u16)> {
        let row = self.kart_item_id.or_else(|| {
            if self.switch() {
                None
            } else {
                p.equipment
                    .kart_item_id
                    .or_else(|| cfg.and_then(|c| crate::default_kart_row(c, Some(p))))
            }
        });
        let eq = pack.equipment_catalog().map_err(catalog::invalid_pack)?;
        let rows = eq
            .items(EquipmentSlot::Kart)
            .map_err(catalog::invalid_pack)?;
        let query = self
            .kart_id
            .as_deref()
            .or(self.kart.as_deref())
            .or_else(|| {
                if self.switch() {
                    None
                } else {
                    p.kart.as_deref().or_else(|| {
                        if row.is_none() {
                            cfg.and_then(|c| c.kart.as_deref())
                        } else {
                            None
                        }
                    })
                }
            });
        let model = row
            .map(|r| {
                rows.iter()
                    .find(|x| x.id == r)
                    .and_then(|x| x.internal.as_deref())
                    .ok_or_else(compile::invalid)
            })
            .transpose()?;
        // An exact model elsewhere must not turn into a fuzzy match on a
        // conflicting row merely because the row filter removed the model.
        if let (Some(q), Some(m)) = (query, model) {
            if cat
                .entries(AssetKind::Kart)
                .iter()
                .any(|e| e.id.eq_ignore_ascii_case(q) && !e.id.eq_ignore_ascii_case(m))
            {
                return Err(compile::invalid());
            }
        }
        let available = cat
            .entries(AssetKind::Kart)
            .iter()
            .filter(|e| model.is_none_or(|m| e.id.eq_ignore_ascii_case(m)))
            .cloned()
            .collect::<Vec<_>>();
        let id = pick(
            &available,
            query
                .or(model)
                .ok_or_else(|| Failure::usage("Provide a kart or configure a default"))?,
            self.kart_id.is_some(),
            "--kart-id",
        )?;
        if self.switch() || self.performance() {
            garage.bind_target(cat, &id)?;
        }
        let choices = rows
            .iter()
            .filter(|r| {
                r.internal
                    .as_deref()
                    .is_some_and(|m| m.eq_ignore_ascii_case(&id))
            })
            .map(|r| AssetEntry {
                aliases: Vec::new(),
                id: r.id.to_string(),
                name: r.title.clone(),
            })
            .collect::<Vec<_>>();
        let row = match row {
            None => garage.target(p, &id)?.equipment.kart_item_id,
            other => other,
        };
        let row = match (row, choices.as_slice()) {
            (Some(r), _) => r,
            (_, [one]) => one.id.parse().map_err(|_| compile::invalid())?,
            (_, []) => return Err(compile::invalid()),
            _ => {
                let mut e =
                    Failure::new(3, "ambiguous", "Choose a kart row", Some("--kart-item-id"));
                e.candidates = choices
                    .iter()
                    .take(5)
                    .map(|r| json!({"id":r.id,"name":r.name,"hintArgv":["--kart-item-id",r.id]}))
                    .collect();
                return Err(e);
            }
        };
        Ok((id, row))
    }

    fn cosmetics(&self, pack: &mut RacePack, t: &Tuning, patch: &mut Patch) -> Result<()> {
        let mut appearance = Appearance::default();
        let eq = pack.equipment_catalog().map_err(catalog::invalid_pack)?;
        let mut queries = self.appearance.clone();
        for (((slot, flag, query), exact), (_, _, target)) in queries
            .slots()
            .into_iter()
            .zip(self.exact_appearance())
            .zip(appearance.slots())
        {
            let Some(q) = exact.or(query.as_deref()) else {
                continue;
            };
            if t.locked_cosmetics.contains(&slot) {
                return Err(compile::invalid());
            }
            let numeric = q.trim().parse::<u16>().ok();
            let entries = eq
                .items(slot)
                .map_err(catalog::invalid_pack)?
                .into_iter()
                .filter(|r| params::compatible(r.grade, Some(t.grade.unwrap_or_default())))
                .filter(|r| numeric.is_none_or(|n| r.id == n))
                .map(|r| AssetEntry {
                    aliases: Vec::new(),
                    id: r.key(slot),
                    name: if r
                        .internal
                        .as_ref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(q))
                    {
                        r.internal
                    } else {
                        r.title.or(r.internal)
                    },
                })
                .collect::<Vec<_>>();
            *target = Some(pick(
                &entries,
                q,
                exact.is_some() || q.contains(':'),
                &format!("--{flag}-id"),
            )?);
        }
        add_appearance(patch, &appearance, t.grade, self.reset_performance)
    }
}

fn add_appearance(
    patch: &mut Patch,
    appearance: &Appearance,
    grade: Option<u16>,
    reset: bool,
) -> Result<()> {
    let selection = json!(appearance.selection(grade));
    for (key, value) in selection.as_object().unwrap() {
        patch.add(&format!("equipment.{key}"), Some(value.clone()))?;
    }
    for (enabled, keys) in [
        (
            appearance.wrap.is_some(),
            &["partsCoatingId", "partsCoating12Id", "classicCoatingSlot"][..],
        ),
        (
            appearance.tail_light.is_some(),
            &["partsTailLampId", "partsTailLamp12Id"][..],
        ),
    ] {
        if enabled {
            for &key in keys {
                if selection.get(key).is_none() && !(reset && key == "classicCoatingSlot") {
                    patch.add(&format!("equipment.{key}"), None)?;
                }
            }
        }
    }
    Ok(())
}

fn direct(args: &EditArgs) -> Result<Patch> {
    let mut patch = Patch::default();
    for assignment in &args.set {
        let (key, text) = assignment
            .split_once('=')
            .ok_or_else(|| Failure::usage("Expected PATH=JSON"))?;
        let value: Value =
            documents::strict_json(format!("{{\"value\":{text}}}").as_bytes(), "--set")?;
        if value.as_object().is_none_or(|o| o.len() != 1) {
            return Err(documents::invalid("--set"));
        }
        patch.add(key, Some(value["value"].clone()))?;
    }
    for key in &args.unset {
        patch.add(key, None)?;
    }
    if args.reset_performance {
        patch.reset()?;
    }
    if let Some(name) = args.nickname.as_deref() {
        let name = crate::profile::profile_nickname(Some(name))
            .map_err(|message| Failure::new(4, "invalid_document", message, Some("--nickname")))?;
        patch.add("nickname", name.map(Value::String))?;
    }
    if let Some(color) = args.rider_color {
        patch.add("riderColor", Some(json!(color)))?;
    }
    Ok(patch)
}

pub(crate) fn edit(config: Option<&Path>, args: EditArgs) -> Result<()> {
    let mut patch = direct(&args)?;
    let vehicle = args.switch() || args.performance() || args.appearance_requested();
    // A model-only menu switch can leave a multi-row destination unpinned.
    // Use the pack to identify the outgoing car without selecting a tuning row.
    let model_switch =
        args.client.is_some() && patch.model().is_some() && !patch.contains("equipment.kartItemId");
    let uses_pack =
        vehicle || model_switch || args.character.is_some() || args.character_id.is_some();
    if !uses_pack
        && (patch.empty()
            || args.client.is_some()
            || args.region.is_some()
            || (config.is_some() && !args.default_profile))
    {
        return Err(Failure::usage(
            "Choose a change and omit unused pack or config flags",
        ));
    }
    let config_error = || {
        Failure::new(
            4,
            "invalid_config",
            "Cannot resolve player settings",
            Some("--config"),
        )
    };
    let need_cfg = args.default_profile
        || uses_pack && (config.is_some() || args.client.is_none() || args.region.is_none());
    let load_cfg = || -> Result<ResolvedConfig> {
        let path = active_config_path(config).map_err(|_| config_error())?;
        if (config.is_some() || std::env::var_os("OPENKART_CONFIG").is_some_and(|v| !v.is_empty()))
            && !path.is_file()
        {
            return Err(config_error());
        }
        ResolvedConfig::load(&path).map_err(|_| config_error())
    };
    let mut cfg = need_cfg.then(load_cfg).transpose()?;
    let target = args
        .profile
        .as_ref()
        .or_else(|| cfg.as_ref()?.profile.as_ref())
        .ok_or_else(config_error)?;
    let path = std::path::absolute(target).map_err(|_| config_error())?;
    let bytes = files::input(&path, "--profile", None)?;
    let mut garage = files::cars::Snapshot::open(&path)?;
    let revision = garage.revision(&bytes);
    if args
        .options
        .if_revision
        .as_ref()
        .is_some_and(|r| r != &revision)
    {
        return Err(files::conflict());
    }
    let mut before = garage.resolve(documents::profile(&bytes, "--profile")?)?;
    if vehicle
        && !args.switch()
        && before.kart.is_none()
        && before.equipment.kart_item_id.is_none()
        && cfg.is_none()
    {
        cfg = Some(load_cfg()?);
    }
    if !uses_pack {
        if let Some(id) = patch.model() {
            garage.match_id(&mut before, id)?;
        }
    }
    let mut context = json!({});
    let mut planned = None;
    if uses_pack {
        let client = args
            .client
            .as_ref()
            .or_else(|| cfg.as_ref()?.client.as_ref())
            .ok_or_else(config_error)?;
        if !client.is_dir() {
            return Err(Failure::new(
                3,
                "not_found",
                "Pack directory not found",
                Some("--client"),
            ));
        }
        if path
            .canonicalize()
            .map_err(|_| config_error())?
            .starts_with(client.canonicalize().map_err(|_| config_error())?)
        {
            return Err(Failure::new(
                5,
                "unsafe_target",
                "Profile inside resource directory",
                Some("--profile"),
            ));
        }
        let region = args
            .region
            .or_else(|| cfg.as_ref().map(|c| c.region))
            .unwrap_or_default();
        let (mut pack, cat) = catalog::open(client, region)?;
        context["region"] = json!(pack.effective_region());
        if let Some(q) = args.character_id.as_deref().or(args.character.as_deref()) {
            let id = pick(
                cat.entries(AssetKind::Character),
                q,
                args.character_id.is_some(),
                "--character-id",
            )?;
            patch.add("character", Some(json!(id)))?;
            patch.add("equipment.characterId", None)?;
        }
        if model_switch {
            pick(
                cat.entries(AssetKind::Kart),
                patch.model().unwrap(),
                true,
                "--kart-id",
            )?;
        }
        if vehicle || model_switch {
            garage.bind(&mut before, &cat)?;
            if let Some(target) = patch.model() {
                garage.bind_target(&cat, target)?;
            }
        }
        if vehicle {
            if patch.contains("kart") || patch.contains("equipment.kartItemId") {
                return Err(Failure::usage("Use the kart selectors for garage changes"));
            }
            let (id, row) = args.vehicle(&mut pack, &cat, &before, &mut garage, cfg.as_ref())?;
            let t = catalog::tuning(&mut pack, &cat, &id, row)?;
            context["kartId"] = json!(id);
            context["kartItemId"] = json!(row);
            context["borrowed"] = json!(!args.switch() && !args.performance());
            if args.switch() || args.performance() {
                patch.vehicle(&id, Some(row))?;
            }
            if args.appearance_requested() {
                args.cosmetics(&mut pack, &t, &mut patch)?;
            }
            // Resolve a new kart before applying explicit part/appearance overrides.
            let base = if args.switch() || args.performance() {
                garage.target(&before, &id)?
            } else {
                before.clone()
            };
            args.intent(&t)?.apply(&base, &t, &mut patch)?;
            let plan = patch.finish_selected(&before, Some(&garage))?;
            compile::verify(&mut pack, &id, row, &plan.1, &t)?;
            planned = Some(plan);
        }
    }
    let (doc, after, changes) = match planned {
        Some(doc) => doc,
        None => patch.finish_selected(&before, Some(&garage))?,
    };
    let mut result = garage.save(&path, Some(bytes), &after, changes, args.options.dry_run)?;
    if uses_pack {
        result["validation"] = json!("catalog");
    }
    if args.explain {
        result["explanation"] =
            json!({"context":context,"patch":doc,"operation":["api","profile","patch"]});
    }
    if args.json {
        super::emit(result)
    } else {
        eprintln!(
            "{} {} ({})",
            if args.options.dry_run {
                "Preview"
            } else if result["committed"] == true {
                "Updated"
            } else {
                "Unchanged"
            },
            result["target"],
            result["validation"]
        );
        if args.options.dry_run || args.explain {
            eprintln!("{}", serde_json::to_string_pretty(&result).unwrap());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_edit_sets_and_clears_nickname_without_a_pack() {
        use clap::Parser;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.json");
        std::fs::write(&path, Profile::default().bytes()).unwrap();
        let edit = |name: &str| {
            let cli = crate::Cli::try_parse_from([
                "openkart",
                "profile",
                "edit",
                "--profile",
                path.to_str().unwrap(),
                "--nickname",
                name,
            ])
            .unwrap();
            crate::execute(cli)
        };

        edit("  青柠 racer  ").unwrap();
        let saved = std::fs::read(&path).unwrap();
        let doc: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(doc["nickname"], "青柠 racer");
        assert!(edit("First\nSecond").unwrap_err().contains("single line"));
        assert_eq!(std::fs::read(&path).unwrap(), saved);

        edit("").unwrap();
        let cleared: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(cleared.get("nickname").is_none());
    }

    #[test]
    fn one_race_uses_pack_levels_and_refuses_locked_or_tied_top_parts() {
        use openkart_runtime::host::tuning::{Part, Slot};
        let mut info = Tuning {
            budgets: vec![0, 1, 3],
            ..Default::default()
        };
        for name in ["wheel", "engine", "handle", "booster"] {
            info.parts.insert(
                name,
                Slot {
                    stock: None,
                    locked: false,
                    options: vec![Part {
                        id: 77,
                        title: None,
                        rarity: 2,
                        tier: 1,
                        value: 0.,
                    }],
                },
            );
        }
        let args = crate::RunArgs {
            parts: Some("top".into()),
            level: Some("max".into()),
            ..Default::default()
        };
        let mut eq = crate::RaceEquipmentSelection::default();
        let details = race_tuning(&args, &info, &mut eq).unwrap().unwrap();
        assert_eq!(details["engine"], json!({"itemId":77,"tier":1,"rarity":2}));
        assert_eq!(json!(eq)["xunParts"]["engine"], 77);
        assert_eq!(
            json!(eq)["xunProgression"],
            json!({"level":2,"research":1,"skills":vec![json!({"id":0,"points":0});3]})
        );
        let before = eq.clone();
        info.parts.get_mut("wheel").unwrap().locked = true;
        assert!(race_tuning(&args, &info, &mut eq).is_err());
        let slot = info.parts.get_mut("wheel").unwrap();
        slot.locked = false;
        slot.options.push(Part {
            id: 78,
            title: None,
            rarity: 2,
            tier: 1,
            value: 0.,
        });
        assert!(race_tuning(&args, &info, &mut eq)
            .unwrap_err()
            .contains("Choose exact parts"));
        assert_eq!(eq, before);
    }

    #[test]
    fn tied_chinese_keywords_require_exact_hints() {
        let mut rows = (0..8)
            .rev()
            .map(|n| AssetEntry {
                aliases: Vec::new(),
                id: format!("demo-{n}"),
                name: Some(format!("纸星 Ａb {n}")),
            })
            .collect::<Vec<_>>();
        let error = pick(&rows, "纸星aＢ", false, "--plate-id").unwrap_err();
        assert_eq!(error.code, "ambiguous");
        assert_eq!(error.candidates.len(), 5);
        assert_eq!(
            error.candidates[0]["hintArgv"],
            json!(["--plate-id", "demo-0"])
        );
        assert_eq!(
            pick(&rows, "纸星ＡＢ３", false, "--plate-id").unwrap(),
            "demo-3"
        );
        assert!(pick(&rows, "纸星ＡＢ３", true, "--plate-id").is_err());
        rows.push(AssetEntry {
            aliases: Vec::new(),
            id: "different".into(),
            name: Some("纸星aＢ".into()),
        });
        assert_eq!(
            pick(&rows, "纸星aＢ", false, "--plate-id").unwrap(),
            "different"
        );
    }

    #[test]
    fn pure_appearance_leaves_borrowed_vehicle_unbound() {
        let mut patch = Patch::default();
        let appearance = Appearance {
            plate: Some("45".into()),
            ..Default::default()
        };
        add_appearance(&mut patch, &appearance, Some(1), false).unwrap();
        let (doc, profile) = patch.finish(&Profile::default()).unwrap();
        assert_eq!(doc["set"], json!({"equipment.plateId":45}));
        assert!(profile.kart.is_none() && profile.equipment.kart_item_id.is_none());
        assert!(add_appearance(&mut patch, &appearance, Some(1), false).is_err());
    }
}

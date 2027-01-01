//! Profile-backed garage. All writes go through the same validated CLI edits as scripts.
use super::{ask, call, text, Menu, Race};
use crate::play::picker::{Choice, Cursor, Row};
use crate::play::ui::{self, Answer, Entry, Page, Position, Rarity};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};
use unicode_width::UnicodeWidthStr;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    kart_item_id: u16,
    parts: BTreeMap<String, Slot>,
    budgets: Vec<u16>,
    skills: Vec<Skill>,
    appearance: BTreeMap<String, Vec<Item>>,
}

#[derive(Deserialize)]
struct Skill {
    id: u16,
    key: String,
    title: Option<String>,
    tiers: BTreeMap<u16, f64>,
}

fn spent(progression: &Value) -> u64 {
    progression["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["points"].as_u64())
        .sum()
}

#[derive(Deserialize)]
struct Slot {
    locked: bool,
    options: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    rarity: u16,
    id: u16,
    title: Option<String>,
    tier: u16,
    value: f64,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    name: Option<String>,
}

fn row(id: impl ToString, label: impl Into<String>) -> Entry {
    let mut entry = Entry::action(&id.to_string(), "default");
    entry.name = label.into();
    entry
}
fn pick(entries: &[Entry]) -> Result<Option<usize>, String> {
    pick_current(entries, "garage", 0)
}
fn pick_current(
    entries: &[Entry],
    heading: &str,
    selected: usize,
) -> Result<Option<usize>, String> {
    if ui::active() {
        let mut pos = Position::default();
        pos.row = selected;
        return Ok(
            match ui::choose(text(heading), "", entries, Page::Catalog(None), &mut pos)
                .map_err(|e| e.to_string())?
            {
                Answer::Pick(i) => Some(i),
                _ => None,
            },
        );
    }
    let rows: Vec<_> = entries
        .iter()
        .map(|r| Row {
            id: r.id.clone(),
            label: r.name.clone(),
            blocked: r.reason.clone(),
        })
        .collect();
    if rows.is_empty() {
        eprintln!("{}", text("garage_empty"));
        return Ok(None);
    }
    match Cursor::default()
        .pick(
            &rows,
            text("garage_pick"),
            false,
            None,
            &mut io::stdin().lock(),
            &mut io::stderr().lock(),
        )
        .map_err(|e| e.to_string())?
    {
        Choice::Pick(i) => Ok(Some(i)),
        _ => Ok(None),
    }
}

const LOOKS: &[(&str, &[&str])] = &[
    ("decal", &["decalId"]),
    ("plate", &["plateId"]),
    (
        "wrap",
        &["partsCoatingId", "partsCoating12Id", "classicCoatingSlot"],
    ),
    ("tail-light", &["partsTailLampId", "partsTailLamp12Id"]),
    ("exhaust", &["partsBoosterEffect12Id"]),
];

use crate::play::account::{read, Saved};

fn confirm(key: &str) -> Result<bool, String> {
    if ui::active() {
        return Ok(ui::menu(
            "garage",
            text(key),
            &[("n", "back"), ("y", "garage_yes")],
            &mut Position::default(),
        )? == "y");
    }
    Ok(crate::params::confirmation(&ask(key, "n")?, false) == Some(true))
}

fn clear(fields: &[&str]) -> Vec<String> {
    fields
        .iter()
        .flat_map(|field| ["--unset".into(), format!("equipment.{field}")])
        .collect()
}

fn switch_car() -> Vec<String> {
    let mut args = vec!["--reset-performance".into()];
    for (_, fields) in LOOKS {
        for field in *fields {
            if *field != "classicCoatingSlot" {
                args.extend(clear(&[field]));
            }
        }
    }
    args
}

fn change_part(eq: &Value, slot: &str, id: Option<u16>) -> Vec<String> {
    let mut parts = eq["xunParts"].as_object().cloned().unwrap_or_default();
    parts.retain(|_, v| !v.is_null());
    if let Some(id) = id {
        parts.insert(slot.into(), json!(id));
    } else {
        parts.remove(slot);
    }
    if parts.is_empty() {
        clear(&["xunParts"])
    } else {
        vec![
            "--set".into(),
            format!("equipment.xunParts={}", Value::Object(parts)),
        ]
    }
}

impl Catalog {
    fn rows(&self, eq: &Value, kart: &Entry) -> Vec<Entry> {
        let mut rows = vec![kart.clone(), row("1", text("garage_parts"))];
        for (key, slot) in &self.parts {
            let value = &eq["xunParts"][key];
            let label = text(key);
            let mut entry = row(
                "",
                format!(
                    "  {label}{}",
                    " ".repeat(14usize.saturating_sub(label.width()))
                ),
            );
            if let Some(part) = slot.options.iter().find(|p| value == p.id) {
                if !ui::active() {
                    entry.name = format!("{label}  #{} ", part.id);
                }
                part.append(&mut entry, label);
            } else if !value.is_null() {
                entry.name.push_str(&value.to_string());
            } else {
                entry.name.push_str(text(if slot.locked {
                    "unavailable"
                } else {
                    "garage_factory"
                }));
            }
            if slot.locked || slot.options.is_empty() {
                entry.reason = Some(text("unavailable").into());
            }
            rows.push(entry);
        }
        if !self.budgets.is_empty() {
            let level = eq["xunProgression"]["level"].as_u64().unwrap_or(0);
            rows.push(row("2", format!("{}  {level}", text("garage_level"))));
        }
        let mut looks = text("garage_looks").to_string();
        for &(key, fields) in LOOKS {
            if let Some(value) = fields.iter().map(|f| &eq[*f]).find(|v| !v.is_null()) {
                let id = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                let label = self
                    .appearance
                    .get(key)
                    .into_iter()
                    .flatten()
                    .find(|item| item.id == id || item.id.rsplit(':').next() == Some(&id))
                    .and_then(|i| i.name.as_deref())
                    .unwrap_or_default();
                looks.push_str(&format!("    {}  #{id} {label}", text(key)));
            }
        }
        rows.push(row("3", looks));
        if !self.skills.is_empty() && !self.budgets.is_empty() {
            let progression = &eq["xunProgression"];
            let used = spent(progression);
            let budget = self.budget(progression);
            let mut label = format!(
                "{}  {used}/{budget}   {} {}",
                text("garage_skills"),
                text("garage_left"),
                budget.saturating_sub(used)
            );
            for slot in progression["skills"].as_array().into_iter().flatten() {
                if let Some(skill) = self.skills.iter().find(|s| slot["id"] == s.id) {
                    let title = skill.title.as_deref().unwrap_or(&skill.key);
                    label.push_str(&format!("   {title} +{}", slot["points"]));
                }
            }
            rows.push(row("4", label));
        }
        for field in [
            "factoryAbilities",
            "classicProgression",
            "xV1Parts",
            "plantParts",
            "exceed",
        ] {
            if !eq[field].is_null() {
                rows.push(row("1", format!("{field}  {}", eq[field])));
            }
        }
        rows.push(row("0", text("garage_stock")));
        rows.push(row("c", text("check")));
        rows
    }
    fn budget(&self, progression: &Value) -> u64 {
        let level = progression["level"].as_u64().unwrap_or(0) as usize;
        self.budgets.get(level).copied().unwrap_or(0).into()
    }

    fn skill(&self, progression: &Value) -> Result<Option<Vec<String>>, String> {
        let slots = progression["skills"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let left = self.budget(progression).saturating_sub(spent(progression));
        let free = slots.iter().position(|s| s["id"] == 0);
        let mut rows = Vec::new();
        for skill in &self.skills {
            let current = slots.iter().find(|s| s["id"] == skill.id);
            let points = current.and_then(|s| s["points"].as_u64()).unwrap_or(0);
            let title = skill.title.as_deref().unwrap_or(&skill.key);
            let mut entry = row(skill.id, format!("{title}  +{points}"));
            if current.is_none() {
                if free.is_none() && !slots.is_empty() {
                    entry.reason = Some(text("garage_full").into());
                } else if !skill.tiers.keys().any(|&n| n > 0 && u64::from(n) <= left) {
                    entry.reason = Some(text("garage_no_points").into());
                }
            }
            rows.push(entry);
        }
        let Some(i) = pick_current(&rows, "garage_skills", 0)? else {
            return Ok(None);
        };
        let skill = &self.skills[i];
        let current = slots.iter().position(|s| s["id"] == skill.id);
        let Some(index) = current.or(free) else {
            return Ok(None);
        };
        let old = slots[index]["points"].as_u64().unwrap_or(0);
        let mut choices = Vec::new();
        if current.is_some() {
            choices.push(row(0, text("garage_remove_skill")));
        }
        for (&points, value) in &skill.tiers {
            if points > 0 && u64::from(points) <= left + old {
                choices.push(row(
                    points,
                    format!("+{points}   {} {value}", text("garage_value")),
                ));
            }
        }
        let old_id = old.to_string();
        let selected = choices.iter().position(|r| r.id == old_id).unwrap_or(0);
        let Some(i) = pick_current(&choices, "garage_points", selected)? else {
            return Ok(None);
        };
        let points = choices[i].id.parse::<u16>().map_err(|e| e.to_string())?;
        if points != 0 && u64::from(points) == old {
            return Ok(None);
        }
        // Keep slot order, even when the middle skill is removed.
        let mut next = progression.clone();
        let next_slots = next["skills"]
            .as_array_mut()
            .ok_or_else(|| text("invalid").to_string())?;
        let id = if points == 0 { 0 } else { skill.id };
        next_slots[index] = json!({"id":id, "points":points});
        let required = crate::tune::required_research(next_slots)?;
        let research = progression["research"].as_u64().unwrap_or(1);
        let unlocked = (research.saturating_sub(1) | required) + 1;
        if unlocked != research {
            if !confirm("garage_unlock")? {
                return Ok(None);
            }
            next["research"] = json!(unlocked);
        }
        Ok(Some(vec![
            "--set".into(),
            format!("equipment.xunProgression={next}"),
        ]))
    }

    fn parts(&self, eq: &Value, direct: Option<&str>) -> Result<Option<Vec<String>>, String> {
        let mut slots = vec![];
        if self.parts.len() == 4
            && self
                .parts
                .values()
                .all(|s| !s.locked && !s.options.is_empty())
        {
            slots.push(row("top", text("garage_top")));
        }
        for (key, slot) in &self.parts {
            let mut entry = row(key, text(key));
            if slot.locked || slot.options.is_empty() {
                entry.reason = Some(text("unavailable").into());
            }
            slots.push(entry);
        }
        let key = if let Some(key) = direct {
            key
        } else {
            let Some(i) = pick(&slots)? else {
                return Ok(None);
            };
            &slots[i].id
        };
        if key == "top" {
            return Ok(Some(vec!["--parts".into(), "top".into()]));
        }
        let options = &self.parts[key].options;
        let mut rows = vec![row("-", text("garage_factory"))];
        rows.extend(options.iter().map(|p| {
            let mut entry = row(p.id, "");
            p.append(&mut entry, text(key));
            entry
        }));
        let selected = options
            .iter()
            .position(|p| eq["xunParts"][key] == p.id)
            .map_or(0, |i| i + 1);
        Ok(pick_current(&rows, key, selected)?
            .map(|i| change_part(eq, key, i.checked_sub(1).map(|n| options[n].id))))
    }

    fn look(&self, eq: &Value) -> Result<Option<Vec<String>>, String> {
        let slots = LOOKS
            .iter()
            .filter(|(key, _)| {
                self.appearance
                    .get(*key)
                    .is_some_and(|items| !items.is_empty())
            })
            .collect::<Vec<_>>();
        let rows = slots
            .iter()
            .map(|(key, _)| row(key, text(key)))
            .collect::<Vec<_>>();
        let Some(i) = pick(&rows)? else {
            return Ok(None);
        };
        let &(key, fields) = slots[i];
        let mut options = vec![row("-", text("garage_factory"))];
        options.extend(
            self.appearance[key]
                .iter()
                .map(|item| row(&item.id, item.name.as_deref().unwrap_or_default())),
        );
        let selected = options
            .iter()
            .position(|o| {
                fields.iter().any(|field| {
                    eq[*field]
                        .as_u64()
                        .is_some_and(|id| o.id.rsplit(':').next() == Some(&id.to_string()))
                })
            })
            .unwrap_or(0);
        Ok(pick_current(&options, key, selected)?.map(|i| {
            if i == 0 {
                clear(fields)
            } else {
                vec![format!("--{key}-id"), options[i].id.clone()]
            }
        }))
    }

    fn edit(
        &self,
        menu: &Menu,
        path: &Path,
        saved: &Saved,
        kart: &str,
        args: &[String],
    ) -> Result<Saved, String> {
        let mut cmd = menu.command(&["profile", "edit"])?;
        cmd.arg("--profile")
            .arg(path)
            .arg("--if-revision")
            .arg(&saved.revision)
            .arg("--kart-id")
            .arg(kart)
            .arg("--kart-item-id")
            .arg(self.kart_item_id.to_string())
            .args(args);
        call::read(&mut cmd)?;
        read(path)
    }
}

impl Part {
    fn append(&self, entry: &mut Entry, fallback: &str) {
        let start = entry.name.len();
        entry
            .name
            .push_str(self.title.as_deref().unwrap_or(fallback));
        entry.accent = Rarity::Part(self.rarity)
            .rgb()
            .map(|rgb| (start..entry.name.len(), rgb));
        entry.name.push_str(&self.details());
    }
    fn details(&self) -> String {
        format!(
            "  {} {}  {} {}",
            text("garage_tier"),
            self.tier,
            text("garage_value"),
            self.value
        )
    }
}

impl Race {
    fn create_profile(
        &self,
        menu: &mut Menu,
        kart: &str,
        row: u16,
    ) -> Result<Option<PathBuf>, String> {
        let path = menu.config_path.with_extension("player.json");
        eprintln!("{}", path.display());
        if !confirm("garage_create")? {
            return Ok(None);
        }
        let character = match &self.character {
            Some(id) => id.clone(),
            None => match menu.select("characters")? {
                Some(id) => id,
                None => return Ok(None),
            },
        };
        menu.create_account(crate::Profile {
            kart: Some(kart.into()),
            equipment: crate::RaceEquipmentSelection {
                kart_item_id: Some(row),
                ..Default::default()
            },
            character: Some(character),
            ..Default::default()
        })?;
        Ok(Some(path))
    }

    pub(in crate::play) fn pick_kart(&self, menu: &mut Menu) -> Result<Option<String>, String> {
        self.kart_menu(menu, false)
    }

    fn kart_menu(&self, menu: &mut Menu, home: bool) -> Result<Option<String>, String> {
        loop {
            let mut state = Garage::load(menu)?;
            let (kart, edit) = if ui::active() {
                let mut browser = menu.browser("karts")?;
                let mut pos = Position::default();
                if home {
                    pos.row = browser
                        .profile_index(state.current.as_deref(), state.row_id)
                        .unwrap_or(0);
                }
                let Some(pick) = browser.pick_kart(home.then_some(&mut pos))? else {
                    return Ok(None);
                };
                pick
            } else {
                let Some(id) = menu.catalog_default("karts", None, state.current.as_deref())?
                else {
                    return Ok(None);
                };
                (id, true)
            };
            if !home && !edit {
                return Ok(Some(kart));
            }
            let result = state.edit_kart(self.clone(), menu, kart);
            match result {
                Ok(false) if home => return Ok(None),
                Err(e) if !home => ui::report("garage", vec![e])?,
                Err(e) => return Err(e),
                _ => (),
            }
        }
    }
}

impl Menu<'_> {
    pub(super) fn selected_model(
        &self,
        name: Option<&str>,
        row: Option<u16>,
    ) -> Result<Option<String>, String> {
        if name.is_none() && row.is_none() {
            return Ok(None);
        }
        let browser = self.browser("karts")?;
        Ok(browser
            .profile_index(name, row)
            .map(|i| browser.id(i).to_owned())
            .or_else(|| name.map(str::to_owned)))
    }

    pub(in crate::play) fn garage(&mut self) -> Result<(), String> {
        Race::default().kart_menu(self, true).map(|_| ())
    }
}

pub(super) struct Garage {
    path: Option<PathBuf>,
    saved: Option<Saved>,
    current: Option<String>,
    row_id: Option<u16>,
    catalog: Option<Catalog>,
}

fn summary(eq: &Value, catalog: Option<&Catalog>) -> String {
    let mut out = Vec::new();
    for key in ["xunProgression", "classicProgression"] {
        if let Some(level) = eq[key]["level"].as_u64().filter(|n| *n > 0) {
            out.push(format!("{} {level}", text("garage_level")));
        }
    }
    for key in ["xunParts", "xV1Parts", "plantParts"] {
        if let Some(parts) = eq[key].as_object() {
            for (slot, value) in parts.iter().filter(|(_, v)| !v.is_null()) {
                let title = if key == "xunParts" {
                    catalog
                        .and_then(|c| c.parts.get(slot))
                        .and_then(|s| s.options.iter().find(|p| value == p.id))
                        .and_then(|p| p.title.clone())
                } else {
                    None
                };
                out.push(title.unwrap_or_else(|| {
                    let id = value.get("itemId").unwrap_or(value);
                    let label = match slot.as_str() {
                        "engine" | "wheel" | "handle" | "booster" => text(slot),
                        _ => slot,
                    };
                    format!(
                        "{label} #{}",
                        id.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| id.to_string())
                    )
                }));
            }
        }
    }
    if let Some(items) = eq["factoryAbilities"].as_array().filter(|v| !v.is_empty()) {
        out.push(format!("{} {}", text("factory_abilities"), json!(items)));
    }
    if let Some(level) = eq["exceed"]["upgradeLevel"].as_u64() {
        out.push(format!("Exceed {level}"));
    }
    for &(key, fields) in LOOKS {
        if let Some(value) = fields.iter().map(|f| &eq[*f]).find(|v| !v.is_null()) {
            let id = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            let label = catalog
                .and_then(|c| c.appearance.get(key))
                .and_then(|items| {
                    items
                        .iter()
                        .find(|i| i.id == id || i.id.rsplit(':').next() == Some(&id))
                })
                .and_then(|i| i.name.as_deref());
            out.push(
                label
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{} #{id}", text(key))),
            );
        }
    }
    out.join(" · ")
}

impl Garage {
    pub(super) fn load(menu: &Menu) -> Result<Self, String> {
        let path = menu.profile.clone();
        let saved = path.as_deref().map(read).transpose()?;
        let profile = saved.as_ref().map(|s| &s.profile).unwrap_or(&Value::Null);
        let model = profile["kart"].as_str();
        let row_id = profile["equipment"]["kartItemId"]
            .as_u64()
            .and_then(|v| u16::try_from(v).ok());
        let current = menu.selected_model(model, row_id)?;
        let mut catalog = None;
        if ui::active() {
            let eq = &profile["equipment"];
            let mut browser = menu.browser("karts")?;
            if let Some(id) = &current {
                if !summary(eq, None).is_empty() {
                    let mut cmd = menu.command(&["tune", "show", "--json"])?;
                    cmd.arg("--kart").arg(id);
                    if let Some(path) = &path {
                        cmd.arg("--profile").arg(path);
                    }
                    if let Some(item) = row_id {
                        cmd.arg("--kart-item-id").arg(item.to_string());
                    }
                    catalog = call::json(&mut cmd).ok();
                }
            }
            browser.set_profile(current.as_deref(), row_id, summary(eq, catalog.as_ref()));
            if let Some(path) = &path {
                for (id, build) in crate::machine::cars::cars(path)? {
                    let model = browser
                        .profile_index(Some(&id), build.equipment.kart_item_id)
                        .map(|i| browser.id(i).to_owned())
                        .unwrap_or(id);
                    if current.as_ref() != Some(&model) {
                        browser.mark_kart(model, summary(&json!(build.equipment), None));
                    }
                }
            }
        }
        Ok(Self {
            path,
            saved,
            current,
            row_id,
            catalog,
        })
    }

    fn edit_kart(&mut self, mut race: Race, menu: &mut Menu, kart: String) -> Result<bool, String> {
        let Self {
            path,
            saved,
            current,
            row_id,
            catalog,
        } = self;
        let row_id = *row_id;
        let is_current = current
            .as_ref()
            .is_some_and(|s| s.eq_ignore_ascii_case(&kart));
        let mut cmd = menu.command(&["tune", "show", "--json"])?;
        cmd.arg("--kart").arg(&kart);
        if let Some(path) = path.as_ref() {
            cmd.arg("--profile").arg(path);
        }
        if let Some(id) = row_id.filter(|_| is_current) {
            cmd.arg("--kart-item-id").arg(id.to_string());
        }
        let catalog: Catalog = match catalog
            .take()
            .filter(|_| is_current)
            .map(Ok)
            .unwrap_or_else(|| call::json(&mut cmd))
        {
            Ok(c) => c,
            Err(e) => {
                let variants = menu
                    .catalogs
                    .borrow()
                    .get("karts")
                    .and_then(|b| b.entry(&kart))
                    .map(|r| r.rarities.clone())
                    .unwrap_or_default();
                let input = if ui::active() {
                    if variants.len() < 2 || is_current && row_id.is_some() {
                        return Err(e);
                    }
                    let choices = variants
                        .iter()
                        .map(|(id, level)| {
                            let mut r = row(id, &kart);
                            r.rarities.push((*id, *level));
                            r.highlight_kart(Some(*id));
                            r.name.push_str(&format!("  #{id}"));
                            r
                        })
                        .collect::<Vec<_>>();
                    let Some(i) = pick(&choices)? else {
                        return Ok(false);
                    };
                    choices[i].id.clone()
                } else {
                    ask("garage_row", "")?
                };
                if matches!(input.as_str(), "" | "b" | "q") {
                    return Ok(false);
                }
                let id = input.parse::<u16>().map_err(|_| e)?;
                call::json(
                    menu.command(&["tune", "show", "--json"])?
                        .arg("--kart")
                        .arg(&kart)
                        .arg("--kart-item-id")
                        .arg(id.to_string()),
                )?
            }
        };
        let existing = saved.is_some();
        let (path, mut saved) = match (path.take(), saved.take()) {
            (Some(path), Some(saved)) => (path, saved),
            _ => {
                let Some(path) = race.create_profile(menu, &kart, catalog.kart_item_id)? else {
                    return Ok(false);
                };
                let saved = read(&path)?;
                (path, saved)
            }
        };
        if existing && !is_current {
            saved = catalog.edit(menu, &path, &saved, &kart, &[])?;
        }
        race.kart = Some(kart.clone());
        let mut car = menu
            .catalogs
            .borrow()
            .get("karts")
            .and_then(|b| b.entry(&kart))
            .cloned()
            .unwrap_or_else(|| row("", &kart));
        car.id = "v".into();
        car.highlight_kart(Some(catalog.kart_item_id));
        car.name.push_str(&format!(
            "  ·  {kart}  #{}    {}",
            catalog.kart_item_id,
            text("garage_change")
        ));
        let mut pos = Position::default();
        pos.row = 1;
        loop {
            let eq = &saved.profile["equipment"];
            let rows = catalog.rows(eq, &car);
            let key = if ui::active() {
                match ui::choose(
                    text("garage"),
                    text("garage_auto"),
                    &rows,
                    Page::Menu,
                    &mut pos,
                )
                .map_err(|e| e.to_string())?
                {
                    Answer::Pick(i) => rows[i].id.clone(),
                    _ => return Ok(false),
                }
            } else {
                eprintln!("{}", text("garage"));
                for r in &rows {
                    eprintln!("{}", r.name);
                }
                ask("garage_menu", "")?
            };
            let args = match key.as_str() {
                "" if ui::active() => catalog.parts(
                    eq,
                    catalog.parts.keys().nth(pos.row - 2).map(String::as_str),
                )?,
                "v" => return Ok(true),
                "1" => catalog.parts(eq, None)?,
                "2" => {
                    let levels = catalog
                        .budgets
                        .iter()
                        .enumerate()
                        .map(|(level, b)| {
                            let mut entry = row(
                                level,
                                format!(
                                    "{} {level}   {} {b}",
                                    text("garage_level"),
                                    text("garage_budget")
                                ),
                            );
                            if u64::from(*b) < spent(&eq["xunProgression"]) {
                                entry.reason = Some(text("garage_lower").into());
                            }
                            entry
                        })
                        .collect::<Vec<_>>();
                    pick_current(
                        &levels,
                        "garage_level",
                        eq["xunProgression"]["level"].as_u64().unwrap_or(0) as usize,
                    )?
                    .map(|i| vec!["--level".into(), i.to_string()])
                }
                "3" => catalog.look(eq)?,
                "4" if !catalog.skills.is_empty() => catalog.skill(&eq["xunProgression"])?,
                "0" if confirm("garage_reset")? => Some(switch_car()),
                "0" => None,
                "c" => {
                    let actual: Race = race.preview(menu)?.into();
                    if ui::active() {
                        ui::report(
                            "actual",
                            actual
                                .rows(menu)
                                .into_iter()
                                .take(5)
                                .map(|r| r.name)
                                .collect(),
                        )?;
                    }
                    None
                }
                "b" | "q" => return Ok(false),
                _ => {
                    eprintln!("{}", text("invalid"));
                    None
                }
            };
            if let Some(args) = args {
                saved = catalog.edit(menu, &path, &saved, &kart, &args)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_a_part_preserves_siblings_and_removing_the_last_clears_the_set() {
        let eq = json!({"xunParts":{"wheel":12,"handle":null,"engine":7}});
        assert_eq!(
            change_part(&eq, "wheel", Some(9)),
            ["--set", r#"equipment.xunParts={"engine":7,"wheel":9}"#]
        );
        assert_eq!(
            change_part(&eq, "engine", None),
            ["--set", r#"equipment.xunParts={"wheel":12}"#]
        );
        assert_eq!(
            change_part(&json!({"xunParts":{"wheel":9}}), "wheel", None),
            ["--unset", "equipment.xunParts"]
        );
    }
}

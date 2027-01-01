use super::{account::CabinPage, ask, call, text, ui, Menu};
use std::process::Command;
mod garage;

#[derive(Default, Clone, PartialEq)]
pub(super) struct Race {
    track: Option<String>,
    pub(super) kart: Option<String>,
    pub(super) character: Option<String>,
    speed: Option<String>,
    laps: Option<u32>,
    ghost: Option<bool>,
    gear: super::Gear,
}

impl From<crate::progress::Selection> for Race {
    fn from(row: crate::progress::Selection) -> Self {
        Self {
            track: Some(row.track),
            kart: row.kart,
            character: row.character,
            speed: Some(row.speed),
            laps: Some(row.laps),
            ghost: row.ghost,
            gear: row.gear,
        }
    }
}

impl Race {
    pub(super) fn from_player(
        profile: Option<crate::Profile>,
        trial: Option<crate::cache::Trial>,
    ) -> Self {
        let trial = trial.unwrap_or_default();
        let (kart, character) = match profile {
            Some(p) => (p.kart, p.character),
            None => (trial.guest_kart, trial.guest_character),
        };
        Self {
            kart,
            character,
            track: trial.track,
            speed: trial.speed,
            laps: trial.laps.map(|n| n.get()),
            ghost: trial.ghost,
            ..Default::default()
        }
    }

    fn trial(&self, guest: bool) -> crate::cache::Trial {
        crate::cache::Trial {
            track: self.track.clone(),
            speed: self.speed.clone(),
            laps: self.laps.and_then(std::num::NonZeroU32::new),
            ghost: self.ghost,
            guest_kart: self.kart.clone().filter(|_| guest),
            guest_character: self.character.clone().filter(|_| guest),
        }
    }

    fn merge_account(&mut self, before: &Self, after: &Self) {
        if before.kart != after.kart {
            self.kart = after.kart.clone();
        }
        if before.character != after.character {
            self.character = after.character.clone();
        }
    }

    pub(super) fn edit_field(&mut self, menu: &mut Menu, action: &str) -> Result<(), String> {
        match action {
            "1" => {
                if let Some(id) = menu.select("tracks")? {
                    self.track = Some(id);
                }
            }
            "4" if ui::active() => {
                if let Some(speed) = ui::speed(self.speed.as_deref())? {
                    self.speed = Some(speed);
                }
            }
            "4" => {
                let value = ask("speed", "auto")?;
                if !matches!(value.as_str(), "b" | "q") {
                    if !value.eq_ignore_ascii_case("auto") {
                        openkart_runtime::SpeedGrade::parse(&value)?;
                        self.speed = Some(value);
                    } else {
                        self.speed = Some("auto".into());
                    }
                }
            }
            "5" => {
                let value = ask("laps", "")?;
                match value.as_str() {
                    "q" | "b" => {}
                    "" => self.laps = None,
                    _ => {
                        self.laps = Some(
                            value
                                .parse()
                                .ok()
                                .filter(|n| *n > 0)
                                .ok_or(text("invalid"))?,
                        )
                    }
                }
            }
            "7" => self.choose_ghost()?,
            _ => return Err(text("invalid").into()),
        }
        Ok(())
    }

    pub(super) fn refresh_kart(menu: &Menu) -> Result<(), String> {
        garage::Garage::load(menu).map(|_| ())
    }

    pub(super) fn apply_gear(&self, menu: &mut Menu, gear: super::Gear) -> Result<(), String> {
        let actual = Self {
            kart: self.kart.clone(),
            character: self.character.clone(),
            gear,
            ..Default::default()
        }
        .preview(menu)?;
        if menu.profile.is_none() {
            menu.create_account(crate::Profile {
                kart: actual.kart,
                character: actual.character,
                equipment: actual.gear.selection()?,
                ..Default::default()
            })?;
        }
        Ok(())
    }

    pub(super) fn cabin_fields(
        &self,
        menu: &Menu,
        [kart, character, gear]: [&str; 3],
        equipment: &serde_json::Value,
    ) -> [ui::Entry; 3] {
        let mut gear_row = ui::Entry::action(gear, "gear");
        if ui::active() {
            let n = super::Gear::equipped_count(equipment);
            gear_row.append_value(&ui::t("equipped_count").replace("{}", &n.to_string()));
        }
        [
            Self::field(menu, kart, "karts", &self.kart),
            Self::field(menu, character, "characters", &self.character),
            gear_row,
        ]
    }

    fn field(menu: &Menu, key: &str, label: &str, value: &Option<String>) -> ui::Entry {
        if ui::active() && value.is_some() && matches!(label, "characters" | "tracks" | "karts") {
            let _ = menu.browser(label);
        }
        let catalogs = menu.catalogs.borrow();
        let mut row = ui::Entry::action(key, label);
        let display = value
            .as_deref()
            .map(|id| {
                if label == "speed" {
                    ui::translation(id).unwrap_or(id)
                } else {
                    catalogs.get(label).and_then(|c| c.label(id)).unwrap_or(id)
                }
            })
            .unwrap_or(text("default"));
        use unicode_width::UnicodeWidthStr;
        row.name
            .push_str(&" ".repeat(14usize.saturating_sub(row.name.width())));
        if label == "karts" {
            if let Some((range, rgb)) = value
                .as_ref()
                .and_then(|id| catalogs.get(label)?.entry(id)?.accent.clone())
            {
                row.accent = Some((row.name.len()..row.name.len() + range.end, rgb));
            }
        }
        row.name.push_str(display);
        if label == "karts" && value.is_some() {
            let info = catalogs
                .get(label)
                .and_then(|b| b.modifications(value.as_deref()));
            row.name.push_str(&format!(
                "  {}",
                text(if info.is_some() {
                    "modified"
                } else {
                    "garage_factory"
                })
            ));
            row.subtitle = info.map(str::to_owned);
        }
        row
    }

    fn rows(&self, menu: &Menu) -> Vec<ui::Entry> {
        let laps = self.laps.map(|n| n.to_string());
        let mut ghost = ui::Entry::action("7", "ghost");
        use unicode_width::UnicodeWidthStr;
        ghost
            .name
            .push_str(&" ".repeat(14usize.saturating_sub(ghost.name.width())));
        ghost.name.push_str(self.ghost_label());
        vec![
            Self::field(menu, "1", "tracks", &self.track),
            Self::field(menu, "2", "karts", &self.kart),
            Self::field(menu, "3", "characters", &self.character),
            Self::field(menu, "4", "speed", &self.speed),
            Self::field(menu, "5", "laps", &laps),
            ui::Entry::action("6", "gear"),
            ghost,
            ui::Entry::action("c", "check"),
            ui::Entry::action("0", "reset"),
            ui::Entry::action("", "start"),
        ]
    }

    fn ghost_label(&self) -> &'static str {
        text(match self.ghost {
            None => "default",
            Some(false) => "ghost_off",
            Some(true) => "ghost_best",
        })
    }
    fn choose_ghost(&mut self) -> Result<(), String> {
        let mut pos = ui::Position::default();
        pos.row = match self.ghost {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        let key = if ui::active() {
            ui::menu(
                "ghost",
                text("race_7"),
                &[("0", "default"), ("1", "ghost_off"), ("2", "ghost_best")],
                &mut pos,
            )?
        } else {
            ask("ghost_menu", "")?
        };
        self.ghost = match key.as_str() {
            "0" => None,
            "1" | "off" => Some(false),
            "2" | "best" => Some(true),
            "b" | "q" | "" => return Ok(()),
            _ => return Err(text("invalid").into()),
        };
        Ok(())
    }
    fn command(&self, menu: &Menu) -> Result<Command, String> {
        let mut cmd = menu.command(&["run"])?;
        for (name, value) in [
            ("--track", &self.track),
            ("--kart", &self.kart),
            ("--character", &self.character),
            ("--speed", &self.speed),
        ] {
            if let Some(id) = value {
                cmd.arg(name).arg(id);
            }
        }
        if let Some(on) = self.ghost {
            cmd.arg("--ghost").arg(if on { "best" } else { "off" });
        }
        if !self.gear.is_empty() {
            cmd.arg("--menu-equipment")
                .arg(serde_json::to_string(&self.gear).map_err(|e| e.to_string())?);
        }
        if let Some(n) = self.laps {
            cmd.arg("--laps").arg(n.to_string());
        }
        Ok(cmd)
    }

    pub(super) fn preview(&self, menu: &Menu) -> Result<crate::progress::Selection, String> {
        #[derive(serde::Deserialize)]
        struct Preflight {
            scope: serde_json::Value,
            race: crate::Share,
        }
        let result: Preflight = call::json(self.command(menu)?.arg("--dry-run"))?;
        let mut preview = crate::progress::Selection::from(&result.race);
        preview.ghost = match result.scope["ghost"].as_str() {
            Some("best") => Some(true),
            Some("off") => Some(false),
            _ => None,
        };
        if !ui::active() {
            Self::from(preview.clone()).show("actual");
            super::Gear::show(&result.race.profile.equipment)?;
        }
        preview.gear = self.gear.clone();
        Ok(preview)
    }

    fn show(&self, heading: &str) {
        eprintln!("{}", text(heading));
        eprintln!("{}  {}", text("ghost"), self.ghost_label());
        if !self.gear.is_empty() {
            if let Err(e) = self
                .gear
                .selection()
                .and_then(|selection| super::Gear::show(&selection))
            {
                eprintln!("openkart: {e}");
            }
        }
        for (key, value) in [
            ("tracks", &self.track),
            ("karts", &self.kart),
            ("characters", &self.character),
            ("speed", &self.speed),
        ] {
            eprintln!(
                "{}  {}",
                text(key),
                value.as_deref().unwrap_or(text("default"))
            );
        }
        eprintln!(
            "{}  {}",
            text("laps"),
            self.laps
                .map(|n| n.to_string())
                .as_deref()
                .unwrap_or(text("default"))
        );
    }
}

fn equipment_args(
    before: &crate::RaceEquipmentSelection,
    after: &crate::RaceEquipmentSelection,
) -> Vec<String> {
    let old = serde_json::json!(before);
    let new = serde_json::json!(after);
    let mut args = Vec::new();
    for (key, value) in new.as_object().unwrap() {
        if old[key] != *value {
            args.extend(["--set".into(), format!("equipment.{key}={value}")]);
        }
    }
    for key in old.as_object().unwrap().keys() {
        if new.get(key).is_none() {
            args.extend(["--unset".into(), format!("equipment.{key}")]);
        }
    }
    args
}

impl Menu<'_> {
    fn remember_edit(
        &mut self,
        cache: &crate::cache::Cache,
        previous: &Race,
        next: &Race,
    ) -> Result<bool, String> {
        let guest = self.profile.is_none();
        if !guest && (previous.kart != next.kart || previous.character != next.character) {
            let mut rider = Race::from_player(self.player()?, None);
            if previous.kart != next.kart {
                rider.kart.clone_from(&next.kart);
            }
            if previous.character != next.character {
                rider.character.clone_from(&next.character);
            }
            if !self.save_selection(&rider.preview(self)?)? {
                return Ok(false);
            }
        }
        let choices = next.trial(guest);
        if previous.trial(guest) != choices {
            cache.save_trial(&choices)?;
        }
        Ok(true)
    }

    pub(super) fn save_selection(
        &mut self,
        choice: &crate::progress::Selection,
    ) -> Result<bool, String> {
        use serde_json::json;
        let gear = choice.gear.selection()?;
        let Some(path) = self.profile.as_deref() else {
            self.create_account(crate::Profile {
                kart: choice.kart.clone(),
                character: choice.character.clone(),
                equipment: gear,
                ..Default::default()
            })?;
            return Ok(true);
        };
        let saved = super::account::read(path)?;
        let before: crate::Profile =
            serde_json::from_value(saved.profile).map_err(|e| e.to_string())?;
        // Preflight returns canonical IDs, even when the saved selector is a
        // localized name or only an inventory row.
        let current = if choice.kart.is_some() && before.kart != choice.kart {
            self.selected_model(before.kart.as_deref(), before.equipment.kart_item_id)?
        } else {
            before.kart.clone()
        };
        let switching = choice.kart.is_some() && choice.kart != current;
        if !switching && before.character == choice.character && choice.gear.is_empty() {
            return Ok(true);
        }
        let mut cmd = if switching {
            self.command(&["profile", "edit"])?
        } else {
            call::cli(None, &["profile", "edit"])?
        };
        cmd.arg("--profile")
            .arg(path)
            .args(["--if-revision", &saved.revision]);
        let mut equipment = before.equipment.clone();
        if choice.character != before.character {
            if let Some(id) = &choice.character {
                cmd.arg("--set").arg(format!("character={}", json!(id)));
                equipment.character_id = None;
            }
        }
        if let Some(id) = choice.kart.as_ref().filter(|_| switching) {
            if (before.kart.is_some() || equipment.kart_item_id.is_some())
                && !garage::confirm("garage_switch")?
            {
                return Ok(false);
            }
            cmd.arg("--set").arg(format!("kart={}", json!(id)));
        }
        let mut original = before.equipment;
        if switching {
            // Only send explicit race choices when switching. The profile
            // editor resolves the selected car from the locked save revision.
            original = crate::selection::stock_vehicle(original)?;
            equipment = crate::selection::stock_vehicle(equipment)?;
        }
        cmd.args(equipment_args(&original, &equipment.overlay(gear)));
        call::read(&mut cmd)?;
        Ok(true)
    }

    pub(super) fn race(&mut self, resume: bool) -> Result<(), String> {
        let store = self.store()?;
        let trial = store.cache.trial();
        let mut status = String::new();
        let mut legacy = if !resume && trial.is_none() {
            store.previous_defaults().unwrap_or_else(|e| {
                status = e;
                None
            })
        } else {
            None
        };
        let choice;
        if resume {
            let row: crate::progress::Selection =
                call::json(&mut self.command(&["progress", "--last-race", "--json"])?)?;
            choice = row.into();
        } else {
            choice = Race::from_player(self.player()?, trial);
        }
        if ui::active() && self.profile.is_some() {
            garage::Garage::load(self)?;
        }
        // The completed-race history remains separate from menu choices.
        let mut draft = choice;
        use ui::{Answer, Page};
        let mut pos = ui::Position::default();
        let mut undo = Vec::new();
        let mut checked: Option<Race> = None;
        loop {
            let action = if ui::active() {
                let mut rows = checked.as_ref().unwrap_or(&draft).rows(self);
                if legacy.is_some() {
                    rows.insert(7, ui::Entry::action("i", "import_player"));
                }
                match ui::choose(text("race"), &status, &rows, Page::Race, &mut pos)
                    .map_err(|e| e.to_string())?
                {
                    Answer::Pick(i) => rows[i].id.clone(),
                    Answer::Undo => {
                        checked = None;
                        status = if let Some(last) = undo.last() {
                            match self.remember_edit(&store.cache, &draft, last) {
                                Ok(true) => {
                                    draft = undo.pop().unwrap();
                                    text("undo").into()
                                }
                                Ok(false) => String::new(),
                                Err(e) => e,
                            }
                        } else {
                            text("no_undo").into()
                        };
                        continue;
                    }
                    _ => return Ok(()),
                }
            } else {
                if checked.take().is_none() {
                    draft.show("selection");
                }
                if legacy.is_some() {
                    eprintln!("i  {}", text("import_player"));
                }
                let key = ask("race", "")?;
                if matches!(key.as_str(), "q" | "b") {
                    return Ok(());
                }
                key
            };
            let previous = draft.clone();
            let mut apply = || -> Result<String, String> {
                if let Some(page) = CabinPage::trial_action(&action) {
                    checked = None;
                    let guest = self.profile.is_none();
                    let before = Race::from_player(self.player()?, None);
                    self.cabin_page(page, &mut draft, guest)?;
                    if self.profile.is_some() {
                        let after = Race::from_player(self.player()?, None);
                        // F2 or the first equipment edit may have changed the
                        // active profile even when the picker was cancelled.
                        draft.merge_account(&before, &after);
                        if matches!(page, CabinPage::Equipment) {
                            for item in &mut undo {
                                item.merge_account(&before, &after);
                            }
                        }
                    } else if previous != draft {
                        store.cache.save_trial(&draft.trial(true))?;
                        legacy = None;
                    }
                    return Ok(String::new());
                }
                match action.as_str() {
                    "1" | "4" | "5" | "7" => draft.edit_field(self, &action)?,
                    "i" => {
                        draft = Race::from(legacy.clone().ok_or(text("no_import"))?);
                    }
                    "0" => draft = Race::from_player(self.player()?, None),
                    "c" => {
                        checked = Some(draft.preview(self)?.into());
                        return Ok(text("actual").into());
                    }
                    "" => {
                        let actual: Race = draft.preview(self)?.into();
                        let result: serde_json::Value =
                            call::json(draft.command(self)?.arg("--remember"))?;
                        checked = Some(actual);
                        return Ok(format!(
                            "{}  {} · {} ms",
                            text("result"),
                            result["outcome"].as_str().unwrap_or("-"),
                            result["elapsed_ms"]
                        ));
                    }
                    _ => return Err(text("invalid").into()),
                }
                if draft != previous {
                    if !self.remember_edit(&store.cache, &previous, &draft)? {
                        draft = previous.clone();
                    } else {
                        legacy = None;
                    }
                }
                Ok(String::new())
            };
            status = match apply() {
                Ok(message) => {
                    if !ui::active() && action.is_empty() {
                        eprintln!("{message}");
                        checked = None;
                    }
                    message
                }
                Err(e) => {
                    draft = previous.clone();
                    if !ui::active() {
                        eprintln!("openkart: {e}");
                    }
                    e
                }
            };
            if previous != draft {
                if ui::active() {
                    undo.push(previous);
                }
                checked = None;
            }
        }
    }
}

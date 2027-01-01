//! The cabin edits the active player and displays their progress.
use super::{call, race::Race, read_input, text, ui, Gear, Menu};
use crate::Profile;
use serde_json::Value;
use std::path::Path;

#[derive(serde::Deserialize)]
pub(super) struct Saved {
    pub revision: String,
    pub profile: Value,
}

pub(super) fn read(path: &Path) -> Result<Saved, String> {
    call::json(call::cli(None, &["api", "profile", "read", "--profile"])?.arg(path))
}

#[derive(Clone, Copy)]
pub(super) enum CabinPage {
    Kart,
    Character,
    Equipment,
}

impl CabinPage {
    pub(super) fn trial_action(action: &str) -> Option<Self> {
        match action {
            "2" => Some(Self::Kart),
            "3" => Some(Self::Character),
            "6" => Some(Self::Equipment),
            _ => None,
        }
    }
}

impl Menu<'_> {
    pub(super) fn player(&self) -> Result<Option<Profile>, String> {
        self.profile
            .as_ref()
            .map(|path| call::json(call::cli(None, &["profile", "show"])?.arg(path)))
            .transpose()
    }

    pub(super) fn create_account(&mut self, mut player: Profile) -> Result<(), String> {
        let path = self.config_path.with_extension("player.json");
        let guest = crate::progress::Store::new(&self.config_path, None, &self.data)?;
        guest.import(&mut player)?;
        if !self.config_path.exists() {
            call::read(&mut self.command(&["config", "init"])?)?;
        }
        let input = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
        serde_json::to_writer(input.as_file(), &player).map_err(|e| e.to_string())?;
        call::read(
            call::cli(None, &["api", "profile", "create", "--profile"])?
                .arg(&path)
                .arg("--input")
                .arg(input.path()),
        )?;
        guest.copy_guest_resume(&self.config_path, &path)?;
        call::read(call::cli(self.config, &["profile", "use", "--profile"])?.arg(&path))?;
        self.profile = Some(path);
        Ok(())
    }

    pub(super) fn create_default_player(&mut self, nickname: Option<String>) -> Result<(), String> {
        let actual = Race::default().preview(self)?;
        self.create_account(Profile {
            nickname,
            kart: actual.kart,
            character: actual.character,
            ..Default::default()
        })
    }

    // Open just one editor. Its caller owns the navigation stack, so closing
    // the picker returns directly to either the cabin or the current race.
    pub(super) fn cabin_page(
        &mut self,
        page: CabinPage,
        race: &mut Race,
        guest_trial: bool,
    ) -> Result<bool, String> {
        match page {
            CabinPage::Kart => {
                let selected = if ui::active() {
                    race.pick_kart(self)?
                } else {
                    self.select("karts")?
                };
                let Some(id) = selected else { return Ok(false) };
                if race.kart.as_ref() == Some(&id) {
                    return Ok(false);
                }
                if !guest_trial || self.profile.is_some() {
                    let mut rider = Race::from_player(self.player()?, None);
                    rider.kart = Some(id.clone());
                    if !self.save_selection(&rider.preview(self)?)? {
                        return Ok(false);
                    }
                }
                race.kart = Some(id);
            }
            CabinPage::Character => {
                let saved = self.profile.as_deref().map(read).transpose()?;
                let Some(id) = self.select("characters")? else {
                    return Ok(false);
                };
                if race.character.as_ref() == Some(&id) {
                    return Ok(false);
                }
                if let (Some(saved), Some(path)) = (saved, &self.profile) {
                    call::read(
                        self.command(&["profile", "edit"])?
                            .arg("--profile")
                            .arg(path)
                            .args(["--if-revision", &saved.revision, "--character-id", &id]),
                    )?;
                } else if !guest_trial {
                    let actual = Race::default().preview(self)?;
                    self.create_account(Profile {
                        kart: actual.kart,
                        character: Some(id.clone()),
                        ..Default::default()
                    })?;
                }
                race.character = Some(id);
            }
            CabinPage::Equipment => {
                let saved = self.profile.as_deref().map(read).transpose()?;
                let mut gear = saved
                    .as_ref()
                    .map(|s| Gear::equipped(&s.profile["equipment"]))
                    .unwrap_or_default();
                let previous = gear.clone();
                gear.edit(self, race, saved.map(|s| s.revision))?;
                return Ok(previous != gear);
            }
        }
        Ok(true)
    }

    pub(super) fn account(&mut self) -> Result<(), String> {
        let mut pos = ui::Position::default();
        let mut status = String::new();
        if ui::active() && self.profile.is_some() {
            Race::refresh_kart(self)?;
        }
        loop {
            let saved = self.profile.as_deref().map(read).transpose()?;
            let profile = saved.as_ref().map(|s| &s.profile).unwrap_or(&Value::Null);
            let mut race = Race::from_player(
                saved
                    .as_ref()
                    .map(|s| serde_json::from_value(s.profile.clone()))
                    .transpose()
                    .map_err(|e| e.to_string())?,
                None,
            );
            let mut rename = ui::Entry::action("1", "rename");
            rename.append_value(profile["nickname"].as_str().unwrap_or("openkart"));
            let mut rows = vec![rename];
            rows.extend(race.cabin_fields(self, ["2", "3", "4"], &profile["equipment"]));
            rows.push(ui::Entry::action("5", "progress"));
            if status.is_empty() {
                status = text("profile_auto").into();
            }
            if !ui::active() {
                rows.push(ui::Entry::action("b", "back"));
            }
            let choice = if ui::active() {
                match ui::choose(
                    text("profile_menu"),
                    &status,
                    &rows,
                    ui::Page::Cabin,
                    &mut pos,
                )
                .map_err(|e| e.to_string())?
                {
                    ui::Answer::Pick(i) => rows[i].id.clone(),
                    _ => return Ok(()),
                }
            } else {
                for row in &rows {
                    if row.id == "2" {
                        eprintln!();
                    }
                    eprintln!("{}  {}", row.id, row.name);
                }
                eprintln!("{status}");
                read_input("profile_menu", "b")?
            };
            status.clear();
            let result = (|| -> Result<(), String> {
                match choice.as_str() {
                    "1" => {
                        let name = if ui::active() {
                            match ui::choose(
                                text("rename"),
                                profile["nickname"].as_str().unwrap_or(""),
                                &[],
                                ui::Page::Input {
                                    hint: text("nickname_hint"),
                                    private: false,
                                },
                                &mut ui::Position::default(),
                            )
                            .map_err(|e| e.to_string())?
                            {
                                ui::Answer::Text(value) => value,
                                _ => return Ok(()),
                            }
                        } else {
                            let s = read_input("rename", "")?;
                            if s == "q" {
                                return Ok(());
                            }
                            s
                        };
                        let Some(name) = crate::profile::profile_nickname(Some(&name))? else {
                            return Ok(());
                        };
                        if let (Some(saved), Some(path)) = (&saved, &self.profile) {
                            call::read(
                                call::cli(None, &["profile", "edit", "--profile"])?
                                    .arg(path)
                                    .args(["--if-revision", &saved.revision])
                                    .arg(format!("--nickname={name}")),
                            )?;
                        } else {
                            self.create_default_player(Some(name))?;
                        }
                        status = text("player_saved").into();
                    }
                    "2" | "3" | "4" => {
                        let page = match choice.as_str() {
                            "2" => CabinPage::Kart,
                            "3" => CabinPage::Character,
                            _ => CabinPage::Equipment,
                        };
                        if self.cabin_page(page, &mut race, false)? {
                            status = text("player_saved").into();
                        }
                    }
                    "5" if ui::active() => self.progress()?,
                    "5" => call::run(&mut self.command(&["progress"])?)?,
                    _ => (),
                }
                Ok(())
            })();
            if matches!(choice.as_str(), "b" | "q") {
                return Ok(());
            }
            if ui::active() && self.profile.is_some() && matches!(choice.as_str(), "3" | "4") {
                Race::refresh_kart(self)?;
            }
            if let Err(e) = result {
                status = e;
            }
        }
    }
}

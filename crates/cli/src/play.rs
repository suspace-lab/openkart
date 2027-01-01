//! Terminal front end. Catalogs, checks, writes and launches all go through
//! printable commands. Keep input and navigation here, game rules elsewhere.
mod account;
pub(crate) mod call;
mod gear;
pub(crate) mod picker;
pub use gear::Gear;
mod race;
mod room;
pub(crate) mod ui;
use crate::{player_text as text, Cli, Command, RecordMode, RunArgs};
use call::{cli, json, run};
use serde_json::Value;
use std::{
    ffi::OsString,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command as Process,
};

pub(super) fn story_entry(cli: &Cli, argv: &[OsString]) -> Option<Result<(), String>> {
    let args = match &cli.command {
        Some(Command::Run { args, .. }) => args,
        None => &cli.run,
        _ => return None,
    };
    if !matches!(args.story.as_deref(), Some("play" | "resume")) {
        return None;
    }
    Some(
        cli.validate()
            .map_err(str::to_owned)
            .and_then(|()| story(cli.config_path.as_deref(), args, argv)),
    )
}

fn story(config: Option<&Path>, args: &RunArgs, argv: &[OsString]) -> Result<(), String> {
    if args.content.is_some() {
        return Err(text("need_data").into());
    }
    let progress = || {
        if args.records != Some(RecordMode::Off) && !args.headless && args.screenshot.is_none() {
            let mut cmd = cli(config, &["progress", "--story-only", "--json"])?;
            if let Some(path) = &args.client {
                cmd.arg("--client").arg(path);
            }
            if args.no_profile {
                cmd.arg("--no-profile");
            } else if let Some(path) = &args.profile {
                cmd.arg("--profile").arg(path);
            }
            json::<crate::progress::Story>(&mut cmd)
        } else if args.story.as_deref() == Some("resume") {
            Err(text("no_history").into())
        } else {
            Ok(Default::default())
        }
    };
    let mut saved = progress()?;
    if args.story.as_deref() == Some("resume") {
        return launch_story(argv, saved.last.ok_or(text("no_story"))?);
    }
    let mut browser = crate::launch::story_menu::Browser::default();
    while let Some(id) = browser.choose(&saved, |chapter| {
        let mut cmd = cli(config, &["run", "--story"])?;
        cmd.arg(chapter.map_or_else(|| "list".into(), |ch| format!("list:{ch}")));
        if let Some(path) = &args.client {
            cmd.arg("--client").arg(path);
        }
        if let Some(path) = &args.profile {
            cmd.arg("--profile").arg(path);
        } else if args.no_profile {
            cmd.arg("--no-profile");
        }
        if let Some(region) = args.region {
            cmd.arg("--region")
                .arg(serde_json::json!(region).as_str().unwrap());
        }
        json(&mut cmd)
    })? {
        let result = launch_story(argv, id);
        if args.headless
            || args.screenshot.is_some()
            || args.one_shot
            || argv.iter().any(|a| a == "--dry-run")
        {
            return result;
        }
        if let Err(e) = result {
            eprintln!("openkart: {e}");
        }
        saved = progress()?;
    }
    Ok(())
}

fn launch_story(argv: &[OsString], selected: String) -> Result<(), String> {
    if !selected.contains(':') || selected.starts_with("list:") {
        return Err("Invalid story selector".into());
    }
    // Reuse the original arguments for every optional launch flag, including
    // --story=play and config paths placed before the subcommand.
    let mut words = argv.to_vec();
    let index = words
        .iter()
        .position(|w| w == "--story" || w.to_str().is_some_and(|s| s.starts_with("--story=")))
        .ok_or("Missing --story")?;
    if words[index] == "--story" {
        words[index + 1] = selected.into();
    } else {
        words[index] = format!("--story={selected}").into();
    }
    run(cli(None, &[])?.args(words))
}

struct Menu<'a> {
    config: Option<&'a Path>,
    data: PathBuf,
    profile: Option<PathBuf>,
    config_path: PathBuf,
    room: Option<room::Room>,
    catalogs: std::cell::RefCell<std::collections::HashMap<String, ui::Browser>>,
}

fn ask(key: &str, default: &str) -> Result<String, String> {
    Ok(read_input(key, default)?
        .chars()
        .map(crate::search::half_width)
        .collect())
}

fn read_input(key: &str, default: &str) -> Result<String, String> {
    if ui::active() {
        let mut pos = ui::Position::default();
        return match key {
            "save" => ui::menu(
                key,
                "",
                &[("n", "once"), ("y", "persist"), ("b", "back")],
                &mut pos,
            ),
            "config_menu" => ui::menu(
                key,
                "",
                &[("1", "show"), ("2", "change"), ("b", "back")],
                &mut pos,
            ),
            _ => ui::input(key, default),
        };
    }
    eprint!("{}", text(key));
    if !default.is_empty() {
        eprint!(" [{default}]");
    }
    eprint!(" > ");
    io::stderr().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?
        == 0
    {
        return Ok("q".into());
    }
    use io::IsTerminal;
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        eprintln!();
    }
    let value = line.trim();
    Ok(if value.is_empty() { default } else { value }.to_string())
}

impl Menu<'_> {
    fn store(&self) -> Result<crate::progress::Store, String> {
        crate::progress::Store::new(&self.config_path, self.profile.as_deref(), &self.data)
    }
    fn command(&self, words: &[&str]) -> Result<Process, String> {
        let mut cmd = cli(self.config, words)?;
        cmd.arg("--client").arg(&self.data);
        if matches!(words.first(), Some(&"run" | &"progress")) {
            if let Some(path) = &self.profile {
                cmd.arg("--profile").arg(path);
            } else {
                cmd.arg("--no-profile");
            }
        }
        Ok(cmd)
    }
    fn progress(&self) -> Result<(), String> {
        #[derive(serde::Deserialize)]
        struct Progress {
            story: crate::progress::Story,
            courses: Vec<crate::lesson::Entry>,
        }
        let Progress { story, courses } = json(&mut self.command(&["progress", "--json"])?)?;
        let mut lines = vec![
            format!("{}  {}", text("last"), story.last.as_deref().unwrap_or("-")),
            format!("{}  {}", text("missions"), story.passed.len()),
        ];
        lines.extend(story.passed);
        let total = courses.iter().filter(|e| e.supported && e.saved).count();
        let done: Vec<_> = courses
            .iter()
            .filter(|e| e.completed_ms.is_some())
            .map(|e| e.label())
            .collect();
        lines.push(format!("{}  {}/{total}", text("completed"), done.len()));
        lines.extend(done);
        ui::report("progress", lines)
    }
    fn story(&self, resume: bool) -> Result<(), String> {
        let id = if resume { "resume" } else { "play" };
        let cmd = self.command(&["run", "--story", id])?;
        let argv = cmd.get_args().map(|s| s.to_owned()).collect::<Vec<_>>();
        let args = RunArgs {
            story: Some(id.into()),
            profile: self.profile.clone(),
            no_profile: self.profile.is_none(),
            client: Some(self.data.clone()),
            ..Default::default()
        };
        story(self.config, &args, &argv)
    }
    fn select(&self, kind: &str) -> Result<Option<String>, String> {
        if ui::active() {
            return self.browser(kind)?.pick(kind);
        }
        self.catalog_choice(kind, None)
    }
    fn browser(&self, kind: &str) -> Result<std::cell::RefMut<'_, ui::Browser>, String> {
        let mut catalogs = self.catalogs.borrow_mut();
        if !catalogs.contains_key(kind) {
            let rows = json(&mut self.command(&["list", kind, "--json", "--menu-data"])?)?;
            catalogs.insert(kind.into(), ui::Browser::load(kind, rows));
        }
        Ok(std::cell::RefMut::map(catalogs, |c| {
            c.get_mut(kind).unwrap()
        }))
    }
    fn equipment_browser(&self, tag: &str) -> Result<std::cell::RefMut<'_, ui::Browser>, String> {
        let mut catalogs = self.catalogs.borrow_mut();
        if !catalogs.contains_key(tag) {
            #[derive(serde::Deserialize)]
            struct Item {
                id: String,
                name: Option<String>,
            }
            let items: Vec<Item> =
                json(&mut self.command(&["list", "equipment", "--json", "--category", tag])?)?;
            let mut rows = vec![ui::Entry::action("", "gear_remove")];
            rows.extend(items.into_iter().map(|item| {
                let mut row = ui::Entry::action(&item.id, "default");
                row.name = item.name.unwrap_or(item.id);
                row
            }));
            catalogs.insert(tag.into(), ui::Browser::load(tag, rows));
        }
        Ok(std::cell::RefMut::map(catalogs, |c| {
            c.get_mut(tag).unwrap()
        }))
    }
    fn catalog_choice(&self, kind: &str, category: Option<&str>) -> Result<Option<String>, String> {
        self.catalog_default(kind, category, None)
    }
    fn catalog_default(
        &self,
        kind: &str,
        category: Option<&str>,
        current: Option<&str>,
    ) -> Result<Option<String>, String> {
        // list --search can see localized aliases omitted from the list JSON.
        #[derive(serde::Deserialize)]
        struct Item {
            id: String,
            name: Option<String>,
        }
        let list = |query: Option<&str>| -> Result<Vec<Item>, String> {
            let mut cmd = self.command(&["list", kind, "--json"])?;
            if let Some(tag) = category {
                cmd.arg("--category").arg(tag);
            }
            if let Some(query) = query {
                cmd.arg(format!("--search={query}"));
            }
            json(&mut cmd)
        };
        let rows: Vec<_> = list(None)?
            .into_iter()
            .map(|item| picker::Row {
                id: item.id,
                label: item.name.unwrap_or_default(),
                blocked: None,
            })
            .collect();
        let mut cursor = picker::Cursor::default();
        cursor.default_row = rows
            .iter()
            .position(|r| current.is_some_and(|s| r.id.eq_ignore_ascii_case(s)));
        match cursor
            .pick_with(
                &rows,
                text(kind),
                false,
                None,
                (&mut io::stdin().lock(), &mut io::stderr().lock()),
                |query| {
                    Ok(list(Some(query))
                        .map_err(io::Error::other)?
                        .into_iter()
                        .map(|item| item.id)
                        .collect())
                },
            )
            .map_err(|e| e.to_string())?
        {
            picker::Choice::Pick(i) => Ok(Some(rows[i].id.clone())),
            _ => Ok(None),
        }
    }
}

// Strip a matching pair of outer quotes before resolving a home prefix.
// Never pass pasted paths through a shell.
fn ask_path(key: &str) -> Result<Option<String>, String> {
    path_input(&read_input(key, "")?)
        .map(openkart_direct::room::expand_home)
        .transpose()
}

fn path_input(input: &str) -> Option<&str> {
    let mut chars = input.chars();
    if matches!(
        (chars.next().map(crate::search::half_width), chars.next()),
        (Some('b' | 'q'), None)
    ) {
        return None;
    }
    for (left, right) in [
        ('"', '"'),
        ('\'', '\''),
        ('\u{201c}', '\u{201d}'),
        ('\u{2018}', '\u{2019}'),
    ] {
        if let Some(path) = input.strip_prefix(left).and_then(|s| s.strip_suffix(right)) {
            return Some(path);
        }
    }
    Some(input)
}

fn setup(config: Option<&Path>, existing: bool) -> Result<Option<PathBuf>, String> {
    loop {
        let Some(path) = ask_path("data")? else {
            return Ok(None);
        };
        if path.is_empty() {
            continue;
        }
        let mut check = cli(None, &["run", "--dry-run", "--one-shot", "--client"])?;
        if call::read(check.arg(&path)).is_err() {
            continue;
        }
        let persist = loop {
            let action = ask("save", "n")?;
            if matches!(action.as_str(), "q" | "b") {
                return Ok(None);
            }
            if let Some(answer) = crate::params::confirmation(&action, false) {
                break answer;
            }
            eprintln!("{}", text("confirm"));
        };
        if persist {
            let mut save = cli(
                config,
                &["config", if existing { "set" } else { "init" }, "--client"],
            )?;
            run(save.arg(&path))?;
        }
        return Ok(Some(PathBuf::from(path)));
    }
}

pub(super) fn start(config: Option<&Path>, client: Option<PathBuf>) -> Result<(), String> {
    let session = ui::Session::start();
    let shown: Value = serde_yaml::from_slice(&call::read(&mut cli(config, &["config", "show"])?)?)
        .map_err(|e| e.to_string())?;
    let path = PathBuf::from(shown["config"].as_str().ok_or("Missing config path")?);
    let data = client.or_else(|| shown["client"].as_str().map(PathBuf::from));
    let data = match data {
        Some(path) if path.join("aaa.pk").is_file() => path,
        invalid => {
            if let Some(dir) = invalid {
                let _ = call::read(
                    cli(None, &["run", "--dry-run", "--one-shot", "--client"])?.arg(dir),
                );
            }
            let Some(dir) = setup(config, path.exists())? else {
                return Ok(());
            };
            dir
        }
    };
    let mut menu = Menu {
        config,
        data,
        profile: shown["profile"].as_str().map(PathBuf::from),
        config_path: path.clone(),
        room: Default::default(),
        catalogs: Default::default(),
    };
    let region = shown["region"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or_default();
    let language = |path: &Path| {
        if ui::active() {
            session.region(crate::RacePack::menu_region(path, region) == crate::Region::Cn);
        }
    };
    language(&menu.data);
    if menu.profile.is_some() {
        menu.store()?.migrate(&menu.config_path)?;
    }
    let mut home = ui::Position::default();
    loop {
        let action = if ui::active() {
            ui::menu(
                "home",
                &menu.data.display().to_string(),
                &[
                    ("1", "race"),
                    ("2", "lessons"),
                    ("3", "story"),
                    ("4", "network"),
                    ("5", "cabin"),
                    ("6", "garage"),
                    ("7", "settings"),
                ],
                &mut home,
            )?
        } else {
            eprintln!("\nOpenKart · {}", menu.data.display());
            ask("home", "")?
        };
        if matches!(action.as_str(), "2" | "3" | "r")
            && menu.profile.is_none()
            && menu.config_path.exists()
        {
            if let Err(e) = menu.create_default_player(None) {
                eprintln!("openkart: {e}");
                continue;
            }
        }
        let result = match action.as_str() {
            "1" => menu.race(false),
            "2" => lessons(
                config,
                Some(&menu.data),
                menu.profile.as_deref(),
                None,
                None,
                false,
            ),
            "3" => menu.story(false),
            "4" => menu.network(),
            "5" => menu.account(),
            "6" => menu.garage(),
            "7" => match ask("config_menu", "")?.as_str() {
                "1" if ui::active() => {
                    let raw = call::read(&mut cli(config, &["config", "show"])?)?;
                    ui::report(
                        "show",
                        String::from_utf8_lossy(&raw)
                            .lines()
                            .map(String::from)
                            .collect(),
                    )
                }
                "1" => run(&mut cli(config, &["config", "show"])?),
                "2" => setup(config, path.exists()).map(|data| {
                    if let Some(data) = data {
                        menu.data = data;
                        language(&menu.data);
                        menu.catalogs.get_mut().clear();
                        menu.room = Default::default();
                    }
                }),
                _ => continue,
            },
            "r" => menu.story(true),
            "l" => menu.race(true),
            "q" | "b" => return Ok(()),
            _ => Err(text("invalid").into()),
        };
        if let Err(e) = result {
            eprintln!("openkart: {e}");
        }
    }
}

pub(super) fn lessons(
    config: Option<&Path>,
    client: Option<&Path>,
    profile: Option<&Path>,
    kart: Option<&str>,
    character: Option<&str>,
    check: bool,
) -> Result<(), String> {
    use picker::{Choice, Row};
    let base = || {
        let mut cmd = call::cli(config, &["lesson"])?;
        if let Some(path) = client {
            cmd.arg("--client").arg(path);
        }
        if let Some(path) = profile {
            cmd.arg("--profile").arg(path);
        }
        Ok::<_, String>(cmd)
    };
    let mut cursor = picker::Cursor::default();
    loop {
        let entries: Vec<crate::lesson::Entry> = call::json(base()?.arg("--json"))?;
        if entries.is_empty() {
            eprintln!("{}", crate::player_text("no_courses"));
            return Ok(());
        }
        let mut rows: Vec<_> = entries
            .iter()
            .map(|e| Row {
                id: e.id.clone(),
                label: e.label(),
                blocked: (!e.supported).then(|| crate::player_text("unavailable").into()),
            })
            .collect();
        // Keep all original course numbers and the cursor, including filters.
        let prompt = if entries.iter().any(|e| e.tutorial_order.is_some()) {
            rows.push(Row {
                id: "tutorial".into(),
                label: text("tutorial").into(),
                blocked: None,
            });
            text("tutorial_courses")
        } else {
            text("courses")
        };
        let Choice::Pick(i) = cursor
            .pick(
                &rows,
                prompt,
                false,
                None,
                &mut io::stdin().lock(),
                &mut io::stderr().lock(),
            )
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        let mut launch = base()?;
        launch.arg(&rows[i].id);
        if let Some(k) = kart {
            launch.arg("--kart").arg(k);
        }
        if let Some(c) = character {
            launch.arg("--character").arg(c);
        }
        if check {
            launch.arg("--check");
        }
        let result = call::run(&mut launch);
        if check {
            return result;
        }
        if let Err(e) = result {
            eprintln!("openkart: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_navigation_only_applies_to_a_single_unquoted_key() {
        for input in ["q", "b", "ｑ", "ｂ"] {
            assert_eq!(path_input(input), None);
            assert_eq!(path_input(&format!("“{input}”")), Some(input));
        }
        assert_eq!(path_input("‘Ａ１'s.json’"), Some("Ａ１'s.json"));
        assert_eq!(path_input("ｂ/Data"), Some("ｂ/Data"));
    }
}

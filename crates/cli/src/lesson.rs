//! Player entry to the existing local course sessions.
use crate::{active_config_path, config, launch, progress, Profile, ResolvedConfig};
use openkart_runtime::lessons::{self, Course, Id, Kind, ProgressStore};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// List courses, play a course ID, or follow the introductory tutorial.
    #[arg(value_name = "play|exam-XX|school-N|tutorial")]
    course: Option<String>,
    /// One window per child process. Report only the current attempt to the tutorial.
    #[arg(long, hide = true, requires = "course", conflicts_with = "check")]
    tutorial_step: bool,
    /// Local Data directory containing aaa.pk.
    #[arg(long)]
    client: Option<PathBuf>,
    /// Use this player for course progress and default IDs. The garage is not required.
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Exact kart ID.
    #[arg(long)]
    kart: Option<String>,
    /// Exact character ID.
    #[arg(long)]
    character: Option<String>,
    /// Prepare the selected lesson without opening a window or saving progress.
    #[arg(long, requires = "course")]
    check: bool,
    /// List course IDs, support and completion times as JSON.
    #[arg(long, conflicts_with = "course")]
    json: bool,
}

fn selector(key: Id) -> String {
    match key {
        Id::Exam(id) => format!("exam-{id:02X}"),
        Id::School(step) => format!("school-{step}"),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Entry {
    pub id: String,
    pub title: String,
    track: String,
    pub supported: bool,
    pub saved: bool,
    pub completed_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tutorial_order: Option<usize>,
}

pub(super) fn rows(courses: &[Course], store: &progress::Store) -> Result<Vec<Entry>, String> {
    let saved = store.load()?;
    Ok(courses
        .iter()
        .map(|c| Entry {
            id: selector(c.key),
            title: c.title.clone(),
            track: c.track.clone(),
            supported: c.kind != Kind::Unsupported,
            saved: c.saves_progress(),
            completed_ms: saved.completion_ms(c),
            tutorial_order: None,
        })
        .collect())
}

impl Entry {
    pub(super) fn label(&self) -> String {
        let status = if !self.supported {
            String::new()
        } else if !self.saved {
            crate::player_text("unsaved").to_string()
        } else if let Some(ms) = self.completed_ms {
            format!("{} {ms} ms", crate::player_text("passed"))
        } else {
            String::new()
        };
        format!("{}  {}  {status}", self.title, self.track)
    }
}

pub(super) fn run(config_path: Option<&Path>, args: Args) -> Result<(), String> {
    if args.course.as_deref() == Some("play") {
        return crate::play::lessons(
            config_path,
            args.client.as_deref(),
            args.profile.as_deref(),
            args.kart.as_deref(),
            args.character.as_deref(),
            args.check,
        );
    }
    let config = ResolvedConfig::load(&active_config_path(config_path)?)?;
    let request = config.with_cli_overrides(&config::CliOverrides {
        client: args.client.as_deref(),
        ..Default::default()
    })?;
    let data = &config::required_client(request.client.as_deref())?;
    let profile = args.profile.as_deref().or(config.profile.as_deref());
    let courses = lessons::list(data)?;
    let store = progress::Store::new(&config.config_path, profile, data)?;
    let Some(id) = args.course else {
        let mut entries = rows(&courses, &store)?;
        for (order, &key) in lessons::Tutorial::load(data)?.steps().iter().enumerate() {
            let row = entries
                .iter_mut()
                .find(|row| row.id == selector(key))
                .ok_or("Unknown introductory course")?;
            row.tutorial_order = Some(order + 1);
        }
        if args.json {
            return crate::write_summary(io::stdout().lock(), &entries);
        }
        for row in entries {
            println!(
                "{}  {}{}",
                row.id,
                row.label(),
                if row.supported {
                    ""
                } else {
                    crate::player_text("unavailable")
                }
            );
        }
        return Ok(());
    };
    if id.eq_ignore_ascii_case("tutorial") {
        let sequence = lessons::Tutorial::load(data)?;
        if sequence.steps().is_empty() || args.tutorial_step {
            return Err(crate::player_text("unavailable").into());
        }
        // A second event loop cannot run in the same process. Re-enter the
        // ordinary lesson command with the original profile and overrides.
        sequence.run(|key| {
            let mut child = crate::play::call::cli(config_path, &["lesson", &selector(key)])?;
            child.arg("--client").arg(data);
            if let Some(path) = profile {
                child.arg("--profile").arg(path);
            }
            if let Some(kart) = &args.kart {
                child.arg("--kart").arg(kart);
            }
            if let Some(character) = &args.character {
                child.arg("--character").arg(character);
            }
            if args.check {
                crate::play::call::run(child.arg("--check"))?;
                Ok(true)
            } else {
                crate::play::call::json(child.arg("--tutorial-step"))
            }
        })?;
        return Ok(());
    }
    let course = courses
        .iter()
        .find(|c| selector(c.key).eq_ignore_ascii_case(&id))
        .ok_or(crate::player_text("unknown"))?;
    if course.kind == Kind::Unsupported {
        return Err(format!(
            "{id} {} {}",
            course.title,
            crate::player_text("unavailable")
        ));
    }
    let rider = profile.map(Profile::read_player).transpose()?;
    let kart = args
        .kart
        .or_else(|| course.school_kart.clone())
        .or_else(|| rider.as_ref()?.kart.clone())
        .or_else(|| request.kart.clone());
    let character = args
        .character
        .or_else(|| rider.as_ref()?.character.clone())
        .or_else(|| request.character.clone());
    let default_kart = if matches!(course.key, Id::Exam(_)) {
        "practiceR4"
    } else {
        "monster10"
    };
    request.audio.ensure_supported()?;
    let options =
        launch::desktop_options(&request, request.video.antialiasing.ensure_supported()?)?;
    let kart = kart.as_deref().unwrap_or(default_kart);
    eprintln!("{id} · {} · {} · kart={kart}", course.title, course.track);
    let source = lessons::ProgressSource(Box::new(store));
    if args.tutorial_step {
        let passed = lessons::Session::launch_tutorial_step(
            data,
            source,
            course.key,
            kart,
            character.as_deref().unwrap_or("dao"),
            options,
        )?;
        return crate::write_summary(io::stdout().lock(), &passed);
    }
    lessons::Session::launch(
        data,
        source,
        course.key,
        kart,
        character.as_deref().unwrap_or("dao"),
        options,
        args.check,
    )?;
    if args.check {
        println!("{id} ready");
    }
    Ok(())
}

//! Install and print the same embedded skill bundle.
use clap::{Subcommand, ValueEnum};
use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

const STUB: &str = include_str!("../skills/openkart/SKILL.md");
macro_rules! reference {
    ($topic:literal) => {
        (
            $topic,
            include_str!(concat!("../skills/openkart/references/", $topic, ".md")),
        )
    };
}

const REFERENCES: &[(&str, &str)] = &[
    reference!("catalog"),
    reference!("race"),
    reference!("tuning"),
    reference!("profile"),
    reference!("replay"),
    reference!("multiplayer"),
    reference!("advanced"),
    reference!("troubleshooting"),
];

// Use the same visible leaves as schema, including flattened subcommands.
// Group by workflow, leaving the individual command names and summaries to clap.
fn command_index() -> io::Result<String> {
    let (_, commands) = crate::machine::command_tree();
    let mut index = include_str!("../help/skill-index.zh-CN.md").to_owned();
    index.push('\n');
    for command in commands {
        let path = command["path"].as_str().expect("command path");
        let group = path
            .strip_prefix("api.")
            .unwrap_or(path)
            .split('.')
            .next()
            .unwrap();
        let topic = match group {
            "catalog" if path == "api.catalog.tuning" => "tuning",
            "catalog" | "list" => "catalog",
            "run" | "content" | "share" => "race",
            "profile" | "config" => "profile",
            "tune" => "tuning",
            "replay" => "replay",
            "schema" | "session" | "render" | "race" | "skills" => "advanced",
            _ => return Err(io::Error::other(format!("missing skill topic for {path}"))),
        };
        let summary = command["summary"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| io::Error::other(format!("missing /// help for {path}")))?;
        index.push_str(&format!("- `{path}` · {topic} · {summary}\n"));
    }
    Ok(index)
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Print this build's agent guide as Markdown.
    Get {
        /// Print the exact SKILL.md that install would create instead.
        #[arg(long)]
        stub: bool,
        /// Print one workflow or the generated command index.
        #[arg(long, conflicts_with = "stub", value_parser = clap::builder::PossibleValuesParser::new(REFERENCES.iter().map(|r| r.0).chain(["index"])))]
        topic: Option<String>,
    },
    /// Install openkart/SKILL.md and references without replacing existing files.
    ///
    /// In a terminal, select one or more agents by number. With redirected
    /// streams or CI set, default to Codex (.agents/skills) only. Pass
    /// --harness or a directory to skip the menu and choose one destination.
    Install {
        /// Use this skills directory directly, e.g. .claude/skills.
        #[arg(conflicts_with_all = ["harness", "project"])]
        skills_dir: Option<PathBuf>,
        /// Select one agent's skills directory.
        #[arg(long, value_enum)]
        harness: Option<Harness>,
        /// Install under the current directory. In Git, run at the repository root for DeepSeek.
        #[arg(long)]
        project: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Harness {
    /// Codex (shared .agents/skills).
    Codex,
    /// Claude Code (.claude/skills).
    #[value(alias = "claude-code")]
    Claude,
    /// Pi (~/.pi/agent/skills or .pi/skills in a project).
    Pi,
    /// DeepSeek Harness (.dsh/skills). Run --project at the repository root.
    #[value(alias = "dsh", alias = "deepseek-harness")]
    Deepseek,
    /// WorkBuddy (~/.workbuddy/skills or .codebuddy/skills). Check activation in the app.
    Workbuddy,
}

impl Harness {
    fn skills_dir(self, project: bool) -> Result<PathBuf, String> {
        let (user, local, override_var) = match self {
            Self::Codex => (".agents", ".agents", None),
            Self::Claude => (".claude", ".claude", Some("CLAUDE_CONFIG_DIR")),
            Self::Pi => (".pi/agent", ".pi", Some("PI_CODING_AGENT_DIR")),
            Self::Deepseek => (".dsh", ".dsh", Some("DSH_HOME")),
            Self::Workbuddy => (".workbuddy", ".codebuddy", None),
        };
        let (mut root, subdir) = if project {
            let cwd = env::current_dir().map_err(|e| format!("cannot locate project: {e}"))?;
            if self == Self::Deepseek {
                // DSH only reads the nearest Git root. Never silently write above cwd.
                for parent in cwd.ancestors() {
                    if parent
                        .join(".git")
                        .try_exists()
                        .map_err(|e| format!("{}: {e}", parent.display()))?
                    {
                        if parent != cwd {
                            return Err(format!(
                                "run --project for DeepSeek Harness from {}",
                                parent.display()
                            ));
                        }
                        break;
                    }
                }
            }
            (cwd, local)
        } else if let Some((key, value)) = override_var
            .and_then(|key| env::var_os(key).map(|value| (key, value)))
            .filter(|(_, value)| !value.as_encoded_bytes().trim_ascii().is_empty())
        {
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err(format!(
                    "{key} must be absolute or pass a skills directory explicitly"
                ));
            }
            (path, "")
        } else {
            // On Windows a shell's HOME can differ from the profile used by agents.
            let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            let home = env::var_os(key).map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .ok_or_else(|| format!("set {key} to an absolute user home, use --project or pass a skills directory"))?;
            (home, user)
        };

        // A checkout can contain links redirecting a preset outside the project.
        // Check before create_dir_all can create anything through such a link.
        for part in Path::new(subdir).join("skills").iter() {
            root.push(part);
            match root.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err(format!("{}: expected a real directory", root.display())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", root.display())),
            }
        }
        Ok(root)
    }
}

fn choose(project: bool) -> io::Result<Vec<Harness>> {
    let mut prompt = io::stderr().lock();
    writeln!(prompt, "Choose where to install the OpenKart skill:")?;
    let options = Harness::value_variants();
    for (i, &agent) in options.iter().enumerate() {
        let label = match agent {
            Harness::Codex if project => {
                "Codex, Pi with project trust (in Git, DeepSeek reads only the repository root)"
            }
            Harness::Codex => "Codex (shared with Pi and DeepSeek by default)",
            Harness::Claude => "Claude Code",
            Harness::Pi => "Pi",
            Harness::Deepseek => "DeepSeek Harness",
            Harness::Workbuddy => "WorkBuddy (check activation in the app)",
        };
        let path = match agent.skills_dir(project) {
            Ok(path) => path.display().to_string(),
            Err(e) => format!("unavailable: {e}"),
        };
        writeln!(prompt, "  {}. {label}  {path}", i + 1)?;
    }
    write!(
        prompt,
        "Enter numbers separated by commas (e.g. 1,2), or press Enter to cancel: "
    )?;
    prompt.flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let mut selected = Vec::new();
    if line.trim().is_empty() {
        return Ok(selected);
    }
    for part in line.split(',') {
        let agent = part
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| options.get(i))
            .ok_or_else(|| {
                io::Error::other("invalid selection. Enter menu numbers separated by commas")
            })?;
        if !selected.contains(agent) {
            selected.push(*agent);
        }
    }
    Ok(selected)
}

fn install_selected(
    skills_dir: Option<PathBuf>,
    harness: Option<Harness>,
    project: bool,
) -> Result<(), String> {
    if let Some(path) = skills_dir {
        return install_one(path, "");
    }
    let interactive = env::var_os("CI").is_none()
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal();
    let agents = if let Some(agent) = harness {
        vec![agent]
    } else if interactive {
        choose(project).map_err(|e| format!("cannot select agents: {e}"))?
    } else {
        vec![Harness::Codex]
    };
    let mut failures = Vec::new();
    for agent in agents {
        let note = match agent {
            Harness::Workbuddy => "\nCheck WorkBuddy's installed skills. Upload and enable the skill if needed.",
            Harness::Codex if project && !interactive && harness.is_none() => concat!(
                "\nShared directory only. In Git, DeepSeek reads project skills only at the repository root.",
                "\nFor Claude Code or WorkBuddy use --harness claude or --harness workbuddy.",
            ),
            Harness::Codex if !interactive && harness.is_none() =>
                "\nShared directory only. For Claude Code or WorkBuddy use --harness claude or --harness workbuddy.",
            _ => "",
        };
        if let Err(e) = agent
            .skills_dir(project)
            .and_then(|dir| install_one(dir, note))
        {
            failures.push(e);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

fn install_one(skills_dir: PathBuf, note: &str) -> Result<(), String> {
    let dir = skills_dir.join("openkart");
    let path = dir.join("SKILL.md");
    let status = install(&dir).map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(io::stdout(), "{status} {}{note}", path.display())
        .map_err(|e| format!("cannot write stdout: {e}"))
}

pub(super) fn execute(action: Action) -> Result<(), String> {
    match action {
        Action::Get {
            topic: Some(name), ..
        } if name == "index" => {
            command_index().and_then(|page| io::stdout().write_all(page.as_bytes()))
        }
        Action::Get { stub: true, .. } => io::stdout().write_all(STUB.as_bytes()),
        Action::Get {
            topic: Some(name), ..
        } => {
            let (_, page) = REFERENCES
                .iter()
                .find(|r| r.0 == name)
                .expect("validated topic");
            io::stdout().write_all(page.as_bytes())
        }
        Action::Get { .. } => {
            let mut guide = format!("# OpenKart {}\n\n", env!("CARGO_PKG_VERSION"));
            // Keep the legacy guide readable without the skill's YAML front matter.
            let (_, body) = STUB.split_once("\n---").expect("skill front matter");
            guide.push_str(body.trim_start());
            for (_, page) in REFERENCES {
                guide.push('\n');
                guide.push_str(page);
            }
            guide.push('\n');
            guide.push_str(&command_index().map_err(|e| e.to_string())?);
            io::stdout().write_all(guide.as_bytes())
        }
        Action::Install {
            skills_dir,
            harness,
            project,
        } => return install_selected(skills_dir, harness, project),
    }
    .map_err(|e| format!("cannot write stdout: {e}"))
}

fn install(dir: &Path) -> io::Result<&'static str> {
    let refs = dir.join("references");
    // Check both directories before inspecting any children through them.
    for path in [dir, refs.as_path()] {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "{}: expected a real directory",
                    path.display()
                )))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }

    // Check every conflict before adding missing files. Publish the entry last.
    let index = command_index()?;
    let files = REFERENCES
        .iter()
        .copied()
        .chain([("index", index.as_str())])
        .map(|(name, page)| {
            (
                refs.join(format!("{name}.md")),
                page,
                format!("--topic {name}"),
            )
        })
        .chain(std::iter::once((
            dir.join("SKILL.md"),
            STUB,
            "--stub".to_owned(),
        )));
    let mut missing = Vec::new();
    for (path, content, option) in files {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() && meta.len() == content.len() as u64
                && fs::read(&path)? == content.as_bytes() => {}
            Ok(_) => return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists. Compare with `openkart skills get {option}` and merge manually", path.display()),
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing.push((path, content)),
            Err(e) => return Err(e),
        }
    }
    if missing.is_empty() {
        return Ok("Unchanged");
    }
    fs::create_dir_all(&refs)?;
    for (path, content) in missing {
        // None selects persist_noclobber, including when installers race.
        crate::machine::persist(&path, content.as_bytes(), None)?;
    }
    Ok("Installed")
}

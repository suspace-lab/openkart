//! Only the discovery file is installed. The active executable supplies the guide.
use clap::{Subcommand, ValueEnum};
use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

const STUB: &str = include_str!("../skills/openkart/SKILL.md");
const GUIDE: &str = include_str!("../skills/guide.md");

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Print this build's agent guide as Markdown.
    Get {
        /// Print the exact SKILL.md that install would create instead.
        #[arg(long)]
        stub: bool,
    },
    /// Create openkart/SKILL.md without replacing existing files.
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
    let status = install(&dir, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(io::stdout(), "{status} {}{note}", path.display())
        .map_err(|e| format!("cannot write stdout: {e}"))
}

pub(super) fn execute(action: Action) -> Result<(), String> {
    match action {
        Action::Get { stub: true } => io::stdout().write_all(STUB.as_bytes()),
        Action::Get { stub: false } => {
            write!(
                io::stdout(),
                "# OpenKart {}\n\n{GUIDE}",
                env!("CARGO_PKG_VERSION")
            )
        }
        Action::Install {
            skills_dir,
            harness,
            project,
        } => return install_selected(skills_dir, harness, project),
    }
    .map_err(|e| format!("cannot write stdout: {e}"))
}

fn install(dir: &Path, path: &Path) -> io::Result<&'static str> {
    fs::create_dir_all(dir)?;
    if !dir.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("expected a real openkart directory"));
    }
    match path.symlink_metadata() {
        Ok(meta)
            if meta.is_file()
                && meta.len() == STUB.len() as u64
                && fs::read(path)? == STUB.as_bytes() =>
        {
            Ok("Unchanged")
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "file already exists. Compare with `openkart skills get --stub` and merge manually",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // None selects persist_noclobber, including when installers race.
            crate::machine::persist(path, STUB.as_bytes(), None)?;
            Ok("Installed")
        }
        Err(e) => Err(e),
    }
}

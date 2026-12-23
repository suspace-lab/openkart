//! Only the discovery file is installed. The active executable supplies the guide.
use clap::{Subcommand, ValueEnum};
use std::{
    env, fs,
    io::{self, Write},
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
    /// With no arguments, install once in ~/.agents/skills (Codex, Pi and
    /// DeepSeek Harness). No prompts or agent detection.
    Install {
        /// Use this skills directory directly, e.g. .claude/skills.
        #[arg(conflicts_with_all = ["harness", "project"])]
        skills_dir: Option<PathBuf>,
        /// Select one agent's skills directory.
        #[arg(long, value_enum, default_value = "codex")]
        harness: Harness,
        /// Use the current directory as project root instead of the user home.
        #[arg(long)]
        project: bool,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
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
    /// WorkBuddy (~/.workbuddy/skills or .codebuddy/skills in a project).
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
            (
                env::current_dir().map_err(|e| format!("cannot locate project: {e}"))?,
                local,
            )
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
            let home = crate::config::home_dir()
                .filter(|p| p.is_absolute())
                .ok_or(
                    "cannot locate an absolute user home. Use --project or pass a skills directory",
                )?;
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

pub(super) fn execute(action: Action) -> Result<(), String> {
    let mut out = io::stdout().lock();
    match action {
        Action::Get { stub: true } => out.write_all(STUB.as_bytes()),
        Action::Get { stub: false } => {
            write!(out, "# OpenKart {}\n\n{GUIDE}", env!("CARGO_PKG_VERSION"))
        }
        Action::Install {
            skills_dir,
            harness,
            project,
        } => {
            let skills_dir = match skills_dir {
                Some(dir) => dir,
                None => harness.skills_dir(project)?,
            };
            let dir = skills_dir.join("openkart");
            let path = dir.join("SKILL.md");
            let status = install(&dir, &path).map_err(|e| format!("{}: {e}", path.display()))?;
            writeln!(out, "{status} {}", path.display())
        }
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

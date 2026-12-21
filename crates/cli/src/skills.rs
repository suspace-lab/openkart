//! Only the discovery file is installed. The active executable supplies the guide.
use clap::Subcommand;
use std::{
    fs,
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
    Install {
        /// Agent skills directory, e.g. .agents/skills or .claude/skills.
        skills_dir: PathBuf,
    },
}

pub(super) fn execute(action: Action) -> Result<(), String> {
    let mut out = io::stdout().lock();
    match action {
        Action::Get { stub: true } => out.write_all(STUB.as_bytes()),
        Action::Get { stub: false } => {
            write!(out, "# OpenKart {}\n\n{GUIDE}", env!("CARGO_PKG_VERSION"))
        }
        Action::Install { skills_dir } => {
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

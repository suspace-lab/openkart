//! Explicit files only. The planner never creates a directory, lock or temp file.
pub(crate) mod cars;
use super::{documents, Api, ConfigApi, CreateOptions, Failure, ProfileApi, Update};
use crate::profile_use;
use same_file::Handle;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
};

pub(super) const LIMIT: usize = 1024 * 1024;
const CONFIG: &str = "--config";
const PROFILE: &str = "--profile";
const INPUT: &str = "--input";
type Result<T> = std::result::Result<T, Failure>;

fn unsafe_path(field: &'static str) -> Failure {
    Failure::new(
        5,
        "unsafe_target",
        "Expected a safe, distinct regular file",
        Some(field),
    )
}
pub(super) fn conflict() -> Failure {
    Failure::new(
        5,
        "stale_revision",
        "File changed. Read it again before updating",
        Some("--if-revision"),
    )
}
fn busy(field: &'static str) -> Failure {
    Failure::new(5, "busy", "Another writer holds this file", Some(field))
}
fn io_error(field: &'static str) -> impl Fn(io::Error) -> Failure {
    move |e| match e.kind() {
        #[cfg(windows)]
        _ if e.raw_os_error() == Some(33) => busy(field),
        io::ErrorKind::NotFound => Failure::new(
            3,
            "not_found",
            "File or parent directory not found",
            Some(field),
        ),
        io::ErrorKind::AlreadyExists => {
            Failure::new(5, "already_exists", "Target already exists", Some(field))
        }
        _ => Failure::new(6, "io_error", "Cannot access file", Some(field)),
    }
}

fn link(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return true;
        } // reparse point
    }
    md.is_symlink()
}

pub(super) fn check(path: &Path, field: &'static str, write: bool) -> Result<Option<fs::Metadata>> {
    if path.file_name().is_none() || path.to_str().is_none() || (write && !path.is_absolute()) {
        return Err(unsafe_path(field));
    }
    #[cfg(windows)]
    for component in path.components() {
        use std::path::{Component, Prefix};
        match component {
            Component::Prefix(prefix)
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
            {
                return Err(unsafe_path(field))
            }
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let stem = name
                    .split('.')
                    .next()
                    .unwrap()
                    .trim_end()
                    .to_ascii_uppercase();
                if name.contains(':')
                    || name.ends_with([' ', '.'])
                    || matches!(
                        stem.as_str(),
                        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                    )
                    || (stem.starts_with("COM") || stem.starts_with("LPT"))
                        && stem[3..].parse::<u8>().is_ok()
                {
                    return Err(unsafe_path(field));
                }
            }
            _ => {}
        }
    }
    let absolute = std::path::absolute(path).map_err(io_error(field))?;
    for parent in absolute.ancestors().skip(1) {
        let md = fs::symlink_metadata(parent).map_err(io_error(field))?;
        // System aliases on macOS are fixed by the read-only system volume.
        #[cfg(target_os = "macos")]
        if matches!(parent.to_str(), Some("/tmp" | "/var" | "/etc")) {
            continue;
        }
        if link(&md) || !md.is_dir() {
            return Err(unsafe_path(field));
        }
    }
    match fs::symlink_metadata(path) {
        Ok(md) if md.is_file() && !link(&md) => Ok(Some(md)),
        Ok(_) => Err(unsafe_path(field)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(field)(e)),
    }
}

fn bounded(reader: impl Read, field: &'static str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error(field))?;
    if bytes.len() > LIMIT {
        return Err(documents::invalid(field));
    }
    Ok(bytes)
}

pub(super) fn open(path: &Path, field: &'static str) -> Result<Handle> {
    check(path, field, false)?.ok_or_else(|| io_error(field)(io::ErrorKind::NotFound.into()))?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A link or FIFO substituted between inspection and open must not
        // redirect the read or leave an unattended agent waiting for a writer.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file =
        Handle::from_file(options.open(path).map_err(io_error(field))?).map_err(io_error(field))?;
    if !file
        .as_file()
        .metadata()
        .map_err(io_error(field))?
        .is_file()
    {
        return Err(unsafe_path(field));
    }
    Ok(file)
}

pub(super) fn input(path: &Path, field: &'static str, target: Option<&Handle>) -> Result<Vec<u8>> {
    let stdin = field == INPUT && path == Path::new("-");
    let file = if stdin {
        if io::stdin().is_terminal() {
            return Err(Failure::new(
                3,
                "interaction_required",
                "Pipe a document to stdin",
                Some(INPUT),
            ));
        }
        Handle::stdin().map_err(io_error(INPUT))?
    } else {
        open(path, field)?
    };
    if target == Some(&file) {
        return Err(unsafe_path(field));
    }
    if stdin {
        bounded(io::stdin().lock(), field)
    } else {
        bounded(file.as_file(), field)
    }
}

pub(super) fn revision(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn read(path: &Path, field: &'static str) -> Result<Value> {
    let bytes = input(path, field, None)?;
    let revision = revision(&bytes);
    if field == PROFILE {
        let garage = cars::Snapshot::open(path)?;
        let profile = garage.resolve(documents::profile(&bytes, PROFILE)?)?;
        Ok(
            json!({"schema":"openkart.profile-read/1","revision":garage.revision(&bytes),"profile":profile}),
        )
    } else {
        Ok(
            json!({"schema":"openkart.config-read/1","revision":revision,"config":documents::config(&bytes,path,false)?}),
        )
    }
}

pub(crate) fn persist(
    path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    if let Some(permissions) = &permissions {
        tmp.as_file().set_permissions(permissions.clone())?;
    }
    tmp.as_file().sync_all()?;
    if permissions.is_some() {
        #[cfg(not(windows))]
        tmp.persist(path)?;
        #[cfg(windows)]
        {
            // The target must stay open and locked through replacement. Unlike
            // tempfile's MoveFileExW, std retries with FileRenameInfoEx when
            // the open destination denies replacement. Clear the temporary
            // attribute first and clean up the staging file on failure.
            let (_file, staged) = tmp.keep()?;
            if let Err(error) = fs::rename(&staged, path) {
                let _ = fs::remove_file(staged);
                return Err(error);
            }
        }
    } else {
        tmp.persist_noclobber(path)?;
    }
    Ok(())
}

struct FileChange<'a> {
    path: &'a Path,
    field: &'static str,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
    changes: Vec<Value>,
}

impl FileChange<'_> {
    fn finish(self, dry_run: bool) -> Result<Value> {
        self.commit(dry_run, || Ok(()))
    }
    fn commit(self, dry_run: bool, before_write: impl FnOnce() -> Result<()>) -> Result<Value> {
        let Self {
            path,
            field,
            before,
            after,
            changes,
        } = self;
        if after.len() > LIMIT {
            return Err(documents::invalid(INPUT));
        }
        let changed = before.as_deref() != Some(after.as_slice());
        let committed = changed && !dry_run;
        if !dry_run {
            if let Some(old) = &before {
                // Re-open under an exclusive lock even on a no-op. A previous
                // writer may have atomically replaced the inode we planned on.
                let locked = open(path, field)?;
                locked.as_file().try_lock().map_err(|err| match err {
                    fs::TryLockError::WouldBlock => busy(field),
                    fs::TryLockError::Error(e) => io_error(field)(e),
                })?;
                let md = check(path, field, true)?.ok_or_else(conflict)?;
                if locked != Handle::from_path(path).map_err(io_error(field))? {
                    return Err(conflict());
                }
                if bounded(locked.as_file(), field)? != *old {
                    return Err(conflict());
                }
                before_write()?;
                if changed {
                    persist(path, &after, Some(md.permissions())).map_err(io_error(field))?;
                }
            } else {
                before_write()?;
                persist(path, &after, None).map_err(io_error(field))?;
            }
        }
        Ok(
            json!({"schema":"openkart.file-change/1","target":path,"revision":before.as_deref().map(revision),
            "resultRevision":revision(&after),"changes":changes,"validation":"offline",
            "changed":changed,"committed":committed}),
        )
    }
}

fn create(path: PathBuf, field: &'static str, options: CreateOptions) -> Result<Value> {
    if check(&path, field, true)?.is_some() {
        let target = open(&path, field)?;
        if options.input == Path::new("-") {
            if Handle::stdin().is_ok_and(|h| h == target) {
                return Err(unsafe_path(INPUT));
            }
        } else if open(&options.input, INPUT)? == target {
            return Err(unsafe_path(INPUT));
        }
        return Err(io_error(field)(io::ErrorKind::AlreadyExists.into()));
    }
    let bytes = input(&options.input, INPUT, None)?;
    let (after, value) = if field == PROFILE {
        let p = documents::profile(&bytes, INPUT)?;
        return cars::create(&path, &p, options.dry_run);
    } else {
        let value = documents::config(&bytes, &path, true)?;
        let yaml = serde_yaml::to_string(&value).map_err(|_| documents::invalid(INPUT))?;
        (yaml.into_bytes(), value)
    };
    FileChange {
        path: &path,
        field,
        before: None,
        after,
        changes: vec![json!({"path":"","before":null,"after":value})],
    }
    .finish(options.dry_run)
}

// Progress owns only the player file. Preserve any inline legacy build until
// the menu or an actual vehicle edit migrates it.
pub(crate) fn update_progress<T>(
    path: &Path,
    change: impl FnOnce(&mut crate::Profile) -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let before = input(&path, PROFILE, None).map_err(|e| e.message)?;
    let mut player = documents::profile(&before, PROFILE).map_err(|e| e.message)?;
    let result = change(&mut player)?;
    FileChange {
        path: &path,
        field: PROFILE,
        before: Some(before),
        after: player.bytes(),
        changes: vec![],
    }
    .finish(false)
    .map_err(|e| e.message)?;
    Ok(result)
}

pub(crate) fn migrate_player<T>(
    path: &Path,
    change: impl FnOnce(&mut crate::Profile) -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let before = input(&path, PROFILE, None).map_err(|e| e.message)?;
    let garage = cars::Snapshot::open(&path).map_err(|e| e.message)?;
    let mut profile = garage
        .resolve(documents::profile(&before, PROFILE).map_err(|e| e.message)?)
        .map_err(|e| e.message)?;
    let result = change(&mut profile)?;
    garage
        .save(&path, Some(before), &profile, vec![], false)
        .map_err(|e| e.message)?;
    Ok(result)
}

pub(super) enum Edit {
    Settings(PathBuf),
    SettingsInline(Vec<u8>),
    Patch(PathBuf),
    SetProfile(Option<PathBuf>),
}

pub(super) fn update(path: PathBuf, edit: Edit, options: Update) -> Result<Value> {
    let field = match edit {
        Edit::Patch(_) => PROFILE,
        Edit::SettingsInline(_) | Edit::Settings(_) | Edit::SetProfile(_) => CONFIG,
    };
    if !path.is_absolute() {
        return Err(unsafe_path(field));
    }
    let target = open(&path, field)?;
    let before = bounded(target.as_file(), field)?;
    let garage = if field == PROFILE {
        Some(cars::Snapshot::open(&path)?)
    } else {
        None
    };
    let rev = garage
        .as_ref()
        .map_or_else(|| revision(&before), |g| g.revision(&before));
    if options.if_revision.is_some_and(|r| r != rev) {
        return Err(conflict());
    }
    let (after, changes) = match edit {
        Edit::Settings(source) => super::settings::apply(
            &before,
            &input(&source, INPUT, Some(&target))?,
            &path,
            INPUT,
        )?,
        Edit::SettingsInline(bytes) => super::settings::apply(&before, &bytes, &path, "--set")?,
        Edit::Patch(source) => {
            let mut garage = garage.unwrap();
            let original = garage.resolve(documents::profile(&before, PROFILE)?)?;
            let bytes = input(&source, INPUT, Some(&target))?;
            let (new, changes) = documents::replay(original, &bytes, &mut garage)?;
            drop(target);
            return garage.save(&path, Some(before), &new, changes, options.dry_run);
        }
        Edit::SetProfile(profile) => {
            let reference = profile
                .map(|file| {
                    let player =
                        documents::profile(&input(&file, PROFILE, Some(&target))?, PROFILE)?;
                    cars::Snapshot::open(&file)?.resolve(player)?;
                    std::path::absolute(file).map_err(io_error(PROFILE))
                })
                .transpose()?;
            let text = std::str::from_utf8(&before).map_err(|_| documents::invalid(CONFIG))?;
            let after = profile_use::patch(text, reference.as_deref().and_then(Path::to_str))
                .map_err(|_| {
                    Failure::new(
                        4,
                        "invalid_document",
                        "Edit the top-level profile key manually",
                        Some(CONFIG),
                    )
                })?;
            let old = documents::config(&before, &path, false)?;
            let changes = if text == after {
                vec![]
            } else {
                vec![json!({"path":"profile","before":old["profile"],"after":reference})]
            };
            (after.into_bytes(), changes)
        }
    };
    drop(target);
    FileChange {
        path: &path,
        field,
        before: Some(before),
        after,
        changes,
    }
    .finish(options.dry_run)
}

pub(super) fn execute(command: Api) -> Result<Value> {
    match command {
        Api::Race { command } => super::race::execute(command),
        Api::Share { command } => super::race::share(command),
        Api::Render { command } => super::render::execute(command),
        Api::Replay { command } => super::replay::execute(command),
        Api::Catalog { command } => super::catalog::execute(command),
        Api::Tune { command } => super::garage::execute(command),
        Api::Config { command } => match command {
            ConfigApi::Patch {
                config_path,
                input,
                options,
            } => update(config_path, Edit::Settings(input), options),
            ConfigApi::Read { config_path } => read(&config_path, CONFIG),
            ConfigApi::Create {
                config_path,
                options,
            } => create(config_path, CONFIG, options),
            ConfigApi::SetProfile {
                config_path,
                profile,
                options,
                ..
            } => update(config_path, Edit::SetProfile(profile), options),
        },
        Api::Profile { command } => match command {
            ProfileApi::Read { source } => read(&source.resolve()?, PROFILE),
            ProfileApi::Create { profile, options } => create(profile, PROFILE, options),
            ProfileApi::Patch {
                profile,
                input,
                options,
            } => update(profile, Edit::Patch(input), options),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_succeeds_while_the_original_is_locked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player");
        fs::write(&path, b"before").unwrap();
        let original = fs::File::open(&path).unwrap();
        original.try_lock().unwrap();
        persist(
            &path,
            b"after",
            Some(original.metadata().unwrap().permissions()),
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"after");
        assert_eq!(bounded(&original, PROFILE).unwrap(), b"before");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn reread_under_lock_rejects_an_intervening_edit_even_for_a_noop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player");
        let original = br#"{"format":"openkart.profile/1"}"#;
        let plan = FileChange {
            path: &path,
            field: PROFILE,
            before: Some(original.to_vec()),
            after: original.to_vec(),
            changes: vec![],
        };
        let edited = [original.as_slice(), b"\n"].concat();
        fs::write(&path, &edited).unwrap();
        assert_eq!(plan.finish(false).unwrap_err().code, "stale_revision");
        assert_eq!(fs::read(path).unwrap(), edited);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

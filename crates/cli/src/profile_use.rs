//! Surgical editing for a plain top-level YAML profile key.
use crate::{config::ConfigFile, Profile};
use serde_yaml::{Mapping, Value};
use std::{fs, io::Write, path::Path};

const MANUAL: &str = "Cannot safely edit this YAML. Edit the top-level profile key manually.";

pub(super) fn select(config: &Path, profile: Option<&Path>, preview: bool) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(config).map_err(|e| format!("{}: {e}", config.display()))?;
    if !metadata.is_file() {
        return Err(format!("{}: {MANUAL}", config.display()));
    }
    let path = profile
        .map(|path| {
            if !fs::metadata(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .is_file()
            {
                return Err("expected a regular profile file".into());
            }
            Profile::load(path)?;
            std::path::absolute(path).map_err(|e| e.to_string())
        })
        .transpose()?;
    let target = path
        .as_ref()
        .map(|p| p.to_str().ok_or("profile path must be UTF-8"))
        .transpose()?;
    let before = fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let after = patch(&before, target).map_err(|_| format!("{}: {MANUAL}", config.display()))?;
    let action = if before == after {
        "Unchanged"
    } else if preview {
        "Would update"
    } else {
        commit(config, &before, &after).map_err(|e| format!("{}: {e}", config.display()))?;
        "Updated"
    };
    println!(
        "{action} {} profile -> {}",
        config.display(),
        target.unwrap_or("(clear)")
    );
    Ok(())
}

// Serialize cooperating writers, then check the exact bytes observed during planning.
fn commit(path: &Path, before: &str, after: &str) -> std::io::Result<()> {
    replace(path, before.as_bytes(), after.as_bytes())
}

// Lock the existing file itself. A writer that opened an old inode before an
// atomic rename must verify that its locked handle still names the target.
// The OS releases the lock on process exit, including abnormal termination.
pub(super) fn lock(path: &Path) -> std::io::Result<same_file::Handle> {
    use std::fs::TryLockError;
    use std::io::{Error, ErrorKind};
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(Error::other("expected a regular file"));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    file.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => Error::new(
            ErrorKind::WouldBlock,
            "busy: another writer holds this file",
        ),
        TryLockError::Error(e) => e,
    })?;
    let handle = same_file::Handle::from_file(file)?;
    if handle != same_file::Handle::from_path(path)? {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "stale_revision: file replaced",
        ));
    }
    Ok(handle)
}

pub(super) fn replace(path: &Path, before: &[u8], after: &[u8]) -> std::io::Result<()> {
    use std::io::Read;
    let locked = lock(path)?;
    let mut current = Vec::new();
    locked.as_file().read_to_end(&mut current)?;
    if current != before {
        return Err(std::io::Error::other(
            "stale_revision: file changed, review it and retry",
        ));
    }
    if before != after {
        persist(
            path,
            after,
            Some(locked.as_file().metadata()?.permissions()),
        )?;
    }
    Ok(())
}

pub(super) fn persist(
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
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)?;
    }
    Ok(())
}

// Find a trailing comment only if the preceding scalar parses independently
// to exactly the value in the complete document (including quoted '#').
fn suffix<'a>(line: &'a str, original: &Value) -> Result<&'a str, ()> {
    let tail = line.strip_prefix("profile:").ok_or(())?;
    if tail.trim_start().starts_with(['|', '>', '!', '&', '*']) {
        return Err(());
    }
    for end in tail.match_indices('#').map(|(i, _)| i).chain([tail.len()]) {
        if end < tail.len() && !tail[..end].ends_with(char::is_whitespace) {
            continue;
        }
        let raw = tail[..end].trim_end();
        if serde_yaml::from_str::<Value>(raw).as_ref().ok() == Some(original) {
            return Ok(&tail[raw.len()..]);
        }
    }
    Err(())
}

pub(super) fn patch(before: &str, target: Option<&str>) -> Result<String, ()> {
    let parse = |text: &str| {
        serde_yaml::from_str::<ConfigFile>(text).map_err(|_| ())?;
        serde_yaml::from_str::<Mapping>(text).map_err(|_| ())
    };
    let mut expected = parse(before)?;
    let old = expected.remove("profile");
    if let Some(value) = target {
        expected.insert("profile".into(), value.into());
    }
    let value = target.map(|v| serde_json::to_string(v).unwrap());
    let mut out = String::new();
    let mut found = false;
    for raw in before.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let newline = &raw[line.len()..];
        let text = line.trim_start();
        if text.starts_with('#') || text.is_empty() {
            out.push_str(raw);
            continue;
        }
        // Refuse directives, document markers, aliases and merges. Never
        // serialize the whole mapping back through serde_yaml.
        if ["---", "...", "%", "<<:"]
            .iter()
            .any(|s| text.starts_with(s))
            || (!line.starts_with("profile:")
                && text
                    .split(|c: char| c.is_whitespace() || matches!(c, '[' | '{' | ','))
                    .any(|w| w.starts_with(['&', '*']) || w.starts_with("<<:")))
        {
            return Err(());
        }
        if line.starts_with("profile:") {
            if found {
                return Err(());
            }
            found = true;
            let old = old.as_ref().ok_or(())?;
            let comment = suffix(line, old)?;
            if let Some(value) = &value {
                if target == old.as_str() {
                    out.push_str(raw);
                    continue;
                }
                out.push_str("profile: ");
                out.push_str(value);
            } else if expected.is_empty() {
                out.push_str("{}");
            } else if comment.is_empty() {
                continue;
            }
            out.push_str(comment);
            out.push_str(newline);
        } else if let Some(rest) = line.strip_prefix("{}") {
            if !rest.trim().is_empty() && !rest.trim_start().starts_with('#') {
                return Err(());
            }
            if let Some(value) = &value {
                found = true;
                out.push_str("profile: ");
                out.push_str(value);
                out.push_str(rest);
                out.push_str(newline);
            } else {
                out.push_str(raw)
            }
        } else {
            if text.starts_with('{') && text == line {
                return Err(());
            }
            out.push_str(raw);
        }
    }
    if !found {
        if old.is_some() {
            return Err(());
        }
        if let Some(value) = value {
            let newline = if before.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            if !out.ends_with('\n') {
                out.push_str(newline)
            }
            out.push_str("profile: ");
            out.push_str(&value);
            if before.ends_with('\n') {
                out.push_str(newline)
            }
        }
    }
    if parse(&out)? != expected {
        return Err(());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_stale_writers_and_leaves_no_lock() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.yaml");
        fs::write(&p, "client: other").unwrap();
        commit(&p, "client: old", "client: changed").unwrap_err();
        assert_eq!(fs::read_to_string(&p).unwrap(), "client: other");
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn busy_config_never_overwrites_another_writers_lock() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("file.yaml");
        let lock = d.path().join("file.yaml.profile.lock");
        fs::write(&p, "client: sample").unwrap();
        fs::write(&lock, "busy").unwrap();
        let _owner = super::lock(&p).unwrap();
        commit(&p, "client: sample", "client: other").unwrap_err();
        drop(_owner);
        assert_eq!(fs::read_to_string(&lock).unwrap(), "busy");
        assert_eq!(fs::read_to_string(&p).unwrap(), "client: sample");
    }

    #[test]
    fn roundtrip_preserves_comments_and_newlines() {
        let before = "# hi\r\nprofile: 'old # file'  # keep\r\nclient: sample";
        let changed = patch(before, Some("new # file")).unwrap();
        assert_eq!(
            changed,
            "# hi\r\nprofile: \"new # file\"  # keep\r\nclient: sample"
        );
        assert_eq!(
            patch(&changed, None).unwrap(),
            "# hi\r\n  # keep\r\nclient: sample"
        );
        let clear = patch("profile: only\n", None).unwrap();
        assert_eq!(patch(&clear, Some("next")).unwrap(), "profile: \"next\"\n");
        assert_eq!(
            patch("client: sample", Some("file")).unwrap(),
            "client: sample\nprofile: \"file\""
        );
    }
}

use super::*;
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

#[derive(Debug, PartialEq, Eq, Clone)]
struct Stamp {
    len: u64,
    device: u64,
    inode: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // Stat field widths vary across Unix targets.
fn from_stat(m: &rustix::fs::Stat) -> Result<Stamp> {
    use rustix::fs::FileType;
    check(
        FileType::from_raw_mode(m.st_mode) == FileType::RegularFile,
        BAD_PATH,
        "Expected regular file",
    )?;
    Ok(Stamp {
        len: m.st_size as u64,
        device: m.st_dev as u64,
        inode: m.st_ino as u64,
        modified: (m.st_mtime as i64, m.st_mtime_nsec as i64),
        changed: (m.st_ctime as i64, m.st_ctime_nsec as i64),
    })
}
#[cfg(unix)]
fn stamp(file: &File) -> Result<Stamp> {
    from_stat(&rustix::fs::fstat(file).map_err(|_| err("io_error", "Cannot read attributes"))?)
}
#[cfg(not(unix))]
fn stamp(_: &File) -> Result<Stamp> {
    unreachable!()
}
type Files = BTreeMap<String, Stamp>;

#[cfg(unix)]
mod local {
    use super::*;
    use rustix::fs::{openat, statat, AtFlags, Dir, FileType, Mode, OFlags, CWD};
    fn io(_: rustix::io::Errno) -> Error {
        err("io_error", "Cannot inspect directory")
    }
    fn flags() -> OFlags {
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK
    }
    pub fn root(p: &Path) -> Result<File> {
        openat(CWD, p, flags() | OFlags::DIRECTORY, Mode::empty())
            .map(File::from)
            .map_err(|e| {
                err(
                    match e {
                        rustix::io::Errno::NOENT => "not_found",
                        rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => BAD_PATH,
                        _ => "io_error",
                    },
                    "Cannot open content directory",
                )
            })
    }
    pub fn packed(dir: &File) -> Result<bool> {
        match statat(dir, storage::MANIFEST, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => Ok(true),
            Err(rustix::io::Errno::NOENT) => Ok(false),
            Err(e) => Err(io(e)),
        }
    }
    pub fn child(dir: &File, name: &str, folder: bool) -> Result<File> {
        let mode = if folder {
            OFlags::DIRECTORY
        } else {
            OFlags::empty()
        };
        openat(dir, name, flags() | mode, Mode::empty())
            .map(File::from)
            .map_err(|_| err(BAD_PATH, "Cannot safely open entry"))
    }
    pub fn scan(dir: &File, prefix: &str, files: &mut Files, packed: bool) -> Result<()> {
        for item in Dir::read_from(dir).map_err(io)? {
            let entry = item.map_err(io)?;
            let name = entry
                .file_name()
                .to_str()
                .map_err(|_| err(BAD_PATH, "Non-ASCII entry"))?;
            if matches!(name, "." | "..") {
                continue;
            }
            let path = format!("{prefix}{name}");
            document::path(&path).map_err(|e| e.at(&path))?;
            check(
                packed || !matches!(path.as_str(), "aaa.pk" | "manifest.okrm"),
                DOC,
                "Conflicting content marker",
            )
            .map_err(|e| e.at(&path))?;
            let info = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io)?;
            let kind = FileType::from_raw_mode(info.st_mode);
            if packed {
                check(
                    match kind {
                        FileType::Directory => path == "packlets",
                        FileType::RegularFile => path == "manifest.okrm" || prefix == "packlets/",
                        _ => false,
                    },
                    "invalid_archive",
                    "Unexpected packed tree entry",
                )?;
            }
            match kind {
                FileType::Directory => {
                    scan(&child(dir, name, true)?, &format!("{path}/"), files, packed)?
                }
                FileType::RegularFile => {
                    check(
                        files.len() < if packed { 20001 } else { 16384 },
                        LIMIT,
                        "Too many files",
                    )?;
                    let s = from_stat(&info).map_err(|e| e.at(&path))?;
                    files.insert(path, s);
                }
                _ => return Err(err(BAD_PATH, "Link or special file").at(&path)),
            }
        }
        Ok(())
    }
}
// Fail closed where no handle-relative no-follow implementation is available.
#[cfg(not(unix))]
mod local {
    use super::*;
    pub fn root(_: &Path) -> Result<File> {
        Err(err("unsupported_feature", "No secure directory backend"))
    }
    pub fn packed(_: &File) -> Result<bool> {
        unreachable!()
    }
    pub fn child(_: &File, _: &str, _: bool) -> Result<File> {
        unreachable!()
    }
    pub fn scan(_: &File, _: &str, _: &mut Files, _: bool) -> Result<()> {
        unreachable!()
    }
}

pub struct LooseSource {
    root: File,
    files: Files,
    packed: bool,
}
impl LooseSource {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::scan(root.as_ref(), false)
    }
    pub(crate) fn scan(root: &Path, packed: bool) -> Result<Self> {
        Self::inventory(local::root(root)?, packed)
    }
    pub(crate) fn detect(root: &Path) -> Result<(Self, bool)> {
        let dir = local::root(root)?;
        let packed = local::packed(&dir)?;
        Ok((Self::inventory(dir, packed)?, packed))
    }
    fn inventory(root: File, packed: bool) -> Result<Self> {
        let mut files = Files::new();
        local::scan(&root, "", &mut files, packed)?;
        if packed {
            return Ok(Self {
                root,
                files,
                packed,
            });
        }
        check(
            files.contains_key("meta/package.json"),
            DOC,
            "Missing loose package marker",
        )?;
        limits(files.iter().map(|(p, s)| (p.as_str(), s.len)))?;
        Ok(Self {
            root,
            files,
            packed,
        })
    }
}
pub(crate) fn limits<'a>(rows: impl Iterator<Item = (&'a str, u64)>) -> Result<()> {
    let mut total = 0;
    let mut json = 0;
    for (path, len) in rows {
        let max = match path.rsplit('.').next() {
            Some("json") => 16,
            Some("png") => 32,
            Some("wav") => 64,
            _ => 256,
        };
        check(len > 0 && len <= max * MIB, LIMIT, "File too large").map_err(|e| e.at(path))?;
        total += len;
        if path.ends_with(".json") {
            json += len;
        }
        check(
            total <= 4096 * MIB && json <= 64 * MIB,
            LIMIT,
            "Collection too large",
        )?;
    }
    Ok(())
}
impl LooseSource {
    pub(crate) fn paths(&self) -> impl Iterator<Item = &String> {
        self.files.keys()
    }
    pub(crate) fn unchanged(&self) -> Result<()> {
        let mut current = Files::new();
        local::scan(&self.root, "", &mut current, self.packed)?;
        check(
            current == self.files,
            "stale_revision",
            "Content changed during validation",
        )
    }
    fn file(&self, path: &str) -> Result<File> {
        let mut dir = None;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            dir = Some(local::child(
                dir.as_ref().unwrap_or(&self.root),
                part,
                parts.peek().is_some(),
            )?);
        }
        Ok(dir.unwrap())
    }
    pub(crate) fn read(&self, path: &str, max: u64) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.copy(path, max, &mut bytes)?;
        Ok(bytes)
    }
    pub(crate) fn hash(&self, path: &str) -> Result<FileRow> {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        let length = self.copy(path, 256 * MIB, &mut h)?;
        Ok(FileRow {
            length,
            sha256: h.finalize().into(),
        })
    }
    fn copy(&self, path: &str, max: u64, out: &mut impl std::io::Write) -> Result<u64> {
        document::path(path)?;
        let expected = self
            .files
            .get(path)
            .ok_or_else(|| err("missing_asset", "Missing declared file").at(path))?;
        check(expected.len <= max, LIMIT, "File exceeds role limit").map_err(|e| e.at(path))?;
        let file = self.file(path)?;
        let verify = |f: &File| {
            check(
                stamp(f)? == *expected,
                "stale_revision",
                "File replaced or modified",
            )
            .map_err(|e| e.at(path))
        };
        verify(&file)?;
        let length = std::io::copy(&mut (&file).take(expected.len + 1), out)
            .map_err(|_| err("io_error", "Cannot read asset").at(path))?;
        verify(&file)?;
        verify(&self.file(path)?)?;
        check(
            length == expected.len,
            "stale_revision",
            "File length changed",
        )?;
        Ok(length)
    }
}

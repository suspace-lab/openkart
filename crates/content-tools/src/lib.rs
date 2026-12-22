//! Offline deterministic packer. Only a fully verified staging tree is published.
#![forbid(unsafe_code)]
use openkart_archive::vfs::{
    crc32c,
    manifest::{Blob, Manifest, Packlet, Tables, ONLINE_OBJECT, PROJECT_BLOB_LIMIT},
    pack::{self, Input},
    sha256,
};
use openkart_content::{
    storage::*, Collection, Error, LooseSource, PackedSource, Result, Validation,
};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

fn error(code: &'static str, message: &str) -> Error {
    Error {
        code,
        field: String::new(),
        message: message.into(),
    }
}
fn io(e: io::Error) -> Error {
    if e.kind() == io::ErrorKind::AlreadyExists {
        error("already_exists", "Destination already exists")
    } else {
        error("io_error", "Content staging I/O failed")
    }
}
fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create_new(path).map_err(io)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(io)
}
pub fn inspect(root: impl AsRef<Path>) -> Result<Collection> {
    PackedSource::open(root)?.discover()
}
pub fn verify(root: impl AsRef<Path>) -> Result<Validation> {
    inspect(root)?.validate()
}

fn capture(source: &Collection, validated: &Validation, spool: &Path) -> Result<Index> {
    let mut files = vec![];
    for (path, file) in &validated.files {
        let bytes = source.read(path, file.length)?;
        if sha256(&bytes) != file.sha256 {
            return Err(error("stale_revision", "Source changed after validation"));
        }
        let mut parts = vec![];
        for data in bytes.chunks(CHUNK) {
            let hash = hex(&sha256(data));
            let dest = spool.join(&hash);
            if dest.try_exists().map_err(io)? {
                if fs::read(dest).map_err(io)? != data {
                    return Err(error("digest_mismatch", "Chunk hash collision"));
                }
            } else {
                fs::write(dest, data).map_err(io)?
            }
            parts.push(hash);
        }
        files.push(Row {
            length: file.length,
            parts,
            path: path.clone(),
            sha256: hex(&file.sha256),
        });
    }
    Ok(Index {
        files,
        schema: "openkart.files/1".into(),
    })
}

struct Builder<'a> {
    root: &'a Path,
    packs: Vec<Packlet>,
    blobs: Vec<Blob>,
    bindings: BTreeMap<String, u32>,
}
impl Builder<'_> {
    fn append(&mut self, stage: u8, domain: u8, inputs: &[Input], raw: &[u8]) -> Result<()> {
        let (mut wire, entries) = pack::build(inputs, raw, pack::encode_zstd)
            .map_err(|_| error("invalid_archive", "Pack encoding failed"))?;
        if wire.len() > PROJECT_BLOB_LIMIT {
            if inputs.len() == 1 {
                if inputs[0].codec == pack::STORE {
                    return Err(error("limit", "Oversize packlet"));
                }
                return self.append(
                    stage,
                    domain,
                    &[Input {
                        codec: pack::STORE,
                        raw_len: inputs[0].raw_len,
                    }],
                    raw,
                );
            }
            let (left, right) = inputs.split_at(inputs.len() / 2);
            let (a, b) = raw.split_at(left.iter().map(|i| i.raw_len as usize).sum());
            self.append(stage, domain, left, a)?;
            return self.append(stage, domain, right, b);
        }
        wire[..4].copy_from_slice(b"OKPK");
        let digest = sha256(&wire);
        save(&self.root.join(filename(&digest)), &wire)?;
        let mut offset = 0;
        for (i, e) in entries.iter().enumerate() {
            let end = offset + e.raw_len as usize;
            let key = if stage == 0 {
                INDEX.to_owned()
            } else {
                format!("parts/{}", hex(&e.sha256))
            };
            self.bindings.insert(key, self.blobs.len() as u32);
            self.blobs.push(Blob {
                packlet_id: self.packs.len() as u32,
                entry_index: i as u16,
                codec: e.codec,
                media: 0,
                wire_offset: e.offset,
                wire_stored_len: e.stored_len,
                raw_len: e.raw_len,
                crc32c: crc32c(&raw[offset..end]),
                sha256: e.sha256,
            });
            offset = end;
        }
        self.packs.push(Packlet {
            content_merkle_root: pack::merkle_root(entries.iter().map(|e| e.sha256)),
            wire_sha256: digest,
            wire_len: wire.len() as u32,
            volume_offset: 0,
            volume: ONLINE_OBJECT,
            era_mask: 0,
            domain,
            stage,
            local_only: false,
        });
        Ok(())
    }
    fn finish(self) -> Result<()> {
        let mut tables = Tables {
            project: true,
            packlets: self.packs,
            blobs: self.blobs,
            paths: vec![],
            views: Default::default(),
        };
        for (path, id) in self.bindings {
            tables.views[0].push([tables.paths.len() as u32, id]);
            tables.paths.push(path);
        }
        let mut bytes = Manifest::from_tables(tables)
            .and_then(|m| m.encode())
            .map_err(|_| error("invalid_archive", "Manifest encoding failed"))?;
        bytes[..6].copy_from_slice(b"OKRM\x01\0");
        save(&self.root.join(MANIFEST), &bytes)
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn publish(stage: &Path, out: &Path) -> Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    renameat_with(CWD, stage, CWD, out, RenameFlags::NOREPLACE).map_err(|e| io(e.into()))
}
#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn publish(_: &Path, _: &Path) -> Result<()> {
    Err(error("unsupported_feature", "No atomic no-replace rename"))
}

pub fn pack(root: impl AsRef<Path>, out: impl AsRef<Path>) -> Result<Validation> {
    let root = root.as_ref();
    let out = out.as_ref();
    let unsafe_target = || error("unsafe_target", "Expected fresh output outside the source");
    let parent = out.parent().ok_or_else(unsafe_target)?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    }
    .canonicalize()
    .map_err(io)?;
    let target = parent.join(out.file_name().ok_or_else(unsafe_target)?);
    let input = root.canonicalize().map_err(io)?;
    if target.starts_with(&input) || input.starts_with(&target) {
        return Err(unsafe_target());
    }
    match target.symlink_metadata() {
        Ok(_) => return Err(error("already_exists", "Destination already exists")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(io(e)),
    }
    let source = LooseSource::open(root)?.discover()?;
    let validated = source.validate()?;
    let mut private = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        private.permissions(fs::Permissions::from_mode(0o700));
    }
    let spool = private.tempdir_in(&parent).map_err(io)?;
    let index = capture(&source, &validated, spool.path())?;
    let bytes = index.encode()?;
    if spool
        .path()
        .join(hex(&sha256(&bytes)))
        .try_exists()
        .map_err(io)?
    {
        return Err(error("digest_mismatch", "Index hash collision"));
    }
    let stage = private.tempdir_in(&parent).map_err(io)?;
    let dir = stage.path().join("packlets");
    fs::create_dir(&dir).map_err(io)?;
    let mut builder = Builder {
        root: stage.path(),
        packs: vec![],
        blobs: vec![],
        bindings: BTreeMap::new(),
    };
    builder.append(
        0,
        8,
        &[Input {
            raw_len: bytes.len() as u32,
            codec: pack::STORE,
        }],
        &bytes,
    )?;
    for batch in plan(&index, source.catalog()) {
        let mut raw = vec![];
        let mut inputs = vec![];
        for m in batch.members {
            let data = fs::read(spool.path().join(&m.hash)).map_err(io)?;
            if data.len() != m.len || hex(&sha256(&data)) != m.hash {
                return Err(error("stale_revision", "Spool changed"));
            }
            raw.extend_from_slice(&data);
            inputs.push(Input {
                raw_len: m.len as u32,
                codec: m.codec,
            });
        }
        builder.append(batch.stage, batch.domain, &inputs, &raw)?;
    }
    File::open(dir).and_then(|d| d.sync_all()).map_err(io)?;
    builder.finish()?;
    File::open(stage.path())
        .and_then(|d| d.sync_all())
        .map_err(io)?;
    let mut result = verify(stage.path())?;
    result.verify(&validated.report.package_sha256)?;
    if result.files != validated.files {
        return Err(error("digest_mismatch", "Inventory differs after packing"));
    }
    spool.close().map_err(io)?;
    source.unchanged()?;
    publish(stage.path(), &target)?;
    let _ = stage.keep();
    result.report.operation = "pack";
    Ok(result)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn packed_dependencies_remain_gated() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("packlets")).unwrap();
        let mut builder = Builder {
            root: root.path(),
            packs: vec![],
            blobs: vec![],
            bindings: BTreeMap::new(),
        };
        let raw = serde_json::to_vec(&serde_json::json!({
            "schema":"openkart.package/1","id":"test.pack","version":"1.0.0",
            "name":{"en":"Test"},"author":"Test","license":"MIT",
            "dependencies":[{"id":"other.demo","version":"1.0.0","sha256":"0".repeat(64)}],
            "tracks":["ring"],"karts":[],"characters":[]
        }))
        .unwrap();
        let hash = hex(&sha256(&raw));
        let index = Index {
            schema: "openkart.files/1".into(),
            files: vec![Row {
                length: raw.len() as u64,
                path: "meta/package.json".into(),
                sha256: hash.clone(),
                parts: vec![hash],
            }],
        }
        .encode()
        .unwrap();
        for (stage, codec, data) in [(0, pack::STORE, index), (1, pack::MICRO, raw)] {
            builder
                .append(
                    stage,
                    8,
                    &[Input {
                        raw_len: data.len() as u32,
                        codec,
                    }],
                    &data,
                )
                .unwrap();
        }
        builder.finish().unwrap();
        assert_eq!(verify(root.path()).unwrap_err().code, "unsupported_feature");
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    #[test]
    fn late_empty_destination_survives() {
        let root = tempfile::tempdir().unwrap();
        let staged = root.path().join("staged");
        let dest = root.path().join("dest");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("test"), b"test").unwrap();
        fs::create_dir(&dest).unwrap();
        assert_eq!(publish(&staged, &dest).unwrap_err().code, "already_exists");
        assert!(staged.join("test").exists());
        assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
    }
}

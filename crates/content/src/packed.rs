use super::{storage::*, *};
use openkart_archive::vfs::{
    manifest::{Manifest, ONLINE_OBJECT},
    pack::{self, Pack},
    sha256, Hash,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
};
const BAD: &str = "invalid_archive";
const DIGEST: &str = "digest_mismatch";
fn invalid() -> Error {
    err(BAD, "Invalid content archive structure")
}
fn word(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
}

// Bound every expanding table before adapting the header to the archive project parser.
fn parse(mut b: Vec<u8>) -> Result<Manifest> {
    check(
        b.len() >= 24 && &b[..8] == b"OKRM\x01\0\x01\0",
        BAD,
        "Expected OKRM v1 with one view",
    )?;
    let (packs, n, paths, pool) = (word(&b, 8), word(&b, 12), word(&b, 16), word(&b, 20));
    check(
        packs.max(n).max(paths) <= 20000 && pool <= CHUNK,
        LIMIT,
        "Manifest table exceeds limits",
    )?;
    let start = 24 + 80 * packs + 56 * n;
    let end = start + pool;
    check(
        packs > 0 && n == paths && n >= packs && end + 4 + 8 * n == b.len() && word(&b, end) == n,
        BAD,
        "Invalid manifest counts",
    )?;
    let mut pos = start;
    let mut last = 0;
    for i in 0..n {
        check(
            pos + 4 <= end && word(&b, end + 4 + 8 * i) == i,
            BAD,
            "Invalid path pool or view",
        )?;
        let header = word(&b, pos);
        let prefix = header & 65535;
        let suffix = header >> 16;
        check(
            prefix <= last && prefix + suffix <= 70,
            BAD,
            "Invalid path expansion",
        )?;
        last = prefix + suffix;
        pos += 4 + suffix;
    }
    check(pos == end, BAD, "Invalid path pool length")?;
    b[..6].copy_from_slice(b"WKRM\x02\0");
    let m = Manifest::parse(&b).map_err(|_| invalid())?;
    check(
        m.encode().map_err(|_| invalid())? == b,
        BAD,
        "Noncanonical manifest",
    )?;
    let mut ordinal = 0;
    for (id, p) in m.packlets.iter().enumerate() {
        let members = m.pack_members(id).map_err(|_| invalid())?;
        check(members.len() <= 4096, LIMIT, "Too many pack members")?;
        check(
            p.volume == ONLINE_OBJECT
                && matches!((p.stage, p.domain), (0 | 1, 8) | (2 | 3, 9 | 10))
                && (p.stage == 0) == (id == 0)
                && (id != 0 || members.len() == 1),
            BAD,
            "Invalid pack group",
        )?;
        for &j in members {
            let blob = &m.blobs[j];
            check(
                j == ordinal
                    && blob.media == 0
                    && (1..=CHUNK).contains(&(blob.raw_len as usize))
                    && matches!(blob.codec, pack::STORE | pack::MICRO | pack::ZSTD),
                BAD,
                "Invalid blob",
            )?;
            ordinal += 1;
        }
    }
    check(
        m.entries(0).next() == Some((INDEX, 0)) && m.blobs[0].codec == pack::STORE,
        BAD,
        "Missing singleton index",
    )?;
    Ok(m)
}

enum Buffer {
    Wire(Vec<u8>, Pack),
    Raw(Vec<u8>),
}
impl Buffer {
    fn len(&self) -> usize {
        match self {
            Self::Wire(b, _) | Self::Raw(b) => b.len(),
        }
    }
}
#[derive(Default)]
struct Cache {
    entries: VecDeque<((bool, Hash), Arc<Buffer>)>,
    size: usize,
}
impl Cache {
    fn get(
        &mut self,
        key: (bool, Hash),
        load: impl FnOnce() -> Result<Buffer>,
    ) -> Result<Arc<Buffer>> {
        let value = if let Some(i) = self.entries.iter().position(|e| e.0 == key) {
            self.entries.remove(i).unwrap().1
        } else {
            let value = Arc::new(load()?);
            self.size += value.len();
            while self.size > 64 << 20 {
                self.size -= self.entries.pop_front().unwrap().1.len();
            }
            value
        };
        self.entries.push_back((key, value.clone()));
        Ok(value)
    }
}

pub struct PackedSource {
    pub(crate) disk: LooseSource,
    manifest: Manifest,
    digest: String,
    pub(crate) index: Index,
    parts: BTreeMap<String, usize>,
    cache: Mutex<Cache>,
}
impl PackedSource {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::load(root.as_ref(), None)
    }
    /// Verify a trusted external manifest digest before interpreting any tables.
    pub fn open_pinned(root: impl AsRef<Path>, expected: &str) -> Result<Self> {
        Self::load(root.as_ref(), Some(expected))
    }
    fn load(root: &Path, expected: Option<&str>) -> Result<Self> {
        Self::from_disk(LooseSource::scan(root, true)?, expected)
    }
    pub(crate) fn from_disk(disk: LooseSource, expected: Option<&str>) -> Result<Self> {
        let bytes = disk.read(MANIFEST, CHUNK as u64)?;
        let digest = hex(&sha256(&bytes));
        check(
            expected.is_none_or(|pin| pin == digest),
            DIGEST,
            "Manifest SHA-256 mismatch",
        )
        .map_err(|e| e.at(MANIFEST))?;
        let manifest = parse(bytes).map_err(|e| e.at(MANIFEST))?;
        let mut names = BTreeSet::from([MANIFEST.to_owned()]);
        for p in &manifest.packlets {
            check(
                names.insert(filename(&p.wire_sha256)),
                BAD,
                "Repeated wire hash",
            )?;
        }
        check(
            disk.paths().eq(names.iter()),
            BAD,
            "Missing or unexpected packlet",
        )?;
        let mut cache = Cache::default();
        let data = chunk(&disk, &manifest, &mut cache, 0).map_err(|e| e.at(INDEX))?;
        let Buffer::Raw(bytes) = data.as_ref() else {
            unreachable!()
        };
        let index = Index::parse(bytes).map_err(|e| e.at(INDEX))?;
        let mut parts = BTreeMap::new();
        for (key, id) in manifest.entries(0).skip(1) {
            let hash = hex(&manifest.blobs[id as usize].sha256);
            check(key == format!("parts/{hash}"), BAD, "Part key mismatch")?;
            parts.insert(hash, id as usize);
        }
        let mut used = BTreeSet::new();
        for row in &index.files {
            let mut left = row.length as usize;
            for h in &row.parts {
                let &id = parts.get(h).ok_or_else(invalid)?;
                let len = left.min(CHUNK);
                check(
                    manifest.blobs[id].raw_len as usize == len,
                    BAD,
                    "Wrong part length",
                )?;
                left -= len;
                used.insert(id);
            }
            check(left == 0, BAD, "Incomplete part list")?;
        }
        check(used.len() == parts.len(), BAD, "Orphan part")?;
        Ok(Self {
            disk,
            manifest,
            digest,
            index,
            parts,
            cache: Mutex::new(cache),
        })
    }
    pub fn manifest_sha256(&self) -> &str {
        &self.digest
    }
    pub fn read(&self, path: &str, max: u64) -> Result<Vec<u8>> {
        document::path(path)?;
        let i = self
            .index
            .files
            .binary_search_by(|r| r.path.as_str().cmp(path))
            .map_err(|_| err("missing_asset", "Missing indexed file").at(path))?;
        let r = &self.index.files[i];
        check(r.length <= max, LIMIT, "File exceeds role limit").map_err(|e| e.at(path))?;
        let mut out = Vec::with_capacity(r.length as usize);
        for h in &r.parts {
            let mut cache = self.cache.lock().map_err(|_| invalid())?;
            let data = chunk(&self.disk, &self.manifest, &mut cache, self.parts[h])
                .map_err(|e| e.at(path))?;
            let Buffer::Raw(bytes) = data.as_ref() else {
                unreachable!()
            };
            out.extend_from_slice(bytes);
        }
        check(
            out.len() as u64 == r.length && hex(&sha256(&out)) == r.sha256,
            DIGEST,
            "Logical file SHA-256 mismatch",
        )
        .map_err(|e| e.at(path))?;
        Ok(out)
    }
    pub(crate) fn verify_plan(
        &self,
        c: &Catalog,
        files: &BTreeMap<String, FileRow>,
    ) -> Result<(Option<String>, usize)> {
        check(
            self.index.files.iter().map(|r| &r.path).eq(files.keys()),
            DOC,
            "Undeclared logical file",
        )?;
        let batches = plan(&self.index, c);
        let m = &self.manifest;
        check(
            batches.len() + 1 == m.packlets.len(),
            BAD,
            "Wrong pack count",
        )?;
        for (id, batch) in batches.iter().enumerate() {
            let p = &m.packlets[id + 1];
            let members = m.pack_members(id + 1).map_err(|_| invalid())?;
            check(
                (p.stage, p.domain) == (batch.stage, batch.domain)
                    && members.len() == batch.members.len()
                    && members
                        .iter()
                        .zip(&batch.members)
                        .all(|(&i, x)| self.parts[&x.hash] == i && m.blobs[i].codec == x.codec),
                BAD,
                "Incorrect pack grouping, order or codec",
            )?;
        }
        Ok((Some(self.digest.clone()), m.packlets.len()))
    }
}
fn chunk(disk: &LooseSource, m: &Manifest, cache: &mut Cache, id: usize) -> Result<Arc<Buffer>> {
    let blob = &m.blobs[id];
    let pid = blob.packlet_id as usize;
    let p = &m.packlets[pid];
    let wire = cache.get((true, p.wire_sha256), || {
        let mut b = disk.read(&filename(&p.wire_sha256), 16 * MIB)?;
        check(
            b.len() == p.wire_len as usize
                && b.len() >= 64
                && &b[..6] == b"OKPK\x01\0"
                && word(&b, 8) <= 4096,
            BAD,
            "Invalid OKPK v1 header or size",
        )?;
        check(
            sha256(&b) == p.wire_sha256,
            DIGEST,
            "Packlet wire SHA-256 mismatch",
        )?;
        // Verify wire identity before translating the magic for the shared parser.
        b[..4].copy_from_slice(b"WKPK");
        let pack = Pack::parse(&b, Some(p.content_merkle_root), None).map_err(|_| invalid())?;
        let members = m.pack_members(pid).map_err(|_| invalid())?;
        check(
            pack.entries
                .iter()
                .cloned()
                .eq(members.iter().map(|&i| m.blobs[i].entry())),
            BAD,
            "Pack table disagrees with manifest",
        )?;
        Ok(Buffer::Wire(b, pack))
    })?;
    cache.get((false, blob.sha256), || {
        let Buffer::Wire(b, pack) = wire.as_ref() else {
            unreachable!()
        };
        let bytes = pack
            .read(b, blob.entry_index, Some(blob.crc32c))
            .map_err(|_| err(DIGEST, "Corrupt member or checksum"))?;
        Ok(Buffer::Raw(bytes))
    })
}

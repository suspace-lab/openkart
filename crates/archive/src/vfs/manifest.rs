use super::{localized_paths, pack, put_u16, put_u32, read_u16, read_u32, Hash, ERAS, MAX_BLOB};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

const HEADER: usize = 24;
const PACKLET: usize = 80;
const BLOB: usize = 24;
const SHA: usize = 32;
const MAX_MANIFEST: usize = 64 * 1024 * 1024;
pub const ONLINE_OBJECT: u16 = u16::MAX;
pub const PROJECT_BLOB_LIMIT: usize = 16 * 1024 * 1024;
pub const PROJECT_CATALOG_DOMAIN: u8 = 8;
pub const PROJECT_TRACK_DOMAIN: u8 = 9;
pub const PROJECT_SHARED_DOMAIN: u8 = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Packlet {
    pub content_merkle_root: Hash,
    pub wire_sha256: Hash,
    pub wire_len: u32,
    pub volume_offset: u32,
    pub volume: u16,
    pub era_mask: u8,
    pub domain: u8,
    pub stage: u8,
    pub local_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Blob {
    pub packlet_id: u32,
    pub entry_index: u16,
    pub codec: u8,
    pub media: u8,
    pub wire_offset: u32,
    pub wire_stored_len: u32,
    pub raw_len: u32,
    pub crc32c: u32,
    pub sha256: Hash,
}

impl Blob {
    pub fn entry(&self) -> pack::Entry {
        pack::Entry {
            offset: self.wire_offset,
            stored_len: self.wire_stored_len,
            raw_len: self.raw_len,
            codec: self.codec,
            sha256: self.sha256,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tables {
    #[serde(default)]
    pub project: bool,
    pub packlets: Vec<Packlet>,
    pub blobs: Vec<Blob>,
    pub paths: Vec<String>,
    pub views: [Vec<[u32; 2]>; ERAS.len()],
}

pub struct Manifest {
    pub project: bool,
    pub packlets: Vec<Packlet>,
    pub blobs: Vec<Blob>,
    paths: Vec<String>,
    views: [Vec<[u32; 2]>; ERAS.len()],
    folded: Vec<String>,
    by_prefix: [Vec<usize>; ERAS.len()],
    mounts: [OnceCell<Vec<String>>; ERAS.len()],
    members: Vec<Vec<usize>>,
}

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let bytes = self.0.get(..size).ok_or("WKRM_TRUNCATED")?;
        self.0 = &self.0[size..];
        Ok(bytes)
    }

    fn table(&mut self, count: usize, width: usize) -> Result<impl Iterator<Item = &'a [u8]>> {
        Ok(self
            .take(count.checked_mul(width).ok_or("WKRM_COUNT")?)?
            .chunks_exact(width))
    }
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER || bytes.len() > MAX_MANIFEST || &bytes[..4] != b"WKRM" {
            return Err("WKRM_HEADER".into());
        }
        let (project, view_count) = match (read_u16(bytes, 4), read_u16(bytes, 6) as usize) {
            (1, count) if count == ERAS.len() => (false, ERAS.len()),
            (2, 1) => (true, 1),
            _ => return Err("WKRM_HEADER".into()),
        };
        let pack_count = read_u32(bytes, 8) as usize;
        let blob_count = read_u32(bytes, 12) as usize;
        let path_count = read_u32(bytes, 16) as usize;
        let pool_size = read_u32(bytes, 20) as usize;
        let mut input = Cursor(&bytes[HEADER..]);
        let mut packlets = Vec::new();
        for row in input.table(pack_count, PACKLET)? {
            if row[78..80] != [0; 2] || row[77] > 1 {
                return Err("WKRM_PACKLET".into());
            }
            packlets.push(Packlet {
                content_merkle_root: row[..32].try_into().unwrap(),
                wire_sha256: row[32..64].try_into().unwrap(),
                wire_len: read_u32(row, 64),
                volume_offset: read_u32(row, 68),
                volume: read_u16(row, 72),
                era_mask: row[74],
                domain: row[75],
                stage: row[76],
                local_only: row[77] != 0,
            });
        }
        let rows = input.table(blob_count, BLOB)?;
        let hashes = input.table(blob_count, SHA)?;
        let blobs = rows
            .zip(hashes)
            .map(|(row, hash)| Blob {
                packlet_id: read_u32(row, 0),
                entry_index: read_u16(row, 4),
                codec: row[6],
                media: row[7],
                wire_offset: read_u32(row, 8),
                wire_stored_len: read_u32(row, 12),
                raw_len: read_u32(row, 16),
                crc32c: read_u32(row, 20),
                sha256: hash.try_into().unwrap(),
            })
            .collect();
        let mut pool = Cursor(input.take(pool_size)?);
        if path_count > pool_size / 4 {
            return Err("WKRM_PATH_COUNT".into());
        }
        let mut previous = Vec::new();
        let mut paths = Vec::with_capacity(path_count);
        for _ in 0..path_count {
            let header = pool.take(4)?;
            let prefix = read_u16(header, 0) as usize;
            if prefix > previous.len() {
                return Err("WKRM_PATH_PREFIX".into());
            }
            previous.truncate(prefix);
            previous.extend_from_slice(pool.take(read_u16(header, 2) as usize)?);
            if previous.len() > u16::MAX as usize {
                return Err("WKRM_PATH_LENGTH".into());
            }
            let path = std::str::from_utf8(&previous).map_err(|_| "WKRM_PATH_UTF8")?;
            paths.push(path.to_owned());
        }
        if !pool.0.is_empty() {
            return Err("WKRM_PATH_POOL".into());
        }
        let mut views: [Vec<[u32; 2]>; ERAS.len()] = Default::default();
        for view in &mut views[..view_count] {
            let count = read_u32(input.take(4)?, 0) as usize;
            view.extend(
                input
                    .table(count, 8)?
                    .map(|row| [read_u32(row, 0), read_u32(row, 4)]),
            );
        }
        if !input.0.is_empty() {
            return Err("WKRM_TRAILING_DATA".into());
        }
        Self::from_tables(Tables {
            project,
            packlets,
            blobs,
            paths,
            views,
        })
    }

    pub fn from_tables(tables: Tables) -> Result<Self> {
        let Tables {
            project,
            packlets,
            blobs,
            paths,
            views,
        } = tables;
        if paths.windows(2).any(|pair| pair[0] >= pair[1])
            || paths
                .iter()
                .any(|path| !crate::safe_path(path) || path.contains(':'))
        {
            return Err("WKRM_PATH_ORDER".into());
        }
        if project
            && (paths.is_empty()
                || paths
                    .iter()
                    .any(|path| !path.contains('/') || path.chars().any(char::is_control))
                || views[1..].iter().any(|view| !view.is_empty()))
        {
            return Err("WKRM_PROJECT_SCOPE".into());
        }
        let folded: Vec<_> = paths.iter().map(|path| path.to_lowercase()).collect();
        let mut masks = vec![0u8; blobs.len()];
        let mut used = vec![false; paths.len()];
        let mut by_prefix: [Vec<usize>; ERAS.len()] = Default::default();
        for (era, view) in views.iter().enumerate() {
            if view.windows(2).any(|pair| pair[0][0] >= pair[1][0]) {
                return Err("WKRM_VIEW_ORDER".into());
            }
            for &[path, blob] in view {
                paths.get(path as usize).ok_or("WKRM_PATH_ID")?;
                *masks.get_mut(blob as usize).ok_or("WKRM_BLOB_ID")? |= 1 << era;
                used[path as usize] = true;
            }
            let ordered = &mut by_prefix[era];
            ordered.extend(0..view.len());
            let key = |ordinal: usize| folded[view[ordinal][0] as usize].as_str();
            ordered.sort_unstable_by(|&a, &b| key(a).cmp(key(b)));
            if ordered.windows(2).any(|pair| key(pair[0]) == key(pair[1])) {
                return Err("WKRM_VIEW_DUPLICATE".into());
            }
        }
        if used.contains(&false) {
            return Err("WKRM_UNREFERENCED_PATH".into());
        }
        let mut pack_entries = vec![Vec::new(); packlets.len()];
        let mut digests = HashSet::new();
        for (id, blob) in blobs.iter().enumerate() {
            let packlet = packlets
                .get(blob.packlet_id as usize)
                .ok_or("WKRM_PACKLET_ID")?;
            let range_end = blob
                .wire_offset
                .checked_add(blob.wire_stored_len)
                .ok_or("WKRM_RANGE")?;
            if !pack::supported(blob.codec)
                || blob.raw_len as usize > MAX_BLOB
                || blob.wire_offset < 4096
                || range_end > packlet.wire_len
                || (blob.codec == pack::STORE && blob.raw_len != blob.wire_stored_len)
            {
                return Err("WKRM_BLOB".into());
            }
            let valid_scope = if project {
                masks[id] == 1
                    && packlet.era_mask == 0
                    && blob.raw_len as usize <= PROJECT_BLOB_LIMIT
            } else {
                packlet.era_mask != 0 && masks[id] == packlet.era_mask
            };
            if !valid_scope || !digests.insert(blob.sha256) {
                return Err("WKRM_ERA_CLOSURE".into());
            }
            pack_entries[blob.packlet_id as usize].push(id);
        }
        let mut ranges = HashMap::<u16, Vec<(u32, u32)>>::new();
        for (packlet, entries) in packlets.iter().zip(&mut pack_entries) {
            if entries.is_empty()
                || packlet.wire_len as usize > pack::MAX_PACK
                || (packlet.volume == ONLINE_OBJECT && packlet.volume_offset != 0)
            {
                return Err("WKRM_PACKLET".into());
            }
            if project
                && (packlet.local_only
                    || packlet.wire_len as usize > PROJECT_BLOB_LIMIT
                    || !matches!(
                        packlet.domain,
                        PROJECT_CATALOG_DOMAIN | PROJECT_TRACK_DOMAIN | PROJECT_SHARED_DOMAIN
                    ))
            {
                return Err("WKRM_PROJECT_PACKLET".into());
            }
            entries.sort_unstable_by_key(|&id| blobs[id].entry_index);
            if entries
                .iter()
                .enumerate()
                .any(|(index, &id)| blobs[id].entry_index as usize != index)
                || pack::merkle_root(entries.iter().map(|&id| blobs[id].sha256))
                    != packlet.content_merkle_root
            {
                return Err("WKRM_PACKLET_ENTRIES".into());
            }
            if packlet.volume != ONLINE_OBJECT {
                let end = packlet
                    .volume_offset
                    .checked_add(packlet.wire_len)
                    .ok_or("WKRM_VOLUME")?;
                ranges
                    .entry(packlet.volume)
                    .or_default()
                    .push((packlet.volume_offset, end));
            }
        }
        for ranges in ranges.values_mut() {
            ranges.sort_unstable();
            if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                return Err("WKRM_VOLUME".into());
            }
        }
        Ok(Self {
            project,
            packlets,
            blobs,
            paths,
            views,
            folded,
            by_prefix,
            mounts: Default::default(),
            members: pack_entries,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = vec![0; HEADER];
        bytes[..4].copy_from_slice(b"WKRM");
        let view_count = if self.project { 1 } else { ERAS.len() };
        put_u16(&mut bytes, 4, if self.project { 2 } else { 1 });
        put_u16(&mut bytes, 6, view_count as u16);
        put_u32(&mut bytes, 8, self.packlets.len() as u32);
        put_u32(&mut bytes, 12, self.blobs.len() as u32);
        put_u32(&mut bytes, 16, self.paths.len() as u32);
        for packlet in &self.packlets {
            bytes.extend_from_slice(&packlet.content_merkle_root);
            bytes.extend_from_slice(&packlet.wire_sha256);
            bytes.extend_from_slice(&packlet.wire_len.to_le_bytes());
            bytes.extend_from_slice(&packlet.volume_offset.to_le_bytes());
            bytes.extend_from_slice(&packlet.volume.to_le_bytes());
            bytes.extend_from_slice(&[
                packlet.era_mask,
                packlet.domain,
                packlet.stage,
                u8::from(packlet.local_only),
                0,
                0,
            ]);
        }
        for blob in &self.blobs {
            bytes.extend_from_slice(&blob.packlet_id.to_le_bytes());
            bytes.extend_from_slice(&blob.entry_index.to_le_bytes());
            bytes.extend_from_slice(&[blob.codec, blob.media]);
            for word in [
                blob.wire_offset,
                blob.wire_stored_len,
                blob.raw_len,
                blob.crc32c,
            ] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        for blob in &self.blobs {
            bytes.extend_from_slice(&blob.sha256);
        }
        let pool_start = bytes.len();
        let mut previous = "";
        for path in &self.paths {
            if path.len() > u16::MAX as usize {
                return Err("WKRM_PATH_LENGTH".into());
            }
            let prefix = previous
                .bytes()
                .zip(path.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let suffix = &path.as_bytes()[prefix..];
            bytes.extend_from_slice(&(prefix as u16).to_le_bytes());
            bytes.extend_from_slice(&(suffix.len() as u16).to_le_bytes());
            bytes.extend_from_slice(suffix);
            previous = path;
        }
        let pool_size = (bytes.len() - pool_start) as u32;
        put_u32(&mut bytes, 20, pool_size);
        for view in &self.views[..view_count] {
            bytes.extend_from_slice(&(view.len() as u32).to_le_bytes());
            for &[path, blob] in view {
                bytes.extend_from_slice(&path.to_le_bytes());
                bytes.extend_from_slice(&blob.to_le_bytes());
            }
        }
        if bytes.len() > MAX_MANIFEST {
            return Err("WKRM_SIZE".into());
        }
        Ok(bytes)
    }

    pub fn entries(&self, era: usize) -> impl Iterator<Item = (&str, u32)> {
        self.views[era]
            .iter()
            .map(|&[path, blob]| (self.paths[path as usize].as_str(), blob))
    }

    fn folded_path(&self, era: usize, ordinal: usize) -> &str {
        &self.folded[self.views[era][ordinal][0] as usize]
    }

    fn entry(&self, era: usize, ordinal: usize) -> (&str, u32) {
        let [path, blob] = self.views[era][ordinal];
        (&self.paths[path as usize], blob)
    }

    pub fn prefix_entries(
        &self,
        era: usize,
        prefix: &str,
    ) -> impl Iterator<Item = (&str, u32, usize)> {
        let prefix = prefix.to_lowercase();
        let ordered = &self.by_prefix[era];
        let start = ordered.partition_point(|&ordinal| self.folded_path(era, ordinal) < &prefix);
        let tail = &ordered[start..];
        let count =
            tail.partition_point(|&ordinal| self.folded_path(era, ordinal).starts_with(&prefix));
        tail[..count].iter().map(move |&ordinal| {
            let (path, blob) = self.entry(era, ordinal);
            (path, blob, ordinal)
        })
    }

    pub fn mounts(&self, era: usize) -> (usize, &[String]) {
        let mounts = self.mounts[era].get_or_init(|| {
            let mut seen = HashSet::new();
            let mut mounts = Vec::new();
            for (ordinal, (path, _)) in self.entries(era).enumerate() {
                let names = path.rmatch_indices('/');
                let folded = self.folded_path(era, ordinal);
                for ((end, _), (folded_end, _)) in names.zip(folded.rmatch_indices('/')) {
                    if !seen.insert(&folded[..folded_end]) {
                        break;
                    }
                    mounts.push(path[..end].to_owned());
                }
            }
            mounts
        });
        (self.views[era].len(), mounts)
    }

    fn lookup(&self, era: usize, path: &str) -> Option<usize> {
        let folded = path.to_lowercase();
        let ordered = &self.by_prefix[era];
        ordered
            .binary_search_by(|&ordinal| self.folded_path(era, ordinal).cmp(&folded))
            .ok()
            .map(|index| ordered[index])
    }

    pub fn exact_binding(&self, era: usize, path: &str) -> Option<(u32, usize)> {
        let ordinal = self.lookup(era, path)?;
        let (name, blob) = self.entry(era, ordinal);
        (name == path).then_some((blob, ordinal))
    }

    pub fn pack_members(&self, id: usize) -> Result<&[usize]> {
        self.members
            .get(id)
            .map(Vec::as_slice)
            .ok_or_else(|| "WKRM_PACKLET_ID".into())
    }

    pub fn resolve(&self, era: usize, path: &str, localized: bool) -> Result<(&str, u32)> {
        if !crate::safe_path(path) {
            return Err("VFS_PATH".into());
        }
        let variants = if localized {
            localized_paths(path)
        } else {
            vec![path.into()]
        };
        for candidate in variants {
            if let Some(ordinal) = self.lookup(era, &candidate) {
                return Ok(self.entry(era, ordinal));
            }
        }
        Err("NotFound".into())
    }
}

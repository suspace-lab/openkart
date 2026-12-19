//! Archive command dispatch and state for one resource owner.
use super::*;

#[derive(Default)]
struct Cache {
    by_name: HashMap<String, usize>,
    pending: HashSet<String>,
    disposed: bool,
}
impl Cache {
    pub(super) fn new(names: impl Iterator<Item = String>) -> Self {
        let by_name = names
            .enumerate()
            .map(|(index, name)| (name, index))
            .collect();
        Self {
            by_name,
            ..Self::default()
        }
    }
}
#[derive(Default)]
struct FileIndex {
    exact: HashMap<String, usize>,
    folded: HashMap<String, usize>,
}

struct SavedArchives {
    rho: HashMap<String, usize>,
    rho5: HashMap<String, usize>,
}

impl SavedArchives {
    pub(super) fn names(names: impl Iterator<Item = String>) -> HashMap<String, usize> {
        names
            .enumerate()
            .map(|(index, name)| (name, index))
            .collect()
    }

    pub(super) fn find(&self, kind: &str, name: &str) -> Option<usize> {
        let names = match kind {
            "rho" => &self.rho,
            "rho5" => &self.rho5,
            _ => return None,
        };
        names.get(name).copied()
    }
}

#[derive(Default)]
pub(super) struct Owner {
    pub(super) command: Vec<u8>,
    pub(super) input: Vec<u8>,
    pub(super) output: Vec<u8>,
    pub(super) json: Vec<u8>,
    // Internal command buffers only. Commands/input temporarily leave Owner
    // while dispatch runs; keep their capacities visible to the stats operation.
    pub(super) in_flight_capacities: [usize; 2],
    pub(super) last_capacities: [usize; 3],
    pub(super) max_capacities: [usize; 3],
    pub(super) next: u32,
    pub(super) rho: HashMap<u32, RhoState>,
    pub(super) lookups: HashMap<u32, Lookup>,
    caches: HashMap<u32, Cache>,
    pub(super) hashes: HashMap<u32, Sha256>,
    block_tables: HashMap<u32, RhoBlockTable>,
    file_indexes: HashMap<u32, FileIndex>,
    inflaters: HashMap<u32, InflateState>,
    namespaces: HashMap<u32, HashSet<String>>,
    mount_paths: HashMap<u32, Vec<String>>,
    saved: HashMap<u32, SavedArchives>,
    pub(super) vfs_micro: vfs::pack::MicroCache,
    pub(super) vfs_manifests: HashMap<u32, vfs::manifest::Manifest>,
    pub(super) vfs_recipes: HashMap<u32, (u32, vfs::ingest::Recipe)>,
}
mod descriptor;
mod request;
use descriptor::*;
pub(super) use request::decode;
use request::{CacheRequest, Command, VersionRequest};
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextEncoding {
    encoding: &'static str,
    offset: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RhoReadRange {
    id: u32,
    read: [u64; 2],
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Rho5Offsets {
    file_table: usize,
    header: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Rho5Header {
    file_count: u32,
    file_table_offset: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AllocatedPath {
    collision: bool,
    path: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LegacyFallback {
    fallback: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RhoPlan<'a> {
    block: &'a RhoBlock,
    continuation: Option<&'a RhoBlock>,
    legacy: bool,
    partial: bool,
    ranges: Vec<[u64; 2]>,
}
#[derive(Serialize)]
struct CacheStart {
    key: String,
    start: bool,
}
#[derive(Serialize)]
struct Quota {
    enough: bool,
    free: f64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveStats {
    blocks: usize,
    caches: usize,
    command_capacity_bytes: usize,
    file_indexes: usize,
    hashes: usize,
    inflaters: usize,
    input_capacity_bytes: usize,
    json_capacity_bytes: usize,
    last_command_capacity_bytes: usize,
    last_input_capacity_bytes: usize,
    last_output_capacity_bytes: usize,
    lookups: usize,
    max_command_capacity_bytes: usize,
    max_input_capacity_bytes: usize,
    max_output_capacity_bytes: usize,
    mounts: usize,
    namespaces: usize,
    output_capacity_bytes: usize,
    resident_entries: usize,
    rho: usize,
    saved: usize,
    transient_bytes: usize,
    transient_capacity_bytes: usize,
}
#[derive(Serialize)]
struct ArchivePartition {
    loose: Vec<usize>,
    manifests: Vec<usize>,
    rho: Vec<usize>,
    rho5: Vec<usize>,
}
#[derive(Serialize)]
struct PackMounts<'a> {
    mounts: Vec<PackMount<'a>>,
    region: &'a str,
}

#[derive(Serialize)]
struct MountedEntry {
    canonical: String,
    collision: bool,
    extension: String,
    path: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScheduledSource<'a> {
    expected: &'a Value,
    key: &'a Value,
    mount_path: &'a Value,
    source: usize,
}
#[derive(Serialize)]
struct LibrarySchedule<'a> {
    errors: Vec<String>,
    missing: usize,
    schedule: Vec<ScheduledSource<'a>>,
}
#[derive(Serialize)]
struct Rho5Plan<'a> {
    name: String,
    parts: Vec<PartPlan<'a>>,
}
#[derive(Serialize)]
struct PartPlan<'a> {
    id: u32,
    name: &'a str,
    size: usize,
    source: usize,
}
#[derive(Serialize)]
struct MergedIndex<'a> {
    files: Vec<MergedEntry<'a>>,
    name: &'a Value,
    parts: Vec<MergePart<'a>>,
    region: &'a Value,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveEntrySource<'a> {
    container_id: &'a str,
    entry: usize,
    extension: String,
    index: usize,
    kind: &'static str,
    name: String,
    path: String,
    source_name: &'a str,
}
pub(super) fn dispatch(o: &mut Owner, command: Command<'_>, d: &[u8]) -> Result<Vec<u8>> {
    match command {
        Command::RhoFilesDrop { id } => {
            o.file_indexes.remove(&id);
            encode_reply(())
        }
        Command::RhoFilesFind {
            id,
            path,
            mount,
            folded,
        } => {
            let FileIndex {
                exact,
                folded: insensitive,
            } = o
                .file_indexes
                .get(&id)
                .ok_or_else(|| err("RESOURCE_ARCHIVE_INDEX_DISPOSED"))?;
            let path = if let Some(prefix) = mount {
                path.get(prefix.len() + 1..).unwrap_or("")
            } else {
                path
            };
            encode_reply(if folded {
                insensitive.get(&path.to_lowercase())
            } else {
                exact.get(path)
            })
        }
        Command::SourceLabel { name, kind } => encode_reply(if kind == "rho5" {
            format!("rho5:{}", name.to_lowercase())
        } else if kind == "loose" {
            format!("loose:{}", name.to_lowercase())
        } else {
            name.to_lowercase()
        }),
        Command::SourceProgress { current, total } => encode_reply(current.min(total)),
        Command::Checksum { seed } => encode_reply(checksum(d, seed)),
        Command::Xor { key } => {
            o.output = xor(d, key);
            encode_reply(())
        }
        Command::Words { key } => {
            o.output = words(d, key)?;
            encode_reply(())
        }
        Command::Inflate { limit } => {
            o.output = inflate(d, limit, "RHO_ZLIB")?;
            encode_reply(())
        }
        Command::RhoNameKey { name } => encode_reply(name_key(name)),
        Command::Repeating { key } => {
            o.output = repeating(d, &key)?;
            encode_reply(())
        }
        Command::SafePath {
            path,
            rho5,
            empty,
            filename,
            code,
        } => {
            let allowed = if rho5 {
                safe_path(path)
            } else if empty && path.is_empty() {
                true
            } else {
                safe_part(path)
            };
            if !allowed || filename && path.contains(':') {
                return Err(err(code));
            }
            encode_reply(path)
        }
        Command::RhoExtension { word } => {
            let mut extension = String::new();
            for byte in word.to_le_bytes() {
                if byte == 0 {
                    break;
                }
                if !(32..=126).contains(&byte) {
                    return Err(err("RHO_EXTENSION"));
                }
                extension.push(byte as char);
            }
            encode_reply(extension)
        }
        Command::TextEncoding { loose } => {
            let mut encoding = "utf-8";
            let mut offset = 0;
            if d.starts_with(&[255, 254]) {
                encoding = "utf-16le";
                offset = 2;
            } else if d.starts_with(&[254, 255]) {
                encoding = "utf-16be";
                offset = 2;
            } else if loose {
                let length = d.len().min(128) / 2 * 2;
                let zeros = d[..length].chunks_exact(2).filter(|c| c[1] == 0).count();
                if length >= 8 && zeros > length / 8 {
                    encoding = "utf-16le";
                }
            }
            encode_reply(TextEncoding { encoding, offset })
        }
        Command::ValidateBlock { block, size } => {
            block?.validate(size)?;
            encode_reply(())
        }
        Command::ValidateDecodedBlock { block } => {
            block?.validate_decoded(d)?;
            encode_reply(())
        }
        Command::RhoStart {
            size,
            name,
            key,
            max,
        } => {
            if !(256..=512 * 1024 * 1024).contains(&size) {
                return Err(err("RHO_SIZE"));
            }
            o.next += 1;
            let id = o.next;
            o.rho.insert(
                id,
                RhoState {
                    name: name.into(),
                    size,
                    key: key.unwrap_or_else(|| name_key(name)),
                    max,
                    ..RhoState::default()
                },
            );
            encode_reply(RhoReadRange { id, read: [0, 256] })
        }
        Command::RhoNext { id } => {
            let state = o.rho.get_mut(&id).ok_or_else(|| err("RHO_STATE"))?;
            encode_reply(state.advance(d)?)
        }
        Command::RhoDrop { id } => {
            o.rho.remove(&id);
            encode_reply(())
        }
        Command::RhoBlock { block, key } => {
            o.output = block_decode(d, &block?, key)?;
            encode_reply(())
        }
        Command::RhoBlocksDrop { id } => {
            o.block_tables.remove(&id);
            encode_reply(())
        }
        Command::Rho5Offsets { name, size } => {
            let (h, t) = offsets(name);
            if let Some(size) = size {
                if h as u64 + 9 > size || t as u64 >= size {
                    return Err(err("RHO5_HEADER_RANGE"));
                }
            }
            encode_reply(Rho5Offsets {
                file_table: t,
                header: h,
            })
        }
        Command::Rho5ReadPlan {
            size,
            offset,
            previous,
            error,
            count,
        } => {
            let available = size.saturating_sub(offset);
            let limit = available.min(64 * 1024 * 1024);
            if let Some(previous) = previous {
                let previous = previous as usize;
                if error != "RHO5_TABLE_TRUNCATED" || previous >= limit {
                    return encode_reply(());
                }
                encode_reply(previous.saturating_mul(2).min(limit))
            } else {
                let length = available.min((count * 192 + 1024).max(64 * 1024));
                if length > limit {
                    return Err(err("RHO5_TABLE_SIZE"));
                }
                encode_reply(length)
            }
        }
        Command::SavedFind { id, kind, name } => encode_reply(
            o.saved
                .get(&id)
                .and_then(|saved| saved.find(kind, &name.to_lowercase())),
        ),
        Command::SavedDrop { id } => {
            o.saved.remove(&id);
            encode_reply(())
        }
        Command::Rho5HeaderKey { name, seed } => {
            o.output = rho5_key(name, seed, false);
            encode_reply(())
        }
        Command::Rho5TableKey { name, seed } => {
            o.output = rho5_key(name, seed, true);
            encode_reply(())
        }
        Command::Rho5PayloadKey { md5, seed, path } => {
            o.output = payload_key(&md5, seed, path)?;
            encode_reply(())
        }
        Command::Rho5SeedHash { seed } => {
            let mut hash = 0x811c9dc5u32;
            for c in seed.encode_utf16() {
                hash = (hash ^ c as u32).wrapping_mul(0x1000193);
            }
            encode_reply(hash)
        }
        Command::Rho5Decrypt { key } => {
            o.output = rho5(d, &key)?;
            encode_reply(())
        }
        Command::Rho5Header { region, name } => {
            let region = seed(region)?;
            let decoded = rho5(d, &rho5_key(name, region, false))?;
            if decoded.len() < 9 {
                return Err(err("RHO5_HEADER_RANGE"));
            }
            let check = word(&decoded, 0)?;
            let version = decoded[4];
            let count = word(&decoded, 5)?;
            if version != 2 || count > 100000 {
                return Err(err("RHO5_HEADER"));
            }
            if check != (version as u32).wrapping_add(count) {
                return Err(err("RHO5_HEADER_CHECKSUM"));
            }
            encode_reply(Rho5Header {
                file_count: count,
                file_table_offset: offsets(name).1,
            })
        }
        Command::Rho5Table {
            decoded,
            name,
            region,
            file_count,
            table_offset,
            size,
        } => {
            let decoded = if decoded {
                d.to_vec()
            } else {
                rho5(d, &rho5_key(name, seed(region)?, true))?
            };
            let entries = rho5_table(&decoded, file_count, table_offset, size).map_err(|e| {
                if e == "RHO_TRUNCATED" {
                    "RHO5_TABLE_TRUNCATED".into()
                } else {
                    e
                }
            })?;
            encode_reply(entries)
        }
        Command::Rho5Payload {
            md5,
            seed,
            path,
            pipeline_flags,
            decompressed_size,
        } => {
            let md = md5;
            let key = payload_key(&md, seed, path)?;
            let mut out = d.to_vec();
            let flags = pipeline_flags;
            if flags & 4 != 0 {
                let len = out.len().min(1024);
                let p = rho5(&out[..len], &key)?;
                out[..len].copy_from_slice(&p);
            }
            if flags & 2 != 0 {
                out = rho5(&out, &key)?;
            }
            if flags & 1 != 0 {
                out = inflate(&out, decompressed_size, "RHO5_ZLIB")?;
            }
            if out.len() != decompressed_size {
                return Err(err("RHO5_DECODED_SIZE"));
            }
            let digest = md5::compute(&out);
            if digest.0.as_slice() != md.as_slice() {
                return Err(err("RHO5_MD5"));
            }
            o.output = out;
            encode_reply(())
        }
        Command::Deflate { level } => {
            o.output = deflate(d, level)?;
            encode_reply(())
        }
        Command::InflateStart { limit } => {
            o.next += 1;
            let id = o.next;
            o.inflaters.insert(id, InflateState::new(limit));
            encode_reply(id)
        }
        Command::InflatePush { id, final_chunk } => {
            o.output = o
                .inflaters
                .get_mut(&id)
                .ok_or_else(|| err("RESOURCE_INFLATER_DISPOSED"))?
                .push(d, final_chunk)?;
            encode_reply(())
        }
        Command::InflateDrop { id } => {
            o.inflaters.remove(&id);
            encode_reply(())
        }
        Command::Stats => {
            let command = o.command.capacity() + o.in_flight_capacities[0];
            let input = o.input.capacity() + o.in_flight_capacities[1];
            encode_reply(ArchiveStats {
                blocks: o.block_tables.len(),
                caches: o.caches.len(),
                command_capacity_bytes: command,
                file_indexes: o.file_indexes.len(),
                hashes: o.hashes.len(),
                inflaters: o.inflaters.len(),
                input_capacity_bytes: input,
                json_capacity_bytes: o.json.capacity(),
                last_command_capacity_bytes: o.last_capacities[0],
                last_input_capacity_bytes: o.last_capacities[1],
                last_output_capacity_bytes: o.last_capacities[2],
                lookups: o.lookups.len(),
                max_command_capacity_bytes: o.max_capacities[0],
                max_input_capacity_bytes: o.max_capacities[1],
                max_output_capacity_bytes: o.max_capacities[2],
                mounts: o.mount_paths.len(),
                namespaces: o.namespaces.len(),
                output_capacity_bytes: o.output.capacity(),
                resident_entries: o.lookups.values().map(|lookup| lookup.entries.len()).sum(),
                rho: o.rho.len(),
                saved: o.saved.len(),
                transient_bytes: o.command.len() + o.input.len() + o.output.len() + o.json.len(),
                transient_capacity_bytes: command + input + o.output.capacity() + o.json.capacity(),
            })
        }
        Command::ShaStart => {
            o.next += 1;
            let id = o.next;
            o.hashes.insert(id, Sha256::new());
            encode_reply(id)
        }
        Command::ShaUpdate { id } => {
            o.hashes
                .get_mut(&id)
                .ok_or_else(|| err("RESOURCE_HASH_DISPOSED"))?
                .update(d);
            encode_reply(())
        }
        Command::ShaDigest { id } => {
            let hash = o
                .hashes
                .remove(&id)
                .ok_or_else(|| err("RESOURCE_HASH_DISPOSED"))?;
            let digest = hash.finalize();
            encode_reply(
                digest
                    .iter()
                    .map(|b| format!("{:02x}", b))
                    .collect::<String>(),
            )
        }
        Command::ShaDrop { id } => {
            o.hashes.remove(&id);
            encode_reply(())
        }
        Command::CacheDrop { id } => {
            o.caches.remove(&id);
            encode_reply(())
        }
        Command::LookupDrop { id } => {
            o.lookups.remove(&id);
            encode_reply(())
        }
        Command::Normalize { path } => encode_reply(normalize(path)),
        Command::Join { parent, path } => encode_reply(join(parent, path)),
        Command::MountDrop { id } => {
            o.mount_paths.remove(&id);
            encode_reply(())
        }
        Command::MountFor { id, path } => {
            let mounts = o
                .mount_paths
                .get(&id)
                .ok_or_else(|| err("RESOURCE_MOUNTS_DISPOSED"))?;
            let key = path.to_lowercase();
            let mut best = None;
            let mut longest = 0;
            for (i, mount) in mounts.iter().enumerate() {
                let path = mount.to_lowercase();
                if (key == path || key.starts_with(&(path + "/")))
                    && (best.is_none() || mount.encode_utf16().count() > longest)
                {
                    best = Some(i);
                    longest = mount.encode_utf16().count();
                }
            }
            encode_reply(best)
        }
        Command::NamespaceStart => {
            o.next += 1;
            let id = o.next;
            o.namespaces.insert(id, HashSet::new());
            encode_reply(id)
        }
        Command::NamespaceDrop { id } => {
            o.namespaces.remove(&id);
            encode_reply(())
        }
        Command::NamespaceAllocate { id, path, source } => {
            let paths = o
                .namespaces
                .get_mut(&id)
                .ok_or_else(|| err("RESOURCE_NAMESPACE_DISPOSED"))?;
            let (path, collision) = allocate_path(paths, path, source);
            encode_reply(AllocatedPath { collision, path })
        }
        Command::PackPayload => {
            o.output = decode_pack_index(d)?;
            encode_reply(())
        }
        Command::RhoBlocksCreate { rows } => {
            o.next += 1;
            let id = o.next;
            let mut blocks = RhoBlockTable::default();
            for row in rows {
                blocks.push(row?)?;
            }
            o.block_tables.insert(id, blocks);
            encode_reply(id)
        }
        Command::RhoExtractPlan { id, entry, legacy } => {
            let blocks = o
                .block_tables
                .get(&id)
                .ok_or_else(|| err("RHO_MISSING_BLOCK"))?;
            let block = blocks
                .get(entry.data_index)
                .ok_or_else(|| err("RHO_MISSING_BLOCK"))?;
            if legacy && (block.processing_flags & 4 == 0 || block.processing_flags == 4) {
                return encode_reply(LegacyFallback { fallback: true });
            }
            let mut ranges = vec![block.range()?];
            let partial = block.processing_flags == 4;
            let mut continuation = None;
            if partial && entry.size > block.stored_size as usize
                || legacy
                    && entry.file_property == 5
                    && block.processing_flags == 5
                    && u64::from(block.logical_size) < entry.wire_size
            {
                let next = blocks
                    .get(entry.data_index.wrapping_add(1))
                    .filter(|b| {
                        if legacy {
                            b.processing_flags <= 3
                        } else {
                            b.processing_flags == 0
                        }
                    })
                    .ok_or_else(|| {
                        err(if legacy {
                            "RHO_V0_CONTINUATION"
                        } else {
                            "RHO_PARTIAL_CONTINUATION"
                        })
                    })?;
                ranges.push(next.range()?);
                continuation = Some(next);
            }
            encode_reply(RhoPlan {
                block,
                continuation,
                legacy,
                partial,
                ranges,
            })
        }
        Command::RhoExtractLegacy {
            entry,
            block,
            continuation,
        } => {
            let b = block?;
            let first = (b.stored_size as usize).min(d.len());
            let key = if entry.file_property == 1 {
                0
            } else {
                entry.data_key
            };
            let mut out = block_decode(&d[..first], &b, key)?;
            if let Some(continuation) = continuation {
                out.extend(block_decode(&d[first..], &continuation?, entry.data_key)?);
            }
            if out.len() != entry.size {
                return Err(err("RHO_V0_FILE_LENGTH"));
            }
            o.output = out;
            encode_reply(())
        }
        Command::RhoExtract {
            entry,
            block,
            partial,
        } => {
            let b = block?;
            let out = if partial {
                let first = (b.stored_size as usize).min(d.len());
                let mut out = xor(&d[..first], entry.data_key);
                out.extend_from_slice(&d[first..]);
                out
            } else {
                block_decode(d, &b, entry.data_key)?
            };
            if out.len() != entry.size {
                return Err(err("RHO_FILE_LENGTH"));
            }
            o.output = out;
            encode_reply(())
        }
        Command::RhoFilesCreate { paths } => {
            let mut exact = HashMap::new();
            let mut folded = HashMap::new();
            for (i, path) in paths.into_iter().enumerate() {
                exact.entry(path.to_owned()).or_insert(i);
                folded.entry(path.to_lowercase()).or_insert(i);
            }
            o.next += 1;
            let id = o.next;
            o.file_indexes.insert(id, FileIndex { exact, folded });
            encode_reply(id)
        }
        Command::Rho5Region { matches } => {
            let matches = matches.ok_or("RHO5_REGION")?;
            if matches.len() != 1 {
                return Err(err("RHO5_REGION"));
            }
            encode_reply(&matches[0])
        }
        Command::RhoSourceCheck { matches } => {
            if !matches {
                return Err(err("RHO_INDEX_SOURCE"));
            }
            encode_reply(())
        }
        Command::RhoMountCheck { size, hash } => {
            if !size {
                return Err(err("RHO_MOUNT_MEDIA_SIZE"));
            }
            if !hash {
                return Err(err("RHO_MOUNT_DATA_HASH"));
            }
            encode_reply(())
        }
        Command::VerifyDownload { size, sha256 } => {
            if !size {
                return Err(err("RESOURCE_DOWNLOAD_SIZE"));
            }
            if !sha256 {
                return Err(err("RESOURCE_DOWNLOAD_SHA256"));
            }
            encode_reply(())
        }
        Command::CacheSizeValid { valid } => encode_reply(valid),
        Command::LibraryPartition { names } => {
            let mut rho = Vec::new();
            let mut rho5 = Vec::new();
            let mut manifests = Vec::new();
            let mut loose = Vec::new();
            for (i, name) in names.into_iter().enumerate() {
                let name = name.to_lowercase();
                if name.ends_with(".rho") {
                    rho.push(i);
                } else if name.ends_with(".rho5")
                    && name
                        .rsplit_once('_')
                        .map(|(_, tail)| {
                            tail.len() == 10 && tail[..5].bytes().all(|b| b.is_ascii_digit())
                        })
                        .unwrap_or(false)
                {
                    rho5.push(i);
                } else if name == "aaa.pk" {
                    manifests.push(i);
                } else {
                    loose.push(i);
                }
            }
            encode_reply(ArchivePartition {
                rho,
                rho5,
                manifests,
                loose,
            })
        }
        Command::SavedCreate { rho, rho5 } => {
            o.next += 1;
            let id = o.next;
            o.saved.insert(
                id,
                SavedArchives {
                    rho: SavedArchives::names(rho.into_iter().map(str::to_lowercase)),
                    rho5: SavedArchives::names(rho5.into_iter().map(str::to_lowercase)),
                },
            );
            encode_reply(id)
        }
        Command::ResourceVersion { value, change } => {
            let text = value.unwrap_or("");
            match change {
                VersionRequest::Archive => encode_reply(text.to_string()),
                VersionRequest::Is => encode_reply(mounts::resource_version(text)),
                VersionRequest::Normalize => {
                    let version = text.split('-').next().unwrap_or("");
                    encode_reply(if mounts::resource_version(version) {
                        version.to_string()
                    } else {
                        "unknown".to_string()
                    })
                }
                VersionRequest::Region => {
                    encode_reply((text != "unknown").then(|| text.to_uppercase()))
                }
                VersionRequest::Unknown => Err(err("RESOURCE_VERSION_OPERATION")),
            }
        }
        Command::CacheCreate { names } => {
            o.next += 1;
            let id = o.next;
            o.caches
                .insert(id, Cache::new(names.into_iter().map(str::to_lowercase)));
            encode_reply(id)
        }
        Command::Cache { id, key, operation } => {
            let c = o
                .caches
                .get_mut(&id)
                .ok_or_else(|| err("RESOURCE_CACHE_DISPOSED"))?;
            let key = key.to_lowercase();
            match operation {
                CacheRequest::Dispose => {
                    c.disposed = true;
                    encode_reply(())
                }
                CacheRequest::Forget => {
                    c.pending.remove(&key);
                    encode_reply(())
                }
                CacheRequest::Start => {
                    if c.disposed {
                        return Err(err("RESOURCE_CACHE_DISPOSED"));
                    }
                    encode_reply(CacheStart {
                        start: c.pending.insert(key.clone()),
                        key,
                    })
                }
                CacheRequest::Resolve(names) => {
                    if c.disposed {
                        return Err(err("RESOURCE_CACHE_DISPOSED"));
                    }
                    let mut seen = HashSet::new();
                    let mut ids = Vec::new();
                    for name in names? {
                        let key = name.to_lowercase();
                        let id = c
                            .by_name
                            .get(&key)
                            .ok_or_else(|| err("RESOURCE_CONTAINER_UNKNOWN"))?;
                        if seen.insert(key) {
                            ids.push(*id);
                        }
                    }
                    encode_reply(ids)
                }
                CacheRequest::Unknown => Err(err("RESOURCE_CACHE_OPERATION")),
            }
        }
        Command::Quota { quota, usage, size } => {
            let quota = quota.ok_or("RESOURCE_QUOTA_UNKNOWN")?;
            let usage = usage.ok_or("RESOURCE_QUOTA_UNKNOWN")?;
            let free = (quota - usage).max(0.0);
            encode_reply(Quota {
                enough: free >= size,
                free,
            })
        }
        Command::LookupCreate { entries, mounts } => {
            o.next += 1;
            let id = o.next;
            o.lookups.insert(id, Lookup::new(entries, mounts));
            encode_reply(id)
        }
        Command::PackMountsAt {
            folder,
            parent,
            depth,
        } => {
            let mut out = Vec::new();
            mounts(&folder, parent, depth, &mut out)?;
            encode_reply(out)
        }
        Command::PackMounts { root } => {
            let root = root?;
            let mut out = Vec::new();
            mounts(&root, "", 0, &mut out)?;
            encode_reply(PackMounts {
                mounts: out,
                region: root.region(),
            })
        }
        Command::MountCreate { paths } => {
            o.next += 1;
            let id = o.next;
            o.mount_paths.insert(id, paths);
            encode_reply(id)
        }
        Command::Rho5Groups { names } => {
            let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
            for (i, name) in names.into_iter().enumerate() {
                if let Some((group, _)) = part_name(name) {
                    if let Some((_, ids)) = groups.iter_mut().find(|(g, _)| *g == group) {
                        ids.push(i);
                    } else {
                        groups.push((group, vec![i]));
                    }
                }
            }
            encode_reply(groups)
        }
        Command::Rho5Missing { ids } => {
            let mut missing = Vec::new();
            if let (Some(&first), Some(&last)) = (ids.first(), ids.last()) {
                let present: HashSet<_> = ids.iter().copied().collect();
                for i in first..=last {
                    if !present.contains(&i) {
                        missing.push(i);
                    }
                }
            }
            encode_reply(missing)
        }
        Command::Path { path, request } => match request {
            PathRequest::Extension => encode_reply(path_extension(path)),
            PathRequest::Label => {
                let parts: Vec<_> = path.split('/').filter(|p| !p.is_empty()).collect();
                encode_reply(if parts.len() > 1 {
                    parts[parts.len() - 2].into()
                } else {
                    parts
                        .first()
                        .map(|p| {
                            p.rfind('.')
                                .filter(|&i| i + 1 < p.len())
                                .map(|i| p[..i].to_string())
                                .unwrap_or_else(|| p.to_string())
                        })
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Unknown".into())
                })
            }
            PathRequest::Stem => encode_reply(if path.to_lowercase().ends_with(".rho") {
                &path[..path.len() - 4]
            } else {
                path
            }),
            PathRequest::Costume => {
                let p = path.replace('\\', "/");
                let lower = p.to_lowercase();
                encode_reply(
                    lower
                        .rfind("/costume/")
                        .map(|i| p[i + 1..].to_string())
                        .unwrap_or_else(|| p.rsplit('/').next().unwrap_or("").into()),
                )
            }
            PathRequest::Complete(ids) => {
                let count = match path.to_lowercase().as_str() {
                    "datapack1" => 2,
                    "datapack2" => 22,
                    "datapack3" => 32,
                    "datapack4" => 7,
                    _ => 0,
                };
                encode_reply(
                    count != 0
                        && ids.len() == count
                        && ids.iter().enumerate().all(|(i, id)| *id == Some(i as u64)),
                )
            }
            PathRequest::Unique(entries) => {
                let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
                for (i, p) in entries.iter().enumerate() {
                    let directory = p[..p.rfind('/').unwrap_or(0)].to_lowercase();
                    if let Some((_, ids)) = groups.iter_mut().find(|(k, _)| *k == directory) {
                        ids.push(i);
                    } else {
                        groups.push((directory, vec![i]));
                    }
                }
                encode_reply(
                    groups
                        .into_iter()
                        .filter(|(_, g)| g.len() == 1)
                        .map(|(_, g)| g[0])
                        .collect::<Vec<_>>(),
                )
            }
            PathRequest::LooseRoot(paths) => {
                let roots: Vec<String> = paths
                    .iter()
                    .filter_map(|p| {
                        let p = p.replace('\\', "/");
                        let first = p.split('/').next().unwrap_or("");
                        if first.is_empty() {
                            None
                        } else {
                            Some(first.into())
                        }
                    })
                    .collect();
                encode_reply(
                    if !roots.is_empty() && roots.iter().all(|p| p == &roots[0]) {
                        roots[0].clone()
                    } else {
                        String::new()
                    },
                )
            }
            PathRequest::LoosePath(root) => encode_reply(loose_path(path, root)),
            PathRequest::Unknown => Err(err("RESOURCE_PATH_OPERATION")),
        },
        Command::SourceMounts(rows) => encode_reply(rows),
        Command::Schema(reply) => encode_reply(reply?),
        Command::Lookup { id, query } => o
            .lookups
            .get_mut(&id)
            .ok_or("RESOURCE_LOOKUP_DISPOSED")?
            .dispatch(query),
        Command::ApplicationLibraryRule(request) => request.dispatch(),
        Command::ApplicationMountHas { id, path } => {
            let mounts = o.mount_paths.get(&id).ok_or("RESOURCE_MOUNTS_DISPOSED")?;
            encode_reply(application_library::has_mount(mounts, path))
        }
        Command::ApplicationFolder { id, path } => {
            let mounts = o.mount_paths.get(&id).ok_or("RESOURCE_MOUNTS_DISPOSED")?;
            encode_reply(application_library::folder(mounts, path)?)
        }
        Command::NamespaceMountEntries {
            id,
            kind,
            root,
            entries,
        } => {
            let paths = o
                .namespaces
                .get_mut(&id)
                .ok_or("RESOURCE_NAMESPACE_DISPOSED")?;
            let rows = entries?;
            let kind = kind?;
            let admitted: Vec<_> = rows
                .into_iter()
                .map(|entry| {
                    let (canonical, extension) = match kind {
                        SourceKind::Rho => (join(root, entry.path), entry.extension.to_lowercase()),
                        SourceKind::Rho5 => (entry.path.to_owned(), entry.extension.to_owned()),
                        SourceKind::Loose => {
                            (loose_path(entry.path, root), path_extension(entry.name))
                        }
                    };
                    let (path, collision) = allocate_path(paths, &canonical, entry.source);
                    MountedEntry {
                        canonical,
                        collision,
                        extension,
                        path,
                    }
                })
                .collect();
            encode_reply(admitted)
        }
        Command::LibrarySchedule { files, mounts } => {
            let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
            for (index, file) in files.into_iter().enumerate() {
                by_name.entry(file.to_lowercase()).or_default().push(index);
            }
            let mut used = HashSet::new();
            let mut schedule = Vec::new();
            let mut errors = Vec::new();
            let mut missing = 0;
            for mount in mounts {
                let key = mount.file_name.to_lowercase();
                if used.contains(&key) {
                    continue;
                }
                match by_name.get(&key).map(Vec::as_slice).unwrap_or_default() {
                    [] => missing += 1,
                    [source] => {
                        used.insert(key);
                        schedule.push(ScheduledSource {
                            source: *source,
                            mount_path: mount.mount_path,
                            key: mount.key,
                            expected: mount.expected,
                        });
                    }
                    _ => errors.push(format!(
                        "{}: duplicate file names in selection; cannot determine mount target.",
                        mount.file_name
                    )),
                }
            }
            encode_reply(LibrarySchedule {
                schedule,
                errors,
                missing,
            })
        }
        Command::Rho5Plan(files) => {
            let files = files?;
            if files.is_empty() || files.len() > 512 {
                return Err(err("RHO5_PART_COUNT"));
            }
            let mut name = String::new();
            let mut ids = HashSet::new();
            let mut parts = Vec::new();
            for (source, file) in files.into_iter().enumerate() {
                let (group, id) = part_name(file.name).ok_or("RHO5_FILENAME")?;
                if file.size == 0 || file.size > 0x7fffffff {
                    return Err(err("RHO5_PART_SIZE"));
                }
                if source == 0 {
                    name = group;
                } else if group.to_lowercase() != name.to_lowercase() {
                    return Err(err("RHO5_MIXED_GROUPS"));
                }
                if !ids.insert(id) {
                    return Err(err("RHO5_DUPLICATE_PART"));
                }
                parts.push(PartPlan {
                    source,
                    id,
                    name: file.name,
                    size: file.size,
                });
            }
            parts.sort_by_key(|part| part.id);
            encode_reply(Rho5Plan { name, parts })
        }
        Command::Rho5Match { files, parts } => {
            let files = files.ok_or("RHO5_INDEX_PARTS")?;
            let parts = parts.ok_or("RHO5_INDEX_PARTS")?;
            if files.len() != parts.len() {
                return Err(err("RHO5_INDEX_PARTS"));
            }
            let mut names = HashMap::new();
            for (index, file) in files.iter().enumerate() {
                if names.insert(file.name, index).is_some() {
                    return Err(err("RHO5_INDEX_PARTS"));
                }
            }
            let mut matches = Vec::new();
            for part in parts {
                let index = *names.get(part.name).ok_or("RHO5_INDEX_PARTS")?;
                if files[index].size != part.size {
                    return Err(err("RHO5_INDEX_PARTS"));
                }
                matches.push((part.id, index));
            }
            encode_reply(matches)
        }
        Command::Rho5Merge {
            parts,
            name,
            region,
        } => {
            let mut parts = parts.ok_or("RHO5_PART_COUNT")?;
            let mut paths = HashSet::new();
            let mut files = Vec::new();
            for part in &mut parts {
                for entry in std::mem::take(&mut part.entries) {
                    if !paths.insert(entry.path.as_str().unwrap_or("")) {
                        return Err(err("RHO5_DUPLICATE_PATH"));
                    }
                    files.push(entry);
                    if files.len() > 500000 {
                        return Err(err("RHO5_FILE_COUNT"));
                    }
                }
            }
            encode_reply(MergedIndex {
                files,
                name,
                parts,
                region,
            })
        }
        Command::ArchiveSourcePlan { mounts, rho, rho5 } => {
            let mut out = Vec::new();
            for (kind, indexes) in [("rho", rho), ("rho5", rho5)] {
                for (index, archive) in indexes.into_iter().enumerate() {
                    let name = archive.name;
                    let mount = mounts
                        .get(name)
                        .map(|mount| (*mount).to_owned())
                        .unwrap_or_else(|| {
                            if name.to_lowercase().ends_with(".rho") {
                                name[..name.len() - 4].replace('_', "/")
                            } else {
                                name.replace('_', "/")
                            }
                        });
                    for (entry, file) in archive.files.into_iter().enumerate() {
                        let (path, source_name) = if kind == "rho" {
                            (format!("{}/{}", mount, file.path), name)
                        } else {
                            let part = archive
                                .parts
                                .iter()
                                .find(|part| part.id == file.part_id)
                                .ok_or("RHO5_INDEX_PART")?;
                            (file.path.to_string(), part.name)
                        };
                        let file_name = file.name.map_or_else(
                            || path.rsplit('/').next().unwrap_or("").to_owned(),
                            str::to_owned,
                        );
                        out.push(ArchiveEntrySource {
                            kind,
                            index,
                            entry,
                            source_name,
                            container_id: name,
                            name: file_name,
                            extension: path.rsplit('.').next().unwrap_or("").to_lowercase(),
                            path,
                        });
                    }
                }
            }
            encode_reply(out)
        }
        Command::Unknown => Err(err("RESOURCE_ARCHIVE_OPERATION")),
    }
}

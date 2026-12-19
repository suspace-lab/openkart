//! Archive command requests apply versioned coercions at the descriptor boundary.
use super::descriptor::*;
use super::*;

pub(super) fn strings(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|value| value.as_str().unwrap_or(""))
        .collect()
}

pub(crate) enum CacheRequest<'a> {
    Dispose,
    Forget,
    Start,
    Resolve(Result<Vec<&'a str>>),
    Unknown,
}
impl<'a> CacheRequest<'a> {
    fn read(value: &'a Value) -> Self {
        match s(value, "kind") {
            "dispose" => Self::Dispose,
            "forget" => Self::Forget,
            "start" => Self::Start,
            "resolve" => Self::Resolve(
                value["names"]
                    .as_array()
                    .map(|rows| rows.iter().map(|row| row.as_str().unwrap_or("")).collect())
                    .ok_or_else(|| err("RESOURCE_CACHE_NAMES")),
            ),
            _ => Self::Unknown,
        }
    }
}

pub(crate) enum VersionRequest {
    Archive,
    Is,
    Normalize,
    Region,
    Unknown,
}
impl VersionRequest {
    fn read(kind: &str) -> Self {
        match kind {
            "archive" => Self::Archive,
            "is" => Self::Is,
            "normalize" => Self::Normalize,
            "region" => Self::Region,
            _ => Self::Unknown,
        }
    }
}

pub(crate) struct FileEntry {
    pub(super) data_index: u32,
    pub(super) data_key: u32,
    pub(super) file_property: u32,
    pub(super) size: usize,
    pub(super) wire_size: u64,
}
impl FileEntry {
    fn decode(value: &Value) -> Self {
        Self {
            data_index: u(value, "dataIndex"),
            data_key: u(value, "dataKey"),
            file_property: u(value, "fileProperty"),
            size: n(value, "size"),
            wire_size: value["size"].as_u64().unwrap_or(0),
        }
    }
}
pub(crate) enum Command<'a> {
    RhoFilesDrop {
        id: u32,
    },
    RhoFilesFind {
        id: u32,
        path: &'a str,
        mount: Option<&'a str>,
        folded: bool,
    },
    SourceLabel {
        name: &'a str,
        kind: &'a str,
    },
    SourceProgress {
        current: usize,
        total: usize,
    },
    Checksum {
        seed: u32,
    },
    Xor {
        key: u32,
    },
    Words {
        key: u32,
    },
    Inflate {
        limit: usize,
    },
    RhoNameKey {
        name: &'a str,
    },
    Repeating {
        key: Vec<u8>,
    },
    SafePath {
        path: &'a str,
        rho5: bool,
        empty: bool,
        filename: bool,
        code: &'a str,
    },
    RhoExtension {
        word: u32,
    },
    TextEncoding {
        loose: bool,
    },
    ValidateBlock {
        block: Result<RhoBlock>,
        size: u64,
    },
    ValidateDecodedBlock {
        block: Result<RhoBlock>,
    },
    RhoStart {
        size: u64,
        name: &'a str,
        key: Option<u32>,
        max: u64,
    },
    RhoNext {
        id: u32,
    },
    RhoDrop {
        id: u32,
    },
    RhoBlock {
        block: Result<RhoBlock>,
        key: u32,
    },
    RhoBlocksDrop {
        id: u32,
    },
    Rho5Offsets {
        name: &'a str,
        size: Option<u64>,
    },
    Rho5ReadPlan {
        size: usize,
        offset: usize,
        previous: Option<u64>,
        error: &'a str,
        count: usize,
    },
    SavedFind {
        id: u32,
        kind: &'a str,
        name: &'a str,
    },
    SavedDrop {
        id: u32,
    },
    Rho5HeaderKey {
        name: &'a str,
        seed: &'a str,
    },
    Rho5TableKey {
        name: &'a str,
        seed: &'a str,
    },
    Rho5PayloadKey {
        md5: Vec<u8>,
        seed: &'a str,
        path: &'a str,
    },
    Rho5SeedHash {
        seed: &'a str,
    },
    Rho5Decrypt {
        key: Vec<u8>,
    },
    Rho5Header {
        region: &'a str,
        name: &'a str,
    },
    Rho5Table {
        decoded: bool,
        name: &'a str,
        region: &'a str,
        file_count: usize,
        table_offset: usize,
        size: usize,
    },
    Rho5Payload {
        md5: Vec<u8>,
        seed: &'a str,
        path: &'a str,
        pipeline_flags: u32,
        decompressed_size: usize,
    },
    Deflate {
        level: u32,
    },
    InflateStart {
        limit: usize,
    },
    InflatePush {
        id: u32,
        final_chunk: bool,
    },
    InflateDrop {
        id: u32,
    },
    Stats,
    ShaStart,
    ShaUpdate {
        id: u32,
    },
    ShaDigest {
        id: u32,
    },
    ShaDrop {
        id: u32,
    },
    CacheDrop {
        id: u32,
    },
    LookupDrop {
        id: u32,
    },
    Normalize {
        path: &'a str,
    },
    Join {
        parent: &'a str,
        path: &'a str,
    },
    MountDrop {
        id: u32,
    },
    MountFor {
        id: u32,
        path: &'a str,
    },
    NamespaceStart,
    NamespaceDrop {
        id: u32,
    },
    NamespaceAllocate {
        id: u32,
        path: &'a str,
        source: &'a str,
    },
    PackPayload,
    RhoBlocksCreate {
        rows: Vec<Result<RhoBlock>>,
    },
    RhoExtractPlan {
        id: u32,
        entry: FileEntry,
        legacy: bool,
    },
    RhoExtractLegacy {
        entry: FileEntry,
        block: Result<RhoBlock>,
        continuation: Option<Result<RhoBlock>>,
    },
    RhoExtract {
        entry: FileEntry,
        block: Result<RhoBlock>,
        partial: bool,
    },
    RhoFilesCreate {
        paths: Vec<&'a str>,
    },
    Rho5Region {
        matches: Option<&'a [Value]>,
    },
    RhoSourceCheck {
        matches: bool,
    },
    RhoMountCheck {
        size: bool,
        hash: bool,
    },
    VerifyDownload {
        size: bool,
        sha256: bool,
    },
    CacheSizeValid {
        valid: bool,
    },
    LibraryPartition {
        names: Vec<&'a str>,
    },
    SavedCreate {
        rho: Vec<&'a str>,
        rho5: Vec<&'a str>,
    },
    ResourceVersion {
        value: Option<&'a str>,
        change: VersionRequest,
    },
    CacheCreate {
        names: Vec<&'a str>,
    },
    Cache {
        id: u32,
        key: &'a str,
        operation: CacheRequest<'a>,
    },
    Quota {
        quota: Option<f64>,
        usage: Option<f64>,
        size: f64,
    },
    LookupCreate {
        entries: Vec<LookupEntry>,
        mounts: HashSet<String>,
    },
    PackMountsAt {
        folder: PackFolder<'a>,
        parent: &'a str,
        depth: usize,
    },
    PackMounts {
        root: Result<PackFolder<'a>>,
    },
    MountCreate {
        paths: Vec<String>,
    },
    Rho5Groups {
        names: Vec<&'a str>,
    },
    Rho5Missing {
        ids: Vec<u32>,
    },
    SourceMounts(Vec<SourceMount<'a>>),
    Schema(Result<SchemaReply<'a>>),
    Lookup {
        id: u32,
        query: lookup::Query<'a>,
    },
    Path {
        path: &'a str,
        request: PathRequest<'a>,
    },
    ArchiveSourcePlan {
        mounts: HashMap<&'a str, &'a str>,
        rho: Vec<ArchiveSource<'a>>,
        rho5: Vec<ArchiveSource<'a>>,
    },
    ApplicationLibraryRule(application_library::RuleRequest<'a>),
    ApplicationMountHas {
        id: u32,
        path: &'a str,
    },
    ApplicationFolder {
        id: u32,
        path: &'a str,
    },
    NamespaceMountEntries {
        id: u32,
        kind: Result<SourceKind>,
        root: &'a str,
        entries: Result<Vec<NamespaceMount<'a>>>,
    },
    LibrarySchedule {
        files: Vec<&'a str>,
        mounts: Vec<ScheduledMount<'a>>,
    },
    Rho5Plan(Result<Vec<PartSource<'a>>>),
    Rho5Match {
        files: Option<Vec<NamedPart<'a>>>,
        parts: Option<Vec<NamedPart<'a>>>,
    },
    Rho5Merge {
        parts: Option<Vec<MergePart<'a>>>,
        name: &'a Value,
        region: &'a Value,
    },
    Unknown,
}
impl<'a> Command<'a> {
    pub(super) fn decode(value: &'a Value) -> Self {
        let v = value;
        match s(v, "op") {
            "rhoFilesDrop" => Self::RhoFilesDrop { id: u(v, "id") },
            "rhoFilesFind" => Self::RhoFilesFind {
                id: u(v, "id"),
                path: s(v, "path"),
                mount: v.get("mount").map(|_| s(v, "mount")),
                folded: v["folded"] == true,
            },
            "sourceLabel" => Self::SourceLabel {
                name: s(v, "name"),
                kind: s(v, "kind"),
            },
            "sourceProgress" => Self::SourceProgress {
                current: n(v, "current"),
                total: n(v, "total"),
            },
            "checksum" => Self::Checksum { seed: u(v, "seed") },
            "xor" => Self::Xor { key: u(v, "key") },
            "words" => Self::Words { key: u(v, "key") },
            "inflate" => Self::Inflate {
                limit: n(v, "limit"),
            },
            "rhoNameKey" => Self::RhoNameKey { name: s(v, "name") },
            "repeating" => Self::Repeating {
                key: bytes(&v["key"]),
            },
            "safePath" => Self::SafePath {
                path: s(v, "path"),
                rho5: v["rho5"] == true,
                empty: v["empty"] == true,
                filename: v["filename"] == true,
                code: s(v, "code"),
            },
            "rhoExtension" => Self::RhoExtension { word: u(v, "word") },
            "textEncoding" => Self::TextEncoding {
                loose: v["loose"] == true,
            },
            "validateBlock" => Self::ValidateBlock {
                block: RhoBlock::read(&v["block"]),
                size: v["size"].as_u64().unwrap_or(0),
            },
            "validateDecodedBlock" => Self::ValidateDecodedBlock {
                block: RhoBlock::read(&v["block"]),
            },
            "rhoStart" => Self::RhoStart {
                size: v["size"].as_u64().unwrap_or(0),
                name: s(v, "name"),
                key: v["key"].as_u64().map(|key| key as u32),
                max: v["max"].as_u64().unwrap_or(u64::MAX),
            },
            "rhoNext" => Self::RhoNext { id: u(v, "id") },
            "rhoDrop" => Self::RhoDrop { id: u(v, "id") },
            "rhoBlock" => Self::RhoBlock {
                block: RhoBlock::read(&v["block"]),
                key: u(v, "key"),
            },
            "rhoBlocksDrop" => Self::RhoBlocksDrop { id: u(v, "id") },
            "rho5Offsets" => Self::Rho5Offsets {
                name: s(v, "name"),
                size: v["size"].as_u64(),
            },
            "rho5ReadPlan" => Self::Rho5ReadPlan {
                size: n(v, "size"),
                offset: n(v, "offset"),
                previous: v["previous"].as_u64(),
                error: s(v, "error"),
                count: n(v, "count"),
            },
            "savedFind" => Self::SavedFind {
                id: u(v, "id"),
                kind: s(v, "kind"),
                name: s(v, "name"),
            },
            "savedDrop" => Self::SavedDrop { id: u(v, "id") },
            "rho5HeaderKey" => Self::Rho5HeaderKey {
                name: s(v, "name"),
                seed: s(v, "seed"),
            },
            "rho5TableKey" => Self::Rho5TableKey {
                name: s(v, "name"),
                seed: s(v, "seed"),
            },
            "rho5PayloadKey" => Self::Rho5PayloadKey {
                md5: bytes(&v["md5"]),
                seed: s(v, "seed"),
                path: s(v, "path"),
            },
            "rho5SeedHash" => Self::Rho5SeedHash { seed: s(v, "seed") },
            "rho5Decrypt" => Self::Rho5Decrypt {
                key: bytes(&v["key"]),
            },
            "rho5Header" => Self::Rho5Header {
                region: s(v, "region"),
                name: s(v, "name"),
            },
            "rho5Table" => Self::Rho5Table {
                decoded: v["decoded"] == true,
                name: s(v, "name"),
                region: s(v, "region"),
                file_count: n(v, "fileCount"),
                table_offset: n(v, "tableOffset"),
                size: n(v, "size"),
            },
            "rho5Payload" => Self::Rho5Payload {
                md5: bytes(&v["md5"]),
                seed: s(v, "seed"),
                path: s(v, "path"),
                pipeline_flags: u(v, "pipelineFlags"),
                decompressed_size: n(v, "decompressedSize"),
            },
            "deflate" => Self::Deflate {
                level: v["level"].as_u64().unwrap_or(6) as u32,
            },
            "inflateStart" => Self::InflateStart {
                limit: v["limit"].as_u64().unwrap_or(512 * 1024 * 1024) as usize,
            },
            "inflatePush" => Self::InflatePush {
                id: u(v, "id"),
                final_chunk: v["final"] == true,
            },
            "inflateDrop" => Self::InflateDrop { id: u(v, "id") },
            "stats" => Self::Stats,
            "shaStart" => Self::ShaStart,
            "shaUpdate" => Self::ShaUpdate { id: u(v, "id") },
            "shaDigest" => Self::ShaDigest { id: u(v, "id") },
            "shaDrop" => Self::ShaDrop { id: u(v, "id") },
            "cacheDrop" => Self::CacheDrop { id: u(v, "id") },
            "lookupDrop" => Self::LookupDrop { id: u(v, "id") },
            "normalize" => Self::Normalize { path: s(v, "path") },
            "join" => Self::Join {
                parent: s(v, "parent"),
                path: s(v, "path"),
            },
            "mountDrop" => Self::MountDrop { id: u(v, "id") },
            "mountFor" => Self::MountFor {
                id: u(v, "id"),
                path: s(v, "path"),
            },
            "namespaceStart" => Self::NamespaceStart,
            "namespaceDrop" => Self::NamespaceDrop { id: u(v, "id") },
            "namespaceAllocate" => Self::NamespaceAllocate {
                id: u(v, "id"),
                path: s(v, "path"),
                source: s(v, "source"),
            },
            "packPayload" => Self::PackPayload,
            "rhoBlocksCreate" => Self::RhoBlocksCreate {
                rows: v["blocks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(RhoBlock::read)
                    .collect(),
            },
            "rhoExtractPlan" => Self::RhoExtractPlan {
                id: u(v, "id"),
                entry: FileEntry::decode(&v["entry"]),
                legacy: v["legacy"] == true,
            },
            "rhoExtractLegacy" => Self::RhoExtractLegacy {
                entry: FileEntry::decode(&v["entry"]),
                block: RhoBlock::read(&v["block"]),
                continuation: (!v["continuation"].is_null())
                    .then(|| RhoBlock::read(&v["continuation"])),
            },
            "rhoExtract" => Self::RhoExtract {
                entry: FileEntry::decode(&v["entry"]),
                block: RhoBlock::read(&v["block"]),
                partial: v["partial"] == true,
            },
            "rhoFilesCreate" => Self::RhoFilesCreate {
                paths: strings(&v["paths"]),
            },
            "rho5Region" => Self::Rho5Region {
                matches: v["matches"].as_array().map(Vec::as_slice),
            },
            "rhoSourceCheck" => Self::RhoSourceCheck {
                matches: v["name"] == v["indexName"] && v["size"] == v["mediaSize"],
            },
            "rhoMountCheck" => Self::RhoMountCheck {
                size: v["expectedSize"].is_null() || v["expectedSize"] == v["size"],
                hash: v["expectedHash"].is_null() || v["expectedHash"] == v["hash"],
            },
            "verifyDownload" => Self::VerifyDownload {
                size: v["size"] == v["actualSize"],
                sha256: v["sha256"] == v["actualSha256"],
            },
            "cacheSizeValid" => Self::CacheSizeValid {
                valid: !v["actualSize"].is_null() && v["size"] == v["actualSize"],
            },
            "libraryPartition" => Self::LibraryPartition {
                names: strings(&v["names"]),
            },
            "savedCreate" => Self::SavedCreate {
                rho: strings(&v["rho"]),
                rho5: strings(&v["rho5"]),
            },
            "resourceVersion" => Self::ResourceVersion {
                value: v["value"].as_str(),
                change: VersionRequest::read(s(v, "kind")),
            },
            "cacheCreate" => Self::CacheCreate {
                names: v["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|file| s(file, "name"))
                    .collect(),
            },
            "cache" => Self::Cache {
                id: u(v, "id"),
                key: s(v, "name"),
                operation: CacheRequest::read(v),
            },
            "quota" => Self::Quota {
                quota: v["quota"].as_f64(),
                usage: v["usage"].as_f64(),
                size: v["size"].as_f64().unwrap_or(f64::INFINITY),
            },
            "lookupCreate" => Self::LookupCreate {
                entries: v["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(LookupEntry::from_wire)
                    .collect(),
                mounts: v["mounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            },
            "packMountsAt" => Self::PackMountsAt {
                folder: PackFolder::from_wire(&v["node"]),
                parent: s(v, "parent"),
                depth: n(v, "depth"),
            },
            "packMounts" => Self::PackMounts {
                root: if s(&v["root"], "name") == "PackFolder" {
                    Ok(PackFolder::from_wire(&v["root"]))
                } else {
                    Err(err("AAA_BAD_ROOT"))
                },
            },
            "mountCreate" => Self::MountCreate {
                paths: v["mounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|mount| s(mount, "mountPath").into())
                    .collect(),
            },
            "rho5Groups" => Self::Rho5Groups {
                names: strings(&v["names"]),
            },
            "rho5Missing" => Self::Rho5Missing {
                ids: v["ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|id| id.as_u64().unwrap_or(0) as u32)
                    .collect(),
            },
            "sourceMounts" => Self::SourceMounts(
                v["mounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(SourceMount::from_wire)
                    .collect(),
            ),
            "schema" => Self::Schema(SchemaReply::from_wire(v)),
            "lookup" => Self::Lookup {
                id: u(v, "id"),
                query: lookup::Query::from_wire(v),
            },
            "path" => Self::Path {
                path: s(v, "path"),
                request: PathRequest::from_wire(v),
            },
            "archiveSourcePlan" => Self::ArchiveSourcePlan {
                mounts: v["mounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|pair| Some((pair.get(0)?.as_str()?, pair.get(1)?.as_str()?)))
                    .collect(),
                rho: v["rho"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(ArchiveSource::from_wire)
                    .collect(),
                rho5: v["rho5"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(ArchiveSource::from_wire)
                    .collect(),
            },
            "applicationLibraryRule" => {
                Self::ApplicationLibraryRule(application_library::RuleRequest::from_wire(v))
            }
            "applicationMountHas" => Self::ApplicationMountHas {
                id: u(v, "id"),
                path: s(v, "path"),
            },
            "applicationFolder" => Self::ApplicationFolder {
                id: u(v, "id"),
                path: s(v, "path"),
            },
            "namespaceMountEntries" => Self::NamespaceMountEntries {
                id: u(v, "id"),
                kind: SourceKind::read(s(v, "kind")),
                root: s(v, "root"),
                entries: NamespaceMount::read_all(&v["entries"]),
            },
            "librarySchedule" => Self::LibrarySchedule {
                files: strings(&v["files"]),
                mounts: v["mounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(ScheduledMount::from_wire)
                    .collect(),
            },
            "rho5Plan" => Self::Rho5Plan(
                v["files"]
                    .as_array()
                    .ok_or_else(|| err("RHO5_PART_COUNT"))
                    .map(|rows| rows.iter().map(PartSource::from_wire).collect()),
            ),
            "rho5Match" => Self::Rho5Match {
                files: v["files"]
                    .as_array()
                    .map(|rows| rows.iter().map(NamedPart::from_wire).collect()),
                parts: v["parts"]
                    .as_array()
                    .map(|rows| rows.iter().map(NamedPart::from_wire).collect()),
            },
            "rho5Merge" => Self::Rho5Merge {
                parts: v["parts"]
                    .as_array()
                    .map(|rows| rows.iter().map(MergePart::from_wire).collect()),
                name: &v["name"],
                region: &v["region"],
            },
            _ => Self::Unknown,
        }
    }
}

pub(crate) fn decode<'a>(value: &'a Value) -> Command<'a> {
    Command::decode(value)
}

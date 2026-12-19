use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceMount<'a> {
    mount_path: String,
    #[serde(flatten)]
    extensions: std::collections::BTreeMap<&'a str, &'a Value>,
}

impl<'a> SourceMount<'a> {
    pub(super) fn from_wire(value: &'a Value) -> Self {
        Self {
            mount_path: s(value, "mountPath").replace('\\', "/"),
            extensions: value
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(key, _)| key.as_str() != "mountPath")
                .map(|(key, value)| (key.as_str(), value))
                .collect(),
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum SchemaReply<'a> {
    String(String),
    Number(f64),
    Yes(bool),
    File(ResourceFile),
    Files(Vec<ResourceFile>),
    Manifest(ResourceManifest<'a>),
    Index,
}

impl<'a> SchemaReply<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Result<Self> {
        let value = &wire["value"];
        let kind = s(wire, "kind");
        Ok(match kind {
            "filename" => Self::String(filename(value.as_str())?),
            "size" => Self::Number(resource_size(value.as_f64())?),
            "mtime" => Self::Number(resource_mtime(value.as_f64())?),
            "sha" => Self::String(sha(value.as_str())?),
            "isVersion" => Self::Yes(value.as_str().is_some_and(resource_version)),
            "file" => Self::File(resource_file(value, false)?),
            "files" => Self::Files(resource_files(value, false)?),
            "manifest" | "revisionManifest" => {
                Self::Manifest(ResourceManifest::read(value, kind == "revisionManifest")?)
            }
            "index" | "revisionIndex" => {
                let expected = (kind == "revisionIndex").then(|| ExpectedResourceIndex {
                    version: wire["version"].as_str(),
                    revision: wire["revision"].as_str(),
                });
                ResourceIndex::read(value).validate(expected)?;
                Self::Index
            }
            _ => return Err(err("RESOURCE_SCHEMA_OPERATION")),
        })
    }
}

pub(crate) enum PathRequest<'a> {
    Extension,
    Label,
    Stem,
    Costume,
    Complete(Vec<Option<u64>>),
    Unique(Vec<&'a str>),
    LooseRoot(Vec<&'a str>),
    LoosePath(&'a str),
    Unknown,
}
impl<'a> PathRequest<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        let paths = || super::request::strings(&wire["paths"]);
        match s(wire, "kind") {
            "extension" => Self::Extension,
            "label" => Self::Label,
            "stem" => Self::Stem,
            "costume" => Self::Costume,
            "complete" => Self::Complete(
                wire["ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(Value::as_u64)
                    .collect(),
            ),
            "unique" => Self::Unique(paths()),
            "looseRoot" => Self::LooseRoot(paths()),
            "loosePath" => Self::LoosePath(s(wire, "root")),
            _ => Self::Unknown,
        }
    }
}

pub(crate) struct NamespaceMount<'a> {
    pub path: &'a str,
    pub source: &'a str,
    pub name: &'a str,
    pub extension: &'a str,
}

impl<'a> NamespaceMount<'a> {
    pub(super) fn read_all(wire: &'a Value) -> Result<Vec<Self>> {
        let field = |row: &'a Value, key| row[key].as_str().ok_or("RESOURCE_NAMESPACE_ENTRIES");
        wire.as_array()
            .ok_or("RESOURCE_NAMESPACE_ENTRIES")?
            .iter()
            .map(|row| {
                Ok(Self {
                    path: field(row, "path")?,
                    source: field(row, "source")?,
                    name: field(row, "name")?,
                    extension: field(row, "extension")?,
                })
            })
            .collect()
    }
}

pub(crate) enum SourceKind {
    Rho,
    Rho5,
    Loose,
}

impl SourceKind {
    pub(super) fn read(text: &str) -> Result<Self> {
        match text {
            "rho" => Ok(Self::Rho),
            "rho5" => Ok(Self::Rho5),
            "loose" => Ok(Self::Loose),
            _ => Err(err("RESOURCE_NAMESPACE_ENTRIES")),
        }
    }
}

pub(crate) struct ScheduledMount<'a> {
    pub file_name: &'a str,
    pub mount_path: &'a Value,
    pub key: &'a Value,
    /// Expected binding metadata is carried directly from the mount descriptor.
    pub expected: &'a Value,
}

impl<'a> ScheduledMount<'a> {
    pub(super) fn from_wire(value: &'a Value) -> Self {
        Self {
            file_name: s(value, "fileName"),
            mount_path: &value["mountPath"],
            key: &value["key"],
            expected: value,
        }
    }
}

pub(crate) struct PartSource<'a> {
    pub name: &'a str,
    pub size: usize,
}

impl<'a> PartSource<'a> {
    pub(super) fn from_wire(row: &'a Value) -> Self {
        Self {
            name: s(row, "name"),
            size: n(row, "size"),
        }
    }
}

pub(crate) struct NamedPart<'a> {
    pub name: &'a str,
    pub size: &'a Value,
    pub id: &'a Value,
}

impl<'a> NamedPart<'a> {
    pub(super) fn from_wire(row: &'a Value) -> Self {
        Self {
            name: s(row, "name"),
            size: &row["size"],
            id: &row["id"],
        }
    }
}

pub(crate) struct ArchiveSource<'a> {
    pub name: &'a str,
    pub parts: Vec<NamedPart<'a>>,
    pub files: Vec<SourceEntry<'a>>,
}

pub(crate) struct SourceEntry<'a> {
    pub name: Option<&'a str>,
    pub path: &'a str,
    pub part_id: &'a Value,
}

impl<'a> ArchiveSource<'a> {
    pub(super) fn from_wire(row: &'a Value) -> Self {
        Self {
            name: s(row, "name"),
            parts: row["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .map(NamedPart::from_wire)
                .collect(),
            files: row["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|file| SourceEntry {
                    name: file["name"].as_str(),
                    path: s(file, "path"),
                    part_id: &file["partId"],
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct MergePart<'a> {
    id: &'a Value,
    name: &'a Value,
    size: &'a Value,
    #[serde(skip)]
    pub entries: Vec<MergedEntry<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergedEntry<'a> {
    compressed_size: &'a Value,
    decompressed_size: &'a Value,
    part_id: &'a Value,
    pub path: &'a Value,
    payload_md5: &'a Value,
    payload_start: &'a Value,
    pipeline_flags: &'a Value,
    record_checksum: &'a Value,
}

impl<'a> MergePart<'a> {
    pub(super) fn from_wire(value: &'a Value) -> Self {
        let id = &value["id"];
        Self {
            id,
            name: &value["name"],
            size: &value["size"],
            entries: value["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| MergedEntry {
                    part_id: id,
                    path: &row["path"],
                    record_checksum: &row["recordChecksum"],
                    pipeline_flags: &row["pipelineFlags"],
                    payload_start: &row["payloadStart"],
                    compressed_size: &row["compressedSize"],
                    decompressed_size: &row["decompressedSize"],
                    payload_md5: &row["md5"],
                })
                .collect(),
        }
    }
}

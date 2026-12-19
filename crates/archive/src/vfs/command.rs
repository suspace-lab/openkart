//! VFS wire requests are decoded before accessing an archive owner.
use super::{crc32c, era_id, ingest, localized_paths, manifest, pack, sha256, Hash, ERAS};
use crate::{encode_reply, Owner, Result};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

type Field<T> = std::result::Result<T, &'static str>;

pub(crate) enum Command {
    BuildPack(Field<Vec<pack::Input>>),
    BuildManifest(Field<manifest::Tables>),
    OpenManifest,
    CloseManifest(u32),
    CloseRecipe(u32),
    LocalizedPaths(String),
    Manifest { id: u32, request: ManifestRequest },
}

pub(crate) enum ManifestRequest {
    Kind,
    List {
        view: View,
        prefix: String,
    },
    Mounts(View),
    Index {
        view: View,
        prefix: String,
    },
    Bindings {
        view: View,
        paths: Field<Vec<Option<String>>>,
    },
    Resolve {
        view: View,
        path: String,
        localized: bool,
    },
    Packlets,
    Blob(usize),
    LocalTableLength(usize),
    CheckPack {
        packlet: usize,
        verification: PackVerification,
    },
    DecodeSlice {
        blob: usize,
        entry: Field<Option<pack::Entry>>,
        supply: SliceSupply,
    },
    BuildRecipe(Field<ingest::Recipe>),
    OpenRecipe(Field<Hash>),
    Origins {
        recipe: u32,
        packlet: usize,
    },
    Transcode(usize),
    Unknown,
}

pub(crate) enum View {
    Classic(usize),
    Project,
    Unknown,
}

impl View {
    fn decode(name: &str) -> Self {
        if name == "project" {
            Self::Project
        } else {
            era_id(name).map_or(Self::Unknown, Self::Classic)
        }
    }

    fn index(self, manifest: &manifest::Manifest) -> Result<usize> {
        match (manifest.project, self) {
            (true, Self::Project) => Ok(0),
            (true, _) => Err("VFS_PROJECT_VIEW".into()),
            (false, Self::Classic(index)) => Ok(index),
            (false, _) => Err("VFS_ERA".into()),
        }
    }
}

pub(crate) enum PackVerification {
    Remote,
    Local,
    LocalTable { file_len: usize },
}

pub(crate) enum SliceSupply {
    Input,
    Cache,
}

fn field<T: DeserializeOwned>(value: Value, code: &'static str) -> Field<T> {
    serde_json::from_value(value).map_err(|_| code)
}

fn text(value: Value) -> String {
    if let Value::String(text) = value {
        text
    } else {
        String::new()
    }
}

impl Command {
    pub(crate) fn decode(op: &str, mut value: Value) -> Self {
        // Missing and non-u64 words decode as zero and handles use the low bits.
        // Keep that protocol at this boundary.
        let id = crate::u(&value, "id");
        let packlet = crate::n(&value, "packlet");
        let blob = crate::n(&value, "blob");
        let view = View::decode(crate::s(&value, "era"));
        // Preserve domain error order even when a descriptor failed decoding.
        // In particular a missing manifest wins over an invalid recipe, and
        // recipe bytes and binding are validated before its pack fingerprint.
        let request = match op {
            "vfsBuildPack" => return Self::BuildPack(field(value["entries"].take(), "WKPK_INPUT")),
            "vfsBuildManifest" => {
                return Self::BuildManifest(field(value["tables"].take(), "WKRM_TABLES"));
            }
            "vfsOpenManifest" => return Self::OpenManifest,
            "vfsCloseManifest" => return Self::CloseManifest(id),
            "vfsCloseRecipe" => return Self::CloseRecipe(id),
            "vfsLocalizedPaths" => return Self::LocalizedPaths(text(value["path"].take())),
            "vfsManifestKind" => ManifestRequest::Kind,
            "vfsList" => ManifestRequest::List {
                view,
                prefix: text(value["prefix"].take()),
            },
            "vfsMounts" => ManifestRequest::Mounts(view),
            "vfsIndex" => ManifestRequest::Index {
                view,
                prefix: text(value["prefix"].take()),
            },
            "vfsBindings" => ManifestRequest::Bindings {
                view,
                paths: match value["paths"].take() {
                    Value::Array(paths) => Ok(paths
                        .into_iter()
                        .map(|path| match path {
                            Value::String(path) => Some(path),
                            _ => None,
                        })
                        .collect()),
                    _ => Err("VFS_PATHS"),
                },
            },
            "vfsResolve" => ManifestRequest::Resolve {
                view,
                path: text(value["path"].take()),
                localized: value["localized"] != false,
            },
            "vfsPacklets" => ManifestRequest::Packlets,
            "vfsBlob" => ManifestRequest::Blob(blob),
            "vfsLocalTableLength" => ManifestRequest::LocalTableLength(packlet),
            "vfsCheckPack" => ManifestRequest::CheckPack {
                packlet,
                verification: if value["local"] == true {
                    PackVerification::Local
                } else {
                    PackVerification::Remote
                },
            },
            "vfsOpenLocalTable" => ManifestRequest::CheckPack {
                packlet,
                verification: PackVerification::LocalTable {
                    file_len: crate::n(&value, "fileLen"),
                },
            },
            "vfsDecodeSlice" | "vfsDecodeCachedSlice" => ManifestRequest::DecodeSlice {
                blob,
                entry: field(value["localEntry"].take(), "WKPK_ENTRY"),
                supply: if op == "vfsDecodeSlice" {
                    SliceSupply::Input
                } else {
                    SliceSupply::Cache
                },
            },
            "vfsBuildRecipe" => {
                ManifestRequest::BuildRecipe(field(value["recipe"].take(), "WKLM_INPUT"))
            }
            "vfsOpenRecipe" => {
                ManifestRequest::OpenRecipe(field(value["aaaSha256"].take(), "WKLM_PACK"))
            }
            "vfsOrigins" => ManifestRequest::Origins {
                recipe: crate::u(&value, "recipe"),
                packlet,
            },
            "vfsTranscode" => ManifestRequest::Transcode(packlet),
            _ => ManifestRequest::Unknown,
        };
        Self::Manifest { id, request }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BuiltPack {
    content_merkle_root: Hash,
    crc32c: Vec<u32>,
    entries: Vec<pack::Entry>,
    wire_sha256: Hash,
}

#[derive(Serialize)]
struct Mounts<'a> {
    count: usize,
    mounts: &'a [String],
}

#[derive(Serialize)]
struct Resolved<'a> {
    blob: u32,
    path: &'a str,
}

#[derive(Serialize)]
struct OpenedRecipe {
    era: &'static str,
    recipe: u32,
}

pub(crate) fn dispatch(owner: &mut Owner, command: Command, input: &[u8]) -> Result<Vec<u8>> {
    match command {
        Command::BuildPack(rows) => {
            let rows = rows?;
            let (bytes, entries) = pack::build(&rows, input, pack::encode_zstd)?;
            let content_merkle_root = pack::merkle_root(entries.iter().map(|entry| entry.sha256));
            let mut offset = 0;
            let crc32c = rows
                .iter()
                .map(|row| {
                    let end = offset + row.raw_len as usize;
                    let value = crc32c(&input[offset..end]);
                    offset = end;
                    value
                })
                .collect();
            let wire_sha256 = sha256(&bytes);
            owner.output = bytes;
            encode_reply(BuiltPack {
                content_merkle_root,
                crc32c,
                entries,
                wire_sha256,
            })
        }
        Command::BuildManifest(tables) => {
            owner.output = manifest::Manifest::from_tables(tables?)?.encode()?;
            encode_reply(())
        }
        Command::OpenManifest => {
            let manifest = manifest::Manifest::parse(input)?;
            owner.next = owner.next.checked_add(1).ok_or("VFS_HANDLE")?;
            owner.vfs_manifests.insert(owner.next, manifest);
            encode_reply(owner.next)
        }
        Command::CloseManifest(id) => {
            owner.vfs_recipes.retain(|_, (manifest, _)| *manifest != id);
            owner.vfs_manifests.remove(&id);
            owner.vfs_micro.close_manifest(id);
            encode_reply(())
        }
        Command::CloseRecipe(id) => {
            owner.vfs_recipes.remove(&id);
            encode_reply(())
        }
        Command::LocalizedPaths(path) => encode_reply(localized_paths(&path)),
        Command::Manifest { id, request } => dispatch_manifest(owner, id, request, input),
    }
}

fn dispatch_manifest(
    owner: &mut Owner,
    id: u32,
    request: ManifestRequest,
    input: &[u8],
) -> Result<Vec<u8>> {
    let manifest = owner.vfs_manifests.get(&id).ok_or("VFS_DISPOSED")?;
    use ManifestRequest::*;
    if manifest.project
        && matches!(
            request,
            BuildRecipe(_) | OpenRecipe(_) | Origins { .. } | Transcode(_)
        )
    {
        return Err("WKLM_PROJECT".into());
    }
    match request {
        Kind => encode_reply(if manifest.project {
            "project"
        } else {
            "classic"
        }),
        List { view, prefix } => {
            let era = view.index(manifest)?;
            let row = |(path, blob)| (path, blob, manifest.blobs[blob as usize].raw_len);
            let rows: Vec<_> = if prefix.is_empty() {
                manifest.entries(era).map(row).collect()
            } else {
                manifest
                    .prefix_entries(era, &prefix)
                    .map(|(path, blob, _)| row((path, blob)))
                    .collect()
            };
            encode_reply(rows)
        }
        Mounts(view) => {
            let (count, mounts) = manifest.mounts(view.index(manifest)?);
            encode_reply(self::Mounts { count, mounts })
        }
        Index { view, prefix } => {
            let era = view.index(manifest)?;
            if prefix.is_empty() {
                return Err("VFS_PREFIX".into());
            }
            let rows: Vec<_> = manifest
                .prefix_entries(era, &prefix)
                .map(|(path, blob, ordinal)| (path, manifest.blobs[blob as usize].raw_len, ordinal))
                .collect();
            encode_reply(rows)
        }
        Bindings { view, paths } => {
            let era = view.index(manifest)?;
            let rows: Vec<_> = paths?
                .into_iter()
                .map(|path| {
                    let (id, ordinal) = manifest.exact_binding(era, path.as_deref()?)?;
                    let blob = &manifest.blobs[id as usize];
                    Some((id, ordinal, blob.raw_len, blob.sha256))
                })
                .collect();
            encode_reply(rows)
        }
        Resolve {
            view,
            path,
            localized,
        } => {
            let (path, blob) = manifest.resolve(view.index(manifest)?, &path, localized)?;
            encode_reply(Resolved { path, blob })
        }
        Packlets => encode_reply(&manifest.packlets),
        Blob(ordinal) => encode_reply(manifest.blobs.get(ordinal).ok_or("WKRM_BLOB_ID")?),
        LocalTableLength(packlet) => {
            encode_reply(pack::payload_start(manifest.pack_members(packlet)?.len())?)
        }
        CheckPack {
            packlet,
            verification,
        } => {
            let row = manifest.packlets.get(packlet).ok_or("WKRM_PACKLET_ID")?;
            let wire = matches!(verification, PackVerification::Remote).then_some(row.wire_sha256);
            let pack = match verification {
                PackVerification::LocalTable { file_len } => {
                    pack::Pack::local_table(input, file_len, row.content_merkle_root)?
                }
                _ => pack::Pack::parse(input, Some(row.content_merkle_root), wire)?,
            };
            let members = manifest.pack_members(packlet)?;
            if pack.entries.len() != members.len()
                || pack.entries.iter().zip(members).any(|(entry, &blob_id)| {
                    let entry_for_blob = manifest.blobs[blob_id].entry();
                    if wire.is_some() {
                        entry_for_blob != *entry
                    } else {
                        entry_for_blob.raw_len != entry.raw_len
                            || entry_for_blob.sha256 != entry.sha256
                    }
                })
            {
                return Err("WKPK_ENTRY_IDENTITY".into());
            }
            encode_reply(pack.entries)
        }
        DecodeSlice {
            blob,
            entry,
            supply,
        } => {
            let blob = manifest.blobs.get(blob).ok_or("WKRM_BLOB_ID")?;
            let mut indexed = blob.entry();
            if let Some(local) = entry? {
                if indexed.sha256 != local.sha256 || indexed.raw_len != local.raw_len {
                    return Err("WKPK_ENTRY_IDENTITY".into());
                }
                indexed = local;
            }
            let micro_key = (id, blob.packlet_id as usize, indexed.offset);
            owner.output = pack::decode(
                input,
                &indexed,
                blob.entry_index,
                Some(blob.crc32c),
                matches!(supply, SliceSupply::Input),
                Some((&mut owner.vfs_micro, micro_key)),
            )?;
            encode_reply(())
        }
        BuildRecipe(recipe) => {
            owner.output = recipe?.encode(manifest)?;
            encode_reply(())
        }
        OpenRecipe(fingerprint) => {
            let recipe = ingest::Recipe::parse(input)?;
            recipe.validate(manifest)?;
            if fingerprint? != recipe.aaa_sha256 {
                return Err("WKLM_PACK".into());
            }
            let era = ERAS[recipe.era as usize];
            owner.next = owner.next.checked_add(1).ok_or("VFS_HANDLE")?;
            owner.vfs_recipes.insert(owner.next, (id, recipe));
            encode_reply(OpenedRecipe {
                era,
                recipe: owner.next,
            })
        }
        Origins { recipe, packlet } => {
            let (manifest_id, recipe) = owner.vfs_recipes.get(&recipe).ok_or("VFS_DISPOSED")?;
            if *manifest_id != id {
                return Err("WKLM_MANIFEST".into());
            }
            encode_reply(recipe.origins_for(manifest, packlet)?)
        }
        Transcode(packlet) => {
            owner.output = ingest::transcode(manifest, packlet, input)?;
            encode_reply(())
        }
        Unknown => Err("RESOURCE_ARCHIVE_OPERATION".into()),
    }
}

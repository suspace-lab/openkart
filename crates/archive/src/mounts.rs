//! Pack-folder mounting and resource index validation.
use super::*;

pub(super) fn attr<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|a| s(a, "name") == key)
        .and_then(|a| a["value"].as_str())
}
fn number(text: &str) -> Option<f64> {
    if text.trim().is_empty() {
        Some(0.0)
    } else {
        text.trim().parse::<f64>().ok()
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackMount<'a> {
    pub file_name: &'a str,
    pub key: u32,
    pub mount_path: String,
    pub media_size: Option<f64>,
    pub data_hash: Option<u32>,
}

pub(super) struct PackFolder<'a> {
    pub(super) name: Option<&'a str>,
    children: Vec<PackEntry<'a>>,
}

enum PackEntry<'a> {
    Folder(PackFolder<'a>),
    Archive(ArchiveMount<'a>),
}

struct ArchiveMount<'a> {
    file_name: &'a str,
    name: &'a str,
    key: Option<&'a str>,
    data_hash: Option<&'a str>,
    media_size: Option<&'a str>,
}

impl<'a> PackFolder<'a> {
    pub(super) fn from_wire(node: &'a Value) -> Self {
        Self {
            name: attr(node, "name"),
            children: node["children"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|child| match s(child, "name") {
                    "PackFolder" => Some(PackEntry::Folder(Self::from_wire(child))),
                    "RhoFolder" => Some(PackEntry::Archive(ArchiveMount {
                        file_name: attr(child, "fileName").unwrap_or(""),
                        name: attr(child, "name").unwrap_or(""),
                        key: attr(child, "key"),
                        data_hash: attr(child, "dataHash"),
                        media_size: attr(child, "mediaSize"),
                    })),
                    _ => None,
                })
                .collect(),
        }
    }

    pub(super) fn region(&self) -> &'a str {
        self.children
            .iter()
            .find_map(|child| match child {
                PackEntry::Folder(folder) if folder.name == Some("zeta") => Some(folder),
                _ => None,
            })
            .and_then(|zeta| {
                zeta.children.iter().find_map(|child| match child {
                    PackEntry::Folder(folder) => {
                        folder.name.filter(|r| ["cn", "kr", "tw"].contains(r))
                    }
                    PackEntry::Archive(_) => None,
                })
            })
            .unwrap_or("unknown")
    }
}

pub(super) fn mounts<'a>(
    node: &PackFolder<'a>,
    parent: &str,
    depth: usize,
    out: &mut Vec<PackMount<'a>>,
) -> Result<()> {
    if depth > 1024 {
        return Err(err("AAA_DEPTH"));
    }
    for child in &node.children {
        match child {
            PackEntry::Folder(child) => {
                let name = child.name.unwrap_or("");
                if !name.is_empty() && !safe_part(name) {
                    return Err(err("AAA_UNSAFE_PATH"));
                }
                let folder = if depth == 0 && !name.is_empty() && !name.ends_with('_') {
                    format!("{}_", name)
                } else {
                    name.into()
                };
                mounts(child, &join(parent, &folder), depth + 1, out)?;
            }
            PackEntry::Archive(child) => {
                let file = child.file_name;
                if !safe_part(file) || file.contains(':') {
                    return Err(err("AAA_UNSAFE_FILENAME"));
                }
                let name = child.name;
                if !name.is_empty() && !safe_part(name) {
                    return Err(err("AAA_UNSAFE_PATH"));
                }
                let key = child
                    .key
                    .map_or(0., |text| number(text).unwrap_or(f64::NAN));
                if !key.is_finite() || key.fract() != 0.0 || key < 0.0 || key > u32::MAX as f64 {
                    return Err(err("AAA_BAD_ARCHIVE_KEY"));
                }
                let hash = child.data_hash.and_then(number);
                if child.data_hash.is_some()
                    && hash
                        .map(|h| {
                            !h.is_finite() || h.fract() != 0.0 || h < 0.0 || h > u32::MAX as f64
                        })
                        .unwrap_or(true)
                {
                    return Err(err("AAA_BAD_DATA_HASH"));
                }
                let size = child.media_size.and_then(number).filter(|s| s.is_finite());
                out.push(PackMount {
                    file_name: file,
                    key: key as u32,
                    mount_path: join(parent, name),
                    media_size: size,
                    data_hash: hash.map(|h| h as u32),
                });
            }
        }
    }
    Ok(())
}
pub(super) fn part_name(name: &str) -> Option<(String, u32)> {
    let lower = name.to_lowercase();
    if !lower.ends_with(".rho5") {
        return None;
    }
    let at = name.rfind('_')?;
    let group = &name[..at];
    let digits = &name[at + 1..name.len() - 5];
    if !group.to_lowercase().starts_with("datapack")
        || group.len() <= 8
        || !group[8..].bytes().all(|b| b.is_ascii_digit())
        || digits.len() != 5
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((group.into(), digits.parse().ok()?))
}
pub(super) fn filename(name: Option<&str>) -> Result<String> {
    let name = name.ok_or_else(|| err("RESOURCE_FILENAME"))?;
    let lower = name.to_lowercase();
    if !(lower == "aaa.pk"
        || lower.ends_with(".rho") && name.len() > 4 && !name.contains('/') && !name.contains('\\')
        || part_name(name).is_some())
    {
        return Err(err("RESOURCE_FILENAME"));
    }
    Ok(name.into())
}
pub(super) fn resource_size(size: Option<f64>) -> Result<f64> {
    let size = size.ok_or_else(|| err("RESOURCE_SIZE"))?;
    if !size.is_finite() || size <= 0.0 || size.fract() != 0.0 || size > 9007199254740991.0 {
        return Err(err("RESOURCE_SIZE"));
    }
    Ok(size)
}
pub(super) fn resource_mtime(time: Option<f64>) -> Result<f64> {
    let time = time.ok_or_else(|| err("RESOURCE_MTIME"))?;
    if !time.is_finite() || time < 0.0 {
        return Err(err("RESOURCE_MTIME"));
    }
    Ok(time)
}
pub(super) fn sha(sha: Option<&str>) -> Result<String> {
    let sha = sha.ok_or_else(|| err("RESOURCE_SHA256"))?;
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(err("RESOURCE_SHA256"));
    }
    Ok(sha.to_lowercase())
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ResourceFile {
    name: String,
    size: f64,
    mtime_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}

pub(super) fn resource_file(v: &Value, revision: bool) -> Result<ResourceFile> {
    if !v.is_object() {
        return Err(err("RESOURCE_FILE"));
    }
    Ok(ResourceFile {
        name: filename(v["name"].as_str())?,
        size: resource_size(v["size"].as_f64())?,
        mtime_ms: resource_mtime(v["mtimeMs"].as_f64())?,
        sha256: revision.then(|| sha(v["sha256"].as_str())).transpose()?,
    })
}
pub(super) fn resource_files(v: &Value, revision: bool) -> Result<Vec<ResourceFile>> {
    let list = v
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or_else(|| err("RESOURCE_FILES"))?;
    let mut names = HashSet::new();
    let mut out = Vec::new();
    for v in list {
        let file = resource_file(v, revision)?;
        if !names.insert(file.name.to_lowercase()) {
            return Err(err("RESOURCE_DUPLICATE_CONTAINER"));
        }
        out.push(file);
    }
    Ok(out)
}
pub(crate) fn resource_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 81
        && version
            .bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_alphanumeric() || i > 0 && [b'.', b'_', b'-'].contains(&b))
}

#[derive(Serialize)]
pub(super) struct ResourceManifest<'a> {
    pub(super) version: &'a str,
    pub(super) files: Vec<ResourceFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) revision: Option<&'a str>,
}

impl<'a> ResourceManifest<'a> {
    pub(super) fn read(value: &'a Value, revisioned: bool) -> Result<Self> {
        if !value.is_object() {
            return Err(err("RESOURCE_MANIFEST"));
        }
        let version = value["version"]
            .as_str()
            .filter(|value| resource_version(value))
            .ok_or_else(|| err("RESOURCE_VERSION"))?;
        let revision = value["revision"].as_str();
        if revisioned {
            sha(revision).map_err(|_| err("RESOURCE_REVISION"))?;
        }
        Ok(Self {
            version,
            files: resource_files(&value["files"], revisioned)?,
            revision: revision.filter(|_| revisioned),
        })
    }
}

pub(super) struct ResourceIndex<'a> {
    pub(super) object: bool,
    pub(super) rho: bool,
    pub(super) rho5: bool,
    pub(super) version: Option<&'a str>,
    pub(super) revision: Option<&'a str>,
}

impl<'a> ResourceIndex<'a> {
    pub(super) fn read(value: &'a Value) -> Self {
        Self {
            object: value["object"] == true,
            rho: value["rho"] == true,
            rho5: value["rho5"] == true,
            version: value["version"].as_str(),
            revision: value["revision"].as_str(),
        }
    }

    pub(super) fn validate(&self, expected: Option<ExpectedResourceIndex<'_>>) -> Result<()> {
        if !self.object {
            return Err(err("RESOURCE_INDEX"));
        }
        let valid_version = if expected.is_some() {
            self.version.is_some_and(resource_version) && sha(self.revision).is_ok()
        } else {
            self.version.is_some_and(resource_version)
        };
        if !valid_version {
            return Err(err("RESOURCE_INDEX"));
        }
        if !self.rho || !self.rho5 {
            return Err(err("RESOURCE_INDEX_CONTENT"));
        }
        if expected.is_some_and(|expected| {
            self.version != expected.version || self.revision != expected.revision
        }) {
            return Err(err("RESOURCE_INDEX_REVISION"));
        }
        Ok(())
    }
}

pub(super) struct ExpectedResourceIndex<'a> {
    pub(super) version: Option<&'a str>,
    pub(super) revision: Option<&'a str>,
}

/// Resolve archive paths and keys declared by a decoded pack manifest.
pub fn pack_mounts(root: &Value) -> Result<Vec<PackMount<'_>>> {
    let mut out = Vec::new();
    mounts(&PackFolder::from_wire(root), "", 0, &mut out)?;
    Ok(out)
}

/// Localized region declared by a decoded pack manifest, or `"unknown"`.
pub fn pack_region(root: &Value) -> String {
    PackFolder::from_wire(root).region().to_owned()
}

/// Split a supplemental RHO5 part file name into its group and numeric part.
pub fn rho5_part_name(name: &str) -> Option<(String, u32)> {
    part_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_and_supplemental_part_names_are_recognized_case_insensitively() {
        let root = json!({"name":"PackFolder","attributes":[{"name":"name","value":"Pack"}],"children":[
            {"name":"PackFolder","attributes":[{"name":"name","value":"zeta"}],"children":[
                {"name":"PackFolder","attributes":[{"name":"name","value":"cn"}],"children":[]}
            ]}
        ]});
        assert_eq!(pack_region(&root), "cn");
        assert_eq!(pack_region(&json!({})), "unknown");
        assert_eq!(
            rho5_part_name("DataPack2_00013.rho5"),
            Some(("DataPack2".into(), 13))
        );
        assert_eq!(
            rho5_part_name("datapack1_00000.RHO5"),
            Some(("datapack1".into(), 0))
        );
        assert_eq!(rho5_part_name("DataPack2_00013.rho"), None);
        assert_eq!(rho5_part_name("DataPackA_00013.rho5"), None);
    }
}

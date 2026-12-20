//! Application library view of the shared resource index. These rules preserve
//! first-path, exact-path, alias and localized-token ordering; account,
//! content and session selection and all byte I/O remain outside this owner.
use std::collections::HashSet;

#[cfg(test)]
use super::json;
use super::{encode_reply, s, safe_path, Lookup, LookupEntry, Result, Value};
use serde::Serialize;
mod pack;
pub(super) use pack::State as PackState;
const PREFIX_CACHE_KEYS: usize = 256;
const PREFIX_CACHE_BYTES: usize = 2 * 1024 * 1024;

/// Ordered UI resource eras. The legacy era uses the empty namespace; each
/// later era routes through its own fallback namespace.
enum EraScope {
    Legacy,
    Era1,
    Era2,
    Era3,
    Era4,
    Era5,
}

impl EraScope {
    fn read(era: &str) -> Result<Self> {
        Ok(match era {
            "legacy" => Self::Legacy,
            "era1" => Self::Era1,
            "era2" => Self::Era2,
            "era3" => Self::Era3,
            "era4" => Self::Era4,
            "era5" => Self::Era5,
            _ => return Err("Invalid UI era scope".into()),
        })
    }

    fn namespace(&self) -> &'static str {
        match self {
            Self::Legacy => "",
            Self::Era1 => "ui-era-1",
            Self::Era2 => "ui-era-2",
            Self::Era3 => "ui-era-3",
            Self::Era4 => "ui-era-4",
            Self::Era5 => "ui-era-5",
        }
    }

    fn route(&self, path: &str) -> Result<String> {
        if !safe_path(path) || path.contains(':') {
            return Err("Invalid UI era resource path".into());
        }
        Ok(super::join(self.namespace(), path))
    }
}
/// Application prefixes use folded virtual paths, exclude the prefix itself,
/// and remove exactly one trailing slash. Generic canonical prefixes differ.
#[derive(Default)]
pub(super) struct PrefixCache {
    entries: std::collections::HashMap<String, Vec<usize>>,
    retained_bytes: usize,
    order: std::collections::VecDeque<String>,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: usize,
}
impl PrefixCache {
    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.retained_bytes = 0;
    }
    fn insert(&mut self, prefix: String, ordinals: Vec<usize>) {
        // Charge allocated String/Vec capacity, including spare Vec slots.
        // The hash table separately retains at most PREFIX_CACHE_KEYS entries.
        let Some(bytes) = ordinals
            .capacity()
            .checked_mul(std::mem::size_of::<usize>())
            .and_then(|bytes| bytes.checked_add(prefix.capacity()))
            .and_then(|bytes| bytes.checked_add(prefix.len()))
        else {
            return;
        };
        if bytes > PREFIX_CACHE_BYTES {
            return;
        }
        while self.entries.len() >= PREFIX_CACHE_KEYS
            || self.retained_bytes + bytes > PREFIX_CACHE_BYTES
        {
            let oldest = self.order.pop_front().unwrap();
            let (key, rows) = self.entries.remove_entry(&oldest).unwrap();
            self.retained_bytes -=
                oldest.len() + key.capacity() + rows.capacity() * std::mem::size_of::<usize>();
        }
        self.retained_bytes += bytes;
        self.order.push_back(prefix.clone());
        self.entries.insert(prefix, ordinals);
    }
}
fn lower(v: &str) -> String {
    v.to_lowercase()
}

#[cfg(test)]
mod prefix_cache_tests {
    use super::*;

    fn prefix(lookup: &mut Lookup, path: &str) -> Value {
        query(lookup, &json!({"kind":"applicationPrefix","path":path})).unwrap()
    }

    #[test]
    fn folded_virtual_paths_preserve_order_duplicates_and_separate_generic_cache() {
        let mut lookup = Lookup::new(
            [
                json!({"virtualPath":"GUI_/Font/A.bml","canonicalPath":"else/a"}),
                json!({"virtualPath":"gui_/font/a.bml","canonicalPath":"else/b"}),
                json!({"virtualPath":"gui_/font","canonicalPath":"gui_/font"}),
                json!({"virtualPath":"gui_/font//nested.bml"}),
                json!({"virtualPath":"gui_/font/atlas.png"}),
                json!({"virtualPath":"İ/one"}),
            ]
            .iter()
            .map(LookupEntry::from_wire)
            .collect(),
            HashSet::new(),
        );
        let expected = json!([0, 1, 3, 4]);
        assert_eq!(prefix(&mut lookup, "GUI_/FONT/"), expected);
        assert_eq!(lookup.application_prefix.misses, 1);
        let mut returned = prefix(&mut lookup, "gui_/font");
        returned.as_array_mut().unwrap().clear();
        assert_eq!(prefix(&mut lookup, "gui_/font"), expected);
        assert_eq!(lookup.application_prefix.hits, 2);
        assert_eq!(prefix(&mut lookup, "gui_/font//"), json!([3]));
        assert_eq!(prefix(&mut lookup, "i\u{307}"), json!([5]));
        assert_eq!(prefix(&mut lookup, ""), json!([]));
        assert_eq!(
            lookup
                .query_wire(&json!({"kind":"prefix","path":"gui_/font"}))
                .unwrap(),
            json!([2, 3, 4])
        );
        assert_eq!(prefix(&mut lookup, "gui_/font"), expected);
        let mut other = Lookup::default();
        assert_eq!(prefix(&mut other, "gui_/font"), json!([]));
    }

    #[test]
    fn append_validates_every_row_before_publishing() {
        let mut lookup = Lookup::default();
        assert_eq!(prefix(&mut lookup, "folder"), json!([]));
        assert_eq!(prefix(&mut lookup, "empty"), json!([]));
        let result = query(
            &mut lookup,
            &json!({"kind":"applicationAppend","index":{
                "mount":{"fileName":"test.rho"},"files":[{"path":"folder/A"},
                {"path":"FOLDER/a"},{"path":"empty/B"},null,{"path":"folder/unreached"}]
            }}),
        )
        .unwrap();
        assert_eq!(result["entries"], json!([]));
        assert_eq!(result["error"]["code"], "INVALID_RESOURCE_INDEX");
        assert_eq!(prefix(&mut lookup, "folder"), json!([]));
        assert_eq!(prefix(&mut lookup, "empty"), json!([]));
        let valid = query(
            &mut lookup,
            &json!({"kind":"applicationAppend","index":{
                "mount":{"fileName":"test.rho"},"files":[{"path":"folder/A","archiveBlock":{"index":7,"mtime":-0.0}},
                {"path":"FOLDER/a"},{"path":"empty/B"}]
            }}),
        )
        .unwrap();
        assert_eq!(valid["entries"].as_array().unwrap().len(), 2);
        assert_eq!(valid["error"], Value::Null);
        assert_eq!(valid["entries"][0]["entry"]["archiveBlock"]["index"], 7);
        assert_eq!(
            valid["entries"][0]["entry"]["archiveBlock"]["mtime"]
                .as_f64()
                .unwrap()
                .to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(prefix(&mut lookup, "folder"), json!([0]));
        assert_eq!(prefix(&mut lookup, "empty"), json!([1]));
    }

    #[test]
    fn cache_budget_counts_spare_capacity_and_rolls_over_without_changing_results() {
        let mut lookup = Lookup::default();
        for index in 0..=PREFIX_CACHE_KEYS {
            assert_eq!(prefix(&mut lookup, &format!("miss/{index}")), json!([]));
            assert!(lookup.application_prefix.entries.len() <= PREFIX_CACHE_KEYS);
            assert!(lookup.application_prefix.retained_bytes <= PREFIX_CACHE_BYTES);
        }
        assert_eq!(lookup.application_prefix.entries.len(), PREFIX_CACHE_KEYS);
        prefix(&mut lookup, "miss/1");
        let misses = lookup.application_prefix.misses;
        prefix(&mut lookup, "miss/0");
        assert_eq!(lookup.application_prefix.misses, misses + 1);
        assert!(lookup.application_prefix.entries.contains_key("miss/1/"));
        let mut oversized =
            Vec::with_capacity(PREFIX_CACHE_BYTES / std::mem::size_of::<usize>() + 1);
        oversized.push(0);
        lookup
            .application_prefix
            .insert("oversized/".into(), oversized);
        assert!(!lookup.application_prefix.entries.contains_key("oversized/"));
        assert!(lookup.application_prefix.retained_bytes <= PREFIX_CACHE_BYTES);
        lookup.application_prefix.clear();
        let capacity = PREFIX_CACHE_BYTES / std::mem::size_of::<usize>() / 2 + 1;
        lookup
            .application_prefix
            .insert("first/".into(), Vec::with_capacity(capacity));
        lookup
            .application_prefix
            .insert("second/".into(), Vec::with_capacity(capacity));
        assert!(!lookup.application_prefix.entries.contains_key("first/"));
        assert!(lookup.application_prefix.entries.contains_key("second/"));
        assert!(lookup.application_prefix.retained_bytes <= PREFIX_CACHE_BYTES);
    }
}
fn get(l: &Lookup, path: &str) -> Option<usize> {
    l.by_path.get(&lower(path)).copied()
}
fn resource_variants(token: &str, extensions: &[Option<&str>]) -> Vec<String> {
    let bml = extensions == [Some("bml")];
    let token = if bml {
        token.strip_suffix(".bml").unwrap_or(token)
    } else {
        token
    };
    if let Some(stem) = token.strip_suffix("@zz") {
        vec![format!("{stem}@cn"), token.into()]
    } else if token.contains('@') {
        vec![token.into()]
    } else if bml {
        vec![format!("{token}@cn"), format!("{token}@zz"), token.into()]
    } else {
        vec![format!("{token}@cn"), token.into(), format!("{token}@zz")]
    }
}
fn vfs_resource_variants<'a>(
    token: &'a str,
    extensions: &[Option<&str>],
) -> (Vec<String>, Option<&'a str>) {
    let (stem, explicit_extension) = match token.rsplit_once('.') {
        Some((stem, extension))
            if extensions
                .iter()
                .flatten()
                .any(|name| name.eq_ignore_ascii_case(extension)) =>
        {
            (stem, Some(extension))
        }
        _ => (token, None),
    };
    let stem = stem
        .strip_suffix("@cn")
        .or_else(|| stem.strip_suffix("@zz"))
        .unwrap_or(stem);
    if stem.rsplit('/').next().unwrap_or(stem).contains('@') {
        return (vec![stem.into()], explicit_extension);
    }
    (
        vec![format!("{stem}@cn"), format!("{stem}@zz"), stem.into()],
        explicit_extension,
    )
}
struct ResourcePaths<'a> {
    roots: Vec<&'a str>,
    extensions: Vec<Option<&'a str>>,
}

impl<'a> ResourcePaths<'a> {
    fn from_wire(value: &'a Value) -> Self {
        let strings = |key| {
            value[key]
                .as_array()
                .into_iter()
                .flatten()
                .map(Value::as_str)
        };
        Self {
            roots: strings("roots").map(|path| path.unwrap_or("")).collect(),
            extensions: strings("extensions").collect(),
        }
    }

    fn candidates(
        &'a self,
        variants: &'a [String],
        explicit_extension: Option<&'a str>,
    ) -> impl Iterator<Item = String> + 'a {
        self.roots.iter().flat_map(move |root| {
            variants.iter().flat_map(move |variant| {
                self.extensions.iter().filter_map(move |extension| {
                    let extension = extension.unwrap_or("");
                    if explicit_extension.is_some_and(|name| !name.eq_ignore_ascii_case(extension))
                    {
                        return None;
                    }
                    let suffix = format!(".{extension}");
                    Some(format!(
                        "{root}/{variant}{}",
                        if variant.ends_with(&suffix) {
                            ""
                        } else {
                            &suffix
                        }
                    ))
                })
            })
        })
    }
}
fn directory(path: &str) -> &str {
    path.rfind('/').map(|i| &path[..i + 1]).unwrap_or("")
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AppendedResource<'a> {
    name: &'a str,
    extension: String,
    canonical_path: &'a str,
    virtual_path: &'a str,
    source_kind: &'static str,
    source_name: &'a str,
    container_id: String,
    absence_authoritative: bool,
    #[serde(flatten)]
    extensions: std::collections::BTreeMap<&'a str, &'a Value>,
    #[serde(skip)]
    virtual_entry: bool,
    #[serde(skip)]
    physical_source_names: Option<Vec<String>>,
}

impl<'a> AppendedResource<'a> {
    fn from_index(row: IndexFile<'a>, source: &'a str) -> Self {
        Self {
            name: row.path.rsplit('/').next().unwrap_or(""),
            extension: row.path.rsplit('.').next().unwrap_or("").to_lowercase(),
            canonical_path: row.path,
            virtual_path: row.path,
            source_kind: "rho",
            source_name: source,
            container_id: format!("rho:{}", lower(source)),
            absence_authoritative: true,
            virtual_entry: row.virtual_entry,
            physical_source_names: row.physical_source_names,
            extensions: row.extensions,
        }
    }

    fn entry(&self) -> LookupEntry {
        LookupEntry {
            virtual_path: self.virtual_path.into(),
            canonical_path: Some(self.canonical_path.into()),
            name: self.name.into(),
            extension: self.extension.clone(),
            source_kind: Some(self.source_kind.into()),
            source_name: Some(self.source_name.into()),
            physical_source_names: self.physical_source_names.clone(),
            container_id: Some(self.container_id.clone()),
            virtual_entry: self.virtual_entry,
            absence_authoritative: self.absence_authoritative,
        }
    }
}

#[derive(serde::Serialize)]
struct ResourceAppendRow<'a> {
    ordinal: usize,
    entry: AppendedResource<'a>,
}

#[derive(serde::Serialize)]
struct ResourceAppendError {
    code: &'static str,
    message: &'static str,
}

#[derive(serde::Serialize)]
struct ResourceAppend<'a> {
    entries: Vec<ResourceAppendRow<'a>>,
    error: Option<ResourceAppendError>,
}

struct ResourceAddition<'a> {
    folded_path: String,
    entry: AppendedResource<'a>,
}

impl<'a> ResourceAppend<'a> {
    fn invalid(message: &'static str) -> Self {
        Self {
            entries: Vec::new(),
            error: Some(ResourceAppendError {
                code: "INVALID_RESOURCE_INDEX",
                message,
            }),
        }
    }

    fn publish(lookup: &mut Lookup, additions: Vec<ResourceAddition<'a>>) -> Self {
        let mut entries = Vec::with_capacity(additions.len());
        for ResourceAddition { folded_path, entry } in additions {
            let ordinal = lookup.entries.len();
            lookup.entries.push(entry.entry());
            lookup.by_path.insert(folded_path.clone(), ordinal);
            lookup
                .canonical
                .entry(folded_path)
                .or_default()
                .push(ordinal);
            lookup
                .exact
                .entry(entry.canonical_path.into())
                .or_default()
                .push(ordinal);
            entries.push(ResourceAppendRow { ordinal, entry });
        }
        lookup.prefix.clear();
        lookup.application_prefix.clear();
        Self {
            entries,
            error: None,
        }
    }
}

struct ResourceAppendRequest<'a> {
    source: &'a str,
    files: Vec<IndexFile<'a>>,
}

struct IndexFile<'a> {
    path: &'a str,
    virtual_entry: bool,
    physical_source_names: Option<Vec<String>>,
    extensions: std::collections::BTreeMap<&'a str, &'a Value>,
}

impl<'a> ResourceAppendRequest<'a> {
    fn from_wire(index: &'a Value) -> std::result::Result<Self, &'static str> {
        let files = index["files"]
            .as_array()
            .ok_or("Resource index files must be an array")?;
        let source = index["mount"]["fileName"]
            .as_str()
            .ok_or("Resource index mount must have a file name")?;
        let files = files
            .iter()
            .map(IndexFile::from_wire)
            .collect::<std::result::Result<_, _>>()?;
        Ok(Self { source, files })
    }

    fn additions(self, lookup: &Lookup) -> Vec<ResourceAddition<'a>> {
        let mut additions = Vec::new();
        let mut paths = HashSet::new();
        for file in self.files {
            let folded_path = lower(file.path);
            if lookup.by_path.contains_key(&folded_path) || !paths.insert(folded_path.clone()) {
                continue;
            }
            additions.push(ResourceAddition {
                folded_path,
                entry: AppendedResource::from_index(file, self.source),
            });
        }
        additions
    }
}

impl<'a> IndexFile<'a> {
    fn from_wire(wire: &'a Value) -> std::result::Result<Self, &'static str> {
        const BUILT: [&str; 8] = [
            "name",
            "extension",
            "canonicalPath",
            "virtualPath",
            "sourceKind",
            "sourceName",
            "containerId",
            "absenceAuthoritative",
        ];
        let path = wire["path"]
            .as_str()
            .filter(|path| safe_path(path))
            .ok_or("Resource index file must have a valid path")?;
        let extensions = wire
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| !BUILT.contains(&key.as_str()))
            .map(|(key, value)| (key.as_str(), value))
            .collect();
        Ok(Self {
            path,
            virtual_entry: wire["virtual"] == true,
            physical_source_names: wire["physicalSourceNames"].as_array().map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            }),
            extensions,
        })
    }
}

enum ApplicationRequest<'a> {
    MapEntry(&'a str),
    Exact(&'a str),
    Sibling {
        path: &'a str,
        names: Vec<&'a str>,
    },
    TrackConfig(&'a str),
    Xml(&'a str),
    Resolve {
        token: &'a str,
        paths: ResourcePaths<'a>,
    },
}

impl<'a> ApplicationRequest<'a> {
    fn read(wire: &'a Value) -> Result<Self> {
        let path = s(wire, "path");
        Ok(match s(wire, "kind") {
            "applicationMapGet" => Self::MapEntry(path),
            "applicationExact" => Self::Exact(path),
            "applicationSibling" => Self::Sibling {
                path,
                names: wire["names"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|name| name.as_str().unwrap_or(""))
                    .collect(),
            },
            "applicationTrackConfig" => Self::TrackConfig(path),
            "applicationXml" => Self::Xml(path),
            "applicationResolve" => Self::Resolve {
                token: s(wire, "token"),
                paths: ResourcePaths::from_wire(wire),
            },
            _ => return Err("RESOURCE_APPLICATION_QUERY".into()),
        })
    }
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum ApplicationReply<'a> {
    Entry(Option<usize>),
    TrackConfig {
        model: usize,
        config: Option<usize>,
        binary: bool,
    },
    Xml {
        binary: bool,
        path: &'a str,
    },
}

pub(super) struct ApplicationQuery<'a>(ApplicationQueryKind<'a>);

enum ApplicationQueryKind<'a> {
    Pack(pack::Query<'a>),
    Append(std::result::Result<ResourceAppendRequest<'a>, &'static str>),
    Prefix(&'a str),
    Lookup(Result<ApplicationRequest<'a>>),
}

impl<'a> ApplicationQuery<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        Self(match s(wire, "kind") {
            kind if kind.starts_with("applicationPack") => {
                ApplicationQueryKind::Pack(pack::Query::from_wire(wire))
            }
            "applicationAppend" => {
                ApplicationQueryKind::Append(ResourceAppendRequest::from_wire(&wire["index"]))
            }
            "applicationPrefix" => ApplicationQueryKind::Prefix(s(wire, "path")),
            _ => ApplicationQueryKind::Lookup(ApplicationRequest::read(wire)),
        })
    }

    pub(super) fn dispatch(self, lookup_table: &mut Lookup) -> Result<Vec<u8>> {
        match self.0 {
            ApplicationQueryKind::Pack(request) => request.dispatch(lookup_table),
            ApplicationQueryKind::Append(request) => {
                let reply = match request {
                    Ok(request) => {
                        let additions = request.additions(lookup_table);
                        ResourceAppend::publish(lookup_table, additions)
                    }
                    Err(message) => ResourceAppend::invalid(message),
                };
                encode_reply(reply)
            }
            ApplicationQueryKind::Prefix(path) => {
                prefix(lookup_table, path, |rows| encode_reply(rows))
            }
            ApplicationQueryKind::Lookup(request) => encode_reply(lookup(lookup_table, request?)?),
        }
    }
}

#[cfg(test)]
fn query(l: &mut Lookup, wire: &Value) -> Result<Value> {
    let reply = ApplicationQuery::from_wire(wire).dispatch(l)?;
    Ok(serde_json::from_slice::<Value>(&reply).unwrap()["value"].take())
}

fn lookup<'a>(l: &'a mut Lookup, request: ApplicationRequest<'a>) -> Result<ApplicationReply<'a>> {
    Ok(match request {
        ApplicationRequest::MapEntry(path) => ApplicationReply::Entry(l.by_path.get(path).copied()),
        ApplicationRequest::Exact(path) => ApplicationReply::Entry(
            get(l, path).filter(|i| l.entries[*i].canonical_path.as_deref().unwrap_or("") == path),
        ),
        ApplicationRequest::Sibling { path, names } => {
            let selected = names
                .into_iter()
                .find_map(|name| get(l, &format!("{}{}", directory(path), name)));
            ApplicationReply::Entry(selected)
        }
        ApplicationRequest::TrackConfig(path) => {
            let model =
                get(l, path).ok_or_else(|| format!("track model is not mounted: {}", path))?;
            let model_entry = &l.entries[model];
            let folder = directory(&model_entry.virtual_path);
            let candidates = ["track.bml", "track.xml"]
                .iter()
                .filter_map(|name| get(l, &format!("{}{}", folder, name)))
                .filter(|id| l.entries[*id].container_id == model_entry.container_id)
                .collect::<Vec<_>>();
            if candidates.len() > 1 {
                return Err(format!(
                    "track container has multiple configurations: {}",
                    path
                ));
            }
            let config = candidates.first().copied();
            ApplicationReply::TrackConfig {
                model,
                config,
                binary: config.is_some_and(|id| l.entries[id].extension == "bml"),
            }
        }
        ApplicationRequest::Xml(path) => {
            let alias = get(l, path).or_else(|| {
                path.to_lowercase()
                    .ends_with(".xml")
                    .then(|| get(l, &format!("{}.bml", &path[..path.len() - 4])))
                    .flatten()
            });
            let binary = alias.is_some_and(|id| l.entries[id].extension == "bml");
            ApplicationReply::Xml {
                binary,
                path: if binary {
                    &l.entries[alias.unwrap()].virtual_path
                } else {
                    path
                },
            }
        }
        ApplicationRequest::Resolve { token, paths } => {
            let selected = if token.is_empty() {
                None
            } else {
                let variants = resource_variants(token, &paths.extensions);
                let selected = paths
                    .candidates(&variants, None)
                    .find_map(|path| get(l, &path));
                selected
            };
            ApplicationReply::Entry(selected)
        }
    })
}

fn prefix<T>(l: &mut Lookup, path: &str, publish: impl FnOnce(&[usize]) -> T) -> T {
    let p = lower(path);
    let prefix = format!("{}/", p.strip_suffix('/').unwrap_or(&p));
    if let Some(ordinals) = l.application_prefix.entries.get(&prefix) {
        #[cfg(test)]
        {
            l.application_prefix.hits += 1;
        }
        let order = &mut l.application_prefix.order;
        let index = order.iter().position(|key| key == &prefix).unwrap();
        let key = order.remove(index).unwrap();
        order.push_back(key);
        return publish(ordinals);
    }
    #[cfg(test)]
    {
        l.application_prefix.misses += 1;
    }
    let ordinals: Vec<_> = l
        .entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| lower(&e.virtual_path).starts_with(&prefix).then_some(i))
        .collect();
    let result = publish(&ordinals);
    l.application_prefix.insert(prefix, ordinals);
    result
}
pub(super) fn has_mount(mounts: &[String], path: &str) -> bool {
    let key = lower(path);
    mounts.iter().any(|mount| lower(mount) == key)
}
pub(super) fn folder(mounts: &[String], input: &str) -> Result<String> {
    let path = input.strip_prefix('/').unwrap_or(input);
    let path = path.strip_suffix('/').unwrap_or(path);
    let key = lower(path);
    let mut best: Option<(usize, String)> = None;
    for m in mounts {
        let mount = m.as_str();
        let (first, tail) = mount
            .split_once('/')
            .map(|(a, b)| (a, format!("/{}", b)))
            .unwrap_or((mount, String::new()));
        let alias = if let Some(prefix) = first.strip_suffix('_').filter(|v| !v.is_empty()) {
            format!("{}{}", prefix, tail)
        } else {
            mount.into()
        };
        let folded = lower(&alias);
        if key == folded || key.starts_with(&(folded + "/")) {
            let length = mount.encode_utf16().count();
            if best.as_ref().is_none_or(|(size, _)| length > *size) {
                let suffix = String::from_utf16_lossy(
                    &path
                        .encode_utf16()
                        .skip(alias.encode_utf16().count())
                        .collect::<Vec<_>>(),
                );
                best = Some((length, format!("{}{}", mount, suffix)));
            }
        }
    }
    best.map(|(_, path)| path)
        .ok_or_else(|| format!("missing resource directory: {}", path))
}
// Appends return immutable metadata and ordinals while callers own byte
// capabilities. Packed descriptors or direct resource leases must preserve
// first-path collisions, exact casing, aliases, concurrent mounts/cancel/reentry
// and cold CPU/memory behavior.
/// Polymorphic application views supply logical-to-physical capability lookups.
/// Rust still chooses candidate order, continuation, exactness and config rules.
struct SourcePath<'a> {
    physical: &'a str,
    logical: &'a str,
}

impl<'a> SourcePath<'a> {
    fn from_wire(value: &'a Value) -> Self {
        Self {
            physical: s(value, "virtualPath"),
            logical: s(
                value,
                if value.get("sourcePath").is_some() {
                    "sourcePath"
                } else {
                    "canonicalPath"
                },
            ),
        }
    }

    fn namespace(&self) -> Result<String> {
        let physical = self.physical.replace('\\', "/").to_lowercase();
        let logical = self.logical.replace('\\', "/").to_lowercase();
        if logical.is_empty() {
            return Err("RESOURCE_SOURCE_CANONICAL_PATH".into());
        }
        let namespace = physical
            .strip_suffix(&logical)
            .ok_or("RESOURCE_SOURCE_NAMESPACE")?;
        if !namespace.is_empty() && !namespace.ends_with('/') {
            return Err("RESOURCE_SOURCE_NAMESPACE".into());
        }
        Ok(namespace.into())
    }
}
pub(crate) struct RuleRequest<'a>(Rule<'a>);

enum Rule<'a> {
    Pack(pack::RuleRequest<'a>),
    UiEraPath {
        era: &'a str,
        path: &'a str,
    },
    SourceScopedEntries {
        source: SourcePath<'a>,
        entries: Option<Vec<SourcePath<'a>>>,
    },
    Exact(bool),
    SiblingPaths {
        path: &'a str,
        names: Vec<&'a str>,
    },
    ResolvePaths {
        token: &'a str,
        paths: ResourcePaths<'a>,
        localized: bool,
    },
    Candidate {
        paths: Option<&'a [Value]>,
        cursor: usize,
        found: bool,
        advance: bool,
    },
    ConfigPaths {
        path: &'a str,
        model: Option<&'a str>,
    },
    ConfigChoice {
        path: &'a str,
        entries: Option<Vec<(usize, bool)>>,
    },
    XmlFallback {
        path: &'a str,
        present: bool,
    },
    XmlFormat {
        binary: bool,
        path: &'a str,
    },
    Unknown,
}

impl<'a> RuleRequest<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        let path = s(wire, "path");
        Self(match s(wire, "kind") {
            kind if kind.starts_with("pack") => Rule::Pack(pack::RuleRequest::from_wire(wire)),
            "uiEraPath" => Rule::UiEraPath {
                era: s(wire, "era"),
                path,
            },
            "sourceScopedEntries" => Rule::SourceScopedEntries {
                source: SourcePath::from_wire(&wire["source"]),
                entries: wire["entries"]
                    .as_array()
                    .map(|entries| entries.iter().map(SourcePath::from_wire).collect()),
            },
            "exact" => {
                Rule::Exact(!wire["entry"].is_null() && s(&wire["entry"], "canonicalPath") == path)
            }
            "siblingPaths" => Rule::SiblingPaths {
                path,
                names: wire["names"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|name| name.as_str().unwrap_or(""))
                    .collect(),
            },
            "resolvePaths" => Rule::ResolvePaths {
                token: s(wire, "token"),
                paths: ResourcePaths::from_wire(wire),
                localized: wire["vfsLocales"].as_bool().unwrap_or(false),
            },
            "candidate" => Rule::Candidate {
                paths: wire["paths"].as_array().map(Vec::as_slice),
                cursor: wire["cursor"].as_u64().unwrap_or(0) as usize,
                found: wire["found"] == true,
                advance: wire["advance"] == true,
            },
            "configPaths" => Rule::ConfigPaths {
                path,
                model: (!wire["model"].is_null()).then(|| s(&wire["model"], "path")),
            },
            "configChoice" => Rule::ConfigChoice {
                path,
                entries: wire["entries"].as_array().map(|entries| {
                    entries
                        .iter()
                        .enumerate()
                        .filter_map(|(index, entry)| {
                            (!entry.is_null()
                                && entry["containerId"] == wire["model"]["containerId"])
                                .then(|| (index, s(entry, "extension") == "bml"))
                        })
                        .collect()
                }),
            },
            "xmlFallback" => Rule::XmlFallback {
                path,
                present: wire["present"] == true,
            },
            "xmlFormat" => {
                let entry = &wire["entry"];
                let binary = !entry.is_null() && s(entry, "extension") == "bml";
                Rule::XmlFormat {
                    binary,
                    path: if binary { s(entry, "path") } else { path },
                }
            }
            _ => Rule::Unknown,
        })
    }

    pub(super) fn dispatch(self) -> Result<Vec<u8>> {
        match self.0 {
            Rule::Pack(request) => request.dispatch(),
            Rule::UiEraPath { era, path } => encode_reply(ScopedPath {
                path: EraScope::read(era)?.route(path)?,
                key: format!("{era}\0{}", lower(path)),
            }),
            Rule::SourceScopedEntries { source, entries } => {
                let namespace = source.namespace()?;
                let mut indices = Vec::new();
                for (index, entry) in entries.ok_or("RESOURCE_SOURCE_ENTRIES")?.iter().enumerate() {
                    if entry.namespace()? == namespace {
                        indices.push(index);
                    }
                }
                encode_reply(ScopedEntries { indices, namespace })
            }
            Rule::Exact(found) => encode_reply(found),
            Rule::SiblingPaths { path, names } => encode_reply(
                names
                    .into_iter()
                    .map(|name| format!("{}{}", directory(path), name))
                    .collect::<Vec<_>>(),
            ),
            Rule::ResolvePaths {
                token,
                paths,
                localized,
            } => {
                if token.is_empty() {
                    return encode_reply(Vec::<String>::new());
                }
                let (variants, explicit_extension) = if localized {
                    vfs_resource_variants(token, &paths.extensions)
                } else {
                    (resource_variants(token, &paths.extensions), None)
                };
                encode_reply(
                    paths
                        .candidates(&variants, explicit_extension)
                        .collect::<Vec<_>>(),
                )
            }
            Rule::Candidate {
                paths,
                cursor,
                found,
                advance,
            } => {
                let paths = paths.ok_or("RESOURCE_APPLICATION_CANDIDATES")?;
                let cursor = if advance && !found {
                    cursor.saturating_add(1)
                } else {
                    cursor
                };
                encode_reply(Candidate {
                    cursor,
                    done: found || cursor >= paths.len(),
                    path: paths.get(cursor),
                    selected: found,
                })
            }
            Rule::ConfigPaths { path, model } => {
                let model = model.ok_or_else(|| format!("track model is not mounted: {}", path))?;
                let folder = directory(model);
                encode_reply([format!("{folder}track.bml"), format!("{folder}track.xml")])
            }
            Rule::ConfigChoice { path, entries } => {
                let entries = entries.ok_or("RESOURCE_APPLICATION_CANDIDATES")?;
                if entries.len() > 1 {
                    return Err(format!(
                        "track container has multiple configurations: {}",
                        path
                    ));
                }
                let selected = entries.first().copied();
                encode_reply(ConfigChoice {
                    binary: selected.is_some_and(|(_, binary)| binary),
                    index: selected.map(|(index, _)| index),
                })
            }
            Rule::XmlFallback { path, present } => encode_reply(if present {
                None
            } else if path.to_lowercase().ends_with(".xml") {
                Some(format!("{}.bml", &path[..path.len() - 4]))
            } else {
                Some(path.into())
            }),
            Rule::XmlFormat { binary, path } => encode_reply(XmlFormat { binary, path }),
            Rule::Unknown => Err("RESOURCE_APPLICATION_RULE".into()),
        }
    }
}

#[derive(Serialize)]
struct ScopedPath {
    key: String,
    path: String,
}
#[derive(Serialize)]
struct ScopedEntries {
    indices: Vec<usize>,
    namespace: String,
}
#[derive(Serialize)]
struct Candidate<'a> {
    cursor: usize,
    done: bool,
    path: Option<&'a Value>,
    selected: bool,
}
#[derive(Serialize)]
struct ConfigChoice {
    binary: bool,
    index: Option<usize>,
}
#[derive(Serialize)]
struct XmlFormat<'a> {
    binary: bool,
    path: &'a str,
}

#[cfg(test)]
fn rule(wire: &Value) -> Result<Value> {
    let reply = RuleRequest::from_wire(wire).dispatch()?;
    Ok(serde_json::from_slice::<Value>(&reply).unwrap()["value"].take())
}

#[cfg(test)]
#[test]
fn ui_era_path_routes_never_alias_another_source() {
    let logical = "gui_/font/font@cn.bml";
    let mut keys = std::collections::BTreeSet::new();
    for (era, prefix) in [
        ("legacy", ""),
        ("era1", "ui-era-1/"),
        ("era2", "ui-era-2/"),
        ("era3", "ui-era-3/"),
        ("era4", "ui-era-4/"),
        ("era5", "ui-era-5/"),
    ] {
        let input = json!({"kind":"uiEraPath","era":era,"path":logical});
        let route = rule(&input).unwrap();
        assert_eq!(route["path"], format!("{prefix}{logical}"));
        assert!(keys.insert(route["key"].as_str().unwrap().to_owned()));
    }
    assert!(rule(&json!({"kind":"uiEraPath","era":"era5","path":"../gui_/font"})).is_err());
    assert!(rule(&json!({"kind":"uiEraPath","era":"p9999","path":logical})).is_err());
}

#[cfg(test)]
mod source_scope_tests {
    use super::*;
    fn entry(prefix: &str, path: &str) -> Value {
        json!({"virtualPath":format!("{prefix}{path}"),"canonicalPath":path})
    }
    #[test]
    fn shared_configuration_follows_its_source_namespace_in_both_directions() {
        let base = entry("", "track_/common/rail.bml");
        let extra = entry("packs/extra/", "track_/common/rail.bml");
        for (prefix, expected) in [("", json!([0])), ("packs/extra/", json!([1]))] {
            let output=rule(&json!({"kind":"sourceScopedEntries","source":entry(prefix,"track_/map/track.1s"),"entries":[base,extra]})).unwrap();
            assert_eq!(output["indices"], expected);
            assert_eq!(output["namespace"], prefix);
        }
        let output=rule(&json!({"kind":"sourceScopedEntries","source":{"virtualPath":"PACKS\\EXTRA\\TRACK_/map/track.1s","canonicalPath":"track_/map/track.1s"},"entries":[extra,extra]})).unwrap();
        assert_eq!(
            output["indices"],
            json!([0, 1]),
            "Duplicate evidence must remain ambiguous for the configuration owner"
        );
    }
    #[test]
    fn mounted_global_and_borrowed_pack_entries_share_the_declared_source_identity() {
        let base = entry("", "track_/common/rail.bml");
        let mut global = entry("packs/extra/", "track_/common/rail.bml");
        global["sourcePath"] = json!("track_/common/rail.bml");
        global["canonicalPath"] = global["virtualPath"].clone();
        let mut borrowed = global.clone();
        borrowed["canonicalPath"] = json!("track_/common/rail.bml");
        for extra in [global, borrowed] {
            let output=rule(&json!({"kind":"sourceScopedEntries","source":entry("","track_/map/track.1s"),"entries":[base,extra]})).unwrap();
            assert_eq!(output["indices"], json!([0]));
        }
        for source_path in [json!(null), json!(""), json!("track_/other/rail.bml")] {
            let mut invalid = entry("packs/extra/", "track_/common/rail.bml");
            invalid["sourcePath"] = source_path;
            assert!(
                rule(&json!({"kind":"sourceScopedEntries","source":invalid,"entries":[]})).is_err(),
                "Explicit source identity cannot fall back to a view alias"
            );
        }
    }
    #[test]
    fn malformed_source_identity_cannot_select_a_foreign_configuration() {
        for source in [
            json!({}),
            json!({"virtualPath":"missing","canonicalPath":"track_/map/track.1s"}),
            json!({"virtualPath":"badtrack_/map/track.1s","canonicalPath":"track_/map/track.1s"}),
        ] {
            assert!(
                rule(&json!({"kind":"sourceScopedEntries","source":source,"entries":[]})).is_err()
            );
        }
    }
}

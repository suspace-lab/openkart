//! Mounted library lookup, prefixes, aliases, and authoritative resolution.
use super::*;

pub(super) struct LookupEntry {
    pub(super) virtual_path: String,
    pub(super) canonical_path: Option<String>,
    pub(super) name: String,
    pub(super) extension: String,
    pub(super) source_kind: Option<String>,
    pub(super) source_name: Option<String>,
    pub(super) physical_source_names: Option<Vec<String>>,
    pub(super) container_id: Option<String>,
    pub(super) virtual_entry: bool,
    pub(super) absence_authoritative: bool,
}

impl LookupEntry {
    pub(super) fn from_wire(entry: &Value) -> Self {
        let optional = |key| entry[key].as_str().map(str::to_owned);
        Self {
            virtual_path: s(entry, "virtualPath").into(),
            canonical_path: optional("canonicalPath"),
            name: s(entry, "name").into(),
            extension: s(entry, "extension").into(),
            source_kind: optional("sourceKind"),
            source_name: optional("sourceName"),
            physical_source_names: entry["physicalSourceNames"].as_array().map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            }),
            container_id: optional("containerId"),
            virtual_entry: entry["virtual"] == true,
            absence_authoritative: entry["absenceAuthoritative"] == true,
        }
    }

    fn canonical_or_virtual(&self) -> &str {
        self.canonical_path.as_deref().unwrap_or(&self.virtual_path)
    }

    pub(super) fn source_name(&self) -> &str {
        self.source_name.as_deref().unwrap_or("")
    }

    pub(super) fn container_id(&self) -> &str {
        self.container_id.as_deref().unwrap_or("")
    }
}

enum LookupRequest<'a> {
    CanonicalRaw(&'a str),
    ExactRaw(&'a str),
    ValidateMount {
        entries: Vec<MountEntry<'a>>,
        container: &'a str,
    },
    ValidateCustom(Vec<&'a str>),
    VirtualEntries(&'a str),
    HasMount(&'a str),
    Physical {
        paths: Vec<&'a str>,
        skip_virtual: bool,
    },
    Assets {
        vehicle: bool,
    },
    BodyParams,
    Entry(&'a str),
    Canonical(&'a str),
    Exact(&'a str),
    Prefix(&'a str),
    Sibling {
        path: &'a str,
        names: Vec<&'a str>,
    },
    Resolve {
        path: &'a str,
        source: &'a str,
    },
}

struct MountEntry<'a> {
    path: &'a str,
    container: &'a str,
}

impl<'a> LookupRequest<'a> {
    pub(super) fn read(wire: &'a Value) -> Result<Self> {
        let path = s(wire, "path");
        let container = s(wire, "container");
        let entries = wire["entries"].as_array().into_iter().flatten();
        let strings =
            |rows: &'a [Value]| rows.iter().map(|row| row.as_str().unwrap_or("")).collect();
        Ok(match s(wire, "kind") {
            "canonicalRaw" => Self::CanonicalRaw(path),
            "exactRaw" => Self::ExactRaw(path),
            "validateMount" => Self::ValidateMount {
                entries: entries
                    .map(|row| MountEntry {
                        path: s(row, "virtualPath"),
                        container: s(row, "containerId"),
                    })
                    .collect(),
                container,
            },
            "validateCustom" => Self::ValidateCustom(
                entries
                    .map(|row| {
                        row["canonicalPath"]
                            .as_str()
                            .unwrap_or(s(row, "virtualPath"))
                    })
                    .collect(),
            ),
            "virtualEntries" => Self::VirtualEntries(container),
            "hasMount" => Self::HasMount(path),
            "physical" => Self::Physical {
                paths: strings(
                    wire["paths"]
                        .as_array()
                        .ok_or_else(|| err("RESOURCE_PATHS"))?,
                ),
                skip_virtual: wire["skipVirtual"] == true,
            },
            "assets" => Self::Assets {
                vehicle: wire["vehicle"] == true,
            },
            "bodyParams" => Self::BodyParams,
            "get" => Self::Entry(path),
            "canonical" => Self::Canonical(path),
            "exact" => Self::Exact(path),
            "prefix" => Self::Prefix(path),
            "sibling" => Self::Sibling {
                path,
                names: wire["names"]
                    .as_array()
                    .map_or_else(Vec::new, |names| strings(names)),
            },
            "resolve" => Self::Resolve {
                path,
                source: s(wire, "source"),
            },
            _ => return Err(err("RESOURCE_QUERY")),
        })
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum LookupReply<'a> {
    Ordinals(std::borrow::Cow<'a, [usize]>),
    Entry(Option<usize>),
    Conflict(Option<std::borrow::Cow<'a, str>>),
    Names(Vec<&'a str>),
    Mount(bool),
    Resolved {
        entries: Vec<usize>,
        authoritative: bool,
    },
}

pub(crate) struct Query<'a>(QueryKind<'a>);

enum QueryKind<'a> {
    Application(application_library::ApplicationQuery<'a>),
    Standard(Result<LookupRequest<'a>>),
}

impl<'a> Query<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        Self(if s(wire, "kind").starts_with("application") {
            QueryKind::Application(application_library::ApplicationQuery::from_wire(wire))
        } else {
            QueryKind::Standard(LookupRequest::read(wire))
        })
    }
}

#[derive(Default)]
pub(super) struct Lookup {
    pub(super) application_pack: Option<application_library::PackState>,
    pub(super) entries: Vec<LookupEntry>,
    pub(super) by_path: HashMap<String, usize>,
    pub(super) canonical: HashMap<String, Vec<usize>>,
    pub(super) exact: HashMap<String, Vec<usize>>,
    pub(super) prefix: HashMap<String, Vec<usize>>,
    pub(super) application_prefix: application_library::PrefixCache,
    pub(super) mounts: HashSet<String>,
}
impl Lookup {
    pub(super) fn new(entries: Vec<LookupEntry>, mounts: HashSet<String>) -> Self {
        let mut l = Self {
            entries,
            mounts,
            ..Self::default()
        };
        for (i, e) in l.entries.iter().enumerate() {
            l.by_path.insert(e.virtual_path.to_lowercase(), i);
            let path = e.canonical_or_virtual();
            l.canonical.entry(path.to_lowercase()).or_default().push(i);
            l.exact.entry(path.into()).or_default().push(i);
        }
        l
    }
    fn sibling(&self, path: &str, names: &[&str]) -> Option<usize> {
        let source = self.by_path.get(&path.to_lowercase()).copied();
        let canonical = source
            .map(|i| self.entries[i].canonical_or_virtual())
            .unwrap_or(path);
        let directory = canonical
            .rfind('/')
            .map(|i| &canonical[..i + 1])
            .unwrap_or("");
        for name in names {
            let key = format!("{directory}{name}").to_lowercase();
            let candidates = self.canonical.get(&key).cloned().unwrap_or_default();
            if let Some(source) = source {
                let e = &self.entries[source];
                if let Some(i) = candidates.iter().find(|&&i| {
                    self.entries[i].source_kind == e.source_kind
                        && self.entries[i].source_name == e.source_name
                }) {
                    return Some(*i);
                }
                let kind: Vec<_> = candidates
                    .into_iter()
                    .filter(|&i| self.entries[i].source_kind == e.source_kind)
                    .collect();
                if kind.len() == 1 {
                    return Some(kind[0]);
                }
            } else if !candidates.is_empty() {
                return Some(candidates[0]);
            }
        }
        None
    }
    pub(super) fn dispatch<'a>(&'a mut self, query: Query<'a>) -> Result<Vec<u8>> {
        match query.0 {
            QueryKind::Application(request) => request.dispatch(self),
            QueryKind::Standard(request) => encode_reply(self.query(request?)?),
        }
    }

    #[cfg(test)]
    pub(super) fn query_wire(&mut self, wire: &Value) -> Result<Value> {
        let reply = self.dispatch(Query::from_wire(wire))?;
        Ok(serde_json::from_slice::<Value>(&reply).unwrap()["value"].take())
    }

    fn query<'a>(&'a mut self, request: LookupRequest<'a>) -> Result<LookupReply<'a>> {
        use std::borrow::Cow;
        let ordinals = |rows: Option<&'a Vec<usize>>| {
            LookupReply::Ordinals(Cow::Borrowed(rows.map_or(&[][..], Vec::as_slice)))
        };
        Ok(match request {
            LookupRequest::CanonicalRaw(path) => ordinals(self.canonical.get(&path.to_lowercase())),
            LookupRequest::ExactRaw(path) => ordinals(self.exact.get(path)),
            LookupRequest::ValidateMount { entries, container } => {
                let mut paths = HashSet::new();
                for entry in entries {
                    let path = entry.path.to_lowercase();
                    if entry.container != container
                        || !paths.insert(path.clone())
                        || self.entries.iter().any(|old| {
                            old.virtual_path.to_lowercase() == path
                                && old.container_id() != container
                        })
                    {
                        return Ok(LookupReply::Conflict(Some(Cow::Borrowed(entry.path))));
                    }
                }
                LookupReply::Conflict(None)
            }
            LookupRequest::ValidateCustom(entries) => {
                let mut paths: HashSet<String> = self
                    .entries
                    .iter()
                    .map(|entry| entry.canonical_or_virtual().to_lowercase())
                    .collect();
                for entry in entries {
                    let path = entry.to_lowercase();
                    if !paths.insert(path.clone()) {
                        return Ok(LookupReply::Conflict(Some(Cow::Owned(path))));
                    }
                }
                LookupReply::Conflict(None)
            }
            LookupRequest::VirtualEntries(container) => LookupReply::Ordinals(Cow::Owned(
                self.entries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| {
                        (entry.virtual_entry && entry.container_id() == container).then_some(index)
                    })
                    .collect(),
            )),
            LookupRequest::HasMount(path) => {
                LookupReply::Mount(self.mounts.contains(&normalize(path)))
            }
            LookupRequest::Physical {
                paths,
                skip_virtual,
            } => {
                let mut names = Vec::new();
                let mut seen = HashSet::new();
                for path in paths {
                    let id = self
                        .by_path
                        .get(&path.to_lowercase())
                        .ok_or_else(|| err("RESOURCE_SOURCE_MISSING"))?;
                    let entry = &self.entries[*id];
                    if skip_virtual && entry.virtual_entry {
                        continue;
                    }
                    let mut add_name = |name| {
                        if seen.insert(name) {
                            names.push(name);
                        }
                    };
                    if let Some(sources) = entry
                        .physical_source_names
                        .as_deref()
                        .filter(|_| skip_virtual)
                    {
                        sources.iter().map(String::as_str).for_each(add_name);
                    } else {
                        add_name(entry.source_name());
                    }
                }
                LookupReply::Names(names)
            }
            LookupRequest::Assets { vehicle } => {
                let mut dirs: Vec<(String, Vec<usize>)> = Vec::new();
                for (i, e) in self.entries.iter().enumerate() {
                    let path = e.virtual_path.as_str();
                    let name = e.name.to_lowercase();
                    if e.extension != "1s" || name != if vehicle { "model.1s" } else { "track.1s" }
                    {
                        continue;
                    }
                    if vehicle {
                        let kart = path
                            .to_lowercase()
                            .split('/')
                            .collect::<Vec<_>>()
                            .windows(2)
                            .any(|p| p[0].starts_with("kart"));
                        if path.contains('/') && !kart {
                            continue;
                        }
                        if !(0..4).all(|j| self.sibling(path, &[&format!("f0{}.1s", j)]).is_some())
                            || self
                                .sibling(
                                    path,
                                    &[
                                        "param@cn.bml",
                                        "param@cn.eml",
                                        "param@cn.kml",
                                        "param@cn.xml",
                                        "param.bml",
                                        "param.eml",
                                        "param.kml",
                                        "param.xml",
                                    ],
                                )
                                .is_none()
                        {
                            continue;
                        }
                    }
                    let canonical = e.canonical_or_virtual();
                    let dir = canonical[..canonical.rfind('/').unwrap_or(0)].to_lowercase();
                    if let Some((_, ids)) = dirs.iter_mut().find(|(p, _)| *p == dir) {
                        ids.push(i);
                    } else {
                        dirs.push((dir, vec![i]));
                    }
                }
                LookupReply::Ordinals(Cow::Owned(
                    dirs.into_iter()
                        .filter(|(_, ids)| ids.len() == 1)
                        .map(|(_, ids)| ids[0])
                        .collect(),
                ))
            }
            LookupRequest::BodyParams => LookupReply::Ordinals(Cow::Owned(
                self.entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| {
                        let path = e.virtual_path.to_lowercase();
                        let name = path.rsplit('/').next().unwrap_or("");
                        let parts: Vec<_> = name.split('.').collect();
                        (parts.len() == 2
                            && (parts[0] == "param" || parts[0] == "param@cn")
                            && ["bml", "eml", "kml", "xml"].contains(&parts[1]))
                        .then_some(i)
                    })
                    .collect(),
            )),
            LookupRequest::Entry(path) => {
                LookupReply::Entry(self.by_path.get(&path.to_lowercase()).copied())
            }
            LookupRequest::Canonical(path) => {
                ordinals(self.canonical.get(&normalize(path).to_lowercase()))
            }
            LookupRequest::Exact(path) => ordinals(self.exact.get(&normalize(path))),
            LookupRequest::Prefix(path) => {
                let prefix = normalize(path);
                let found = self.prefix.entry(prefix.clone()).or_insert_with(|| {
                    self.entries
                        .iter()
                        .enumerate()
                        .filter_map(|(i, entry)| {
                            let candidate = normalize(entry.canonical_or_virtual());
                            (candidate == prefix || candidate.starts_with(&(prefix.clone() + "/")))
                                .then_some(i)
                        })
                        .collect()
                });
                ordinals(Some(found))
            }
            LookupRequest::Sibling { path, names } => {
                LookupReply::Entry(self.sibling(path, &names))
            }
            LookupRequest::Resolve { path, source } => {
                let source = self
                    .by_path
                    .get(&source.to_lowercase())
                    .ok_or_else(|| err("RESOURCE_SOURCE_MISSING"))?;
                let entry = &self.entries[*source];
                let container = entry.container_id();
                if container.is_empty() {
                    return Err(err("RESOURCE_CONTAINER_MISSING"));
                }
                let entries = self
                    .canonical
                    .get(&path.to_lowercase())
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|&id| self.entries[id].container_id() == container)
                    .collect();
                LookupReply::Resolved {
                    entries,
                    authoritative: entry.absence_authoritative,
                }
            }
        })
    }
}

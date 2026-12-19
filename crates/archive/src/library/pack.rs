//! Resident generic lookup for an application-declared resource pack view.
//! The app chooses approved namespace/exclusive roots and logical aliases;
//! this owner applies lookup precedence, confinement, mounts and prefix caches.
use super::{directory, encode_reply, lower, s, Lookup, Result, Value};
use serde::Serialize;

pub(crate) struct State {
    prefix: String,
    namespace: String,
    closed: Vec<String>,
    preserve: bool,
    source_mounts: Vec<String>,
}

impl State {
    fn new(config: PackConfig<'_>) -> Self {
        let mut closed: Vec<_> = config.exclusive_roots.into_iter().map(lower).collect();
        if config.preserve {
            closed.extend(["effect".into(), "theme_".into()]);
        }
        Self {
            prefix: format!("{}/", config.namespace),
            namespace: config.namespace.to_owned(),
            closed,
            preserve: config.preserve,
            source_mounts: config
                .source_mounts
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }

    fn exclusive(&self, path: &str) -> bool {
        let path = lower(path);
        self.closed
            .iter()
            .any(|root| path == *root || path.starts_with(&(root.clone() + "/")))
    }
}

fn state(l: &Lookup) -> Result<&State> {
    l.application_pack
        .as_ref()
        .ok_or_else(|| "RESOURCE_PACK_VIEW_DISPOSED".into())
}

fn own(l: &Lookup, path: &str) -> Option<usize> {
    l.canonical
        .get(&lower(path))
        .and_then(|ids| ids.first().copied())
}

struct PackConfig<'a> {
    namespace: &'a str,
    exclusive_roots: Vec<&'a str>,
    preserve: bool,
    source_mounts: Vec<&'a str>,
}

struct PackPath<'a> {
    path: &'a str,
    canonical: &'a str,
}

enum MountStep {
    Initial,
    Manifest { present: bool },
    Prefix { empty: bool },
    Unsupported,
}

enum LookupRequest<'a> {
    Configure(PackConfig<'a>),
    Get {
        path: &'a str,
        logical: Option<&'a str>,
    },
    Files(Vec<PackPath<'a>>),
    Prefix {
        path: &'a str,
        logical: &'a str,
    },
    Has {
        path: &'a str,
        prefix_found: Option<bool>,
    },
    MountRows(Vec<&'a str>),
    Mount {
        path: &'a str,
        step: MountStep,
    },
    Physical {
        path: &'a str,
        entry: bool,
        physical: Option<&'a str>,
    },
    Sibling {
        path: &'a str,
        canonical: Option<&'a str>,
        names: Vec<&'a str>,
    },
    Container {
        path: &'a str,
        source: &'a str,
        entry: Option<&'a str>,
    },
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

impl<'a> LookupRequest<'a> {
    fn from_wire(value: &'a Value) -> Result<Self> {
        let path = s(value, "path");
        Ok(match s(value, "kind") {
            "applicationPackConfigure" => {
                let config = &value["pack"];
                Self::Configure(PackConfig {
                    namespace: s(config, "namespace"),
                    exclusive_roots: rows(&config["exclusiveRoots"])
                        .filter_map(Value::as_str)
                        .collect(),
                    preserve: config["preserveSourceContainers"] == true,
                    source_mounts: rows(&config["sourceMounts"])
                        .map(|row| s(row, "mountPath"))
                        .collect(),
                })
            }
            "applicationPackGet" => Self::Get {
                path,
                logical: value.get("logical").map(|_| s(value, "logical")),
            },
            "applicationPackFiles" => Self::Files(
                rows(&value["files"])
                    .map(|row| {
                        let path = s(row, "path");
                        PackPath {
                            path,
                            canonical: row["canonicalPath"].as_str().unwrap_or(path),
                        }
                    })
                    .collect(),
            ),
            "applicationPackPrefix" => Self::Prefix {
                path,
                logical: s(value, "logical"),
            },
            "applicationPackHas" => Self::Has {
                path,
                prefix_found: (s(value, "stage") == "prefix")
                    .then(|| value["count"].as_u64().unwrap_or(0) > 0),
            },
            "applicationPackMountRows" => Self::MountRows(
                rows(&value["mounts"])
                    .map(|row| s(row, "mountPath"))
                    .collect(),
            ),
            "applicationPackMount" => {
                let step = match s(value, "stage") {
                    "" => MountStep::Initial,
                    "manifest" => MountStep::Manifest {
                        present: value["present"] == true,
                    },
                    "prefix" => MountStep::Prefix {
                        empty: value["count"].as_u64().unwrap_or(0) == 0,
                    },
                    _ => MountStep::Unsupported,
                };
                Self::Mount { path, step }
            }
            "applicationPackPhysical" => Self::Physical {
                path,
                entry: !value["entry"].is_null(),
                physical: value["entry"]["path"].as_str(),
            },
            "applicationPackSibling" => Self::Sibling {
                path,
                canonical: value["entry"]["canonicalPath"]
                    .as_str()
                    .or_else(|| value["logical"].as_str()),
                names: rows(&value["names"])
                    .map(|name| name.as_str().unwrap_or(""))
                    .collect(),
            },
            "applicationPackContainer" => Self::Container {
                path,
                source: s(value, "source"),
                entry: (!value["entry"].is_null()).then(|| s(&value["entry"], "virtualPath")),
            },
            _ => return Err("RESOURCE_PACK_VIEW_QUERY".into()),
        })
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Entry,
    Base,
    Missing,
    Logical,
    Prefix,
    Return,
    Skip,
    Manifest,
    Mount,
}

#[derive(serde::Serialize)]
struct LookupPlan {
    entry: Option<usize>,
    action: Action,
}

impl LookupPlan {
    fn new(entry: Option<usize>, fallback: bool) -> Self {
        let action = if entry.is_some() {
            Action::Entry
        } else if fallback {
            Action::Base
        } else {
            Action::Missing
        };
        Self { entry, action }
    }
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum LookupAnswer<'a> {
    Configured,
    Plan(LookupPlan),
    Action {
        action: Action,
    },
    Logical {
        action: Action,
        path: String,
    },
    Files(Vec<(usize, Option<usize>)>),
    Prefix {
        key: String,
        entries: &'a [usize],
        fallback: bool,
    },
    Return {
        action: Action,
        value: bool,
    },
    MountRows {
        base: Vec<usize>,
        source: Vec<usize>,
    },
    Physical(&'a str),
    Container {
        source: &'a str,
        path: &'a str,
    },
}

impl<'a> LookupAnswer<'a> {
    fn action(action: Action) -> Self {
        Self::Action { action }
    }

    fn return_value(value: bool) -> Self {
        Self::Return {
            action: Action::Return,
            value,
        }
    }
}

fn lookup<'a>(l: &'a mut Lookup, request: LookupRequest<'a>) -> Result<LookupAnswer<'a>> {
    Ok(match request {
        LookupRequest::Configure(config) => {
            if l.application_pack.is_some() {
                return Err("RESOURCE_PACK_VIEW_ALREADY_CONFIGURED".into());
            }
            l.application_pack = Some(State::new(config));
            LookupAnswer::Configured
        }
        LookupRequest::Get { path, logical } => {
            let pack = state(l)?;
            if let Some(id) = l.by_path.get(&lower(path)) {
                LookupAnswer::Plan(LookupPlan::new(Some(*id), false))
            } else if let Some(logical) = logical {
                LookupAnswer::Plan(LookupPlan::new(own(l, logical), !pack.exclusive(path)))
            } else {
                LookupAnswer::action(Action::Logical)
            }
        }
        LookupRequest::Files(files) => {
            let pack = state(l)?;
            LookupAnswer::Files(
                files
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, file)| {
                        (!pack.exclusive(file.canonical))
                            .then(|| (i, l.by_path.get(&lower(file.path)).copied()))
                    })
                    .collect(),
            )
        }
        LookupRequest::Prefix { path, logical } => {
            let exclusive = state(l)?.exclusive(path);
            let key = lower(logical);
            let key = key.strip_suffix('/').unwrap_or(&key).to_owned();
            let cache = format!("\0application-pack:{}", key);
            let entries = l.prefix.entry(cache).or_insert_with(|| {
                l.entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, entry)| {
                        let candidate = lower(entry.canonical_path.as_deref().unwrap_or(""));
                        (candidate == key || candidate.starts_with(&(key.clone() + "/")))
                            .then_some(i)
                    })
                    .collect()
            });
            LookupAnswer::Prefix {
                key,
                entries,
                fallback: entries.is_empty() && !exclusive,
            }
        }
        LookupRequest::Has { path, prefix_found } => {
            let pack = state(l)?;
            let exclusive = pack.exclusive(path);
            if let Some(found) = prefix_found {
                if found || exclusive {
                    LookupAnswer::return_value(found)
                } else {
                    LookupAnswer::action(Action::Base)
                }
            } else if exclusive && !pack.preserve {
                let canonical = lower(path);
                LookupAnswer::return_value(
                    pack.source_mounts
                        .iter()
                        .any(|mount| lower(mount) == canonical),
                )
            } else {
                LookupAnswer::action(Action::Prefix)
            }
        }
        LookupRequest::MountRows(mounts) => {
            let pack = state(l)?;
            LookupAnswer::MountRows {
                base: mounts
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, mount)| (!pack.exclusive(mount)).then_some(i))
                    .collect(),
                source: pack
                    .source_mounts
                    .iter()
                    .enumerate()
                    .filter_map(|(i, mount)| pack.exclusive(mount).then_some(i))
                    .collect(),
            }
        }
        LookupRequest::Mount { path, step } => {
            let pack = state(l)?;
            let action = match step {
                MountStep::Initial if path == pack.namespace || path.starts_with(&pack.prefix) => {
                    Action::Skip
                }
                MountStep::Initial if pack.exclusive(path) => Action::Prefix,
                MountStep::Initial => Action::Manifest,
                MountStep::Manifest { present: true } => Action::Mount,
                MountStep::Manifest { present: false } => Action::Prefix,
                MountStep::Prefix { empty } if pack.exclusive(path) => {
                    if empty {
                        return Err(format!("resource pack is missing mount: {}", path));
                    }
                    Action::Skip
                }
                MountStep::Prefix { empty: true } => Action::Mount,
                MountStep::Prefix { empty: false } => Action::Skip,
                MountStep::Unsupported => return Err("RESOURCE_PACK_MOUNT_STATE".into()),
            };
            LookupAnswer::action(action)
        }
        LookupRequest::Physical {
            path,
            entry,
            physical,
        } => {
            let pack = state(l)?;
            if !entry && pack.exclusive(path) {
                return Err(format!("resource pack entry does not exist: {}", path));
            }
            LookupAnswer::Physical(physical.unwrap_or(path))
        }
        LookupRequest::Sibling {
            path,
            canonical,
            names,
        } => {
            let pack = state(l)?;
            let Some(canonical) = canonical else {
                return Ok(LookupAnswer::Logical {
                    action: Action::Logical,
                    path: path.replacen(&pack.prefix, "", 1),
                });
            };
            let dir = directory(canonical);
            let found = names
                .into_iter()
                .find_map(|name| own(l, &format!("{}{}", dir, name)));
            LookupAnswer::Plan(LookupPlan::new(found, !pack.exclusive(dir)))
        }
        LookupRequest::Container {
            path,
            source,
            entry,
        } => {
            let pack = state(l)?;
            let row = entry.and_then(|entry| l.by_path.get(&lower(entry)).map(|id| (entry, *id)));
            let Some((source_name, id)) = row else {
                return Err(format!(
                    "resource Play1S is missing a same-pack source: {}",
                    source
                ));
            };
            if l.entries[id].container_id().is_empty() {
                return Err(format!(
                    "{} is missing a logical container source.",
                    source_name
                ));
            }
            LookupAnswer::Container {
                source: source_name,
                path: path.strip_prefix(&pack.prefix).unwrap_or(path),
            }
        }
    })
}

pub(super) struct Query<'a>(Result<LookupRequest<'a>>);

impl<'a> Query<'a> {
    pub(super) fn from_wire(value: &'a Value) -> Self {
        Self(LookupRequest::from_wire(value))
    }

    pub(super) fn dispatch(self, table: &mut Lookup) -> Result<Vec<u8>> {
        encode_reply(lookup(table, self.0?)?)
    }
}

pub(super) struct RuleRequest<'a>(Rule<'a>);

enum Rule<'a> {
    Candidates {
        namespace: &'a str,
        paths: Vec<&'a str>,
    },
    Projection {
        has_exclusive_roots: bool,
        preserve_source_containers: bool,
        rows: Vec<Projection<'a>>,
    },
    Unknown,
}

struct Projection<'a> {
    logical: &'a str,
    source: &'a Value,
    entry: Value,
}

#[derive(Serialize)]
struct Candidate<'a> {
    relative: &'a str,
    source: usize,
}

#[derive(Serialize)]
struct ProjectedMount<'a> {
    entry: Value,
    source: &'a Value,
}

impl<'a> RuleRequest<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        let pack = &wire["pack"];
        Self(match s(wire, "kind") {
            "packCandidates" => Rule::Candidates {
                namespace: s(pack, "namespace"),
                paths: rows(&wire["files"]).map(|row| s(row, "path")).collect(),
            },
            "packProjection" => Rule::Projection {
                has_exclusive_roots: pack["hasExclusiveRoots"] == true,
                preserve_source_containers: pack["preserveSourceContainers"] == true,
                rows: rows(&wire["entries"])
                    .map(|row| Projection {
                        logical: s(row, "logical"),
                        source: &row["source"],
                        entry: row["entry"].clone(),
                    })
                    .collect(),
            },
            _ => Rule::Unknown,
        })
    }

    pub(super) fn dispatch(self) -> Result<Vec<u8>> {
        match self.0 {
            Rule::Candidates { namespace, paths } => {
                let prefix = format!("{namespace}/");
                let candidates: Vec<_> = paths
                    .into_iter()
                    .enumerate()
                    .filter_map(|(source, path)| {
                        path.strip_prefix(&prefix)
                            .map(|relative| Candidate { relative, source })
                    })
                    .collect();
                encode_reply(candidates)
            }
            Rule::Projection {
                has_exclusive_roots,
                preserve_source_containers,
                rows,
            } => {
                let mut seen = std::collections::HashSet::new();
                let mut out = Vec::new();
                for Projection {
                    logical,
                    source,
                    mut entry,
                } in rows
                {
                    if !seen.insert(lower(logical)) {
                        return Err(format!("duplicate resource pack logical path: {}", logical));
                    }
                    entry["canonicalPath"] = logical.into();
                    if has_exclusive_roots {
                        entry["containerId"] = entry["sourceContainer"]
                            .as_str()
                            .map(Value::from)
                            .unwrap_or_else(|| entry["containerId"].clone());
                    }
                    if preserve_source_containers {
                        if let Some(source) = entry.get("sourceContainer").cloned() {
                            entry["sourceName"] = source;
                        } else {
                            entry
                                .as_object_mut()
                                .ok_or("RESOURCE_PACK_ENTRY")?
                                .remove("sourceName");
                        }
                    }
                    out.push(ProjectedMount { entry, source });
                }
                encode_reply(out)
            }
            Rule::Unknown => Err("RESOURCE_PACK_VIEW_RULE".into()),
        }
    }
}
// Application alias callbacks remain source/content selection; native indexes
// own every generic precedence/cache decision. Packed append/delta metadata may
// avoid cold JSON copies; require confinement, logical/physical identity, nested
// scopes, callback order, pending close and native owner CPU/memory baselines.

//! Live local-pack discovery of asset IDs and localized display names.
//!
//! Nothing in this module contains asset IDs or localized names. Every ID is
//! discovered by scanning the user's local `Data` directory, and every display
//! name comes from localized tables inside that same directory when present.
use crate::assets::parse_pack_document as parse_document;
use crate::assets::Client;
use crate::options::{Region, SpeedGrade};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Track,
    Kart,
    Character,
}

impl AssetKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Kart => "kart",
            Self::Character => "character",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            Self::Track => "tracks",
            Self::Kart => "karts",
            Self::Character => "characters",
        }
    }

    /// Item-list category used by the local pack's item table for this kind.
    fn item_category(self) -> Option<&'static str> {
        match self {
            Self::Character => Some("1"),
            Self::Kart => Some("3"),
            Self::Track => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssetEntry {
    pub id: String,
    pub name: Option<String>,
    /// Other localized names for the same asset. Keep the list JSON shape stable.
    #[serde(skip)]
    pub aliases: Vec<String>,
}

impl AssetEntry {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.name.iter().chain(&self.aliases).map(String::as_str)
    }

    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }
}

/// Asset IDs and localized display names read from one local `Data` pack.
#[derive(Clone)]
pub struct Catalog {
    tracks: Vec<AssetEntry>,
    karts: Vec<AssetEntry>,
    characters: Vec<AssetEntry>,
    track_laps: HashMap<String, u32>,
    modern: bool,
    p2626: bool,
    legacy_s: bool,
    paints: Arc<PaintTable>,
}

impl Catalog {
    pub fn load(directory: &Path) -> Result<Self, String> {
        Self::load_with_region(directory, Region::Auto)
    }

    pub fn load_with_region(directory: &Path, region: Region) -> Result<Self, String> {
        Self::load_with_region_and_progress(directory, region, &mut |_| {})
    }

    /// Load the asset catalog while reporting concise stages to a caller-owned
    /// loading display. Messages contain asset IDs, never local filesystem paths.
    pub fn load_with_region_and_progress(
        directory: &Path,
        region: Region,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Self, String> {
        progress(crate::loading_text::get("reading_pack"));
        let mut client = Client::open_with_region(directory, region)?;
        Self::from_client(&mut client, progress)
    }

    pub(crate) fn exact(
        client: &mut Client<'_>,
        ids: [&str; 3],
        validate_siblings: bool,
    ) -> Result<Option<Self>, String> {
        // A canonical ID outranks any localized alias. Qualified owners
        // and classic selectors still use full discovery.
        if client.is_p2626()
            || !client.modern_layout().unwrap_or(false)
            || ids.iter().any(|id| {
                id.is_empty()
                    || !id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            })
        {
            return Ok(None);
        }
        let mut entry = |kind, id: &str| client.matching_ids(kind, Some(id), validate_siblings);
        let tracks = entry(AssetKind::Track, ids[0])?;
        let karts = entry(AssetKind::Kart, ids[1])?;
        let characters = entry(AssetKind::Character, ids[2])?;
        if tracks.len() != 1 || karts.len() != 1 || characters.len() != 1 {
            return Ok(None);
        }
        Ok(Some(Self {
            tracks: build_entries(tracks, |_| Vec::new()),
            karts: build_entries(karts, |_| Vec::new()),
            characters: build_entries(characters, |_| Vec::new()),
            track_laps: load_track_laps(client),
            modern: true,
            p2626: false,
            legacy_s: false,
            paints: PaintTable::load(client),
        }))
    }

    pub(crate) fn from_client(
        client: &mut Client<'_>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Self, String> {
        let locales = region_order(client.region(), client.region_override().is_some());

        progress(crate::loading_text::get("scanning_assets"));
        let track_ids = client.available_ids(AssetKind::Track)?;
        let kart_ids = client.available_ids(AssetKind::Kart)?;
        let character_ids = client.available_ids(AssetKind::Character)?;

        progress(crate::loading_text::get("reading_names"));
        let track_names = load_track_names(client, &locales);
        let track_laps = load_track_laps(client);
        let roots = item_table_roots(client);
        let item_ids = merged_item_ids(&roots);
        let item_names = load_item_names(client, &locales);
        let paints = PaintTable::load(client);
        let modern = client.modern_layout()?;
        let p2626 = client.is_p2626();

        let item_entries = |kind, ids| {
            build_entries(ids, |id| {
                let key = (kind, id.to_ascii_lowercase());
                item_display_names(
                    kind,
                    item_ids.get(&key).map(Vec::as_slice).unwrap_or_default(),
                    &item_names,
                )
            })
        };
        Ok(Self {
            tracks: build_entries(track_ids, |id| {
                track_names
                    .get(&id.to_ascii_lowercase())
                    .cloned()
                    .into_iter()
                    .collect()
            }),
            karts: item_entries(AssetKind::Kart, kart_ids),
            characters: item_entries(AssetKind::Character, character_ids),
            track_laps,
            modern,
            p2626,
            legacy_s: client.legacy_time_attack().is_some(),
            paints,
        })
    }

    /// Authored lap count from the pack's track catalog for this track ID.
    pub fn track_laps(&self, track: &str) -> Option<u32> {
        self.track_laps
            .get(&track.trim().to_ascii_lowercase())
            .copied()
    }

    /// Track-authored laps with the documented fallback of three.
    pub fn default_laps(&self, track: &str) -> u32 {
        self.track_laps(track).unwrap_or(3)
    }

    pub fn modern_pack(&self) -> bool {
        self.modern
    }

    pub fn speed_grades(&self) -> Vec<SpeedGrade> {
        let mut grades = SpeedGrade::available_for_pack(self.modern);
        if self.p2626 {
            grades.retain(|grade| grade.p2626_time_attack());
        } else if self.legacy_s {
            grades.extend([SpeedGrade::S1, SpeedGrade::S2, SpeedGrade::S3]);
        }
        grades
    }

    pub fn default_speed(&self) -> SpeedGrade {
        SpeedGrade::default_for_pack(self.modern)
    }

    pub fn resolve_speed(&self, requested: Option<&str>) -> Result<SpeedGrade, String> {
        let available = self.speed_grades();
        let Some(requested) = requested else {
            return Ok(self.default_speed());
        };
        let grade = SpeedGrade::parse(requested)?;
        if available.contains(&grade) {
            return Ok(grade);
        }
        let supported = available
            .iter()
            .map(|grade| grade.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Err(format!(
            "speed grade \"{}\" is not available in this local pack; supported speed grades for this pack: {} (auto default: {})",
            grade.as_str(),
            supported,
            self.default_speed().as_str()
        ))
    }

    pub fn actor_paint(&self, kind: AssetKind, id: &str) -> Option<ActorPaint> {
        self.paints.paint(kind, id)
    }

    pub fn palette_color(&self, id: u32) -> Option<ActorPaint> {
        self.paints.palette.get(&id).copied()
    }

    pub fn resolve_item(
        &self,
        kind: AssetKind,
        selection: &openkart_resources::equipment::EquipmentItem,
    ) -> Result<String, String> {
        use openkart_resources::equipment::EquipmentItem;
        let id = match selection {
            EquipmentItem::Id(id) => *id,
            EquipmentItem::Name(value) => match value.trim().parse() {
                Ok(id) => id,
                Err(_) => return self.resolve(kind, value),
            },
        };
        let name = self
            .paints
            .actor_name(kind, id.into())
            .ok_or_else(|| format!("unknown {} item {id} in this pack", kind.label()))?;
        self.resolve(kind, name)
    }

    pub fn entries(&self, kind: AssetKind) -> &[AssetEntry] {
        match kind {
            AssetKind::Track => &self.tracks,
            AssetKind::Kart => &self.karts,
            AssetKind::Character => &self.characters,
        }
    }

    /// Resolve an exact asset ID (case-insensitive) or a localized display
    /// name from the local pack to the canonical asset ID.
    pub fn resolve(&self, kind: AssetKind, query: &str) -> Result<String, String> {
        let query = query.trim();
        if query.is_empty() {
            return Err(format!("{} selector must not be empty", kind.label()));
        }
        if let (AssetKind::Track, Some((track, variant))) = (kind, query.split_once(':')) {
            if variant.is_empty()
                || !variant
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            {
                return Err(format!("Invalid track model stem {variant:?}"));
            }
            let track = self.resolve(kind, track)?;
            return Ok(format!("{track}:{}", variant.to_ascii_lowercase()));
        }
        let entries = self.entries(kind);
        if let Some(entry) = entries
            .iter()
            .find(|entry| entry.id.eq_ignore_ascii_case(query))
        {
            return Ok(entry.id.clone());
        }
        if self.p2626 && kind == AssetKind::Kart {
            let ids = matching_entries(entries, |entry| {
                entry
                    .id
                    .rsplit('/')
                    .next()
                    .is_some_and(|id| id.eq_ignore_ascii_case(query))
            });
            if !ids.is_empty() {
                return resolve_matches(kind, query, ids);
            }
        }
        let exact_names = matching_entries(entries, |entry| {
            entry.names().any(|name| name.eq_ignore_ascii_case(query))
        });
        if !exact_names.is_empty() {
            return resolve_matches(kind, query, exact_names);
        }
        let compact_query = compact_whitespace(query);
        let whitespace_names = matching_entries(entries, |entry| {
            entry
                .names()
                .any(|name| compact_whitespace(name).eq_ignore_ascii_case(&compact_query))
        });
        if !whitespace_names.is_empty() {
            return resolve_matches(kind, query, whitespace_names);
        }
        let examples = entries
            .iter()
            .take(8)
            .map(|entry| match &entry.name {
                Some(name) => format!("{} ({name})", entry.id),
                None => entry.id.clone(),
            })
            .collect::<Vec<_>>();
        let hint = if examples.is_empty() {
            format!("no {} assets were found in the local pack", kind.label())
        } else {
            format!(
                "no {} asset matched \"{query}\"; examples from the local pack: {}",
                kind.label(),
                examples.join(", ")
            )
        };
        Err(format!(
            "{hint}; run `openkart list {} --client <PATH>` to list every local ID and display name",
            kind.plural()
        ))
    }
}

fn matching_entries<'a>(
    entries: &'a [AssetEntry],
    mut matches: impl FnMut(&AssetEntry) -> bool,
) -> Vec<&'a AssetEntry> {
    entries.iter().filter(|entry| matches(entry)).collect()
}

fn resolve_matches(
    kind: AssetKind,
    query: &str,
    matches: Vec<&AssetEntry>,
) -> Result<String, String> {
    if matches.len() == 1 {
        return Ok(matches[0].id.clone());
    }
    let ids = matches
        .iter()
        .map(|entry| entry.id.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "ambiguous {} name {query:?}; choose an asset ID: {ids}",
        kind.label()
    ))
}

fn compact_whitespace(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

// Later pack overlays have priority. A missing translation must not erase
// an earlier kart name. This index never selects gameplay or paint rows.
fn item_display_names(
    kind: AssetKind,
    ids: &[String],
    names: &HashMap<(String, String), String>,
) -> Vec<String> {
    let mut result = Vec::new();
    let Some(category) = kind.item_category() else {
        return result;
    };
    for id in ids {
        if let Some(name) = names.get(&(category.to_owned(), id.clone())) {
            if !result.contains(name) {
                result.push(name.clone());
            }
        }
        if kind != AssetKind::Kart {
            break;
        }
    }
    result
}

fn build_entries(
    ids: Vec<String>,
    mut names_for: impl FnMut(&str) -> Vec<String>,
) -> Vec<AssetEntry> {
    let mut entries: Vec<AssetEntry> = ids
        .into_iter()
        .map(|id| {
            let mut names = names_for(id.rsplit('/').next().unwrap_or(&id))
                .into_iter()
                .filter(|name| !name.trim().is_empty());
            AssetEntry {
                id,
                name: names.next(),
                aliases: names.collect(),
            }
        })
        .collect();
    entries.sort_by_cached_key(|entry| (entry.id.to_ascii_lowercase(), entry.id.clone()));
    entries
}

fn read_first_document(
    client: &mut Client<'_>,
    candidates: &[String],
    parse: fn(&[u8]) -> Option<Value>,
) -> Option<Value> {
    for candidate in candidates {
        let Ok(Some(bytes)) = client.find(candidate) else {
            continue;
        };
        if let Some(root) = parse(&bytes) {
            return Some(root);
        }
    }
    None
}

pub(crate) fn region_order(region: &str, explicit: bool) -> Vec<String> {
    let mut locales = Vec::new();
    if !region.is_empty() && region != "unknown" {
        locales.push(region.to_ascii_lowercase());
    }
    let fallbacks: &[&str] = if explicit {
        &["zz"]
    } else {
        &["cn", "us", "id", "zz"]
    };
    for fallback in fallbacks {
        if !locales.iter().any(|locale| locale == fallback) {
            locales.push((*fallback).to_owned());
        }
    }
    locales
}

fn track_locale_candidates(locales: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let suffixes = locales.iter().map(|locale| format!("@{locale}"));
    for suffix in suffixes.chain([String::new()]) {
        for root in ["track_/common", "track/common"] {
            for extension in ["bml", "xml", "kml"] {
                out.push(format!("{root}/trackLocale{suffix}.{extension}"));
            }
        }
    }
    out
}

fn item_table_paths(
    locale: Option<&str>,
    extensions: [&'static str; 3],
) -> impl Iterator<Item = String> {
    let suffix = locale.map(|s| format!("@{s}")).unwrap_or_default();
    ["etc_", "etc"].into_iter().flat_map(move |root| {
        let stem = format!("{root}/itemTable{suffix}");
        extensions
            .into_iter()
            .map(move |ext| format!("{stem}.{ext}"))
    })
}

// Race equipment takes the first matching table, including for the local override.
pub(crate) fn race_item_table_candidates(locale: Option<&str>) -> impl Iterator<Item = String> {
    item_table_paths(locale, ["kml", "xml", "bml"])
}

pub(crate) fn item_table_base_candidates() -> Vec<String> {
    race_item_table_candidates(None).collect()
}

pub(crate) fn item_table_overlay_candidates(locales: &[String]) -> Vec<String> {
    // Discovery collects all overlays, XML first for each locale and root.
    locales
        .iter()
        .flat_map(|locale| item_table_paths(Some(locale), ["xml", "kml", "bml"]))
        .collect()
}

fn item_list_candidates(locales: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for locale in locales {
        for root in ["zeta_", "zeta"] {
            for extension in ["kml", "xml", "bml"] {
                out.push(format!("{root}/{locale}/shop/data/item.{extension}"));
                out.push(format!("{root}/shop/data/item@{locale}.{extension}"));
            }
        }
    }
    for root in ["zeta_", "zeta"] {
        for extension in ["kml", "xml", "bml"] {
            out.push(format!("{root}/shop/data/item.{extension}"));
        }
    }
    out
}

pub(crate) fn item_table_roots(client: &mut Client<'_>) -> Vec<Arc<Value>> {
    let mut roots = Vec::new();
    let explicit = client.region_override().is_some();
    let mut locales = region_order(client.region(), explicit);
    let mut load = |path: &str| client.catalog_table(path).ok().flatten();
    if let Some(root) = item_table_base_candidates()
        .iter()
        .find_map(|path| load(path))
    {
        roots.push(root);
    }
    if explicit {
        // Apply the selected overlay last so it wins over the shared overlay.
        locales.reverse();
    } else {
        locales.truncate(1);
    }
    let overlay_candidates = item_table_overlay_candidates(&locales);
    // Overlays are small and additive; read all matching variants if present.
    roots.extend(overlay_candidates.iter().filter_map(|path| load(path)));
    roots
}

pub(crate) fn attr<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node["attributes"].as_array()?.iter().find_map(|attribute| {
        (attribute["name"].as_str() == Some(key))
            .then(|| attribute["value"].as_str())
            .flatten()
    })
}

fn child_nodes<'a>(
    root: &'a Value,
    name: &'a str,
) -> impl DoubleEndedIterator<Item = &'a Value> + 'a {
    root["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |child| child["name"].as_str() == Some(name))
}

pub(crate) fn collect_track_locale(root: &Value, out: &mut HashMap<String, String>) {
    for track in child_nodes(root, "track") {
        let (Some(id), Some(name)) = (attr(track, "id"), attr(track, "name")) else {
            continue;
        };
        let name = name.trim();
        if !id.is_empty() && !name.is_empty() {
            out.insert(id.to_ascii_lowercase(), name.to_owned());
        }
    }
}

/// Index effective model assignments in descending display priority.
/// Locale rows can override a kart ID's model or just patch unrelated fields.
/// Only an explicit model claims the ID, so a partial patch inherits the base.
pub(crate) fn merged_item_ids(roots: &[Arc<Value>]) -> HashMap<(AssetKind, String), Vec<String>> {
    let mut out = HashMap::new();
    let mut assigned_karts = HashSet::new();
    for (node_name, kind) in [
        ("character", AssetKind::Character),
        ("kart", AssetKind::Kart),
    ] {
        for node in roots
            .iter()
            .rev()
            .flat_map(|root| child_nodes(root, node_name).rev())
        {
            let (Some(id), Some(name)) = (attr(node, "id"), attr(node, "name")) else {
                continue;
            };
            let (id, name) = (id.trim(), name.trim());
            if id.is_empty() || name.is_empty() {
                continue;
            }
            if kind == AssetKind::Kart && !assigned_karts.insert(id) {
                continue;
            }
            out.entry((kind, name.to_ascii_lowercase()))
                .or_insert_with(Vec::new)
                .push(id.to_owned());
        }
    }
    out
}

/// S-series stock is keyed by number and model. A display alias alone
/// cannot distinguish two ungraded registrations of the same model.
pub(crate) fn unique_legacy_kart(
    client: &mut Client<'_>,
    model: &str,
) -> Result<(u16, String), String> {
    let ids = merged_item_ids(&item_table_roots(client));
    let rows = ids
        .get(&(AssetKind::Kart, model.to_ascii_lowercase()))
        .map(Vec::as_slice)
        .unwrap_or_default();
    match rows {
        [] => Err(format!("no legacy kart registration for {model}")),
        [id] => Ok((
            id.parse()
                .map_err(|_| format!("invalid kart item id for {model}"))?,
            model.to_owned(),
        )),
        _ => Err(format!(
            "ambiguous kart {model}, specify --kart-item-id or kartItemId from {}",
            rows.join(", ")
        )),
    }
}

pub(crate) fn collect_item_names(root: &Value, out: &mut HashMap<(String, String), String>) {
    for item in child_nodes(root, "item") {
        let (Some(category), Some(id), Some(name)) = (
            attr(item, "itemCatId"),
            attr(item, "itemId"),
            attr(item, "itemName"),
        ) else {
            continue;
        };
        let name = name.trim();
        if !category.is_empty() && !id.is_empty() && !name.is_empty() {
            out.entry((category.to_owned(), id.to_owned()))
                .or_insert_with(|| name.to_owned());
        }
    }
}

fn load_track_names(client: &mut Client<'_>, locales: &[String]) -> HashMap<String, String> {
    let Some(root) = read_first_document(client, &track_locale_candidates(locales), parse_document)
    else {
        return HashMap::new();
    };
    let mut names = HashMap::new();
    collect_track_locale(&root, &mut names);
    names
}

pub(crate) type ItemNames = HashMap<(String, String), String>;

// Older regional item lists can omit the UTF-16 XML declaration.
fn parse_item_list(bytes: &[u8]) -> Option<Value> {
    parse_document(bytes).or_else(|| openkart_resources::text_shop_xml(bytes).ok())
}

pub(crate) fn load_item_names(client: &mut Client<'_>, locales: &[String]) -> Arc<ItemNames> {
    if let Some((order, names)) = &client.item_names {
        if order == locales {
            return Arc::clone(names);
        }
    }
    let Some(root) = read_first_document(client, &item_list_candidates(locales), parse_item_list)
    else {
        return Arc::default();
    };
    let mut names = HashMap::new();
    collect_item_names(&root, &mut names);
    let names = Arc::new(names);
    client.item_names = Some((locales.to_vec(), Arc::clone(&names)));
    names
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActorPaint {
    pub primary: u32,
    pub highlight: u32,
    pub rank: u32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PaintTable {
    palette: HashMap<u32, ActorPaint>,
    actors: HashMap<(AssetKind, String), u32>,
    actor_ids: HashMap<(AssetKind, u32), String>,
    fallback: Option<ActorPaint>,
}

impl PaintTable {
    pub(crate) fn load(client: &mut Client<'_>) -> Arc<Self> {
        if let Some(paints) = &client.paints {
            return Arc::clone(paints);
        }
        let mut table = Self::default();
        for root in item_table_roots(client) {
            table.collect(&root);
        }
        table.finish();
        let table = Arc::new(table);
        client.paints = Some(Arc::clone(&table));
        table
    }

    fn collect(&mut self, root: &Value) {
        for color in child_nodes(root, "color") {
            let (Some(id), Some(base), Some(high)) = (
                attr(color, "id").and_then(parse_u32),
                attr(color, "base").and_then(parse_argb),
                attr(color, "high").and_then(parse_argb),
            ) else {
                continue;
            };
            self.palette.insert(
                id,
                ActorPaint {
                    primary: base,
                    highlight: high,
                    rank: attr(color, "rank").and_then(parse_argb).unwrap_or(base),
                },
            );
        }
        for (node_name, kind) in [
            ("character", AssetKind::Character),
            ("kart", AssetKind::Kart),
        ] {
            for node in child_nodes(root, node_name) {
                if let (Some(name), Some(id)) =
                    (attr(node, "name"), attr(node, "id").and_then(parse_u32))
                {
                    self.actor_ids.insert((kind, id), name.to_owned());
                }
                let (Some(name), Some(color_id)) = (
                    attr(node, "name"),
                    attr(node, "orgColorId").and_then(parse_u32),
                ) else {
                    continue;
                };
                self.actors
                    .insert((kind, name.to_ascii_lowercase()), color_id);
            }
        }
    }

    fn finish(&mut self) {
        self.fallback = self
            .palette
            .get(&2)
            .or_else(|| self.palette.get(&1))
            .copied();
    }

    pub(crate) fn paint(&self, kind: AssetKind, id: &str) -> Option<ActorPaint> {
        self.actors
            .get(&(kind, id.to_ascii_lowercase()))
            .and_then(|color_id| self.palette.get(color_id))
            .copied()
            .or(self.fallback)
    }

    pub(crate) fn actor_name(&self, kind: AssetKind, id: u32) -> Option<&str> {
        self.actor_ids.get(&(kind, id)).map(String::as_str)
    }

    pub(crate) fn by_color_id(&self, id: u32) -> Option<ActorPaint> {
        self.palette.get(&id).copied()
    }

    pub(crate) fn color_id(&self, kind: AssetKind, id: &str) -> Option<u32> {
        self.actors.get(&(kind, id.to_ascii_lowercase())).copied()
    }
}

fn parse_u32(text: &str) -> Option<u32> {
    text.trim().parse().ok()
}

pub(crate) fn parse_argb(text: &str) -> Option<u32> {
    let values: Vec<u32> = text
        .split_whitespace()
        .map(|value| value.parse().ok())
        .collect::<Option<Vec<_>>>()?;
    if values.len() != 4 || values.iter().any(|value| *value > 255) {
        return None;
    }
    Some((values[0] << 24) | (values[1] << 16) | (values[2] << 8) | values[3])
}

fn track_table_candidates() -> Vec<String> {
    let mut out = Vec::new();
    for root in ["track_/common", "track/common"] {
        for name in ["track", "track@zz", "track@cn", "track@us", "track@id"] {
            for extension in ["bml", "xml", "kml"] {
                out.push(format!("{root}/{name}.{extension}"));
            }
        }
    }
    out
}

pub(crate) fn is_catalog_track(client: &mut Client<'_>, id: &str) -> bool {
    track_table_candidates().iter().any(|path| {
        client
            .find(path)
            .ok()
            .flatten()
            .and_then(|bytes| parse_document(&bytes))
            .is_some_and(|root| contains_catalog_track(&root, id))
    })
}

fn contains_catalog_track(root: &Value, id: &str) -> bool {
    child_nodes(root, "track").any(|track| {
        !matches!(attr(track, "externalDriving"), Some("true" | "1"))
            && ["id", "folder"].iter().any(|field| {
                attr(track, field).is_some_and(|value| value.trim().eq_ignore_ascii_case(id))
            })
    })
}

fn collect_track_laps(root: &Value, out: &mut HashMap<String, u32>) {
    for track in child_nodes(root, "track") {
        let Some(laps) = attr(track, "laps").and_then(|value| value.trim().parse::<u32>().ok())
        else {
            continue;
        };
        if laps == 0 {
            continue;
        }
        for key in ["id", "folder"] {
            if let Some(value) = attr(track, key).filter(|value| !value.trim().is_empty()) {
                out.insert(value.trim().to_ascii_lowercase(), laps);
            }
        }
    }
}

pub(crate) fn load_track_laps(client: &mut Client<'_>) -> HashMap<String, u32> {
    let mut laps = HashMap::new();
    for candidate in track_table_candidates() {
        let Ok(Some(bytes)) = client.find(&candidate) else {
            continue;
        };
        if let Some(root) = parse_document(&bytes) {
            collect_track_laps(&root, &mut laps);
        }
    }
    laps
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn record_catalog_admits_course_ids_and_folders_and_excludes_external_routes() {
        let xml = "\u{feff}<?xml version='1.0' encoding='UTF-16'?><trackList>\
            <track id='city' folder='city_R01'/><track id='custom' externalDriving='true'/>\
            </trackList>";
        let bytes: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let root = parse_document(&bytes).unwrap();
        assert!(contains_catalog_track(&root, "city"));
        assert!(contains_catalog_track(&root, "CITY_r01"));
        assert!(!contains_catalog_track(&root, "custom"));
        assert!(!contains_catalog_track(&root, "unlisted"));
    }

    fn node(name: &str, attributes: &[(&str, &str)], children: Vec<Value>) -> Value {
        json!({
            "name": name,
            "text": "",
            "attributes": attributes
                .iter()
                .map(|(name, value)| json!({"name": name, "value": value}))
                .collect::<Vec<_>>(),
            "children": children,
        })
    }

    #[test]
    fn track_locale_maps_ids_to_localized_names() {
        let root = node(
            "trackList",
            &[],
            vec![
                node(
                    "track",
                    &[("id", "Alpha_R01"), ("name", "Alpha Speedway")],
                    vec![],
                ),
                node("track", &[("id", "beta_I01")], vec![]),
            ],
        );
        let mut names = HashMap::new();
        collect_track_locale(&root, &mut names);
        assert_eq!(
            names.get("alpha_r01").map(String::as_str),
            Some("Alpha Speedway")
        );
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn item_tables_map_asset_names_to_item_ids_by_kind() {
        let root = node(
            "itemtable",
            &[],
            vec![
                node(
                    "character",
                    &[("id", "7"), ("name", "hero"), ("orgColorId", "1")],
                    vec![],
                ),
                node("kart", &[("id", "42"), ("name", "PracticeKart")], vec![]),
            ],
        );
        let ids = merged_item_ids(&[Arc::new(root)]);
        assert_eq!(
            ids.get(&(AssetKind::Character, "hero".into()))
                .and_then(|ids| ids.first())
                .map(String::as_str),
            Some("7")
        );
        assert_eq!(
            ids.get(&(AssetKind::Kart, "practicekart".into()))
                .and_then(|ids| ids.first())
                .map(String::as_str),
            Some("42")
        );
    }

    #[test]
    fn kart_overlay_moves_only_the_reassigned_id_before_name_lookup() {
        let base = node(
            "itemtable",
            &[],
            vec![
                node("kart", &[("id", "1"), ("name", "Old")], vec![]),
                node("kart", &[("id", "2"), ("name", "Old")], vec![]),
                node("kart", &[("id", "3"), ("name", "Untranslated")], vec![]),
                node("character", &[("id", "2"), ("name", "Driver")], vec![]),
            ],
        );
        let overlay = node(
            "itemtable",
            &[],
            vec![
                node("kart", &[("id", "1"), ("grade", "7")], vec![]),
                node("kart", &[("id", "2"), ("name", "New")], vec![]),
            ],
        );
        let ids = merged_item_ids(&[Arc::new(base), Arc::new(overlay)]);
        assert_eq!(ids[&(AssetKind::Character, "driver".into())], ["2"]);
        let names = HashMap::from([
            (("3".into(), "1".into()), "原车".into()),
            (("3".into(), "2".into()), "新车".into()),
        ]);
        let entries = build_entries(
            vec!["Old".into(), "New".into(), "Untranslated".into()],
            |model| {
                item_display_names(
                    AssetKind::Kart,
                    &ids[&(AssetKind::Kart, model.to_ascii_lowercase())],
                    &names,
                )
            },
        );
        let catalog = test_catalog(vec![], entries, vec![]);
        assert_eq!(catalog.resolve(AssetKind::Kart, "原车").unwrap(), "Old");
        assert_eq!(catalog.resolve(AssetKind::Kart, "新车").unwrap(), "New");
        assert_eq!(
            catalog.entries(AssetKind::Kart)[2].display_name(),
            "Untranslated"
        );
    }

    #[test]
    fn shared_kart_keeps_distinct_names_despite_an_untranslated_overlay() {
        let roots = ["1", "2", "2", "3"].map(|id| {
            let row = node("kart", &[("id", id), ("name", "Shared")], vec![]);
            Arc::new(node("itemtable", &[], vec![row]))
        });
        let ids = merged_item_ids(&roots);
        let names = HashMap::from([
            (("3".into(), "1".into()), "First Edition".into()),
            (("3".into(), "2".into()), "Second".into()),
        ]);
        let entries = build_entries(vec!["folder/Shared".into()], |id| {
            item_display_names(
                AssetKind::Kart,
                &ids[&(AssetKind::Kart, id.to_ascii_lowercase())],
                &names,
            )
        });
        assert_eq!(entries[0].display_name(), "Second");
        assert_eq!(entries[0].aliases, ["First Edition"]);
        assert_eq!(
            serde_json::to_value(&entries[0]).unwrap(),
            serde_json::json!({"id":"folder/Shared","name":"Second"})
        );
        let catalog = test_catalog(vec![], entries, vec![]);
        for query in ["First Edition", "firstedition", "Second"] {
            assert_eq!(
                catalog.resolve(AssetKind::Kart, query).unwrap(),
                "folder/Shared"
            );
        }
    }

    #[test]
    fn item_lists_read_legacy_names_without_an_xml_declaration() {
        let bytes = "\u{feff}<itemList><item itemCatId='1' itemId='7' itemName='车手'/></itemList>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut names = HashMap::new();
        collect_item_names(&parse_item_list(&bytes).unwrap(), &mut names);
        assert_eq!(names[&("1".into(), "7".into())], "车手");
    }

    #[test]
    fn item_lists_keep_categories_separate() {
        let root = node(
            "itemList",
            &[],
            vec![
                node(
                    "item",
                    &[("itemCatId", "1"), ("itemId", "42"), ("itemName", "Driver")],
                    vec![],
                ),
                node(
                    "item",
                    &[("itemCatId", "3"), ("itemId", "42"), ("itemName", "Kart")],
                    vec![],
                ),
            ],
        );
        let mut names = HashMap::new();
        collect_item_names(&root, &mut names);
        assert_eq!(
            names.get(&("1".into(), "42".into())).map(String::as_str),
            Some("Driver")
        );
        assert_eq!(
            names.get(&("3".into(), "42".into())).map(String::as_str),
            Some("Kart")
        );
    }

    #[test]
    fn entries_sort_case_insensitively_and_fall_back_to_ids() {
        let entries = build_entries(vec!["Zeta".into(), "alpha".into(), "Beta".into()], |id| {
            (id == "alpha")
                .then(|| "Alpha Name".into())
                .into_iter()
                .collect()
        });
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "Beta", "Zeta"]
        );
        assert_eq!(entries[0].display_name(), "Alpha Name");
        assert_eq!(entries[1].display_name(), "Beta");
    }

    #[test]
    fn resolve_accepts_ids_and_localized_names_case_insensitively() {
        let catalog = test_catalog(
            vec![AssetEntry {
                aliases: Vec::new(),
                id: "sample_R01".into(),
                name: Some("Sample Speedway".into()),
            }],
            vec![AssetEntry {
                aliases: Vec::new(),
                id: "sampleKart".into(),
                name: None,
            }],
            vec![AssetEntry {
                aliases: Vec::new(),
                id: "sampleDriver".into(),
                name: Some("Sample Driver".into()),
            }],
        );
        assert_eq!(
            catalog.resolve(AssetKind::Track, "SAMPLE_R01").unwrap(),
            "sample_R01"
        );
        assert_eq!(
            catalog
                .resolve(AssetKind::Track, "sample speedway")
                .unwrap(),
            "sample_R01"
        );
        assert_eq!(
            catalog
                .resolve(AssetKind::Character, "Sample Driver")
                .unwrap(),
            "sampleDriver"
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "samplekart").unwrap(),
            "sampleKart"
        );
        let err = catalog.resolve(AssetKind::Track, "missing").unwrap_err();
        assert!(err.contains("openkart list tracks"));
        assert!(err.contains("sample_R01"));
        let empty = test_catalog(vec![], vec![], vec![]);
        let err = empty.resolve(AssetKind::Kart, "anything").unwrap_err();
        assert!(err.contains("no kart assets were found"));
    }

    #[test]
    fn entries_keep_a_stable_json_shape_with_null_names() {
        let entries = vec![AssetEntry {
            aliases: Vec::new(),
            id: "alpha".into(),
            name: None,
        }];
        assert_eq!(
            serde_json::to_string(&entries).unwrap(),
            r#"[{"id":"alpha","name":null}]"#
        );
    }

    #[test]
    fn equipment_prefers_kml_while_discovery_collects_xml_first() {
        let race = race_item_table_candidates(Some("cn")).collect::<Vec<_>>();
        assert_eq!(
            race,
            [
                "etc_/itemTable@cn.kml",
                "etc_/itemTable@cn.xml",
                "etc_/itemTable@cn.bml",
                "etc/itemTable@cn.kml",
                "etc/itemTable@cn.xml",
                "etc/itemTable@cn.bml"
            ]
        );
        let overlays = item_table_overlay_candidates(&["cn".into(), "zz".into()]);
        assert_eq!(overlays[0], "etc_/itemTable@cn.xml");
        assert_eq!(overlays[6], "etc_/itemTable@zz.xml");
    }

    #[test]
    fn candidate_paths_cover_both_underscored_and_plain_pack_roots() {
        let locales = region_order("cn", true);
        let tracks = track_locale_candidates(&locales);
        assert!(tracks.contains(&"track_/common/trackLocale@cn.bml".to_owned()));
        assert!(tracks.contains(&"track/common/trackLocale@cn.xml".to_owned()));
        let tables = item_table_base_candidates();
        assert!(tables.contains(&"etc_/itemTable.kml".to_owned()));
        assert!(tables.contains(&"etc/itemTable.bml".to_owned()));
        let items = item_list_candidates(&locales);
        assert!(items.contains(&"zeta_/cn/shop/data/item.bml".to_owned()));
        assert!(items.contains(&"zeta/cn/shop/data/item.kml".to_owned()));
    }

    fn test_catalog(
        tracks: Vec<AssetEntry>,
        karts: Vec<AssetEntry>,
        characters: Vec<AssetEntry>,
    ) -> Catalog {
        Catalog {
            tracks,
            karts,
            characters,
            track_laps: HashMap::new(),
            modern: true,
            p2626: false,
            legacy_s: false,
            paints: Arc::default(),
        }
    }

    #[test]
    fn p2626_namespaces_and_speed_offers_are_distinct() {
        let kart = |id: &str| AssetEntry {
            aliases: Vec::new(),
            id: id.into(),
            name: None,
        };
        let catalog = Catalog {
            p2626: true,
            ..test_catalog(
                vec![],
                vec![kart("kart/test"), kart("kart_/test"), kart("kart/stock")],
                vec![],
            )
        };
        assert!(catalog
            .resolve(AssetKind::Kart, "test")
            .unwrap_err()
            .contains("ambiguous"));
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "kart/test").unwrap(),
            "kart/test"
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "kart_/test").unwrap(),
            "kart_/test"
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "stock").unwrap(),
            "kart/stock"
        );
        assert_eq!(catalog.default_speed(), SpeedGrade::Standard);
        assert_eq!(catalog.speed_grades().len(), 5);
        assert!(catalog.resolve_speed(Some("s4")).is_err());
    }

    #[test]
    fn duplicate_kart_display_names_list_all_asset_id_candidates() {
        let entry = |id: &str, name: &str| AssetEntry {
            aliases: Vec::new(),
            id: id.into(),
            name: Some(name.into()),
        };
        let catalog = test_catalog(
            vec![],
            vec![
                entry("skuna1", "纵帆海盗船"),
                entry("skuna1R", "纵帆海盗船"),
                entry("whiteKnightV1", "光明骑士 V1"),
            ],
            vec![],
        );
        let error = catalog.resolve(AssetKind::Kart, "纵帆海盗船").unwrap_err();
        assert!(error.contains("skuna1, skuna1R"), "{error}");
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "skuna1R").unwrap(),
            "skuna1R"
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "光明骑士 V1").unwrap(),
            "whiteKnightV1"
        );
    }

    #[test]
    fn kart_display_name_match_prefers_exact_spacing_then_ignores_whitespace() {
        let entry = |id: &str, name: &str| AssetEntry {
            aliases: Vec::new(),
            id: id.into(),
            name: Some(name.into()),
        };
        let catalog = test_catalog(
            vec![],
            vec![entry("cotton6R", "棉花糖 SR-R"), entry("cotton6", "棉花糖")],
            vec![],
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "棉花糖 SR-R").unwrap(),
            "cotton6R"
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "棉花糖SR-R").unwrap(),
            "cotton6R"
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "COTTON6R").unwrap(),
            "cotton6R"
        );
    }

    #[test]
    fn whitespace_fallback_reports_ambiguity_for_all_candidates() {
        let entry = |id: &str, name: &str| AssetEntry {
            aliases: Vec::new(),
            id: id.into(),
            name: Some(name.into()),
        };
        let catalog = test_catalog(
            vec![],
            vec![entry("one", "Silver Wing"), entry("two", "SilverWing")],
            vec![],
        );
        assert_eq!(
            catalog.resolve(AssetKind::Kart, "Silver Wing").unwrap(),
            "one"
        );
        let error = catalog
            .resolve(AssetKind::Kart, "Silv er Wing")
            .unwrap_err();
        assert!(error.contains("one, two"), "{error}");
    }

    #[test]
    fn track_table_laps_are_indexed_by_id_and_folder() {
        let root = node(
            "trackList",
            &[],
            vec![
                node(
                    "track",
                    &[
                        ("id", "village_R01"),
                        ("folder", "village_R01"),
                        ("laps", "2"),
                    ],
                    vec![],
                ),
                node("track", &[("id", "bad"), ("laps", "0")], vec![]),
                node("track", &[("id", "missingLaps")], vec![]),
            ],
        );
        let mut laps = HashMap::new();
        collect_track_laps(&root, &mut laps);
        assert_eq!(laps.get("village_r01"), Some(&2));
        assert_eq!(laps.len(), 1);
    }

    #[test]
    fn actor_paint_uses_authored_org_color_id_and_palette_bytes() {
        let root = node(
            "itemtable",
            &[],
            vec![
                node(
                    "color",
                    &[
                        ("id", "1"),
                        ("base", "255 232 39 6"),
                        ("high", "255 255 186 0"),
                    ],
                    vec![],
                ),
                node(
                    "color",
                    &[
                        ("id", "27"),
                        ("base", "255 150 15 18"),
                        ("high", "255 230 0 0"),
                        ("rank", "255 18 52 86"),
                    ],
                    vec![],
                ),
                node(
                    "character",
                    &[("id", "1"), ("name", "bazzi"), ("orgColorId", "1")],
                    vec![],
                ),
                node(
                    "kart",
                    &[
                        ("id", "1170"),
                        ("name", "dragonSaberX"),
                        ("orgColorId", "27"),
                    ],
                    vec![],
                ),
            ],
        );
        let mut paints = PaintTable::default();
        paints.collect(&root);
        paints.finish();
        assert_eq!(
            paints.paint(AssetKind::Character, "Bazzi"),
            Some(ActorPaint {
                primary: 0xffe82706,
                highlight: 0xffffba00,
                rank: 0xffe82706,
            })
        );
        assert_eq!(
            paints.paint(AssetKind::Kart, "dragonSaberX"),
            Some(ActorPaint {
                primary: 0xff960f12,
                highlight: 0xffe60000,
                rank: 0xff123456,
            })
        );
        assert_eq!(
            paints.paint(AssetKind::Kart, "unknown"),
            Some(ActorPaint {
                primary: 0xffe82706,
                highlight: 0xffffba00,
                rank: 0xffe82706,
            })
        );
        assert_eq!(parse_argb("255 232 39 6"), Some(0xffe82706));
        assert_eq!(parse_argb("255 232 39"), None);
        assert_eq!(parse_argb("256 0 0 0"), None);
    }

    #[test]
    fn pack_speed_resolution_uses_layout_and_reports_supported_grades() {
        let catalog = test_catalog(vec![], vec![], vec![]);
        assert_eq!(catalog.default_speed(), SpeedGrade::Standard);
        assert_eq!(catalog.resolve_speed(None).unwrap(), SpeedGrade::Standard);
        assert_eq!(catalog.resolve_speed(Some("S3")).unwrap(), SpeedGrade::S3);
        let error = catalog.resolve_speed(Some("l1")).unwrap_err();
        assert!(
            error.contains("not available in this local pack"),
            "{error}"
        );
        assert!(error.contains("standard"), "{error}");
        assert!(error.contains("s3"), "{error}");
        assert!(error.contains("auto default: standard"), "{error}");

        let classic = Catalog {
            modern: false,
            ..test_catalog(vec![], vec![], vec![])
        };
        assert_eq!(classic.default_speed(), SpeedGrade::L1);
        assert_eq!(classic.resolve_speed(None).unwrap(), SpeedGrade::L1);
        assert_eq!(
            classic.resolve_speed(Some("rookie")).unwrap(),
            SpeedGrade::Rookie
        );
        let error = classic.resolve_speed(Some("standard")).unwrap_err();
        assert!(error.contains("rookie"), "{error}");
        assert!(error.contains("auto default: l1"), "{error}");
        assert!(classic.resolve_speed(Some("s1")).is_err());
        let series = Catalog {
            legacy_s: true,
            ..classic
        };
        assert_eq!(series.resolve_speed(None).unwrap(), SpeedGrade::L1);
        for (index, speed) in ["s1", "s2", "s3"].into_iter().enumerate() {
            let grade = series.resolve_speed(Some(speed)).unwrap();
            assert_eq!(grade.historical_s_selector(), Some(index as u8));
        }
        for speed in ["standard", "s0", "s4", "infinite"] {
            assert!(series.resolve_speed(Some(speed)).is_err());
        }
        for grade in SpeedGrade::available_for_pack(false) {
            assert!(series.speed_grades().contains(&grade));
            assert_eq!(grade.historical_s_selector(), None);
        }
    }

    #[test]
    fn track_default_laps_fall_back_to_three() {
        let mut catalog = test_catalog(vec![], vec![], vec![]);
        catalog.track_laps.insert("village_r01".into(), 2);
        assert_eq!(catalog.track_laps("village_R01"), Some(2));
        assert_eq!(catalog.default_laps("village_R01"), 2);
        assert_eq!(catalog.default_laps("missing"), 3);
    }

    #[test]
    fn xml_documents_and_binary_documents_share_the_same_node_shape() {
        let xml = "\u{feff}<?xml version='1.0' encoding='UTF-16'?><trackList><track id='a' name='A'/></trackList>";
        let utf16: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let root = parse_document(&utf16).unwrap();
        assert_eq!(root["name"], "trackList");

        fn put_string(out: &mut Vec<u8>, text: &str) {
            let units: Vec<u16> = text.encode_utf16().collect();
            out.extend_from_slice(&(units.len() as u32).to_le_bytes());
            for unit in units {
                out.extend_from_slice(&unit.to_le_bytes());
            }
        }
        let mut binary = Vec::new();
        put_string(&mut binary, "trackList");
        put_string(&mut binary, "");
        binary.extend_from_slice(&0u32.to_le_bytes());
        binary.extend_from_slice(&1u32.to_le_bytes());
        put_string(&mut binary, "track");
        put_string(&mut binary, "");
        binary.extend_from_slice(&(2u32).to_le_bytes());
        put_string(&mut binary, "id");
        put_string(&mut binary, "a");
        put_string(&mut binary, "name");
        put_string(&mut binary, "A");
        binary.extend_from_slice(&0u32.to_le_bytes());
        let root = parse_document(&binary).unwrap();
        let mut names = HashMap::new();
        collect_track_locale(&root, &mut names);
        assert_eq!(names.get("a").map(String::as_str), Some("A"));
    }
}

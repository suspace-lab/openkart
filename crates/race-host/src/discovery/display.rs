//! Optional client UI tables, read only for browsing. Race defaults and
//! equipment resolution use the original discovery indices.
use super::*;
use crate::RacePack;
use openkart_resources::equipment::catalog::{EquipmentRow, EquipmentSlot};

#[derive(Default)]
pub struct DisplayOrder {
    themes: HashMap<String, usize>,
    tracks: HashMap<String, usize>,
    items: HashMap<String, HashMap<u32, usize>>,
}

impl RacePack {
    pub fn display_order(&mut self) -> Result<DisplayOrder, String> {
        let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
        let mut order = DisplayOrder::items(client);
        let locales = region_order(client.region(), client.region_override().is_some());
        let paths = locales
            .iter()
            .map(|locale| format!("dialog2_/selectTrackEx/config@{locale}.bml"))
            .collect::<Vec<_>>();
        if let Some(config) = read_first_document(client, &paths, read_pack_document) {
            for tab in
                child_nodes(&config, "themeTabOrder").flat_map(|tabs| child_nodes(tabs, "theme"))
            {
                if let Some(theme) = attr(tab, "id") {
                    let rank = order.themes.len();
                    order
                        .themes
                        .entry(theme.to_ascii_lowercase())
                        .or_insert(rank);
                }
            }
        }
        for paths in [track_locale_candidates(&locales), track_table_candidates()] {
            if let Some(doc) = read_first_document(client, &paths, read_pack_document) {
                for track in child_nodes(&doc, "track") {
                    let rank = order.tracks.len();
                    for id in ["id", "folder"]
                        .into_iter()
                        .filter_map(|key| attr(track, key))
                    {
                        order.tracks.entry(id.to_ascii_lowercase()).or_insert(rank);
                    }
                }
            }
        }
        Ok(order)
    }
}

impl DisplayOrder {
    const XUN: &'static str = "\u{8fc5}";

    /// Newest first. The first nine entries correspond to engineGrade 9 through 1.
    pub const KART_ENGINES: [&'static str; 13] = [
        Self::XUN,
        "V1",
        "X",
        "9",
        "New",
        "HT",
        "Z7",
        "SR",
        "PRO",
        "R4",
        "G3",
        "E2",
        "C1",
    ];

    fn grade_label(grade: Option<&str>) -> Option<&'static str> {
        let n = grade?.trim().parse::<usize>().ok()?;
        (1..=9).contains(&n).then(|| Self::KART_ENGINES[9 - n])
    }

    /// Some packs group the early generations with PRO or omit engineGrade.
    /// Prefer explicit generation tokens over guesses from model serial numbers.
    pub fn kart_engine(entry: &AssetEntry, grade: Option<&str>) -> Option<&'static str> {
        let engines = Self::KART_ENGINES;
        let label = Self::grade_label(grade);
        let candidates = match label {
            Some("PRO") => &engines[8..],
            None => &engines[..],
            _ => return label,
        };
        for name in entry.names() {
            for word in name.rsplit(|c: char| !c.is_ascii_alphanumeric()) {
                // A hyphenated model name like SRX-9 or COOPER-X is not a generation.
                if word.len() == 1
                    && !name
                        .strip_suffix(word)
                        .is_some_and(|s| s.ends_with(char::is_whitespace))
                {
                    continue;
                }
                if let Some(label) = candidates.iter().find(|s| word.eq_ignore_ascii_case(s)) {
                    return Some(label);
                }
            }
            if grade.is_none() && name.ends_with(Self::XUN) {
                return Some(Self::XUN);
            }
        }
        // A model can have no localized name, e.g. practiceR4. Match an
        // explicit uppercase suffix, never the trailing digit of an ID.
        let model = entry.id.split('_').next().unwrap_or_default();
        if let Some(label) = candidates
            .iter()
            .find(|s| s.len() > 1 && model.ends_with(**s))
        {
            return Some(label);
        }
        if grade.is_none() && model.ends_with("XUN") {
            return Some(Self::XUN);
        }
        label
    }

    pub(crate) fn items(client: &mut Client<'_>) -> Self {
        let mut order = Self::default();
        let locales = region_order(client.region(), client.region_override().is_some());
        let paths = locales
            .iter()
            .map(|locale| format!("zeta_/{locale}/content/itemDictionary.xml"))
            .collect::<Vec<_>>();
        if let Some(doc) = read_first_document(client, &paths, read_pack_document) {
            for item in child_nodes(&doc, "item") {
                if let (Some(tag), Some(values)) = (attr(item, "name"), attr(item, "values")) {
                    order.add(tag, values.split(',').filter_map(parse_u32));
                }
            }
        }
        // Keep registrations outside the dictionary, including old clients
        // without a dictionary. Local overrides keep the first position.
        for table in item_table_roots(client) {
            for row in table["children"].as_array().into_iter().flatten() {
                if let (Some(tag), Some(id)) =
                    (row["name"].as_str(), attr(row, "id").and_then(parse_u32))
                {
                    order.add(tag, [id]);
                }
            }
        }
        order
    }

    fn add(&mut self, tag: &str, ids: impl IntoIterator<Item = u32>) {
        let ranks = self.items.entry(tag.to_owned()).or_default();
        for id in ids {
            let rank = ranks.len();
            ranks.entry(id).or_insert(rank);
        }
    }

    pub fn equipment(&self, slot: EquipmentSlot, rows: &mut [EquipmentRow<'_>]) {
        rows.sort_by_key(|row| {
            let group = slot
                .categories()
                .iter()
                .position(|&(tag, _, _)| row.tag == tag);
            let rank = self
                .items
                .get(row.tag)
                .and_then(|ids| ids.get(&u32::from(row.id)));
            (group, rank.copied().unwrap_or(usize::MAX))
        });
    }

    pub fn entries(&self, catalog: &Catalog, kind: AssetKind) -> Vec<AssetEntry> {
        let mut rows = catalog.entries(kind).to_vec();
        let mut models = HashMap::new();
        if let Some(ids) = self.items.get(kind.label()) {
            for (&id, &rank) in ids {
                if let Some(model) = catalog.paints.actor_name(kind, id) {
                    let best = models.entry(model.to_ascii_lowercase()).or_insert(rank);
                    *best = (*best).min(rank);
                }
            }
        }
        rows.sort_by_cached_key(|row| {
            let id = row
                .id
                .rsplit('/')
                .next()
                .unwrap_or(&row.id)
                .to_ascii_lowercase();
            let (theme, position) = if kind == AssetKind::Track {
                let theme = id
                    .split_once('_')
                    .and_then(|(prefix, _)| self.themes.get(prefix));
                (theme.copied().unwrap_or(usize::MAX), self.tracks.get(&id))
            } else {
                (0, models.get(&id))
            };
            (
                theme,
                position.copied().unwrap_or(usize::MAX),
                row.id.clone(),
            )
        });
        rows
    }
}

impl RacePack {
    /// Inspect just the index so a player can see menus before loading a catalog.
    pub fn menu_region(directory: &std::path::Path, region: Region) -> Region {
        if region != Region::Auto {
            return region;
        }
        Client::open_with_region(directory, region)
            .ok()
            .and_then(|c| c.region().parse().ok())
            .unwrap_or(region)
    }

    /// Optional display filters, keyed by model ID. Never change the discovery order.
    pub fn menu_filters(
        &mut self,
        kind: AssetKind,
    ) -> HashMap<String, Vec<(&'static str, String)>> {
        self.menu_filters_for(kind, &[])
    }

    /// Include localized model names when a pack has only coarse engine grades.
    pub fn menu_filters_for(
        &mut self,
        kind: AssetKind,
        entries: &[AssetEntry],
    ) -> HashMap<String, Vec<(&'static str, String)>> {
        let mut result = HashMap::new();
        let Some(client) = self.prepared.as_mut() else {
            return result;
        };
        let locale = client.region().to_owned();
        let mut words = HashMap::new();
        let paths = [
            "etc_/baseStringBag.xml",
            "etc_/baseStringBag.bml",
            "etc/baseStringBag.xml",
        ]
        .map(String::from);
        if let Some(root) = read_first_document(client, &paths, read_pack_document) {
            for key in child_nodes(&root, "k") {
                if let (Some(name), Some(value)) = (
                    attr(key, "n"),
                    child_nodes(key, "m")
                        .find(|m| attr(m, "c") == Some(&locale))
                        .and_then(|m| attr(m, "v")),
                ) {
                    if !value.trim().is_empty() {
                        words.insert(name.to_ascii_lowercase(), value.to_string());
                    }
                }
            }
        }
        if kind == AssetKind::Track {
            for path in track_table_candidates() {
                let Some(root) = catalog_document(client, &path, read_pack_document) else {
                    continue;
                };
                for row in child_nodes(&root, "track") {
                    let Some(id) = attr(row, "id") else { continue };
                    let mut tags = Vec::new();
                    if let Some(theme) =
                        attr(row, "theme").or_else(|| id.split_once('_').map(|p| p.0))
                    {
                        let name = theme.to_ascii_lowercase();
                        let suffix = match name.as_str() {
                            "maple" => "maplestory",
                            "mabi" => "mabinogi",
                            s => s,
                        };
                        tags.push((
                            "theme",
                            words
                                .get(&format!("theme{suffix}"))
                                .cloned()
                                .unwrap_or(name),
                        ));
                    }
                    if let Some(mode) =
                        attr(row, "gameType").filter(|s| matches!(*s, "item" | "speed"))
                    {
                        tags.push((
                            "mode",
                            words
                                .get(&format!("{mode}game"))
                                .cloned()
                                .unwrap_or_else(|| mode.into()),
                        ));
                    }
                    if let Some(level) = attr(row, "difficulty") {
                        tags.push(("difficulty", level.into()));
                    }
                    if !tags.is_empty() {
                        result.insert(id.to_ascii_lowercase(), tags);
                    }
                }
            }
        } else if kind == AssetKind::Kart {
            let mut models: HashMap<_, _> = entries
                .iter()
                .map(|entry| (entry.id.to_ascii_lowercase(), entry))
                .collect();
            let Ok(items) = self.equipment_catalog() else {
                return result;
            };
            for row in items.unique_items(EquipmentSlot::Kart).0 {
                let Some(id) = row.internal else { continue };
                let mut tags = Vec::new();
                let mode = match row.row.attr("kartType") {
                    Some("1") => Some("item"),
                    Some("2") => Some("speed"),
                    _ => None,
                };
                if let Some(mode) = mode {
                    tags.push((
                        "mode",
                        words
                            .get(&format!("{mode}kart"))
                            .cloned()
                            .unwrap_or_else(|| mode.into()),
                    ));
                }
                let series = [
                    "", "burst", "saber", "cotton", "solid", "marathon", "plasma", "etc", "pccafe",
                ];
                if let Some(key) = row
                    .row
                    .attr("subCat")
                    .and_then(|v| v.parse::<usize>().ok())
                    .and_then(|i| series.get(i))
                    .filter(|v| !v.is_empty())
                {
                    tags.push((
                        "series",
                        words.get(*key).cloned().unwrap_or_else(|| key.to_string()),
                    ));
                }
                let key = id.to_ascii_lowercase();
                if result.contains_key(&key) {
                    continue;
                }
                let grade = row.row.attr("engineGrade");
                let label = match models.remove(&key) {
                    Some(entry) => DisplayOrder::kart_engine(entry, grade),
                    None => DisplayOrder::grade_label(grade),
                };
                if let Some(label) = label {
                    tags.push(("engine", label.to_owned()));
                }
                result.insert(key, tags);
            }
            for (key, entry) in models {
                if let Some(label) = DisplayOrder::kart_engine(entry, None) {
                    result.insert(key, vec![("engine", label.to_owned())]);
                }
            }
        }
        result
    }
}

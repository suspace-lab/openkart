//! A read-only snapshot. Discovery, row lookup and tuning share one RacePack.
use super::Failure;
use crate::{
    search, Appearance, AssetEntry, AssetKind, Catalog, EquipmentSlot, RaceMode, RacePack, Region,
};
use clap::{Args, Subcommand, ValueEnum};
use openkart_runtime::{host::tuning::Tuning, Era};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::PathBuf};

pub(super) const PAGE_LIMIT: u16 = 100;
pub(super) const PAGE_DEFAULT: u16 = 20;
pub(super) const MAX_ITEMS: usize = 4096;
pub(super) const MAX_BYTES: usize = 8 * 1024 * 1024;
type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug, Args)]
pub struct Pack {
    /// Local Data directory.
    #[arg(
        long,
        value_name = "DIR",
        required_unless_present = "content",
        conflicts_with = "content"
    )]
    pub(super) client: Option<PathBuf>,
    /// Loose or packed content v1 directory.
    #[arg(long, value_name = "DIR", required_unless_present = "client")]
    pub(super) content: Option<PathBuf>,
    /// Explicit resource locale.
    #[arg(long, value_parser=["cn","kr","tw","en","zz"])]
    pub(super) region: String,
}

#[derive(Clone, Copy, Debug, ValueEnum, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Tracks,
    Karts,
    Characters,
    Equipment,
}

#[derive(Debug, Args, Serialize)]
pub struct Filter {
    /// One case-sensitive equipment tag, e.g. flyingPet or skidMark. See schema --command api.catalog.list for all tags.
    #[arg(long)]
    category: Option<String>,
    /// Ranked name or ID search.
    #[arg(long)]
    search: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum CatalogApi {
    /// Query this pack's speed grades (speeds, defaultSpeed), modes, eras, eraBySpeed and asset counts.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Pack(Pack),
    /// Read a ranked page of up to 100 items. total counts all matches before pagination.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    List {
        #[command(flatten)]
        pack: Pack,
        /// Asset group to search.
        #[arg(long)]
        kind: Kind,
        #[command(flatten)]
        filter: Filter,
        /// Maximum items on this page (1 to 100).
        #[arg(long,default_value_t=PAGE_DEFAULT,value_parser=clap::value_parser!(u16).range(1..=i64::from(PAGE_LIMIT)))]
        limit: u16,
        /// Zero-based start of this page.
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// Read one JSON batch in requested kind order (8 MiB maximum). Each group reports its total across all batches.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Export {
        #[command(flatten)]
        pack: Pack,
        /// Repeat once per distinct kind.
        #[arg(long, required = true)]
        kind: Vec<Kind>,
        #[command(flatten)]
        filter: Filter,
        /// Maximum items in this batch (1 to 4096).
        #[arg(long,default_value_t=MAX_ITEMS as u16,value_parser=clap::value_parser!(u16).range(1..=MAX_ITEMS as i64))]
        limit: u16,
        /// Opaque nextCursor from the previous batch.
        #[arg(long)]
        cursor: Option<String>,
    },
    /// Inspect one section for an exact model and row.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Tuning {
        #[command(flatten)]
        pack: Pack,
        /// Exact kart model ID.
        #[arg(long)]
        kart_id: String,
        /// Numeric equipment row for the selected kart.
        #[arg(long)]
        kart_item_id: u16,
        /// Tuning table to inspect.
        #[arg(long,value_parser=["tunes","parts","skills","exceed","appearance"])]
        section: String,
    },
}

pub(super) fn invalid_pack(_: String) -> Failure {
    Failure::new(
        4,
        "invalid_pack",
        "Cannot read the local pack or its tables",
        Some("--client"),
    )
}

impl Pack {
    pub(super) fn open(&self) -> Result<(RacePack, Catalog)> {
        if let Some(root) = &self.content {
            open_content(root)?;
        }
        open(
            self.client.as_deref().ok_or_else(|| {
                Failure::new(
                    4,
                    "missing_capability",
                    "Missing equipment tuning catalog",
                    Some("--content"),
                )
            })?,
            self.region
                .parse()
                .map_err(|_| Failure::usage("Invalid region"))?,
        )
    }
}
pub(super) fn open(client: &std::path::Path, region: Region) -> Result<(RacePack, Catalog)> {
    if !client.is_dir() {
        return Err(Failure::new(
            3,
            "not_found",
            "Pack directory not found",
            Some("--client"),
        ));
    }
    RacePack::discover(client, region, &mut |_| {}).map_err(invalid_pack)
}

pub(super) fn tuning(
    pack: &mut RacePack,
    catalog: &Catalog,
    kart: &str,
    row: u16,
) -> Result<Tuning> {
    if !catalog
        .entries(AssetKind::Kart)
        .iter()
        .any(|e| e.id == kart)
    {
        return Err(Failure::new(
            3,
            "not_found",
            "Unknown kart ID",
            Some("--kart-id"),
        ));
    }
    pack.tuning(kart, row).map_err(|_| {
        Failure::new(
            4,
            "invalid_tuning",
            "Incompatible kart row or unavailable tuning data",
            Some("--kart-item-id"),
        )
    })
}

fn section(pack: &mut RacePack, t: &Tuning, key: &str) -> Result<Value> {
    Ok(match key {
        "tunes" => json!({"sockets":t.sockets,"fixed":t.fixed,"tunes":t.tunes}),
        "skills" => json!({"budgets":t.budgets,"skills":t.skills}),
        "exceed" => {
            json!({"stockExceed":t.stock_exceed,"exceedTypes":t.exceed_types,"exceedProhibited":t.exceed_prohibited})
        }
        "appearance" => {
            let mut view = Appearance::catalog(pack, t.grade).map_err(invalid_pack)?;
            for (slot, flag, _) in Appearance::default().slots() {
                if t.locked_cosmetics.contains(&slot) {
                    view[flag] = json!([]);
                }
            }
            view
        }
        "parts" => json!(t.parts),
        _ => return Err(Failure::usage("Unknown tuning section")),
    })
}

#[derive(Default, Serialize)]
struct Rows {
    tracks: Vec<AssetEntry>,
    karts: Vec<AssetEntry>,
    characters: Vec<AssetEntry>,
    equipment: BTreeMap<&'static str, Vec<AssetEntry>>,
    ambiguous: BTreeMap<&'static str, usize>,
    kart_rows: BTreeMap<String, Vec<u16>>,
}

impl Rows {
    fn collect(pack: &mut RacePack, catalog: &Catalog) -> Result<Self> {
        let order = pack.display_order().map_err(invalid_pack)?;
        let mut rows = Self {
            tracks: order.entries(catalog, AssetKind::Track),
            karts: order.entries(catalog, AssetKind::Kart),
            characters: order.entries(catalog, AssetKind::Character),
            ..Default::default()
        };
        let equipment = pack.equipment_catalog().map_err(invalid_pack)?;
        for slot in EquipmentSlot::ALL {
            for &(tag, _, _) in slot.categories() {
                rows.equipment.entry(tag).or_default();
            }
            let (mut items, duplicates) = equipment.unique_items(slot);
            order.equipment(slot, &mut items);
            for (tag, _) in duplicates {
                *rows.ambiguous.entry(tag).or_default() += 1;
            }
            for item in items {
                if matches!(slot, EquipmentSlot::Kart) {
                    if let Some(name) = &item.internal {
                        rows.kart_rows
                            .entry(name.to_ascii_lowercase())
                            .or_default()
                            .push(item.id);
                    }
                }
                rows.equipment
                    .entry(item.tag)
                    .or_default()
                    .push(AssetEntry {
                        aliases: Vec::new(),
                        id: item.key(slot),
                        name: item.title.or(item.internal),
                    });
            }
        }
        // Model disambiguation keeps its numeric registration order.
        for ids in rows.kart_rows.values_mut() {
            ids.sort_unstable();
        }
        Ok(rows)
    }

    fn group<'a>(
        &'a self,
        kind: Kind,
        filter: &Filter,
    ) -> Result<Vec<(&'a AssetEntry, Option<search::Tier>)>> {
        let entries = match kind {
            Kind::Tracks => &self.tracks,
            Kind::Karts => &self.karts,
            Kind::Characters => &self.characters,
            Kind::Equipment if self.equipment.is_empty() => {
                return Err(Failure::new(
                    4,
                    "missing_capability",
                    "Missing equipment catalog",
                    Some("--kind"),
                ))
            }
            Kind::Equipment => self
                .equipment
                .get(filter.category.as_deref().unwrap_or_default())
                .ok_or_else(|| Failure::usage("Expected an exact equipment category"))?,
        };
        Ok(search::query(
            entries,
            filter.search.as_deref(),
            |entry, tier| (entry, tier),
        ))
    }

    // Materialize only the requested page, including the row references.
    fn item(
        &self,
        kind: Kind,
        filter: &Filter,
        (entry, rank): (&AssetEntry, Option<search::Tier>),
    ) -> Value {
        // Keep the versioned match enum intact. A suggested edition is not a
        // match for the supplied query, even if the shorter name was exact.
        let mut item = json!({"id":entry.id,"name":entry.name,"match":null});
        if rank == Some(search::Tier::EditionCandidate) {
            item["candidateReason"] = json!("editionSuffixRemoved");
        } else {
            item["match"] = json!(rank);
        }
        match kind {
            Kind::Karts => {
                let id = entry.id.to_ascii_lowercase();
                item["kartItemIds"] = json!(self
                    .kart_rows
                    .get(&id)
                    .map(Vec::as_slice)
                    .unwrap_or_default());
            }
            Kind::Equipment => item["category"] = json!(filter.category),
            _ => {}
        }
        item
    }
}

pub(super) struct Snapshot {
    rows: Rows,
    pub(super) info: Value,
}

pub(super) fn digest(value: &impl Serialize) -> String {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, value).expect("serializable catalog");
    format!("{:x}", hash.finalize())
}

impl Snapshot {
    pub(super) fn kart_rows(&self, id: &str) -> &[u16] {
        self.rows
            .kart_rows
            .get(&id.to_ascii_lowercase())
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    fn new(rows: Rows, region: Region, speeds: Vec<&str>, default: &str) -> Self {
        Self::with_eras(rows, region, speeds, default, &Era::ALL)
    }
    fn with_eras(
        rows: Rows,
        region: Region,
        speeds: Vec<&str>,
        default: &str,
        eras: &[Era],
    ) -> Self {
        let default = speeds
            .iter()
            .copied()
            .find(|s| *s == default)
            .or_else(|| speeds.first().copied());
        let counts = rows
            .equipment
            .iter()
            .map(|(k, v)| (*k, v.len()))
            .collect::<BTreeMap<_, _>>();
        // The desktop host accepts all public eras. Individual combinations
        // (including optional dependencies) still require race validation.
        let era_by_speed = speeds
            .iter()
            .filter_map(|&name| {
                openkart_runtime::SpeedGrade::parse(name)
                    .ok()
                    .map(|grade| (name, grade.driving_era(Era::Auto)))
            })
            .collect::<BTreeMap<_, _>>();
        let mut info = json!({"schema":"openkart.catalog-pack/1","region":region,
            "defaultEra":Era::Auto, "eraBySpeed":era_by_speed,
            "speeds":speeds,"defaultSpeed":default,"eras":eras,"modes":RaceMode::SUPPORTED,
            "counts":{"tracks":rows.tracks.len(),"karts":rows.karts.len(),"characters":rows.characters.len(),"equipment":counts}});
        info["warnings"]=json!(rows.ambiguous.iter().map(|(tag,count)|json!({"code":"ambiguous_items_omitted","category":tag,"count":count})).collect::<Vec<_>>());
        let revision = digest(&("catalog/1", env!("CARGO_PKG_VERSION"), &info, &rows));
        info["catalogRevision"] = json!(revision);
        Self { rows, info }
    }

    fn envelope(&self, leaf: &str) -> Value {
        json!({"schema":format!("openkart.catalog-{leaf}/1"),"region":self.info["region"],"catalogRevision":self.info["catalogRevision"],"warnings":self.info["warnings"]})
    }

    fn list(&self, kind: Kind, filter: &Filter, offset: usize, limit: usize) -> Result<Value> {
        let mut out = self.envelope("list");
        let items = self.rows.group(kind, filter)?;
        let end = offset.saturating_add(limit);
        out["kind"] = json!(kind);
        out["total"] = json!(items.len());
        out["nextOffset"] = json!((end < items.len()).then_some(end));
        out["items"] = Value::Array(
            items
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|item| self.rows.item(kind, filter, item))
                .collect(),
        );
        Ok(out)
    }

    fn export(
        &self,
        kinds: &[Kind],
        filter: &Filter,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Value> {
        let out = self.envelope("export");
        let query = digest(&(&out["catalogRevision"], kinds, filter, limit));
        let token = |offset: usize| format!("{offset}.{}", digest(&(&query, offset)));
        let stale = || {
            Failure::new(
                5,
                "stale_cursor",
                "Restart export with the current catalog and query",
                Some("--cursor"),
            )
        };
        let start = match cursor {
            None => 0,
            Some(c) => {
                let n = c
                    .split_once('.')
                    .and_then(|(v, _)| v.parse().ok())
                    .ok_or_else(stale)?;
                if c != token(n) {
                    return Err(stale());
                }
                n
            }
        };
        let groups = kinds
            .iter()
            .map(|&kind| self.rows.group(kind, filter))
            .collect::<Result<Vec<_>>>()?;
        let total: usize = groups.iter().map(Vec::len).sum();
        if cursor.is_some() && start >= total {
            return Err(stale());
        }
        let mut batch = out;
        batch["groups"] = kinds
            .iter()
            .zip(&groups)
            .map(|(k, rows)| json!({"kind":k,"items":[],"total":rows.len()}))
            .collect();
        batch["nextCursor"] = Value::Null;
        // Count the actual compact JSON envelope, commas, escaped item bytes,
        // cursor string replacing null and the stdout newline. No partial writes.
        let mut size = batch.to_string().len() + 1;
        let cursor_extra = token(0).len() + 2 - "null".len() - 1; // exclude offset digits
        let mut end = start;
        for (index, item) in groups
            .into_iter()
            .enumerate()
            .flat_map(|(i, g)| g.into_iter().map(move |v| (i, v)))
            .skip(start)
            .take(limit.min(MAX_ITEMS))
        {
            let item = self.rows.item(kinds[index], filter, item);
            let items = batch["groups"][index]["items"].as_array_mut().unwrap();
            let added = item.to_string().len() + usize::from(!items.is_empty());
            let extra = if end + 1 < total {
                (end + 1).to_string().len() + cursor_extra
            } else {
                0
            };
            if size + added + extra > MAX_BYTES {
                if end == start {
                    return Err(Failure::new(
                        4,
                        "item_too_large",
                        "A single item exceeds the export size limit",
                        Some("--kind"),
                    ));
                }
                break;
            }
            size += added;
            end += 1;
            items.push(item);
        }
        if end < total {
            batch["nextCursor"] = json!(token(end));
        }
        Ok(batch)
    }
}

fn validate(kinds: &[Kind], filter: &Filter) -> Result<()> {
    if filter.category.as_ref().is_some_and(|key| {
        !EquipmentSlot::ALL
            .into_iter()
            .any(|s| s.categories().iter().any(|(name, _, _)| name == key))
    }) || kinds.contains(&Kind::Equipment) != filter.category.is_some()
        || kinds
            .iter()
            .enumerate()
            .any(|(i, k)| kinds[..i].contains(k))
    {
        return Err(Failure::usage(
            "Use distinct --kind values. Equipment requires one exact --category tag (see openkart schema --command api.catalog.list). Omit --category otherwise",
        ));
    }
    Ok(())
}

pub(super) fn load(source: &Pack) -> Result<(Snapshot, RacePack, Catalog)> {
    let (mut pack, catalog) = source.open()?;
    let snap = Snapshot::new(
        Rows::collect(&mut pack, &catalog)?,
        pack.effective_region(),
        catalog.speed_grades().iter().map(|s| s.as_str()).collect(),
        catalog.default_speed().as_str(),
    );
    Ok((snap, pack, catalog))
}

pub(super) fn content_error(e: openkart_content::Error) -> Failure {
    // A malformed document may contain arbitrary paths. Expose only a logical media path.
    let status = e.exit_code();
    let field = match e.field.as_str() {
        "--track" => "trackId",
        "--kart" => "kartId",
        "--character" => "characterId",
        "profile" => "profile",
        "speed" => "speed",
        "era" => "era",
        "--input" => "--input",
        _ => "--content",
    };
    let message = if e.code == "missing_capability" {
        e.message
    } else if e.code == "invalid_glb"
        && (e.field.starts_with("tracks/")
            || e.field.starts_with("karts/")
            || e.field.starts_with("characters/")
            || e.field.starts_with("deps/"))
        && !e.field.contains(['\\', ':'])
        && !e.field.contains("..")
        && e.field.ends_with(".glb")
    {
        format!("Invalid scene model {}", e.field)
    } else {
        "Cannot load the requested content".into()
    };
    Failure::new(status, e.code, message, Some(field))
}
pub(super) fn open_content(root: &std::path::Path) -> Result<openkart_content::Collection> {
    if !root.is_dir() {
        return Err(Failure::new(
            3,
            "not_found",
            "Content directory not found",
            Some("--content"),
        ));
    }
    openkart_content::Collection::open(root).map_err(content_error)
}

pub(super) fn content_snapshot(
    collection: &openkart_content::Collection,
    region: Region,
) -> Snapshot {
    use openkart_content::Kind;
    let entries = |kind| crate::content::entries(collection, kind, region);
    let rows = Rows {
        tracks: entries(Kind::Track),
        karts: entries(Kind::Kart),
        characters: entries(Kind::Character),
        ..Default::default()
    };
    Snapshot::with_eras(
        rows,
        region,
        vec!["standard"],
        "standard",
        &[Era::Auto, Era::Modern],
    )
}

pub(super) fn execute(command: CatalogApi) -> Result<Value> {
    query(command, |source| {
        if let Some(root) = &source.content {
            let collection = open_content(root)?;
            let region = source
                .region
                .parse()
                .map_err(|_| Failure::usage("Invalid region"))?;
            return Ok(content_snapshot(&collection, region));
        }
        load(source).map(|(snapshot, _, _)| snapshot)
    })
}

fn query(command: CatalogApi, discover: impl FnOnce(&Pack) -> Result<Snapshot>) -> Result<Value> {
    match command {
        CatalogApi::Pack(source) => Ok(discover(&source)?.info),
        CatalogApi::List {
            pack,
            kind,
            filter,
            limit,
            offset,
        } => {
            validate(&[kind], &filter)?;
            discover(&pack)?.list(kind, &filter, offset, limit.into())
        }
        CatalogApi::Export {
            pack,
            kind,
            filter,
            limit,
            cursor,
        } => {
            validate(&kind, &filter)?;
            discover(&pack)?.export(&kind, &filter, limit.into(), cursor.as_deref())
        }
        CatalogApi::Tuning {
            pack: source,
            kart_id,
            kart_item_id,
            section: key,
        } => {
            let (snap, mut pack, catalog) = load(&source)?;
            let t = tuning(&mut pack, &catalog, &kart_id, kart_item_id)?;
            let mut out = snap.envelope("tuning");
            out["kartId"] = json!(kart_id);
            out["kartItemId"] = json!(kart_item_id);
            out["effectiveKartItemId"] = json!(t.kart_item_id);
            out["grade"] = json!(t.grade);
            out["section"] = json!(key);
            out["data"] = section(&mut pack, &t, &key)?;
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plain() -> Filter {
        Filter {
            category: None,
            search: None,
        }
    }
    fn fake(i: usize) -> AssetEntry {
        AssetEntry {
            aliases: Vec::new(),
            id: format!("sample-{i:05}"),
            name: Some(format!("虚构星纸 {i}")),
        }
    }
    fn snapshot(n: usize, region: Region) -> Snapshot {
        Snapshot::new(
            Rows {
                tracks: (0..n).map(fake).collect(),
                karts: vec![fake(n)],
                kart_rows: BTreeMap::from([(fake(n).id, vec![23, 77])]),
                ..Default::default()
            },
            region,
            vec!["slow", "swift"],
            "swift",
        )
    }

    #[test]
    fn player_and_api_positions_agree_across_pages_and_equal_search_scores() {
        let mut rows = Vec::new();
        for id in ["z", "rider_baby", "rider_F4", "a"] {
            rows.push(AssetEntry {
                id: id.into(),
                name: None,
                aliases: vec!["test racer".into()],
            });
        }
        let mut pack = snapshot(0, Region::Cn);
        pack.rows.characters = rows.clone();
        for query in [None, Some("testRacer"), Some("rider"), Some("absent")] {
            let filter = Filter {
                search: query.map(str::to_owned),
                ..plain()
            };
            let legacy = search::filter_entries(&rows, query);
            let ids = legacy.iter().map(|e| e.id.as_str()).collect::<Vec<_>>();
            if query == Some("rider") {
                assert_eq!(ids, ["rider_F4", "rider_baby"]);
            } else if query == Some("absent") {
                assert!(ids.is_empty());
            } else {
                assert_eq!(ids, ["z", "rider_baby", "rider_F4", "a"]);
            }
            let mut offset = 0;
            loop {
                let page = pack.list(Kind::Characters, &filter, offset, 1).unwrap();
                assert_eq!(page["total"], ids.len());
                if ids.is_empty() {
                    assert_eq!(page["items"], json!([]));
                } else {
                    assert_eq!(page["items"][0]["id"], ids[offset]);
                }
                let Some(next) = page["nextOffset"].as_u64() else {
                    break;
                };
                assert_eq!(next as usize, offset + 1);
                offset += 1;
            }
            assert_eq!(offset + 1, ids.len().max(1));
        }
    }

    #[test]
    fn edition_fallback_is_explicit_in_lists_and_exports() {
        let mut pack = snapshot(1, Region::Cn);
        let base = "星纸20周年";
        pack.rows.karts[0].name = Some(base.into());
        for prefix in [base, "星纸 20 周年"] {
            let filter = Filter {
                search: Some(format!("{prefix}限定版")),
                ..plain()
            };
            let list = pack.list(Kind::Karts, &filter, 0, 20).unwrap();
            let export = pack.export(&[Kind::Karts], &filter, 20, None).unwrap();
            assert_eq!(list["items"], export["groups"][0]["items"]);
            let candidate = &list["items"][0];
            assert_eq!(candidate["match"], Value::Null);
            assert_eq!(candidate["candidateReason"], "editionSuffixRemoved");
            assert_eq!(candidate["kartItemIds"], json!([23, 77]));
        }
        let filter = Filter {
            search: Some(format!("{base}限定版")),
            ..plain()
        };
        let mut edition = fake(2);
        edition.name.clone_from(&filter.search);
        pack.rows.karts.push(edition);
        let list = pack.list(Kind::Karts, &filter, 0, 20).unwrap();
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert_eq!(list["items"][0]["match"], "exactName");
        assert!(list["items"][0].get("candidateReason").is_none());
    }

    #[test]
    fn pack_advertises_only_canonical_eras() {
        let info = Snapshot::new(
            Rows::default(),
            Region::En,
            vec!["s1", "standard", "l1"],
            "standard",
        )
        .info;
        assert_eq!(info["defaultEra"], "auto");
        assert_eq!(
            info["eraBySpeed"],
            json!({"s1":"peak","standard":"modern","l1":"origin"})
        );
        assert!(info.get("acceptedAliases").is_none());
    }

    #[test]
    fn pack_opens_once_and_agrees_with_pages() {
        let mut calls = 0;
        let info = query(
            CatalogApi::Pack(Pack {
                client: Some("fixture".into()),
                content: None,
                region: "en".into(),
            }),
            |_| {
                calls += 1;
                Ok(snapshot(43, Region::En))
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(info["eras"], json!(Era::ALL));
        assert_eq!(info["modes"], json!(RaceMode::SUPPORTED));
        assert!(info["speeds"]
            .as_array()
            .unwrap()
            .contains(&info["defaultSpeed"]));
        let snap = snapshot(43, Region::En);
        let mut offset = 0;
        let mut ids = vec![];
        loop {
            let page = snap.list(Kind::Tracks, &plain(), offset, 20).unwrap();
            assert_eq!(page["catalogRevision"], info["catalogRevision"]);
            assert_eq!(page["total"], 43);
            ids.extend(
                page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| e["id"].clone()),
            );
            let Some(next) = page["nextOffset"].as_u64() else {
                break;
            };
            offset = next as usize;
        }
        assert_eq!(info["counts"]["tracks"], ids.len());
        assert_eq!(ids, (0..43).map(|i| json!(fake(i).id)).collect::<Vec<_>>());
        assert_eq!(
            snap.list(Kind::Karts, &plain(), 0, 1).unwrap()["items"][0]["kartItemIds"],
            json!([23, 77])
        );
        let empty = Snapshot::new(Rows::default(), Region::En, vec![], "unavailable");
        assert_eq!(empty.info["speeds"], json!([]));
        assert_eq!(empty.info["defaultSpeed"], Value::Null);
        let batch = empty.export(&[Kind::Tracks], &plain(), 1, None).unwrap();
        assert_eq!(batch["groups"][0]["items"], json!([]));
        assert!(batch["nextCursor"].is_null());
    }
    #[test]
    fn bounded_export_resumes_across_groups_and_rejects_mixed_queries() {
        let snap = snapshot(MAX_ITEMS + 1, Region::En);
        let kinds = [Kind::Tracks, Kind::Karts];
        let batch = snap.export(&kinds, &plain(), MAX_ITEMS, None).unwrap();
        assert_eq!(
            batch["groups"][0]["items"].as_array().unwrap().len(),
            MAX_ITEMS
        );
        let cursor = batch["nextCursor"].as_str();
        assert!(cursor.is_some());
        let tail = snap.export(&kinds, &plain(), MAX_ITEMS, cursor).unwrap();
        assert_eq!(batch["groups"][1]["total"], 1);
        assert_eq!(tail["groups"][0]["total"], MAX_ITEMS + 1);
        assert_eq!(tail["groups"][0]["items"][0]["id"], fake(MAX_ITEMS).id);
        assert_eq!(tail["groups"][1]["items"][0]["id"], fake(MAX_ITEMS + 1).id);
        assert!(tail["nextCursor"].is_null());
        for result in [
            snap.export(&[Kind::Karts, Kind::Tracks], &plain(), MAX_ITEMS, cursor),
            snap.export(
                &kinds,
                &Filter {
                    search: Some("sample".into()),
                    ..plain()
                },
                MAX_ITEMS,
                cursor,
            ),
            snapshot(MAX_ITEMS + 1, Region::Tw).export(&kinds, &plain(), MAX_ITEMS, cursor),
            snapshot(MAX_ITEMS + 2, Region::En).export(&kinds, &plain(), MAX_ITEMS, cursor),
            snap.export(&kinds, &plain(), MAX_ITEMS, Some("12.invalid")),
        ] {
            assert_eq!(result.unwrap_err().code, "stale_cursor");
        }
    }
    #[test]
    fn byte_budget_counts_escaping_envelope_cursor_and_newline() {
        let mut snap = snapshot(2, Region::En);
        for track in &mut snap.rows.tracks {
            track.name = Some("\n".repeat(MAX_BYTES / 4));
        }
        let batch = snap
            .export(&[Kind::Tracks], &plain(), MAX_ITEMS, None)
            .unwrap();
        assert!(batch.to_string().len() + 1 <= MAX_BYTES);
        assert_eq!(batch["groups"][0]["items"].as_array().unwrap().len(), 1);
        let tail = snap
            .export(
                &[Kind::Tracks],
                &plain(),
                MAX_ITEMS,
                batch["nextCursor"].as_str(),
            )
            .unwrap();
        assert_eq!(tail["groups"][0]["items"][0]["id"], fake(1).id);
        assert!(tail["nextCursor"].is_null());
        snap.rows.tracks[0].name = Some("x".repeat(MAX_BYTES));
        assert_eq!(
            snap.export(&[Kind::Tracks], &plain(), 1, None)
                .unwrap_err()
                .code,
            "item_too_large"
        );
    }
    #[test]
    fn exact_equipment_category_isolated() {
        let mut rows = Rows::default();
        rows.equipment.insert("plate", vec![fake(1)]);
        rows.equipment.insert("decal", vec![fake(2)]);
        let snap = Snapshot::new(rows, Region::En, vec!["slow"], "absent");
        assert_eq!(snap.info["defaultSpeed"], "slow");
        let filter = Filter {
            category: Some("plate".into()),
            ..plain()
        };
        let page = snap.list(Kind::Equipment, &filter, 0, 10).unwrap();
        assert_eq!(page["items"][0]["id"], fake(1).id);
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(snap.info["counts"]["equipment"]["plate"], 1);
    }
}

pub(crate) use crate::AssetKind;
use crate::{
    discovery::{item_table_base_candidates, item_table_overlay_candidates},
    Region,
};
use openkart_archive::{
    decode_pack_index, pack_mounts, pack_region, rho5_part_name, PackMount, Rho5Archive, RhoArchive,
};
use openkart_resources::parameters::legacy_stock;
use openkart_resources::{
    binary_xml, parse_decimal_number, text_archive_xml, text_xml_root, Reader,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

const PARAMETER_FILES: [&str; 8] = [
    "param@cn.bml",
    "param@cn.eml",
    "param@cn.kml",
    "param@cn.xml",
    "param.bml",
    "param.eml",
    "param.kml",
    "param.xml",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KartLinkedCharacter {
    pub name: String,
    pub animation_type: u8,
    pub always: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct KartPresentationMetadata {
    pub animation_type: u8,
    pub grade: Option<f64>,
    pub hide_character: bool,
    pub fixed_plate_id: Option<u16>,
    pub linked_character: Option<KartLinkedCharacter>,
}

impl AssetKind {
    fn roots(self) -> &'static [&'static str] {
        match self {
            Self::Track => &["track_", "track"],
            Self::Kart => &["kart_", "kart"],
            Self::Character => &["character_", "character"],
        }
    }

    fn matches_root(self, segment: &str) -> bool {
        self.roots()
            .iter()
            .any(|root| segment.eq_ignore_ascii_case(root))
    }

    fn expected_layout(self, id: &str) -> String {
        match self {
            Self::Track => {
                format!("no track.1s or localized track_*.1s under track/{id}/ or track_/{id}/")
            }
            Self::Kart => format!("no model.1s under kart/{id}/ or kart_/{id}/"),
            Self::Character => {
                format!("no model.1s under character/{id}/ or character_/{id}/")
            }
        }
    }
}

#[derive(Clone)]
struct MountInfo {
    file_name: String,
    key: u32,
    mount_path: String,
    media_size: Option<f64>,
    data_hash: Option<u32>,
}

// Every texture lookup tries several localized candidates. Index the
// immutable declaration once, preserving manifest order for equal prefixes.
struct MountIndex {
    rows: Arc<[MountInfo]>,
    prefixes: HashMap<String, Vec<usize>>,
}

impl MountIndex {
    fn new(rows: Arc<[MountInfo]>) -> Self {
        let mut prefixes = HashMap::<String, Vec<usize>>::new();
        for (i, row) in rows.iter().enumerate() {
            prefixes
                .entry(row.mount_path.to_ascii_lowercase())
                .or_default()
                .push(i);
        }
        Self { rows, prefixes }
    }

    fn candidates<'a>(&'a self, path: &'a str) -> impl Iterator<Item = (&'a MountInfo, &'a str)> {
        // Match mount_relative exactly. A directory only matches descendants,
        // and the empty prefix receives the full path after all deeper owners.
        path.rmatch_indices('/')
            .map(|(i, _)| i)
            .filter(|i| *i != 0)
            .chain(std::iter::once(0))
            .flat_map(move |len| {
                let key = path[..len].to_ascii_lowercase();
                let relative = if len == 0 { path } else { &path[len + 1..] };
                self.prefixes
                    .get(&key)
                    .into_iter()
                    .flatten()
                    .map(move |&index| (&self.rows[index], relative))
            })
    }
}

impl From<PackMount<'_>> for MountInfo {
    fn from(mount: PackMount<'_>) -> Self {
        Self {
            file_name: mount.file_name.to_owned(),
            key: mount.key,
            mount_path: mount.mount_path,
            media_size: mount.media_size,
            data_hash: mount.data_hash,
        }
    }
}

pub(crate) struct AssetRead {
    pub(crate) path: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) absence_authoritative: bool,
}

pub(crate) struct ExactPackFile {
    pub bytes: Vec<u8>,
    pub source_kind: &'static str,
    pub source_name: String,
    pub container: String,
    pub authoritative: bool,
}

#[derive(Clone)]
struct Rho5Container {
    name: String,
    archive: Arc<std::sync::Mutex<Rho5Archive>>,
    absence_authoritative: bool,
}

impl Rho5Container {
    // Per-grid readers share the immutable index. Only file cursor access
    // and actual reads need serialization, never a whole seat bootstrap.
    fn reader(&self) -> Result<std::sync::MutexGuard<'_, Rho5Archive>, String> {
        self.archive
            .lock()
            .map_err(|_| "Archive reader failed".into())
    }
}

/// Complete DataPack provenance matching `engine/archive/src/command.rs`:
/// only exact contiguous part counts (`datapack1: 2`, `datapack2: 22`,
/// `datapack3: 32`, `datapack4: 7`) authorize missing-sibling defaults.
pub(crate) fn is_complete_data_pack(name: &str, part_ids: &[u32]) -> bool {
    let expected = match name.to_ascii_lowercase().as_str() {
        "datapack1" => 2usize,
        "datapack2" => 22,
        "datapack3" => 32,
        "datapack4" => 7,
        _ => 0,
    };
    if expected == 0 {
        return false;
    }
    let mut unique = part_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    unique.len() == expected
        && unique
            .iter()
            .enumerate()
            .all(|(index, id)| *id == index as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackIndex {
    P872Cn,
    P1141Cn,
    P1243Cn,
    P1616Cn,
    P2626Cn,
    P3563Cn,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LegacyTimeAttack {
    pub(crate) records: &'static str,
    pub(crate) era: crate::Era,
    pub(crate) stock: fn(u16, &str, u8) -> Result<legacy_stock::StockRow, String>,
}

impl PackIndex {
    fn identify(digest: &str, region: &str) -> Self {
        match (digest, region) {
            ("87d914c04bfaa623d92dec7c4415bd022e8caa58ce19ca934b00bf5545258bf3", "cn") => {
                Self::P872Cn
            }
            ("217dcaa43cad4f03acfa9eafcd48f0b22a957f884d5c27e307e21880dc2fbd65", "cn") => {
                Self::P1141Cn
            }
            ("9ddd7a52f913b79608c35a65fd16187372e978cb37d7111ca1fbcea6d4d6a48d", "cn") => {
                Self::P1243Cn
            }
            ("a6cbe7df36ca99713ac140218d54b092d9270c1e4e1c478930c3912a3f831622", "cn") => {
                Self::P1616Cn
            }
            ("b825fb27a17ed4e4a3d26478fa9f531d11f8028e844b99d1c0a86ba0cb82bda6", "cn") => {
                Self::P2626Cn
            }
            ("a6295409b6f479cac3558e7659cb4d3e23f57d15d297eb1a37e7ff6c4fe64cd1", "cn") => {
                Self::P3563Cn
            }
            _ => Self::Other,
        }
    }
}

// Paths here are the actual winning virtual members, never a logical
// base/overlay selector. A Client pins the mount order, pack and region.
// Keep errors from parsing distinct from I/O errors: discovery ignores the
// former while equipment reports them with the selected path.
#[derive(Clone)]
struct ItemTable {
    raw: Result<Arc<Value>, String>,
    equipment: Result<Arc<Value>, String>,
}

impl ItemTable {
    fn parse(bytes: &[u8], training_kart: Option<&str>) -> Self {
        let parse = |bytes: &[u8]| {
            match training_kart {
                Some(kart) if bytes.starts_with(&[0xff, 0xfe]) => {
                    // Keep linked characters, colors, plates and matching karts in order.
                    openkart_resources::xml_parser::text_xml_filtered(bytes, false, &|node| {
                        match node["name"].as_str() {
                            Some("character" | "color" | "plate") => true,
                            Some("kart") => table_attr(node, "name")
                                .is_some_and(|name| name.trim().eq_ignore_ascii_case(kart)),
                            _ => false,
                        }
                    })
                }
                _ => read_pack_document(bytes),
            }
            .map(Arc::new)
        };
        let raw = parse(bytes);
        let body = crate::host::bootstrap::table_bytes(bytes);
        let equipment = if body.len() == bytes.len() {
            raw.clone()
        } else {
            parse(body)
        };
        Self { raw, equipment }
    }
}

pub(crate) struct Client<'a> {
    directory: Cow<'a, Path>,
    layout: Option<(PackIndex, bool)>,
    declared_mounts: Result<Arc<MountIndex>, String>,
    pub(crate) equipment_catalog:
        Option<Arc<openkart_resources::equipment::catalog::EquipmentCatalog>>,
    pack_region: String,
    index: PackIndex,
    region_override: Region,
    archives: HashMap<(String, u32), RhoArchive>,
    item_tables: HashMap<String, ItemTable>,
    pub(crate) paints: Option<Arc<crate::discovery::PaintTable>>,
    pub(crate) item_names: Option<(Vec<String>, Arc<crate::discovery::ItemNames>)>,
    pub(crate) story_sweep: bool,
    training_kart: Option<String>,
    rho5: Option<Vec<Rho5Container>>,
    p2626_toon: Option<Vec<u8>>,
    #[cfg(test)]
    equipment_reads: Option<std::collections::BTreeSet<String>>,
    #[cfg(test)]
    omit_asset_suggestions: bool,
}

impl<'a> Client<'a> {
    #[cfg(test)]
    pub(crate) fn open(directory: &'a Path) -> Result<Self, String> {
        Self::open_with_region(directory, Region::Auto)
    }

    pub(crate) fn open_with_region(
        directory: &'a Path,
        region_override: Region,
    ) -> Result<Self, String> {
        Self::open_index(Cow::Borrowed(directory), region_override)
    }

    /// Bind one candidate to this directory, parsed index and region. In-place
    /// replays use the same pack as the already-loaded world. A new candidate
    /// reads a fresh index even when the path and region are the same.
    pub(crate) fn open_race(directory: PathBuf, region: Region) -> Result<Client<'static>, String> {
        Client::open_index(Cow::Owned(directory), region)
    }

    fn open_index(directory: Cow<'a, Path>, region_override: Region) -> Result<Self, String> {
        let index = directory.join("aaa.pk");
        let mut data = Vec::new();
        File::open(&index)
            .and_then(|file| file.take(32 * 1024 * 1024 + 1).read_to_end(&mut data))
            .map_err(|e| format!("{}: {e}", index.display()))?;
        let payload = decode_pack_index(&data)?;
        let mut reader = Reader::new(&payload, 1_000_000);
        let manifest = binary_xml(&mut reader)?;
        reader.finish()?;
        let region = pack_region(&manifest);
        Ok(Self {
            directory,
            equipment_catalog: None,
            layout: None,
            declared_mounts: pack_mounts(&manifest).map(|rows| {
                Arc::new(MountIndex::new(
                    rows.into_iter().map(MountInfo::from).collect(),
                ))
            }),
            index: PackIndex::identify(&format!("{:x}", Sha256::digest(&data)), &region),
            pack_region: region,
            region_override,
            archives: HashMap::new(),
            item_tables: HashMap::new(),
            paints: None,
            item_names: None,
            story_sweep: false,
            training_kart: None,
            rho5: None,
            p2626_toon: None,
            #[cfg(test)]
            equipment_reads: None,
            #[cfg(test)]
            omit_asset_suggestions: false,
        })
    }

    /// Fork only complete, unfiltered tables from this grid. Individual RHO
    /// handles, chosen kart, mutations and world state belong to each seat.
    pub(crate) fn grid_reader(&self) -> Self {
        assert!(self.training_kart.is_none());
        Self {
            directory: self.directory.clone(),
            layout: self.layout,
            declared_mounts: self.declared_mounts.clone(),
            pack_region: self.pack_region.clone(),
            index: self.index,
            region_override: self.region_override,
            archives: HashMap::new(),
            rho5: self.rho5.clone(),
            p2626_toon: self.p2626_toon.clone(),
            item_tables: self.item_tables.clone(),
            equipment_catalog: self.equipment_catalog.clone(),
            paints: self.paints.clone(),
            item_names: self.item_names.clone(),
            story_sweep: false,
            training_kart: None,
            #[cfg(test)]
            equipment_reads: None,
            #[cfg(test)]
            omit_asset_suggestions: self.omit_asset_suggestions,
        }
    }

    /// Keep the pack identity and mount table while releasing archive indexes
    /// and open files used by the completed loading or drawing batch.
    pub(crate) fn release_archives(&mut self) {
        self.archives.clear();
        self.release_item_tables();
        self.rho5 = None;
        self.layout = None;
        self.p2626_toon = None;
    }

    // Catalog scans can open hundreds of individual RHO files. Only the
    // supplemental index and shared tables are needed by the next phase.
    pub(crate) fn finish_discovery(&mut self) {
        self.archives = HashMap::new();
    }

    pub(crate) fn select_training_kart(&mut self, kart: &str) {
        self.clear_tables();
        self.training_kart = Some(kart.to_owned());
    }

    fn clear_tables(&mut self) {
        self.item_tables.clear();
        self.paints = None;
        self.item_names = None;
        self.equipment_catalog = None;
    }

    pub(crate) fn release_item_tables(&mut self) {
        // A batch constructs multiple worlds from the same selected rows.
        if self.training_kart.is_none() && !self.story_sweep {
            self.clear_tables();
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn directory(&self) -> &Path {
        self.directory.as_ref()
    }

    pub(crate) fn region(&self) -> &str {
        self.region_override.locale().unwrap_or(&self.pack_region)
    }

    pub(crate) fn pack_region(&self) -> &str {
        &self.pack_region
    }

    pub(crate) fn is_p872(&self) -> bool {
        self.index == PackIndex::P872Cn
    }

    pub(crate) fn is_p3563(&self) -> bool {
        self.index == PackIndex::P3563Cn
    }

    // These indices share the license-era archive and HUD layout. Only the
    // matching regional time-attack tables can supply their S-series rows.
    pub(crate) fn legacy_time_attack(&self) -> Option<LegacyTimeAttack> {
        match (self.index, self.region()) {
            (PackIndex::P1141Cn, "cn") => Some(LegacyTimeAttack {
                records: "p1141-cn",
                stock: legacy_stock::p1141_stock,
                era: crate::Era::Classic,
            }),
            (PackIndex::P1243Cn, "cn") => Some(LegacyTimeAttack {
                records: "p1243-cn",
                stock: legacy_stock::p1243_stock,
                era: crate::Era::Peak,
            }),
            (PackIndex::P1616Cn, "cn") => Some(LegacyTimeAttack {
                records: "p1616-cn",
                stock: legacy_stock::p1616_stock,
                era: crate::Era::Wide,
            }),
            _ => None,
        }
    }

    pub(crate) fn is_p2626(&self) -> bool {
        self.index == PackIndex::P2626Cn
    }

    pub(crate) fn region_override(&self) -> Option<&'static str> {
        self.region_override.locale()
    }

    /// Modern packs mount `kart_`/`etc_` resource roots (either directly or in
    /// supplemental archives); classic packs keep plain `kart`/`etc` mounts.
    /// Matching is done on exact top-level mount roots, never with trailing
    /// slashes, and fails closed when neither layout is recognized.
    pub(crate) fn modern_layout(&mut self) -> Result<bool, String> {
        // A mixed grid asks for the same immutable archive layout at selection
        // and bootstrap. Cache only successful scans, until archive release.
        if let Some((_, layout)) = self.layout.filter(|(index, _)| *index == self.index) {
            return Ok(layout);
        }
        let layout = self.detect_layout()?;
        self.layout = Some((self.index, layout));
        Ok(layout)
    }

    fn detect_layout(&mut self) -> Result<bool, String> {
        let mounts = self.mounts()?;
        let mut modern = false;
        let mut classic = false;
        for mount in mounts.iter() {
            match layout_of_root(&mount.mount_path) {
                Some(true) => modern = true,
                Some(false) => classic = true,
                None => {}
            }
        }
        if modern && classic && !self.is_p2626() {
            return Err(
                "pack mixes classic and modern resource roots; refusing ambiguous layout".into(),
            );
        }
        if modern {
            return Ok(true);
        }
        if classic {
            return Ok(false);
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter().flatten() {
            for entry in container.reader()?.entries() {
                // Only kart[_] and etc[_] can identify a supplemental root.
                if !matches!(entry.as_bytes().first(), Some(b'k' | b'K' | b'e' | b'E')) {
                    continue;
                }
                let Some((root, _)) = entry.split_once(['/', '\\']) else {
                    continue;
                };
                match layout_of_root(root) {
                    Some(true) => modern = true,
                    Some(false) => classic = true,
                    None => {}
                }
            }
        }
        if modern && classic {
            return Err("pack supplemental archives mix classic and modern resource roots".into());
        }
        if modern {
            return Ok(true);
        }
        if classic {
            return Ok(false);
        }
        Err(
            "unrecognized pack layout: expected top-level kart/etc or kart_/etc_ resource roots"
                .into(),
        )
    }

    /// Pack identity for HUD resource diagnostics and race records. The
    /// admitted P2626 index has a modern HUD but keeps its own parameter path.
    pub(crate) fn resource_version(&mut self) -> Result<&'static str, String> {
        Ok(if self.is_p2626() {
            "p2626"
        } else if self.modern_layout()? {
            "p3553"
        } else {
            "p872"
        })
    }

    fn item_table(&mut self, path: &str) -> Result<Option<&ItemTable>, String> {
        if !self.item_tables.contains_key(path) {
            let Some(bytes) = self.find(path)? else {
                return Ok(None);
            };
            self.item_tables.insert(
                path.to_owned(),
                ItemTable::parse(&bytes, self.training_kart.as_deref()),
            );
        }
        Ok(self.item_tables.get(path))
    }

    pub(crate) fn catalog_table(&mut self, path: &str) -> Result<Option<Arc<Value>>, String> {
        Ok(self
            .item_table(path)?
            .and_then(|table| table.raw.clone().ok()))
    }

    pub(crate) fn race_equipment_table(
        &mut self,
        localized: bool,
    ) -> Result<Option<Arc<Value>>, String> {
        let locale = localized.then(|| self.region().to_ascii_lowercase());
        for path in crate::discovery::race_item_table_candidates(locale.as_deref()) {
            if let Some(table) = self.equipment_table(&path)? {
                return Ok(Some(table));
            }
        }
        Ok(None)
    }

    fn equipment_table(&mut self, path: &str) -> Result<Option<Arc<Value>>, String> {
        self.item_table(path)?
            .map(|table| table.equipment.clone())
            .transpose()
            .map_err(|err| format!("{path}: {err}"))
    }

    /// Reads the pack's item table and returns the authored engine grade for a
    /// kart asset id. Legacy item tables that do not author a grade return
    /// `None` so the caller keeps the classic policy grade.
    pub(crate) fn kart_animation_and_grade(
        &mut self,
        kart: &str,
    ) -> Result<KartPresentationMetadata, String> {
        let locales = localized_order(&self.pack_region);
        let mut candidates = item_table_base_candidates();
        candidates.extend(item_table_overlay_candidates(&locales[..1]));
        kart_presentation_from_tables(
            kart,
            candidates
                .into_iter()
                .map(|candidate| self.catalog_table(&candidate)),
        )
    }

    #[cfg(test)]
    pub(crate) fn omit_asset_suggestions(&mut self) {
        self.omit_asset_suggestions = true;
    }

    #[cfg(test)]
    pub(crate) fn begin_equipment_reads(&mut self) {
        self.equipment_reads = Some(Default::default());
    }

    #[cfg(test)]
    pub(crate) fn end_equipment_reads(&mut self) -> std::collections::BTreeSet<String> {
        self.equipment_reads
            .take()
            .expect("equipment trace was started")
    }

    #[cfg(test)]
    fn record_equipment_read(&mut self, path: &str) {
        if let Some(reads) = &mut self.equipment_reads {
            reads.insert(path.replace('\\', "/").to_lowercase());
        }
    }

    pub(crate) fn find(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.find_with_provenance(path)?.map(|(bytes, _)| bytes))
    }

    /// Resolve HUD assets in both archive families using the selected locale.
    pub(crate) fn find_exact(&mut self, path: &str) -> Result<Option<ExactPackFile>, String> {
        let mut found = None;
        let mut insert = |file| {
            if found.is_some() {
                return Err(format!("{path}: multiple exact pack owners"));
            }
            found = Some(file);
            Ok(())
        };
        for mount in self.mounts()?.iter() {
            let Some(relative) = mount_relative(&mount.mount_path, path) else {
                continue;
            };
            let archive = self.archive_for(mount)?;
            if let Some(bytes) = archive
                .try_read(relative)
                .map_err(|error| format!("{path}: {error}"))?
            {
                let source_name = mount.file_name.clone();
                insert(ExactPackFile {
                    bytes,
                    source_kind: "rho",
                    container: format!("rho:{}", source_name.to_ascii_lowercase()),
                    source_name,
                    authoritative: true,
                })?;
            }
        }
        if self.is_p2626() {
            if found.is_some() {
                #[cfg(test)]
                self.record_equipment_read(path);
                return Ok(found);
            }
            let toon = self.p2626_toon(path)?;
            #[cfg(test)]
            if toon.is_some() {
                self.record_equipment_read(path);
            }
            return Ok(toon.map(|bytes| ExactPackFile {
                bytes,
                source_kind: "rho5",
                source_name: "DataPack1_00000.rho5".into(),
                container: "rho5:datapack1".into(),
                authoritative: false,
            }));
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter_mut().flatten() {
            let mut archive = container.reader()?;
            if let Some(source_name) = archive.source_name(path).map(str::to_owned) {
                let bytes = archive
                    .read(path)
                    .map_err(|error| format!("{path}: {error}"))?;
                insert(ExactPackFile {
                    bytes,
                    source_kind: "rho5",
                    source_name,
                    container: format!("rho5:{}", container.name),
                    authoritative: container.absence_authoritative,
                })?;
            }
        }
        #[cfg(test)]
        if found.is_some() {
            self.record_equipment_read(path);
        }
        Ok(found)
    }

    pub(crate) fn find_ui(
        &mut self,
        candidates: &[String],
    ) -> Result<Option<(String, Vec<u8>)>, String> {
        if let Some(region) = self.region_override() {
            for path in ui_override_candidates(candidates, region) {
                if let Some(bytes) = self.find(&path)? {
                    return Ok(Some((path, bytes)));
                }
            }
            return Ok(None);
        }
        for path in candidates {
            if let Some(localized) = ui_locale_path(path, self.region()) {
                if let Some(bytes) = self.find(&localized)? {
                    return Ok(Some((localized, bytes)));
                }
            }
            if let Some(bytes) = self.find(path)? {
                return Ok(Some((path.clone(), bytes)));
            }
            if let Some((base, extension)) = path
                .rsplit_once('.')
                .and_then(|(stem, ext)| Some((stem.strip_suffix("@zz")?, ext)))
            {
                let plain = format!("{base}.{extension}");
                if let Some(bytes) = self.find(&plain)? {
                    return Ok(Some((plain, bytes)));
                }
            }
        }
        Ok(None)
    }

    /// List every virtual path equal to or below `prefix`, preserving the
    /// authored spelling and casing from the pack. Mounted archives are
    /// searched first; supplemental RHO5 containers are opened only when the
    /// mounted archives contain no match.
    pub(crate) fn entries_with_prefix(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        let needle = prefix
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase();
        if needle.is_empty() {
            return Err("empty resource prefix".into());
        }
        let matches = |path: &str| {
            path.eq_ignore_ascii_case(&needle) || mount_relative(&needle, path).is_some()
        };
        let mut out = Vec::new();
        let mounts = self.mounts()?;
        for mount in mounts.iter() {
            if !mount_relevant(&mount.mount_path, &needle) {
                continue;
            }
            for entry in self.archive_for(mount)?.entries() {
                let full = join_virtual(&mount.mount_path, entry);
                if matches(&full) {
                    out.push(full);
                }
            }
        }
        if out.is_empty() {
            self.ensure_rho5()?;
            if let Some(archives) = &self.rho5 {
                for container in archives {
                    for entry in container.reader()?.entries() {
                        let normalized = normalized_path(entry);
                        if matches(&normalized) {
                            out.push(normalized.into_owned());
                        }
                    }
                }
            }
        }
        out.sort_by_cached_key(|path| path.to_ascii_lowercase());
        out.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        Ok(out)
    }

    fn find_with_provenance(&mut self, path: &str) -> Result<Option<(Vec<u8>, bool)>, String> {
        if let Some(bytes) = self.find_in_mounts(path)? {
            #[cfg(test)]
            self.record_equipment_read(path);
            return Ok(Some((bytes, true)));
        }
        self.ensure_rho5()?;
        let found = self.find_in_rho5_with_provenance(path)?;
        #[cfg(test)]
        if found.is_some() {
            self.record_equipment_read(path);
        }
        Ok(found)
    }

    pub(crate) fn read_track(&mut self, id: &str) -> Result<AssetRead, String> {
        if let Some((id, variant)) = id.split_once(':') {
            let candidates = AssetKind::Track
                .roots()
                .iter()
                .map(|root| format!("{root}/{id}/{variant}.1s"))
                .collect::<Vec<_>>();
            return self
                .find_first_with_provenance(&candidates)?
                .ok_or_else(|| format!("Missing authored track variant {id}:{variant}"));
        }
        self.read_asset_with_provenance(AssetKind::Track, id)
    }

    pub(crate) fn read_kart(&mut self, id: &str) -> Result<(String, Vec<u8>), String> {
        if !self.is_p2626() {
            let candidates = asset_candidates(AssetKind::Kart, id, &self.pack_region);
            if let Some(asset) = self.find_first(&candidates)? {
                return Ok(asset);
            }
            if let Some(asset) = self.read_shared_kart(id)? {
                return Ok(asset);
            }
            if let Some(asset) = self.scan_asset_file(AssetKind::Kart, id)? {
                return Ok((asset.path, asset.bytes));
            }
            return Err(self.missing_asset_error(AssetKind::Kart, id)?);
        }
        let mut selected = None;
        for root in AssetKind::Kart.roots() {
            let name = match id.split_once('/') {
                Some((namespace, _)) if namespace != *root => continue,
                Some((_, name)) => name,
                None => id,
            };
            let candidates = asset_files(AssetKind::Kart, &self.pack_region)
                .iter()
                .map(|file| format!("{root}/{name}/{file}"))
                .collect::<Vec<_>>();
            if let Some(asset) = self.find_first(&candidates)? {
                if selected.is_some() {
                    return Err(format!(
                        "ambiguous P2626 kart {id:?}; choose kart/{id} or kart_/{id}"
                    ));
                }
                selected = Some(asset);
            }
        }
        match selected {
            Some(asset) => Ok(asset),
            None => Err(self.missing_asset_error(AssetKind::Kart, id)?),
        }
    }

    pub(crate) fn read_character(&mut self, id: &str) -> Result<(String, Vec<u8>), String> {
        self.read_asset(AssetKind::Character, id)
    }

    pub(crate) fn find_parameter(
        &mut self,
        root: &str,
    ) -> Result<Option<(String, Vec<u8>)>, String> {
        let candidates = parameter_candidates(root);
        self.find_first(&candidates)
    }

    fn read_asset(&mut self, kind: AssetKind, id: &str) -> Result<(String, Vec<u8>), String> {
        let read = self.read_asset_with_provenance(kind, id)?;
        Ok((read.path, read.bytes))
    }

    fn read_asset_with_provenance(
        &mut self,
        kind: AssetKind,
        id: &str,
    ) -> Result<AssetRead, String> {
        let candidates = asset_candidates(kind, id, &self.pack_region);
        if let Some(found) = self.find_first_with_provenance(&candidates)? {
            return Ok(found);
        }
        if let Some(found) = self.scan_asset_file(kind, id)? {
            return Ok(found);
        }
        Err(self.missing_asset_error(kind, id)?)
    }

    pub(crate) fn find_first(
        &mut self,
        candidates: &[String],
    ) -> Result<Option<(String, Vec<u8>)>, String> {
        Ok(self
            .find_first_with_provenance(candidates)?
            .map(|read| (read.path, read.bytes)))
    }

    fn find_first_with_provenance(
        &mut self,
        candidates: &[String],
    ) -> Result<Option<AssetRead>, String> {
        for candidate in candidates {
            if let Some(bytes) = self.find_in_mounts(candidate)? {
                #[cfg(test)]
                self.record_equipment_read(candidate);
                return Ok(Some(AssetRead {
                    path: candidate.clone(),
                    bytes,
                    absence_authoritative: true,
                }));
            }
        }
        self.ensure_rho5()?;
        for candidate in candidates {
            if let Some((bytes, absence_authoritative)) =
                self.find_in_rho5_with_provenance(candidate)?
            {
                #[cfg(test)]
                self.record_equipment_read(candidate);
                return Ok(Some(AssetRead {
                    path: candidate.clone(),
                    bytes,
                    absence_authoritative,
                }));
            }
        }
        Ok(None)
    }

    fn find_in_mounts(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let mounts = self.declared_mounts.clone()?;
        let verify_owners = self.is_p2626();
        let mut found = None;
        for (mount, relative) in mounts.candidates(path) {
            let archive = self.archive_for(mount)?;
            let Some(bytes) = archive
                .try_read(relative)
                .map_err(|err| format!("{path}: {err}"))?
            else {
                continue;
            };
            if !verify_owners {
                return Ok(Some(bytes));
            }
            if let Some((previous, owner)) = &found {
                if *previous != bytes {
                    return Err(format!(
                        "{path}: conflicting declared mounts {owner} and {}",
                        mount.file_name
                    ));
                }
            } else {
                found = Some((bytes, mount.file_name.clone()));
            }
        }
        Ok(found.map(|(bytes, _)| bytes))
    }

    // Observed missing race texture in the admitted CN pack. No other member
    // of this part (including its different item table) gains ownership.
    fn p2626_toon(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        const PATH: &str = "etc_/toon.png";
        const PART: &str = "DataPack1_00000.rho5";
        if !path.eq_ignore_ascii_case(PATH) {
            return Ok(None);
        }
        if self.p2626_toon.is_none() {
            let file = self.directory.join(PART);
            verify_pack_file(
                &file,
                "beff3273cfd48b6f94005a3acaa7b90cef5baef6294eae8ba5cf90b85f471368",
            )?;
            let mut archive = Rho5Archive::open(&[file], Some("cn"))?;
            let bytes = archive.read(PATH)?;
            if format!("{:x}", Sha256::digest(&bytes))
                != "624d55a6b0982ee131d68e0cb393daf8296c27ab0dfb567d123acf2067778b6c"
            {
                return Err(format!("{PART}: unexpected member digest for {PATH}"));
            }
            self.p2626_toon = Some(bytes);
        }
        Ok(self.p2626_toon.clone())
    }

    fn find_in_rho5_with_provenance(
        &mut self,
        path: &str,
    ) -> Result<Option<(Vec<u8>, bool)>, String> {
        if self.is_p2626() {
            return Ok(self.p2626_toon(path)?.map(|bytes| (bytes, false)));
        }
        let Some(archives) = self.rho5.as_mut() else {
            return Ok(None);
        };
        for container in archives {
            let mut archive = container.reader()?;
            if archive.contains(path) {
                return archive
                    .read(path)
                    .map(|bytes| Some((bytes, container.absence_authoritative)))
                    .map_err(|err| format!("{path}: {err}"));
            }
        }
        Ok(None)
    }

    fn mounts(&self) -> Result<Arc<[MountInfo]>, String> {
        self.declared_mounts.clone().map(|index| index.rows.clone())
    }

    fn archive_for(&mut self, mount: &MountInfo) -> Result<&mut RhoArchive, String> {
        let key = (mount.file_name.clone(), mount.key);
        if !self.archives.contains_key(&key) {
            let filename = self.directory.join(&mount.file_name);
            let archive = RhoArchive::open(&filename, mount.key, mount.media_size, mount.data_hash)
                .map_err(|err| format!("{}: {err}", filename.display()))?;
            let archive = if self.is_p2626() {
                archive.with_legacy_payload()
            } else {
                archive
            };
            self.archives.insert(key.clone(), archive);
        }
        Ok(self.archives.get_mut(&key).expect("archive was inserted"))
    }

    fn ensure_rho5(&mut self) -> Result<(), String> {
        if self.rho5.is_some() {
            return Ok(());
        }
        // The ordinary P2626 entry uses the declared mounts. Its unlisted
        // parts must not acquire ownership from the P3563 part-count rule.
        if self.is_p2626() {
            self.rho5 = Some(Vec::new());
            return Ok(());
        }
        let mut groups: BTreeMap<String, Vec<(u32, PathBuf)>> = BTreeMap::new();
        let entries = fs::read_dir(&self.directory)
            .map_err(|err| format!("{}: {err}", self.directory.display()))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("{}: {err}", self.directory.display()))?;
            let name = entry.file_name().to_string_lossy().to_string();
            let Some((group, part)) = rho5_part_name(&name) else {
                continue;
            };
            if !entry.path().is_file() {
                continue;
            }
            groups
                .entry(group.to_ascii_lowercase())
                .or_default()
                .push((part, entry.path()));
        }
        let region = (self.pack_region != "unknown").then_some(self.pack_region.as_str());
        let mut archives = Vec::new();
        for (group, mut parts) in groups {
            parts.sort_by_key(|(part, _)| *part);
            let part_ids: Vec<u32> = parts.iter().map(|(part, _)| *part).collect();
            let absence_authoritative = is_complete_data_pack(&group, &part_ids);
            let files: Vec<PathBuf> = parts.into_iter().map(|(_, path)| path).collect();
            archives.push(Rho5Container {
                name: group,
                archive: Arc::new(std::sync::Mutex::new(Rho5Archive::open(&files, region)?)),
                absence_authoritative,
            });
        }
        self.rho5 = Some(archives);
        Ok(())
    }

    fn scan_asset_file(&mut self, kind: AssetKind, id: &str) -> Result<Option<AssetRead>, String> {
        let mut names = Vec::new();
        let dirs = kind
            .roots()
            .iter()
            .map(|root| format!("{root}/{id}"))
            .collect::<Vec<_>>();
        let matches = |dir: &str, path: &str| {
            mount_relative(dir, path)
                .is_some_and(|file| !file.contains('/') && asset_file_name_matches(kind, file))
        };
        let mounts = self.mounts()?;
        for dir in &dirs {
            for mount in mounts
                .iter()
                .filter(|mount| mount_relevant(&mount.mount_path, dir))
            {
                for entry in self.archive_for(mount)?.entries() {
                    let full = join_virtual(&mount.mount_path, entry);
                    if matches(dir, &full) {
                        names.push(full);
                    }
                }
            }
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter().flatten() {
            for entry in container.reader()?.entries() {
                let path = normalized_path(entry);
                if dirs.iter().any(|dir| matches(dir, &path)) {
                    names.push(path.into_owned());
                }
            }
        }
        names.sort_by_key(|name| name.to_ascii_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        for name in names {
            if let Some((bytes, absence_authoritative)) = self.find_with_provenance(&name)? {
                return Ok(Some(AssetRead {
                    path: name,
                    bytes,
                    absence_authoritative,
                }));
            }
        }
        Ok(None)
    }

    pub(crate) fn available_ids(&mut self, kind: AssetKind) -> Result<Vec<String>, String> {
        self.matching_ids(kind, None, true)
    }

    // Share the catalog's admission and canonical spelling rules. Only an
    // ID-specific mount can be ruled out by its prefix alone.
    pub(crate) fn matching_ids(
        &mut self,
        kind: AssetKind,
        exact: Option<&str>,
        validate_siblings: bool,
    ) -> Result<Vec<String>, String> {
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        let qualified = self.is_p2626() && kind == AssetKind::Kart;
        let matches = |id: &str| exact.is_none_or(|q| q.eq_ignore_ascii_case(id));
        let mut add = |root: &str, id: &str| {
            if !matches(id) {
                return;
            }
            let id = if qualified {
                format!("{root}/{id}")
            } else {
                id.to_owned()
            };
            if seen.insert(id.to_ascii_lowercase()) {
                ids.push(id);
            }
        };
        let mounts = self.mounts()?;
        for mount in mounts.iter() {
            let mut parts = path_parts(&mount.mount_path);
            let Some(root) = parts.next().filter(|root| kind.matches_root(root)) else {
                continue;
            };
            if let Some(id) = parts.next() {
                if !matches(id) && !validate_siblings {
                    // Missing or truncated siblings must still surface in
                    // catalog order, even when the requested ID is present.
                    let meta = fs::metadata(self.directory.join(&mount.file_name))
                        .map_err(|e| e.to_string())?;
                    if !meta.is_file() || mount.media_size != Some(meta.len() as f64) {
                        return Err("unverified sibling archive".into());
                    }
                    continue;
                }
                if self.archive_for(mount)?.entries().any(|entry| {
                    path_parts(entry)
                        .next_back()
                        .is_some_and(|name| asset_file_name_matches(kind, name))
                }) {
                    add(root, id);
                }
            } else {
                for entry in self.archive_for(mount)?.entries() {
                    let mut parts = path_parts(entry);
                    if let (Some(id), Some(name)) = (parts.next(), parts.next_back()) {
                        if asset_file_name_matches(kind, name) {
                            add(root, id);
                        }
                    }
                }
            }
        }
        self.ensure_rho5()?;
        for container in self.rho5.iter().flatten() {
            for entry in container.reader()?.entries() {
                let mut parts = path_parts(entry);
                let Some(root) = parts.next().filter(|root| kind.matches_root(root)) else {
                    continue;
                };
                if let Some(id) = parts.next() {
                    if matches(id) && asset_file_name_matches(kind, parts.next_back().unwrap_or(id))
                    {
                        add(root, id);
                    }
                }
            }
        }
        drop(add);
        if kind == AssetKind::Kart && !qualified && (exact.is_none() || ids.is_empty()) {
            let mut validated = HashMap::new();
            for table in crate::discovery::item_table_roots(self) {
                for kart in table["children"].as_array().into_iter().flatten() {
                    if kart["name"].as_str() != Some("kart") {
                        continue;
                    }
                    let Some(id) = crate::discovery::attr(kart, "name")
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                    else {
                        continue;
                    };
                    if !matches(id) || seen.contains(&id.to_ascii_lowercase()) {
                        continue;
                    }
                    let valid = self.with_shared_kart(id, |client, candidates| {
                        // For one fixed pack/locale every shared folder has
                        // the same ordered candidates. Cache only the actual
                        // winning member, never the logical kart or its params.
                        for path in candidates {
                            if let Some(&valid) = validated.get(&path.to_ascii_lowercase()) {
                                return Ok(Some((path.clone(), valid)));
                            }
                        }
                        let Some((path, model)) = client.find_first(candidates)? else {
                            return Ok(None);
                        };
                        let valid = openkart_resources::parse_model(&model, "model").is_ok();
                        validated.insert(path.to_ascii_lowercase(), valid);
                        Ok(Some((path, valid)))
                    });
                    if matches!(valid, Ok(Some((_, true)))) && seen.insert(id.to_ascii_lowercase())
                    {
                        ids.push(id.to_owned());
                    }
                }
            }
        }
        Ok(ids)
    }

    fn read_shared_kart(&mut self, id: &str) -> Result<Option<(String, Vec<u8>)>, String> {
        self.with_shared_kart(id, |client, candidates| client.find_first(candidates))
    }

    pub(crate) fn shared_model_folder(&mut self, logical: &str) -> Result<Option<String>, String> {
        let Some((path, bytes)) = self.find_parameter(logical)? else {
            return Ok(None);
        };
        let document = crate::host::bootstrap::parse_xml_bytes(&path, &bytes)?;
        let body = if document["name"].as_str() == Some("BodyParam") {
            Some(&document)
        } else {
            document["children"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|node| node["name"] == "BodyParam")
        };
        shared_kart_folder(
            logical,
            body.and_then(|node| table_attr(node, "addModelFolder")),
        )
    }

    fn with_shared_kart<T>(
        &mut self,
        id: &str,
        mut resolve: impl FnMut(&mut Self, &[String]) -> Result<Option<(String, T)>, String>,
    ) -> Result<Option<(String, T)>, String> {
        for root in AssetKind::Kart.roots() {
            let logical = format!("{root}/{id}");
            let Some(shared) = self.shared_model_folder(&logical)? else {
                continue;
            };
            let candidates = asset_files(AssetKind::Kart, &self.pack_region)
                .iter()
                .map(|file| format!("{shared}/{file}"))
                .collect::<Vec<_>>();
            if let Some((source, model)) = resolve(self, &candidates)? {
                let (_, file) = source
                    .rsplit_once('/')
                    .ok_or("invalid shared kart model path")?;
                // Keep the selected owner for BodyParam and ItemKart lookups.
                return Ok(Some((format!("{logical}/{file}"), model)));
            }
        }
        Ok(None)
    }

    fn closest_available(
        &mut self,
        kind: AssetKind,
        requested: &str,
    ) -> Result<Vec<String>, String> {
        let ranked = rank_ids(requested, &self.available_ids(kind)?);
        let mut out = Vec::new();
        for id in ranked {
            if out.len() >= 5 {
                break;
            }
            if self.has_asset(kind, &id)? {
                out.push(id);
            }
        }
        Ok(out)
    }

    fn has_asset(&mut self, kind: AssetKind, id: &str) -> Result<bool, String> {
        let candidates = asset_candidates(kind, id, &self.pack_region);
        Ok(self.find_first(&candidates)?.is_some())
    }

    fn missing_asset_error(&mut self, kind: AssetKind, id: &str) -> Result<String, String> {
        // Batch tests report the authored ID and missing path for each row.
        #[cfg(test)]
        if self.omit_asset_suggestions {
            return Ok(format_missing_asset_error(kind, id, &self.directory, &[]));
        }
        let suggestions = self.closest_available(kind, id)?;
        Ok(format_missing_asset_error(
            kind,
            id,
            &self.directory,
            &suggestions,
        ))
    }
}

fn verify_pack_file(path: &Path, expected: &str) -> Result<(), String> {
    let check = || -> std::io::Result<_> {
        let mut hash = Sha256::new();
        std::io::copy(
            &mut File::open(path)?.take(512 * 1024 * 1024 + 1),
            &mut hash,
        )?;
        Ok(hash.finalize())
    };
    let actual = check().map_err(|err| format!("{}: {err}", path.display()))?;
    if format!("{actual:x}") != expected {
        return Err(format!("{}: unexpected archive digest", path.display()));
    }
    Ok(())
}

/// Classifies a mount path by its exact top-level resource root. Underscored
/// roots are modern; plain roots are classic. Other roots (track/character/etc
/// prefixes) carry no layout information.
fn layout_of_root(mount_path: &str) -> Option<bool> {
    let root = mount_path.trim_matches('/').split(['/', '\\']).next()?;
    if root.eq_ignore_ascii_case("kart_") || root.eq_ignore_ascii_case("etc_") {
        Some(true)
    } else if root.eq_ignore_ascii_case("kart") || root.eq_ignore_ascii_case("etc") {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn shared_kart_folder(
    root: &str,
    authored: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(folder) = authored.map(str::trim).filter(|folder| !folder.is_empty()) else {
        return Ok(None);
    };
    if !folder
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(format!("invalid addModelFolder {folder:?} for {root}"));
    }
    let (parent, _) = root.rsplit_once('/').ok_or("missing kart model root")?;
    Ok(Some(format!("{parent}/{folder}")))
}

pub(crate) fn parse_pack_document(bytes: &[u8]) -> Option<serde_json::Value> {
    read_pack_document(bytes).ok()
}

pub(crate) fn read_pack_document(bytes: &[u8]) -> Result<serde_json::Value, String> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return text_xml_root(bytes, false);
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if body.trim_ascii_start().starts_with(b"<") {
        return text_archive_xml(body);
    }
    let mut reader = Reader::new(bytes, 4_000_000);
    let root = binary_xml(&mut reader)?;
    reader.finish()?;
    Ok(root)
}

// Shared by scenario and item tables. Keep the original pack diagnostics.
pub(crate) fn token(s: &str) -> Result<&str, String> {
    if s.is_empty()
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        Err("invalid story identifier".into())
    } else {
        Ok(s)
    }
}
pub(crate) fn document(client: &mut Client<'_>, path: &str) -> Result<Value, String> {
    let file = client
        .find_exact(path)?
        .ok_or_else(|| format!("missing story resource {path}"))?;
    read_pack_document(&file.bytes).map_err(|e| format!("{path}: {e}"))
}
pub(crate) fn rows<'a>(v: &'a Value, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    v["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |r| r["name"] == kind)
}
pub(crate) fn required<'a>(node: &'a Value, key: &str) -> Result<&'a str, String> {
    table_attr(node, key).ok_or_else(|| format!("story field {key} missing"))
}

pub(crate) fn table_attr<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|attribute| attribute["name"].as_str() == Some(key))
        .and_then(|attribute| attribute["value"].as_str())
}

pub(crate) fn kart_presentation_from_tables<T: std::borrow::Borrow<serde_json::Value>>(
    kart: &str,
    tables: impl IntoIterator<Item = Result<Option<T>, String>>,
) -> Result<KartPresentationMetadata, String> {
    let mut animation = None;
    let mut grade = None;
    let mut hide_character = false;
    let mut fixed_plate_id = None;
    let mut linked_character = None;
    for table in tables {
        let Some(root) = table? else { continue };
        let root = root.borrow();
        grade = grade.or_else(|| kart_grade_in_table(root, kart));
        let kart_row = kart_in_table(root, kart);
        if let Some(value) = kart_row
            .and_then(|node| table_attr(node, "characterAniType"))
            .filter(|_| animation.is_none())
        {
            animation.get_or_insert(
                value
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid characterAniType {value}"))?,
            );
        }
        if let Some(kart_row) = kart_row {
            fixed_plate_id = fixed_plate_id.or_else(|| {
                table_attr(kart_row, "fixedPlateId")
                    .and_then(|value| value.trim().parse::<u16>().ok())
            });
            hide_character |= matches!(table_attr(kart_row, "hideChar"), Some("true" | "1"));
            if linked_character.is_none() {
                linked_character = linked_character_in_table(root, kart_row)?;
            }
        }
    }
    Ok(KartPresentationMetadata {
        animation_type: animation.unwrap_or(0),
        grade,
        hide_character,
        fixed_plate_id,
        linked_character,
    })
}

/// A catalog namespace selects the model file. Item tables use the bare name.
pub(crate) fn kart_model_id(kart: &str) -> &str {
    kart.strip_prefix("kart/")
        .or_else(|| kart.strip_prefix("kart_/"))
        .unwrap_or(kart)
}

/// Keep the numeric identity and generation from one registration. An
/// overlay can bind the same name to another id or reuse a base id.
pub(crate) fn registered_kart<'a>(
    tables: impl IntoIterator<Item = &'a serde_json::Value>,
    kart: &str,
) -> Option<(u16, &'a str, u16)> {
    tables.into_iter().find_map(|table| {
        let row = kart_in_table(table, kart)?;
        let grade = table_attr(row, "engineGrade")?.trim().parse::<u16>().ok()?;
        let id = table_attr(row, "id")?.trim().parse().ok()?;
        Some((id, table_attr(row, "name")?.trim(), grade))
    })
}

pub(crate) fn kart_in_table<'a>(
    root: &'a serde_json::Value,
    kart: &str,
) -> Option<&'a serde_json::Value> {
    root["children"]
        .as_array()?
        .iter()
        .filter(|node| node["name"].as_str() == Some("kart"))
        .find(|node| {
            table_attr(node, "name").is_some_and(|name| name.trim().eq_ignore_ascii_case(kart))
        })
}
fn kart_grade_in_table(root: &serde_json::Value, kart: &str) -> Option<f64> {
    kart_in_table(root, kart)
        .and_then(|node| table_attr(node, "engineGrade"))
        .and_then(parse_decimal_number)
        .filter(|grade| grade.is_finite() && grade.fract() == 0. && (0. ..=9.).contains(grade))
}

fn linked_character_in_table(
    root: &serde_json::Value,
    kart_row: &serde_json::Value,
) -> Result<Option<KartLinkedCharacter>, String> {
    let Some(value) = table_attr(kart_row, "linkCharacterId")
        .filter(|value| !value.trim().is_empty() && *value != "0")
    else {
        return Ok(None);
    };
    let id = value
        .parse::<u16>()
        .map_err(|_| "Invalid linkCharacterId in item table")?;
    let character = root["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| {
            row["name"] == "character"
                && table_attr(row, "id").and_then(|value| value.parse::<u16>().ok()) == Some(id)
        })
        .ok_or("linked character item is missing from item table")?;
    let name = table_attr(character, "name")
        .map(str::trim)
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
        .ok_or("linked character item has no model name")?
        .to_owned();
    let animation_type = table_attr(character, "characterAniType")
        .map(str::parse::<u8>)
        .transpose()
        .map_err(|_| "Invalid linked character animation type")?
        .unwrap_or(0);
    Ok(Some(KartLinkedCharacter {
        name,
        animation_type,
        always: matches!(
            table_attr(kart_row, "alwaysLinkCharacter"),
            Some("true" | "1")
        ),
    }))
}

fn asset_candidates(kind: AssetKind, id: &str, region: &str) -> Vec<String> {
    let files = asset_files(kind, region);
    let mut out = Vec::new();
    for root in kind.roots() {
        for file in &files {
            out.push(format!("{root}/{id}/{file}"));
        }
    }
    out
}

fn parameter_candidates(root: &str) -> Vec<String> {
    PARAMETER_FILES
        .iter()
        .map(|name| format!("{root}/{name}"))
        .collect()
}

fn ui_locale_path(path: &str, region: &str) -> Option<String> {
    if region.len() != 2 || region == "zz" {
        return None;
    }
    let (stem, extension) = path.rsplit_once('.')?;
    let base = stem.strip_suffix("@zz")?;
    Some(format!("{base}@{region}.{extension}"))
}

fn ui_override_candidates(paths: &[String], region: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for suffix in [format!("@{region}"), "@zz".into(), String::new()] {
        for path in paths {
            let candidate = match path.rsplit_once('.') {
                Some((stem, extension)) => {
                    let base = stem
                        .rsplit_once('@')
                        .filter(|(_, locale)| ["cn", "kr", "tw", "en", "zz"].contains(locale))
                        .map_or(stem, |(base, _)| base);
                    format!("{base}{suffix}.{extension}")
                }
                None => path.clone(),
            };
            if seen.insert(candidate.clone()) {
                candidates.push(candidate);
            }
        }
    }
    candidates
}

fn localized_order(region: &str) -> Vec<String> {
    let mut regions = Vec::new();
    let region = region.to_ascii_lowercase();
    if !region.is_empty() && region != "unknown" {
        regions.push(region);
    }
    for name in ["cn", "kr", "tw", "jp", "ru", "th", "vn"] {
        if !regions.iter().any(|existing| existing == name) {
            regions.push(name.to_owned());
        }
    }
    regions
}

fn asset_files(kind: AssetKind, region: &str) -> Vec<String> {
    let stem = match kind {
        AssetKind::Track => "track",
        AssetKind::Kart | AssetKind::Character => "model",
    };
    let mut out = vec![format!("{stem}.1s")];
    for suffix in localized_order(region) {
        out.push(format!("{stem}_{suffix}.1s"));
    }
    out
}

fn asset_file_name_matches(kind: AssetKind, name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 8 || !bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".1s") {
        return false;
    }
    match kind {
        AssetKind::Track => {
            bytes[..5].eq_ignore_ascii_case(b"track")
                && !bytes
                    .windows(3)
                    .any(|part| part.eq_ignore_ascii_case(b"rvs"))
        }
        AssetKind::Kart | AssetKind::Character => {
            bytes[..5].eq_ignore_ascii_case(b"model") && bytes[5] != b'2'
        }
    }
}

fn normalized_path(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

fn path_parts(path: &str) -> impl DoubleEndedIterator<Item = &str> {
    path.split(['/', '\\']).filter(|part| !part.is_empty())
}

fn join_virtual(mount_path: &str, entry: &str) -> String {
    let mount = mount_path.trim_matches('/').replace('\\', "/");
    let entry = entry.trim_start_matches('/').replace('\\', "/");
    if mount.is_empty() {
        entry
    } else if entry.is_empty() {
        mount
    } else {
        format!("{mount}/{entry}")
    }
}

fn mount_relative<'a>(prefix: &str, path: &'a str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(path);
    }
    (path
        .get(..prefix.len())
        .is_some_and(|value| value.eq_ignore_ascii_case(prefix))
        && path.as_bytes().get(prefix.len()) == Some(&b'/'))
    .then(|| &path[prefix.len() + 1..])
}

fn mount_relevant(mount_path: &str, dir: &str) -> bool {
    let mount = mount_path.trim_matches('/');
    let dir = dir.trim_matches('/');
    mount.eq_ignore_ascii_case(dir)
        || mount_relative(mount, dir).is_some()
        || (!dir.is_empty() && mount_relative(dir, mount).is_some())
}

fn rank_ids(requested: &str, available: &[String]) -> Vec<String> {
    let mut ranked = available.to_vec();
    let query = requested.to_ascii_lowercase();
    ranked.sort_by_cached_key(|id| {
        let candidate = id.to_ascii_lowercase();
        (
            match_class(&query, &candidate),
            crate::levenshtein(&query, &candidate),
            candidate.len().abs_diff(query.len()),
            candidate,
        )
    });
    ranked
}

fn match_class(query: &str, candidate: &str) -> u8 {
    if candidate == query {
        0
    } else if candidate.contains(query) || query.contains(candidate) {
        1
    } else {
        2
    }
}

fn format_missing_asset_error(
    kind: AssetKind,
    id: &str,
    directory: &Path,
    suggestions: &[String],
) -> String {
    let mut message = format!(
        "missing {} asset \"{}\" in pack {}: {}",
        kind.label(),
        id,
        directory.display(),
        kind.expected_layout(id)
    );
    if suggestions.is_empty() {
        message.push_str(&format!(
            "; no {} assets were found in this pack",
            kind.label()
        ));
    } else {
        message.push_str(&format!(
            "; available {} IDs include: {}",
            kind.label(),
            suggestions.join(", ")
        ));
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_mounts_keep_all_owners_and_longest_prefix_first() {
        let rows = [
            "", "Kart", "kart/a", "KART/A", "kart/ä", "kart_", "kart/", "",
        ]
        .into_iter()
        .enumerate()
        .map(|(key, prefix)| MountInfo {
            file_name: String::new(),
            key: key as u32,
            mount_path: prefix.into(),
            media_size: None,
            data_hash: None,
        })
        .collect();
        let index = MountIndex::new(rows);
        for path in [
            "kart/a/model.1s",
            "KART/A",
            "kart_/a/b",
            "kart/Ä/a",
            "kart/ä/b",
            "kart//x",
            "/x",
            "kart",
            "",
        ] {
            let mut expected: Vec<_> = index
                .rows
                .iter()
                .filter_map(|row| mount_relative(&row.mount_path, path).map(|name| (row, name)))
                .collect();
            expected.sort_by_key(|(row, _)| std::cmp::Reverse(row.mount_path.len()));
            assert_eq!(
                index
                    .candidates(path)
                    .map(|(row, name)| (row.key, name))
                    .collect::<Vec<_>>(),
                expected
                    .into_iter()
                    .map(|(row, name)| (row.key, name))
                    .collect::<Vec<_>>(),
                "{path}"
            );
        }
    }

    #[test]
    fn item_table_preserves_legacy_bom_and_training_filters() {
        let xml = r#"<?xml version="1.0" encoding="UTF-16"?><items><kart name="one"/><kart name="two"/><color/><character/><plate id="7"/></items>"#;
        let bytes: Vec<_> = [0xff, 0xfe]
            .into_iter()
            .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let full = ItemTable::parse(&bytes, None);
        assert!(Arc::ptr_eq(
            full.raw.as_ref().unwrap(),
            full.equipment.as_ref().unwrap()
        ));
        assert_eq!(full.raw.unwrap()["children"].as_array().unwrap().len(), 5);
        let legacy = ItemTable::parse(&[&[0xef, 0xbb, 0xbf][..], &bytes].concat(), Some("two"));
        assert!(legacy.raw.is_err());
        let filtered = legacy.equipment.unwrap();
        let rows = filtered["children"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(table_attr(&rows[3], "id"), Some("7"));
        assert_eq!(table_attr(&rows[0], "name"), Some("two"));
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_incomplete_pack_reports_the_original_first_error() {
        let source = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let pack = tempfile::tempdir().unwrap();
        fs::copy(source.join("aaa.pk"), pack.path().join("aaa.pk")).unwrap();
        fs::write(pack.path().join("track_.rho"), b"broken").unwrap();
        let discover = |selectors| {
            crate::RacePack::discover_for_race(pack.path(), Region::Cn, selectors, &mut |_| {})
                .err()
                .unwrap()
        };
        let first = discover(None);
        assert!(first.contains(".rho"));
        assert_eq!(
            discover(Some(["village_R01", "dragonSaberX", "bazzi"])),
            first
        );
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_tables_are_scoped_to_client_and_training_selection() -> Result<(), String> {
        use crate::discovery::{load_item_names, region_order, PaintTable};
        let directory = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let mut client = Client::open_with_region(&directory, Region::Cn)?;
        let locales = region_order(client.region(), true);
        let paints = PaintTable::load(&mut client);
        let names = load_item_names(&mut client, &locales);
        let base = client.catalog_table("etc_/itemTable.kml")?.unwrap();
        client.finish_discovery();
        client.begin_equipment_reads();
        assert!(Arc::ptr_eq(
            &base,
            &client.equipment_table("etc_/itemTable.kml")?.unwrap()
        ));
        assert!(Arc::ptr_eq(&names, &load_item_names(&mut client, &locales)));
        crate::host::cosmetics::equipment_catalog(&mut client)?;
        client.kart_animation_and_grade("dragonSaberX")?;
        assert!(Arc::ptr_eq(&paints, &PaintTable::load(&mut client)));
        assert!(client.end_equipment_reads().is_empty());
        client.release_item_tables();
        assert!(
            client.paints.is_none()
                && client.item_names.is_none()
                && client.equipment_catalog.is_none()
        );
        assert!(!Arc::ptr_eq(
            &base,
            &client.catalog_table("etc_/itemTable.kml")?.unwrap()
        ));
        for region in [Region::Cn, Region::Auto] {
            let mut next = Client::open_with_region(&directory, region)?;
            assert!(!Arc::ptr_eq(
                &base,
                &next.catalog_table("etc_/itemTable.kml")?.unwrap()
            ));
        }
        client.select_training_kart("dragonSaberX");
        let training = client.catalog_table("etc_/itemTable.kml")?.unwrap();
        client.select_training_kart("cotton6R");
        assert!(!Arc::ptr_eq(
            &training,
            &client.catalog_table("etc_/itemTable.kml")?.unwrap()
        ));
        Ok(())
    }

    #[test]
    fn race_client_pins_index_across_replays_and_reloads_for_new_candidates() {
        struct TestPack(PathBuf);
        impl Drop for TestPack {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let directory =
            std::env::temp_dir().join(format!("openkart-race-client-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let pack = TestPack(directory);
        let index_path = pack.0.join("aaa.pk");
        // Empty binary XML root with no attributes or children.
        let payload = [0; 16];
        let mut wire = ((6 + payload.len()) as u32).to_le_bytes().to_vec();
        wire.extend([0x53, 0]);
        wire.extend(openkart_archive::checksum(&payload, 0).to_le_bytes());
        wire.extend(payload);
        fs::write(&index_path, &wire).unwrap();

        let mut client = Client::open_race(pack.0.clone(), Region::Cn).unwrap();
        let mounts = client.mounts().unwrap();
        client.rho5 = Some(Vec::new());
        client.p2626_toon = Some(vec![0]);
        let mut selection = crate::RacePack {
            records: crate::Records::Disabled,
            directory: Some(pack.0.clone()),
            region: Region::Cn,
            prepared: Some(client),
        };
        fs::remove_file(&index_path).unwrap();
        let mut client = selection.take_client().unwrap();
        assert!(Arc::ptr_eq(&mounts, &client.mounts().unwrap()));
        assert!(selection.take_client().is_err());
        let a = b"<?xml version='1.0' encoding='UTF-16'?><a/>";
        let b = b"<?xml version='1.0' encoding='UTF-16'?><b/>";
        client
            .item_tables
            .insert("base".into(), ItemTable::parse(a, None));
        client
            .item_tables
            .insert("overlay".into(), ItemTable::parse(b, None));
        client
            .item_tables
            .insert("invalid".into(), ItemTable::parse(&[0xff, 0xfe, 0], None));
        let first = client.catalog_table("base").unwrap().unwrap();
        assert!(Arc::ptr_eq(
            &first,
            &client.equipment_table("base").unwrap().unwrap()
        ));
        assert_eq!(
            client.catalog_table("overlay").unwrap().unwrap()["name"],
            "b"
        );
        assert!(client.catalog_table("invalid").unwrap().is_none());
        assert!(client
            .equipment_table("invalid")
            .unwrap_err()
            .starts_with("invalid: "));
        client.release_archives();
        assert!(client.item_tables.is_empty());
        assert!(Arc::ptr_eq(&mounts, &client.mounts().unwrap()));
        assert_eq!(client.region(), "cn");
        assert!(client.rho5.is_none() && client.p2626_toon.is_none());
        assert!(Client::open_race(pack.0.clone(), Region::Cn).is_err());

        fs::write(index_path, wire).unwrap();
        let retry = selection.take_client().unwrap();
        assert_eq!(retry.region(), "cn");
        assert!(retry.item_tables.is_empty());
        assert!(!Arc::ptr_eq(&mounts, &retry.mounts().unwrap()));
        let next = Client::open_race(pack.0.clone(), Region::Kr).unwrap();
        assert_eq!(next.region(), "kr");
        assert!(!Arc::ptr_eq(&mounts, &next.mounts().unwrap()));
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn resolve(candidates: &[String], available: &[&str]) -> Option<String> {
        let available = strings(available);
        candidates
            .iter()
            .find(|candidate| {
                available
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(candidate))
            })
            .cloned()
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_declared_owners_and_verified_toon_from_local_pack() {
        let dir = std::env::var("OPENKART_TEST_P2626_DATA").unwrap();
        let mut client = Client::open(Path::new(&dir)).unwrap();
        assert!(client.modern_layout().unwrap());
        assert_eq!(client.resource_version().unwrap(), "p2626");
        assert!(client
            .read_kart("kart/cotton_9th")
            .unwrap()
            .0
            .starts_with("kart/"));
        let table = client.find_exact("etc_/itemTable.kml").unwrap().unwrap();
        assert_eq!(table.source_name, "character_erini.rho.gz");
        assert_eq!(
            format!("{:x}", Sha256::digest(&table.bytes)),
            "ea2faf2034c92ae2490eb741b6c0c3cbc1c9897bf5711d41edb7d904c01136bb"
        );
        assert_eq!(
            client.find("etc_/itemTable.kml").unwrap().unwrap(),
            table.bytes
        );
        let toon = client.find_exact("etc_/toon.png").unwrap().unwrap();
        assert_eq!(toon.source_name, "DataPack1_00000.rho5");
        assert!(!toon.authoritative);
        assert!(client.find("etc/toon.png").unwrap().is_none());
        assert_eq!(client.find("etc_/toon.png").unwrap().unwrap(), toon.bytes);
        assert!(verify_pack_file(
            &Path::new(&dir).join("DataPack1_00001.rho5"),
            "beff3273cfd48b6f94005a3acaa7b90cef5baef6294eae8ba5cf90b85f471368"
        )
        .unwrap_err()
        .contains("unexpected archive digest"));
        client.index = PackIndex::Other;
        assert!(client
            .modern_layout()
            .unwrap_err()
            .contains("mixes classic and modern"));
    }

    #[test]
    fn p1243_requires_the_exact_cn_index() {
        let digest = "9ddd7a52f913b79608c35a65fd16187372e978cb37d7111ca1fbcea6d4d6a48d";
        assert_eq!(PackIndex::identify(digest, "cn"), PackIndex::P1243Cn);
        assert_eq!(PackIndex::identify(digest, "kr"), PackIndex::Other);
        assert_eq!(PackIndex::identify(&digest[1..], "cn"), PackIndex::Other);
    }

    #[test]
    fn p2626_index_identity_requires_exact_digest_and_region() {
        let digest = "b825fb27a17ed4e4a3d26478fa9f531d11f8028e844b99d1c0a86ba0cb82bda6";
        assert_eq!(PackIndex::identify(digest, "cn"), PackIndex::P2626Cn);
        assert_eq!(PackIndex::identify(digest, "tw"), PackIndex::Other);
        assert_eq!(
            PackIndex::identify(&digest.replace('b', "0"), "cn"),
            PackIndex::Other
        );
    }

    #[test]
    fn ui_override_checks_all_regional_variants_before_shared_and_plain_files() {
        let candidates =
            ui_override_candidates(&strings(&["gui_/meter@cn.png", "gui/meter.png"]), "kr");
        assert_eq!(
            candidates,
            strings(&[
                "gui_/meter@kr.png",
                "gui/meter@kr.png",
                "gui_/meter@zz.png",
                "gui/meter@zz.png",
                "gui_/meter.png",
                "gui/meter.png",
            ])
        );
        assert_eq!(
            ui_override_candidates(&strings(&["stage_/common/action/start@zz.1s"]), "zz"),
            strings(&[
                "stage_/common/action/start@zz.1s",
                "stage_/common/action/start.1s"
            ])
        );
    }

    #[test]
    fn asset_candidates_cover_plain_and_underscored_roots_and_localized_files() {
        let tracks = asset_candidates(AssetKind::Track, "village_R01", "cn");
        assert!(tracks.contains(&"track_/village_R01/track.1s".to_owned()));
        assert!(tracks.contains(&"track/village_R01/track.1s".to_owned()));
        assert!(tracks.contains(&"track_/village_R01/track_cn.1s".to_owned()));
        assert!(tracks.contains(&"track/village_R01/track_cn.1s".to_owned()));
        let karts = asset_candidates(AssetKind::Kart, "practiceR4", "cn");
        assert!(karts.contains(&"kart_/practiceR4/model.1s".to_owned()));
        assert!(karts.contains(&"kart/practiceR4/model.1s".to_owned()));
        let characters = asset_candidates(AssetKind::Character, "dao", "cn");
        assert!(characters.contains(&"character_/dao/model.1s".to_owned()));
        assert!(characters.contains(&"character/dao/model.1s".to_owned()));
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563_catalog_enumerates_all_readable_shared_model_karts() {
        let directory = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open_with_region(Path::new(&directory), Region::Cn).unwrap();
        let ids = client.available_ids(AssetKind::Kart).unwrap();
        assert_eq!(
            ids.len(),
            1447,
            "expected 1,310 existing karts + 137 shared-model karts"
        );
        for id in ["cotton6R", "jewelKart1R", "paragon1R", "bike5R", "dragon7R"] {
            assert!(ids.iter().any(|candidate| candidate == id), "missing {id}");
            let (path, bytes) = client.read_kart(id).unwrap();
            openkart_resources::parse_model(&bytes, "model")
                .unwrap_or_else(|error| panic!("{path}: {error}"));
        }
    }

    #[test]
    fn root_and_track_file_fallbacks_resolve_late_candidates() {
        let tracks = asset_candidates(AssetKind::Track, "village_R01", "cn");
        let found = resolve(&tracks, &["track/village_R01/track_cn.1s"]).unwrap();
        assert_eq!(found, "track/village_R01/track_cn.1s");
        let karts = asset_candidates(AssetKind::Kart, "practiceR4", "cn");
        let found = resolve(&karts, &["kart/practiceR4/model.1s"]).unwrap();
        assert_eq!(found, "kart/practiceR4/model.1s");
        let characters = asset_candidates(AssetKind::Character, "dao", "cn");
        let found = resolve(&characters, &["character/dao/model_cn.1s"]).unwrap();
        assert_eq!(found, "character/dao/model_cn.1s");
        assert!(resolve(&characters, &["unrelated/model.1s"]).is_none());
    }

    #[test]
    fn parameter_candidates_cover_all_supported_formats_in_order() {
        let candidates = parameter_candidates("kart_/practiceR4");
        let expected: Vec<String> = PARAMETER_FILES
            .iter()
            .map(|name| format!("kart_/practiceR4/{name}"))
            .collect();
        assert_eq!(candidates, expected);
        for available in [
            "kart_/practiceR4/param@cn.bml",
            "kart_/practiceR4/param@cn.eml",
            "kart_/practiceR4/param@cn.kml",
            "kart_/practiceR4/param@cn.xml",
            "kart_/practiceR4/param.bml",
            "kart_/practiceR4/param.eml",
            "kart_/practiceR4/param.kml",
            "kart_/practiceR4/param.xml",
        ] {
            assert_eq!(
                resolve(&candidates, &[available]).as_deref(),
                Some(available)
            );
        }
        assert_eq!(
            resolve(
                &candidates,
                &[
                    "kart_/practiceR4/param@cn.xml",
                    "kart_/practiceR4/param.xml"
                ]
            )
            .as_deref(),
            Some("kart_/practiceR4/param@cn.xml")
        );
    }

    #[test]
    fn paths_and_suggestions_preserve_authored_spelling() {
        assert_eq!(
            path_parts(r"//Kart_\a//b\").collect::<Vec<_>>(),
            ["Kart_", "a", "b"]
        );
        assert!(asset_file_name_matches(AssetKind::Kart, "MoDeL_tw.1S"));
        assert!(!asset_file_name_matches(AssetKind::Kart, "model2.1s"));
        assert!(!asset_file_name_matches(AssetKind::Track, "Track_Rvs.1s"));
        assert_eq!(crate::levenshtein("赛车", "飞车"), 1);
        assert_eq!(crate::levenshtein("", "赛车"), 2);
        assert_eq!(
            rank_ids("a", &strings(&["Ab", "aB", "A"])),
            ["A", "Ab", "aB"]
        );
    }

    #[test]
    fn missing_asset_errors_name_the_kind_id_and_nearby_ids() {
        let available = strings(&[
            "practiceR4",
            "mancarXUN",
            "battleKart",
            "alphaKart",
            "betaKart",
            "gammaKart",
            "deltaKart",
        ]);
        let ranked = rank_ids("practiceR5", &available);
        assert_eq!(ranked[0], "practiceR4");
        let suggestions = &ranked[..5];
        let error = format_missing_asset_error(
            AssetKind::Kart,
            "practiceR5",
            Path::new("pack"),
            suggestions,
        );
        assert!(error.contains("missing kart asset \"practiceR5\""));
        assert!(error.contains("pack"));
        assert!(error.contains("kart/practiceR5/ or kart_/practiceR5/"));
        let listed = error.split("include: ").nth(1).unwrap();
        assert_eq!(listed.split(", ").count(), 5);
        assert!(listed.contains("practiceR4"));
        let empty =
            format_missing_asset_error(AssetKind::Track, "missing_track", Path::new("pack"), &[]);
        assert!(empty.contains("missing track asset \"missing_track\""));
        assert!(empty.contains("no track assets were found in this pack"));
        let character = format_missing_asset_error(
            AssetKind::Character,
            "missing_character",
            Path::new("pack"),
            &strings(&["dao", "heroDao"]),
        );
        assert!(character.contains("missing character asset \"missing_character\""));
        assert!(character.contains("dao, heroDao"));
    }

    #[test]
    fn layout_classification_matches_exact_top_level_roots() {
        assert_eq!(layout_of_root("KaRt_\\Test"), Some(true));
        assert_eq!(layout_of_root("EtC\\Test"), Some(false));
        assert_eq!(layout_of_root("kart_"), Some(true));
        assert_eq!(layout_of_root("etc_"), Some(true));
        assert_eq!(layout_of_root("kart_/practiceR4"), Some(true));
        assert_eq!(layout_of_root("etc_/itemTable.kml"), Some(true));
        assert_eq!(layout_of_root("/kart_/"), Some(true));
        assert_eq!(layout_of_root("kart"), Some(false));
        assert_eq!(layout_of_root("etc"), Some(false));
        assert_eq!(layout_of_root("kart/practiceR4"), Some(false));
        assert_eq!(layout_of_root("etc/itemTable.bml"), Some(false));
        assert_eq!(layout_of_root("track_"), None);
        assert_eq!(layout_of_root("track_/village_R01"), None);
        assert_eq!(layout_of_root("character_bazzi"), None);
        assert_eq!(layout_of_root("kart_extra"), None);
        assert_eq!(layout_of_root("kartx"), None);
    }

    #[test]
    fn kart_grade_reads_authored_engine_grade_from_item_table_rows() {
        let table = serde_json::json!({
            "name": "itemtable",
            "children": [
                {"name": "kart", "attributes": [
                    {"name": "id", "value": "1170"},
                    {"name": "name", "value": "dragonSaberX"},
                    {"name": "engineGrade", "value": "7"}
                ]},
                {"name": "kart", "attributes": [
                    {"name": "id", "value": "82"},
                    {"name": "name", "value": "legacyOnly"}
                ]}
            ]
        });
        assert_eq!(kart_grade_in_table(&table, "dragonSaberX"), Some(7.0));
        assert_eq!(kart_grade_in_table(&table, "DRAGONSABERX"), Some(7.0));
        assert_eq!(kart_grade_in_table(&table, "legacyOnly"), None);
        assert_eq!(kart_grade_in_table(&table, "missing"), None);
    }

    #[test]
    fn kart_presentation_reads_later_localized_hide_and_link_fields() {
        let early = parse_pack_document(
            br#"<?xml version='1.0' encoding='UTF-16'?><itemtable>
            <kart name="test" engineGrade="7" characterAniType="2"/>
        </itemtable>"#,
        );
        let localized = parse_pack_document(
            br#"<?xml version='1.0' encoding='UTF-16'?><itemtable>
            <kart name="test" hideChar="true" linkCharacterId="17" characterAniType="4"/>
            <character id="17" name="bb9"/>
        </itemtable>"#,
        );
        let presentation =
            kart_presentation_from_tables("test", [Ok(early), Ok(localized)]).unwrap();
        assert_eq!(presentation.animation_type, 2);
        assert_eq!(presentation.grade, Some(7.));
        assert!(presentation.hide_character);
        assert_eq!(presentation.linked_character.unwrap().name, "bb9");
    }

    #[test]
    fn kart_item_table_resolves_linked_character_and_hidden_rider_flags() {
        let table = serde_json::json!({
            "name": "itemtable",
            "children": [
                {"name": "kart", "attributes": [
                    {"name": "id", "value": "944"},
                    {"name": "name", "value": "goldenball9"},
                    {"name": "characterAniType", "value": "2"},
                    {"name": "hideChar", "value": "true"},
                    {"name": "linkCharacterId", "value": "17"},
                    {"name": "alwaysLinkCharacter", "value": "1"}
                ]},
                {"name": "character", "attributes": [
                    {"name": "id", "value": "17"},
                    {"name": "name", "value": "bb9"},
                    {"name": "characterAniType", "value": "3"}
                ]}
            ]
        });
        let kart = kart_in_table(&table, "goldenball9").unwrap();
        assert_eq!(table_attr(kart, "hideChar"), Some("true"));
        assert_eq!(
            linked_character_in_table(&table, kart).unwrap(),
            Some(KartLinkedCharacter {
                name: "bb9".into(),
                animation_type: 3,
                always: true,
            })
        );
    }

    #[test]
    fn complete_data_pack_matches_reference_exact_part_counts() {
        assert!(is_complete_data_pack("DataPack1", &[0, 1]));
        assert!(is_complete_data_pack(
            "datapack2",
            &(0..22).collect::<Vec<_>>()
        ));
        assert!(is_complete_data_pack(
            "datapack3",
            &(0..32).collect::<Vec<_>>()
        ));
        assert!(is_complete_data_pack(
            "datapack4",
            &(0..7).collect::<Vec<_>>()
        ));
        // Exact reference contract: DataPack4 complete count is 7, not 8.
        assert!(!is_complete_data_pack(
            "datapack4",
            &(0..8).collect::<Vec<_>>()
        ));
        assert!(!is_complete_data_pack(
            "datapack4",
            &(0..6).collect::<Vec<_>>()
        ));
        assert!(!is_complete_data_pack("datapack1", &[0, 2]));
        assert!(!is_complete_data_pack("custompack", &[0, 1]));
    }
}

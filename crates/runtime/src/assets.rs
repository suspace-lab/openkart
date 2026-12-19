use crate::Region;
use openkart_archive::{
    decode_pack_index, pack_mounts, pack_region, rho5_part_name, PackMount, Rho5Archive, RhoArchive,
};
use openkart_resources::{binary_xml, parse_decimal_number, text_archive_xml, text_xml, Reader};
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AssetKind {
    Track,
    Kart,
    Character,
}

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
    fn label(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Kart => "kart",
            Self::Character => "character",
        }
    }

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

struct Rho5Container {
    name: String,
    archive: Rho5Archive,
    absence_authoritative: bool,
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
    P2626Cn,
    P3563Cn,
    Other,
}

impl PackIndex {
    fn identify(digest: &str, region: &str) -> Self {
        match (digest, region) {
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

pub(crate) struct Client<'a> {
    directory: Cow<'a, Path>,
    declared_mounts: Result<Arc<[MountInfo]>, String>,
    pub(crate) equipment_catalog:
        Option<Arc<openkart_resources::equipment::catalog::EquipmentCatalog>>,
    pack_region: String,
    index: PackIndex,
    region_override: Region,
    archives: HashMap<(String, u32), RhoArchive>,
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
            declared_mounts: pack_mounts(&manifest)
                .map(|rows| rows.into_iter().map(MountInfo::from).collect()),
            index: PackIndex::identify(&format!("{:x}", Sha256::digest(&data)), &region),
            pack_region: region,
            region_override,
            archives: HashMap::new(),
            rho5: None,
            p2626_toon: None,
            #[cfg(test)]
            equipment_reads: None,
            #[cfg(test)]
            omit_asset_suggestions: false,
        })
    }

    /// Keep the pack identity and mount table while releasing archive indexes
    /// and open files used by the completed loading or drawing batch.
    pub(crate) fn release_archives(&mut self) {
        self.archives.clear();
        self.rho5 = None;
        self.p2626_toon = None;
    }

    pub(crate) fn region(&self) -> &str {
        self.region_override.locale().unwrap_or(&self.pack_region)
    }

    pub(crate) fn pack_region(&self) -> &str {
        &self.pack_region
    }

    pub(crate) fn pause_bitmap_baked_labels(&self) -> bool {
        self.is_p3563() && self.region() == "cn"
    }

    pub(crate) fn is_p3563(&self) -> bool {
        self.index == PackIndex::P3563Cn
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
        let mut modern = false;
        let mut classic = false;
        if let Some(archives) = &self.rho5 {
            for container in archives {
                for entry in container.archive.entries() {
                    let lower = entry.replace('\\', "/").to_ascii_lowercase();
                    if lower.starts_with("kart_/") || lower.starts_with("etc_/") {
                        modern = true;
                    } else if lower.starts_with("kart/") || lower.starts_with("etc/") {
                        classic = true;
                    }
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

    /// Reads the pack's item table and returns the authored engine grade for a
    /// kart asset id. Legacy item tables that do not author a grade return
    /// `None` so the caller keeps the classic policy grade.
    pub(crate) fn kart_animation_and_grade(
        &mut self,
        kart: &str,
    ) -> Result<KartPresentationMetadata, String> {
        let region = self.pack_region.clone();
        let mut candidates = Vec::new();
        for root in ["etc_", "etc"] {
            for ext in ["kml", "xml", "bml"] {
                candidates.push(format!("{root}/itemTable.{ext}"));
            }
        }
        for locale in localized_order(&region).into_iter().take(1) {
            for root in ["etc_", "etc"] {
                for ext in ["xml", "kml", "bml"] {
                    candidates.push(format!("{root}/itemTable@{locale}.{ext}"));
                }
            }
        }
        kart_presentation_from_tables(
            kart,
            candidates.into_iter().map(|candidate| {
                self.find(&candidate)
                    .map(|bytes| bytes.and_then(|bytes| parse_pack_document(&bytes)))
            }),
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
            if archive
                .entries()
                .any(|entry| entry.eq_ignore_ascii_case(relative))
            {
                let bytes = archive
                    .read(relative)
                    .map_err(|error| format!("{path}: {error}"))?;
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
            if let Some(source_name) = container.archive.source_name(path).map(str::to_owned) {
                let bytes = container
                    .archive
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
        let nested = format!("{needle}/");
        let matches = |path: &str| {
            let lower = path.replace('\\', "/").to_ascii_lowercase();
            lower == needle || lower.starts_with(&nested)
        };
        let mut out = Vec::new();
        let mounts = self.mounts()?;
        for mount in mounts.iter() {
            if !mount_relevant(&mount.mount_path, &needle) {
                continue;
            }
            let mount_prefix = mount.mount_path.clone();
            let entries: Vec<String> = {
                let archive = self.archive_for(mount)?;
                archive.entries().map(str::to_owned).collect()
            };
            for entry in entries {
                let full = join_virtual(&mount_prefix, &entry);
                if matches(&full) {
                    out.push(full);
                }
            }
        }
        if out.is_empty() {
            self.ensure_rho5()?;
            if let Some(archives) = &self.rho5 {
                for container in archives {
                    for entry in container.archive.entries() {
                        let normalized = entry.replace('\\', "/");
                        if matches(&normalized) {
                            out.push(normalized);
                        }
                    }
                }
            }
        }
        out.sort_by_key(|path| path.to_ascii_lowercase());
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
            for root in AssetKind::Kart.roots() {
                let logical = format!("{root}/{id}");
                let Some((path, bytes)) = self.find_parameter(&logical)? else {
                    continue;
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
                let Some(shared) = shared_kart_folder(
                    &logical,
                    body.and_then(|node| table_attr(node, "addModelFolder")),
                )?
                else {
                    continue;
                };
                let candidates = model_files(&self.pack_region)
                    .iter()
                    .map(|file| format!("{shared}/{file}"))
                    .collect::<Vec<_>>();
                if let Some((source, model)) = self.find_first(&candidates)? {
                    let (_, file) = source
                        .rsplit_once('/')
                        .ok_or("invalid shared kart model path")?;
                    // Keep the selected owner for BodyParam and ItemKart lookups.
                    return Ok((format!("{logical}/{file}"), model));
                }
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
            let candidates = model_files(&self.pack_region)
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
        let mounts = self.mounts()?;
        let mut candidates = Vec::new();
        for mount in mounts.iter() {
            let Some(relative) = mount_relative(&mount.mount_path, path) else {
                continue;
            };
            candidates.push((mount, relative));
        }
        candidates.sort_by_key(|(mount, _)| std::cmp::Reverse(mount.mount_path.len()));
        let verify_owners = self.is_p2626();
        let mut found = None;
        for (mount, relative) in candidates {
            let archive = self.archive_for(mount)?;
            if !archive
                .entries()
                .any(|entry| entry.eq_ignore_ascii_case(relative))
            {
                continue;
            }
            let bytes = archive
                .read(relative)
                .map_err(|err| format!("{path}: {err}"))?;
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
            if container.archive.contains(path) {
                return container
                    .archive
                    .read(path)
                    .map(|bytes| Some((bytes, container.absence_authoritative)))
                    .map_err(|err| format!("{path}: {err}"));
            }
        }
        Ok(None)
    }

    fn mounts(&self) -> Result<Arc<[MountInfo]>, String> {
        self.declared_mounts.clone()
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
                archive: Rho5Archive::open(&files, region)?,
                absence_authoritative,
            });
        }
        self.rho5 = Some(archives);
        Ok(())
    }

    fn scan_asset_file(&mut self, kind: AssetKind, id: &str) -> Result<Option<AssetRead>, String> {
        let mut names = Vec::new();
        let mounts = self.mounts()?;
        for root in kind.roots() {
            let dir = format!("{root}/{id}");
            let prefix = format!("{}/", dir.to_ascii_lowercase());
            for mount in mounts.iter() {
                if !mount_relevant(&mount.mount_path, &dir) {
                    continue;
                }
                let archive = self.archive_for(mount)?;
                for entry in archive.entries() {
                    let full = join_virtual(&mount.mount_path, entry);
                    let lower = full.to_ascii_lowercase();
                    if let Some(rest) = lower.strip_prefix(&prefix) {
                        if !rest.is_empty()
                            && !rest.contains('/')
                            && asset_file_name_matches(kind, rest)
                        {
                            names.push(full);
                        }
                    }
                }
            }
        }
        self.ensure_rho5()?;
        if let Some(archives) = &self.rho5 {
            for container in archives {
                for entry in container.archive.entries() {
                    let normalized = entry.replace('\\', "/");
                    for root in kind.roots() {
                        let prefix = format!("{root}/{id}/").to_ascii_lowercase();
                        let lower = normalized.to_ascii_lowercase();
                        if let Some(rest) = lower.strip_prefix(&prefix) {
                            if !rest.is_empty()
                                && !rest.contains('/')
                                && asset_file_name_matches(kind, rest)
                            {
                                names.push(normalized.clone());
                            }
                        }
                    }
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
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        let qualified = self.is_p2626() && kind == AssetKind::Kart;
        let mut add = |root: &str, id: &str| {
            let id = if qualified {
                format!("{root}/{id}")
            } else {
                id.to_owned()
            };
            push_unique(&mut ids, &mut seen, &id);
        };
        let mounts = self.mounts()?;
        for mount in mounts.iter() {
            let normalized = mount.mount_path.replace('\\', "/");
            let parts: Vec<&str> = normalized
                .trim_matches('/')
                .split('/')
                .filter(|part| !part.is_empty())
                .collect();
            let Some(root) = parts.first() else {
                continue;
            };
            if !kind.matches_root(root) {
                continue;
            }
            if let Some(id) = parts.get(1) {
                let archive = self.archive_for(mount)?;
                if archive.entries().any(|entry| {
                    let normalized = entry.replace('\\', "/");
                    let name = normalized
                        .trim_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or("");
                    asset_file_name_matches(kind, name)
                }) {
                    add(root, id);
                }
                continue;
            }
            let entries: Vec<String> = {
                let archive = self.archive_for(mount)?;
                archive.entries().map(str::to_owned).collect()
            };
            for entry in entries {
                let normalized = entry.replace('\\', "/");
                let entry_parts: Vec<&str> = normalized
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .collect();
                if entry_parts.len() >= 2
                    && asset_file_name_matches(kind, entry_parts.last().copied().unwrap_or(""))
                {
                    add(root, entry_parts[0]);
                }
            }
        }
        self.ensure_rho5()?;
        if let Some(archives) = &self.rho5 {
            for container in archives {
                for entry in container.archive.entries() {
                    let normalized = entry.replace('\\', "/");
                    let parts: Vec<&str> = normalized
                        .split('/')
                        .filter(|part| !part.is_empty())
                        .collect();
                    if parts.len() >= 2
                        && kind.matches_root(parts[0])
                        && asset_file_name_matches(kind, parts.last().copied().unwrap_or(""))
                    {
                        add(parts[0], parts[1]);
                    }
                }
            }
        }
        Ok(ids)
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
    let root = mount_path
        .trim_matches('/')
        .replace('\\', "/")
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match root.as_str() {
        "kart_" | "etc_" => Some(true),
        "kart" | "etc" => Some(false),
        _ => None,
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
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return text_xml(bytes)
            .ok()
            .and_then(|doc| doc.get("root").cloned());
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let start = body
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map(|index| &body[index..])
        .unwrap_or(body);
    if start.starts_with(b"<?xml") || start.starts_with(b"<") {
        return text_archive_xml(body).ok();
    }
    let mut reader = Reader::new(bytes, 4_000_000);
    let root = binary_xml(&mut reader).ok()?;
    reader.finish().ok()?;
    Some(root)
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

fn kart_in_table<'a>(root: &'a serde_json::Value, kart: &str) -> Option<&'a serde_json::Value> {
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
    let files = match kind {
        AssetKind::Track => track_files(region),
        AssetKind::Kart | AssetKind::Character => model_files(region),
    };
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

fn track_files(region: &str) -> Vec<String> {
    let mut out = vec!["track.1s".to_owned()];
    for suffix in localized_order(region) {
        out.push(format!("track_{suffix}.1s"));
    }
    out
}

fn model_files(region: &str) -> Vec<String> {
    let mut out = vec!["model.1s".to_owned()];
    for suffix in localized_order(region) {
        out.push(format!("model_{suffix}.1s"));
    }
    out
}

fn asset_file_name_matches(kind: AssetKind, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match kind {
        AssetKind::Track => {
            lower.starts_with("track") && lower.ends_with(".1s") && !lower.contains("rvs")
        }
        AssetKind::Kart | AssetKind::Character => {
            lower.starts_with("model") && lower.ends_with(".1s") && !lower.starts_with("model2")
        }
    }
}

fn push_unique(ids: &mut Vec<String>, seen: &mut HashSet<String>, id: &str) {
    if !id.is_empty() && seen.insert(id.to_ascii_lowercase()) {
        ids.push(id.to_owned());
    }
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
    let mount = mount_path.trim_matches('/').to_ascii_lowercase();
    let dir = dir.trim_matches('/').to_ascii_lowercase();
    mount.is_empty()
        || mount == dir
        || dir.starts_with(&(mount.clone() + "/"))
        || mount.starts_with(&(dir + "/"))
}

fn rank_ids(requested: &str, available: &[String]) -> Vec<String> {
    let mut ranked = available.to_vec();
    ranked.sort_by(|a, b| closest_order(requested, a, b));
    ranked
}

fn closest_order(requested: &str, a: &str, b: &str) -> std::cmp::Ordering {
    let query = requested.to_ascii_lowercase();
    let left = a.to_ascii_lowercase();
    let right = b.to_ascii_lowercase();
    let key = |candidate: &str| {
        (
            match_class(&query, candidate),
            levenshtein(&query, candidate),
            candidate.len().abs_diff(query.len()),
            candidate.to_owned(),
        )
    };
    key(&left).cmp(&key(&right))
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

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.iter().enumerate() {
        let mut current = vec![i + 1; b.len() + 1];
        for (j, right) in b.iter().enumerate() {
            let cost = usize::from(left != right);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        previous = current;
    }
    previous[b.len()]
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
    fn race_client_pins_index_across_replays_and_reloads_for_new_candidates() {
        struct TestPack(PathBuf);
        impl Drop for TestPack {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let directory = std::env::temp_dir().join(format!(
            "openkart-race-client-{}",
            std::process::id()
        ));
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
        fs::remove_file(&index_path).unwrap();
        client.release_archives();
        assert!(Arc::ptr_eq(&mounts, &client.mounts().unwrap()));
        assert_eq!(client.region(), "cn");
        assert!(client.rho5.is_none() && client.p2626_toon.is_none());
        assert!(Client::open_race(pack.0.clone(), Region::Cn).is_err());

        fs::write(index_path, wire).unwrap();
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
        assert!(!client.pause_bitmap_baked_labels());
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

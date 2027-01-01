//! The on-disk profile selects the car. Only the garage stores its build.
//! Runtime and API consumers see a resolved selection, including legacy saves.
use super::{check, documents, input, Failure, FileChange, Result};
use crate::{
    selection::stock_vehicle, AssetKind, Catalog, EquipmentItem, Profile, RaceEquipmentSelection,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Build {
    pub equipment: RaceEquipmentSelection,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stock_exceed: bool,
}
impl Build {
    fn extract(player: &Profile) -> Result<Option<Self>> {
        let mut fields = serde_json::json!(player.equipment);
        let driver =
            serde_json::json!(stock_vehicle(player.equipment.clone()).map_err(Failure::legacy)?);
        fields
            .as_object_mut()
            .unwrap()
            .retain(|key, _| driver.get(key).is_none());
        if !player.stock_exceed
            && fields
                .as_object()
                .unwrap()
                .keys()
                .all(|key| key == "kartItemId")
        {
            return Ok(None);
        }
        let equipment = serde_json::from_value(fields).map_err(|_| documents::invalid("garage"))?;
        Ok(Some(Self {
            equipment,
            stock_exceed: player.stock_exceed,
        }))
    }
}

type Cars = BTreeMap<String, Build>;

fn location(profile: &Path) -> PathBuf {
    if profile
        .file_name()
        .is_some_and(|n| n == "config.player.json")
    {
        profile.with_file_name("garage.json")
    } else {
        let mut name = profile.as_os_str().to_owned();
        name.push(".garage.json");
        PathBuf::from(name)
    }
}

fn read(path: &Path) -> Result<(Option<Vec<u8>>, Cars)> {
    if check(path, "garage", false)?.is_none() {
        return Ok((None, Cars::new()));
    }
    let bytes = input(path, "garage", None)?;
    let cars: Cars = documents::strict_json(&bytes, "garage")?;
    for build in cars.values() {
        let player = Profile {
            equipment: build.equipment.clone(),
            stock_exceed: build.stock_exceed,
            ..Default::default()
        };
        // Early garages also held paint and tire marks. Accept those fields
        // until the selected car is saved, then keep them on the rider.
        let mut personal = driver(&player)?.equipment;
        personal.color_id = None;
        personal.skid_mark_id = None;
        personal.kart_item_id = None;
        if personal != RaceEquipmentSelection::default()
            || (Build::extract(&player)?.is_none()
                && build.equipment.color_id.is_none()
                && build.equipment.skid_mark_id.is_none())
        {
            return Err(documents::invalid("garage"));
        }
    }
    Ok((Some(bytes), cars))
}

pub(crate) fn cars(profile: &Path) -> std::result::Result<Cars, String> {
    read(&location(profile))
        .map(|(_, cars)| cars)
        .map_err(|e| format!("{}: {}", location(profile).display(), e.message))
}

// Race selectors have already been resolved to a canonical model by the catalog.
// Share codes are self-contained and must never consult a local garage.
pub(crate) fn race_player(
    profile: &Profile,
    path: Option<&Path>,
    catalog: &Catalog,
    id: &str,
    explicit: bool,
) -> std::result::Result<Profile, String> {
    let Some(path) = path else {
        return Ok(profile.clone());
    };
    let mut garage = Snapshot::open(path).map_err(|e| e.message)?;
    let mut player = profile.clone();
    garage.bind(&mut player, catalog).map_err(|e| e.message)?;
    garage.bind_target(catalog, id).map_err(|e| e.message)?;
    if !explicit && player.kart.is_none() && !garage.entries.contains_key(id) {
        return Ok(player);
    }
    garage.target(&player, id).map_err(|e| e.message)
}

fn select_vehicle(
    profile: &Profile,
    garage: Option<&Snapshot>,
    id: Option<String>,
    row: Option<u16>,
) -> Result<Profile> {
    let mut selected = driver(profile)?;
    selected.kart = id;
    selected.equipment.kart_item_id = row;
    if let Some(build) = garage.and_then(|g| g.entries.get(&key(&selected))) {
        let mut vehicle = build.equipment.clone();
        // A parked car never changes the rider's paint or tire marks.
        vehicle.color_id = None;
        vehicle.skid_mark_id = None;
        selected.equipment = selected.equipment.overlay(vehicle);
        selected.stock_exceed = build.stock_exceed;
        selected.equipment.kart_item_id = row.or(selected.equipment.kart_item_id);
    }
    Ok(selected)
}

// Older partial profiles may select by catalog row alone or inherit the
// config's model. Keep those namespaces distinct from model names.
fn key(player: &Profile) -> String {
    player.kart.clone().unwrap_or_else(|| {
        player
            .equipment
            .kart_item_id
            .map_or_else(|| "@default".into(), |id| format!("@row:{id}"))
    })
}

fn driver(player: &Profile) -> Result<Profile> {
    let mut base = player.clone();
    base.equipment = stock_vehicle(player.equipment.clone()).map_err(Failure::legacy)?;
    if player.kart.is_none() {
        base.equipment.kart_item_id = player.equipment.kart_item_id;
    }
    base.stock_exceed = false;
    Ok(base)
}

fn revision(profile: &[u8], garage: Option<&[u8]>) -> String {
    match garage {
        None => super::revision(profile),
        Some(bytes) => super::revision(&[profile, b"\0garage\0", bytes].concat()),
    }
}

// Resolve the selector without a fuzzy search. An unbound profile must never
// acquire the parked car's identity just because it is the config default.
pub(crate) fn model(catalog: &crate::Catalog, profile: &Profile) -> Option<String> {
    use crate::{AssetKind::Kart, EquipmentItem};
    match &profile.kart {
        Some(name) => catalog.resolve(Kart, name).ok(),
        None => catalog
            .resolve_item(Kart, &EquipmentItem::Id(profile.equipment.kart_item_id?))
            .ok(),
    }
}

#[derive(Default)]
pub(crate) struct Snapshot {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
    entries: Cars,
    pub(in crate::machine) bindings: BTreeMap<String, String>,
    renamed: bool,
}

impl Snapshot {
    pub(crate) fn open(profile: &Path) -> Result<Self> {
        let path = location(profile);
        let (bytes, entries) = read(&path)?;
        Ok(Self {
            path,
            bytes,
            entries,
            ..Default::default()
        })
    }

    pub(crate) fn revision(&self, profile: &[u8]) -> String {
        revision(profile, self.bytes.as_deref())
    }

    pub(crate) fn resolve(&self, mut profile: Profile) -> Result<Profile> {
        if let Some(build) = self.entries.get(&key(&profile)) {
            profile = driver(&profile)?;
            let mut vehicle = build.equipment.clone();
            if profile.equipment.color_id.is_some() {
                vehicle.color_id = None;
            }
            if profile.equipment.skid_mark_id.is_some() {
                vehicle.skid_mark_id = None;
            }
            profile.equipment = profile.equipment.overlay(vehicle);
            profile.stock_exceed = build.stock_exceed;
        }
        Ok(profile)
    }

    // Change the selected ID before applying any explicit edits, so omitted
    // slots come from the destination car and never from the outgoing one.
    pub(crate) fn select(
        &self,
        profile: &Profile,
        id: Option<String>,
        row: Option<u16>,
    ) -> Result<Profile> {
        select_vehicle(profile, Some(self), id, row)
    }

    pub(crate) fn target(&self, profile: &Profile, id: &str) -> Result<Profile> {
        if profile.kart.as_deref() == Some(id) {
            Ok(profile.clone())
        } else {
            self.select(profile, Some(id.to_owned()), None)
        }
    }

    // Record catalog-proven identities so offline patch replay performs the
    // same migration. Never merge different builds by overwriting one.
    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        if from == to {
            return Ok(());
        }
        if let Some(build) = self.entries.remove(from) {
            if self
                .entries
                .get(to)
                .is_some_and(|existing| existing != &build)
            {
                return Err(Failure::usage(
                    "Conflicting garage builds for the same kart",
                ));
            }
            self.entries.insert(to.to_owned(), build);
            self.renamed = true;
        }
        self.bindings.insert(from.to_owned(), to.to_owned());
        Ok(())
    }

    fn bind_player(&mut self, profile: &mut Profile, id: String) -> Result<()> {
        let old = key(profile);
        let build = Build::extract(profile)?;
        self.rename(&old, &id)?;
        if let (Some(existing), Some(inline)) = (self.entries.get(&id), build) {
            let mut vehicle = existing.clone();
            vehicle.equipment.color_id = None;
            vehicle.equipment.skid_mark_id = None;
            if inline != vehicle {
                return Err(Failure::usage(
                    "Conflicting garage builds for the same kart",
                ));
            }
        }
        profile.kart = Some(id);
        *profile = self.resolve(profile.clone())?;
        Ok(())
    }

    pub(in crate::machine) fn bind(
        &mut self,
        profile: &mut Profile,
        catalog: &Catalog,
    ) -> Result<()> {
        if let Some(id) = model(catalog, profile) {
            self.bind_target(catalog, &id)?;
            self.bind_player(profile, id)?;
        }
        Ok(())
    }

    pub(in crate::machine) fn bind_target(&mut self, catalog: &Catalog, id: &str) -> Result<()> {
        let mut aliases = Vec::new();
        for name in self.entries.keys() {
            if name == id || name == "@default" {
                continue;
            }
            let resolved =
                if let Some(row) = name.strip_prefix("@row:").and_then(|r| r.parse().ok()) {
                    catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(row))
                } else {
                    catalog.resolve(AssetKind::Kart, name)
                };
            if resolved.as_deref() == Ok(id) {
                aliases.push(name.clone());
            }
        }
        for alias in aliases {
            self.rename(&alias, id)?;
        }
        Ok(())
    }

    // Offline raw selectors can still match an ID case-insensitively.
    // Display names and row-only keys require a catalog or a generated binding.
    pub(in crate::machine) fn match_id(&mut self, player: &mut Profile, id: &str) -> Result<()> {
        if id.starts_with('@') {
            return Ok(());
        }
        let names = self
            .entries
            .keys()
            .filter(|k| k.eq_ignore_ascii_case(id) && k.as_str() != id)
            .cloned()
            .collect::<Vec<_>>();
        for name in names {
            self.rename(&name, id)?;
        }
        if player
            .kart
            .as_ref()
            .is_some_and(|old| old.eq_ignore_ascii_case(id))
        {
            self.bind_player(player, id.to_owned())?;
        }
        Ok(())
    }

    pub(in crate::machine) fn replay_bindings(
        &mut self,
        player: &mut Profile,
        target: Option<&str>,
        bindings: &BTreeMap<String, String>,
    ) -> Result<()> {
        if bindings.is_empty() {
            if let Some(id) = target {
                self.match_id(player, id)?;
            }
            return Ok(());
        }
        let current = key(player);
        let selected = bindings
            .get(&current)
            .map(String::as_str)
            .unwrap_or(&current);
        for (from, to) in bindings {
            if from == "@default"
                || to.is_empty()
                || to.starts_with('@')
                || bindings.contains_key(to)
                || (to != selected && Some(to.as_str()) != target)
            {
                return Err(documents::invalid("--input"));
            }
            if from != &current {
                if !self.entries.contains_key(from) {
                    return Err(super::conflict());
                }
                self.rename(from, to)?;
            }
        }
        if let Some(id) = bindings.get(&current) {
            self.bind_player(player, id.clone())?;
        } else if bindings.values().any(|v| v == &current) {
            *player = self.resolve(player.clone())?;
        }
        Ok(())
    }

    pub(in crate::machine) fn save(
        self,
        path: &Path,
        before: Option<Vec<u8>>,
        player: &Profile,
        changes: Vec<Value>,
        dry_run: bool,
    ) -> Result<Value> {
        let mut entries = self.entries.clone();
        let raw = before
            .as_deref()
            .map(|b| documents::profile(b, super::PROFILE))
            .transpose()?;
        // A legacy build is imported exactly once, on the first successful save.
        if let Some(old) = &raw {
            let old_key = key(old);
            let id = self.bindings.get(&old_key).unwrap_or(&old_key);
            if let Some(build) = entries.remove(&old_key).or(Build::extract(old)?) {
                entries.entry(id.clone()).or_insert(build);
            }
        }
        let id = key(player);
        let mut clean = driver(player)?;
        if let Some(build) = Build::extract(player)? {
            entries.insert(id, build);
        } else {
            entries.remove(&id);
            // A stock car has no garage entry. Its row still disambiguates the model.
            clean.equipment.kart_item_id = player.equipment.kart_item_id;
        }
        let after = match &before {
            Some(bytes) if raw.as_ref() == Some(&clean) => bytes.clone(),
            _ => clean.bytes(),
        };
        let changed = self.renamed || entries != self.entries;
        let garage = if changed {
            Some(serde_json::to_vec(&entries).map_err(|_| documents::invalid("garage"))?)
        } else {
            self.bytes.clone()
        };
        if garage.as_ref().is_some_and(|b| b.len() > super::LIMIT) {
            return Err(documents::invalid("garage"));
        }
        let rev = before.as_deref().map(|b| self.revision(b));
        let next = revision(&after, garage.as_deref());
        let mut report = FileChange {
            path,
            field: super::PROFILE,
            before,
            after,
            changes,
        }
        .commit(dry_run, || {
            // The profile lock also serializes garage-only edits. Check the
            // sidecar revision again after acquiring it.
            if read(&self.path)?.0 != self.bytes {
                return Err(super::conflict());
            }
            if changed {
                FileChange {
                    path: &self.path,
                    field: "garage",
                    before: self.bytes,
                    after: garage.unwrap(),
                    changes: vec![],
                }
                .finish(false)?;
            }
            Ok(())
        })?;
        report["revision"] = json!(rev);
        report["resultRevision"] = json!(next);
        if changed {
            report["changed"] = json!(true);
            report["committed"] = json!(!dry_run);
        }
        Ok(report)
    }
}

pub(crate) fn create(path: &Path, profile: &Profile, dry_run: bool) -> Result<Value> {
    let path = std::path::absolute(path).map_err(super::io_error(super::PROFILE))?;
    if check(&path, super::PROFILE, true)?.is_some() {
        return Err(super::io_error(super::PROFILE)(
            std::io::ErrorKind::AlreadyExists.into(),
        ));
    }
    let garage = Snapshot::open(&path)?;
    let resolved = if Build::extract(profile)?.is_some() {
        profile.clone()
    } else {
        garage.resolve(profile.clone())?
    };
    garage.save(
        &path,
        None,
        &resolved,
        vec![json!({"path":"","before":null,"after":resolved})],
        dry_run,
    )
}

pub(crate) fn init(path: &Path, profile: &Profile) -> std::result::Result<(), String> {
    create(path, profile, false).map(|_| ()).map_err(|e| {
        if e.code == "already_exists" {
            "profile already exists (use profile edit or choose a new path)".into()
        } else {
            format!("{}: {}", path.display(), e.message)
        }
    })
}

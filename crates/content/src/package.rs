mod scene;
use super::*;
pub use scene::*;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub length: u64,
    pub sha256: [u8; 32],
}
type Inventory = BTreeMap<String, FileRow>;
#[derive(Debug)]
pub struct Validation {
    pub report: Report,
    pub files: Inventory,
}
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema: &'static str,
    pub operation: &'static str,
    pub id: String,
    pub version: String,
    pub package_sha256: String,
    pub manifest_sha256: Option<String>,
    pub files: usize,
    pub packlets: usize,
    pub tracks: usize,
    pub karts: usize,
    pub characters: usize,
}
impl Validation {
    pub fn verify(&self, expected: &str) -> Result<()> {
        check(
            self.report.package_sha256 == expected,
            "digest_mismatch",
            "Package SHA-256 mismatch",
        )
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct Catalog {
    pub(crate) root: String,
    pub tracks: BTreeMap<String, Track>,
    pub karts: BTreeMap<String, Kart>,
    pub characters: BTreeMap<String, Character>,
}
pub struct Collection {
    generation: Arc<()>,
    source: Source,
    package: Package,
    catalog: Catalog,
    descriptors: Inventory,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Selection<'a> {
    pub ids: [&'a str; 3],
    pub track: &'a Track,
    pub kart: &'a Kart,
    pub character: &'a Character,
}
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Track,
    Kart,
    Character,
}
#[derive(serde::Serialize, Debug)]
pub struct Entry<'a> {
    pub id: &'a str,
    pub name: &'a str,
}
impl Catalog {
    pub fn list(&self, kind: Kind, locale: &str) -> Vec<Entry<'_>> {
        fn entry<'a>(id: &'a str, n: &'a BTreeMap<String, String>, locale: &str) -> Entry<'a> {
            Entry {
                id,
                name: n
                    .get(locale)
                    .or_else(|| n.get(locale.split('-').next().unwrap()))
                    .unwrap_or(&n["en"]),
            }
        }
        match kind {
            Kind::Track => self
                .tracks
                .iter()
                .map(|(k, x)| entry(k, &x.name, locale))
                .collect(),
            Kind::Kart => self
                .karts
                .iter()
                .map(|(k, x)| entry(k, &x.name, locale))
                .collect(),
            Kind::Character => self
                .characters
                .iter()
                .map(|(k, x)| entry(k, &x.name, locale))
                .collect(),
        }
    }
    pub fn select(
        &self,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
    ) -> Result<Selection<'_>> {
        fn pick<'a, T>(
            items: &'a BTreeMap<String, T>,
            id: Option<&str>,
            kind: &str,
        ) -> Result<(&'a str, &'a T)> {
            let mut matches = items.iter().filter(|(k, _)| {
                id.is_none_or(|x| {
                    x == k.as_str() || k.split_once('/').is_some_and(|(_, short)| short == x)
                })
            });
            let (key, value) = matches.next().ok_or_else(|| {
                err("missing_asset", format!("Unknown or absent {kind}")).at(&format!("--{kind}"))
            })?;
            if id.is_some() {
                let choices = std::iter::once(key.as_str())
                    .chain(matches.map(|(k, _)| k.as_str()))
                    .collect::<Vec<_>>();
                if choices.len() > 1 {
                    return Err(err(
                        "duplicate_id",
                        format!("Ambiguous {kind}, choose {}", choices.join(", ")),
                    )
                    .at(&format!("--{kind}")));
                }
            }
            Ok((key, value))
        }
        let (t, track) = pick(&self.tracks, track, "track")?;
        let (k, kart) = pick(&self.karts, kart, "kart")?;
        let (c, character) = pick(&self.characters, character, "character")?;
        Ok(Selection {
            ids: [t, k, c],
            track,
            kart,
            character,
        })
    }
    pub(crate) fn prefix(&self, key: &str) -> String {
        let owner = key.split_once('/').unwrap().0;
        if owner == self.root {
            String::new()
        } else {
            format!("deps/{owner}/")
        }
    }
}
struct Reader<'a> {
    source: &'a Source,
    files: Inventory,
}
impl Reader<'_> {
    fn bytes(&mut self, path: &str, max: u64) -> Result<Vec<u8>> {
        let bytes = self.source.read(path, max)?;
        let row = FileRow {
            length: bytes.len() as u64,
            sha256: Sha256::digest(&bytes).into(),
        };
        if let Some(prev) = self.files.insert(path.to_owned(), row.clone()) {
            check(prev == row, "stale_revision", "Repeated reference changed")?
        }
        Ok(bytes)
    }
    fn doc<T: DeserializeOwned>(&mut self, path: &str, role: &str) -> Result<T> {
        let bytes = self.bytes(path, if role == "route" { 16 * MIB } else { MIB })?;
        document::parse(&bytes, role).map_err(|e| e.at(path))
    }
    fn model(&mut self, path: &str, collision: bool) -> Result<course::CollisionFaces> {
        glb::validate(&self.bytes(path, 256 * MIB)?, collision).map_err(|e| e.at(path))
    }
    fn optional(&mut self, dir: &str, name: &Option<String>, role: &str) -> Result<()> {
        if let Some(name) = name {
            let path = format!("{dir}/{name}");
            let bytes = self.bytes(&path, 64 * MIB)?;
            match role {
                "preview" | "minimap" => media::png(
                    &bytes,
                    if role == "preview" { 1024 } else { 2048 },
                    role == "minimap",
                    256 * MIB,
                )
                .map(|_| ()),
                _ => media::wav(&bytes, role == "engineSound").map(|_| ()),
            }
            .map_err(|e| e.at(&path))?
        }
        Ok(())
    }
}
impl LooseSource {
    pub fn discover(self) -> Result<Collection> {
        Source::Loose(self).discover()
    }
}
impl PackedSource {
    pub fn discover(self) -> Result<Collection> {
        Source::Packed(Box::new(self)).discover()
    }
}
enum Source {
    Loose(LooseSource),
    Packed(Box<PackedSource>),
}
impl Source {
    fn paths(&self) -> Box<dyn Iterator<Item = &String> + '_> {
        match self {
            Self::Loose(s) => Box::new(s.paths()),
            Self::Packed(s) => Box::new(s.index.files.iter().map(|r| &r.path)),
        }
    }

    fn read(&self, path: &str, max: u64) -> Result<Vec<u8>> {
        match self {
            Self::Loose(s) => s.read(path, max),
            Self::Packed(s) => s.read(path, max),
        }
    }
    fn discover(self) -> Result<Collection> {
        let mut r = Reader {
            source: &self,
            files: Inventory::new(),
        };
        let p: Package = r.doc("meta/package.json", "package")?;
        let mut packages = BTreeMap::new();
        for (i, dep) in p.dependencies.iter().enumerate() {
            let prefix = format!("deps/{}/", dep.id);
            let path = format!("{prefix}meta/package.json");
            check(dep.id != p.id, "dependency_mismatch", "Self dependency")
                .map_err(|e| e.at(&format!("meta/package.json#/dependencies/{i}/id")))?;
            let leaf: Package = r.doc(&path, "package")?;
            for (ok, field) in [
                (leaf.id == dep.id, "id"),
                (leaf.version == dep.version, "version"),
                (leaf.dependencies.is_empty(), "dependencies"),
            ] {
                check(
                    ok,
                    "dependency_mismatch",
                    "Expected exact leaf ID, version and no nested dependencies",
                )
                .map_err(|e| e.at(&format!("{path}#/{field}")))?;
            }
            packages.insert(prefix, leaf);
        }
        for path in self.paths().filter(|s| s.starts_with("deps/")) {
            let owner = path.split('/').nth(1).unwrap();
            check(
                packages.contains_key(&format!("deps/{owner}/"))
                    && !path.starts_with(&format!("deps/{owner}/deps/")),
                "dependency_mismatch",
                "Undeclared or nested mount",
            )
            .map_err(|e| e.at(path))?;
        }
        let mut catalog = Catalog {
            root: p.id.clone(),
            tracks: BTreeMap::new(),
            karts: BTreeMap::new(),
            characters: BTreeMap::new(),
        };
        for (prefix, p) in
            std::iter::once(("", &p)).chain(packages.iter().map(|(k, v)| (k.as_str(), v)))
        {
            check(
                !(p.tracks.is_empty() && p.karts.is_empty() && p.characters.is_empty()),
                DOC,
                "Empty package",
            )
            .map_err(|e| e.at(&format!("{prefix}meta/package.json")))?;
            macro_rules! load {
                ($ids:ident,$role:literal,$ty:ty,$refs:expr) => {
                    let mut ids = p.$ids.iter().collect::<Vec<_>>();
                    ids.sort();
                    for id in ids {
                        let dir = format!("{prefix}{}/{id}", stringify!($ids));
                        let path = format!("{dir}/{}.json", $role);
                        let x: $ty = r.doc(&path, $role)?;
                        check(&x.id == id, DOC, "Descriptor ID mismatch")
                            .map_err(|e| e.at(&format!("{path}#/id")))?;
                        let refs = ($refs)(&x).map_err(|e| e.at(&path))?;
                        for name in refs.into_iter().flatten() {
                            document::path(&format!("{dir}/{name}")).map_err(|e| e.at(&path))?
                        }
                        catalog.$ids.insert(format!("{}/{id}", p.id), x);
                    }
                };
            }
            load!(characters, "character", Character, |x: &Character| {
                Ok::<_, Error>([Some(x.model.clone())])
            });
            load!(karts, "kart", Kart, |x: &Kart| {
                check(
                    x.physics != x.attachments,
                    DOC,
                    "Shared physics and attachments path",
                )?;
                Ok::<_, Error>([
                    Some(x.model.clone()),
                    Some(x.physics.clone()),
                    Some(x.attachments.clone()),
                    x.engine_sound.clone(),
                ])
            });
            load!(tracks, "track", Track, |x: &Track| {
                check(
                    x.scene != x.collision,
                    DOC,
                    "Shared collision and scene path",
                )?;
                Ok::<_, Error>([
                    Some(x.scene.clone()),
                    Some(x.collision.clone()),
                    Some(x.route.clone()),
                    x.preview.clone(),
                    x.minimap.clone(),
                    x.music.clone(),
                ])
            });
        }
        let descriptors = r.files;
        Ok(Collection {
            generation: Arc::new(()),
            source: self,
            package: p,
            catalog,
            descriptors,
        })
    }
}
impl Collection {
    pub fn read(&self, path: &str, max: u64) -> Result<Vec<u8>> {
        self.source.read(path, max)
    }
    pub fn unchanged(&self) -> Result<()> {
        match &self.source {
            Source::Loose(s) => s.unchanged(),
            Source::Packed(s) => s.disk.unchanged(),
        }
    }
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }
    pub fn package(&self) -> &Package {
        &self.package
    }
    pub fn validate(&self) -> Result<Validation> {
        let mut r = Reader {
            source: &self.source,
            files: self.descriptors.clone(),
        };
        for (key, c) in &self.catalog.characters {
            r.model(
                &format!(
                    "{}characters/{}/{}",
                    self.catalog.prefix(key),
                    c.id,
                    c.model
                ),
                false,
            )?;
        }
        for (key, k) in &self.catalog.karts {
            let dir = format!("{}karts/{}", self.catalog.prefix(key), k.id);
            r.vehicle(&dir, k)?;
            r.anchors(&dir, k)?;
            r.model(&format!("{dir}/{}", k.model), false)?;
            r.optional(&dir, &k.engine_sound, "engineSound")?;
        }
        for (key, t) in &self.catalog.tracks {
            let dir = format!("{}tracks/{}", self.catalog.prefix(key), t.id);
            r.course(&dir, t, t.laps.into())?;
            r.model(&format!("{dir}/{}", t.scene), false)?;
            r.optional(&dir, &t.preview, "preview")?;
            r.optional(&dir, &t.minimap, "minimap")?;
            r.optional(&dir, &t.music, "music")?;
        }
        let (manifest_sha256, packlets) = match &self.source {
            Source::Loose(s) => {
                if let Some(extra) = s.paths().find(|p| !r.files.contains_key(*p)) {
                    return Err(err(DOC, "Undeclared file").at(extra));
                }
                (None, 0)
            }
            Source::Packed(s) => s.verify_plan(&self.catalog, &r.files)?,
        };
        self.unchanged()?;
        self.verify_dependencies(Some(&r.files))?;
        let digest = package_digest(&r.files, "");
        Ok(Validation {
            report: Report {
                schema: "openkart.content-report/1",
                operation: if manifest_sha256.is_some() {
                    "verify"
                } else {
                    "validate"
                },
                id: self.package.id.clone(),
                version: self.package.version.clone(),
                package_sha256: digest,
                manifest_sha256,
                files: r.files.len(),
                packlets,
                tracks: self.catalog.tracks.len(),
                karts: self.catalog.karts.len(),
                characters: self.catalog.characters.len(),
            },
            files: r.files,
        })
    }
}

fn package_digest(files: &Inventory, prefix: &str) -> String {
    let rows = files.iter().filter_map(|(name, row)| {
        name.strip_prefix(prefix)
            .filter(|p| !p.starts_with("deps/"))
            .map(|path| (path, row))
    });
    let mut h = Sha256::new();
    h.update(b"openkart.package/1\0");
    h.update((rows.clone().count() as u32).to_le_bytes());
    for (path, row) in rows {
        h.update((path.len() as u32).to_le_bytes());
        h.update(path);
        h.update(row.length.to_le_bytes());
        h.update(row.sha256);
    }
    format!("{:x}", h.finalize())
}

pub struct RaceInputs {
    generation: Arc<()>,
    selected: [String; 3],
    files: Inventory,
    pub package_pins: Vec<Dependency>,
    pub ids: [String; 3],
    pub laps: u32,
    pub course: CourseData,
    pub vehicle: VehicleData,
}

impl Reader<'_> {
    fn anchors(&mut self, dir: &str, k: &Kart) -> Result<Attachments> {
        let attachments = format!("{dir}/{}", k.attachments);
        let a: Attachments = self.doc(&attachments, "attachments")?;
        check(
            a.wheels
                .iter()
                .chain(&a.exhausts)
                .chain([&a.seat])
                .flatten()
                .all(|n| n.abs() <= 8.),
            "invalid_vehicle",
            "Attachment outside ±8 m",
        )
        .map_err(|e| e.at(&attachments))?;
        for (i, w) in a.wheels.iter().enumerate() {
            check(
                w[0] * if i % 2 == 0 { -1. } else { 1. } > 0.
                    && w[2] * if i < 2 { 1. } else { -1. } > 0.,
                "invalid_vehicle",
                "Wrong wheel quadrant",
            )
            .map_err(|e| e.at(&format!("{attachments}#/wheels/{i}")))?;
        }
        Ok(a)
    }
    fn vehicle(&mut self, dir: &str, k: &Kart) -> Result<VehicleData> {
        let path = format!("{dir}/{}", k.physics);
        VehicleData::standard(self.doc(&path, "physics")?).map_err(|e| e.at(&path))
    }
    fn course(&mut self, dir: &str, t: &Track, laps: u32) -> Result<CourseData> {
        let faces = self.model(&format!("{dir}/{}", t.collision), true)?;
        let path = format!("{dir}/{}", t.route);
        course::compile(self.doc(&path, "route")?, faces, laps).map_err(|e| e.at(&path))
    }
}

impl Collection {
    pub fn open(root: impl AsRef<std::path::Path>) -> Result<Self> {
        let (disk, packed) = LooseSource::detect(root.as_ref())?;
        if packed {
            PackedSource::from_disk(disk, None)?.discover()
        } else {
            disk.discover()
        }
    }
    // Discovery only reads descriptors. A race also pins all leaf files,
    // using the authenticated logical index for packed sources.
    fn verify_dependencies(&self, validated: Option<&Inventory>) -> Result<()> {
        if self.package.dependencies.is_empty() {
            return Ok(());
        }
        let mut inventory = Inventory::new();
        let files = if let Some(files) = validated {
            files
        } else {
            match &self.source {
                Source::Loose(s) => {
                    for path in s.paths().filter(|p| p.starts_with("deps/")) {
                        inventory.insert(path.clone(), s.hash(path)?);
                    }
                }
                Source::Packed(s) => {
                    for row in s.index.files.iter().filter(|r| r.path.starts_with("deps/")) {
                        inventory.insert(row.path.clone(), row.file_row()?);
                    }
                }
            }
            &inventory
        };
        for (i, dep) in self.package.dependencies.iter().enumerate() {
            check(
                package_digest(files, &format!("deps/{}/", dep.id)) == dep.sha256,
                "dependency_mismatch",
                "Dependency SHA-256 mismatch",
            )
            .map_err(|e| e.at(&format!("meta/package.json#/dependencies/{i}/sha256")))?;
        }
        Ok(())
    }
    /// Freeze selected simulation inputs only. Presentation and inventory
    /// validation remain independent consumers of this collection.
    pub fn prepare(
        &self,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
    ) -> Result<RaceInputs> {
        let s = self.catalog.select(track, kart, character)?;
        let laps = laps.unwrap_or_else(|| s.track.laps.into());
        check((1..=99).contains(&laps), DOC, "Expected 1–99 laps")?;
        let mut r = Reader {
            source: &self.source,
            files: self.descriptors.clone(),
        };
        self.verify_dependencies(None)?;
        let vehicle = r.vehicle(
            &format!("{}karts/{}", self.catalog.prefix(s.ids[1]), s.kart.id),
            s.kart,
        )?;
        let course = r.course(
            &format!("{}tracks/{}", self.catalog.prefix(s.ids[0]), s.track.id),
            s.track,
            laps,
        )?;
        self.unchanged()?;
        Ok(RaceInputs {
            generation: self.generation.clone(),
            selected: s.ids.map(str::to_owned),
            files: r.files,
            ids: s.ids.map(str::to_owned),
            package_pins: self.package.dependencies.clone(),
            laps,
            course,
            vehicle,
        })
    }
}

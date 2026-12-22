use super::*;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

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
    pub tracks: BTreeMap<String, Track>,
    pub karts: BTreeMap<String, Kart>,
    pub characters: BTreeMap<String, Character>,
}
pub struct Collection {
    source: Source,
    package: Package,
    catalog: Catalog,
    descriptors: Inventory,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Selection<'a> {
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
        ) -> Result<&'a T> {
            items
                .iter()
                .find(|(k, _)| {
                    id.is_none_or(|x| {
                        x == k.as_str() || k.split_once('/').is_some_and(|(_, short)| short == x)
                    })
                })
                .map(|(_, v)| v)
                .ok_or_else(|| {
                    err(
                        "missing_asset",
                        format!("Unknown or absent {kind} {}", id.unwrap_or("")),
                    )
                })
        }
        Ok(Selection {
            track: pick(&self.tracks, track, "track")?,
            kart: pick(&self.karts, kart, "kart")?,
            character: pick(&self.characters, character, "character")?,
        })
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
    fn model(&mut self, path: &str, collision: bool) -> Result<Vec<course::Triangle>> {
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
                _ => media::wav(&bytes, role == "engineSound"),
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
        check(
            !(p.tracks.is_empty() && p.karts.is_empty() && p.characters.is_empty()),
            DOC,
            "Empty package",
        )
        .map_err(|e| e.at("meta/package.json"))?;
        check(
            p.dependencies.is_empty(),
            "unsupported_feature",
            "Dependencies require C4",
        )
        .map_err(|e| e.at("meta/package.json#/dependencies"))?;
        let mut catalog = Catalog {
            tracks: BTreeMap::new(),
            karts: BTreeMap::new(),
            characters: BTreeMap::new(),
        };
        macro_rules! load {
            ($ids:ident,$role:literal,$ty:ty,$refs:expr) => {
                let mut ids = p.$ids.iter().collect::<Vec<_>>();
                ids.sort();
                for id in ids {
                    let dir = format!("{}/{id}", stringify!($ids));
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
        let descriptors = r.files;
        Ok(Collection {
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
        for c in self.catalog.characters.values() {
            r.model(&format!("characters/{}/{}", c.id, c.model), false)?;
        }
        for k in self.catalog.karts.values() {
            let dir = format!("karts/{}", k.id);
            r.vehicle(k)?;
            let attachments = format!("{dir}/{}", k.attachments);
            let a: Attachments = r.doc(&attachments, "attachments")?;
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
            r.model(&format!("{dir}/{}", k.model), false)?;
            r.optional(&dir, &k.engine_sound, "engineSound")?;
        }
        for t in self.catalog.tracks.values() {
            let dir = format!("tracks/{}", t.id);
            r.course(t, t.laps.into())?;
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
        let mut h = Sha256::new();
        h.update(b"openkart.package/1\0");
        h.update((r.files.len() as u32).to_le_bytes());
        for (path, row) in &r.files {
            h.update((path.len() as u32).to_le_bytes());
            h.update(path);
            h.update(row.length.to_le_bytes());
            h.update(row.sha256);
        }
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
                package_sha256: format!("{:x}", h.finalize()),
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

pub struct RaceInputs {
    pub ids: [String; 3],
    pub laps: u32,
    pub course: CourseData,
    pub vehicle: VehicleData,
}

impl Reader<'_> {
    fn vehicle(&mut self, k: &Kart) -> Result<VehicleData> {
        let path = format!("karts/{}/{}", k.id, k.physics);
        VehicleData::standard(self.doc(&path, "physics")?).map_err(|e| e.at(&path))
    }
    fn course(&mut self, t: &Track, laps: u32) -> Result<CourseData> {
        let dir = format!("tracks/{}", t.id);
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
        let vehicle = r.vehicle(s.kart)?;
        let course = r.course(s.track, laps)?;
        self.unchanged()?;
        Ok(RaceInputs {
            ids: [&s.track.id, &s.kart.id, &s.character.id]
                .map(|id| format!("{}/{id}", self.package.id)),
            laps,
            course,
            vehicle,
        })
    }
}

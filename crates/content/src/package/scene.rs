use super::*;

/// Immutable CPU columns in scene node, primitive and triangle order.
/// Value equality ignores source handles. Use check_generation before joining.
#[derive(Debug, PartialEq)]
pub struct SceneData {
    generation: Arc<()>,
    pub ids: [String; 3],
    pub package_pins: Vec<Dependency>,
    /// Logical paths and exact digests for descriptors, simulation and presentation.
    pub files: BTreeMap<String, FileRow>,
    pub track: ModelData,
    pub kart: ModelData,
    pub character: ModelData,
    pub anchors: Attachments,
    pub preview: Option<Image>,
    pub minimap: Option<Image>,
    pub music: Option<Pcm>,
    pub engine_sound: Option<Pcm>,
}

impl SceneData {
    pub fn check_generation(&self, race: &RaceInputs) -> Result<()> {
        check(
            Arc::ptr_eq(&self.generation, &race.generation)
                && self.ids == race.selected
                && self.ids == race.ids
                && self.package_pins == race.package_pins,
            "stale_revision",
            "Scene and race belong to different selections or snapshots",
        )
    }

    /// Column-major kart-local transform. Multiply on the left by the committed body pose.
    pub fn rider_local(&self) -> [[f64; 4]; 4] {
        Self::seat_transform(self.anchors.seat)
    }
    pub fn seat_transform([x, y, z]: [f64; 3]) -> [[f64; 4]; 4] {
        [
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.],
            [x, y, z, 1.],
        ]
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct ModelData {
    pub nodes: Vec<MeshNode>,
    /// Original glTF image indices, local to this model.
    pub images: BTreeMap<usize, Image>,
}
#[derive(Debug, PartialEq)]
pub struct MeshNode {
    pub name: String,
    pub primitives: Vec<Primitive>,
}
#[derive(Debug, Default, PartialEq)]
pub struct Primitive {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uv: Option<Vec<[f32; 2]>>,
    pub indices: Vec<u32>,
    pub material: Material,
}
#[derive(Debug, PartialEq)]
pub struct Material {
    pub base_color: [f32; 4],
    pub image: Option<usize>,
    pub double_sided: bool,
}
impl Default for Material {
    fn default() -> Self {
        Self {
            base_color: [1.; 4],
            image: None,
            double_sided: false,
        }
    }
}
#[derive(Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Unpremultiplied sRGB RGBA8, top row first.
    pub rgba: Vec<u8>,
}
#[derive(Debug, PartialEq)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u8,
    pub samples: Vec<i16>,
}

impl Reader<'_> {
    fn visual(&mut self, path: String, budget: &mut glb::Budget) -> Result<ModelData> {
        glb::visual(&self.bytes(&path, 256 * MIB)?, budget).map_err(|e| e.at(&path))
    }
    fn media<T>(
        &mut self,
        dir: &str,
        name: &Option<String>,
        limit: u64,
        decode: impl FnOnce(&[u8]) -> Result<T>,
    ) -> Result<Option<T>> {
        name.as_ref()
            .map(|name| {
                let path = format!("{dir}/{name}");
                decode(&self.bytes(&path, limit)?).map_err(|e| e.at(&path))
            })
            .transpose()
    }
}

impl Collection {
    /// An isolated preview needs only the requested asset, even in a partial pack.
    pub fn model(&self, kind: Kind, id: &str) -> Result<ModelData> {
        let c = &self.catalog;
        check(
            qualified_id(id),
            "missing_asset",
            "Expected a qualified model ID",
        )?;
        let prefix = c.prefix(id);
        let path = match kind {
            Kind::Track => c
                .tracks
                .get(id)
                .map(|a| format!("{prefix}tracks/{}/{}", a.id, a.scene)),
            Kind::Kart => c
                .karts
                .get(id)
                .map(|a| format!("{prefix}karts/{}/{}", a.id, a.model)),
            Kind::Character => c
                .characters
                .get(id)
                .map(|a| format!("{prefix}characters/{}/{}", a.id, a.model)),
        }
        .ok_or_else(|| err("missing_asset", "Unknown qualified model ID"))?;
        self.verify_dependencies(None)?;
        let mut r = Reader {
            source: &self.source,
            files: self.descriptors.clone(),
        };
        let model = r.visual(path, &mut glb::Budget::default())?;
        self.unchanged()?;
        Ok(model)
    }
    /// Resolve the two meshes and their seat without requiring a track or its audio.
    pub fn driver_models(
        &self,
        kart: &str,
        character: &str,
    ) -> Result<(ModelData, ModelData, [f64; 3])> {
        let k = self
            .catalog
            .karts
            .get(kart)
            .ok_or_else(|| err("missing_asset", "Missing recorded kart model"))?;
        let dir = format!("{}karts/{}", self.catalog.prefix(kart), k.id);
        let mut r = Reader {
            source: &self.source,
            files: self.descriptors.clone(),
        };
        let seat = r.anchors(&dir, k)?.seat;
        Ok((
            self.model(Kind::Kart, kart)?,
            self.model(Kind::Character, character)?,
            seat,
        ))
    }

    /// Load only the authored engine loop for an admitted replay kart.
    pub fn replay_engine_sound(&self, kart: &str) -> Result<Option<Pcm>> {
        let k = self
            .catalog
            .karts
            .get(kart)
            .ok_or_else(|| err("missing_asset", "Missing recorded kart"))?;
        let dir = format!("{}karts/{}", self.catalog.prefix(kart), k.id);
        let mut r = Reader {
            source: &self.source,
            files: self.descriptors.clone(),
        };
        let engine = r.media(&dir, &k.engine_sound, 64 * MIB, |b| media::wav(b, true))?;
        self.unchanged()?;
        Ok(engine)
    }

    pub fn presentation(&self, race: &RaceInputs) -> Result<SceneData> {
        check(
            Arc::ptr_eq(&self.generation, &race.generation)
                && race.ids == race.selected
                && race.package_pins == self.package.dependencies,
            "stale_revision",
            "Race inputs do not match this snapshot",
        )?;
        let [t, k, c] = &race.ids;
        let s = self.catalog.select(Some(t), Some(k), Some(c))?;
        let track = format!("{}tracks/{}", self.catalog.prefix(t), s.track.id);
        let kart = format!("{}karts/{}", self.catalog.prefix(k), s.kart.id);
        let rider = format!("{}characters/{}", self.catalog.prefix(c), s.character.id);
        let mut r = Reader {
            source: &self.source,
            files: race.files.clone(),
        };
        let mut budget = glb::Budget::default();
        let scene = SceneData {
            generation: self.generation.clone(),
            ids: race.ids.clone(),
            package_pins: race.package_pins.clone(),
            track: r.visual(format!("{track}/{}", s.track.scene), &mut budget)?,
            kart: r.visual(format!("{kart}/{}", s.kart.model), &mut budget)?,
            character: r.visual(format!("{rider}/{}", s.character.model), &mut budget)?,
            anchors: r.anchors(&kart, s.kart)?,
            preview: r.media(&track, &s.track.preview, 32 * MIB, |b| {
                media::png(b, 1024, false, 256 * MIB)
            })?,
            minimap: r.media(&track, &s.track.minimap, 32 * MIB, |b| {
                media::png(b, 2048, true, 256 * MIB)
            })?,
            music: r.media(&track, &s.track.music, 64 * MIB, |b| media::wav(b, false))?,
            engine_sound: r.media(&kart, &s.kart.engine_sound, 64 * MIB, |b| {
                media::wav(b, true)
            })?,
            files: r.files,
        };
        self.unchanged()?;
        Ok(scene)
    }
}

//! Explicit CPU ownership: assets, simulation instances and view publication.
use super::*;

#[derive(Clone, Copy)]
pub struct RaceShadow {
    pub geometry: usize,
    pub draw: usize,
    pub node: usize,
    pub rect: [f64; 4],
    pub enabled: bool,
    pub lift: f32,
}

#[derive(Component, Default, Clone)]
pub struct SceneAssets {
    pub textures: Vec<std::sync::Arc<Texture>>,
    pub geometry_leases: Vec<std::sync::Arc<asset::GeometryPoolAsset>>,
    pub force_rgba: bool,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum ViewRole {
    #[default]
    World,
    Projection(u32),
    HudPortrait,
    HudScene,
    HudPortraitScene,
}
impl ViewRole {
    pub fn projection_parent(self) -> Option<u32> {
        if let Self::Projection(parent) = self {
            Some(parent)
        } else {
            None
        }
    }
    pub fn is_hud_scene(self) -> bool {
        matches!(self, Self::HudScene | Self::HudPortraitScene)
    }
    pub fn is_hud_portrait(self) -> bool {
        matches!(self, Self::HudPortrait | Self::HudPortraitScene)
    }
    pub fn as_hud_scene(self) -> Self {
        if self.is_hud_portrait() {
            Self::HudPortraitScene
        } else {
            Self::HudScene
        }
    }
    pub fn as_hud_portrait(self) -> Self {
        if self.is_hud_scene() {
            Self::HudPortraitScene
        } else {
            Self::HudPortrait
        }
    }
}
#[derive(Component, Default)]
pub struct SceneInstance {
    /// Render-only snapshot; it owns no simulation, actors or source clocks.
    pub role: ViewRole,
    pub(super) scratch: UpdateScratch,
    pub hud_markers: Vec<HudMarker>,
    pub race_outline_aa: bool,
    pub outline_settings: crate::presentation_state::OutlineSettings,
    pub presentation_materials: crate::presentation_materials::MaterialOverlays,
    pub race_fx: Option<crate::race_fx::Fx>,
    pub(crate) recorded_fx: Vec<crate::race_fx::RecordedFx>,
    pub race_pose_revision: u32,
    pub race_camera_frame: crate::race_camera_frame::Frame,
    pub race_paused: bool,
    pub(super) race_rider_time: Option<u32>,
    /// Archived display sampling seeks participant animation while live physics
    /// and consumable event readers remain paused in this preparation.
    pub race_sampled: bool,
    pub race_head_effect: bool,
    pub race_enabled: bool,
    pub depth16: bool,
    pub race_shadow: Option<RaceShadow>,
    pub preview_shadow: Option<(usize, usize, usize, [f64; 4], bool)>,
    pub p872_reflections: BTreeMap<usize, P872Reflection>,
    pub coating_clocks: std::collections::BTreeSet<u32>,
    pub dynamic_textures: BTreeMap<usize, u64>,
    pub texture_overrides: BTreeMap<usize, std::sync::Arc<Texture>>,
    pub camera_owner: Option<u32>,
    pub gpu_skin: bool,
    pub specialize_shaders: bool,
    pub specialize_fog: bool,
    pub actors: Vec<Entity>,
    pub participants: Option<participants_owner::Participants>,
    pub effects: Option<effects_owner::Effects>,
    pub owned_scenes: Vec<u32>,
    pub owned_effects: Vec<u32>,
    pub blur: Option<blur_owner::Blur>,
    pub drift_pbr: Option<std::sync::Arc<drift_pbr_owner::DriftPbrConfig>>,
    pub(super) events: Option<events_owner::Events>,
    pub(super) vehicle_fx: Option<vehicle_owner::Vehicles>,
    pub(super) attachments: std::sync::Arc<[attached_owner::Attachment]>,
    pub(super) flag: Option<flag_owner::Flag>,
    pub(super) magnet: Option<magnet_owner::Magnet>,
    pub(super) magnet_overlay: Option<magnet_owner::Overlay>,
    pub(super) preview_fx: Option<preview_fx_owner::PreviewFx>,
    pub follow: crate::actor_camera::Follow,
    pub race_camera: crate::race_camera::Camera,
    pub toon_texture: Option<usize>,
    pub geometries: Vec<Geometry>,
    pub materials: AssetColumns<Material>,
    pub sources: Vec<Source>,
    pub live_sources: std::collections::BTreeSet<usize>,
    pub controllers: Vec<Controller>,
    pub animations: Vec<Animation>,
    pub morphs: Vec<WorldMorph>,
    pub edges: Vec<WorldEdge>,
    pub draws: AssetColumns<Draw>,
    pub fog: [f64; 7],
    pub math_ports: u64,
}
/// Column-identity of geometry, palette and texture after a successful seal.
/// `None` means a writer stamp was exhausted, so that domain stays fully dirty.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContentStamp {
    pub geometry: Option<u64>,
    pub palette: Option<u64>,
    pub texture: u64,
}
impl ContentStamp {
    pub(crate) fn unchanged(self, next: Self) -> crate::gpu_publication::Domains {
        let mut domains = crate::gpu_publication::Domains::NONE;
        if self.geometry.is_some() && self.geometry == next.geometry {
            domains |= crate::gpu_publication::Domains::GEOMETRY;
        }
        if self.palette.is_some() && self.palette == next.palette {
            domains |= crate::gpu_publication::Domains::PALETTE;
        }
        if self.texture == next.texture {
            domains |= crate::gpu_publication::Domains::TEXTURE;
        }
        domains
    }
}
#[derive(Component, Default, Clone)]
pub struct ViewPacket {
    pub prepared_time: Option<f64>,
    pub resource_generation: u64,
    pub output_shape: crate::gpu_publication::OutputShape,
    pub viewport: [f64; 2],
    pub camera_world: [f64; 16],
    pub classic_keys: Vec<f64>,
    pub draw_world: AssetColumns<[f64; 16]>,
    pub draw_client: AssetColumns<[f64; 16]>,
    pub coating_world: AssetColumns<[f64; 16]>,
    pub public_draws: Vec<usize>,
    pub uniforms: AssetColumns<f32>,
    pub toon_tints: AssetColumns<[f32; 4]>,
    pub order: AssetColumns<usize>,
    pub keys: Vec<f32>,
    pub flips: AssetColumns<bool>,
    pub revision: u64,
    pub sealed: bool,
    pub(crate) sealed_content: Option<ContentStamp>,
    /// Domains whose sealed bytes matched the previous successful view.
    /// Transform, material and order stay out of this set: those outputs are
    /// rewritten every seal, and material has no per-write stamp.
    pub(crate) retained_domains: crate::gpu_publication::Domains,
}
/// Entity identity only. Payloads are separate components on this same Entity.
#[derive(Component)]
pub struct Model {
    pub session: u32,
}

#[derive(Clone, Copy)]
pub struct ModelRef<'a> {
    pub session: u32,
    pub assets: &'a SceneAssets,
    pub instance: &'a SceneInstance,
    pub view: &'a ViewPacket,
}
pub trait AssetAccess: std::ops::Deref<Target = SceneAssets> {}
impl<T: std::ops::Deref<Target = SceneAssets>> AssetAccess for T {}
/// A synchronous borrow, never a component or a second owner. The asset access
/// type distinguishes cold registration from read-only asset use in hot phases.
pub struct ModelParts<'a, A: AssetAccess> {
    pub session: u32,
    pub assets: A,
    pub instance: &'a mut SceneInstance,
    pub view: &'a mut ViewPacket,
}
pub type ModelMut<'a> = ModelParts<'a, &'a mut SceneAssets>;
pub type ModelFrame<'a> = ModelParts<'a, &'a SceneAssets>;
pub trait ModelRead {
    fn read(&self) -> ModelRef<'_>;
}
impl<T: ModelRead + ?Sized> ModelRead for &T {
    fn read(&self) -> ModelRef<'_> {
        (**self).read()
    }
}
impl<T: ModelRead + ?Sized> ModelRead for &mut T {
    fn read(&self) -> ModelRef<'_> {
        (**self).read()
    }
}
impl ModelRead for ModelRef<'_> {
    fn read(&self) -> ModelRef<'_> {
        *self
    }
}
impl<A: AssetAccess> ModelRead for ModelParts<'_, A> {
    fn read(&self) -> ModelRef<'_> {
        ModelRef {
            session: self.session,
            assets: &self.assets,
            instance: self.instance,
            view: self.view,
        }
    }
}
/// Mutable numerical and controller owners are intentionally absent here.
/// Extraction leases only these published output columns. GPU preparation uses
/// a short-lived owned packet containing this same restricted render borrow;
/// it never borrows the Main World or keeps mutable controller owners alive.
pub struct RenderScene<'a> {
    pub assets: &'a SceneAssets,
    pub instance: RenderInstance<'a>,
    pub view: &'a ViewPacket,
}
pub struct RenderInstance<'a> {
    pub depth16: bool,
    pub geometries: &'a [Geometry],
    pub materials: &'a [Material],
    pub draws: &'a [Draw],
    pub source_count: usize,
    pub gpu_skin: bool,
    pub specialize_shaders: bool,
    pub specialize_fog: bool,
    pub toon_texture: Option<usize>,
    pub dynamic_textures: &'a BTreeMap<usize, u64>,
    pub texture_overrides: &'a BTreeMap<usize, std::sync::Arc<Texture>>,
    pub blur: Option<&'a blur_owner::Blur>,
    pub drift_pbr: Option<&'a std::sync::Arc<drift_pbr_owner::DriftPbrConfig>>,
}
impl ModelRef<'_> {
    /// Complete output classes for the registered native producer. Callbacks
    /// still execute in their original order; this does not compare clocks or
    /// assume that equal inputs make a callback inert. Resource generation
    /// changes force every domain at the consumer, independently of this shape.
    pub(crate) fn native_output_shape(&self) -> crate::gpu_publication::OutputShape {
        let instance = &self.instance;
        let callback_geometry = instance
            .sources
            .iter()
            .filter_map(|source| source.bank.as_ref())
            .any(|bank| bank.owner.counts()[2] != 0);
        crate::gpu_publication::OutputShape {
            geometry: instance.geometries.iter().any(|g| g.dynamic)
                || !instance.actors.is_empty()
                || !instance.morphs.is_empty()
                || !instance.edges.is_empty()
                || callback_geometry
                || instance.race_fx.is_some()
                || instance.effects.is_some()
                || instance.events.is_some()
                || instance.vehicle_fx.is_some()
                || instance.preview_fx.is_some()
                || !instance.attachments.is_empty(),
            palette: instance.geometries.iter().any(|g| g.skin.is_some()),
            texture: !instance.dynamic_textures.is_empty()
                || !instance.texture_overrides.is_empty()
                || !instance.coating_clocks.is_empty()
                || instance
                    .materials
                    .iter()
                    .any(|material| material.coating.as_ref().is_some_and(|c| c[7] != 0.)),
        }
    }
    pub(crate) fn preparation_domains(&self) -> crate::gpu_publication::Domains {
        self.native_output_shape().covering(self.view.output_shape)
    }
}

impl<'a> ModelRef<'a> {
    #[cfg(test)]
    pub fn render_scene(&self) -> RenderScene<'a> {
        RenderScene::from(*self)
    }
}

impl<A: AssetAccess> ModelParts<'_, A> {
    pub(crate) fn native_output_shape(&self) -> crate::gpu_publication::OutputShape {
        self.read().native_output_shape()
    }
    pub(crate) fn preparation_domains(&self) -> crate::gpu_publication::Domains {
        self.read().preparation_domains()
    }
    #[cfg(test)]
    pub fn render_scene(&self) -> RenderScene<'_> {
        RenderScene::from(self.read())
    }
}
impl<'a> From<ModelRef<'a>> for RenderScene<'a> {
    fn from(model: ModelRef<'a>) -> Self {
        RenderScene {
            assets: model.assets,
            view: model.view,
            instance: RenderInstance {
                depth16: model.instance.depth16,
                geometries: &model.instance.geometries,
                materials: &model.instance.materials,
                draws: &model.instance.draws,
                source_count: model.instance.sources.len(),
                gpu_skin: model.instance.gpu_skin,
                specialize_shaders: model.instance.specialize_shaders,
                specialize_fog: model.instance.specialize_fog,
                toon_texture: model.instance.toon_texture,
                dynamic_textures: &model.instance.dynamic_textures,
                texture_overrides: &model.instance.texture_overrides,
                blur: model.instance.blur.as_ref(),
                drift_pbr: model.instance.drift_pbr.as_ref(),
            },
        }
    }
}
/// Immutable asset columns are shared by clone. The first instance write gets
/// its own allocation, so morph/skin/FX edits cannot change another instance.
#[derive(Clone, Debug)]
pub struct AssetColumns<T>(std::sync::Arc<Vec<T>>, Option<u64>);
static NEXT_COLUMN_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
#[allow(deprecated)] // fetch_update also supports the declared Rust 1.91 baseline.
fn next_column_revision(counter: &std::sync::atomic::AtomicU64) -> Option<u64> {
    // The exhausted value is permanent: never wrap into a stamp that another
    // live or retired column could have published. None keeps byte validation.
    counter
        .fetch_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |current| current.checked_add(1),
        )
        .ok()
}
impl<T> From<Vec<T>> for AssetColumns<T> {
    fn from(values: Vec<T>) -> Self {
        Self(
            std::sync::Arc::new(values),
            next_column_revision(&NEXT_COLUMN_REVISION),
        )
    }
}
impl<T> Default for AssetColumns<T> {
    fn default() -> Self {
        Vec::new().into()
    }
}
impl<T> AssetColumns<T> {
    pub fn identity(&self) -> usize {
        std::sync::Arc::as_ptr(&self.0) as usize
    }
    pub fn downgrade(&self) -> std::sync::Weak<Vec<T>> {
        std::sync::Arc::downgrade(&self.0)
    }
    /// Shared clones keep this exact publication until a mutable Vec borrow.
    /// The stamp is unrelated to allocation addresses, including COW detaches.
    pub(crate) fn revision(&self) -> Option<u64> {
        self.1
    }
}
impl<T> std::ops::Deref for AssetColumns<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<T: Clone> std::ops::DerefMut for AssetColumns<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // All mutable indexing, Vec methods and mutable iterators pass here.
        // A no-op mutable borrow is conservatively dirty; writes cannot escape
        // through a mutable reference retained across a later immutable borrow.
        self.1 = next_column_revision(&NEXT_COLUMN_REVISION);
        #[cfg(feature = "diagnostics")]
        let copied_elements = (std::sync::Arc::strong_count(&self.0) > 1).then_some(self.0.len());
        let values = std::sync::Arc::make_mut(&mut self.0);
        // A lone weak lease can move the Arc allocation without cloning any
        // elements. Count only a completed shared-owner Vec clone as COW, and
        // report elements rather than guessing bytes for arbitrary T.
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::column_borrow(copied_elements.is_some(), copied_elements.unwrap_or(0));
        values
    }
}

// Optimization note (column-write-revisions): the mutable-access stamp is a producer
// contract, not an assertion that bytes changed. Existing exact-byte fallback
// still removes equal writes after a changed stamp. Per-operation no-op-aware
// setters and material writer stamps remain NOT_MEASURED; preserve all
// callback, signed-zero, partial failure and ownership semantics before using
// them to omit original arithmetic or validation.
impl<'a, T> IntoIterator for &'a AssetColumns<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, T: Clone> IntoIterator for &'a mut AssetColumns<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<A: AssetAccess> ModelParts<'_, A> {
    pub fn texture(&self, index: usize) -> Option<&Texture> {
        self.instance
            .texture_overrides
            .get(&index)
            .map(|texture| texture.as_ref())
            .or_else(|| self.assets.textures.get(index).map(|asset| asset.as_ref()))
    }
    #[cfg(test)]
    pub fn texture_mut(&mut self, index: usize) -> Option<&mut Texture> {
        self.instance.texture_mut(&self.assets, index)
    }
}
impl SceneInstance {
    pub(crate) fn texture_mut(
        &mut self,
        assets: &SceneAssets,
        index: usize,
    ) -> Option<&mut Texture> {
        if !self.texture_overrides.contains_key(&index) {
            let source = assets.textures.get(index)?;
            self.texture_overrides
                .insert(index, std::sync::Arc::new(source.as_ref().clone()));
        }
        self.texture_overrides
            .get_mut(&index)
            .map(std::sync::Arc::make_mut)
    }
}
impl RenderScene<'_> {
    pub fn texture(&self, index: usize) -> Option<&Texture> {
        self.instance
            .texture_overrides
            .get(&index)
            .map(|texture| texture.as_ref())
            .or_else(|| self.assets.textures.get(index).map(|asset| asset.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[cfg(feature = "diagnostics")]
    #[test]
    fn diagnostic_column_borrows_count_real_element_clones_and_ignore_weak_detaches() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        #[derive(Debug)]
        struct Counted {
            value: u32,
            clones: Arc<AtomicUsize>,
        }
        impl Clone for Counted {
            fn clone(&self) -> Self {
                self.clones.fetch_add(1, Ordering::Relaxed);
                Self {
                    value: self.value,
                    clones: self.clones.clone(),
                }
            }
        }
        let clones = Arc::new(AtomicUsize::new(0));
        let mut owner: AssetColumns<_> = (0..3)
            .map(|value| Counted {
                value,
                clones: clones.clone(),
            })
            .collect::<Vec<_>>()
            .into();
        crate::diagnostics::enable(false);
        owner[0].value = 10;
        let read = || {
            serde_json::from_str::<serde_json::Value>(&crate::diagnostics::counters()).unwrap()
                ["columnBorrows"]
                .clone()
        };
        assert_eq!(read()["mutableBorrows"], 0);
        crate::diagnostics::enable(true);
        // One ordinary write, one actual COW, then another unique-owner write.
        owner[0].value = 11;
        let extracted = owner.clone();
        owner[1].value = 12;
        assert_eq!(extracted[1].value, 1);
        drop(extracted);
        owner[1].value = 13;
        // make_mut detaches a weak reference without cloning T's elements.
        let weak = owner.downgrade();
        owner[2].value = 14;
        assert!(weak.upgrade().is_none());
        assert_eq!(clones.load(Ordering::Relaxed), 3);
        let observed = read();
        assert_eq!(observed["mutableBorrows"], 4);
        assert_eq!(observed["cowClones"], 1);
        assert_eq!(observed["copiedElements"], 3);
        assert_eq!(owner[0].value, 11);
        assert_eq!(owner.iter().count(), 3);
        assert_eq!(read(), observed);
        crate::diagnostics::enable(false);
    }
    #[test]
    fn column_revisions_are_shared_by_reads_and_unique_for_all_mutable_borrows() {
        let source: AssetColumns<f32> = vec![-0., f32::from_bits(0x7fc00042)].into();
        let original = source.revision().unwrap();
        let mut first = source.clone();
        let mut second = source.clone();
        assert_eq!(first.revision(), Some(original));
        assert_eq!(second.revision(), Some(original));
        assert_eq!(first.len(), 2);
        assert_eq!(first.revision(), Some(original));
        first[0] = 0.;
        let first_write = first.revision().unwrap();
        assert_ne!(first_write, original);
        assert_eq!(source[0].to_bits(), (-0f32).to_bits());
        assert_eq!(second[1].to_bits(), 0x7fc00042);
        // A distinct clone can make the same mutation without reusing the
        // first clone's stamp; allocation identity is not its generation.
        second[0] = 0.;
        assert_ne!(second.revision(), Some(first_write));
        let allocation = first.identity();
        first[0] = 0.;
        assert_eq!(first.identity(), allocation);
        let same_bytes_write = first.revision().unwrap();
        assert_ne!(same_bytes_write, first_write);
        // Vec's mutable iterator reaches the exact same guarded write access.
        for value in &mut first {
            *value = f32::from_bits(value.to_bits());
        }
        assert_ne!(first.revision(), Some(same_bytes_write));
        assert_eq!(source.revision(), Some(original));
    }
    #[test]
    fn exhausted_column_revision_counter_is_permanently_unknown_without_wrap() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let counter = AtomicU64::new(u64::MAX - 1);
        assert_eq!(next_column_revision(&counter), Some(u64::MAX - 1));
        assert_eq!(next_column_revision(&counter), None);
        assert_eq!(next_column_revision(&counter), None);
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
    }
    #[test]
    fn released_extraction_lease_does_not_force_next_frame_cow() {
        let mut live: AssetColumns<f32> = vec![1., -0.].into();
        let identity = live.identity();
        let stamp = live.revision();
        {
            let extracted = live.clone();
            assert_eq!(extracted.identity(), identity);
            assert_eq!(extracted.revision(), stamp);
            assert_eq!(Arc::strong_count(&live.0), 2);
        }
        assert_eq!(Arc::strong_count(&live.0), 1);
        live[0] = 2.;
        assert_eq!(live.identity(), identity);
        assert_ne!(live.revision(), stamp);
        assert_eq!(live[1].to_bits(), (-0f32).to_bits());
    }
    #[test]
    fn shared_asset_columns_detach_only_the_writing_instance() {
        let asset: AssetColumns<f32> = vec![-0., 2., 3.].into();
        let mut first = asset.clone();
        let second = asset.clone();
        let original = asset.identity();
        assert_eq!(first.identity(), original);
        assert_eq!(second.identity(), original);
        first[1] = 7.;
        assert_ne!(first.identity(), original);
        assert_eq!(second.identity(), original);
        assert_eq!(asset[1], 2.);
        assert_eq!(second[0].to_bits(), (-0f32).to_bits());
        assert_eq!(first[1], 7.);
        let weak = asset.downgrade();
        drop(asset);
        assert!(weak.upgrade().is_some());
        drop(second);
        assert!(weak.upgrade().is_none());
    }
    #[test]
    fn texture_mutation_is_an_instance_override_and_render_uses_it() {
        let source = Arc::new(Texture {
            borrowed_target: None,
            layout: vec![0, 1, 1, 1],
            data: vec![1, 2, 3, 4],
        });
        let mut first = ModelParts {
            session: 1,
            assets: &mut SceneAssets::default(),
            instance: &mut SceneInstance::default(),
            view: &mut ViewPacket::default(),
        };
        let second = ModelParts {
            session: 1,
            assets: &mut SceneAssets::default(),
            instance: &mut SceneInstance::default(),
            view: &mut ViewPacket::default(),
        };
        first.assets.textures.push(source.clone());
        second.assets.textures.push(source.clone());
        first.texture_mut(0).unwrap().data[0] = 9;
        assert!(Arc::ptr_eq(
            &first.assets.textures[0],
            &second.assets.textures[0]
        ));
        assert_eq!(source.data[0], 1);
        assert_eq!(first.render_scene().texture(0).unwrap().data[0], 9);
        assert_eq!(second.render_scene().texture(0).unwrap().data[0], 1);
        assert!(first.texture_mut(1).is_none());
        assert_eq!(first.instance.texture_overrides.len(), 1);
    }
    #[test]
    fn render_scene_borrows_the_published_view_without_a_simulation_copy() {
        let model = ModelRef {
            session: 1,
            assets: &SceneAssets::default(),
            instance: &SceneInstance::default(),
            view: &ViewPacket::default(),
        };
        let render = model.render_scene();
        assert!(std::ptr::eq(render.view, model.view));
        assert!(std::ptr::eq(render.assets, model.assets));
        assert_eq!(render.instance.source_count, model.instance.sources.len());
        assert_eq!(
            render.instance.geometries.as_ptr(),
            model.instance.geometries.as_ptr()
        );
    }
    #[test]
    fn same_entity_bundle_has_one_authority_and_despawn_retires_only_its_leases() {
        let mut world = World::new();
        let source = Arc::new(Texture {
            borrowed_target: None,
            layout: vec![0, 1, 1, 1],
            data: vec![1, 2, 3, 4],
        });
        let retired = Arc::downgrade(&source);
        let mut assets = SceneAssets::default();
        assets.textures.push(source.clone());
        let first = world
            .spawn((
                Model { session: 1 },
                assets,
                SceneInstance::default(),
                ViewPacket::default(),
            ))
            .id();
        let mut assets = SceneAssets::default();
        assets.textures.push(source.clone());
        let second = world
            .spawn((
                Model { session: 2 },
                assets,
                SceneInstance::default(),
                ViewPacket::default(),
            ))
            .id();
        drop(source);
        world
            .query::<(&Model, &mut SceneInstance, &mut ViewPacket)>()
            .get_mut(&mut world, first)
            .map(|(_, mut instance, mut packet)| {
                instance.race_pose_revision = 17;
                packet.revision = 23;
            })
            .unwrap();
        assert_eq!(
            world
                .get::<SceneInstance>(first)
                .unwrap()
                .race_pose_revision,
            17
        );
        assert_eq!(world.get::<ViewPacket>(first).unwrap().revision, 23);
        assert_eq!(world.get::<ViewPacket>(second).unwrap().revision, 0);
        assert!(world.despawn(first));
        assert!(world.get::<Model>(first).is_none());
        assert!(world.get::<SceneAssets>(first).is_none());
        assert!(world.get::<SceneInstance>(first).is_none());
        assert!(world.get::<ViewPacket>(first).is_none());
        assert_eq!(
            world.get::<SceneAssets>(second).unwrap().textures[0].data[0],
            1
        );
        assert_eq!(retired.strong_count(), 1);
        assert!(world.despawn(second));
        assert!(retired.upgrade().is_none());
        let replacement = world.spawn_empty().id();
        assert_ne!(replacement, first);
        assert!(world.get_entity(first).is_err());
    }
}

#[derive(Default)]
pub struct P872Reflection {
    pub actor: usize,
    pub root: usize,
    pub position: [f64; 2],
    pub next: [f64; 2],
    pub tick: Option<f64>,
}

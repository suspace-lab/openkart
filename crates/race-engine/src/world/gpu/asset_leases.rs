//! Device-generation-local weak indexes for actual resident GPU asset leases.
//! Indexes do not own GPU resources; live views and their bindings own leases.
use super::bevy_assets::prepare_material;
use super::{
    mesh_allocator::retire_extracted, Image, PreparationContext, RetireOnDrop, RetirementQueue,
    Texture,
};
use bevy::{
    asset::AssetId,
    render::{
        render_asset::{ExtractedAssets, RenderAssets},
        render_resource::{BindGroup, RenderPipeline},
        texture::GpuImage,
    },
};
use std::{
    collections::BTreeMap,
    ops::Deref,
    sync::{Arc, OnceLock, Weak},
};

const MAX_ENTRIES: usize = 4096;

struct Index<K, V> {
    entries: BTreeMap<K, (Weak<V>, u64)>,
    hits: u64,
    created: u64,
}
impl<K, V> Default for Index<K, V> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            hits: 0,
            created: 0,
        }
    }
}
impl<K: Ord, V> Index<K, V> {
    fn get(&mut self, key: &K) -> Option<Arc<V>> {
        let value = self.entries.get_mut(key).and_then(|(weak, stamp)| {
            *stamp = self.hits + self.created + 1;
            weak.upgrade()
        });
        if value.is_some() {
            self.hits += 1;
        } else {
            self.entries.remove(key);
        }
        value
    }
    fn insert(&mut self, key: K, value: &Arc<V>) {
        self.created += 1;
        if self.entries.len() >= MAX_ENTRIES {
            self.entries
                .retain(|_, (entry, _)| entry.strong_count() != 0);
            // Amortize sweeping a full live index. Only weak pointers leave
            // the index, so existing views retain ownership of their resources.
            let target = MAX_ENTRIES - MAX_ENTRIES / 16;
            if self.entries.len() > target {
                let mut stamps: Vec<_> = self.entries.values().map(|(_, stamp)| *stamp).collect();
                let index = stamps.len() - target;
                let threshold = *stamps.select_nth_unstable(index).1;
                self.entries.retain(|_, (_, stamp)| *stamp >= threshold);
            }
        }
        self.entries
            .insert(key, (Arc::downgrade(value), self.hits + self.created));
    }
    fn clear(&mut self) {
        self.entries.clear();
    }
    fn stats(&self) -> serde_json::Value {
        let leases: Vec<_> = self
            .entries
            .values()
            .map(|(entry, _)| entry.strong_count())
            .filter(|n| *n != 0)
            .collect();
        serde_json::json!({"live":leases.len(),"leases":leases.iter().sum::<usize>(),
            "shared":leases.iter().filter(|n| **n > 1).count(),"reuseHits":self.hits,"created":self.created})
    }
}

/// Version and exact binding sizes describe the immutable layout family. A
/// future uniform split must change this descriptor rather than reuse a key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct LayoutKey(pub [u64; 3]);
pub(super) struct Layouts {
    pub images: wgpu::BindGroupLayout,
    pub uniforms: wgpu::BindGroupLayout,
    pub skin: wgpu::BindGroupLayout,
    pub viewport: wgpu::BindGroupLayout,
    pub pipeline: wgpu::PipelineLayout,
}

pub(super) fn immutable_image_source<'a, O>(
    textures: &'a [Arc<Texture>],
    dynamic: &BTreeMap<usize, u64>,
    overrides: &BTreeMap<usize, O>,
    index: usize,
) -> Option<&'a Arc<Texture>> {
    textures.get(index).filter(|texture| {
        texture.borrowed_target.is_none()
            && !dynamic.contains_key(&index)
            && !overrides.contains_key(&index)
    })
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ImageKey {
    Asset {
        source: usize,
        rgba: bool,
        srgb: bool,
        layout: Vec<u32>,
    },
    White,
}
impl ImageKey {
    fn asset(source: &Arc<Texture>, rgba: bool, srgb: bool) -> Self {
        Self::Asset {
            source: Arc::as_ptr(source) as usize,
            rgba,
            srgb,
            layout: source.layout.clone(),
        }
    }
}
enum ImageOwner {
    Standard {
        retirement: RetireOnDrop<AssetId<bevy::prelude::Image>>,
        // Keep the real CPU source identity while a standard GPU lease lives.
        source: Option<Arc<Texture>>,
    },
    PortTarget(u32),
}
pub(super) struct ImageLease {
    owner: ImageOwner,
    image: OnceLock<Image>,
    pub compressed: bool,
    generation: u64,
}
impl ImageLease {
    fn standard_id(&self) -> Option<AssetId<bevy::prelude::Image>> {
        match &self.owner {
            ImageOwner::Standard { retirement, .. } => Some(retirement.asset),
            ImageOwner::PortTarget(_) => None,
        }
    }
    fn target_id(&self) -> Option<u32> {
        match self.owner {
            ImageOwner::PortTarget(id) => Some(id),
            ImageOwner::Standard { .. } => None,
        }
    }
}
impl Deref for ImageLease {
    type Target = Image;
    fn deref(&self) -> &Image {
        // Consumers receive a lease only after the standard GpuImage is ready
        // or the same-device Port target has supplied its existing objects.
        self.image
            .get()
            .expect("Native image lease was not prepared")
    }
}
pub(super) struct ImageBindings {
    group: BindGroup,
    _images: [Arc<ImageLease>; 2],
    _layouts: Arc<Layouts>,
}
impl ImageBindings {
    pub(super) fn samples_target(&self, destination: &wgpu::Texture) -> bool {
        self._images
            .iter()
            .any(|image| image.target_id().is_some() && image.texture == *destination)
    }
    pub(super) fn samples_standard(&self, environment: bool) -> bool {
        self._images[..if environment { 2 } else { 1 }]
            .iter()
            .any(|image| image.standard_id().is_some())
    }
    pub(super) fn samples_borrowed(&self, environment: bool) -> bool {
        self._images[..if environment { 2 } else { 1 }]
            .iter()
            .any(|image| image.target_id().is_some())
    }
}
impl Deref for ImageBindings {
    type Target = BindGroup;
    fn deref(&self) -> &BindGroup {
        &self.group
    }
}
pub(super) struct ShaderLease {
    pub(super) module: wgpu::ShaderModule,
}
pub(super) struct PipelineLease {
    pub(super) generation: u64,
    #[cfg(feature = "perf-timing")]
    pub(super) timing: Option<([u32; 14], std::sync::Once)>,
    pipeline: RenderPipeline,
    _shader: Arc<ShaderLease>,
    _layouts: Arc<Layouts>,
}
impl PipelineLease {
    pub(super) fn new_custom(
        generation: u64,
        pipeline: RenderPipeline,
        shader: Arc<ShaderLease>,
        layouts: Arc<Layouts>,
    ) -> Self {
        Self {
            generation,
            pipeline,
            _shader: shader,
            #[cfg(feature = "perf-timing")]
            timing: None,
            _layouts: layouts,
        }
    }
}
impl Deref for PipelineLease {
    type Target = RenderPipeline;
    fn deref(&self) -> &RenderPipeline {
        &self.pipeline
    }
}

#[derive(Default)]
pub(super) struct DeviceAssets {
    image_owners: BTreeMap<AssetId<bevy::prelude::Image>, Weak<ImageLease>>,
    image_retirement: RetirementQueue<AssetId<bevy::prelude::Image>>,
    staged_images: BTreeMap<(u32, usize), Arc<ImageLease>>,
    next_image: u64,
    image_transfers: u64,
    image_bytes: u64,
    image_retired: u64,
    layouts: Index<LayoutKey, Layouts>,
    images: Index<ImageKey, ImageLease>,
    bindings: Index<[usize; 3], ImageBindings>,
    shaders: Index<(usize, [u32; 3]), ShaderLease>,
    pipelines: Index<(usize, [u32; 14]), PipelineLease>,
}
impl DeviceAssets {
    pub(super) fn binding_source_matches(binding: &ImageBindings, source: &Arc<Texture>) -> bool {
        match &binding._images[0].owner {
            ImageOwner::Standard {
                source: Some(original),
                ..
            } => Arc::ptr_eq(original, source),
            _ => false,
        }
    }
    pub(super) fn binding_target_matches(binding: &ImageBindings, target: Option<u32>) -> bool {
        binding._images[0].target_id() == target
    }
    pub(super) fn collect_unused(&mut self, extracted: &mut ExtractedAssets<GpuImage>) {
        let ids = self.image_retirement.drain();
        for id in &ids {
            self.image_owners.remove(id);
        }
        retire_extracted(extracted, &ids);
        self.image_retired += ids.len() as u64;
    }
    pub(super) fn prepared_images(&self, images: Option<&RenderAssets<GpuImage>>) -> usize {
        images.map_or(0, |images| {
            self.image_owners
                .keys()
                .filter(|id| images.get(**id).is_some())
                .count()
        })
    }
    pub(super) fn prepared_binding(
        &self,
        binding: &ImageBindings,
        generation: u64,
        images: &RenderAssets<GpuImage>,
        port: Option<&crate::render_port::Port>,
    ) -> bool {
        binding._images.iter().all(|image| {
            image.generation == generation
                && match &image.owner {
                    ImageOwner::Standard { retirement, .. } => {
                        self.image_owners.contains_key(&retirement.asset)
                            && image
                                .image
                                .get()
                                .zip(images.get(retirement.asset))
                                .is_some_and(|(bound, prepared)| {
                                    bound.texture == *prepared.texture
                                        && bound.view == *prepared.texture_view
                                        && bound.sampler == *prepared.sampler
                                })
                    }
                    ImageOwner::PortTarget(id) => port.is_some_and(|port| {
                        image
                            .image
                            .get()
                            .is_some_and(|bound| port.target_image_matches(*id, bound))
                    }),
                }
        })
    }
    pub fn clear(&mut self) {
        self.layouts.clear();
        self.images.clear();
        self.bindings.clear();
        self.shaders.clear();
        self.pipelines.clear();
        self.image_retirement = RetirementQueue::default();
        self.image_owners.clear();
        self.staged_images.clear();
    }
    pub fn stats(
        &self,
        images: Option<&RenderAssets<GpuImage>>,
        custom_materials: usize,
    ) -> serde_json::Value {
        serde_json::json!({"layouts":self.layouts.stats(),"images":self.images.stats(),
            "imageBindings":self.bindings.stats(),"shaders":self.shaders.stats(),"pipelines":self.pipelines.stats(),
            "standardImages":{"prepared":self.prepared_images(images),"liveLeases":self.image_owners.values().filter(|owner|owner.strong_count()!=0).count(),
                "stagedLeases":self.staged_images.len(),"sourceTransfers":self.image_transfers,"sourcePayloadBytes":self.image_bytes,"retired":self.image_retired,
                "owner":"TexturePlugin / RenderAssets<GpuImage>","scope":"Resident scene texture allocation/upload/view/sampler; Port targets and dynamic content updates retain their existing owners."},
            "customMaterials":{"prepared":custom_materials,"sourcePayloads":0,"owner":"Live GpuWorld PipelineLease; weak indexes never retain an owner"},
            "scope":"Standard GpuImage owns prepared image objects; native weak leases retain exact source identity and journal generation. P872 custom pipelines have no duplicate RenderAssets registry."})
    }
    pub fn layouts(&mut self, key: LayoutKey, create: impl FnOnce() -> Layouts) -> Arc<Layouts> {
        if let Some(value) = self.layouts.get(&key) {
            return value;
        }
        let value = Arc::new(create());
        self.layouts.insert(key, &value);
        value
    }
    fn stage_image(
        &mut self,
        request: (u32, usize),
        features: wgpu::Features,
        extracted: &mut ExtractedAssets<GpuImage>,
        source: Option<&Arc<Texture>>,
        texture: &Texture,
        rgba: bool,
        srgb: bool,
        generation: u64,
        white: bool,
    ) -> Result<(), &'static str> {
        if texture.borrowed_target.is_some() {
            return Err("Borrowed Port target cannot enter standard GpuImage staging");
        }
        let key = if white {
            Some(ImageKey::White)
        } else {
            source.map(|source| ImageKey::asset(source, rgba, srgb))
        };
        if let Some(value) = key.as_ref().and_then(|key| self.images.get(key)) {
            if value.generation != generation {
                return Err("Stale native Image lease");
            }
            self.staged_images.insert(request, value);
            return Ok(());
        }
        let (image, compressed) = super::image_source_for_features(features, texture, rgba, srgb)?;
        // The native source conversion supplies exact pixels/mips and sampler.
        // Standard GpuImage must never choose fallback or copy-on-resize (which
        // would submit outside the one production graph).
        if image.data.is_none()
            || image.copy_on_resize
            || !matches!(image.sampler, bevy::image::ImageSampler::Descriptor(_))
        {
            return Err("Native GpuImage requires complete data and explicit sampler");
        }
        self.next_image = self
            .next_image
            .checked_add(1)
            .ok_or("Native Image identity exhausted")?;
        let id = AssetId::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(
                (((0xC147_0000_0000_0000u64 ^ generation) as u128) << 64) | self.next_image as u128,
            ),
        };
        let bytes = image.data.as_ref().map_or(0, Vec::len) as u64;
        let value = Arc::new(ImageLease {
            owner: ImageOwner::Standard {
                retirement: self.image_retirement.on_drop(id),
                source: source.cloned(),
            },
            image: OnceLock::new(),
            compressed,
            generation,
        });
        extracted.added.insert(id);
        extracted.extracted.push((id, image));
        self.image_transfers += 1;
        self.image_bytes += bytes;
        self.image_owners.insert(id, Arc::downgrade(&value));
        if let Some(key) = key {
            self.images.insert(key, &value);
        }
        self.staged_images.insert(request, value);
        Ok(())
    }
    pub(super) fn stage_images(
        &mut self,
        view: u32,
        scene: &crate::world_scene::RenderScene<'_>,
        features: wgpu::Features,
        extracted: &mut ExtractedAssets<GpuImage>,
        generation: u64,
    ) -> Result<(), &'static str> {
        for index in 0..scene.assets.textures.len() {
            let texture = scene.texture(index).ok_or("Texture publication missing")?;
            if texture.borrowed_target.is_some() {
                continue;
            }
            let source = immutable_image_source(
                &scene.assets.textures,
                scene.instance.dynamic_textures,
                scene.instance.texture_overrides,
                index,
            );
            self.stage_image(
                (view, index),
                features,
                extracted,
                source,
                texture,
                scene.assets.force_rgba,
                texture.layout[9] & 2 != 0,
                generation,
                false,
            )?;
        }
        let white = Texture {
            layout: vec![0, 1, 1, 1, 1001, 1001, 1006, 1006, 1, 0, 1, 1, 4],
            data: vec![255; 4],
            borrowed_target: None,
        };
        self.stage_image(
            (view, usize::MAX),
            features,
            extracted,
            None,
            &white,
            false,
            false,
            generation,
            true,
        )
    }
    pub(super) fn finish_staging(&mut self) {
        self.staged_images.clear();
    }
    pub fn image(
        &self,
        context: &PreparationContext<'_>,
        view: u32,
        index: usize,
        generation: u64,
    ) -> Result<Arc<ImageLease>, &'static str> {
        let value = self
            .staged_images
            .get(&(view, index))
            .ok_or("Native GpuImage source was not staged")?;
        if value.generation != generation {
            return Err("Native GpuImage generation mismatch");
        }
        let id = value
            .standard_id()
            .ok_or("Borrowed target entered standard GpuImage resolve")?;
        let prepared = context
            .images
            .get(id)
            .ok_or("Standard GpuImage not ready; frame cannot be accepted")?;
        if let Some(bound) = value.image.get() {
            if bound.texture != *prepared.texture
                || bound.view != *prepared.texture_view
                || bound.sampler != *prepared.sampler
            {
                return Err("Native GpuImage binding changed without new source lease");
            }
        } else {
            let raw = Image {
                texture: (*prepared.texture).clone(),
                view: (*prepared.texture_view).clone(),
                sampler: (*prepared.sampler).clone(),
            };
            value
                .image
                .set(raw)
                .map_err(|_| "Native GpuImage binding raced")?;
        }
        Ok(value.clone())
    }
    pub(super) fn target_image(
        context: &PreparationContext<'_>,
        id: u32,
        generation: u64,
    ) -> Result<Arc<ImageLease>, &'static str> {
        let image = context
            .port
            .as_deref()
            .ok_or("Native scene target requires live Port")?
            .borrow_target_image(id)?;
        Ok(Arc::new(ImageLease {
            owner: ImageOwner::PortTarget(id),
            image: OnceLock::from(image),
            compressed: false,
            generation,
        }))
    }
    pub fn bindings(
        &mut self,
        device: &wgpu::Device,
        layouts: &Arc<Layouts>,
        image: &Arc<ImageLease>,
        env: &Arc<ImageLease>,
    ) -> Arc<ImageBindings> {
        let key = [
            Arc::as_ptr(layouts) as usize,
            Arc::as_ptr(image) as usize,
            Arc::as_ptr(env) as usize,
        ];
        if let Some(value) = self.bindings.get(&key) {
            return value;
        }
        let value = Arc::new(ImageBindings {
            group: super::bind_image(device, &layouts.images, image, env).into(),
            _images: [image.clone(), env.clone()],
            _layouts: layouts.clone(),
        });
        self.bindings.insert(key, &value);
        value
    }
    pub fn pipeline(
        &mut self,
        context: &mut PreparationContext<'_>,
        layouts: &Arc<Layouts>,
        key: [u32; 14],
        generation: u64,
    ) -> Result<Arc<PipelineLease>, &'static str> {
        let pipeline_key = (Arc::as_ptr(layouts) as usize, key);
        if let Some(value) = self.pipelines.get(&pipeline_key) {
            if value.generation != generation {
                return Err("Stale custom P872 pipeline lease");
            }
            return Ok(value);
        }
        #[cfg(feature = "perf-timing")]
        let started = std::time::Instant::now();
        let shader_key = (Arc::as_ptr(layouts) as usize, [key[9], key[10], key[12]]);
        let shader = self.shaders.get(&shader_key).unwrap_or_else(|| {
            // GLES ProgramCacheKey omits constants. Keep a distinct shader module
            // for every immutable kind/alpha/fog capability tuple, including across view reuse.
            let value = Arc::new(ShaderLease {
                module: context.params.0.wgpu_device().create_shader_module(
                    wgpu::ShaderModuleDescriptor {
                        label: Some("P872 shared material capability stage"),
                        source: wgpu::ShaderSource::Wgsl(
                            include_str!("../../world_scene.wgsl").into(),
                        ),
                    },
                ),
            });
            self.shaders.insert(shader_key, &value);
            value
        });
        let pipeline = prepare_material(
            &context.params.0,
            &layouts.pipeline,
            &shader.module,
            key,
            wgpu::TextureFormat::Rgba8Unorm,
            false,
        );
        #[cfg(feature = "perf-timing")]
        crate::perf_timing::event(format_args!(
            "pipeline_create generation={generation} elapsed_us={} key={key:?}",
            started.elapsed().as_micros()
        ));
        let value = Arc::new(PipelineLease {
            #[cfg(feature = "perf-timing")]
            timing: Some((key, std::sync::Once::new())),
            generation,
            pipeline,
            _shader: shader,
            _layouts: layouts.clone(),
        });
        self.pipelines.insert(pipeline_key, &value);
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rgba_source() -> Arc<Texture> {
        Arc::new(Texture {
            layout: vec![0, 1, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 1, 1, 4],
            data: vec![7, 11, 23, 255],
            borrowed_target: None,
        })
    }
    #[test]
    fn standard_image_transfer_is_shared_until_the_actual_last_lease() {
        let source = rgba_source();
        let mut assets = DeviceAssets::default();
        let mut extracted = ExtractedAssets::<GpuImage>::default();
        for view in [10, 20] {
            assets
                .stage_image(
                    (view, 0),
                    wgpu::Features::empty(),
                    &mut extracted,
                    Some(&source),
                    &source,
                    false,
                    false,
                    3,
                    false,
                )
                .unwrap();
        }
        assert_eq!(extracted.extracted.len(), 1);
        let first = assets.staged_images[&(10, 0)].clone();
        let second = assets.staged_images[&(20, 0)].clone();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(
            extracted.extracted[0].1.data.as_deref(),
            Some([7, 11, 23, 255].as_slice())
        );
        let id = first.standard_id().unwrap();
        assets.finish_staging();
        drop(first);
        assets.collect_unused(&mut extracted);
        assert!(!extracted.removed.contains(&id));
        drop(second);
        assets.collect_unused(&mut extracted);
        assert!(extracted.removed.contains(&id));
        assert!(extracted.extracted.is_empty());
        assert!(extracted.added.is_empty());
        assert!(assets.image_owners.is_empty());
        assets.collect_unused(&mut extracted);
        assert_eq!(assets.image_retired, 1);
    }
    #[test]
    fn private_image_sources_never_alias_and_cancelled_prepares_cannot_resurrect() {
        let source = rgba_source();
        let mut assets = DeviceAssets::default();
        let mut extracted = ExtractedAssets::<GpuImage>::default();
        for view in [10, 20] {
            assets
                .stage_image(
                    (view, 0),
                    wgpu::Features::empty(),
                    &mut extracted,
                    None,
                    &source,
                    false,
                    false,
                    3,
                    false,
                )
                .unwrap();
        }
        let first = assets.staged_images[&(10, 0)].standard_id().unwrap();
        let second = assets.staged_images[&(20, 0)].standard_id().unwrap();
        assert_ne!(first, second);
        assert_eq!(extracted.extracted.len(), 2);
        assets.finish_staging();
        assets.collect_unused(&mut extracted);
        assert!(extracted.extracted.is_empty());
        assert!(extracted.removed.contains(&first) && extracted.removed.contains(&second));
        assets
            .stage_image(
                (10, 0),
                wgpu::Features::empty(),
                &mut extracted,
                None,
                &source,
                false,
                false,
                3,
                false,
            )
            .unwrap();
        assert_ne!(assets.staged_images[&(10, 0)].standard_id().unwrap(), first);
        assert_ne!(
            assets.staged_images[&(10, 0)].standard_id().unwrap(),
            second
        );
    }

    #[test]
    fn old_image_drop_cannot_retire_a_replacement_generation() {
        let source = rgba_source();
        let mut assets = DeviceAssets::default();
        let mut extracted = ExtractedAssets::<GpuImage>::default();
        assets
            .stage_image(
                (10, 0),
                wgpu::Features::empty(),
                &mut extracted,
                Some(&source),
                &source,
                false,
                false,
                3,
                false,
            )
            .unwrap();
        let old = assets.staged_images[&(10, 0)].clone();
        assets.clear();
        let mut extracted = ExtractedAssets::default();
        assets
            .stage_image(
                (10, 0),
                wgpu::Features::empty(),
                &mut extracted,
                Some(&source),
                &source,
                false,
                false,
                4,
                false,
            )
            .unwrap();
        let current = assets.staged_images[&(10, 0)].standard_id().unwrap();
        drop(old);
        assets.collect_unused(&mut extracted);
        assert!(extracted.removed.is_empty());
        assert!(assets.image_owners.contains_key(&current));
    }
    #[test]
    fn canonical_identity_and_exact_sampler_format_options_are_distinct() {
        let source = Arc::new(Texture {
            borrowed_target: None,
            layout: vec![0, 1, 1, 1, 1001, 1001, 1003, 1003, 1, 0, 1, 1, 4],
            data: vec![255; 4],
        });
        let copy = source.clone();
        assert!(ImageKey::asset(&source, false, false) == ImageKey::asset(&copy, false, false));
        let equal_bytes = Arc::new(source.as_ref().clone());
        assert!(
            ImageKey::asset(&source, false, false) != ImageKey::asset(&equal_bytes, false, false)
        );
        assert!(ImageKey::asset(&source, false, false) != ImageKey::asset(&source, true, false));
        assert!(ImageKey::asset(&source, false, false) != ImageKey::asset(&source, false, true));
    }
    #[test]
    fn borrowed_target_has_no_cpu_image_conversion_upload_or_shared_source_identity() {
        let source = Arc::new(Texture {
            layout: Vec::new(),
            data: Vec::new(),
            borrowed_target: Some(27),
        });
        assert!(immutable_image_source(
            &[source.clone()],
            &BTreeMap::new(),
            &BTreeMap::<usize, Texture>::new(),
            0
        )
        .is_none());
        let mut assets = DeviceAssets::default();
        let mut extracted = ExtractedAssets::<GpuImage>::default();
        assert_eq!(
            assets
                .stage_image(
                    (10, 0),
                    wgpu::Features::empty(),
                    &mut extracted,
                    Some(&source),
                    &source,
                    false,
                    false,
                    3,
                    false
                )
                .unwrap_err(),
            "Borrowed Port target cannot enter standard GpuImage staging"
        );
        assert!(super::super::image_source_for_features(
            wgpu::Features::empty(),
            &source,
            false,
            false
        )
        .is_err());
        assert!(extracted.extracted.is_empty() && extracted.added.is_empty());
        assert!(assets.image_owners.is_empty() && assets.staged_images.is_empty());
        assert_eq!(
            (
                assets.image_transfers,
                assets.image_bytes,
                assets.next_image
            ),
            (0, 0, 0)
        );
    }
    #[test]
    fn mutable_overrides_and_dynamic_images_never_enter_the_shared_asset_index() {
        let assets = vec![Arc::new(Texture {
            borrowed_target: None,
            layout: vec![0; 13],
            data: vec![255; 4],
        })];
        let mut dynamic = BTreeMap::new();
        let mut overrides = BTreeMap::<usize, Texture>::new();
        assert!(immutable_image_source(&assets, &dynamic, &overrides, 0).is_some());
        dynamic.insert(0, 1);
        assert!(immutable_image_source(&assets, &dynamic, &overrides, 0).is_none());
        dynamic.clear();
        overrides.insert(0, assets[0].as_ref().clone());
        assert!(immutable_image_source(&assets, &dynamic, &overrides, 0).is_none());
        assert!(immutable_image_source(&assets, &dynamic, &overrides, 1).is_none());
    }
    #[test]
    fn saturated_index_admits_new_assets_and_keeps_recent_leases() {
        let mut index = Index::default();
        let value = Arc::new(10);
        for key in 0..MAX_ENTRIES {
            index.insert(key, &value);
        }
        index.get(&0).unwrap();
        index.insert(MAX_ENTRIES, &value);
        assert!(index.entries.len() < MAX_ENTRIES);
        assert!(index.get(&0).is_some());
        assert!(index.get(&MAX_ENTRIES).is_some());
        assert!(index.get(&1).is_none());
    }
    #[test]
    fn indexes_reuse_only_live_leases_and_never_retain_an_owner() {
        let mut index = Index::<u32, Vec<u8>>::default();
        let value = Arc::new(vec![1]);
        index.insert(3, &value);
        let shared = index.get(&3).unwrap();
        assert!(Arc::ptr_eq(&value, &shared));
        drop(shared);
        drop(value);
        assert!(index.get(&3).is_none());
        assert!(index.entries.is_empty());
    }
    #[test]
    fn generation_clear_prevents_live_old_leases_from_reentering_the_index() {
        let mut index = Index::<u32, Vec<u8>>::default();
        let old = Arc::new(vec![1]);
        index.insert(3, &old);
        index.clear();
        assert!(index.get(&3).is_none());
        let new = Arc::new(vec![2]);
        index.insert(3, &new);
        assert!(Arc::ptr_eq(&index.get(&3).unwrap(), &new));
        assert_eq!(*old, vec![1]);
    }
}

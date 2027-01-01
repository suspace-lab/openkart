//! Immutable native geometry transferred to the installed Bevy mesh facilities.
//!
//! This module keeps only source identity/lease metadata. `MeshAllocator` owns
//! every static vertex/index allocation, and `RenderAssets<RenderMesh>` owns its
//! prepared metadata. Draws resolve the allocator's *current* slices: a later
//! mesh can grow an index slab, so cloning a raw buffer into a scene would keep
//! an obsolete allocation alive. Dynamic/skin geometry uses its existing owner.
use super::bevy_assets::native_mesh;
use super::{RetireOnDrop, RetirementQueue};
use crate::world_scene::Geometry;
use bevy::{
    asset::AssetId,
    ecs::system::RunSystemOnce,
    image::Image,
    mesh::Mesh,
    mesh::MeshVertexBufferLayouts,
    prelude::World,
    render::{
        mesh::{
            allocator::{allocate_and_free_meshes, MeshAllocator, MeshAllocatorSettings},
            RenderMesh, RenderMeshBufferInfo,
        },
        render_asset::{
            prepare_assets, ExtractedAssets, PrepareNextFrameAssets, RenderAsset,
            RenderAssetBytesPerFrameLimiter, RenderAssets,
        },
        renderer::{RenderDevice, RenderQueue},
        texture::{DefaultImageSampler, GpuImage},
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::{Arc, Weak},
};

const VERTEX_BYTES: u64 = 48;
const INDEX_BYTES: u64 = 4;

pub(super) fn fixed_slab_settings() -> MeshAllocatorSettings {
    const SLAB_BYTES: u64 = 1024 * 1024;
    MeshAllocatorSettings {
        min_slab_size: SLAB_BYTES,
        max_slab_size: SLAB_BYTES,
        large_threshold: SLAB_BYTES,
        ..Default::default()
    }
}

pub(super) fn fixed_slabs(settings: &MeshAllocatorSettings) -> bool {
    let expected = fixed_slab_settings();
    settings.min_slab_size == expected.min_slab_size
        && settings.max_slab_size == expected.max_slab_size
        && settings.large_threshold == expected.large_threshold
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SourceKey {
    columns_and_capacity: [usize; 5],
    revisions: [Option<u64>; 3],
}
impl SourceKey {
    fn of(source: &Geometry) -> Self {
        Self {
            columns_and_capacity: [
                source.vertices.identity(),
                source.normals.identity(),
                source.indices.identity(),
                source.vertex_capacity,
                source.index_capacity,
            ],
            revisions: [
                source.vertices.revision(),
                source.normals.revision(),
                source.indices.revision(),
            ],
        }
    }
}

pub(super) fn eligible(source: &Geometry) -> bool {
    // Empty native placeholders have no allocator slice and remain with the
    // existing explicit empty-geometry owner; they are not counted as migrated.
    !source.dynamic
        && source.skin.is_none()
        && !source.vertices.is_empty()
        && !source.indices.is_empty()
}

pub(super) struct StaticMeshLease {
    retirement: RetireOnDrop<(SourceKey, AssetId<Mesh>)>,
    pub(super) generation: u64,
    pub(super) vertex_count: u32,
    pub(super) index_count: u32,
    key: SourceKey,
    // Retain the canonical column identities, not a second packed CPU Mesh.
    _source: Geometry,
}
impl StaticMeshLease {
    pub(super) fn id(&self) -> AssetId<Mesh> {
        self.retirement.asset.1
    }

    pub(super) fn matches(&self, source: &Geometry, generation: u64) -> bool {
        self.generation == generation && self.key == SourceKey::of(source)
    }

    pub(super) fn ready(
        &self,
        generation: u64,
        prepared: &RenderAssets<RenderMesh>,
        allocator: &MeshAllocator,
    ) -> bool {
        if self.generation != generation {
            return false;
        }
        let Some(mesh) = prepared.get(self.id()) else {
            return false;
        };
        mesh.vertex_count == self.vertex_count
            && mesh.primitive_topology() == wgpu::PrimitiveTopology::TriangleList
            && mesh.layout.0.layout().array_stride == VERTEX_BYTES
            && matches!(mesh.buffer_info,
                RenderMeshBufferInfo::Indexed { count, index_format: wgpu::IndexFormat::Uint32 }
                if count == self.index_count)
            && self.slices(allocator, 0, self.index_count).is_ok()
    }

    /// Bind slices at their physical byte offsets, keeping source indices local
    /// and `base_vertex = 0` on GPU backend and the experimental GPU backend build alike.
    /// Bevy 0.17 tracks index bindings by buffer, byte offset and format. Bind
    /// the whole mesh index extent: live slabs do not overlap, and `first/count`
    /// validate the draw without shortening the binding for the same offset.
    pub(super) fn slices<'a>(
        &self,
        allocator: &'a MeshAllocator,
        first: u32,
        count: u32,
    ) -> Result<StaticMeshSlices<'a>, &'static str> {
        self.bindings(allocator, first, count, false)
    }

    // Tracked passes can reuse the same buffers across adjacent static meshes.
    // Resolve the live slab every time; a later allocation can replace it.
    pub(super) fn bindings<'a>(
        &self,
        allocator: &'a MeshAllocator,
        first: u32,
        count: u32,
        whole_slab: bool,
    ) -> Result<StaticMeshSlices<'a>, &'static str> {
        validate_draw_index_range(first, count, self.index_count)?;
        let vertex = allocator
            .mesh_vertex_slice(&self.id())
            .ok_or("Native static mesh vertex allocation missing")?;
        let index = allocator
            .mesh_index_slice(&self.id())
            .ok_or("Native static mesh index allocation missing")?;
        let vertex_start = vertex.range.start;
        let index_start = index.range.start;
        let vertex_bytes = allocation_bytes(
            vertex.range,
            self.vertex_count,
            VERTEX_BYTES,
            vertex.buffer.size(),
        )?;
        let index_bytes = allocation_bytes(
            index.range,
            self.index_count,
            INDEX_BYTES,
            index.buffer.size(),
        )?;
        if whole_slab {
            let (indices, base_vertex) = slab_draw(vertex_start, index_start, first, count)?;
            return Ok(StaticMeshSlices {
                vertices: vertex.buffer.slice(..),
                indices: index.buffer.slice(..),
                draw: indices,
                base_vertex,
            });
        }
        Ok(StaticMeshSlices {
            draw: first..first + count,
            base_vertex: 0,
            vertices: vertex.buffer.slice(vertex_bytes),
            indices: index.buffer.slice(index_bytes),
        })
    }
}

// Offsets are in elements. The source indices are mesh-local and validated
// before transfer. Moving the offsets into draw_indexed preserves their order.
fn slab_draw(
    vertex: u32,
    index: u32,
    first: u32,
    count: u32,
) -> Result<(Range<u32>, i32), &'static str> {
    let start = index.checked_add(first).ok_or("Static mesh index offset")?;
    let end = start.checked_add(count).ok_or("Static mesh index extent")?;
    Ok((
        start..end,
        i32::try_from(vertex).map_err(|_| "Static mesh base vertex")?,
    ))
}

pub(super) struct StaticMeshSlices<'a> {
    pub(super) draw: Range<u32>,
    pub(super) base_vertex: i32,
    pub(super) vertices: bevy::render::render_resource::BufferSlice<'a>,
    pub(super) indices: bevy::render::render_resource::BufferSlice<'a>,
}

fn validate_draw_index_range(first: u32, count: u32, index_count: u32) -> Result<(), &'static str> {
    first
        .checked_add(count)
        .filter(|end| *end <= index_count)
        .map(|_| ())
        .ok_or("Native static mesh draw index range")
}

fn allocation_bytes(
    range: Range<u32>,
    count: u32,
    stride: u64,
    buffer_bytes: u64,
) -> Result<Range<u64>, &'static str> {
    let end = range
        .start
        .checked_add(count)
        .filter(|end| *end <= range.end)
        .ok_or("Native static mesh allocation extent")?;
    let start = u64::from(range.start)
        .checked_mul(stride)
        .ok_or("Native static mesh allocation overflow")?;
    let end = u64::from(end)
        .checked_mul(stride)
        .filter(|end| *end <= buffer_bytes)
        .ok_or("Native static mesh buffer extent")?;
    Ok(start..end)
}

struct Entry {
    id: AssetId<Mesh>,
    owner: Weak<StaticMeshLease>,
}

pub(super) fn retire_extracted<A: RenderAsset>(
    extracted: &mut ExtractedAssets<A>,
    ids: &[AssetId<A::SourceAsset>],
) {
    // Failure can happen after source staging but before the allocator runs.
    // Remove that queued upload as well as marking an existing allocation for
    // retirement; otherwise allocate_and_free_meshes would free then recreate
    // the cancelled identity from the same batch.
    if !ids.is_empty() {
        scrub_sources(extracted, ids);
        extracted.removed.extend(ids.iter().copied());
    }
}

fn scrub_sources<A: RenderAsset>(queue: &mut ExtractedAssets<A>, ids: &[AssetId<A::SourceAsset>]) {
    let ids: BTreeSet<_> = ids.iter().copied().collect();
    queue.extracted.retain(|(id, _)| !ids.contains(id));
    queue.added.retain(|id| !ids.contains(id));
    queue.modified.retain(|id| !ids.contains(id));
    queue.removed.retain(|id| !ids.contains(id));
}

/// Release exact last-reference allocations between frames, without advancing
/// a Render schedule or processing unrelated source uploads.
///
/// Bevy 0.17.3's retry queue is private. A removal-only prepare pass with a hard
/// zero-byte limiter removes matching retries and requeues unrelated retries.
/// This is specialized to the locked RenderMesh/GpuImage implementations:
/// RenderMesh always has a byte length; GpuImage never returns RetryNextUpdate,
/// so only byte-budget-deferred images (which have data/Some byte length) can
/// exist in its retry queue. No data-less image is supplied in this pass.
/// The previous limiter and full unrelated extraction queues are restored.
pub(super) fn retire_sources(
    world: &mut World,
    mesh_ids: &[AssetId<Mesh>],
    image_ids: &[AssetId<Image>],
) -> Result<(), String> {
    if mesh_ids.is_empty() && image_ids.is_empty() {
        return Ok(());
    }
    macro_rules! require {
        ($ty:ty) => {
            if !world.contains_resource::<$ty>() {
                return Err(format!(
                    "Native facility retirement missing {}",
                    std::any::type_name::<$ty>()
                ));
            }
        };
    }
    require!(RenderAssetBytesPerFrameLimiter);
    require!(RenderDevice);
    require!(RenderQueue);
    require!(RenderAssets<GpuImage>);
    if !mesh_ids.is_empty() {
        require!(MeshAllocator);
        require!(MeshAllocatorSettings);
        require!(MeshVertexBufferLayouts);
        require!(ExtractedAssets<RenderMesh>);
        require!(RenderAssets<RenderMesh>);
        require!(PrepareNextFrameAssets<RenderMesh>);
    }
    if !image_ids.is_empty() {
        require!(DefaultImageSampler);
        require!(ExtractedAssets<GpuImage>);
        require!(PrepareNextFrameAssets<GpuImage>);
    }
    // All fallible resource admission is complete before any ownership moves.
    let previous_limiter = world
        .remove_resource::<RenderAssetBytesPerFrameLimiter>()
        .unwrap();
    world.insert_resource(RenderAssetBytesPerFrameLimiter {
        max_bytes: Some(0),
        bytes_written: 0.into(),
    });
    let mut original_meshes = if mesh_ids.is_empty() {
        None
    } else {
        let mut queue = world
            .remove_resource::<ExtractedAssets<RenderMesh>>()
            .unwrap();
        scrub_sources(&mut queue, mesh_ids);
        world.insert_resource(ExtractedAssets::<RenderMesh> {
            removed: mesh_ids.iter().copied().collect(),
            ..Default::default()
        });
        Some(queue)
    };
    let mut original_images = if image_ids.is_empty() {
        None
    } else {
        let mut queue = world
            .remove_resource::<ExtractedAssets<GpuImage>>()
            .unwrap();
        scrub_sources(&mut queue, image_ids);
        world.insert_resource(ExtractedAssets::<GpuImage> {
            removed: image_ids.iter().copied().collect(),
            ..Default::default()
        });
        Some(queue)
    };
    let mut failure = None;
    if !mesh_ids.is_empty() {
        if let Err(error) = world.run_system_once(allocate_and_free_meshes) {
            failure = Some(format!("Native allocator retirement: {error}"));
        }
        if let Err(error) = world.run_system_once(prepare_assets::<RenderMesh>) {
            failure.get_or_insert_with(|| format!("Native mesh metadata retirement: {error}"));
        }
    }
    if !image_ids.is_empty() {
        if let Err(error) = world.run_system_once(prepare_assets::<GpuImage>) {
            failure.get_or_insert_with(|| format!("Native image retirement: {error}"));
        }
    }
    // Check actual allocations after the removal systems, before discarding
    // their IDs. An empty lease index by itself is not a retirement proof.
    if !mesh_ids.is_empty() {
        let allocator = world.resource::<MeshAllocator>();
        let prepared = world.resource::<RenderAssets<RenderMesh>>();
        if mesh_ids.iter().any(|id| {
            allocator.mesh_vertex_slice(id).is_some()
                || allocator.mesh_index_slice(id).is_some()
                || prepared.get(*id).is_some()
        }) {
            failure.get_or_insert_with(|| "Native mesh allocation survived its last lease".into());
        }
    }
    if image_ids.iter().any(|id| {
        world
            .resource::<RenderAssets<GpuImage>>()
            .get(*id)
            .is_some()
    }) {
        failure.get_or_insert_with(|| "Native image allocation survived its last lease".into());
    }
    // Validation failures preserve removal requests for the ordinary next
    // preparation attempt. Cancelled source payloads are never restored.
    if failure.is_some() {
        if let Some(queue) = original_meshes.as_mut() {
            queue.removed.extend(mesh_ids.iter().copied());
        }
        if let Some(queue) = original_images.as_mut() {
            queue.removed.extend(image_ids.iter().copied());
        }
    }
    if let Some(queue) = original_meshes {
        world.insert_resource(queue);
    }
    if let Some(queue) = original_images {
        world.insert_resource(queue);
    }
    world.insert_resource(previous_limiter);
    failure.map_or(Ok(()), Err)
}

#[derive(Default)]
pub(super) struct StaticMeshAssets {
    entries: BTreeMap<SourceKey, Entry>,
    retirement: RetirementQueue<(SourceKey, AssetId<Mesh>)>,
    // One transaction's temporary owners, released after GpuWorld has adopted
    // the exact ready leases, or after a fail-closed preparation transaction.
    staging: Vec<Arc<StaticMeshLease>>,
    generation: Option<u64>,
    serial: u64,
    transfers: u64,
    source_bytes: u64,
    reused: u64,
    retired: u64,
}
impl StaticMeshAssets {
    pub(super) fn stage(
        &mut self,
        source: &Geometry,
        generation: u64,
        extracted: &mut ExtractedAssets<RenderMesh>,
    ) -> Result<Arc<StaticMeshLease>, &'static str> {
        if !eligible(source) {
            return Err("Native static mesh admission");
        }
        if self.generation.is_some_and(|value| value != generation) {
            return Err("Native static meshes require device retirement before a new generation");
        }
        self.generation = Some(generation);
        let key = SourceKey::of(source);
        if let Some(lease) = self
            .entries
            .get(&key)
            .and_then(|entry| entry.owner.upgrade())
        {
            if !lease.matches(source, generation) {
                return Err("Native static mesh source mismatch");
            }
            // A previously live view can be replaced earlier in this same
            // transaction. Keep the reused lease until every staged consumer
            // has adopted it, even if that replacement drops its last owner.
            self.staging.push(lease.clone());
            self.reused += 1;
            return Ok(lease);
        }
        // A failed transaction may have released its only lease since the last
        // sweep. Retire that actual ID before the allocator accepts a new one.
        if let Some(previous) = self.entries.remove(&key) {
            retire_extracted(extracted, &[previous.id]);
            self.retired += 1;
        }
        let mesh = native_mesh(source)?;
        let vertex_count =
            u32::try_from(mesh.count_vertices()).map_err(|_| "Native static mesh vertex count")?;
        let index_count =
            u32::try_from(source.indices.len()).map_err(|_| "Native static mesh index count")?;
        if source.indices.iter().any(|index| *index >= vertex_count) {
            return Err("Native static mesh index outside source vertices");
        }
        let bytes = (vertex_count as u64) * VERTEX_BYTES + (index_count as u64) * INDEX_BYTES;
        let serial = self
            .serial
            .checked_add(1)
            .ok_or("Native static mesh source identity exhausted")?;
        self.serial = serial;
        let id = AssetId::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(((generation as u128) << 64) | serial as u128),
        };
        let lease = Arc::new(StaticMeshLease {
            retirement: self.retirement.on_drop((key, id)),
            generation,
            vertex_count,
            index_count,
            key,
            _source: source.clone(),
        });
        extracted.added.insert(id);
        extracted.extracted.push((id, mesh));
        self.entries.insert(
            key,
            Entry {
                id,
                owner: Arc::downgrade(&lease),
            },
        );
        self.staging.push(lease.clone());
        self.transfers += 1;
        self.source_bytes += bytes;
        Ok(lease)
    }

    pub(super) fn resolve(
        &self,
        source: &Geometry,
        generation: u64,
    ) -> Option<Arc<StaticMeshLease>> {
        self.entries
            .get(&SourceKey::of(source))?
            .owner
            .upgrade()
            .filter(|lease| lease.matches(source, generation))
    }

    /// The caller flushes the ordinary allocator/prepare systems on this same
    /// RenderWorld, then can assert these IDs have no remaining actual slices.
    pub(super) fn collect_unused(
        &mut self,
        extracted: &mut ExtractedAssets<RenderMesh>,
    ) -> Vec<AssetId<Mesh>> {
        let mut removed = Vec::new();
        for (key, id) in self.retirement.drain() {
            // Staging a replacement can already have retired this ID.
            if self.entries.get(&key).is_some_and(|entry| entry.id == id) {
                self.entries.remove(&key);
                removed.push(id);
            }
        }
        retire_extracted(extracted, &removed);
        self.retired += removed.len() as u64;
        removed
    }

    pub(super) fn finish_staging(&mut self) {
        self.staging.clear();
    }

    /// Device retirement only: the existing recovery owner drops MeshAllocator
    /// and RenderAssets before the replacement context is created.
    pub(super) fn clear(&mut self) {
        self.retirement = RetirementQueue::default();
        self.staging.clear();
        self.retired += self.entries.len() as u64;
        self.entries.clear();
        self.generation = None;
    }

    pub(super) fn len(&self) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.owner.strong_count() != 0)
            .count()
    }

    pub(super) fn stats(&self) -> serde_json::Value {
        serde_json::json!({"live":self.len(),"stagingLeases":self.staging.len(),
            "sourceTransfers":self.transfers,"sourcePayloadBytes":self.source_bytes,
            "reuseHits":self.reused,"retiredIdentities":self.retired,
            "retainedPackedSources":0,"gpuGeneration":self.generation,
            "scope":"Immutable nonempty native geometry only; standard MeshAllocator owns buffers, live draw slices are resolved from its current allocations."})
    }

    /// Observation only. Read real Bevy collections/slices and deduplicate
    /// physical buffers, rather than inferring preparation from a weak index.
    pub(super) fn gpu_stats(
        &self,
        generation: u64,
        prepared: &RenderAssets<RenderMesh>,
        allocator: &MeshAllocator,
    ) -> serde_json::Value {
        let mut vertex_buffers = BTreeMap::new();
        let mut index_buffers = BTreeMap::new();
        let (mut vertex_slices, mut index_slices, mut metadata, mut ready) = (0, 0, 0, 0);
        let mut logical_bytes = 0u64;
        for entry in self.entries.values() {
            if prepared.get(entry.id).is_some() {
                metadata += 1;
            }
            if let Some(slice) = allocator.mesh_vertex_slice(&entry.id) {
                vertex_slices += 1;
                vertex_buffers.insert(slice.buffer.id(), slice.buffer.size());
            }
            if let Some(slice) = allocator.mesh_index_slice(&entry.id) {
                index_slices += 1;
                index_buffers.insert(slice.buffer.id(), slice.buffer.size());
            }
            if let Some(lease) = entry.owner.upgrade() {
                logical_bytes += u64::from(lease.vertex_count) * VERTEX_BYTES
                    + u64::from(lease.index_count) * INDEX_BYTES;
                if lease.ready(generation, prepared, allocator) {
                    ready += 1;
                }
            }
        }
        serde_json::json!({"metadataReady":metadata,"ready":ready,
            "vertexSlices":vertex_slices,"indexSlices":index_slices,
            "vertexBuffers":vertex_buffers.len(),"indexBuffers":index_buffers.len(),
            "vertexBufferCapacityBytes":vertex_buffers.values().sum::<u64>(),
            "indexBufferCapacityBytes":index_buffers.values().sum::<u64>(),
            "logicalPayloadBytes":logical_bytes,
            "scope":"Actual standard RenderAssets metadata and MeshAllocator slices; capacities deduplicated by real BufferId, not driver memory residency."})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(bevy::asset::Asset, bevy::prelude::TypePath, Clone)]
    struct QueueSource(u32);
    struct QueuePrepared(u32);
    impl RenderAsset for QueuePrepared {
        type SourceAsset = QueueSource;
        type Param = ();
        fn byte_len(_: &QueueSource) -> Option<usize> {
            Some(4)
        }
        fn prepare_asset(
            source: QueueSource,
            _: AssetId<QueueSource>,
            _: &mut bevy::ecs::system::SystemParamItem<Self::Param>,
            _: Option<&Self>,
        ) -> Result<Self, bevy::render::render_asset::PrepareAssetError<QueueSource>> {
            Ok(Self(source.0))
        }
    }

    fn geometry() -> Geometry {
        Geometry {
            unculled_indices: None,
            skin: None,
            normals: vec![0., 0., 1., 0., 1., 0., 1., 0., 0.].into(),
            dynamic: false,
            vertex_capacity: 5,
            index_capacity: 9,
            vertices: vec![
                1., 2., 3., 0.25, 0.75, 1., 0., 0., 1., 4., 5., 6., 0.5, 0.25, 0., 1., 0., 1., 7.,
                8., 9., 1., 0., 0., 0., 1., 1.,
            ]
            .into(),
            indices: vec![2, 0, 1].into(),
        }
    }

    #[test]
    fn static_sources_share_one_transfer_and_retire_only_after_last_lease() {
        let source = geometry();
        let mut assets = StaticMeshAssets::default();
        let mut extracted = ExtractedAssets::default();
        let first = assets.stage(&source, 4, &mut extracted).unwrap();
        let second = assets.stage(&source, 4, &mut extracted).unwrap();
        let id = first.id();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(extracted.extracted.len(), 1);
        assert_eq!(extracted.extracted[0].1.get_vertex_size(), 48);
        assert_eq!(
            extracted.extracted[0].1.get_index_buffer_bytes().unwrap(),
            bytemuck::cast_slice::<u32, u8>(&[2, 0, 1])
        );
        assets.finish_staging();
        drop(first);
        assert!(assets.collect_unused(&mut extracted).is_empty());
        drop(second);
        assert_eq!(assets.collect_unused(&mut extracted), vec![id]);
        assert!(extracted.removed.contains(&id));
        assert_eq!(assets.len(), 0);
        assert!(assets.collect_unused(&mut extracted).is_empty());
    }

    #[test]
    fn source_revision_isolation_and_failed_transaction_retry_keep_exact_ids() {
        let mut source = geometry();
        let mut assets = StaticMeshAssets::default();
        let mut extracted = ExtractedAssets::default();
        let original = assets.stage(&source, 7, &mut extracted).unwrap();
        let original_id = original.id();
        source.vertices[0] = 11.;
        assert!(!original.matches(&source, 7));
        let changed = assets.stage(&source, 7, &mut extracted).unwrap();
        assert_ne!(original_id, changed.id());
        assert_eq!(original._source.vertices[0], 1.);
        assert_eq!(changed._source.vertices[0], 11.);
        assets.finish_staging();
        let failed_id = changed.id();
        drop(changed);
        assert_eq!(assets.collect_unused(&mut extracted), vec![failed_id]);
        let retry = assets.stage(&source, 7, &mut extracted).unwrap();
        assert_ne!(retry.id(), failed_id);
        assert!(assets.resolve(&source, 7).is_some());
        assert!(assets.resolve(&source, 8).is_none());
        assert!(assets.stage(&source, 8, &mut extracted).is_err());
    }

    #[test]
    fn reused_source_survives_old_view_replacement_until_new_view_adopts_it() {
        let source = geometry();
        let mut assets = StaticMeshAssets::default();
        let mut extracted = ExtractedAssets::default();
        let old_view = assets.stage(&source, 5, &mut extracted).unwrap();
        let id = old_view.id();
        assets.finish_staging();
        extracted = ExtractedAssets::default();
        // The stage caller only records source intent; actual GpuWorld lease
        // adoption occurs later, after earlier views may have been replaced.
        drop(assets.stage(&source, 5, &mut extracted).unwrap());
        drop(old_view);
        assert!(assets.collect_unused(&mut extracted).is_empty());
        let new_view = assets
            .resolve(&source, 5)
            .expect("staged consumer lost its reused source");
        assert_eq!(new_view.id(), id);
        assert!(extracted.extracted.is_empty());
        assert_eq!(assets.stats()["sourceTransfers"], 1);
        assets.finish_staging();
        assert!(assets.collect_unused(&mut extracted).is_empty());
        drop(new_view);
        assert_eq!(assets.collect_unused(&mut extracted), vec![id]);
    }

    #[test]
    fn static_admission_preserves_dynamic_skin_and_empty_owners() {
        let mut source = geometry();
        assert!(eligible(&source));
        source.dynamic = true;
        assert!(!eligible(&source));
        source.dynamic = false;
        source.skin = Some(crate::world_scene::SkinGpu {
            rest: Default::default(),
            palette: Default::default(),
        });
        assert!(!eligible(&source));
        source.skin = None;
        source.indices.clear();
        assert!(!eligible(&source));
    }

    #[test]
    fn failed_preparation_releases_staging_and_retires_before_retry() {
        let source = geometry();
        let mut assets = StaticMeshAssets::default();
        let mut extracted = ExtractedAssets::default();
        let failed_id = assets.stage(&source, 11, &mut extracted).unwrap().id();
        assert!(assets.collect_unused(&mut extracted).is_empty());
        // Model failure before a GpuWorld adopted the temporary lease.
        assets.finish_staging();
        let retry = assets.stage(&source, 11, &mut extracted).unwrap();
        assert_ne!(failed_id, retry.id());
        assert!(extracted.removed.contains(&failed_id));
        assert!(!extracted.removed.contains(&retry.id()));
        assert_eq!(extracted.extracted.len(), 1);
        assert_eq!(extracted.extracted[0].0, retry.id());
        assert!(!extracted.added.contains(&failed_id));
        assets.finish_staging();
        let retry_id = retry.id();
        drop(retry);
        assert_eq!(assets.collect_unused(&mut extracted), vec![retry_id]);
        assert!(assets.collect_unused(&mut extracted).is_empty());
        assert_eq!(assets.stats()["stagingLeases"], 0);
        assert_eq!(assets.stats()["live"], 0);
    }

    #[test]
    fn malformed_source_is_rejected_before_identity_or_upload_staging() {
        let mut source = geometry();
        source.vertex_capacity = 2;
        let mut assets = StaticMeshAssets::default();
        let mut extracted = ExtractedAssets::default();
        assert!(assets.stage(&source, 1, &mut extracted).is_err());
        assert_eq!(assets.len(), 0);
        assert!(extracted.extracted.is_empty());
        assert_eq!(assets.stats()["sourceTransfers"], 0);

        source.vertex_capacity = 5;
        source.indices[0] = 3;
        assert_eq!(
            assets.stage(&source, 1, &mut extracted).err(),
            Some("Native static mesh index outside source vertices")
        );
        assert!(extracted.extracted.is_empty());
        assert_eq!(assets.stats()["sourceTransfers"], 0);
    }

    #[test]
    fn slab_ranges_are_elements_and_draws_never_consume_allocator_padding() {
        assert_eq!(allocation_bytes(17..24, 3, 4, 96).unwrap(), 68..80);
        assert_eq!(allocation_bytes(5..8, 3, 48, 384).unwrap(), 240..384);
        assert!(allocation_bytes(17..19, 3, 4, 96).is_err());
        assert!(allocation_bytes(17..24, 3, 4, 79).is_err());
        assert!(allocation_bytes((u32::MAX - 1)..u32::MAX, 3, 4, u64::MAX).is_err());
        assert!(allocation_bytes(4..8, 1, u64::MAX, u64::MAX).is_err());
    }

    #[test]
    fn slab_draw_preserves_partial_mesh_addresses_and_rejects_overflow() {
        let (indices, base) = slab_draw(17, 24, 3, 3).unwrap();
        assert_eq!(indices, 27..30);
        let vb = allocation_bytes(17..21, 3, VERTEX_BYTES, 21 * VERTEX_BYTES).unwrap();
        let ib = allocation_bytes(24..32, 6, INDEX_BYTES, 32 * INDEX_BYTES).unwrap();
        for ((i, vertex), index) in [2u64, 0, 1].into_iter().enumerate().zip(indices) {
            assert_eq!(
                u64::from(index) * INDEX_BYTES,
                ib.start + (3 + i as u64) * INDEX_BYTES
            );
            assert_eq!(
                (base as u64 + vertex) * VERTEX_BYTES,
                vb.start + vertex * VERTEX_BYTES
            );
        }
        assert!(slab_draw(u32::MAX, 0, 0, 3).is_err());
        assert!(slab_draw(0, u32::MAX, 1, 0).is_err());
        assert!(slab_draw(0, u32::MAX - 1, 0, 3).is_err());
    }

    #[test]
    fn adjacent_meshes_keep_distinct_index_offsets_with_local_draw_ranges() {
        let first_mesh = allocation_bytes(12..24, 9, INDEX_BYTES, 192).unwrap();
        let second_mesh = allocation_bytes(24..36, 6, INDEX_BYTES, 192).unwrap();
        assert_eq!(first_mesh, 48..84);
        assert_eq!(second_mesh, 96..120);

        // Draws within a mesh use local offsets and cannot reach allocator padding.
        assert_eq!(validate_draw_index_range(0, 3, 9), Ok(()));
        assert_eq!(validate_draw_index_range(3, 6, 9), Ok(()));
        assert!(validate_draw_index_range(6, 6, 9).is_err());
        assert!(validate_draw_index_range(u32::MAX, 3, 9).is_err());
    }

    #[test]
    fn retirement_queue_scrub_keeps_unrelated_sources_and_events() {
        let first = AssetId::<Mesh>::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(111),
        };
        let second = AssetId::<Mesh>::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(222),
        };
        let source = geometry();
        let mut queue = ExtractedAssets::<RenderMesh> {
            extracted: vec![
                (first, native_mesh(&source).unwrap()),
                (second, native_mesh(&source).unwrap()),
            ],
            added: [first, second].into_iter().collect(),
            modified: [first, second].into_iter().collect(),
            removed: [first, second].into_iter().collect(),
        };
        scrub_sources(&mut queue, &[first, first]);
        assert_eq!(queue.extracted.len(), 1);
        assert_eq!(queue.extracted[0].0, second);
        for set in [&queue.added, &queue.modified, &queue.removed] {
            assert_eq!(set.len(), 1);
            assert!(set.contains(&second));
        }
        // Idempotent repeated cancellation does not touch another upload.
        scrub_sources(&mut queue, &[first]);
        assert_eq!(queue.extracted.len(), 1);
    }

    #[test]
    fn retirement_without_live_device_only_accepts_an_empty_work_set() {
        let mut world = World::new();
        assert!(retire_sources(&mut world, &[], &[]).is_ok());
        let id = AssetId::<Mesh>::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(123),
        };
        assert!(retire_sources(&mut world, &[id], &[])
            .unwrap_err()
            .contains("missing"));
        assert!(!world.contains_resource::<RenderAssetBytesPerFrameLimiter>());
    }

    #[test]
    fn zero_budget_standard_prepare_discards_cancelled_retry_without_consuming_another() {
        // This exercises Bevy's actual private retry queue through its public
        // system, using a CPU-only RenderAsset. It is not GPU evidence.
        let cancelled = AssetId::<QueueSource>::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(31),
        };
        let retained = AssetId::<QueueSource>::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(32),
        };
        let mut world = World::new();
        world.insert_resource(RenderAssetBytesPerFrameLimiter {
            max_bytes: Some(0),
            bytes_written: 0.into(),
        });
        world.insert_resource(ExtractedAssets::<QueuePrepared> {
            extracted: vec![(cancelled, QueueSource(11)), (retained, QueueSource(22))],
            ..Default::default()
        });
        world.init_resource::<RenderAssets<QueuePrepared>>();
        world.init_resource::<PrepareNextFrameAssets<QueuePrepared>>();
        world
            .run_system_once(prepare_assets::<QueuePrepared>)
            .unwrap();
        assert_eq!(
            world
                .resource::<RenderAssets<QueuePrepared>>()
                .iter()
                .count(),
            0
        );
        world.insert_resource(ExtractedAssets::<QueuePrepared> {
            removed: [cancelled].into_iter().collect(),
            ..Default::default()
        });
        world
            .run_system_once(prepare_assets::<QueuePrepared>)
            .unwrap();
        assert_eq!(
            world
                .resource::<RenderAssets<QueuePrepared>>()
                .iter()
                .count(),
            0
        );
        world.insert_resource(ExtractedAssets::<QueuePrepared>::default());
        world
            .resource_mut::<RenderAssetBytesPerFrameLimiter>()
            .max_bytes = None;
        world
            .run_system_once(prepare_assets::<QueuePrepared>)
            .unwrap();
        let prepared = world.resource::<RenderAssets<QueuePrepared>>();
        assert!(prepared.get(cancelled).is_none());
        assert_eq!(prepared.get(retained).unwrap().0, 22);
    }

    #[test]
    fn fixed_slab_policy_has_no_capacity_growth_interval() {
        let mut settings = fixed_slab_settings();
        assert!(fixed_slabs(&settings));
        assert_eq!(settings.min_slab_size, 1024 * 1024);
        assert_eq!(settings.min_slab_size, settings.max_slab_size);
        assert_eq!(settings.large_threshold, settings.max_slab_size);
        assert!(!fixed_slabs(&MeshAllocatorSettings::default()));
        settings.max_slab_size += 4;
        assert!(!fixed_slabs(&settings));
    }

    #[test]
    fn device_retirement_does_not_reuse_an_old_source_generation() {
        let source = geometry();
        let mut assets = StaticMeshAssets::default();
        let mut extracted = ExtractedAssets::default();
        let old = assets.stage(&source, 3, &mut extracted).unwrap();
        assets.finish_staging();
        // The production device owner retires actual Bevy GPU collections
        // first. This assertion covers only the surviving CPU identity layer.
        assets.clear();
        assert!(assets.resolve(&source, 3).is_none());
        let current = assets.stage(&source, 4, &mut extracted).unwrap();
        assert_ne!(old.id(), current.id());
        assert!(!old.matches(&source, 4));
        assert!(current.matches(&source, 4));
        drop(old);
        assert!(assets.collect_unused(&mut extracted).is_empty());
        assert!(!extracted.removed.contains(&current.id()));
    }
}

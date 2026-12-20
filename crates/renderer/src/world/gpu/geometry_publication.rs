//! Accepted upload-prefix bytes owned by one fixed GpuWorld/buffer generation.
use std::collections::BTreeMap;

const BYTE_LIMIT: usize = 2 * 1024 * 1024;
const ROW_LIMIT: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
struct AcceptedRevision {
    columns: [Option<u64>; 2],
    bytes: usize,
    capacity: u64,
}
pub(super) struct UploadCache {
    rows: BTreeMap<(usize, u8), Vec<u8>>,
    touched: BTreeMap<(usize, u8), u64>,
    order: BTreeMap<u64, (usize, u8)>,
    clock: u64,
    revisions: BTreeMap<(usize, u8), AcceptedRevision>,
    bytes: usize,
    byte_limit: usize,
    row_limit: usize,
}
impl Default for UploadCache {
    fn default() -> Self {
        Self {
            rows: BTreeMap::new(),
            touched: BTreeMap::new(),
            order: BTreeMap::new(),
            clock: 0,
            revisions: BTreeMap::new(),
            bytes: 0,
            byte_limit: BYTE_LIMIT,
            row_limit: ROW_LIMIT,
        }
    }
}
impl UploadCache {
    fn touch(&mut self, key: (usize, u8)) {
        self.clock += 1;
        if let Some(previous) = self.touched.insert(key, self.clock) {
            self.order.remove(&previous);
        }
        self.order.insert(self.clock, key);
    }
    fn eligible_len(&self, bytes: usize, capacity: u64) -> bool {
        bytes != 0
            && bytes % 4 == 0
            && bytes as u64 <= capacity
            && bytes <= self.byte_limit
            && self.row_limit != 0
    }
    fn eligible(&self, input: &[u8], capacity: u64) -> bool {
        self.eligible_len(input.len(), capacity)
    }
    /// This cache belongs to one fixed GpuWorld/buffer generation. The caller
    /// must retain original geometry capacity checks before this pure fastpath.
    /// A saturated/unknown column stamp always uses the exact-byte fallback.
    pub(super) fn matches_revision(
        &mut self,
        geometry: usize,
        kind: u8,
        columns: [Option<u64>; 2],
        bytes: usize,
        capacity: u64,
    ) -> bool {
        let hit = self.eligible_len(bytes, capacity)
            && columns.iter().all(Option::is_some)
            && self
                .rows
                .get(&(geometry, kind))
                .is_some_and(|row| row.len() == bytes)
            && self.revisions.get(&(geometry, kind))
                == Some(&AcceptedRevision {
                    columns,
                    bytes,
                    capacity,
                });
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::upload_revision_lookup(kind, hit);
        if hit {
            self.touch((geometry, kind));
        }
        hit
    }
    /// Commit only after the original queue write returned or the exact-byte
    /// fallback proved equality with that accepted prefix. There is no pending
    /// revision acceptance before a write or after a rejected later geometry.
    pub(super) fn accept_revision(
        &mut self,
        geometry: usize,
        kind: u8,
        columns: [Option<u64>; 2],
        bytes: usize,
        capacity: u64,
    ) {
        let key = (geometry, kind);
        self.revisions.remove(&key);
        if self.eligible_len(bytes, capacity)
            && columns.iter().all(Option::is_some)
            && self.rows.get(&key).is_some_and(|row| row.len() == bytes)
        {
            self.revisions.insert(
                key,
                AcceptedRevision {
                    columns,
                    bytes,
                    capacity,
                },
            );
        }
    }
    pub(super) fn matches(
        &mut self,
        geometry: usize,
        kind: u8,
        input: &[u8],
        capacity: u64,
    ) -> bool {
        let hit = self.eligible(input, capacity)
            && self
                .rows
                .get(&(geometry, kind))
                .is_some_and(|old| old == input);
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::upload_byte_fallback(kind, hit);
        if hit {
            self.touch((geometry, kind));
        }
        hit
    }
    /// Call only after the original queue write returned. A later geometry
    /// rejection does not undo an earlier accepted GPU-prefix write.
    pub(super) fn accept(&mut self, geometry: usize, kind: u8, input: &[u8], capacity: u64) {
        // A zero-byte queue write cannot change any previous GPU prefix.
        if input.is_empty() {
            return;
        }
        let key = (geometry, kind);
        self.revisions.remove(&key);
        if let Some(stamp) = self.touched.remove(&key) {
            self.order.remove(&stamp);
        }
        let mut old = self.rows.remove(&key).unwrap_or_default();
        self.bytes -= old.capacity();
        // Even an uncacheable accepted write invalidates an older cached prefix.
        // Invalid writes also remain uncached, so repeated validation is retained.
        if !self.eligible(input, capacity) {
            return;
        }
        if old.capacity() < input.len() {
            old = Vec::with_capacity(input.len());
        }
        if old.capacity() > self.byte_limit {
            return;
        }
        while old.capacity() > self.byte_limit - self.bytes || self.rows.len() >= self.row_limit {
            let (_, id) = self.order.pop_first().unwrap();
            self.bytes -= self.rows.remove(&id).unwrap().capacity();
            self.revisions.remove(&id);
            self.touched.remove(&id);
        }
        old.clear();
        old.extend_from_slice(input);
        self.bytes += old.capacity();
        self.rows.insert(key, old);
        self.touch(key);
    }
}

#[cfg(test)]
mod tests {
    use super::UploadCache;

    #[cfg(feature = "diagnostics")]
    #[test]
    fn diagnostic_lookups_distinguish_revision_misses_from_executed_byte_fallbacks() {
        let mut cache = UploadCache::default();
        let revision = [Some(1), Some(2)];
        let read = || {
            let counters: serde_json::Value =
                serde_json::from_str(&crate::diagnostics::counters()).unwrap();
            counters["uploadCache"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["kind"] == "dynamicVertex")
                .unwrap()
                .clone()
        };
        crate::diagnostics::enable(false);
        assert!(!cache.matches_revision(0, 1, revision, 8, 16));
        assert!(!cache.matches(0, 1, &[7; 8], 16));
        assert_eq!(read()["revisionRequests"], 0);
        assert_eq!(read()["byteFallbackRequests"], 0);
        crate::diagnostics::enable(true);
        assert!(!cache.matches_revision(0, 1, revision, 8, 16));
        // A rejected later geometry need not execute a fallback after a miss.
        let first = read();
        assert_eq!(first["revisionRequests"], 1);
        assert_eq!(first["revisionHits"], 0);
        assert_eq!(first["byteFallbackRequests"], 0);
        assert!(!cache.matches(0, 1, &[7; 8], 16));
        cache.accept(0, 1, &[7; 8], 16);
        cache.accept_revision(0, 1, revision, 8, 16);
        assert!(cache.matches_revision(0, 1, revision, 8, 16));
        // A conservative mutable access changes the revision even when its
        // byte prefix is identical; count the real fallback lookup separately.
        assert!(!cache.matches_revision(0, 1, [Some(3), Some(2)], 8, 16));
        assert!(cache.matches(0, 1, &[7; 8], 16));
        let observed = read();
        assert_eq!(observed["revisionRequests"], 3);
        assert_eq!(observed["revisionHits"], 1);
        assert_eq!(observed["byteFallbackRequests"], 2);
        assert_eq!(observed["byteFallbackHits"], 1);
        crate::diagnostics::enable(false);
    }

    #[test]
    fn producer_revisions_require_an_accepted_prefix_and_exact_shape() {
        let mut cache = UploadCache::default();
        let revision = [Some(10), Some(20)];
        assert!(!cache.matches_revision(3, 1, revision, 8, 16));
        // A pending ticket cannot be accepted without original byte evidence.
        cache.accept_revision(3, 1, revision, 8, 16);
        assert!(!cache.matches_revision(3, 1, revision, 8, 16));
        cache.accept(3, 1, &[1; 8], 16);
        assert!(!cache.matches_revision(3, 1, revision, 8, 16));
        cache.accept_revision(3, 1, revision, 8, 16);
        assert!(cache.matches_revision(3, 1, revision, 8, 16));
        assert!(!cache.matches_revision(4, 1, revision, 8, 16));
        assert!(!cache.matches_revision(3, 2, revision, 8, 16));
        assert!(!cache.matches_revision(3, 1, [Some(11), Some(20)], 8, 16));
        assert!(!cache.matches_revision(3, 1, [Some(10), None], 8, 16));
        assert!(!cache.matches_revision(3, 1, revision, 4, 16));
        assert!(!cache.matches_revision(3, 1, revision, 8, 32));
        assert!(!cache.matches_revision(3, 1, revision, 8, 4));
        assert!(!cache.matches_revision(3, 1, revision, 0, 16));
        assert!(!cache.matches_revision(3, 1, revision, 3, 16));
    }
    #[test]
    fn changed_noop_revision_can_accept_existing_exact_bytes_but_not_pending_writes() {
        let mut cache = UploadCache::default();
        let old = [Some(1), Some(2)];
        let next = [Some(3), Some(2)];
        cache.accept(0, 1, &[9; 8], 16);
        cache.accept_revision(0, 1, old, 8, 16);
        assert!(!cache.matches_revision(0, 1, next, 8, 16));
        assert!(cache.matches(0, 1, &[9; 8], 16));
        cache.accept_revision(0, 1, next, 8, 16);
        assert!(cache.matches_revision(0, 1, next, 8, 16));
        assert!(!cache.matches_revision(0, 1, old, 8, 16));
        // An earlier accepted write remains committed if a later geometry
        // fails validation. The later geometry never accepts a revision.
        assert!(!cache.matches(1, 2, &[1; 8], 4));
        assert!(cache.matches_revision(0, 1, next, 8, 16));
        assert!(!cache.matches_revision(1, 2, [Some(4), Some(0)], 8, 4));
        cache.accept(0, 1, &[8; 4], 16);
        assert!(!cache.matches_revision(0, 1, next, 8, 16));
        assert!(!cache.matches_revision(0, 1, next, 4, 16));
        cache.accept_revision(0, 1, [Some(5), Some(2)], 4, 16);
        assert!(cache.matches_revision(0, 1, [Some(5), Some(2)], 4, 16));
    }
    #[test]
    fn revision_cache_eviction_invalid_unknown_and_recovery_keep_byte_fallback() {
        let mut cache = UploadCache {
            byte_limit: 16,
            row_limit: 2,
            ..UploadCache::default()
        };
        let version = [Some(1), Some(0)];
        for geometry in 0..3 {
            cache.accept(geometry, 2, &[geometry as u8; 8], 32);
            cache.accept_revision(geometry, 2, version, 8, 32);
        }
        assert!(!cache.matches_revision(0, 2, version, 8, 32));
        assert!(cache.matches_revision(2, 2, version, 8, 32));
        assert_eq!(cache.revisions.len(), 2);
        cache.accept_revision(2, 2, [None, Some(0)], 8, 32);
        assert!(!cache.matches_revision(2, 2, version, 8, 32));
        assert!(cache.matches(2, 2, &[2; 8], 32));
        cache.accept_revision(2, 2, version, 8, 32);
        cache.accept(2, 2, &[5; 20], 32);
        assert!(!cache.matches_revision(2, 2, version, 8, 32));
        assert!(cache.matches_revision(1, 2, version, 8, 32));
        // Device/buffer owner replacement starts with neither byte nor stamp.
        let mut restored = UploadCache::default();
        assert!(!restored.matches_revision(2, 2, version, 8, 32));
        assert!(!restored.matches(2, 2, &[2; 8], 32));
    }

    #[test]
    fn accepted_bytes_preserve_signed_zero_nan_payload_and_buffer_identity() {
        let mut cache = UploadCache::default();
        let bytes = [0., -0., f32::from_bits(0x7fc00042)]
            .iter()
            .flat_map(|v| v.to_ne_bytes())
            .collect::<Vec<_>>();
        assert!(!cache.matches(3, 1, &bytes, 64));
        cache.accept(3, 1, &bytes, 64);
        assert!(cache.matches(3, 1, &bytes, 64));
        assert!(!cache.matches(4, 1, &bytes, 64));
        assert!(!cache.matches(3, 2, &bytes, 64));
        let mut changed = bytes.clone();
        changed[4..8].copy_from_slice(&0f32.to_ne_bytes());
        assert!(!cache.matches(3, 1, &changed, 64));
        changed[4..8].copy_from_slice(&(-0f32).to_ne_bytes());
        changed[8..12].copy_from_slice(&f32::from_bits(0x7fc00043).to_ne_bytes());
        assert!(!cache.matches(3, 1, &changed, 64));
    }

    #[test]
    fn accepted_prefix_shrink_grow_and_zero_write_match_original_gpu_contents() {
        let mut cache = UploadCache::default();
        let mut gpu = [0u8; 32];
        let first = [1u8; 16];
        let smaller = [7u8; 4];
        for input in [&first[..], &smaller[..], &first[..]] {
            assert!(!cache.matches(1, 2, input, gpu.len() as u64));
            gpu[..input.len()].copy_from_slice(input);
            cache.accept(1, 2, input, gpu.len() as u64);
            assert_eq!(&gpu[..input.len()], input);
        }
        cache.accept(1, 2, &[], gpu.len() as u64);
        assert!(!cache.matches(1, 2, &[], gpu.len() as u64));
        assert!(cache.matches(1, 2, &first, gpu.len() as u64));
    }

    #[test]
    fn revision_and_byte_hits_keep_hot_prefixes() {
        let mut cache = UploadCache {
            byte_limit: 16,
            row_limit: 2,
            ..UploadCache::default()
        };
        let stamp = [Some(1), Some(1)];
        cache.accept(0, 1, &[1; 8], 16);
        cache.accept_revision(0, 1, stamp, 8, 16);
        for i in 1..100 {
            if i % 2 == 0 {
                assert!(cache.matches_revision(0, 1, stamp, 8, 16));
            } else {
                assert!(cache.matches(0, 1, &[1; 8], 16));
            }
            cache.accept(i, 1, &[2; 8], 16);
            assert_eq!(cache.bytes, 16);
            assert_eq!(cache.order.len(), 2);
        }
    }

    #[test]
    fn actual_capacity_and_entry_budget_rollover_never_retain_stale_prefix() {
        let mut cache = UploadCache {
            byte_limit: 16,
            row_limit: 2,
            ..UploadCache::default()
        };
        cache.accept(0, 1, &[1; 8], 64);
        cache.accept(1, 1, &[2; 8], 64);
        assert_eq!(cache.bytes, 16);
        cache.accept(2, 1, &[3; 8], 64);
        assert_eq!(cache.bytes, 16);
        assert!(!cache.matches(0, 1, &[1; 8], 64));
        assert!(cache.matches(2, 1, &[3; 8], 64));
        // This write is valid for the GPU but too large for retained storage.
        cache.accept(2, 1, &[9; 20], 64);
        assert!(!cache.matches(2, 1, &[3; 8], 64));
        assert_eq!(cache.bytes, 8);
        cache.byte_limit = 64;
        for index in 0..3 {
            cache.accept(index, 2, &[index as u8; 4], 64);
        }
        assert_eq!(cache.rows.len(), 2);
        assert_eq!(
            cache.bytes,
            cache.rows.values().map(Vec::capacity).sum::<usize>()
        );
        assert!(cache.bytes <= cache.byte_limit);
    }

    #[test]
    fn invalid_inputs_repeat_and_later_failure_keeps_only_already_written_prefixes() {
        let mut cache = UploadCache::default();
        cache.accept(0, 1, &[1; 8], 16);
        // A later geometry's capacity error executes no write or cache commit.
        assert!(cache.matches(0, 1, &[1; 8], 16));
        assert!(!cache.matches(1, 2, &[2; 8], 4));
        cache.accept(1, 2, &[2; 8], 4);
        assert!(!cache.matches(1, 2, &[2; 8], 4));
        cache.accept(1, 2, &[2; 3], 16);
        assert!(!cache.matches(1, 2, &[2; 3], 16));
        let mut recovered_owner = UploadCache::default();
        assert!(!recovered_owner.matches(0, 1, &[1; 8], 16));
    }
}

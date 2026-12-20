//! Replies belong to the traversal until publication. Only completed frames
//! compete for history space. Neither eviction nor invalidation edits a snapshot.
use super::*;

const HISTORY_BYTES: usize = 16 * 1024 * 1024;
const HISTORY_ROWS: usize = 1024;
pub(super) const FRAME_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone)]
struct Entry {
    blocks: Arc<Vec<Batch>>,
    allocations: Arc<[u32]>,
    bytes: usize,
    last_used: u32,
}

#[derive(Clone, Default)]
pub(super) struct Rasters {
    history: BTreeMap<String, Entry>,
    pending: BTreeMap<String, Entry>,
    bytes: usize,
    pending_bytes: usize,
}

impl Rasters {
    pub fn get(&mut self, key: &str, version: u32) -> Option<&[Batch]> {
        let entry = self
            .pending
            .get_mut(key)
            .or_else(|| self.history.get_mut(key))?;
        entry.last_used = version;
        Some(&entry.blocks)
    }

    pub fn stage(&mut self, key: String, blocks: Vec<Batch>, allocations: Vec<u32>) -> Result<()> {
        let bytes = blocks.iter().map(|b| b.bytes.len()).sum::<usize>();
        if bytes > FRAME_BYTES - self.pending_bytes {
            return Err("UI pending-frame budget".into());
        }
        if self.pending.contains_key(&key) {
            return Err("Duplicate UI raster response".into());
        }
        self.pending_bytes += bytes;
        self.pending.insert(
            key,
            Entry {
                blocks: Arc::new(blocks),
                allocations: allocations.into(),
                bytes,
                last_used: 0,
            },
        );
        Ok(())
    }

    pub fn prune(&mut self, live: &BTreeSet<String>) {
        self.pending.retain(|key, entry| {
            if live.contains(key) {
                return true;
            }
            self.pending_bytes -= entry.bytes;
            false
        });
    }

    pub fn publish(&mut self) {
        self.pending_bytes = 0;
        for (key, entry) in std::mem::take(&mut self.pending) {
            if entry.bytes > HISTORY_BYTES {
                continue;
            }
            self.bytes += entry.bytes;
            if let Some(old) = self.history.insert(key, entry) {
                self.bytes -= old.bytes;
            }
        }
        if self.history.len() <= HISTORY_ROWS && self.bytes <= HISTORY_BYTES {
            return;
        }
        let mut cold: Vec<_> = self
            .history
            .iter()
            .map(|(k, v)| (v.last_used, k.clone()))
            .collect();
        cold.sort_unstable();
        for (_, key) in cold {
            if self.history.len() <= HISTORY_ROWS && self.bytes <= HISTORY_BYTES {
                break;
            }
            self.bytes -= self.history.remove(&key).unwrap().bytes;
        }
    }

    pub fn invalidate(&mut self, invalid: &BTreeSet<u32>) -> bool {
        let mut changed = false;
        for (table, bytes) in [
            (&mut self.history, &mut self.bytes),
            (&mut self.pending, &mut self.pending_bytes),
        ] {
            table.retain(|_, entry| {
                if !entry.allocations.iter().any(|id| invalid.contains(id)) {
                    return true;
                }
                *bytes -= entry.bytes;
                changed = true;
                false
            });
        }
        changed
    }

    pub fn len(&self) -> usize {
        self.history.len() + self.pending.len()
    }

    #[cfg(test)]
    pub fn insert(&mut self, key: String, blocks: Arc<Vec<Batch>>) {
        self.stage(key, Arc::unwrap_or_clone(blocks), vec![])
            .unwrap();
        self.publish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_rows_can_exceed_history_and_publish_without_displacing_a_hot_hit() {
        for n in [1023, 1024, 1025] {
            let mut cache = Rasters::default();
            for i in 0..n {
                cache.stage(i.to_string(), vec![], vec![]).unwrap();
            }
            for i in 0..n {
                assert!(cache.get(&i.to_string(), 1).is_some());
            }
            cache.publish();
            assert_eq!(cache.len(), n.min(HISTORY_ROWS));
            for frame in 2..12 {
                assert!(cache.get("5", frame).is_some());
                cache.stage(format!("cold{frame}"), vec![], vec![]).unwrap();
                cache.publish();
            }
        }
    }

    #[test]
    fn byte_limits_apply_separately_to_pending_and_history() {
        let block = |size| {
            vec![Batch {
                image: 7,
                premultiplied: 0,
                depth: QuadDepth::None,
                bytes: vec![0; size],
            }]
        };
        for n in [HISTORY_BYTES - 128, HISTORY_BYTES, HISTORY_BYTES + 128] {
            let mut cache = Rasters::default();
            cache.stage("big".into(), block(n), vec![7]).unwrap();
            assert_eq!(cache.get("big", 1).unwrap()[0].bytes.len(), n);
            cache.publish();
            assert_eq!(cache.bytes, if n > HISTORY_BYTES { 0 } else { n });
            assert_eq!(cache.invalidate(&BTreeSet::from([7])), n <= HISTORY_BYTES);
            assert_eq!(cache.bytes, 0);
        }
        let mut cache = Rasters::default();
        cache
            .stage("full".into(), block(FRAME_BYTES), vec![1])
            .unwrap();
        assert!(cache.stage("extra".into(), block(128), vec![]).is_err());
        assert!(cache.invalidate(&BTreeSet::from([1])));
        assert_eq!(cache.pending_bytes, 0);
    }
}

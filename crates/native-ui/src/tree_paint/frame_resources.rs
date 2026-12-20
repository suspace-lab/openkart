//! Descriptor residency follows the current paint traversal. Published snapshots
//! own their quads; dropping a cold descriptor never retires its GPU allocation.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(super) struct FrameResources<T> {
    values: BTreeMap<String, T>,
    used: BTreeSet<String>,
}

impl<T> Default for FrameResources<T> {
    fn default() -> Self {
        Self {
            values: BTreeMap::new(),
            used: BTreeSet::new(),
        }
    }
}

impl<T> FrameResources<T> {
    pub(super) fn values(&self) -> impl Iterator<Item = &T> {
        self.values.values()
    }
    pub(super) fn begin(&mut self) {
        self.used.clear();
    }
    pub(super) fn finish(&mut self) {
        let used = &self.used;
        self.values.retain(|key, _| used.contains(key));
    }
    pub(super) fn get(&mut self, key: &str) -> Option<&T> {
        self.used.insert(key.to_owned());
        self.values.get(key)
    }
    pub(super) fn insert(&mut self, key: String, value: T) {
        self.values.insert(key, value);
    }
    pub(super) fn contains_key(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }
    pub(super) fn len(&self) -> usize {
        self.values.len()
    }
    pub(super) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub(super) fn retain(&mut self, mut keep: impl FnMut(&String, &mut T) -> bool) {
        self.values.retain(|key, value| keep(key, value));
    }
    pub(super) fn clear(&mut self) {
        self.values.clear();
        self.used.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn many_colors_and_page_changes_do_not_consume_the_live_source_budget() {
        let mut sources = FrameResources::default();
        for frame in 0..5000 {
            sources.begin();
            assert_eq!(sources.get("skin").copied(), (frame != 0).then_some(1));
            let key = format!("@solid:{frame}");
            assert!(sources.get(&key).is_none());
            sources.finish();
            sources.insert("skin".into(), 1);
            sources.insert(key, frame);
            assert_eq!(sources.len(), 2);
        }
    }
    #[test]
    fn missing_requests_keep_their_usage_and_failed_frames_do_not_prune() {
        let mut sources = FrameResources::default();
        sources.insert("old".into(), 1);
        sources.begin();
        assert!(sources.get("new").is_none());
        // A failed traversal does not call finish: accepted descriptors survive.
        assert!(sources.contains_key("old"));
        sources.begin();
        sources.get("new");
        sources.finish();
        sources.insert("new".into(), 2);
        sources.begin();
        assert_eq!(sources.get("new"), Some(&2));
        sources.finish();
        sources.retain(|_, allocation| *allocation != 2);
        assert_eq!(sources.len(), 0);
        sources.clear();
    }
}

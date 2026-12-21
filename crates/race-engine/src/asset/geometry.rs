#[derive(Clone)]
pub struct SkinGpu {
    pub rest: AssetColumns<f32>,
    pub palette: AssetColumns<f32>,
}
#[derive(Clone)]
pub struct Geometry {
    pub skin: Option<SkinGpu>,
    pub normals: AssetColumns<f32>,
    pub dynamic: bool,
    pub vertex_capacity: usize,
    pub index_capacity: usize,
    pub vertices: AssetColumns<f32>,
    pub indices: AssetColumns<u32>,
    /// Original triangles for light-space rendering when the camera pass rewrites indices.
    pub unculled_indices: Option<std::sync::Arc<[u32]>>,
}
/// Immutable asset columns are shared by clone. The first instance write gets
/// its own allocation, so morph/skin/FX edits cannot change another instance.
#[derive(Clone, Debug)]
pub struct AssetColumns<T>(std::sync::Arc<Vec<T>>, Option<u64>);
static NEXT_COLUMN_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
#[allow(deprecated)] // fetch_update also supports the declared Rust 1.91 baseline.
pub(crate) fn next_column_revision(counter: &std::sync::atomic::AtomicU64) -> Option<u64> {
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

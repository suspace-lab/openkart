//! Thread-local resource handles. A retained asset shares its immutable graph
//! but has an independent handle and contributes no additional source bytes.
use crate::{RuntimeError, RuntimeErrorExt};
use openkart_resources::{asset_graph::AssetGraph, Result};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    marker::PhantomData,
    num::NonZeroU32,
    rc::Rc,
    sync::Arc,
};

// Lifetime belongs to the explicit native scene/resource owner; callers must
// release/free it on failure and disposal. No host finalization is required.
thread_local! {
    static NEXT_ASSET: Cell<u32> = const { Cell::new(1) };
    static ASSETS: RefCell<BTreeMap<u32, (Arc<AssetGraph>, usize)>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn asset_graph(handle: u32) -> Result<Arc<AssetGraph>> {
    ASSETS
        .with(|assets| assets.borrow().get(&handle).map(|entry| entry.0.clone()))
        .ok_or_else(|| "Stale native resource handle".into())
}

fn next_handle() -> std::result::Result<u32, RuntimeError> {
    NEXT_ASSET.with(|next| {
        let handle = next.get();
        let next_id = handle
            .checked_add(1)
            .ok_or_else(|| RuntimeError::message("Native resource handle space exhausted"))?;
        next.set(next_id);
        Ok(handle)
    })
}

/// IDs are local to a thread. Share the graph via `Arc` and register it
/// separately on each thread that needs a handle.
///
/// ```compile_fail,E0277
/// fn require_send<T: Send>() {}
/// require_send::<openkart_race_core::registry::Lease>();
/// ```
/// ```compile_fail,E0277
/// fn require_sync<T: Sync>() {}
/// require_sync::<openkart_race_core::registry::Lease>();
/// ```
pub struct Lease {
    id: NonZeroU32,
    _thread: PhantomData<Rc<()>>,
}

impl Lease {
    pub fn register(
        graph: &Arc<AssetGraph>,
        source_bytes: usize,
    ) -> std::result::Result<Self, RuntimeError> {
        let id = next_handle()?;
        ASSETS.with(|assets| {
            assets
                .borrow_mut()
                .insert(id, (graph.clone(), source_bytes))
        });
        Ok(Self {
            id: NonZeroU32::new(id).expect("asset ids start at one"),
            _thread: PhantomData,
        })
    }

    pub fn id(&self) -> u32 {
        self.id.get()
    }

    pub fn replace(&mut self, graph: &Arc<AssetGraph>) {
        ASSETS.with(|assets| {
            assets
                .borrow_mut()
                .get_mut(&self.id())
                .expect("live asset lease")
                .0 = graph.clone();
        });
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        ASSETS.with(|assets| assets.borrow_mut().remove(&self.id()));
    }
}

/// Counts only: source byte sum is parsed input volume, not resident allocation.
pub fn resource_asset_stats() -> Vec<f64> {
    ASSETS.with(|assets| {
        let assets = assets.borrow();
        vec![
            assets.len() as f64,
            assets.values().map(|entry| entry.1).sum::<usize>() as f64,
            assets
                .values()
                .map(|entry| entry.0.object_ids().len())
                .sum::<usize>() as f64,
            assets
                .values()
                .map(|entry| entry.0.fields_view().len())
                .sum::<usize>() as f64,
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_id_on_another_thread_has_an_independent_lease() {
        std::thread::spawn(|| {
            let graph = Arc::new(AssetGraph {
                root: serde_json::json!({}),
                objects: Default::default(),
                fields: Default::default(),
                base: None,
                road_records: Default::default(),
            });
            let owner = Lease::register(&graph, 1).unwrap();
            let shared = graph.clone();
            let id = std::thread::spawn(move || {
                let mut local = Lease::register(&shared, 0).unwrap();
                let id = local.id();
                assert!(Arc::ptr_eq(&asset_graph(id).unwrap(), &shared));
                let replacement = Arc::new(AssetGraph::derived(&shared));
                local.replace(&replacement);
                assert!(Arc::ptr_eq(&asset_graph(id).unwrap(), &replacement));
                drop(local);
                assert!(asset_graph(id).is_err());
                id
            })
            .join()
            .unwrap();
            assert_eq!(owner.id(), id);
            assert!(Arc::ptr_eq(&asset_graph(id).unwrap(), &graph));
        })
        .join()
        .unwrap();
    }
}

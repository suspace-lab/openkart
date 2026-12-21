//! Thread-local resource handles. A retained asset shares its immutable graph
//! but has an independent handle and contributes no additional source bytes.
use crate::{RuntimeError, RuntimeErrorExt};
use openkart_resources::{asset_graph::AssetGraph, Result};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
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

/// Keep this lease on the thread that admitted the graph.
pub struct Lease(std::num::NonZeroU32);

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
        Ok(Self(
            std::num::NonZeroU32::new(id).expect("asset ids start at one"),
        ))
    }

    pub fn id(&self) -> u32 {
        self.0.get()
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

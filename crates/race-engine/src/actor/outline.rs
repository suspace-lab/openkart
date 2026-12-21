//! Original face classification, edge linking and outline strip expansion.
#[cfg(feature = "desktop")]
use crate::actor_math::{f, Reader};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutlineOverride {
    pub selector: u32,
    pub center: u32,
    pub outer: Option<u32>,
}

#[cfg(feature = "desktop")]
include!("outline_mesh.rs");

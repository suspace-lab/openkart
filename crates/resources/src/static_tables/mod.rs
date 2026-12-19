//! Clean-room static driving-parameter descriptors.
//!
//! The tables in this module are authored parameter descriptors owned by the
//! open-source runtime: they contain only driving scalar values keyed by
//! clean-room channel and speed identifiers. They are not derived from any
//! proprietary catalog, launcher, or client memory layout.
pub mod speed_baselines;

pub mod p3563_footprint;

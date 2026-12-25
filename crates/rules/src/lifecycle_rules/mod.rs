//! CPU race objectives and shared access to the simulation during a mode step.
pub mod challenger;
pub mod checkpoint;
pub mod knockout;
pub mod pursuit;

/// Numerical state shared by driving modes, license targets and item commands.
pub trait ModeBuffer {
    fn buffer(
        &mut self,
        domain: u32,
        kind: u32,
        id: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> openkart_simulation::app_runtime::Result<Vec<f64>>;
}

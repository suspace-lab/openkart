//! Route race output to resident effect owners in the host world.
use super::Deliveries;
use crate::{engine_frame::Revision, process_fx::FxOwners, RuntimeError};
pub(super) use openkart_race_core::delivery::Pending;
use openkart_simulation::app_runtime as core;

impl Deliveries {
    // Both encoders must retain one-shot output even if reading bindings fails.
    pub(super) fn stage(&mut self, session: u32, race: u32, generation: u32, rows: &[[f64; 6]]) {
        let pending = self.0.entry((session, race)).or_default();
        pending.rebase(generation);
        pending.stage(rows, Vec::new());
    }

    pub(super) fn route(
        &mut self,
        session: u32,
        race: u32,
        expired: Vec<u32>,
        effects: &mut FxOwners,
    ) -> Result<&Pending, RuntimeError> {
        let pending = self.0.entry((session, race)).or_default();
        pending.stage(&[], expired);
        pending.route(|rows, expired| {
            let triggers = rows
                .iter()
                .filter(|row| row[0] == 5.)
                .map(|row| (core::number_word(row[2]), row[1]))
                .collect::<Vec<_>>();
            effects.event_driver_frame(session, &triggers, expired)
        })?;
        Ok(pending)
    }

    pub(super) fn seal(&mut self, session: u32, race: u32, revision: Revision) {
        if let Some(pending) = self.0.get_mut(&(session, race)) {
            pending.seal([revision.generation, revision.simulation]);
        }
    }
}

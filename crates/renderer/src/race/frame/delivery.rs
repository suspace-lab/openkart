//! Pending one-shot output survives a failed projection without replaying physics.
//! Routing to a resident effect owner and returning a host envelope are separate
//! acknowledgements: successful resident routing must never be performed twice.
use super::Deliveries;
use crate::{engine_frame::Revision, process_fx::FxOwners, RuntimeError};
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

#[derive(Default)]
pub(super) struct Pending {
    batches: Vec<Batch>,
    encoded: std::collections::BTreeSet<[u32; 2]>,
    generation: Option<u32>,
}
struct Batch {
    effects: Vec<[f64; 6]>,
    expired: Vec<u32>,
    routed: bool,
    host: Option<[u32; 2]>,
}
impl Pending {
    pub fn rebase(&mut self, generation: u32) {
        if self.generation != Some(generation) {
            self.batches.clear();
            self.encoded.clear();
            self.generation = Some(generation);
        }
    }
    pub fn stage(&mut self, effects: &[[f64; 6]], expired: Vec<u32>) {
        if !effects.is_empty() || !expired.is_empty() {
            self.batches.push(Batch {
                effects: effects.to_vec(),
                expired,
                routed: false,
                host: None,
            });
        }
    }
    pub fn route<E>(
        &mut self,
        mut send: impl FnMut(&[[f64; 6]], &[u32]) -> Result<bool, E>,
    ) -> Result<(), E> {
        for batch in &mut self.batches {
            if !batch.routed && batch.host.is_none() {
                batch.routed = send(&batch.effects, &batch.expired)?;
            }
        }
        Ok(())
    }
    pub fn effects(&self) -> impl Iterator<Item = (&[f64; 6], bool)> {
        self.batches
            .iter()
            .filter(|batch| batch.host.is_none())
            .flat_map(|batch| batch.effects.iter().map(move |row| (row, batch.routed)))
    }
    pub fn expired(&self) -> impl Iterator<Item = u32> + '_ {
        self.batches
            .iter()
            .filter(|batch| !batch.routed && batch.host.is_none())
            .flat_map(|batch| batch.expired.iter().copied())
    }
    pub fn seal(&mut self, ticket: [u32; 2]) {
        for batch in &mut self.batches {
            if batch.host.is_none() {
                batch.host = Some(ticket);
            }
        }
        self.encoded.insert(ticket);
    }
    pub fn acknowledge(&mut self, ticket: [u32; 2]) -> bool {
        if !self.encoded.remove(&ticket) {
            return false;
        }
        self.batches.retain(|batch| batch.host != Some(ticket));
        true
    }
    pub fn reject(&mut self, ticket: [u32; 2]) -> bool {
        if !self.encoded.remove(&ticket) {
            return false;
        }
        for batch in &mut self.batches {
            if batch.host == Some(ticket) {
                batch.host = None;
            }
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_later_batch_retains_events_but_does_not_repeat_successful_routing() {
        let mut pending = Pending::default();
        pending.stage(&[[5., 10., 1., 0., 0., 0.]], vec![7]);
        pending.stage(&[[5., 11., 2., 0., 0., 0.]], vec![8]);
        let mut calls = 0;
        assert_eq!(
            pending.route(|_, _| {
                calls += 1;
                if calls == 2 {
                    Err("fixture")
                } else {
                    Ok(true)
                }
            }),
            Err("fixture")
        );
        assert_eq!(pending.expired().collect::<Vec<_>>(), vec![8]);
        let mut retried = Vec::new();
        pending
            .route::<()>(|rows, expired| {
                retried.push((rows[0][2], expired.to_vec()));
                Ok(true)
            })
            .unwrap();
        assert_eq!(retried, vec![(2., vec![8])]);
        // A host serialization failure still leaves successful routing recorded.
        pending
            .route::<()>(|_, _| panic!("duplicate resident delivery"))
            .unwrap();
        assert_eq!(pending.effects().count(), 2);
        pending.seal([1, 7]);
        assert!(!pending.acknowledge([0, 7]));
        assert!(pending.acknowledge([1, 7]));
        assert!(!pending.acknowledge([1, 7]));
        assert_eq!(pending.effects().count(), 0);
        assert_eq!(pending.expired().count(), 0);
    }
    #[test]
    fn host_only_batches_survive_failure_and_keep_original_order() {
        let mut pending = Pending::default();
        pending.stage(&[[3., 4., 0., 0., 0., 0.]], vec![9]);
        pending.route::<()>(|_, _| Ok(false)).unwrap();
        pending.stage(&[[1., 5., 2., 0., 0., 0.]], vec![10]);
        assert_eq!(
            pending.effects().map(|(row, _)| row[0]).collect::<Vec<_>>(),
            vec![3., 1.]
        );
        assert_eq!(pending.expired().collect::<Vec<_>>(), vec![9, 10]);
        pending.seal([1, 1]);
        assert!(pending.acknowledge([1, 1]));
        assert_eq!(pending.effects().count(), 0);
    }
    #[test]
    fn nested_callbacks_have_independent_receipts_and_rejected_hosts_can_retry() {
        let mut pending = Pending::default();
        pending.rebase(1);
        pending.stage(&[[3., 1., 0., 0., 0., 0.]], vec![]);
        pending.seal([1, 1]);
        assert_eq!(pending.effects().count(), 0); // In-flight outer callback.
        pending.stage(&[[3., 2., 0., 0., 0., 0.]], vec![]);
        pending.seal([1, 2]);
        assert!(pending.acknowledge([1, 2]));
        assert!(pending.reject([1, 1]));
        assert_eq!(
            pending.effects().map(|(row, _)| row[1]).collect::<Vec<_>>(),
            vec![1.]
        );
        pending.seal([1, 3]);
        pending.rebase(2);
        assert!(!pending.acknowledge([1, 3]));
        assert_eq!(pending.effects().count(), 0);
    }
}

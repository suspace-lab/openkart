//! Race frame transaction. Only the owning host can resolve a session to this component.
use bevy_ecs::component::Component;
use serde::Serialize;
#[derive(Clone, Copy, Default, Serialize, Debug, PartialEq, Eq)]
pub struct Revision {
    pub generation: u32,
    pub simulation: u32,
    pub presentation: u32,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle = 0,
    Begun = 1,
    Simulated = 2,
    Prepared = 3,
}
#[derive(Component, Default, Clone)]
pub struct Frame {
    revision: Revision,
    request: u32,
    phase: Phase,
}
impl Frame {
    pub fn committed(&self) -> bool {
        self.phase == Phase::Idle && self.revision.simulation != 0
    }
    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// A scheduled reset may still need to finish its current host request.
    pub fn bump_generation(&mut self) -> Result<(), &'static str> {
        self.revision.generation = self
            .revision
            .generation
            .checked_add(1)
            .ok_or("EngineFrame generation exhausted")?;
        Ok(())
    }

    pub fn require_begun(&self) -> Result<(), &'static str> {
        if self.phase != Phase::Begun {
            return Err("EngineFrame simulate out of phase");
        }
        Ok(())
    }

    /// Admit one frame request. Duplicate/stale request ids are rejected. An
    /// incomplete prior host frame (skipped prepare/finish) is abandoned without
    /// rolling back the simulation revision.
    pub fn admit(&mut self, request: u32) -> Result<(), &'static str> {
        if request == 0 || request <= self.request {
            return Err("Duplicate or stale EngineFrame request");
        }
        self.request = request;
        self.phase = Phase::Begun;
        Ok(())
    }
    /// All ordinary worlds seal exactly one revision per successful request.
    /// Native projection may have reserved it already for the binary reply.
    pub fn seal_step(&mut self, before: Revision) -> Result<Revision, &'static str> {
        self.require_begun()?;
        let next = before
            .simulation
            .checked_add(1)
            .ok_or("EngineFrame version exhausted")?;
        if self.revision.simulation == before.simulation {
            self.commit(false)?;
        } else if self.revision.simulation != next {
            return Err("More than one revision in a world step");
        }
        self.mark_simulated()?;
        Ok(self.revision)
    }

    pub fn admit_next(&mut self) -> Result<(), &'static str> {
        self.admit(
            self.request
                .checked_add(1)
                .ok_or("Frame request exhausted")?,
        )
    }

    pub fn mark_simulated(&mut self) -> Result<(), &'static str> {
        self.require_begun()?;
        self.phase = Phase::Simulated;
        Ok(())
    }
    pub fn mark_prepared(&mut self) -> Result<(), &'static str> {
        if self.phase != Phase::Simulated {
            return Err("EngineFrame prepare out of phase");
        }
        self.phase = Phase::Prepared;
        Ok(())
    }
    pub fn finish_host(&mut self) -> Result<(), &'static str> {
        if self.phase != Phase::Prepared && self.phase != Phase::Simulated {
            return Err("EngineFrame finish out of phase");
        }
        self.phase = Phase::Idle;
        Ok(())
    }
    pub fn commit(&mut self, discontinuity: bool) -> Result<Revision, &'static str> {
        let simulation = self
            .revision
            .simulation
            .checked_add(1)
            .ok_or("EngineFrame version exhausted")?;
        let generation = if discontinuity {
            self.revision
                .generation
                .checked_add(1)
                .ok_or("EngineFrame generation exhausted")?
        } else {
            self.revision.generation
        };
        self.revision = Revision {
            generation,
            simulation,
            ..self.revision
        };
        Ok(self.revision)
    }
    pub fn present(&mut self, expected: Revision) -> Result<Revision, &'static str> {
        if self.revision != expected {
            return Err("Stale EngineFrame presentation");
        }
        // Presentation never advances simulation. It may complete after host
        // finish (Idle), after simulate when a mode skips prepare/finish, or
        // overlap the next begin (same revision, GPU commit still in flight).
        match self.phase {
            Phase::Simulated | Phase::Prepared => self.phase = Phase::Idle,
            Phase::Idle | Phase::Begun => {}
        }
        self.revision.presentation = self
            .revision
            .presentation
            .checked_add(1)
            .ok_or("EngineFrame presentation exhausted")?;
        Ok(self.revision)
    }
    pub fn abort_to_idle(&mut self) {
        self.phase = Phase::Idle;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observation_retry_and_discontinuity_are_independent() {
        let mut f = Frame::default();
        f.admit(1).unwrap();
        // Production observe commits while still Begun, then simulate closes.
        let a = f.commit(false).unwrap();
        f.mark_simulated().unwrap();
        assert!(f.admit(1).is_err());
        f.finish_host().unwrap();
        assert_eq!(f.revision, a);
        let b = f.present(a).unwrap();
        assert_eq!(b.simulation, a.simulation);
        assert_eq!(f.phase, Phase::Idle);
        assert!(f.present(a).is_err());
        f.admit(2).unwrap();
        let c = f.commit(true).unwrap();
        f.mark_simulated().unwrap();
        assert_eq!(c.generation, 1);
        assert_eq!(c.simulation, 2);
        assert_eq!(c.presentation, 1);
        f.mark_prepared().unwrap();
        assert!(f.present(b).is_err());
    }
    #[test]
    fn begin_simulate_prepare_finish_rejects_duplicate_requests() {
        let mut f = Frame::default();
        assert!(f.mark_simulated().is_err());
        assert!(f.mark_prepared().is_err());
        assert!(f.finish_host().is_err());
        f.admit(1).unwrap();
        f.commit(false).unwrap();
        f.mark_simulated().unwrap();
        f.mark_prepared().unwrap();
        f.finish_host().unwrap();
        assert!(f.admit(1).is_err());
        f.admit(3).unwrap();
        // Incomplete prior frame abandoned without rollback.
        f.admit(4).unwrap();
        assert_eq!(f.phase, Phase::Begun);
        assert_eq!(f.revision.simulation, 1);
    }
    #[test]
    fn present_may_follow_async_after_finish_or_next_begin() {
        let mut f = Frame::default();
        f.admit(1).unwrap();
        let r = f.commit(false).unwrap();
        f.mark_simulated().unwrap();
        f.mark_prepared().unwrap();
        f.finish_host().unwrap();
        assert_eq!(f.phase, Phase::Idle);
        let done = f.present(r).unwrap();
        assert_eq!(done.presentation, 1);
        f.admit(2).unwrap();
        assert_eq!(f.phase, Phase::Begun);
        let overlapped = f.present(done).unwrap();
        assert_eq!(overlapped.presentation, 2);
        assert_eq!(overlapped.simulation, 1);
        assert_eq!(f.phase, Phase::Begun);
    }

    #[test]
    fn generation_change_preserves_request_and_failed_commit_does_not_advance() {
        let mut frame = Frame::default();
        frame.admit(1).unwrap();
        frame.bump_generation().unwrap();
        frame.require_begun().unwrap();
        let committed = frame.commit(false).unwrap();
        assert_eq!(committed.generation, 1);
        frame.revision.generation = u32::MAX;
        let before = frame.revision();
        assert_eq!(frame.commit(true), Err("EngineFrame generation exhausted"));
        assert_eq!(
            frame.bump_generation(),
            Err("EngineFrame generation exhausted")
        );
        assert_eq!(frame.revision(), before);
        frame.abort_to_idle();
        assert!(frame.require_begun().is_err());
        assert!(frame.admit(1).is_err());
    }
}

#[test]
fn m2_checkpoint_requires_host_completion() {
    let mut f = Frame::default();
    assert!(!f.committed());
    f.admit(1).unwrap();
    f.mark_simulated().unwrap();
    f.commit(false).unwrap();
    assert!(!f.committed());
    f.finish_host().unwrap();
    assert!(f.committed());
    f.admit(2).unwrap();
    assert!(!f.committed());
}

#[test]
fn seal_step_once_with_or_without_native_projection() {
    for projected in [false, true] {
        let mut frame = Frame::default();
        for request in 1..=3 {
            frame.admit_next().unwrap();
            let before = frame.revision();
            if projected {
                frame.commit(false).unwrap();
            }
            assert_eq!(frame.seal_step(before).unwrap().simulation, request);
            assert!(frame.seal_step(before).is_err());
            frame.finish_host().unwrap();
        }
    }
}

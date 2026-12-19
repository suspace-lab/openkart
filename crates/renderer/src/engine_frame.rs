//! Main-World frame transaction. Observation reads and GPU retries never advance simulation.
//! Ordinary racing uses begin → simulate → prepare → finish. Tokens are request/revision
//! based, never timestamps. Presentation bumps stay on `present` (may complete after finish).
use crate::RuntimeError;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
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
#[derive(Component, Default)]
pub(crate) struct Frame {
    revision: Revision,
    request: u32,
    phase: Phase,
}
/// Actual frame commit dependencies. No lazy component creation, World lookup
/// callback or simulation entry is allowed inside the scheduled commit phase.
#[derive(SystemParam)]
pub(crate) struct CommitParams<'w, 's> {
    sessions: Res<'w, crate::race_lifecycle::Sessions>,
    simulation: Res<'w, crate::simulation::Owner>,
    rows: Query<
        'w,
        's,
        (
            &'static crate::race_lifecycle::RaceIdentity,
            &'static mut Frame,
        ),
    >,
}
impl CommitParams<'_, '_> {
    fn entity(&self, session: u32, race: u32) -> Result<Entity, &'static str> {
        if !self.simulation.active || self.simulation.generation != session {
            return Err("Stale simulation session");
        }
        let entity = self
            .sessions
            .indexed_entity(session, race)
            .ok_or("Stale EngineFrame owner")?;
        let (identity, _) = self
            .rows
            .get(entity)
            .map_err(|_| "EngineFrame owner missing")?;
        if identity.session != session || identity.handle != race {
            return Err("Stale EngineFrame owner");
        }
        Ok(entity)
    }
    pub(crate) fn commit(
        &mut self,
        session: u32,
        race: u32,
        discontinuity: bool,
    ) -> Result<Revision, &'static str> {
        let entity = self.entity(session, race)?;
        self.rows
            .get_mut(entity)
            .map_err(|_| "EngineFrame owner missing")?
            .1
            .commit(discontinuity)
    }
    pub(crate) fn revision(&self, session: u32, race: u32) -> Result<Revision, &'static str> {
        let entity = self.entity(session, race)?;
        self.rows
            .get(entity)
            .map(|(_, frame)| frame.revision)
            .map_err(|_| "EngineFrame owner missing")
    }
    pub(crate) fn discontinuity(&mut self, session: u32, race: u32) -> Result<(), &'static str> {
        let entity = self.entity(session, race)?;
        let (_, mut frame) = self
            .rows
            .get_mut(entity)
            .map_err(|_| "EngineFrame owner missing")?;
        frame.revision.generation = frame
            .revision
            .generation
            .checked_add(1)
            .ok_or("EngineFrame generation exhausted")?;
        Ok(())
    }
}
impl Frame {
    /// Admit one frame request. Duplicate/stale request ids are rejected. An
    /// incomplete prior host frame (skipped prepare/finish) is abandoned without
    /// rolling back the simulation revision.
    fn admit(&mut self, request: u32) -> Result<(), &'static str> {
        if request == 0 || request <= self.request {
            return Err("Duplicate or stale EngineFrame request");
        }
        self.request = request;
        self.phase = Phase::Begun;
        Ok(())
    }
    fn mark_simulated(&mut self) -> Result<(), &'static str> {
        if self.phase != Phase::Begun {
            return Err("EngineFrame simulate out of phase");
        }
        self.phase = Phase::Simulated;
        Ok(())
    }
    fn mark_prepared(&mut self) -> Result<(), &'static str> {
        if self.phase != Phase::Simulated {
            return Err("EngineFrame prepare out of phase");
        }
        self.phase = Phase::Prepared;
        Ok(())
    }
    fn finish_host(&mut self) -> Result<(), &'static str> {
        if self.phase != Phase::Prepared && self.phase != Phase::Simulated {
            return Err("EngineFrame finish out of phase");
        }
        self.phase = Phase::Idle;
        Ok(())
    }
    fn commit(&mut self, discontinuity: bool) -> Result<Revision, &'static str> {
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
    fn present(&mut self, expected: Revision) -> Result<Revision, &'static str> {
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
    fn abort_to_idle(&mut self) {
        self.phase = Phase::Idle;
    }
}
fn error(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
fn entity(world: &World, session: u32, race: u32) -> Result<Entity, RuntimeError> {
    crate::race_lifecycle::race_entity(world, session, race)
        .ok_or_else(|| error("Stale EngineFrame owner"))
}
#[derive(Clone, Copy)]
struct ValidatedRace(Entity);

impl ValidatedRace {
    fn new(world: &World, session: u32, race: u32) -> Result<Self, RuntimeError> {
        crate::race_lifecycle::validate_frame_owner(world, session, race).map(Self)
    }

    fn frame_mut(self, world: &mut World) -> Result<Mut<'_, Frame>, RuntimeError> {
        world
            .get_mut::<Frame>(self.0)
            .ok_or_else(|| error("EngineFrame owner missing"))
    }

    fn admit(self, world: &mut World, request: u32) -> Result<Revision, RuntimeError> {
        let mut frame = self.frame_mut(world)?;
        frame.admit(request).map_err(error)?;
        Ok(frame.revision)
    }

    fn simulate<T>(
        self,
        world: &mut World,
        advance: impl FnOnce(&mut World) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        if self.frame_mut(world)?.phase != Phase::Begun {
            return Err(error("EngineFrame simulate out of phase"));
        }
        let result = advance(world);
        let mut frame = self.frame_mut(world)?;
        match result {
            Ok(value) => {
                frame.mark_simulated().map_err(error)?;
                Ok(value)
            }
            Err(err) => {
                frame.abort_to_idle();
                Err(err)
            }
        }
    }
}

fn frame_mut(world: &mut World, session: u32, race: u32) -> Result<Mut<'_, Frame>, RuntimeError> {
    ValidatedRace(entity(world, session, race)?).frame_mut(world)
}
pub fn revision(world: &World, session: u32, race: u32) -> Result<Revision, RuntimeError> {
    world
        .get::<Frame>(entity(world, session, race)?)
        .map(|frame| frame.revision)
        .ok_or_else(|| error("EngineFrame owner missing"))
}
pub fn commit(
    world: &mut World,
    session: u32,
    race: u32,
    discontinuity: bool,
) -> Result<Revision, RuntimeError> {
    frame_mut(world, session, race)?
        .commit(discontinuity)
        .map_err(error)
}
/// Admit one frame request. Token is the request id plus current revision —
/// never a timestamp.
pub fn begin(
    world: &mut World,
    session: u32,
    race: u32,
    request: u32,
) -> Result<String, RuntimeError> {
    let revision = ValidatedRace::new(world, session, race)?.admit(world, request)?;
    serde_json::to_string(&serde_json::json!({
        "request": request,
        "generation": revision.generation,
        "simulation": revision.simulation,
        "presentation": revision.presentation,
    }))
    .map_err(|_| error("EngineFrame begin serialization"))
}
/// Run the existing simulation+observation schedule once. Requires begin.
pub fn simulate(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
    multiplayer: bool,
) -> Result<String, RuntimeError> {
    let owner = ValidatedRace::new(world, session, race)?;
    owner.simulate(world, |world| {
        crate::engine_schedule::advance(world, session, race, values, multiplayer)
    })
}
/// Host view prepare barrier. Platform sampling/HUD stay outside this call.
pub fn prepare(world: &mut World, session: u32, race: u32) -> Result<(), RuntimeError> {
    ValidatedRace::new(world, session, race)?
        .frame_mut(world)?
        .mark_prepared()
        .map_err(error)
}
/// Close the host frame barrier. Presentation may still complete asynchronously.
pub fn finish(world: &mut World, session: u32, race: u32) -> Result<(), RuntimeError> {
    ValidatedRace::new(world, session, race)?
        .frame_mut(world)?
        .finish_host()
        .map_err(error)
}
/// Combined begin+simulate for callers that have not split yet (multiplayer tools).
/// Ordinary racing should still call prepare/finish around host presentation.
pub fn advance(
    world: &mut World,
    session: u32,
    race: u32,
    request: u32,
    values: &[f64],
) -> Result<String, RuntimeError> {
    let owner = ValidatedRace::new(world, session, race)?;
    owner.admit(world, request)?;
    owner.simulate(world, |world| {
        crate::engine_schedule::advance(world, session, race, values, false)
    })
}
pub fn advance_binary(
    world: &mut World,
    session: u32,
    race: u32,
    request: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let owner = ValidatedRace::new(world, session, race)?;
    owner.admit(world, request)?;
    owner.simulate(world, |world| {
        crate::engine_schedule::advance_binary(world, session, race, values, false)
    })
}
pub fn advance_multiplayer(
    world: &mut World,
    session: u32,
    race: u32,
    request: u32,
    values: &[f64],
) -> Result<String, RuntimeError> {
    let owner = ValidatedRace::new(world, session, race)?;
    owner.admit(world, request)?;
    owner.simulate(world, |world| {
        crate::engine_schedule::advance(world, session, race, values, true)
    })
}
pub fn advance_multiplayer_binary(
    world: &mut World,
    session: u32,
    race: u32,
    request: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    let owner = ValidatedRace::new(world, session, race)?;
    owner.admit(world, request)?;
    owner.simulate(world, |world| {
        crate::engine_schedule::advance_binary(world, session, race, values, true)
    })
}
pub fn present(
    world: &mut World,
    session: u32,
    race: u32,
    expected: Revision,
) -> Result<String, RuntimeError> {
    let r = ValidatedRace::new(world, session, race)?
        .frame_mut(world)?
        .present(expected)
        .map_err(error)?;
    serde_json::to_string(&r).map_err(|_| error("EngineFrame revision serialization"))
}
pub fn discontinuity(world: &mut World, session: u32, race: u32) -> Result<(), RuntimeError> {
    let mut f = frame_mut(world, session, race)?;
    f.revision.generation = f
        .revision
        .generation
        .checked_add(1)
        .ok_or_else(|| error("EngineFrame generation exhausted"))?;
    f.phase = Phase::Idle;
    Ok(())
}
pub fn clear(world: &mut World) {
    let mut query = world.query_filtered::<Entity, With<Frame>>();
    let entities = query.iter(world).collect::<Vec<_>>();
    for entity in entities {
        world.entity_mut(entity).remove::<Frame>();
    }
}
pub fn release(world: &mut World, session: u32, race: u32) {
    // Normal teardown may already have despawned the race. Do not construct
    // a host error for this expected, idempotent cleanup path.
    if let Some(entity) = crate::race_lifecycle::race_entity(world, session, race) {
        world.entity_mut(entity).remove::<Frame>();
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
}

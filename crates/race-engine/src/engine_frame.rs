//! Main-World frame transaction. Observation reads and GPU retries never advance simulation.
//! Ordinary racing uses begin → simulate → prepare → finish. Tokens are request/revision
//! based, never timestamps. Presentation bumps stay on `present` (may complete after finish).
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
pub(crate) use openkart_race_core::frame::{Frame, Revision};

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
            .map(|(_, frame)| frame.revision())
            .map_err(|_| "EngineFrame owner missing")
    }
    pub(crate) fn discontinuity(&mut self, session: u32, race: u32) -> Result<(), &'static str> {
        let entity = self.entity(session, race)?;
        let (_, mut frame) = self
            .rows
            .get_mut(entity)
            .map_err(|_| "EngineFrame owner missing")?;
        frame.bump_generation()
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
        Ok(frame.revision())
    }

    fn simulate<T>(
        self,
        world: &mut World,
        advance: impl FnOnce(&mut World) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        self.frame_mut(world)?.require_begun().map_err(error)?;
        let before = self.frame_mut(world)?.revision();
        let result = advance(world);
        let mut frame = self.frame_mut(world)?;
        match result {
            Ok(value) => {
                frame.seal_step(before).map_err(error)?;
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
        .map(|frame| frame.revision())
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
    f.bump_generation().map_err(error)?;
    f.abort_to_idle();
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

/// CPU adapters borrow a single race owner for the full step. Presentation
/// adapters finish the same transaction after optional view preparation.
pub(crate) fn rollout<T>(
    world: &mut World,
    session: u32,
    race: u32,
    advance: impl FnOnce(&mut World) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    let owner = ValidatedRace::new(world, session, race)?;
    owner.frame_mut(world)?.admit_next().map_err(error)?;
    let value = owner.simulate(world, advance)?;
    owner.frame_mut(world)?.finish_host().map_err(error)?;
    Ok(value)
}

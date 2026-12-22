//! Same-App atomic practice checkpoints. No scene graph or raw heap is retained.
use super::*;
use std::sync::Arc;
#[derive(Clone)]
struct Checkpoint {
    #[cfg(not(target_arch = "wasm32"))]
    progress: closed::grid::FieldProgress,
    core: Arc<core::PracticeCheckpoint>,
    state: [f64; STATE],
    origin: Option<f64>,
    low_speed: u32,
    coordinator: crate::race_coordinator::Coordinator,
    driver: openkart_simulation::race_driver::Driver,
    warp: Option<closed::SessionWarp>,
    recording: Option<crate::recording::PracticeRecording>,
    time: f64,
}
#[derive(Resource, Default)]
struct Checkpoints {
    next: u32,
    entries: BTreeMap<u32, Entity>,
}
#[derive(Component)]
struct CheckpointLease {
    handle: u32,
    session: u32,
    race: u32,
    owner: Entity,
    snapshot: Arc<Checkpoint>,
}
pub fn release_race(world: &mut World, session: u32, race: u32) {
    let entries: Vec<_> = world
        .get_resource::<Checkpoints>()
        .into_iter()
        .flat_map(|owners| owners.entries.iter())
        .filter(|(_, entity)| {
            world
                .get::<CheckpointLease>(**entity)
                .is_some_and(|lease| lease.session == session && lease.race == race)
        })
        .map(|(id, entity)| (*id, *entity))
        .collect();
    for (id, entity) in entries {
        world.resource_mut::<Checkpoints>().entries.remove(&id);
        world.despawn(entity);
    }
}
pub fn clear(world: &mut World) {
    if let Some(mut owners) = world.get_resource_mut::<Checkpoints>() {
        let entries = std::mem::take(&mut owners.entries);
        drop(owners);
        for (_, entity) in entries {
            world.despawn(entity);
        }
    }
}
fn insert(
    world: &mut World,
    session: u32,
    race: u32,
    value: Checkpoint,
) -> Result<u32, RuntimeError> {
    world.init_resource::<Checkpoints>();
    let owner = race_entity(world, session, race).ok_or_else(|| error("Stale practice race"))?;
    let id = {
        let mut owners = world.resource_mut::<Checkpoints>();
        if owners.entries.len() >= 1024 {
            return Err(error("Practice checkpoint budget"));
        }
        let id = owners
            .next
            .checked_add(1)
            .ok_or_else(|| error("Practice checkpoint handle budget"))?;
        owners.next = id;
        id
    };
    let entity = world
        .spawn(CheckpointLease {
            handle: id,
            session,
            race,
            owner,
            snapshot: Arc::new(value),
        })
        .id();
    crate::ecs_ownership::mark_race(world, entity, session, race);
    world
        .resource_mut::<Checkpoints>()
        .entries
        .insert(id, entity);
    Ok(id)
}
pub fn describe(
    world: &World,
    session: u32,
    race: u32,
    id: f64,
) -> Result<serde_json::Value, RuntimeError> {
    let (_, snapshot) = get(world, session, race, id)?;
    let metadata = snapshot
        .recording
        .as_ref()
        .map(crate::recording::practice_metadata);
    Ok(
        serde_json::json!({"id":id,"recordingLength":metadata.as_ref().map_or(0,|m|m["length"].as_u64().unwrap_or(0)),"recordingMetadata":metadata}),
    )
}
fn get(
    world: &World,
    session: u32,
    race: u32,
    id: f64,
) -> Result<(u32, Arc<Checkpoint>), RuntimeError> {
    if !id.is_finite() || id < 1. || id > u32::MAX as f64 || id.fract() != 0. {
        return Err(error("Invalid practice checkpoint handle"));
    }
    let id = id as u32;
    let entity = world
        .get_resource::<Checkpoints>()
        .and_then(|o| o.entries.get(&id))
        .ok_or_else(|| error("Stale practice checkpoint"))?;
    let entry = world
        .get::<CheckpointLease>(*entity)
        .filter(|entry| entry.handle == id)
        .ok_or_else(|| error("Stale practice checkpoint"))?;
    if entry.session != session || entry.race != race {
        return Err(error("Foreign practice checkpoint"));
    }
    if race_entity(world, session, race) != Some(entry.owner) {
        return Err(error("Stale practice checkpoint"));
    }
    Ok((id, entry.snapshot.clone()))
}
pub fn command(
    world: &mut World,
    session: u32,
    race: u32,
    op: u32,
    args: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    if args.iter().any(|v| !v.is_finite())
        || args.len()
            != match op {
                15 | 16 => 2,
                17 | 18 => 1,
                19 => 0,
                _ => return Err(error("Unknown practice operation")),
            }
    {
        return Err(error("Invalid practice arguments"));
    }
    if op == 19 {
        let mut count = 0;
        let mut bytes = 0;
        let mut unique = std::collections::BTreeSet::new();
        if let Some(owners) = world.get_resource::<Checkpoints>() {
            for entity in owners.entries.values() {
                if let Some(lease) = world.get::<CheckpointLease>(*entity) {
                    if lease.session == session && lease.race == race {
                        count += 1;
                        let snapshot = &lease.snapshot;
                        if unique.insert(Arc::as_ptr(&snapshot.core) as usize) {
                            bytes += snapshot.core.retained_bytes();
                        }
                    }
                }
            }
        }
        return Ok(vec![count as f64, bytes as f64]);
    }
    if op == 17 {
        let (id, _) = get(world, session, race, args[0])?;
        let entity = world
            .resource_mut::<Checkpoints>()
            .entries
            .remove(&id)
            .unwrap();
        world.despawn(entity);
        return Ok(vec![]);
    }
    if op == 18 {
        let (_, snapshot) = get(world, session, race, args[0])?;
        let mut anchor = (*snapshot).clone();
        anchor.recording = anchor
            .recording
            .as_ref()
            .map(crate::recording::retain_practice)
            .transpose()
            .map_err(error)?;
        return Ok(vec![insert(world, session, race, anchor)? as f64]);
    }
    // Explicit checkpoint transaction, never a scheduled tick. The core's
    // atomic snapshot/restore validates its entire Kart/Step/Track generation
    // and geometry dependencies, so it retains its dedicated World barrier.
    // Lifecycle and Driver remain resident while that transaction runs.
    let entity = resolve(
        world,
        session,
        race,
        "Stale practice race",
        "Foreign practice race",
    )?;
    if op == 15 {
        let time = args[0];
        let paused = args[1];
        let actor = {
            let life = world
                .get::<Lifecycle>(entity)
                .ok_or_else(|| error("Stale practice race"))?;
            if time < 0.
                || ![0., 1.].contains(&paused)
                || life.word(0) != 2 && !(paused == 1. && life.word(0) == 5)
                || life.word(3) != 0
                || life.ai.is_some()
                || life.multiplayer.is_some()
                || life.rule.is_some()
                || life.warp.as_ref().is_some_and(|w| w.state.phase != 0)
            {
                return Err(error("Practice capture is unavailable in this race phase"));
            }
            let driver = life
                .driver
                .as_ref()
                .ok_or_else(|| error("Unconfigured practice Driver"))?;
            if driver.reset_phase != 0. {
                return Err(error("Practice capture is unavailable during reset"));
            }
            driver.actor
        };
        #[cfg(not(target_arch = "wasm32"))]
        let progress = closed::grid::FieldProgress::capture(world, entity)?;
        let checkpoint = core::capture_practice(world, actor).map_err(error)?;
        let value = {
            let life = world
                .get::<Lifecycle>(entity)
                .ok_or_else(|| error("Stale practice race"))?;
            let driver = life
                .driver
                .as_ref()
                .ok_or_else(|| error("Unconfigured practice Driver"))?;
            let recording = life
                .recording
                .as_ref()
                .map(crate::recording::capture_practice)
                .transpose()
                .map_err(error)?;
            Checkpoint {
                #[cfg(not(target_arch = "wasm32"))]
                progress,
                core: Arc::new(checkpoint),
                state: life.clock.state,
                origin: life.clock.origin,
                low_speed: life.clock.low_speed,
                coordinator: life.clock.coordinator.clone(),
                driver: driver.clone(),
                warp: life.warp.clone(),
                recording,
                time,
            }
        };
        Ok(vec![insert(world, session, race, value)? as f64])
    } else {
        let (_, snapshot) = get(world, session, race, args[0])?;
        {
            let life = world
                .get::<Lifecycle>(entity)
                .ok_or_else(|| error("Stale practice race"))?;
            match (&life.recording, &snapshot.recording) {
                (Some(bound), Some(saved)) => {
                    crate::recording::validate_practice(bound, saved).map_err(error)?
                }
                (None, None) => {}
                _ => return Err(error("Incompatible practice recording owner")),
            }
        }
        core::validate_practice(world, &snapshot.core).map_err(error)?;
        let mut restored = snapshot.state.to_vec();
        restored.extend([snapshot.time, args[1]]);
        // Keep every pre-validation before the first authoritative restore.
        let mut clock = Clock::new(None, false);
        clock.command(8, &restored).map_err(error)?;
        core::restore_practice(world, &snapshot.core).map_err(error)?;
        #[cfg(not(target_arch = "wasm32"))]
        snapshot.progress.restore(world, entity);
        let mut life = world
            .get_mut::<Lifecycle>(entity)
            .ok_or_else(|| error("Stale practice race"))?;
        if let (Some(bound), Some(saved)) = (&life.recording, &snapshot.recording) {
            crate::recording::restore_practice(bound, saved).map_err(error)?;
        }
        // Replacing Driver contents is the requested checkpoint restore, not
        // a borrow workaround. Current device input stays at the caller seam.
        life.clock.state = clock.state;
        life.clock.origin = snapshot.origin;
        life.clock.low_speed = snapshot.low_speed;
        life.clock.coordinator = snapshot.coordinator.clone();
        life.driver = Some(snapshot.driver.clone());
        life.warp = snapshot.warp.clone();
        Ok(vec![])
    }
}
// Optimization note (practice-driver-metadata): Driver Clone retains its bounded cold
// handler metadata for exact independent checkpoints. Share immutable metadata
// after capture/restore CPU and memory A/B; savings are NOT_MEASURED. Core road
// geometry and the App/GPU/assets are never copied into a checkpoint.

// Optimization note (practice-transaction-world-barrier): capture/restore are explicit
// non-tick checkpoint transactions. Their checked same-World core API validates
// configuration epochs, static geometry and atomic Kart/Step/Track restore, so
// the dedicated synchronous World barrier remains. Lifecycle/Driver stay in ECS;
// no normal/control simulation phase enters this barrier. A typed checkpoint
// transaction context is NOT_MEASURED and must preserve full pre-validation,
// recording ownership, shared snapshot leases, stale rejection and atomicity.

/// Unlike a user-controlled practice rewind, a training branch restores
/// device state and the exact clock, including a partial countdown.
pub struct RolloutCheckpoint {
    #[cfg(not(target_arch = "wasm32"))]
    progress: closed::grid::FieldProgress,
    frame: crate::engine_frame::Frame,
    owner: Entity,
    core: core::PracticeCheckpoint,
    driving: DrivingState,
}

#[derive(Clone)]
pub(super) struct DrivingState {
    clock: Clock,
    driver: openkart_simulation::race_driver::Driver,
    warp: Option<closed::SessionWarp>,
}

impl DrivingState {
    pub(super) fn capture(life: &Lifecycle) -> core::Result<Self> {
        if !life.is_ordinary_solo() || life.ai.is_some() || life.recording.is_some() {
            return Err("Training requires a solo race without recording");
        }
        Ok(Self {
            clock: life.clock.clone(),
            driver: life
                .driver
                .as_ref()
                .ok_or("Missing training driver")?
                .clone(),
            warp: life.warp.clone(),
        })
    }
    pub(super) fn restore(&self, life: &mut Lifecycle) {
        life.clock.clone_from(&self.clock);
        life.driver = Some(self.driver.clone());
        life.warp.clone_from(&self.warp);
    }
}

impl RolloutCheckpoint {
    pub(crate) fn capture(world: &World, session: u32, race: u32) -> Result<Self, RuntimeError> {
        let owner = race_entity(world, session, race).ok_or("Stale training race")?;
        let life = world
            .get::<Lifecycle>(owner)
            .ok_or("Missing training lifecycle")?;
        let driving = DrivingState::capture(life)?;
        Ok(Self {
            owner,
            #[cfg(not(target_arch = "wasm32"))]
            progress: closed::grid::FieldProgress::capture(world, owner)?,
            frame: world
                .get::<crate::engine_frame::Frame>(owner)
                .ok_or("Missing frame")?
                .clone(),
            core: core::capture_practice(world, driving.driver.actor)?,
            driving,
        })
    }

    pub(crate) fn restore(
        &self,
        world: &mut World,
        session: u32,
        race: u32,
    ) -> Result<(), RuntimeError> {
        if race_entity(world, session, race) != Some(self.owner) {
            return Err("Foreign training checkpoint".into());
        }
        let life = world
            .get::<Lifecycle>(self.owner)
            .ok_or("Missing training lifecycle")?;
        if !life.is_ordinary_solo() || life.ai.is_some() || life.recording.is_some() {
            return Err("Training requires a solo race without recording".into());
        }
        // Also validates world identity and all configuration generations.
        core::restore_practice(world, &self.core)?;
        #[cfg(not(target_arch = "wasm32"))]
        self.progress.restore(world, self.owner);
        world
            .get_mut::<crate::engine_frame::Frame>(self.owner)
            .unwrap()
            .clone_from(&self.frame);
        let mut life = world.get_mut::<Lifecycle>(self.owner).unwrap();
        self.driving.restore(&mut life);
        Ok(())
    }
}

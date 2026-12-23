//! Resident headless training sessions. See the crate README for the row layout.
mod batch;
pub use batch::{Batch, VecEnv};
pub use openkart_race_host::{
    Era, GhostMode, PreparedRace, RaceMode, RaceOptions, Region, SpeedGrade, TICK_MS,
};
use openkart_race_host::{InputEdge, RolloutSession, RolloutSnapshot};

// Preserve the public RL API and its packed row layout.
pub use openkart_race_host::session::{Action, Observation, Status, Step, DISTANCES, WIDTH};

/// Opaque branch point. Can only be restored on its original environment.
pub struct Snapshot {
    session: RolloutSnapshot,
    held: Action,
    last: Step,
}

impl Snapshot {
    // Explicit restores and cached prerolls must resume with the same input edges.
    fn restore_into(&self, session: &mut RolloutSession) -> Result<(Action, Step), String> {
        session.restore(&self.session)?;
        Ok((self.held, self.last))
    }
}

/// Thread-affine: the engine world contains Bevy non-send resources.
pub struct Env {
    _owner: std::marker::PhantomData<std::rc::Rc<()>>,
    session: RolloutSession,
    held: Action,
    limit: u32,
    preroll: Option<Box<Snapshot>>,
    last: Step,
}

impl Env {
    pub fn new(mut prepared: PreparedRace, limit: u32) -> Result<Self, String> {
        Self::from_session(prepared.rollout()?, limit)
    }

    fn from_session(mut session: RolloutSession, limit: u32) -> Result<Self, String> {
        if limit == 0 {
            return Err("episode limit must be positive".into());
        }
        let last = Self::initial(&mut session)?;
        Ok(Self {
            _owner: std::marker::PhantomData,
            session,
            held: Action::default(),
            limit,
            preroll: None,
            last,
        })
    }

    fn initial(session: &mut RolloutSession) -> Result<Step, String> {
        // Establish the time origin, including the real starting pose and route.
        session.advance(0., &[])?;
        Ok(Step {
            observation: Observation::read(session)?,
            status: Status::default(),
        })
    }

    pub fn last(&self) -> Step {
        self.last
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        Ok(Snapshot {
            session: self.session.snapshot()?,
            held: self.held,
            last: self.last,
        })
    }

    pub fn restore(&mut self, snapshot: &Snapshot) -> Result<Step, String> {
        (self.held, self.last) = snapshot.restore_into(&mut self.session)?;
        Ok(self.last)
    }

    pub fn reset(&mut self) -> Result<Step, String> {
        self.session.restart()?;
        self.held = Action::default();
        self.last = Self::initial(&mut self.session)?;
        Ok(self.last)
    }

    /// Start after a neutral prefix. Counts toward the episode limit, just
    /// like reset followed by step_repeat. Cache at most one branch point.
    /// Dynamic courses replay the prefix when snapshots are unavailable.
    pub fn reset_with_preroll(&mut self, ticks: u32) -> Result<Step, String> {
        if ticks == 0 {
            return self.reset();
        }
        if ticks >= self.limit {
            return Err("preroll must be shorter than the episode".into());
        }
        if let Some(saved) = self
            .preroll
            .as_ref()
            .filter(|s| s.last.status.ticks == ticks)
        {
            (self.held, self.last) = saved.restore_into(&mut self.session)?;
            return Ok(self.last);
        }
        self.reset()?;
        let step = self.step_repeat(Action::default(), ticks)?;
        self.preroll = self.snapshot().ok().map(Box::new);
        Ok(step)
    }

    pub fn step(&mut self, action: Action) -> Result<Step, String> {
        self.step_repeat(action, 1)
    }

    /// Finished rows stay frozen with advanced=0 until reset.
    pub fn step_repeat(&mut self, action: Action, repeat: u32) -> Result<Step, String> {
        if repeat == 0 {
            return Err("repeat must be positive".into());
        }
        let status = &mut self.last.status;
        status.clear_deltas();
        if status.done() {
            return Ok(self.last);
        }
        let previous = self.last.observation;
        let mut events = (previous.drifting, previous.crashes);
        let mut storage = [InputEdge::default(); 8];
        let mut edges = action.edges(self.held, &mut storage);
        for _ in 0..repeat.min(self.limit - status.ticks) {
            let now = f64::from(status.ticks + 1) * f64::from(TICK_MS);
            let frame = self.session.advance(now, edges)?;
            status.record(&mut events, frame, true, status.ticks + 1 == self.limit);
            edges = &[];
            self.held = action;
            if status.done() {
                break;
            }
        }
        self.last.observation = Observation::read(&mut self.session)?;
        Ok(self.last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_handle_can_cross_threads() {
        fn require_send<T: Send>() {}
        require_send::<PreparedRace>();
        require_send::<VecEnv>();
    }
}

#[cfg(all(test, unix))]
fn training_fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    use std::{path::Path, process::Command};
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("loose");
    let script = include_str!("../../../docs/content-v1/example.md")
        .split("<<'PY'\n")
        .nth(1)
        .unwrap()
        .split("\nPY\n")
        .next()
        .unwrap();
    assert!(Command::new("python3")
        .args(["-c", script])
        .arg(&src)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap()
        .status
        .success());
    (tmp, src)
}

#[cfg(all(test, unix))]
#[test]
fn reset_only_selected_rows_and_resume_neutral_preroll() -> Result<(), String> {
    let (_tmp, src) = training_fixture();
    let load = || PreparedRace::load_content(&src, "ring", "box", "pilot", Some(2));
    let mut env = Env::new(load()?, 500)?;
    let neutral = env.step_repeat(Action::default(), 120)?;
    let drive = Action {
        forward: true,
        ..Default::default()
    };
    let first = env.step_repeat(drive, 200)?;
    for _ in 0..2 {
        assert_eq!(env.reset_with_preroll(120)?, neutral);
        assert_eq!(env.step_repeat(drive, 200)?, first);
    }
    assert!(env.reset_with_preroll(500).is_err());
    assert_eq!(env.last(), first);

    // The two rows share one worker. Resetting one must leave the other intact.
    let mut batch = VecEnv::new(load()?, 2, 8, 1)?;
    let rows = batch.step_repeat(&[drive; 2], 3)?;
    let other = (rows.statuses[1], rows.observations[WIDTH..].to_vec());
    assert_eq!(batch.reset_at_with_preroll(0, 1)?.status.ticks, 1);
    assert_eq!(batch.last().statuses[1], other.0);
    assert_eq!(&batch.last().observations[WIDTH..], other.1);
    let rows = batch.step_repeat(&[drive; 2], 5)?;
    assert!(!rows.statuses[0].done() && rows.statuses[1].done());
    let active = (rows.statuses[0], rows.observations[..WIDTH].to_vec());
    let rows = batch.reset_done(2)?;
    assert_eq!(rows.statuses[0], active.0);
    assert_eq!(&rows.observations[..WIDTH], active.1);
    assert_eq!(rows.statuses[1].ticks, 2);
    assert!(batch
        .reset()?
        .statuses
        .iter()
        .all(|s| *s == Status::default()));
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn content_training_snapshot_and_two_laps() -> Result<(), String> {
    use std::process::Command;
    let (_tmp, src) = training_fixture();
    let baseline = PreparedRace::load_content(&src, "ring", "box", "pilot", Some(2))?;
    assert!(Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/content-test-leaves.py"
        ))
        .arg(&src)
        .status()
        .unwrap()
        .success());
    let prepared = PreparedRace::load_content(&src, "ring", "box", "pilot", Some(2))?;
    let exact = openkart_race_host::Race::load_content(
        &src,
        "example.ring/ring",
        "example.vehicle/box",
        "example.rider/pilot",
        Some(2),
    )?;
    assert_eq!(prepared.content_identity(), exact.content_identity());
    let (pins, id) = prepared.content_identity().unwrap();
    assert_eq!(pins.len(), 2);
    let (_, base) = baseline.content_identity().unwrap();
    assert_eq!(base.rules, id.rules);
    assert_eq!(base.vehicle, id.vehicle);
    assert_ne!(base.resources, id.resources);
    assert_ne!(base.room_rules, id.room_rules);
    for prepared in [baseline, prepared] {
        let mut env = Env::new(prepared, 12000)?;
        let snapshot = env.snapshot()?;
        let forward = Action {
            forward: true,
            ..Default::default()
        };
        let first = env.step_repeat(forward, 400)?;
        assert!(first.status.collisions > 0);
        env.restore(&snapshot)?;
        assert_eq!(env.step_repeat(forward, 400)?, first);
        let mut step = env.reset()?;
        let mut second = false;
        while !step.status.done() {
            let obs = step.observation;
            second |= obs.lap == 2;
            let x = obs.ahead[1]
                .or(obs.ahead[0])
                .or(obs.ahead[2])
                .unwrap_or_default()[0];
            step = env.step(Action {
                forward: true,
                left: x > 2.,
                right: x < -2.,
                ..Default::default()
            })?;
        }
        assert!(second && step.status.terminated && step.status.finish_ms.is_some());
    }
    Ok(())
}

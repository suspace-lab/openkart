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
        self.session.restore(&snapshot.session)?;
        self.held = snapshot.held;
        self.last = snapshot.last;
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
            self.session.restore(&saved.session)?;
            self.held = saved.held;
            self.last = saved.last;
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

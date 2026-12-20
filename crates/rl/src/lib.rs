//! Resident headless training sessions. See the crate README for the row layout.
mod batch;
pub use batch::{Batch, VecEnv};
use openkart_runtime::{action, FrameObservation, HeadlessSession, InputEdge};
pub use openkart_runtime::{
    GhostMode, PreparedRace, RaceMode, RaceOptions, Region, SpeedGrade, TICK_MS,
};

pub const DISTANCES: [f64; 4] = [10., 25., 50., 100.];
pub const WIDTH: usize = 32 + 4 * DISTANCES.len();

/// Held buttons. Changes become edges on the first tick of a repeat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub left: bool,
    pub right: bool,
    pub forward: bool,
    pub brake: bool,
    pub drift: bool,
    pub boost: bool,
    pub swap: bool,
    pub instant_boost: bool,
}

impl Action {
    /// Digital controls only. Positive steering turns right, negative throttle brakes.
    pub fn from_axes(steer: f32, throttle: f32) -> Self {
        Self {
            left: steer < -0.5,
            right: steer > 0.5,
            forward: throttle > 0.5,
            brake: throttle < -0.5,
            ..Self::default()
        }
    }

    fn edges(self, previous: Self, out: &mut [InputEdge; 8]) -> &[InputEdge] {
        let buttons = [
            (action::LEFT, self.left, previous.left),
            (action::RIGHT, self.right, previous.right),
            (action::FORWARD, self.forward, previous.forward),
            (action::BRAKE, self.brake, previous.brake),
            (action::DRIFT, self.drift, previous.drift),
            (action::BOOST, self.boost, previous.boost),
            (action::SWAP_SLOT, self.swap, previous.swap),
            (
                action::INSTANT_BOOST,
                self.instant_boost,
                previous.instant_boost,
            ),
        ];
        let mut len = 0;
        // Release the previous direction before pressing its opposite.
        for down in [false, true] {
            for (action, current, held) in buttons {
                if current == down && current != held {
                    out[len] = InputEdge { action, down };
                    len += 1;
                }
            }
        }
        &out[..len]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub forward: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub speed_kmh: f32,
    pub lap: u32,
    pub section: u32,
    pub distance: f32,
    pub slots: [f32; 3],
    pub gauge: f32,
    pub booster_state: u32,
    pub grounded: bool,
    pub wrong_way: bool,
    pub finished: bool,
    pub drifting: bool,
    pub crashes: u32,
    pub phase: u32,
    pub elapsed_ms: f32,
    pub reset_kart: bool,
    /// Displacement along (right, up, forward), or None for a route gap.
    pub ahead: [Option<[f32; 3]>; DISTANCES.len()],
}

fn body_coordinates(f: &FrameObservation, point: [f64; 3]) -> [f32; 3] {
    [f.right, f.up, f.forward].map(|axis| {
        (0..3)
            .map(|i| (point[i] - f.position[i]) * axis[i])
            .sum::<f64>() as f32
    })
}

impl Observation {
    fn read(
        session: &mut HeadlessSession,
        (drifting, crashes): (bool, u32),
    ) -> Result<Self, String> {
        let points = session
            .engine
            .sample_ahead(session.session, DISTANCES)
            .map_err(|e| e.to_string())?;
        let f = &session.last;
        let narrow = |x: f64| x as f32;
        Ok(Self {
            position: f.position.map(narrow),
            velocity: f.velocity.map(narrow),
            forward: f.forward.map(narrow),
            right: f.right.map(narrow),
            up: f.up.map(narrow),
            speed_kmh: f.speed_kmh as f32,
            lap: f.lap,
            section: f.section,
            distance: f.continuous_distance as f32,
            slots: f.slots.map(narrow),
            gauge: f.gauge_ratio as f32,
            booster_state: f.booster_state,
            grounded: f.wheel_contact,
            wrong_way: f.wrong_way_since.is_some(),
            finished: f.finished,
            drifting,
            crashes,
            phase: f.phase,
            elapsed_ms: f.elapsed_ms as f32,
            reset_kart: f.reset_kart_action,
            ahead: points.map(|p| p.map(|p| body_coordinates(f, p))),
        })
    }

    pub fn row(&self) -> [f32; WIDTH] {
        let mut row = [0.; WIDTH];
        for (dst, src) in row[..15].chunks_exact_mut(3).zip([
            self.position,
            self.velocity,
            self.forward,
            self.right,
            self.up,
        ]) {
            dst.copy_from_slice(&src);
        }
        row[15..32].copy_from_slice(&[
            self.speed_kmh,
            self.lap as f32,
            self.section as f32,
            self.distance,
            self.slots[0],
            self.slots[1],
            self.slots[2],
            self.gauge,
            self.booster_state as f32,
            self.grounded.into(),
            self.wrong_way.into(),
            self.finished.into(),
            self.drifting.into(),
            self.crashes as f32,
            self.phase as f32,
            self.elapsed_ms,
            self.reset_kart.into(),
        ]);
        for (dst, point) in row[32..].chunks_exact_mut(4).zip(self.ahead) {
            if let Some([x, y, z]) = point {
                dst.copy_from_slice(&[x, y, z, 1.]);
            }
        }
        row
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    /// Actual number of ticks advanced by this call.
    pub advanced: u32,
    /// Transitions during this call, including intermediate ticks.
    pub drift_starts: u32,
    pub collisions: u32,
    pub ticks: u32,
    pub terminated: bool,
    pub truncated: bool,
    pub finish_ms: Option<f64>,
}

impl Status {
    pub fn done(self) -> bool {
        self.terminated || self.truncated
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub observation: Observation,
    pub status: Status,
}

/// Thread-affine: the engine world contains Bevy non-send resources.
pub struct Env {
    _owner: std::marker::PhantomData<std::rc::Rc<()>>,
    session: HeadlessSession,
    held: Action,
    limit: u32,
    last: Step,
}

impl Env {
    pub fn new(prepared: PreparedRace, limit: u32) -> Result<Self, String> {
        Self::from_session(prepared.into_headless_session()?, limit)
    }

    fn from_session(mut session: HeadlessSession, limit: u32) -> Result<Self, String> {
        if limit == 0 {
            return Err("episode limit must be positive".into());
        }
        let last = Self::initial(&mut session)?;
        Ok(Self {
            _owner: std::marker::PhantomData,
            session,
            held: Action::default(),
            limit,
            last,
        })
    }

    fn initial(session: &mut HeadlessSession) -> Result<Step, String> {
        // Establish the time origin, including the real starting pose and route.
        session.advance(0., &[])?;
        let events = session
            .engine
            .driving_events(session.session)
            .map_err(|e| e.to_string())?;
        Ok(Step {
            observation: Observation::read(session, events)?,
            status: Status::default(),
        })
    }

    pub fn last(&self) -> Step {
        self.last
    }

    pub fn reset(&mut self) -> Result<Step, String> {
        self.session.restart(0.)?;
        self.held = Action::default();
        self.last = Self::initial(&mut self.session)?;
        Ok(self.last)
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
        status.advanced = 0;
        status.drift_starts = 0;
        status.collisions = 0;
        if status.done() {
            return Ok(self.last);
        }
        let previous = self.last.observation;
        let mut events = (previous.drifting, previous.crashes);
        let mut storage = [InputEdge::default(); 8];
        let mut edges = action.edges(self.held, &mut storage);
        for _ in 0..repeat.min(self.limit - status.ticks) {
            let now = f64::from(status.ticks + 1) * f64::from(TICK_MS);
            self.session.advance(now, edges)?;
            let was_drifting = events.0;
            events = self
                .session
                .engine
                .driving_events(self.session.session)
                .map_err(|e| e.to_string())?;
            status.drift_starts += u32::from(!was_drifting && events.0);
            let frame = &self.session.last;
            edges = &[];
            self.held = action;
            status.advanced += 1;
            status.ticks += 1;
            if frame.finished {
                status.terminated = true;
                status.finish_ms = Some(frame.results.map_or(frame.elapsed_ms, |r| r.finish_ms));
                break;
            }
        }
        status.truncated = !status.terminated && status.ticks == self.limit;
        status.collisions = events.1.saturating_sub(previous.crashes);
        self.last.observation = Observation::read(&mut self.session, events)?;
        Ok(self.last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantization_and_edges_preserve_button_changes() {
        let mut edges = [InputEdge::default(); 8];
        let a = Action::from_axes(1., 1.);
        let b = Action::from_axes(-1., 1.);
        assert_eq!(Action::from_axes(-0.5, 0.5), Action::default());
        assert!(a.right && a.forward && b.left);
        assert!(Action::from_axes(0., -1.).brake);
        assert!(a.edges(a, &mut edges).is_empty());
        assert_eq!(
            b.edges(a, &mut edges),
            &[
                InputEdge {
                    action: action::RIGHT,
                    down: false
                },
                InputEdge {
                    action: action::LEFT,
                    down: true
                },
            ]
        );
    }

    #[test]
    fn body_coordinates_translate_then_project() {
        let frame = FrameObservation {
            position: [1., 2., 3.],
            right: [0., 0., -1.],
            forward: [1., 0., 0.],
            ..Default::default()
        };
        assert_eq!(body_coordinates(&frame, [5., 8., 10.]), [-7., 6., 4.]);
    }

    #[test]
    fn batch_handle_can_cross_threads() {
        fn require_send<T: Send>() {}
        require_send::<PreparedRace>();
        require_send::<VecEnv>();
    }
}

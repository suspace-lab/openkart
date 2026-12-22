//! Opt-in publication from the live session. Sampling never drives the race.
use super::{telemetry::due, Edge, Hud, Origin, Settlement, Topics};
use super::{Action, Observation, Status, Step, DISTANCES};
use crate::{host::RaceEngine, NativeSession};
#[cfg(feature = "desktop")]
use openkart_race_engine::BevyRenderer;
use openkart_race_engine::{HeadlessRaceHost, RuntimeError};
use openkart_simulation::app_runtime::physics::WheelSnapshot;
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
};

pub const SAMPLE_INTERVAL_MS: u32 = 50;

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    DisplayReady {
        mode: &'static str,
    },
    Playback {
        position_ms: f64,
        duration_ms: f64,
        paused: bool,
        rate: f64,
        rider: usize,
        revision: u64,
        speed_kmh: f64,
    },
    Ready {
        era: crate::Era,
        speed: &'static str,
        mode: &'static str,
        laps: u32,
        records_policy: &'static str,
        effective_records: bool,
        eligibility: bool,
        #[serde(flatten)]
        origin: Origin,
        capabilities: Capabilities,
    },
    Settled(Settlement),
    ResultsReady {
        results_ready: bool,
    },
    Hud {
        topic_schema: &'static str,
        immediate: bool,
        #[serde(flatten)]
        snapshot: Hud,
    },
    Wheels {
        topic_schema: &'static str,
        #[serde(flatten)]
        snapshot: Box<WheelSnapshot>,
    },
    Edges {
        topic_schema: &'static str,
        input_source: &'static str,
        edge_seq: u64,
        gaps: u64,
        held_mask: u8,
        edges: Vec<Edge>,
    },
    Started,
    Paused,
    Resumed,
    Retry,
    Reset,
    Step {
        sim_ms: f64,
        action_mask: u8,
        #[serde(flatten)]
        step: Step,
    },
    Finished,
    PreviewUnavailable,
    Unavailable,
}

/// Assigned on the simulation thread before enqueueing. A stalled writer
/// cannot move lifecycle boundaries or change the final episode number.
#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub episode: u64,
    pub sim_ms: f64,
    pub host_calls: u64,
    pub episode_advances: u64,
}

impl Progress {
    fn call(&mut self, now: f64) {
        if self.host_calls > 0 && now > self.sim_ms {
            self.episode_advances += 1;
        }
        self.host_calls += 1;
        self.sim_ms = now;
    }

    fn retry(&mut self, now: f64) {
        *self = Self {
            episode: self.episode + 1,
            sim_ms: now,
            ..Default::default()
        };
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Terminal {
    #[serde(flatten)]
    pub progress: Progress,
    pub lifecycle_gaps: u64,
    pub coalesced_steps: u64,
    pub coalesced_hud: u64,
    pub coalesced_wheels: u64,
    pub edge_gaps: u64,
    pub results_ready: bool,
    pub observation_reason: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Capabilities {
    control: bool,
    input: bool,
    preview: bool,
    drive: bool,
    hud: bool,
    wheels: bool,
    edges: bool,
}

type Points = [Option<[f64; 3]>; DISTANCES.len()];

// Keep observer-only reads out of RaceEngine's required public interface.
pub(crate) trait Source: RaceEngine {
    fn wheels(&mut self, id: u32) -> WheelSnapshot;
    fn counters(&mut self, id: u32) -> Result<(bool, u32), RuntimeError>;
    fn route(&mut self, id: u32) -> Result<Points, RuntimeError>;
}
macro_rules! source {
    ($host:ty) => {
        impl Source for $host {
            fn wheels(&mut self, id: u32) -> WheelSnapshot {
                self.wheel_snapshot(id).unwrap_or_default()
            }
            fn counters(&mut self, id: u32) -> Result<(bool, u32), RuntimeError> {
                self.driving_events(id)
            }
            fn route(&mut self, id: u32) -> Result<Points, RuntimeError> {
                self.sample_ahead(id, DISTANCES)
            }
        }
    };
}
source!(HeadlessRaceHost);
#[cfg(feature = "desktop")]
source!(BevyRenderer);

#[derive(Default)]
struct Episode {
    status: Status,
    held: Action,
    previous: (bool, u32),
    last_time: Option<f64>,
    last_sample: Option<f64>,
    manual_reset: bool,
    last_hud: Option<f64>,
    last_wheels: Option<f64>,
    transition: Option<(u32, u32, Option<bool>, bool)>,
    last_active_hud: Option<Hud>,
    settled: bool,
    started: bool,
}

pub struct Observer {
    terminal: Terminal,
    done: mpsc::Sender<Terminal>,
    flow: Arc<Flow>,
    episode: Episode,
    drive: bool,
    topics: Topics,
    laps: u32,
    origin: Origin,
    edge_seq: u64,
    ready: bool,
}

#[derive(Default)]
struct Flow {
    pending: AtomicUsize,
    queue: Mutex<Queue>,
    available: Condvar,
}

// Queue heads carry a production ordinal. The writer merges them without
// moving an observation across a lifecycle boundary. Only subscribed lanes
// allocate. Lifecycle transitions have dedicated capacity and never compete
// with samples. A stalled reader keeps the newest transitions.
const LIFE: usize = 0;
const STEP: usize = 1;
const HUD: usize = 2;
const CHANGE: usize = 3;
const WHEELS: usize = 4;
const EDGES: usize = 5;
const LIMITS: [usize; 6] = [1024, 8, 1, 32, 1, 32];

#[derive(Default)]
struct Queue {
    lanes: [VecDeque<(u64, Progress, Event)>; 6],
    ordinal: u64,
    gaps: u64,
    closed: bool,
}

impl Queue {
    fn pop(&mut self) -> Option<(Progress, Event)> {
        let lane = self
            .lanes
            .iter_mut()
            .filter(|lane| !lane.is_empty())
            .min_by_key(|lane| lane[0].0)?;
        let (_, stamp, mut event) = lane.pop_front()?;
        if let Event::Edges { gaps, .. } = &mut event {
            *gaps = self.gaps;
        }
        Some((stamp, event))
    }
}

pub struct Events {
    done: mpsc::Receiver<Terminal>,
    flow: Arc<Flow>,
}

impl Events {
    pub fn next_stamped(&mut self) -> Option<(Progress, Event)> {
        let mut queue = self.flow.queue.lock().unwrap();
        let item = loop {
            if let Some(item) = queue.pop() {
                break item;
            }
            if queue.closed {
                return None;
            }
            queue = self.flow.available.wait(queue).unwrap();
        };
        if matches!(item.1, Event::Step { .. }) {
            self.flow.pending.fetch_sub(1, Ordering::Relaxed);
        }
        Some(item)
    }
    pub fn terminal(self) -> Result<Terminal, mpsc::RecvError> {
        self.done.recv()
    }
}

impl Iterator for Events {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        self.next_stamped().map(|(_, event)| event)
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        let _ = self.done.send(self.terminal);
        self.flow.queue.lock().unwrap().closed = true;
        self.flow.available.notify_one();
    }
}

impl Observer {
    pub fn subscribe() -> (Self, Events) {
        Self::with_topics(true, Topics::default())
    }
    pub fn lifecycle() -> (Self, Events) {
        Self::with_topics(false, Topics::default())
    }
    pub fn with_topics(drive: bool, topics: Topics) -> (Self, Events) {
        let mut flow = Flow::default();
        flow.queue.get_mut().unwrap().lanes[LIFE].reserve(16);
        let flow = Arc::new(flow);
        let (done, terminal) = mpsc::channel();
        (
            Self {
                drive,
                topics,
                done,
                terminal: Default::default(),
                flow: flow.clone(),
                episode: Episode::default(),
                laps: 0,
                origin: Default::default(),
                edge_seq: 0,
                ready: false,
            },
            Events {
                flow,
                done: terminal,
            },
        )
    }

    fn stop(&mut self, reason: &'static str) {
        self.terminal.observation_reason = Some(reason);
        self.drive = false;
        self.emit(Event::Unavailable);
    }

    // Only move owned values under the lock. Serialization, pipe writes and
    // physics reads never hold it. Keep chronology across the logical lanes.
    pub(crate) fn emit(&mut self, event: Event) {
        if Arc::strong_count(&self.flow) == 1 {
            return;
        }
        let lane = match event {
            Event::Hud {
                immediate: true, ..
            } => CHANGE,
            Event::Hud { .. } => HUD,
            Event::Wheels { .. } => WHEELS,
            Event::Edges { .. } => EDGES,
            Event::Step { .. } => STEP,
            _ => LIFE,
        };
        let mut q = self.flow.queue.lock().unwrap();
        if q.lanes[lane].len() >= LIMITS[lane] {
            let (_, _, old) = q.lanes[lane].pop_front().unwrap();
            match old {
                Event::Step { .. } => {
                    self.flow.pending.fetch_sub(1, Ordering::Relaxed);
                    self.terminal.coalesced_steps += 1;
                }
                Event::Hud { .. } => self.terminal.coalesced_hud += 1,
                Event::Wheels { .. } => self.terminal.coalesced_wheels += 1,
                Event::Edges { edges, .. } => {
                    q.gaps += edges.len() as u64;
                    self.terminal.edge_gaps = q.gaps;
                }
                _ => {
                    debug_assert_eq!(lane, LIFE);
                    self.terminal.lifecycle_gaps += 1;
                    self.terminal
                        .observation_reason
                        .get_or_insert("lifecycleOverflow");
                }
            }
        }
        let ordinal = q.ordinal;
        q.ordinal += 1;
        q.lanes[lane].push_back((ordinal, self.terminal.progress, event));
        self.flow.available.notify_one();
    }

    pub(crate) fn ready(&mut self, race: &crate::Race, preview: bool) {
        if self.ready {
            return;
        }
        self.ready = true;
        self.laps = race.laps;
        self.origin = race.origin;
        self.emit(Event::Ready {
            era: race.speed.driving_era(race.era),
            speed: race.speed.as_str(),
            mode: race.mode.as_str(),
            laps: race.laps,
            records_policy: if race
                .legacy()
                .map_or(true, |l| matches!(l.pack.records, crate::Records::Disabled))
            {
                "off"
            } else {
                "local"
            },
            effective_records: race.recording_allowed,
            eligibility: race.eligible_by_rules,
            origin: race.origin,
            capabilities: Capabilities {
                control: race.origin.control_used,
                input: race.origin.input_source == "external",
                preview,
                drive: self.drive,
                hud: self.topics.hud.is_some(),
                edges: self.topics.edges,
                wheels: self.topics.wheels.is_some(),
            },
        })
    }

    pub(crate) fn settle(&mut self, s: Settlement) {
        if self.episode.settled {
            return;
        }
        self.episode.settled = true;
        self.terminal.results_ready = s.results_ready;
        self.emit(Event::Settled(s));
    }
    pub(crate) fn results_ready(&mut self) {
        if self.episode.settled && !self.terminal.results_ready {
            self.terminal.results_ready = true;
            self.emit(Event::ResultsReady {
                results_ready: true,
            });
        }
    }

    pub(crate) fn hud(&mut self, f: &crate::host::FrameObservation, now: f64) {
        if self.topics.hud.is_none() {
            return;
        }
        let state = (f.phase, f.countdown_step, f.small_boost_ready, f.finished);
        // The projected clock can omit its countdown anchor in phase 5.
        // Retain the last authoritative running snapshot across menu frames.
        let mut snapshot = Hud::read(f, now, self.laps);
        if f.phase == 5 {
            if let Some(active) = self.episode.last_active_hud {
                snapshot.countdown_start_sim_ms = active.countdown_start_sim_ms;
                snapshot.go_sim_ms = active.go_sim_ms;
                snapshot.countdown_remaining_ms = active.countdown_remaining_ms;
            }
        } else {
            self.episode.last_active_hud = Some(snapshot);
        }
        let immediate = self.episode.transition.replace(state) != Some(state);
        if due(&mut self.episode.last_hud, now, self.topics.hud) || immediate {
            self.emit(Event::Hud {
                topic_schema: "openkart.hud/1",
                immediate,
                snapshot,
            });
        }
    }

    fn batch(&mut self, edges: Vec<Edge>) {
        if let Some(last) = edges.last() {
            self.emit(Event::Edges {
                topic_schema: "openkart.edges/1",
                input_source: self.origin.input_source,
                edge_seq: last.edge_seq,
                gaps: 0,
                held_mask: last.held_mask,
                edges,
            });
        }
    }
    fn input_edges(&mut self, edges: impl Iterator<Item = (u32, bool)>) {
        use crate::action::*;
        let mut batch = Vec::new();
        for (key, down) in edges {
            self.episode.held.apply_edge(key, down);
            let name = match key {
                FORWARD => "forward",
                BRAKE => "brake",
                LEFT => "left",
                RIGHT => "right",
                DRIFT => "drift",
                BOOST => "boost",
                INSTANT_BOOST => "instantBoost",
                SWAP_SLOT => "swap",
                _ => continue,
            };
            self.edge_seq += 1;
            batch.push(Edge {
                edge_seq: self.edge_seq,
                logical_action: Some(name),
                down: Some(down),
                clear_reason: None,
                held_mask: self.episode.held.mask(),
            });
            if batch.len() == 32 {
                self.batch(std::mem::take(&mut batch));
            }
        }
        self.batch(batch);
    }
    pub(crate) fn handover(&mut self) {
        self.origin.input_source = "local";
    }
    pub(crate) fn release(&mut self, reason: &'static str) {
        self.episode.held = Action::default();
        if self.topics.edges {
            self.edge_seq += 1;
            self.batch(vec![Edge {
                edge_seq: self.edge_seq,
                logical_action: None,
                down: None,
                clear_reason: Some(reason),
                held_mask: 0,
            }]);
        }
    }

    pub(crate) fn retry(&mut self, now: f64) {
        self.release("retry");
        self.terminal.results_ready = false;
        self.terminal.progress.retry(now);
        self.episode = Episode::default();
        self.emit(Event::Retry);
    }

    pub(crate) fn presentation_time(&mut self, now: f64) {
        // Post-finish rendering can advance the host clock without driving.
        self.terminal.progress.sim_ms = now;
    }

    pub(crate) fn preview_unavailable(&mut self) {
        self.emit(Event::PreviewUnavailable);
    }

    pub(crate) fn reset(&mut self) {
        self.episode.manual_reset = true;
        self.emit(Event::Reset);
    }

    pub(crate) fn pause(&mut self, paused: bool) {
        if paused {
            self.release("pause");
        }
        self.emit(if paused {
            Event::Paused
        } else {
            Event::Resumed
        });
    }

    pub(crate) fn clear_input(&mut self) {
        self.release("focusLost");
    }

    pub(crate) fn advance<E: Source>(
        &mut self,
        session: &mut NativeSession<E>,
        now: f64,
        edges: impl Iterator<Item = (u32, bool)>,
        limit: bool,
    ) {
        self.terminal.progress.call(now);
        if self.episode.status.done() || Arc::strong_count(&self.flow) == 1 {
            return;
        }
        self.start();
        let mut edges = edges;
        if self.topics.edges {
            self.input_edges(edges.by_ref());
        }
        self.hud(&session.last, now);
        if due(&mut self.episode.last_wheels, now, self.topics.wheels) {
            let snapshot = Box::new(session.engine.wheels(session.session));
            self.emit(Event::Wheels {
                topic_schema: "openkart.wheels/1",
                snapshot,
            });
        }
        if !self.drive {
            self.lifecycle_frame(now, session.last.finished, limit);
            return;
        }
        let Ok((drifting, crashes)) = session.engine.counters(session.session) else {
            self.stop("engineRead");
            self.lifecycle_frame(now, session.last.finished, limit);
            return;
        };
        let mut frame = session.last.driving_frame(drifting, crashes);
        frame.reset_kart_action =
            std::mem::take(&mut self.episode.manual_reset) || session.advanced_reset;
        let id = session.session;
        self.record(&frame, now, edges, limit, || session.engine.route(id));
    }

    fn start(&mut self) {
        if !self.episode.started {
            self.episode.started = true;
            self.emit(Event::Started);
        }
    }

    fn lifecycle_frame(&mut self, now: f64, finished: bool, limit: bool) {
        self.start();
        self.episode.last_time = Some(now);
        self.episode.status.terminated = finished;
        self.episode.status.truncated = limit && !finished;
        if finished {
            self.emit(Event::Finished);
        }
    }

    fn record(
        &mut self,
        f: &crate::RolloutFrame,
        now: f64,
        edges: impl Iterator<Item = (u32, bool)>,
        limit: bool,
        points: impl FnOnce() -> Result<Points, RuntimeError>,
    ) {
        self.start();
        let e = &mut self.episode;
        for (key, down) in edges {
            e.held.apply_edge(key, down);
        }
        let status = &mut e.status;
        if e.last_time.is_none() {
            e.previous = (f.drifting, f.crashes);
        }
        let advanced = e.last_time.is_some_and(|last| now > last);
        e.last_time = Some(now);
        status.record(&mut e.previous, f, advanced, limit);
        // Coalesce ordinary samples while a reader is busy. The next step
        // includes the entire interval. Reserve the queue for lifecycle edges.
        if !status.done()
            && !f.reset_kart_action
            && e.last_sample.is_some_and(|last| {
                now - last < f64::from(SAMPLE_INTERVAL_MS)
                    || self.flow.pending.load(Ordering::Relaxed) > 0
            })
        {
            self.terminal.coalesced_steps += 1;
            return;
        }
        let Ok(points) = points() else {
            self.stop("engineRead");
            if f.finish_ms.is_some() {
                self.emit(Event::Finished);
            }
            return;
        };
        let step = Step {
            observation: Observation::project(f, points),
            status: *status,
        };
        e.last_sample = Some(now);
        status.clear_deltas();
        self.flow.pending.fetch_add(1, Ordering::Relaxed);
        let action_mask = e.held.mask();
        self.emit(Event::Step {
            sim_ms: now,
            action_mask,
            step,
        });
        if step.status.terminated {
            self.emit(Event::Finished);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{action, RolloutFrame};

    #[test]
    fn same_time_edges_and_stalled_topics_preserve_lifecycle() {
        let (mut o, mut events) = Observer::with_topics(
            false,
            Topics {
                hud: Some(1),
                edges: true,
                wheels: Some(20),
            },
        );
        o.lifecycle_frame(0., false, false);
        o.input_edges([(action::BOOST, true), (action::BOOST, false)].into_iter());
        assert!(matches!(events.next(), Some(Event::Started)));
        let Some(Event::Edges {
            edges, held_mask, ..
        }) = events.next()
        else {
            panic!()
        };
        assert_eq!(held_mask, 0);
        assert_eq!(
            edges
                .iter()
                .map(|e| (e.down, e.held_mask))
                .collect::<Vec<_>>(),
            [(Some(true), 32), (Some(false), 0)]
        );
        for i in 0..1000 {
            o.release("focusLost");
            o.hud(&crate::host::FrameObservation::default(), i as f64 * 1000.);
            o.emit(Event::Wheels {
                topic_schema: "openkart.wheels/1",
                snapshot: Default::default(),
            });
        }
        o.lifecycle_frame(1000., true, false);
        let settlement = Settlement {
            recording: None,
            race_metadata: None,
            eligibility: true,
            save_attempted: false,
            record_saved: false,
            ghost_saved: false,
            new_record: false,
            reason_code: "recordsOff",
            finish_ms: 1000.,
            results_ready: false,
            origin: Default::default(),
        };
        o.settle(settlement.clone());
        o.settle(settlement);
        o.results_ready();
        o.results_ready();
        o.retry(1000.);
        drop(o);
        let all = events.by_ref().collect::<Vec<_>>();
        let terminal = events.terminal().unwrap();
        assert_eq!(terminal.edge_gaps, 969);
        assert_eq!(terminal.coalesced_wheels, 999);
        assert_eq!(terminal.coalesced_hud, 998);
        let lifecycle = all
            .iter()
            .filter(|e| {
                !matches!(
                    e,
                    Event::Hud { .. } | Event::Edges { .. } | Event::Wheels { .. }
                )
            })
            .collect::<Vec<_>>();
        assert!(matches!(
            lifecycle.as_slice(),
            [
                Event::Finished,
                Event::Settled(_),
                Event::ResultsReady {
                    results_ready: true
                },
                Event::Retry
            ]
        ));
        assert_eq!(
            serde_json::to_value(lifecycle[1]).unwrap()["reasonCode"],
            "recordsOff"
        );
    }

    #[test]
    fn paused_countdown_freezes_and_reanchors_on_resume() {
        let (mut o, events) = Observer::with_topics(
            false,
            Topics {
                hud: Some(20),
                ..Default::default()
            },
        );
        let mut f = crate::host::FrameObservation {
            phase: 1,
            countdown_start_ms: Some(1000.),
            time_ms: 1500.,
            countdown_step: 2,
            ..Default::default()
        };
        o.hud(&f, 600.);
        f.phase = 5;
        f.countdown_start_ms = None;
        o.hud(&f, 600.);
        o.hud(&f, 900.);
        f.phase = 1;
        f.countdown_start_ms = Some(1000.);
        o.hud(&f, 900.);
        drop(o);
        let hud = events
            .map(|e| match e {
                Event::Hud { snapshot, .. } => snapshot,
                _ => panic!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(hud.len(), 4);
        assert!(hud.iter().all(|h| h.countdown_remaining_ms == Some(2500.)));
        assert_eq!(hud[0].go_sim_ms, hud[2].go_sim_ms);
        assert_eq!(hud[3].go_sim_ms, Some(3400.));
    }

    #[test]
    fn disabled_topics_skip_physics_and_edges() {
        let (mut o, events) = Observer::lifecycle();
        // No valid simulation session exists. Any drive query would fail.
        let mut s = NativeSession::new(
            HeadlessRaceHost::new(),
            0,
            0,
            1,
            [0.; 3],
            0,
            0,
            false,
            Vec::new(),
        );
        o.advance(
            &mut s,
            0.,
            std::iter::from_fn(|| panic!("read input")),
            false,
        );
        assert_eq!(o.episode.last_wheels, None);
        assert_eq!(o.episode.last_hud, None);
        drop(o);
        assert!(matches!(
            events.collect::<Vec<_>>().as_slice(),
            [Event::Started]
        ));
    }

    fn empty() -> Result<Points, RuntimeError> {
        Ok([None; DISTANCES.len()])
    }

    #[test]
    fn coalescing_preserves_transitions_and_a_finish_beats_the_limit() {
        let (mut observer, mut events) = Observer::subscribe();
        let mut f = RolloutFrame::default();
        observer.record(&f, 0., [(action::FORWARD, true)].into_iter(), false, empty);
        f.drifting = true;
        f.crashes = 1;
        observer.record(&f, 100., std::iter::empty(), false, || {
            panic!("reader is busy")
        });
        assert!(matches!(events.next(), Some(Event::Started)));
        assert!(matches!(
            events.next(),
            Some(Event::Step { action_mask: 1, .. })
        ));
        f.drifting = false;
        observer.record(&f, 120., std::iter::empty(), false, empty);
        let Some(Event::Step {
            step,
            action_mask: 1,
            ..
        }) = events.next()
        else {
            panic!()
        };
        assert_eq!(step.status.row(), [2., 2., 1., 1., 0., 0., 0.]);
        observer.record(&f, 125., std::iter::empty(), false, || panic!("too early"));
        f.finish_ms = Some(130.);
        observer.record(
            &f,
            130.,
            [(action::FORWARD, false)].into_iter(),
            true,
            empty,
        );
        assert_eq!(observer.terminal.coalesced_steps, 2);
        drop(observer);
        let Some(Event::Step {
            step,
            action_mask: 0,
            ..
        }) = events.next()
        else {
            panic!()
        };
        assert_eq!(step.status.row(), [2., 4., 0., 0., 1., 0., 130.]);
        assert!(matches!(events.next(), Some(Event::Finished)));
        assert!(events.next().is_none());
    }

    #[test]
    fn retry_and_pause_clear_held_actions() {
        let (mut observer, events) = Observer::subscribe();
        let f = RolloutFrame::default();
        observer.record(&f, 0., [(action::DRIFT, true)].into_iter(), false, empty);
        observer.pause(true);
        assert_eq!(observer.episode.held.mask(), 0);
        observer.pause(false);
        observer.record(&f, 20., [(action::FORWARD, true)].into_iter(), false, empty);
        observer.retry(20.);
        observer.record(&f, 40., std::iter::empty(), true, empty);
        drop(observer);
        let all = events.collect::<Vec<_>>();
        let [Event::Started, Event::Step {
            action_mask: 16, ..
        }, Event::Paused, Event::Resumed, Event::Retry, Event::Started, Event::Step {
            action_mask: 0,
            step,
            ..
        }] = all.as_slice()
        else {
            panic!()
        };
        assert_eq!(step.status.row(), [0., 0., 0., 0., 0., 1., 0.]);
    }

    #[test]
    fn pause_and_results_retries_reset_the_same_counters_before_publication() {
        let (mut observer, mut events) = Observer::lifecycle();
        for (episode, paused) in [(0, true), (1, false)] {
            let start = episode as f64 * 32.;
            for now in [start, start, start + 16.] {
                observer.terminal.progress.call(now);
                observer.lifecycle_frame(now, !paused && now > start, false);
            }
            if paused {
                observer.pause(true);
            }
            assert_eq!(observer.terminal.progress.host_calls, 3);
            assert_eq!(observer.terminal.progress.episode_advances, 1);
            observer.retry(start + 16.);
            for _ in 0..2 {
                assert_eq!(events.next_stamped().unwrap().0.episode, episode);
            }
            let (stamp, Event::Retry) = events.next_stamped().unwrap() else {
                panic!()
            };
            assert_eq!((stamp.episode, stamp.sim_ms), (episode + 1, start + 16.));
            assert_eq!((stamp.host_calls, stamp.episode_advances), (0, 0));
        }
    }

    #[test]
    fn lifecycle_omits_driving_data_and_survives_a_stalled_writer() {
        let (mut observer, events) = Observer::lifecycle();
        observer.lifecycle_frame(0., false, false);
        observer.lifecycle_frame(1., true, false);
        drop(observer);
        assert!(matches!(
            events.collect::<Vec<_>>().as_slice(),
            [Event::Started, Event::Finished]
        ));
        let (mut observer, events) = Observer::subscribe();
        for i in 0..1000 {
            observer.pause(i % 2 == 0);
        }

        observer.retry(100.);
        observer.retry(150.);
        observer.terminal.progress.call(150.);
        observer.terminal.progress.call(166.);
        drop(observer);
        let mut events = events;
        let all = events.by_ref().collect::<Vec<_>>();
        let terminal = events.terminal().unwrap();
        assert_eq!(terminal.progress.episode, 2);
        assert_eq!(terminal.progress.sim_ms, 166.);
        assert_eq!(terminal.progress.host_calls, 2);
        assert_eq!(terminal.progress.episode_advances, 1);
        assert_eq!(terminal.observation_reason, None);
        assert_eq!(all.len(), 1002);
        assert!(matches!(all.last(), Some(Event::Retry)));
    }

    #[test]
    fn lifecycle_overflow_is_bounded_and_reports_loss() {
        let (mut observer, mut events) = Observer::lifecycle();
        for i in 0..2 * LIMITS[LIFE] {
            observer.pause(i % 2 == 0);
        }
        observer.emit(Event::Finished);
        drop(observer);
        let all = events.by_ref().collect::<Vec<_>>();
        let terminal = events.terminal().unwrap();
        assert_eq!(all.len(), LIMITS[LIFE]);
        assert!(matches!(all.last(), Some(Event::Finished)));
        assert_eq!(terminal.lifecycle_gaps, LIMITS[LIFE] as u64 + 1);
        assert_eq!(terminal.observation_reason, Some("lifecycleOverflow"));
    }
}

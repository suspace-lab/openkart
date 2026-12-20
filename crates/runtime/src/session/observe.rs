//! Opt-in publication from the live session. Sampling never drives the race.
use super::{Action, Observation, Status, Step, DISTANCES};
use crate::{host::RaceEngine, NativeSession};
use openkart_renderer::{BevyRenderer, HeadlessRaceHost, RuntimeError};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc, Arc, OnceLock,
};

pub const SAMPLE_INTERVAL_MS: u32 = 50;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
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
    pub coalesced_steps: u64,
    pub observation_reason: Option<&'static str>,
}

type Points = [Option<[f64; 3]>; DISTANCES.len()];

// Keep observer-only reads out of RaceEngine's required public interface.
pub(crate) trait Source: RaceEngine {
    fn counters(&mut self, id: u32) -> Result<(bool, u32), RuntimeError>;
    fn route(&mut self, id: u32) -> Result<Points, RuntimeError>;
}
macro_rules! source {
    ($host:ty) => {
        impl Source for $host {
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
source!(BevyRenderer);

#[derive(Default)]
struct Episode {
    status: Status,
    held: Action,
    previous: (bool, u32),
    last_time: Option<f64>,
    last_sample: Option<f64>,
    manual_reset: bool,
}

/// A bounded, read-only subscription. A blocked or disconnected consumer
/// loses its subscription. It cannot stall the player or change race results.
pub struct Observer {
    sender: Option<mpsc::SyncSender<(Progress, Event)>>,
    terminal: Terminal,
    done: mpsc::Sender<Terminal>,
    flow: Arc<Flow>,
    episode: Episode,
    drive: bool,
}

#[derive(Default)]
struct Flow {
    pending: AtomicUsize,
    failed: OnceLock<Progress>,
}

/// Receive events on a separate thread. The last event is Unavailable if
/// the consumer fell behind on lifecycle messages or an engine read failed.
pub struct Events {
    receiver: mpsc::Receiver<(Progress, Event)>,
    done: mpsc::Receiver<Terminal>,
    reported: bool,
    flow: Arc<Flow>,
}

impl Events {
    pub fn next_stamped(&mut self) -> Option<(Progress, Event)> {
        match self.receiver.recv() {
            Ok((stamp, event)) => {
                if matches!(event, Event::Step { .. }) {
                    self.flow.pending.fetch_sub(1, Ordering::Relaxed);
                }
                Some((stamp, event))
            }
            Err(_) if !self.reported => {
                self.reported = true;
                self.flow
                    .failed
                    .get()
                    .map(|stamp| (*stamp, Event::Unavailable))
            }
            Err(_) => None,
        }
    }

    /// Independent of the bounded sample queue, even after observation stops.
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
    }
}

impl Observer {
    /// Include driving observations and controls in addition to lifecycle events.
    pub fn subscribe() -> (Self, Events) {
        Self::new(true)
    }

    /// No route or physics queries are made for this subscription.
    pub fn lifecycle() -> (Self, Events) {
        Self::new(false)
    }

    fn new(drive: bool) -> (Self, Events) {
        let (sender, receiver) = mpsc::sync_channel(16);
        let flow = Arc::new(Flow::default());
        let (done, terminal) = mpsc::channel();
        (
            Self {
                drive,
                sender: Some(sender),
                done,
                terminal: Default::default(),
                flow: flow.clone(),
                episode: Episode::default(),
            },
            Events {
                receiver,
                flow,
                done: terminal,
                reported: false,
            },
        )
    }

    fn stop(&mut self, reason: &'static str) {
        self.terminal.observation_reason = Some(reason);
        let _ = self.flow.failed.set(self.terminal.progress);
        self.sender = None;
    }

    fn emit(&mut self, event: Event) {
        if self
            .sender
            .as_ref()
            .is_some_and(|tx| tx.try_send((self.terminal.progress, event)).is_err())
        {
            self.stop("queueFull");
        }
    }

    pub(crate) fn retry(&mut self, now: f64) {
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
        self.episode.held = Action::default();
        self.emit(if paused {
            Event::Paused
        } else {
            Event::Resumed
        });
    }

    pub(crate) fn clear_input(&mut self) {
        self.episode.held = Action::default();
    }

    pub(crate) fn advance<E: Source>(
        &mut self,
        session: &mut NativeSession<E>,
        now: f64,
        edges: impl Iterator<Item = (u32, bool)>,
        limit: bool,
    ) {
        self.terminal.progress.call(now);
        if self.sender.is_none() || self.episode.status.done() || Arc::strong_count(&self.flow) == 1
        {
            return;
        }
        if !self.drive {
            self.lifecycle_frame(now, session.last.finished, limit);
            return;
        }
        let Ok((drifting, crashes)) = session.engine.counters(session.session) else {
            self.stop("engineRead");
            return;
        };
        let mut frame = session.last.driving_frame(drifting, crashes);
        frame.reset_kart_action =
            std::mem::take(&mut self.episode.manual_reset) || session.advanced_reset;
        let id = session.session;
        self.record(&frame, now, edges, limit, || session.engine.route(id));
    }

    fn lifecycle_frame(&mut self, now: f64, finished: bool, limit: bool) {
        if self.episode.last_time.replace(now).is_none() {
            self.emit(Event::Started);
        }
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
        if self.episode.last_time.is_none() {
            self.emit(Event::Started);
        }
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
    fn lifecycle_omits_driving_data_and_a_stalled_queue_fails_closed() {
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
        assert!(observer.sender.is_none());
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
        assert_eq!(terminal.observation_reason, Some("queueFull"));
        assert_eq!(all.len(), 17);
        assert!(matches!(all.last(), Some(Event::Unavailable)));
    }
}

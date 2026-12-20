//! Opt-in publication from the live session. Sampling never drives the race.
use super::{Action, Observation, Status, Step, DISTANCES};
use crate::{host::RaceEngine, NativeSession};
use openkart_renderer::{BevyRenderer, HeadlessRaceHost, RuntimeError};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc,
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
    sender: Option<mpsc::SyncSender<Event>>,
    flow: Arc<Flow>,
    episode: Episode,
    drive: bool,
}

#[derive(Default)]
struct Flow {
    pending: AtomicUsize,
    failed: AtomicBool,
}

/// Receive events on a separate thread. The last event is Unavailable if
/// the consumer fell behind on lifecycle messages or an engine read failed.
pub struct Events {
    receiver: mpsc::Receiver<Event>,
    flow: Arc<Flow>,
}

impl Iterator for Events {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        match self.receiver.recv() {
            Ok(event) => {
                if matches!(event, Event::Step { .. }) {
                    self.flow.pending.fetch_sub(1, Ordering::Relaxed);
                }
                Some(event)
            }
            Err(_) => self
                .flow
                .failed
                .swap(false, Ordering::Relaxed)
                .then_some(Event::Unavailable),
        }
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
        (
            Self {
                drive,
                sender: Some(sender),
                flow: flow.clone(),
                episode: Episode::default(),
            },
            Events { receiver, flow },
        )
    }

    fn stop(&mut self) {
        self.flow.failed.store(true, Ordering::Relaxed);
        self.sender = None;
    }

    fn emit(&mut self, event: Event) {
        if self
            .sender
            .as_ref()
            .is_some_and(|tx| tx.try_send(event).is_err())
        {
            self.stop();
        }
    }

    pub(crate) fn retry(&mut self) {
        self.episode = Episode::default();
        self.emit(Event::Retry);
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
        if self.sender.is_none() || self.episode.status.done() || Arc::strong_count(&self.flow) == 1
        {
            return;
        }
        if !self.drive {
            self.lifecycle_frame(now, session.last.finished, limit);
            return;
        }
        let Ok((drifting, crashes)) = session.engine.counters(session.session) else {
            self.stop();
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
            return;
        }
        let Ok(points) = points() else {
            self.stop();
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
        observer.retry();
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
        let all = events.collect::<Vec<_>>();
        assert_eq!(all.len(), 17);
        assert!(matches!(all.last(), Some(Event::Unavailable)));
    }
}

//! Minimal native desktop platform shell: winit window, keyboard edge
//! routing, and swapchain present driving the shared `NativeSession` and
//! `WorldScene` over `BevyRenderer`.
use super::{session::Observer, DesktopOptions, Outcome, Race, Summary, TICK_MS};
use crate::{
    assets::Client,
    host::{
        action,
        ghost::BestRecorder,
        session::SimulationClock,
        world::{track_texture_directories, ViewportMetrics},
        AudioEngine, InputEdge, NativeSession, TimedInputEdge, VideoSettings, WorldScene,
    },
    AudioConfig,
};
use openkart_race_hud::finish::FinishStage;
use openkart_race_hud::presentation::{PauseCommand, PauseIntent, PauseKeyboard, PausePointer};
use openkart_renderer::{
    race_display_handoff::{
        FixedRaceDraw, NormalRaceDisplay, RaceBackdrop, RaceDisplayAction, RaceDisplayEvent,
        RaceDisplayPrompt, RaceDisplayPromptIntent, RaceDisplayUpdate,
    },
    BevyGpuReplacement, BevyRenderer,
};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Fullscreen, Window, WindowId},
};

mod notice;

const MAX_BACKBUFFER_DIM: u32 = 4096;

fn clamp_physical_size(width: u32, height: u32) -> [u32; 2] {
    [
        width.min(MAX_BACKBUFFER_DIM),
        height.min(MAX_BACKBUFFER_DIM),
    ]
}

fn sanitized_scale_factor(scale_factor: f64) -> f64 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}

pub(super) fn run(
    race: Race,
    options: DesktopOptions,
    screenshot: Option<PathBuf>,
) -> Result<Summary, String> {
    let app = Desktop::new(Some(race), options, screenshot, None)?;
    run_app(app)
}

enum LoadingMessage {
    Progress(String),
    Ready(Result<Race, String>),
}

pub(super) fn run_with_loader<F>(
    loader: F,
    options: DesktopOptions,
    screenshot: Option<PathBuf>,
    outputs: super::session::Outputs,
) -> Result<Summary, String>
where
    F: FnOnce(&mut dyn FnMut(&str)) -> Result<Race, String> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let progress_sender = sender.clone();
        let mut report = move |message: &str| {
            #[cfg(feature = "perf-timing")]
            crate::perf_timing::event(format_args!("progress {message}"));
            let _ = progress_sender.send(LoadingMessage::Progress(message.to_owned()));
        };
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("loader");
        let result = loader(&mut report);
        let _ = sender.send(LoadingMessage::Ready(result));
    });
    let mut app = Desktop::new(None, options, screenshot, Some(receiver))?;
    app.observer = outputs.observer;
    app.preview = outputs.preview;
    app.set_loading_status(crate::loading_text::get("reading_pack"));
    run_app(app)
}

fn run_app(mut app: Desktop) -> Result<Summary, String> {
    let event_loop = EventLoop::new().map_err(|err| err.to_string())?;
    event_loop
        .run_app(&mut app)
        .map_err(|err| err.to_string())?;
    if let Some(result) = app.result {
        return result;
    }
    match app.race.as_ref() {
        Some(_) => Ok(app.build_summary(Outcome::Quit)),
        None => Err("Race loading did not complete".into()),
    }
}

const ACTION_SLOTS: [u32; 8] = [
    action::LEFT,
    action::RIGHT,
    action::FORWARD,
    action::BRAKE,
    action::DRIFT,
    action::BOOST,
    action::SWAP_SLOT,
    action::INSTANT_BOOST,
];

fn manual_reset_allowed(phase: u32, finished: bool) -> bool {
    phase == 2 && !finished
}

struct DesktopInput {
    controls: super::ControlBindings,
    keys: HashSet<KeyCode>,
    action_state: [bool; 8],
    pending_edges: Vec<TimedInputEdge>,
}

impl DesktopInput {
    fn new(controls: super::ControlBindings) -> Self {
        Self {
            controls,
            keys: HashSet::new(),
            action_state: [false; 8],
            pending_edges: Vec::new(),
        }
    }

    fn action_bindings(&self) -> [&HashSet<KeyCode>; 8] {
        [
            &self.controls.left,
            &self.controls.right,
            &self.controls.accelerate,
            &self.controls.brake,
            &self.controls.drift,
            &self.controls.boost,
            &self.controls.reorder,
            &self.controls.instant,
        ]
    }

    fn is_bound(&self, key: KeyCode) -> bool {
        self.controls.reset.contains(&key)
            || self
                .action_bindings()
                .iter()
                .any(|keys| keys.contains(&key))
    }

    fn is_pause_key(&self, key: KeyCode) -> bool {
        matches!(key, KeyCode::Pause | KeyCode::F10) && !self.is_bound(key)
    }

    fn sync_action_edges(&mut self, event_at_ms: f64) {
        let active = self
            .action_bindings()
            .map(|keys| keys.iter().any(|k| self.keys.contains(k)));
        for (slot, pressed) in active.into_iter().enumerate() {
            if pressed != self.action_state[slot] {
                self.action_state[slot] = pressed;
                self.pending_edges.push(TimedInputEdge {
                    action: ACTION_SLOTS[slot],
                    down: pressed,
                    event_at_ms,
                });
            }
        }
    }

    /// Returns true for a checkpoint request, independent of held driving actions.
    fn press(&mut self, key: KeyCode, repeat: bool, event_at_ms: f64) -> bool {
        if repeat {
            return false;
        }
        if self.controls.reset.contains(&key) {
            return true;
        }
        self.keys.insert(key);
        self.sync_action_edges(event_at_ms);
        false
    }

    fn release(&mut self, key: KeyCode, event_at_ms: f64) {
        self.keys.remove(&key);
        self.sync_action_edges(event_at_ms);
    }

    fn clear(&mut self) {
        self.keys.clear();
        self.action_state = [false; 8];
        self.pending_edges.clear();
    }

    fn take_edges_through(&mut self, time_ms: f64) -> Vec<TimedInputEdge> {
        let ready = self
            .pending_edges
            .partition_point(|edge| edge.event_at_ms <= time_ms);
        self.pending_edges.drain(..ready).collect()
    }

    fn has_pending_edges(&self) -> bool {
        !self.pending_edges.is_empty()
    }
}

struct Desktop {
    preview: Option<super::session::Preview>,
    observer: Option<Observer>,
    race: Option<Race>,
    loading_events: Option<mpsc::Receiver<LoadingMessage>>,
    assets: Option<super::VisualAssets>,
    session: Option<NativeSession<BevyRenderer>>,
    entry_renderer: Option<BevyRenderer>,
    world: Option<WorldScene>,
    client: Option<Client<'static>>,
    window: Option<Arc<Window>>,
    input: DesktopInput,
    logical_size: [u32; 2],
    physical_size: [u32; 2],
    scale_factor: f64,
    fullscreen: bool,
    video: VideoSettings,
    audio_config: AudioConfig,
    audio: Option<AudioEngine>,
    audio_reset_pending: bool,
    screenshot: Option<PathBuf>,
    capture_script: CaptureScript,
    last_wall: Instant,
    display: NormalRaceDisplay,
    loading_status_text: Option<String>,
    loading_stage_started: Instant,
    loading_wait_seconds: u64,
    clock: SimulationClock,
    ticks: u32,
    occluded: bool,
    ghost_recorder: Option<BestRecorder>,
    pointer: Option<[f64; 2]>,
    pause_pointer: PausePointer,
    pause_keyboard: PauseKeyboard,
    pause_key: Option<KeyCode>,
    failure: Option<String>,
    share_status: Option<&'static str>,
    clipboard: Option<arboard::Clipboard>,
    display_title: Option<String>,
    painted_notice: Option<(
        openkart_renderer::race_display_handoff::RaceDisplayNotice,
        [u32; 2],
        Option<String>,
    )>,
    loading_capture_pending: bool,
    loading_stage_capture_enabled: bool,
    captured_loading_stages: HashSet<&'static str>,
    capture_retry_pending: bool,
    settlement_complete: bool,
    released_observation: Option<crate::host::FrameObservation>,
    result: Option<Result<Summary, String>>,
}

#[derive(Default)]
struct CaptureScript {
    ticks: u32,
    forward: Vec<(u32, u32)>,
    reverse: Vec<(u32, u32)>,
    left: Vec<(u32, u32)>,
    right: Vec<(u32, u32)>,
    reset_tick: Option<u32>,
    finish_tick: Option<u32>,
    drift: Vec<(u32, u32)>,
    boost: Vec<(u32, u32)>,
    instant: Vec<(u32, u32)>,
    reorder: Vec<(u32, u32)>,
    draw: Vec<(u32, u32)>,
    pause: Option<(u32, u32)>,
    focus_loss: Vec<(u32, u32)>,
    pause_click: Option<(u32, [f64; 2])>,
    display_fault: Option<CaptureDisplayFault>,
    fail_replacement: bool,
    audit_rider: bool,
    audit_finish: bool,
    audio: bool,
    #[cfg(feature = "capture-placement")]
    placements: Vec<CapturePlacement>,
}

#[derive(Clone, Copy)]
enum CaptureDisplayFault {
    Resource,
    ResourceRetry,
    Surface(u32),
    Device(u32),
}

#[cfg(feature = "capture-placement")]
#[derive(serde::Deserialize)]
struct CapturePlacement {
    tick: u32,
    section: u32,
    pose: [f64; 9],
}

fn parse_capture_range(value: &str) -> Option<(u32, u32)> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let (start, end) = value
        .split_once(':')
        .map_or((value, ""), |(start, end)| (start, end));
    let start = start.trim().parse::<u32>().ok()?;
    let end = if end.trim().is_empty() {
        u32::MAX
    } else {
        end.trim().parse::<u32>().ok()?
    };
    Some((start, end))
}

impl CaptureScript {
    fn from_env(capture: bool) -> Result<Self, String> {
        if !capture {
            return Ok(Self::default());
        }
        let ranges = |name| {
            std::env::var(name)
                .unwrap_or_default()
                .split(',')
                .filter_map(parse_capture_range)
                .collect::<Vec<_>>()
        };
        let ticks = std::env::var("OPENKART_CAPTURE_TICKS")
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .filter(|ticks| *ticks > 0)
            .unwrap_or(8);
        let placement_path = std::env::var_os("OPENKART_CAPTURE_PLACEMENT");
        let pause_click = std::env::var("OPENKART_CAPTURE_PAUSE_CLICK")
            .ok()
            .map(|value| {
                let parts: Vec<_> = value.split(':').collect();
                let [tick, x, y] = parts.as_slice() else {
                    return Err("Expected pause click tick:x:y");
                };
                let tick = tick
                    .parse::<u32>()
                    .map_err(|_| "Invalid pause click tick")?;
                let x = x.parse::<f64>().map_err(|_| "Invalid pause click x")?;
                let y = y.parse::<f64>().map_err(|_| "Invalid pause click y")?;
                if tick == 0 || tick > ticks || !x.is_finite() || !y.is_finite() {
                    return Err("Pause click out of capture bounds");
                }
                Ok((tick, [x, y]))
            })
            .transpose()?;
        let (display_fault, fail_replacement) =
            match std::env::var("OPENKART_CAPTURE_DISPLAY_FAULT") {
                Err(_) => (None, false),
                Ok(value) if value == "resource" => (Some(CaptureDisplayFault::Resource), false),
                Ok(value) if value == "resource-retry" => {
                    (Some(CaptureDisplayFault::ResourceRetry), false)
                }
                Ok(value) => {
                    let (kind, tick) = value
                        .split_once(':')
                        .ok_or("Expected display fault kind:tick")?;
                    let tick = tick
                        .parse::<u32>()
                        .map_err(|_| "Invalid capture display fault tick")?;
                    if tick > ticks {
                        return Err("Capture display fault is outside the capture".into());
                    }
                    match kind {
                        "surface" => (Some(CaptureDisplayFault::Surface(tick)), false),
                        "device" => (Some(CaptureDisplayFault::Device(tick)), false),
                        "replacement" => (Some(CaptureDisplayFault::Device(tick)), true),
                        _ => return Err("Unknown capture display fault".into()),
                    }
                }
            };
        #[cfg(not(feature = "capture-placement"))]
        if placement_path.is_some() {
            return Err("Capture placement requires the capture-placement feature".into());
        }
        #[cfg(feature = "capture-placement")]
        let placements = if let Some(path) = placement_path {
            let data = std::fs::read(path).map_err(|err| format!("Capture placement: {err}"))?;
            let placements: Vec<CapturePlacement> =
                serde_json::from_slice(&data).map_err(|err| format!("Capture placement: {err}"))?;
            if placements.iter().any(|p| p.tick == 0 || p.tick > ticks)
                || placements
                    .windows(2)
                    .any(|pair| pair[0].tick >= pair[1].tick)
            {
                return Err(
                    "Capture placements must use unique increasing ticks within the capture".into(),
                );
            }
            placements
        } else {
            Vec::new()
        };
        Ok(Self {
            ticks,
            forward: ranges("OPENKART_CAPTURE_FORWARD"),
            reverse: ranges("OPENKART_CAPTURE_REVERSE"),
            right: ranges("OPENKART_CAPTURE_RIGHT"),
            finish_tick: ranges("OPENKART_CAPTURE_FINISH")
                .first()
                .map(|(tick, _)| *tick),
            reset_tick: ranges("OPENKART_CAPTURE_RESET")
                .first()
                .map(|(tick, _)| *tick),
            left: ranges("OPENKART_CAPTURE_LEFT"),
            drift: ranges("OPENKART_CAPTURE_DRIFT"),
            boost: ranges("OPENKART_CAPTURE_BOOST"),
            instant: ranges("OPENKART_CAPTURE_INSTANT"),
            reorder: ranges("OPENKART_CAPTURE_REORDER"),
            draw: ranges("OPENKART_CAPTURE_DRAW"),
            pause: ranges("OPENKART_CAPTURE_PAUSE")
                .into_iter()
                .find(|&(start, end)| start < end && start <= ticks),
            focus_loss: ranges("OPENKART_CAPTURE_FOCUS_LOSS"),
            pause_click,
            display_fault,
            fail_replacement,
            audit_rider: std::env::var("OPENKART_CAPTURE_RIDER_CHECK").as_deref() == Ok("1"),
            audit_finish: std::env::var("OPENKART_CAPTURE_FINISH_FRAME").as_deref() == Ok("1"),
            audio: std::env::var("OPENKART_CAPTURE_AUDIO").as_deref() == Ok("1"),
            #[cfg(feature = "capture-placement")]
            placements,
        })
    }

    fn action_states(&self, tick: u32) -> [bool; 8] {
        let active = |ranges: &[(u32, u32)]| {
            ranges
                .iter()
                .any(|&(start, end)| tick >= start && tick < end)
        };
        [
            active(&self.left),
            active(&self.right),
            active(&self.forward),
            active(&self.reverse),
            active(&self.drift),
            active(&self.boost),
            active(&self.reorder),
            active(&self.instant),
        ]
    }
}

fn advance_observed(
    session: &mut NativeSession<BevyRenderer>,
    observer: &mut Option<Observer>,
    sim_ms: f64,
    edges: &[TimedInputEdge],
) -> Result<(), String> {
    session.advance_timed(sim_ms, edges)?;
    if let Some(observer) = observer {
        observer.advance(
            session,
            sim_ms,
            edges.iter().map(|edge| (edge.action, edge.down)),
            false,
        );
    }
    Ok(())
}

fn race_pause(
    observer: &mut Option<Observer>,
    session: &mut NativeSession<BevyRenderer>,
    now: f64,
    intent: PauseIntent,
) -> Result<Option<PauseCommand>, String> {
    let command = session
        .engine
        .normal_race_pause_command(session.session, session.race, intent)
        .map_err(|error| error.to_string())?;
    match command {
        Some(PauseCommand::Pause | PauseCommand::Resume) => session.toggle_menu_pause(now)?,
        Some(PauseCommand::CancelInput) => session.cancel_inputs(),
        _ => {}
    }
    if let Some(observer) = observer {
        match command {
            Some(PauseCommand::Pause) => observer.pause(true),
            Some(PauseCommand::Resume) => observer.pause(false),
            Some(PauseCommand::CancelInput) => observer.clear_input(),
            _ => {}
        }
    }
    Ok(command)
}

fn display_event(
    display: &mut NormalRaceDisplay,
    event: RaceDisplayEvent,
    diagnostics: bool,
) -> RaceDisplayUpdate {
    let update = display.event(event.clone());
    if diagnostics {
        eprintln!(
            "capture race display event={event:?} {}",
            serde_json::to_string(&update).expect("serializable display protocol")
        );
    }
    update
}

impl Desktop {
    fn pause_menu_open(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.last.phase == 5 && !session.last.finished)
    }

    fn set_pause_ui_interaction(
        &mut self,
        hover: Option<PauseIntent>,
        pressed: Option<PauseIntent>,
        focus: Option<PauseIntent>,
    ) {
        if let Some(world) = &mut self.world {
            world.set_pause_interaction(hover, pressed, focus);
        }
    }

    fn pause_menu_key(
        &mut self,
        key: KeyCode,
        state: ElementState,
        repeat: bool,
    ) -> Result<Option<Outcome>, String> {
        if state == ElementState::Pressed {
            if repeat {
                return Ok(None);
            }
            if key == KeyCode::Escape {
                return self.pause_input(PauseIntent::Escape);
            }
            let direction = match key {
                KeyCode::ArrowLeft | KeyCode::ArrowUp => Some(-1),
                KeyCode::ArrowRight | KeyCode::ArrowDown => Some(1),
                _ => None,
            };
            if let Some(direction) = direction {
                let next = self.world.as_ref().and_then(|world| {
                    world.next_pause_focus(self.pause_keyboard.focused(), direction)
                });
                self.pause_key = None;
                self.pause_keyboard.select(next);
                self.pause_pointer.press(None);
                self.set_pause_ui_interaction(None, None, next);
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                return Ok(None);
            }
            if matches!(key, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space)
                && self.pause_keyboard.press().is_some()
            {
                self.pause_key = Some(key);
                self.pause_pointer.press(None);
                self.set_pause_ui_interaction(
                    None,
                    self.pause_keyboard.pressed(),
                    self.pause_keyboard.focused(),
                );
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            return Ok(None);
        }

        if self.pause_key == Some(key) {
            self.pause_key = None;
            let intent = self.pause_keyboard.release();
            self.set_pause_ui_interaction(None, None, self.pause_keyboard.focused());
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            if let Some(intent) = intent {
                return self.pause_input(intent);
            }
        }
        Ok(None)
    }

    fn new(
        mut race: Option<Race>,
        options: DesktopOptions,
        screenshot: Option<PathBuf>,
        loading_events: Option<mpsc::Receiver<LoadingMessage>>,
    ) -> Result<Self, String> {
        let assets = match race.as_mut() {
            Some(race) => Some(race.visuals.take().ok_or("Missing desktop race assets")?),
            None => None,
        };
        let loading_capture_pending = screenshot.is_some();
        let loading_stage_capture_enabled = screenshot.is_some()
            && std::env::var_os("OPENKART_CAPTURE_LOADING_STAGES")
                .is_some_and(|value| value == "1" || value == "true");
        let capture_script = CaptureScript::from_env(screenshot.is_some())?;
        let display = NormalRaceDisplay::new(false);
        let display = if screenshot.is_some() {
            display
        } else {
            display.with_result_confirmation()
        };
        Ok(Self {
            observer: None,
            preview: None,
            race,
            loading_events,
            assets,
            session: None,
            entry_renderer: None,
            world: None,
            client: None,
            window: None,
            input: DesktopInput::new(options.controls),
            logical_size: [options.width, options.height],
            physical_size: [options.width, options.height],
            scale_factor: 1.0,
            fullscreen: options.fullscreen,
            video: VideoSettings {
                antialiasing: options.antialiasing,
                boost_blur: options.boost_blur,
                adaptive_fov: options.adaptive_fov,
                z7_head_effect: options.z7_head_effect,
                display_filter: options.display_filter,
            },
            audio_config: options.audio,
            audio: None,
            audio_reset_pending: false,
            screenshot,
            capture_script,
            last_wall: Instant::now(),
            display,
            loading_status_text: None,
            loading_stage_started: Instant::now(),
            loading_wait_seconds: 0,
            clock: SimulationClock::new(),
            ticks: 0,
            occluded: false,
            ghost_recorder: None,
            pointer: None,
            pause_pointer: PausePointer::default(),
            pause_keyboard: PauseKeyboard::default(),
            pause_key: None,
            failure: None,
            share_status: None,
            clipboard: None,
            display_title: None,
            painted_notice: None,
            loading_capture_pending,
            loading_stage_capture_enabled,
            captured_loading_stages: HashSet::new(),
            capture_retry_pending: false,
            settlement_complete: false,
            released_observation: None,
            result: None,
        })
    }

    fn set_loading_status(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.loading_status_text = Some(message.clone());
        self.loading_stage_started = Instant::now();
        self.loading_wait_seconds = 0;
        self.publish_loading_status(message);
    }

    fn set_loading_status_with_renderer(
        &mut self,
        message: impl Into<String>,
        renderer: &mut BevyRenderer,
    ) {
        let message = message.into();
        self.loading_status_text = Some(message.clone());
        self.loading_stage_started = Instant::now();
        self.loading_wait_seconds = 0;
        self.publish_loading_status_with_renderer(message, Some(renderer));
    }

    fn publish_loading_status(&mut self, message: String) {
        self.publish_loading_status_with_renderer(message, None);
    }

    fn publish_loading_status_with_renderer(
        &mut self,
        message: String,
        renderer: Option<&mut BevyRenderer>,
    ) {
        let update = display_event(
            &mut self.display,
            RaceDisplayEvent::LoadingStatus { message },
            self.capture_script.ticks > 0,
        );
        self.apply_display(update);
        self.paint_display_notice_with_renderer(renderer);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn refresh_loading_wait(&mut self) {
        if self.race.is_some() || self.loading_events.is_none() {
            return;
        }
        let seconds = self.loading_stage_started.elapsed().as_secs();
        if seconds < 1 || seconds <= self.loading_wait_seconds {
            return;
        }
        self.loading_wait_seconds = seconds;
        if let Some(message) = self.loading_status_text.as_ref() {
            self.publish_loading_status(format!(
                "{message}{}",
                crate::loading_text::get("elapsed").replace("{seconds}", &seconds.to_string())
            ));
        }
    }

    fn poll_loading_events(&mut self) {
        let messages = self
            .loading_events
            .as_ref()
            .map(|receiver| receiver.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        for message in messages {
            match message {
                LoadingMessage::Progress(message) => self.set_loading_status(message),
                LoadingMessage::Ready(Ok(mut race)) => {
                    #[cfg(feature = "perf-timing")]
                    crate::perf_timing::event(format_args!("ready_received"));
                    self.loading_events = None;
                    match race.visuals.take() {
                        Some(assets) => {
                            self.assets = Some(assets);
                            self.race = Some(race);
                            self.set_loading_status(crate::loading_text::get("preparing_scene"));
                        }
                        None => self.display_failure(
                            RaceDisplayEvent::ResourceFailed {
                                attempt: 1,
                                retryable: false,
                            },
                            "Missing desktop race assets".into(),
                        ),
                    }
                }
                LoadingMessage::Ready(Err(error)) => {
                    self.loading_events = None;
                    self.display_failure(
                        RaceDisplayEvent::ResourceFailed {
                            attempt: 1,
                            retryable: false,
                        },
                        error,
                    );
                }
            }
        }
    }

    fn pause_input(&mut self, intent: PauseIntent) -> Result<Option<Outcome>, String> {
        let plan = self.display.plan();
        if !plan.input_active
            || !matches!(
                plan.action,
                RaceDisplayAction::Draw {
                    advance_clock: true
                }
            )
        {
            return Ok(None);
        }
        let Some(session) = self.session.as_mut() else {
            return Ok(None);
        };
        let command = race_pause(&mut self.observer, session, self.clock.sim_ms(), intent)?;
        if command.is_some() {
            self.input.clear();
            self.pause_pointer.press(None);
            self.pause_keyboard.cancel();
            self.pause_key = None;
            self.set_pause_ui_interaction(None, None, None);
            if command == Some(PauseCommand::Retry) {
                self.restart_race()?;
                self.send_display(RaceDisplayEvent::RaceRestarted);
            }
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        Ok((command == Some(PauseCommand::Leave)).then_some(Outcome::Quit))
    }

    fn manual_reset(&mut self) -> Result<(), String> {
        if !self
            .session
            .as_ref()
            .is_some_and(|session| manual_reset_allowed(session.last.phase, session.last.finished))
        {
            return Ok(());
        }
        let accepted = self
            .session
            .as_mut()
            .ok_or("Race session is unavailable")?
            .request_reset(self.clock.sim_ms())?;
        if accepted {
            if let Some(observer) = &mut self.observer {
                observer.reset();
            }
            self.audio_reset_pending = true;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        Ok(())
    }

    fn activity(&mut self, event: RaceDisplayEvent) -> Result<(), String> {
        let update = display_event(&mut self.display, event, self.capture_script.ticks > 0);
        if !update.plan.input_active {
            self.input.clear();
            self.pause_pointer.press(None);
            self.pause_keyboard.cancel();
            self.pause_key = None;
            self.set_pause_ui_interaction(None, None, None);
        }
        if update.suspend_input {
            if let Some(session) = self.session.as_mut() {
                let command = race_pause(
                    &mut self.observer,
                    session,
                    self.clock.sim_ms(),
                    PauseIntent::Suspend,
                )?;
                if self.capture_script.ticks > 0 {
                    eprintln!(
                        "capture activity command={command:?} phase={} race_ms={}",
                        session.last.phase, session.last.time_ms
                    );
                }
            }
        }
        self.apply_display(update);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        Ok(())
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        self.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        let plan = self.display.plan();
        let [width, height] = self.logical_size;
        let mut attributes = Window::default_attributes()
            .with_title(plan.notice_text.unwrap_or("OpenKart"))
            .with_inner_size(LogicalSize::new(width, height))
            .with_max_inner_size(PhysicalSize::new(MAX_BACKBUFFER_DIM, MAX_BACKBUFFER_DIM));
        if self.fullscreen {
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|err| err.to_string())?,
        );
        self.scale_factor = sanitized_scale_factor(window.scale_factor());
        let PhysicalSize { width, height } = window.inner_size();
        self.physical_size = clamp_physical_size(width, height);
        self.window = Some(window.clone());
        self.update_surface_availability();
        window.request_redraw();
        Ok(())
    }

    fn open_candidate(&mut self, attempt: u32) {
        let window = self.window.as_ref().unwrap().clone();
        if self.entry_renderer.is_none() {
            self.set_loading_status(crate::loading_text::get("preparing_graphics"));
        }
        let result = if let Some(renderer) = self.entry_renderer.take() {
            if renderer.gpu_lost() {
                self.entry_renderer = Some(renderer);
                self.send_display(RaceDisplayEvent::DeviceLost);
                window.request_redraw();
                return;
            }
            Ok(renderer)
        } else {
            pollster::block_on(BevyRenderer::create_desktop_with_preview(
                window.clone(),
                self.physical_size,
                self.preview.is_some(),
            ))
        };
        let renderer = match result {
            Ok(renderer) => renderer,
            Err(error) => {
                self.display_failure(RaceDisplayEvent::DeviceFailed, error.to_string());
                return;
            }
        };
        self.entry_renderer = Some(renderer);
        self.paint_display_notice();

        if self.race.is_none() {
            return;
        }
        self.set_loading_status(crate::loading_text::get("reading_race_pack"));
        let renderer = self.entry_renderer.take().unwrap();

        let fault = self.capture_script.display_fault;
        if matches!(
            fault,
            Some(CaptureDisplayFault::Resource | CaptureDisplayFault::ResourceRetry)
        ) {
            self.capture_script.display_fault = None;
            let retryable = matches!(fault, Some(CaptureDisplayFault::ResourceRetry));
            self.entry_renderer = Some(renderer);
            self.capture_retry_pending = retryable;
            self.display_failure(
                RaceDisplayEvent::ResourceFailed { attempt, retryable },
                "Capture-injected race resource failure".into(),
            );
            return;
        }
        let race = self.race.as_mut().expect("race is loaded");
        let client = match race.pack.take_client() {
            Ok(client) => client,
            Err(error) => {
                self.entry_renderer = Some(renderer);
                self.display_failure(
                    RaceDisplayEvent::ResourceFailed {
                        attempt,
                        retryable: true,
                    },
                    error,
                );
                return;
            }
        };
        match self.load_candidate(renderer, client) {
            Ok(()) => {
                self.failure = None;
                self.send_display(RaceDisplayEvent::ResourcesReady { attempt });
                window.request_redraw();
            }
            Err(error) => self.display_failure(
                RaceDisplayEvent::ResourceFailed {
                    attempt,
                    retryable: false,
                },
                error,
            ),
        }
    }

    fn build_candidate(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
    ) -> Result<
        (
            crate::host::bootstrap::BootstrappedRace,
            WorldScene,
            Option<BestRecorder>,
        ),
        String,
    > {
        let diagnostics = self.capture_script.ticks > 0;
        if diagnostics {
            renderer
                .scene_evidence_capture(true)
                .map_err(|err| err.to_string())?;
        }

        let visuals = self.assets.take().ok_or("Missing race assets")?;
        self.set_loading_status_with_renderer(
            crate::loading_text::get("reading_track_textures"),
            renderer,
        );
        let track_id = &self.race.as_ref().expect("race is loaded").ids[0];
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("textures");
        let track_textures = track_texture_directories(
            client,
            visuals.track.root(),
            track_id,
            self.screenshot.is_some(),
        )?;
        #[cfg(feature = "perf-timing")]
        drop(_timing);
        self.set_loading_status_with_renderer(crate::loading_text::get("building_scene"), renderer);
        let race = self.race.as_ref().expect("race is loaded");
        let start_slot = race.start_slot();
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("bootstrap");
        let boot = race.bootstrap(
            renderer,
            client,
            &visuals,
            start_slot,
            false,
            Some(&track_textures),
        )?;
        #[cfg(feature = "perf-timing")]
        drop(_timing);
        let ghost_playback = race.ghost_playback.clone();
        let ghost_recorder = race.recording_allowed.then(|| {
            BestRecorder::new(race.competition.clone(), &race.ids[0]).with_start_slot(start_slot)
        });
        self.set_loading_status_with_renderer(crate::loading_text::get("loading_actors"), renderer);
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("actors");
        let world = WorldScene::load(
            renderer,
            client,
            &visuals,
            &boot,
            self.video,
            self.screenshot.is_some(),
            ghost_playback,
            &track_textures,
        )?;

        if self.race.as_ref().expect("race is loaded").refresh_best {
            self.assets = Some(visuals);
        }
        Ok((boot, world, ghost_recorder))
    }

    fn load_candidate(
        &mut self,
        mut renderer: BevyRenderer,
        mut client: Client<'static>,
    ) -> Result<(), String> {
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("load_candidate");
        let (boot, mut world, ghost_recorder) =
            match self.build_candidate(&mut renderer, &mut client) {
                Ok(candidate) => candidate,
                Err(error) => {
                    let _ = renderer.simulation_cancel_entry();
                    self.entry_renderer = Some(renderer);
                    return Err(error);
                }
            };
        let laps = self.race.as_ref().expect("race is loaded").laps;
        let track_id = self.race.as_ref().expect("race is loaded").ids[0].clone();
        let mut session = NativeSession::new(
            renderer,
            boot.session,
            boot.race,
            laps,
            boot.spawn_position,
            boot.track_scene,
            boot.track_scene_nodes,
            false,
            boot.road_sounds,
        );
        session.retain_audio_cues();
        if let Err(error) = session
            .begin()
            .and_then(|()| world.reset_race_presentation(&mut session.engine))
        {
            world.dispose(&mut session.engine);
            session.end();
            self.entry_renderer = Some(session.engine);
            return Err(error);
        }

        self.set_loading_status_with_renderer(
            crate::loading_text::get("loading_audio"),
            &mut session.engine,
        );
        let mut audio = AudioEngine::load(
            &mut client,
            &track_id,
            boot.vehicle_presentation["engineSound"]
                .as_str()
                .unwrap_or_default(),
            boot.engine_grade,
            self.audio_config.clone(),
            self.screenshot.is_some() && !self.capture_script.audio,
        );
        if audio.has_output() {
            if let Some(folder) = boot.pet.as_ref().and_then(|pet| pet.sound_folder.as_deref()) {
                audio.load_pet_cues(&mut client, folder);
            }
            audio.load_map_item_cues(&mut client, &boot.map_items);
            let result = world
                .course_audio_plan(&boot.admitted_events)
                .and_then(|(view, plan)| {
                    audio.load_course(
                        &mut client,
                        &mut session.engine,
                        view,
                        &plan,
                        boot.track_scene,
                        |object| boot.track_object_nodes.get(&object).copied(),
                        self.capture_script.audio,
                    )
                });
            if let Err(err) = result {
                eprintln!("course audio unavailable: {err}");
            }
        }
        let audio_unavailable = match audio.status() {
            crate::host::audio::AudioStatus::Degraded { assets, device } => {
                eprintln!("audio degraded: {}", assets.join("; "));
                if let Some(err) = device {
                    eprintln!("audio output unavailable: {err}");
                }
                true
            }
            crate::host::audio::AudioStatus::Unavailable(err) => {
                eprintln!("audio output unavailable: {err}");
                true
            }
            _ => false,
        };
        self.set_loading_status_with_renderer(
            if audio_unavailable {
                crate::loading_text::get("ready_without_audio")
            } else {
                crate::loading_text::get("ready")
            },
            &mut session.engine,
        );
        self.audio = Some(audio);

        self.last_wall = Instant::now();
        self.clock = SimulationClock::with_max_frame_advance(boot.max_frame_advance_ms);
        self.ticks = 0;
        self.session = Some(session);
        self.world = Some(world);
        client.release_archives();
        self.client = Some(client);
        self.ghost_recorder = ghost_recorder;
        Ok(())
    }

    fn build_summary(&self, outcome: Outcome) -> Summary {
        let observation = self
            .session
            .as_ref()
            .map(|session| &session.last)
            .or(self.released_observation.as_ref());
        self.race
            .as_ref()
            .expect("race summary requires a loaded race")
            .summary_from_observation(
                outcome,
                observation.unwrap_or(&crate::host::FrameObservation::default()),
                self.ticks,
            )
    }

    fn send_display(&mut self, event: RaceDisplayEvent) {
        let update = display_event(&mut self.display, event, self.capture_script.ticks > 0);
        self.apply_display(update);
    }

    fn apply_display(&mut self, update: RaceDisplayUpdate) {
        if update.release_candidate {
            self.release_candidate();
        }
        self.sync_display_notice();
    }

    fn copy_race(&mut self) {
        let Some(command) = self
            .race
            .as_ref()
            .and_then(|race| race.share_command.as_deref())
        else {
            return;
        };
        // Retain ownership while the app lives on selection-based desktops.
        let result = arboard::Clipboard::new().and_then(|mut clipboard| {
            clipboard.set_text(command.to_owned())?;
            self.clipboard = Some(clipboard);
            Ok(())
        });
        self.share_status = Some(match result {
            Ok(()) => " · Race command copied",
            Err(err) => {
                eprintln!("Clipboard unavailable ({err}). Launch command: {command}");
                " · Copy failed, see terminal"
            }
        });
        self.sync_display_notice();
    }

    fn sync_display_notice(&mut self) {
        let Some(window) = &self.window else { return };
        let plan = self.display.plan();
        let mut title = plan.notice_text.unwrap_or("OpenKart").to_owned();
        if let Some(hint) = plan.prompt_text {
            title.push_str(&format!(" — {hint}"));
        } else if plan.notice.is_none() {
            if self.results_ready() {
                title.push_str(" — Enter: race again · Esc: exit");
                if self
                    .race
                    .as_ref()
                    .is_some_and(|race| race.share_command.is_some())
                {
                    title.push_str(self.share_status.unwrap_or(" · C: copy race"));
                }
            }
            if let Some(notice) = &self.race.as_ref().expect("race is loaded").record_notice {
                title.push_str(&format!(" — {notice}"));
            }
        }
        if self.display_title.as_deref() == Some(&title) {
            return;
        }
        window.set_title(&title);
        self.display_title = Some(title);
        self.painted_notice = None;
        window.request_redraw();
    }

    fn results_ready(&self) -> bool {
        self.display.can_dismiss_results(
            self.session
                .as_ref()
                .is_some_and(|session| session.last.results_complete),
            self.audio
                .as_ref()
                .is_none_or(AudioEngine::result_music_complete),
            self.settlement_complete,
        )
    }

    fn restart_race(&mut self) -> Result<(), String> {
        // The simulation spawn, recorder slot, actors, route owners and HUD are
        // built together. Retire them together when the stored replay changes.
        if self
            .race
            .as_mut()
            .ok_or("Missing race")?
            .refresh_best_for_retry()
        {
            let client = self.client.take().ok_or("Missing race client")?;
            self.release_candidate();
            let renderer = self.entry_renderer.take().ok_or("Missing race renderer")?;
            self.load_candidate(renderer, client)?;
        }
        let session = self.session.as_mut().ok_or("Missing race session")?;
        if let Some(recorder) = &mut self.ghost_recorder {
            recorder.cancel(session);
        }
        session.restart(self.clock.sim_ms())?;
        if let Some(world) = &mut self.world {
            world.reset_race_presentation(&mut session.engine)?;
        }
        self.audio_reset_pending = true;
        self.settlement_complete = false;
        if let Some(observer) = &mut self.observer {
            observer.retry();
        }
        if let Some(preview) = &mut self.preview {
            preview.retry();
        }
        Ok(())
    }

    fn replay_after_results(&mut self) -> Result<Option<Outcome>, String> {
        self.restart_race()?;
        let session = self.session.as_mut().ok_or("Missing race session")?;
        session
            .engine
            .race_lifecycle_command(
                session.session,
                session.race,
                openkart_renderer::SET_RACE_RECORD_TARGET,
                &[f64::from(
                    self.race
                        .as_ref()
                        .expect("race is loaded")
                        .current_best_ms
                        .unwrap_or_default(),
                )],
            )
            .map_err(|err| err.to_string())?;
        self.input.clear();
        self.pause_pointer.press(None);
        self.ticks = 0;
        self.race.as_mut().expect("race is loaded").new_record = false;
        self.send_display(RaceDisplayEvent::RaceRestarted);
        Ok(None)
    }

    fn paint_display_notice(&mut self) -> bool {
        self.paint_display_notice_with_renderer(None)
    }

    fn paint_display_notice_with_renderer(
        &mut self,
        external_renderer: Option<&mut BevyRenderer>,
    ) -> bool {
        if self.occluded || self.physical_size.contains(&0) {
            return false;
        }
        let plan = self.display.plan();
        let Some(notice) = plan.notice else {
            return false;
        };
        let status = self.display.loading_status().map(str::to_owned);
        let key = (notice, self.physical_size, status.clone());
        if self.painted_notice == Some(key.clone()) {
            return true;
        }
        let backdrop = self
            .world
            .as_ref()
            .filter(|_| plan.backdrop == RaceBackdrop::RetainRace)
            .and_then(|world| world.notice_backdrop(self.physical_size));
        let renderer = match external_renderer {
            Some(renderer) => renderer,
            None => {
                let renderer = self
                    .entry_renderer
                    .as_mut()
                    .or_else(|| self.session.as_mut().map(|session| &mut session.engine));
                let Some(renderer) = renderer else {
                    return false;
                };
                renderer
            }
        };
        let stage_capture = if self.loading_stage_capture_enabled {
            status
                .as_deref()
                .and_then(loading_capture_stage)
                .filter(|(stage, _)| !self.captured_loading_stages.contains(stage))
        } else {
            None
        };
        let capture_stage = if self.loading_capture_pending {
            None
        } else {
            stage_capture
        };
        let capture = if self.loading_capture_pending {
            self.screenshot.as_ref().map(|path| {
                let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
                if let Err(error) = std::fs::create_dir_all(parent) {
                    eprintln!("cannot create loading screenshot directory: {error}");
                }
                parent.join("loading-screen.png")
            })
        } else if let Some((_, filename)) = capture_stage {
            self.screenshot.as_ref().map(|path| {
                let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
                if let Err(error) = std::fs::create_dir_all(parent) {
                    eprintln!("cannot create loading screenshot directory: {error}");
                }
                parent.join(filename)
            })
        } else {
            plan.prompt
                .and(self.screenshot.as_ref())
                .map(|path| path.with_extension("notice.png"))
        };
        match notice::draw(
            renderer,
            self.physical_size,
            plan,
            backdrop,
            status.as_deref(),
            capture.as_deref(),
        ) {
            Ok(true) => {
                self.painted_notice = Some(key);
                if self.loading_capture_pending && capture.is_some() {
                    self.loading_capture_pending = false;
                }
                if let Some((stage, _)) = capture_stage.filter(|_| capture.is_some()) {
                    self.captured_loading_stages.insert(stage);
                }
                if self.capture_script.ticks > 0 {
                    eprintln!("capture race notice presented {notice:?} path={capture:?}");
                } else if capture.is_some() {
                    eprintln!(
                        "loading screen capture {}",
                        capture.as_ref().unwrap().display()
                    );
                }
                true
            }
            Ok(false) => false,
            Err(error) => {
                eprintln!("race notice uses the window title: {error}");
                false
            }
        }
    }

    fn display_failure(&mut self, event: RaceDisplayEvent, error: String) {
        // Device creation can fail before the candidate takes its pack.
        if let Some(race) = &mut self.race {
            race.pack.prepared = None;
        }
        self.send_display(event);
        self.set_loading_status(crate::loading_text::get("failed"));
        let plan = self.display.plan();
        if let Some(notice) = plan.notice_text {
            eprintln!("{notice}: {error}");
        }
        self.failure = (plan.prompt != Some(RaceDisplayPrompt::RetryOrLeave)).then_some(error);
    }

    fn close_race(&mut self, event_loop: &ActiveEventLoop, outcome: Outcome) {
        self.send_display(RaceDisplayEvent::Exit);
        if self.display.plan().action == RaceDisplayAction::Exit {
            let result = match self.failure.take() {
                Some(error) => Err(self
                    .display
                    .plan()
                    .notice_text
                    .map_or_else(|| error.clone(), |title| format!("{title}: {error}"))),
                None => Ok(outcome),
            };
            self.stop(event_loop, result);
        }
    }

    fn release_candidate(&mut self) {
        self.client = None;
        let mut audio = self.audio.take();
        if let Some(mut session) = self.session.take() {
            if let Some(audio) = audio.as_mut() {
                if let Err(err) = audio.release_course(&mut session.engine) {
                    eprintln!("course audio release: {err}");
                }
                audio.stop();
            }
            if let Some(recorder) = self.ghost_recorder.as_mut() {
                recorder.cancel(&mut session);
            }
            if let Some(mut world) = self.world.take() {
                world.dispose(&mut session.engine);
            }
            session.end();
            self.released_observation = Some(session.last.clone());
            self.entry_renderer = Some(session.engine);
        }
        self.ghost_recorder = None;
    }

    fn stop(&mut self, event_loop: &ActiveEventLoop, result: Result<Outcome, String>) {
        if self.result.is_none() {
            self.result = Some(result.and_then(|outcome| {
                if self.race.is_some() {
                    Ok(self.build_summary(outcome))
                } else {
                    Err("Race loading was cancelled".into())
                }
            }));
            self.release_candidate();
            self.entry_renderer.take();
            self.window.take();
        }
        event_loop.exit();
    }

    fn viewport_metrics(&self) -> ViewportMetrics {
        ViewportMetrics::from_physical(self.physical_size, self.scale_factor)
    }

    fn update_surface_availability(&mut self) {
        let available = !self.physical_size.contains(&0) && !self.occluded;
        self.send_display(RaceDisplayEvent::SurfaceAvailable { available });
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        if !available {
            self.painted_notice = None;
            if let Some(audio) = &mut self.audio {
                audio.set_paused(true);
            }
        }
    }

    fn restore_display_device(&mut self) {
        let window = self.window.as_ref().unwrap().clone();
        if self.session.is_some() {
            // Replacing the desktop swapchain leaves the old drawable
            // unavailable. The race observation still stays frozen.
            self.send_display(RaceDisplayEvent::BackdropUnavailable {
                backdrop: RaceBackdrop::RetainRace,
            });
        }
        let renderer = self
            .session
            .as_mut()
            .map(|session| &mut session.engine)
            .or(self.entry_renderer.as_mut());
        let Some(renderer) = renderer else { return };
        let result = renderer.gpu_retire_lost().and_then(|()| {
            if self.capture_script.fail_replacement {
                return Err("Capture-injected GPU replacement failure".into());
            }
            let device = pollster::block_on(BevyGpuReplacement::create_desktop_with_preview(
                window.clone(),
                self.physical_size,
                self.preview.is_some(),
            ))?;
            renderer.restore_gpu(device)
        });
        match result {
            Ok(()) => {
                self.send_display(RaceDisplayEvent::DeviceRestored);
                window.request_redraw();
            }
            Err(error) => self.display_failure(RaceDisplayEvent::DeviceFailed, error.to_string()),
        }
    }

    fn draw(&mut self) -> Result<Option<Outcome>, String> {
        let result = self.draw_candidate();
        if let Some(client) = self.client.as_mut() {
            client.release_archives();
        }
        result
    }

    fn draw_candidate(&mut self) -> Result<Option<Outcome>, String> {
        let metrics = self.viewport_metrics();
        let diagnostics = self.capture_script.ticks > 0;
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.engine.gpu_lost())
            && self.display.plan().action != RaceDisplayAction::RestoreDevice
        {
            self.send_display(RaceDisplayEvent::DeviceLost);
            if let Some(audio) = &mut self.audio {
                audio.set_paused(true);
            }
        }
        if self.display.plan().action == RaceDisplayAction::RestoreDevice {
            self.restore_display_device();
        }
        if self.display.plan().notice
            == Some(openkart_renderer::race_display_handoff::RaceDisplayNotice::RecoveringGraphics)
        {
            self.paint_display_notice();
        }
        let Some(session) = self.session.as_mut() else {
            return Ok(None);
        };
        let Some(draw_clock) = self.display.plan().fixed_draw(session.last.phase) else {
            return Ok(None);
        };
        let advance_clock = draw_clock == FixedRaceDraw::Advance;
        let world = self.world.as_mut().unwrap();
        world
            .resize(&mut session.engine, self.physical_size)
            .map_err(|err| err.to_string())?;

        let capture = self.screenshot.is_some();
        let now = Instant::now();
        let elapsed_ms = now.saturating_duration_since(self.last_wall).as_secs_f64() * 1000.0;
        self.last_wall = now;

        if draw_clock == FixedRaceDraw::Prime {
            let sim_ms = self.clock.sim_ms();
            session.advance(sim_ms, &[])?;
            if let Some(observer) = &mut self.observer {
                observer.advance(session, sim_ms, std::iter::empty(), false);
            }
            let primed = &session.last;
            if diagnostics {
                eprintln!(
                    "capture race display prime tick={} sim_ms={sim_ms} race_ms={} phase={} generation={}",
                    self.ticks, primed.time_ms, primed.phase, primed.revision.generation
                );
            }
        } else if capture && advance_clock {
            // Advance a deterministic settling interval so suspension rests
            // cleanly on the road surface before capturing the frame. Env
            // ranges optionally script held inputs for release screenshots.
            let script = &self.capture_script;
            let from_tick = self.ticks;
            let last_tick = match script.display_fault {
                Some(CaptureDisplayFault::Surface(tick) | CaptureDisplayFault::Device(tick)) => {
                    tick
                }
                _ => script.ticks,
            };
            let mut state = if from_tick == 0 {
                [false; 8]
            } else {
                script.action_states(from_tick)
            };
            #[cfg(feature = "capture-placement")]
            let mut placements = script
                .placements
                .iter()
                .filter(|p| p.tick > from_tick)
                .peekable();
            let client = self.client.as_mut().expect("race client is loaded");
            let mut finish_picture_at = None;
            for tick in (from_tick + 1)..=last_tick {
                let next = script.action_states(tick);
                let mut edges = Vec::new();
                for (slot, action) in ACTION_SLOTS.iter().enumerate() {
                    if next[slot] != state[slot] {
                        edges.push(InputEdge {
                            action: *action,
                            down: next[slot],
                        });
                    }
                }
                state = next;
                let sim_ms = self.clock.step_fixed(f64::from(TICK_MS));
                let mut edges = edges
                    .into_iter()
                    .map(|edge| TimedInputEdge {
                        action: edge.action,
                        down: edge.down,
                        event_at_ms: sim_ms,
                    })
                    .collect::<Vec<_>>();
                self.ticks += 1;
                let focus_edge = script
                    .focus_loss
                    .iter()
                    .any(|&(start, end)| tick == start || tick == end);
                if focus_edge {
                    let focused = !script
                        .focus_loss
                        .iter()
                        .any(|&(start, end)| tick >= start && tick < end);
                    let event = RaceDisplayEvent::FocusChanged { focused };
                    let update = display_event(&mut self.display, event, diagnostics);
                    let command = if update.suspend_input {
                        race_pause(&mut self.observer, session, sim_ms, PauseIntent::Suspend)?
                    } else {
                        None
                    };
                    eprintln!(
                        "capture focus fixture tick={tick} focused={focused} command={command:?} phase={} race_ms={}",
                        session.last.phase, session.last.time_ms
                    );
                    edges.clear();
                }
                let pause_edge = script
                    .pause
                    .is_some_and(|(start, end)| tick == start || tick == end);
                if pause_edge {
                    race_pause(&mut self.observer, session, sim_ms, PauseIntent::Toggle)?;
                }
                if let Some((_, xy)) = script.pause_click.filter(|&(at, _)| at == tick) {
                    let hit = world.pause_hit(&mut session.engine, xy)?;
                    self.pause_pointer.press(hit);
                    let intent = self.pause_pointer.release(hit);
                    let command = if let Some(intent) = intent {
                        race_pause(&mut self.observer, session, sim_ms, intent)?
                    } else {
                        None
                    };
                    eprintln!(
                        "capture pause click tick={tick} point={xy:?} intent={intent:?} command={command:?}"
                    );
                    if command == Some(PauseCommand::Leave) {
                        return Ok(Some(Outcome::Quit));
                    }
                    if command == Some(PauseCommand::Retry) {
                        self.restart_race()?;
                        self.send_display(RaceDisplayEvent::RaceRestarted);
                        return Ok(None);
                    }
                }
                let previous_slots = session.last.slots;
                let was_finished = session.last.finished;
                if script.finish_tick == Some(tick) {
                    // Start the capture immediately after the last route gate.
                    // The real lifecycle still owns the result and rider motion.
                    session
                        .engine
                        .simulation_write(
                            session.session,
                            3,
                            6,
                            0,
                            1,
                            &[f64::from(self.race.as_ref().expect("race is loaded").laps) + 1.],
                        )
                        .map_err(|err| err.to_string())?;
                    eprintln!("capture finish fixture tick={tick} injects final route progress");
                }
                #[cfg(feature = "capture-placement")]
                if placements
                    .peek()
                    .is_some_and(|placement| placement.tick == tick)
                {
                    let placement = placements.next().unwrap();
                    let mut values = [0.; 12];
                    values[..9].copy_from_slice(&placement.pose);
                    values[9] = placement.section.into();
                    session
                        .engine
                        .race_automation_teleport(session.session, session.race, &values)
                        .map_err(|err| err.to_string())?;
                    eprintln!(
                        "capture positioning fixture tick={tick} section={} pose={:?}",
                        placement.section, placement.pose
                    );
                }
                advance_observed(session, &mut self.observer, sim_ms, &edges)?;
                let impact = session.audio_frame(
                    self.race.as_ref().expect("race is loaded").laps,
                    false,
                    false,
                );
                let just_finished = !was_finished && session.last.finished;
                if just_finished && script.audit_finish {
                    finish_picture_at = Some(tick + 20);
                }
                let reset = script.reset_tick == Some(tick);
                if reset && session.request_reset(sim_ms)? {
                    if let Some(observer) = &mut self.observer {
                        observer.reset();
                    }
                }
                if script.audio {
                    if let Some(audio) = self.audio.as_mut().filter(|audio| audio.has_output()) {
                        audio.update_course(&mut session.engine, &session.last, reset)?;
                    }
                }
                if tick < last_tick
                    && (tick % 30 == 0
                        || script
                            .draw
                            .iter()
                            .any(|&(start, end)| tick >= start && tick < end)
                        || previous_slots != session.last.slots
                        || !edges.is_empty()
                        || pause_edge
                        || impact.collision > 15.0
                        || impact.steering_collision > 15.0
                        || just_finished
                        || finish_picture_at == Some(tick)
                        || reset)
                {
                    let finish = world
                        .draw(
                            &mut session.engine,
                            client,
                            &session.last,
                            0.,
                            self.race.as_ref().expect("race is loaded").laps,
                            metrics,
                            (
                                self.race.as_ref().expect("race is loaded").new_record,
                                self.race.as_ref().expect("race is loaded").current_best_ms,
                            ),
                        )
                        .map_err(|err| err.to_string())?;
                    if finish_picture_at == Some(tick) {
                        if let (Some(path), Some(frame)) = (&self.screenshot, finish) {
                            let path = path.with_extension("finish.png");
                            world
                                .save_png(&mut session.engine, &path)
                                .map_err(|err| err.to_string())?;
                            eprintln!("capture finish authored frame {} {frame:?}", path.display());
                        }
                    }
                    if script.audit_rider && (pause_edge || session.last.phase == 5) {
                        let pose = world.rider_pose(&mut session.engine)?;
                        world
                            .draw(
                                &mut session.engine,
                                client,
                                &session.last,
                                0.,
                                self.race.as_ref().expect("race is loaded").laps,
                                metrics,
                                (
                                    self.race.as_ref().expect("race is loaded").new_record,
                                    self.race.as_ref().expect("race is loaded").current_best_ms,
                                ),
                            )
                            .map_err(|err| err.to_string())?;
                        world.verify_rider_pose(
                            &mut session.engine,
                            &pose,
                            tick,
                            session.last.time_ms,
                        )?;
                    }
                    let (motion, face) = world.rider_motion(&mut session.engine)?;
                    eprintln!(
                        "capture checkpoint tick={tick} phase={} boost={} speed={:.1} section={} slots={:?} reset={reset} rider_motion={motion} rider_face={face} finished={} raw_ms={sim_ms} race_ms={}",
                        session.last.phase,
                        session.last.booster_state,
                        session.last.speed_kmh,
                        session.last.section,
                        session.last.slots,
                        session.last.finished,
                        session.last.time_ms
                    );
                    eprintln!(
                        "capture race vehicle tick={tick} boost={} {}",
                        session.last.booster_state,
                        world.race_vehicle_evidence(&session.engine)?
                    );
                }
            }
        } else if !advance_clock {
            // Entry and recovery submit the current lifecycle observation.
        } else if session.last.finished {
            // A failed submission retries the same lifecycle and rider pose.
            // Finish frames never drain driving backlog or occluded wall time.
            if let Some(step) = self
                .display
                .finish_step(elapsed_ms, self.clock.max_frame_advance_ms())
            {
                let sim_ms = self.clock.step_fixed(step);
                session.advance(sim_ms, &[])?;
            }
        } else if let Some(sim_ms) = self.clock.accumulate(elapsed_ms) {
            let edges = self.input.take_edges_through(sim_ms);
            self.ticks += 1;
            advance_observed(session, &mut self.observer, sim_ms, &edges)?;
            if session.last.finished {
                self.display.stage_finish_event();
            }
        } else if self.input.has_pending_edges() || session.has_pending_cancel() {
            let edges = self.input.take_edges_through(self.clock.sim_ms());
            let sim_ms = self.clock.sim_ms();
            advance_observed(session, &mut self.observer, sim_ms, &edges)?;
            if session.last.finished {
                self.display.stage_finish_event();
            }
        }

        if session.last.reset_kart_action {
            self.audio_reset_pending = true;
            session.last.reset_kart_action = false;
        }
        let finished_obs = session.last.clone();
        if let Some(recorder) = self.ghost_recorder.as_mut() {
            if finished_obs.finished && !self.settlement_complete {
                self.race.as_mut().expect("race is loaded").new_record = false;
                self.race
                    .as_mut()
                    .expect("race is loaded")
                    .apply_save_result(recorder.finish_and_save(session));
            } else if let Err(error) = recorder.arm_before_start(session, &finished_obs) {
                eprintln!("{error}");
            }
        }
        if finished_obs.finished {
            self.settlement_complete = true;
        }
        let obs = finished_obs;
        if let Some(fault) = self.capture_script.display_fault {
            let (tick, device) = match fault {
                CaptureDisplayFault::Surface(tick) => (tick, false),
                CaptureDisplayFault::Device(tick) => (tick, true),
                CaptureDisplayFault::Resource | CaptureDisplayFault::ResourceRetry => {
                    unreachable!("resource fault handled before loading")
                }
            };
            if self.ticks == tick {
                self.capture_script.display_fault = None;
                eprintln!(
                    "capture race display injection tick={tick} race_ms={} phase={} device={device}",
                    obs.time_ms, obs.phase
                );
                if device {
                    session
                        .engine
                        .force_device_loss()
                        .map_err(|err| err.to_string())?;
                }
                let event = if device {
                    RaceDisplayEvent::DeviceLost
                } else {
                    RaceDisplayEvent::SurfaceRetry
                };
                display_event(&mut self.display, event, diagnostics);
                if let Some(audio) = &mut self.audio {
                    audio.set_paused(true);
                }
                return Ok(None);
            }
        }
        let render_remainder_ms = if capture {
            0.
        } else {
            draw_clock.render_remainder_ms(self.clock.render_remainder_ms())
        };
        let client = self.client.as_mut().expect("race client is loaded");
        let mut draw = |engine: &mut BevyRenderer| {
            world.draw(
                engine,
                client,
                &obs,
                render_remainder_ms,
                self.race.as_ref().expect("race is loaded").laps,
                metrics,
                (
                    self.race.as_ref().expect("race is loaded").new_record,
                    self.race.as_ref().expect("race is loaded").current_best_ms,
                ),
            )
        };
        let draw_res = match &mut self.preview {
            Some(preview) => preview.draw(&mut session.engine, self.clock.sim_ms(), draw),
            None => draw(&mut session.engine),
        };
        if self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.unavailable())
        {
            self.preview = None;
            if let Some(observer) = &mut self.observer {
                observer.preview_unavailable();
            }
            eprintln!("openkart: GPU preview unavailable or disconnected, continuing race");
        }
        let finish = match draw_res {
            Ok(finish) => finish,
            Err(err) if err.is_surface_retry() || session.engine.gpu_lost() => {
                let event = if session.engine.gpu_lost() {
                    RaceDisplayEvent::DeviceLost
                } else {
                    RaceDisplayEvent::SurfaceRetry
                };
                display_event(&mut self.display, event, diagnostics);
                if let Some(audio) = &mut self.audio {
                    audio.set_paused(true);
                }
                return Ok(None);
            }
            Err(err) => return Err(err.to_string()),
        };
        if capture && self.capture_script.audit_rider && self.ticks == 0 {
            let pose = world.rider_pose(&mut session.engine)?;
            world
                .draw(
                    &mut session.engine,
                    client,
                    &obs,
                    render_remainder_ms,
                    self.race.as_ref().expect("race is loaded").laps,
                    metrics,
                    (
                        self.race.as_ref().expect("race is loaded").new_record,
                        self.race.as_ref().expect("race is loaded").current_best_ms,
                    ),
                )
                .map_err(|err| err.to_string())?;
            world.verify_rider_pose(&mut session.engine, &pose, self.ticks, obs.time_ms)?;
        }
        if !advance_clock {
            self.last_wall = Instant::now();
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            if capture {
                eprintln!(
                    "capture race display held frame tick={} race_ms={} phase={} gpu_epoch={}",
                    self.ticks,
                    obs.time_ms,
                    obs.phase,
                    session.engine.gpu_epoch()
                );
            }
        }

        let reset = obs.phase != 5 && std::mem::take(&mut self.audio_reset_pending);
        if self.audio.as_ref().is_some_and(AudioEngine::has_output) {
            let frame = session.audio_frame(
                self.race.as_ref().expect("race is loaded").laps,
                obs.phase == 5,
                reset,
            );
            if let Some(audio) = self.audio.as_mut() {
                audio.update_course(&mut session.engine, &obs, reset)?;
                audio.update(&frame);
                if obs.phase != 5 {
                    audio.play_pet_cues(&world.take_pet_cues().map_err(|err| err.to_string())?);
                    let map_cues = std::mem::take(&mut session.last.map_audio_cues);
                    audio.play_map_item_cues(obs.phase, &map_cues);
                }
            }
        } else {
            session.last.map_audio_cues.clear();
        }
        let event = if let Some(finish) = finish {
            RaceDisplayEvent::FinishPresented {
                stage: finish.stage,
                results_visible: finish.stage == FinishStage::Results && finish.results.is_some(),
                lifecycle_complete: finish.lifecycle_complete,
                cue_complete: self
                    .audio
                    .as_ref()
                    .is_none_or(AudioEngine::result_music_complete),
                settlement_complete: self.settlement_complete,
            }
        } else {
            RaceDisplayEvent::FramePresented
        };
        let update = display_event(
            &mut self.display,
            event,
            diagnostics && (!advance_clock || finish.is_some()),
        );
        let complete = update.plan.action == RaceDisplayAction::Exit;
        let capture_path = (self.ticks >= self.capture_script.ticks)
            .then(|| self.screenshot.take())
            .flatten();
        if let Some(path) = capture_path {
            eprintln!(
                "capture race vehicle tick={} boost={} {}",
                self.ticks,
                obs.booster_state,
                world.race_vehicle_evidence(&session.engine)?
            );
            eprintln!(
                "capture telemetry phase={} step={} speed_kmh={:.1} gauge={:.4}",
                obs.phase, obs.countdown_step, obs.speed_kmh, obs.gauge_ratio
            );
            world
                .save_png(&mut session.engine, &path)
                .map_err(|err| err.to_string())?;
            eprintln!(
                "{} capture {} physical={}x{} logical={:.0}x{:.0} dpr={:.2}",
                session.engine.backend(),
                path.display(),
                metrics.physical[0],
                metrics.physical[1],
                metrics.logical[0],
                metrics.logical[1],
                metrics.scale_factor,
            );
            eprintln!(
                "{}",
                session
                    .engine
                    .scene_resource_stats()
                    .map_err(|err| err.to_string())?
            );
            self.apply_display(update);
            return Ok(Some(if complete {
                Outcome::Finished
            } else {
                Outcome::Quit
            }));
        }
        if update.release_candidate || !advance_clock {
            self.apply_display(update);
        }
        Ok(complete.then_some(Outcome::Finished))
    }
}

fn loading_capture_stage(status: &str) -> Option<(&'static str, &'static str)> {
    if status.starts_with(crate::loading_text::get("parsing_track_prefix")) {
        Some(("track", "loading-track.png"))
    } else if status.starts_with(crate::loading_text::get("building_scene_prefix")) {
        Some(("scene", "loading-scene.png"))
    } else {
        None
    }
}

fn audio_hotkey(config: &mut AudioConfig, key: KeyCode) -> bool {
    let step = |value: f64, delta: f64| (value + delta / 10.).clamp(0., 1.);
    match key {
        KeyCode::F6 => config.road_sound = !config.road_sound,
        KeyCode::F7 => config.fx_enabled = !config.fx_enabled,
        KeyCode::F8 => config.bgm_enabled = !config.bgm_enabled,
        KeyCode::F1 => config.fx_volume = step(config.fx_volume, -1.),
        KeyCode::F2 => config.fx_volume = step(config.fx_volume, 1.),
        KeyCode::F3 => config.bgm_volume = step(config.bgm_volume, -1.),
        KeyCode::F9 => config.bgm_volume = step(config.bgm_volume, 1.),
        KeyCode::F11 => *config = AudioConfig::default(),
        _ => return false,
    }
    true
}

impl ApplicationHandler for Desktop {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(err) = self.open_window(event_loop) {
                self.stop(event_loop, Err(err));
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if !self.window.as_ref().is_some_and(|window| window.id() == id) {
            return;
        }
        let result = match event {
            WindowEvent::CloseRequested
                if self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.last.finished) =>
            {
                Ok(self.results_ready().then_some(Outcome::Finished))
            }
            WindowEvent::CloseRequested => Ok(Some(Outcome::Quit)),
            WindowEvent::Resized(size) => {
                self.physical_size = clamp_physical_size(size.width, size.height);
                self.update_surface_availability();
                Ok(None)
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = sanitized_scale_factor(scale_factor);
                if let Some(window) = self.window.as_ref() {
                    let PhysicalSize { width, height } = window.inner_size();
                    self.physical_size = clamp_physical_size(width, height);
                }
                self.update_surface_availability();
                Ok(None)
            }
            WindowEvent::Occluded(value) => {
                self.occluded = value;
                self.update_surface_availability();
                self.activity(RaceDisplayEvent::VisibilityChanged { visible: !value })
                    .map(|()| None)
            }
            WindowEvent::Focused(focused) => self
                .activity(RaceDisplayEvent::FocusChanged { focused })
                .map(|()| None),
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Some([position.x, position.y]);
                (|| {
                    if self.pause_menu_open() && self.display.plan().input_active {
                        let hit = match (&self.world, &mut self.session, self.pointer) {
                            (Some(world), Some(session), Some(pointer)) => {
                                world.pause_hit(&mut session.engine, pointer)?
                            }
                            _ => None,
                        };
                        if self
                            .pause_pointer
                            .pressed()
                            .is_some_and(|pressed| Some(pressed) != hit)
                        {
                            self.pause_pointer.press(None);
                        }
                        let pressed = self.pause_pointer.pressed();
                        self.pause_keyboard.cancel();
                        self.pause_key = None;
                        self.set_pause_ui_interaction(hit, pressed, None);
                        if let Some(window) = &self.window {
                            window.request_redraw();
                        }
                    }
                    Ok(None)
                })()
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                self.pause_pointer.press(None);
                self.pause_keyboard.cancel();
                self.pause_key = None;
                self.set_pause_ui_interaction(None, None, None);
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                Ok(None)
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => (|| {
                if !self.display.plan().input_active || self.display.plan().prompt.is_some() {
                    return Ok(None);
                }
                let hit = match (&self.world, &mut self.session, self.pointer) {
                    (Some(world), Some(session), Some(pointer)) => {
                        world.pause_hit(&mut session.engine, pointer)?
                    }
                    _ => None,
                };
                self.pause_keyboard.cancel();
                self.pause_key = None;
                if state == ElementState::Pressed {
                    self.pause_pointer.press(hit);
                    self.set_pause_ui_interaction(hit, hit, None);
                } else {
                    let intent = self.pause_pointer.release(hit);
                    self.set_pause_ui_interaction(hit, None, None);
                    if let Some(intent) = intent {
                        return self.pause_input(intent);
                    }
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                Ok(None)
            })(),
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                let plan = self.display.plan();
                if !plan.input_active {
                    return;
                }
                if plan.prompt.is_none()
                    && event.state == ElementState::Pressed
                    && !event.repeat
                    && !self.input.is_bound(key)
                    && audio_hotkey(&mut self.audio_config, key)
                {
                    if let Some(audio) = &mut self.audio {
                        audio.set_config(self.audio_config.clone());
                    }
                    return;
                }
                let event_wall = Instant::now();
                let event_at_ms = self.clock.event_time_ms(
                    event_wall
                        .saturating_duration_since(self.last_wall)
                        .as_secs_f64()
                        * 1000.0,
                    matches!(
                        plan.action,
                        RaceDisplayAction::Draw {
                            advance_clock: true
                        }
                    ),
                );
                if plan.prompt.is_some() {
                    if event.state == ElementState::Pressed && !event.repeat {
                        let intent = match key {
                            KeyCode::Enter | KeyCode::NumpadEnter => {
                                RaceDisplayPromptIntent::Accept
                            }
                            KeyCode::Escape => RaceDisplayPromptIntent::Dismiss,
                            _ => return,
                        };
                        self.send_display(RaceDisplayEvent::PromptInput { intent });
                        if self.display.plan().action == RaceDisplayAction::Exit {
                            self.close_race(event_loop, Outcome::Quit);
                        }
                        if let Some(window) = &self.window {
                            window.request_redraw();
                        }
                    }
                    return;
                }
                match event.state {
                    ElementState::Pressed if self.pause_menu_open() && plan.prompt.is_none() => {
                        self.pause_menu_key(key, event.state, event.repeat)
                    }
                    ElementState::Pressed => {
                        if self
                            .session
                            .as_ref()
                            .is_some_and(|session| session.last.finished)
                        {
                            match key {
                                KeyCode::KeyC if !event.repeat && self.results_ready() => {
                                    self.copy_race();
                                    Ok(None)
                                }
                                KeyCode::Escape if self.results_ready() => {
                                    Ok(Some(Outcome::Finished))
                                }
                                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space
                                    if !event.repeat && self.results_ready() =>
                                {
                                    self.share_status = None;
                                    self.replay_after_results()
                                }
                                _ => Ok(None),
                            }
                        } else if key == KeyCode::Escape && !event.repeat {
                            self.pause_input(PauseIntent::Escape)
                        } else if self.input.is_pause_key(key) && !event.repeat {
                            self.pause_input(PauseIntent::Toggle)
                        } else if matches!(
                            self.display.plan().action,
                            RaceDisplayAction::Draw {
                                advance_clock: true
                            }
                        ) && self.input.press(key, event.repeat, event_at_ms)
                        {
                            self.manual_reset().map(|_| None)
                        } else {
                            Ok(None)
                        }
                    }
                    ElementState::Released if self.pause_menu_open() && plan.prompt.is_none() => {
                        self.pause_menu_key(key, event.state, event.repeat)
                    }
                    ElementState::Released => {
                        self.input.release(key, event_at_ms);
                        Ok(None)
                    }
                }
            }
            WindowEvent::RedrawRequested => match self.display.plan().action {
                RaceDisplayAction::LoadResources { attempt } => {
                    self.open_candidate(attempt);
                    Ok(None)
                }
                RaceDisplayAction::RestoreDevice if self.entry_renderer.is_some() => {
                    self.restore_display_device();
                    Ok(None)
                }
                _ if self.display.plan().prompt.is_some() => {
                    self.paint_display_notice();
                    if self.capture_script.ticks > 0
                        && !self.occluded
                        && !self.physical_size.contains(&0)
                    {
                        if self.capture_retry_pending {
                            self.send_display(RaceDisplayEvent::PromptInput {
                                intent: RaceDisplayPromptIntent::Accept,
                            });
                            self.capture_retry_pending = self.display.plan().prompt.is_some();
                        } else if self.display.plan().prompt == Some(RaceDisplayPrompt::Dismiss) {
                            self.close_race(event_loop, Outcome::Quit);
                        }
                    }
                    Ok(None)
                }
                _ if self.session.is_some() => self.draw(),
                _ => Ok(None),
            },
            _ => Ok(None),
        };
        match result {
            Ok(None) => self.sync_display_notice(),
            Ok(Some(outcome)) => self.close_race(event_loop, outcome),
            Err(err) if self.display.plan().action == RaceDisplayAction::Exit => {
                self.stop(event_loop, Err(err));
            }
            Err(err) => self.display_failure(RaceDisplayEvent::FrameFailed, err),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_loading_events();
        self.refresh_loading_wait();
        if self.race.is_none() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(80),
            ));
            return;
        }
        if self.display.plan().prompt.is_some() {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if let Some(window) = self
            .window
            .as_ref()
            .filter(|_| !self.occluded && !self.physical_size.contains(&0))
        {
            let now = Instant::now();
            let elapsed_ms = now.saturating_duration_since(self.last_wall).as_secs_f64() * 1000.0;
            if self.screenshot.is_some()
                || self.clock.accumulator_ms() + elapsed_ms >= SimulationClock::SUBSTEP_MS
                || self.input.has_pending_edges()
                || self.audio_reset_pending
                || self
                    .session
                    .as_ref()
                    .is_some_and(NativeSession::has_pending_cancel)
            {
                window.request_redraw();
            }
            let interval = if self
                .session
                .as_ref()
                .is_some_and(|session| session.last.finished)
            {
                16
            } else {
                2
            };
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                now + Duration::from_millis(interval),
            ));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_capture_stages_match_only_loading_milestones() {
        assert_eq!(
            loading_capture_stage("正在解析赛道 village_R01…"),
            Some(("track", "loading-track.png"))
        );
        assert_eq!(
            loading_capture_stage(crate::loading_text::get("building_scene")),
            Some(("scene", "loading-scene.png"))
        );
        assert_eq!(loading_capture_stage("比赛已就绪"), None);
    }

    #[test]
    fn race_audio_hotkeys_toggle_adjust_and_restore_all_defaults() {
        let mut config = AudioConfig::default();
        for key in [
            KeyCode::F6,
            KeyCode::F7,
            KeyCode::F8,
            KeyCode::F1,
            KeyCode::F3,
        ] {
            assert!(audio_hotkey(&mut config, key));
        }
        assert!(config.road_sound);
        assert!(!config.fx_enabled && !config.bgm_enabled);
        assert_eq!((config.fx_volume, config.bgm_volume), (0.9, 0.9));
        audio_hotkey(&mut config, KeyCode::F2);
        audio_hotkey(&mut config, KeyCode::F9);
        audio_hotkey(&mut config, KeyCode::F9);
        assert_eq!((config.fx_volume, config.bgm_volume), (1., 1.));
        assert!(!audio_hotkey(&mut config, KeyCode::F10));
        audio_hotkey(&mut config, KeyCode::F11);
        assert_eq!(config, AudioConfig::default());
    }

    #[test]
    fn manual_reset_preserves_held_directions_drift_and_queued_edges() {
        for (turn, pedal) in [
            (KeyCode::ArrowLeft, KeyCode::ArrowUp),
            (KeyCode::ArrowRight, KeyCode::ArrowDown),
        ] {
            let mut input = DesktopInput::new(super::super::ControlBindings::default());
            assert!(!input.press(turn, false, 1.));
            assert!(!input.press(pedal, false, 2.));
            assert_eq!(input.take_edges_through(2.).len(), 2);
            assert!(!input.press(KeyCode::ShiftLeft, false, 3.));
            let held = input.action_state;
            assert!(input.press(KeyCode::KeyR, false, 4.));
            assert!(!input.press(KeyCode::KeyR, true, 5.));
            input.release(KeyCode::KeyR, 6.);
            assert_eq!(input.action_state, held);
            let queued = input.take_edges_through(6.);
            assert_eq!(queued.len(), 1);
            assert!(queued[0].down);
            assert_eq!(queued[0].event_at_ms, 3.);
            for key in [turn, pedal, KeyCode::ShiftLeft] {
                input.release(key, 7.);
            }
            let releases = input.take_edges_through(7.);
            assert_eq!(releases.len(), 3);
            assert!(releases.iter().all(|edge| !edge.down));
        }
    }

    #[test]
    fn deactivation_clears_held_keys_action_state_and_pending_edges() {
        let mut input = DesktopInput::new(super::super::ControlBindings::default());
        input.press(KeyCode::ArrowUp, false, 10.25);
        input.press(KeyCode::ShiftLeft, false, 12.5);
        assert!(input.action_state[2]); // FORWARD
        assert!(input.action_state[4]); // DRIFT
        assert_eq!(input.pending_edges.len(), 2);
        assert_eq!(input.pending_edges[0].event_at_ms, 10.25);
        assert!(input.take_edges_through(10.24).is_empty());
        assert_eq!(input.take_edges_through(10.25).len(), 1);

        input.clear();
        assert!(input.keys.is_empty());
        assert_eq!(input.action_state, [false; 8]);
        assert!(input.pending_edges.is_empty());

        // OS key-repeat for a physically held key must not resurrect held throttle after deactivation.
        input.press(KeyCode::ArrowUp, true, 20.);
        assert!(!input.action_state[2]);
        assert!(input.pending_edges.is_empty());

        // A fresh non-repeat press after releasing re-engages throttle normally.
        input.press(KeyCode::ArrowUp, false, 21.);
        assert!(input.action_state[2]);
        assert_eq!(input.pending_edges.len(), 1);
    }

    #[test]
    fn manual_reset_is_only_admitted_during_active_racing() {
        assert!(!manual_reset_allowed(0, false));
        assert!(!manual_reset_allowed(1, false));
        assert!(manual_reset_allowed(2, false));
        assert!(!manual_reset_allowed(2, true));
        assert!(!manual_reset_allowed(3, true));
        assert!(!manual_reset_allowed(4, true));
        assert!(!manual_reset_allowed(5, false));
    }

    #[test]
    fn hidpi_physical_size_clamps_to_backbuffer_budget_and_sanitizes_dpr() {
        assert_eq!(clamp_physical_size(2560, 1440), [2560, 1440]);
        assert_eq!(clamp_physical_size(5120, 2880), [4096, 2880]);
        assert_eq!(sanitized_scale_factor(2.0), 2.0);
        assert_eq!(sanitized_scale_factor(0.0), 1.0);
        assert_eq!(sanitized_scale_factor(f64::NAN), 1.0);
    }

    #[test]
    fn instant_boost_binding_emits_action_eight_edges() {
        let mut input = DesktopInput::new(super::super::ControlBindings::default());
        input.press(KeyCode::Space, false, 10.25);
        assert_eq!(
            input.take_edges_through(10.25),
            vec![TimedInputEdge {
                action: action::INSTANT_BOOST,
                down: true,
                event_at_ms: 10.25,
            }]
        );
        input.release(KeyCode::Space, 12.5);
        assert_eq!(
            input.take_edges_through(12.5),
            vec![TimedInputEdge {
                action: action::INSTANT_BOOST,
                down: false,
                event_at_ms: 12.5,
            }]
        );
    }

    #[test]
    fn legacy_slot_reorder_binding_emits_action_six_edges() {
        let mut input = DesktopInput::new(super::super::ControlBindings::default());
        input.press(KeyCode::KeyS, false, 10.25);
        assert_eq!(
            input.take_edges_through(10.25),
            vec![TimedInputEdge {
                action: action::SWAP_SLOT,
                down: true,
                event_at_ms: 10.25,
            }]
        );
        input.release(KeyCode::KeyS, 12.5);
        assert_eq!(
            input.take_edges_through(12.5),
            vec![TimedInputEdge {
                action: action::SWAP_SLOT,
                down: false,
                event_at_ms: 12.5,
            }]
        );
    }
}

//! Minimal native desktop platform shell: winit window, keyboard edge
//! routing, and swapchain present driving the shared `NativeSession` and
//! `WorldScene` over `BevyRenderer`.
use super::{session::Observer, DesktopOptions, Outcome, Race, Summary};
use crate::{
    assets::Client,
    host::{
        audio::{AudioBank, EncodedBank},
        ghost::BestRecorder,
        hud::{RoomNotice, RoomNoticeAction},
        session::SimulationClock,
        world::{track_texture_directories, ViewportMetrics},
        AudioEngine, NativeSession, VideoSettings, WorldScene,
    },
    AudioConfig,
};
use openkart_race_engine::{
    race_display_handoff::{
        FixedRaceDraw, NormalRaceDisplay, RaceBackdrop, RaceDisplayAction, RaceDisplayEvent,
        RaceDisplayPromptIntent, RaceDisplayUpdate,
    },
    BevyGpuReplacement, BevyRenderer,
};
use openkart_race_hud::finish::FinishStage;
use openkart_race_hud::presentation::{PauseCommand, PauseIntent, PauseKeyboard, PausePointer};
use std::{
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

mod channels;
pub(crate) mod content;
pub mod garage;
pub(crate) mod hud;
mod lesson;
use content::Scene;
mod sound;
use sound::Sound;
#[cfg(test)]
mod local_pause;
pub(crate) mod notice;
mod pacing;
pub(crate) mod room;
#[cfg(test)]
mod room_pets;
#[cfg(test)]
use crate::host::{action, TimedInputEdge};
use crate::session::live::{self, manual_reset_allowed, race_pause, DrivingInput as DesktopInput};
use crate::session::remote::{Focus, Remote};
use pacing::FramePacing;

const MAX_BACKBUFFER_DIM: u32 = 4096;

impl Race {
    fn take_desktop_assets(&mut self) -> Result<Option<crate::VisualAssets>, String> {
        match &mut self.source {
            crate::RaceSource::Legacy(l) => l
                .visuals
                .take()
                .map(Some)
                .ok_or_else(|| "Missing desktop race assets".into()),
            crate::RaceSource::Content(c) => {
                c.scene
                    .as_ref()
                    .ok_or("Missing rigid scene snapshot")?
                    .check_generation(&c.inputs)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
        }
    }
    fn scene_client(&mut self) -> Result<Option<Client<'static>>, String> {
        match &mut self.source {
            crate::RaceSource::Legacy(l) => l.pack.take_client().map(Some),
            crate::RaceSource::Content(_) => Ok(None),
        }
    }

    pub(super) fn desktop_slots(&self) -> Result<Vec<(u8, [f64; 3])>, String> {
        Ok(self
            .available_slots(self.other_drivers() + 1)?
            .into_iter()
            .skip(1)
            .map(|slot| (slot, [0.; 3]))
            .collect())
    }

    pub(super) fn attach_desktop_drivers(
        &self,
        engine: &mut impl crate::host::RaceEngine,
        session: u32,
        race: u32,
        extra: &[(u8, [f64; 3])],
        has_scene: bool,
    ) -> Result<(), String> {
        if extra.is_empty() {
            return Ok(());
        }
        let positions: Vec<_> = extra.iter().map(|r| r.1).collect();
        let slots: Vec<_> = std::iter::once(self.start_slot())
            .chain(extra.iter().map(|r| r.0))
            .collect();
        engine
            .race_attach_drivers(session, race, &positions, &slots, has_scene)
            .map_err(|e| e.to_string())?;
        // Remote rooms supply authoritative positions. Only local humans interact here.
        if !self.local_drivers.is_empty() {
            engine
                .race_enable_car_contact(session, race)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(super) fn desktop_recorder(&self, screenshot: bool) -> Option<BestRecorder> {
        ((self.recording_allowed || self.export_path.is_some()) && !screenshot).then(|| {
            BestRecorder::new(self.competition.clone(), &self.ids[0])
                .with_start_slot(self.start_slot())
        })
    }
}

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
    vsync: bool,
) -> Result<Summary, String> {
    // A direct Rust caller can supply a solo race without CLI preflight.
    // Local and network grids are checked when the other drivers are added.
    if race.content().is_some() && race.feed.is_none() && race.local_drivers.is_empty() {
        race.check_content()?;
    }
    let mut app = Desktop::new(Some(race), options, screenshot, None)?;
    app.vsync = vsync;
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
    vsync: bool,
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
    app.vsync = vsync;
    app.remote = outputs.remote;
    app.observer = outputs.observer;
    app.preview = outputs.preview;
    app.set_loading_status(crate::loading_text::get("reading_pack"));
    if let Some((size, fps)) = outputs.hosted {
        app.physical_size = size;
        app.logical_size = size;
        let result = app.hosted(fps);
        app.release_all("disconnect");
        app.release_candidate();
        return result;
    }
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

/// A staged asset adapter cannot publish a partially mounted race.
struct MountedRace {
    session: NativeSession<BevyRenderer>,
    world: Scene,
    audio: Option<Sound>,
    client: Option<Client<'static>>,
    clock: SimulationClock,
}

struct Desktop {
    remote: Option<Remote>,
    focus: Focus,
    episode: u64,
    handover: bool,
    preview: Option<super::session::Preview>,
    observer: Option<Observer>,
    race: Option<Race>,
    loading_events: Option<mpsc::Receiver<LoadingMessage>>,
    assets: Option<super::VisualAssets>,
    session: Option<NativeSession<BevyRenderer>>,
    entry_renderer: Option<BevyRenderer>,
    return_to_garage: bool,
    lesson: Option<lesson::Run>,
    world: Option<Scene>,
    client: Option<Client<'static>>,
    window: Option<Arc<Window>>,
    input: DesktopInput,
    logical_size: [u32; 2],
    physical_size: [u32; 2],
    scale_factor: f64,
    fullscreen: bool,
    vsync: bool,
    video: VideoSettings,
    audio_config: AudioConfig,
    audio: Option<Sound>,
    audio_reset_pending: bool,
    screenshot: Option<PathBuf>,
    capture_deadline: Option<Instant>,
    pacing: FramePacing,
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
    room_notice_pressed: Option<RoomNoticeAction>,
    pause_keyboard: PauseKeyboard,
    pause_key: Option<KeyCode>,
    failure: Option<String>,
    room_error: Option<String>,
    confirm_leave: bool,
    share_status: Option<&'static str>,
    clipboard: Option<arboard::Clipboard>,
    display_title: Option<String>,
    painted_notice: Option<(
        openkart_race_engine::race_display_handoff::RaceDisplayNotice,
        [u32; 2],
        Option<String>,
    )>,
    personal_settled: bool,
    settlement_complete: bool,
    story_result_at: Option<Instant>,
    released_observation: Option<crate::host::FrameObservation>,
    result: Option<Result<Summary, String>>,
}

#[cfg(feature = "capture-fixtures")]
mod fixture;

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
        self.session.as_ref().is_some_and(|session| {
            session.last.phase == 5 && (!session.last.finished || !session.local_drivers.is_empty())
        })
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

    fn room_notice_pointer(
        &mut self,
        state: Option<ElementState>,
    ) -> Result<Option<Outcome>, String> {
        let notice = if self.room_error.is_some() {
            RoomNotice::Disconnected
        } else if self.confirm_leave {
            RoomNotice::Leave
        } else {
            return Ok(None);
        };
        let (Some(Scene::Legacy(world)), Some(session)) = (&mut self.world, &mut self.session)
        else {
            return Ok(None);
        };
        let hit = match self.pointer {
            Some(position) => world
                .hud
                .room_notice_hit(&mut session.engine, notice, position)?,
            None => None,
        };
        let action = match state {
            Some(ElementState::Pressed) => {
                self.room_notice_pressed = hit;
                None
            }
            Some(ElementState::Released) => {
                self.room_notice_pressed.take().filter(|&a| Some(a) == hit)
            }
            None => {
                if self.room_notice_pressed != hit {
                    self.room_notice_pressed = None;
                }
                None
            }
        };
        world
            .hud
            .set_room_notice_interaction(hit, self.room_notice_pressed);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        match action {
            Some(RoomNoticeAction::ConfirmLeave) => Ok(Some(Outcome::Quit)),
            Some(RoomNoticeAction::CancelLeave) => {
                self.confirm_leave = false;
                self.reset_room_notice_pointer();
                Ok(None)
            }
            Some(RoomNoticeAction::AcknowledgeDisconnect) => Err(self.room_error.take().unwrap()),
            None => Ok(None),
        }
    }

    fn reset_room_notice_pointer(&mut self) {
        self.room_notice_pressed = None;
        if let Some(Scene::Legacy(world)) = &mut self.world {
            world.hud.set_room_notice_interaction(None, None);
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
        let assets = race
            .as_mut()
            .map(Race::take_desktop_assets)
            .transpose()?
            .flatten();
        let display = NormalRaceDisplay::new(false);
        let display = if screenshot.is_some() {
            display
        } else {
            display.with_result_confirmation()
        };
        Ok(Self {
            remote: None,
            focus: Default::default(),
            episode: 0,
            handover: false,
            observer: None,
            preview: None,
            race,
            loading_events,
            assets,
            session: None,
            entry_renderer: None,
            return_to_garage: false,
            lesson: None,
            world: None,
            client: None,
            window: None,
            input: DesktopInput::new(options.controls),
            logical_size: [options.width, options.height],
            physical_size: [options.width, options.height],
            scale_factor: 1.0,
            fullscreen: options.fullscreen,
            vsync: true,
            video: VideoSettings {
                antialiasing: options.antialiasing,
                boost_blur: options.boost_blur,
                adaptive_fov: options.adaptive_fov,
                z7_head_effect: options.z7_head_effect,
                stress_mirror: options.stress_mirror,
                display_filter: options.display_filter,
            },
            audio_config: options.audio,
            audio: None,
            audio_reset_pending: false,
            screenshot,
            capture_deadline: None,
            pacing: FramePacing::new(Instant::now()),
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
            room_notice_pressed: None,
            pause_keyboard: PauseKeyboard::default(),
            pause_key: None,
            failure: None,
            room_error: None,
            confirm_leave: false,
            share_status: None,
            clipboard: None,
            display_title: None,
            painted_notice: None,
            personal_settled: false,
            settlement_complete: false,
            story_result_at: None,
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
            self.screenshot.is_some(),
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
                    if let Some(remote) = &self.remote {
                        race.origin.control_used = true;
                        if self.window.is_none() {
                            race.origin.host = "hosted";
                        }
                        if remote.owns_input() {
                            race.origin.input_source = "external";
                        }
                    }
                    self.loading_events = None;
                    match race.take_desktop_assets() {
                        Ok(assets) => {
                            self.assets = assets;
                            self.race = Some(race);
                            self.set_loading_status(crate::loading_text::get("preparing_scene"));
                        }
                        Err(error) => self.display_failure(
                            RaceDisplayEvent::ResourceFailed {
                                attempt: 1,
                                retryable: false,
                            },
                            error,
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
        if let Some(feed) = self.race.as_mut().and_then(|r| r.feed.as_mut()) {
            self.input.clear();
            feed.release()?;
            return Ok(matches!(intent, PauseIntent::Escape).then_some(Outcome::Quit));
        }
        if self.lesson.is_some() {
            return Ok(matches!(intent, PauseIntent::Escape).then_some(Outcome::Quit));
        }
        let command = race_pause(&mut self.observer, session, self.clock.sim_ms(), intent)?;
        self.pacing.pause_transition(command, Instant::now());
        if command.is_some() {
            self.focus.release();
            self.pointer = None;
            self.clear_driver_inputs();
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

    fn manual_reset(&mut self) -> Result<bool, String> {
        if self.lesson.is_some() {
            return Ok(false);
        }
        if !self
            .session
            .as_ref()
            .is_some_and(|session| manual_reset_allowed(session.last.phase, session.last.finished))
        {
            return Ok(false);
        }
        if let Some(feed) = self.race.as_mut().and_then(|r| r.feed.as_mut()) {
            return feed.request_reset(&mut self.input);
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
        Ok(accepted)
    }

    fn activity(&mut self, event: RaceDisplayEvent) -> Result<(), String> {
        let active = self.display.plan().input_active;
        let update = display_event(&mut self.display, event, self.screenshot.is_some());
        if active != update.plan.input_active {
            self.pacing.discontinue();
        }
        if !update.plan.input_active {
            self.focus.release();
            self.pointer = None;
            self.clear_driver_inputs();
            self.pause_pointer.press(None);
            self.pause_keyboard.cancel();
            self.pause_key = None;
            self.set_pause_ui_interaction(None, None, None);
        }
        if let Some(feed) = self.race.as_mut().and_then(|r| r.feed.as_mut()) {
            if !update.plan.input_active || update.suspend_input {
                feed.release()?;
            }
        } else if update.suspend_input && self.lesson.is_none() {
            if let Some(session) = self.session.as_mut() {
                let command = race_pause(
                    &mut self.observer,
                    session,
                    self.clock.sim_ms(),
                    PauseIntent::Suspend,
                )?;
                self.pacing.pause_transition(command, Instant::now());
                if self.screenshot.is_some() {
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
        self.attach_window(window);
        Ok(())
    }

    fn attach_window(&mut self, window: Arc<Window>) {
        self.scale_factor = sanitized_scale_factor(window.scale_factor());
        let PhysicalSize { width, height } = window.inner_size();
        self.physical_size = clamp_physical_size(width, height);
        self.window = Some(window.clone());
        self.update_surface_availability();
        window.request_redraw();
    }

    fn hosted(&mut self, fps: u32) -> Result<Summary, String> {
        self.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        self.update_surface_availability();
        let interval = Duration::from_secs_f64(1. / fps as f64);
        let mut next = Instant::now();
        loop {
            self.poll_loading_events();
            if let Some(error) = self.failure.take() {
                return Err(error);
            }
            if self.remote.as_ref().is_none_or(Remote::lost) {
                return self
                    .race
                    .as_ref()
                    .map(|_| self.build_summary(Outcome::Quit))
                    .ok_or_else(|| "owner disconnected during loading".into());
            }
            if let Some(outcome) = self.pump_channels()? {
                return self
                    .race
                    .as_ref()
                    .map(|_| self.build_summary(outcome))
                    .ok_or_else(|| "cancelled during loading".into());
            }
            if self.race.is_some() && Instant::now() >= next {
                match self.display.plan().action {
                    RaceDisplayAction::LoadResources { attempt } => self.open_candidate(attempt),
                    RaceDisplayAction::Exit => return Ok(self.build_summary(Outcome::Finished)),
                    _ => {
                        let session = self.session.as_ref().ok_or("missing hosted session")?;
                        let preview = self.preview.as_mut().ok_or("shared preview unavailable")?;
                        if session.engine.gpu_lost() || preview.can_present(&session.engine)? {
                            next = Instant::now() + interval;
                            if let Some(outcome) = self.draw()? {
                                return Ok(self.build_summary(outcome));
                            }
                        } else {
                            self.pacing = FramePacing::new(Instant::now());
                        }
                    }
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn open_candidate(&mut self, attempt: u32) {
        let window = self.window.clone();
        if self.entry_renderer.is_none() {
            self.set_loading_status(crate::loading_text::get("preparing_graphics"));
        }
        let result = if let Some(renderer) = self.entry_renderer.take() {
            if renderer.gpu_lost() {
                self.entry_renderer = Some(renderer);
                self.send_display(RaceDisplayEvent::DeviceLost);
                if let Some(window) = window {
                    window.request_redraw();
                }
                return;
            }
            Ok(renderer)
        } else if let Some(window) = &window {
            pollster::block_on(BevyRenderer::create_desktop_with_options(
                window.clone(),
                self.physical_size,
                self.preview.is_some(),
                self.vsync,
            ))
        } else {
            pollster::block_on(BevyRenderer::offscreen(self.physical_size, true))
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

        let race = self.race.as_mut().expect("race is loaded");
        let client = match race.scene_client() {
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
        let result = self.mount_candidate(renderer, client);
        self.candidate_result(attempt, result);
    }

    fn candidate_result(&mut self, attempt: u32, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.failure = None;
                self.capture_deadline = None;
                self.send_display(RaceDisplayEvent::ResourcesReady { attempt });
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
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
            Option<AudioBank>,
        ),
        String,
    > {
        let diagnostics = self.screenshot.is_some();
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
        if diagnostics {
            let launcher = client.is_p3563();
            let extents = race
                .effective_kart_item_id()
                .filter(|_| launcher)
                .map(openkart_resources::static_tables::p3563_footprint::extents)
                .filter(|pair| *pair != [0.; 2]);
            eprintln!(
                "capture layout={} stock={} launcherProfile={} footprintOverride={extents:?}",
                client.resource_version()?,
                race.stock_source(),
                if launcher { "p3563" } else { "none" }
            );
        }
        let start_slot = race.start_slot();
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("bootstrap");
        let primary_slot = race.feed.as_ref().and_then(|s| s.slot).unwrap_or(0);
        let mut extra = race.desktop_slots()?;
        let boot = race.bootstrap(
            renderer,
            client,
            &visuals,
            start_slot,
            // A shared field starts both chase views on the grid. A local
            // intro must never delay an authoritative snapshot either.
            race.other_drivers() > 0,
            Some(&track_textures),
            &mut extra,
        )?;
        race.attach_desktop_drivers(
            renderer,
            boot.session,
            boot.race,
            &extra,
            boot.has_dynamic_track,
        )?;
        #[cfg(feature = "perf-timing")]
        drop(_timing);
        let ghost_playback = race.ghost_playback.clone();
        let encoded = (!diagnostics).then(|| {
            EncodedBank::read(
                client,
                &race.ids[0],
                boot.vehicle_presentation["engineSound"]
                    .as_str()
                    .unwrap_or_default(),
                boot.engine_grade,
            )
        });
        self.set_loading_status_with_renderer(crate::loading_text::get("loading_actors"), renderer);
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("actors");
        let (world, bank) = EncodedBank::decode_during(encoded, || {
            let race = self.race.as_mut().unwrap();
            if let Some(feed) = &mut race.feed {
                if let Some(boxes) = &feed.boxes {
                    // Display-only resources use focus first for opening cues, icons and goggles.
                    let kart = race
                        .loadout
                        .kart_item_id
                        .ok_or("missing kart item identity")?;
                    let mut karts = vec![kart; feed.count];
                    for (dst, peer) in karts[1..].iter_mut().zip(&feed.peers) {
                        *dst = peer.kart.ok_or("missing peer kart identity")?;
                    }
                    let mut items = crate::item_media::RaceItems::field_for_grid(
                        client,
                        &race.ids[0],
                        karts,
                        boxes,
                        feed.item_teams,
                        crate::item_media::Purpose::Display,
                    )?;
                    items.equip(race.loadout.rider, feed.count)?;
                    let mut items = items.media;
                    items.spectator = feed.slot.is_none();
                    items.focus = primary_slot;
                    feed.items = Some(items);
                }
            }
            WorldScene::load(
                renderer,
                client,
                &visuals,
                &boot,
                self.video,
                self.screenshot.is_some(),
                ghost_playback,
                (
                    &race.driver_names()?,
                    primary_slot,
                    race.feed.as_ref().map(|_| race.mode),
                    race.feed.as_ref().is_some_and(|f| f.slot.is_none()),
                ),
                race.feed.as_ref().map_or(&[], |f| f.peers.as_slice()),
                race.story.as_ref(),
                race.feed.as_ref().and_then(|f| f.items.as_ref()),
                &track_textures,
            )
        })?;

        if self.race.as_ref().expect("race is loaded").refresh_best {
            self.assets = Some(visuals);
        }
        Ok((boot, world, bank))
    }

    fn mount_candidate(
        &mut self,
        g: BevyRenderer,
        client: Option<Client<'static>>,
    ) -> Result<(), String> {
        // A returning driver can independently validate the frozen grid
        // during uploads. The first live poll follows a successful prime
        // frame and releases the direct worker's handshake.
        if self.screenshot.is_none() {
            if let Some(feed) = self.race.as_mut().and_then(|race| race.feed.as_mut()) {
                feed.resume_during_mount()?;
            }
        }
        let mut mounted = match client {
            Some(c) => self.stage_animated(g, c)?,
            None => self.stage_rigid(g)?,
        };
        let race = self.race.as_ref().expect("loaded race");
        if self.video.boost_blur && !mounted.world.frame_capabilities().boost_blur {
            eprintln!(
                "Boost blur unavailable: requires a single camera and authored vehicle blur layers"
            );
        }
        let recorder = race.desktop_recorder(self.screenshot.is_some());
        mounted.session.local_drivers = race
            .local_drivers
            .iter()
            .cloned()
            .map(DesktopInput::new)
            .collect();
        // A failed output delivery may retry once, without replaying input.
        mounted.session.retry_output_once = true;
        if let Some(audio) = &mut mounted.audio {
            audio.set_config(self.audio_config.clone());
        }
        self.release_candidate();
        self.entry_renderer = None;
        self.world = Some(mounted.world);
        self.client = mounted.client;
        self.session = Some(mounted.session);
        self.audio = mounted.audio;
        self.finish_mount(recorder, mounted.clock);
        Ok(())
    }
    fn stage_animated(
        &mut self,
        mut renderer: BevyRenderer,
        mut client: Client<'static>,
    ) -> Result<MountedRace, String> {
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("load_candidate");
        let (boot, mut world, bank) = match self.build_candidate(&mut renderer, &mut client) {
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
        session.item_parameters = boot.item_parameters;
        session.story_track = boot.story_track;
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
        let mut audio = AudioEngine::open(bank, &track_id, self.audio_config.clone());
        if audio.has_output() {
            if let Some(feed) = self
                .race
                .as_ref()
                .and_then(|race| race.feed.as_ref())
                .filter(|feed| feed.slot.is_none())
            {
                audio.load_observed_motors(
                    &mut client,
                    feed.peers.iter().map(|peer| {
                        peer.display.presentation["engineSound"]
                            .as_str()
                            .unwrap_or_default()
                    }),
                );
            }
            if let Some(folder) = boot
                .pet
                .as_ref()
                .and_then(|pet| pet.sound_folder.as_deref())
            {
                audio.load_pet_cues(&mut client, folder);
            }
            if let Some(mission) = self.race.as_ref().and_then(|r| r.story.as_ref()) {
                audio.load_story_cues(&mut client, mission);
            }
            if let Some(items) = self
                .race
                .as_ref()
                .and_then(|r| r.feed.as_ref()?.items.as_ref())
            {
                audio.load_item_cues(&mut client, items);
            }
            audio.load_map_item_cues(&mut client, &boot.map_items);
            let result = world
                .course_audio_plan(&boot.admitted_events, &boot.course_sounds)
                .and_then(|(view, plan)| {
                    audio.load_course(
                        &mut client,
                        &mut session.engine,
                        view,
                        &plan,
                        boot.track_scene,
                        |object| boot.track_object_nodes.get(&object).copied(),
                        false,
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
        client.release_archives();
        Ok(MountedRace {
            audio: Some(Sound::Bank(Box::new(audio))),
            session,
            world: Scene::Legacy(Box::new(world)),
            client: Some(client),
            clock: SimulationClock::with_max_frame_advance(boot.max_frame_advance_ms),
        })
    }

    fn finish_mount(&mut self, ghost_recorder: Option<BestRecorder>, clock: SimulationClock) {
        self.pacing = FramePacing::new(Instant::now());
        self.clock = clock;
        self.ticks = 0;
        self.personal_settled = false;
        self.settlement_complete = false;
        self.input.clear();
        self.audio_reset_pending = false;
        self.ghost_recorder = ghost_recorder;
        if let Some(observer) = &mut self.observer {
            observer.ready(self.race.as_ref().expect("loaded"), self.preview.is_some());
        }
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
        let update = display_event(&mut self.display, event, self.screenshot.is_some());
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
            let race = self.race.as_ref().expect("loaded race");
            if let Some(lesson) = &self.lesson {
                title.push_str(&format!(" — {}", lesson.title()));
            } else if let Some(feed) = &race.feed {
                match feed.slot {
                    None => title.push_str(" — Spectating"),
                    Some(i) => title.push_str(&format!(" — P{} / {}", i + 1, feed.count)),
                }
                if self.room_error.is_some() {
                    title.push_str(" — Room ended · Esc to exit");
                } else if self.confirm_leave {
                    title.push_str(" — Enter to leave · Esc to stay");
                } else if let Some((ready, total)) = feed.lobby_ready().filter(|_| feed.waiting()) {
                    title.push_str(&format!(" · Ready {ready}/{total}"));
                    if let Some(seconds) = feed.waiting_seconds() {
                        title.push_str(&format!(" · Loading timeout in {seconds}s"));
                    }
                }
                if let Some(team) = feed.status.team.filter(|_| feed.slot.is_some()) {
                    title.push_str(&format!(" · Team {team}"));
                }
                if let Some(item) = feed.status.item.filter(|_| feed.slot.is_some()) {
                    title.push_str(&format!(" · [{item:?}]"));
                }
                if let Some(ranks) = &race.ranks {
                    if !feed.status.scores.is_empty() {
                        match crate::TeamScore::winner(&feed.status.scores) {
                            Some(team) => title.push_str(&format!(" · Team {team} wins")),
                            None => title.push_str(" · No winner"),
                        }
                    }
                    for score in &feed.status.scores {
                        title.push_str(&format!(" · T{} {} pts", score.team_id, score.points));
                    }
                    if let Some(slot) = feed.slot {
                        let result = ranks[slot]
                            .map_or_else(|| "DNF".to_owned(), |rank| format!("Rank {rank}"));
                        title.push_str(&format!(" — {result}"));
                    }
                    title.push_str(" · Esc to exit");
                }
            } else if self.results_ready() {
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
        if let Some(m) = self.race.as_ref().and_then(|r| r.story.as_ref()) {
            title.push_str(&format!(" — {} · {}", m.report.title, m.report.goal));
            if let Some(t) = m.report.limit_ms {
                title.push_str(&format!(" · {:.2} s", t as f64 / 1000.));
            }
            if let Some(i) = &m.report.items {
                title.push_str(&format!(" · [{}]", i.inventory.join(", ")));
            }
            if let Some(pass) = m.report.passed {
                title.push_str(if pass {
                    " · PASS"
                } else {
                    " · FAIL · Enter: retry · Esc: exit"
                });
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

    fn observer_key(&mut self, key: KeyCode) -> bool {
        let Some(feed) = self.race.as_ref().and_then(|r| r.feed.as_ref()) else {
            return false;
        };
        if feed.slot.is_some() {
            return false;
        }
        let Some(world) = self.world.as_mut() else {
            return false;
        };
        let room = world.room();
        if room.observed_seat.is_none() {
            return false;
        }
        if key == KeyCode::Backspace {
            room.fixed_camera = !room.fixed_camera;
        } else {
            let keys = [
                KeyCode::Digit1,
                KeyCode::Digit2,
                KeyCode::Digit3,
                KeyCode::Digit4,
                KeyCode::Digit5,
                KeyCode::Digit6,
                KeyCode::Digit7,
                KeyCode::Digit8,
            ];
            let Some(index) = keys.iter().take(feed.count).position(|&k| k == key) else {
                return false;
            };
            room.observed_seat = Some(index);
            room.fixed_camera = false;
        }
        true
    }

    fn escape_pressed(&mut self, repeat: bool) -> Result<Option<Outcome>, String> {
        if let Some(feed) = self.race.as_mut().and_then(|race| race.feed.as_mut()) {
            if !repeat {
                self.input.clear();
                feed.release()?;
                if !confirm_room_exit(feed.slot, feed.waiting() && feed.lobby_ready().is_some()) {
                    return Ok(Some(Outcome::Quit));
                }
                // Direct rooms can still be left mid-race. Never pause the host
                // clock or keep driving while the confirmation is visible.
                self.confirm_leave = true;
                self.reset_room_notice_pointer();
            }
            return Ok(None);
        }
        // Holding Escape to resume must not dismiss the next results screen.
        if repeat {
            return Ok(None);
        }
        if self.session.as_ref().is_some_and(|s| {
            s.last.finished && (s.local_drivers.is_empty() || self.settlement_complete)
        }) {
            return Ok(self.results_ready().then_some(Outcome::Finished));
        }
        self.pause_input(PauseIntent::Escape)
    }

    fn results_ready(&self) -> bool {
        if self.story_result_at.is_some() {
            return false;
        }
        self.display.can_dismiss_results(
            self.session
                .as_ref()
                .is_some_and(|session| session.last.results_complete),
            self.audio.as_ref().is_none_or(Sound::result_music_complete),
            self.settlement_complete,
        )
    }

    fn restart_race(&mut self) -> Result<(), String> {
        if let Some(lesson) = &mut self.lesson {
            lesson.retry(self.clock.sim_ms())?;
        }
        if let Some(m) = self.race.as_mut().and_then(|r| r.story.as_mut()) {
            m.restart()?;
        }
        // The simulation spawn, recorder slot, actors, route owners and HUD are
        // built together. Retire them together when the stored replay changes.
        if self
            .race
            .as_mut()
            .ok_or("Missing race")?
            .refresh_best_for_retry()
        {
            let client = self.client.take();
            self.release_candidate();
            let renderer = self.entry_renderer.take().ok_or("Missing race renderer")?;
            self.mount_candidate(renderer, client)?;
        }
        let session = self.session.as_mut().ok_or("Missing race session")?;
        if let Some(recorder) = &mut self.ghost_recorder {
            recorder.cancel(session);
        }
        session.restart(self.clock.sim_ms())?;
        if let Some(world) = &mut self.world {
            world.reset_race_presentation(&mut session.engine)?;
        }
        self.reset_episode_state();
        Ok(())
    }

    fn clear_driver_inputs(&mut self) {
        if let Some(lesson) = &mut self.lesson {
            lesson.clear();
        }
        self.input.clear();
        if let Some(session) = self.session.as_mut() {
            for driver in &mut session.local_drivers {
                driver.clear();
            }
        }
    }

    fn reset_episode_state(&mut self) {
        let race = self.race.as_mut().expect("loaded race");
        race.ranks = None;
        race.new_record = false;
        if race.origin.input_source == "mixed" {
            race.origin = Default::default();
        }
        self.audio_reset_pending = true;
        self.personal_settled = false;
        self.settlement_complete = false;
        self.story_result_at = None;
        self.episode += 1;
        self.clear_driver_inputs();
        self.focus.release();
        self.pointer = None;
        self.pause_pointer.press(None);
        self.pause_keyboard.cancel();
        self.pause_key = None;
        self.ticks = 0;
        if let Some(observer) = &mut self.observer {
            observer.retry(self.clock.sim_ms());
        }
        if let Some(preview) = &mut self.preview {
            preview.retry();
        }
    }

    fn replay_after_results(&mut self) -> Result<Option<Outcome>, String> {
        self.restart_race()?;
        let session = self.session.as_mut().ok_or("Missing race session")?;
        session
            .engine
            .race_lifecycle_command(
                session.session,
                session.race,
                openkart_race_engine::SET_RACE_RECORD_TARGET,
                &[f64::from(
                    self.race
                        .as_ref()
                        .expect("race is loaded")
                        .current_best_ms
                        .unwrap_or_default(),
                )],
            )
            .map_err(|err| err.to_string())?;
        self.clear_driver_inputs();
        self.pause_pointer.press(None);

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
        if self.window.is_none() || self.occluded || self.physical_size.contains(&0) {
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
        match notice::draw(
            renderer,
            self.physical_size,
            plan,
            backdrop,
            status.as_deref(),
        ) {
            Ok(true) => {
                self.painted_notice = Some(key);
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
            if let Ok(l) = race.legacy_mut() {
                l.pack.prepared = None;
            }
        }
        self.send_display(event);
        self.set_loading_status(crate::loading_text::get("failed"));
        let plan = self.display.plan();
        if let Some(notice) = plan.notice_text {
            eprintln!("{notice}: {error}");
        }
        // Leaving a retry prompt must still return the original error to the CLI.
        // Successful resource loading or device restoration clears it.
        self.failure = Some(error);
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
            if let Some(audio) = audio.take() {
                audio.close(&mut session.engine);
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
                if self.screenshot.is_some() {
                    Err("Screenshot cancelled".into())
                } else if self.race.is_some() {
                    Ok(self.build_summary(outcome))
                } else {
                    Err("Race loading was cancelled".into())
                }
            }));
            self.release_candidate();
        }
        if !self.return_to_garage {
            self.entry_renderer.take();
            self.window.take();
            event_loop.exit();
        }
    }

    fn viewport_metrics(&self) -> ViewportMetrics {
        ViewportMetrics::from_physical(self.physical_size, self.scale_factor)
    }

    // A one-shot capture cannot rely on an unocclusion/redraw event. Start
    // the watchdog only when the loader has delivered the selected race.
    fn capture_wait(&mut self, now: Instant) -> Result<Option<Instant>, String> {
        if self.screenshot.is_none() || self.race.is_none() {
            return Ok(None);
        }
        let deadline = *self
            .capture_deadline
            .get_or_insert_with(|| now + Duration::from_secs(15));
        if now >= deadline {
            let reason = if self.occluded || self.physical_size.contains(&0) {
                "window is occluded or minimized"
            } else {
                "no frame became available"
            };
            return Err(format!("Screenshot timed out: {reason}"));
        }
        Ok(Some(deadline))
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
                audio.pause();
            }
        }
    }

    fn restore_display_device(&mut self) {
        if let Some(p) = &mut self.preview {
            p.retire_device();
        }
        let window = self.window.clone();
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
            let device = if let Some(window) = &window {
                pollster::block_on(BevyGpuReplacement::create_desktop_with_options(
                    window.clone(),
                    self.physical_size,
                    self.preview.is_some(),
                    self.vsync,
                ))?
            } else {
                pollster::block_on(BevyGpuReplacement::offscreen(self.physical_size, true))?
            };
            renderer.restore_gpu(device)
        });
        match result {
            Ok(()) => {
                self.failure = None;
                self.send_display(RaceDisplayEvent::DeviceRestored);
                if let Some(window) = window {
                    window.request_redraw();
                }
            }
            Err(error) => self.display_failure(RaceDisplayEvent::DeviceFailed, error.to_string()),
        }
    }

    fn input_deadline(&self, now: Instant) -> Option<Instant> {
        if self.lesson.is_some()
            || self.story_result_at.is_some()
            || self.race.as_ref().is_some_and(|r| r.feed.is_some())
        {
            return None;
        }
        let edge = self.input.pending_edges.first()?;
        let session = self.session.as_ref()?;
        let plan = self.display.plan();
        if self.screenshot.is_some()
            || self.remote.is_some()
            || self.handover
            || self.audio_reset_pending
            || session.has_pending_cancel()
            || session.last.finished
            || !plan.input_active
            || plan.fixed_draw(session.last.phase) != Some(FixedRaceDraw::Advance)
        {
            return None;
        }
        self.pacing
            .input_deadline(now, &self.clock, edge.event_at_ms)
    }

    fn draw(&mut self) -> Result<Option<Outcome>, String> {
        let result = self.draw_candidate(Instant::now);
        if let Some(client) = self.client.as_mut() {
            client.release_archives();
        }
        result
    }

    fn draw_candidate(&mut self, now: impl FnOnce() -> Instant) -> Result<Option<Outcome>, String> {
        if self.screenshot.is_none()
            && self
                .story_result_at
                .is_some_and(|at| story_result_over(at.elapsed()))
        {
            return Ok(Some(Outcome::Finished));
        }
        let metrics = self.viewport_metrics();
        let diagnostics = self.screenshot.is_some();
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.engine.gpu_lost())
            && self.display.plan().action != RaceDisplayAction::RestoreDevice
        {
            self.send_display(RaceDisplayEvent::DeviceLost);
            if let Some(audio) = &mut self.audio {
                audio.pause();
            }
        }
        if self.display.plan().action == RaceDisplayAction::RestoreDevice {
            self.restore_display_device();
        }
        if self.display.plan().notice
            == Some(
                openkart_race_engine::race_display_handoff::RaceDisplayNotice::RecoveringGraphics,
            )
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
        let elapsed_ms = self.pacing.advance(now());

        let race = self.race.as_mut().expect("loaded race");
        let following = race.feed.is_some();
        if draw_clock == FixedRaceDraw::Prime {
            let sim_ms = self.clock.sim_ms();
            if let Some(feed) = &mut race.feed {
                // Admit the starting grid before consuming the one-use invitation.
                let neutral = crate::host::inputs::InputFrame::decode(&[sim_ms, 0., 0.], false)?;
                session
                    .engine
                    .race_peer_inputs(
                        session.session,
                        session.race,
                        &vec![neutral; feed.count - 1],
                    )
                    .map_err(|e| e.to_string())?;
            }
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
        } else if capture {
            // Scripted GPU tests have a separate opt-in build and entry point.
            #[cfg(feature = "capture-fixtures")]
            if advance_clock
                && self.race.as_ref().is_some_and(|race| race.fixture)
                && self.ticks == 0
            {
                self.ticks = fixture::advance(
                    session,
                    &mut self.clock,
                    world.legacy()?,
                    self.client.as_mut().unwrap(),
                    self.race.as_mut().unwrap(),
                    metrics,
                    || {
                        let window = self.window.clone().ok_or("Missing fixture window")?;
                        pollster::block_on(BevyGpuReplacement::create_desktop_with_options(
                            window,
                            metrics.physical,
                            false,
                            self.vsync,
                        ))
                        .map_err(|e| e.to_string())
                    },
                )?;
            }
        } else if !advance_clock
            || (self.story_result_at.is_some()
                && (!session.last.finished
                    || race
                        .story
                        .as_ref()
                        .is_some_and(|m| m.report.passed == Some(false))))
        {
            // Keep an early story verdict on its final driving observation.
            // Entry and recovery submit the current lifecycle observation.
        } else if let Some(lesson) = &mut self.lesson {
            if !lesson.finished() && self.display.plan().input_active {
                self.clock.accumulate(elapsed_ms);
                if let Some(frame) =
                    lesson.drive(&mut self.input, self.clock.sim_ms(), &mut self.ticks)?
                {
                    world.project_drivers(
                        &mut session.engine,
                        &[frame],
                        self.ticks,
                        0,
                        None,
                        [false; 8],
                    )?;
                    session.last.project(&frame, self.ticks, false);
                }
            }
        } else if let Some(feed) = &mut race.feed {
            if self.settlement_complete {
                if world.room().advance(elapsed_ms) {
                    // A direct invitation owns one race. Return to its caller
                    // after the last page without opening another connection.
                    return Ok(Some(Outcome::Finished));
                }
            } else if self.room_error.is_none() {
                self.clock.accumulate(elapsed_ms);
                let update = match feed.start().and_then(|_| feed.poll(&mut self.input)) {
                    Ok(update) => update,
                    Err(error) if self.window.is_some() => {
                        self.input.clear();
                        eprintln!("Room stopped before settlement: {error}");
                        self.room_error = Some(error);
                        None
                    }
                    Err(error) => return Err(error),
                };
                if let Some(mut update) = update {
                    let names = if update.receipt.is_some() {
                        race.driver_names()?
                    } else {
                        Vec::new()
                    };
                    let feed = race.feed.as_ref().unwrap();
                    let outcome = world.room().accept(
                        &mut update.frames,
                        update.receipt.as_deref(),
                        feed,
                        &names,
                    );
                    self.ticks = update.step;
                    world.project_drivers(
                        &mut session.engine,
                        &update.frames,
                        update.step,
                        feed.slot.unwrap_or(0),
                        update.receipt.as_deref(),
                        feed.status.dnf,
                    )?;
                    world.set_rank_teams(feed.teams());
                    session
                        .last
                        .project(&update.frames[0], update.step, update.receipt.is_some());
                    session.last.finish_outcome = outcome;
                    if update.receipt.is_some() {
                        self.input.clear();
                    }
                    race.ranks = update.receipt;
                    if let Some(observer) = &mut self.observer {
                        observer.hud(&session.last, self.clock.sim_ms());
                    }
                }
                if self.confirm_leave && (self.room_error.is_some() || race.ranks.is_some()) {
                    self.confirm_leave = false;
                    self.room_notice_pressed = None;
                    if let Scene::Legacy(scene) = world {
                        scene.hud.set_room_notice_interaction(None, None);
                    }
                }
            }
        } else if session.last.finished {
            // A failed submission retries the same lifecycle and rider pose.
            // Finish frames never drain driving backlog or occluded wall time.
            if let Some(step) = self
                .display
                .finish_step(elapsed_ms, self.clock.max_frame_advance_ms())
            {
                let sim_ms = self.clock.step_fixed(step);
                session.advance(sim_ms, &[])?;
                if let Some(observer) = &mut self.observer {
                    observer.presentation_time(sim_ms);
                    observer.hud(&session.last, sim_ms);
                }
            }
        } else {
            live::drive(
                session,
                &mut self.observer,
                &mut self.clock,
                &mut self.input,
                &mut self.ticks,
                elapsed_ms,
            )?;
            if session.last.finished {
                self.display.stage_finish_event();
            }
        }

        if let Some(m) = self.race.as_mut().and_then(|r| r.story.as_mut()) {
            m.update(session)?;
            if m.report.passed.is_some() && self.story_result_at.is_none() {
                if m.report.passed == Some(false) {
                    session
                        .engine
                        .begin_story_failure(session.session, session.race)
                        .map_err(|e| e.to_string())?;
                }
                self.story_result_at = Some(Instant::now());
            }
        }
        if session.last.reset_kart_action {
            self.audio_reset_pending = true;
            session.last.reset_kart_action = false;
        }
        if let Some(m) = self.race.as_mut().and_then(|r| r.story.as_mut()) {
            // Feedback expires independently of the frozen verdict time.
            let presentation_ms = match (m.report.finish_ms, self.story_result_at) {
                (Some(finish), Some(at)) => finish.saturating_add(at.elapsed().as_millis() as u32),
                _ => session.last.elapsed_ms as u32,
            };
            world.legacy()?.update_story(
                &mut session.engine,
                session.story_fleet,
                m,
                presentation_ms,
                &session.last,
            )?;
        }
        if let Some(race) = &mut self.race {
            let mut field = race.feed.as_mut().and_then(|feed| {
                let items = feed.items.as_mut()?;
                feed.opening_cue.observe(items, &session.last);
                Some(items)
            });
            if let Some(items) = field.as_deref_mut() {
                world.legacy()?.update_items(
                    &mut session.engine,
                    items,
                    items.view.now,
                    &session.last,
                )?;
            }
            if let Some(items) = field.or_else(|| {
                race.story
                    .as_mut()?
                    .items
                    .as_mut()
                    .map(|i| &mut i.bank.media)
            }) {
                for cue in items.cues.drain(..) {
                    if let Some(i) = items.sounds.keys().position(|s| s == &cue) {
                        session.last.map_audio_cues.push((u32::MAX, i as u32));
                    }
                }
            }
        }
        let mut finished_obs = session.last.clone();
        let story_failed = self
            .race
            .as_ref()
            .and_then(|race| race.story.as_ref())
            .is_some_and(|m| m.report.passed == Some(false));
        if story_failed {
            finished_obs.finished = true;
        }
        // Record the driver's own result at the original finish event.
        // Only the producer of the field can close the whole race.
        let race = self.race.as_mut().expect("loaded race");
        let personal_result = if following {
            race.ranks.is_some()
        } else {
            finished_obs.finished || self.story_result_at.is_some()
        };
        if personal_result && !self.personal_settled {
            live::settle(
                session,
                race,
                self.ghost_recorder.as_mut(),
                &mut self.observer,
            );
            self.personal_settled = true;
        } else if !personal_result {
            if let Some(recorder) = self.ghost_recorder.as_mut() {
                if let Err(error) = recorder.arm_before_start(session, &finished_obs) {
                    eprintln!("{error}");
                }
            }
        }
        if self.personal_settled && !self.settlement_complete {
            if !session.local_drivers.is_empty() {
                let frames = session.driver_frames()?;
                if crate::world_session::classify(&frames, &mut [false; 8], false) {
                    let ranks = session
                        .engine
                        .race_driver_ranks(session.session, session.race)
                        .map_err(|e| e.to_string())?;
                    world.set_receipt(&ranks)?;
                    race.ranks = Some(ranks);
                }
            }
            self.settlement_complete = race.other_drivers() == 0 || race.ranks.is_some();
        }
        let obs = finished_obs;
        let render_remainder_ms = if capture {
            0.
        } else {
            draw_clock.render_remainder_ms(self.clock.render_remainder_ms())
        };
        if let Some(feed) = self.race.as_ref().and_then(|race| race.feed.as_ref()) {
            world.room().notice = if self.room_error.is_some() {
                Some(RoomNotice::Disconnected)
            } else if self.confirm_leave {
                Some(RoomNotice::Leave)
            } else {
                feed.waiting().then(|| {
                    feed.waiting_seconds()
                        .map_or(RoomNotice::Waiting, RoomNotice::WaitingForDrivers)
                })
            };
        }
        let mut client = self.client.as_mut();
        let mut draw = |engine: &mut BevyRenderer| {
            world.draw(
                engine,
                client.as_deref_mut(),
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
            if self.window.is_none() {
                return Err("shared preview unavailable".into());
            }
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
                self.pacing = FramePacing::new(Instant::now());
                display_event(&mut self.display, event, diagnostics);
                if let Some(audio) = &mut self.audio {
                    audio.pause();
                }
                return Ok(None);
            }
            Err(err) => return Err(err.to_string()),
        };
        if !advance_clock {
            self.pacing = FramePacing::new(Instant::now());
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
        if self.room_error.is_some() {
            if let Some(audio) = self.audio.as_mut() {
                audio.pause();
            }
        } else if self.audio.as_ref().is_some_and(Sound::has_output) {
            let race = self.race.as_ref().expect("race is loaded");
            let mut frame = if let Some(feed) = &race.feed {
                let room = world.room();
                let mut frame = if let Some(seat) = feed.slot {
                    let mut frame = crate::AudioFrame::from_observation(&obs, race.laps);
                    if self.settlement_complete && !obs.finished {
                        frame.retire();
                    }
                    frame.focus = seat;
                    frame.slipstream_charging = feed.status.draft.charging;
                    frame.draft_active = feed.status.draft.hud_active;
                    frame.room_first_crossing = room.crossing_cue();
                    frame.drifting = feed.drifting;
                    frame.boost_state = obs.booster_state;
                    frame
                } else {
                    let view = room.observer_view(self.settlement_complete);
                    let driver = match world {
                        Scene::Legacy(scene) => scene.projected_driver(view.seat),
                        Scene::Content(_) => None,
                    };
                    crate::AudioFrame::from_observed_driver(&obs, view, driver)
                };
                frame.finish_count_second = feed.status.finish_count_ms.map(|ms| ms / 1000);
                frame.reset = reset;
                frame
            } else {
                session.audio_frame(race.laps, obs.phase == 5, reset)
            };
            if story_failed {
                frame.retire();
            }
            if let Some(audio) = self.audio.as_mut() {
                if let Some(items) = race
                    .feed
                    .as_ref()
                    .and_then(|f| f.items.as_ref())
                    .or_else(|| Some(&race.story.as_ref()?.items.as_ref()?.bank.media))
                {
                    let focus = if frame.spectating {
                        frame.focus
                    } else {
                        items.focus
                    };
                    frame.read_magnets(&items.view, focus);
                }
                audio.update(session, world, &obs, &frame)?;
            }
        } else {
            session.last.map_audio_cues.clear();
        }
        let acquired = session.engine.take_presented_acquisition();
        let watching = self
            .race
            .as_ref()
            .and_then(|race| race.feed.as_ref())
            .is_some_and(|feed| feed.slot.is_none());
        let continuous = advance_clock
            && self.window.is_some()
            && !capture
            && (if watching {
                !self.settlement_complete
            } else {
                !obs.finished
            })
            && obs.phase != 5
            && self.display.plan().input_active;
        self.pacing
            .presented(acquired.filter(|_| continuous), Instant::now());
        let event = if let Some(finish) = finish {
            RaceDisplayEvent::FinishPresented {
                stage: finish.stage,
                results_visible: finish.stage == FinishStage::Results
                    && (finish.results.is_some() || following && self.settlement_complete),
                lifecycle_complete: finish.lifecycle_complete,
                cue_complete: self.audio.as_ref().is_none_or(Sound::result_music_complete),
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
        #[cfg(feature = "capture-fixtures")]
        if capture && self.race.as_ref().is_some_and(|race| race.fixture) && self.ticks == 0 {
            self.apply_display(update);
            return Ok(None);
        }
        #[cfg(feature = "capture-fixtures")]
        if capture && story_failed {
            let age = self.story_result_at.unwrap().elapsed().as_millis();
            let (motion, face) = world.legacy()?.rider_motion(&mut session.engine)?;
            eprintln!("capture retirement age={age} motion={motion} face={face}");
            if let Some(ms) = std::env::var("OPENKART_CAPTURE_STORY_RESULT_MS")
                .ok()
                .and_then(|v| v.parse::<u128>().ok())
            {
                if age < ms.min(4900) {
                    self.apply_display(update);
                    return Ok(None);
                }
            }
        }
        if let Some(path) = self.screenshot.as_ref() {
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
            world
                .save_png(&mut session.engine, path)
                .map_err(|err| err.to_string())?;
            self.screenshot = None;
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
        if self.results_ready() {
            if let Some(observer) = &mut self.observer {
                observer.results_ready();
            }
        }
        Ok((complete && self.story_result_at.is_none()).then_some(Outcome::Finished))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FailureAction {
    Exit,
    Retry,
}

fn failure_key(state: ElementState, repeat: bool, key: KeyCode) -> Option<FailureAction> {
    if state != ElementState::Pressed || repeat {
        return None;
    }
    match key {
        KeyCode::Escape => Some(FailureAction::Exit),
        KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => Some(FailureAction::Retry),
        _ => None,
    }
}

fn story_result_over(elapsed: Duration) -> bool {
    elapsed.as_millis() > 5000
}

// Only a spectator in the ready room leaves immediately. An unconfirmed
// lobby state (such as a reconnect) must not bypass the live-room dialog.
fn confirm_room_exit(slot: Option<usize>, in_lobby: bool) -> bool {
    slot.is_some() || !in_lobby
}

// A live room keeps ticking through the confirmation. Repeated keys and
// the driving controls must never accept it.
fn leave_key(
    confirm: &mut bool,
    state: ElementState,
    repeat: bool,
    key: KeyCode,
) -> Option<Outcome> {
    if state != ElementState::Pressed || repeat {
        return None;
    }
    match key {
        KeyCode::Escape => *confirm = false,
        KeyCode::Enter | KeyCode::NumpadEnter => return Some(Outcome::Quit),
        _ => {}
    }
    None
}

fn disconnect_key(state: ElementState, key: KeyCode) -> bool {
    state == ElementState::Pressed
        && matches!(key, KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter)
}

// Keep the explicit Direct exit shortcut, including after a DNF. A key
// intended for the lobby dialog must not accidentally skip the result pages.
fn field_result_key(state: ElementState, key: KeyCode) -> Option<Outcome> {
    (state == ElementState::Pressed && key == KeyCode::Escape).then_some(Outcome::Finished)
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
        if self.remote.as_ref().is_some_and(Remote::owns_input)
            && matches!(
                event,
                WindowEvent::KeyboardInput { .. }
                    | WindowEvent::CursorMoved { .. }
                    | WindowEvent::CursorLeft { .. }
                    | WindowEvent::MouseInput { .. }
            )
        {
            return;
        }
        let result = match event {
            WindowEvent::CloseRequested if self.lesson.is_some() => Ok(Some(Outcome::Quit)),
            WindowEvent::CloseRequested if self.room_error.is_some() => {
                Err(self.room_error.take().unwrap())
            }
            WindowEvent::CloseRequested
                if self.race.as_ref().is_some_and(|r| r.feed.is_some())
                    && !self.settlement_complete
                    && self.session.is_some() =>
            {
                if self.confirm_leave {
                    Ok(None)
                } else {
                    self.escape_pressed(false)
                }
            }
            WindowEvent::CloseRequested
                if self
                    .race
                    .as_ref()
                    .is_some_and(|r| r.feed.is_some() || !r.local_drivers.is_empty()) =>
            {
                Ok(Some(if self.settlement_complete {
                    Outcome::Finished
                } else {
                    Outcome::Quit
                }))
            }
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
            WindowEvent::Focused(focused) => {
                if !focused {
                    self.reset_room_notice_pointer();
                }
                self.activity(RaceDisplayEvent::FocusChanged { focused })
                    .map(|()| None)
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Some([position.x, position.y]);
                (|| {
                    let plan = self.display.plan();
                    if plan.input_active
                        && plan.prompt.is_none()
                        && (self.confirm_leave || self.room_error.is_some())
                    {
                        return self.room_notice_pointer(None);
                    }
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
                self.reset_room_notice_pointer();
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
                if self.confirm_leave || self.room_error.is_some() {
                    return self.room_notice_pointer(Some(state));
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
                    && !self.confirm_leave
                    && self.room_error.is_none()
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
                    self.pacing.elapsed_ms(event_wall),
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
                    _ if self.lesson.as_ref().is_some_and(lesson::Run::finished) => {
                        match failure_key(event.state, event.repeat, key) {
                            Some(FailureAction::Exit) => Ok(Some(Outcome::Finished)),
                            Some(FailureAction::Retry) => self.replay_after_results(),
                            None => return,
                        }
                    }
                    ElementState::Pressed
                        if plan.input_active
                            && key == KeyCode::KeyX
                            && !event.repeat
                            && self.session.as_ref().is_some_and(|s| s.last.phase == 2)
                            && self
                                .lesson
                                .as_mut()
                                .is_some_and(|lesson| lesson.change(event_at_ms)) =>
                    {
                        Ok(None)
                    }
                    _ if self.story_result_at.is_some() => {
                        if !self
                            .race
                            .as_ref()
                            .and_then(|r| r.story.as_ref())
                            .is_some_and(|m| m.report.passed == Some(false))
                        {
                            return;
                        }
                        match failure_key(event.state, event.repeat, key) {
                            Some(FailureAction::Exit) => Ok(Some(Outcome::Finished)),
                            Some(FailureAction::Retry) => self.replay_after_results(),
                            None => return,
                        }
                    }
                    _ if self.room_error.is_some() => {
                        if !event.repeat && disconnect_key(event.state, key) {
                            Err(self.room_error.take().unwrap())
                        } else {
                            Ok(None)
                        }
                    }
                    _ if self.confirm_leave => {
                        let result =
                            leave_key(&mut self.confirm_leave, event.state, event.repeat, key);
                        if !self.confirm_leave {
                            self.reset_room_notice_pointer();
                        }
                        Ok(result)
                    }
                    _ if self.settlement_complete
                        && self.race.as_ref().is_some_and(|r| r.feed.is_some()) =>
                    {
                        Ok((!event.repeat)
                            .then(|| field_result_key(event.state, key))
                            .flatten())
                    }
                    ElementState::Pressed if !event.repeat && self.observer_key(key) => Ok(None),
                    ElementState::Pressed if key == KeyCode::Escape => {
                        self.escape_pressed(event.repeat)
                    }
                    ElementState::Pressed if self.pause_menu_open() && plan.prompt.is_none() => {
                        self.pause_menu_key(key, event.state, event.repeat)
                    }
                    ElementState::Pressed if key == KeyCode::Backquote && !event.repeat => {
                        if let Some(Scene::Legacy(world)) = &mut self.world {
                            world.toggle_rider_names();
                        }
                        Ok(None)
                    }
                    ElementState::Pressed => {
                        if !self.settlement_complete
                            && matches!(
                                self.display.plan().action,
                                RaceDisplayAction::Draw {
                                    advance_clock: true
                                }
                            )
                        {
                            if let Some(session) = self.session.as_mut() {
                                for driver in &mut session.local_drivers {
                                    driver.press_peer(key, event.repeat, event_at_ms);
                                }
                            }
                        }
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
                                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space
                                    if !event.repeat && self.results_ready() =>
                                {
                                    self.share_status = None;
                                    self.replay_after_results()
                                }
                                _ => Ok(None),
                            }
                        } else if self.input.is_pause_key(key) && !event.repeat {
                            self.pause_input(PauseIntent::Toggle)
                        } else if matches!(
                            self.display.plan().action,
                            RaceDisplayAction::Draw {
                                advance_clock: true
                            }
                        ) {
                            if self.input.press(key, event.repeat, event_at_ms) {
                                self.manual_reset().map(|_| None)
                            } else {
                                Ok(None)
                            }
                        } else {
                            Ok(None)
                        }
                    }
                    ElementState::Released if self.pause_menu_open() && plan.prompt.is_none() => {
                        self.pause_menu_key(key, event.state, event.repeat)
                    }
                    ElementState::Released => {
                        if let Some(session) = self.session.as_mut() {
                            for driver in &mut session.local_drivers {
                                driver.release(key, event_at_ms);
                            }
                        }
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
                    if self.screenshot.is_some() {
                        let error = self
                            .failure
                            .take()
                            .unwrap_or_else(|| "Cannot capture the race frame".into());
                        self.stop(event_loop, Err(error));
                    }
                    Ok(None)
                }
                // A redraw may already be queued when the keyboard event arrives.
                _ if self.session.is_some() => {
                    if let Some(deadline) = self.input_deadline(Instant::now()) {
                        event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                        return;
                    }
                    self.draw()
                }
                _ => Ok(None),
            },
            _ => Ok(None),
        };
        match result {
            Ok(None) => self.sync_display_notice(),
            Ok(Some(outcome)) => self.close_race(event_loop, outcome),
            Err(err)
                if self.race.as_ref().is_some_and(|r| r.feed.is_some())
                    || self.display.plan().action == RaceDisplayAction::Exit =>
            {
                self.stop(event_loop, Err(err));
            }
            Err(err) => self.display_failure(RaceDisplayEvent::FrameFailed, err),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_loading_events();
        if self.remote.is_some() || self.handover {
            match self.pump_channels() {
                Ok(Some(outcome)) => {
                    self.close_race(event_loop, outcome);
                    return;
                }
                Err(e) => {
                    self.stop(event_loop, Err(e));
                    return;
                }
                Ok(None) => {}
            }
        }
        // Do not leave a live room driving idle on a failed mount prompt.
        if self.screenshot.is_some()
            || self.race.as_ref().is_some_and(|r| r.feed.is_some())
            || (self.race.is_none() && self.loading_events.is_none())
        {
            if let Some(error) = self.failure.take() {
                self.stop(event_loop, Err(error));
                return;
            }
        }
        self.refresh_loading_wait();
        if self.race.is_none() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(80),
            ));
            return;
        }
        let capture = match self.capture_wait(Instant::now()) {
            Ok(deadline) => deadline,
            Err(error) => {
                self.stop(event_loop, Err(error));
                return;
            }
        };
        if self.display.plan().prompt.is_some() {
            if capture.is_some() {
                self.stop(event_loop, Err("Cannot capture the race frame".into()));
                return;
            }
            event_loop.set_control_flow(if self.remote.is_some() {
                ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(20))
            } else {
                ControlFlow::Wait
            });
            return;
        }
        if let Some(window) = self
            .window
            .as_ref()
            .filter(|_| !self.occluded && !self.physical_size.contains(&0))
        {
            let now = Instant::now();
            if let Some(deadline) = self.input_deadline(now) {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                return;
            }
            let elapsed_ms = self.pacing.elapsed_ms(now);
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
            event_loop.set_control_flow(if self.remote.is_some() {
                ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(20))
            } else if let Some(deadline) = capture {
                ControlFlow::WaitUntil(deadline)
            } else {
                ControlFlow::Wait
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_exit_skips_confirmation_only_for_waiting_spectators() {
        assert!(!confirm_room_exit(None, true));
        assert!(confirm_room_exit(None, false));
        assert!(confirm_room_exit(Some(0), true));
        assert!(confirm_room_exit(Some(0), false));
    }

    #[test]
    fn room_exit_requires_explicit_confirmation_and_escape_cancels() {
        let mut confirm = true;
        for (state, repeat, key) in [
            (ElementState::Pressed, true, KeyCode::Escape),
            (ElementState::Pressed, true, KeyCode::Enter),
            (ElementState::Released, false, KeyCode::Enter),
            (ElementState::Pressed, false, KeyCode::Space),
        ] {
            assert!(leave_key(&mut confirm, state, repeat, key).is_none());
            assert!(confirm);
        }
        assert!(matches!(
            leave_key(&mut confirm, ElementState::Pressed, false, KeyCode::Enter),
            Some(Outcome::Quit)
        ));
        assert!(leave_key(&mut confirm, ElementState::Pressed, false, KeyCode::Escape).is_none());
        assert!(!confirm);
    }

    #[test]
    fn receipt_and_disconnect_use_distinct_keys() {
        for key in [
            KeyCode::ArrowUp,
            KeyCode::ArrowLeft,
            KeyCode::KeyR,
            KeyCode::Space,
            KeyCode::Backspace,
        ] {
            assert!(field_result_key(ElementState::Pressed, key).is_none());
            assert!(!disconnect_key(ElementState::Pressed, key));
        }
        for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Escape] {
            assert!(disconnect_key(ElementState::Pressed, key));
            assert!(!disconnect_key(ElementState::Released, key));
            assert_eq!(
                matches!(
                    field_result_key(ElementState::Pressed, key),
                    Some(Outcome::Finished)
                ),
                key == KeyCode::Escape
            );
            assert!(field_result_key(ElementState::Released, key).is_none());
        }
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

    #[test]
    fn story_result_hold() {
        for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space] {
            assert_eq!(
                failure_key(ElementState::Pressed, false, key),
                Some(FailureAction::Retry)
            );
            assert_eq!(failure_key(ElementState::Pressed, true, key), None);
            assert_eq!(failure_key(ElementState::Released, false, key), None);
        }
        assert_eq!(
            failure_key(ElementState::Pressed, false, KeyCode::Escape),
            Some(FailureAction::Exit)
        );
        assert_eq!(
            failure_key(ElementState::Pressed, false, KeyCode::ArrowUp),
            None
        );
        assert!(!story_result_over(Duration::from_millis(5000)));
        assert!(story_result_over(Duration::from_millis(5001)));
    }
}

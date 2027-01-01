//! A viewer owns only an asset session and a wall clock. It never constructs a Race.
pub use crate::host::world::studio::render_model_preview;
mod chase;
mod panel;
use crate::{
    assets::Client,
    host::{
        audio::{AudioBank, AudioEngine},
        ghost::{GhostPlayback, GhostSample, GhostSampler},
        world::studio::{Display, ReplayEngine, Scene},
    },
    session::{
        remote::{Op, Remote},
        Event, Outputs,
    },
    AssetKind, AudioFrame, Catalog, RacePack, Region,
};
pub(crate) use chase::ChaseFrame;
use openkart_race_engine::{BevyGpuReplacement, BevyRenderer};
pub(crate) use panel::Panel;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReplayView {
    Chase,
    Overview,
}

pub enum Mode {
    Replay {
        file: PathBuf,
        at_ms: u32,
        view: ReplayView,
        rate: f64,
    },
    Showroom {
        kart: String,
        character: String,
        color: Option<u32>,
    },
}

struct Clock {
    position: f64,
    duration: f64,
    paused: bool,
    rate: f64,
    rider: usize,
    revision: u64,
    samplers: Vec<GhostSampler>,
}

impl Clock {
    fn new(replay: &GhostPlayback, at: u32, rate: f64) -> Result<Self, String> {
        let offset = replay.time_offset_ms();
        let duration = replay
            .drivers()
            .map(|(w, _)| w[w.len() - 9] * 100. - offset)
            .fold(0., f64::max);
        if at as f64 > duration || !(0.1..=8.).contains(&rate) {
            return Err("Invalid playback time or rate".into());
        }
        let samplers = replay
            .drivers()
            .map(|(w, _)| GhostSampler::new(w, offset))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            position: at as f64,
            duration,
            paused: false,
            rate,
            rider: 0,
            revision: 0,
            samplers,
        })
    }

    fn change(&mut self, op: Op, args: Value) -> Result<(), String> {
        let value = |key: &str| {
            args.as_object()
                .filter(|a| a.len() == 1)
                .and_then(|a| a.get(key))
                .ok_or("invalid")
        };
        match op {
            Op::Pause => self.paused = true,
            Op::Resume => self.paused = false,
            Op::SetRate => {
                self.rate = value("rate")?
                    .as_f64()
                    .filter(|v| (0.1..=8.).contains(v))
                    .ok_or("invalid")?
            }
            Op::Seek => self.seek(value("positionMs")?.as_f64().ok_or("invalid")?)?,
            Op::SelectRider => {
                let index = value("rider")?
                    .as_u64()
                    .filter(|i| *i < self.samplers.len() as u64)
                    .ok_or("invalid")?;
                self.seek(self.position)?;
                self.rider = index as usize;
            }
            _ => return Err("invalidState".into()),
        }
        Ok(())
    }

    fn seek(&mut self, position: f64) -> Result<(), String> {
        if !(0.0..=self.duration).contains(&position) {
            return Err("outOfRange".into());
        }
        for s in &mut self.samplers {
            s.reset()?;
        }
        self.position = position;
        self.revision += 1;
        Ok(())
    }
    // Display speed uses a fixed interval, independent of pause and host frame rate.
    fn sample_rider(&mut self, rider: usize) -> Result<GhostSample, String> {
        let sampler = &mut self.samplers[rider];
        let before = (self.position - 100.).max(0.);
        let start = sampler.sample(before)?.position;
        let mut current = sampler.sample(self.position)?;
        let distance = start
            .into_iter()
            .zip(current.position)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt();
        current.speed_kmh = distance * 3600. / (self.position - before).max(1.);
        Ok(current)
    }

    fn frame(&mut self, chase: bool) -> Result<(GhostSample, Option<ChaseFrame>), String> {
        let selected = self.sample_rider(self.rider)?;
        let frame = if chase {
            let mut frame = ChaseFrame::new(&selected, self.samplers.len());
            for i in 0..self.samplers.len() {
                if i == self.rider {
                    frame.push(&selected);
                } else {
                    frame.push(&self.sample_rider(i)?);
                }
            }
            Some(frame)
        } else {
            None
        };
        Ok((selected, frame))
    }

    fn advance(&mut self, elapsed: f64) {
        if !self.paused {
            self.position = (self.position + elapsed * self.rate).min(self.duration);
            self.paused = self.position >= self.duration;
        }
    }

    fn audio_frame(&self, sample: &GhostSample, dragging: bool) -> AudioFrame {
        let sampler = &self.samplers[self.rider];
        let time = sampler.effective_time_ms(self.position);
        let end = sampler.words[sampler.words.len() - 9] * 100.;
        // The ready bit does not identify the narrower live state that plays the ready cue.
        AudioFrame {
            speed: sample.speed_kmh / 3.6,
            speed_kmh: sample.speed_kmh,
            drifting: sample.status & 0x80 != 0,
            boost_state: sample.animation_state,
            exceed: sample.status & 0x8000 != 0,
            focus: self.rider,
            time_ms: self.position as u32,
            race_generation: self.revision as u32,
            phase: 2,
            paused: self.paused || dragging || time < sampler.words[0] * 100. || time >= end,
            ..Default::default()
        }
    }
}

pub enum Source {
    Client(PathBuf),
    Content(PathBuf),
}
impl From<PathBuf> for Source {
    fn from(path: PathBuf) -> Self {
        Self::Client(path)
    }
}

enum Assets {
    Animated(Client<'static>, Catalog),
    Rigid(openkart_content::Collection),
}

impl Assets {
    fn open(source: Source, region: Region) -> Result<Self, String> {
        match source {
            Source::Client(path) => {
                let (mut pack, catalog) = RacePack::discover(&path, region, &mut |_| {})?;
                Ok(Self::Animated(pack.take_client()?, catalog))
            }
            Source::Content(path) => Ok(Self::Rigid(
                openkart_content::Collection::open(path).map_err(|e| e.to_string())?,
            )),
        }
    }
    fn garage(
        &mut self,
        gpu: &mut BevyRenderer,
        session: u32,
        display: Display,
    ) -> Result<Scene, String> {
        match self {
            Self::Animated(client, catalog) => {
                let result = Scene::garage(gpu, session, client, catalog, display);
                client.release_archives();
                result
            }
            Self::Rigid(c) => {
                if display.color.is_some()
                    || display.uniform_id.is_some()
                    || display.plate_id.is_some()
                    || display.decal_id.is_some()
                    || display.pet_id.is_some()
                    || display.flying_pet_id.is_some()
                    || display.balloon_id.is_some()
                    || display.head_band_id.is_some()
                    || display.goggle_id.is_some()
                    || display.hand_gear_l_id.is_some()
                    || display.head_phone_id.is_some()
                    || display.aura_id.is_some()
                    || display.wrap_id.is_some()
                    || display.tail_light_id.is_some()
                    || display.exhaust_id.is_some()
                    || display.transform_preview
                {
                    return Err("Missing paint palette or equipment catalog".into());
                }
                let driver = c
                    .driver_models(&display.kart, &display.character)
                    .map_err(|e| e.to_string())?;
                Scene::rigid(gpu, session, None, Some(&driver), false, false)
            }
        }
    }
    fn replay(
        &mut self,
        gpu: &mut BevyRenderer,
        session: u32,
        file: &std::path::Path,
        replay: &GhostPlayback,
        chase: bool,
        audible: bool,
    ) -> Result<Scene, String> {
        match self {
            Self::Animated(client, catalog) => {
                let result = Scene::load(
                    gpu,
                    session,
                    client,
                    catalog,
                    AssetKind::Track,
                    replay.track(),
                    chase.then_some(replay),
                );
                client.release_archives();
                result
            }
            Self::Rigid(c) => {
                let track = replay.overview_track(c.catalog().tracks.keys())?;
                let mut audio = None;
                let driver = if chase {
                    let inputs = crate::content::replay_inputs(c, file, replay)?;
                    let [_, kart, rider] = &inputs.ids;
                    if audible {
                        audio = ReplayEngine::content(c.replay_engine_sound(kart))
                            .inspect_err(|reason| {
                                eprintln!(
                                    "KSV engine sound unavailable: {reason}; continuing silently"
                                );
                            })
                            .ok();
                    }
                    Some(c.driver_models(kart, rider).map_err(|e| e.to_string())?)
                } else {
                    None
                };
                let model = c
                    .model(openkart_content::Kind::Track, track)
                    .map_err(|e| e.to_string())?;
                let mut scene =
                    Scene::rigid(gpu, session, Some(&model), driver.as_ref(), true, chase)?;
                scene.replay_audio.extend(audio);
                Ok(scene)
            }
        }
    }

    fn replay_audio(&mut self, source: &ReplayEngine) -> Option<AudioEngine> {
        let bank = match (self, source) {
            (Self::Animated(client, _), ReplayEngine::Archive { engine, grade }) => {
                let bank = AudioBank::replay_vehicle(client, engine, *grade);
                client.release_archives();
                bank
            }
            (Self::Rigid(_), ReplayEngine::Content(pcm)) => AudioBank::replay_engine_pcm(pcm),
            _ => return None,
        };
        Some(AudioEngine::open_replay(bank))
    }
}

struct Viewer {
    vsync: bool,
    gpu: BevyRenderer,
    session: u32,
    scene: Scene,
    outputs: Outputs,
    assets: Assets,
    clock: Option<Clock>,
    audio: Option<(usize, AudioEngine)>,
    panel: Option<Panel>,
    prepared: Option<(f64, GhostSample)>,
    yaw: f64,
    zoom: f64,
    time: f64,
    drag: Option<f64>,
    last: Option<Instant>,
    report: Instant,
    revision: u64,
}

impl Viewer {
    fn new(
        mut gpu: BevyRenderer,
        path: Source,
        region: Region,
        mode: Mode,
        mut outputs: Outputs,
        vsync: bool,
    ) -> Result<Self, String> {
        let mut assets = Assets::open(path, region)?;
        let session = gpu.simulation_begin().map_err(|e| e.to_string())?;
        let (scene, clock, panel, name) = match mode {
            Mode::Replay {
                file,
                at_ms,
                rate,
                view,
            } => {
                let replay = GhostPlayback::from_file(&file)?;
                let clock = Clock::new(&replay, at_ms, rate)?;
                let scene = assets.replay(
                    &mut gpu,
                    session,
                    &file,
                    &replay,
                    view == ReplayView::Chase,
                    outputs.hosted.is_none(),
                )?;
                let panel = Panel::new(&mut gpu)?;
                (scene, Some(clock), Some(panel), "replay")
            }
            Mode::Showroom {
                kart,
                character,
                color,
            } => {
                let scene = assets.garage(
                    &mut gpu,
                    session,
                    Display {
                        kart,
                        character,
                        color,
                        uniform_id: None,
                        plate_id: None,
                        decal_id: None,
                        pet_id: None,
                        flying_pet_id: None,
                        balloon_id: None,
                        head_band_id: None,
                        goggle_id: None,
                        hand_gear_l_id: None,
                        head_phone_id: None,
                        aura_id: None,
                        wrap_id: None,
                        tail_light_id: None,
                        exhaust_id: None,
                        transform_preview: false,
                    },
                )?;
                (scene, None, None, "showroom")
            }
        };
        if let Some(o) = outputs.observer.as_mut() {
            o.emit(Event::DisplayReady { mode: name });
        }
        Ok(Self {
            vsync,
            gpu,
            session,
            scene,
            clock,
            audio: None,
            panel,
            prepared: None,
            assets,
            outputs,
            yaw: 0.55,
            zoom: 1.,
            time: 0.,
            drag: None,
            last: None,
            report: Instant::now(),
            revision: 0,
        })
    }

    fn change(&mut self, op: Op, args: Value) -> Result<(), String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Orbit {
            x: f64,
            y: f64,
            zoom: f64,
        }
        let previous = self.revision;
        let mut discard_preview = false;
        if let Some(clock) = &mut self.clock {
            clock.change(op, args)?;
            if self.revision != clock.revision {
                if let Some((_, audio)) = &mut self.audio {
                    audio.reset_replay();
                }
                self.gpu
                    .map_command(self.scene.view, 0, 0., 0.)
                    .map_err(|e| e.to_string())?;
                if self.scene.is_chase() {
                    self.gpu
                        .start_race_decorations(self.scene.view, true)
                        .map_err(|e| e.to_string())?;
                }
                self.prepared = None;
                self.revision = clock.revision;
                self.drag = None;
                discard_preview = true;
                // The first published frame after a discontinuity must land
                // exactly at the requested time, even during running playback.
                self.last = None;
            } else if self.last.is_some() {
                self.last = Some(Instant::now());
            }
            if clock.paused {
                if let Some((_, audio)) = &mut self.audio {
                    audio.set_paused(true);
                }
            }
        } else {
            match op {
                Op::SetDisplay => {
                    let display = serde_json::from_value(args).map_err(|_| "invalid")?;
                    let next = self.assets.garage(&mut self.gpu, self.session, display);
                    std::mem::replace(&mut self.scene, next?).dispose(&mut self.gpu);
                    self.time = 0.;
                    discard_preview = true;
                }
                Op::Orbit => {
                    let Orbit { x, y, zoom } =
                        serde_json::from_value(args).map_err(|_| "invalid")?;
                    if !(0.0..=1.).contains(&x)
                        || !(0.0..=1.).contains(&y)
                        || !(0.5..=2.).contains(&zoom)
                    {
                        return Err("invalid".into());
                    }
                    self.yaw = x * std::f64::consts::TAU;
                    self.zoom = zoom;
                    self.scene.pitch = 0.05 + y * 1.1;
                }
                _ => return Err("invalidState".into()),
            }
            self.revision += 1;
        }
        if discard_preview && self.revision != previous {
            if let Some(p) = &self.outputs.preview {
                p.discard_pending();
            }
        }
        Ok(())
    }

    fn pump(&mut self, remote: &mut Remote) -> bool {
        for _ in 0..32 {
            let Some(cmd) = remote.command() else { break };
            let mut exit = false;
            let mut remember = true;
            let code = match remote.lookup(&cmd, 0) {
                Ok(Some(reply)) => {
                    remote.reply(None, reply);
                    continue;
                }
                Err(e) => {
                    remember = false;
                    e
                }
                Ok(None) => match cmd.op {
                    Op::Exit | Op::Leave => {
                        exit = true;
                        "ok"
                    }
                    Op::Heartbeat => "ok",
                    op => match self.change(op, cmd.args.clone().unwrap_or(Value::Null)) {
                        Ok(()) => "ok",
                        Err(e) if e == "invalidState" => "invalidState",
                        Err(_) => "invalid",
                    },
                },
            };
            let mut reply = json!({"id":cmd.id,"applied":code=="ok","code":code,"episode":0,"simMs":self.clock.as_ref().map_or(self.time,|c|c.position),"state":if self.clock.as_ref().is_some_and(|c|c.paused){"paused"}else{"running"},"revision":self.revision,"resultsReady":false});
            if let Some(p) = &self.outputs.preview {
                reply["firstSequence"] = json!(p.next_sequence());
                reply["generation"] = json!(p.generation());
            }
            remote.reply(remember.then_some(cmd), reply);
            if exit {
                return false;
            }
        }
        !remote.lost()
    }

    fn tick(&mut self, window: Option<&Arc<Window>>) -> Result<bool, String> {
        if let Some(mut remote) = self.outputs.remote.take() {
            let active = self.pump(&mut remote);
            self.outputs.remote = Some(remote);
            if !active {
                return Ok(false);
            }
        }
        if self.gpu.gpu_lost() {
            if let Some((_, audio)) = &mut self.audio {
                audio.set_paused(true);
            }
            let size = self.gpu.surface_size();
            if let Some(p) = &mut self.outputs.preview {
                p.retire_device();
            }
            self.gpu.gpu_retire_lost().map_err(|e| e.to_string())?;
            let replacement = if let Some(window) = window {
                pollster::block_on(BevyGpuReplacement::create_desktop_with_options(
                    window.clone(),
                    size,
                    self.outputs.preview.is_some(),
                    self.vsync,
                ))
            } else {
                pollster::block_on(BevyGpuReplacement::offscreen(size, true))
            };
            self.gpu
                .restore_gpu(replacement.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        }
        if window.is_none()
            && !self
                .outputs
                .preview
                .as_mut()
                .ok_or("missing preview")?
                .can_present(&self.gpu)?
        {
            self.last = None;
            return Ok(true);
        }
        let now = Instant::now();
        let elapsed = self
            .last
            .replace(now)
            .map_or(0., |last| now.duration_since(last).as_secs_f64() * 1000.);
        let mut chase = None;
        if let (Some(c), Some(panel)) = (&mut self.clock, &mut self.panel) {
            if self.drag.is_none() {
                c.advance(elapsed);
            }
            self.time = c.position;
            // Follow and actor animation filters advance on preparation, even
            // at zero delta. Redraw a frozen world with only the panel updated.
            if self
                .prepared
                .as_ref()
                .is_none_or(|(time, _)| *time != self.time)
            {
                let (sample, frame) = c.frame(self.scene.is_chase())?;
                chase = frame;
                self.prepared = Some((self.time, sample));
            }
            let (_, sample) = self.prepared.as_ref().unwrap();
            if let Some(source) = self
                .scene
                .replay_audio
                .get(c.rider)
                .filter(|_| window.is_some())
            {
                let frame = c.audio_frame(sample, self.drag.is_some());
                if self
                    .audio
                    .as_ref()
                    .is_some_and(|(rider, _)| *rider != c.rider)
                {
                    self.audio = None;
                }
                if self.audio.is_none() && !frame.paused {
                    self.audio = self
                        .assets
                        .replay_audio(source)
                        .map(|audio| (c.rider, audio));
                    self.last = Some(Instant::now());
                }
                if let Some((_, audio)) = &mut self.audio {
                    audio.update(&frame);
                }
            }
            panel.update(&mut self.gpu, c, sample, self.drag)?;
            if self.report.elapsed() >= Duration::from_millis(100) {
                if let Some(o) = &mut self.outputs.observer {
                    o.presentation_time(c.position);
                    o.emit(Event::Playback {
                        position_ms: c.position,
                        duration_ms: c.duration,
                        paused: c.paused,
                        rate: c.rate,
                        rider: c.rider,
                        revision: c.revision,
                        speed_kmh: sample.speed_kmh,
                    });
                }
                self.report = Instant::now();
            }
        } else {
            self.time += elapsed;
        }
        let draw = |gpu: &mut BevyRenderer| {
            self.scene.draw(
                gpu,
                self.time,
                self.yaw,
                self.zoom,
                false,
                self.panel.as_ref(),
                chase.as_ref(),
            )
        };
        if let Some(p) = &mut self.outputs.preview {
            let result = p.draw(&mut self.gpu, self.time, draw);
            if self.gpu.gpu_lost() {
                return Ok(true);
            }
            result?;
            if p.unavailable() {
                if window.is_none() {
                    return Err("shared preview lost".into());
                }
                self.outputs.preview = None;
            }
        } else {
            let result = draw(&mut self.gpu);
            if !self.gpu.gpu_lost() {
                result?;
            }
        }
        Ok(true)
    }
}

pub fn run(path: PathBuf, region: Region, mode: Mode, outputs: Outputs) -> Result<(), String> {
    run_with_vsync(path, region, mode, outputs, true)
}

pub fn run_with_vsync(
    path: impl Into<Source>,
    region: Region,
    mode: Mode,
    outputs: Outputs,
    vsync: bool,
) -> Result<(), String> {
    run_with_pacing(path, region, mode, outputs, vsync, None)
}

pub fn run_with_pacing(
    path: impl Into<Source>,
    region: Region,
    mode: Mode,
    outputs: Outputs,
    vsync: bool,
    fps_limit: Option<std::num::NonZeroU32>,
) -> Result<(), String> {
    let path = path.into();
    if let Some((size, fps)) = outputs.hosted {
        let gpu =
            pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
        let mut viewer = Viewer::new(gpu, path, region, mode, outputs, vsync)?;
        let interval = Duration::from_secs_f64(1. / fps as f64);
        let mut next = Instant::now();
        loop {
            next = crate::desktop::hosted_deadline(next, Instant::now(), interval);
            if !viewer.tick(None)? {
                return Ok(());
            }
            let remaining = next.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                std::thread::sleep(remaining);
            }
        }
    }
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let mut app = Player {
        limiter: crate::desktop::WindowLimiter::new(fps_limit),
        vsync,
        request: Some((path, region, mode, outputs)),
        window: None,
        viewer: None,
        error: None,
        cursor: [0.; 2],
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    app.error.map_or(Ok(()), Err)
}

struct Player {
    limiter: crate::desktop::WindowLimiter,
    vsync: bool,
    request: Option<(Source, Region, Mode, Outputs)>,
    window: Option<Arc<Window>>,
    viewer: Option<Viewer>,
    error: Option<String>,
    cursor: [f64; 2],
}
impl ApplicationHandler for Player {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let Some((path, region, mode, outputs)) = self.request.take() else {
            return;
        };
        let result = (|| {
            let size = [960, 640];
            let w = Arc::new(
                el.create_window(
                    Window::default_attributes()
                        .with_title("OpenKart Replay")
                        .with_resizable(false)
                        .with_inner_size(winit::dpi::PhysicalSize::new(size[0], size[1])),
                )
                .map_err(|e| e.to_string())?,
            );
            self.limiter.report_vsync(&w, self.vsync);
            let gpu = pollster::block_on(BevyRenderer::create_desktop_with_options(
                w.clone(),
                size,
                outputs.preview.is_some(),
                self.vsync,
            ))
            .map_err(|e| e.to_string())?;
            self.window = Some(w);
            self.viewer = Some(Viewer::new(gpu, path, region, mode, outputs, self.vsync)?);
            Ok::<_, String>(())
        })();
        if let Err(e) = result {
            self.error = Some(e);
            el.exit();
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(due) = self.limiter.pending(Instant::now()) {
            el.set_control_flow(ControlFlow::WaitUntil(due));
            return;
        }
        if let Some(w) = &self.window {
            w.request_redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(16),
        ));
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(v) = &mut self.viewer else { return };
        let Some(c) = &v.clock else { return };
        let fraction = (self.cursor[0] / 960.).clamp(0., 1.);
        let change = match event {
            WindowEvent::CloseRequested => {
                el.exit();
                return;
            }
            WindowEvent::RedrawRequested => {
                if !self.limiter.begin(Instant::now()) {
                    return;
                }
                match v.tick(self.window.as_ref()) {
                    Ok(true) => {}
                    Ok(false) => el.exit(),
                    Err(e) => {
                        self.error = Some(e);
                        el.exit();
                    }
                }
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = [position.x, position.y];
                if v.drag.is_some() {
                    v.drag = Some((position.x / 960.).clamp(0., 1.));
                }
                return;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if state == ElementState::Pressed {
                    if self.cursor[1] > 590. {
                        v.drag = Some(fraction);
                    }
                    return;
                }
                let Some(f) = v.drag.take() else { return };
                (Op::Seek, json!({"positionMs":f*c.duration}))
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                match key {
                    KeyCode::Escape => {
                        el.exit();
                        return;
                    }
                    KeyCode::Space => (if c.paused { Op::Resume } else { Op::Pause }, Value::Null),
                    KeyCode::Tab => (
                        Op::SelectRider,
                        json!({"rider":(c.rider+1)%c.samplers.len()}),
                    ),
                    KeyCode::ArrowLeft | KeyCode::ArrowRight => (
                        Op::Seek,
                        json!({"positionMs":(c.position+if key==KeyCode::ArrowRight{5000.}else{-5000.}).clamp(0.,c.duration)}),
                    ),
                    KeyCode::ArrowUp | KeyCode::ArrowDown => (
                        Op::SetRate,
                        json!({"rate":(c.rate*if key==KeyCode::ArrowUp{2.}else{0.5}).clamp(0.1,8.)}),
                    ),
                    _ => return,
                }
            }
            _ => return,
        };
        if let Err(e) = v.change(change.0, change.1) {
            self.error = Some(e);
            el.exit();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn optional_engine_sound_distinguishes_missing_and_unreadable_audio() {
        assert_eq!(
            ReplayEngine::content(Ok(None)).err(),
            Some("no engine sound configured")
        );
        let error = openkart_content::Error {
            code: "io_error",
            field: "private/engine.wav".into(),
            message: "read failed".into(),
        };
        assert_eq!(ReplayEngine::content(Err(error)).err(), Some("io_error"));
        let pcm = openkart_content::Pcm {
            channels: 1,
            rate: 8000,
            samples: vec![1, 2],
        };
        let Ok(ReplayEngine::Content(sound)) = ReplayEngine::content(Ok(Some(pcm))) else {
            panic!("expected the recorded engine sound");
        };
        assert_eq!(sound.samples, [1, 2]);
    }

    #[cfg(unix)]
    pub(crate) fn recorded_frames(
        gpu: &mut BevyRenderer,
        session: u32,
        path: &std::path::Path,
        file: &std::path::Path,
    ) -> Result<(), String> {
        let replay = GhostPlayback::from_file(file)?;
        let mut assets = Assets::open(Source::Content(path.to_owned()), Region::Cn)?;
        let mut clock = Clock::new(&replay, 400, 1.5)?;
        let mut panel = Panel::new(gpu)?;
        for chase in [true, false] {
            let scene = assets.replay(gpu, session, file, &replay, chase, false)?;
            let mut previous = None;
            for at in [400., 1600.] {
                clock.change(Op::Seek, json!({"positionMs":at}))?;
                let (sample, frame) = clock.frame(chase)?;
                panel.update(gpu, &clock, &sample, None)?;
                scene.draw(gpu, at, 0., 1., true, Some(&panel), frame.as_ref())?;
                let ([width, height], mut pixels) = gpu.read_presented_rgba(scene.target).unwrap();
                // Exclude the changing time label and scrubber. In overview
                // the only moving element on the course is the rider marker.
                pixels.truncate(((height - 54) * width * 4) as usize);
                if let Some(last) = previous.replace(pixels) {
                    assert!(
                        previous.as_ref().unwrap() != &last,
                        "stationary replay (chase={chase})"
                    );
                }
            }
            scene.dispose(gpu);
        }
        Ok(())
    }

    #[test]
    fn switching_riders_invalidates_the_frame_at_the_same_time() {
        use crate::host::ghost::{encode_ksv_bytes, synthetic_ksv};
        let first = synthetic_ksv("example", 1000, &[(0, 0, 0, 0), (10, 100, 0, 0)]).unwrap();
        let second = synthetic_ksv("example", 1000, &[(0, 0, 0, 0), (10, 0, 100, 0)]).unwrap();
        let mut info = first.info().clone();
        info["players"]
            .as_array_mut()
            .unwrap()
            .push(second.info()["players"][0].clone());
        info["records"]
            .as_array_mut()
            .unwrap()
            .push(second.info()["records"][0].clone());
        let bytes = encode_ksv_bytes(&info, first.ceiling()).unwrap();
        let replay = GhostPlayback::from_ksv_bytes(&bytes).unwrap();
        let mut clock = Clock::new(&replay, 500, 1.).unwrap();
        clock.change(Op::Pause, Value::Null).unwrap();
        let (first, original) = clock.frame(true).unwrap();
        let original = original.unwrap();
        assert_eq!(original.actors.len(), 2 * 64);
        assert_eq!(&original.camera[..3], &original.actors[24..27]);
        assert_eq!(&original.camera[12..15], &original.actors[28..31]);
        clock.change(Op::SelectRider, json!({"rider":1})).unwrap();
        assert_eq!((clock.rider, clock.revision, clock.position), (1, 1, 500.));
        assert!(clock.paused);
        let (second, switched) = clock.frame(true).unwrap();
        let switched = switched.unwrap();
        assert_eq!(clock.audio_frame(&second, false).focus, 1);
        assert_ne!(first.position, second.position);
        assert_ne!(original.camera, switched.camera);
        assert_eq!(original.actors, switched.actors);
        assert_eq!(&switched.camera[..3], &switched.actors[64 + 24..64 + 27]);
        assert_eq!(&switched.camera[12..15], &switched.actors[64 + 28..64 + 31]);
        assert!(clock.change(Op::SelectRider, json!({"rider":2})).is_err());
        assert_eq!((clock.rider, clock.revision), (1, 1));
        assert_eq!(clock.frame(true).unwrap().1.unwrap(), switched);
        clock.change(Op::SelectRider, json!({"rider":0})).unwrap();
        assert_eq!(clock.revision, 2);
        assert_eq!(clock.frame(true).unwrap().1.unwrap(), original);
    }

    #[test]
    fn overview_only_samples_the_selected_marker() {
        let replay =
            crate::host::ghost::synthetic_ksv("example", 1000, &[(0, 0, 0, 0), (10, 100, 0, 0)])
                .unwrap();
        let mut clock = Clock::new(&replay, 500, 1.).unwrap();
        let (marker, actors) = clock.frame(false).unwrap();
        assert!(actors.is_none());
        assert_eq!(marker.position[0], 5.);
        let (target, chase) = clock.frame(true).unwrap();
        assert!(chase.is_some());
        assert_eq!(marker.position, target.position);
        assert_eq!(marker.speed_kmh, target.speed_kmh);
    }

    #[test]
    fn chase_maps_body_orientation_and_recorded_actions() {
        let replay =
            crate::host::ghost::synthetic_ksv("example", 1000, &[(0, 0, 0, 0), (10, 100, 0, 0)])
                .unwrap();
        let mut sample = Clock::new(&replay, 500, 1.)
            .unwrap()
            .sample_rider(0)
            .unwrap();
        sample.basis = [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]];
        sample.status = 128 | 8192 | 32768;
        sample.animation_state = 10;
        sample.wheel_steer = -0.2;
        let mut frame = ChaseFrame::new(&sample, 1);
        frame.push(&sample);
        assert_eq!(&frame.camera[6..9], &[1., 0., 0.]);
        assert_eq!(&frame.camera[24..26], &[10., 1.]);
        assert_eq!(&frame.actors[20..23], &frame.camera[6..9]);
        assert_eq!(&frame.actors[2..5], &[1., 10., 1.]);
        assert_eq!(frame.actors[35], -0.2);
        assert_eq!(&frame.actors[42..45], &[3., 10., sample.speed_kmh]);
    }

    #[test]
    fn ksv_chase_actor_packet_reads_the_motion_request_nibble() {
        let replay =
            crate::host::ghost::synthetic_ksv("example", 1000, &[(0, 0, 0, 0), (10, 100, 0, 0)])
                .unwrap();
        let mut sample = Clock::new(&replay, 500, 1.)
            .unwrap()
            .sample_rider(0)
            .unwrap();
        let mut frame = ChaseFrame::new(&sample, 3);
        for status in [0x8081, 0x80d9, 0x2048] {
            sample.status = status;
            frame.push(&sample);
        }
        assert_eq!(
            [frame.actors[9], frame.actors[73], frame.actors[137]],
            [0., 14., 12.]
        );
    }

    #[test]
    fn ksv_listener_audio_uses_only_confirmed_state_and_tracks_playback() {
        use crate::host::ghost::{encode_ksv_bytes, synthetic_ksv};
        let neutral = synthetic_ksv("example", 1000, &[(0, 0, 0, 0), (10, 100, 0, 0)]).unwrap();
        let mut info = neutral.info().clone();
        info["records"][0]["stamps"][0]["status"] = json!(0xa080);
        info["records"][0]["stamps"][1]["status"] = json!(0x1049);
        let bytes = encode_ksv_bytes(&info, neutral.ceiling()).unwrap();
        let replay = GhostPlayback::from_ksv_bytes(&bytes).unwrap();
        let mut clock = Clock::new(&replay, 500, 1.).unwrap();
        let (sample, _) = clock.frame(true).unwrap();
        assert_eq!(
            clock.audio_frame(&sample, false),
            crate::AudioFrame {
                speed: 10.,
                speed_kmh: 36.,
                drifting: true,
                boost_state: 10,
                exceed: true,
                time_ms: 500,
                phase: 2,
                ..Default::default()
            }
        );
        assert!(clock.audio_frame(&sample, true).paused);
        clock.change(Op::Pause, Value::Null).unwrap();
        assert!(clock.audio_frame(&sample, false).paused);
        clock.seek(900.).unwrap();
        let updated = clock.audio_frame(&sample, false);
        assert_eq!((updated.time_ms, updated.race_generation), (900, 1));
        clock.change(Op::Resume, Value::Null).unwrap();
        clock.advance(200.);
        assert!(clock.audio_frame(&sample, false).paused);

        let (terminal, _) = clock.frame(true).unwrap();
        let ready = clock.audio_frame(&terminal, false);
        assert_eq!((ready.boost_state, ready.dual_boost), (3, 0));
        assert!(!ready.exceed && !ready.drifting);
    }

    #[test]
    fn playback_seeks_are_repeatable_and_pause_freezes_time() {
        let recording = crate::host::ghost::synthetic_ksv(
            "example",
            2000,
            &[(0, 0, 0, 0), (10, 100, 20, 0), (20, 200, 40, 0)],
        )
        .unwrap();
        let mut c = Clock::new(&recording, 0, 2.).unwrap();
        c.advance(250.);
        let (first, initial) = c.frame(true).unwrap();
        assert_eq!(c.position, 500.);
        c.paused = true;
        c.advance(400.);
        assert_eq!(c.position, 500.);
        c.seek(1900.).unwrap();
        assert_ne!(c.frame(true).unwrap().1, initial);
        c.seek(500.).unwrap();
        let (again, restored) = c.frame(true).unwrap();
        assert_eq!(initial, restored);
        assert_eq!(first.position, again.position);
        assert!(first.speed_kmh > 0.);
        assert_eq!(first.speed_kmh, again.speed_kmh);
        assert!(c.seek(2001.).is_err());
        assert_eq!(c.revision, 2);
        c.paused = false;
        c.advance(1000.);
        assert_eq!(c.position, c.duration);
        assert!(c.paused);
    }
}

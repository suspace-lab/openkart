use crate::{race_lifecycle::INITIAL_EFFECTIVE_TIME_MS, BevyRenderer, RuntimeError};
use openkart_race_hud::presentation::{
    native_ui_patch, HudPresentation, HudPresentationNodes, HudTiming, ObserverView, PauseMenuInput,
};
use openkart_race_hud::{
    commands::{overlay_layers, retained_layers, HudLayer},
    enchant_intro,
    finish::{FinishFrame, FinishNodes, FinishStage, ResultMusicBank},
    orchestrator::LiveTimingNodes,
    solo::HistoricalFrame,
    touch::{nitro_slots, MinimapGeometry, TouchControlGate, TouchControlInput, TouchDriveObservation, TouchHud},
    touch_start::StartArtwork,
    HudInput, HudStyle,
};
use openkart_resources::{asset_graph::SceneSettings, parameters::RacePetClock};


mod drift;
mod menu;
mod rewind_main;
pub(crate) mod solo_hud;
mod world;
pub use world::{WorldDraw, WorldMode};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TouchRequest {
    minimap: Option<MinimapGeometry>,
    controls: Option<TouchControlInput>,
    #[serde(rename = "startArtwork")]
    start_artwork: Option<StartArtwork>,
    #[serde(default)]
    editing: bool,
}

#[derive(bevy::prelude::Component)]
struct BoundTouchStartArtwork(StartArtwork);

#[derive(Clone, Default, bevy::prelude::Component)]
struct BoundEnchantIntro(enchant_intro::EnchantIntro);

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FrameCapabilities {
    pub surface_ready: bool,
    /// The world target admits the native D16-to-D32 resolve.
    pub depth_resolve: bool,
    /// This device can split a D32 world without copying it.
    pub direct_outlines: bool,
    pub boost_blur: bool,
    pub fxaa: bool,
    pub smaa: bool,
    pub outlines: bool,
    pub rewind_trail: bool,
    pub rewind_feedback: bool,
    pub hud_depth: bool,
    pub race_hud: bool,
    pub packed_pause_menu: bool,
    pub action_windows: bool,
    pub warp_bars: bool,
    pub finish_bars: bool,
    pub native_ui: bool,
}

impl FrameCapabilities {
    fn supports_antialiasing(self, method: Antialiasing) -> bool {
        match method {
            Antialiasing::Off => false,
            Antialiasing::Fxaa => self.fxaa,
            Antialiasing::Smaa => self.smaa,
        }
    }

    fn classic_world(self, depth16: bool, method: Antialiasing) -> WorldDraw {
        WorldDraw::plan(
            depth16,
            self.outlines && self.supports_antialiasing(method),
            self.direct_outlines,
            self.depth_resolve,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FrameSettings {
    pub boost_blur: bool,
    pub antialiasing: Antialiasing,
    // Base HUD visibility requested by the UI owner before the current Warp.
    pub hud_screen_visible: bool,
    pub pause: PauseMenuInput,
    /// A host mission can end before the local lap counter finishes.
    /// Advance presentation only, leaving the race observation and records alone.
    #[serde(skip)]
    pub story_failure_age_ms: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FrameStage {
    Ready,
    Driving,
    Finish,
    Results,
    Paused,
}

impl FrameStage {
    pub(crate) fn from_phase(phase: u32) -> Result<Self, RuntimeError> {
        Ok(match phase {
            0 | 1 => Self::Ready,
            2 => Self::Driving,
            3 => Self::Finish,
            4 => Self::Results,
            5 => Self::Paused,
            _ => return Err(RuntimeError::message("Invalid normal-race display phase")),
        })
    }

    pub(crate) fn from_multiplayer(phase: u32) -> Result<Self, RuntimeError> {
        match phase {
            5 => Ok(Self::Results),
            0..=3 => Self::from_phase(phase),
            _ => Err(RuntimeError::message(
                "Invalid multiplayer race display phase",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionWindows {
    Hidden,
    Visible,
    WrongWayOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "pass"
)]
pub enum FramePass {
    Clear,
    World {
        depth_resolve: bool,
    },
    BoostBlur,
    RewindTrail,
    RewindFeedback,
    Antialiasing {
        method: Antialiasing,
    },
    Outlines,
    ClearHudDepth,
    Hud {
        instruments: bool,
        actions: ActionWindows,
    },
    WarpBars {
        height: u32,
    },
    FinishBars {
        height: u32,
    },
    NativeUi {
        race_screen: bool,
    },
    Present,
}

impl FramePass {
    /// Encode the native world passes on a Port target. Other passes have an
    /// existing content encoder and consume the same plan in order.
    pub fn port_row(self, target: u32, view: u32, [width, height]: [u32; 2]) -> Option<[u32; 40]> {
        use crate::render::port::PostProcess;
        let mut row = [0; 40];
        match self {
            Self::Clear => row[..8].copy_from_slice(&[0, target, 3, 0, 0, 0, width, height]),
            Self::World { depth_resolve } => {
                row[..3].copy_from_slice(&[if depth_resolve { 21 } else { 6 }, target, view]);
            }
            Self::BoostBlur => row[..3].copy_from_slice(&[20, target, view]),
            Self::Antialiasing { method } => {
                let kind = match method {
                    Antialiasing::Off => return None,
                    Antialiasing::Fxaa => PostProcess::FXAA_ROW,
                    Antialiasing::Smaa => PostProcess::SMAA_ROW,
                };
                row[..6].copy_from_slice(&[kind, target, 0, 0, width, height]);
            }
            Self::ClearHudDepth => {
                row[..8].copy_from_slice(&[0, target, 2, 0, 0, 0, width, height])
            }
            _ => return None,
        }
        Some(row)
    }
}

/// Write shared race letterbox bars using the existing NativeUI quad path.
pub fn append_warp_bars(
    target: u32,
    white_image: u32,
    size: [u32; 2],
    height: u32,
    commands: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
) -> Result<(), RuntimeError> {
    if height == 0 || height > size[1] / 2 || bytes.len() % 8 != 0 {
        return Err(RuntimeError::message(
            "Invalid race bar geometry or byte arena",
        ));
    }
    let [width, full_height] = size.map(f64::from);
    let height = f64::from(height);
    let offset = u32::try_from(bytes.len())
        .map_err(|_| RuntimeError::message("Race frame byte arena exhausted"))?;
    for top in [0., full_height - height] {
        let quad = openkart_native_ui::quads::encode(
            [0., top, width, height],
            [1., 0., 0., 1., 0., 0.],
            [0., 0., 1., 1.],
            [0., 0., 0., 1.],
            [0., 0., width, full_height],
        )
        .ok_or_else(|| RuntimeError::message("Invalid race bar quad"))?;
        bytes.extend_from_slice(&quad);
    }
    let mut row = [0u32; 40];
    row[..5].copy_from_slice(&[12, target, white_image, 2, offset]);
    commands.extend_from_slice(&row);
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalRaceFrame {
    pub stage: FrameStage,
    pub hud: HudPresentation,
    pub passes: Vec<FramePass>,
    pub hud_layers: Vec<HudLayer>,
    /// The ordinary classic resident draw. Drift publishes the same draw
    /// descriptor with its PBR frame observations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub world: Option<WorldDraw>,
}

/// Use the published driver's clock with the ordinary frame planner. A
/// projected result cannot claim a local best or write a time for a DNF.
fn projected_display(
    frame: &crate::RolloutFrame,
    finish_at_ms: Option<f64>,
    observer: Option<ObserverView>,
) -> Result<(FrameStage, HudTiming, Option<FinishFrame>), RuntimeError> {
    use openkart_race_hud::{
        orchestrator::RaceResults,
        presentation::{CountdownDisplay, COUNTDOWN_MS},
    };
    let phase = observer.map_or(frame.phase, |view| view.phase(frame.phase));
    let stage = FrameStage::from_phase(phase)?;
    let timing = HudTiming {
        phase,
        time_ms: frame.time_ms,
        elapsed_ms: frame.elapsed_ms,
        paused: stage == FrameStage::Paused,
        resetting: observer.is_none()
            && frame.rider.map_or(frame.reset_kart_action, |pose| pose.resetting),
        countdown: CountdownDisplay::from_lifecycle(
            phase,
            frame.countdown_step,
            frame.countdown_start_ms.map_or(0., |t| t + COUNTDOWN_MS),
            frame.time_ms,
        ),
    };
    let finish = matches!(stage, FrameStage::Finish | FrameStage::Results).then(|| FinishFrame {
        stage: FinishStage::from_race(true, phase),
        finish_at_ms: finish_at_ms.filter(|_| observer.is_none()),
        results: frame
            .finish_ms
            .filter(|_| stage == FrameStage::Results && observer.is_none())
            .map(|finish_ms| RaceResults {
                finish_ms,
                whole_race_best_ms: finish_ms,
            }),
        record_at_ms: None,
        lifecycle_complete: stage == FrameStage::Results,
    });
    Ok((stage, timing, finish))
}

impl NormalRaceFrame {
    /// HUD timing for another driver on the same accepted local step.
    pub fn driver_hud(frame: &crate::RolloutFrame) -> Result<HudPresentation, RuntimeError> {
        let (_, timing, finish) = projected_display(frame, None, None)?;
        Ok(HudPresentation::new(timing, true, Default::default()).with_finish(finish))
    }

    fn from_resident(
        world: &bevy::prelude::World,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        mut capabilities: FrameCapabilities,
        settings: FrameSettings,
        historical: Option<HistoricalFrame>,
    ) -> Result<Self, RuntimeError> {
        crate::simulation::validate(world, session)?;
        let model = crate::world_scene::get_model(world, view)
            .filter(|model| model.session == session)
            .ok_or_else(|| RuntimeError::message("Foreign or stale normal-race view"))?;
        let life = crate::race_lifecycle::read(world, session, race)
            .ok_or_else(|| RuntimeError::message("Foreign or stale normal-race lifecycle"))?;
        let classic = if life.is_ordinary_solo()
            && model.instance.drift_pbr.is_none()
            && capabilities.surface_ready
        {
            let draw = capabilities.classic_world(model.instance.depth16, settings.antialiasing);
            capabilities.depth_resolve = draw.depth_resolve;
            capabilities.outlines = draw.split_outlines;
            Some(draw)
        } else {
            None
        };
        let sample = model.instance.projection.as_ref();
        let mut frame = if let Some(p) = sample.filter(|_| historical.is_none()) {
            let observer = p.observer.as_ref().map(|(view, _)| *view);
            let (stage, timing, finish) = projected_display(&p.primary, p.finish_at_ms, observer)?;
            Self::plan(stage, None, height, capabilities, settings, timing, finish)
        } else {
            Self::from_lifecycle(life, race_time, height, capabilities, settings, historical)?
        };
        frame.world = classic;
        Ok(frame)
    }

    /// Feed the live pet from the same countdown and local animation clock as
    /// the ordinary world. Both restart at the lifecycle's effective origin.
    pub fn pet_clock(&self, generation: u32, countdown_step: u32) -> RacePetClock {
        let timing = self.hud.timing;
        RacePetClock {
            generation,
            phase: timing.phase,
            countdown_step,
            countdown_start_ms: timing
                .countdown
                .control_start_ms
                .map(|start| (start - INITIAL_EFFECTIVE_TIME_MS).max(0.) as u32),
        }
    }

    /// Sample the authored world clock from the accepted race observation.
    /// Fixed-step hosts may supply a bounded remainder for running frames.
    pub fn world_time_ms(&self, remainder_ms: f64) -> f64 {
        let interpolate = matches!(self.stage, FrameStage::Ready | FrameStage::Driving)
            && !self.hud.timing.paused
            && self.hud.finish.is_none();
        let remainder = if interpolate { remainder_ms } else { 0. };
        self.hud.timing.time_ms + remainder - INITIAL_EFFECTIVE_TIME_MS
    }

    fn touch_hud(
        &self,
        world: &mut bevy::prelude::World,
        slots: Option<[bool; 3]>,
        request: &TouchRequest,
        gate: TouchControlGate,
    ) -> Result<TouchHud, RuntimeError> {
        let read_controls = request.controls.is_some() && !gate.rewinding;
        let (slots, live) = match slots {
            Some(slots) if !read_controls => (slots, None),
            _ => crate::physics_observation::read(world, |physics| {
                let slots = match slots {
                    Some(slots) => slots,
                    None => {
                        let slots = physics.slots()?;
                        nitro_slots(
                            slots
                                .items
                                .iter()
                                .copied()
                                .zip(slots.disabled.iter().map(|disabled| *disabled != 0.)),
                        )
                    }
                };
                let live = read_controls.then(|| {
                    let feedback = physics.driving_feedback();
                    TouchDriveObservation {
                        small_boost_ready: feedback.small_boost_ready,
                        secondary: feedback
                            .secondary_supported
                            .then_some((feedback.secondary_charge, feedback.secondary_active)),
                    }
                });
                Ok((slots, live))
            })
            .map_err(RuntimeError::message)?,
        };
        let minimap = request
            .minimap
            .filter(|_| self.hud_layers.contains(&HudLayer::Minimap))
            .and_then(MinimapGeometry::layout);
        let touch = TouchHud::new(self.hud.timing, slots, minimap);
        Ok(match request.controls {
            Some(input) => touch.with_controls(self.hud.timing, input, gate, live),
            None => touch,
        })
    }

    fn from_lifecycle(
        life: &crate::race_lifecycle::Lifecycle,
        race_time: u32,
        height: u32,
        capabilities: FrameCapabilities,
        mut settings: FrameSettings,
        historical: Option<HistoricalFrame>,
    ) -> Result<Self, RuntimeError> {
        let (stage, warp, timing, finish) = if let Some(historical) = historical {
            settings.pause.suppressed = true;
            let timing = life.historical_hud_timing(historical.time_ms)?;
            (FrameStage::from_phase(timing.phase)?, None, timing, None)
        } else if let Some(age) = settings.story_failure_age_ms {
            let (_, _, mut timing) = life.frame_display(race_time)?;
            let start = timing.time_ms;
            timing.time_ms += f64::from(age);
            timing.phase = 3;
            timing.paused = false;
            timing.resetting = false;
            timing.countdown = Default::default();
            (
                FrameStage::Finish,
                None,
                timing,
                Some(FinishFrame {
                    stage: FinishStage::Finish,
                    finish_at_ms: Some(start),
                    ..Default::default()
                }),
            )
        } else {
            let (stage, warp, timing) = life.frame_display(race_time)?;
            (stage, warp, timing, life.ordinary_finish_frame())
        };
        Ok(Self::plan(
            stage, warp, height, capabilities, settings, timing, finish,
        ))
    }

    fn plan(
        stage: FrameStage,
        warp: Option<openkart_rules::warp::WarpView>,
        height: u32,
        capabilities: FrameCapabilities,
        settings: FrameSettings,
        timing: HudTiming,
        finish: Option<FinishFrame>,
    ) -> Self {
        let mut passes = Vec::new();
        let warp_hidden = warp.as_ref().is_some_and(|state| state.blocks);
        let hud = HudPresentation::new(
            timing,
            settings.hud_screen_visible && !warp_hidden,
            settings.pause,
        )
        .with_finish(finish);
        if !capabilities.surface_ready {
            return Self { stage, hud, passes, hud_layers: Vec::new(), world: None };
        }
        let race_screen = hud.screen_visible;

        passes.extend([
            FramePass::Clear,
            FramePass::World {
                depth_resolve: capabilities.depth_resolve,
            },
        ]);
        // The native blur must sample the base view before the rewind trail's
        // ordered view barrier can submit it.
        if settings.boost_blur && capabilities.boost_blur {
            passes.push(FramePass::BoostBlur);
        }
        if capabilities.rewind_trail && matches!(stage, FrameStage::Driving | FrameStage::Paused) {
            passes.push(FramePass::RewindTrail);
        }
        if capabilities.rewind_feedback && matches!(stage, FrameStage::Driving | FrameStage::Paused)
        {
            passes.push(FramePass::RewindFeedback);
        }
        let method = settings.antialiasing;
        if capabilities.supports_antialiasing(method) {
            passes.push(FramePass::Antialiasing { method });
        }
        if capabilities.outlines {
            passes.push(FramePass::Outlines);
        }
        let instruments = capabilities.race_hud && race_screen;
        let actions = match (capabilities.action_windows, warp_hidden) {
            (true, false) => ActionWindows::Visible,
            (true, true) => ActionWindows::WrongWayOnly,
            (false, _) => ActionWindows::Hidden,
        };
        let packed_pause_menu = capabilities.packed_pause_menu && hud.pause_menu_visible;
        if instruments
            || actions != ActionWindows::Hidden
            || packed_pause_menu
            || capabilities.race_hud && finish.is_some()
        {
            if capabilities.hud_depth {
                passes.push(FramePass::ClearHudDepth);
            }
            passes.push(FramePass::Hud {
                instruments,
                actions,
            });
        }
        if let Some(warp) = warp.filter(|_| capabilities.warp_bars) {
            let height =
                openkart_race_hud::finish::letterbox_height(height.into(), warp.ratio * 375.)
                    as u32;
            if height > 0 {
                passes.push(FramePass::WarpBars { height });
            }
        }
        if let Some(start) = finish.and_then(|frame| frame.finish_at_ms).filter(|_| capabilities.finish_bars) {
            let height = openkart_race_hud::finish::letterbox_height(
                height.into(), timing.time_ms - start,
            ) as u32;
            if height > 0 {
                passes.push(FramePass::FinishBars { height });
            }
        }
        if capabilities.native_ui {
            passes.push(FramePass::NativeUi { race_screen });
        }
        passes.push(FramePass::Present);
        let hud_layers = overlay_layers(
            instruments,
            capabilities.race_hud &&
                finish.is_some_and(|frame| frame.stage == FinishStage::Finish),
            actions == ActionWindows::Visible
                && matches!(stage, FrameStage::Ready | FrameStage::Driving | FrameStage::Paused),
        );
        Self { stage, hud, passes, hud_layers, world: None }
    }
}

/// Authored world projection, clear and fog settings.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceWorldLook {
    pub camera_far: f64,
    pub clear_color: [f32; 4],
    pub fog: Option<[f64; 7]>,
}
impl RaceWorldLook {
    pub const SKYDOME_NAME: &str = "skydome.1s";
    /// Authored Z-up to race Y-up, with the original 1:100 scale and the
    /// camera-centered flag. The native world still owns per-frame placement.
    pub const SKYDOME_PARENT: [f64; 17] = [
        0.01, 0., 0., 0.,
        0., 0., -0.01, 0.,
        0., 0.01, 0., 0.,
        0., 0., 0., 1.,
        1.,
    ];

    pub fn from_scene(settings: &SceneSettings) -> Self {
        let camera_far = settings
            .camera_far
            .filter(|v| v.is_finite() && *v > 10.)
            .unwrap_or(300.);
        let mut clear_color = [0.52, 0.72, 0.94, 1.];
        let fog = settings.fog.as_ref().and_then(|fog| {
            let [r, g, b] = [fog.r, fog.g, fog.b].map(|value| (value / 255.).clamp(0., 1.));
            clear_color = [r as f32, g as f32, b as f32, 1.];
            let values = [
                fog.mode,
                r,
                g,
                b,
                fog.start.unwrap_or(0.5) * camera_far,
                fog.end.unwrap_or(1.) * camera_far,
                (fog.density.unwrap_or(1.) / camera_far).max(0.),
            ];
            Self::valid_fog(&values).then_some(values)
        });
        Self {
            camera_far,
            clear_color,
            fog,
        }
    }

    pub(crate) fn valid_fog(values: &[f64; 7]) -> bool {
        values.iter().all(|v| v.is_finite())
            && [0., 1., 2., 3.].contains(&values[0])
            && (values[0] != 3. || values[5] > values[4])
            && values[6] >= 0.
    }

    pub fn skydome_variant(
        source: &crate::resources::ResourceAsset,
    ) -> Result<crate::resources::ResourceAsset, RuntimeError> {
        let manifest: serde_json::Value = serde_json::from_str(&source.scene_requirements()?)
            .map_err(|err| RuntimeError::message(&err.to_string()))?;
        source.scene_variant(&serde_json::json!({
            "roots": [manifest["rootObject"]],
            "depthDisabled": true,
            "invisible": [],
            "matrixOnly": [],
            "alpha": [],
            "z": [],
            "poses": [],
        }).to_string())
    }
}

impl BevyRenderer {
    /// Resolve an ordinary race menu intent against the resident
    /// lifecycle. This read leaves the actual transition to the existing API.
    pub fn normal_race_pause_command(
        &mut self,
        session: u32,
        race: u32,
        intent: openkart_race_hud::presentation::PauseIntent,
    ) -> Result<Option<openkart_race_hud::presentation::PauseCommand>, RuntimeError> {
        let world = self.main_world()?;
        crate::simulation::validate(&world, session)?;
        let life = crate::race_lifecycle::read(&world, session, race)
            .ok_or_else(|| RuntimeError::message("Foreign or stale normal-race lifecycle"))?;
        #[cfg(not(target_arch = "wasm32"))]
        let field_running = crate::race_lifecycle::race_entity(&world, session, race)
            .and_then(|entity| world.get::<crate::race_lifecycle::closed::grid::RaceField>(entity))
            .is_some_and(|field| field.has_unfinished_field());
        #[cfg(target_arch = "wasm32")]
        let field_running = false;
        Ok(life.pause_command(intent, field_running))
    }

    /// String/JSON adapter for WASM host bindings.
    pub fn normal_race_pause_command_json(
        &mut self,
        session: u32,
        race: u32,
        intent: &str,
    ) -> Result<String, RuntimeError> {
        if intent.trim_start().starts_with('{') {
            let request = serde_json::from_str::<menu::Request>(intent)
                .map_err(|err| RuntimeError::message(&format!("Invalid ordinary menu request: {err}")))?;
            let mut world = self.main_world()?;
            let decision = menu::update(&mut world, session, race,
                |state, generation, phase, resume_phase| state.decide(generation, phase, resume_phase, request))?;
            return serde_json::to_string(&decision).map_err(|err| RuntimeError::message(&err.to_string()));
        }
        let intent = serde_json::from_value(serde_json::Value::String(intent.to_owned()))
            .map_err(|_| RuntimeError::message("Invalid race pause intent"))?;
        let command = self.normal_race_pause_command(session, race, intent)?;
        serde_json::to_string(&command).map_err(|err| RuntimeError::message(&err.to_string()))
    }

    /// Read the current ordinary race owner without advancing time or consuming
    /// any actions. Use the effective observation time for single-player or
    /// the multiplayer session's `time` in its host-clock domain.
    pub fn normal_race_frame(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        capabilities: FrameCapabilities,
        settings: FrameSettings,
    ) -> Result<NormalRaceFrame, RuntimeError> {
        self.plan_normal_race_frame(
            session, race, view, race_time, height, capabilities, settings, None,
        )
    }

    fn plan_normal_race_frame(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        capabilities: FrameCapabilities,
        settings: FrameSettings,
        historical: Option<HistoricalFrame>,
    ) -> Result<NormalRaceFrame, RuntimeError> {
        let world = self.main_world()?;
        NormalRaceFrame::from_resident(
            &world, session, race, view, race_time, height, capabilities, settings, historical,
        )
    }

    /// Browser bridge can request and consume the same ordered, named passes.
    /// Pass `historical: {timeMs, animationTimeMs}` to project a captured
    /// driving frame while the ordinary race's live clock is paused.
    /// Supplying authored node IDs includes a directly applicable `hudPatch`.
    /// Ordinary solo touch controls can request `touchHud` on the same frame.
    /// An admitted Drift view can request `driftWorld: {samplePosition: [x,z]}`
    /// with the current live or captured historical car position.
    pub fn normal_race_frame_json(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        request: &str,
    ) -> Result<String, RuntimeError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct LiveTiming {
            nodes: LiveTimingNodes,
            lap: u32,
            total_laps: u32,
            best_lap_ms: f64,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum HudBarriers {
            Count(u16),
            Snapshot {
                version: u32,
                #[serde(rename = "wallTimeMs")]
                wall_time_ms: f64,
                #[serde(rename = "rewindOverview")]
                rewind_overview: Option<openkart_race_hud::rewind_overview::RewindOverviewInput>,
            },
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Request {
            capabilities: FrameCapabilities,
            settings: FrameSettings,
            menu: Option<menu::Context>,
            #[serde(rename = "hudNodes")]
            hud_nodes: Option<HudPresentationNodes>,
            #[serde(rename = "finishNodes")]
            finish_nodes: Option<FinishNodes>,
            #[serde(rename = "finishCue")]
            finish_cue: Option<ResultMusicBank>,
            #[serde(rename = "enchantIntro")]
            enchant_intro: Option<Vec<enchant_intro::Row>>,
            #[serde(default, rename = "classicTiming")]
            classic_timing: bool,
            #[serde(rename = "hudBarriers")]
            hud_barriers: Option<HudBarriers>,
            #[serde(rename = "liveTiming")]
            live_timing: Option<LiveTiming>,
            #[serde(rename = "soloHud")]
            solo_hud: Option<solo_hud::Request>,
            #[serde(rename = "touchHud")]
            touch_hud: Option<TouchRequest>,
            historical: Option<HistoricalFrame>,
            #[serde(rename = "driftWorld")]
            drift_world: Option<drift::FrameRequest>,
            #[serde(rename = "rewindMain")]
            rewind_main: Option<rewind_main::Request>,
        }
        let request: Request = serde_json::from_str(request).map_err(|err| {
            RuntimeError::message(&format!("Invalid normal-race frame request: {err}"))
        })?;
        let historical = request
            .historical
            .map(HistoricalFrame::validate)
            .transpose()
            .map_err(|err| RuntimeError::message(&err))?;
        let mut capabilities = request.capabilities;
        let drift_world = if let Some(drift_request) = request.drift_world {
            let world = self.main_world()?;
            let plan = drift::frame(
                &world,
                session,
                race,
                view,
                request.settings.antialiasing,
                capabilities.direct_outlines,
                drift_request,
            )?;
            capabilities.depth_resolve = plan.depth_resolve();
            Some(plan)
        } else {
            None
        };
        let rewinding = historical.is_some()
            || request.rewind_main.as_ref().is_some_and(rewind_main::Request::blocks_touch)
            || request.menu.is_some_and(|context| context.rewind != menu::Rewind::None);
        let mut settings = request.settings;
        let menu = if let Some(mut context) = request.menu {
            context.surface_ready &= capabilities.surface_ready;
            if rewinding && context.rewind == menu::Rewind::None {
                context.rewind = menu::Rewind::Animating;
            }
            let mut world = self.main_world()?;
            let plan = menu::update(&mut world, session, race,
                |state, generation, phase, _| state.view(generation, phase, context))?;
            settings.pause = plan.pause;
            Some(plan)
        } else {
            None
        };
        let mut frame = self.plan_normal_race_frame(
            session,
            race,
            view,
            race_time,
            height,
            capabilities,
            settings,
            historical,
        )?;
        let (rewind_main, solo_hud) = if let Some(input) = request.rewind_main {
            let world = self.main_world()?;
            let (entity, motion, plan) = rewind_main::plan(&world, session, race, &frame, historical, input)?;
            frame.passes.retain(|pass| plan.retain_pass(pass));
            let hud = request.solo_hud.map(|hud| hud.select_observation(historical)).transpose()?;
            (Some((entity, motion, plan)), hud)
        } else {
            (None, request.solo_hud)
        };
        let mut output =
            serde_json::to_value(&frame).map_err(|err| RuntimeError::message(&err.to_string()))?;
        if let Some(menu) = menu {
            output["menu"] = serde_json::json!(menu);
        }
        if let Some(drift_world) = drift_world {
            output["driftWorld"] = serde_json::json!(drift_world);
        }
        if let Some(historical) = historical {
            output["historical"] = serde_json::json!(historical);
        }
        if let Some(bank) = request.finish_cue.filter(|_| historical.is_none()) {
            let world = self.main_world()?;
            let outcome = crate::race_lifecycle::read(&world, session, race)
                .and_then(|life| life.ordinary_finish_outcome());
            output["finishCue"] = serde_json::json!(outcome.map(|outcome| outcome.cue(bank)));
        }
        let enchant_intro = if let Some(rows) = request.enchant_intro.filter(|_| !rewinding && !frame.passes.is_empty()) {
            let world = self.main_world()?;
            if !crate::race_lifecycle::read(&world, session, race).is_some_and(|life| life.is_ordinary_solo()) {
                return Err(RuntimeError::message("Enchant intro requires an ordinary solo race"));
            }
            let entity = crate::race_lifecycle::race_entity(&world, session, race)
                .ok_or_else(|| RuntimeError::message("Foreign or stale enchant intro owner"))?;
            let generation = crate::engine_frame::revision(&world, session, race)?.generation;
            let mut state = world.get::<BoundEnchantIntro>(entity).cloned().unwrap_or_default();
            let timing = frame.hud.timing;
            let plan = state.0.plan(generation, &rows, timing.time_ms.trunc(), timing.countdown.control_start_ms)
                .map_err(RuntimeError::message)?;
            Some((entity, state, plan))
        } else {
            None
        };
        let mut bound_artwork = None;
        if let Some(mut touch) = request.touch_hud {
            let mut world = self.main_world()?;
            if !crate::race_lifecycle::read(&world, session, race)
                .is_some_and(|life| life.is_ordinary_solo())
            {
                return Err(RuntimeError::message(
                    "Touch HUD requires an ordinary solo race",
                ));
            }
            let slots = solo_hud.as_ref().map(solo_hud::Request::touch_nitro_slots)
                .or_else(|| historical.is_some().then_some([false; 3]));
            let gate = TouchControlGate {
                surface_ready: !frame.passes.is_empty(),
                finish_menu: settings.pause.finish_menu,
                rewinding,
                settings_open: menu.is_some_and(|plan| plan.settings_id.is_some()),
            };
            let mut hud = frame.touch_hud(&mut world, slots, &touch, gate)?;
            if touch.controls.is_some() {
                let entity = crate::race_lifecycle::race_entity(&world, session, race)
                    .ok_or_else(|| RuntimeError::message("Foreign or stale touch artwork owner"))?;
                let artwork = touch.start_artwork.as_ref().or_else(|| {
                    world.get::<BoundTouchStartArtwork>(entity).map(|bound| &bound.0)
                });
                if let Some(artwork) = artwork {
                    hud.sample_start_artwork(artwork, touch.editing && gate.settings_open);
                }
                bound_artwork = touch.start_artwork
                    .take()
                    .map(|artwork| (entity, BoundTouchStartArtwork(artwork)));
            } else if touch.start_artwork.is_some() {
                return Err(RuntimeError::message("Touch artwork requires the shared touch controls"));
            }
            output["touchHud"] = serde_json::json!(hud);
        }
        if let Some(solo) = solo_hud {
            if request.live_timing.is_some() {
                return Err(RuntimeError::message("soloHud already owns live timing"));
            }
            let mut world = self.main_world()?;
            if let Some(plan) = solo_hud::plan(
                &mut world,
                session,
                race,
                &frame,
                solo.with_historical(historical),
                request.classic_timing,
                request.hud_nodes,
                request.finish_nodes,
            )? {
                if !plan.uses_boost_overlay() {
                    output["hudLayers"] = serde_json::json!(frame.hud_layers.iter()
                        .filter(|layer| **layer != HudLayer::Boost).collect::<Vec<_>>());
                }
                output["hudPatch"] = plan.patch;
                output["soloHud"] = plan.signals;
            }
        } else if request.hud_nodes.is_some() || request.finish_nodes.is_some() || request.live_timing.is_some() {
            let mut patches = request
                .hud_nodes
                .map_or_else(Vec::new, |nodes| frame.hud.patches(nodes));
            let style = HudStyle::from_modern_layout(!request.classic_timing);
            if let Some(nodes) = request.finish_nodes {
                patches.extend(frame.hud.finish.unwrap_or_default().patches(nodes, style));
            }
            if let Some(timing) = request.live_timing {
                patches.extend(timing.nodes.patches(&HudInput {
                    lap: timing.lap,
                    total_laps: timing.total_laps,
                    best_lap_ms: timing.best_lap_ms,
                    elapsed_ms: frame.hud.timing.elapsed_ms,
                    finished: frame.hud.finish.is_some(),
                    ..HudInput::default()
                }, style, false));
            }
            output["hudPatch"] = native_ui_patch(patches);
        }
        if let Some(barriers) = request.hud_barriers {
            let ready = frame.passes.iter().any(|pass| matches!(pass, FramePass::NativeUi { .. }));
            match barriers {
                HudBarriers::Count(count) if ready => {
                    output["retainedHudLayers"] = serde_json::json!(retained_layers(count.into()).collect::<Vec<_>>());
                }
                HudBarriers::Snapshot { version, wall_time_ms, rewind_overview } if ready => {
                    let mut world = self.main_world()?;
                    let (layers, reset) = solo_hud::paint_order(
                        &mut world, session, race, version, wall_time_ms, historical, rewind_overview.as_ref(),
                    )?;
                    output["retainedHudLayers"] = serde_json::json!(layers);
                    if reset {
                        output["rewindOverviewReset"] = true.into();
                    }
                }
                _ => {
                    let mut world = self.main_world()?;
                    if solo_hud::hide_overview(&mut world, session, race) {
                        output["rewindOverviewReset"] = true.into();
                    }
                    output["retainedHudLayers"] = serde_json::json!([]);
                }
            }
        }
        if let Some((entity, motion, plan)) = rewind_main {
            self.main_world()?.entity_mut(entity).insert(motion);
            output["rewindMain"] = serde_json::json!(plan);
        }
        if let Some((entity, artwork)) = bound_artwork {
            self.main_world()?.entity_mut(entity).insert(artwork);
        }
        if let Some((entity, state, plan)) = enchant_intro {
            self.main_world()?.entity_mut(entity).insert(state);
            output["enchantIntro"] = serde_json::json!(plan);
        }
        Ok(output.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActionWindows, FrameCapabilities, FramePass, FrameSettings, FrameStage, NormalRaceFrame,
    };
    use openkart_rules::warp::Warp;
    use FramePass::*;

    #[test]
    fn projected_timing_respects_countdown_and_dnf() {
        let mut frame = crate::RolloutFrame {
            phase: 1,
            countdown_step: 2,
            countdown_start_ms: Some(10_000.),
            time_ms: 10_350.,
            ..Default::default()
        };
        let (stage, timing, finish) = super::projected_display(&frame, None, None).unwrap();
        assert_eq!(stage, FrameStage::Ready);
        assert!(timing.countdown.visible);
        assert_eq!(timing.countdown.seconds_remaining, 3);
        assert!(finish.is_none());
        frame.phase = 4;
        let (_, _, finish) = super::projected_display(&frame, None, None).unwrap();
        let dnf = finish.unwrap();
        assert!(dnf.lifecycle_complete && dnf.results.is_none() && dnf.record_at_ms.is_none());
        frame.finish_ms = Some(100.);
        let (_, _, finish) = super::projected_display(&frame, Some(13_100.), None).unwrap();
        let result = finish.unwrap();
        assert_eq!(result.results.unwrap().finish_ms, 100.);
        assert!(result.record_at_ms.is_none());
    }

    #[test]
    fn observer_keeps_the_live_hud_until_the_field_receipt() {
        let mut frame = crate::RolloutFrame {
            phase: 3,
            time_ms: 1800.,
            finish_ms: Some(100.),
            ..Default::default()
        };
        let live = super::ObserverView::default();
        let (stage, _, finish) = super::projected_display(&frame, Some(1700.), Some(live)).unwrap();
        assert_eq!(stage, FrameStage::Driving);
        assert!(finish.is_none());
        frame.phase = 4;
        frame.finish_ms = None;
        let (_, timing, finish) = super::projected_display(&frame, None, Some(live)).unwrap();
        assert_eq!(timing.phase, 2);
        assert!(finish.is_none());
        frame.phase = 2;
        let over = super::ObserverView { settled: true, ..live };
        let (_, timing, finish) = super::projected_display(&frame, None, Some(over)).unwrap();
        assert_eq!(timing.phase, 4);
        let finish = finish.unwrap();
        assert!(finish.lifecycle_complete && finish.results.is_none() && finish.finish_at_ms.is_none());
    }

    #[test]
    fn world_clock_only_interpolates_running_live_samples() {
        let plan = |stage, paused, finish| NormalRaceFrame::plan(
            stage,
            None,
            600,
            FrameCapabilities::default(),
            FrameSettings::default(),
            super::HudTiming { time_ms: 10_120., paused, ..Default::default() },
            finish,
        );
        for stage in [FrameStage::Ready, FrameStage::Driving] {
            let frame = plan(stage, false, None);
            assert_eq!(frame.world_time_ms(1.75), 121.75);
            assert_eq!(frame.world_time_ms(0.), 120.);
        }
        for frame in [
            plan(FrameStage::Paused, true, None),
            plan(FrameStage::Driving, true, None),
            plan(FrameStage::Finish, false, None),
            plan(FrameStage::Results, false, None),
            plan(FrameStage::Driving, false, Some(super::FinishFrame::default())),
        ] {
            assert_eq!(frame.world_time_ms(1.75), 120.);
        }
    }

    #[test]
    fn world_look_projects_shared_fog_with_the_authored_clip_and_defaults() {
        use openkart_resources::asset_graph::{SceneFog, SceneSettings};
        use super::RaceWorldLook;
        let mut settings = SceneSettings::default();
        let clear = RaceWorldLook::from_scene(&settings);
        assert_eq!(clear.camera_far, 300.);
        assert_eq!(clear.clear_color, [0.52, 0.72, 0.94, 1.]);
        assert!(clear.fog.is_none());

        settings.camera_far = Some(500.);
        settings.fog = Some(SceneFog {
            mode: 3., r: 255., g: 51., b: 0., start: Some(0.2), end: Some(0.8), density: None,
        });
        let linear = RaceWorldLook::from_scene(&settings);
        assert_eq!(linear.camera_far, 500.);
        assert_eq!(linear.clear_color, [1., 0.2, 0., 1.]);
        assert_eq!(linear.fog, Some([3., 1., 0.2, 0., 100., 400., 1. / 500.]));

        let fog = settings.fog.as_mut().unwrap();
        fog.mode = 1.;
        fog.start = None;
        fog.end = None;
        fog.density = Some(2.);
        settings.camera_far = Some(f64::NAN);
        assert_eq!(
            RaceWorldLook::from_scene(&settings).fog,
            Some([1., 1., 0.2, 0., 150., 300., 2. / 300.])
        );
        let fog = settings.fog.as_mut().unwrap();
        fog.mode = 3.;
        fog.start = Some(1.);
        let rejected = RaceWorldLook::from_scene(&settings);
        assert!(rejected.fog.is_none());
        assert_eq!(rejected.clear_color, linear.clear_color);
    }

    #[test]
    fn skydome_keeps_its_authored_root_and_disables_depth_on_its_own_variant() {
        use crate::resources::ResourceAsset;
        use openkart_resources::AssetGraph;
        use serde_json::json;
        use std::collections::BTreeMap;

        let mut sky_node = json!({
            "kind": "node", "className": "Relement", "name": "skydome_root",
            "position": [0., 0., 0.], "scale": [1., 1., 1.],
            "transform": [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            "serializedBoundsOverride": 0., "cullingTraversalMode": 0., "nodeEnabled": 1.,
            "bounds0": {"min": [-1., -1., -1.], "max": [1., 1., 1.]},
            "slots": [null, null, null, null, null, null, null, null, null, null, null],
            "children": [{"$objectValue":8}]
        });
        let mut child = sky_node.clone();
        child["children"] = json!([]);
        sky_node["slots"][10] = json!({"kind":"zbuffer", "zFunc":4, "zWrite":1});
        let graph = AssetGraph {
            root: json!({"root":{"$objectValue":7}}),
            objects: BTreeMap::from([(7, sky_node), (8, child)]).into(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let raw = ResourceAsset::from_graph(graph, 0).unwrap();
        let variant = super::RaceWorldLook::skydome_variant(&raw).unwrap();
        let before: serde_json::Value = serde_json::from_str(&raw.projection().unwrap()).unwrap();
        let after: serde_json::Value = serde_json::from_str(&variant.projection().unwrap()).unwrap();
        assert_eq!(after["root"]["nativeSceneRoots"], json!([7]));
        assert_eq!(before["objects"]["7"]["slots"][10]["zWrite"], 1);
        for node in ["7", "8"] {
            assert_eq!(
                after["objects"][node]["slots"][10],
                json!({"kind":"zbuffer", "zFunc":8, "zWrite":0})
            );
        }
        let parent = super::RaceWorldLook::SKYDOME_PARENT;
        assert_eq!([parent[0], parent[6], parent[9], parent[16]], [0.01, -0.01, 0.01, 1.]);
    }

    #[test]
    fn packed_pause_menu_keeps_native_ui_without_revealing_warp_instruments() {
        let mut warp = Warp::default();
        warp.enter(None, 1000, None);
        let frame = NormalRaceFrame::plan(
            FrameStage::Paused,
            Some(warp.view(1500)),
            600,
            FrameCapabilities {
                surface_ready: true,
                race_hud: true,
                packed_pause_menu: true,
                ..Default::default()
            },
            settings(super::Antialiasing::Off),
            super::HudTiming {
                paused: true,
                ..Default::default()
            },
            None,
        );
        assert!(!frame.hud.screen_visible);
        assert!(frame.hud.pause_menu_visible);
        assert!(frame.passes.contains(&Hud {
            instruments: false,
            actions: ActionWindows::Hidden
        }));
    }

    fn web_capabilities() -> FrameCapabilities {
        FrameCapabilities {
            surface_ready: true,
            boost_blur: true,
            fxaa: true,
            outlines: true,
            rewind_trail: true,
            rewind_feedback: true,
            race_hud: true,
            action_windows: true,
            warp_bars: true,
            native_ui: true,
            ..Default::default()
        }
    }

    #[test]
    fn resident_classic_world_plans_target_and_outline_passes() {
        use super::WorldMode::{DirectD16Resolve, DirectD32, OffscreenCopy};
        use crate::{race_lifecycle, simulation, world_scene};
        use bevy::prelude::World as EcsWorld;

        let mut world = EcsWorld::new();
        world.init_resource::<simulation::Owner>();
        simulation::initialize(&mut world);
        world.init_resource::<crate::views::Handles>();
        world.init_resource::<crate::gpu_publication::Queue>();
        world.init_resource::<race_lifecycle::Sessions>();
        let session = simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let view = crate::views::create_view(&mut world).unwrap();
        world_scene::create(&mut world, view, session, false).unwrap();

        // The browser supplies capabilities, not conclusions derived from AA or format.
        let web = FrameCapabilities {
            depth_resolve: true,
            ..web_capabilities()
        };
        for (depth16, method, caps, mode, split) in [
            (false, super::Antialiasing::Off, web, DirectD32, false),
            (false, super::Antialiasing::Fxaa, web, OffscreenCopy, true),
            (
                false,
                super::Antialiasing::Fxaa,
                FrameCapabilities {
                    direct_outlines: true,
                    ..web
                },
                DirectD32,
                true,
            ),
            (true, super::Antialiasing::Off, web, DirectD16Resolve, false),
            (
                true,
                super::Antialiasing::Off,
                FrameCapabilities {
                    depth_resolve: false,
                    ..web
                },
                OffscreenCopy,
                false,
            ),
            (
                true,
                super::Antialiasing::Fxaa,
                FrameCapabilities {
                    direct_outlines: true,
                    ..web
                },
                OffscreenCopy,
                true,
            ),
            (
                true,
                super::Antialiasing::Fxaa,
                FrameCapabilities {
                    outlines: false,
                    ..web
                },
                DirectD16Resolve,
                false,
            ),
        ] {
            world_scene::get_model_mut(&mut world, view)
                .unwrap()
                .instance
                .depth16 = depth16;
            let frame = NormalRaceFrame::from_resident(
                &world,
                session,
                race,
                view,
                0,
                720,
                caps,
                settings(method),
                None,
            )
            .unwrap();
            let draw = frame.world.unwrap();
            assert_eq!(
                (draw.mode, draw.depth16, draw.split_outlines),
                (mode, depth16, split)
            );
            assert_eq!(draw.direct, mode != OffscreenCopy);
            assert_eq!(draw.depth_resolve, mode == DirectD16Resolve);
            assert_eq!(
                frame.passes[1],
                FramePass::World {
                    depth_resolve: draw.depth_resolve
                }
            );
            if draw.depth_resolve {
                assert_eq!(
                    frame.passes[1].port_row(3, view, [960, 720]).unwrap()[..4],
                    [21, 3, view, 0]
                );
            }
            assert_eq!(frame.passes.contains(&FramePass::Outlines), split);
            if split {
                let aa = frame
                    .passes
                    .iter()
                    .position(|pass| *pass == FramePass::Antialiasing { method })
                    .unwrap();
                assert_eq!(frame.passes[aa + 1], FramePass::Outlines);
                assert!(matches!(frame.passes[aa + 2], FramePass::Hud { .. }));
            }
        }

        let blocked = FrameCapabilities {
            surface_ready: false,
            ..web
        };
        let frame = NormalRaceFrame::from_resident(
            &world,
            session,
            race,
            view,
            0,
            720,
            blocked,
            settings(super::Antialiasing::Fxaa),
            None,
        )
        .unwrap();
        assert!(frame.world.is_none() && frame.passes.is_empty());
        world_scene::drift_pbr(&mut world, view, "{}").unwrap();
        let frame = NormalRaceFrame::from_resident(
            &world,
            session,
            race,
            view,
            0,
            720,
            web,
            settings(super::Antialiasing::Off),
            None,
        )
        .unwrap();
        assert!(frame.world.is_none());
    }

    #[test]
    fn solo_pet_samples_the_hud_anchor_through_countdown_go_and_retry() {
        use crate::{engine_frame, race_lifecycle, simulation};
        use bevy::prelude::World;
        use openkart_resources::parameters::{RacePetCommand, RacePetCountdown};

        let mut world = World::new();
        world.init_resource::<simulation::Owner>();
        simulation::initialize(&mut world);
        world.init_resource::<race_lifecycle::Sessions>();
        let session = simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let step = |world: &mut World, now| {
            let time = race_lifecycle::command(world, session, race, 10, &[now, 1.]).unwrap()[0] as u32;
            let state = race_lifecycle::command(
                world,
                session,
                race,
                2,
                &[f64::from(time), 0., 0., 3., 3.],
            )
            .unwrap();
            let revision = engine_frame::revision(world, session, race).unwrap();
            let life = race_lifecycle::read(world, session, race).unwrap();
            let frame = NormalRaceFrame::from_lifecycle(
                life,
                time,
                600,
                web_capabilities(),
                settings(super::Antialiasing::Off),
                None,
            )
            .unwrap();
            let pet = frame.pet_clock(revision.generation, state[2] as u32);
            (frame, pet)
        };
        let mut pet = RacePetCountdown::default();
        for time in [0., 1_000., 3_999.] {
            let (frame, clock) = step(&mut world, time);
            assert!(!frame.hud.timing.countdown.visible);
            assert_eq!(clock.countdown_start_ms, None);
            assert!(pet.step(3, clock).unwrap().is_empty());
        }
        let (start, clock) = step(&mut world, 4_000.);
        assert!(start.hud.timing.countdown.visible);
        assert_eq!(
            serde_json::to_value(start).unwrap()["hud"]["timing"]["countdown"]["controlStartMs"],
            14_000.
        );
        assert_eq!(clock.countdown_start_ms, Some(4000));
        assert!(pet.step(3, clock).unwrap().is_empty());
        let (_, two) = step(&mut world, 5_000.);
        assert_eq!(
            pet.step(3, two).unwrap(),
            [RacePetCommand::Jump {
                generation: 1,
                at: 5000
            }]
        );
        assert!(pet.step(3, two).unwrap().is_empty());
        let (_, one) = step(&mut world, 6_000.);
        assert_eq!(
            pet.step(3, one).unwrap(),
            [RacePetCommand::Land { generation: 1 }]
        );
        let (go, racing) = step(&mut world, 7_000.);
        assert_eq!(go.stage, FrameStage::Driving);
        assert!(!go.hud.timing.countdown.visible);
        assert_eq!(
            go.hud.timing.countdown.scene_start(17_000., 3600.),
            Some(14_000.)
        );
        assert_eq!(go.hud.timing.countdown.scene_start(17_600., 3600.), None);
        assert!(pet.step(3, racing).unwrap().is_empty());

        race_lifecycle::command(&mut world, session, race, 1, &[]).unwrap();
        engine_frame::commit(&mut world, session, race, true).unwrap();
        let (first_retry_frame, retry) = step(&mut world, 30_000.);
        assert_eq!(first_retry_frame.hud.timing.time_ms, 10_000.);
        assert_eq!(first_retry_frame.world_time_ms(0.), 0.);
        assert_eq!(retry.countdown_start_ms, None);
        assert_eq!(
            pet.step(3, retry).unwrap(),
            [RacePetCommand::Begin {
                generation: 2,
                seed: 1
            }]
        );
        for time in [31_000., 34_000.] {
            let (_, clock) = step(&mut world, time);
            assert!(pet.step(3, clock).unwrap().is_empty());
        }
        let (_, two) = step(&mut world, 35_000.);
        assert_eq!(
            pet.step(3, two).unwrap(),
            [RacePetCommand::Jump {
                generation: 2,
                at: 5000
            }]
        );
        assert!(pet.step(3, two).unwrap().is_empty());
    }

    #[test]
    fn touch_hud_uses_the_current_countdown_and_slots_and_freezes_when_paused() {
        use crate::race_lifecycle::{self, Sessions};
        use bevy::prelude::World;
        use openkart_race_hud::touch::nitro_slots;
        use serde_json::json;

        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        let request = |world: &mut World, time, slots, surface, historical: Option<super::HistoricalFrame>| {
            let life = race_lifecycle::read(world, session, race).unwrap();
            let frame = NormalRaceFrame::from_lifecycle(
                life,
                time,
                640,
                FrameCapabilities {
                    surface_ready: surface,
                    ..web_capabilities()
                },
                settings(super::Antialiasing::Off),
                historical,
            )
            .unwrap();
            let touch = frame.touch_hud(
                world,
                Some(nitro_slots(slots)),
                &serde_json::from_value(json!({
                    "minimap": {
                        "toolbarSize": [1136, 640], "pad": [0, 0, 1136, 640],
                        "canvas": [0, 0, 1136, 640], "viewport": [1136, 640], "hudOrigin": [0, 0]
                    }
                }))
                .unwrap(),
                super::TouchControlGate {
                    surface_ready: surface, finish_menu: false, rewinding: historical.is_some(), settings_open: false,
                },
            ).unwrap();
            (frame.hud.timing.countdown, touch)
        };
        let step = |world: &mut World, time| {
            race_lifecycle::command(world, session, race, 2, &[time, 1., 1., 3., 3.]).unwrap();
        };
        let loaded = [(6., false), (-1., false), (14., false)];
        for time in [10_000., 11_000., 13_999.] {
            step(&mut world, time);
        }
        let (countdown, touch) = request(&mut world, 13_999, loaded, true, None);
        assert!(!countdown.visible && !touch.nitro_usable);
        assert_eq!(touch.nitro_slots, [true, false, false]);

        step(&mut world, 14_000.);
        let (countdown, touch) = request(&mut world, 14_000, loaded, true, None);
        assert!(countdown.visible && !touch.nitro_usable);
        assert_eq!(countdown.elapsed_seconds, 0.);
        assert!(touch.minimap_rect.is_some());

        for time in [15_000., 16_000., 16_999.] {
            step(&mut world, time);
        }
        let (countdown, _) = request(&mut world, 16_999, loaded, true, None);
        assert!(countdown.visible);
        assert_eq!(countdown.elapsed_seconds, 2.999);
        step(&mut world, 17_000.);
        let reordered = [(-1., false), (6., false), (14., false)];
        let (countdown, touch) = request(&mut world, 17_000, reordered, true, None);
        assert!(!countdown.visible && touch.nitro_usable);
        assert_eq!(countdown.scene_start(17_000., 3600.), Some(14_000.));
        assert_eq!(touch.nitro_slots, [false, true, false]);
        assert_eq!(
            serde_json::to_value(&touch).unwrap()["nitroSlots"],
            json!([false, true, false])
        );

        let disabled = [(-1., false), (6., true), (14., false)];
        assert_eq!(
            request(&mut world, 17_100, disabled, true, None).1.nitro_slots,
            [false; 3]
        );
        assert_eq!(
            request(&mut world, 17_200, reordered, true, None).1.nitro_slots,
            [false, true, false]
        );
        assert!(request(&mut world, 17_200, reordered, false, None)
            .1
            .minimap_rect
            .is_none());

        race_lifecycle::command(&mut world, session, race, 3, &[17_250.]).unwrap();
        assert!(!request(&mut world, 17_250, reordered, true, None).1.nitro_usable);
        let history = super::HistoricalFrame {
            time_ms: 17_020.,
            animation_time_ms: 17_300.,
        };
        let (countdown, preview) = request(&mut world, 17_300, loaded, true, Some(history));
        assert_eq!(preview.nitro_slots, [true, false, false]);
        assert!(!preview.nitro_usable && !countdown.visible);
        race_lifecycle::command(&mut world, session, race, 3, &[17_500.]).unwrap();
        assert!(request(&mut world, 17_250, reordered, true, None).1.nitro_usable);
    }

    #[test]
    fn historical_frame_keeps_driving_layers_and_hides_the_pause_menu() {
        use crate::race_lifecycle::{self, Sessions};
        use bevy::prelude::World;
        use serde_json::json;

        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        for time in [10000., 11000., 14000., 15000., 16000., 17000.] {
            race_lifecycle::command(&mut world, session, race, 2, &[time, 1., 1., 3., 3.]).unwrap();
        }
        race_lifecycle::command(&mut world, session, race, 3, &[22285.]).unwrap();

        let life = race_lifecycle::read(&world, session, race).unwrap();
        let settings = settings(super::Antialiasing::Fxaa);
        let capabilities = web_capabilities();
        let ordinary =
            NormalRaceFrame::from_lifecycle(life, 20219, 720, capabilities, settings, None).unwrap();
        assert_eq!(ordinary.stage, FrameStage::Paused);
        assert!(ordinary.hud.pause_menu_visible);

        let clocks = json!({"timeMs":20219,"animationTimeMs":24351});
        let historical: super::HistoricalFrame = serde_json::from_value(clocks).unwrap();
        let preview = NormalRaceFrame::from_lifecycle(
            life,
            22285,
            720,
            capabilities,
            settings,
            Some(historical.validate().unwrap()),
        )
        .unwrap();
        assert_eq!(preview.stage, FrameStage::Driving);
        assert_eq!(preview.hud.timing.elapsed_ms, 3219.);
        assert!(preview.hud.timing.paused);
        assert!(!preview.hud.pause_menu_visible);
        assert!(!preview.hud.pause_cancel_visible);
        assert_eq!(preview.hud_layers, ordinary.hud_layers);
        assert_eq!(preview.passes, ordinary.passes);
    }

    #[test]
    fn touch_controls_follow_the_resident_kart_through_go_and_input_holds() {
        use crate::race_lifecycle::{self, Sessions};
        use bevy::prelude::World;
        use openkart_simulation::app_runtime as core;

        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        crate::simulation::initialize(&mut world);
        world.init_resource::<Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
        core::in_world(&mut world, || {
            core::prepare();
            core::batch(&[1, 46, 51], &[1., 1., 1., 1., 0., 1., 2., 0., 0., 0., 0.]).unwrap();
            core::physics::with_phase(|phase| {
                let numbers = phase.values_mut();
                numbers[66] = 0.5; // The actual small-boost window timer.
                numbers[39] = 40.; // Secondary charge numerator.
                numbers[301] = 50.; // Secondary capacity.
                phase.flags_mut()[6] = 1;
                Ok(())
            })
            .unwrap();
        });
        let step = |world: &mut World, time| {
            race_lifecycle::command(world, session, race, 2, &[time, 1., 1., 3., 3.]).unwrap();
        };
        let gate = super::TouchControlGate {
            surface_ready: true,
            finish_menu: false,
            settings_open: false,
            rewinding: false,
        };
        let input = super::TouchControlInput {
            input_active: true,
            launched: false,
            start_pressed: false,
            small_boost_consumed: false,
        };
        let sample = |world: &mut World, time, input, gate, historical| {
            let frame = NormalRaceFrame::from_lifecycle(
                race_lifecycle::read(world, session, race).unwrap(),
                time,
                640,
                web_capabilities(),
                settings(super::Antialiasing::Off),
                historical,
            )
            .unwrap();
            frame
                .touch_hud(
                    world,
                    Some([true, false, false]),
                    &super::TouchRequest {
                        minimap: None,
                        controls: Some(input),
                        start_artwork: None,
                        editing: false,
                    },
                    gate,
                )
                .unwrap()
        };
        step(&mut world, 10_000.);
        step(&mut world, 11_000.);
        let preroll = sample(&mut world, 13_999, input, gate, None)
            .controls
            .unwrap();
        assert!(preroll.available && preroll.drive_available);
        assert!(!preroll.start.visible && !preroll.start.can_launch);
        step(&mut world, 14_000.);
        let launch = sample(&mut world, 14_000, input, gate, None)
            .controls
            .unwrap();
        assert!(launch.start.visible && launch.start.can_launch);
        assert_eq!(launch.start.animation_seconds, 0.);
        assert!(!launch.secondary.unwrap().usable);
        for time in [15_000., 16_000., 16_999.] {
            step(&mut world, time);
        }
        assert_eq!(
            sample(&mut world, 16_999, input, gate, None)
                .controls
                .unwrap()
                .start
                .animation_seconds,
            2.999
        );

        step(&mut world, 17_000.);
        let launched = super::TouchControlInput {
            launched: true,
            ..input
        };
        let go = sample(&mut world, 17_000, launched, gate, None);
        assert!(go.nitro_usable);
        let go = go.controls.unwrap();
        assert!(go.small_boost_usable);
        assert!(!go.start.visible && !go.start.can_launch);
        assert_eq!(go.start.animation_seconds, 3.);
        let secondary = go.secondary.unwrap();
        assert!(secondary.active && secondary.usable);
        assert_eq!(secondary.charge, 0.8);

        let pressed = super::TouchControlInput {
            start_pressed: true,
            small_boost_consumed: true,
            ..launched
        };
        let held = sample(&mut world, 17_020, pressed, gate, None)
            .controls
            .unwrap();
        assert!(held.start.visible && !held.start.can_launch);
        assert!(!held.small_boost_usable);
        assert_eq!(held.small_boost_ready, Some(true));
        let blurred = super::TouchControlInput {
            input_active: false,
            ..pressed
        };
        let no_focus = sample(&mut world, 17_020, blurred, gate, None);
        assert!(!no_focus.nitro_usable);
        assert!(!no_focus.controls.unwrap().drive_available);

        race_lifecycle::command(&mut world, session, race, 3, &[17_200.]).unwrap();
        let paused = sample(&mut world, 17_300, pressed, gate, None)
            .controls
            .unwrap();
        assert!(paused.available && paused.paused);
        assert!(!paused.drive_available && !paused.start.visible && !paused.small_boost_usable);
        assert!(!paused.secondary.unwrap().usable);

        let preview_gate = super::TouchControlGate {
            rewinding: true,
            ..gate
        };
        let history = super::HistoricalFrame {
            time_ms: 17_020.,
            animation_time_ms: 17_600.,
        };
        let preview = sample(&mut world, 17_300, pressed, preview_gate, Some(history));
        assert!(!preview.nitro_usable);
        let preview = preview.controls.unwrap();
        assert!(!preview.available && !preview.drive_available && !preview.start.visible);
        assert!(preview.small_boost_ready.is_none() && preview.secondary.is_none());
        race_lifecycle::command(&mut world, session, race, 3, &[17_500.]).unwrap();
        let canceled = sample(&mut world, 17_200, pressed, gate, None)
            .controls
            .unwrap();
        assert!(canceled.drive_available);
        assert!(!canceled.small_boost_usable); // Preview didn't clear the pending manual pulse.

        core::in_world(&mut world, || {
            core::physics::with_phase(|phase| {
                phase.values_mut()[66] = 0.;
                phase.values_mut()[301] = 0.;
                phase.flags_mut()[6] = 0;
                Ok(())
            })
        })
        .unwrap();
        let released = sample(&mut world, 17_220, launched, gate, None)
            .controls
            .unwrap();
        assert_eq!(released.small_boost_ready, Some(false));
        assert!(!released.small_boost_usable && released.secondary.is_none());
    }

    #[test]
    fn finish_bars_reveal_in_the_effective_clock_then_cover_the_results_world() {
        let mut capabilities = web_capabilities();
        let mut timing = super::HudTiming { time_ms: 10_000., ..Default::default() };
        let mut finish = super::FinishFrame {
            stage: super::FinishStage::Finish,
            finish_at_ms: Some(10_000.),
            ..Default::default()
        };
        let plan = |stage, caps, timing, finish| NormalRaceFrame::plan(
            stage, None, 900, caps, settings(super::Antialiasing::Off), timing, Some(finish),
        );
        capabilities.finish_bars = true;
        assert!(!plan(FrameStage::Finish, capabilities, timing, finish).passes.iter().any(|pass| matches!(pass, FinishBars { .. })));
        timing.time_ms += 188.;
        let reveal = plan(FrameStage::Finish, capabilities, timing, finish);
        assert!(reveal.passes.ends_with(&[FinishBars { height: 42 }, NativeUi { race_screen: false }, Present]));
        assert_eq!(reveal.hud_layers, [super::HudLayer::ClassicFinish]);
        timing.time_ms += 4000.;
        finish.stage = super::FinishStage::Results;
        let results = plan(FrameStage::Results, capabilities, timing, finish);
        assert!(results.passes.ends_with(&[FinishBars { height: 84 }, NativeUi { race_screen: false }, Present]));
        assert!(results.hud_layers.is_empty());
        capabilities.finish_bars = false;
        assert!(!plan(FrameStage::Results, capabilities, timing, finish).passes.iter().any(|pass| matches!(pass, FinishBars { .. })));
    }

    fn settings(method: super::Antialiasing) -> FrameSettings {
        FrameSettings {
            boost_blur: true,
            antialiasing: method,
            hud_screen_visible: true,
            ..Default::default()
        }
    }

    #[test]
    fn web_blur_precedes_the_trail_barrier_and_ui_follows_world_overlays() {
        let frame = NormalRaceFrame::plan(
            FrameStage::Driving,
            None,
            600,
            web_capabilities(),
            settings(super::Antialiasing::Fxaa),
            super::HudTiming::default(),
            None,
        );
        assert_eq!(
            frame.passes,
            [
                Clear,
                World {
                    depth_resolve: false
                },
                BoostBlur,
                RewindTrail,
                RewindFeedback,
                Antialiasing {
                    method: super::Antialiasing::Fxaa
                },
                Outlines,
                Hud {
                    instruments: true,
                    actions: ActionWindows::Visible
                },
                NativeUi { race_screen: true },
                Present,
            ]
        );
        let json = serde_json::to_value(&frame).unwrap();
        assert_eq!(json["passes"][1]["depthResolve"], false);
        assert_eq!(json["passes"][8]["raceScreen"], true);
    }

    #[test]
    fn warp_owns_hud_visibility_and_restores_it_after_the_letterbox() {
        let mut warp = Warp::default();
        warp.enter(None, 1000, None);
        let build = |warp: &Warp, time| {
            NormalRaceFrame::plan(
                FrameStage::Driving,
                Some(warp.view(time)),
                600,
                web_capabilities(),
                settings(super::Antialiasing::Off),
                super::HudTiming::default(),
                None,
            )
        };
        let held = build(&warp, 1500);
        assert_eq!(
            &held.passes[6..],
            &[
                Hud {
                    instruments: false,
                    actions: ActionWindows::WrongWayOnly
                },
                WarpBars { height: 56 },
                NativeUi { race_screen: false },
                Present,
            ]
        );
        warp.reset();
        let resumed = build(&warp, 5500);
        assert_eq!(
            &resumed.passes[6..],
            &[
                Hud {
                    instruments: true,
                    actions: ActionWindows::Visible
                },
                NativeUi { race_screen: true },
                Present,
            ]
        );
    }

    #[test]
    fn desktop_uses_distinct_aa_rows_and_unavailable_surface_encodes_nothing() {
        let desktop = FrameCapabilities {
            surface_ready: true,
            depth_resolve: true,
            fxaa: true,
            smaa: true,
            hud_depth: true,
            race_hud: true,
            ..Default::default()
        };
        for (method, opcode) in [
            (super::Antialiasing::Fxaa, 10),
            (super::Antialiasing::Smaa, 23),
        ] {
            let frame = NormalRaceFrame::plan(
                FrameStage::Paused,
                None,
                360,
                desktop,
                settings(method),
                super::HudTiming::default(),
                None,
            );
            assert_eq!(
                frame.passes,
                [
                    Clear,
                    World {
                        depth_resolve: true
                    },
                    Antialiasing { method },
                    ClearHudDepth,
                    Hud {
                        instruments: true,
                        actions: ActionWindows::Hidden
                    },
                    Present,
                ]
            );
            assert_eq!(
                frame.passes[2].port_row(7, 9, [640, 360]).unwrap()[..6],
                [opcode, 7, 0, 0, 640, 360]
            );
        }
        let unsupported = NormalRaceFrame::plan(
            FrameStage::Driving,
            None,
            360,
            web_capabilities(),
            settings(super::Antialiasing::Smaa),
            super::HudTiming::default(),
            None,
        );
        assert!(!unsupported
            .passes
            .iter()
            .any(|pass| matches!(pass, Antialiasing { .. })));
        let unavailable = NormalRaceFrame::plan(
            FrameStage::Results,
            None,
            360,
            FrameCapabilities::default(),
            settings(super::Antialiasing::Off),
            super::HudTiming::default(),
            None,
        );
        assert_eq!(unavailable.stage, FrameStage::Results);
        assert!(unavailable.passes.is_empty());
    }
}

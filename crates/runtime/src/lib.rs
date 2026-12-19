//! Thin native race host shared by desktop and headless runners over
//! `crates/renderer`'s real simulation, lifecycle, camera, world, and HUD.
mod assets;
pub mod controls;
mod desktop;
mod discovery;
pub mod host;
pub mod options;

pub use controls::{ControlBindings, ControlsConfig, KeyCode, ResolvedControls};
pub use discovery::{ActorPaint, AssetEntry, AssetKind, Catalog};
pub use host::race_equipment::{ExceedSelection, RaceEquipmentSelection};
pub use host::{
    action, AudioAssetPaths, AudioDirector, AudioEngine, AudioEvent, AudioFrame, AudioStatus,
    FrameObservation, InputEdge, NativeSession, RoadSoundConfig, TrackAudioMetadata, VideoSettings,
};
pub use options::{
    AntialiasingMode, AudioConfig, GhostMode, GhostStatus, RaceMode, Region, SpeedGrade,
    DEFAULT_BGM_VOLUME, DEFAULT_FX_VOLUME,
};

use openkart_renderer::HeadlessRaceHost;
use openkart_resources::{
    parameters::legacy_stock::P872Stock, parse_model, parse_track, AssetGraph,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const TICK_MS: u32 = 16;
const MAX_STOCK_BYTES: u64 = 4 * 1024 * 1024;
const P872_BASELINE_WARNING: &str = "P872 is using local BodyParam and the shared speed baseline; exact stock values may differ. Ghosts and best records are disabled. Supply matching authorized JSON with --p872-stock.";

pub struct Race {
    region: Region,
    directory: PathBuf,
    visuals: Option<VisualAssets>,
    ids: [String; 3],
    laps: u32,
    speed: SpeedGrade,
    mode: RaceMode,
    ghost_mode: GhostMode,
    ghost: GhostStatus,
    competition: host::ghost::CompetitionIdentity,
    previous_best_ms: Option<f64>,
    p872_stock: Option<serde_json::Map<String, serde_json::Value>>,
    p872_baseline: bool,
    ghost_playback: Option<host::ghost::GhostPlayback>,
    equipment: Option<host::race_equipment::ResolvedRaceEquipment>,
}

pub(crate) struct VisualAssets {
    pub(crate) directory: PathBuf,
    pub(crate) track: VisualAsset,
    pub(crate) kart: VisualAsset,
    pub(crate) character: VisualAsset,
    pub(crate) kart_paint: Option<ActorPaint>,
    pub(crate) character_paint: Option<ActorPaint>,
}

/// Options applied while loading a race session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaceOptions {
    pub laps: u32,
    pub speed: SpeedGrade,
    pub mode: RaceMode,
    pub ghost: GhostMode,
}

impl RaceOptions {
    pub fn new(laps: u32) -> Self {
        Self {
            laps,
            speed: SpeedGrade::Standard,
            mode: RaceMode::TimeAttack,
            ghost: GhostMode::Off,
        }
    }
}

/// Window, video post-processing, and input options for the native desktop loop.
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopOptions {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub antialiasing: AntialiasingMode,
    pub boost_blur: bool,
    pub adaptive_fov: bool,
    pub controls: ControlBindings,
    pub audio: AudioConfig,
}

impl DesktopOptions {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            fullscreen: false,
            antialiasing: AntialiasingMode::Off,
            boost_blur: false,
            adaptive_fov: false,
            controls: ControlBindings::default(),
            audio: AudioConfig::default(),
        }
    }
}

pub(crate) struct VisualAsset {
    pub(crate) graph: AssetGraph,
    pub(crate) path: String,
    pub(crate) len: usize,
    pub(crate) hash: String,
    pub(crate) absence_authoritative: bool,
}

impl VisualAsset {
    fn new(graph: AssetGraph, path: String, bytes: &[u8], absence_authoritative: bool) -> Self {
        Self {
            graph,
            path,
            len: bytes.len(),
            hash: format!("{:x}", Sha256::digest(bytes)),
            absence_authoritative,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Finished,
    TickLimit,
    Quit,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub outcome: Outcome,
    pub track: String,
    pub kart: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kart_item_id: Option<u16>,
    pub character: String,
    pub laps: u32,
    pub completed_laps: u32,
    pub section: u32,
    pub ticks: u32,
    pub elapsed_ms: u32,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub distance: f64,
    pub speed: String,
    pub mode: String,
    pub ghost: String,
    pub ghost_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physics_source: Option<&'static str>,
}

impl Race {
    pub fn set_rider_paint(&mut self, paint: ActorPaint) {
        if let Some(visuals) = &mut self.visuals {
            visuals.character_paint = Some(paint);
        }
    }
    pub fn load(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        laps: u32,
    ) -> Result<Self, String> {
        Self::load_with_options(directory, track, kart, character, RaceOptions::new(laps))
    }

    pub fn load_with_options(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
    ) -> Result<Self, String> {
        Self::load_with_region(directory, track, kart, character, options, Region::Auto)
    }

    pub fn load_with_region(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        region: Region,
    ) -> Result<Self, String> {
        Self::load_with_equipment(directory, track, kart, character, options, region, None)
    }

    pub fn load_with_equipment(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        region: Region,
        equipment: Option<RaceEquipmentSelection>,
    ) -> Result<Self, String> {
        Self::load_with_race_inputs(
            directory, track, kart, character, options, region, equipment, None,
        )
    }

    /// Loads optional, user-supplied P872 stock rows for this race.
    pub fn load_with_race_inputs(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        mut options: RaceOptions,
        region: Region,
        equipment: Option<RaceEquipmentSelection>,
        p872_stock_path: Option<&Path>,
    ) -> Result<Self, String> {
        ensure_supported_runtime_mode(options.mode)?;
        if equipment.is_some() && options.ghost != GhostMode::Off {
            return Err("an explicit race equipment build requires ghost mode off".into());
        }
        let explicit_playback = match &options.ghost {
            GhostMode::Path(path) => Some(host::ghost::GhostPlayback::from_file(path)?),
            _ => None,
        };
        let laps = options.laps;
        // The optional exact track model stem preserves the ordinary course default.
        let (track_id, variant) = track
            .split_once(':')
            .map_or((track, None), |(id, variant)| (id, Some(variant)));
        let kart_id = kart
            .strip_prefix("kart/")
            .or_else(|| kart.strip_prefix("kart_/"))
            .unwrap_or(kart);
        for id in [Some(track_id), variant, Some(kart_id), Some(character)]
            .into_iter()
            .flatten()
        {
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err(format!("invalid asset ID: {id:?}"));
            }
        }
        let mut client = assets::Client::open_with_region(directory, region)?;
        if kart_id != kart && !client.is_p2626() {
            return Err(format!("invalid asset ID: {kart:?}"));
        }
        if client.is_p2626() && (options.mode != RaceMode::TimeAttack || equipment.is_some()) {
            return Err("P2626 admits stock vehicles in ordinary time attack only".into());
        }
        if client.is_p2626() && !options.speed.p2626_time_attack() {
            return Err("P2626 time attack speed must be standard, s0, s1, s2 or s3".into());
        }
        let equipment = equipment
            .map(|selection| host::race_equipment::resolve(&mut client, kart, selection))
            .transpose()?;
        let mut layout = client.resource_version()?.to_owned();
        let selector = options.speed.speed_type();
        let p872_stock_speed = layout == "p872" && (1..=4).contains(&selector);
        if p872_stock_path.is_some() && !p872_stock_speed {
            return Err(
                "--p872-stock requires a P872 pack and beginner, l3, l2 or l1 speed".into(),
            );
        }
        let identity = if p872_stock_speed {
            if let Some(row) = &equipment {
                Some((row.item_id, row.internal_id.clone()))
            } else {
                host::bootstrap::kart_item_identity(&mut client, kart_id)?
            }
        } else {
            None
        };
        let mut external_p872_stock = None;
        if let Some(path) = p872_stock_path {
            let read = |error: String| format!("{}: {error}", path.display());
            let file = File::open(path).map_err(|error| read(error.to_string()))?;
            let mut bytes = Vec::new();
            file.take(MAX_STOCK_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| read(error.to_string()))?;
            if bytes.len() as u64 > MAX_STOCK_BYTES {
                return Err(read("P872 stock file exceeds 4 MiB".into()));
            }
            let table = P872Stock::parse(&bytes).map_err(read)?;
            external_p872_stock = identity
                .as_ref()
                .and_then(|(id, model)| table.fields_for(*id, model, selector));
            if external_p872_stock.is_some() {
                layout = format!(
                    "p872-stock-{}-{:x}",
                    client.region(),
                    Sha256::digest(&bytes)
                );
            }
        }
        let embedded_p872_stock = identity
            .as_ref()
            .map(|(id, model)| {
                openkart_resources::parameters::legacy_stock::p872_fields(*id, model, selector)
            })
            .transpose()?
            .flatten();
        let p872_stock = external_p872_stock.or(embedded_p872_stock);
        let p872_baseline = p872_stock_speed && p872_stock.is_none();
        if p872_baseline {
            if matches!(options.ghost, GhostMode::Path(_)) {
                return Err(P872_BASELINE_WARNING.into());
            }
            options.ghost = GhostMode::Off;
        }
        let competition = host::ghost::CompetitionIdentity::new(
            &layout,
            track,
            options.speed,
            options.laps,
            options.mode,
        );
        if let (GhostMode::Path(path), Some(playback)) = (&options.ghost, &explicit_playback) {
            competition.admit(path, playback, false)?;
        }
        let track_read = client.read_track(track)?;
        let track_asset =
            parse_track(&track_read.bytes).map_err(|err| format!("{}: {err}", track_read.path))?;
        let (kart_path, kart_bytes) = client.read_kart(kart)?;
        let kart_asset =
            parse_model(&kart_bytes, "model").map_err(|err| format!("{kart_path}: {err}"))?;
        let (character_path, character_bytes) = client.read_character(character)?;
        let character_asset = parse_model(&character_bytes, "model")
            .map_err(|err| format!("{character_path}: {err}"))?;
        let competition_best = if equipment.is_some() || p872_baseline {
            None
        } else {
            competition.load_best()?
        };
        let previous_best_ms = competition_best
            .as_ref()
            .map(|best| best.best_time_ms() as f64);
        let (ghost, ghost_playback) = match &options.ghost {
            GhostMode::Off => (
                GhostStatus {
                    mode: "off".into(),
                    status: if p872_baseline {
                        "disabled for P872 client baseline"
                    } else {
                        "off"
                    }
                    .into(),
                    track: None,
                    best_time_ms: None,
                    samples: None,
                },
                None,
            ),
            GhostMode::Best => {
                let playback = competition_best;
                let status = host::ghost::best_status(playback.as_ref());
                (status, playback)
            }
            GhostMode::Path(path) => {
                let playback = explicit_playback
                    .ok_or_else(|| format!("{}: ghost playback was not loaded", path.display()))?;
                let status =
                    host::ghost::status_for_playback(path.display().to_string(), &playback);
                (status, Some(playback))
            }
        };
        let paints = discovery::PaintTable::load(&mut client);
        Ok(Self {
            region,
            directory: directory.to_owned(),
            visuals: Some(VisualAssets {
                directory: directory.to_owned(),
                track: VisualAsset::new(
                    track_asset,
                    track_read.path,
                    &track_read.bytes,
                    track_read.absence_authoritative,
                ),
                kart: VisualAsset::new(kart_asset, kart_path, &kart_bytes, false),
                character: VisualAsset::new(
                    character_asset,
                    character_path,
                    &character_bytes,
                    false,
                ),
                kart_paint: paints.paint(AssetKind::Kart, kart_id),
                character_paint: paints.paint(AssetKind::Character, character),
            }),
            ids: [track, kart, character].map(str::to_owned),
            laps,
            speed: options.speed,
            mode: options.mode,
            ghost_mode: options.ghost,
            ghost,
            competition,
            previous_best_ms,
            p872_stock,
            p872_baseline,
            ghost_playback,
            equipment,
        })
    }

    pub fn physics_warning(&self) -> Option<&'static str> {
        self.p872_baseline.then_some(P872_BASELINE_WARNING)
    }

    /// Boot a pure-CPU `NativeSession<HeadlessRaceHost>` using the exact same
    /// shared bootstrap pipeline as the desktop renderer.
    pub fn into_headless_session(mut self) -> Result<NativeSession<HeadlessRaceHost>, String> {
        let visuals = self.visuals.take().ok_or("Missing race assets")?;
        let mut client = assets::Client::open_with_region(&visuals.directory, self.region)?;
        let track_root = visuals
            .track
            .path
            .rsplit_once('/')
            .map(|(root, _)| root)
            .unwrap_or("")
            .to_owned();
        let kart_root = visuals
            .kart
            .path
            .rsplit_once('/')
            .map(|(root, _)| root)
            .unwrap_or("")
            .to_owned();
        let mut host = HeadlessRaceHost::new();
        let boot = host::bootstrap::bootstrap_race(
            &mut host,
            &mut client,
            &visuals.track.graph,
            visuals.track.len,
            visuals.track.absence_authoritative,
            &visuals.kart.graph,
            &track_root,
            &kart_root,
            self.laps,
            self.speed,
            self.mode,
            true,
            self.previous_best_ms,
            self.p872_stock.as_ref(),
            self.equipment.as_ref(),
            None,
        )?;
        let mut session = NativeSession::new(
            host,
            boot.session,
            boot.race,
            self.laps,
            boot.spawn_position,
            boot.track_scene,
            boot.track_scene_nodes,
            boot.has_dynamic_track,
            boot.road_sounds,
        );
        session.begin()?;
        Ok(session)
    }

    pub fn run_headless(mut self, ticks: u32) -> Result<Summary, String> {
        let visuals = self.visuals.take().ok_or("Missing race assets")?;
        let mut client = assets::Client::open_with_region(&visuals.directory, self.region)?;
        let track_root = visuals
            .track
            .path
            .rsplit_once('/')
            .map(|(root, _)| root)
            .unwrap_or("")
            .to_owned();
        let kart_root = visuals
            .kart
            .path
            .rsplit_once('/')
            .map(|(root, _)| root)
            .unwrap_or("")
            .to_owned();
        let mut host = HeadlessRaceHost::new();
        let boot = host::bootstrap::bootstrap_race(
            &mut host,
            &mut client,
            &visuals.track.graph,
            visuals.track.len,
            visuals.track.absence_authoritative,
            &visuals.kart.graph,
            &track_root,
            &kart_root,
            self.laps,
            self.speed,
            self.mode,
            true,
            self.previous_best_ms,
            self.p872_stock.as_ref(),
            self.equipment.as_ref(),
            None,
        )?;
        let mut session = NativeSession::new(
            host,
            boot.session,
            boot.race,
            self.laps,
            boot.spawn_position,
            boot.track_scene,
            boot.track_scene_nodes,
            boot.has_dynamic_track,
            boot.road_sounds,
        );
        session.begin()?;
        let mut recorder = if self.ghost_mode == GhostMode::Best {
            Some(host::ghost::BestRecorder::new(
                self.competition.clone(),
                &self.ids[0],
            ))
        } else {
            None
        };

        let mut outcome = Outcome::TickLimit;
        let mut completed_ticks = 0u32;
        let mut throttle_down = false;
        let mut sim_ms = 0.0;
        for step in 0..ticks {
            let mut edges = Vec::new();
            if !throttle_down {
                throttle_down = true;
                edges.push(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
            }
            if self.mode == RaceMode::InfiniteBoost && step % 30 == 0 {
                edges.push(InputEdge {
                    action: action::BOOST,
                    down: true,
                });
                edges.push(InputEdge {
                    action: action::BOOST,
                    down: false,
                });
            }
            let obs = session.advance(sim_ms, &edges)?.clone();
            completed_ticks = step + 1;
            sim_ms += f64::from(TICK_MS);
            if let Some(recorder) = recorder.as_mut() {
                recorder.arm_before_start(&mut session, &obs)?;
            }
            if obs.finished {
                outcome = Outcome::Finished;
                break;
            }
        }
        if let Some(recorder) = recorder.as_mut() {
            if outcome == Outcome::Finished {
                if let Some(saved) = recorder.finish_and_save(&mut session)? {
                    self.ghost.status = "saved new best ghost".into();
                    self.ghost.track = Some(self.ids[0].clone());
                    self.ghost.best_time_ms = Some(saved.best_time_ms);
                    self.ghost.samples = Some(saved.samples);
                }
            } else {
                recorder.cancel(&mut session);
            }
        }
        let summary = self.summary_from_observation(outcome, &session.last, completed_ticks);
        session.end();
        Ok(summary)
    }

    pub fn run_desktop(self) -> Result<Summary, String> {
        self.run_desktop_with_window(1280, 720)
    }

    pub fn run_desktop_with_window(self, width: u32, height: u32) -> Result<Summary, String> {
        self.run_desktop_with_options(DesktopOptions::new(width, height), None)
    }

    pub fn run_desktop_with_capture(
        self,
        width: u32,
        height: u32,
        screenshot: Option<PathBuf>,
    ) -> Result<Summary, String> {
        self.run_desktop_with_options(DesktopOptions::new(width, height), screenshot)
    }

    pub fn run_desktop_with_options(
        self,
        options: DesktopOptions,
        screenshot: Option<PathBuf>,
    ) -> Result<Summary, String> {
        ensure_supported_runtime_antialiasing(options.antialiasing)?;
        if options.width == 0 || options.height == 0 {
            return Err("window width and height must be greater than zero".into());
        }
        if options.width > 4096 || options.height > 4096 {
            return Err("window width and height must not exceed 4096 pixels".into());
        }
        desktop::run(self, options, screenshot)
    }

    pub(crate) fn summary_from_observation(
        &self,
        outcome: Outcome,
        obs: &FrameObservation,
        ticks: u32,
    ) -> Summary {
        let completed_laps = if obs.finished {
            self.laps
        } else {
            obs.lap.saturating_sub(1).min(self.laps)
        };
        Summary {
            outcome,
            track: self.ids[0].clone(),
            kart: self.ids[1].clone(),
            kart_item_id: self.equipment.as_ref().map(|equipment| equipment.item_id),
            character: self.ids[2].clone(),
            laps: self.laps,
            ticks,
            completed_laps,
            section: obs.section,
            elapsed_ms: obs.elapsed_ms.max(0.0).round() as u32,
            position: obs.position,
            velocity: obs.velocity,
            distance: obs.continuous_distance,
            speed: self.speed.as_str().to_owned(),
            mode: self.mode.as_str().to_owned(),
            ghost: self.ghost.mode.clone(),
            ghost_status: self.ghost.status.clone(),
            physics_source: if self.p872_baseline {
                Some("p872_client_baseline")
            } else {
                self.p872_stock.as_ref().map(|_| "p872_local_stock")
            },
        }
    }
}

fn ensure_supported_runtime_mode(mode: RaceMode) -> Result<RaceMode, String> {
    mode.ensure_supported()
}

fn ensure_supported_runtime_antialiasing(_mode: AntialiasingMode) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_grade_baselines_increase_forward_accel_across_tiers() {
        let accel = |g: SpeedGrade| g.baseline_json()["forwardAccel"].as_f64().unwrap();
        assert!(accel(SpeedGrade::S0) < accel(SpeedGrade::S1));
        assert!(accel(SpeedGrade::S1) < accel(SpeedGrade::Standard));
        assert!(accel(SpeedGrade::Standard) < accel(SpeedGrade::S2));
        assert!(accel(SpeedGrade::S2) < accel(SpeedGrade::S3));
        assert!(accel(SpeedGrade::Rookie) < accel(SpeedGrade::L3));
        assert!(accel(SpeedGrade::L3) < accel(SpeedGrade::L2));
        assert!(accel(SpeedGrade::L2) < accel(SpeedGrade::L1));
    }

    #[test]
    fn desktop_options_defaults_preserve_video_settings() {
        let opts = DesktopOptions::new(1280, 720);
        assert_eq!(opts.antialiasing, AntialiasingMode::Off);
        assert!(!opts.boost_blur);
        assert!(!opts.adaptive_fov);
        assert_eq!(opts.audio, AudioConfig::default());
        assert!(opts.audio.bgm_enabled);
        assert!(opts.audio.fx_enabled);
    }

    #[test]
    fn runtime_accepts_smaa_and_ghost_modes_while_rejecting_unwired_multi_racer_modes() {
        assert!(ensure_supported_runtime_antialiasing(AntialiasingMode::Off).is_ok());
        assert!(ensure_supported_runtime_antialiasing(AntialiasingMode::Fxaa).is_ok());
        assert!(ensure_supported_runtime_antialiasing(AntialiasingMode::Smaa).is_ok());

        assert!(ensure_supported_runtime_mode(RaceMode::TimeAttack).is_ok());
        assert!(ensure_supported_runtime_mode(RaceMode::InfiniteBoost).is_ok());
        for mode in [
            RaceMode::SpeedSolo,
            RaceMode::SpeedTeam,
            RaceMode::ItemSolo,
            RaceMode::ItemTeam,
        ] {
            let err = ensure_supported_runtime_mode(mode).unwrap_err();
            assert!(err.contains(mode.as_str()), "{err}");
            assert!(err.contains("time-attack"), "{err}");
            assert!(err.contains("infinite-boost"), "{err}");
        }
    }
}

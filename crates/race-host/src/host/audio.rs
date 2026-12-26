//! Native desktop audio: pack-authored background music and race effects.
//!
//! Asset paths are resolved from the local pack the same way the reference
//! client resolves them: BGM from track metadata (`bgmTheme` / `theme` /
//! folder prefix / `texTheme`) under `sound_/bgm/<theme>`, and race cues from
//! `sound_/fx/etc`, `sound_/fx/kart`, and `sound_/fx/road`. Playback uses
//! `rodio` over the platform default device and degrades to an inert engine
//! when running headless or without an available output device.

use crate::assets::{parse_pack_document, table_attr as node_attr, Client};
use crate::options::AudioConfig;
use openkart_race_hud::finish::{FinishOutcome, ResultMusic, ResultMusicBank};
use rand::Rng;
use rodio::{
    buffer::SamplesBuffer, mixer::Mixer, DeviceSinkBuilder, MixerDeviceSink, Player, Source,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    panic::{catch_unwind, AssertUnwindSafe},
};

/// Ordered BGM theme vocabulary used when a track has no explicit `bgmTheme`.
pub const MUSIC_THEMES: &[&str] = &[
    "steam",
    "forest",
    "desert",
    "village",
    "ice",
    "tomb",
    "mine",
    "northeu",
    "factory",
    "pirate",
    "fairy",
    "moonhill",
    "gold",
    "china",
    "castle",
    "nymph",
    "mechanic",
    "xyy",
    "wkc",
    "brodi",
    "park",
    "beach",
    "transFormer",
    "jurassic",
    "world",
    "nemo",
    "sword",
    "god",
    "abyss",
    "camelot",
    "olympos",
    "korea",
    "mabi",
    "maple",
    "fengshen",
];

pub const COUNTDOWN_NUMBER_PATH: &str = "sound_/fx/etc/count_n.flac";
pub const COUNTDOWN_GO_PATH: &str = "sound_/fx/etc/count_go.flac";
pub const LAP_CUE_PATH: &str = "sound_/fx/etc/lab_count.flac";
pub const FINAL_LAP_CUE_PATH: &str = "sound_/fx/etc/final_lab.flac";
pub const FINISH_CUE_PATH: &str = "sound_/fx/etc/race_over.flac";
pub const FINISH_CUE_FALLBACK_PATH: &str = "sound_/fx/etc/ro_count.flac";
pub const MOTOR_SOUND_PATH: &str = "sound_/fx/kart/engine_common/motor.ogg";
pub const DRIFT_SOUND_PATH: &str = "sound_/fx/kart/drift.ogg";
pub const BOOST_SOUND_PATH: &str = "sound_/fx/kart/engine_common/boosterStart.ogg";
pub const SHOCK_SOUND_PATH: &str = "sound_/fx/kart/shock.ogg";
pub const COLLISION_SOUND_PATH: &str = "sound_/fx/kart/crash.ogg";
pub const RESET_SOUND_PATH: &str = "sound_/fx/etc/reset.flac";
pub const ROAD_CONFIG_PATH: &str = "sound_/fx/road/road.bml";

const MOTOR_MIX: f32 = 0.55;
const DRIFT_MIX: f32 = 0.45;
const ROAD_MIX: f32 = 0.65;
const BOOST_MIX: f32 = 0.9;
const COLLISION_MIX: f32 = 0.8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackAudioMetadata {
    pub folder: Option<String>,
    pub theme: Option<String>,
    pub tex_theme: Option<String>,
    pub bgm_theme: Option<String>,
}

impl TrackAudioMetadata {
    /// Read the authored audio fields for `track_id` (matched by ID or folder)
    /// from a decoded track-list document.
    pub fn from_track_list(root: &Value, track_id: &str) -> Self {
        let needle = track_id.trim();
        if needle.is_empty() {
            return Self::default();
        }
        for node in root["children"].as_array().into_iter().flatten() {
            if node["name"].as_str() != Some("track") {
                continue;
            }
            let attr = |key: &str| {
                node_attr(node, key)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            };
            let id = attr("id");
            let folder = attr("folder");
            if [id.as_deref(), folder.as_deref()]
                .into_iter()
                .flatten()
                .any(|value| value.eq_ignore_ascii_case(needle))
            {
                return Self {
                    folder,
                    theme: attr("theme"),
                    tex_theme: attr("texTheme"),
                    bgm_theme: attr("bgmTheme"),
                };
            }
        }
        Self::default()
    }
}

/// A resolved background-music theme and pack path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBgm {
    pub theme: String,
    pub path: String,
}

/// Resolved pack paths for every authored audio category used by a race.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioAssetPaths {
    pub bgm: Option<String>,
    pub bgm_candidates: Vec<String>,
    pub countdown: Option<String>,
    pub go: Option<String>,
    pub lap: Option<String>,
    pub final_lap: Option<String>,
    pub finish: Option<String>,
    pub finish_count: Option<String>,
    pub motor: Option<String>,
    pub drift: Option<String>,
    pub boost: Option<String>,
    pub collision: Option<String>,
    pub shock: Option<String>,
    pub reset: Option<String>,
    pub road_config: Option<String>,
    pub road_sounds: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoadSoundConfig {
    pub name: String,
    pub filename: String,
    pub spacing: bool,
    pub spacing_len: f64,
    pub volume0: f64,
    pub volume100: f64,
}

pub use super::audio_frame::AudioFrame;
/// Discrete one-shot sound cues derived from state transitions.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioEvent {
    CountdownBeep,
    CountdownGo,
    Lap,
    FinalLap,
    Finish,
    RoomCrossing { first: bool },
    FinishCount,
    DriftStart,
    DriftStop,
    ResultMusic(FinishOutcome),
    WrongWay(bool),
    Landing { strength: f64 },
    Collision { strength: f64, time_ms: u32 },
    SteeringCollision { gain: f64 },
    Retry,
    Reset,
}

/// Pure transition planner shared by the desktop engine and unit tests.
#[derive(Debug, Clone, Default)]
pub struct AudioDirector {
    race_generation: Option<u32>,
    prev_countdown_step: u32,
    prev_lap: u32,
    prev_finished: bool,
    result_played: bool,
    last_finish_count: Option<u32>,
    prev_drifting: bool,
    wrong_way_since: Option<f64>,
    go_played: bool,
}

impl AudioDirector {
    /// Emit a single reset cue while keeping race-level progress tracking.
    pub fn force_reset(&mut self) -> Vec<AudioEvent> {
        self.prev_drifting = false;
        self.wrong_way_since = None;
        vec![AudioEvent::Reset]
    }

    pub fn frame(&mut self, frame: &AudioFrame) -> Vec<AudioEvent> {
        let mut events = Vec::new();
        if self
            .race_generation
            .is_some_and(|generation| generation != frame.race_generation)
        {
            *self = Self::default();
            events.push(AudioEvent::Retry);
        }
        self.race_generation = Some(frame.race_generation);
        let retrying = events
            .iter()
            .any(|event| matches!(event, AudioEvent::Retry));
        if frame.reset && !retrying {
            events.extend(self.force_reset());
        }
        if frame.wrong_way_since != self.wrong_way_since {
            events.push(AudioEvent::WrongWay(frame.wrong_way_since.is_some()));
            self.wrong_way_since = frame.wrong_way_since;
        }
        // The lifecycle uses step 1 for preparation and steps 2–4 for 3/2/1.
        // Step 4 is retained when the race is released into phase 2.
        if frame.phase == 1
            && (2..=4).contains(&frame.countdown_step)
            && frame.countdown_step > self.prev_countdown_step
        {
            events.push(AudioEvent::CountdownBeep);
        }
        if frame.phase == 2 && frame.countdown_step == 4 && !self.go_played {
            events.push(AudioEvent::CountdownGo);
            self.go_played = true;
        }
        if !frame.finished && !frame.paused && frame.phase == 2 {
            if let Some(second) = frame.finish_count_second {
                // Late joins and dropped updates play only the current beat.
                if self.last_finish_count.is_none_or(|last| second > last) {
                    events.push(AudioEvent::FinishCount);
                    self.last_finish_count = Some(second);
                }
            }
        }
        if frame.finished && !self.prev_finished && !frame.retired {
            events.push(
                frame
                    .room_first_crossing
                    .map_or(AudioEvent::Finish, |first| AudioEvent::RoomCrossing {
                        first,
                    }),
            );
        }
        // Teams may settle several seconds after this car crossed the line.
        if frame.finished && !self.result_played {
            if let Some(outcome) = frame.finish_outcome {
                self.result_played = true;
                events.push(AudioEvent::ResultMusic(outcome));
            }
        }
        if frame.lap > self.prev_lap && frame.lap > 1 && !frame.finished {
            if frame.total_laps > 0 && frame.lap >= frame.total_laps {
                events.push(AudioEvent::FinalLap);
            } else {
                events.push(AudioEvent::Lap);
            }
        }
        if !frame.reset && frame.phase < 4 {
            if frame.drifting != self.prev_drifting {
                events.push(if frame.drifting {
                    AudioEvent::DriftStart
                } else {
                    AudioEvent::DriftStop
                });
            }
            if let Some(strength) = frame.landing_strength {
                events.push(AudioEvent::Landing { strength });
            }
            if frame.collision > 0.0 {
                events.push(AudioEvent::Collision {
                    strength: frame.collision,
                    time_ms: frame.time_ms,
                });
            }
            if frame.steering_collision > 0.0 {
                events.push(AudioEvent::SteeringCollision {
                    gain: frame.steering_collision,
                });
            }
        }
        self.prev_countdown_step = frame.countdown_step;
        self.prev_lap = frame.lap;
        self.prev_finished = frame.finished;
        self.prev_drifting = frame.drifting && !frame.reset && frame.phase < 4;
        events
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioStatus {
    Active,
    Disabled,
    Headless,
    Stopped,
    Unavailable(String),
    Degraded {
        assets: Vec<String>,
        device: Option<String>,
    },
}

/// Native audio engine with graceful degradation on every failure path.
pub struct AudioEngine {
    config: AudioConfig,
    director: AudioDirector,
    output: Option<AudioOutput>,
    status: AudioStatus,
    missing_optional: Vec<String>,
    course: Option<course::CoursePlayback>,
}

impl AudioEngine {
    pub fn headless(config: AudioConfig) -> Self {
        Self {
            config,
            director: AudioDirector::default(),
            output: None,
            status: AudioStatus::Headless,
            missing_optional: Vec::new(),
            course: None,
        }
    }

    pub(crate) fn open(bank: Option<AudioBank>, track_id: &str, config: AudioConfig) -> Self {
        match bank {
            Some(bank) => Self::from_bank(bank, track_id, config, open_output),
            None => Self::headless(config),
        }
    }

    fn from_bank(
        mut bank: AudioBank,
        track_id: &str,
        config: AudioConfig,
        open: impl FnOnce(AudioBank) -> Result<AudioOutput, String>,
    ) -> Self {
        bank.validate_minimum(&config, track_id);
        Self::from_prepared_bank(bank, config, open)
    }

    pub(crate) fn open_replay(bank: AudioBank) -> Self {
        Self::from_prepared_bank(bank, AudioConfig::default(), open_output)
    }

    pub(crate) fn reset_replay(&mut self) {
        self.director = AudioDirector::default();
        if let Some(output) = &mut self.output {
            output.set_paused(true);
            output.stop_race_loops();
        }
    }

    fn from_prepared_bank(
        mut bank: AudioBank,
        config: AudioConfig,
        open: impl FnOnce(AudioBank) -> Result<AudioOutput, String>,
    ) -> Self {
        let issues = std::mem::take(&mut bank.issues);
        let missing_optional = std::mem::take(&mut bank.missing_optional);
        let (output, device_error) = if bank.has_audio() {
            match open(bank) {
                Ok(mut output) => {
                    output.apply_config(&config);
                    (Some(output), None)
                }
                Err(err) => (None, Some(err)),
            }
        } else {
            (None, None)
        };
        let status = match (issues.is_empty(), device_error) {
            (true, None) => AudioStatus::Active,
            (true, Some(err)) => AudioStatus::Unavailable(err),
            (false, device) => AudioStatus::Degraded {
                assets: issues,
                device,
            },
        };
        Self {
            config,
            director: AudioDirector::default(),
            output,
            status,
            missing_optional,
            course: None,
        }
    }

    pub(crate) fn load_pet_cues(&mut self, client: &mut Client<'_>, folder: &str) {
        let Some(output) = &mut self.output else {
            return;
        };
        let prefix = format!("sound_/pet/{folder}/");
        let entries = match client.entries_with_prefix(&prefix) {
            Ok(entries) => entries,
            Err(err) => {
                self.missing_optional.push(format!("{prefix}: {err}"));
                return;
            }
        };
        // Archive checksum of the UTF-8 filename stem used by the jump action.
        const JUMP_STEM: u32 = 1_512_115_003;
        let path = entries.iter().find(|path| {
            path.rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".ogg"))
                .is_some_and(|stem| openkart_archive::checksum(stem.as_bytes(), 0) == JUMP_STEM)
        });
        if let Some(clip) =
            path.and_then(|path| load_clip(client, path, &mut self.missing_optional))
        {
            output.bank.clips.insert(ClipKind::PetJump, clip);
        }
    }

    pub(crate) fn play_pet_cues(&mut self, cues: &[u32]) {
        if let Some(output) = &mut self.output {
            output.play_pet_cues(cues, self.config.fx_gain());
        }
    }

    pub(crate) fn load_observed_motors<'a>(
        &mut self,
        client: &mut Client<'_>,
        peer_engines: impl IntoIterator<Item = &'a str>,
    ) {
        let Some(output) = &mut self.output else {
            return;
        };
        let entries = match client.entries_with_prefix("sound_/fx/kart") {
            Ok(entries) => entries,
            Err(error) => {
                output
                    .bank
                    .issues
                    .push(format!("Observed motor sounds: {error}"));
                return;
            }
        };
        let mut clips = BTreeMap::new();
        for (index, engine) in peer_engines.into_iter().enumerate() {
            let Some(path) = find_engine_motor(&entries, engine) else {
                continue;
            };
            let clip = clips
                .entry(path)
                .or_insert_with_key(|path| load_clip(client, path, &mut output.bank.issues));
            if let Some(clip) = clip {
                output.observed_motors.insert(index + 1, clip.clone());
            }
        }
    }

    pub(crate) fn load_story_cues(
        &mut self,
        client: &mut Client<'_>,
        mission: &crate::story::Mission,
    ) {
        if let Some(output) = &mut self.output {
            if client.is_p3563() && mission.report.kind == "AiKart" {
                // The scenario requests the named cue even in a numbered bank.
                if let ResultMusic::Exact { path } = FinishOutcome::MissedTarget
                    .cue(ResultMusicBank::Classic)
                    .music
                {
                    if let Some(clip) = load_clip(client, path, &mut self.missing_optional) {
                        output.bank.clips.insert(ClipKind::Lose, clip);
                    }
                }
            }
            if mission.checkpoint.is_some() {
                if let Some(clip) = load_clip(
                    client,
                    "sound_/fx/etc/mission_count.ogg",
                    &mut self.missing_optional,
                ) {
                    output
                        .bank
                        .map_clips
                        .insert(crate::story::CHECKPOINT_CUE, clip);
                }
            }
        }
        if let Some(items) = &mission.items {
            self.load_item_cues(client, &items.bank.media);
        }
    }

    pub(crate) fn load_item_cues(
        &mut self,
        client: &mut Client<'_>,
        items: &crate::item_media::ItemMedia,
    ) {
        if let Some(output) = &mut self.output {
            // Shared entries (notably flight/warning and full/reduced
            // impacts) retain separate cue IDs but only decode once.
            let mut decoded = BTreeMap::new();
            for (i, path) in items.sounds.values().enumerate() {
                let clip = decoded
                    .entry(path)
                    .or_insert_with(|| load_clip(client, path, &mut self.missing_optional));
                if let Some(clip) = clip {
                    if path.eq_ignore_ascii_case("sound_/fx/item/magnet/using.ogg") {
                        output.bank.clips.insert(ClipKind::Magnet, clip.clone());
                    } else {
                        output
                            .bank
                            .map_clips
                            .insert((u32::MAX, i as u32), clip.clone());
                    }
                }
            }
        }
    }
    pub(crate) fn load_map_item_cues(
        &mut self,
        client: &mut Client<'_>,
        items: &[super::map_items::MapItemPresentation],
    ) {
        let Some(output) = &mut self.output else {
            return;
        };
        let mut decoded = BTreeMap::new();
        for (index, item) in items.iter().enumerate() {
            for (phase, path) in item
                .phase_sounds
                .iter()
                .map(|(&phase, path)| (phase, path))
                .chain(item.fired_sound.iter().map(|path| (0, path)))
            {
                let clip = decoded
                    .entry(path)
                    .or_insert_with(|| load_clip(client, path, &mut self.missing_optional));
                if let Some(clip) = clip {
                    output
                        .bank
                        .map_clips
                        .insert((index as u32, phase), clip.clone());
                }
            }
        }
    }

    pub(crate) fn play_map_item_cues(&mut self, phase: u32, cues: &[(u32, u32)]) {
        if phase >= 4 || self.config.fx_gain() == 0. {
            return;
        }
        if let Some(output) = &mut self.output {
            for id in cues {
                if let Some(clip) = output.bank.map_clips.get(id) {
                    output
                        .one_shots
                        .push(new_clip_player(&output.mixer, clip, 1.));
                }
            }
        }
    }

    pub fn status(&self) -> &AudioStatus {
        &self.status
    }

    pub fn missing_optional_assets(&self) -> &[String] {
        &self.missing_optional
    }

    pub fn config(&self) -> &AudioConfig {
        &self.config
    }

    pub(crate) fn set_config(&mut self, config: AudioConfig) {
        self.config = config;
        if let Some(output) = &mut self.output {
            output.apply_config(&self.config);
        }
    }

    /// True only when a real output device is open and ready.
    pub fn has_output(&self) -> bool {
        self.output.is_some()
    }

    pub fn result_music_complete(&self) -> bool {
        self.output
            .as_ref()
            .filter(|output| output.playing_result_music)
            .and_then(|output| output.bgm.as_ref())
            .is_none_or(Player::empty)
    }

    pub fn update(&mut self, frame: &AudioFrame) {
        if self.output.is_none() {
            return;
        }
        let Some(output) = self.output.as_mut() else {
            return;
        };
        if frame.paused {
            output.set_paused(true);
            return;
        }
        output.set_paused(false);
        if frame.phase >= 4 {
            output.stop_race_loops();
        } else {
            output.update_frame(frame, &self.config);
        }
        for event in self.director.frame(frame) {
            output.play_event(&event, &self.config);
        }
        // A retry can discover a corrupt track after the initial bank validation.
        if !output.bank.issues.is_empty() {
            let mut issues = std::mem::take(&mut output.bank.issues);
            eprintln!("audio degraded: {}", issues.join("; "));
            if let AudioStatus::Degraded { assets, .. } = &mut self.status {
                assets.append(&mut issues);
            } else {
                self.status = AudioStatus::Degraded {
                    assets: issues,
                    device: None,
                };
            }
        }
        if !frame.reset && frame.phase < 4 {
            output.update_propulsion(frame, 1.0);
            output.states.update(frame, &output.mixer, &output.bank);
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if paused {
            if let Some(course) = &mut self.course {
                course.stop_sources();
            }
        }
        if let Some(output) = self.output.as_mut() {
            output.set_paused(paused);
        }
    }

    pub fn reset(&mut self) {
        if self.output.is_none() {
            return;
        }
        let events = self.director.force_reset();
        if let Some(output) = self.output.as_mut() {
            output.set_paused(false);
            for event in events {
                output.play_event(&event, &self.config);
            }
        }
    }

    pub fn stop(&mut self) {
        self.course = None;
        if let Some(mut output) = self.output.take() {
            output.stop();
        }
        if self.status != AudioStatus::Headless && self.status != AudioStatus::Disabled {
            self.status = AudioStatus::Stopped;
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ClipKind {
    Draft,
    SlipStream,
    Transforming,
    Pressed,
    Magnet,
    PetJump,
    Countdown,
    Go,
    Lap,
    FinalLap,
    Finish,
    RoomWinner,
    RoomFinish,
    FinishCount,
    Motor,
    Drift,
    Boost(u32),
    DualReady,
    DualBoost,
    Charger,
    Exceed,
    WrongWay,
    Win,
    Lose,
    Collision,
    Shock,
    Reset,
}

// The desktop releases the pack archives after loading. Keep compressed bytes
// until this track wins a draw, then replace them with the reusable PCM.
enum BgmTrack {
    Encoded(Vec<u8>),
    Ready(SamplesBuffer),
}

#[derive(Default)]
pub(crate) struct AudioBank {
    bgm: Vec<(String, BgmTrack)>,
    selected_bgm: Option<usize>,
    clips: BTreeMap<ClipKind, SamplesBuffer>,
    road_configs: Vec<RoadSoundConfig>,
    road_clips: BTreeMap<String, SamplesBuffer>,
    map_clips: BTreeMap<(u32, u32), SamplesBuffer>,
    issues: Vec<String>,
    missing_optional: Vec<String>,
}

// Only owned data crosses the thread boundary. The scene keeps exclusive
// access to Client and the output device is opened after a successful load.
#[derive(Default)]
pub(crate) struct EncodedBank {
    bank: AudioBank,
    clips: Vec<(ClipKind, String, Vec<u8>)>,
    roads: Vec<(String, String, Vec<u8>)>,
}

impl EncodedBank {
    pub(crate) fn read(client: &mut Client<'_>, track_id: &str, engine: &str, grade: u16) -> Self {
        let mut bank = AudioBank::default();
        let booster_delivery = !["castle_I01", "nymph_I01", "nymph_I02"].contains(&track_id);
        let metadata = load_track_metadata(client, track_id, &mut bank.issues);
        let mut entries = Vec::new();
        for prefix in [
            "sound_/bgm",
            "sound_/fx/kart",
            "sound_/fx/etc",
            "sound_/fx/road",
        ] {
            match client.entries_with_prefix(prefix) {
                Ok(found) => entries.extend(found),
                Err(err) => bank
                    .issues
                    .push(format!("{prefix}: enumerate audio: {err}")),
            }
        }
        let mut paths = resolve_audio_paths(&entries, track_id, &metadata);
        paths.motor = find_engine_motor(&entries, engine);
        if let Some(path) = paths.road_config.as_deref() {
            if let Some(bytes) = read_audio(client, path, &mut bank.issues) {
                match parse_road_sound_config(&bytes) {
                    Ok(configs) => bank.road_configs = configs,
                    Err(err) => bank.issues.push(format!("{path}: {err}")),
                }
            }
        }
        if paths.road_config.is_none() {
            bank.missing_optional.push(ROAD_CONFIG_PATH.into());
        }
        for (path, fallback) in [
            (&paths.lap, LAP_CUE_PATH),
            (&paths.final_lap, FINAL_LAP_CUE_PATH),
            (&paths.drift, DRIFT_SOUND_PATH),
            (&paths.boost, BOOST_SOUND_PATH),
            (&paths.collision, COLLISION_SOUND_PATH),
            (&paths.shock, SHOCK_SOUND_PATH),
            (&paths.reset, RESET_SOUND_PATH),
        ] {
            if path.is_none() {
                bank.missing_optional.push(fallback.into());
            }
        }
        paths.road_sounds = resolve_road_sound_paths(&entries, &bank.road_configs);
        for path in paths.bgm_candidates {
            if let Some(bytes) = read_audio(client, &path, &mut bank.issues) {
                bank.bgm.push((path, BgmTrack::Encoded(bytes)));
            }
        }
        let modern = client.modern_layout().unwrap_or_else(|err| {
            bank.issues.push(format!("result music layout: {err}"));
            false
        });
        let mut clips = Vec::new();
        let original_room = client.is_p3563();
        let mut queue = |kind, path: Option<&str>| {
            if let Some(path) = path {
                if let Some(bytes) = read_audio(client, path, &mut bank.issues) {
                    clips.push((kind, path.to_owned(), bytes));
                }
            }
        };
        for (kind, path) in [
            (ClipKind::Countdown, paths.countdown.as_deref()),
            (ClipKind::Go, paths.go.as_deref()),
            (ClipKind::Lap, paths.lap.as_deref()),
            (ClipKind::FinalLap, paths.final_lap.as_deref()),
            (ClipKind::Finish, paths.finish.as_deref()),
            (ClipKind::FinishCount, paths.finish_count.as_deref()),
            (ClipKind::Motor, paths.motor.as_deref()),
            (ClipKind::Drift, paths.drift.as_deref()),
            (
                ClipKind::WrongWay,
                find_fixed(
                    &entries,
                    &["sound_/fx/etc/wrongway.flac", "sound_/fx/etc/wrongway.ogg"],
                )
                .as_deref(),
            ),
            (ClipKind::Collision, paths.collision.as_deref()),
            (ClipKind::Shock, paths.shock.as_deref()),
            (ClipKind::Reset, paths.reset.as_deref()),
        ] {
            queue(kind, path);
        }
        if original_room {
            queue(ClipKind::RoomWinner, Some("sound_/bgm/main/game_win.ogg"));
            queue(ClipKind::RoomFinish, Some("sound_/bgm/main/game_end.ogg"));
        }
        for (kind, path) in state_audio_paths(&entries, engine) {
            queue(kind, path.as_deref());
        }
        for (kind, _, path) in vehicle_audio_paths(
            &entries,
            engine,
            grade,
            booster_delivery,
            paths.boost.as_deref(),
        ) {
            queue(kind, path.as_deref());
        }
        for (outcome, kind) in [
            (FinishOutcome::BeatTarget, ClipKind::Win),
            (FinishOutcome::MissedTarget, ClipKind::Lose),
        ] {
            if let Some(path) = result_music_path(&entries, modern, outcome, &mut bank.issues) {
                if let Some(bytes) = read_audio(client, &path, &mut bank.issues) {
                    clips.push((kind, path, bytes));
                }
            }
        }
        let mut roads = Vec::new();
        for config in &bank.road_configs {
            if let Some(path) = paths.road_sounds.get(&config.name) {
                if let Some(bytes) = read_audio(client, path, &mut bank.issues) {
                    roads.push((config.name.clone(), path.clone(), bytes));
                }
            } else {
                bank.missing_optional
                    .push(format!("sound_/fx/road/{}", config.filename));
            }
        }
        Self { bank, clips, roads }
    }

    fn decode(self) -> AudioBank {
        let mut bank = self.bank;
        bank.shuffle_bgm();
        for (kind, path, bytes) in self.clips {
            if let Some(clip) = decode_bank_clip(&path, bytes, &mut bank.issues) {
                bank.clips.insert(kind, clip);
            }
        }
        for (name, path, bytes) in self.roads {
            if let Some(clip) = decode_bank_clip(&path, bytes, &mut bank.issues) {
                bank.road_clips.insert(name, clip);
            }
        }
        bank
    }

    pub(crate) fn decode_during<T>(
        encoded: Option<Self>,
        build: impl FnOnce() -> Result<T, String>,
    ) -> Result<(T, Option<AudioBank>), String> {
        let Some(encoded) = encoded else {
            return build().map(|scene| (scene, None));
        };
        // One scoped worker per candidate. Even a failed scene build joins it
        // before the renderer is returned for cancellation or another entry.
        std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("race-audio".into())
                .spawn_scoped(scope, move || encoded.decode())
                .map_err(|err| format!("start audio decoder: {err}"))?;
            let scene = build();
            let bank = worker
                .join()
                .map_err(|_| "audio decoder panicked".to_owned());
            Ok((scene?, Some(bank?)))
        })
    }
}

impl AudioBank {
    pub(crate) fn replay_vehicle(client: &mut Client<'_>, engine: &str, grade: u16) -> Self {
        let mut bank = Self::default();
        let entries = match client.entries_with_prefix("sound_/fx/kart") {
            Ok(entries) => entries,
            Err(err) => {
                bank.issues
                    .push(format!("enumerate replay vehicle audio: {err}"));
                return bank;
            }
        };
        let common_boost = find_fixed(
            &entries,
            &[BOOST_SOUND_PATH, "sound_/fx/kart/engine_common/booster.ogg"],
        );
        let paths = [
            (ClipKind::Motor, find_engine_motor(&entries, engine)),
            (ClipKind::Drift, find_fixed(&entries, &[DRIFT_SOUND_PATH])),
        ]
        .into_iter()
        .chain(
            vehicle_audio_paths(&entries, engine, grade, false, common_boost.as_deref())
                .filter(|(kind, _, _)| !matches!(kind, ClipKind::DualReady | ClipKind::Charger))
                .map(|(kind, _, path)| (kind, path)),
        );
        for (kind, path) in paths {
            if let Some(clip) = path.and_then(|path| load_clip(client, &path, &mut bank.issues)) {
                bank.clips.insert(kind, clip);
            }
        }
        bank
    }

    pub(crate) fn replay_engine_pcm(pcm: &openkart_content::Pcm) -> Self {
        let mut bank = Self::default();
        if let (Ok(channels), Ok(rate)) = (u16::from(pcm.channels).try_into(), pcm.rate.try_into())
        {
            let samples = pcm
                .samples
                .iter()
                .map(|v| f32::from(*v) / 32768.)
                .collect::<Vec<_>>();
            bank.clips
                .insert(ClipKind::Motor, SamplesBuffer::new(channels, rate, samples));
        }
        bank
    }

    fn shuffle_bgm(&mut self) {
        self.select_bgm(|count| rand::rng().random_range(0..count));
    }

    fn select_bgm(&mut self, mut draw: impl FnMut(usize) -> usize) {
        self.selected_bgm = None;
        while !self.bgm.is_empty() {
            let index = draw(self.bgm.len());
            let (path, track) = &mut self.bgm[index];
            if let BgmTrack::Encoded(bytes) = track {
                let Some(clip) = decode_bank_clip(path, std::mem::take(bytes), &mut self.issues)
                else {
                    // Redraw from the remaining pool and never retry a broken asset.
                    self.bgm.swap_remove(index);
                    continue;
                };
                *track = BgmTrack::Ready(clip);
            }
            self.selected_bgm = Some(index);
            break;
        }
    }

    fn current_bgm(&self) -> Option<&SamplesBuffer> {
        match &self.bgm[self.selected_bgm?].1 {
            BgmTrack::Ready(clip) => Some(clip),
            BgmTrack::Encoded(_) => None,
        }
    }

    fn validate_minimum(&mut self, config: &AudioConfig, track: &str) {
        if config.bgm_gain() > 0.0 && self.bgm.is_empty() {
            self.issues
                .push(format!("sound_/bgm: no playable music for {track}"));
        }
        if config.fx_gain() > 0.0 {
            for (kind, path) in [
                (ClipKind::Countdown, COUNTDOWN_NUMBER_PATH),
                (ClipKind::Go, COUNTDOWN_GO_PATH),
                (ClipKind::Finish, FINISH_CUE_PATH),
                (ClipKind::Motor, MOTOR_SOUND_PATH),
            ] {
                if self.clip(kind).is_none() {
                    self.issues
                        .push(format!("{path}: required race cue or loop unavailable"));
                }
            }
        }
    }

    fn has_audio(&self) -> bool {
        !(self.bgm.is_empty() && self.clips.is_empty() && self.road_clips.is_empty())
    }

    fn clip(&self, kind: ClipKind) -> Option<&SamplesBuffer> {
        self.clips.get(&kind)
    }

    fn road_config(&self, name: &str) -> Option<&RoadSoundConfig> {
        self.road_configs.iter().find(|config| config.name == name)
    }
}

fn read_audio(client: &mut Client<'_>, path: &str, issues: &mut Vec<String>) -> Option<Vec<u8>> {
    match client.find(path) {
        Ok(Some(bytes)) => Some(bytes),
        Ok(None) => {
            issues.push(format!("{path}: listed audio asset is missing"));
            None
        }
        Err(err) => {
            issues.push(format!("{path}: read audio: {err}"));
            None
        }
    }
}

mod course;
mod decode;
use decode::decode_clip;

#[cfg(test)]
pub(super) fn equipment_motor(
    client: &mut Client<'_>,
    entries: &[String],
    engine: &str,
) -> Option<String> {
    let path = find_engine_motor(entries, engine)?;
    load_clip(client, &path, &mut Vec::new())?;
    Some(path)
}

fn load_clip(
    client: &mut Client<'_>,
    path: &str,
    issues: &mut Vec<String>,
) -> Option<SamplesBuffer> {
    let bytes = read_audio(client, path, issues)?;
    decode_bank_clip(path, bytes, issues)
}

fn decode_bank_clip(path: &str, bytes: Vec<u8>, issues: &mut Vec<String>) -> Option<SamplesBuffer> {
    match decode_clip(path, bytes) {
        Ok(clip) => Some(clip),
        Err(err) => {
            issues.push(err);
            None
        }
    }
}

#[derive(Default)]
struct StateVoices {
    focus: usize,
    draft_active: bool,
    vehicle: BTreeMap<ClipKind, Player>,
    magnets: BTreeMap<(usize, u64, usize), Player>,
}

impl StateVoices {
    fn stop(&mut self) {
        self.draft_active = false;
        self.stop_voices();
    }

    fn stop_voices(&mut self) {
        for voice in self.vehicle.values().chain(self.magnets.values()) {
            voice.stop();
        }
        self.vehicle.clear();
        self.magnets.clear();
    }

    fn update(&mut self, frame: &AudioFrame, mixer: &Mixer, bank: &AudioBank) {
        if self.focus != frame.focus {
            self.stop();
            self.focus = frame.focus;
        }
        // Play once on a new burst and let the clip finish after the state ends.
        let previous_burst = std::mem::replace(&mut self.draft_active, frame.draft_active);
        if frame.draft_active && !previous_burst {
            if let Some(clip) = bank.clip(ClipKind::Draft) {
                if let Some(voice) = self
                    .vehicle
                    .insert(ClipKind::Draft, new_clip_player(mixer, clip, 1.))
                {
                    voice.stop();
                }
            }
        } else if !frame.draft_active
            && self
                .vehicle
                .get(&ClipKind::Draft)
                .is_some_and(Player::empty)
        {
            self.vehicle.remove(&ClipKind::Draft);
        }

        // Only the charge cue loops. Keep completed one-shots until their
        // state ends. Pressed clamps both gain bounds to 1.4.
        for (kind, active, gain) in [
            (ClipKind::SlipStream, frame.slipstream_charging, 1.),
            (ClipKind::Transforming, frame.transforming, 1.),
            (ClipKind::Pressed, frame.pressed, 1.4),
        ] {
            if !active {
                if let Some(voice) = self.vehicle.remove(&kind) {
                    voice.stop();
                }
            } else if let Some(clip) = bank.clip(kind) {
                self.vehicle.entry(kind).or_insert_with(|| {
                    let voice = if kind == ClipKind::SlipStream {
                        new_loop_player(mixer, clip)
                    } else {
                        new_clip_player(mixer, clip, gain)
                    };
                    voice.set_volume(gain);
                    voice
                });
            }
        }
        self.magnets.retain(|key, voice| {
            let locked = frame.magnets.contains(key);
            if !locked {
                voice.stop();
            }
            locked
        });
        // B5B993 passes 0xC (no loop). B5B9DD stops a short cast early.
        if let Some(clip) = bank.clip(ClipKind::Magnet) {
            for &key in &frame.magnets {
                self.magnets
                    .entry(key)
                    .or_insert_with(|| new_clip_player(mixer, clip, 1.));
            }
        }
    }
}

struct AudioOutput {
    states: StateVoices,
    mixer: Mixer,
    music_mixer: Mixer,
    fx_bus: Option<Player>,
    _device: Option<MixerDeviceSink>,
    one_shots: Vec<Player>,
    countdown_one_shots: Vec<Player>,
    pet: Option<Player>,
    finish: Option<Player>,
    wrong_way: Option<Player>,
    shock: Option<Player>,
    collision: Option<Player>,
    last_collision: Option<u32>,
    boost: Option<Player>,
    boost_state: u32,
    dual: Option<Player>,
    dual_mode: u8,
    dual_state: u32,
    charger: Option<Player>,
    charger_active: bool,
    exceed: Option<Player>,
    exceed_active: bool,
    bank: AudioBank,
    bgm: Option<Player>,
    playing_result_music: bool,
    motor: Option<Player>,
    observed_motors: BTreeMap<usize, SamplesBuffer>,
    observed_motor_slot: Option<usize>,
    drift: Option<Player>,
    road: Option<Player>,
    road_name: Option<String>,
    road_spacing_elapsed_ms: f64,
    road_spacing_last_time_ms: Option<u32>,
    paused: bool,
}

impl AudioOutput {
    fn new(mixer: Mixer, device: Option<MixerDeviceSink>, bank: AudioBank) -> Self {
        let music_mixer = mixer.clone();
        let (mixer, fx_bus) = if let Some(device) = &device {
            let config = device.config();
            let (fx_mixer, bus) =
                fx_bus(&music_mixer, config.channel_count(), config.sample_rate());
            (fx_mixer, Some(bus))
        } else {
            (mixer, None)
        };
        let bgm = bank
            .current_bgm()
            .map(|clip| new_loop_player(&music_mixer, clip));
        let motor = bank
            .clip(ClipKind::Motor)
            .map(|clip| new_loop_player(&mixer, clip));
        Self {
            mixer,
            music_mixer,
            states: StateVoices::default(),
            fx_bus,
            _device: device,
            bank,
            bgm,
            playing_result_music: false,
            motor,
            observed_motors: BTreeMap::new(),
            observed_motor_slot: None,
            drift: None,
            road: None,
            road_name: None,
            road_spacing_elapsed_ms: 0.0,
            road_spacing_last_time_ms: None,
            paused: false,
            one_shots: Vec::new(),
            countdown_one_shots: Vec::new(),
            pet: None,
            finish: None,
            wrong_way: None,
            shock: None,
            collision: None,
            last_collision: None,
            boost: None,
            boost_state: 0,
            dual: None,
            dual_mode: 0,
            dual_state: 0,
            charger: None,
            charger_active: false,
            exceed: None,
            exceed_active: false,
        }
    }

    fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if paused {
            self.states.stop_voices();
            stop_player(&mut self.pet);
            for voice in self.countdown_one_shots.drain(..) {
                voice.stop();
            }
        }
        for player in self
            .motor
            .iter()
            .chain(self.drift.iter())
            .chain(self.road.iter())
            .chain(self.one_shots.iter())
            .chain(self.finish.iter())
            .chain(self.wrong_way.iter())
            .chain(self.shock.iter())
            .chain(self.collision.iter())
            .chain(self.boost.iter())
            .chain(self.dual.iter())
            .chain(self.charger.iter())
            .chain(self.exceed.iter())
        {
            if paused {
                player.pause();
            } else {
                player.play();
            }
        }
    }

    fn apply_config(&mut self, config: &AudioConfig) {
        if let Some(bus) = &self.fx_bus {
            bus.set_volume(config.fx_gain());
        }
        if let Some(player) = &self.bgm {
            player.set_volume(config.bgm_gain());
        }
        if !config.road_sound_enabled() {
            stop_player(&mut self.road);
            self.road_name = None;
        }
    }

    fn update_frame(&mut self, frame: &AudioFrame, config: &AudioConfig) {
        self.one_shots.retain(|player| !player.empty());
        self.countdown_one_shots.retain(|player| !player.empty());
        let observed = frame.spectating.then_some(frame.focus);
        if self.observed_motor_slot != observed {
            stop_player(&mut self.motor);
            self.observed_motor_slot = observed;
            // Clear the previous car's sustained boost and pending state transitions.
            stop_player(&mut self.boost);
            self.boost_state = 0;
        }
        if self.motor.is_none() {
            let clip = match observed {
                Some(seat) if seat > 0 => self.observed_motors.get(&seat),
                _ => self.bank.clip(ClipKind::Motor),
            };
            self.motor = clip.map(|clip| new_loop_player(&self.mixer, clip));
        }
        if let Some(player) = &self.motor {
            let speed = frame.speed.max(0.0);
            let pitch = if speed < 128.0 {
                speed * 0.01171875 + 0.25
            } else {
                1.5
            };
            let volume = if speed < 64.0 {
                speed * 0.01171875 + 0.25
            } else {
                1.0
            };
            player.set_speed(pitch.clamp(0.25, 1.5) as f32);
            player.set_volume((volume as f32 * MOTOR_MIX).clamp(0.0, 1.0));
        }
        if let Some(player) = &self.drift {
            player.set_volume(DRIFT_MIX);
        }
        self.update_road(frame, config, 1.0);
    }

    fn update_road(&mut self, frame: &AudioFrame, config: &AudioConfig, fx: f32) {
        let wanted = if config.road_sound_enabled() && fx > 0.0 {
            frame.road_sound.as_deref()
        } else {
            None
        };
        let entering = self.road_name.as_deref() != wanted;
        if entering {
            if let Some(player) = self.road.take() {
                player.stop();
            }
            self.road_name = wanted.map(str::to_owned);
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
        }
        let Some(name) = wanted else {
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            return;
        };
        let Some(configured) = self.bank.road_config(name) else {
            stop_player(&mut self.road);
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            return;
        };
        let Some(clip) = self.bank.road_clips.get(name) else {
            stop_player(&mut self.road);
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            return;
        };
        let level = road_volume_level(configured, frame.speed.max(0.0));
        let gain = (level as f32 * fx * ROAD_MIX).clamp(0.0, 1.0);
        if configured.spacing {
            let delta_ms = self
                .road_spacing_last_time_ms
                .replace(frame.time_ms)
                .map(|previous| frame.time_ms.wrapping_sub(previous) as f64)
                .unwrap_or(0.0);
            if let Some(player) = self.road.as_ref() {
                player.set_volume(gain);
                if player.empty() {
                    stop_player(&mut self.road);
                    self.road_spacing_elapsed_ms = 0.0;
                }
                return;
            }
            self.road_spacing_elapsed_ms += delta_ms;
            if entering
                || self.road_spacing_elapsed_ms >= road_spacing_interval_ms(clip, frame.speed)
            {
                self.road = Some(new_clip_player(&self.mixer, clip, gain));
                self.road_spacing_elapsed_ms = 0.0;
            }
        } else {
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            if self.road.is_none() {
                self.road = Some(new_loop_player(&self.mixer, clip));
            }
            if let Some(player) = &self.road {
                player.set_volume(gain);
            }
        }
    }

    fn update_propulsion(&mut self, frame: &AudioFrame, gain: f32) {
        let state = frame.boost_state;
        let dual = frame.dual_boost;
        if state != self.boost_state || dual != self.dual_state {
            if state != self.boost_state
                && state != 10
                && !(self.boost_state == 10 && matches!(state, 3 | 4) && dual == 4)
            {
                stop_player(&mut self.boost);
                let clip = self
                    .bank
                    .clip(ClipKind::Boost(if state == 4 { 3 } else { state }));
                self.boost = clip.map(|clip| {
                    // Normal nitro has a sustained voice. The other states use their authored cues.
                    let player = if matches!(state, 3 | 4) {
                        new_loop_player(&self.mixer, clip)
                    } else {
                        new_clip_player(&self.mixer, clip, gain * BOOST_MIX)
                    };
                    player.set_volume(gain * BOOST_MIX);
                    player
                });
            }
            if state == 10 && self.dual_mode != 3 {
                stop_player(&mut self.dual);
                self.dual = self.voice(ClipKind::DualBoost, gain * BOOST_MIX);
                self.dual_mode = if self.dual.is_some() { 3 } else { 0 };
            } else if state != 10 {
                if self.dual_mode == 3 {
                    stop_player(&mut self.dual);
                    self.dual_mode = 0;
                }
                if dual == 6 && self.dual_mode == 0 {
                    self.dual = self.voice(ClipKind::DualReady, gain * BOOST_MIX);
                    self.dual_mode = u8::from(self.dual.is_some());
                }
            }
            self.boost_state = state;
            self.dual_state = dual;
        }
        if frame.charger != self.charger_active {
            stop_player(&mut self.charger);
            self.charger = frame
                .charger
                .then(|| self.voice(ClipKind::Charger, gain * BOOST_MIX))
                .flatten();
            self.charger_active = frame.charger;
        }
        if frame.exceed != self.exceed_active {
            stop_player(&mut self.exceed);
            self.exceed = frame
                .exceed
                .then(|| self.voice(ClipKind::Exceed, gain * BOOST_MIX))
                .flatten();
            self.exceed_active = frame.exceed;
        }
    }

    fn clear_feedback(&mut self) {
        self.states.stop();
        for slot in [
            &mut self.drift,
            &mut self.boost,
            &mut self.dual,
            &mut self.charger,
            &mut self.exceed,
            &mut self.shock,
            &mut self.collision,
            &mut self.wrong_way,
        ] {
            stop_player(slot);
        }
        self.boost_state = 0;
        self.dual_state = 0;
        self.dual_mode = 0;
        self.charger_active = false;
        self.exceed_active = false;
    }

    fn play_event(&mut self, event: &AudioEvent, config: &AudioConfig) {
        let fx = if config.fx_gain() > 0.0 { 1.0 } else { 0.0 };
        match *event {
            AudioEvent::Retry => {
                self.clear_feedback();
                stop_player(&mut self.road);
                stop_player(&mut self.motor);
                self.road_name = None;
                self.road_spacing_elapsed_ms = 0.0;
                self.road_spacing_last_time_ms = None;
                self.last_collision = None;
                stop_player(&mut self.bgm);
                self.playing_result_music = false;
                stop_player(&mut self.pet);
                stop_player(&mut self.finish);
                for voice in self.one_shots.drain(..) {
                    voice.stop();
                }
                for voice in self.countdown_one_shots.drain(..) {
                    voice.stop();
                }
                self.bank.shuffle_bgm();
                self.bgm = self.bank.current_bgm().map(|clip| {
                    let player = new_loop_player(&self.music_mixer, clip);
                    player.set_volume(config.bgm_gain());
                    player
                });
            }
            AudioEvent::ResultMusic(outcome) => {
                let kind = match outcome {
                    FinishOutcome::BeatTarget => ClipKind::Win,
                    FinishOutcome::MissedTarget => ClipKind::Lose,
                };
                stop_player(&mut self.bgm);
                self.playing_result_music = true;
                self.bgm = self
                    .bank
                    .clip(kind)
                    .map(|clip| new_clip_player(&self.music_mixer, clip, config.bgm_gain()));
            }
            AudioEvent::CountdownBeep => self.play_clip(ClipKind::Countdown, fx),
            AudioEvent::CountdownGo => self.play_clip(ClipKind::Go, fx),
            AudioEvent::Lap => self.play_clip(ClipKind::Lap, fx),
            AudioEvent::FinalLap => self.play_clip(ClipKind::FinalLap, fx),
            AudioEvent::Finish => self.play_clip(ClipKind::Finish, fx),
            AudioEvent::RoomCrossing { first } => {
                let kind = if first {
                    ClipKind::RoomWinner
                } else {
                    ClipKind::RoomFinish
                };
                if let Some(clip) = self.bank.clip(kind) {
                    stop_player(&mut self.bgm);
                    self.bgm = Some(new_clip_player(&self.music_mixer, clip, config.bgm_gain()));
                } else {
                    self.play_clip(ClipKind::Finish, fx);
                }
            }
            AudioEvent::FinishCount => self.play_clip(ClipKind::FinishCount, fx),
            AudioEvent::WrongWay(active) => {
                stop_player(&mut self.wrong_way);
                if active {
                    self.wrong_way = self.voice(ClipKind::WrongWay, fx);
                }
            }
            AudioEvent::Landing { strength } => {
                if self.shock.as_ref().is_none_or(Player::empty) {
                    let gain = (strength * 0.04).clamp(0.1, 1.0) as f32 * fx;
                    self.shock = self.voice(ClipKind::Shock, gain);
                }
            }
            AudioEvent::Collision { strength, time_ms } => {
                if self.collision.as_ref().is_none_or(Player::empty)
                    && self
                        .last_collision
                        .is_none_or(|last| time_ms.wrapping_sub(last) > 2000)
                {
                    let gain = (strength * 0.1).clamp(0.1, 1.0) as f32 * fx * COLLISION_MIX;
                    self.collision = self.voice(ClipKind::Collision, gain);
                    if self.collision.is_some() {
                        self.last_collision = Some(time_ms);
                    }
                }
            }
            AudioEvent::SteeringCollision { gain } => {
                if fx > 0.0 {
                    stop_player(&mut self.motor);
                    self.play_clip(ClipKind::Collision, gain as f32 * fx * COLLISION_MIX);
                }
            }
            AudioEvent::Reset => {
                self.clear_feedback();
                self.play_clip(ClipKind::Reset, fx);
            }
            AudioEvent::DriftStart => {
                stop_player(&mut self.drift);
                self.drift = self
                    .bank
                    .clip(ClipKind::Drift)
                    .map(|clip| new_loop_player(&self.mixer, clip));
                if let Some(player) = &self.drift {
                    player.set_volume(DRIFT_MIX);
                }
            }
            AudioEvent::DriftStop => stop_player(&mut self.drift),
        }
    }

    fn stop_race_loops(&mut self) {
        stop_player(&mut self.motor);
        stop_player(&mut self.road);
        self.road_name = None;
        self.road_spacing_elapsed_ms = 0.0;
        self.road_spacing_last_time_ms = None;
        self.clear_feedback();
    }

    fn voice(&self, kind: ClipKind, gain: f32) -> Option<Player> {
        if gain <= 0.0 {
            return None;
        }
        self.bank
            .clip(kind)
            .map(|clip| new_clip_player(&self.mixer, clip, gain))
    }

    fn play_pet_cues(&mut self, cues: &[u32], gain: f32) {
        // Each rider drains [generation, serial, cue] once. Shared pets use
        // the same clip, so mix simultaneous jumps as one voice.
        // Idle voices have a separate enable flag outside solo racing.
        if cues.chunks_exact(3).any(|cue| cue[2] == 1) {
            stop_player(&mut self.pet);
            self.pet = self.voice(ClipKind::PetJump, gain);
        }
    }

    fn play_clip(&mut self, kind: ClipKind, gain: f32) {
        if let Some(player) = self.voice(kind, gain) {
            if kind == ClipKind::Finish {
                self.finish = Some(player);
            } else if matches!(
                kind,
                ClipKind::Countdown | ClipKind::Go | ClipKind::FinishCount
            ) {
                self.countdown_one_shots.push(player);
            } else {
                self.one_shots.push(player);
            }
        }
    }

    fn stop(&mut self) {
        self.states.stop();
        for player in self
            .bgm
            .iter()
            .chain(self.motor.iter())
            .chain(self.drift.iter())
            .chain(self.road.iter())
            .chain(self.one_shots.iter())
            .chain(self.pet.iter())
            .chain(self.countdown_one_shots.iter())
            .chain(self.finish.iter())
            .chain(self.wrong_way.iter())
            .chain(self.shock.iter())
            .chain(self.collision.iter())
            .chain(self.boost.iter())
            .chain(self.dual.iter())
            .chain(self.charger.iter())
            .chain(self.exceed.iter())
        {
            player.stop();
        }
    }
}

fn fx_bus(
    output: &Mixer,
    channels: rodio::ChannelCount,
    rate: rodio::SampleRate,
) -> (Mixer, Player) {
    let (mixer, source) = rodio::mixer::mixer(channels, rate);
    // A MixerSource ends when empty. Keep it connected between effects.
    mixer.add(rodio::source::Zero::new(channels, rate));
    let bus = Player::connect_new(output);
    bus.append(source);
    (mixer, bus)
}

fn open_output(bank: AudioBank) -> Result<AudioOutput, String> {
    let mut opened = catch_unwind(AssertUnwindSafe(DeviceSinkBuilder::open_default_sink))
        .map_err(|_| "audio device initialisation failed".to_owned())?
        .map_err(|err| err.to_string())?;
    opened.log_on_drop(false);
    Ok(AudioOutput::new(opened.mixer().clone(), Some(opened), bank))
}

fn stop_player(slot: &mut Option<Player>) {
    if let Some(player) = slot.take() {
        player.stop();
    }
}

fn new_clip_player(mixer: &Mixer, clip: &SamplesBuffer, gain: f32) -> Player {
    let player = Player::connect_new(mixer);
    player.set_volume(gain.min(1.0));
    player.append(clip.clone());
    player
}

fn new_loop_player(mixer: &Mixer, clip: &SamplesBuffer) -> Player {
    let player = Player::connect_new(mixer);
    player.append(clip.clone().repeat_infinite());
    player.set_volume(0.0);
    player
}

fn road_spacing_interval_ms(clip: &SamplesBuffer, speed: f64) -> f64 {
    // The reference host uses `clip length * 5 / speed`; `spacingLen` is
    // parsed from road.bml but was not consumed by that implementation.
    let interval_seconds = if speed < 1.0 {
        1_048_576.0 / f64::from(clip.sample_rate().get())
    } else {
        clip.total_duration()
            .map(|duration| duration.as_secs_f64() * 5.0 / speed)
            .unwrap_or(0.0)
    };
    interval_seconds * 1_000.0
}

fn canonical_path(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_owned()
}

// Resolve each outcome independently. A directory listing is not a
// preference order, so never pick the first of several numbered cues.
fn result_music_path(
    entries: &[String],
    modern: bool,
    outcome: FinishOutcome,
    issues: &mut Vec<String>,
) -> Option<String> {
    use ResultMusicBank::{Classic, Numbered};
    let order = if modern {
        [Numbered, Classic]
    } else {
        [Classic, Numbered]
    };
    for (index, bank) in order.into_iter().enumerate() {
        let music = outcome.cue(bank).music;
        let mut matches = entries
            .iter()
            .map(|p| canonical_path(p))
            .filter(|path| match music {
                ResultMusic::Exact { path: expected } => path.eq_ignore_ascii_case(expected),
                ResultMusic::Numbered {
                    directory,
                    prefix,
                    extension,
                } => path.rsplit_once('/').is_some_and(|(dir, name)| {
                    dir.eq_ignore_ascii_case(directory)
                        && name.starts_with(prefix)
                        && name
                            .rsplit_once('.')
                            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(extension))
                }),
            });
        if let Some(path) = matches.next() {
            if matches.next().is_some() {
                issues.push(format!("result music {outcome:?}: ambiguous {music:?}"));
                continue;
            }
            if index > 0 {
                issues.push(format!(
                    "result music {outcome:?}: {:?} unavailable, using {path}",
                    order[0]
                ));
            }
            return Some(path);
        }
    }
    issues.push(format!(
        "result music {outcome:?}: no unique numbered or classic cue in sound_/bgm/main"
    ));
    None
}

fn find_fixed(entries: &[String], candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        let wanted = canonical_path(candidate);
        if let Some(found) = entries
            .iter()
            .find(|path| canonical_path(path).eq_ignore_ascii_case(&wanted))
        {
            return Some(canonical_path(found));
        }
    }
    None
}

fn valid_theme(theme: &str) -> Option<String> {
    let trimmed = theme.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn theme_prefix(folder: &str) -> Option<&'static str> {
    let lower = folder.to_ascii_lowercase();
    MUSIC_THEMES
        .iter()
        .find(|theme| lower.starts_with(&theme.to_ascii_lowercase()))
        .copied()
}

fn theme_from_texture(texture: &str) -> Option<&'static str> {
    texture.split('|').find_map(|part| {
        let part = part.trim();
        MUSIC_THEMES
            .iter()
            .find(|theme| theme.eq_ignore_ascii_case(part))
            .copied()
    })
}

/// Resolve the BGM theme from track metadata using the reference precedence:
/// `bgmTheme`, `theme`, folder/id prefix, then the first `texTheme` entry.
pub fn resolve_track_theme(track_id: &str, metadata: &TrackAudioMetadata) -> Option<String> {
    let folder = metadata
        .folder
        .as_deref()
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
        .unwrap_or(track_id);
    let explicit = metadata
        .bgm_theme
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(valid_theme)
        .or_else(|| {
            metadata
                .theme
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .and_then(valid_theme)
        });
    if explicit.is_some() {
        return explicit;
    }
    if let Some(theme) = theme_prefix(folder).or_else(|| theme_prefix(track_id)) {
        return Some(theme.to_owned());
    }
    metadata
        .tex_theme
        .as_deref()
        .and_then(theme_from_texture)
        .map(str::to_owned)
}

fn select_theme_bgms(entries: &[String], theme: &str) -> Vec<String> {
    let Some(theme) = valid_theme(theme) else {
        return Vec::new();
    };
    let prefix = format!("sound_/bgm/{}/", theme.to_ascii_lowercase());
    let mut paths: Vec<String> = entries
        .iter()
        .filter(|path| {
            let lower = canonical_path(path).to_ascii_lowercase();
            lower.starts_with(&prefix)
                && lower.ends_with(".ogg")
                && !lower[prefix.len()..].contains('/')
        })
        .map(|path| canonical_path(path))
        .collect();
    paths.sort_by_key(|path| path.to_ascii_lowercase());
    paths.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    paths
}

/// Resolve all available BGM files in `<theme>` and `<theme>2` as one pool.
pub fn resolve_bgm_candidates(
    entries: &[String],
    track_id: &str,
    metadata: &TrackAudioMetadata,
) -> Vec<ResolvedBgm> {
    let Some(theme) = resolve_track_theme(track_id, metadata) else {
        return Vec::new();
    };
    [theme.clone(), format!("{theme}2")]
        .into_iter()
        .flat_map(|candidate| {
            select_theme_bgms(entries, &candidate)
                .into_iter()
                .map(move |path| ResolvedBgm {
                    theme: candidate.clone(),
                    path,
                })
        })
        .collect()
}

/// Resolve every fixed BGM/SFX pack path from a list of pack entry paths.
/// Road-surface clips are resolved separately once `road.bml` is parsed.
pub fn resolve_audio_paths(
    entries: &[String],
    track_id: &str,
    metadata: &TrackAudioMetadata,
) -> AudioAssetPaths {
    let bgm_candidates: Vec<String> = resolve_bgm_candidates(entries, track_id, metadata)
        .into_iter()
        .map(|bgm| bgm.path)
        .collect();
    AudioAssetPaths {
        bgm: bgm_candidates.first().cloned(),
        bgm_candidates,
        countdown: find_fixed(
            entries,
            &[COUNTDOWN_NUMBER_PATH, "sound_/fx/etc/count_n.ogg"],
        ),
        go: find_fixed(entries, &[COUNTDOWN_GO_PATH, "sound_/fx/etc/count_go.ogg"]),
        lap: find_fixed(entries, &[LAP_CUE_PATH, "sound_/fx/etc/lab_count.ogg"]),
        final_lap: find_fixed(
            entries,
            &[FINAL_LAP_CUE_PATH, "sound_/fx/etc/final_lab.ogg"],
        ),
        finish_count: find_fixed(
            entries,
            &[FINISH_CUE_FALLBACK_PATH, "sound_/fx/etc/ro_count.ogg"],
        ),
        finish: find_fixed(
            entries,
            &[
                FINISH_CUE_PATH,
                FINISH_CUE_FALLBACK_PATH,
                "sound_/fx/etc/race_over.ogg",
                "sound_/fx/etc/ro_count.ogg",
            ],
        ),
        motor: find_fixed(entries, &[MOTOR_SOUND_PATH]),
        drift: find_fixed(entries, &[DRIFT_SOUND_PATH]),
        boost: find_fixed(
            entries,
            &[BOOST_SOUND_PATH, "sound_/fx/kart/engine_common/booster.ogg"],
        ),
        shock: find_fixed(entries, &[SHOCK_SOUND_PATH]),
        collision: find_fixed(
            entries,
            &[COLLISION_SOUND_PATH, "sound_/fx/kart/collide.ogg"],
        ),
        reset: find_fixed(entries, &[RESET_SOUND_PATH, "sound_/fx/etc/reset.ogg"]),
        road_config: find_fixed(entries, &[ROAD_CONFIG_PATH, "sound_/fx/road/road.xml"]),
        road_sounds: BTreeMap::new(),
    }
}

fn state_audio_paths(entries: &[String], engine: &str) -> [(ClipKind, Option<String>); 4] {
    [
        (
            ClipKind::Draft,
            find_fixed(entries, &["sound_/fx/kart/draft.ogg"]),
        ),
        (
            ClipKind::SlipStream,
            find_fixed(entries, &["sound_/fx/kart/slipStream.ogg"]),
        ),
        (
            ClipKind::Pressed,
            find_fixed(entries, &["sound_/fx/kart/pressed.ogg"]),
        ),
        (
            ClipKind::Transforming,
            find_fixed(
                entries,
                &[
                    &format!("sound_/fx/kart/engine_{engine}/transforming.ogg"),
                    "sound_/fx/kart/transforming.ogg",
                ],
            ),
        ),
    ]
}

fn vehicle_audio_paths<'a>(
    entries: &'a [String],
    engine: &'a str,
    grade: u16,
    booster_delivery: bool,
    boost_fallback: Option<&'a str>,
) -> impl Iterator<Item = (ClipKind, &'static str, Option<String>)> + use<'a> {
    let engine_path = move |name: &str| format!("sound_/fx/kart/engine_{engine}/{name}.ogg");
    let common_path = |name: &str| format!("sound_/fx/kart/engine_common/{name}.ogg");
    let effects = [
        (ClipKind::Boost(1), "boosterStart", true),
        (ClipKind::Boost(2), "boosterDrift", true),
        (ClipKind::Boost(3), "booster", true),
        (ClipKind::Boost(13), "boosterZone", true),
        (ClipKind::Boost(14), "boosterJumpZone", true),
        (ClipKind::Boost(15), "boosterDelivery", booster_delivery),
        (ClipKind::Boost(18), "boosterPlay", true),
        (ClipKind::DualReady, "dualBoosterReady", grade >= 7),
        (ClipKind::DualBoost, "dualBooster", grade >= 7),
        (ClipKind::Charger, "charger", grade == 9),
        (ClipKind::Exceed, "exceed", grade >= 8),
    ];
    effects
        .into_iter()
        .filter(|(_, _, enabled)| *enabled)
        .map(move |(kind, name, _)| {
            let selected =
                find_fixed(entries, &[&engine_path(name), &common_path(name)]).or_else(|| {
                    (kind == ClipKind::Boost(1))
                        .then(|| boost_fallback.map(str::to_owned))
                        .flatten()
                });
            (kind, name, selected)
        })
}

#[cfg(test)]
pub(super) fn vehicle_audio_snapshot(
    entries: &[String],
    engine: &str,
    grade: u16,
) -> impl Iterator<Item = (&'static str, Option<String>)> {
    let fallback = find_fixed(
        entries,
        &[BOOST_SOUND_PATH, "sound_/fx/kart/engine_common/booster.ogg"],
    );
    std::iter::once(("motor", find_engine_motor(entries, engine)))
        .chain(
            vehicle_audio_paths(entries, engine, grade, true, fallback.as_deref())
                .map(|(_, name, path)| (name, path)),
        )
        .collect::<Vec<_>>()
        .into_iter()
}

#[cfg(test)]
pub(super) fn verify_vehicle_audio(client: &mut Client<'_>, path: &str) -> Result<(), String> {
    let mut issues = Vec::new();
    load_clip(client, path, &mut issues)
        .map(|_| ())
        .ok_or_else(|| format!("{path}: {}", issues.join(", ")))
}

fn find_engine_motor(entries: &[String], engine: &str) -> Option<String> {
    let engine = engine.trim();
    let specific = (!engine.is_empty()
        && !engine.eq_ignore_ascii_case("common")
        && !engine.contains('/')
        && !engine.contains('\\')
        && !engine.contains(".."))
    .then(|| format!("sound_/fx/kart/engine_{engine}/motor.ogg"));
    specific
        .as_deref()
        .and_then(|path| find_fixed(entries, &[path]))
        .or_else(|| find_fixed(entries, &[MOTOR_SOUND_PATH]))
}

/// Parse authored `road.bml`/XML bytes into road sound descriptors.
pub fn parse_road_sound_config(bytes: &[u8]) -> Result<Vec<RoadSoundConfig>, String> {
    let root = parse_pack_document(bytes)
        .ok_or_else(|| "road sound configuration could not be decoded".to_owned())?;
    parse_road_sound_root(&root)
}

/// Parse the decoded road sound document root.
pub fn parse_road_sound_root(root: &Value) -> Result<Vec<RoadSoundConfig>, String> {
    if root["name"].as_str() != Some("road") {
        return Err(format!(
            "road sound root {} is not road",
            root["name"].as_str().unwrap_or("")
        ));
    }
    let mut out = Vec::new();
    for node in root["children"]
        .as_array()
        .ok_or_else(|| "road sound children are invalid".to_owned())?
    {
        if node["name"].as_str() != Some("sound") {
            return Err(format!(
                "road sound child {} is not sound",
                node["name"].as_str().unwrap_or("")
            ));
        }
        let required = |name: &str| {
            node_attr(node, name)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| format!("road sound {name} is missing"))
        };
        let number = |name: &str, fallback: f64| -> Result<f64, String> {
            match node_attr(node, name) {
                None => Ok(fallback),
                Some(text) => text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| format!("road sound {name} is not finite")),
            }
        };
        let name = required("name")?;
        let filename = required("filename")?;
        if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
            return Err(format!("road sound filename {filename} is unsafe"));
        }
        let spacing = match node_attr(node, "spacing").unwrap_or("false") {
            "true" => true,
            "false" => false,
            _ => return Err("road sound spacing is not bool".into()),
        };
        out.push(RoadSoundConfig {
            name,
            filename,
            spacing,
            spacing_len: number("spacingLen", 5.0)?,
            volume0: number("volume0", 0.0)?,
            volume100: number("volume100", 1.0)?,
        });
    }
    Ok(out)
}

/// Resolve descriptor filenames against pack entries under `sound_/fx/road/`.
pub fn resolve_road_sound_paths(
    entries: &[String],
    configs: &[RoadSoundConfig],
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for config in configs {
        for extension in ["flac", "ogg", "wav"] {
            let wanted = format!("sound_/fx/road/{}.{}", config.filename, extension);
            if let Some(found) = find_fixed(entries, &[&wanted]) {
                out.insert(config.name.clone(), found);
                break;
            }
        }
    }
    out
}

fn road_volume_level(config: &RoadSoundConfig, speed: f64) -> f64 {
    let speed = if speed.is_finite() {
        speed.max(0.0)
    } else {
        0.0
    };
    if speed >= config.volume0 {
        if speed < config.volume100 {
            if config.volume100 > config.volume0 {
                (speed - config.volume0) / (config.volume100 - config.volume0)
            } else {
                1.0
            }
        } else {
            1.0
        }
    } else {
        0.0
    }
}

fn track_metadata_candidates() -> Vec<String> {
    let mut out = Vec::new();
    for root in ["track_/common", "track/common"] {
        for name in ["track@zz", "track", "track@cn", "track@us", "track@id"] {
            for extension in ["bml", "xml", "kml"] {
                out.push(format!("{root}/{name}.{extension}"));
            }
        }
    }
    out
}

pub(super) fn load_track_metadata(
    client: &mut Client<'_>,
    track_id: &str,
    issues: &mut Vec<String>,
) -> TrackAudioMetadata {
    for candidate in track_metadata_candidates() {
        let bytes = match client.find(&candidate) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(err) => {
                issues.push(format!("{candidate}: read track audio metadata: {err}"));
                continue;
            }
        };
        let Some(root) = parse_pack_document(&bytes) else {
            issues.push(format!("{candidate}: invalid track audio metadata"));
            continue;
        };
        let metadata = TrackAudioMetadata::from_track_list(&root, track_id);
        if metadata != TrackAudioMetadata::default() {
            return metadata;
        }
    }
    TrackAudioMetadata::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::session::FrameObservation;
    use serde_json::json;

    #[test]
    fn ksv_vehicle_audio_voices_pause_and_clear_on_discontinuity() {
        let pcm = openkart_content::Pcm {
            rate: 44_100,
            channels: 1,
            samples: vec![8192; 441],
        };
        let mut bank = AudioBank::replay_engine_pcm(&pcm);
        let clip = bank.clip(ClipKind::Motor).unwrap().clone();
        for kind in [
            ClipKind::Drift,
            ClipKind::Boost(3),
            ClipKind::DualBoost,
            ClipKind::Exceed,
        ] {
            bank.clips.insert(kind, clip.clone());
        }
        let (mixer, mut stream) = rodio::mixer::mixer(clip.channels(), clip.sample_rate());
        let mut audio = AudioEngine::from_prepared_bank(bank, AudioConfig::default(), |bank| {
            Ok(AudioOutput::new(mixer, None, bank))
        });
        let mut frame = AudioFrame {
            phase: 2,
            speed: 40.,
            drifting: true,
            boost_state: 3,
            exceed: true,
            ..Default::default()
        };
        audio.update(&frame);
        frame.boost_state = 10;
        audio.update(&frame);
        assert!(stream.by_ref().take(1024).any(|sample| sample != 0.));
        let output = audio.output.as_ref().unwrap();
        assert_eq!(output.boost_state, 10);
        assert!(output.bgm.is_none());
        for voice in [
            &output.motor,
            &output.drift,
            &output.boost,
            &output.dual,
            &output.exceed,
        ] {
            assert!(!voice.as_ref().unwrap().is_paused());
        }
        frame.paused = true;
        audio.update(&frame);
        let output = audio.output.as_ref().unwrap();
        for voice in [
            &output.motor,
            &output.drift,
            &output.boost,
            &output.dual,
            &output.exceed,
        ] {
            assert!(voice.as_ref().unwrap().is_paused());
        }
        audio.reset_replay();
        let output = audio.output.as_ref().unwrap();
        assert!([
            &output.motor,
            &output.drift,
            &output.boost,
            &output.dual,
            &output.exceed
        ]
        .into_iter()
        .all(Option::is_none));
        audio.update(&AudioFrame {
            phase: 2,
            race_generation: 1,
            ..Default::default()
        });
        let output = audio.output.as_ref().unwrap();
        assert!(!output.motor.as_ref().unwrap().is_paused());
        assert!(output.drift.is_none() && output.dual.is_none() && output.exceed.is_none());
    }
    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn track_node(id: &str, attrs: &[(&str, &str)]) -> Value {
        let mut attributes: Vec<Value> = vec![json!({"name": "id", "value": id})];
        for (name, value) in attrs {
            attributes.push(json!({"name": name, "value": value}));
        }
        json!({"name": "track", "text": "", "children": [], "attributes": attributes})
    }

    #[test]
    fn audio_config_defaults_are_enabled_with_sensible_volumes() {
        let config = AudioConfig::default();
        assert!(config.bgm_enabled);
        assert!(config.fx_enabled);
        assert!(!config.road_sound);
        assert!((0.0..=1.0).contains(&config.bgm_volume));
        assert!((0.0..=1.0).contains(&config.fx_volume));
        assert!(config.bgm_volume > 0.0);
        assert!(config.fx_volume > 0.0);
        assert!(config.validate().is_ok());
        assert!(config.ensure_supported().is_ok());
        assert!(config.output_enabled());
        assert_eq!(config.bgm_volume, 1.0);
        assert_eq!(config.fx_volume, 1.0);
        assert_eq!(config.bgm_gain(), 1.0);
        assert_eq!(config.fx_gain(), config.fx_volume as f32);
    }

    #[test]
    fn bgm_gain_uses_the_legacy_audio_gain_curve() {
        let half = AudioConfig {
            bgm_volume: 0.5,
            ..AudioConfig::default()
        };
        let quarter = AudioConfig {
            bgm_volume: 0.25,
            ..AudioConfig::default()
        };
        assert_eq!(
            half.bgm_gain(),
            openkart_race_engine::audio::audio_gain(0.5, 1.0, true) as f32
        );
        assert_eq!(
            quarter.bgm_gain(),
            openkart_race_engine::audio::audio_gain(0.25, 1.0, true) as f32
        );
        assert!(half.bgm_gain() < 0.5);
        assert!(quarter.bgm_gain() < 0.25);
    }

    #[test]
    fn audio_config_rejects_invalid_volumes_and_clamps_gains() {
        for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            assert!(AudioConfig {
                bgm_volume: bad,
                ..AudioConfig::default()
            }
            .validate()
            .is_err());
            assert!(AudioConfig {
                fx_volume: bad,
                ..AudioConfig::default()
            }
            .validate()
            .is_err());
        }
        assert_eq!(crate::options::clamp_audio_volume(-1.0), 0.0);
        assert_eq!(crate::options::clamp_audio_volume(2.0), 1.0);
        assert_eq!(crate::options::clamp_audio_volume(f64::NAN), 0.0);
        assert_eq!(crate::options::clamp_audio_volume(0.25), 0.25);
        let muted = AudioConfig {
            bgm_enabled: false,
            fx_enabled: false,
            road_sound: true,
            ..AudioConfig::default()
        };
        assert_eq!(muted.bgm_gain(), 0.0);
        assert_eq!(muted.fx_gain(), 0.0);
        assert!(!muted.road_sound_enabled());
        assert!(!muted.output_enabled());
        let zero = AudioConfig {
            bgm_enabled: true,
            bgm_volume: 0.0,
            fx_enabled: true,
            fx_volume: 0.0,
            road_sound: true,
        };
        assert!(!zero.output_enabled());
        assert!(!zero.road_sound_enabled());
        let oversized = AudioConfig {
            bgm_volume: 4.0,
            fx_volume: 4.0,
            ..AudioConfig::default()
        };
        assert_eq!(oversized.bgm_gain(), 1.0);
        assert_eq!(oversized.fx_gain(), 1.0);
        assert!(oversized.validate().is_err());
    }

    #[test]
    fn track_theme_resolution_follows_metadata_then_prefix_then_texture() {
        let root = json!({
            "name": "trackList",
            "children": [
                track_node("explicit_R01", &[("bgmTheme", "village"), ("texTheme", "forest")]),
                track_node("themeOnly_R01", &[("theme", "ice")]),
                track_node("forest_R01", &[]),
                track_node("custom_R01", &[("texTheme", "china|desert")]),
                track_node("remapped_R01", &[("folder", "pirate_I01")]),
                track_node("unsafe_R01", &[("bgmTheme", "../escape")]),
            ],
        });
        let meta = TrackAudioMetadata::from_track_list(&root, "explicit_R01");
        assert_eq!(
            resolve_track_theme("explicit_R01", &meta).as_deref(),
            Some("village")
        );
        let meta = TrackAudioMetadata::from_track_list(&root, "themeOnly_R01");
        assert_eq!(
            resolve_track_theme("themeOnly_R01", &meta).as_deref(),
            Some("ice")
        );
        let meta = TrackAudioMetadata::from_track_list(&root, "forest_R01");
        assert_eq!(
            resolve_track_theme("forest_R01", &meta).as_deref(),
            Some("forest")
        );
        let meta = TrackAudioMetadata::from_track_list(&root, "custom_R01");
        assert_eq!(
            resolve_track_theme("custom_R01", &meta).as_deref(),
            Some("china")
        );
        let meta = TrackAudioMetadata::from_track_list(&root, "remapped_R01");
        assert_eq!(
            resolve_track_theme("remapped_R01", &meta).as_deref(),
            Some("pirate")
        );
        let meta = TrackAudioMetadata::from_track_list(&root, "unsafe_R01");
        assert_eq!(resolve_track_theme("unsafe_R01", &meta), None);
        let meta = TrackAudioMetadata::from_track_list(&root, "missing_R01");
        assert_eq!(meta, TrackAudioMetadata::default());
    }

    #[test]
    fn bgm_and_sfx_paths_resolve_on_modern_and_classic_entry_layouts() {
        let entries = strings(&[
            "sound_/bgm/village/facelift_01.ogg",
            "sound_/bgm/village/village_01.ogg",
            "sound_/bgm/village/village_02.ogg",
            "sound_/bgm/village2/village_03_re.ogg",
            "sound_/bgm/forest/forest_01.ogg",
            "sound_/bgm/forest2/forest_02_re.ogg",
            "sound_/fx/etc/count_n.flac",
            "sound_/fx/etc/count_go.flac",
            "sound_/fx/etc/lab_count.flac",
            "sound_/fx/etc/final_lab.flac",
            "sound_/fx/etc/race_over.flac",
            "sound_/fx/etc/ro_count.flac",
            "sound_/fx/etc/reset.flac",
            "sound_/fx/kart/crash.ogg",
            "sound_/fx/kart/shock.ogg",
            "sound_/fx/kart/drift.ogg",
            "sound_/fx/kart/engine_common/motor.ogg",
            "sound_/fx/kart/engine_common/boosterStart.ogg",
            "sound_/fx/kart/engine_common/booster.ogg",
            "sound_/fx/road/road.bml",
            "sound_/fx/road/dirt.flac",
            "sound_/fx/road/ice.flac",
        ]);
        let modern = TrackAudioMetadata::from_track_list(
            &json!({
                "name": "trackList",
                "children": [track_node("village_R01", &[("folder", "village_R01")])],
            }),
            "village_R01",
        );
        let paths = resolve_audio_paths(&entries, "village_R01", &modern);
        assert_eq!(
            paths.bgm.as_deref(),
            Some("sound_/bgm/village/facelift_01.ogg")
        );
        assert_eq!(
            paths.bgm_candidates,
            strings(&[
                "sound_/bgm/village/facelift_01.ogg",
                "sound_/bgm/village/village_01.ogg",
                "sound_/bgm/village/village_02.ogg",
                "sound_/bgm/village2/village_03_re.ogg",
            ])
        );
        assert_eq!(
            paths.countdown.as_deref(),
            Some("sound_/fx/etc/count_n.flac")
        );
        assert_eq!(paths.go.as_deref(), Some("sound_/fx/etc/count_go.flac"));
        assert_eq!(paths.lap.as_deref(), Some("sound_/fx/etc/lab_count.flac"));
        assert_eq!(
            paths.final_lap.as_deref(),
            Some("sound_/fx/etc/final_lab.flac")
        );
        assert_eq!(
            paths.finish_count.as_deref(),
            Some("sound_/fx/etc/ro_count.flac")
        );
        assert_eq!(
            paths.finish.as_deref(),
            Some("sound_/fx/etc/race_over.flac")
        );
        assert_eq!(
            paths.motor.as_deref(),
            Some("sound_/fx/kart/engine_common/motor.ogg")
        );
        assert_eq!(paths.drift.as_deref(), Some("sound_/fx/kart/drift.ogg"));
        assert_eq!(
            paths.boost.as_deref(),
            Some("sound_/fx/kart/engine_common/boosterStart.ogg")
        );
        assert_eq!(paths.shock.as_deref(), Some(SHOCK_SOUND_PATH));
        assert_eq!(paths.collision.as_deref(), Some("sound_/fx/kart/crash.ogg"));
        assert_eq!(paths.reset.as_deref(), Some("sound_/fx/etc/reset.flac"));
        assert_eq!(
            paths.road_config.as_deref(),
            Some("sound_/fx/road/road.bml")
        );

        // Classic packs only author folder metadata for a few tracks; the
        // theme falls back to the track ID prefix and <theme>2 candidates.
        let classic = resolve_audio_paths(&entries, "forest_R01", &TrackAudioMetadata::default());
        assert_eq!(
            classic.bgm.as_deref(),
            Some("sound_/bgm/forest/forest_01.ogg")
        );
        let secondary = resolve_bgm_candidates(
            &strings(&[
                "sound_/bgm/village2/village_03_re.ogg",
                "sound_/bgm/forest2/forest_02_re.ogg",
            ]),
            "village_R01",
            &TrackAudioMetadata::default(),
        )
        .into_iter()
        .next()
        .unwrap();
        assert_eq!(secondary.theme, "village2");
        assert_eq!(secondary.path, "sound_/bgm/village2/village_03_re.ogg");
        let engine_entries = strings(&[
            "sound_/fx/kart/engine_common/motor.ogg",
            "sound_/fx/kart/engine_tank/motor.ogg",
        ]);
        assert_eq!(
            find_engine_motor(&engine_entries, "tank").as_deref(),
            Some("sound_/fx/kart/engine_tank/motor.ogg")
        );
        assert_eq!(
            find_engine_motor(
                &strings(&["sound_/fx/kart/engine_common/motor.ogg"]),
                "tank"
            )
            .as_deref(),
            Some(MOTOR_SOUND_PATH)
        );
    }

    #[test]
    fn road_sound_config_parses_and_resolves_authored_paths() {
        let root = json!({
            "name": "road",
            "children": [
                {
                    "name": "sound",
                    "attributes": [
                        {"name": "name", "value": "dirt"},
                        {"name": "filename", "value": "dirt"},
                        {"name": "spacing", "value": "false"},
                        {"name": "volume0", "value": "20"},
                        {"name": "volume100", "value": "100"}
                    ]
                },
                {
                    "name": "sound",
                    "attributes": [
                        {"name": "name", "value": "ice"},
                        {"name": "filename", "value": "ice"},
                        {"name": "spacing", "value": "true"},
                        {"name": "spacingLen", "value": "1"},
                        {"name": "volume100", "value": "80"}
                    ]
                }
            ]
        });
        let configs = parse_road_sound_root(&root).unwrap();
        assert_eq!(configs.len(), 2);
        assert_eq!(configs[0].name, "dirt");
        assert!(!configs[0].spacing);
        assert_eq!(configs[0].volume0, 20.0);
        assert_eq!(configs[0].volume100, 100.0);
        assert!(configs[1].spacing);
        assert_eq!(configs[1].spacing_len, 1.0);
        assert_eq!(configs[1].volume0, 0.0);
        assert_eq!(configs[1].volume100, 80.0);
        let entries = strings(&[
            "sound_/fx/road/road.bml",
            "sound_/fx/road/dirt.flac",
            "sound_/fx/road/ice.flac",
        ]);
        let paths = resolve_road_sound_paths(&entries, &configs);
        assert_eq!(
            paths.get("dirt").map(String::as_str),
            Some("sound_/fx/road/dirt.flac")
        );
        assert_eq!(
            paths.get("ice").map(String::as_str),
            Some("sound_/fx/road/ice.flac")
        );
        assert!(parse_road_sound_root(&json!({"name": "other", "children": []})).is_err());
        assert!(parse_road_sound_root(&json!({
            "name": "road",
            "children": [{"name": "sound", "attributes": [
                {"name": "name", "value": "x"},
                {"name": "filename", "value": "../x"}
            ]}]
        }))
        .is_err());
    }

    #[test]
    fn road_volume_follows_speed_between_authored_thresholds() {
        let config = RoadSoundConfig {
            name: "dirt".into(),
            filename: "dirt".into(),
            spacing: false,
            spacing_len: 5.0,
            volume0: 20.0,
            volume100: 100.0,
        };
        assert_eq!(road_volume_level(&config, 0.0), 0.0);
        assert_eq!(road_volume_level(&config, 20.0), 0.0);
        assert!((road_volume_level(&config, 60.0) - 0.5).abs() < 1e-9);
        assert_eq!(road_volume_level(&config, 100.0), 1.0);
        assert_eq!(road_volume_level(&config, 200.0), 1.0);
    }

    #[test]
    fn countdown_audio_matches_shared_lifecycle_hud_and_release() {
        use openkart_race_engine::HeadlessRaceHost;
        use openkart_race_hud::presentation::CountdownDisplay;

        for skip_intro in [false, true] {
            let mut host = HeadlessRaceHost::new();
            let session = host.simulation_begin().unwrap();
            let race = host
                .race_lifecycle_create(session, &[0.], skip_intro)
                .unwrap();
            let mut director = AudioDirector::default();
            let go = if skip_intro { 13_000 } else { 17_000 };

            for time in [
                go - 7_000,
                go - 6_000,
                go - 3_001,
                go - 3_000,
                go - 2_001,
                go - 2_000,
                go - 1_001,
                go - 1_000,
                go - 1,
                go,
                go + 1,
            ]
            .into_iter()
            .filter(|&time| !skip_intro || time >= go - 3_000)
            {
                let now = f64::from(time);
                let reply = host
                    .race_lifecycle_command(session, race, 2, &[now, 1., 1., 3., 3.])
                    .unwrap();
                let obs = FrameObservation {
                    time_ms: now,
                    phase: reply[1] as u32,
                    countdown_step: reply[2] as u32,
                    lap: 1,
                    ..FrameObservation::default()
                };
                let display =
                    CountdownDisplay::from_lifecycle(obs.phase, obs.countdown_step, reply[3], now);
                let frame = AudioFrame::from_observation(&obs, 3);
                let actions = &reply[16..];
                let cue = match go - time {
                    remaining @ (3_000 | 2_000 | 1_000) => {
                        assert!(display.visible);
                        assert_eq!(display.seconds_remaining, remaining as u32 / 1_000);
                        assert!(actions
                            .chunks_exact(5)
                            .any(|a| a[0] == 4. && a[1] == f64::from(display.seconds_remaining)));
                        Some(AudioEvent::CountdownBeep)
                    }
                    0 => {
                        assert!(!display.visible);
                        assert_eq!(obs.phase, 2);
                        assert_eq!(display.scene_start(now, 3_200.), Some(now - 3_000.));
                        assert!(actions.chunks_exact(5).any(|a| a[0] == 6. && a[1] == now));
                        Some(AudioEvent::CountdownGo)
                    }
                    _ => None,
                };
                assert_eq!(
                    director.frame(&frame),
                    cue.into_iter().collect::<Vec<_>>(),
                    "skip_intro={skip_intro}, effective time={time}",
                );
                assert!(director.frame(&frame).is_empty());
            }
        }
    }

    #[test]
    fn finish_count_only_plays_new_authoritative_beats_while_racing() {
        let mut director = AudioDirector::default();
        let mut frame = AudioFrame {
            phase: 2,
            ..Default::default()
        };
        assert!(director.frame(&frame).is_empty());
        for second in [0, 1, 5] {
            frame.finish_count_second = Some(second);
            assert_eq!(director.frame(&frame), [AudioEvent::FinishCount]);
            assert!(director.frame(&frame).is_empty());
        }
        frame.finish_count_second = Some(4);
        assert!(director.frame(&frame).is_empty());
        frame.finish_count_second = Some(6);
        frame.paused = true;
        assert!(director.frame(&frame).is_empty());
        frame.paused = false;
        frame.finished = true;
        assert_eq!(director.frame(&frame), [AudioEvent::Finish]);
        frame.finished = false;
        frame.race_generation += 1;
        frame.finish_count_second = Some(0);
        assert_eq!(
            director.frame(&frame),
            [AudioEvent::Retry, AudioEvent::FinishCount]
        );
    }

    #[test]
    fn direct_crossing_uses_one_authored_cue_before_the_result_music() {
        for first in [true, false] {
            let mut director = AudioDirector::default();
            let mut frame = AudioFrame {
                finished: true,
                room_first_crossing: Some(first),
                ..Default::default()
            };
            assert_eq!(
                director.frame(&frame),
                vec![AudioEvent::RoomCrossing { first }]
            );
            assert!(director.frame(&frame).is_empty());
            frame.finish_outcome = Some(FinishOutcome::MissedTarget);
            assert_eq!(
                director.frame(&frame),
                vec![AudioEvent::ResultMusic(FinishOutcome::MissedTarget)]
            );
        }
    }

    #[test]
    fn direct_result_music_waits_for_the_receipt_without_replaying_the_finish() {
        let mut director = AudioDirector::default();
        let mut frame = AudioFrame {
            finished: true,
            ..Default::default()
        };
        assert_eq!(director.frame(&frame), [AudioEvent::Finish]);
        assert!(director.frame(&frame).is_empty());
        frame.finish_outcome = Some(FinishOutcome::MissedTarget);
        assert_eq!(
            director.frame(&frame),
            [AudioEvent::ResultMusic(FinishOutcome::MissedTarget)]
        );
        assert!(director.frame(&frame).is_empty());
    }

    #[test]
    fn story_retirement_plays_only_loss_music_once_and_rearms_on_retry() {
        let mut director = AudioDirector::default();
        let mut frame = AudioFrame::default();
        frame.retire();
        let loss = AudioEvent::ResultMusic(FinishOutcome::MissedTarget);
        assert_eq!(director.frame(&frame), [loss.clone()]);
        assert!(director.frame(&frame).is_empty());
        let mut retry = AudioFrame {
            race_generation: 1,
            ..Default::default()
        };
        assert_eq!(director.frame(&retry), [AudioEvent::Retry]);
        retry.retire();
        assert_eq!(director.frame(&retry), [loss]);
    }

    #[test]
    fn director_emits_lap_finish_drift_and_collision_edges() {
        let mut director = AudioDirector::default();
        let frame = |step: u32, phase: u32| AudioFrame {
            countdown_step: step,
            phase,
            total_laps: 3,
            lap: 1,
            ..AudioFrame::default()
        };
        assert_eq!(director.frame(&frame(4, 2)), vec![AudioEvent::CountdownGo]);

        let mut lap2 = frame(4, 2);
        lap2.lap = 2;
        assert_eq!(director.frame(&lap2), vec![AudioEvent::Lap]);
        let mut lap3 = frame(4, 2);
        lap3.lap = 3;
        assert_eq!(director.frame(&lap3), vec![AudioEvent::FinalLap]);
        let mut finished = frame(4, 2);
        finished.lap = 3;
        finished.finished = true;
        assert_eq!(director.frame(&finished), vec![AudioEvent::Finish]);
        assert!(director.frame(&finished).is_empty());

        let mut drifting = frame(4, 2);
        drifting.lap = 3;
        drifting.drifting = true;
        assert_eq!(director.frame(&drifting), vec![AudioEvent::DriftStart]);
        drifting.drifting = false;
        assert_eq!(director.frame(&drifting), vec![AudioEvent::DriftStop]);
        assert!(director.frame(&drifting).is_empty());
        drifting.collision = 15.0;
        assert_eq!(
            director.frame(&drifting),
            vec![AudioEvent::Collision {
                strength: 15.0,
                time_ms: 0
            }]
        );
        drifting.collision = 0.0;
        drifting.reset = true;
        assert_eq!(director.frame(&drifting), vec![AudioEvent::Reset]);
    }

    #[test]
    fn retry_rearms_go_without_rearming_it_on_checkpoint_reset() {
        let mut director = AudioDirector::default();
        let mut frame = AudioFrame {
            countdown_step: 4,
            phase: 2,
            ..AudioFrame::default()
        };
        assert_eq!(director.frame(&frame), [AudioEvent::CountdownGo]);
        frame.reset = true;
        assert_eq!(director.frame(&frame), [AudioEvent::Reset]);
        frame.race_generation += 1;
        frame.countdown_step = 4;
        frame.phase = 1;
        assert_eq!(
            director.frame(&frame),
            [AudioEvent::Retry, AudioEvent::CountdownBeep]
        );
        frame.reset = false;
        frame.phase = 2;
        assert_eq!(director.frame(&frame), [AudioEvent::CountdownGo]);
        assert!(director.frame(&frame).is_empty());
    }

    #[test]
    fn landing_shock_uses_its_own_idle_voice_and_clamped_gain() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Shock, clip.clone());
        bank.clips.insert(ClipKind::Collision, clip);
        let mut output = AudioOutput::new(mixer, None, bank);
        let config = AudioConfig::default();
        let mut director = AudioDirector::default();
        let mut frame = AudioFrame {
            phase: 2,
            collision: 5.,
            landing_strength: Some(0.),
            ..Default::default()
        };
        for event in director.frame(&frame) {
            output.play_event(&event, &config);
        }
        assert!(output.collision.is_some());
        assert_eq!(output.shock.as_ref().unwrap().volume(), 0.1);
        output.play_event(&AudioEvent::Landing { strength: 50. }, &config);
        assert_eq!(output.shock.as_ref().unwrap().volume(), 0.1);
        output.play_event(&AudioEvent::Retry, &config);
        assert!(output.shock.is_none());
        for (strength, gain) in [(12.5, 0.5), (50., 1.)] {
            output.play_event(&AudioEvent::Landing { strength }, &config);
            assert_eq!(output.shock.as_ref().unwrap().volume(), gain);
            stop_player(&mut output.shock);
        }
        frame.landing_strength = None;
        frame.collision = 0.;
        assert!(director.frame(&frame).is_empty());
    }

    #[test]
    fn collision_voice_requires_both_cooldown_and_an_idle_slot() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Collision, clip.clone());
        bank.clips.insert(ClipKind::Motor, clip);
        let mut output = AudioOutput::new(mixer, None, bank);
        let config = AudioConfig::default();
        let hit = |time_ms| AudioEvent::Collision {
            strength: 5.,
            time_ms,
        };
        output.play_event(&hit(100), &config);
        assert_eq!(output.last_collision, Some(100));
        output.play_event(&hit(2201), &config);
        assert_eq!(output.last_collision, Some(100));
        stop_player(&mut output.collision);
        output.play_event(&hit(2100), &config);
        assert!(output.collision.is_none());
        output.play_event(&hit(2101), &config);
        assert_eq!(output.last_collision, Some(2101));
        output.play_event(&AudioEvent::SteeringCollision { gain: 0.5 }, &config);
        assert!(output.motor.is_none());
        assert_eq!(output.one_shots.len(), 1);
        assert_eq!(output.last_collision, Some(2101));
    }

    #[test]
    fn drift_loop_is_created_and_stopped_on_each_drift_edge() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Drift, clip);
        let mut output = AudioOutput::new(mixer, None, bank);
        let config = AudioConfig::default();

        assert!(output.drift.is_none());
        output.play_event(&AudioEvent::DriftStart, &config);
        assert!(output.drift.is_some());
        output.play_event(&AudioEvent::DriftStop, &config);
        assert!(output.drift.is_none());
        output.play_event(&AudioEvent::DriftStart, &config);
        assert!(output.drift.is_some());
    }

    #[test]
    fn reset_stops_a_drift_player_even_while_drift_is_still_reported() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let mut bank = AudioBank::default();
        bank.clips.insert(
            ClipKind::Drift,
            SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]),
        );
        let mut director = AudioDirector::default();
        let mut output = AudioOutput::new(mixer, None, bank);
        let mut frame = AudioFrame {
            drifting: true,
            phase: 2,
            ..Default::default()
        };
        for event in director.frame(&frame) {
            output.play_event(&event, &AudioConfig::default());
        }
        assert!(output.drift.is_some());
        frame.reset = true;
        for event in director.frame(&frame) {
            output.play_event(&event, &AudioConfig::default());
        }
        assert!(output.drift.is_none());
        frame.reset = false;
        assert_eq!(director.frame(&frame), [AudioEvent::DriftStart]);
    }

    #[test]
    fn live_fx_bus_adjusts_existing_voices_without_removing_the_mixer() {
        let (mixer, mut samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let (effects, bus) = fx_bus(&mixer, samples.channels(), samples.sample_rate());
        let mut output = AudioOutput::new(effects.clone(), None, AudioBank::default());
        output.fx_bus = Some(bus);
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
        let mut config = AudioConfig {
            fx_enabled: false,
            ..Default::default()
        };
        output.apply_config(&config);
        assert!(samples.by_ref().take(128).all(|sample| sample == 0.));
        let voice = new_loop_player(&effects, &clip);
        voice.set_volume(1.0);
        assert!(samples.by_ref().take(128).all(|sample| sample == 0.));
        config.fx_enabled = true;
        config.fx_volume = 0.5;
        output.apply_config(&config);
        assert!(samples.by_ref().take(256).any(|sample| sample == 0.25));
    }

    #[test]
    fn spaced_road_sound_uses_non_looping_interval_schedule() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8000]);
        let mut bank = AudioBank::default();
        bank.road_configs.push(RoadSoundConfig {
            name: "gravel".into(),
            filename: "gravel".into(),
            spacing: true,
            spacing_len: 1.0,
            volume0: 0.0,
            volume100: 100.0,
        });
        bank.road_clips.insert("gravel".into(), clip.clone());
        let mut output = AudioOutput::new(mixer, None, bank);
        let config = AudioConfig {
            road_sound: true,
            ..AudioConfig::default()
        };
        let frame = |time_ms| AudioFrame {
            time_ms,
            speed: 5.0,
            road_sound: Some("gravel".into()),
            ..AudioFrame::default()
        };

        output.update_road(&frame(0), &config, config.fx_gain());
        assert!(output.road.is_some());
        let audible = samples.take(16_000).filter(|sample| *sample > 0.).count();
        assert!((1..=8000).contains(&audible), "first clip plays once");
        output.update_road(&frame(1_000), &config, config.fx_gain());
        assert!(output.road.is_none());
        output.update_road(&frame(1_999), &config, config.fx_gain());
        assert!(output.road.is_none());
        output.update_road(&frame(2_000), &config, config.fx_gain());
        assert!(output.road.is_some());
        assert_eq!(road_spacing_interval_ms(&clip, 5.0), 1_000.0);
        assert_eq!(
            road_spacing_interval_ms(&clip, 0.5),
            1_048_576.0 / 8000.0 * 1_000.0
        );
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn original_pet_cues_resolve_and_decode_without_a_device() {
        let pack = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
        let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
        let (mixer, _samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let mut engine = AudioEngine::headless(AudioConfig::default());
        engine.output = Some(AudioOutput::new(mixer, None, AudioBank::default()));
        engine.load_pet_cues(&mut client, "dog1");
        let bank = &engine.output.as_ref().unwrap().bank;
        assert!(bank.clip(ClipKind::PetJump).is_some());
    }

    #[test]
    fn pet_cues_share_one_voice_and_retry_clears_it() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 80]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::PetJump, clip);
        let mut output = AudioOutput::new(mixer, None, bank);
        output.play_pet_cues(&[1, 1, 1], 0.);
        assert!(output.pet.is_none());
        output.play_pet_cues(&[1, 2, 2], 1.);
        assert!(output.pet.is_none());
        output.play_pet_cues(&[1, 3, 1, 1, 4, 1], 2.);
        assert_eq!(output.pet.as_ref().unwrap().volume(), 1.);
        output.play_event(&AudioEvent::Retry, &AudioConfig::default());
        assert!(output.pet.is_none());
        output.play_pet_cues(&[2, 1, 1], 0.5);
        assert_eq!(output.pet.as_ref().unwrap().volume(), 0.5);
        output.set_paused(true);
        assert!(output.pet.is_none());
    }

    #[test]
    fn pausing_stops_countdown_one_shots_without_changing_other_one_shots() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 80]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Countdown, clip.clone());
        bank.clips.insert(ClipKind::Go, clip.clone());
        bank.clips.insert(ClipKind::Lap, clip);
        let mut output = AudioOutput::new(mixer, None, bank);

        output.play_clip(ClipKind::Countdown, 1.);
        output.play_clip(ClipKind::Go, 1.);
        output.play_clip(ClipKind::Lap, 1.);
        assert_eq!(output.countdown_one_shots.len(), 2);
        assert_eq!(output.one_shots.len(), 1);

        output.set_paused(true);
        assert!(output.countdown_one_shots.is_empty());
        assert_eq!(output.one_shots.len(), 1);
        output.set_paused(false);
        assert!(output.countdown_one_shots.is_empty());
        assert_eq!(output.one_shots.len(), 1);
    }

    #[test]
    fn transforming_prefers_exact_engine_and_falls_back_to_generic() {
        let entries = strings(&[
            "sound_/fx/kart/transforming.ogg",
            "sound_/fx/kart/engine_12/transforming.ogg",
            "sound_/fx/kart/engine_12_rudolf/transforming.ogg",
        ]);
        for (engine, expected) in [("12", 1), ("12_rudolf", 2), ("9", 0)] {
            let paths = state_audio_paths(&entries, engine);
            assert_eq!(paths[3].1.as_ref(), Some(&entries[expected]));
        }
        assert!(state_audio_paths(&[], "12")[3].1.is_none());
    }

    #[test]
    fn state_voices_hold_edges_stop_on_unlock_focus_pause_reset_and_finish() {
        let (mixer, mut samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.1; 80]);
        let mut bank = AudioBank::default();
        for kind in [
            ClipKind::Draft,
            ClipKind::SlipStream,
            ClipKind::Pressed,
            ClipKind::Transforming,
            ClipKind::Magnet,
        ] {
            bank.clips.insert(kind, clip.clone());
        }
        let mut engine = AudioEngine::headless(AudioConfig::default());
        engine.output = Some(AudioOutput::new(mixer, None, bank));
        let mut frame = AudioFrame {
            phase: 2,
            slipstream_charging: true,
            pressed: true,
            transforming: true,
            magnets: vec![(0, 7, 1), (0, 8, 2)],
            ..Default::default()
        };
        engine.update(&frame);
        let voices = &engine.output.as_ref().unwrap().states;
        assert_eq!(voices.vehicle.len(), 3);
        assert_eq!(voices.vehicle[&ClipKind::Pressed].volume(), 1.4);
        assert_eq!(voices.vehicle[&ClipKind::Transforming].volume(), 1.);
        assert_eq!(voices.magnets.len(), 2);
        for _ in 0..500 {
            let _ = samples.next();
        }
        engine.update(&frame);
        let voices = &engine.output.as_ref().unwrap().states;
        assert!(!voices.vehicle[&ClipKind::SlipStream].empty());
        assert!(voices.vehicle[&ClipKind::Pressed].empty());
        assert!(voices.vehicle[&ClipKind::Transforming].empty());
        assert!(voices.magnets.values().all(Player::empty));
        frame.slipstream_charging = false;
        frame.draft_active = true;
        frame.pressed = false;
        frame.transforming = false;
        frame.magnets.remove(0);
        engine.update(&frame);
        for _ in 0..500 {
            let _ = samples.next();
        }
        engine.update(&frame);
        let voices = &engine.output.as_ref().unwrap().states;
        assert_eq!(voices.vehicle.len(), 1);
        assert!(voices.vehicle[&ClipKind::Draft].empty());
        assert_eq!(voices.magnets.len(), 1);
        assert!(voices.magnets[&(0, 8, 2)].empty());
        frame.focus = 2;
        engine.update(&frame);
        assert!(!engine.output.as_ref().unwrap().states.magnets[&(0, 8, 2)].empty());
        let stopped = |engine: &AudioEngine| {
            let voices = &engine.output.as_ref().unwrap().states;
            assert!(voices.vehicle.is_empty() && voices.magnets.is_empty());
        };
        frame.draft_active = false;
        frame.magnets.clear();
        engine.update(&frame);
        let voices = &engine.output.as_ref().unwrap().states;
        assert!(voices.magnets.is_empty());
        assert!(!voices.vehicle[&ClipKind::Draft].empty());
        for _ in 0..500 {
            let _ = samples.next();
        }
        engine.update(&frame);
        stopped(&engine);
        frame.slipstream_charging = true;
        frame.magnets.push((0, 9, 2));
        engine.update(&frame);
        engine.set_paused(true);
        stopped(&engine);
        engine.update(&frame);
        assert_eq!(engine.output.as_ref().unwrap().states.magnets.len(), 1);
        frame.reset = true;
        engine.update(&frame);
        stopped(&engine);
        frame.reset = false;
        engine.update(&frame);
        engine.reset();
        stopped(&engine);
        engine.update(&frame);
        frame.phase = 4;
        engine.update(&frame);
        stopped(&engine);
    }

    #[test]
    fn draft_one_shot_finishes_after_expiry_and_does_not_restart_on_resume() {
        let (mixer, mut samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.1; 80]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Draft, clip);
        let mut audio = AudioEngine::headless(AudioConfig::default());
        audio.output = Some(AudioOutput::new(mixer, None, bank));
        let mut frame = AudioFrame {
            phase: 2,
            draft_active: true,
            ..Default::default()
        };
        audio.update(&frame);
        audio.set_paused(true);
        audio.update(&frame);
        let draft_voice = |audio: &AudioEngine| {
            audio
                .output
                .as_ref()
                .unwrap()
                .states
                .vehicle
                .get(&ClipKind::Draft)
                .map(Player::empty)
        };
        assert_eq!(draft_voice(&audio), None);

        frame.draft_active = false;
        audio.update(&frame);
        frame.draft_active = true;
        audio.update(&frame);
        assert_eq!(draft_voice(&audio), Some(false));
        frame.draft_active = false;
        audio.update(&frame);
        assert_eq!(draft_voice(&audio), Some(false));
        for _ in 0..500 {
            let _ = samples.next();
        }
        audio.update(&frame);
        assert_eq!(draft_voice(&audio), None);
    }

    #[test]
    #[ignore = "set OPENKART_P3563_DATA to the CN client"]
    fn local_pack_vehicle_state_audio_decodes() {
        let path = std::env::var("OPENKART_P3563_DATA").unwrap();
        let mut client = Client::open(std::path::Path::new(&path)).unwrap();
        for engine in ["12", "9"] {
            let bank = EncodedBank::read(&mut client, "village_R01", engine, 9).decode();
            for kind in [
                ClipKind::Draft,
                ClipKind::SlipStream,
                ClipKind::Pressed,
                ClipKind::Transforming,
            ] {
                let clip = bank.clip(kind).unwrap();
                println!("{engine} {kind:?} {:?}", clip.total_duration());
                assert!(clip.clone().any(|sample| sample.abs() > 0.001));
            }
        }
    }

    #[test]
    fn observer_motor_changes_to_the_admitted_vehicle_and_back() {
        let (mixer, mut samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip =
            |value| SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![value; 128]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Motor, clip(0.5));
        let mut output = AudioOutput::new(mixer, None, bank);
        output.observed_motors.insert(1, clip(-0.5));
        let config = AudioConfig::default();
        for (focus, polarity) in [(0, 1.0), (1, -1.0), (0, 1.0)] {
            output.update_frame(
                &AudioFrame {
                    spectating: true,
                    focus,
                    speed: 64.,
                    ..Default::default()
                },
                &config,
            );
            // Rodio applies stop and volume every 5 ms. Render a 16 ms tick
            // at 8 kHz, then check the entire next block for one motor only.
            samples.by_ref().take(128).for_each(drop);
            for _ in 0..32 {
                let value = samples.next().expect("selected motor samples");
                let expected = polarity * 0.5 * MOTOR_MIX;
                assert!(
                    (value - expected).abs() < 1e-5,
                    "seat {focus} mixed {value}, expected {expected}"
                );
            }
        }
    }

    #[test]
    fn propulsion_owns_each_sound_until_its_state_changes() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
        let mut bank = AudioBank::default();
        for kind in [
            ClipKind::Boost(3),
            ClipKind::DualReady,
            ClipKind::DualBoost,
            ClipKind::Charger,
            ClipKind::Exceed,
        ] {
            bank.clips.insert(kind, clip.clone());
        }
        let mut output = AudioOutput::new(mixer, None, bank);
        let mut frame = AudioFrame {
            boost_state: 4,
            dual_boost: 6,
            charger: true,
            exceed: true,
            ..AudioFrame::default()
        };
        output.update_propulsion(&frame, 1.);
        assert!(output.boost.is_some() && output.charger.is_some() && output.exceed.is_some());
        assert_eq!(output.dual_mode, 1);
        frame.boost_state = 10;
        frame.dual_boost = 4;
        output.update_propulsion(&frame, 1.);
        assert_eq!(output.dual_mode, 3);
        output.update_propulsion(&AudioFrame::default(), 1.);
        assert!(output.boost.is_none() && output.charger.is_none() && output.exceed.is_none());
        assert!(output.dual.is_none());
    }

    #[test]
    fn result_music_replaces_track_music_with_fx_disabled() {
        let (mixer, mut samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip =
            |value| SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![value; 80]);
        let mut bank = AudioBank {
            bgm: vec![("test".into(), BgmTrack::Ready(clip(0.1)))],
            selected_bgm: Some(0),
            ..AudioBank::default()
        };
        bank.clips.insert(ClipKind::Win, clip(0.25));
        bank.clips.insert(ClipKind::Lose, clip(0.5));
        let mut output = AudioOutput::new(mixer, None, bank);
        let config = AudioConfig {
            fx_enabled: false,
            ..AudioConfig::default()
        };
        output.play_event(
            &AudioEvent::ResultMusic(FinishOutcome::MissedTarget),
            &config,
        );
        let rendered: Vec<_> = samples.by_ref().take(240).collect();
        assert!(rendered.contains(&(0.5 * config.bgm_gain())));
        assert!(!rendered.contains(&(0.1 * config.bgm_gain())));
        assert!(output.bgm.as_ref().unwrap().empty());
        assert!(output.finish.is_none());
    }

    #[test]
    fn result_music_uses_unique_available_cues_and_reports_fallback() {
        let win = FinishOutcome::BeatTarget;
        let exact = "sound_/bgm/main/game_win.ogg".to_string();
        let numbered = "sound_/bgm/main/008_win.ogg".to_string();
        let mut paths = vec![exact.clone(), numbered.clone()];
        let mut issues = Vec::new();
        assert_eq!(
            result_music_path(&paths, true, win, &mut issues),
            Some(numbered.clone())
        );
        assert_eq!(
            result_music_path(&paths, false, win, &mut issues),
            Some(exact.clone())
        );
        assert!(issues.is_empty());
        paths.push("sound_/bgm/main/008_other.ogg".into());
        assert_eq!(
            result_music_path(&paths, true, win, &mut issues),
            Some(exact.clone())
        );
        assert!(issues[0].contains("ambiguous"));
        assert!(issues[1].contains("using"));
        issues.clear();
        assert!(result_music_path(&[exact], true, win, &mut issues).is_some());
        assert!(issues[0].contains("unavailable"));
        assert!(
            result_music_path(&paths, true, FinishOutcome::MissedTarget, &mut issues).is_none()
        );
        assert!(issues.last().unwrap().contains("no unique"));
    }

    #[test]
    fn missing_result_music_stops_the_track_bgm() {
        let (mixer, mut samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.1; 80]);
        let mut output = AudioOutput::new(
            mixer,
            None,
            AudioBank {
                bgm: vec![("test".into(), BgmTrack::Ready(clip))],
                selected_bgm: Some(0),
                ..AudioBank::default()
            },
        );
        output.bgm.as_ref().unwrap().set_volume(1.0);
        let config = AudioConfig::default();
        output.play_event(
            &AudioEvent::ResultMusic(FinishOutcome::MissedTarget),
            &config,
        );
        assert!(output.bgm.is_none());
        assert!(!samples.by_ref().take(80).any(|sample| sample != 0.0));
    }

    #[test]
    fn race_music_keeps_playing_when_race_audio_is_paused() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.25; 80]);
        let mut output = AudioOutput::new(
            mixer,
            None,
            AudioBank {
                bgm: vec![("test".into(), BgmTrack::Ready(clip))],
                selected_bgm: Some(0),
                ..AudioBank::default()
            },
        );
        output.bgm.as_ref().unwrap().set_volume(1.0);
        output.set_paused(true);
        assert!(!output.bgm.as_ref().unwrap().is_paused());
    }

    #[test]
    fn result_phase_stops_race_loops() {
        let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 80]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Motor, clip.clone());
        bank.clips.insert(ClipKind::Drift, clip.clone());
        bank.road_configs.push(RoadSoundConfig {
            name: "road".into(),
            filename: "road".into(),
            spacing: false,
            spacing_len: 5.0,
            volume0: 100.0,
            volume100: 100.0,
        });
        bank.road_clips.insert("road".into(), clip);
        let mut engine = AudioEngine {
            config: AudioConfig {
                road_sound: true,
                ..AudioConfig::default()
            },
            director: AudioDirector::default(),
            output: Some(AudioOutput::new(mixer, None, bank)),
            status: AudioStatus::Active,
            missing_optional: Vec::new(),
            course: None,
        };
        engine.update(&AudioFrame {
            phase: 2,
            drifting: true,
            road_sound: Some("road".into()),
            ..AudioFrame::default()
        });
        let output = engine.output.as_ref().unwrap();
        assert!(output.motor.is_some());
        assert!(output.drift.is_some());
        assert!(output.road.is_some());

        engine.update(&AudioFrame {
            phase: 4,
            drifting: true,
            road_sound: Some("road".into()),
            ..AudioFrame::default()
        });
        let output = engine.output.as_ref().unwrap();
        assert!(output.motor.is_none());
        assert!(output.drift.is_none());
        assert!(output.road.is_none());
    }

    #[test]
    fn audio_frame_reads_observation_fields() {
        let mut obs = FrameObservation::default();
        obs.speed_kmh = 185.0;
        obs.countdown_step = 2;
        obs.phase = 1;
        obs.lap = 2;
        obs.finished = false;
        let frame = AudioFrame::from_observation(&obs, 3);
        assert_eq!(frame.speed_kmh, 185.0);
        assert_eq!(frame.countdown_step, 2);
        assert_eq!(frame.phase, 1);
        assert_eq!(frame.lap, 2);
        assert_eq!(frame.total_laps, 3);
        assert!(!frame.paused);
    }

    #[test]
    fn headless_engine_is_inert_and_safe_to_update_pause_reset_and_stop() {
        let mut engine = AudioEngine::headless(AudioConfig::default());
        assert_eq!(engine.status(), &AudioStatus::Headless);
        assert!(!engine.has_output());
        let mut frame = AudioFrame {
            speed: 120.0,
            speed_kmh: 210.0,
            drifting: true,
            boost_state: 1,
            collision: 20.0,
            countdown_step: 4,
            phase: 2,
            lap: 2,
            total_laps: 3,
            ..AudioFrame::default()
        };
        engine.update(&frame);
        frame.reset = true;
        frame.paused = true;
        engine.update(&frame);
        engine.set_paused(true);
        engine.set_paused(false);
        engine.reset();
        assert_eq!(engine.status(), &AudioStatus::Headless);
        engine.stop();
        assert_eq!(engine.status(), &AudioStatus::Headless);
        assert!(!engine.has_output());
    }

    #[test]
    #[ignore = "set OPENKART_TEST_PACK to a local Data pack"]
    fn local_pack_audio_bank_resolves_and_decodes() {
        let pack = std::env::var("OPENKART_TEST_PACK").expect("set OPENKART_TEST_PACK");
        let track = std::env::var("OPENKART_TEST_TRACK").unwrap_or_else(|_| "village_R01".into());
        let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
        let encoded = EncodedBank::read(&mut client, &track, "", 0);
        for (kind, path, _) in &encoded.clips {
            if matches!(kind, ClipKind::Win | ClipKind::Lose) {
                eprintln!("{kind:?}={path}");
            }
        }
        let mut bank = encoded.decode();
        bank.validate_minimum(&AudioConfig::default(), &track);
        assert!(bank.issues.is_empty(), "{pack}: {:?}", bank.issues);
        assert_eq!(decoded_tracks(&bank), 1);
        if client.is_p3563() {
            assert!(bank.clip(ClipKind::FinishCount).is_some());
        }
        for kind in [ClipKind::WrongWay, ClipKind::Win, ClipKind::Lose] {
            assert!(bank.clip(kind).is_some(), "{pack}: missing {kind:?}");
        }
        assert!(!bank.road_configs.is_empty());
        assert!(!bank.road_clips.is_empty());
    }

    #[test]
    #[ignore = "set OPENKART_P3563_DATA to the CN client"]
    fn pack_item_cues_survive_preload_and_produce_audio_without_a_device() -> Result<(), String> {
        let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
        let mut client = Client::open(std::path::Path::new(&path))?;
        use crate::item_media::{Purpose, RaceItems};
        let mut items = RaceItems::all_item_cues(&mut client)?.media;
        let room = RaceItems::field_for_kart(
            &mut client,
            "desert_I01",
            1555,
            2,
            &[[0.; 3]],
            true,
            Purpose::Display,
        )?;
        assert!(room.media.opening_slot);
        assert!(!items.opening_slot);
        items.sounds.insert(
            "opening-slot".into(),
            room.media.sounds["opening-slot"].clone(),
        );
        let bytes = client
            .find(&items.sounds["magnet"])?
            .ok_or("missing magnet sample")?;
        let stream = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(bytes))
            .map_err(|e| e.to_string())?;
        assert!(!stream
            .comment_hdr
            .comment_list
            .iter()
            .any(|(key, _)| key.to_ascii_uppercase().starts_with("LOOP")));
        let test_output = || rodio::mixer::mixer(2.try_into().unwrap(), 44100.try_into().unwrap());
        let (mixer, _) = test_output();
        let mut engine = AudioEngine {
            config: AudioConfig::default(),
            director: AudioDirector::default(),
            output: Some(AudioOutput::new(mixer, None, AudioBank::default())),
            status: AudioStatus::Active,
            missing_optional: Vec::new(),
            course: None,
        };
        engine.load_item_cues(&mut client, &items);
        assert!(
            engine.missing_optional.is_empty(),
            "{:?}",
            engine.missing_optional
        );
        assert_eq!(
            engine.output.as_ref().unwrap().bank.map_clips.len(),
            items.sounds.len() - 1
        );
        for cue in [
            "eaten",
            "waterFly-warn",
            "waterFly-hit:target",
            "waterFly-escape:target",
            "waterBomb",
            "waterBomb-set",
            "waterBomb-hit:target",
            "rocket-warn",
            "rocket-hit",
            "rocket-small",
            "rocket-guard:target",
            "ufo:owner",
            "ufo:target",
            "ufo-headband:target",
            "mine-eat:target",
            "forceZone-eatBonus:target",
            "magnet",
            "angel",
            "shield-guard:owner",
            "infectedWaterFly-post:target",
            "waterbombFly-countdown:target",
            "waterbombFly-set:target",
            "lockdownRocket-countdown",
            "lockdownRocket-sub:target",
            "sirenShield-siren",
            "scanning-hit:target",
            "waterMine-explode",
            "thunderbolt-warn:target",
        ] {
            assert!(items.sounds.contains_key(cue), "missing {cue}");
        }
        let mut checked = std::collections::BTreeSet::new();
        for (index, (cue, path)) in items.sounds.iter().enumerate() {
            if !checked.insert(path) {
                continue;
            }
            // Isolate the mix so a previous voice cannot mask an empty cue.
            let (mixer, samples) = test_output();
            engine.output.as_mut().unwrap().mixer = mixer;
            let phase = if cue == "opening-slot" { 1 } else { 2 };
            engine.play_map_item_cues(phase, &[(u32::MAX, index as u32)]);
            let output = engine.output.as_mut().unwrap();
            if cue == "magnet" {
                assert!(output.one_shots.is_empty());
                let frame = AudioFrame {
                    magnets: vec![(0, 1, 1)],
                    ..Default::default()
                };
                output.states.update(&frame, &output.mixer, &output.bank);
                let voice = output.states.magnets.remove(&(0, 1, 1)).unwrap();
                println!(
                    "magnet duration {:?}",
                    output.bank.clip(ClipKind::Magnet).unwrap().total_duration()
                );
                voice.detach();
            } else {
                output.one_shots.pop().unwrap().detach();
            }
            let peak = samples
                .take(44_100 * 2 * 10)
                .map(f32::abs)
                .fold(0.0_f32, f32::max);
            assert!(peak > 0.001, "{cue} is silent ({path})");
        }
        let timer = items
            .sounds
            .keys()
            .position(|cue| cue == "waterbombFly-countdown:target")
            .unwrap();
        engine.play_map_item_cues(2, &[(u32::MAX, timer as u32); 2]);
        assert_eq!(engine.output.as_ref().unwrap().one_shots.len(), 2);
        println!(
            "Mixed {} distinct clips across {} item cues",
            checked.len(),
            items.sounds.len()
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires a real audio output device and OPENKART_TEST_PACK"]
    fn local_pack_engine_opens_output_when_requested() {
        let pack = std::env::var("OPENKART_TEST_PACK").expect("set OPENKART_TEST_PACK");
        let track = std::env::var("OPENKART_TEST_TRACK").unwrap_or_else(|_| "village_R01".into());
        let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
        let mut engine = AudioEngine::open(
            Some(EncodedBank::read(&mut client, &track, "", 0).decode()),
            &track,
            AudioConfig::default(),
        );
        assert_eq!(engine.status(), &AudioStatus::Active);
        assert!(engine.has_output());
        engine.stop();
        assert!(!engine.has_output());
    }

    #[test]
    fn one_finish_event_drives_results_rider_and_cue_through_delayed_frames() {
        use crate::host::session::{results_from_actions, SimulationClock};
        use openkart_race_engine::{finish_test_fixture::Rider, HeadlessRaceHost};
        use openkart_race_hud::{
            finish::{FinishPresentation, FinishStage},
            AttributeKind, DisplayLayout, HudInput, HudStyle, OverlayNodes, PackNodes, RaceHud,
        };

        let mut host = HeadlessRaceHost::new();
        let session = host.simulation_begin().unwrap();
        let race = host
            .race_lifecycle_create(session, &[72_000.], true)
            .unwrap();
        let mut tick = |time, lap| {
            host.race_lifecycle_command(session, race, 2, &[time, lap, lap, 3., 3.])
                .unwrap()
        };
        for time in [0., 1_000., 2_000., 3_000., 24_000., 45_000.] {
            tick(
                time,
                if time >= 45_000. {
                    3.
                } else if time >= 24_000. {
                    2.
                } else {
                    1.
                },
            );
        }
        let finish_time = 67_230.;
        let event = tick(finish_time, 4.);
        assert!(event[16..].chunks_exact(5).any(|action| action[0] == 8.));
        let won = event[16..]
            .chunks_exact(5)
            .find(|action| action[0] == 10.)
            .unwrap()[1]
            != 0.;
        // The resident driver consumes the finish action and enters phase 3.
        let finish = host.race_lifecycle_command(session, race, 5, &[]).unwrap();
        assert_eq!(finish[1], 3.);

        let mut rider = Rider::new(1);
        rider.advance(66_000, None);
        assert_eq!(rider.advance(finish_time as u32, Some(won)), (12, 22.));

        let (mixer, mut samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8_000.try_into().unwrap());
        let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 72_000]);
        let mut bank = AudioBank::default();
        bank.clips.insert(ClipKind::Win, clip);
        bank.clips.insert(
            ClipKind::Finish,
            SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 400]),
        );
        let mut audio = AudioEngine {
            config: AudioConfig::default(),
            director: AudioDirector::default(),
            output: Some(AudioOutput::new(mixer, None, bank)),
            status: AudioStatus::Active,
            missing_optional: Vec::new(),
            course: None,
        };
        let mut presentation = FinishPresentation::default();
        presentation.stage_finish_event();
        let mut hud = RaceHud::new(
            HudStyle::Classic,
            PackNodes {
                finish_panel: Some(1),
                result_panel: Some(2),
                result_time: [Some(3), Some(4), Some(5)],
                ..PackNodes::default()
            },
            OverlayNodes::default(),
            Vec::new(),
        );
        let layout = DisplayLayout::from_metrics([800, 600], 1., [800., 600.], true);
        let visible = |plan: &openkart_race_hud::HudFramePlan, node| {
            plan.patches.iter().any(|patch| {
                patch.node == node && patch.kind == AttributeKind::Visible && patch.value == "true"
            })
        };
        let mut input = HudInput {
            phase: 3,
            finished: true,
            lap: 3,
            total_laps: 3,
            ..HudInput::default()
        };
        assert!(visible(&hud.plan(&input, &layout).unwrap(), 1));
        audio.update(&AudioFrame {
            phase: 3,
            finished: true,
            finish_outcome: Some(FinishOutcome::BeatTarget),
            ..AudioFrame::default()
        });
        assert!(!presentation.presented(FinishStage::Finish, false, audio.result_music_complete()));
        assert!(
            samples
                .by_ref()
                .take(800)
                .filter(|sample| *sample > 0.)
                .count()
                > 400
        );
        assert!(audio
            .output
            .as_ref()
            .unwrap()
            .finish
            .as_ref()
            .unwrap()
            .empty());

        audio.set_paused(true);
        assert!(presentation
            .stage_frame(false, 25_000., SimulationClock::MAX_FRAME_ADVANCE_MS)
            .is_none());
        assert!(!audio.result_music_complete());
        let mut now = finish_time;
        let mut saw_results = false;
        let mut lifecycle_complete = false;
        let mut tick = |time| {
            host.race_lifecycle_command(session, race, 2, &[time, 4., 4., 3., 3.])
                .unwrap()
        };
        let budget = SimulationClock::MAX_FRAME_ADVANCE_MS;
        for frame in 1..=81 {
            let wall_delta = if frame == 1 { 25_000. } else { 100. };
            let step = presentation.stage_frame(true, wall_delta, budget).unwrap();
            assert_eq!(step, if frame == 1 { 500. } else { 100. });
            // A failed surface submission retries the staged pose and uses no extra time.
            assert!(presentation.stage_frame(true, wall_delta, budget).is_none());
            now += step;
            let life = tick(now);
            input.phase = life[1] as u32;
            let actions = &life[16..];
            let result = results_from_actions(actions);
            input.results = result.or(input.results);
            let pose = rider.advance(now as u32, None);
            let finish_elapsed_ms = now - finish_time;
            if finish_elapsed_ms == 6_200. {
                assert_eq!(
                    pose,
                    (12, 22.),
                    "alternate finish motion still runs after six seconds"
                );
            } else if finish_elapsed_ms == 6_400. {
                assert_eq!(
                    pose,
                    (3, 10.),
                    "rider returns to idle after the finish motion"
                );
            }
            let plan = hud.plan(&input, &layout).unwrap();
            if let Some(result) = result {
                assert_eq!(result.finish_ms, 64_230.);
                assert!(visible(&plan, 2));
                assert!(plan
                    .patches
                    .iter()
                    .any(|patch| patch.node == 4 && patch.value == "04"));
                saw_results = true;
            }
            lifecycle_complete |= actions.chunks_exact(5).any(|action| action[0] == 14.);
            assert_eq!(lifecycle_complete, finish_elapsed_ms > 8_000.);
            audio.update(&AudioFrame {
                phase: input.phase,
                finished: true,
                ..AudioFrame::default()
            });
            assert!(!presentation.presented(
                FinishStage::from_race(true, input.phase),
                lifecycle_complete,
                audio.result_music_complete()
            ));
            samples.by_ref().take(800).for_each(drop);
        }
        assert!(saw_results && lifecycle_complete);
        assert!(!audio.result_music_complete());
        let remainder = samples
            .by_ref()
            .take(16_000)
            .filter(|sample| *sample > 0.)
            .count();
        assert!(
            remainder > 0 && remainder <= 8_000,
            "only the tail of one cue remains"
        );
        assert!(audio.result_music_complete());
        assert!(presentation.presented(FinishStage::Results, lifecycle_complete, true));
        audio.stop();
        assert_eq!(audio.status(), &AudioStatus::Stopped);
    }

    #[test]
    fn unavailable_device_or_missing_audio_degrades_without_panicking() {
        let mut bank = AudioBank::default();
        bank.validate_minimum(&AudioConfig::default(), "test_R01");
        assert!(bank.issues.iter().any(|err| err.contains(FINISH_CUE_PATH)));
        assert!(!bank.has_audio());
        assert!(decode_clip("sound_/bad.flac", b"broken".to_vec())
            .err()
            .unwrap()
            .contains("sound_/bad.flac"));
        assert!(bank.clip(ClipKind::Motor).is_none());
        assert!(bank.road_config("missing").is_none());
        // Headless remains inert even when runtime preferences change.
        let mut engine = AudioEngine::headless(AudioConfig {
            bgm_enabled: false,
            fx_enabled: false,
            road_sound: false,
            ..AudioConfig::default()
        });
        engine.update(&AudioFrame::default());
        assert_eq!(engine.status(), &AudioStatus::Headless);
    }

    fn decoded_tracks(bank: &AudioBank) -> usize {
        bank.bgm
            .iter()
            .filter(|(_, track)| matches!(track, BgmTrack::Ready(_)))
            .count()
    }

    #[test]
    fn cancelled_scene_discards_the_pending_bank() {
        let encoded = EncodedBank {
            clips: vec![(ClipKind::Countdown, "number.wav".into(), test_wave())],
            ..Default::default()
        };
        let result = EncodedBank::decode_during(Some(encoded), || Err::<(), _>("closed".into()));
        assert_eq!(result.err().as_deref(), Some("closed"));
        let (_, bank) = EncodedBank::decode_during(None, || Ok(())).unwrap();
        assert!(bank.is_none());
    }

    #[test]
    fn parallel_decode_reports_broken_music_and_keeps_the_first_beep() {
        let mut encoded = EncodedBank::default();
        encoded
            .bank
            .bgm
            .push(("bad.ogg".into(), BgmTrack::Encoded(vec![0])));
        encoded
            .clips
            .push((ClipKind::Countdown, "number.wav".into(), test_wave()));
        let (_, bank) = EncodedBank::decode_during(Some(encoded), || Ok(())).unwrap();
        let mut bank = bank.unwrap();
        assert!(bank.bgm.is_empty());
        bank.shuffle_bgm();
        assert_eq!(bank.issues.len(), 1);
        assert!(bank.issues[0].contains("bad.ogg"));
        let (mixer, _samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let mut output = AudioOutput::new(mixer, None, bank);
        output.play_event(&AudioEvent::CountdownBeep, &AudioConfig::default());
        assert_eq!(output.countdown_one_shots.len(), 1);
    }

    #[test]
    fn parallel_decode_leaves_other_tracks_encoded_and_retry_reuses_pcm() {
        let mut encoded = EncodedBank::default();
        for index in 0..6 {
            encoded
                .bank
                .bgm
                .push((format!("{index}.wav"), BgmTrack::Encoded(test_wave())));
        }
        let (_, bank) = EncodedBank::decode_during(Some(encoded), || Ok(())).unwrap();
        let mut bank = bank.unwrap();
        assert_eq!(decoded_tracks(&bank), 1);
        bank.bgm
            .retain(|(_, track)| matches!(track, BgmTrack::Ready(_)));
        bank.selected_bgm = Some(0);
        let (mixer, _samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let mut output = AudioOutput::new(mixer, None, bank);
        for _ in 0..2 {
            output.play_event(&AudioEvent::Retry, &AudioConfig::default());
            assert!(output.bgm.is_some());
            assert_eq!(decoded_tracks(&output.bank), 1);
            assert!(output.bank.issues.is_empty());
        }
    }

    #[test]
    fn six_tracks_decode_only_on_first_selection() {
        let mut bank = AudioBank {
            bgm: (0..6)
                .map(|i| (format!("{i}.wav"), BgmTrack::Encoded(test_wave())))
                .collect(),
            ..Default::default()
        };
        for (index, expected) in [(4, 1), (4, 1), (1, 2), (4, 2), (1, 2)] {
            bank.select_bgm(|count| {
                assert_eq!(count, 6);
                index
            });
            assert_eq!(bank.selected_bgm, Some(index));
            assert_eq!(bank.current_bgm().unwrap().clone().count(), 4);
            assert_eq!(decoded_tracks(&bank), expected);
            assert!(bank.issues.is_empty());
        }
    }

    #[test]
    fn corrupt_music_reports_the_path_and_redraws_without_replacement() {
        let mut bank = AudioBank {
            bgm: vec![
                ("bad.ogg".into(), BgmTrack::Encoded(vec![0])),
                ("good.wav".into(), BgmTrack::Encoded(test_wave())),
            ],
            ..Default::default()
        };
        bank.select_bgm(|_| 0);
        assert_eq!(bank.issues.len(), 1);
        assert!(bank.issues[0].contains("bad.ogg"));
        assert_eq!(bank.bgm.len(), 1);
        assert!(bank.current_bgm().is_some());
        bank.shuffle_bgm();
        assert!(bank.current_bgm().is_some());
        assert_eq!(bank.issues.len(), 1);
    }

    #[test]
    fn retry_decodes_a_new_track_then_reuses_it() {
        let (mixer, _samples) =
            rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
        let mut output = AudioOutput::new(mixer, None, AudioBank::default());
        // A single candidate makes both retry draws deterministic.
        output
            .bank
            .bgm
            .push(("next.wav".into(), BgmTrack::Encoded(test_wave())));
        for _ in 0..2 {
            output.play_event(&AudioEvent::Retry, &AudioConfig::default());
            assert!(output.bgm.is_some());
            assert_eq!(decoded_tracks(&output.bank), 1);
            assert!(output.bank.issues.is_empty());
        }
    }

    #[test]
    fn no_decodable_music_degrades_without_opening_an_empty_bank() {
        let mut bank = AudioBank {
            bgm: vec![("bad.ogg".into(), BgmTrack::Encoded(vec![]))],
            ..Default::default()
        };
        bank.shuffle_bgm();
        let engine = AudioEngine::from_bank(bank, "test_R01", AudioConfig::default(), |_| {
            panic!("empty bank")
        });
        let AudioStatus::Degraded { assets, .. } = engine.status() else {
            panic!("expected degraded music")
        };
        assert!(assets.iter().any(|issue| issue.contains("bad.ogg")));
        assert!(assets
            .iter()
            .any(|issue| issue.contains("no playable music")));
    }

    fn test_wave() -> Vec<u8> {
        let mut wave = Vec::from(&b"RIFF"[..]);
        wave.extend(44_u32.to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16_u32.to_le_bytes());
        wave.extend(1_u16.to_le_bytes()); // integer PCM
        wave.extend(1_u16.to_le_bytes()); // mono
        wave.extend(8000_u32.to_le_bytes());
        wave.extend(16000_u32.to_le_bytes());
        wave.extend(2_u16.to_le_bytes()); // frame stride
        wave.extend(16_u16.to_le_bytes());
        wave.extend(b"data");
        wave.extend(8_u32.to_le_bytes()); // four samples
        wave.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        wave
    }

    #[test]
    fn truncated_wav_cannot_satisfy_required_bank_validation() {
        let mut wave = test_wave();
        let path = "sound_/fx/etc/race_over.wav";
        assert_eq!(decode_clip(path, wave.clone()).unwrap().count(), 4);
        wave.truncate(wave.len() - 4);
        let error = decode_clip(path, wave.clone()).err().unwrap();
        assert!(error.contains(path), "{error}");

        let mut bank = AudioBank::default();
        let clip = decode_bank_clip(path, wave, &mut bank.issues);
        assert!(clip.is_none());
        let engine = AudioEngine::from_bank(bank, "test_R01", AudioConfig::default(), |_| {
            panic!("an empty bank must not open a device")
        });
        let AudioStatus::Degraded { assets, .. } = engine.status() else {
            panic!("unexpected audio status {:?}", engine.status())
        };
        assert!(assets.iter().any(|issue| issue.contains(path)));
        assert!(assets.iter().any(|issue| issue.contains(FINISH_CUE_PATH)));
    }
}

// Both configurations share internal types. Their display-only methods and
// fields are checked for unused code by the full desktop build.
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]
//! Thin native race host shared by desktop and headless runners over
//! `crates/race-engine`'s real simulation, lifecycle, camera, world, and HUD.
/// Install a process-wide diagnostic sink before starting any host threads.
/// One-shot machine commands count diagnostics without exposing local data.
pub fn install_diagnostic_sink(sink: fn(std::fmt::Arguments<'_>)) {
    let _ = DIAGNOSTICS.set(sink);
}
static DIAGNOSTICS: std::sync::OnceLock<fn(std::fmt::Arguments<'_>)> = std::sync::OnceLock::new();
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        if let Some(sink) = crate::DIAGNOSTICS.get() {
            sink(format_args!($($arg)*));
        } else {
            std::eprintln!($($arg)*);
        }
    }};
}
mod assets;
#[cfg(feature = "desktop")]
pub mod controls;
#[cfg(feature = "desktop")]
mod desktop;
mod discovery;
pub mod host;
mod item_digest;
mod item_media;
mod item_motion;
mod item_tables;
pub mod lessons;
mod loading_text;
pub mod match_rules;
pub mod options;
mod rider_extras;
pub use rider_extras::AwardBonus;
mod selection_stock;
pub mod session;
pub use session::ResultDetail;
pub mod story;
mod world_session;
pub use openkart_race_engine::{ContactEvent, GateEvent};
pub use world_session::{authority, items, DeadRacingPractice, TeamScore};
pub use world_session::{RaceCheckpoint, WorldRecord, WorldSession};
#[cfg(feature = "desktop")]
pub mod viewer;

#[cfg(feature = "desktop")]
pub use controls::{ControlBindings, ControlsConfig, KeyCode, ResolvedControls};
pub use discovery::{ActorPaint, AssetEntry, AssetKind, Catalog, DisplayOrder};
pub use host::cosmetics::list_equipment;
pub use host::{action, AudioFrame, FrameObservation, InputEdge, NativeSession};
#[cfg(feature = "desktop")]
pub use host::{
    AudioAssetPaths, AudioDirector, AudioEngine, AudioEvent, AudioStatus, RoadSoundConfig,
    TrackAudioMetadata, VideoSettings,
};
pub use openkart_race_hud::display_filter::DisplayFilter;
pub use openkart_resources::equipment::{
    catalog::EquipmentSlot, EquipmentItem, ExceedSelection, RaceEquipmentSelection,
};
pub use openkart_resources::parameters::Era;
pub use options::{
    AntialiasingMode, AudioConfig, GhostMode, GhostStatus, RaceMode, Region, SpeedGrade,
    DEFAULT_BGM_VOLUME, DEFAULT_FX_VOLUME,
};

pub use host::session::{RolloutSession, RolloutSnapshot};
#[cfg(feature = "perf-timing")]
pub use openkart_race_engine::perf_timing;
pub use openkart_race_engine::{RolloutFrame, TeamNitroFrame};

pub type HeadlessSession = NativeSession<openkart_race_engine::HeadlessRaceHost>;
use openkart_race_engine::HeadlessRaceHost;
use openkart_resources::{parse_model, parse_track, AssetGraph};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub use openkart_rules::{slipstream::Output as DraftOutput, TICK_MS};
const P872_BASELINE_WARNING: &str = "This legacy pack is using local body settings and the shared speed baseline; exact stock values may differ. Ghosts and best records are disabled. Supply matching authorized JSON with --legacy-stock.";

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<_> = b.chars().collect();
    let mut row: Vec<_> = (0..=b.len()).collect();
    for (i, left) in a.chars().enumerate() {
        let mut diagonal = std::mem::replace(&mut row[0], i + 1);
        for (j, &right) in b.iter().enumerate() {
            let best = (row[j].min(row[j + 1]) + 1).min(diagonal + usize::from(left != right));
            diagonal = std::mem::replace(&mut row[j + 1], best);
        }
    }
    row[b.len()]
}

/// PB access for one race. Explicit challenge files are independent inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Records {
    Disabled,
    ReadOnly(Option<PathBuf>),
    ReadWrite(Option<PathBuf>),
}

/// One pack selection shared by discovery and the first race candidate.
/// Explicit retries open a fresh index even when the directory is unchanged.
pub struct RacePack {
    records: Records,
    // Absent only on the rejected content branch of the legacy probe_story API.
    directory: Option<PathBuf>,
    region: Region,
    prepared: Option<assets::Client<'static>>,
}

impl RacePack {
    pub fn with_records(mut self, records: Records) -> Self {
        self.records = records;
        self
    }

    pub fn effective_region(&self) -> Region {
        self.prepared
            .as_ref()
            .and_then(|client| client.region().parse().ok())
            .unwrap_or(self.region)
    }

    pub fn discover(
        directory: &Path,
        region: Region,
        progress: &mut dyn FnMut(&str),
    ) -> Result<(Self, Catalog), String> {
        Self::discover_for_race(directory, region, None, progress)
    }

    /// A confirmed triple needs only a selection catalog (canonical IDs,
    /// laps, grades and colors). Pass None for listings or additional lookups.
    /// Unconfirmed selectors always get the complete searchable catalog.
    pub fn discover_for_race(
        directory: &Path,
        region: Region,
        selectors: Option<[&str; 3]>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<(Self, Catalog), String> {
        Self::discover_selection(directory, region, selectors, false, progress)
    }

    /// Keep full catalog archive validation when selectors include inherited
    /// defaults, even if all three IDs can skip localized name lookup.
    pub fn discover_with_defaults(
        directory: &Path,
        region: Region,
        selectors: Option<[&str; 3]>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<(Self, Catalog), String> {
        Self::discover_selection(directory, region, selectors, true, progress)
    }

    fn discover_selection(
        directory: &Path,
        region: Region,
        selectors: Option<[&str; 3]>,
        validate_siblings: bool,
        progress: &mut dyn FnMut(&str),
    ) -> Result<(Self, Catalog), String> {
        progress(loading_text::get("reading_pack"));
        let mut client = assets::Client::open_race(directory.to_owned(), region)?;
        let selection = match selectors {
            Some(ids) if validate_siblings => Catalog::exact(&mut client, ids, true)?,
            Some(ids) => Catalog::exact(&mut client, ids, false).unwrap_or_else(|error| {
                eprintln!("exact asset lookup failed for {ids:?}, scanning full catalog: {error}");
                None
            }),
            None => None,
        };
        let catalog = match selection {
            Some(catalog) => catalog,
            None => Catalog::from_client(&mut client, progress)?,
        };
        client.finish_discovery();
        Ok((
            Self {
                records: Records::ReadWrite(None),
                directory: Some(directory.to_owned()),
                region,
                prepared: Some(client),
            },
            catalog,
        ))
    }

    /// The graded vehicle row shared by stock and equipment assembly.
    pub fn registered_kart(&mut self, kart: &str) -> Result<Option<(u16, u16)>, String> {
        let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
        let tables = discovery::item_table_roots(client);
        Ok(
            assets::registered_kart(tables.iter().map(AsRef::as_ref), kart)
                .map(|(id, _, grade)| (id, grade)),
        )
    }

    /// Look up CLI equipment selectors using the same client as race loading.
    pub fn equipment_catalog(
        &mut self,
    ) -> Result<std::sync::Arc<openkart_resources::equipment::catalog::EquipmentCatalog>, String>
    {
        let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
        host::cosmetics::equipment_catalog(client)
    }

    /// Retain immutable item tables across independent story smoke runs.
    pub fn for_story_sweep(mut self) -> Self {
        if let Some(c) = &mut self.prepared {
            c.story_sweep = true
        }
        self.records = Records::Disabled;
        self
    }

    fn take_client(&mut self) -> Result<assets::Client<'static>, String> {
        match self.prepared.take() {
            Some(client) => Ok(client),
            None => assets::Client::open_race(
                self.directory
                    .clone()
                    .ok_or("unsupported_feature: no legacy pack")?,
                self.region,
            ),
        }
    }
}

/// One ordered grid read of a fixed course. A new reader is required for
/// each admission pass, so edits after desktop binding are still detected.
pub struct GridPack {
    directory: PathBuf,
    region: Region,
    track: String,
    options: RaceOptions,
    client: Option<assets::Client<'static>>,
    course: Option<VisualAsset>,
    tables: host::bootstrap::TrainingPreparation,
}

impl GridPack {
    pub fn new(directory: &Path, region: Region, track: &str, options: RaceOptions) -> Self {
        Self {
            directory: directory.into(),
            region,
            track: track.into(),
            options,
            client: None,
            course: None,
            tables: Default::default(),
        }
    }

    pub fn driver(
        &mut self,
        kart: &str,
        character: &str,
        equipment: Option<RaceEquipmentSelection>,
    ) -> Result<PreparedRace, String> {
        let pack = RacePack {
            records: Records::Disabled,
            directory: Some(self.directory.clone()),
            region: self.region,
            prepared: self.client.take(),
        };
        let mut race = Race::load_selection(
            pack,
            &self.track,
            kart,
            character,
            self.options.clone(),
            equipment,
            None,
            &mut |_| {},
            LegacySelection::RoomGrid,
            Some(&mut self.course),
        )?;
        let legacy = race.legacy_mut()?;
        legacy.preparation = Some(Box::new(self.tables.next_driver()));
        self.client = legacy
            .pack
            .prepared
            .as_ref()
            .map(assets::Client::grid_reader);
        Ok(PreparedRace(race, Default::default()))
    }
}

/// Training-only selection. Reuse the parsed assets and archive index during
/// batch construction. Every session owns its world and outlives this loader.
pub struct PreparedRace(Race, openkart_race_engine::SharedCourse);

impl PreparedRace {
    /// Use the same local palette as the focused desktop driver.
    pub fn set_room_rider_color(&mut self, id: u32) -> Result<(), String> {
        let client = self
            .0
            .legacy_mut()?
            .pack
            .prepared
            .as_mut()
            .ok_or("Missing room palette")?;
        let paint = discovery::PaintTable::load(client)
            .by_color_id(id)
            .ok_or_else(|| format!("rider color {id} is unavailable in this client pack"))?;
        self.0.set_rider_paint(paint)?;
        self.0.set_rider_color_id(id)
    }

    /// Local route center lines for a top-down display after bootstrap.
    pub fn course_lines(&self) -> Option<Vec<Vec<[f64; 3]>>> {
        match &self.0.source {
            RaceSource::Legacy(l) => l.preparation.as_ref()?.course_lines(),
            RaceSource::Content(c) => Some(c.lines()),
        }
    }

    pub fn load(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        region: Region,
    ) -> Result<Self, String> {
        Self::load_with_equipment(directory, track, kart, character, options, region, None)
    }

    /// All members of a prepared grid share the selected vehicle and rider.
    pub fn load_with_equipment(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        region: Region,
        equipment: Option<RaceEquipmentSelection>,
    ) -> Result<Self, String> {
        Self::load_legacy(
            directory,
            track,
            kart,
            character,
            options,
            region,
            equipment,
            LegacySelection::Training,
        )
    }

    /// Prepare the room's shared stock or equipment selection for its full grid.
    pub fn load_room_driver(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        region: Region,
        equipment: Option<RaceEquipmentSelection>,
    ) -> Result<Self, String> {
        Self::load_legacy(
            directory,
            track,
            kart,
            character,
            options,
            region,
            equipment,
            LegacySelection::RoomGrid,
        )
    }

    fn load_legacy(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        region: Region,
        equipment: Option<RaceEquipmentSelection>,
        selection: LegacySelection,
    ) -> Result<Self, String> {
        let pack = RacePack {
            records: Records::Disabled,
            directory: Some(directory.to_owned()),
            region,
            prepared: None,
        };
        Race::load_selection(
            pack,
            track,
            kart,
            character,
            options,
            equipment,
            None,
            &mut |_| {},
            selection,
            None,
        )
        .map(|race| Self(race, Default::default()))
    }

    pub fn rollout(&mut self) -> Result<RolloutSession, String> {
        Ok(RolloutSession::new(self.session()?, &mut self.1))
    }

    pub fn session(&mut self) -> Result<HeadlessSession, String> {
        let mut session = self.session_for_grid(0, &mut [])?;
        if self.0.story.is_none() {
            session.input_binding = Some(Box::new(self.input_binding()?));
        }
        Ok(session)
    }

    fn session_for_grid(
        &mut self,
        slot: u8,
        extra: &mut [(u8, [f64; 3])],
    ) -> Result<HeadlessSession, String> {
        self.0
            .headless_grid(slot, extra, true, HeadlessRaceHost::new())
    }

    pub fn into_headless_session(mut self) -> Result<HeadlessSession, String> {
        self.session()
    }
}

mod content;

#[derive(Clone, Copy)]
enum SelectionPurpose {
    Standalone,
    StoryS4(u16),
    Training,
    Room,
    RoomGrid,
    Playback,
}

impl SelectionPurpose {
    fn training(self) -> bool {
        matches!(self, Self::Training | Self::RoomGrid)
    }

    fn room(self) -> bool {
        matches!(self, Self::Room | Self::RoomGrid)
    }
}

use SelectionPurpose as LegacySelection;

struct LegacyRace {
    bonus: AwardBonus,
    pack: RacePack,
    kart_identity: Option<(u16, String)>,
    driving_era: Era,
    visuals: Option<VisualAssets>,
    preparation: Option<Box<host::bootstrap::TrainingPreparation>>,
}

enum RaceSource {
    Legacy(Box<LegacyRace>),
    Content(Box<content::StaticRace>),
}

pub const DEFAULT_NICKNAME: &str = "openkart";

/// Single-line HUD labels must also fit the KSV playerName byte limit.
pub fn rider_nickname(input: &str) -> Result<&str, String> {
    let name = input.trim();
    if name.len() > 128 || name.chars().any(char::is_control) {
        return Err("Nickname must be a single line of at most 128 UTF-8 bytes".into());
    }
    Ok(if name.is_empty() {
        DEFAULT_NICKNAME
    } else {
        name
    })
}

/// Room defaults follow the invitation seat, independent of race position.
pub fn room_nickname(slot: usize, input: &str) -> Result<String, String> {
    if input.trim().is_empty() {
        Ok(format!("Player {}", slot + 1))
    } else {
        rider_nickname(input).map(str::to_owned)
    }
}

#[cfg(test)]
#[test]
fn nicknames_are_single_line_and_fit_recordings() {
    assert_eq!(rider_nickname("  ").unwrap(), "openkart");
    assert_eq!(room_nickname(2, "  ").unwrap(), "Player 3");
    assert_eq!(room_nickname(2, "openkart").unwrap(), "openkart");
    assert_eq!(rider_nickname("  小白 ").unwrap(), "小白");
    assert!(rider_nickname("A\nB").is_err());
    assert!(rider_nickname(&"白".repeat(43)).is_err());
    assert!(rider_nickname(&"a".repeat(128)).is_ok());
}

pub struct Race {
    #[cfg(feature = "desktop")]
    local_drivers: Vec<ControlBindings>,
    #[cfg(feature = "desktop")]
    feed: Option<session::feed::Subscription>,
    ranks: Option<Vec<Option<u8>>>,
    story: Option<story::Mission>,
    export_path: Option<PathBuf>,
    export_status: Option<&'static str>,
    origin: session::Origin,
    share_command: Option<String>,
    source: RaceSource,
    competition: host::ghost::CompetitionIdentity,
    records_enabled: bool,
    ids: [String; 3],
    laps: u32,
    speed: SpeedGrade,
    era: Era,
    mode: RaceMode,
    ghost: GhostStatus,
    refresh_best: bool,
    previous_best_ms: Option<f64>,
    current_best_ms: Option<u32>,
    current_best_metadata: Option<host::ghost::RecordMetadata>,
    new_record: bool,
    record_notice: Option<String>,
    #[cfg(feature = "capture")]
    fixture: bool,
    eligibility: RecordEligibility,
    recording_allowed: bool,
    legacy_stock: Option<serde_json::Map<String, serde_json::Value>>,
    ghost_playback: Option<host::ghost::GhostPlayback>,
    equipment: Option<host::race_equipment::ResolvedRaceEquipment>,
    cosmetics: host::cosmetics::RaceCosmetics,
    loadout: ItemLoadout,
}

// Keep the independent exclusions, even when more than one applies.
// Read/write policy and the current recording destination are separate.
struct RecordEligibility {
    training: bool,
    p872_baseline: bool,
    path_challenge: bool,
    external_route: bool,
    local_multiplayer: bool,
}

impl RecordEligibility {
    fn qualifies(&self) -> bool {
        !self.training
            && !self.p872_baseline
            && !self.path_challenge
            && !self.external_route
            && !self.local_multiplayer
    }
}

struct RaceBuild {
    source: RaceSource,
    ids: [String; 3],
    options: RaceOptions,
    explicit_playback: Option<host::ghost::GhostPlayback>,
    layout: String,
    records: Records,
    record_metadata: host::ghost::RecordMetadata,
    training: bool,
    external_route: bool,
    legacy_stock: Option<serde_json::Map<String, serde_json::Value>>,
    p872_baseline: bool,
    equipment: Option<host::race_equipment::ResolvedRaceEquipment>,
    cosmetics: host::cosmetics::RaceCosmetics,
    loadout: ItemLoadout,
}

#[derive(Default)]
struct ItemLoadout {
    rider: item_tables::Rider,
    kart_item_id: Option<u16>,
    // Preserve the original selectors for the rule digest.
    goggle: Option<EquipmentItem>,
    head_band: Option<EquipmentItem>,
    balloon: Option<EquipmentItem>,
}

pub(crate) struct VisualAssets {
    pub(crate) name_colors: Option<rider_extras::NameColors>,
    pub(crate) track: VisualAsset,
    pub(crate) kart: VisualAsset,
    pub(crate) character: VisualAsset,
    pub(crate) kart_paint: Option<ActorPaint>,
    pub(crate) character_paint: Option<ActorPaint>,
    pub(crate) plate_path: Option<String>,
    pub(crate) decal_path: Option<String>,
    pub(crate) character_root: String,
    pub(crate) disable_character_root: bool,
    pub(crate) rider_costume: Option<host::cosmetics::RiderCostume>,
    pub(crate) decorations: Vec<host::cosmetics::RiderDecoration>,
}

#[cfg(feature = "desktop")]
impl VisualAssets {
    fn driver_options(
        &self,
        kart: &openkart_race_engine::DriverActorOptions,
    ) -> openkart_race_engine::DriverActorOptions {
        openkart_race_engine::DriverActorOptions {
            disable_character_root: self.disable_character_root,
            ..kart.clone()
        }
    }
}

/// Options applied while loading a race session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaceOptions {
    pub laps: u32,
    pub speed: SpeedGrade,
    pub era: Era,
    pub mode: RaceMode,
    pub ghost: GhostMode,
}

impl RaceOptions {
    fn normalize(&mut self, purpose: SelectionPurpose, records: &Records) -> Result<(), String> {
        if purpose.training() && self.ghost != GhostMode::Off {
            return Err("training requires ghost mode off".into());
        }
        // General SDK loaders also accept ephemeral grids. Only room loaders
        // require a grid, and replay viewing always uses a solo mode.
        let grid = self.mode.is_grid_speed() || self.mode.is_item();
        if !grid
            || self.ghost != GhostMode::Off
            || *records != Records::Disabled
            || matches!(purpose, SelectionPurpose::Playback)
        {
            self.mode.ensure_supported()?;
        }
        if purpose.room() && !grid {
            return Err("room drivers require a speed or item grid mode".into());
        }
        self.era = self.speed.driving_era(self.era);
        Ok(())
    }

    pub fn new(laps: u32) -> Self {
        Self {
            laps,
            speed: SpeedGrade::Standard,
            era: Era::Auto,
            mode: RaceMode::TimeAttack,
            ghost: GhostMode::Off,
        }
    }

    fn explicit_playback(&self) -> Result<Option<host::ghost::GhostPlayback>, String> {
        let GhostMode::Path(path) = &self.ghost else {
            return Ok(None);
        };
        let playback = host::ghost::GhostPlayback::from_file(path)?;
        if playback.best_time_ms() <= 0 {
            return Err(format!(
                "{}: challenge KSV must contain a positive bestTimeMs",
                path.display()
            ));
        }
        Ok(Some(playback))
    }
}

/// Window, video post-processing, and input options for the native desktop loop.
#[derive(Debug, Clone, PartialEq)]
#[cfg(feature = "desktop")]
pub struct DesktopOptions {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub fps_limit: Option<std::num::NonZeroU32>,
    pub antialiasing: AntialiasingMode,
    pub boost_blur: bool,
    pub adaptive_fov: bool,
    pub z7_head_effect: bool,
    pub stress_mirror: bool,
    pub display_filter: DisplayFilter,
    pub controls: ControlBindings,
    pub audio: AudioConfig,
}

#[cfg(feature = "desktop")]
impl DesktopOptions {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            fullscreen: false,
            fps_limit: None,
            antialiasing: AntialiasingMode::Off,
            boost_blur: false,
            adaptive_fov: false,
            z7_head_effect: true,
            stress_mirror: true,
            display_filter: DisplayFilter::Off,
            controls: ControlBindings::default(),
            audio: AudioConfig::default(),
        }
    }

    fn validate(&self) -> Result<(), String> {
        use desktop::MAX_BACKBUFFER_DIM;

        if self.width == 0 || self.height == 0 {
            return Err("window width and height must be greater than zero".into());
        }
        if self.width > MAX_BACKBUFFER_DIM || self.height > MAX_BACKBUFFER_DIM {
            return Err(format!(
                "window width and height must not exceed {MAX_BACKBUFFER_DIM} pixels"
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct VisualAsset {
    pub(crate) graph: std::sync::Arc<AssetGraph>,
    pub(crate) path: String,
    pub(crate) len: usize,
    pub(crate) hash: String,
    pub(crate) absence_authoritative: bool,
}

impl VisualAsset {
    fn root(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(root, _)| root)
    }

    fn new(graph: AssetGraph, path: String, bytes: &[u8], absence_authoritative: bool) -> Self {
        Self {
            graph: std::sync::Arc::new(graph),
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
    /// Official ranks in grid order. A missing rank is a DNF.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ranks: Option<Vec<Option<u8>>>,
    /// Confirmed team standings, only for a settled team race.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub team_scores: Vec<TeamScore>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winning_team: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story: Option<story::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<&'static str>,
    #[serde(flatten)]
    pub origin: session::Origin,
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
    pub best_ms: Option<u32>,
    pub new_record: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_notice: Option<String>,
    pub race_metadata: Option<host::ghost::RecordMetadata>,
    pub best_metadata: Option<host::ghost::RecordMetadata>,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub distance: f64,
    pub speed: String,
    pub era: Era,
    pub mode: String,
    pub ghost: String,
    pub ghost_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physics_source: Option<&'static str>,
}

impl Race {
    fn legacy(&self) -> Result<&LegacyRace, String> {
        match &self.source {
            RaceSource::Legacy(l) => Ok(l),
            RaceSource::Content(_) => Err("unsupported_feature: legacy client required".into()),
        }
    }
    fn legacy_mut(&mut self) -> Result<&mut LegacyRace, String> {
        match &mut self.source {
            RaceSource::Legacy(l) => Ok(l),
            RaceSource::Content(_) => Err("unsupported_feature: legacy client required".into()),
        }
    }
    fn content(&self) -> Option<&content::StaticRace> {
        match &self.source {
            RaceSource::Content(c) => Some(c),
            _ => None,
        }
    }

    /// Add a local controller to the existing native race, in starting order.
    #[cfg(feature = "desktop")]
    pub fn add_local_driver(&mut self, controls: ControlBindings) -> Result<(), String> {
        let ghost_count = self
            .ghost_playback
            .as_ref()
            .map_or(0, |p| p.drivers().len());
        if self.feed.is_some()
            || self.story.is_some()
            || self.mode != RaceMode::TimeAttack
            || self.local_drivers.len() + ghost_count >= 7
        {
            return Err("Expected an available ordinary time-trial slot".into());
        }
        // Reserve the recorded starting positions before validating live cars.
        if let Some(c) = self.content() {
            c.grid(&self.available_slots(self.local_drivers.len() + 2)?)?;
        }
        // Local drivers can push each other, so this result cannot qualify for solo records.
        self.recording_allowed = false;
        self.eligibility.local_multiplayer = true;
        self.local_drivers.push(controls);
        Ok(())
    }

    pub fn attach_story(&mut self, mut mission: story::Mission) -> Result<(), String> {
        let actors = self
            .legacy()
            .ok()
            .and_then(|l| l.visuals.as_ref())
            .ok_or("Missing scenario track graph")?
            .track
            .graph
            .clone();
        #[cfg(feature = "desktop")]
        if self.feed.is_some() || !self.local_drivers.is_empty() {
            return Err("Story mission requires its own roster".into());
        }
        if self.ids[0] != mission.track
            || self.laps != mission.laps
            || self.mode != RaceMode::TimeAttack
        {
            return Err("story race selection mismatch".into());
        }
        self.recording_allowed = false;
        self.refresh_best = false;
        if let Some(ghost) = mission.opponent.take() {
            self.ghost = host::ghost::status_for_playback("story".into(), &ghost);
            self.ghost_playback = Some(ghost);
        }
        if let Some(items) = &mut mission.items {
            items.bank.equip(self.loadout.rider, 1)?;
            if Some(items.bank.rules.karts[0]) != self.effective_kart_item_id() {
                return Err("story kart mismatch".into());
            }
        }
        mission.prepare(&actors)?;
        self.story = Some(mission);
        Ok(())
    }

    pub fn record_to(&mut self, path: Option<PathBuf>) {
        self.export_status = path.as_ref().map(|_| "unfinished");
        self.export_path = path;
    }

    #[cfg(feature = "capture")]
    #[doc(hidden)]
    pub fn enable_capture_fixture(&mut self) {
        self.fixture = true;
    }

    /// Changes the local display and recording label, never the competition key.
    pub fn set_nickname(&mut self, nickname: &str) -> Result<(), String> {
        self.competition.set_player_name(rider_nickname(nickname)?);
        Ok(())
    }

    pub fn set_share_command(&mut self, command: String) {
        self.share_command = Some(command);
    }
    pub fn recording_disabled_reason(&self) -> Option<&str> {
        if self.recording_allowed {
            None
        } else {
            self.ineligible_reason()
                .or(Some("Record storage is disabled or read-only"))
        }
    }

    /// Predict eligibility without consulting personal records or write access.
    pub fn ineligible_reason(&self) -> Option<&str> {
        if self.eligibility.local_multiplayer {
            return Some("Local multiplayer does not qualify for solo records");
        }
        if self.eligibility.qualifies() {
            None
        } else if self.eligibility.p872_baseline {
            Some(P872_BASELINE_WARNING)
        } else {
            Some(
                self.record_notice
                    .as_deref()
                    .unwrap_or("Recording disabled for this race or ghost challenge"),
            )
        }
    }

    pub fn set_rider_paint(&mut self, paint: ActorPaint) -> Result<(), String> {
        let visuals = self
            .legacy_mut()
            .ok()
            .and_then(|l| l.visuals.as_mut())
            .ok_or("Missing rider paint palette and material")?;
        visuals.character_paint = Some(paint);
        Ok(())
    }

    pub fn set_rider_color_id(&mut self, color_id: u32) -> Result<(), String> {
        self.legacy()
            .ok()
            .and_then(|l| l.visuals.as_ref())
            .ok_or("Missing rider paint palette and material")?;
        self.competition.set_character_color_id(color_id);
        Ok(())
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
        options: RaceOptions,
        region: Region,
        equipment: Option<RaceEquipmentSelection>,
        p872_stock_path: Option<&Path>,
    ) -> Result<Self, String> {
        Self::load_with_race_inputs_and_progress(
            directory,
            track,
            kart,
            character,
            options,
            region,
            equipment,
            p872_stock_path,
            &mut |_| {},
        )
    }

    /// Loads race assets while reporting short status messages to a loading
    /// display. The callback receives asset IDs only, never local paths.
    pub fn load_with_race_inputs_and_progress(
        directory: &Path,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        region: Region,
        equipment: Option<RaceEquipmentSelection>,
        p872_stock_path: Option<&Path>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Self, String> {
        Self::load_from_pack(
            RacePack {
                records: Records::ReadWrite(None),
                directory: Some(directory.to_owned()),
                region,
                prepared: None,
            },
            track,
            kart,
            character,
            options,
            equipment,
            p872_stock_path,
            progress,
        )
    }

    /// Load a selection from the same pack that supplied its catalog.
    pub fn load_from_pack(
        pack: RacePack,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        equipment: Option<RaceEquipmentSelection>,
        p872_stock_path: Option<&Path>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Self, String> {
        Self::load_selection(
            pack,
            track,
            kart,
            character,
            options,
            equipment,
            p872_stock_path,
            progress,
            LegacySelection::Standalone,
            None,
        )
    }

    /// Load the focused driver for a room. Room races always disable personal records.
    pub fn load_room_from_pack(
        pack: RacePack,
        track: &str,
        kart: &str,
        character: &str,
        options: RaceOptions,
        equipment: Option<RaceEquipmentSelection>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Self, String> {
        Self::load_selection(
            pack.with_records(Records::Disabled),
            track,
            kart,
            character,
            options,
            equipment,
            None,
            progress,
            LegacySelection::Room,
            None,
        )
    }

    fn load_selection(
        mut pack: RacePack,
        track: &str,
        kart: &str,
        character: &str,
        mut options: RaceOptions,
        equipment: Option<RaceEquipmentSelection>,
        p872_stock_path: Option<&Path>,
        progress: &mut dyn FnMut(&str),
        purpose: LegacySelection,
        grid_track: Option<&mut Option<VisualAsset>>,
    ) -> Result<Self, String> {
        options.normalize(purpose, &pack.records)?;
        let training = purpose.training();
        let room = purpose.room();
        // Reject an invalid challenge before opening the pack. Reuse the same
        // decoded recording for admission once the course identity is known.
        let explicit_playback = options.explicit_playback()?;
        let explicit_build = equipment
            .as_ref()
            .is_some_and(RaceEquipmentSelection::uses_explicit_build);
        // The optional exact track model stem preserves the ordinary course default.
        let (track_id, variant) = track
            .split_once(':')
            .map_or((track, None), |(id, variant)| (id, Some(variant)));
        let kart_id = assets::kart_model_id(kart);
        let valid_token = |id: &str| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        };
        for id in [Some(track_id), variant, Some(character)]
            .into_iter()
            .flatten()
        {
            if !valid_token(id) {
                return Err(format!("invalid asset ID: {id:?}"));
            }
        }
        progress(crate::loading_text::get("opening_race_pack"));
        let reuse = training || pack.prepared.is_some();
        let mut client = pack.take_client()?;
        let registration = selection_stock::Registration::new(&client, kart, options.speed);
        let historical = registration.historical;
        // Some registered editions have a space in the model ID. Allow it
        // only when the complete model must also match a stock registration.
        if !valid_token(kart_id) && !(historical.is_some() && kart_id.split(' ').all(valid_token)) {
            return Err(format!("invalid asset ID: {kart_id:?}"));
        }
        if training && grid_track.is_none() && equipment.is_none() {
            client.select_training_kart(kart_id);
        }
        let p2626 = client.is_p2626();
        if kart_id != kart && !p2626 {
            return Err(format!("invalid asset ID: {kart:?}"));
        }
        let p2626_room = p2626 && room;
        if p2626_room {
            if explicit_build {
                return Err("P2626 rooms require stock vehicles without explicit builds".into());
            }
            if options.speed != SpeedGrade::Standard || options.era != Era::Modern {
                return Err(
                    "P2626 rooms require standard speed and its default driving era".into(),
                );
            }
        } else if p2626 {
            if options.mode != RaceMode::TimeAttack || explicit_build {
                return Err("P2626 admits stock vehicles in ordinary time attack only".into());
            }
            if !options.speed.p2626_time_attack()
                && !matches!(
                    (purpose, options.speed),
                    (LegacySelection::StoryS4(_), SpeedGrade::S4)
                )
            {
                return Err("P2626 time attack speed must be standard, s0, s1, s2 or s3".into());
            }
        }
        if historical.is_some() && options.mode != RaceMode::TimeAttack {
            return Err("legacy S1–S3 stock is only available in time attack".into());
        }
        let mut selection = equipment.unwrap_or_default();
        // A shared grid selects its vehicle by model. Attach a pet to that
        // registered stock row without admitting garage overrides from a room.
        if training
            && (selection.pet_id.is_some() || selection.flying_pet_id.is_some())
            && selection.kart_item_id.is_none()
        {
            let mut stock = selection.clone();
            stock.pet_id = None;
            stock.flying_pet_id = None;
            if !stock.uses_explicit_build() {
                selection.kart_item_id =
                    registration.stock_identity(&mut client)?.map(|(id, _)| id);
            }
        }
        let equipment = if explicit_build {
            Some(host::race_equipment::resolve(
                &mut client,
                kart_id,
                options.mode,
                selection.clone(),
            )?)
        } else {
            if let Some(id) = selection.kart_item_id.filter(|_| !p2626_room) {
                host::race_equipment::validate_kart_id(&mut client, kart_id, id)?;
            }
            None
        };
        let selection_stock::Stock {
            mut layout,
            item_identity,
            p872_stock_speed,
            mut legacy_stock,
            stock_notice,
        } = registration.resolve(
            &mut client,
            p2626_room,
            selection.kart_item_id,
            equipment.as_ref(),
            &options,
            p872_stock_path,
        )?;
        if let LegacySelection::StoryS4(fixed) = purpose {
            let (id, model) = item_identity
                .as_ref()
                .filter(|(id, _)| p2626 && *id == fixed && options.speed == SpeedGrade::S4)
                .ok_or("P2626 story speed requires the fixed stock kart")?;
            legacy_stock =
                Some(openkart_resources::parameters::legacy_stock::p2626_story_s4(*id, model)?);
        }
        let p872_baseline = p872_stock_speed && legacy_stock.is_none();
        if p872_baseline {
            if matches!(options.ghost, GhostMode::Path(_)) {
                if let (Some(path), Some(source)) = (p872_stock_path, stock_notice) {
                    let item = item_identity.as_ref().map_or_else(
                        || kart_id.to_owned(),
                        |(id, model)| format!("{model} (item {id})"),
                    );
                    return Err(format!(
                        "--legacy-stock {}: {item}, selector {}: {source}. {P872_BASELINE_WARNING}",
                        path.display(),
                        options.speed.speed_type()
                    ));
                }
                return Err(P872_BASELINE_WARNING.into());
            }
            options.ghost = GhostMode::Off;
        }
        // Peak remains the public competition policy. Resolve its controls
        // only after matching this pack's exact stock row. Item grade is not
        // an engine generation and the archive layout still owns the HUD.
        let mut driving_era = options.era;
        if let Some((profile, channel)) = historical {
            let (id, name) = item_identity
                .as_ref()
                .ok_or("missing legacy kart registration")?;
            let (policy, fields) = (profile.stock)(*id, name, channel)?.ok_or_else(|| {
                format!(
                    "no {} time-attack stock for kart item {id} ({name}) at {}",
                    profile.records,
                    options.speed.as_str()
                )
            })?;
            layout = profile.records.to_owned();
            if driving_era == Era::Peak {
                driving_era = policy;
            }
            if driving_era == policy || driving_era == profile.era {
                legacy_stock = Some(fields);
            }
        }
        let extras = rider_extras::resolve(&mut client, &mut selection)?;
        let (rider, decorations) =
            host::cosmetics::resolve_rider(&mut client, character, &selection)?;
        let character_item_id = rider.character;
        let disable_character_root = client.disable_character_root(character_item_id);
        let kart_item_id = item_identity.as_ref().map(|(id, _)| *id);
        progress(&crate::loading_text::get("reading_kart").replace("{kart_id}", kart_id));
        let (kart_path, kart_bytes) = client.read_kart(kart)?;
        let kart_dir = kart_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        // Match the catalog's qualified ID even when the room supplied a short name.
        let kart = if p2626_room { kart_dir } else { kart };
        let ids = [track, kart, character].map(str::to_owned);
        progress(&crate::loading_text::get("parsing_kart").replace("{kart_id}", kart_id));
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("parse_kart");
        let kart_asset = parse_model(&kart_bytes, "model").map_err(|err| {
            format!("invalid model for selected kart {kart} at {kart_path}: {err}")
        })?;
        #[cfg(feature = "perf-timing")]
        drop(_timing);
        let cosmetics = if selection.has_cosmetics() {
            let grade = equipment
                .as_ref()
                .and_then(|row| row.engine_grade.map(f64::from))
                .or(client.kart_animation_and_grade(kart_id)?.grade)
                .unwrap_or(0.);
            host::cosmetics::resolve(&mut client, kart_dir, &kart_asset, &selection, grade)?
        } else {
            host::cosmetics::RaceCosmetics::default()
        };
        let paints = discovery::PaintTable::load(&mut client);
        // Desktop keeps the prepared tables through additional driver mounting.
        // Standalone loads use a fresh client for bootstrap.
        if !reuse {
            client.release_item_tables();
        }
        let color = cosmetics.color.map(u32::from);
        let selected_paint = color
            .map(|id| {
                paints
                    .by_color_id(id)
                    .ok_or_else(|| format!("color item {id} has no authored paint"))
            })
            .transpose()?;
        let record_metadata = host::ghost::RecordMetadata {
            performance_modified: equipment.as_ref().is_some_and(|e| {
                host::race_equipment::modifies_physics(&e.build, e.player_enchant)
            }),
            equipment: (selection != RaceEquipmentSelection::default())
                .then(|| Box::new(selection.clone())),
            kart: kart.to_owned(),
            player_name: DEFAULT_NICKNAME.into(),
            kart_item_id,
            character: character.to_owned(),
            character_item_id,
            kart_paint_id: color.or_else(|| paints.color_id(AssetKind::Kart, kart_id)),
            character_color_id: color.or_else(|| paints.color_id(AssetKind::Character, character)),
            factory_abilities: equipment
                .as_ref()
                .map(|equipment| equipment.build.factory_abilities.clone())
                .unwrap_or_default(),
            ..Default::default()
        };
        let mut read_track = || -> Result<VisualAsset, String> {
            progress(&crate::loading_text::get("reading_track").replace("{track_id}", track_id));
            let track_read = client.read_track(track)?;
            progress(&crate::loading_text::get("parsing_track").replace("{track_id}", track_id));
            #[cfg(feature = "perf-timing")]
            let _timing = crate::perf_timing::Span::start("parse_track");
            let track_asset = parse_track(&track_read.bytes).map_err(|err| {
                format!(
                    "invalid selected track {track} at {}: {err}",
                    track_read.path
                )
            })?;
            #[cfg(feature = "perf-timing")]
            drop(_timing);
            Ok(VisualAsset::new(
                track_asset,
                track_read.path,
                &track_read.bytes,
                track_read.absence_authoritative,
            ))
        };
        let track_asset = match grid_track {
            Some(cache) => match cache {
                Some(track) => track.clone(),
                None => cache.insert(read_track()?).clone(),
            },
            None => read_track()?,
        };
        progress(&crate::loading_text::get("reading_character").replace("{character}", character));
        let (mut character_path, mut character_bytes) = client.read_character(character)?;
        let character_root = character_path
            .rsplit_once('/')
            .map_or("", |(root, _)| root)
            .to_owned();
        let rider_costume = selection
            .uniform_id
            .as_ref()
            .map(|item| {
                host::cosmetics::resolve_uniform(&mut client, character, &character_path, item)
            })
            .transpose()?
            .flatten();
        if let Some(costume) = &rider_costume {
            if costume.model != character_path {
                character_bytes = client
                    .find(&costume.model)?
                    .ok_or_else(|| format!("missing uniform model {}", costume.model))?;
                character_path.clone_from(&costume.model);
            }
        }
        progress(&crate::loading_text::get("parsing_character").replace("{character}", character));
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("parse_character");
        let character_asset = parse_model(&character_bytes, "model").map_err(|err| {
            format!("invalid model for selected character {character} at {character_path}: {err}")
        })?;
        #[cfg(feature = "perf-timing")]
        drop(_timing);
        let external_route = !training && !discovery::is_catalog_track(&mut client, track_id);
        if reuse {
            pack.prepared = Some(client);
        }
        let race = Self::assemble(RaceBuild {
            records: pack.records.clone(),
            explicit_playback,
            layout,
            record_metadata,
            training,
            external_route,
            p872_baseline,
            legacy_stock,
            options,
            source: RaceSource::Legacy(Box::new(LegacyRace {
                bonus: extras.bonus,
                pack,
                kart_identity: item_identity,
                driving_era,
                preparation: training.then(Default::default),
                visuals: Some(VisualAssets {
                    name_colors: extras.colors,
                    track: track_asset,
                    kart: VisualAsset::new(kart_asset, kart_path, &kart_bytes, false),
                    character: VisualAsset::new(
                        character_asset,
                        character_path,
                        &character_bytes,
                        false,
                    ),
                    kart_paint: selected_paint.or_else(|| paints.paint(AssetKind::Kart, kart_id)),
                    character_paint: selected_paint
                        .or_else(|| paints.paint(AssetKind::Character, character)),
                    plate_path: cosmetics.plate_path.clone(),
                    decal_path: cosmetics.decal_path.clone(),
                    character_root,
                    disable_character_root,
                    rider_costume,
                    decorations,
                }),
            })),
            ids,
            equipment,
            cosmetics,
            loadout: ItemLoadout {
                rider,
                kart_item_id,
                goggle: selection.goggle_id,
                head_band: selection.head_band_id,
                balloon: selection.balloon_id,
            },
        })?;
        if let Some(notice) = stock_notice {
            let access = if race.recording_allowed {
                "read/write"
            } else if race.records_enabled && race.eligibility.qualifies() {
                "read-only"
            } else {
                "disabled"
            };
            eprintln!("--legacy-stock: {notice}. Personal best records: {access}");
        }
        Ok(race)
    }

    fn assemble(build: RaceBuild) -> Result<Self, String> {
        let RaceBuild {
            source,
            ids,
            options,
            explicit_playback,
            layout,
            records,
            record_metadata,
            training,
            external_route,
            legacy_stock,
            p872_baseline,
            equipment,
            cosmetics,
            loadout,
        } = build;
        let track = ids[0].as_str();
        let laps = options.laps;
        let (can_read, can_write, root) = match &records {
            Records::Disabled => (false, false, None),
            Records::ReadOnly(root) => (true, false, root.clone()),
            Records::ReadWrite(root) => (true, true, root.clone()),
        };
        let competition = host::ghost::CompetitionIdentity::new(
            &layout,
            track,
            options.speed,
            options.laps,
            options.mode,
        )
        .with_root(root)
        .with_driving_rules(options.era)
        .with_record_metadata(record_metadata);
        if let (GhostMode::Path(path), Some(playback)) = (&options.ghost, &explicit_playback) {
            competition.admit(path, playback, false)?;
        }
        let path_target_ms = explicit_playback
            .as_ref()
            .map(|playback| playback.best_time_ms())
            .filter(|time| *time > 0 && *time <= i64::from(u32::MAX));
        let path_challenge = matches!(&options.ghost, GhostMode::Path(_));

        let eligibility = RecordEligibility {
            training,
            p872_baseline,
            path_challenge,
            external_route,
            local_multiplayer: false,
        };
        let eligible_by_rules = eligibility.qualifies();
        let recording_allowed = eligible_by_rules && can_write;
        let mut record_notice = external_route
            .then(|| "Course is outside the pack track catalog. Records are disabled.".to_string());
        let saved_record = if !can_read || !eligible_by_rules {
            None
        } else {
            competition.report_legacy_best();
            let (record, issues) = competition
                .read_best_record()
                .unwrap_or_else(|error| (None, vec![error]));
            if !issues.is_empty() {
                let reason = issues.join(" | ");
                let useful_best = if record.is_some() {
                    " Using readable PB."
                } else {
                    ""
                };
                let recovery = if recording_allowed {
                    " Finish a race to recover damaged files."
                } else {
                    ""
                };
                let notice =
                    format!("Best record needs attention.{useful_best}{recovery} {reason}");
                eprintln!("{notice}");
                record_notice = Some(notice);
            }
            record
        };
        let current_best_ms = saved_record.as_ref().map(|record| record.best_time_ms);
        let current_best_metadata = saved_record.map(|record| record.metadata);
        let previous_best_ms = if matches!(&options.ghost, GhostMode::Path(_)) {
            path_target_ms.map(|time| time as f64)
        } else {
            current_best_ms.map(f64::from)
        };
        let refresh_best = can_read
            && matches!(options.ghost, GhostMode::Best)
            && !p872_baseline
            && !external_route;
        let (ghost, ghost_playback) = match &options.ghost {
            GhostMode::Off => (
                GhostStatus {
                    mode: "off".into(),
                    status: if p872_baseline {
                        "disabled for legacy client baseline"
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
            GhostMode::Best => Self::best_playback(
                if refresh_best {
                    competition.load_best()
                } else {
                    Ok(None)
                },
                recording_allowed,
            ),
            GhostMode::Path(path) => {
                let playback = explicit_playback
                    .ok_or_else(|| format!("{}: ghost playback was not loaded", path.display()))?;
                let status =
                    host::ghost::status_for_playback(path.display().to_string(), &playback);
                (status, Some(playback))
            }
        };
        let displayed_best_ms = current_best_ms.or_else(|| {
            path_challenge
                .then(|| path_target_ms.map(|time| time as u32))
                .flatten()
        });
        Ok(Self {
            origin: Default::default(),
            share_command: None,
            source,
            ids,
            competition,
            records_enabled: can_read,
            laps,
            speed: options.speed,
            era: options.era,
            mode: options.mode,
            ghost,
            refresh_best,
            previous_best_ms,
            current_best_ms: displayed_best_ms,
            current_best_metadata,
            export_path: None,
            export_status: None,
            new_record: false,
            record_notice,
            #[cfg(feature = "capture")]
            fixture: false,
            eligibility,
            recording_allowed,
            legacy_stock,
            story: None,
            #[cfg(feature = "desktop")]
            local_drivers: Vec::new(),
            #[cfg(feature = "desktop")]
            feed: None,
            ranks: None,
            ghost_playback,
            equipment,
            cosmetics,
            loadout,
        })
    }

    pub fn effective_kart_item_id(&self) -> Option<u16> {
        self.loadout.kart_item_id
    }
    pub fn stock_source(&self) -> &'static str {
        if self.eligibility.p872_baseline {
            "baseline"
        } else if self.legacy_stock.is_some() {
            "legacy"
        } else {
            "pack"
        }
    }
    pub fn physics_warning(&self) -> Option<&'static str> {
        self.eligibility
            .p872_baseline
            .then_some(P872_BASELINE_WARNING)
    }

    fn best_playback(
        result: Result<Option<host::ghost::GhostPlayback>, String>,
        recording_allowed: bool,
    ) -> (GhostStatus, Option<host::ghost::GhostPlayback>) {
        let mut status = host::ghost::best_status(result.as_ref().ok().and_then(Option::as_ref));
        match result {
            Ok(playback) => {
                if playback.is_none() && !recording_allowed {
                    status.status = "no saved best ghost; recording disabled".into();
                }
                (status, playback)
            }
            Err(error) => {
                status.status = format!("best ghost unavailable: {error}");
                eprintln!("{}", status.status);
                (status, None)
            }
        }
    }

    fn refresh_best_for_retry(&mut self) -> bool {
        if !self.refresh_best {
            return false;
        }
        let (status, playback) =
            Self::best_playback(self.competition.load_best(), self.recording_allowed);
        self.ghost = status;
        // Compare the decoded KSV, including equipment, grid slot and every stamp.
        // The summary time may already refer to the newly saved run.
        if self.ghost_playback.as_ref().map(|g| g.info()) == playback.as_ref().map(|g| g.info()) {
            return false;
        }
        self.ghost_playback = playback;
        self.previous_best_ms = self.current_best_ms.map(f64::from);
        true
    }

    #[cfg(feature = "desktop")]
    fn available_slots(&self, count: usize) -> Result<Vec<u8>, String> {
        let slots = match &self.ghost_playback {
            Some(g) => g.vacant_start_slots().take(count).collect::<Vec<_>>(),
            None => (0..count as u8).collect(),
        };
        if slots.len() != count {
            return Err("No free grid position".into());
        }
        Ok(slots)
    }

    pub fn selection(&self) -> (&[String; 3], u32) {
        (&self.ids, self.laps)
    }

    fn grid_slots(first: u8, extra: &[(u8, [f64; 3])]) -> Vec<u8> {
        std::iter::once(first)
            .chain(extra.iter().map(|row| row.0))
            .collect()
    }

    fn start_slot(&self) -> u8 {
        if let Some(slot) = self
            .story
            .as_ref()
            .and_then(story::Mission::fleet_start_slot)
        {
            return slot;
        }
        self.ghost_playback
            .as_ref()
            .map_or(0, host::ghost::GhostPlayback::vacant_start_slot)
    }

    fn bootstrap(
        &self,
        engine: &mut impl host::RaceEngine,
        client: &mut assets::Client<'_>,
        visuals: &VisualAssets,
        start_slot: u8,
        skip_intro: bool,
        track_textures: Option<&[String]>,
        extra_grid: &mut [(u8, [f64; 3])],
    ) -> Result<host::BootstrappedRace, String> {
        let legacy = self.legacy()?;
        let boot = host::bootstrap::bootstrap_race(
            engine,
            client,
            &visuals.track.graph,
            visuals.track.len,
            visuals.track.absence_authoritative,
            &visuals.kart.graph,
            visuals.track.root(),
            visuals.kart.root(),
            self.laps,
            self.speed,
            legacy.driving_era,
            self.mode,
            start_slot,
            skip_intro,
            self.previous_best_ms,
            self.legacy_stock.as_ref(),
            legacy.kart_identity.as_ref(),
            self.equipment.as_ref(),
            &self.cosmetics,
            track_textures,
            !self.recording_allowed,
            self.story.as_ref().map(|m| {
                (
                    m.track.as_str(),
                    m.items
                        .as_ref()
                        .filter(|items| !items.attack)
                        .map(|items| items.bank.rules.mode),
                    m.fleet_start_slot().is_some(),
                )
            }),
            legacy.preparation.as_deref(),
            extra_grid,
        )?;
        if client.is_p3563() {
            if let Some(mission) = &self.story {
                // Story stages consume direction warnings without the circuit penalty.
                engine
                    .configure_wrong_way(
                        boot.session,
                        boot.race,
                        true,
                        mission.check_wrong_way,
                        false,
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(boot)
    }

    /// Boot a pure-CPU `NativeSession<HeadlessRaceHost>` using the exact same
    /// shared bootstrap pipeline as the desktop renderer.
    pub fn into_headless_session(mut self) -> Result<NativeSession<HeadlessRaceHost>, String> {
        self.start_headless(self.start_slot())
    }

    fn start_headless(
        &mut self,
        start_slot: u8,
    ) -> Result<NativeSession<HeadlessRaceHost>, String> {
        self.headless_grid(start_slot, &mut [], false, HeadlessRaceHost::new())
    }

    fn headless_grid(
        &mut self,
        slot: u8,
        extra: &mut [(u8, [f64; 3])],
        reuse: bool,
        host: HeadlessRaceHost,
    ) -> Result<HeadlessSession, String> {
        let race = self;
        if let Some(c) = race.content() {
            return c.start_on(host, race, slot, extra);
        }
        let legacy = race.legacy_mut()?;
        if legacy.visuals.is_none() {
            return Err("Missing race assets".into());
        }
        let mut client = legacy.pack.take_client()?;
        // Reborrow after taking the client, keeping the prepared assets pinned.
        let visuals = race.legacy()?.visuals.as_ref().expect("checked above");
        let session = race.bootstrap_headless(slot, visuals, &mut client, extra, host);
        if client.story_sweep {
            client.finish_discovery();
        }
        if reuse || client.story_sweep {
            race.legacy_mut()?.pack.prepared = Some(client);
        }
        session
    }

    fn bootstrap_headless(
        &self,
        start_slot: u8,
        visuals: &VisualAssets,
        client: &mut assets::Client<'_>,
        extra: &mut [(u8, [f64; 3])],
        mut host: HeadlessRaceHost,
    ) -> Result<HeadlessSession, String> {
        let boot = self.bootstrap(&mut host, client, visuals, start_slot, true, None, extra)?;
        client.release_item_tables();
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
        session.item_parameters = boot.item_parameters;
        session.item_start = boot.item_start;
        session.story_track = boot.story_track;
        session.begin()?;
        Ok(session)
    }

    pub fn run_headless(self, ticks: u32) -> Result<Summary, String> {
        self.run_headless_observed(ticks, None)
    }

    pub fn run_headless_observed(
        mut self,
        ticks: u32,
        observer: Option<session::Observer>,
    ) -> Result<Summary, String> {
        self.drive_headless(ticks, observer)
    }
    pub fn probe_story(mut self, ticks: u32) -> (RacePack, Result<Summary, String>) {
        // This legacy API must return ownership of the caller's pack.
        if self.content().is_some() {
            return (
                RacePack {
                    directory: None,
                    region: Region::Auto,
                    prepared: None,
                    records: Records::Disabled,
                },
                Err("Missing mission catalog and scenario actors".into()),
            );
        }
        let result = self.drive_headless(ticks, None);
        let RaceSource::Legacy(l) = self.source else {
            unreachable!()
        };
        (l.pack, result)
    }
    fn drive_headless(
        &mut self,
        ticks: u32,
        mut observer: Option<session::Observer>,
    ) -> Result<Summary, String> {
        let start_slot = self.start_slot();
        let mut session = self.start_headless(start_slot)?;
        self.origin = session::Origin {
            host: "headless",
            input_source: if self.story.as_ref().is_some_and(|m| m.test_drive) {
                "storyPilot"
            } else if self.story.as_ref().is_some_and(|m| m.test_idle) {
                "storyIdle"
            } else {
                "script"
            },
            control_used: false,
        };
        if let Some(observer) = &mut observer {
            observer.ready(self, false);
        }
        // Scripted driving never submits a personal best.
        let mut outcome = Outcome::TickLimit;
        let mut completed_ticks = 0u32;
        let mut edges = Vec::with_capacity(3);
        let mut sim_ms = 0.0;
        let cap = self
            .story
            .as_ref()
            .filter(|m| m.test_drive)
            .map(|m| m.pilot_cap);
        let idle = self.story.as_ref().is_some_and(|m| m.test_idle);
        let mut pilot = story::pilot::Pilot::default();
        let mut next_control = 0;
        let mut next_item = 0;
        let mut held = session::Action::default();
        for step in 0..ticks {
            edges.clear();
            let now = session.last.elapsed_ms as u32;
            if let Some(cap) = cap {
                if now > 0 && now >= next_control {
                    let points = session
                        .engine
                        .sample_ahead(
                            session.session,
                            story::pilot::Pilot::lookahead(session.last.speed_kmh),
                        )
                        .map_err(|e| e.to_string())?;
                    let mut next = pilot.buttons(&session.last, points, cap)?;
                    if session
                        .story_steering
                        .as_ref()
                        .is_some_and(|s| s.inverted(now))
                    {
                        std::mem::swap(&mut next.left, &mut next.right);
                    }
                    let mut inputs = [InputEdge::default(); 8];
                    edges.extend_from_slice(next.edges(held, &mut inputs));
                    held = next;
                    next_control = now / 100 * 100 + 100;
                }
            } else if !idle && step == 0 {
                edges.push(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
            }
            let pilot_item = cap.is_some() && now > 0 && now >= next_item;
            if pilot_item
                || (!idle
                    && cap.is_none()
                    && (self.mode == RaceMode::InfiniteBoost || session.story_items_active)
                    && step % 30 == 0)
            {
                next_item = now / 1000 * 1000 + 1000;
                edges.push(InputEdge {
                    action: action::BOOST,
                    down: true,
                });
                edges.push(InputEdge {
                    action: action::BOOST,
                    down: false,
                });
            }
            session.advance(sim_ms, &edges)?;
            let (finished, _) = story::post_step(self.story.as_mut(), &mut session)?;
            if let Some(observer) = &mut observer {
                observer.advance(
                    &mut session,
                    sim_ms,
                    edges.iter().map(|edge| (edge.action, edge.down)),
                    step + 1 == ticks,
                );
            }
            completed_ticks = step + 1;
            sim_ms += f64::from(TICK_MS);
            if finished {
                if let Some(observer) = &mut observer {
                    observer.settle(session::Settlement::new(self, &session.last, true));
                }
                outcome = Outcome::Finished;
                break;
            }
        }
        let summary = self.summary_from_observation(outcome, &session.last, completed_ticks);
        session.try_end()?;
        Ok(summary)
    }

    fn apply_save_result(&mut self, result: Result<Option<host::ghost::SavedBest>, String>) {
        self.new_record = false;
        match result {
            Ok(Some(saved)) => {
                self.current_best_ms = Some(saved.best_time_ms as u32);
                self.current_best_metadata = Some(saved.metadata);
                self.new_record = saved.new_record;
                self.record_notice = if saved.recovery.is_empty() {
                    saved
                        .ghost_error
                        .as_ref()
                        .map(|error| format!("Best ghost was not written: {error}"))
                } else {
                    Some(format!(
                        "Damaged best files preserved. {}",
                        saved.recovery.join(" | ")
                    ))
                };
                if let Some(notice) = &self.record_notice {
                    eprintln!("{notice}");
                }
                self.ghost.status = match (&saved.ghost_error, saved.new_record, saved.ghost_saved)
                {
                    (Some(error), _, _) => format!("best ghost was not written: {error}"),
                    (None, true, true) => "saved new best record and ghost".into(),
                    (None, true, false) => "saved new best record".into(),
                    (None, false, true) => "updated best ghost".into(),
                    (None, false, false) => return,
                };
                if saved.ghost_saved {
                    self.ghost.track = Some(self.ids[0].clone());
                    self.ghost.best_time_ms = Some(saved.ghost_time_ms);
                    self.ghost.samples = Some(saved.samples);
                }
            }
            Ok(None) => {
                if self.recording_allowed {
                    self.record_notice = Some(
                        "Best record was not saved because no eligible result was recorded.".into(),
                    );
                }
            }
            Err(error) => {
                eprintln!("best record save failed: {error}");
                if let Ok((record, issues)) = self.competition.read_best_record() {
                    if record.is_some() || issues.is_empty() {
                        self.current_best_ms = record.as_ref().map(|record| record.best_time_ms);
                        self.current_best_metadata = record.map(|record| record.metadata);
                    }
                }
                self.record_notice = Some(format!("Best record save failed: {error}"));
                self.ghost.status = format!("best record save failed: {error}");
            }
        }
    }

    #[cfg(feature = "desktop")]
    pub fn run_desktop(self) -> Result<Summary, String> {
        self.run_desktop_with_window(1280, 720)
    }

    #[cfg(feature = "desktop")]
    pub fn run_desktop_with_window(self, width: u32, height: u32) -> Result<Summary, String> {
        self.run_desktop_with_options(DesktopOptions::new(width, height), None)
    }

    #[cfg(feature = "desktop")]
    pub fn run_desktop_with_capture(
        self,
        width: u32,
        height: u32,
        screenshot: Option<PathBuf>,
    ) -> Result<Summary, String> {
        self.run_desktop_with_options(DesktopOptions::new(width, height), screenshot)
    }

    #[cfg(feature = "desktop")]
    pub fn run_desktop_with_options(
        self,
        options: DesktopOptions,
        screenshot: Option<PathBuf>,
    ) -> Result<Summary, String> {
        self.run_desktop_with_vsync(options, screenshot, true)
    }

    #[cfg(feature = "desktop")]
    pub fn run_desktop_with_vsync(
        self,
        options: DesktopOptions,
        screenshot: Option<PathBuf>,
        vsync: bool,
    ) -> Result<Summary, String> {
        options.validate()?;
        desktop::run(self, options, screenshot, vsync)
    }

    /// Start the desktop loading display before invoking the race loader.
    /// The loader runs on a worker thread and can publish short status lines
    /// through its callback while the window remains responsive.
    #[cfg(feature = "desktop")]
    pub fn run_desktop_with_loader<F>(
        options: DesktopOptions,
        screenshot: Option<PathBuf>,
        loader: F,
    ) -> Result<Summary, String>
    where
        F: FnOnce(&mut dyn FnMut(&str)) -> Result<Self, String> + Send + 'static,
    {
        Self::run_desktop_observed(options, screenshot, loader, session::Outputs::default())
    }

    /// Run the normal desktop loop with an optional, read-only observer.
    #[cfg(feature = "desktop")]
    pub fn run_desktop_observed<F>(
        options: DesktopOptions,
        screenshot: Option<PathBuf>,
        loader: F,
        outputs: session::Outputs,
    ) -> Result<Summary, String>
    where
        F: FnOnce(&mut dyn FnMut(&str)) -> Result<Self, String> + Send + 'static,
    {
        Self::run_desktop_observed_with_vsync(options, screenshot, loader, outputs, true)
    }

    /// Set the presentation preference for this window and any replacement device.
    #[cfg(feature = "desktop")]
    pub fn run_desktop_observed_with_vsync<F>(
        options: DesktopOptions,
        screenshot: Option<PathBuf>,
        loader: F,
        outputs: session::Outputs,
        vsync: bool,
    ) -> Result<Summary, String>
    where
        F: FnOnce(&mut dyn FnMut(&str)) -> Result<Self, String> + Send + 'static,
    {
        options.validate()?;
        desktop::run_with_loader(loader, options, screenshot, outputs, vsync)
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
        #[cfg(not(feature = "desktop"))]
        let team_scores = Vec::new();
        #[cfg(feature = "desktop")]
        let team_scores = self
            .feed
            .as_ref()
            .filter(|_| self.ranks.is_some())
            .map(|feed| feed.status.scores.clone())
            .unwrap_or_default();
        Summary {
            ranks: self.ranks.clone(),
            winning_team: TeamScore::winner(&team_scores),
            team_scores,
            story: self.story.as_ref().map(|m| m.report.clone()),
            recording: self.export_status,
            origin: self.origin,
            outcome,
            track: self.ids[0].clone(),
            kart: self.ids[1].clone(),
            kart_item_id: self.effective_kart_item_id(),
            character: self.ids[2].clone(),
            laps: self.laps,
            ticks,
            completed_laps,
            section: obs.section,
            elapsed_ms: obs.elapsed_ms.max(0.0).round() as u32,
            best_ms: self.current_best_ms,
            new_record: self.new_record,
            record_notice: self.record_notice.clone(),
            race_metadata: self.competition.record_metadata().cloned(),
            best_metadata: self.current_best_metadata.clone(),
            position: obs.position,
            velocity: obs.velocity,
            distance: obs.continuous_distance,
            speed: self.speed.as_str().to_owned(),
            era: self.era,
            mode: if self.story.is_some() {
                "story"
            } else {
                self.mode.as_str()
            }
            .to_owned(),
            ghost: self.ghost.mode.clone(),
            ghost_status: self.ghost.status.clone(),
            physics_source: if self.eligibility.p872_baseline {
                Some("legacy_client_baseline")
            } else {
                self.legacy_stock.as_ref().map(|_| "legacy_local_stock")
            },
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(feature = "desktop")]
pub use host::world::studio::render_preview;

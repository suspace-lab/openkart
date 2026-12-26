//! Local best-ghost storage, KSV playback sampling, and best-run recording.
//!
//! Best ghosts live under `~/.openkart/ghosts/<pack-layout>/<track>/<speed>/<laps>/<mode>/best.ksv`
//! (or `$OPENKART_GHOST_DIR/...` for tests). Explicit `--ghost <file.ksv>`
//! playback decodes the full KSV through `openkart-replay` and fails loudly on
//! missing or corrupt files. The renderer's resident recorder supplies the
//! canonical encoded stamps for a newly completed best lap.
use crate::{
    host::{engine::RaceEngine, session::FrameObservation, NativeSession},
    options::{GhostStatus, RaceMode, SpeedGrade},
    Era,
};
use openkart_replay::{ghost::Ghost, ksv};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const GHOST_DIR_ENV: &str = "OPENKART_GHOST_DIR";
pub const BEST_GHOST_FILE: &str = "best.ksv";
pub const GHOST_DIRECTORY: &str = ".openkart";
pub const GHOST_SUBDIRECTORY: &str = "ghosts";
pub const MAX_KSV_FILE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_KSV_DECODED_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_KSV_SAMPLES: usize = 65_536;

fn read_ksv(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_KSV_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn safe_segment(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!("invalid ghost {name} path segment: {value:?}"));
    }
    Ok(())
}

/// Track-specific KSV Z encoding ceiling used by the original codec.
pub fn track_z_ceiling(track: &str) -> f64 {
    if track.eq_ignore_ascii_case("transformer_r02") {
        3000.0
    } else {
        1500.0
    }
}

fn home_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    let home = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = env::var_os("HOME");
    home.filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "cannot determine home directory for ghost storage".to_owned())
}

/// Ghost store root: `$OPENKART_GHOST_DIR` when set, else
/// `~/.openkart/ghosts`.
pub fn ghost_root() -> Result<PathBuf, String> {
    if let Some(value) = env::var_os(GHOST_DIR_ENV).filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(value));
    }
    Ok(home_dir()?.join(GHOST_DIRECTORY).join(GHOST_SUBDIRECTORY))
}

/// KSV v12 can carry OpenKart's competition metadata in its opaque blob.
const COMPETITION_TAG: &[u8] = b"OpenKart competition\0";

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct CompetitionIdentity {
    #[serde(skip)]
    root: Option<PathBuf>,
    pack_layout: String,
    track: String,
    speed: SpeedGrade,
    laps: u32,
    mode: RaceMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record_metadata: Option<RecordMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    physics: Option<u32>,
}

/// Frozen vehicle and garage data attached to a local best result.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecordMetadata {
    pub host: Option<String>,
    pub input_source: Option<String>,
    pub control_used: Option<bool>,
    pub kart: String,
    pub player_name: String,
    pub kart_item_id: Option<u16>,
    pub character: String,
    pub character_item_id: Option<u16>,
    pub kart_paint_id: Option<u32>,
    pub character_color_id: Option<u32>,
    pub factory_abilities: Vec<u16>,
    // Ignore legacy `garage` on read. The resolved build contains private pack tables.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub equipment: Option<Box<crate::RaceEquipmentSelection>>,
    pub performance_modified: bool,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct StoredRecord {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    physics: Option<u32>,
    pub best_time_ms: u32,
    pub metadata: RecordMetadata,
}

// The KSV track field only permits short ASCII identifiers. The opaque
// competition metadata retains the complete logical ID and physics binding.
fn ksv_track_id(track: &str) -> String {
    if track.contains('/') {
        use sha2::{Digest, Sha256};
        format!(
            "ok_{:x}",
            Sha256::digest(track.to_ascii_lowercase().as_bytes())
        )
    } else {
        track
            .split_once(':')
            .map_or(track, |(name, _)| name)
            .to_owned()
    }
}

impl CompetitionIdentity {
    pub fn new(layout: &str, track: &str, speed: SpeedGrade, laps: u32, mode: RaceMode) -> Self {
        Self {
            root: None,
            pack_layout: layout.to_ascii_lowercase(),
            track: track.to_ascii_lowercase(),
            speed,
            laps,
            mode,
            record_metadata: None,
            physics: None,
        }
    }

    /// Apply the race's era and physics version to a base pack identity.
    pub fn with_driving_rules(mut self, selection: Era) -> Self {
        let era = self.speed.driving_era(selection);
        if era != Era::Peak {
            self.pack_layout.push_str("-era-");
            self.pack_layout.push_str(era.as_str());
        }
        self.with_current_physics()
    }

    pub fn with_current_physics(mut self) -> Self {
        self.physics = Some(u32::from(crate::match_rules::PHYSICS_REVISION));
        self
    }

    pub fn with_record_metadata(mut self, metadata: RecordMetadata) -> Self {
        self.record_metadata = Some(metadata);
        self
    }

    pub fn record_metadata(&self) -> Option<&RecordMetadata> {
        self.record_metadata.as_ref()
    }

    pub fn set_player_name(&mut self, name: &str) {
        self.record_metadata
            .get_or_insert_with(Default::default)
            .player_name = name.to_owned();
    }

    pub fn set_character_color_id(&mut self, id: u32) {
        if let Some(metadata) = &mut self.record_metadata {
            metadata.character_color_id = Some(id);
        }
    }

    fn same_competition(&self, other: &Self) -> bool {
        self.pack_layout == other.pack_layout
            && self.track == other.track
            && self.speed == other.speed
            && self.laps == other.laps
            && self.mode == other.mode
            && self.physics == other.physics
    }

    pub fn path_in(&self, root: &Path) -> Result<PathBuf, String> {
        safe_segment("pack-layout", &self.pack_layout)?;
        let track_dir = if openkart_content::qualified_id(&self.track) {
            // Qualified package IDs are logical names, never paths.
            ksv_track_id(&self.track)
        } else if let Some((track, variant)) = self.track.split_once(':') {
            safe_segment("track", track)?;
            safe_segment("track variant", variant)?;
            format!("{track}@{variant}")
        } else {
            safe_segment("track", &self.track)?;
            self.track.clone()
        };
        let layout = self.physics.map_or_else(
            || self.pack_layout.clone(),
            |version| format!("{}@physics-{version}", self.pack_layout),
        );
        Ok(root
            .join(layout)
            .join(track_dir)
            .join(self.speed.as_str())
            .join(self.laps.to_string())
            .join(self.mode.as_str())
            .join(BEST_GHOST_FILE))
    }

    pub(crate) fn with_root(mut self, root: Option<PathBuf>) -> Self {
        self.root = root;
        self
    }

    fn root(&self) -> Result<PathBuf, String> {
        self.root.clone().map_or_else(ghost_root, Ok)
    }

    pub fn path(&self) -> Result<PathBuf, String> {
        self.path_in(&self.root()?)
    }

    pub fn import(&self, path: &Path) -> Result<GhostPlayback, String> {
        let playback = GhostPlayback::from_file(path)?;
        self.admit(path, &playback, false)?;
        Ok(playback)
    }

    // Legacy KSVs can be explicitly viewed using their available track/speed
    // fields. Their pack, lap count and rules cannot establish a stored best.
    pub(crate) fn admit(
        &self,
        path: &Path,
        playback: &GhostPlayback,
        stored: bool,
    ) -> Result<(), String> {
        let error = |reason: String| format!("{}: incompatible KSV: {reason}", path.display());
        let expected_track = ksv_track_id(&self.track);
        if !playback.track().eq_ignore_ascii_case(&expected_track) {
            return Err(error(format!(
                "track {:?} differs from {}",
                playback.track(),
                expected_track
            )));
        }
        let speed = self.speed.speed_type();
        if let Some(actual) = playback.speed() {
            if actual != i64::from(speed) {
                return Err(error(format!(
                    "speed {actual} differs from {} ({speed})",
                    self.speed.as_str()
                )));
            }
        }
        let blob: Vec<u8> = serde_json::from_value(playback.info()["opaqueBlob"].clone())
            .map_err(|err| error(format!("invalid metadata blob: {err}")))?;
        if let Some(bytes) = blob.strip_prefix(COMPETITION_TAG) {
            let actual: Self = serde_json::from_slice(bytes)
                .map_err(|err| error(format!("invalid competition identity: {err}")))?;
            if self.track.contains('/') {
                let ([track, kart, _], _) = playback.qualified_selection().map_err(error)?;
                if !self.track.eq_ignore_ascii_case(&track)
                    || self
                        .record_metadata
                        .as_ref()
                        .is_some_and(|m| m.kart != kart)
                {
                    return Err(error(
                        "Recorded driver does not match the selected competition".into(),
                    ));
                }
            }
            if actual.physics != self.physics {
                return Err(error(format!(
                    "competition physics version {:?} differs from {:?}",
                    actual.physics, self.physics
                )));
            }
            if !actual.same_competition(self) {
                return Err(error(format!(
                    "competition {}/{}/{}/{}/{} differs from {}/{}/{}/{}/{}",
                    actual.pack_layout,
                    actual.track,
                    actual.speed.as_str(),
                    actual.laps,
                    actual.mode.as_str(),
                    self.pack_layout,
                    self.track,
                    self.speed.as_str(),
                    self.laps,
                    self.mode.as_str(),
                )));
            }
        } else if stored || self.track.contains('/') {
            return Err(error(
                if stored {
                    "saved best is missing competition identity"
                } else {
                    "challenge requires a qualified competition identity"
                }
                .into(),
            ));
        }
        if self.physics.is_some() && !stored && !blob.starts_with(COMPETITION_TAG) {
            eprintln!(
                "{}: legacy KSV has no physics identity; playback cannot establish a local best",
                path.display()
            );
        }
        if stored {
            let duration_ms = playback.best_time_ms() as f64;
            if playback.info()["headerVersion"] != 12
                || playback.speed().is_none()
                || !(0. ..=f64::from(u32::MAX)).contains(&duration_ms)
                || duration_ms <= 0.
                || playback.tracks.len() != 1
                || playback.samples < 2
                || playback.tracks[0][0] != 0.
            {
                return Err(error(format!(
                    "saved best has incomplete playback metadata ({duration_ms} ms)"
                )));
            }
        }
        Ok(())
    }

    fn encode(&self, info: &mut Value) -> Result<(), String> {
        let mut blob = COMPETITION_TAG.to_vec();
        serde_json::to_writer(&mut blob, self).map_err(|err| err.to_string())?;
        info["opaqueBlob"] = json!(blob);
        Ok(())
    }

    pub fn report_legacy_best(&self) {
        let mut legacy = self.clone();
        legacy.physics = None;
        let Ok(root) = self.root() else { return };
        match legacy.load_best_record_in(&root) {
            Ok(Some(_)) => {
                if let Ok(path) = legacy.path_in(&root) {
                    eprintln!("{}: legacy best preserved separately because its physics version is unknown", path.display());
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("legacy best preserved but unreadable: {error}"),
        }
    }

    pub fn load_best(&self) -> Result<Option<GhostPlayback>, String> {
        self.load_at(&self.path()?)
    }

    fn load_best_record_in(&self, root: &Path) -> Result<Option<StoredRecord>, String> {
        let (record, issues) = self.read_best_record_in(root)?;
        for issue in issues {
            eprintln!("{issue}");
        }
        Ok(record)
    }

    pub fn read_best_record(&self) -> Result<(Option<StoredRecord>, Vec<String>), String> {
        self.read_best_record_in(&self.root()?)
    }

    fn read_best_record_in(
        &self,
        root: &Path,
    ) -> Result<(Option<StoredRecord>, Vec<String>), String> {
        let path = self.path_in(root)?;
        let mut issues = Vec::new();
        let mut read = |result| match result {
            Ok(record) => record,
            Err(error) => {
                issues.push(error);
                None
            }
        };
        let record = read(
            self.load_json_at(&path.with_extension("json"))
                .map_err(|err| err.message),
        );
        let ghost = read(
            self.load_at(&path)
                .and_then(|ghost| ghost.as_ref().map(record_from_ghost).transpose()),
        );
        Ok((faster_record(record, ghost), issues))
    }

    fn load_json_at(&self, path: &Path) -> Result<Option<StoredRecord>, BestReadError> {
        read_saved(path, fs::read(path), |bytes| {
            let record: StoredRecord = serde_json::from_slice(bytes)
                .map_err(|err| format!("invalid saved best record: {err}"))?;
            if record.physics != self.physics {
                return Err("incompatible saved best record physics version".into());
            }
            validate_record(&record)?;
            Ok(record)
        })
    }

    fn load_at(&self, path: &Path) -> Result<Option<GhostPlayback>, String> {
        self.read_ghost_at(path).map_err(|err| err.message)
    }

    fn read_ghost_at(&self, path: &Path) -> Result<Option<GhostPlayback>, BestReadError> {
        read_saved(path, read_ksv(path), |bytes| {
            let playback = GhostPlayback::from_ksv_bytes(bytes)
                .map_err(|err| format!("invalid saved best ghost: {err}"))?;
            self.admit(path, &playback, true)?;
            Ok(playback)
        })
    }
}

#[derive(Debug)]
struct BestReadError {
    message: String,
    invalid: bool,
}

fn read_saved<T>(
    path: &Path,
    bytes: io::Result<Vec<u8>>,
    decode: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Result<Option<T>, BestReadError> {
    let (message, invalid) = match bytes {
        Ok(bytes) => match decode(&bytes) {
            Ok(value) => return Ok(Some(value)),
            Err(err) => (err, true),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => (err.to_string(), false),
    };
    Err(BestReadError {
        message: format!("{message} ({})", path.display()),
        invalid,
    })
}

/// Called with the competition lock held. Link before unlinking so a failed
/// recovery always leaves the original bytes at one or both names.
fn recover_saved<T>(
    path: &Path,
    result: Result<Option<T>, BestReadError>,
    notices: &mut Vec<String>,
) -> Result<Option<T>, String> {
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) if !error.invalid => return Err(error.message),
        Err(error) => error.message,
    };
    let backup = (1..)
        .map(|index| {
            path.with_extension(format!(
                "{}.corrupt-{index}",
                path.extension().unwrap_or_default().to_string_lossy()
            ))
        })
        .find_map(|backup| match fs::hard_link(path, &backup) {
            Ok(()) => Some(Ok(backup)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => None,
            Err(err) => Some(Err(format!("{error}; cannot preserve damaged file: {err}"))),
        })
        .expect("backup name search is unbounded")?;
    #[cfg(unix)]
    fs::File::open(path.parent().expect("best directory"))
        .and_then(|dir| dir.sync_all())
        .map_err(|err| format!("{error}; cannot sync backup {}: {err}", backup.display()))?;
    fs::remove_file(path).map_err(|err| format!("{error}; cannot remove damaged entry: {err}"))?;
    notices.push(format!(
        "{error}; original preserved at {}",
        backup.display()
    ));
    Ok(None)
}

fn decode_payload(payload: &[u8]) -> Result<(Value, f64), String> {
    let try_ceiling = |ceiling: f64| -> Result<Value, String> {
        ksv::decode_bounded(payload, ceiling, MAX_KSV_SAMPLES)
            .map_err(|err| format!("invalid KSV payload: {err}"))
    };
    let mut ceiling = 1500.0;
    let mut info = match try_ceiling(ceiling) {
        Ok(info) => info,
        Err(_) => {
            ceiling = 3000.0;
            try_ceiling(ceiling)?
        }
    };
    let wanted = track_z_ceiling(info["trackName"].as_str().unwrap_or(""));
    if wanted != ceiling {
        info = try_ceiling(wanted)?;
        ceiling = wanted;
    }
    Ok((info, ceiling))
}

#[derive(Clone, Debug)]
pub struct GhostPlayback {
    info: Value,
    ceiling: f64,
    tracks: Vec<Vec<f64>>,
    best_time_ms: i64,
    track: String,
    speed: Option<i64>,
    time_offset_ms: f64,
    samples: usize,
    story_opponent_uniform: Option<u16>,
}

impl GhostPlayback {
    pub fn from_ksv_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 4 {
            return Err("KSV file is shorter than 4 bytes".into());
        }
        if bytes.len() as u64 > MAX_KSV_FILE_BYTES {
            return Err("KSV file exceeds the 8 MiB limit".into());
        }
        let length = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        if length != bytes.len() - 4 {
            return Err(format!(
                "KSV header length {length} does not match file length {}",
                bytes.len() - 4
            ));
        }
        let payload = openkart_archive::krdata::decode(&bytes[4..])
            .map_err(|err| format!("invalid KSV container: {err}"))?;
        if payload.len() > MAX_KSV_DECODED_BYTES {
            return Err("KSV decoded payload exceeds 4 MiB".into());
        }
        let (info, ceiling) = decode_payload(&payload)?;
        Self::from_info(info, ceiling)
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let bytes = read_ksv(path).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::from_ksv_bytes(&bytes).map_err(|err| format!("{}: {err}", path.display()))
    }

    pub fn from_info(info: Value, ceiling: f64) -> Result<Self, String> {
        let records = info["records"]
            .as_array()
            .ok_or_else(|| "KSV has no record array".to_owned())?;
        let players = info["players"]
            .as_array()
            .ok_or_else(|| "KSV has no player array".to_owned())?;
        if players.is_empty() || players.len() > 8 || records.len() != players.len() {
            return Err(format!(
                "KSV player/record count mismatch ({} players, {} records; expected 1–8 matching records)",
                players.len(), records.len()
            ));
        }
        validate_ksv_text_fields(&info, players)?;
        if !info["bestTimeMs"].is_null()
            && !info["bestTimeMs"]
                .as_i64()
                .is_some_and(|time| (0..=i64::from(u32::MAX)).contains(&time))
        {
            return Err("KSV bestTimeMs is outside the supported millisecond range".into());
        }
        let track = info["trackName"]
            .as_str()
            .ok_or_else(|| "KSV is missing trackName".to_owned())?;
        if track.is_empty()
            || track.len() > 96
            || !track
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || !track.as_bytes()[0].is_ascii_alphabetic()
        {
            return Err(format!(
                "KSV track {track:?} must match [A-Za-z][A-Za-z0-9_]{{0,95}}"
            ));
        }
        let mut tracks = Vec::with_capacity(records.len());
        for record in records {
            let mut words = Vec::new();
            let stamps = record["stamps"]
                .as_array()
                .ok_or_else(|| "KSV record has no stamp array".to_owned())?;
            if stamps.is_empty() || stamps.len() > MAX_KSV_SAMPLES {
                return Err(format!(
                    "KSV record must contain 1–{MAX_KSV_SAMPLES} stamps"
                ));
            }
            let mut previous_time = None;
            for stamp in stamps {
                let mut fields = [0.; 9];
                for (index, field) in ["time", "x", "y", "z", "w", "qx", "qy", "qz", "status"]
                    .into_iter()
                    .enumerate()
                {
                    let value = stamp[field]
                        .as_f64()
                        .ok_or_else(|| format!("KSV stamp is missing numeric {field}"))?;
                    if !value.is_finite() {
                        return Err(format!("KSV stamp has non-finite {field}"));
                    }
                    fields[index] = value;
                }
                if fields[0] < 0. || previous_time.is_some_and(|previous| fields[0] < previous) {
                    return Err("KSV stamps are not in playback order".into());
                }
                let quaternion_norm = fields[4..8]
                    .iter()
                    .map(|value| value * value)
                    .sum::<f64>()
                    .sqrt();
                if !(5000. ..=15000.).contains(&quaternion_norm) {
                    return Err(format!(
                        "KSV stamp quaternion norm {quaternion_norm} is outside 5000–15000"
                    ));
                }
                previous_time = Some(fields[0]);
                words.extend(fields);
            }
            if words.is_empty() {
                return Err("KSV playback record has no frames".into());
            }
            tracks.push(words);
        }
        let samples = tracks.iter().map(|words| words.len() / 9).sum();
        let best_time_ms = info["bestTimeMs"].as_i64().unwrap_or(0);
        let track = track.to_owned();
        let speed = info["speed"].as_i64();
        let last_time_ms = tracks[0][tracks[0].len() - 9] * 100.0;
        // Original KSV ghosts include the 7000 ms countdown before the race
        // clock starts. Our recorder arms at GO, so its stamp timeline starts
        // at 0. Detect the legacy countdown lead from duration-vs-best-time.
        let time_offset_ms = if best_time_ms > 0 && last_time_ms - best_time_ms as f64 > 2000.0 {
            (last_time_ms - best_time_ms as f64).max(0.0)
        } else {
            0.0
        };
        Ok(Self {
            info,
            ceiling,
            tracks,
            best_time_ms,
            track,
            speed,
            time_offset_ms,
            samples,
            story_opponent_uniform: None,
        })
    }

    pub fn drivers(&self) -> impl ExactSizeIterator<Item = (&[f64], &Value)> {
        self.tracks
            .iter()
            .enumerate()
            .map(|(index, words)| (words.as_slice(), &self.info["players"][index]))
    }

    pub(crate) fn vacant_start_slot(&self) -> u8 {
        self.vacant_start_slots()
            .next()
            .expect("at most eight playback drivers")
    }

    pub(crate) fn vacant_start_slots(&self) -> impl Iterator<Item = u8> {
        let mut occupied = [false; 9];
        for (_, player) in self.drivers() {
            if let Some(slot) = player["equipment"]["startSlot"]
                .as_u64()
                .and_then(|slot| occupied.get_mut(slot as usize))
            {
                *slot = true;
            }
        }
        // A replay has at most eight drivers, so the ninth grid slot can
        // accommodate the local driver even in a full replay challenge.
        occupied
            .into_iter()
            .enumerate()
            .filter_map(|(slot, used)| (!used).then_some(slot as u8))
    }

    fn competition_identity(&self) -> Option<CompetitionIdentity> {
        let blob: Vec<u8> = serde_json::from_value(self.info["opaqueBlob"].clone()).ok()?;
        serde_json::from_slice(blob.strip_prefix(COMPETITION_TAG)?).ok()
    }

    /// Overview renders positions only. Older files can still identify a
    /// course by its short KSV key, provided exactly one local ID matches.
    #[cfg(feature = "desktop")]
    pub(crate) fn overview_track<'a>(
        &self,
        tracks: impl IntoIterator<Item = &'a String>,
    ) -> Result<&'a str, String> {
        let mut matches = tracks.into_iter().filter(|id| {
            openkart_content::qualified_id(id)
                && ksv_track_id(id).eq_ignore_ascii_case(self.track())
        });
        let track = matches
            .next()
            .ok_or("No local course matches the recorded KSV track")?;
        if matches.next().is_some() {
            return Err("Ambiguous recorded KSV track".into());
        }
        let blob: Vec<u8> = serde_json::from_value(self.info["opaqueBlob"].clone())
            .map_err(|_| "Invalid KSV metadata")?;
        if let Some(bytes) = blob.strip_prefix(COMPETITION_TAG) {
            #[derive(serde::Deserialize)]
            struct Course {
                track: String,
            }
            let course: Course =
                serde_json::from_slice(bytes).map_err(|_| "Invalid KSV competition track")?;
            if !track.eq_ignore_ascii_case(&course.track) {
                return Err("KSV track conflicts with competition metadata".into());
            }
        }
        Ok(track)
    }

    pub(crate) fn qualified_selection(&self) -> Result<([String; 3], crate::RaceOptions), String> {
        if self.tracks.len() != 1 {
            return Err("Multi-driver KSV lacks per-driver qualified identities".into());
        }
        let identity = self
            .competition_identity()
            .ok_or("KSV lacks a qualified competition identity")?;
        let rider = identity
            .record_metadata
            .ok_or("KSV lacks recorded driver metadata")?;
        let ids = [identity.track, rider.kart, rider.character];
        if !ids.iter().all(|id| openkart_content::qualified_id(id)) {
            return Err(
                "Expected one recorded driver with qualified track, kart and character IDs".into(),
            );
        }
        Ok((
            ids,
            crate::RaceOptions {
                speed: identity.speed,
                mode: identity.mode,
                ..crate::RaceOptions::new(identity.laps)
            },
        ))
    }

    pub fn recorded_metadata(&self) -> Option<RecordMetadata> {
        self.competition_identity()?.record_metadata
    }

    pub fn info(&self) -> &Value {
        &self.info
    }
    pub fn ceiling(&self) -> f64 {
        self.ceiling
    }
    pub fn flat_words(&self) -> &[f64] {
        &self.tracks[0]
    }
    pub fn best_time_ms(&self) -> i64 {
        self.best_time_ms
    }
    pub fn track(&self) -> &str {
        &self.track
    }
    pub fn speed(&self) -> Option<i64> {
        self.speed
    }
    pub(crate) fn story_offset(&mut self, ms: i32) {
        // Scenario recordings can include a post-finish sequence. Anchor on GO.
        self.time_offset_ms = self.time_offset_ms.min(7000.) + f64::from(ms);
    }
    pub(crate) fn retain_first_story_driver(&mut self) {
        self.tracks.truncate(1);
        self.samples = self.tracks[0].len() / 9;
        for field in ["players", "records"] {
            self.info[field].as_array_mut().unwrap().truncate(1);
        }
    }
    pub(crate) fn apply_story_opponent_preset(
        &mut self,
        kart: Option<u16>,
        character: Option<u16>,
        kart_paint: Option<u16>,
        uniform: u16,
    ) {
        // Keep the recorded start slot and motion while applying the level's appearance.
        let equipment = &mut self.info["players"][0]["equipment"];
        if let Some(kart) = kart {
            equipment["kart"] = json!(kart);
        }
        if kart.is_some() || kart_paint.is_some() {
            equipment["kartPaint"] = json!(kart_paint);
        }
        if let Some(character) = character {
            equipment["character"] = json!(character);
            equipment["characterColor"] = Value::Null;
        }
        self.story_opponent_uniform = Some(uniform);
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn story_opponent_uniform(&self) -> Option<u16> {
        self.story_opponent_uniform
    }
    pub fn time_offset_ms(&self) -> f64 {
        self.time_offset_ms
    }
    pub fn samples(&self) -> usize {
        self.samples
    }
    pub fn sampler(&self) -> Result<GhostSampler, String> {
        GhostSampler::new(self.flat_words(), self.time_offset_ms)
    }
    pub fn sample(&mut self, elapsed_ms: f64) -> Result<GhostSample, String> {
        self.sampler()?.sample(elapsed_ms)
    }
}

fn ksv_text(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_owned());
    }
    let words = value["$utf16"].as_array()?;
    let words: Vec<u16> = words
        .iter()
        .map(|word| u16::try_from(word.as_u64()?).ok())
        .collect::<Option<_>>()?;
    Some(String::from_utf16_lossy(&words))
}

pub(super) fn player_name(player: &Value) -> Option<String> {
    let mut name = ksv_text(&player["playerName"])?;
    while name.len() > 128 {
        name.pop();
    }
    (!name.trim().is_empty()).then_some(name)
}

fn validate_ksv_text_fields(info: &Value, players: &[Value]) -> Result<(), String> {
    for (field, max_bytes) in [
        ("recordTitle", 256),
        ("description", 1024),
        ("recorderName", 128),
        ("recorderAccount", 128),
    ] {
        if let Some(value) = info.get(field) {
            let text = ksv_text(value).ok_or_else(|| format!("KSV {field} must be text"))?;
            if text.len() > max_bytes {
                return Err(format!("KSV {field} exceeds {max_bytes} bytes"));
            }
        }
    }
    for (index, player) in players.iter().enumerate() {
        for (field, max_bytes) in [("playerName", 128), ("clubName", 128)] {
            if let Some(value) = player.get(field) {
                let text = ksv_text(value)
                    .ok_or_else(|| format!("KSV player {index} {field} must be text"))?;
                if text.len() > max_bytes {
                    return Err(format!(
                        "KSV player {index} {field} exceeds {max_bytes} bytes"
                    ));
                }
            }
        }
        let equipment = &player["equipment"];
        if let Some(value) = equipment.get("plateText") {
            let text = ksv_text(value)
                .ok_or_else(|| format!("KSV player {index} plateText must be text"))?;
            if text.len() > 128 {
                return Err(format!("KSV player {index} plateText exceeds 128 bytes"));
            }
        }
    }
    Ok(())
}

fn faster_record(a: Option<StoredRecord>, b: Option<StoredRecord>) -> Option<StoredRecord> {
    match (a, b) {
        (Some(a), Some(b)) if a.best_time_ms <= b.best_time_ms => Some(a),
        (_, Some(b)) => Some(b),
        (a, None) => a,
    }
}

fn validate_record(record: &StoredRecord) -> Result<(), String> {
    if record.version != 1 || record.best_time_ms == 0 {
        return Err("unsupported record version or non-positive best time".into());
    }
    if record.metadata.kart.len() > 256
        || record.metadata.character.len() > 256
        || record.metadata.factory_abilities.len() > 64
    {
        return Err("record metadata exceeds its field limits".into());
    }
    Ok(())
}

fn record_from_ghost(playback: &GhostPlayback) -> Result<StoredRecord, String> {
    let best_time_ms = u32::try_from(playback.best_time_ms())
        .ok()
        .filter(|time| *time > 0)
        .ok_or_else(|| "saved best has an invalid bestTimeMs".to_owned())?;
    let metadata = playback.recorded_metadata().unwrap_or_default();
    Ok(StoredRecord {
        version: 1,
        physics: playback
            .competition_identity()
            .and_then(|identity| identity.physics),
        best_time_ms,
        metadata,
    })
}

/// Encoded nine-field KSV stamps received from the native recorder.
pub fn build_ksv_info(
    track: &str,
    speed_byte: u8,
    best_time_ms: i64,
    stamps: &[f64],
) -> Result<Value, String> {
    build_ksv_info_with_metadata(track, speed_byte, best_time_ms, stamps, None, 0)
}

fn build_ksv_info_with_metadata(
    track: &str,
    speed_byte: u8,
    best_time_ms: i64,
    stamps: &[f64],
    metadata: Option<&RecordMetadata>,
    start_slot: u8,
) -> Result<Value, String> {
    if stamps.is_empty() || stamps.len() % 9 != 0 {
        return Err("recorded ghost does not contain complete KSV stamps".into());
    }
    let mut rows = Vec::with_capacity(stamps.len() / 9);
    for chunk in stamps.chunks_exact(9) {
        rows.push(json!({
            "time": chunk[0],
            "x": chunk[1],
            "y": chunk[2],
            "z": chunk[3],
            "w": chunk[4],
            "qx": chunk[5],
            "qy": chunk[6],
            "qz": chunk[7],
            "status": chunk[8],
        }));
    }
    let equipment = json!({
        "character": metadata.and_then(|metadata| metadata.character_item_id).unwrap_or(0),
        "kartPaint": metadata.and_then(|metadata| metadata.kart_paint_id).unwrap_or(0),
        "characterColor": metadata.and_then(|metadata| metadata.character_color_id).unwrap_or(0),
        "kart": metadata.and_then(|metadata| metadata.kart_item_id).unwrap_or(0),
        "plate": 0,
        "goggle": 0,
        "balloon": 0,
        "equ2": 0,
        "headband": 0,
        "replay": 0,
        "cane": 0,
        "equ3": 0,
        "apparel": 0,
        "equ4": 0,
        "plateText": "",
        "startSlot": start_slot,
        "unknownPlayerFlag": 0,
        "equ5": 0,
        "equ6": 0,
        "equ7": 0,
        "equ8": 0,
        "equ9": 0,
        "equ10": 0,
        "equ11": 0,
        "equ12": 0,
    });
    Ok(json!({
        "headerVersion": 12,
        "recordTitle": "",
        "regionCode": 0,
        "unknown1_1": 255,
        "contestType": 9,
        "playerNameHash": 0,
        "unknown1_2": 0,
        "recorderAccount": "",
        "recorderName": "OpenKart",
        "recordingDateDays": 0,
        "recordingDateTime": 0,
        "recordChecksum": 0,
        "isOfficial": false,
        "description": "",
        "trackName": track,
        "unknown3": 0,
        "bestTimeMs": best_time_ms,
        "contestImg": "",
        "opaqueBlob": [0, 0, 0, 0],
        "unknown6": 0,
        "speed": speed_byte,
        "unknown7": 0,
        "players": [{
            "playerName": metadata.map(|metadata| metadata.player_name.as_str())
                .filter(|name| !name.is_empty()).unwrap_or(crate::DEFAULT_NICKNAME),
            "clubName": "",
            "equipment": equipment,
        }],
        "recordVersion": 12,
        "records": [{ "stamps": rows }],
    }))
}

/// Encode a complete KSV file (`u32 length` + KRData envelope + payload) using
/// the same canonical compressor as the native KSV writer.
pub fn encode_ksv_bytes(info: &Value, ceiling: f64) -> Result<Vec<u8>, String> {
    let payload = ksv::encode(info, ceiling)?;
    let compressed =
        openkart_race_engine::canonical_deflate9(&payload).map_err(|err| err.to_string())?;
    let envelope = openkart_replay::krdata::encode_envelope(&payload, &compressed);
    let mut file = (envelope.len() as u32).to_le_bytes().to_vec();
    file.extend_from_slice(&envelope);
    Ok(file)
}

/// Read a KSV file directly when the caller needs a diagnostic for an invalid file.
pub fn load_best_file(path: &Path) -> Result<Option<GhostPlayback>, String> {
    match read_ksv(path) {
        Ok(bytes) => GhostPlayback::from_ksv_bytes(&bytes)
            .map(Some)
            .map_err(|err| format!("{}: invalid saved best ghost: {err}", path.display())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{}: {err}", path.display())),
    }
}

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[cfg(unix)]
fn directory_sync_boundary(root: &Path) -> io::Result<&Path> {
    root.ancestors()
        .find(|dir| dir.is_dir() || dir.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no existing ghost directory ancestor",
            )
        })
}

#[cfg(unix)]
fn sync_directory_chain(
    leaf: &Path,
    boundary: &Path,
    mut sync: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    for dir in leaf.ancestors() {
        let opened = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        sync(opened)?;
        if dir == boundary {
            break;
        }
    }
    Ok(())
}

fn lock_best(identity: &CompetitionIdentity, root: &Path) -> Result<fs::File, String> {
    let path = identity.path_in(root)?;
    let parent = path.parent().ok_or("missing best record directory")?;
    let with_path = |err: io::Error| format!("{}: {err}", path.display());
    #[cfg(unix)]
    let boundary = directory_sync_boundary(root).map_err(with_path)?;
    fs::create_dir_all(parent).map_err(with_path)?;
    // Keep the lock file in place. Unlinking it could give competing writers
    // different inodes to lock while another process is already waiting.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(with_path)?;
    fs2::FileExt::lock_exclusive(&lock).map_err(with_path)?;
    #[cfg(unix)]
    sync_directory_chain(parent, boundary, |dir| fs::File::open(dir)?.sync_all())
        .map_err(with_path)?;
    Ok(lock)
}

#[cfg(test)]
fn compare_and_replace(
    identity: &CompetitionIdentity,
    root: &Path,
    bytes: &[u8],
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<bool, String> {
    let _lock = lock_best(identity, root)?;
    replace_ghost_if_faster(identity, root, bytes, replace)
}

fn replace_ghost_if_faster(
    identity: &CompetitionIdentity,
    root: &Path,
    bytes: &[u8],
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<bool, String> {
    let path = &identity.path_in(root)?;
    let candidate = GhostPlayback::from_ksv_bytes(bytes)
        .map_err(|err| format!("{}: invalid candidate: {err}", path.display()))?;
    identity.admit(path, &candidate, true)?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("{}: missing ghost directory", path.display()))?;
    let with_path = |err: io::Error| format!("{}: {err}", path.display());
    #[cfg(unix)]
    let directory_boundary = directory_sync_boundary(root).map_err(with_path)?;
    fs::create_dir_all(parent).map_err(with_path)?;
    let sync_directories = || {
        #[cfg(unix)]
        sync_directory_chain(parent, directory_boundary, |dir| {
            fs::File::open(dir)?.sync_all()
        })
        .map_err(with_path)?;
        Ok::<(), String>(())
    };
    let incumbent = identity.load_at(path)?;
    if incumbent.is_some_and(|best| best.best_time_ms() <= candidate.best_time_ms()) {
        sync_directories()?;
        return Ok(false);
    }

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let (temporary, mut file) = loop {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(
            ".best.{}.{nonce}.{sequence}.tmp",
            std::process::id()
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(with_path(err)),
        }
    };
    let prepared = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = prepared.and_then(|()| replace(&temporary, path)) {
        let _ = fs::remove_file(&temporary);
        return Err(with_path(err));
    }
    sync_directories()?;
    Ok(true)
}

fn compare_record_and_replace(
    identity: &CompetitionIdentity,
    root: &Path,
    record: &StoredRecord,
) -> Result<bool, String> {
    validate_record(record)?;
    let ghost_path = identity.path_in(root)?;
    let path = ghost_path.with_extension("json");
    let parent = path
        .parent()
        .ok_or_else(|| format!("{}: missing record directory", path.display()))?;
    let with_path = |err: io::Error| format!("{}: {err}", path.display());
    #[cfg(unix)]
    let directory_boundary = directory_sync_boundary(root).map_err(with_path)?;
    fs::create_dir_all(parent).map_err(with_path)?;
    let incumbent = identity.load_json_at(&path).map_err(|err| err.message)?;
    if incumbent.is_some_and(|best| best.best_time_ms <= record.best_time_ms) {
        return Ok(false);
    }
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|err| err.to_string())?;
    bytes.push(b'\n');
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let (temporary, mut file) = loop {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(
            ".best-record.{}.{nonce}.{sequence}.tmp",
            std::process::id()
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(with_path(err)),
        }
    };
    let prepared = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = prepared.and_then(|()| fs::rename(&temporary, &path)) {
        let _ = fs::remove_file(&temporary);
        return Err(with_path(err));
    }
    #[cfg(unix)]
    sync_directory_chain(parent, directory_boundary, |dir| {
        fs::File::open(dir)?.sync_all()
    })
    .map_err(with_path)?;
    Ok(true)
}

pub fn status_for_playback(mode: String, playback: &GhostPlayback) -> GhostStatus {
    GhostStatus {
        mode,
        status: if playback.competition_identity().is_none() {
            "loaded legacy playback (physics and speed grade unverified)"
        } else {
            "loaded"
        }
        .into(),
        track: Some(playback.track().to_owned()),
        best_time_ms: Some(playback.best_time_ms()),
        samples: Some(playback.samples()),
    }
}

pub fn best_status(loaded: Option<&GhostPlayback>) -> GhostStatus {
    match loaded {
        Some(playback) => GhostStatus {
            mode: "best".into(),
            status: "loaded local best ghost".into(),
            track: Some(playback.track().to_owned()),
            best_time_ms: Some(playback.best_time_ms()),
            samples: Some(playback.samples()),
        },
        None => GhostStatus {
            mode: "best".into(),
            status: "no saved best ghost; recording armed".into(),
            track: None,
            best_time_ms: None,
            samples: None,
        },
    }
}

fn animation_state(status: u32) -> u32 {
    if status & 8192 != 0 && status & 4096 == 0 {
        10
    } else {
        [0, 3, 4, 2, 18, 13, 14, 1][(status & 7) as usize]
    }
}

#[derive(Clone, Debug)]
pub struct GhostSample {
    pub time_ms: f64,
    pub position: [f64; 3],
    pub basis: [[f64; 3]; 3],
    pub velocity: [f64; 3],
    pub status: u32,
    pub animation_state: u32,
    pub booster_state: u32,
    pub speed_kmh: f64,
    pub forward_speed: f64,
    pub raw_steer: f64,
    pub wheel_steer: f64,
    pub wheel_spin_speed: f64,
    pub visible: bool,
}

pub struct GhostSampler {
    ghost: Ghost,
    pub(crate) words: Vec<f64>,
    time_offset_ms: f64,
    last_time_ms: Option<f64>,
}

impl GhostSampler {
    pub fn new(words: &[f64], time_offset_ms: f64) -> Result<Self, String> {
        Ok(Self {
            ghost: Ghost::new(words)?,
            words: words.to_vec(),
            time_offset_ms,
            last_time_ms: None,
        })
    }
    pub fn effective_time_ms(&self, elapsed_ms: f64) -> f64 {
        (elapsed_ms.max(0.0) + self.time_offset_ms).max(0.)
    }
    pub fn last_time_ms(&self) -> Option<f64> {
        self.last_time_ms
    }
    pub fn reset(&mut self) -> Result<(), String> {
        self.ghost = Ghost::new(&self.words)?;
        self.last_time_ms = None;
        Ok(())
    }
    pub fn sample(&mut self, elapsed_ms: f64) -> Result<GhostSample, String> {
        let time = self.effective_time_ms(elapsed_ms);
        self.ghost
            .command(0, &[time], "native")
            .map_err(|err| format!("ghost sample: {err}"))?;
        let (position, basis, _velocity, status, time_ms) = self
            .ghost
            .actor()
            .ok_or_else(|| "ghost pose was not sampled".to_owned())?;
        let motion = self
            .ghost
            .view_motion()
            .ok_or_else(|| "ghost view motion was not sampled".to_owned())?;
        self.last_time_ms = Some(time_ms);
        let state = animation_state(status);
        Ok(GhostSample {
            time_ms,
            position,
            basis,
            velocity: motion.velocity,
            status,
            animation_state: state,
            booster_state: if status & 8192 != 0 && status & 4096 == 0 {
                4
            } else {
                0
            },
            speed_kmh: motion.display_speed,
            forward_speed: motion.forward_speed,
            raw_steer: motion.raw_steer,
            wheel_steer: motion.raw_steer,
            wheel_spin_speed: motion.display_speed,
            visible: true,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SavedBest {
    pub record_written: bool,
    pub path: PathBuf,
    pub best_time_ms: i64,
    pub samples: usize,
    pub new_record: bool,
    pub ghost_saved: bool,
    pub ghost_time_ms: i64,
    pub ghost_error: Option<String>,
    pub recovery: Vec<String>,
    pub metadata: RecordMetadata,
}

/// Native recorder owner for an ordinary race. It records the local best
/// independently of whether this race displays a ghost, then stores a KSV
/// playback when usable samples are available.
pub struct BestRecorder {
    ceiling: f64,
    competition: CompetitionIdentity,
    track: String,
    recorder: Option<u32>,
    start_slot: u8,
}

fn export_new(path: &Path, bytes: &[u8]) -> &'static str {
    let write = || -> io::Result<()> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    };
    match write() {
        Ok(()) => "saved",
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => "exists",
        Err(_) => "writeFailed",
    }
}

#[test]
fn standalone_export_never_replaces() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("test.ksv");
    assert_eq!(export_new(&path, b"first"), "saved");
    assert_eq!(export_new(&path, b"next"), "exists");
    assert_eq!(fs::read(path).unwrap(), b"first");
}

impl BestRecorder {
    pub fn new(competition: CompetitionIdentity, track: &str) -> Self {
        Self {
            ceiling: track_z_ceiling(track),
            competition,
            track: track.to_owned(),
            recorder: None,
            start_slot: 0,
        }
    }

    pub(crate) fn with_start_slot(mut self, start_slot: u8) -> Self {
        self.start_slot = start_slot;
        self
    }

    pub(crate) fn set_origin(&mut self, origin: crate::session::Origin) {
        if let Some(m) = &mut self.competition.record_metadata {
            m.host = Some(origin.host.into());
            m.input_source = Some(origin.input_source.into());
            m.control_used = Some(origin.control_used);
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recorder.is_some()
    }

    /// Bind before racing so the renderer owns every sample through the finish.
    pub fn arm_before_start<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
        obs: &FrameObservation,
    ) -> Result<(), String> {
        self.arm_for_phase(session, obs.phase)
    }

    fn arm_for_phase<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
        phase: u32,
    ) -> Result<(), String> {
        if self.recorder.is_some() || phase != 1 {
            return Ok(());
        }
        let recorder = session
            .engine
            .recording_create(self.ceiling)
            .map_err(|err| format!("ghost recorder create: {err}"))?;
        if let Err(err) = session
            .engine
            .recording_bind(session.session, session.race, recorder)
        {
            let _ = session.engine.recording_command(recorder, 8, &[]);
            return Err(format!("ghost recorder bind: {err}"));
        }
        self.recorder = Some(recorder);
        Ok(())
    }

    /// Export and persist the completed recording. An existing faster result
    /// can still need an updated or repaired playback.
    pub fn finish_and_save<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
    ) -> Result<Option<SavedBest>, String> {
        self.finish(session, None, true, &mut None)
    }

    pub(crate) fn finish<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
        output: Option<&Path>,
        pb: bool,
        status: &mut Option<&'static str>,
    ) -> Result<Option<SavedBest>, String> {
        let Some(recorder) = self.recorder.take() else {
            return Ok(None);
        };
        let recorded = (|| {
            let status = session
                .engine
                .recording_command(recorder, 11, &[])
                .map_err(|err| format!("ghost recorder completion: {err}"))?;
            match status.as_slice() {
                [0.] => Ok(None),
                [1., elapsed] if session.last.finished && elapsed.is_finite() && *elapsed > 0. => {
                    let export = session
                        .engine
                        .recording_command(recorder, 5, &[])
                        .map_err(|err| format!("ghost recorder export: {err}"));
                    Ok(Some((elapsed.round() as i64, export)))
                }
                [2.] if session.last.finished
                    && session.last.elapsed_ms.is_finite()
                    && session.last.elapsed_ms > 0. =>
                {
                    Ok(Some((
                        session.last.elapsed_ms.round() as i64,
                        Err("no complete KSV sample stream was available".into()),
                    )))
                }
                _ => Err("ghost recorder returned an invalid finish result".to_owned()),
            }
        })();
        let _ = session.engine.recording_command(recorder, 8, &[]);
        let Some((best_time_ms, stamps)) = recorded? else {
            return Ok(None);
        };
        if let Some(path) = output {
            if let Ok(words) = &stamps {
                if words.len() >= 18 {
                    *status = Some(match self.encoded(best_time_ms, words) {
                        Ok(bytes) => export_new(path, &bytes),
                        Err(_) => "encodeFailed",
                    });
                }
            }
        }
        if !pb {
            return Ok(None);
        }
        self.save_in(&self.competition.root()?, best_time_ms, stamps)
            .map(Some)
    }

    fn encoded(&self, best_time_ms: i64, stamps: &[f64]) -> Result<Vec<u8>, String> {
        let mut info = build_ksv_info_with_metadata(
            &ksv_track_id(&self.track),
            self.competition.speed.speed_type(),
            best_time_ms,
            stamps,
            self.competition.record_metadata.as_ref(),
            self.start_slot,
        )?;
        self.competition.encode(&mut info)?;
        encode_ksv_bytes(&info, self.ceiling)
    }

    fn save_in(
        &self,
        root: &Path,
        best_time_ms: i64,
        stamps: Result<Vec<f64>, String>,
    ) -> Result<SavedBest, String> {
        let path = self.competition.path_in(root)?;
        let best_time_ms_u32 = u32::try_from(best_time_ms)
            .ok()
            .filter(|time| *time > 0)
            .ok_or_else(|| {
                format!(
                    "{}: finished time is outside the record range",
                    path.display()
                )
            })?;
        let record = StoredRecord {
            version: 1,
            physics: self.competition.physics,
            best_time_ms: best_time_ms_u32,
            metadata: self.competition.record_metadata.clone().unwrap_or_default(),
        };
        let _lock = lock_best(&self.competition, root)?;
        let mut recovery = Vec::new();
        let record_path = path.with_extension("json");
        let json = recover_saved(
            &record_path,
            self.competition.load_json_at(&record_path),
            &mut recovery,
        )?;
        let old_ghost = recover_saved(&path, self.competition.read_ghost_at(&path), &mut recovery);
        if json.is_none() {
            if let Err(error) = &old_ghost {
                return Err(error.clone());
            }
        }
        let ghost_record = old_ghost
            .as_ref()
            .ok()
            .and_then(|ghost| ghost.as_ref())
            .map(record_from_ghost)
            .transpose()?;
        let incumbent = faster_record(json, ghost_record);
        let new_record = incumbent
            .as_ref()
            .is_none_or(|best| best.best_time_ms > best_time_ms_u32);
        let best = if new_record {
            record
        } else {
            incumbent.expect("incumbent beat candidate")
        };
        // Commit the PB independently before writing optional playback. A
        // failed JSON write must not install a faster ghost behind the receipt.
        let record_written = compare_record_and_replace(&self.competition, root, &best)?;
        let mut sample_count = 0;
        let ghost_attempt = (|| {
            old_ghost?;
            let stamps = stamps?;
            sample_count = stamps.len() / 9;
            if stamps.len() < 18 {
                return Err("no complete KSV sample stream was available".into());
            }
            let encoded = self.encoded(best_time_ms, &stamps)?;
            replace_ghost_if_faster(&self.competition, root, &encoded, |src, dst| {
                fs::rename(src, dst)
            })
        })();
        let (ghost_saved, ghost_error) = match ghost_attempt {
            Ok(saved) => (saved, None),
            Err(error) => {
                eprintln!("best ghost was not written: {error}");
                (false, Some(error))
            }
        };
        Ok(SavedBest {
            record_written,
            path,
            best_time_ms: i64::from(best.best_time_ms),
            metadata: best.metadata,
            samples: sample_count,
            new_record: new_record && record_written,
            ghost_saved,
            ghost_time_ms: best_time_ms,
            ghost_error,
            recovery,
        })
    }

    pub fn cancel<E: RaceEngine>(&mut self, session: &mut NativeSession<E>) {
        if let Some(recorder) = self.recorder.take() {
            let _ = session.engine.recording_command(recorder, 8, &[]);
        }
    }
}

/// Synthetic test fixture helper: build a small KSV playback with gentle
/// forward motion along the authored x axis.
pub fn synthetic_ksv(
    track: &str,
    best_time_ms: i64,
    samples: &[(i16, i16, i16, i16)],
) -> Result<GhostPlayback, String> {
    let mut stamps = Vec::with_capacity(samples.len() * 9);
    for &(time, x, y, z) in samples {
        stamps.extend_from_slice(&[
            f64::from(time),
            f64::from(x),
            f64::from(y),
            f64::from(z),
            10000.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ]);
    }
    let info = build_ksv_info(track, 7, best_time_ms, &stamps)?;
    let bytes = encode_ksv_bytes(&info, track_z_ceiling(track))?;
    GhostPlayback::from_ksv_bytes(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "openkart-ghost-unit-{}-{id}-{label}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn competition() -> CompetitionIdentity {
        CompetitionIdentity::new(
            "p3553",
            "village_R01",
            SpeedGrade::Standard,
            3,
            RaceMode::TimeAttack,
        )
    }

    fn candidate(identity: &CompetitionIdentity, millis: i64) -> Vec<u8> {
        let mut info = synthetic_ksv(
            "village_R01",
            millis,
            &[(0, 0, 0, 0), ((millis / 100) as i16, 80, 0, 0)],
        )
        .unwrap()
        .info()
        .clone();
        identity.encode(&mut info).unwrap();
        encode_ksv_bytes(&info, 1500.).unwrap()
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn best_retry_reloads_saved_runs_and_releases_bad_playback() {
        use crate::{GhostMode, Race, RaceOptions};

        // Isolate the process-wide store override from concurrent tests.
        const CHILD: &str = "OPENKART_RETRY_TEST_ROOT";
        let Some(root) = env::var_os(CHILD) else {
            let temp = TempDir::new("retry");
            let status = std::process::Command::new(env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "host::ghost::tests::best_retry_reloads_saved_runs_and_releases_bad_playback",
                ])
                .env(GHOST_DIR_ENV, temp.path())
                .env(CHILD, temp.path())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        };
        assert_eq!(env::var_os(GHOST_DIR_ENV).as_ref(), Some(&root));
        let pack = PathBuf::from(env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let load = |ghost| {
            let mut options = RaceOptions::new(1);
            options.ghost = ghost;
            Race::load_with_options(&pack, "village_R01", "dragonSaberX", "bazzi", options).unwrap()
        };
        let mut race = load(GhostMode::Best);
        assert!(race.ghost_playback.is_none());
        assert_eq!(race.start_slot(), 0);
        let path = race.competition.path().unwrap();
        for (time, changed, target, slot) in [
            (2500, true, 2500, 1),
            (1800, true, 1800, 0),
            (2200, false, 1800, 0),
        ] {
            let words = GhostPlayback::from_ksv_bytes(&candidate(&race.competition, time))
                .unwrap()
                .flat_words()
                .to_vec();
            let saved = BestRecorder::new(race.competition.clone(), "village_R01")
                .with_start_slot(race.start_slot())
                .save_in(Path::new(&root), time, Ok(words))
                .unwrap();
            assert_eq!(saved.ghost_saved, changed);
            race.apply_save_result(Ok(Some(saved)));
            assert_eq!(race.refresh_best_for_retry(), changed);
            assert_eq!(race.ghost_playback.as_ref().unwrap().best_time_ms(), target);
            assert_eq!(race.start_slot(), slot);
        }
        let mut explicit = load(GhostMode::Path(path.clone()));
        let mut off = load(GhostMode::Off);
        fs::write(&path, b"bad").unwrap();
        assert!(race.refresh_best_for_retry());
        assert!(race.ghost_playback.is_none());
        assert_eq!(race.start_slot(), 0);
        assert!(race.ghost.status.contains("invalid saved best ghost"));
        assert_eq!(race.current_best_ms, Some(1800));
        assert!(!explicit.refresh_best_for_retry());
        assert_eq!(explicit.ghost_playback.unwrap().best_time_ms(), 1800);
        assert!(!off.refresh_best_for_retry());
        assert!(off.ghost_playback.is_none());
    }

    #[test]
    fn explicit_root_wins_without_leaking_into_replay_metadata() {
        let dir = TempDir::new("isolated");
        let identity = competition();
        let isolated = identity.clone().with_root(Some(dir.path().to_owned()));
        assert_eq!(
            isolated.path().unwrap(),
            identity.path_in(dir.path()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&isolated).unwrap(),
            serde_json::to_value(&identity).unwrap()
        );
        assert!(isolated.read_best_record().unwrap().0.is_none());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn auto_follows_speed_and_preserves_explicit_record_keys() {
        use crate::RaceOptions;
        use SpeedGrade::*;
        assert_eq!(RaceOptions::new(1).era, Era::Auto);
        let mut seen = std::collections::HashSet::new();
        for (speeds, expected, key) in [
            (
                &[Standard, Infinite, S0, S4, S5, S8][..],
                Era::Modern,
                "-era-modern",
            ),
            (
                &[Rookie, Beginner, L3, L2, L1, Pro],
                Era::Origin,
                "-era-origin",
            ),
            (&[S1, S2, S3], Era::Peak, ""),
        ] {
            for &speed in speeds {
                assert!(seen.insert(speed));
                let auto = speed.driving_era(Era::Auto);
                assert_eq!(auto, expected);
                let base =
                    CompetitionIdentity::new("pack", "track", speed, 1, RaceMode::TimeAttack);
                let layout = |era| base.clone().with_driving_rules(era).pack_layout;
                assert_eq!(layout(Era::Auto), format!("pack{key}"));
                assert_eq!(layout(Era::Auto), layout(expected));
                let mut keys = std::collections::HashSet::new();
                for selected in Era::ALL.into_iter().filter(|e| *e != Era::Auto) {
                    let effective = speed.driving_era(selected);
                    assert_eq!(effective, selected);
                    if selected != Era::Peak {
                        assert_eq!(layout(selected), format!("pack-era-{}", selected.as_str()));
                    }
                    assert!(keys.insert(layout(selected)));
                }
            }
        }
        assert_eq!(seen.len(), SpeedGrade::ALL.len());
    }

    #[test]
    fn track_variants_and_practice_use_separate_record_paths() {
        let base = competition().with_current_physics();
        let mut variant = base.clone();
        variant.track = "village_R01:alternate".into();
        let mut practice = base.clone();
        practice.mode = RaceMode::InfiniteBoost;
        let root = Path::new("ghosts");
        let normal_path = base.path_in(root).unwrap();
        assert_ne!(variant.path_in(root).unwrap(), normal_path);
        assert_ne!(practice.path_in(root).unwrap(), normal_path);
        let alternate = GhostPlayback::from_ksv_bytes(&candidate(&variant, 2000)).unwrap();
        assert!(base.admit(&normal_path, &alternate, true).is_err());
    }

    #[test]
    fn stale_writer_cannot_clobber_new_best() {
        let temp = TempDir::new("competing");
        let identity = competition();
        let path = identity.path_in(temp.path()).unwrap();
        assert!(path.ends_with("p3553/village_r01/standard/3/time-attack/best.ksv"));
        let slow = candidate(&identity, 2500);
        let fast = candidate(&identity, 1500);
        let replace = |a: &Path, b: &Path| fs::rename(a, b);
        assert!(
            compare_and_replace(&identity, temp.path(), &candidate(&identity, 3000), replace)
                .unwrap()
        );
        std::thread::scope(|scope| {
            let (ready, start) = std::sync::mpsc::channel();
            let (finished, wait) = std::sync::mpsc::channel();
            let identity = &identity;
            let path = &path;
            let slow = &slow;
            let root = temp.path();
            scope.spawn(move || {
                assert_eq!(
                    identity.load_at(path).unwrap().unwrap().best_time_ms(),
                    3000
                );
                ready.send(()).unwrap();
                wait.recv().unwrap();
                assert!(!compare_and_replace(identity, root, slow, replace).unwrap());
            });
            start.recv().unwrap();
            assert!(compare_and_replace(identity, root, &fast, replace).unwrap());
            finished.send(()).unwrap();
        });
        assert_eq!(fs::read(path).unwrap(), fast);
    }

    #[test]
    fn concurrent_writers_keep_the_fastest_candidate() {
        let temp = TempDir::new("concurrent");
        let identity = competition();
        let path = identity.path_in(temp.path()).unwrap();
        let times = [1700, 1600, 2300, 1500, 2000, 1800];
        let barrier = std::sync::Barrier::new(times.len());
        std::thread::scope(|scope| {
            for millis in times {
                let (identity, root, barrier) = (&identity, temp.path(), &barrier);
                scope.spawn(move || {
                    let bytes = candidate(identity, millis);
                    barrier.wait();
                    compare_and_replace(identity, root, &bytes, |a, b| fs::rename(a, b)).unwrap();
                });
            }
        });
        assert_eq!(
            identity.load_at(&path).unwrap().unwrap().best_time_ms(),
            1500
        );
    }

    #[test]
    #[cfg(unix)]
    fn first_save_syncs_through_the_preexisting_directory() {
        let temp = TempDir::new("first-save");
        let root = temp.path().join("new/ghost-root");
        let boundary = directory_sync_boundary(&root).unwrap();
        let path = competition().path_in(&root).unwrap();
        let leaf = path.parent().unwrap();
        fs::create_dir_all(leaf).unwrap();
        let mut synced = Vec::new();
        sync_directory_chain(leaf, boundary, |dir| {
            fs::File::open(dir)?.sync_all()?;
            synced.push(dir.to_owned());
            Ok(())
        })
        .unwrap();
        let relative = synced
            .iter()
            .map(|dir| dir.strip_prefix(temp.path()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            relative,
            [
                Path::new("new/ghost-root/p3553/village_r01/standard/3/time-attack"),
                Path::new("new/ghost-root/p3553/village_r01/standard/3"),
                Path::new("new/ghost-root/p3553/village_r01/standard"),
                Path::new("new/ghost-root/p3553/village_r01"),
                Path::new("new/ghost-root/p3553"),
                Path::new("new/ghost-root"),
                Path::new("new"),
                Path::new(""),
            ]
        );
    }

    #[test]
    fn corrupt_or_incompatible_incumbents_are_preserved_and_reported() {
        let temp = TempDir::new("invalid-incumbent");
        let root = temp.path().join("new/nested/ghosts");
        let identity = competition();
        let path = identity.path_in(&root).unwrap();
        let replace = |src: &Path, dst: &Path| fs::rename(src, dst);
        let first = candidate(&identity, 3500);
        assert!(compare_and_replace(&identity, &root, &first, replace).unwrap());

        let mut incomplete = GhostPlayback::from_ksv_bytes(&candidate(&identity, 1500))
            .unwrap()
            .info()
            .clone();
        incomplete["bestTimeMs"] = json!(0);
        let incomplete = encode_ksv_bytes(&incomplete, 1500.).unwrap();
        let corrupt = &first[..first.len() - 1];
        let complete = candidate(&identity, 2300);
        for invalid in [incomplete.as_slice(), corrupt] {
            fs::write(&path, invalid).unwrap();
            assert!(identity.load_at(&path).is_err());
            assert!(compare_and_replace(&identity, &root, invalid, replace).is_err());
            assert!(compare_and_replace(&identity, &root, &complete, replace).is_err());
            assert_eq!(fs::read(&path).unwrap(), invalid);
        }
    }

    #[test]
    fn paired_save_recovers_missing_or_stale_ghost_and_keeps_strict_record_time() {
        let temp = TempDir::new("paired-save");
        let identity = competition().with_current_physics();
        let recorder = BestRecorder::new(identity.clone(), "village_R01");
        let stamp_stream = || {
            Ok(vec![
                0., 0., 0., 0., 10000., 0., 0., 0., 0., 10., 1., 1., 1., 10000., 0., 0., 0., 0.,
            ])
        };
        assert!(
            recorder
                .save_in(temp.path(), 3000, stamp_stream())
                .unwrap()
                .new_record
        );
        let failure = recorder
            .save_in(temp.path(), 1000, Err("injected export failure".into()))
            .unwrap();
        assert!(failure.new_record);
        assert_eq!(
            failure.ghost_error.as_deref(),
            Some("injected export failure")
        );
        let healed = recorder.save_in(temp.path(), 2000, stamp_stream()).unwrap();
        assert_eq!(healed.best_time_ms, 1000);
        assert!(!healed.new_record);
        assert!(healed.ghost_saved);
        let tie = recorder.save_in(temp.path(), 1000, stamp_stream()).unwrap();
        assert!(tie.ghost_saved && !tie.new_record);
        let path = identity.path_in(temp.path()).unwrap();
        fs::remove_file(path.with_extension("json")).unwrap();
        assert_eq!(
            identity
                .load_best_record_in(temp.path())
                .unwrap()
                .unwrap()
                .best_time_ms,
            1000
        );
        fs::write(path.with_extension("json"), b"damaged JSON").unwrap();
        let (best, issues) = identity.read_best_record_in(temp.path()).unwrap();
        assert_eq!(best.unwrap().best_time_ms, 1000);
        assert!(issues[0].contains("invalid saved best record"));
        let slower = recorder.save_in(temp.path(), 1100, stamp_stream()).unwrap();
        assert!(!slower.new_record);
        assert_eq!(slower.best_time_ms, 1000);
        assert_eq!(
            fs::read(path.with_extension("json.corrupt-1")).unwrap(),
            b"damaged JSON"
        );
        assert_eq!(
            identity.load_at(&path).unwrap().unwrap().best_time_ms(),
            1000
        );
        let faster = recorder.save_in(temp.path(), 900, stamp_stream()).unwrap();
        assert!(faster.new_record);
        assert_eq!(
            identity
                .load_best_record_in(temp.path())
                .unwrap()
                .unwrap()
                .best_time_ms,
            900
        );
    }

    #[test]
    fn corrupt_ksv_is_preserved_with_or_without_a_json_pb() {
        let temp = TempDir::new("corrupt-ksv-recovery");
        let identity = competition().with_current_physics();
        let recorder = BestRecorder::new(identity.clone(), "village_R01");
        let path = identity.path_in(temp.path()).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"first bad ghost").unwrap();
        let saved = recorder
            .save_in(temp.path(), 3000, Err("no samples".into()))
            .unwrap();
        assert!(saved.new_record && saved.recovery[0].contains("invalid saved best ghost"));
        fs::write(&path, b"second bad ghost").unwrap();
        assert_eq!(
            identity
                .read_best_record_in(temp.path())
                .unwrap()
                .0
                .unwrap()
                .best_time_ms,
            3000
        );
        let slower = recorder
            .save_in(temp.path(), 3500, Err("no samples".into()))
            .unwrap();
        assert!(!slower.new_record);
        assert_eq!(slower.best_time_ms, 3000);
        assert_eq!(
            fs::read(path.with_extension("ksv.corrupt-1")).unwrap(),
            b"first bad ghost"
        );
        assert_eq!(
            fs::read(path.with_extension("ksv.corrupt-2")).unwrap(),
            b"second bad ghost"
        );
    }

    #[test]
    fn inaccessible_json_does_not_install_candidate_ghost() {
        let temp = TempDir::new("failed-json-save");
        let identity = competition().with_current_physics();
        let path = identity.path_in(temp.path()).unwrap();
        fs::create_dir_all(path.with_extension("json")).unwrap();
        let incumbent = candidate(&identity, 3000);
        fs::write(&path, &incumbent).unwrap();
        let result = BestRecorder::new(identity, "village_R01").save_in(
            temp.path(),
            1000,
            Ok(vec![
                0., 0., 0., 0., 10000., 0., 0., 0., 0., 10., 1., 1., 1., 10000., 0., 0., 0., 0.,
            ]),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(path).unwrap(), incumbent);
    }

    #[test]
    fn pre_grid_fix_bests_and_imports_stay_separate() {
        let temp = TempDir::new("grid-physics");
        let current = competition().with_driving_rules(crate::Era::Peak);
        let mut old = current.clone();
        old.physics = Some(1);
        let old_path = old.path_in(temp.path()).unwrap();
        let path = current.path_in(temp.path()).unwrap();
        assert_ne!(old_path, path);
        let bytes = candidate(&old, 2000);
        fs::create_dir_all(old_path.parent().unwrap()).unwrap();
        fs::write(&old_path, &bytes).unwrap();
        let record = record_from_ghost(&old.load_at(&old_path).unwrap().unwrap()).unwrap();
        let json = serde_json::to_vec(&record).unwrap();
        fs::write(old_path.with_extension("json"), &json).unwrap();
        assert!(current.load_best_record_in(temp.path()).unwrap().is_none());
        assert!(current
            .import(&old_path)
            .err()
            .unwrap()
            .contains("physics version"));
        // Even a manual copy into the new directory cannot establish a PB.
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &bytes).unwrap();
        fs::write(path.with_extension("json"), &json).unwrap();
        let (best, issues) = current.read_best_record_in(temp.path()).unwrap();
        assert!(best.is_none());
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|issue| issue.contains("physics version")));
        assert_eq!(fs::read(old_path).unwrap(), bytes);
    }

    #[test]
    fn legacy_and_current_physics_store_separate_best_results() {
        let temp = TempDir::new("physics-version");
        let old = competition();
        let new = old.clone().with_current_physics();
        let old_bytes = candidate(&old, 2000);
        compare_and_replace(&old, temp.path(), &old_bytes, |a, b| fs::rename(a, b)).unwrap();
        assert_eq!(
            old.load_best_record_in(temp.path())
                .unwrap()
                .unwrap()
                .best_time_ms,
            2000
        );
        assert!(new.load_best_record_in(temp.path()).unwrap().is_none());
        let ghost = GhostPlayback::from_ksv_bytes(&old_bytes).unwrap();
        let path = old.path_in(temp.path()).unwrap();
        assert!(new
            .admit(&path, &ghost, false)
            .unwrap_err()
            .contains("competition"));
        assert_eq!(fs::read(path).unwrap(), old_bytes);
    }

    #[test]
    fn old_multi_driver_ksv_keeps_eight_separate_trajectories_and_names() {
        let identity = competition();
        let mut info = GhostPlayback::from_ksv_bytes(&candidate(&identity, 2000))
            .unwrap()
            .info;
        info["headerVersion"] = json!(8);
        info["recordVersion"] = json!(8);
        info.as_object_mut().unwrap().remove("speed");
        info["opaqueBlob"] = json!([0; 8].to_vec());
        let mut players = Vec::new();
        let mut records = Vec::new();
        for slot in 0..8 {
            let mut player = info["players"][0].clone();
            player["playerName"] = json!(format!("Driver {slot}"));
            player["equipment"]["startSlot"] = json!(slot);
            player["equipment"]
                .as_object_mut()
                .unwrap()
                .remove("kartPaint");
            players.push(player);
            let mut record = info["records"][0].clone();
            record["stamps"][0]["x"] = json!(slot * 10);
            records.push(record);
        }
        info["players"] = json!([players[1], players[3]]);
        info["records"] = json!([records[1], records[3]]);
        let sparse =
            GhostPlayback::from_ksv_bytes(&encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
        assert_eq!(
            sparse.vacant_start_slots().take(3).collect::<Vec<_>>(),
            [0, 2, 4]
        );
        info["players"] = json!(players);
        info["records"] = json!(records);
        let bytes = encode_ksv_bytes(&info, 1500.).unwrap();
        let playback = GhostPlayback::from_ksv_bytes(&bytes).unwrap();
        assert_eq!(playback.drivers().count(), 8);
        assert_eq!(playback.vacant_start_slot(), 8);
        for (slot, (words, player)) in playback.drivers().enumerate() {
            assert_eq!(words[1], (slot * 10) as f64);
            assert_eq!(player_name(player), Some(format!("Driver {slot}")));
        }
    }

    #[test]
    fn independent_best_record_keeps_vehicle_and_garage_metadata() {
        let temp = TempDir::new("record-metadata");
        let metadata = RecordMetadata {
            kart: "dragonSaberX".into(),
            player_name: "Racer".into(),
            kart_item_id: Some(107),
            character: "bazzi".into(),
            character_item_id: Some(15),
            kart_paint_id: Some(3),
            character_color_id: Some(8),
            factory_abilities: vec![11, 29],
            equipment: Some(Box::new(
                serde_json::from_value(json!({
                    "flyingPetId": 7, "xunParts": {"engine": 8}
                }))
                .unwrap(),
            )),
            performance_modified: true,
            ..RecordMetadata::default()
        };
        let identity = competition().with_record_metadata(metadata.clone());
        let mut info = build_ksv_info_with_metadata(
            "village_R01",
            7,
            700_000,
            &[
                0., 0., 0., 0., 10000., 0., 0., 0., 0., 1., 80., 0., 0., 10000., 0., 0., 0., 0.,
            ],
            Some(&metadata),
            0,
        )
        .unwrap();
        identity.encode(&mut info).unwrap();
        assert_eq!(player_name(&info["players"][0]).as_deref(), Some("Racer"));
        assert_eq!(info["players"][0]["equipment"]["kart"], 107);
        assert_eq!(info["players"][0]["equipment"]["character"], 15);
        assert_eq!(info["players"][0]["equipment"]["kartPaint"], 3);
        assert_eq!(info["players"][0]["equipment"]["characterColor"], 8);
        let blob: Vec<u8> = serde_json::from_value(info["opaqueBlob"].clone()).unwrap();
        let embedded: CompetitionIdentity =
            serde_json::from_slice(&blob[COMPETITION_TAG.len()..]).unwrap();
        assert_eq!(embedded.record_metadata(), Some(&metadata));
        let first = StoredRecord {
            version: 1,
            physics: None,
            best_time_ms: 700_000,
            metadata: metadata.clone(),
        };
        let mut legacy = serde_json::to_value(&first).unwrap();
        legacy["metadata"]["garage"] = json!({"xunProgression":{"tuning":{
            "name":"kart12TuningData", "text":"x".repeat(100_000), "attributes":{}, "children":[]
        }}});
        let restored: StoredRecord = serde_json::from_value(legacy).unwrap();
        let compact = serde_json::to_string(&restored).unwrap();
        assert!(compact.len() < 1024);
        for key in [
            "garage",
            "kart12TuningData",
            "text",
            "attributes",
            "children",
        ] {
            assert!(!compact.contains(key));
        }
        assert_eq!(restored.metadata, metadata);
        assert!(compare_record_and_replace(&identity, temp.path(), &first).unwrap());
        let loaded = identity.load_best_record_in(temp.path()).unwrap().unwrap();
        assert_eq!(loaded.best_time_ms, 700_000);
        assert_eq!(loaded.metadata, metadata);
        let slower = StoredRecord {
            version: 1,
            physics: None,
            best_time_ms: 700_001,
            metadata: RecordMetadata::default(),
        };
        assert!(!compare_record_and_replace(&identity, temp.path(), &slower).unwrap());
        assert!(identity
            .path_in(temp.path())
            .unwrap()
            .with_extension("json")
            .exists());
    }

    #[test]
    fn saved_ghost_accepts_times_over_ten_minutes_without_terminal_time_lockstep() {
        let identity = competition();
        let mut info = synthetic_ksv("village_R01", 720_000, &[(0, 0, 0, 0), (1, 80, 0, 0)])
            .unwrap()
            .info()
            .clone();
        info["bestTimeMs"] = json!(720_000);
        identity.encode(&mut info).unwrap();
        let playback =
            GhostPlayback::from_ksv_bytes(&encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
        identity
            .admit(Path::new("best.ksv"), &playback, true)
            .unwrap();
    }

    #[test]
    fn ksv_input_rejects_multidriver_mismatch_and_bad_quaternions() {
        let mut info = synthetic_ksv("village_R01", 2_000, &[(0, 0, 0, 0), (20, 80, 0, 0)])
            .unwrap()
            .info()
            .clone();
        let second_player = info["players"][0].clone();
        let second_record = info["records"][0].clone();
        info["players"].as_array_mut().unwrap().push(second_player);
        info["records"].as_array_mut().unwrap().push(second_record);
        assert_eq!(
            GhostPlayback::from_info(info.clone(), 1500.)
                .unwrap()
                .drivers()
                .count(),
            2
        );

        info["records"].as_array_mut().unwrap().pop();
        let error = GhostPlayback::from_info(info.clone(), 1500.).unwrap_err();
        assert!(error.contains("count mismatch"), "{error}");

        let mut single = synthetic_ksv("village_R01", 2_000, &[(0, 0, 0, 0), (20, 80, 0, 0)])
            .unwrap()
            .info()
            .clone();
        single["records"][0]["stamps"][0]["w"] = json!(0);
        let error = GhostPlayback::from_info(single, 1500.).unwrap_err();
        assert!(error.contains("quaternion norm"), "{error}");
    }

    #[test]
    fn independent_processes_serialize_best_replacement() {
        const HELPER: &str = "host::ghost::tests::independent_processes_serialize_best_replacement";
        const ROOT: &str = "OPENKART_GHOST_TEST_CHILD_ROOT";
        const TIME: &str = "OPENKART_GHOST_TEST_CHILD_TIME";
        let identity = competition();
        if let Some(root) = env::var_os(ROOT) {
            let root = PathBuf::from(root);
            let millis = env::var(TIME).unwrap().parse::<i64>().unwrap();
            fs::write(root.join(format!("ready-{millis}")), []).unwrap();
            let bytes = candidate(&identity, millis);
            let playback = GhostPlayback::from_ksv_bytes(&bytes).unwrap();
            BestRecorder::new(identity, "village_R01")
                .save_in(&root, millis, Ok(playback.flat_words().to_vec()))
                .unwrap();
            return;
        }

        let temp = TempDir::new("process-lock");
        let path = identity.path_in(temp.path()).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let lock = fs::File::create(path.with_extension("lock")).unwrap();
        fs2::FileExt::lock_exclusive(&lock).unwrap();
        let mut children = [2500, 1500].map(|millis| {
            let child = std::process::Command::new(env::current_exe().unwrap())
                .args(["--exact", HELPER])
                .env(ROOT, temp.path())
                .env(TIME, millis.to_string())
                .spawn()
                .unwrap();
            (millis, child)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !children
            .iter()
            .all(|(time, _)| temp.path().join(format!("ready-{time}")).is_file())
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let blocked = children.iter_mut().all(|(time, child)| {
            temp.path().join(format!("ready-{time}")).is_file()
                && child.try_wait().unwrap().is_none()
        }) && !path.exists();
        drop(lock);
        for (_, mut child) in children {
            assert!(child.wait().unwrap().success());
        }
        assert!(
            blocked,
            "both writers must wait on the lock owned by this process"
        );
        assert_eq!(
            identity.load_at(&path).unwrap().unwrap().best_time_ms(),
            1500
        );
        assert_eq!(
            identity
                .load_json_at(&path.with_extension("json"))
                .unwrap()
                .unwrap()
                .best_time_ms,
            1500
        );
    }

    #[test]
    fn failed_replacement_preserves_incumbent() {
        let temp = TempDir::new("replace-failure");
        let identity = competition();
        let path = identity.path_in(temp.path()).unwrap();
        let old = candidate(&identity, 2500);
        assert!(
            compare_and_replace(&identity, temp.path(), &old, |a, b| fs::rename(a, b)).unwrap()
        );
        let failure = compare_and_replace(
            &identity,
            temp.path(),
            &candidate(&identity, 1200),
            |_, _| Err(io::Error::other("injected failure")),
        )
        .unwrap_err();
        assert!(failure.contains("injected failure"));
        assert_eq!(fs::read(&path).unwrap(), old);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    }

    #[test]
    fn explicit_import_rejects_wrong_track_and_speed() {
        let temp = TempDir::new("import");
        let path = temp.path().join("rival.ksv");
        let rival = synthetic_ksv("village_R02", 2500, &[(0, 0, 0, 0)]).unwrap();
        fs::write(
            &path,
            encode_ksv_bytes(rival.info(), rival.ceiling()).unwrap(),
        )
        .unwrap();
        let error = competition().import(&path).unwrap_err();
        assert!(
            error.contains("rival.ksv")
                && error.contains("village_R02")
                && error.contains("village_r01")
        );
        let wrong_speed = CompetitionIdentity::new(
            "p3553",
            "village_R02",
            SpeedGrade::S1,
            3,
            RaceMode::TimeAttack,
        );
        assert!(wrong_speed.import(&path).unwrap_err().contains("speed 7"));
    }

    fn import_cases() -> Vec<(Value, Option<&'static str>)> {
        let identity = competition();
        let baseline = GhostPlayback::from_ksv_bytes(&candidate(&identity, 2000)).unwrap();
        let mut legacy = baseline.info().clone();
        legacy["headerVersion"] = json!(8);
        legacy["recordVersion"] = json!(8);
        legacy["opaqueBlob"] = json!([0; 8].to_vec());
        legacy.as_object_mut().unwrap().remove("speed");
        legacy["players"][0]["equipment"]
            .as_object_mut()
            .unwrap()
            .remove("kartPaint");
        let mut blank = legacy.clone();
        blank["trackName"] = json!("");
        let mut cases = vec![(legacy, None), (blank, Some("track \"\""))];
        let mismatches = [
            CompetitionIdentity {
                pack_layout: "p872".into(),
                ..identity.clone()
            },
            CompetitionIdentity {
                laps: 2,
                ..identity.clone()
            },
            CompetitionIdentity {
                mode: RaceMode::SpeedSolo,
                ..identity.clone()
            },
        ];
        for other in mismatches {
            let mut tagged = baseline.info().clone();
            other.encode(&mut tagged).unwrap();
            cases.push((tagged, Some("competition")));
        }
        cases
    }

    #[test]
    fn explicit_import_requires_available_competition_metadata() {
        let temp = TempDir::new("import-identity");
        let path = temp.path().join("rival.ksv");
        for (info, expected) in import_cases() {
            fs::write(&path, encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
            let result = competition().import(&path);
            if let Some(expected) = expected {
                let error = result.unwrap_err();
                assert!(
                    error.contains("rival.ksv") && error.contains(expected),
                    "{error}"
                );
            } else {
                assert!(result.unwrap().speed().is_none());
            }
        }
    }

    #[test]
    #[ignore = "set OPENKART_TEST_P3563_DATA to a local Data pack"]
    fn race_loading_admits_legacy_and_rejects_missing_or_wrong_competition_fields() {
        use crate::{GhostMode, Race, RaceOptions};
        let pack = env::var_os("OPENKART_TEST_P3563_DATA").expect("set OPENKART_TEST_P3563_DATA");
        let temp = TempDir::new("race-import-identity");
        let path = temp.path().join("rival.ksv");
        for (info, expected) in import_cases() {
            fs::write(&path, encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
            let mut options = RaceOptions::new(3);
            options.ghost = GhostMode::Path(path.clone());
            let race = Race::load_with_options(
                Path::new(&pack),
                "village_R01",
                "dragonSaberX",
                "bazzi",
                options,
            );
            if let Some(expected) = expected {
                let error = race.err().expect("incompatible ghost must fail admission");
                assert!(
                    error.contains("rival.ksv") && error.contains(expected),
                    "{error}"
                );
            } else {
                let admitted = race.unwrap();
                assert!(admitted.ghost_playback.as_ref().unwrap().speed().is_none());
            }
        }
    }

    #[test]
    fn ghost_sampler_advances_pose_transform_and_wheels_with_elapsed_ms() {
        let playback = synthetic_ksv(
            "village_R01",
            2_000,
            &[
                (0, 0, 0, 0),
                (10, 100, 20, 0),
                (20, 200, 40, 0),
                (30, 300, 60, 0),
            ],
        )
        .unwrap();
        let mut sampler = playback.sampler().unwrap();
        let start = sampler.sample(0.0).unwrap();
        let middle = sampler.sample(1_000.0).unwrap();
        let end = sampler.sample(2_000.0).unwrap();
        assert!(
            start.position[0] < middle.position[0],
            "{start:?} {middle:?}"
        );
        assert!(middle.position[0] < end.position[0], "{middle:?} {end:?}");
        assert_eq!(start.time_ms, 0.0);
        assert_eq!(middle.time_ms, 1_000.0);
        assert_eq!(end.time_ms, 2_000.0);
        for sample in [&start, &middle, &end] {
            assert!(sample.position.iter().all(|v| v.is_finite()));
            assert!(sample.basis.iter().flatten().all(|v| v.is_finite()));
            assert!(sample.velocity.iter().all(|v| v.is_finite()));
            assert!(sample.wheel_steer.is_finite());
            assert!(sample.wheel_spin_speed.is_finite());
            assert!(sample.animation_state < 32);
            assert!(sample.visible);
        }
        let unit = |i: usize, j: usize| -> f64 {
            (0..3)
                .map(|k| middle.basis[i][k] * middle.basis[j][k])
                .sum()
        };
        assert!((unit(0, 0) - 1.0).abs() < 1e-6);
        assert!(unit(1, 0).abs() < 1e-6);
    }

    #[test]
    fn ghost_sampler_reset_clears_previous_race_sample_time() {
        let playback = synthetic_ksv(
            "village_R01",
            2_000,
            &[(0, 0, 0, 0), (10, 10, 0, 0), (20, 20, 0, 0)],
        )
        .unwrap();
        let mut sampler = playback.sampler().unwrap();
        sampler.sample(1_500.).unwrap();
        assert_eq!(sampler.last_time_ms(), Some(1_500.));
        sampler.reset().unwrap();
        assert_eq!(sampler.last_time_ms(), None);
        assert_eq!(sampler.sample(0.).unwrap().time_ms, 0.);
    }

    #[test]
    fn invalid_or_missing_ksv_files_fail_loudly() {
        let temp = TempDir::new("invalid");
        let missing = temp.path().join("missing.ksv");
        let err = GhostPlayback::from_file(&missing).unwrap_err();
        assert!(err.contains("missing.ksv"), "{err}");
        let corrupt = temp.path().join("corrupt.ksv");
        fs::write(&corrupt, b"not a ksv file").unwrap();
        let err = GhostPlayback::from_file(&corrupt).unwrap_err();
        assert!(err.contains("corrupt.ksv"), "{err}");
        assert!(err.contains("KSV"), "{err}");
        let err = GhostPlayback::from_ksv_bytes(&[]).unwrap_err();
        assert!(err.contains("shorter than 4 bytes"), "{err}");
    }

    #[test]
    fn unfinished_recording_does_not_write_a_best_result() {
        let mut host = openkart_race_engine::HeadlessRaceHost::new();
        let id = host.recording_create(1500.).unwrap();
        for elapsed in [0., 100., 600_000.] {
            host.recording_command(id, 2, &[elapsed, 0., 0., 0., 1., 0., 0., 0., 0.])
                .unwrap();
        }
        assert_eq!(host.recording_command(id, 11, &[]).unwrap(), [0.]);
        let mut session = NativeSession::new(host, 0, 0, 3, [0.; 3], 0, 0, false, Vec::new());
        session.last.finished = true;
        session.last.elapsed_ms = 600_100.;
        let mut best = BestRecorder::new(competition(), "village_R01");
        best.recorder = Some(id);
        assert!(best.finish_and_save(&mut session).unwrap().is_none());
        assert!(session.engine.recording_command(id, 11, &[]).is_err());
    }
}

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
const MAX_KSV_FILE_BYTES: u64 = 64 * 1024 * 1024;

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

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct CompetitionIdentity {
    pack_layout: String,
    track: String,
    speed: SpeedGrade,
    laps: u32,
    mode: RaceMode,
}

impl CompetitionIdentity {
    pub fn new(layout: &str, track: &str, speed: SpeedGrade, laps: u32, mode: RaceMode) -> Self {
        Self {
            pack_layout: layout.to_ascii_lowercase(),
            track: track.to_ascii_lowercase(),
            speed,
            laps,
            mode,
        }
    }

    pub fn path_in(&self, root: &Path) -> Result<PathBuf, String> {
        safe_segment("pack-layout", &self.pack_layout)?;
        let track_dir = if let Some((track, variant)) = self.track.split_once(':') {
            safe_segment("track", track)?;
            safe_segment("track variant", variant)?;
            format!("{track}@{variant}")
        } else {
            safe_segment("track", &self.track)?;
            self.track.clone()
        };
        Ok(root
            .join(&self.pack_layout)
            .join(track_dir)
            .join(self.speed.as_str())
            .join(self.laps.to_string())
            .join(self.mode.as_str())
            .join(BEST_GHOST_FILE))
    }

    pub fn path(&self) -> Result<PathBuf, String> {
        self.path_in(&ghost_root()?)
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
        if !playback.track().eq_ignore_ascii_case(&self.track) {
            return Err(error(format!(
                "track {:?} differs from {}",
                playback.track(),
                self.track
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
            if actual != *self {
                return Err(error(format!(
                    "competition {actual:?} differs from {self:?}"
                )));
            }
        } else if stored {
            return Err(error("saved best is missing competition identity".into()));
        }
        if stored {
            // The v12 competition recording starts at GO and stores timestamp
            // words truncated to 100 ms. A terminal sample must encode the
            // declared finish (allow 1 ms for rounding the metadata).
            let terminal_ms = playback.words[(playback.samples - 1) * 9] * 100.;
            let duration_ms = playback.best_time_ms() as f64;
            if playback.info()["headerVersion"] != 12
                || playback.speed().is_none()
                || !(0. ..600_000.).contains(&duration_ms)
                || duration_ms == 0.
                || playback.samples < 2
                || playback.words[0] != 0.
                || terminal_ms <= 0.
                || !(-1. ..=100.).contains(&(duration_ms - terminal_ms))
            {
                return Err(error(format!(
                    "saved best has incomplete playback ({terminal_ms} ms for declared {duration_ms} ms)"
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

    pub fn load_best(&self) -> Result<Option<GhostPlayback>, String> {
        self.load_at(&self.path()?)
    }

    fn load_at(&self, path: &Path) -> Result<Option<GhostPlayback>, String> {
        match read_ksv(path) {
            Ok(bytes) => Ok(GhostPlayback::from_ksv_bytes(&bytes)
                .ok()
                .filter(|playback| self.admit(path, playback, true).is_ok())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("{}: {err}", path.display())),
        }
    }
}

fn decode_payload(payload: &[u8]) -> Result<(Value, f64), String> {
    let try_ceiling = |ceiling: f64| -> Result<Value, String> {
        ksv::decode(payload, ceiling).map_err(|err| format!("invalid KSV payload: {err}"))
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
    words: Vec<f64>,
    best_time_ms: i64,
    track: String,
    speed: Option<i64>,
    time_offset_ms: f64,
    samples: usize,
}

impl GhostPlayback {
    pub fn from_ksv_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 4 {
            return Err("KSV file is shorter than 4 bytes".into());
        }
        if bytes.len() as u64 > MAX_KSV_FILE_BYTES {
            return Err("KSV file exceeds the 64 MiB limit".into());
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
        let mut words = Vec::new();
        for record in records {
            let stamps = record["stamps"]
                .as_array()
                .ok_or_else(|| "KSV record has no stamp array".to_owned())?;
            for stamp in stamps {
                let time = stamp["time"]
                    .as_f64()
                    .ok_or("KSV stamp is missing numeric time")?;
                if time < 0.
                    || words
                        .chunks_exact(9)
                        .last()
                        .is_some_and(|last| time < last[0])
                {
                    return Err("KSV stamps are not in playback order".into());
                }
                for field in ["time", "x", "y", "z", "w", "qx", "qy", "qz", "status"] {
                    let value = stamp[field]
                        .as_f64()
                        .ok_or_else(|| format!("KSV stamp is missing numeric {field}"))?;
                    if !value.is_finite() {
                        return Err(format!("KSV stamp has non-finite {field}"));
                    }
                    words.push(value);
                }
            }
        }
        if words.is_empty() {
            return Err("KSV playback record has no frames".into());
        }
        let samples = words.len() / 9;
        let best_time_ms = info["bestTimeMs"].as_i64().unwrap_or(0);
        let track = info["trackName"].as_str().unwrap_or("").to_owned();
        let speed = info["speed"].as_i64();
        let last_time_ms = words[(samples - 1) * 9] * 100.0;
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
            words,
            best_time_ms,
            track,
            speed,
            time_offset_ms,
            samples,
        })
    }

    pub fn info(&self) -> &Value {
        &self.info
    }
    pub fn ceiling(&self) -> f64 {
        self.ceiling
    }
    pub fn flat_words(&self) -> &[f64] {
        &self.words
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
    pub fn time_offset_ms(&self) -> f64 {
        self.time_offset_ms
    }
    pub fn samples(&self) -> usize {
        self.samples
    }
    pub fn sampler(&self) -> Result<GhostSampler, String> {
        GhostSampler::new(&self.words, self.time_offset_ms)
    }
    pub fn sample(&mut self, elapsed_ms: f64) -> Result<GhostSample, String> {
        self.sampler()?.sample(elapsed_ms)
    }
}

/// Encoded nine-field KSV stamps received from the native recorder.
pub fn build_ksv_info(
    track: &str,
    speed_byte: u8,
    best_time_ms: i64,
    stamps: &[f64],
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
        "character": 0,
        "kartPaint": 0,
        "characterColor": 0,
        "kart": 0,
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
        "startSlot": 0,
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
        "recorderName": "",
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
            "playerName": "",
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
        openkart_renderer::canonical_deflate9(&payload).map_err(|err| err.to_string())?;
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

fn compare_and_replace(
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

pub fn status_for_playback(mode: String, playback: &GhostPlayback) -> GhostStatus {
    GhostStatus {
        mode,
        status: "loaded".into(),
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
    words: Vec<f64>,
    time_offset_ms: f64,
    last_time_ms: Option<f64>,
}

impl GhostSampler {
    pub fn new(words: &[f64], time_offset_ms: f64) -> Result<Self, String> {
        Ok(Self {
            ghost: Ghost::new(words)?,
            words: words.to_vec(),
            time_offset_ms: time_offset_ms.max(0.0),
            last_time_ms: None,
        })
    }
    pub fn effective_time_ms(&self, elapsed_ms: f64) -> f64 {
        elapsed_ms.max(0.0) + self.time_offset_ms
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedBest {
    pub path: PathBuf,
    pub best_time_ms: i64,
    pub samples: usize,
}

/// Native recorder owner for a `--ghost best` run. It creates and binds the
/// renderer recorder during countdown, then exports the encoded stamps
/// into the local store when the race finishes with a new best time.
pub struct BestRecorder {
    ceiling: f64,
    competition: CompetitionIdentity,
    track: String,
    recorder: Option<u32>,
}

impl BestRecorder {
    pub fn new(competition: CompetitionIdentity, track: &str) -> Self {
        Self {
            ceiling: track_z_ceiling(track),
            competition,
            track: track.to_owned(),
            recorder: None,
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
        if self.recorder.is_some() || obs.phase != 1 {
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

    /// Export and persist the player's recording. Returns `Ok(None)` when the
    /// stored best is already faster than this run.
    pub fn finish_and_save<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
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
                [0.] | [2.] => Ok(None),
                [1., elapsed] if session.last.finished && elapsed.is_finite() && *elapsed > 0. => {
                    let stamps = session
                        .engine
                        .recording_command(recorder, 5, &[])
                        .map_err(|err| format!("ghost recorder export: {err}"))?;
                    Ok(Some((elapsed.round() as i64, stamps)))
                }
                _ => Err("ghost recorder returned an invalid finish result".to_owned()),
            }
        })();
        let _ = session.engine.recording_command(recorder, 8, &[]);
        let Some((best_time_ms, stamps)) = recorded? else {
            return Ok(None);
        };
        let mut info = build_ksv_info(
            &self.track,
            self.competition.speed.speed_type(),
            best_time_ms,
            &stamps,
        )?;
        self.competition.encode(&mut info)?;
        let root = ghost_root()?;
        let path = self.competition.path_in(&root)?;
        let bytes = encode_ksv_bytes(&info, self.ceiling)?;
        if !compare_and_replace(&self.competition, &root, &bytes, |src, dst| {
            fs::rename(src, dst)
        })? {
            return Ok(None);
        }
        Ok(Some(SavedBest {
            path,
            best_time_ms,
            samples: stamps.len() / 9,
        }))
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
    fn invalid_incumbents_cannot_block_the_first_valid_finish() {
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
        incomplete["records"][0]["stamps"][1]["time"] = json!(10);
        let incomplete = encode_ksv_bytes(&incomplete, 1500.).unwrap();
        let corrupt = &first[..first.len() - 1];
        let complete = candidate(&identity, 2300);
        for invalid in [incomplete.as_slice(), corrupt] {
            fs::write(&path, invalid).unwrap();
            assert!(identity.load_at(&path).unwrap().is_none());
            assert!(compare_and_replace(&identity, &root, invalid, replace).is_err());
            assert!(compare_and_replace(&identity, &root, &complete, replace).unwrap());
            assert_eq!(fs::read(&path).unwrap(), complete);
        }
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
            compare_and_replace(&identity, &root, &candidate(&identity, millis), |a, b| {
                fs::rename(a, b)
            })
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
    fn budget_exhaustion_rejects_completed_race_with_truncated_recording() {
        let mut host = openkart_renderer::HeadlessRaceHost::new();
        let id = host.recording_create(1500.).unwrap();
        for elapsed in [0., 100., 600_000.] {
            host.recording_command(id, 2, &[elapsed, 0., 0., 0., 1., 0., 0., 0., 0.])
                .unwrap();
        }
        assert_eq!(host.recording_command(id, 11, &[]).unwrap(), [2.]);
        let mut session = NativeSession::new(host, 0, 0, 3, [0.; 3], 0, 0, false, Vec::new());
        session.last.finished = true;
        session.last.elapsed_ms = 600_100.;
        let mut best = BestRecorder::new(competition(), "village_R01");
        best.recorder = Some(id);
        assert!(best.finish_and_save(&mut session).unwrap().is_none());
        assert!(session.engine.recording_command(id, 11, &[]).is_err());
    }
}

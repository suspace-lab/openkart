//! Persistent `~/.openkart/config.yaml` handling.
//!
//! Only fundamental, persistent settings live in the YAML file. One-off run
//! flags such as `--headless`, `--ticks`, `--search`, and `--json` stay on the
//! command line. Precedence is always: CLI flags > config file > built-ins.
pub use openkart_runtime::{AudioConfig, DisplayFilter, DEFAULT_BGM_VOLUME, DEFAULT_FX_VOLUME};
use openkart_runtime::{
    ControlsConfig, GhostMode, RaceEquipmentSelection, RaceMode, Region, ResolvedControls,
    SpeedGrade,
};
use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

pub const CONFIG_DIRECTORY: &str = ".openkart";
pub const CONFIG_FILE_NAME: &str = "config.yaml";
pub const DEFAULT_LAPS: u32 = 3;
pub const DEFAULT_WINDOW_WIDTH: u32 = 1280;
pub const DEFAULT_WINDOW_HEIGHT: u32 = 720;
pub const MAX_WINDOW_SIZE: u32 = 4096;
pub const DEFAULT_MODE: RaceMode = RaceMode::TimeAttack;
pub const DEFAULT_GHOST: GhostMode = GhostMode::Off;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigDefaults {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kart: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ghost: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Antialiasing {
    #[default]
    Off,
    Fxaa,
    Smaa,
}

impl Antialiasing {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "fxaa" => Ok(Self::Fxaa),
            "smaa" => Ok(Self::Smaa),
            _ => Err(format!(
                "invalid antialiasing \"{}\"; expected one of: off, fxaa, smaa",
                value.trim()
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fxaa => "fxaa",
            Self::Smaa => "smaa",
        }
    }

    /// Retained for API compatibility. All parsed modes are supported.
    pub fn ensure_supported(self) -> Result<Self, String> {
        Ok(self)
    }
}

impl Serialize for Antialiasing {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Antialiasing {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoConfig {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub antialiasing: Antialiasing,
    pub boost_blur: bool,
    pub adaptive_fov: bool,
    pub z7_head_effect: bool,
    pub stress_mirror: bool,
    pub display_filter: DisplayFilter,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
            fullscreen: false,
            antialiasing: Antialiasing::Off,
            boost_blur: false,
            adaptive_fov: false,
            z7_head_effect: true,
            stress_mirror: true,
            display_filter: DisplayFilter::Off,
        }
    }
}

pub fn ensure_supported_mode(mode: RaceMode) -> Result<RaceMode, String> {
    match mode {
        RaceMode::TimeAttack | RaceMode::InfiniteBoost => Ok(mode),
        other => Err(format!(
            "mode \"{}\" is not yet wired in the desktop multi-racer loop; supported modes: time-attack, infinite-boost",
            other.as_str()
        )),
    }
}

/// Retained for API compatibility. All parsed ghost modes are supported.
pub fn ensure_supported_ghost(_ghost: &GhostMode) -> Result<(), String> {
    Ok(())
}

/// Legacy `window` section retained for reading older config files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub width: u32,
    pub height: u32,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct LoadoutConfig {
    pub default: RaceEquipmentSelection,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub by_kart: BTreeMap<String, RaceEquipmentSelection>,
}

impl LoadoutConfig {
    pub fn for_kart(&self, kart: &str) -> Result<RaceEquipmentSelection, String> {
        let mut overrides = self
            .by_kart
            .iter()
            .filter(|(id, _)| id.eq_ignore_ascii_case(kart));
        let loadout = overrides.next().map(|(_, selection)| selection);
        if overrides.next().is_some() {
            return Err(format!("loadout.byKart has duplicate overrides for {kart}"));
        }
        Ok(self
            .default
            .clone()
            .overlay(loadout.cloned().unwrap_or_default()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<PathBuf>,
    pub region: Region,
    pub defaults: ConfigDefaults,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loadout: Option<LoadoutConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowConfig>,
    pub audio: AudioConfig,
    pub controls: ControlsConfig,
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self {
            profile: None,
            content: None,
            client: None,
            region: Region::Auto,
            defaults: ConfigDefaults::default(),
            loadout: None,
            video: None,
            window: None,
            audio: AudioConfig::default(),
            controls: ControlsConfig::builtin(),
        }
    }
}

impl ConfigFile {
    pub fn parse(text: &str, path: &Path) -> Result<Self, String> {
        let file =
            serde_yaml::from_str(text).map_err(|err| format!("{}: {err}", path.display()))?;
        // Machine commands own stderr. Player commands retain compatibility
        // with legacy YAML while showing which settings had no effect.
        if !std::env::args_os().any(|arg| arg == "--json") {
            for key in ignored_config_keys(text, &file) {
                eprintln!(
                    "{}: warning: ignoring unknown setting {key:?}",
                    path.display()
                );
            }
        }
        Ok(file)
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut text =
            serde_yaml::to_string(self).map_err(|err| format!("cannot serialize config: {err}"))?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        Ok(text)
    }
}

// Keep the typed parser authoritative, including its handling of aliases,
// explicit nulls and strict loadouts. Inspect only permissive mappings.
fn ignored_config_keys(text: &str, file: &ConfigFile) -> Vec<String> {
    let mut ignored = Vec::new();
    let (Ok(raw), Ok(parsed)) = (
        serde_yaml::from_str::<serde_yaml::Value>(text),
        serde_yaml::to_value(file),
    ) else {
        return ignored;
    };
    for section in ["", "defaults", "video", "window", "audio", "controls"] {
        let (input, known) = if section.is_empty() {
            (&raw, &parsed)
        } else {
            (&raw[section], &parsed[section])
        };
        let Some(mapping) = input.as_mapping() else {
            continue;
        };
        for (key, value) in mapping {
            let Some(key) = key.as_str() else { continue };
            // Optional fields with a null value are omitted by serialization.
            if known.get(key).is_some()
                || value.is_null()
                    && match section {
                        "" => matches!(
                            key,
                            "content" | "profile" | "client" | "loadout" | "video" | "window"
                        ),
                        "defaults" => matches!(
                            key,
                            "track" | "kart" | "character" | "speed" | "mode" | "ghost"
                        ),
                        _ => false,
                    }
            {
                continue;
            }
            ignored.push(if section.is_empty() {
                key.to_owned()
            } else {
                format!("{section}.{key}")
            });
        }
    }
    ignored
}

/// Resolved configuration: config-file values with built-in defaults applied.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedConfig {
    pub content: Option<PathBuf>,
    pub profile: Option<PathBuf>,
    pub config_path: PathBuf,
    pub loadout: Option<LoadoutConfig>,
    pub client: Option<PathBuf>,
    pub region: Region,
    pub track: Option<String>,
    pub kart: Option<String>,
    pub character: Option<String>,
    pub speed: Option<SpeedGrade>,
    pub mode: RaceMode,
    pub ghost: GhostMode,
    pub video: VideoConfig,
    pub audio: AudioConfig,
    pub controls: ResolvedControls,
}

fn resolve_speed(
    raw: Option<&str>,
    inherited: Option<SpeedGrade>,
) -> Result<Option<SpeedGrade>, String> {
    match raw {
        None => Ok(inherited),
        Some(value) if value.trim().eq_ignore_ascii_case("auto") => Ok(None),
        Some(value) => SpeedGrade::parse(value).map(Some).map_err(|error| {
            format!("{error}. Query speeds and defaultSpeed with openkart api catalog pack --client DIR --region REGION")
        }),
    }
}

fn resolve_mode(raw: Option<&str>, inherited: RaceMode) -> Result<RaceMode, String> {
    raw.map_or(Ok(inherited), RaceMode::parse)
}

impl ResolvedConfig {
    pub fn from_file(config_path: &Path, file: Option<&ConfigFile>) -> Result<Self, String> {
        let client = file
            .and_then(|file| file.client.as_deref())
            .map(|client| resolve_configured_path(config_path, client));
        let content = file
            .and_then(|f| f.content.as_deref())
            .map(|p| resolve_configured_path(config_path, p));
        if client.is_some() && content.is_some() {
            return Err("Configure either client or content".into());
        }
        let defaults = file.map(|file| &file.defaults);
        let speed = resolve_speed(defaults.and_then(|d| d.speed.as_deref()), None)
            .map_err(|err| format!("{}: defaults.speed: {err}", config_path.display()))?;
        let mode = resolve_mode(defaults.and_then(|d| d.mode.as_deref()), DEFAULT_MODE)
            .map_err(|err| format!("{}: defaults.mode: {err}", config_path.display()))?;
        let ghost = defaults
            .and_then(|defaults| defaults.ghost.as_deref())
            .map(|raw| {
                GhostMode::parse(raw, Some(config_base(config_path)))
                    .map_err(|err| format!("{}: defaults.ghost: {err}", config_path.display()))
            })
            .transpose()?
            .unwrap_or(DEFAULT_GHOST);
        let video = file
            .and_then(|file| file.video.clone())
            .or_else(|| {
                file.and_then(|file| file.window.as_ref())
                    .map(|window| VideoConfig {
                        width: window.width,
                        height: window.height,
                        ..VideoConfig::default()
                    })
            })
            .unwrap_or_default();
        validate_video(&video).map_err(|err| format!("{}: {err}", config_path.display()))?;
        let audio = file.map(|file| file.audio.clone()).unwrap_or_default();
        validate_audio(&audio).map_err(|err| format!("{}: {err}", config_path.display()))?;
        let default_controls = ControlsConfig::default();
        let controls_raw = file.map(|file| &file.controls).unwrap_or(&default_controls);
        let controls = ResolvedControls::resolve(controls_raw)
            .map_err(|err| format!("{}: {err}", config_path.display()))?;
        Ok(Self {
            profile: file
                .and_then(|f| f.profile.as_deref())
                .map(|p| resolve_configured_path(config_path, p)),
            config_path: config_path.to_path_buf(),
            loadout: file.and_then(|file| file.loadout.clone()),
            content,
            client,
            region: file.map(|file| file.region).unwrap_or_default(),
            track: defaults.and_then(|defaults| defaults.track.clone()),
            kart: defaults.and_then(|defaults| defaults.kart.clone()),
            character: defaults.and_then(|defaults| defaults.character.clone()),
            speed,
            mode,
            ghost,
            video,
            audio,
            controls,
        })
    }

    pub fn load(config_path: &Path) -> Result<Self, String> {
        let file = load_config_file(config_path)?;
        Self::from_file(config_path, file.as_ref())
    }

    /// Apply the basic CLI selectors over the resolved config file values.
    pub fn with_overrides(
        &self,
        client: Option<&Path>,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
    ) -> RunRequest {
        RunRequest {
            client: client
                .map(Path::to_path_buf)
                .or_else(|| self.client.clone()),
            region: self.region,
            track: track.map(str::to_owned).or_else(|| self.track.clone()),
            kart: kart.map(str::to_owned).or_else(|| self.kart.clone()),
            character: character
                .map(str::to_owned)
                .or_else(|| self.character.clone()),
            laps,
            speed: self.speed,
            mode: self.mode,
            ghost: self.ghost.clone(),
            video: self.video.clone(),
            audio: self.audio.clone(),
            controls: self.controls.clone(),
        }
    }

    /// Apply every run flag over the resolved config file values.
    pub fn with_cli_overrides(&self, overrides: &CliOverrides<'_>) -> Result<RunRequest, String> {
        let speed =
            resolve_speed(overrides.speed, self.speed).map_err(|err| format!("--speed: {err}"))?;
        let mode =
            resolve_mode(overrides.mode, self.mode).map_err(|err| format!("--mode: {err}"))?;
        let ghost = match overrides.ghost {
            Some(raw) => GhostMode::parse(raw, None).map_err(|err| format!("--ghost: {err}"))?,
            None => self.ghost.clone(),
        };
        let controls = match overrides.controls {
            Some(profile) => self.controls.with_active(profile)?,
            None => self.controls.clone(),
        };
        let mut video = self.video.clone();
        if let Some(width) = overrides.width {
            video.width = width;
        }
        if let Some(height) = overrides.height {
            video.height = height;
        }
        if let Some(fullscreen) = overrides.fullscreen {
            video.fullscreen = fullscreen;
        }
        validate_video(&video)?;
        Ok(RunRequest {
            client: overrides
                .client
                .map(Path::to_path_buf)
                .or_else(|| self.client.clone()),
            region: overrides.region.unwrap_or(self.region),
            track: overrides
                .track
                .map(str::to_owned)
                .or_else(|| self.track.clone()),
            kart: overrides
                .kart
                .map(str::to_owned)
                .or_else(|| self.kart.clone()),
            character: overrides
                .character
                .map(str::to_owned)
                .or_else(|| self.character.clone()),
            laps: overrides.laps,
            speed,
            mode,
            ghost,
            video,
            audio: self.audio.clone(),
            controls,
        })
    }

    /// Render the effective config path and resolved values as YAML.
    pub fn show_yaml(&self) -> Result<String, String> {
        #[derive(Serialize)]
        struct ShownDefaults<'a> {
            track: Option<&'a str>,
            kart: Option<&'a str>,
            character: Option<&'a str>,
            speed: Option<&'a str>,
            mode: &'a str,
            ghost: String,
        }
        #[derive(Serialize)]
        struct Shown<'a> {
            config: String,
            #[serde(skip_serializing_if = "Option::is_none")]
            profile: Option<&'a Path>,
            #[serde(skip_serializing_if = "Option::is_none")]
            content: Option<String>,
            client: Option<String>,
            region: Region,
            defaults: ShownDefaults<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            loadout: Option<&'a LoadoutConfig>,
            video: &'a VideoConfig,
            audio: &'a AudioConfig,
            controls: &'a ResolvedControls,
        }
        let shown = Shown {
            profile: self.profile.as_deref(),
            config: self.config_path.display().to_string(),
            content: self.content.as_ref().map(|p| p.display().to_string()),
            client: self.client.as_ref().map(|path| path.display().to_string()),
            region: self.region,
            defaults: ShownDefaults {
                track: self.track.as_deref(),
                kart: self.kart.as_deref(),
                character: self.character.as_deref(),
                speed: self.speed.map(SpeedGrade::as_str),
                mode: self.mode.as_str(),
                ghost: self.ghost.display(),
            },
            loadout: self.loadout.as_ref(),
            video: &self.video,
            audio: &self.audio,
            controls: &self.controls,
        };
        let mut text = serde_yaml::to_string(&shown)
            .map_err(|err| format!("cannot serialize config: {err}"))?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        Ok(text)
    }
}

fn validate_video(video: &VideoConfig) -> Result<(), String> {
    if video.width == 0 || video.height == 0 {
        return Err("video width and height must be greater than zero".into());
    }
    if video.width > MAX_WINDOW_SIZE || video.height > MAX_WINDOW_SIZE {
        return Err(format!(
            "video width and height must not exceed {MAX_WINDOW_SIZE} pixels"
        ));
    }
    if video.display_filter == DisplayFilter::Pixel {
        return Err("video.display_filter currently supports off, crt, and crt-heavy".into());
    }
    Ok(())
}

fn validate_audio(audio: &AudioConfig) -> Result<(), String> {
    audio.validate()
}

/// Fully resolved run request after CLI-over-YAML precedence is applied.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRequest {
    pub client: Option<PathBuf>,
    pub region: Region,
    pub track: Option<String>,
    pub kart: Option<String>,
    pub character: Option<String>,
    pub laps: Option<u32>,
    pub speed: Option<SpeedGrade>,
    pub mode: RaceMode,
    pub ghost: GhostMode,
    pub video: VideoConfig,
    pub audio: AudioConfig,
    pub controls: ResolvedControls,
}

/// Optional run flags layered above the resolved config file.
#[derive(Debug, Clone, Default)]
pub struct CliOverrides<'a> {
    pub client: Option<&'a Path>,
    pub region: Option<Region>,
    pub track: Option<&'a str>,
    pub kart: Option<&'a str>,
    pub character: Option<&'a str>,
    pub laps: Option<u32>,
    pub speed: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub ghost: Option<&'a str>,
    pub controls: Option<&'a str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fullscreen: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InitOptions {
    pub profile: Option<PathBuf>,
    pub client: PathBuf,
    pub content: Option<PathBuf>,
    pub region: Option<Region>,
    pub track: Option<String>,
    pub kart: Option<String>,
    pub character: Option<String>,
    pub speed: Option<String>,
    pub mode: Option<String>,
    pub ghost: Option<String>,
    pub controls: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fullscreen: Option<bool>,
    pub antialiasing: Option<String>,
}

impl Default for InitOptions {
    fn default() -> Self {
        Self {
            profile: None,
            client: PathBuf::new(),
            content: None,
            region: None,
            track: None,
            kart: None,
            character: None,
            speed: None,
            mode: None,
            ghost: None,
            controls: None,
            width: None,
            height: None,
            fullscreen: None,
            antialiasing: None,
        }
    }
}

pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    }
}

pub fn resolve_config_path_from(
    cli_config: Option<&Path>,
    env_value: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(path) = cli_config {
        return Ok(path.to_path_buf());
    }
    if let Some(value) = env_value.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(value));
    }
    let home = home
        .filter(|home| !home.as_os_str().is_empty())
        .ok_or_else(|| {
            "cannot determine home directory; pass --config <PATH> or set OPENKART_CONFIG"
                .to_owned()
        })?;
    Ok(home.join(CONFIG_DIRECTORY).join(CONFIG_FILE_NAME))
}

pub fn active_config_path(cli_config: Option<&Path>) -> Result<PathBuf, String> {
    let env_value = std::env::var_os("OPENKART_CONFIG");
    let home = home_dir();
    resolve_config_path_from(cli_config, env_value.as_deref(), home.as_deref())
}

pub fn load_config_file(path: &Path) -> Result<Option<ConfigFile>, String> {
    config_text(path)?
        .map(|text| ConfigFile::parse(&text, path))
        .transpose()
}

pub(crate) fn config_text(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{}: {err}", path.display())),
    }
}

pub(crate) fn required_client(path: Option<&Path>) -> Result<PathBuf, String> {
    checked_client(path.ok_or_else(|| crate::player_text("need_data").to_string())?)
}

pub(crate) fn pack_error(client: &Path, err: impl std::fmt::Display) -> String {
    checked_client(client)
        .err()
        .unwrap_or_else(|| format!("cannot read local pack {}: {err}", client.display()))
}

/// Check the pack marker before persisting a local selection. The race
/// preflight still performs the full archive and asset checks.
pub(crate) fn checked_client(dir: &Path) -> Result<PathBuf, String> {
    let path = absolutize(dir)?;
    let index = path.join("aaa.pk");
    if !dir.as_os_str().is_empty() && index.is_file() {
        fs::File::open(&index).map_err(|e| format!("{}: {e}", index.display()))?;
        return Ok(path);
    }
    let hint = if path.join("Data/aaa.pk").is_file() {
        format!(" Try {}", path.join("Data").display())
    } else {
        String::new()
    };
    Err(format!(
        "Missing {}. Choose the Data directory containing aaa.pk.{} {}",
        index.display(),
        hint,
        crate::player_text("bad_data")
    ))
}

pub fn init_config(path: &Path, options: &InitOptions) -> Result<(), String> {
    let client = (!options.client.as_os_str().is_empty()).then_some(&options.client);
    if client.is_some() == options.content.is_some()
        || options
            .content
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
    {
        return Err("Specify a nonempty --client or --content directory".into());
    }
    if path.try_exists().map_err(|e| e.to_string())? {
        return Err(format!(
            "config already exists at {} (use openkart config set --client <Data> to correct the pack, or choose another --config path)",
            path.display()
        ));
    }
    let video = VideoConfig {
        width: options.width.unwrap_or(DEFAULT_WINDOW_WIDTH),
        height: options.height.unwrap_or(DEFAULT_WINDOW_HEIGHT),
        fullscreen: options.fullscreen.unwrap_or(false),
        antialiasing: options
            .antialiasing
            .as_deref()
            .map(Antialiasing::parse)
            .transpose()?
            .unwrap_or_default(),
        ..VideoConfig::default()
    };
    validate_video(&video)?;
    let speed =
        resolve_speed(options.speed.as_deref(), None)?.map(|grade| grade.as_str().to_owned());
    let mode = ensure_supported_mode(resolve_mode(options.mode.as_deref(), DEFAULT_MODE)?)?;
    let ghost = options
        .ghost
        .as_deref()
        .map(|raw| GhostMode::parse(raw, None))
        .transpose()?
        .map(|ghost| match ghost {
            GhostMode::Path(path) => absolutize(&path).map(GhostMode::Path),
            other => Ok(other),
        })
        .transpose()?
        .unwrap_or(DEFAULT_GHOST);
    let controls = ControlsConfig::builtin();
    let resolved_controls = ResolvedControls::resolve(&controls)?;
    let controls = match options.controls.as_deref() {
        Some(active) => {
            resolved_controls.with_active(active)?;
            controls.with_active(active)
        }
        None => controls,
    };
    let region = options.region.unwrap_or_default();
    let file = ConfigFile {
        content: options.content.as_deref().map(absolutize).transpose()?,
        profile: options.profile.as_deref().map(absolutize).transpose()?,
        client: client.map(|p| checked_client(p)).transpose()?,
        region,
        defaults: ConfigDefaults {
            track: options.track.clone(),
            kart: options.kart.clone(),
            character: options.character.clone(),
            speed,
            mode: Some(mode.as_str().to_owned()),
            ghost: Some(ghost.display()),
        },
        loadout: None,
        video: Some(video),
        window: None,
        audio: AudioConfig::default(),
        controls,
    };
    save_config_file(path, &file)
}

pub fn save_config_file(path: &Path, file: &ConfigFile) -> Result<(), String> {
    let text = file.to_yaml()?;
    let create = || -> std::io::Result<()> {
        fs::create_dir_all(config_base(path))?;
        crate::machine::persist(path, text.as_bytes(), None)
    };
    create().map_err(|e| format!("{}: {e}", path.display()))
}

fn absolutize(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|err| format!("cannot resolve current directory: {err}"))
    }
}

fn config_base(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn resolve_configured_path(config_path: &Path, value: &Path) -> PathBuf {
    if value.is_absolute() {
        value.to_path_buf()
    } else {
        config_base(config_path).join(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_runtime::ControlBindings;
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn temp_path(label: &str) -> PathBuf {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!("openkart-cli-unit-{}-{id}", std::process::id()))
            .join(label)
    }

    #[test]
    fn config_path_precedence_is_cli_then_env_then_home() {
        let cli = Path::new("cli.yaml");
        let env = OsStr::new("env.yaml");
        let home = Path::new("home").join("tester");
        assert_eq!(
            resolve_config_path_from(Some(cli), Some(env), Some(&home)).unwrap(),
            PathBuf::from("cli.yaml")
        );
        assert_eq!(
            resolve_config_path_from(None, Some(env), Some(&home)).unwrap(),
            PathBuf::from("env.yaml")
        );
        let expected_home = home.join(CONFIG_DIRECTORY).join(CONFIG_FILE_NAME);
        assert_eq!(
            resolve_config_path_from(None, Some(OsStr::new("")), Some(&home)).unwrap(),
            expected_home
        );
        assert_eq!(
            resolve_config_path_from(None, None, Some(&home)).unwrap(),
            expected_home
        );
        assert!(resolve_config_path_from(None, None, None).is_err());
    }

    #[test]
    fn missing_config_file_uses_builtin_defaults() {
        let path = temp_path("missing.yaml");
        let resolved = ResolvedConfig::load(&path).unwrap();
        assert_eq!(resolved.config_path, path);
        assert_eq!(resolved.client, None);
        assert_eq!(resolved.track, None);
        assert_eq!(resolved.kart, None);
        assert_eq!(resolved.character, None);
        assert_eq!(resolved.speed, None);
        assert_eq!(resolved.mode, RaceMode::TimeAttack);
        assert_eq!(resolved.ghost, GhostMode::Off);
        assert_eq!(resolved.video, VideoConfig::default());
        assert_eq!(resolved.audio, AudioConfig::default());
        assert_eq!(resolved.controls, ResolvedControls::builtin());
    }

    #[test]
    fn z7_head_effect_can_be_disabled_in_video_config() {
        let video: VideoConfig = serde_yaml::from_str("z7_head_effect: false\n").unwrap();
        assert!(!video.z7_head_effect);
    }

    #[test]
    fn crt_filter_modes_are_persistent_video_settings() {
        let video: VideoConfig = serde_yaml::from_str("display_filter: crt-heavy\n").unwrap();
        assert_eq!(video.display_filter, DisplayFilter::CrtHeavy);
    }

    #[test]
    fn config_file_loads_defaults_video_audio_and_controls() {
        let base = std::env::temp_dir().join("openkart-config-test-dir");
        let path = base.join("config.yaml");
        let file = ConfigFile::parse(
            "client: Data\ndefaults:\n  track: myTrack\n  kart: myKart\n  character: myDriver\n  speed: S2\n  mode: speed-solo\n  ghost: best\nvideo:\n  width: 1024\n  height: 768\n  fullscreen: true\n  antialiasing: FXAA\n  boost_blur: true\n  adaptive_fov: true\naudio:\n  bgm_enabled: false\n  bgm_volume: 0.25\n  fx_enabled: true\n  fx_volume: 0.75\n  road_sound: true\ncontrols:\n  active: custom\n  profiles:\n    custom:\n      accelerate: W\n      brake: S\n      left: A\n      right: D\n      drift: Shift\n      boost: Space\n      reset: R\n",
            &path,
        )
        .unwrap();
        assert_eq!(file.client, Some(PathBuf::from("Data")));
        let resolved = ResolvedConfig::from_file(&path, Some(&file)).unwrap();
        assert_eq!(resolved.client, Some(base.join("Data")));
        assert_eq!(resolved.track.as_deref(), Some("myTrack"));
        assert_eq!(resolved.kart.as_deref(), Some("myKart"));
        assert_eq!(resolved.character.as_deref(), Some("myDriver"));
        assert_eq!(resolved.speed, Some(SpeedGrade::S2));
        assert_eq!(resolved.mode, RaceMode::SpeedSolo);
        assert_eq!(resolved.ghost, GhostMode::Best);
        assert_eq!(resolved.video.width, 1024);
        assert_eq!(resolved.video.height, 768);
        assert!(resolved.video.fullscreen);
        assert_eq!(resolved.video.antialiasing, Antialiasing::Fxaa);
        assert!(resolved.video.boost_blur);
        assert!(resolved.video.adaptive_fov);
        assert!(!resolved.audio.bgm_enabled);
        assert_eq!(resolved.audio.bgm_volume, 0.25);
        assert!(resolved.audio.fx_enabled);
        assert_eq!(resolved.audio.fx_volume, 0.75);
        assert!(resolved.audio.road_sound);
        assert_eq!(resolved.controls.active, "custom");
        let bindings = resolved.controls.active_bindings().unwrap();
        assert!(bindings.accelerate.contains(&winit_key("KeyW")));
        assert!(bindings.drift.contains(&winit_key("ShiftLeft")));
        assert!(bindings.drift.contains(&winit_key("ShiftRight")));
        assert!(bindings.boost.contains(&winit_key("Space")));
        assert_eq!(bindings.reorder, [winit_key("AltRight")].into());
        assert_eq!(bindings.instant, [winit_key("KeyX")].into());
    }

    fn winit_key(name: &str) -> openkart_runtime::KeyCode {
        openkart_runtime::controls::key_code_from_canonical(name).unwrap()
    }

    #[test]
    fn partial_sections_keep_builtin_values_and_legacy_window_still_parses() {
        let path = Path::new("config.yaml");
        let file = ConfigFile::parse(
            "client: Data\nwindow:\n  width: 800\ndefaults:\n  kart: localKart\n",
            path,
        )
        .unwrap();
        let resolved = ResolvedConfig::from_file(path, Some(&file)).unwrap();
        assert_eq!(resolved.video.width, 800);
        assert_eq!(resolved.video.height, DEFAULT_WINDOW_HEIGHT);
        assert_eq!(resolved.video.antialiasing, Antialiasing::Off);
        assert!(!resolved.video.boost_blur);
        assert_eq!(resolved.audio, AudioConfig::default());
        assert_eq!(resolved.controls, ResolvedControls::builtin());
        assert_eq!(resolved.kart.as_deref(), Some("localKart"));
        assert_eq!(resolved.track, None);
        assert_eq!(resolved.mode, DEFAULT_MODE);
        assert_eq!(resolved.ghost, DEFAULT_GHOST);
    }

    #[test]
    fn cli_flags_override_yaml_values_and_missing_cli_flags_use_yaml() {
        let base = temp_path("precedence");
        let path = base.join("config.yaml");
        let file = ConfigFile::parse(
            "client: packs/from-yaml\ndefaults:\n  track: yamlTrack\n  kart: yamlKart\n  character: yamlDriver\n  speed: s1\n  mode: time-attack\n  ghost: off\nvideo:\n  width: 1024\n  height: 576\n  fullscreen: false\n",
            &path,
        )
        .unwrap();
        let resolved = ResolvedConfig::from_file(&path, Some(&file)).unwrap();
        let yaml_client = base.join("packs/from-yaml");
        assert_eq!(resolved.client, Some(yaml_client.clone()));
        assert!(!resolved.video.boost_blur);

        let cli_client = temp_path("cli-pack");
        let overridden = resolved
            .with_cli_overrides(&CliOverrides {
                client: Some(&cli_client),
                track: Some("cliTrack"),
                character: Some("cliDriver"),
                laps: Some(2),
                speed: Some("s3"),
                mode: Some("infinite-boost"),
                ghost: Some("best"),
                controls: Some("wasd"),
                width: Some(1600),
                height: Some(900),
                fullscreen: Some(true),
                ..CliOverrides::default()
            })
            .unwrap();
        assert_eq!(overridden.client, Some(cli_client));
        assert_eq!(overridden.track.as_deref(), Some("cliTrack"));
        assert_eq!(overridden.kart.as_deref(), Some("yamlKart"));
        assert_eq!(overridden.character.as_deref(), Some("cliDriver"));
        assert_eq!(overridden.laps, Some(2));
        assert_eq!(overridden.speed, Some(SpeedGrade::S3));
        assert_eq!(overridden.mode, RaceMode::InfiniteBoost);
        assert_eq!(overridden.ghost, GhostMode::Best);
        assert_eq!(overridden.controls.active, "wasd");
        assert_eq!(overridden.video.width, 1600);
        assert_eq!(overridden.video.height, 900);
        assert!(overridden.video.fullscreen);

        let yaml_only = resolved.with_overrides(None, None, None, None, None);
        assert_eq!(yaml_only.client, Some(yaml_client));
        assert_eq!(yaml_only.track.as_deref(), Some("yamlTrack"));
        assert_eq!(yaml_only.kart.as_deref(), Some("yamlKart"));
        assert_eq!(yaml_only.character.as_deref(), Some("yamlDriver"));
        assert_eq!(yaml_only.laps, None);
        assert_eq!(yaml_only.speed, Some(SpeedGrade::S1));
        assert_eq!(yaml_only.mode, RaceMode::TimeAttack);
        assert_eq!(yaml_only.ghost, GhostMode::Off);
        assert_eq!(yaml_only.controls.active, "default");
    }

    #[test]
    fn omitted_speed_inherits_and_explicit_auto_clears_the_config_grade() {
        let path = Path::new("config.yaml");
        let file = ConfigFile::parse("defaults: {speed: s1}", path).unwrap();
        let config = ResolvedConfig::from_file(path, Some(&file)).unwrap();
        let inherited = config.with_cli_overrides(&CliOverrides::default()).unwrap();
        assert_eq!(inherited.speed, Some(SpeedGrade::S1));
        let automatic = config
            .with_cli_overrides(&CliOverrides {
                speed: Some(" AuTo "),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(automatic.speed, None);
    }

    #[test]
    fn relative_config_paths_share_a_base_but_cli_paths_stay_relative_to_cwd() {
        for (path, base) in [("config.yaml", "."), ("settings/config.yaml", "settings")] {
            let path = Path::new(path);
            let base = Path::new(base);
            assert_eq!(config_base(path), base);
            let file =
                ConfigFile::parse("client: Data\ndefaults: {ghost: best.ksv}", path).unwrap();
            let config = ResolvedConfig::from_file(path, Some(&file)).unwrap();
            assert_eq!(config.client, Some(base.join("Data")));
            assert_eq!(config.ghost, GhostMode::Path(base.join("best.ksv")));
            let request = config
                .with_cli_overrides(&CliOverrides {
                    client: Some(Path::new("Data")),
                    ghost: Some("best.ksv"),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(request.client, Some("Data".into()));
            assert_eq!(request.ghost, GhostMode::Path("best.ksv".into()));
        }
    }

    #[test]
    fn region_defaults_to_auto_and_cli_can_restore_pack_detection() {
        let path = Path::new("config.yaml");
        let default = ConfigFile::parse("client: Data\n", path).unwrap();
        assert_eq!(default.region, Region::Auto);
        let yaml = ConfigFile::parse("region: Kr\n", path).unwrap();
        let resolved = ResolvedConfig::from_file(path, Some(&yaml)).unwrap();
        assert_eq!(resolved.region, Region::Kr);
        let request = resolved
            .with_cli_overrides(&CliOverrides {
                region: Some(Region::Auto),
                ..CliOverrides::default()
            })
            .unwrap();
        assert_eq!(request.region, Region::Auto);
        let error = ConfigFile::parse("region: unknown\n", path).unwrap_err();
        assert!(error.contains("invalid region"), "{error}");
    }

    #[test]
    fn unknown_yaml_keys_are_reported_without_changing_selection_or_strict_loadouts() {
        let path = Path::new("legacy.yaml");
        let yaml = "client: Data\nkar: hidden\ndefaults: {kart: chosen, laps: 2, ghost: null}\nvideo: {stress_mirror: true, widht: 42}\nwindow: {width: 900}\ncontrols: {profiles: {custom: {}}}\nprofile: null";
        let file = ConfigFile::parse(yaml, path).unwrap();
        assert_eq!(
            ignored_config_keys(yaml, &file),
            ["kar", "defaults.laps", "video.widht"]
        );
        assert_eq!(file.defaults.kart.as_deref(), Some("chosen"));
        assert_eq!(file.video.unwrap().width, DEFAULT_WINDOW_WIDTH);
        assert!(ConfigFile::parse("loadout: {defualt: {}}", path).is_err());
    }

    #[test]
    fn builtin_defaults_apply_when_yaml_and_cli_are_silent() {
        let resolved = ResolvedConfig::from_file(Path::new("config.yaml"), None).unwrap();
        let request = resolved.with_overrides(None, None, None, None, None);
        assert_eq!(request.client, None);
        assert_eq!(request.track, None);
        assert_eq!(request.kart, None);
        assert_eq!(request.character, None);
        assert_eq!(request.laps, None);
        assert_eq!(request.speed, None);
        assert_eq!(request.mode, RaceMode::TimeAttack);
        assert_eq!(request.ghost, GhostMode::Off);
        assert_eq!(request.video.width, DEFAULT_WINDOW_WIDTH);
        assert_eq!(request.video.height, DEFAULT_WINDOW_HEIGHT);
        assert_eq!(request.controls, ResolvedControls::builtin());
    }

    #[test]
    fn invalid_speed_mode_ghost_video_audio_and_controls_are_rejected() {
        let path = Path::new("bad.yaml");
        let bad_speed = ConfigFile::parse("defaults: {speed: warp, mode: battle}", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&bad_speed)).unwrap_err();
        assert!(err.contains("bad.yaml"), "{err}");
        assert!(err.contains("defaults.speed"), "{err}");
        assert!(err.contains("openkart api catalog pack"), "{err}");
        assert!(err.contains("standard"), "{err}");

        let bad_mode = ConfigFile::parse("defaults:\n  mode: battle\n", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&bad_mode)).unwrap_err();
        assert!(err.contains("defaults.mode"), "{err}");
        assert!(err.contains("item-team"), "{err}");

        let bad_ghost = ConfigFile::parse("defaults:\n  ghost: nowhere\n", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&bad_ghost)).unwrap_err();
        assert!(err.contains("defaults.ghost"), "{err}");
        assert!(err.contains(".ksv"), "{err}");

        let zero_video = ConfigFile::parse("video:\n  width: 0\n", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&zero_video)).unwrap_err();
        assert!(err.contains("video width and height"), "{err}");
        let huge_video = ConfigFile::parse("video:\n  width: 5000\n", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&huge_video)).unwrap_err();
        assert!(err.contains("4096"), "{err}");
        let bad_aa = ConfigFile::parse("video:\n  antialiasing: msaa\n", path).unwrap_err();
        assert!(bad_aa.contains("antialiasing"), "{bad_aa}");
        assert!(bad_aa.contains("fxaa"), "{bad_aa}");

        let bad_bgm = ConfigFile::parse("audio:\n  bgm_volume: 1.5\n", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&bad_bgm)).unwrap_err();
        assert!(err.contains("audio.bgm_volume"), "{err}");
        let bad_fx = ConfigFile::parse("audio:\n  fx_volume: -0.1\n", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&bad_fx)).unwrap_err();
        assert!(err.contains("audio.fx_volume"), "{err}");

        let bad_controls = ConfigFile::parse(
            "controls:\n  active: default\n  profiles:\n    default:\n      accelerate: ShftLeft\n",
            path,
        )
        .unwrap();
        let err = ResolvedConfig::from_file(path, Some(&bad_controls)).unwrap_err();
        assert!(err.contains("invalid key name \"ShftLeft\""), "{err}");
        assert!(err.contains("ShiftLeft"), "{err}");
        let missing_active = ConfigFile::parse("controls:\n  active: missing\n", path).unwrap();
        let err = ResolvedConfig::from_file(path, Some(&missing_active)).unwrap_err();
        assert!(err.contains("unknown profile \"missing\""), "{err}");
        assert!(err.contains("wasd"), "{err}");

        let invalid = ConfigFile::parse("client: [not-a-path", path).unwrap_err();
        assert!(invalid.contains("bad.yaml"));
    }

    #[test]
    fn cli_override_validation_reports_flag_context() {
        let resolved = ResolvedConfig::from_file(Path::new("config.yaml"), None).unwrap();
        let err = resolved
            .with_cli_overrides(&CliOverrides {
                speed: Some("warp"),
                mode: Some("battle"),
                ..CliOverrides::default()
            })
            .unwrap_err();
        assert!(err.contains("--speed"), "{err}");
        assert!(err.contains("standard"), "{err}");
        let err = resolved
            .with_cli_overrides(&CliOverrides {
                mode: Some("battle"),
                ..CliOverrides::default()
            })
            .unwrap_err();
        assert!(err.contains("--mode"), "{err}");
        let err = resolved
            .with_cli_overrides(&CliOverrides {
                ghost: Some("nope.txt"),
                ..CliOverrides::default()
            })
            .unwrap_err();
        assert!(err.contains("--ghost"), "{err}");
        let err = resolved
            .with_cli_overrides(&CliOverrides {
                controls: Some("missing"),
                ..CliOverrides::default()
            })
            .unwrap_err();
        assert!(err.contains("missing"), "{err}");
        assert!(err.contains("default"), "{err}");
        let err = resolved
            .with_cli_overrides(&CliOverrides {
                width: Some(0),
                ..CliOverrides::default()
            })
            .unwrap_err();
        assert!(err.contains("video width and height"), "{err}");
    }

    #[test]
    fn ghost_path_is_resolved_relative_to_config_directory() {
        let base = temp_path("ghost");
        let path = base.join("config.yaml");
        let file = ConfigFile::parse("defaults:\n  ghost: runs/best.ksv\n", &path).unwrap();
        let resolved = ResolvedConfig::from_file(&path, Some(&file)).unwrap();
        assert_eq!(resolved.ghost, GhostMode::Path(base.join("runs/best.ksv")));
        let auto_speed = ConfigFile::parse("defaults:\n  speed: auto\n", &path).unwrap();
        let resolved = ResolvedConfig::from_file(&path, Some(&auto_speed)).unwrap();
        assert_eq!(resolved.speed, None);
    }

    #[test]
    fn init_creates_full_config_and_refuses_overwrite() {
        let path = temp_path("nested/config.yaml");
        let root = path.parent().unwrap().parent().unwrap().to_path_buf();
        let _ = fs::remove_dir_all(&root);
        let client = root.join("client-pack");
        fs::create_dir_all(&client).unwrap();
        fs::write(client.join("aaa.pk"), b"fixture").unwrap();
        let options = InitOptions {
            profile: None,
            content: None,
            client: client.clone(),
            region: Some("KR".parse().unwrap()),
            track: Some("myTrack".into()),
            kart: Some("myKart".into()),
            character: Some("myDriver".into()),
            speed: Some("S2".into()),
            mode: Some("infinite-boost".into()),
            ghost: Some("off".into()),
            controls: Some("wasd".into()),
            width: Some(1600),
            height: Some(900),
            fullscreen: Some(true),
            antialiasing: Some("fxaa".into()),
        };
        init_config(&path, &options).unwrap();
        assert!(path.exists());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("video:"), "{text}");
        assert!(text.contains("audio:"), "{text}");
        assert!(text.contains("controls:"), "{text}");
        assert!(text.contains("wasd:"), "{text}");
        assert!(!text.contains("laps:"), "{text}");
        let loaded = load_config_file(&path).unwrap().unwrap();
        assert_eq!(loaded.client, Some(client));
        assert_eq!(loaded.region, Region::Kr);
        assert_eq!(loaded.defaults.track.as_deref(), Some("myTrack"));
        assert_eq!(loaded.defaults.speed.as_deref(), Some("s2"));
        assert_eq!(loaded.defaults.mode.as_deref(), Some("infinite-boost"));
        assert_eq!(loaded.defaults.ghost.as_deref(), Some("off"));
        assert_eq!(loaded.video.as_ref().unwrap().width, 1600);
        assert_eq!(loaded.video.as_ref().unwrap().height, 900);
        assert!(loaded.video.as_ref().unwrap().fullscreen);
        assert_eq!(
            loaded.video.as_ref().unwrap().antialiasing,
            Antialiasing::Fxaa
        );
        assert_eq!(loaded.controls.active, "wasd");
        assert!(loaded.controls.profiles.contains_key("default"));
        assert!(loaded.controls.profiles.contains_key("wasd"));

        let err = init_config(&path, &options).unwrap_err();
        assert!(err.contains("already exists"));
        let overwritten = InitOptions {
            kart: Some("otherKart".into()),
            region: None,
            ..options
        };
        init_config(&path, &overwritten).unwrap_err();
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        save_config_file(&path, &ConfigFile::default()).unwrap_err();
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn init_accepts_native_audio_smaa_and_best_ghost_and_rejects_invalid_inputs() {
        let root = temp_path("valid-init");
        let _ = fs::remove_dir_all(&root);
        let client = root.join("client-pack");
        fs::create_dir_all(&client).unwrap();
        fs::write(client.join("aaa.pk"), b"fixture").unwrap();
        let invalid_aa_err = Antialiasing::parse("msaa").unwrap_err();
        assert!(
            invalid_aa_err.contains("expected one of: off, fxaa, smaa"),
            "{invalid_aa_err}"
        );

        let smaa_path = root.join("smaa.yaml");
        init_config(
            &smaa_path,
            &InitOptions {
                client: client.clone(),
                antialiasing: Some("smaa".into()),
                ..InitOptions::default()
            },
        )
        .unwrap();
        let smaa_loaded = load_config_file(&smaa_path).unwrap().unwrap();
        assert_eq!(
            smaa_loaded.video.as_ref().unwrap().antialiasing,
            Antialiasing::Smaa
        );

        let ghost_path = root.join("ghost.yaml");
        init_config(
            &ghost_path,
            &InitOptions {
                client: client.clone(),
                ghost: Some("best".into()),
                speed: Some("auto".into()),
                ..InitOptions::default()
            },
        )
        .unwrap();
        let ghost_loaded = load_config_file(&ghost_path).unwrap().unwrap();
        assert_eq!(ghost_loaded.defaults.ghost.as_deref(), Some("best"));
        assert_eq!(ghost_loaded.defaults.speed, None);
        let parsed_ghost = ConfigFile::parse("defaults:\n  ghost: best\n", &ghost_path).unwrap();
        let resolved = ResolvedConfig::from_file(&ghost_path, Some(&parsed_ghost)).unwrap();
        assert_eq!(resolved.ghost, GhostMode::Best);

        let mode_path = root.join("mode.yaml");
        let mode_err = init_config(
            &mode_path,
            &InitOptions {
                client,
                mode: Some("speed-solo".into()),
                ..InitOptions::default()
            },
        )
        .unwrap_err();
        assert!(mode_err.contains("speed-solo"), "{mode_err}");
        let _ = fs::remove_dir_all(&root);

        assert!(AudioConfig::default().ensure_supported().is_ok());
        assert!(AudioConfig {
            bgm_enabled: true,
            bgm_volume: 0.8,
            fx_enabled: true,
            fx_volume: 0.9,
            road_sound: true,
        }
        .ensure_supported()
        .is_ok());
        let volume_err = AudioConfig {
            bgm_volume: 1.5,
            ..AudioConfig::default()
        }
        .ensure_supported()
        .unwrap_err();
        assert!(volume_err.contains("audio.bgm_volume"), "{volume_err}");
        let fx_err = AudioConfig {
            fx_volume: -0.1,
            ..AudioConfig::default()
        }
        .ensure_supported()
        .unwrap_err();
        assert!(fx_err.contains("audio.fx_volume"), "{fx_err}");
    }

    #[test]
    fn show_yaml_reports_full_resolved_configuration() {
        let resolved = ResolvedConfig {
            content: None,
            profile: None,
            config_path: PathBuf::from("example.yaml"),
            loadout: None,
            client: Some(PathBuf::from("Data")),
            region: Region::Tw,
            track: Some("myTrack".into()),
            kart: Some("myKart".into()),
            character: Some("myDriver".into()),
            speed: Some(SpeedGrade::S3),
            mode: RaceMode::TimeAttack,
            ghost: GhostMode::Off,
            video: VideoConfig {
                width: 1440,
                height: 810,
                fullscreen: true,
                antialiasing: Antialiasing::Fxaa,
                boost_blur: true,
                adaptive_fov: false,
                z7_head_effect: false,
                stress_mirror: false,
                display_filter: DisplayFilter::Crt,
            },
            audio: AudioConfig {
                bgm_enabled: true,
                bgm_volume: 0.5,
                fx_enabled: false,
                fx_volume: 0.25,
                road_sound: true,
            },
            controls: ResolvedControls::builtin(),
        };
        let shown = resolved.show_yaml().unwrap();
        assert!(shown.contains("config: example.yaml"));
        assert!(shown.contains("client: Data"));
        assert!(shown.contains("region: tw"));
        assert!(shown.contains("track: myTrack"));
        assert!(shown.contains("kart: myKart"));
        assert!(shown.contains("character: myDriver"));
        assert!(shown.contains("speed: s3"));
        assert!(shown.contains("mode: time-attack"));
        assert!(shown.contains("ghost: off"));
        assert!(shown.contains("video:"));
        assert!(shown.contains("width: 1440"));
        assert!(shown.contains("height: 810"));
        assert!(shown.contains("fullscreen: true"));
        assert!(shown.contains("antialiasing: fxaa"));
        assert!(shown.contains("z7_head_effect: false"));
        assert!(shown.contains("display_filter: crt"));
        assert!(shown.contains("audio:"));
        assert!(shown.contains("bgm_volume: 0.5"));
        assert!(shown.contains("road_sound: true"));
        assert!(shown.contains("controls:"));
        assert!(shown.contains("wasd:"));
        assert!(!shown.contains("laps:"));
        let parsed = ConfigFile::parse(&shown, Path::new("example.yaml")).unwrap();
        assert_eq!(parsed.defaults.speed.as_deref(), Some("s3"));
        assert_eq!(parsed.defaults.mode.as_deref(), Some("time-attack"));
        assert_eq!(parsed.defaults.ghost.as_deref(), Some("off"));
    }

    #[test]
    fn env_value_is_optional_os_string() {
        let env = OsString::from("env.yaml");
        assert_eq!(
            resolve_config_path_from(None, Some(env.as_os_str()), None).unwrap(),
            PathBuf::from("env.yaml")
        );
    }

    #[test]
    fn default_control_bindings_are_wired_from_resolved_profiles() {
        let bindings = ControlBindings::default();
        assert!(bindings.accelerate.contains(&winit_key("ArrowUp")));
        assert!(bindings.boost.contains(&winit_key("ControlLeft")));
        assert!(bindings.reset.contains(&winit_key("KeyR")));
    }
}

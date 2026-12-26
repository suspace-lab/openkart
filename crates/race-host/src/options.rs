//! Persistent run options: speed grades, race modes, and ghost replays.
use crate::Era;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Selects the pack's detected locale or a specific regional resource variant.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Region {
    #[default]
    Auto,
    Cn,
    Kr,
    Tw,
    En,
    Zz,
}

impl Region {
    pub(crate) fn locale(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Cn => Some("cn"),
            Self::Kr => Some("kr"),
            Self::Tw => Some("tw"),
            Self::En => Some("en"),
            Self::Zz => Some("zz"),
        }
    }
}

impl std::str::FromStr for Region {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "cn" => Ok(Self::Cn),
            "kr" => Ok(Self::Kr),
            "tw" => Ok(Self::Tw),
            "en" => Ok(Self::En),
            "zz" => Ok(Self::Zz),
            _ => Err(format!(
                "invalid region {value:?}, expected auto, cn, kr, tw, en, or zz"
            )),
        }
    }
}

impl<'de> Deserialize<'de> for Region {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Default background-music volume used when `audio.bgm_volume` is omitted.
pub const DEFAULT_BGM_VOLUME: f64 = 1.0;
/// Default sound-effect volume used when `audio.fx_volume` is omitted.
pub const DEFAULT_FX_VOLUME: f64 = 1.0;

/// Persistent desktop audio preferences shared by the CLI and runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub bgm_enabled: bool,
    pub bgm_volume: f64,
    pub fx_enabled: bool,
    pub fx_volume: f64,
    pub road_sound: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            bgm_enabled: true,
            bgm_volume: DEFAULT_BGM_VOLUME,
            fx_enabled: true,
            fx_volume: DEFAULT_FX_VOLUME,
            road_sound: false,
        }
    }
}

impl AudioConfig {
    /// Reject non-finite or out-of-range volume values before launch.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("audio.bgm_volume", self.bgm_volume),
            ("audio.fx_volume", self.fx_volume),
        ] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(format!("{name} must be between 0.0 and 1.0"));
            }
        }
        Ok(())
    }

    /// Kept as the launch-time audio guard; native audio is implemented, so
    /// this now only validates the configured volume range.
    pub fn ensure_supported(&self) -> Result<(), String> {
        self.validate()
    }

    /// Effective background-music gain in `0.0..=1.0`.
    pub fn bgm_gain(&self) -> f32 {
        let clamped = clamp_audio_volume(self.bgm_volume);
        if !self.bgm_enabled || clamped == 0.0 {
            return 0.0;
        }
        clamp_audio_volume(openkart_race_engine::audio::audio_gain(
            clamped as f64,
            1.0,
            true,
        ))
    }

    /// Effective sound-effect gain in `0.0..=1.0`.
    pub fn fx_gain(&self) -> f32 {
        if self.fx_enabled {
            clamp_audio_volume(self.fx_volume)
        } else {
            0.0
        }
    }

    /// Road-surface loops require both enabled effects and a non-zero gain.
    pub fn road_sound_enabled(&self) -> bool {
        self.road_sound && self.fx_gain() > 0.0
    }

    /// True when at least one output channel would produce sound.
    pub fn output_enabled(&self) -> bool {
        self.bgm_gain() > 0.0 || self.fx_gain() > 0.0
    }
}

/// Clamp an authored/configured volume to `0.0..=1.0`, mapping non-finite
/// values to silence.
pub fn clamp_audio_volume(value: f64) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeedGrade {
    Standard,
    S0,
    S1,
    S2,
    S3,
    S4,
    S5,
    Infinite,
    S8,
    Beginner,
    L1,
    L2,
    L3,
    Pro,
    Rookie,
}

/// One clean-room speed-baseline channel row: channel key, speed type and the
/// user-facing grade that selects it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeedChannelRow {
    pub channel: &'static str,
    pub speed_type: u8,
    pub grade: SpeedGrade,
    pub display_name: &'static str,
}

impl SpeedGrade {
    pub const ALL: [SpeedGrade; 15] = [
        SpeedGrade::Standard,
        SpeedGrade::S0,
        SpeedGrade::S1,
        SpeedGrade::S2,
        SpeedGrade::S3,
        SpeedGrade::S4,
        SpeedGrade::S5,
        SpeedGrade::Infinite,
        SpeedGrade::S8,
        SpeedGrade::L1,
        SpeedGrade::L2,
        SpeedGrade::L3,
        SpeedGrade::Rookie,
        SpeedGrade::Beginner,
        SpeedGrade::Pro,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::S0 => "s0",
            Self::S1 => "s1",
            Self::S2 => "s2",
            Self::S3 => "s3",
            Self::S4 => "s4",
            Self::S5 => "s5",
            Self::Infinite => "infinite",
            Self::S8 => "s8",
            Self::Beginner => "beginner",
            Self::L1 => "l1",
            Self::L2 => "l2",
            Self::L3 => "l3",
            Self::Pro => "pro",
            Self::Rookie => "rookie",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        let normalized = value.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|grade| grade.as_str() == normalized)
            .ok_or_else(|| {
                format!(
                    "invalid speed grade \"{}\"; expected one of: {}",
                    value.trim(),
                    Self::ALL
                        .iter()
                        .map(|grade| grade.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    /// Select the policy before looking up stock, controls or records.
    /// Protocol speed numbers overlap between modern and classic channels.
    pub fn driving_era(self, selection: Era) -> Era {
        if selection != Era::Auto {
            return selection;
        }
        match self {
            Self::Rookie | Self::Beginner | Self::L3 | Self::L2 | Self::L1 | Self::Pro => {
                Era::Origin
            }
            Self::S1 | Self::S2 | Self::S3 => Era::Peak,
            Self::Standard | Self::Infinite | Self::S0 | Self::S4 | Self::S5 | Self::S8 => {
                Era::Modern
            }
        }
    }

    pub fn is_classic(self) -> bool {
        matches!(
            self,
            Self::Beginner | Self::L1 | Self::L2 | Self::L3 | Self::Pro | Self::Rookie
        )
    }

    /// Protocol speed type for the selected clean-room channel.
    pub fn speed_type(self) -> u8 {
        match self {
            Self::Standard => 7,
            Self::S0 => 3,
            Self::S1 => 0,
            Self::S2 => 1,
            Self::S3 => 2,
            Self::S4 => 4,
            Self::S5 => 5,
            Self::Infinite => 6,
            Self::S8 => 8,
            Self::Beginner => 1,
            Self::L3 => 2,
            Self::L2 => 3,
            Self::L1 => 4,
            Self::Pro => 5,
            Self::Rookie => 0,
        }
    }

    /// Modern packs expose the complete standard/S channels (including the
    /// snapshot-only S4/S5, true infinite and S8 rows); classic packs expose
    /// the retro license set including beginner and Pro.
    pub fn available_in(self, modern: bool) -> bool {
        if modern {
            !self.is_classic()
        } else {
            self.is_classic()
        }
    }

    pub(crate) fn historical_s_selector(self) -> Option<u8> {
        match self {
            Self::S1 | Self::S2 | Self::S3 => Some(self.speed_type()),
            _ => None,
        }
    }

    pub(crate) fn p2626_time_attack(self) -> bool {
        matches!(self, Self::Standard | Self::S0 | Self::S1 | Self::S2 | Self::S3)
    }

    pub fn available_for_pack(modern: bool) -> Vec<SpeedGrade> {
        Self::ALL
            .into_iter()
            .filter(|grade| grade.available_in(modern))
            .collect()
    }

    pub fn default_for_pack(modern: bool) -> SpeedGrade {
        Self::ALL
            .into_iter()
            .find(|grade| grade.available_in(modern))
            .unwrap_or(Self::Standard)
    }

    /// Clean-room speed-channel identifier and speed type used by the static
    /// baseline descriptors in `openkart_resources::static_tables`.
    pub fn baseline_channel(self) -> (&'static str, u8) {
        (
            if self.is_classic() { "cn-retro" } else { "cn" },
            self.speed_type(),
        )
    }

    /// Region-aware channel resolution: modern channels are served by `cn`;
    /// classic channels resolve `kr-retro` for the Korean region and `cn-retro`
    /// otherwise. Explicit channel names are accepted as region hints too.
    pub fn baseline_channel_in(self, region: &str) -> (&'static str, u8) {
        if !self.is_classic() {
            return ("cn", self.speed_type());
        }
        let region = region.trim().to_ascii_lowercase();
        let channel = match region.as_str() {
            "kr" | "kr-retro" | "korea" | "korean" => "kr-retro",
            "cn-retro" => "cn-retro",
            "cn" => "cn-retro",
            _ => "cn-retro",
        };
        (channel, self.speed_type())
    }

    /// Clean-room speed-channel baseline fields consumed by
    /// `openkart_resources::body_spec::body_spec`.
    pub fn baseline_json(self) -> serde_json::Value {
        self.baseline_json_in("")
    }

    pub fn baseline_json_in(self, region: &str) -> serde_json::Value {
        let (channel, speed_type) = self.baseline_channel_in(region);
        openkart_resources::static_tables::speed_baselines::resolve(channel, speed_type)
            .expect("admitted speed grade has a clean-room baseline descriptor")
            .fields_json()
    }

    /// Relative forward acceleration and drag scaling for comparison checks.
    pub fn adjustment(self) -> (f64, f64) {
        let base = self.baseline_json();
        let standard = Self::Standard.baseline_json();
        (
            base["forwardAccel"].as_f64().unwrap_or(2150.0)
                / standard["forwardAccel"].as_f64().unwrap_or(2150.0),
            base["dragFactor"].as_f64().unwrap_or(0.75)
                / standard["dragFactor"].as_f64().unwrap_or(0.75),
        )
    }
}

/// All reference channel rows expressed through clean-room names. The table is
/// ordered the same way as the regional offer tables: modern `cn` rows, then
/// the `cn-retro` and `kr-retro` classic rows.
pub const SPEED_CHANNEL_ROWS: [SpeedChannelRow; 21] = [
    SpeedChannelRow { channel: "cn", speed_type: 7, grade: SpeedGrade::Standard, display_name: "standard" },
    SpeedChannelRow { channel: "cn", speed_type: 6, grade: SpeedGrade::Infinite, display_name: "true-infinite" },
    SpeedChannelRow { channel: "cn", speed_type: 3, grade: SpeedGrade::S0, display_name: "slow-s0" },
    SpeedChannelRow { channel: "cn", speed_type: 0, grade: SpeedGrade::S1, display_name: "ordinary-s1" },
    SpeedChannelRow { channel: "cn", speed_type: 1, grade: SpeedGrade::S2, display_name: "fast-s2" },
    SpeedChannelRow { channel: "cn", speed_type: 2, grade: SpeedGrade::S3, display_name: "high-s3" },
    SpeedChannelRow { channel: "cn", speed_type: 4, grade: SpeedGrade::S4, display_name: "infinite-mode" },
    SpeedChannelRow { channel: "cn", speed_type: 5, grade: SpeedGrade::S5, display_name: "slow-handling" },
    SpeedChannelRow { channel: "cn", speed_type: 8, grade: SpeedGrade::S8, display_name: "special" },
    SpeedChannelRow { channel: "cn-retro", speed_type: 0, grade: SpeedGrade::Rookie, display_name: "rookie" },
    SpeedChannelRow { channel: "cn-retro", speed_type: 1, grade: SpeedGrade::Beginner, display_name: "beginner" },
    SpeedChannelRow { channel: "cn-retro", speed_type: 2, grade: SpeedGrade::L3, display_name: "l3" },
    SpeedChannelRow { channel: "cn-retro", speed_type: 3, grade: SpeedGrade::L2, display_name: "l2" },
    SpeedChannelRow { channel: "cn-retro", speed_type: 4, grade: SpeedGrade::L1, display_name: "l1" },
    SpeedChannelRow { channel: "cn-retro", speed_type: 5, grade: SpeedGrade::Pro, display_name: "pro" },
    SpeedChannelRow { channel: "kr-retro", speed_type: 0, grade: SpeedGrade::Rookie, display_name: "rookie" },
    SpeedChannelRow { channel: "kr-retro", speed_type: 1, grade: SpeedGrade::Beginner, display_name: "beginner" },
    SpeedChannelRow { channel: "kr-retro", speed_type: 2, grade: SpeedGrade::L3, display_name: "l3" },
    SpeedChannelRow { channel: "kr-retro", speed_type: 3, grade: SpeedGrade::L2, display_name: "l3-alt" },
    SpeedChannelRow { channel: "kr-retro", speed_type: 4, grade: SpeedGrade::L1, display_name: "l1" },
    SpeedChannelRow { channel: "kr-retro", speed_type: 5, grade: SpeedGrade::Pro, display_name: "pro" },
];

/// Channel rows for one clean-room channel key (`cn`, `cn-retro`, `kr-retro`).
pub fn channel_rows(channel: &str) -> Vec<SpeedChannelRow> {
    let normalized = channel.trim().to_ascii_lowercase().replace('_', "-");
    SPEED_CHANNEL_ROWS
        .into_iter()
        .filter(|row| row.channel == normalized)
        .collect()
}

/// Channel rows for a pack region: modern packs always resolve `cn`; classic
/// packs resolve `kr-retro` for Korean packs and `cn-retro` otherwise.
pub fn channel_rows_for_region(region: &str, modern: bool) -> Vec<SpeedChannelRow> {
    if modern {
        return channel_rows("cn");
    }
    let region = region.trim().to_ascii_lowercase();
    if matches!(region.as_str(), "kr" | "kr-retro" | "korea" | "korean") {
        channel_rows("kr-retro")
    } else {
        channel_rows("cn-retro")
    }
}

pub use openkart_race_engine::race_frame_presentation::Antialiasing as AntialiasingMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RaceMode {
    TimeAttack,
    SpeedSolo,
    SpeedTeam,
    InfiniteBoost,
    ItemSolo,
    ItemTeam,
}

impl RaceMode {
    /// The invitation fixes both axes before any driver's assets are loaded.
    pub fn grid(items: bool, teams: bool) -> Self {
        match (items, teams) {
            (false, false) => Self::SpeedSolo,
            (false, true) => Self::SpeedTeam,
            (true, false) => Self::ItemSolo,
            (true, true) => Self::ItemTeam,
        }
    }

    pub(crate) fn is_grid_speed(self) -> bool {
        matches!(self, Self::SpeedSolo | Self::SpeedTeam)
    }

    pub(crate) fn is_item(self) -> bool {
        matches!(self, Self::ItemSolo | Self::ItemTeam)
    }

    pub(crate) fn equipment_mode(self) -> openkart_resources::parameters::EquipmentRaceMode {
        use openkart_resources::parameters::EquipmentRaceMode;
        if self == Self::InfiniteBoost {
            EquipmentRaceMode::InfiniteBoost
        } else {
            EquipmentRaceMode::TimeAttack
        }
    }
    pub const ALL: [RaceMode; 6] = [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
        RaceMode::InfiniteBoost,
        RaceMode::ItemSolo,
        RaceMode::ItemTeam,
    ];
    pub const SUPPORTED: [RaceMode; 2] = [RaceMode::TimeAttack, RaceMode::InfiniteBoost];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TimeAttack => "time-attack",
            Self::SpeedSolo => "speed-solo",
            Self::SpeedTeam => "speed-team",
            Self::InfiniteBoost => "infinite-boost",
            Self::ItemSolo => "item-solo",
            Self::ItemTeam => "item-team",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str() == normalized)
            .ok_or_else(|| {
                format!(
                    "invalid mode \"{}\"; expected one of: {}",
                    value.trim(),
                    Self::ALL
                        .iter()
                        .map(|mode| mode.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    pub fn supported(self) -> bool {
        Self::SUPPORTED.contains(&self)
    }

    pub fn ensure_supported(self) -> Result<Self, String> {
        if self.supported() {
            Ok(self)
        } else {
            Err(format!(
                "mode \"{}\" is not yet wired in the native runtime; supported modes: {}",
                self.as_str(),
                Self::SUPPORTED
                    .iter()
                    .map(|mode| mode.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhostMode {
    Off,
    Best,
    Path(PathBuf),
}

impl GhostMode {
    pub fn parse(value: &str, base_dir: Option<&Path>) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err("ghost must be \"off\", \"best\", or a .ksv file path".into());
        }
        if trimmed.eq_ignore_ascii_case("off") {
            return Ok(Self::Off);
        }
        if trimmed.eq_ignore_ascii_case("best") {
            return Ok(Self::Best);
        }
        let path = PathBuf::from(trimmed);
        let is_ksv = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ksv"));
        if !is_ksv {
            return Err(format!(
                "invalid ghost \"{trimmed}\"; expected \"off\", \"best\", or a path ending in .ksv"
            ));
        }
        let resolved = if path.is_absolute() {
            path
        } else if let Some(base) = base_dir {
            base.join(path)
        } else {
            path
        };
        Ok(Self::Path(resolved))
    }

    pub fn display(&self) -> String {
        match self {
            Self::Off => "off".into(),
            Self::Best => "best".into(),
            Self::Path(path) => path.display().to_string(),
        }
    }

    pub fn load(&self) -> Result<GhostStatus, String> {
        match self {
            Self::Off => Ok(GhostStatus {
                mode: "off".into(),
                status: "off".into(),
                track: None,
                best_time_ms: None,
                samples: None,
            }),
            Self::Best => Ok(crate::host::ghost::best_status(None)),
            Self::Path(path) => {
                let playback = crate::host::ghost::GhostPlayback::from_file(path)?;
                Ok(crate::host::ghost::status_for_playback(
                    path.display().to_string(),
                    &playback,
                ))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GhostStatus {
    pub mode: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub best_time_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub samples: Option<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_grades_parse_case_insensitively_and_list_supported_packs() {
        for grade in SpeedGrade::ALL {
            assert_eq!(SpeedGrade::parse(grade.as_str()).unwrap(), grade);
            assert_eq!(
                SpeedGrade::parse(&grade.as_str().to_ascii_uppercase()).unwrap(),
                grade
            );
        }
        assert_eq!(
            SpeedGrade::available_for_pack(true),
            vec![
                SpeedGrade::Standard,
                SpeedGrade::S0,
                SpeedGrade::S1,
                SpeedGrade::S2,
                SpeedGrade::S3,
                SpeedGrade::S4,
                SpeedGrade::S5,
                SpeedGrade::Infinite,
                SpeedGrade::S8
            ]
        );
        assert_eq!(
            SpeedGrade::available_for_pack(false),
            vec![
                SpeedGrade::L1,
                SpeedGrade::L2,
                SpeedGrade::L3,
                SpeedGrade::Rookie,
                SpeedGrade::Beginner,
                SpeedGrade::Pro
            ]
        );
        assert_eq!(SpeedGrade::default_for_pack(true), SpeedGrade::Standard);
        assert_eq!(SpeedGrade::default_for_pack(false), SpeedGrade::L1);
        let error = SpeedGrade::parse("turbo").unwrap_err();
        assert!(error.contains("invalid speed grade \"turbo\""), "{error}");
        assert!(error.contains("standard"), "{error}");
        assert!(error.contains("infinite"), "{error}");
        assert!(error.contains("rookie"), "{error}");
    }

    #[test]
    fn speed_grade_golden_channels_cover_regions_and_reference_rows() {
        let golden = [
            (SpeedGrade::Standard, "cn", 7, 2150.0, 0.75, 4300.0),
            (SpeedGrade::S0, "cn", 3, 1620.0, 0.7, 5050.0),
            (SpeedGrade::S1, "cn", 0, 1950.0, 0.735, 3970.0),
            (SpeedGrade::S2, "cn", 1, 2350.0, 0.7621, 4880.0),
            (SpeedGrade::S3, "cn", 2, 2900.0, 0.79, 6000.0),
            (SpeedGrade::S4, "cn", 4, 2150.0, 0.75, 1.0),
            (SpeedGrade::S5, "cn", 5, 1700.0, 0.15, 3970.0),
            (SpeedGrade::Infinite, "cn", 6, 1950.0, 0.735, 1.0),
            (SpeedGrade::S8, "cn", 8, 2150.0, 0.74, 4300.0),
            (SpeedGrade::Beginner, "cn-retro", 1, 2000.0, 0.74, 4000.0),
            (SpeedGrade::Rookie, "cn-retro", 0, 2000.0, 0.74, 4000.0),
            (SpeedGrade::L3, "cn-retro", 2, 2400.0, 0.763, 5000.0),
            (SpeedGrade::L2, "cn-retro", 3, 2500.0, 0.743, 5100.0),
            (SpeedGrade::L1, "cn-retro", 4, 2700.0, 0.772, 5550.0),
            (SpeedGrade::Pro, "cn-retro", 5, 3800.0, 0.81, 8000.0),
        ];
        for (grade, channel, speed, accel, drag, gauge) in golden {
            assert_eq!(grade.baseline_channel(), (channel, speed), "{grade:?}");
            let row = grade.baseline_json();
            assert_eq!(row["forwardAccel"], serde_json::json!(accel), "{grade:?}");
            assert_eq!(row["dragFactor"], serde_json::json!(drag), "{grade:?}");
            assert_eq!(row["driftMaxGauge"], serde_json::json!(gauge), "{grade:?}");
        }
        // Region-aware resolution keeps modern channels on cn and switches
        // classic packs between cn-retro and kr-retro.
        assert_eq!(SpeedGrade::L1.baseline_channel_in("kr"), ("kr-retro", 4));
        assert_eq!(SpeedGrade::L1.baseline_channel_in("kr-retro"), ("kr-retro", 4));
        assert_eq!(SpeedGrade::L1.baseline_channel_in("cn"), ("cn-retro", 4));
        assert_eq!(SpeedGrade::Standard.baseline_channel_in("kr"), ("cn", 7));
        assert_eq!(
            SpeedGrade::L1.baseline_json_in("kr")["forwardAccel"],
            serde_json::json!(2895.0)
        );
        assert_eq!(
            SpeedGrade::L1.baseline_json_in("cn")["forwardAccel"],
            serde_json::json!(2700.0)
        );
        assert_eq!(channel_rows("cn").len(), 9);
        assert_eq!(channel_rows("cn-retro").len(), 6);
        assert_eq!(channel_rows("kr-retro").len(), 6);
        assert_eq!(channel_rows("KR_RETRO").len(), 6);
        assert_eq!(channel_rows_for_region("kr", false)[0].channel, "kr-retro");
        assert_eq!(channel_rows_for_region("cn", false)[0].channel, "cn-retro");
        assert_eq!(channel_rows_for_region("kr", true)[0].channel, "cn");
        // Every declared row must resolve in the clean-room static table.
        for row in SPEED_CHANNEL_ROWS {
            let resolved =
                openkart_resources::static_tables::speed_baselines::resolve(row.channel, row.speed_type)
                    .unwrap();
            assert_eq!(resolved.display_name, row.display_name);
        }
    }

    #[test]
    fn race_modes_parse_and_report_unwired_modes() {
        for mode in RaceMode::ALL {
            assert_eq!(RaceMode::parse(mode.as_str()).unwrap(), mode);
            assert_eq!(
                RaceMode::parse(&mode.as_str().replace('-', "_")).unwrap(),
                mode
            );
        }
        assert!(RaceMode::TimeAttack.ensure_supported().is_ok());
        assert!(RaceMode::InfiniteBoost.ensure_supported().is_ok());
        assert_eq!(
            RaceMode::SUPPORTED,
            [RaceMode::TimeAttack, RaceMode::InfiniteBoost]
        );
        for mode in [
            RaceMode::SpeedSolo,
            RaceMode::SpeedTeam,
            RaceMode::ItemSolo,
            RaceMode::ItemTeam,
        ] {
            assert!(!mode.supported());
            let error = mode.ensure_supported().unwrap_err();
            assert!(error.contains(mode.as_str()), "{error}");
            assert!(error.contains("supported modes: time-attack, infinite-boost"), "{error}");
        }
        let error = RaceMode::parse("battle").unwrap_err();
        assert!(error.contains("invalid mode \"battle\""), "{error}");
        assert!(error.contains("item-team"), "{error}");
    }

    #[test]
    fn ghost_modes_validate_off_best_and_ksv_paths() {
        assert_eq!(GhostMode::parse("off", None).unwrap(), GhostMode::Off);
        assert_eq!(GhostMode::parse("BEST", None).unwrap(), GhostMode::Best);
        let base = Path::new("/tmp/openkart");
        assert_eq!(
            GhostMode::parse("runs/best.ksv", Some(base)).unwrap(),
            GhostMode::Path(base.join("runs/best.ksv"))
        );
        assert_eq!(
            GhostMode::parse("/abs/BEST.KSV", Some(base)).unwrap(),
            GhostMode::Path(PathBuf::from("/abs/BEST.KSV"))
        );
        let error = GhostMode::parse("not-a-ghost.txt", None).unwrap_err();
        assert!(error.contains(".ksv"), "{error}");
        let error = GhostMode::parse("", None).unwrap_err();
        assert!(error.contains("off"), "{error}");
        let missing = GhostMode::Path(PathBuf::from("/tmp/definitely-missing-openkart.ksv"))
            .load()
            .unwrap_err();
        assert!(
            missing.contains("definitely-missing-openkart.ksv"),
            "{missing}"
        );
        let status = GhostMode::Off.load().unwrap();
        assert_eq!(status.status, "off");
        let status = GhostMode::Best.load().unwrap();
        assert_eq!(status.mode, "best");
    }
}

//! Disposable client history. A cache miss never changes the player's progress.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    num::NonZeroU32,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FreeRace {
    pub track: String,
    pub speed: String,
    pub laps: NonZeroU32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ghost: Option<bool>,
}

// Preserve unspecified fields so the pack or config can still supply defaults.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Trial {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub laps: Option<NonZeroU32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ghost: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guest_kart: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guest_character: Option<String>,
}

impl From<FreeRace> for Trial {
    fn from(old: FreeRace) -> Self {
        Self {
            track: Some(old.track),
            speed: Some(old.speed),
            laps: Some(old.laps),
            ghost: old.ghost,
            ..Default::default()
        }
    }
}

pub(crate) struct Cache(PathBuf);
impl Cache {
    pub fn new(config: &Path, pack: &str) -> Result<Self, String> {
        let config = std::path::absolute(config).map_err(|e| e.to_string())?;
        let mut key = Sha256::new();
        key.update(config.as_os_str().as_encoded_bytes());
        key.update([0]);
        key.update(pack.as_bytes());
        Ok(Self(
            crate::config::home_dir()
                .ok_or("Missing home directory")?
                .join(".openkart")
                .join("cache")
                .join(format!("{:x}", key.finalize())),
        ))
    }
    // Old last-story.json files at the shared root do not identify a player.
    // Keep trial preferences shared, but never guess who owns a resume point.
    pub fn story(config: &Path, profile: Option<&Path>, pack: &str) -> Result<Self, String> {
        let root = Self::new(config, pack)?;
        let scope = match profile {
            Some(path) => format!(
                "player-{:x}",
                Sha256::digest(
                    std::path::absolute(path)
                        .map_err(|e| e.to_string())?
                        .as_os_str()
                        .as_encoded_bytes()
                )
            ),
            None => "guest".to_owned(),
        };
        Ok(Self(root.0.join(scope)))
    }
    pub fn directory(&self) -> &Path {
        &self.0
    }
    fn read<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        let file = fs::File::open(self.0.join(name)).ok()?;
        if file.metadata().ok()?.len() > 1024 * 1024 {
            return None;
        }
        serde_json::from_reader(file).ok()
    }
    fn write(&self, name: &str, value: &impl Serialize) -> Result<(), String> {
        let save = || -> io::Result<()> {
            fs::create_dir_all(&self.0)?;
            let mut file = tempfile::NamedTempFile::new_in(&self.0)?;
            serde_json::to_writer(&mut file, value)?;
            file.persist(self.0.join(name))?;
            Ok(())
        };
        save().map_err(|e| format!("{}: {e}", self.0.display()))
    }
    pub fn trial(&self) -> Option<Trial> {
        self.read::<Trial>("time-trial.json").filter(|v| {
            v.track.as_ref().is_none_or(|track| !track.is_empty())
                && v.speed.as_deref().is_none_or(|speed| {
                    speed == "auto" || openkart_runtime::SpeedGrade::parse(speed).is_ok()
                })
        })
    }
    pub fn save_trial(&self, race: &Trial) -> Result<(), String> {
        self.write("time-trial.json", race)
    }
    pub fn last_story(&self) -> Option<String> {
        self.read("last-story.json")
    }
    pub fn remember_story(&self, mission: &str) -> Result<(), String> {
        self.write("last-story.json", &mission)
    }
}

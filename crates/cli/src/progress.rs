//! Player progress lives in the active profile, keyed by the resource pack.
//! Guests and older clients use the original sidecars.
use openkart_runtime::lessons::{Course, Progress, ProgressStore};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) fn directory(
    config: &Path,
    profile: Option<&Path>,
    data: &Path,
) -> Result<PathBuf, String> {
    Ok(Store::new(config, profile, data)?.replay_dir())
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PackProgress {
    pub story: Story,
    pub lessons: Progress,
}

pub(super) struct Store {
    legacy: PathBuf,
    pub(crate) cache: crate::cache::Cache,
    player: Option<PathBuf>,
    resume: crate::cache::Cache,
    pack: String,
}

impl Store {
    pub fn new(config: &Path, profile: Option<&Path>, data: &Path) -> Result<Self, String> {
        let mut key = Sha256::new();
        key.update([u8::from(profile.is_some())]);
        let rider = std::path::absolute(profile.unwrap_or(config)).map_err(|e| e.to_string())?;
        key.update(rider.as_os_str().as_encoded_bytes());
        let index = data.join("aaa.pk");
        let mut source = fs::File::open(&index).map_err(|e| format!("{}: {e}", index.display()))?;
        let mut pack = Sha256::new();
        io::copy(&mut source, &mut pack).map_err(|e| e.to_string())?;
        let hash = pack.finalize();
        key.update(hash);
        let legacy = crate::config::home_dir()
            .ok_or("Missing home directory")?
            .join(".openkart")
            .join("progress")
            .join(format!("{:x}", key.finalize()));
        Ok(Self {
            cache: crate::cache::Cache::new(config, &format!("{hash:x}"))?,
            resume: crate::cache::Cache::story(config, profile, &format!("{hash:x}"))?,
            legacy,
            player: profile.map(Path::to_owned),
            pack: format!("{hash:x}"),
        })
    }

    pub fn previous_defaults(&self) -> Result<Option<Selection>, String> {
        Selection::default_race(&self.legacy)
    }

    fn replay_dir(&self) -> PathBuf {
        self.cache
            .directory()
            .join(self.legacy.file_name().unwrap())
    }

    // Older builds wrote menu choices inline. Copy them only once, preserving
    // any newer local choices. A later cache clear must not restore them.
    pub fn migrate(&self, config: &Path) -> Result<(), String> {
        let Some(path) = &self.player else {
            return Ok(());
        };
        let profile = crate::Profile::read_player(path)?;
        if profile.free_race.is_none() && !profile.progress.values().any(|p| p.story.last.is_some())
        {
            return Ok(());
        }
        crate::machine::migrate_player(path, |p| {
            if let Some(old) = p.free_race.take() {
                if self.cache.trial().is_none() {
                    self.cache.save_trial(&old.into())?;
                }
            }
            for (pack, progress) in &mut p.progress {
                if let Some(last) = progress.story.last.take() {
                    let cache = crate::cache::Cache::story(config, Some(path), pack)?;
                    if cache.last_story().is_none() && valid(&last) {
                        cache.remember_story(&last)?;
                    }
                }
            }
            Ok(())
        })
    }

    fn saved(&self) -> Result<Option<PackProgress>, String> {
        let Some(path) = &self.player else {
            return Ok(None);
        };
        Ok(crate::Profile::read_player(path)?
            .progress
            .remove(&self.pack))
    }

    pub fn story(&self) -> Result<Story, String> {
        let mut story = match self.saved()? {
            Some(p) => p.story,
            None => Story::read(&self.legacy)?,
        };
        story.validate()?;
        if let Some(last) = self.resume.last_story().filter(|id| valid(id)) {
            story.last = Some(last);
        }
        Ok(story)
    }

    pub fn copy_guest_resume(&self, config: &Path, path: &Path) -> Result<(), String> {
        if let Some(last) = self.resume.last_story().filter(|id| valid(id)) {
            crate::cache::Cache::story(config, Some(path), &self.pack)?.remember_story(&last)?;
        }
        Ok(())
    }

    pub fn import(&self, player: &mut crate::Profile) -> Result<(), String> {
        if !player.progress.contains_key(&self.pack) {
            let mut story = Story::read(&self.legacy)?;
            if let Some(old) = story.last.take() {
                if self.resume.last_story().is_none() {
                    let _ = self.resume.remember_story(&old);
                }
            }
            let lessons = Progress::read(&self.legacy).map_err(|e| e.to_string())?;
            player
                .progress
                .insert(self.pack.clone(), PackProgress { story, lessons });
        }
        Ok(())
    }

    fn update<T>(
        &self,
        path: &Path,
        f: impl FnOnce(&mut PackProgress) -> Result<T, String>,
    ) -> Result<T, String> {
        crate::machine::update_progress(path, |player| {
            self.import(player)?;
            let saved = player.progress.get_mut(&self.pack).unwrap();
            saved.story.validate()?;
            saved.lessons.validate().map_err(|e| e.to_string())?;
            f(saved)
        })
    }

    pub fn record(&self, mission: &str, passed: bool) -> Result<(), String> {
        if !valid(mission) {
            return Err("Invalid mission selector".into());
        }
        if let Some(path) = &self.player {
            self.update(path, |p| {
                p.story.attempt(mission, passed)?;
                p.story.last = None;
                Ok(())
            })?;
        } else {
            Story::save_attempt(&self.legacy, mission, passed, false)?;
        }
        self.resume.remember_story(mission)
    }
}

impl ProgressStore for Store {
    fn load(&self) -> Result<Progress, String> {
        if let Some(mut saved) = self.saved()? {
            saved.lessons.validate().map_err(|e| e.to_string())?;
            Ok(saved.lessons)
        } else {
            self.legacy.load()
        }
    }
    fn complete(&self, course: &Course, elapsed: u32) -> Result<Progress, String> {
        let Some(path) = &self.player else {
            return self.legacy.complete(course, elapsed);
        };
        if !course.saves_progress() {
            return self.load();
        }
        self.update(path, |p| {
            p.lessons
                .record(course, elapsed)
                .map_err(|e| e.to_string())?;
            Ok(p.lessons.clone())
        })
    }
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Story {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    pub passed: BTreeSet<String>,
}

impl Story {
    fn validate(&self) -> Result<(), String> {
        if self.last.iter().chain(&self.passed).any(|id| !valid(id)) {
            return Err("Invalid story progress".into());
        }
        Ok(())
    }

    fn attempt(&mut self, mission: &str, passed: bool) -> Result<(), String> {
        if !valid(mission) {
            return Err("Invalid mission selector".into());
        }
        self.last = Some(mission.into());
        if passed {
            self.passed.insert(mission.into());
        }
        Ok(())
    }

    pub fn read(dir: &Path) -> Result<Self, String> {
        let path = dir.join("story-v1.json");
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if file.metadata().map_err(|e| e.to_string())?.len() > 1024 * 1024 {
            return Err(format!("Oversized story progress in {}", path.display()));
        }
        let story: Self =
            serde_json::from_reader(file).map_err(|e| format!("{}: {e}", path.display()))?;
        if story.validate().is_err() {
            return Err(format!("Invalid story progress in {}", path.display()));
        }
        Ok(story)
    }

    #[cfg(test)]
    pub fn record(dir: &Path, mission: &str, passed: bool) -> Result<(), String> {
        Self::save_attempt(dir, mission, passed, true)
    }
    fn save_attempt(dir: &Path, mission: &str, passed: bool, legacy: bool) -> Result<(), String> {
        if !valid(mission) {
            return Err("Invalid mission selector".into());
        }
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("story.lock"))
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        let mut story = Self::read(dir)?;
        story.attempt(mission, passed)?;
        if !legacy {
            story.last = None;
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut tmp, &story).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(dir.join("story-v1.json"))
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn valid(id: &str) -> bool {
    matches!(id.split(':').count(), 2 | 3)
        && id.split(':').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub track: String,
    pub kart: Option<String>,
    pub character: Option<String>,
    pub speed: String,
    pub laps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ghost: Option<bool>,
    #[serde(default, skip_serializing_if = "crate::play::Gear::is_empty")]
    pub gear: crate::play::Gear,
}

impl From<&crate::Share> for Selection {
    fn from(share: &crate::Share) -> Self {
        Self {
            track: share.track.clone(),
            kart: share.profile.kart.clone(),
            character: share.profile.character.clone(),
            speed: share.speed.clone(),
            laps: share.laps.get(),
            ghost: None,
            gear: Default::default(),
        }
    }
}

const DEFAULT_RACE: &str = "default-selection.json";

impl Selection {
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        self.write(dir, "last-selection.json")
    }

    fn default_race(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join(DEFAULT_RACE);
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        serde_json::from_reader(file)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    fn write(&self, dir: &Path, name: &str) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(dir.join(name))?;
        Ok(())
    }
}

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Local Data directory.
    #[arg(long)]
    client: Option<PathBuf>,
    /// Read passes and resume history for this player without loading the garage.
    #[arg(long, conflicts_with = "no_profile")]
    profile: Option<PathBuf>,
    /// Read guest progress and resume history for this configuration and pack.
    #[arg(long)]
    no_profile: bool,
    /// Read only story history, without opening the lesson catalog.
    #[arg(long)]
    story_only: bool,
    /// Read the last remembered local race selection.
    #[arg(long, conflicts_with = "story_only", requires = "json")]
    last_race: bool,
    #[arg(long, hide = true, conflicts_with_all = ["story_only", "last_race"], requires = "json")]
    default_race: bool,
    /// Emit structured data for terminal clients.
    #[arg(long)]
    json: bool,
}

pub(super) fn show(config: Option<&Path>, args: Args) -> Result<(), String> {
    let resolved = crate::ResolvedConfig::load(&crate::active_config_path(config)?)?;
    let data =
        crate::config::required_client(args.client.as_deref().or(resolved.client.as_deref()))?;
    let profile = if args.no_profile {
        None
    } else {
        args.profile.as_deref().or(resolved.profile.as_deref())
    };
    let store = Store::new(&resolved.config_path, profile, &data)?;
    let dir = &store.legacy;
    if args.default_race {
        return crate::write_summary(io::stdout().lock(), &store.previous_defaults()?);
    }
    if args.last_race {
        let file = std::fs::File::open(store.replay_dir().join("last-selection.json"))
            .or_else(|_| std::fs::File::open(dir.join("last-selection.json")))
            .map_err(|e| format!("{} ({e})", crate::player_text("no_race")))?;
        let selection: Selection = serde_json::from_reader(file).map_err(|e| e.to_string())?;
        return crate::write_summary(io::stdout().lock(), &selection);
    }
    let story = store.story().map_err(|reason| {
        // Offer a read-only way back into the story. Never replace a
        // damaged save or disable recording silently.
        let retry = crate::play::call::cli(config, &["run", "--story", "play", "--records", "off"])
            .and_then(|mut cmd| {
                cmd.arg("--client").arg(&data);
                if args.no_profile {
                    cmd.arg("--no-profile");
                } else if let Some(path) = &args.profile {
                    cmd.arg("--profile").arg(path);
                }
                crate::play::call::render(&cmd)
            })
            .unwrap_or_else(|_| "openkart run --story play --records off".to_string());
        format!(
            "{reason}\n{}\n{retry}",
            crate::player_text("story_recovery")
        )
    })?;
    let report = serde_json::json!({"last":story.last,"passed":story.passed});
    if args.story_only && args.json {
        return crate::write_summary(io::stdout().lock(), &report);
    }
    let courses = if args.story_only {
        Vec::new()
    } else {
        crate::lesson::rows(&openkart_runtime::lessons::list(&data)?, &store)?
    };
    if args.json {
        return crate::write_summary(
            io::stdout().lock(),
            &serde_json::json!({"story":report,"courses":courses}),
        );
    }
    println!(
        "{}  {}",
        crate::player_text("last"),
        story.last.as_deref().unwrap_or("-")
    );
    println!("{}  {}", crate::player_text("missions"), story.passed.len());
    for id in &story.passed {
        println!("  {id}");
    }
    if !args.story_only {
        let passed = courses.iter().filter(|c| c.completed_ms.is_some()).count();
        let count = courses.iter().filter(|c| c.saved && c.supported).count();
        println!("{}  {passed}/{count}", crate::player_text("completed"));
        for row in courses {
            if let Some(ms) = row.completed_ms {
                println!("  {}  {}  {ms} ms", row.id, row.title);
            }
        }
    }
    Ok(())
}
#[test]
fn story_keeps_passes_when_replaying_and_preserves_bad_files() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    Story::record(d, "chapter1:1", true).unwrap();
    Story::record(d, "chapter1:2:0", false).unwrap();
    let loaded = Story::read(d).unwrap();
    assert_eq!(loaded.last.as_deref(), Some("chapter1:2:0"));
    assert!(loaded.passed.contains("chapter1:1"));
    assert_eq!(loaded.passed.len(), 1);
    let file = d.join("story-v1.json");
    fs::write(&file, b"broken").unwrap();
    assert!(Story::record(d, "chapter1:2", true).is_err());
    assert_eq!(fs::read(file).unwrap(), b"broken");
}

#[test]
fn stored_progress_is_scoped_by_pack_and_rider() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(d.join("aaa.pk"), b"one").unwrap();
    let config = d.join("config.yaml");
    let account = d.join("rider.json");
    let base = directory(&config, None, d).unwrap();
    assert_ne!(base, directory(&config, Some(&account), d).unwrap());
    fs::write(d.join("aaa.pk"), b"two").unwrap();
    assert_ne!(base, directory(&config, None, d).unwrap());
}

#[test]
fn saved_default_is_independent_of_last_race() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    assert!(Selection::default_race(dir).unwrap().is_none());
    let mut choice = Selection {
        track: "desert_I01".into(),
        kart: Some("practiceV1".into()),
        character: Some("dao".into()),
        speed: "auto".into(),
        laps: 3,
        ghost: None,
        gear: Default::default(),
    };
    choice.write(dir, DEFAULT_RACE).unwrap();
    choice.laps = 5;
    choice.save(dir).unwrap();
    assert_eq!(Selection::default_race(dir).unwrap().unwrap().laps, 3);
    choice.laps = 2;
    choice.write(dir, DEFAULT_RACE).unwrap();
    assert_eq!(Selection::default_race(dir).unwrap().unwrap().laps, 2);
    let last: Selection =
        serde_json::from_slice(&fs::read(dir.join("last-selection.json")).unwrap()).unwrap();
    assert_eq!(last.laps, 5);
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn profile_keeps_first_clear_grade_story_and_legacy_progress_across_moves() -> Result<(), String> {
    use openkart_runtime::lessons::{list, Id};
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("player.json");
    let other = root.path().join("other.json");
    let exams = PathBuf::from(std::env::var_os("OPENKART_TEST_P872_DATA").unwrap());
    let school = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    crate::Profile {
        nickname: Some("Lime".into()),
        ..Default::default()
    }
    .create(&profile)?;
    crate::Profile::default().create(&other)?;
    let mut store = Store::new(&profile, Some(&profile), &exams)?;
    store.legacy = root.path().join("legacy");
    Story::record(&store.legacy, "chapter2:4:1", true)?;
    let old = store.legacy.join("lessons-v1.json");
    fs::write(&old, r#"{"exams":{"1":1234},"school":{}}"#).unwrap();
    assert_eq!(store.story()?.last.as_deref(), Some("chapter2:4:1"));
    assert!(crate::Profile::load(&profile)?.progress.is_empty());
    let courses = list(&exams)?;
    let exam = courses.iter().find(|c| c.key == Id::Exam(0x45)).unwrap();
    let first = courses.iter().find(|c| c.key == Id::Exam(1)).unwrap();
    assert_eq!(store.complete(exam, 150000)?.license_grade(), Some(4));
    store.record("chapter2:5", false)?;
    fs::write(old, "bad").unwrap();
    assert_eq!(
        store.complete(exam, 120000)?.completion_ms(exam),
        Some(150000)
    );
    assert_eq!(store.load()?.completion_ms(first), Some(1234));
    let separate = Store::new(&other, Some(&other), &exams)?;
    assert_eq!(separate.story()?, Story::default());
    assert_eq!(separate.load()?.license_grade(), None);
    let modern = Store::new(&profile, Some(&profile), &school)?;
    assert_eq!(modern.story()?, Story::default());
    let steps = list(&school)?;
    let step = steps.iter().find(|c| c.key == Id::School(1)).unwrap();
    modern.complete(step, 900)?;
    let moved = root.path().join("moved.json");
    fs::rename(&profile, &moved).unwrap();
    let saved = crate::Profile::load(&moved)?;
    assert_eq!(saved.nickname.as_deref(), Some("Lime"));
    assert_eq!(saved.progress.len(), 2);
    assert_eq!(
        Store::new(&moved, Some(&moved), &school)?
            .load()?
            .completion_ms(step),
        Some(900)
    );
    let restored = Store::new(&moved, Some(&moved), &exams)?;
    assert_eq!(restored.load()?.license_grade(), Some(4));
    assert!(restored.story()?.last.is_none());
    let same_client = Store::new(&profile, Some(&moved), &exams)?;
    assert!(same_client.story()?.last.is_none());
    assert!(!fs::read_to_string(&moved).unwrap().contains("\"last\""));
    assert!(restored.story()?.passed.contains("chapter2:4:1"));
    Ok(())
}

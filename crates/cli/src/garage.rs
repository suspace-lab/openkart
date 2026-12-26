//! Garage races and activities use an explicit profile and disable best records.
use super::*;
use machine::GarageProfile;
use openkart_runtime::{
    garage::{Event, Launch, Menu},
    lessons, Records,
};

#[derive(Debug, Args)]
pub struct Options {
    /// Local Data directory containing aaa.pk.
    #[arg(long)]
    client: PathBuf,
    /// Create or update this player profile after a valid selection.
    #[arg(long)]
    profile: PathBuf,
    /// Resource region for the garage and races. Defaults to pack detection.
    #[arg(long, default_value = "auto")]
    region: Region,
    /// Override the saved rider when starting a race.
    #[arg(long)]
    character: Option<String>,
}

struct Session {
    options: Options,
    save: GarageProfile,
    first: Option<(RacePack, Catalog)>,
    rider: String,
}

fn progress_dir(profile: &Path, rider: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let mut path = profile.as_os_str().to_owned();
    path.push(".lessons");
    PathBuf::from(path).join(format!("{:x}", Sha256::digest(rider.as_bytes())))
}

impl Session {
    fn open(options: Options) -> Result<(Self, Menu), String> {
        let save = GarageProfile::open(&options.profile).map_err(|e| e.message)?;
        let (mut pack, catalog) = RacePack::discover(&options.client, options.region, &mut |_| {})?;
        let player = &save.player;
        let rider = if let Some(name) = options.character.as_ref().or(player.character.as_ref()) {
            catalog.resolve(AssetKind::Character, name)?
        } else if let Some(item) = &player.equipment.character_id {
            catalog.resolve_item(AssetKind::Character, item)?
        } else {
            catalog
                .entries(AssetKind::Character)
                .first()
                .ok_or("No riders")?
                .id
                .clone()
        };
        let kart = if let Some(row) = player.equipment.kart_item_id {
            catalog
                .resolve_item(AssetKind::Kart, &EquipmentItem::Id(row))
                .ok()
        } else {
            player
                .kart
                .as_ref()
                .and_then(|k| catalog.resolve(AssetKind::Kart, k).ok())
        };
        let mut menu = Menu::new(
            &mut pack,
            &catalog,
            kart.as_deref(),
            player.last_track.as_deref(),
        )?;
        menu.set_preview(rider.clone(), player.equipment.clone(), player.rider_color);
        menu.set_activities(
            options.client.clone(),
            pack.effective_region(),
            progress_dir(&options.profile, &rider),
        );
        Ok((
            Self {
                options,
                save,
                first: Some((pack, catalog)),
                rider,
            },
            menu,
        ))
    }

    fn prepare(&mut self, kart: &str, track: &str, event: Event) -> Result<Launch, String> {
        let story = match event {
            Event::Lesson(key) => {
                let lesson = lessons::Session::enter(
                    &self.options.client,
                    &progress_dir(&self.options.profile, &self.rider),
                    key,
                    kart,
                    &self.rider,
                )?;
                let pack = match self.first.take() {
                    Some((pack, _)) => pack,
                    None => {
                        RacePack::discover(&self.options.client, self.options.region, &mut |_| {})?
                            .0
                    }
                };
                let course = lesson.course();
                let race = Race::load_from_pack(
                    pack.with_records(Records::Disabled),
                    &course.track,
                    kart,
                    &self.rider,
                    RaceOptions::new(course.laps),
                    None,
                    None,
                    &mut |_| {},
                )?;
                return Ok(Launch {
                    race,
                    lesson: Some(Box::new(lesson)),
                });
            }
            Event::Story(id) => Some(id),
            Event::TimeAttack => None,
        };
        let mut config = ResolvedConfig::from_file(Path::new(""), None)?;
        config.region = self.options.region;
        let request = config.with_overrides(
            Some(&self.options.client),
            Some(track),
            Some(kart),
            Some(&self.rider),
            None,
        );
        let mut player = self.save.player.clone();
        let args = RunArgs {
            kart: story.is_none().then(|| kart.to_owned()),
            character: self.options.character.clone().filter(|_| story.is_none()),
            story,
            nickname: player.nickname.clone(),
            rider_color: player.rider_color,
            one_shot: true,
            ..Default::default()
        };
        let (race, share, _) = load_race(
            params::Prepared::Data(self.first.take()),
            &request,
            &config,
            &args,
            args.story.is_none().then(|| player.clone()),
            RaceMode::TimeAttack,
            Records::Disabled,
            &mut |_| {},
        )?;
        let launch = Launch { race, lesson: None };
        if args.story.is_some() {
            return Ok(launch);
        }
        player.kart = share.profile.kart;
        player.equipment.kart_item_id = share.profile.equipment.kart_item_id;
        if self.options.character.is_some() || player.equipment.character_id.is_none() {
            player.character = share.profile.character;
            player.equipment.character_id = None;
        }
        player.last_track = Some(share.track);
        self.save.commit(player).map_err(|e| e.message)?;
        Ok(launch)
    }
}

pub fn run(options: Options) -> Result<(), String> {
    let (mut session, menu) = Session::open(options)?;
    menu.run_events(|kart, track, event| session.prepare(kart, track, event))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a local CN pack"]
    fn garage_wiring_restores_rider_equipment_and_paint() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("player.json");
        let player = Profile {
            character: Some("bazzi".into()),
            rider_color: Some(2),
            equipment: openkart_runtime::RaceEquipmentSelection {
                color_id: Some(EquipmentItem::Id(1)),
                ..Default::default()
            },
            ..Default::default()
        };
        std::fs::write(&profile, player.bytes()).unwrap();
        let (_, menu) = Session::open(Options {
            client: std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap().into(),
            profile: profile.clone(),
            region: Region::Cn,
            character: None,
        })?;
        assert_eq!(
            menu.preview_selection(),
            Some(("bazzi", &player.equipment, Some(2)))
        );
        assert_eq!(Profile::load(&profile).unwrap(), player);
        Ok(())
    }

    #[test]
    fn garage_progress_is_scoped_to_profile_and_canonical_rider() {
        let first = progress_dir(Path::new("a.json"), "dao");
        assert_ne!(first, progress_dir(Path::new("a.json"), "bazzi"));
        assert_ne!(first, progress_dir(Path::new("b.json"), "dao"));
        assert_eq!(first.parent(), Some(Path::new("a.json.lessons")));
    }

    #[test]
    #[ignore = "requires local CN exam and school packs"]
    fn garage_lesson_retry_and_rider_isolation() -> Result<(), String> {
        let tmp = tempfile::tempdir().unwrap();
        for (version, key, kart) in [
            (872, lessons::Id::Exam(3), "practiceR4"),
            (3563, lessons::Id::School(19), "monster10"),
        ] {
            let options = |character: &str| Options {
                client: std::env::var_os(format!("OPENKART_TEST_P{version}_DATA"))
                    .unwrap()
                    .into(),
                profile: tmp.path().join("player.json"),
                region: Region::Cn,
                character: Some(character.into()),
            };
            let (mut session, _) = Session::open(options("dao"))?;
            let launch = session.prepare(kart, "", Event::Lesson(key))?;
            let mut lesson = launch.lesson.unwrap();
            assert_eq!(launch.race.selection().0[0], lesson.course().track);
            let initial = lesson.inventory();
            for _ in 0..2000 {
                if let Some(verdict) = lesson.advance(Default::default(), true, false)?.verdict {
                    assert!(!verdict.passed);
                    break;
                }
            }
            assert!(lesson.verdict().is_some());
            assert!(lesson.progress().completion_ms(lesson.course()).is_none());
            lesson.retry()?;
            assert!(lesson.verdict().is_none());
            assert_eq!(lesson.inventory(), initial);
            assert!(!session.options.profile.exists());
            assert!(lesson
                .advance(Default::default(), false, false)?
                .verdict
                .is_none());
            let dir = progress_dir(&session.options.profile, &session.rider);
            std::fs::create_dir_all(&dir).unwrap();
            let record = match key {
                lessons::Id::Exam(_) => r#"{"exams":{"3":18000},"school":{}}"#,
                lessons::Id::School(_) => r#"{"exams":{},"school":{"19":4100}}"#,
            };
            std::fs::write(dir.join("lessons-v1.json"), record).unwrap();
            let (other, _) = Session::open(options("bazzi"))?;
            let read = |player: &Session| {
                lessons::Progress::read(&progress_dir(&player.options.profile, &player.rider))
                    .unwrap()
                    .completion_ms(lesson.course())
            };
            assert_eq!(read(&other), None);
            let (restored, _) = Session::open(options("dao"))?;
            assert!(read(&restored).is_some());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires local CN story pack"]
    fn garage_story_keeps_time_attack_selection() -> Result<(), String> {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("player.json");
        let player = Profile {
            character: Some("dao".into()),
            kart: Some("monster10".into()),
            last_track: Some("village_R01".into()),
            ..Default::default()
        };
        std::fs::write(&profile, player.bytes()).unwrap();
        let (mut session, menu) = Session::open(Options {
            client: std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap().into(),
            profile: profile.clone(),
            region: Region::Cn,
            character: None,
        })?;
        let (kart, track) = menu.selection();
        let launch = session.prepare(kart, track, Event::Story("chapter_tomb:1:0".into()))?;
        assert!(launch.lesson.is_none());
        let summary = launch.race.run_headless(600)?;
        assert!(summary.story.is_some());
        assert!(!summary.new_record);
        assert_eq!(Profile::load(&profile).unwrap(), player);
        Ok(())
    }

    #[test]
    fn garage_profile_rejects_concurrent_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("profile.json");
        let mut save = GarageProfile::open(&path).unwrap();
        assert!(!path.exists());
        save.commit(Profile::default()).unwrap();
        let other = Profile {
            nickname: Some("Other".into()),
            ..Default::default()
        };
        std::fs::write(&path, other.bytes()).unwrap();
        assert!(save.commit(Profile::default()).is_err());
        assert_eq!(Profile::load(&path).unwrap(), other);
    }

    #[test]
    #[ignore = "requires local OPENKART_TEST_P*_DATA packs"]
    fn garage_pack_round_trip() {
        let mut tested = 0;
        let mut failures = vec![];
        for version in [219, 872, 1141, 1243, 1616, 2626, 3563] {
            let Some(client) = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")) else {
                continue;
            };
            tested += 1;
            let tmp = tempfile::tempdir().unwrap();
            let options = || Options {
                client: PathBuf::from(&client),
                profile: tmp.path().join("player.json"),
                region: Region::Cn,
                character: None,
            };
            let check = || -> Result<(), String> {
                let (mut session, mut menu) = Session::open(options())?;
                menu.browse(1);
                assert_eq!(menu.confirm(), None);
                menu.browse(1);
                assert_eq!(
                    menu.confirm(),
                    Some(openkart_runtime::garage::Action::Start)
                );
                let (kart, track) = menu.selection();
                let (kart, track) = (kart.to_owned(), track.to_owned());
                assert!(!options().profile.exists());
                eprintln!("Testing P{version} {kart} {track}");
                let race = session.prepare(&kart, &track, Event::TimeAttack)?.race;
                assert_eq!(&race.selection().0[..2], [track.as_str(), kart.as_str()]);
                let summary = race.run_headless(600)?;
                assert!(summary.elapsed_ms > 0);
                assert_eq!(summary.track, track);
                assert_eq!(summary.kart, kart);
                assert!(!summary.new_record);
                menu.returned(&summary);
                assert_eq!(menu.confirm(), None);
                drop(session);
                let (_, restored) = Session::open(options())?;
                assert_eq!(restored.selection(), (kart.as_str(), track.as_str()));
                Ok(())
            };
            match check() {
                Ok(()) => eprintln!("P{version} passed"),
                Err(e) => {
                    eprintln!("P{version} failed: {e}");
                    failures.push(version);
                }
            }
        }
        assert!(
            tested > 0 && failures.is_empty(),
            "failed packs {failures:?}"
        );
    }
}

//! Local time attack with an explicit profile and no implicit record writes.
use super::*;
use machine::GarageProfile;
use openkart_runtime::{garage::Menu, Records};

#[derive(Debug, Args)]
pub struct Options {
    /// Local Data directory containing aaa.pk.
    #[arg(long)]
    client: PathBuf,
    /// Create or update this player profile after a valid selection.
    #[arg(long)]
    profile: PathBuf,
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
        let menu = Menu::new(
            &mut pack,
            &catalog,
            kart.as_deref(),
            player.last_track.as_deref(),
        )?;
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

    fn prepare(&mut self, kart: &str, track: &str) -> Result<Race, String> {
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
            kart: Some(kart.to_owned()),
            character: self.options.character.clone(),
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
            Some(player.clone()),
            RaceMode::TimeAttack,
            Records::Disabled,
            &mut |_| {},
        )?;
        player.kart = share.profile.kart;
        player.equipment.kart_item_id = share.profile.equipment.kart_item_id;
        if self.options.character.is_some() || player.equipment.character_id.is_none() {
            player.character = share.profile.character;
            player.equipment.character_id = None;
        }
        player.last_track = Some(share.track);
        self.save.commit(player).map_err(|e| e.message)?;
        Ok(race)
    }
}

pub fn run(options: Options) -> Result<(), String> {
    let (mut session, menu) = Session::open(options)?;
    menu.run(|kart, track| session.prepare(kart, track))
}

#[cfg(test)]
mod tests {
    use super::*;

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
                let race = session.prepare(&kart, &track)?;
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

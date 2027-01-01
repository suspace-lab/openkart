//! Adapt a direct invitation to the same race loader and desktop controls.
use super::RunArgs;
use openkart_direct::room::{self, NativeClient};
use openkart_runtime::{
    session::{
        feed::{FieldUpdate, RaceFeed},
        Action,
    },
    Race,
};

// Resolve local selectors against the pack before submitting a seat. The
// server never needs the profile path, player history or local race rules.
fn profile_choice(args: &RunArgs, config: &crate::ResolvedConfig) -> Result<room::Choice, String> {
    use crate::{AssetKind, EquipmentItem, KartChoice, Profile, RacePack};
    if args.content.is_some() || args.no_profile {
        return Ok(room::Choice::default());
    }
    let Some(path) = args.profile.as_deref().or(config.profile.as_deref()) else {
        return Ok(room::Choice::default());
    };
    let player = Profile::load(path)?;
    if player.stock_exceed && player.equipment.exceed.is_some() {
        return Err("profile: stockExceed conflicts with equipment.exceed".into());
    }
    let data = crate::config::required_client(args.client.as_deref().or(config.client.as_deref()))?;
    let (mut pack, catalog) = RacePack::discover(&data, room::REGION, &mut |_| {})?;
    let choice = KartChoice::inherited(config, Some(&player));
    let kart = match choice.row() {
        Some(id) => catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?,
        None => catalog.resolve(
            AssetKind::Kart,
            player
                .kart
                .as_deref()
                .or(config.kart.as_deref())
                .unwrap_or(room::KART),
        )?,
    };
    if let Some(model) = player.kart.as_deref() {
        if choice.row().is_some() && catalog.resolve(AssetKind::Kart, model)? != kart {
            return Err("profile kart and equipment.kartItemId disagree".into());
        }
    }
    let player = crate::machine::cars::race_player(&player, Some(path), &catalog, &kart, false)?;
    let mut equipment = crate::race_loadout(config, args, &kart, &player, Default::default())?;
    if equipment.uses_explicit_build() && equipment.kart_item_id.is_none() {
        equipment.kart_item_id = Some(crate::kart_row(&mut pack, &kart)?);
    }
    let character = match crate::selection::character_item(args, &player, false, &mut equipment) {
        Some(item) => catalog.resolve_item(AssetKind::Character, item)?,
        None => catalog.resolve(
            AssetKind::Character,
            player
                .character
                .as_deref()
                .or(config.character.as_deref())
                .unwrap_or(room::CHARACTER),
        )?,
    };
    // The resolved model is now authoritative on both the display and grid.
    equipment.character_id = None;
    Ok(room::Choice {
        kart: Some(kart),
        character: Some(character),
        rider_color: player.rider_color,
        equipment,
    })
}

pub(super) fn configure(
    args: &mut RunArgs,
    resolved: &crate::ResolvedConfig,
) -> Result<(room::Rules, room::Rules, Option<room::Source>), String> {
    let mut rules = room::Rules::load(args.rules.as_deref())?;
    rules.select_drivers(
        args.connect.as_deref().ok_or("missing address")?,
        args.invite.as_deref().ok_or("missing invitation")?,
        args.pin.as_deref().ok_or("missing server fingerprint")?,
        || profile_choice(args, resolved),
    )?;
    let rules = match (&args.kart, &args.character) {
        (Some(k), Some(c)) => rules.with_defaults(k, c),
        _ => rules,
    };
    let focus = rules.display_rider(args.invite.as_deref().ok_or("missing invitation")?)?;
    // Reject invalid rosters before requesting a seat hold. A valid returning
    // driver still needs protection during pack discovery and scene loading.
    room::prepare_reconnect(
        args.connect.as_deref().ok_or("missing address")?,
        args.invite.as_deref().ok_or("missing invitation")?,
        args.pin.as_deref().ok_or("missing server fingerprint")?,
    )?;
    let source = if let Some(root) = &args.content {
        let (kart, character) = if let (Some(k), Some(c)) = (&args.kart, &args.character) {
            (k.clone(), c.clone())
        } else {
            let data = openkart_content::Collection::open(root).map_err(|e| e.to_string())?;
            let [_, k, c] = data
                .catalog()
                .select(args.track.as_deref(), None, None)
                .map_err(|e| e.to_string())?
                .ids;
            (k.into(), c.into())
        };
        let source = room::Source::Content {
            root: root.clone(),
            kart,
            character,
        };
        let (kart, character) = focus.selectors(&source);
        args.kart = Some(kart.into());
        args.character = Some(character.into());
        Some(source)
    } else {
        args.region = Some(room::REGION);
        args.kart = Some(focus.kart().into());
        args.character = Some(focus.character().into());
        args.laps = Some(room::LAPS);
        None
    };
    args.rider_color = focus.rider_color();
    args.mode = Some(rules.mode().as_str().into());
    args.speed = Some("standard".into());
    args.ghost = Some("off".into());
    args.records = Some(super::RecordMode::Off);
    args.no_loadout_defaults = true;
    args.no_profile = true;
    Ok((rules, focus, source))
}

struct Connection {
    client: NativeClient,
    actions: std::path::PathBuf,
}

// Append to the full invite name so even an invitation named exactly like a
// cursor cannot be replaced. The pin has already been verified by the client.
fn action_file(invite: &std::path::Path, pin: &str, seat: u8) -> std::path::PathBuf {
    invite.with_added_extension(format!("openkart-{pin}-{seat}.actions"))
}

pub(super) fn attach(
    race: &mut Race,
    args: &RunArgs,
    source: room::Source,
    track: &str,
    rules: room::Rules,
) -> Result<(), String> {
    let invite = args.invite.as_deref().ok_or("missing invitation")?;
    let pin = args.pin.as_deref().ok_or("missing server fingerprint")?;
    let client = NativeClient::with_source(
        args.connect.as_deref().ok_or("missing address")?,
        track,
        source.clone(),
        invite,
        pin,
        rules.clone(),
    )?;
    let slot = client.seat().checked_sub(1).map(usize::from);
    // The summary describes the focused car, including for a spectator.
    // Use the frozen invitation label just like the in-race roster.
    let focus = slot.unwrap_or(0);
    let name = client.nicknames().get(focus).map_or("", String::as_str);
    race.set_nickname(&openkart_runtime::room_nickname(focus, name)?)?;
    // The verified server fingerprint and the original seat (zero for a
    // spectator) stay stable when the invitation token rotates.
    let actions = action_file(invite, pin, client.seat());
    race.follow_field_with_peers(
        client.count().into(),
        slot,
        Connection { client, actions },
        rules.other_drivers(&source, track, focus, true),
    )
}

impl RaceFeed for Connection {
    fn driver_action_file(&self) -> Option<&std::path::Path> {
        Some(&self.actions)
    }

    fn lobby_ready(&self) -> Option<(u8, u8)> {
        self.client.lobby_ready()
    }
    fn lobby_remaining(&self) -> Option<std::time::Duration> {
        self.client.lobby_remaining()
    }

    fn nicknames(&self) -> &[String] {
        self.client.nicknames()
    }

    fn bind_grid(&mut self, grid: &openkart_runtime::authority::GridBinding) -> Result<(), String> {
        self.client.bind_grid(grid)
    }
    fn manifest(&self) -> Option<&openkart_runtime::authority::Manifest> {
        self.client.manifest()
    }
    fn item_teams(&self) -> bool {
        self.client.item_teams()
    }
    fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        self.client.item_boxes()
    }
    fn reconnecting(&self) -> bool {
        self.client.reconnecting()
    }
    fn start(&mut self) -> Result<(), String> {
        self.client.start()
    }
    fn drive(&mut self, action: Action) -> Result<(), String> {
        self.client.drive(action.mask())
    }
    fn reset(&mut self) -> Result<(), String> {
        self.client.reset()
    }
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
        let Some(frame) = self.client.poll()? else {
            return Ok(None);
        };
        let receipt = if let Some(result) = frame.receipt {
            let manifest = self.client.manifest().ok_or("Missing race manifest")?;
            let ranks = result.validated_ranks(&manifest.roster)?;
            if ranks.len() != frame.frames.len() {
                return Err("Receipt does not match the field size".into());
            }
            Some(ranks)
        } else {
            None
        };
        Ok(Some(FieldUpdate {
            step: frame.step,
            status: frame.status,
            frames: frame.frames,
            receipt,
        }))
    }
}

#[test]
fn action_file_never_reuses_the_rotated_invitation() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let pin = "b".repeat(64);
    let invite = dir.path().join(format!(".openkart-{pin}-1.actions"));
    std::fs::write(&invite, b"rotated invitation")?;
    let path = action_file(&invite, &pin, 1);
    assert_ne!(path, invite);
    assert_ne!(path, action_file(&invite, &pin, 0));
    assert_ne!(path, action_file(&invite, &"c".repeat(64), 1));
    std::fs::write(&path, b"cursor")?;
    assert_eq!(std::fs::read(&invite)?, b"rotated invitation");
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn lan_uses_active_profile_without_a_remembered_race() -> Result<(), String> {
    use crate::{EquipmentItem, ResolvedConfig};
    let root = tempfile::tempdir().unwrap();
    let mut config = ResolvedConfig::from_file(&root.path().join("player.yaml"), None)?;
    let path = root.path().join("active.json");
    std::fs::write(&path, r#"{"format":"openkart.profile/1","nickname":"private","kart":"waveX","character":"brodi","riderColor":1,"equipment":{"petId":178,"balloonId":1,"goggleId":251}}"#).unwrap();
    config.profile = Some(path);
    let mut args = RunArgs {
        client: Some(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap().into()),
        ..Default::default()
    };
    let driver = profile_choice(&args, &config)?;
    assert_eq!(driver.kart.as_deref(), Some("waveX"));
    assert_eq!(driver.character.as_deref(), Some("brodi"));
    assert_eq!(driver.rider_color, Some(1));
    assert_eq!(driver.equipment.pet_id, Some(EquipmentItem::Id(178)));
    assert_eq!(driver.equipment.goggle_id, Some(EquipmentItem::Id(251)));
    assert_eq!(driver.equipment.balloon_id, Some(EquipmentItem::Id(1)));
    assert!(!serde_json::to_string(&driver).unwrap().contains("private"));
    let other = root.path().join("other.json");
    std::fs::write(
        &other,
        r#"{"format":"openkart.profile/1","equipment":{"kartItemId":1170,"characterId":1}}"#,
    )
    .unwrap();
    args.profile = Some(other);
    let second = profile_choice(&args, &config)?;
    assert_eq!(second.kart.as_deref(), Some("dragonSaberX"));
    assert!(second.character.is_some());
    assert_eq!(second.equipment.kart_item_id, Some(1170));
    assert!(second.equipment.pet_id.is_none());
    Ok(())
}

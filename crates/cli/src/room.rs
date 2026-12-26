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

pub(super) fn configure(
    args: &mut RunArgs,
) -> Result<(room::Rules, room::Rules, Option<room::Source>), String> {
    let rules = room::Rules::load(args.rules.as_deref())?;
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
    args.mode = Some(rules.mode().as_str().into());
    args.speed = Some("standard".into());
    args.ghost = Some("off".into());
    args.records = Some(super::RecordMode::Off);
    args.no_loadout_defaults = true;
    args.no_profile = true;
    Ok((rules, focus, source))
}

struct Connection(NativeClient);

pub(super) fn attach(
    race: &mut Race,
    args: &RunArgs,
    source: room::Source,
    track: &str,
    rules: room::Rules,
) -> Result<(), String> {
    let client = NativeClient::with_source(
        args.connect.as_deref().ok_or("missing address")?,
        track,
        source.clone(),
        args.invite.as_deref().ok_or("missing invitation")?,
        args.pin.as_deref().ok_or("missing server fingerprint")?,
        rules.clone(),
    )?;
    let slot = client.seat().checked_sub(1).map(usize::from);
    // The summary describes the focused car, including for a spectator.
    // Use the frozen invitation label just like the in-race roster.
    let focus = slot.unwrap_or(0);
    let name = client.nicknames().get(focus).map_or("", String::as_str);
    race.set_nickname(&openkart_runtime::room_nickname(focus, name)?)?;
    race.follow_field_with_peers(
        client.count().into(),
        slot,
        Connection(client),
        rules.other_drivers(&source, track, focus, true),
    )
}

impl RaceFeed for Connection {
    fn lobby_ready(&self) -> Option<(u8, u8)> {
        self.0.lobby_ready()
    }
    fn lobby_remaining(&self) -> Option<std::time::Duration> {
        self.0.lobby_remaining()
    }

    fn nicknames(&self) -> &[String] {
        self.0.nicknames()
    }

    fn bind_grid(&mut self, grid: &openkart_runtime::authority::GridBinding) -> Result<(), String> {
        self.0.bind_grid(grid)
    }
    fn manifest(&self) -> Option<&openkart_runtime::authority::Manifest> {
        self.0.manifest()
    }
    fn item_teams(&self) -> bool {
        self.0.item_teams()
    }
    fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        self.0.item_boxes()
    }
    fn reconnecting(&self) -> bool {
        self.0.reconnecting()
    }
    fn start(&mut self) -> Result<(), String> {
        self.0.start()
    }
    fn drive(&mut self, action: Action) -> Result<(), String> {
        self.0.drive(action.mask())
    }
    fn reset(&mut self) -> Result<(), String> {
        self.0.reset()
    }
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
        let Some(frame) = self.0.poll()? else {
            return Ok(None);
        };
        let receipt = if let Some(result) = frame.receipt {
            let mut ranks = vec![None; frame.frames.len()];
            let mut seen = vec![false; ranks.len()];
            for event in result.ranked {
                let i = usize::from(event.slot);
                if i >= ranks.len() || seen[i] {
                    return Err("Invalid finisher slot".into());
                }
                seen[i] = true;
                ranks[i] = Some(event.rank);
            }
            for seat in result.dnf {
                let i = usize::try_from(seat)
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Invalid DNF seat")?;
                if i >= ranks.len() || seen[i] {
                    return Err("Invalid DNF slot".into());
                }
                seen[i] = true;
            }
            if seen.contains(&false) {
                return Err("Incomplete race receipt".into());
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

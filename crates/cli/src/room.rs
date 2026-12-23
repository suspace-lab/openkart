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
use std::path::Path;

pub(super) fn configure(args: &mut RunArgs) -> Result<(room::Rules, room::Rules), String> {
    room::prepare_reconnect(
        args.connect.as_deref().ok_or("missing address")?,
        args.invite.as_deref().ok_or("missing invitation")?,
        args.pin.as_deref().ok_or("missing server fingerprint")?,
    )?;
    let rules = room::Rules::load(args.rules.as_deref())?;
    let focus = rules.display_rider(args.invite.as_deref().ok_or("missing invitation")?)?;
    args.region = Some(room::REGION);
    args.kart = Some(focus.kart().into());
    args.character = Some(focus.character().into());
    args.laps = Some(room::LAPS);
    args.mode = Some("time-attack".into());
    args.speed = Some("standard".into());
    args.ghost = Some("off".into());
    args.records = Some(super::RecordMode::Off);
    args.no_loadout_defaults = true;
    args.no_profile = true;
    Ok((rules, focus))
}

struct Connection(NativeClient);

pub(super) fn attach_content(
    race: &mut Race,
    root: &Path,
    addr: &str,
    file: &Path,
    pin: &str,
) -> Result<(), String> {
    let client = NativeClient::with_content(addr, root, race, file, pin)?;
    let slot = client.seat().checked_sub(1).map(usize::from);
    race.follow_field(client.count().into(), slot, Connection(client))
}

pub(super) fn attach(
    race: &mut Race,
    args: &RunArgs,
    data: &Path,
    track: &str,
    rules: room::Rules,
) -> Result<(), String> {
    let client = NativeClient::with_rules(
        args.connect.as_deref().ok_or("missing address")?,
        track,
        data,
        args.invite.as_deref().ok_or("missing invitation")?,
        args.pin.as_deref().ok_or("missing server fingerprint")?,
        rules.clone(),
    )?;
    let slot = client.seat().checked_sub(1).map(usize::from);
    race.follow_field_with_peers(
        client.count().into(),
        slot,
        Connection(client),
        rules.other_drivers(data, track, slot.unwrap_or(0)),
    )
}

impl RaceFeed for Connection {
    fn manifest(&self) -> Option<&openkart_runtime::authority::Manifest> {
        self.0.manifest()
    }
    fn item_teams(&self) -> bool {
        self.0.item_teams()
    }
    fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        self.0.item_boxes()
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

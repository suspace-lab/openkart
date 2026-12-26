//! Isolated LAN rooms. Invite files are bearer secrets.
mod display;
mod native;
pub use native::{NativeClient, NativeFrame};
mod record;
mod seat_profiles;
use super::*;
use display::Display;
use openkart_race_host::{
    authority::{Limits, Phase},
    EquipmentItem, GridPack, PreparedRace, RaceEquipmentSelection, RaceMode, RaceOptions, Region,
};
use prediction::{Correction, Prediction};
use std::{
    collections::VecDeque,
    io::Write,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};
use transport::{Hello, Link, Outcome, Ticket, Token};

/// The transport coalesces datagrams. Every datagram must stand alone and
/// carry recent edges even when the previous datagram was never delivered.
#[derive(Default)]
struct InputSender {
    rows: VecDeque<(u32, u64, Controls)>,
}

impl InputSender {
    fn push(&mut self, step: u32, controls: Controls) {
        self.rows.push_back((step, u64::from(step) + 1, controls));
        if self.rows.len() > REDUNDANCY {
            self.rows.pop_front();
        }
    }

    fn packet(&self, race: RaceId, participant: u64) -> Result<Vec<u8>, String> {
        encode(
            race,
            &Inputs {
                participant,
                rows: self.rows.iter().cloned().collect(),
            },
        )
    }
}

// Direct rooms admit one agreed build and course configuration.
pub const KART: &str = "dragonSaberX";
pub const CHARACTER: &str = "bazzi";
pub const LAPS: u32 = 1;
pub const REGION: Region = Region::Cn;
const POLICY: Policy = Policy {
    ahead: 20,
    hold_steps: 3,
};
const TICK: Duration = Duration::from_millis(openkart_race_host::TICK_MS as u64);
const LIMITS: Limits = Limits {
    loading_steps: 7500,
    first_finish_steps: Some(12_000),
    grace_steps: 250,
    finish_steps: 600,
};
#[derive(Serialize, Deserialize)]
struct Invite {
    race: u64,
    count: u8,
    seat: u8,
    cert: Vec<u8>,
    token: Token,
    /// Host-resolved labels in starting grid order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    nicknames: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reconnect: bool,
}
/// Notify the host before a desktop loader opens the course, other vehicles
/// and renderer. The worker also requests protection before headless setup.
/// Requests are idempotent and never substitute for full admission.
pub fn prepare_reconnect(addr: &str, file: &Path, pin: &str) -> Result<(), String> {
    let invite = Invite::load(file)?;
    if transport::fingerprint(&invite.cert) != pin {
        return Err("certificate pin mismatch".into());
    }
    invite.prepare(addr.parse().map_err(|_| "invalid address")?, pin);
    Ok(())
}

impl Invite {
    fn load(path: &Path) -> Result<Self, String> {
        let mut invite: Self =
            serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if !invite.nicknames.is_empty() && invite.nicknames.len() != usize::from(invite.count) {
            return Err("Invalid invitation nickname count".into());
        }
        for (slot, name) in invite.nicknames.iter_mut().enumerate() {
            *name = openkart_race_host::room_nickname(slot, name)?;
        }
        Ok(invite)
    }

    fn prepare(&self, addr: std::net::SocketAddr, pin: &str) {
        if !self.reconnect || self.seat == 0 || self.seat > self.count {
            return;
        }
        // Best effort. A lost-ack retry can only use the ordinary hello.
        // Leave that path available even when preparation fails.
        if let Ok(rt) = runtime() {
            let request = transport::Preparing {
                reloading: self.seat,
                token: self.token,
            };
            let response = rt.block_on(async {
                tokio::time::timeout(
                    Duration::from_millis(1200),
                    transport::preparing(addr, &self.cert, pin, RaceId(self.race), request),
                )
                .await
            });
            if let Ok(Ok(available)) = response {
                if available {
                    eprintln!("Reconnect preparation acknowledged");
                } else {
                    eprintln!("Reconnect preparation window expired. Trying normal admission.");
                }
            }
        }
    }
    fn save(&self, path: &Path) -> Outcome<()> {
        let tmp = path.with_extension(format!(
            "{}.tmp",
            transport::fingerprint(&transport::random()?)
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    // Local display defaults. Never open paths supplied through rules or replay.
    #[serde(skip)]
    profile_names: Vec<Option<String>>,
    /// Optional host-defined awards by finish rank. No implied server economy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    awards: Vec<Award>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rider: Option<Rider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    riders: Option<Vec<Rider>>,
    contact: bool,
    teams: Option<Vec<u8>>,
    items: Option<ItemRules>,
}
/// Room selectors refer only to pack entries, never local profiles or tuning.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rider {
    #[serde(skip_serializing_if = "Option::is_none")]
    nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    guild: Option<String>,
    kart: Option<String>,
    character: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    goggle_id: Option<u16>,
    head_band_id: Option<u16>,
    balloon_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pet_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flying_pet_id: Option<u16>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Award {
    rp: Option<u32>,
    lucci: Option<u32>,
}

impl Finish {
    pub(crate) fn validate_details(&self, count: usize) -> Result<(), String> {
        if (!self.details_by_seat.is_empty() && self.details_by_seat.len() != count)
            || (self.perfect == Some(true) && self.winning_team.is_none())
        {
            return Err("Invalid room result details".into());
        }
        for d in &self.details_by_seat {
            if let Some(guild) = &d.guild {
                openkart_race_host::rider_nickname(guild)?;
            }
        }
        Ok(())
    }
}

impl Rules {
    fn finish(&self, results: &openkart_race_host::authority::Results) -> Finish {
        let mut result = Finish::from(results);
        result.details_by_seat =
            self.result_details(results.manifest.roster.entries().len(), &result.ranked);
        result
    }

    fn result_details(
        &self,
        count: usize,
        ranked: &[Event],
    ) -> Vec<openkart_race_host::ResultDetail> {
        let mut details: Vec<_> = (0..count)
            .map(|seat| openkart_race_host::ResultDetail {
                guild: self
                    .rider_at(seat)
                    .and_then(|r| r.guild.as_deref())
                    .map(str::trim)
                    .filter(|g| !g.is_empty())
                    .map(str::to_owned),
                ..Default::default()
            })
            .collect();
        for event in ranked {
            if let Some(award) = event
                .rank
                .checked_sub(1)
                .and_then(|i| self.awards.get(i as usize))
            {
                let detail = &mut details[event.slot as usize];
                detail.rp = award.rp;
                detail.lucci = award.lucci;
            }
        }
        if details.iter().all(|d| d == &Default::default()) {
            details.clear();
        }
        details
    }
    pub fn mode(&self) -> RaceMode {
        RaceMode::grid(self.items.is_some(), self.teams.is_some())
    }

    fn options(&self) -> RaceOptions {
        RaceOptions {
            mode: self.mode(),
            ..RaceOptions::new(LAPS)
        }
    }

    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        match path {
            Some(path) => read_rules(path).map_err(|e| format!("{}: {e}", path.display())),
            None => Ok(Self::default()),
        }
    }

    /// Explicit defaults fill omitted entries. Individual room rows always win.
    pub fn with_defaults(mut self, kart: &str, character: &str) -> Self {
        let fill = |r: &mut Rider| {
            r.kart.get_or_insert_with(|| kart.into());
            r.character.get_or_insert_with(|| character.into());
        };
        if let Some(rows) = &mut self.riders {
            rows.iter_mut().for_each(fill);
        } else {
            fill(self.rider.get_or_insert_with(Default::default));
        }
        self
    }

    fn validate_grid(&self, count: u8) -> Result<(), String> {
        if !(2..=8).contains(&count) {
            return Err("Expected 2–8 driving seats".into());
        }
        if self.awards.len() > usize::from(count) {
            return Err("More awards than room seats".into());
        }
        for seat in 0..usize::from(count) {
            if let Some(guild) = self.rider_at(seat).and_then(|r| r.guild.as_deref()) {
                openkart_race_host::rider_nickname(guild)?;
            }
        }
        if self.profile_names.len() > usize::from(count) {
            return Err("Seat profile outside the room grid".into());
        }
        if self
            .riders
            .as_ref()
            .is_some_and(|r| self.rider.is_some() || r.len() != usize::from(count))
        {
            return Err("Expected one shared rider or one rider per grid slot".into());
        }
        Ok(())
    }
    // The invitation already fixes the seat count. Check the same starting
    // order and team assignments before loading any driver or reserving a seat.
    fn roster(&self, count: u8, race: RaceId) -> Result<Roster, String> {
        self.validate_grid(count)?;
        let entries = (0..count)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(slot as u64 + 1),
                vehicle: VehicleId(slot as u64 + 21),
            })
            .collect();
        let mut roster = Roster::new(race, entries)?;
        if let Some(ids) = &self.teams {
            roster = roster.with_teams(ids.clone())?;
        }
        Ok(roster)
    }

    fn at(&self, slot: usize) -> Self {
        Self {
            rider: self.rider_at(slot).cloned(),
            ..Self::default()
        }
    }

    fn rider_at(&self, slot: usize) -> Option<&Rider> {
        self.riders
            .as_ref()
            .and_then(|rows| rows.get(slot))
            .or(self.rider.as_ref())
    }

    fn nicknames(&self, count: u8) -> Result<Vec<String>, String> {
        self.validate_grid(count)?;
        (0..usize::from(count))
            .map(|slot| {
                let name = self
                    .rider_at(slot)
                    .and_then(|r| r.nickname.as_deref())
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| self.profile_names.get(slot)?.as_deref());
                openkart_race_host::room_nickname(slot, name.unwrap_or_default())
            })
            .collect()
    }

    pub fn display_rider(&self, path: &Path) -> Result<Self, String> {
        let invite = Invite::load(path)?;
        self.roster(invite.count, RaceId(invite.race))?;
        if invite.seat > invite.count {
            return Err("Invalid invitation seat".into());
        }
        Ok(self.at(usize::from(invite.seat.saturating_sub(1))))
    }

    pub fn selectors<'a>(&'a self, source: &'a Source) -> (&'a str, &'a str) {
        let (kart, character) = match source {
            Source::Legacy(_) => (KART, CHARACTER),
            Source::Content {
                kart, character, ..
            } => (kart.as_str(), character.as_str()),
        };
        (
            self.rider
                .as_ref()
                .and_then(|r| r.kart.as_deref())
                .unwrap_or(kart),
            self.rider
                .as_ref()
                .and_then(|r| r.character.as_deref())
                .unwrap_or(character),
        )
    }
    pub fn other_drivers(
        &self,
        source: &Source,
        track: &str,
        focus: usize,
        display: bool,
    ) -> impl Iterator<Item = Result<PreparedRace, String>> {
        self.drivers(source, track, Some(focus), display)
    }

    // The presence of per-seat rows decides the selection mode, never
    // equality of their values. A display already owns its focus vehicle.
    fn selection_slots(&self, focus: Option<usize>) -> impl Iterator<Item = usize> + Clone {
        let count = match &self.riders {
            Some(rows) => rows.len(),
            None if focus.is_some() => 0,
            None => 1,
        };
        (0..count).filter(move |slot| Some(*slot) != focus)
    }

    // Both the desktop and the independent admission pass consume the same
    // bounded reader. Never carry a reader or an admitted grid across passes.
    fn drivers(&self, source: &Source, track: &str, omit: Option<usize>, display: bool) -> Drivers {
        let slots = self.selection_slots(omit);
        let remaining = slots.clone().count();
        let (send, recv) = std::sync::mpsc::sync_channel(0);
        let mut reader = Drivers {
            recv: Some(recv),
            worker: None,
            remaining,
            error: None,
        };
        if remaining == 0 {
            return reader;
        }
        let (rules, source, track) = (self.clone(), source.clone(), track.to_owned());
        match std::thread::Builder::new()
            .name("grid-reader".into())
            .spawn(move || {
                let mut grid = GridReader::new(&source, &track, remaining, rules.options());
                for slot in slots {
                    let peer = grid.load(&rules.at(slot), &source, &track, display);
                    let stop = peer.is_err();
                    if send.send(peer).is_err() || stop {
                        break;
                    }
                }
            }) {
            Ok(worker) => reader.worker = Some(worker),
            Err(e) => reader.error = Some(e.to_string()),
        }
        reader
    }

    pub fn kart(&self) -> &str {
        self.rider
            .as_ref()
            .and_then(|r| r.kart.as_deref())
            .unwrap_or(KART)
    }

    pub fn character(&self) -> &str {
        self.rider
            .as_ref()
            .and_then(|r| r.character.as_deref())
            .unwrap_or(CHARACTER)
    }

    pub fn equipment(&self) -> Option<RaceEquipmentSelection> {
        let rider = self.rider.as_ref()?;
        (rider.goggle_id.is_some()
            || rider.head_band_id.is_some()
            || rider.balloon_id.is_some()
            || rider.pet_id.is_some()
            || rider.flying_pet_id.is_some())
        .then(|| RaceEquipmentSelection {
            goggle_id: rider.goggle_id.map(EquipmentItem::Id),
            head_band_id: rider.head_band_id.map(EquipmentItem::Id),
            balloon_id: rider.balloon_id.map(EquipmentItem::Id),
            pet_id: rider.pet_id.map(EquipmentItem::Id),
            flying_pet_id: rider.flying_pet_id.map(EquipmentItem::Id),
            ..Default::default()
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemRules {
    seed: u32,
    /// An omitted or empty list selects the course's own pickup markers.
    #[serde(default)]
    boxes: Vec<[f64; 3]>,
}
fn read_rules(path: &Path) -> Outcome<Rules> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
// The source is local only. Never serialize paths or trust selectors from a peer.
#[derive(Clone)]
pub enum Source {
    Legacy(PathBuf),
    Content {
        root: PathBuf,
        kart: String,
        character: String,
    },
}

impl Source {
    pub fn legacy(path: impl Into<PathBuf>) -> Self {
        Self::Legacy(path.into())
    }

    fn content(args: &[String]) -> Outcome<Self> {
        let [flag, root, k, kart, c, character] = args else {
            return Err("expected --content DIR --kart ID --character ID".into());
        };
        if flag != "--content"
            || k != "--kart"
            || c != "--character"
            || [root, kart, character]
                .iter()
                .any(|v| v.is_empty() || v.starts_with("--"))
        {
            return Err("expected --content DIR --kart ID --character ID".into());
        }
        Ok(Self::Content {
            root: root.into(),
            kart: kart.clone(),
            character: character.clone(),
        })
    }
}

fn arguments() -> Outcome<(Rules, Vec<String>)> {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    let rules = if args.first().is_some_and(|s| s == "--rules") {
        let rules = read_rules(Path::new(args.get(1).ok_or("missing rules path")?))?;
        args.drain(..2);
        rules
    } else {
        Rules::default()
    };
    Ok((rules, args))
}
// Local adapters live for exactly one ordered read. No mutable simulation
// or network identity is shared between selections.
enum GridReader<'a> {
    Single(&'a Path, RaceOptions),
    Pack(Box<GridPack>),
    Content(Result<openkart_content::Collection, String>, RaceMode),
}

impl<'a> GridReader<'a> {
    fn new(source: &'a Source, track: &str, seats: usize, options: RaceOptions) -> Self {
        match source {
            Source::Legacy(data) if seats == 1 => Self::Single(data, options),
            Source::Legacy(data) => {
                Self::Pack(Box::new(GridPack::new(data, REGION, track, options)))
            }
            Source::Content { root, .. } => Self::Content(
                openkart_content::Collection::open(root).map_err(|e| e.to_string()),
                options.mode,
            ),
        }
    }

    fn load(
        &mut self,
        rider: &Rules,
        source: &Source,
        track: &str,
        display: bool,
    ) -> Result<PreparedRace, String> {
        let (kart, character) = rider.selectors(source);
        match self {
            Self::Single(data, options) => PreparedRace::load_room_driver(
                data,
                track,
                kart,
                character,
                options.clone(),
                REGION,
                rider.equipment(),
            ),
            Self::Pack(grid) => grid.driver(kart, character, rider.equipment()),
            Self::Content(collection, mode) => {
                if rider.equipment().is_some() {
                    return Err("Missing equipment catalog for requested rider item IDs".into());
                }
                PreparedRace::static_driver(
                    collection.as_ref().map_err(Clone::clone)?,
                    track,
                    kart,
                    character,
                    display,
                    *mode,
                )
            }
        }
    }
}

struct Drivers {
    recv: Option<std::sync::mpsc::Receiver<Result<PreparedRace, String>>>,
    worker: Option<std::thread::JoinHandle<()>>,
    remaining: usize,
    error: Option<String>,
}

impl Iterator for Drivers {
    type Item = Result<PreparedRace, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let result = if let Some(error) = self.error.take() {
            Err(error)
        } else {
            self.recv
                .as_ref()?
                .recv()
                .unwrap_or_else(|_| Err("Grid reader stopped before all seats loaded".into()))
        };
        if result.is_err() {
            self.remaining = 0;
        }
        Some(result)
    }
}

impl Drop for Drivers {
    fn drop(&mut self) {
        // A rejected seat must release a producer blocked on its next send.
        self.recv.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn prepare(
    rules: &Rules,
    source: Source,
    track: &str,
    count: u8,
    race: RaceId,
) -> Outcome<(PreparedRace, Authority)> {
    let roster = rules.roster(count, race)?;
    let mut drivers = rules.drivers(&source, track, None, false);
    let mut p = drivers.next().ok_or("Missing primary driver")??;
    let a = configure_grid(&mut p, roster, rules, drivers)?;
    Ok((p, a))
}
#[cfg(test)]
fn build(p: &mut PreparedRace, count: u8, race: RaceId) -> Outcome<Authority> {
    configured(p, count, race, &Rules::default())
}
#[cfg(test)]
fn configured(p: &mut PreparedRace, count: u8, race: RaceId, rules: &Rules) -> Outcome<Authority> {
    configure_grid(p, rules.roster(count, race)?, rules, std::iter::empty())
}
fn configure_grid(
    p: &mut PreparedRace,
    roster: Roster,
    rules: &Rules,
    peers: impl Iterator<Item = Result<PreparedRace, String>>,
) -> Outcome<Authority> {
    let mut a = p.authority_with_peers(roster, POLICY, LIMITS, peers)?;
    if rules.contact {
        a.enable_car_contact()?;
    }
    if let Some(items) = &rules.items {
        a.enable_items(items.seed, items.boxes.clone())
            .map_err(|err| {
                format!(
                    "{} preflight for {}: {err}",
                    rules.mode().as_str(),
                    a.manifest().track
                )
            })?;
    }
    Ok(a)
}
fn recording_capacity() -> usize {
    (LIMITS.first_finish_steps.expect("bounded direct race") + LIMITS.finish_steps) as usize
}

fn runtime() -> Outcome<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}
fn stats(link: &Link, seat: usize) {
    let s = link.conn.stats();
    println!(
        "seat={} tx_B_pkt={}/{} rx_B_pkt={}/{} rtt_us={} ahead={}",
        seat,
        s.udp_tx.bytes,
        s.udp_tx.datagrams,
        s.udp_rx.bytes,
        s.udp_rx.datagrams,
        link.conn.rtt().as_micros(),
        link.ahead()
    );
}
fn closed(link: &Option<Link>) -> bool {
    link.as_ref()
        .is_none_or(|l| l.conn.close_reason().is_some())
}
// Quantize the roster once per publication. The cursor and acknowledgements
// belong to the same commit. A reconnect before the commit gets its own view.
struct Broadcast<'a> {
    seats: &'a [Seat],
    cursor: u64,
    cars: Vec<Remote>,
    world: World,
}

impl<'a> Broadcast<'a> {
    fn new(a: &Authority, seats: &'a [Seat], cursor: u64, world: World) -> Self {
        Self {
            seats,
            cursor,
            cars: NetworkSnapshot::cars(a, seats),
            world,
        }
    }

    fn snapshot(
        &self,
        a: &Authority,
        driver: Option<usize>,
        full: bool,
        include_world: bool,
    ) -> NetworkSnapshot {
        NetworkSnapshot::for_owner(
            a,
            driver.map(|i| &self.seats[i]),
            driver.unwrap_or(0),
            self.cursor,
            full,
            self.cars.clone(),
            include_world.then(|| self.world.clone()),
        )
    }

    fn baseline(
        &self,
        l: &Link,
        a: &mut Authority,
        driver: Option<usize>,
        render: bool,
    ) -> Outcome<()> {
        let i = driver.unwrap_or(0);
        let mut s = self.snapshot(a, driver, true, render || requires_baselines(a.manifest()));
        if render {
            s.frames.extend_from_slice(a.frames());
            if !s.frames.iter().all(native::finite) {
                return Err("invalid authority presentation".into());
            }
        }
        if driver.is_some() && s.world.is_some() {
            let obs = a.observe(self.seats[i].id)?;
            s.ahead = Some(std::array::from_fn(|j| obs.ahead[j].map(|point| point[0])));
        }
        l.send(Reliable::Baseline(Box::new(s)));
        Ok(())
    }

    fn datagram(&self, l: &Link, a: &Authority, driver: Option<usize>, race: RaceId) {
        let budget = l.conn.max_datagram_size().unwrap_or(0).min(MTU);
        if let Ok(bytes) = self.snapshot(a, driver, false, false).fit(race, budget) {
            l.datagram(bytes)
        }
    }
}

fn baseline(
    l: &Link,
    a: &mut Authority,
    seats: &[Seat],
    driver: Option<usize>,
    cursor: u64,
    render: bool,
) -> Outcome<()> {
    Broadcast::new(a, seats, cursor, World::capture(a)).baseline(l, a, driver, render)
}

pub fn server() -> Outcome<()> {
    let (mut rules, args) = arguments()?;
    if let [flag, path, rest @ ..] = args.as_slice() {
        if flag == "--verify" {
            let source = match rest {
                [data] if data != "--content" => Source::legacy(data),
                _ => Source::content(rest)?,
            };
            return record::verify(path, source);
        }
    }
    if let [flag, path] = args.as_slice() {
        if flag == "--recover" && Path::new(path).is_file() {
            for (race, r) in wal::Wal::open(Path::new(path))?.receipts() {
                println!("race={} result={}", race.0, serde_json::to_string(r)?);
            }
            return Ok(());
        }
    }
    let mut rooms = Vec::new();
    let mut remaining = args.as_slice();
    rules.load_seat_profiles(&mut remaining)?;
    let rounds = parse_rounds(&mut remaining)?;
    while !remaining.is_empty() {
        let (source, bind, n, track, dir, next) = match remaining {
            [flag, ..] if flag == "--content" => {
                if remaining.len() < 10 {
                    return Err("expected --content DIR --kart ID --character ID IP:PORT COUNT TRACK NEW_INVITE_DIR".into());
                }
                let (selectors, room) = remaining.split_at(6);
                let [bind, n, track, dir, next @ ..] = room else {
                    unreachable!()
                };
                (Source::content(selectors)?, bind, n, track, dir, next)
            }
            [bind, n, track, data, dir, next @ ..] => {
                (Source::legacy(data), bind, n, track, dir, next)
            }
            _ => return Err("expected IP:PORT COUNT TRACK DATA NEW_INVITE_DIR".into()),
        };
        let n = n.parse()?;
        rules.validate_grid(n)?;
        rooms.push((source, bind, n, track, dir));
        remaining = next;
    }
    if rooms.is_empty() {
        return Err("direct-server [--rules FILE] [--seat-profile SEAT FILE]... [--rounds N] (IP:PORT COUNT TRACK DATA NEW_INVITE_DIR | --content DIR --kart ID --character ID IP:PORT COUNT TRACK NEW_INVITE_DIR)...".into());
    }
    if let Some(rounds) = rounds {
        let [(source, bind, n, track, dir)] = rooms.as_slice() else {
            return Err("--rounds requires exactly one room".into());
        };
        return serve_series(&rules, bind, *n, track, source, dir, rounds);
    }
    run_rooms(rooms.into_iter(), |(source, bind, n, track, dir)| {
        serve(&rules, bind, n, track, source, dir, &|_| {}).map(drop)
    })
}

fn parse_rounds(args: &mut &[String]) -> Outcome<Option<u16>> {
    if args.first().is_none_or(|flag| flag != "--rounds") {
        return Ok(None);
    }
    let rounds = args
        .get(1)
        .and_then(|value| value.parse().ok())
        .filter(|&value| value >= 2)
        .ok_or("--rounds requires an integer between 2 and 65535")?;
    *args = &args[2..];
    Ok(Some(rounds))
}

fn serve_series(
    rules: &Rules,
    bind: &str,
    n: u8,
    track: &str,
    source: &Source,
    dir: &str,
    rounds: u16,
) -> Outcome<()> {
    let mut addr: std::net::SocketAddr = bind.parse()?;
    std::fs::create_dir(dir)?;
    for round in 1..=rounds {
        let invitations = Path::new(dir).join(format!("round-{round}"));
        serve(
            rules,
            &addr.to_string(),
            n,
            track,
            source.clone(),
            invitations.to_str().ok_or("invalid round directory")?,
            |bound| {
                addr = bound;
                println!("round={round}/{rounds} invites={}", invitations.display());
            },
        )?;
    }
    Ok(())
}

// The room thread owns all state including its runtime and journal. Join
// every room even after another fails or unwinds.
fn run_rooms<T: Send>(
    rooms: impl Iterator<Item = T>,
    run: impl Fn(T) -> Outcome<()> + Sync,
) -> Outcome<()> {
    std::thread::scope(|scope| {
        let jobs = rooms
            .map(|room| {
                let run = &run;
                scope.spawn(move || run(room))
            })
            .collect::<Vec<_>>();
        let mut result = Ok(());
        for job in jobs {
            if let Err(e) = job.join().unwrap_or_else(|_| Err("room panicked".into())) {
                eprintln!("room failed: {e}");
                result = Err(e)
            }
        }
        result
    })
}

#[derive(Default)]
struct Deadlines {
    work: usize,
    late: usize,
}

impl Deadlines {
    fn measure(samples: &[(u128, u128)]) -> Self {
        let limit = TICK.as_micros();
        Self {
            work: samples.iter().filter(|&&(work, _)| work > limit).count(),
            late: samples.iter().filter(|&&(_, end)| end > limit).count(),
        }
    }

    fn meets_budget(&self, count: usize) -> bool {
        count > 0 && self.work * 1000 <= count && self.late * 100 <= count
    }
}

// One fixed window per driving seat. A duplicate preparation, including
// the network worker following the desktop loader, never moves the deadline.
#[derive(Default, Clone, Copy)]
struct Reload {
    until: u32,
    admitted: bool,
}
impl Reload {
    // The old link can still send inputs while a replacement loads. The
    // fixed window can therefore expire before the ordinary DNF deadline.
    fn request(&mut self, step: u32, missing: u64) -> bool {
        if self.until == 0 {
            self.until = step.saturating_add(LIMITS.reconnect_steps());
        }
        self.available(step, missing)
    }

    fn available(&self, step: u32, missing: u64) -> bool {
        step < self.until && missing < u64::from(LIMITS.reconnect_steps())
    }

    fn on_admission(&mut self) {
        // Swapping links never renews the window. Wait for actual input to rearm it.
        self.admitted = self.until != 0;
    }

    fn active(&mut self, step: u32, missing: u64, received: bool) -> bool {
        if self.until == 0 {
            return false;
        }
        if received && (self.admitted || step >= self.until) {
            *self = Self::default();
        }
        !received && missing >= u64::from(LIMITS.grace_steps) && self.available(step, missing)
    }
}

fn serve(
    rules: &Rules,
    bind: &str,
    n: u8,
    track: &str,
    source: Source,
    dir: &str,
    mut ready: impl FnMut(std::net::SocketAddr),
) -> Outcome<Vec<(u128, u128)>> {
    let nicknames = rules.nicknames(n)?;
    let race = RaceId(u64::from_be_bytes(transport::random()?[..8].try_into()?));
    let (_, mut a) = prepare(rules, source, track, n, race)?;
    let rt = runtime()?;
    let _guard = rt.enter();
    let (ep, cert) = transport::server(bind.parse()?)?;
    let addr = ep.local_addr()?;
    let (mut pending, mut requests) = transport::listen_room(ep.clone(), race);
    let mut reloads = [Reload::default(); 8];
    let m = a.manifest().clone();
    #[cfg(test)]
    let _active = soak::ActiveRoom::enter(m.roster.entries().len());
    let mut tickets = vec![];
    let mut seats = vec![];
    let mut links: Vec<Option<Link>> = vec![];
    std::fs::create_dir(dir)?;
    let mut store = wal::Wal::open(&Path::new(dir).join("results.wal"))?;
    let mut viewer = Ticket::new(0)?;
    Invite {
        race: race.0,
        count: n,
        seat: 0,
        cert: cert.clone(),
        token: viewer.initial(),
        nicknames: nicknames.clone(),
        reconnect: false,
    }
    .save(&Path::new(dir).join("watch.json"))?;
    // A first finish on the last permitted step still opens the full
    // finish window. Avoid moving every seat's history on the same tick.
    let capacity = recording_capacity();
    let mut watch: Option<Link> = None;
    for e in m.roster.entries() {
        let seat = e.slot + 1;
        let ticket = Ticket::new(seat)?;
        Invite {
            race: race.0,
            count: n,
            seat,
            cert: cert.clone(),
            token: ticket.initial(),
            nicknames: nicknames.clone(),
            reconnect: false,
        }
        .save(&Path::new(dir).join(format!("{seat}.json")))?;
        tickets.push(ticket);
        let mut driver = Seat::new(&m.roster, e.participant, POLICY)?;
        driver.tape.reserve(capacity);
        seats.push(driver);
        links.push(None);
    }
    println!("listen={addr} pin={}", transport::fingerprint(&cert));
    ready(addr);
    println!("ready=0/{n}");
    let lobby = Instant::now();
    a.begin_loading(0)?;
    let mut start = None;
    let mut ready_drivers = 0;
    let mut cursor = 0;
    let mut log = Vec::with_capacity(capacity);
    let mut inputs = Vec::with_capacity(usize::from(n));
    let mut digest_bytes = Vec::new();
    let mut times = Vec::with_capacity(capacity);
    let mut peak = (Duration::ZERO, 0, [Duration::ZERO; 4]);
    let extended = requires_baselines(&m);
    let mut depths = Vec::with_capacity(if extended { capacity } else { 0 });
    let mut predict = [false; 8];
    let mut render = [false; 8];
    let mut render_watch = false;
    let mut resync_after = [0; 8];
    let mut next = Instant::now();
    loop {
        let begin = Instant::now();
        let t = a.steps();
        // Keep the normal hello queue independent and bounded. Preparing
        // never replaces a live link or grants access to any room data.
        for _ in 0..8 {
            let Ok((request, p)) = requests.try_recv() else {
                break;
            };
            let i = usize::from(request.reloading.saturating_sub(1));
            if start.is_some()
                && tickets
                    .get(i)
                    .is_some_and(|ticket| ticket.current(&request))
                && !a.is_dnf(seats[i].id)?
                && a.frames()[i].finish_ms.is_none()
            {
                p.preparation(reloads[i].request(t, seats[i].missing));
                #[cfg(test)]
                if n == 8 {
                    eprintln!(
                        "seat={} request step={t} missing={} deadline={}",
                        i + 1,
                        seats[i].missing,
                        reloads[i].until
                    );
                }
            } else {
                p.reject(&transport::invalid_invitation());
            }
        }
        let mut joined = false;
        for _ in 0..4 {
            let Ok((h, p)) = pending.try_recv() else {
                break;
            };
            let admission = if h.seat == 0 {
                viewer.admit(&h, false, closed(&watch), &m)
            } else {
                let i = usize::from(h.seat - 1);
                let Some(ticket) = tickets.get_mut(i) else {
                    p.reject(&transport::invalid_invitation());
                    continue;
                };
                #[cfg(test)]
                if n == 8 && t > 0 {
                    eprintln!(
                        "seat={} hello step={t} missing={} dnf={}",
                        i + 1,
                        seats[i].missing,
                        a.is_dnf(seats[i].id)?
                    );
                }
                ticket.admit(&h, a.is_dnf(seats[i].id)?, closed(&links[i]), &m)
            };
            let token = match admission {
                Ok(token) => token,
                Err(reason) => {
                    p.reject(&reason.to_string());
                    continue;
                }
            };
            joined = true;
            // Drivers and spectators join the existing timeline, even mid-countdown.
            let mut resume = |link: &Link, driver: Option<usize>| -> Outcome<()> {
                if let Some((first, go)) = start {
                    link.send(Reliable::Start { first, go });
                    if t > 0 {
                        baseline(link, &mut a, &seats, driver, cursor, h.render_grid)?;
                    }
                }
                Ok(())
            };
            if h.seat == 0 {
                render_watch = h.render_grid;
                let l = p.start(race, Some(token));
                resume(&l, None)?;
                if let Some(old) = watch.replace(l) {
                    stats(&old, 0);
                }
                continue;
            }
            let i = usize::from(h.seat - 1);
            reloads[i].on_admission();
            render[i] = h.render_grid;
            let link = p.start(race, Some(token));
            if let Some(old) = links[i].take() {
                stats(&old, i + 1)
            }
            resume(&link, Some(i))?;
            predict[i] = (extended || render[i]) && h.predict_grid && t == 0;
            links[i] = Some(link);
        }
        if let Some(l) = watch.as_mut() {
            if matches!(l.poll(), Some(Reliable::Saved)) {
                viewer.saved()
            }
        }
        if start.is_none() {
            for (link, ticket) in links.iter_mut().zip(&mut tickets) {
                if matches!(link.as_mut().and_then(Link::poll), Some(Reliable::Saved)) {
                    ticket.saved()
                }
            }
            let now = (lobby.elapsed().as_millis() / TICK.as_millis()) as u64;
            if a.loading_timeout(now)? {
                return Err("loading timeout".into());
            }
            let loaded = links.iter().filter(|link| !closed(link)).count() as u8;
            let changed = loaded != ready_drivers;
            if changed {
                ready_drivers = loaded;
                println!("ready={loaded}/{n}");
            }
            if joined || changed {
                for link in links.iter().chain(std::iter::once(&watch)).flatten() {
                    link.send(Reliable::Lobby {
                        ready: loaded,
                        total: n,
                        remaining_ms: (m.limits.loading_steps - now as u32) * m.rules.tick_ms,
                    });
                }
            }
            if loaded < n {
                sleep(TICK);
                continue;
            }
            for seat in &seats {
                if let Some(go) = a.loaded(now, race, seat.id, &m)? {
                    let first = now + 1;
                    start = Some((first, go));
                    for l in links.iter().flatten().chain(&watch) {
                        l.send(Reliable::Start { first, go });
                    }
                    println!("start first={first} go={go}");
                    next = Instant::now();
                }
            }
        }
        inputs.clear();
        let mut reloading = 0u8;
        for (i, l) in links.iter_mut().enumerate() {
            let Some(l) = l else { continue };
            if a.is_dnf(seats[i].id)? {
                continue;
            }
            let msg = l.poll();
            if matches!(msg, Some(Reliable::Saved)) {
                tickets[i].saved()
            }
            if t >= resync_after[i] && matches!(msg, Some(Reliable::Resync)) {
                resync_after[i] = t + 16;
                if t > 0 {
                    baseline(l, &mut a, &seats, Some(i), cursor, render[i])?;
                }
            }
            for _ in 0..8 {
                let Some(b) = l.packet() else { break };
                seats[i].receive(&b);
            }
            let due = seats[i].due()?;
            if reloads[i].active(t, seats[i].missing, due.is_some()) {
                reloading |= 1 << i;
            }
            inputs.extend(due);
        }
        let received = Instant::now();
        let batch =
            a.advance_reconnecting(race, start.unwrap().0 + u64::from(t), &inputs, reloading)?;
        #[cfg(test)]
        if n == 8 {
            for (i, input) in batch.iter().enumerate() {
                if seats[i].missing >= u64::from(LIMITS.grace_steps)
                    && (matches!(input.decision, Decision::Received(_))
                        || seats[i].missing == u64::from(LIMITS.reconnect_steps()))
                {
                    eprintln!(
                        "seat={} decision step={t} missing={} received={}",
                        i + 1,
                        seats[i].missing,
                        matches!(input.decision, Decision::Received(_))
                    );
                }
            }
        }
        let advanced = Instant::now();
        let world = World::capture(&a);
        log.push(record::Step::capture(
            &a,
            &batch,
            reloading,
            &world,
            &mut digest_bytes,
        )?);
        let recorded = Instant::now();
        if predict.contains(&true) {
            let commands: Vec<_> = batch
                .iter()
                .enumerate()
                .map(|(i, input)| {
                    if matches!(input.decision, Decision::Received(_)) {
                        seats[i].future.get(&t).cloned()
                    } else {
                        None
                    }
                })
                .collect();
            for (i, link) in links.iter().enumerate() {
                if let Some(l) = link.as_ref().filter(|_| predict[i]) {
                    l.send(Reliable::Applied {
                        step: t,
                        reloading,
                        commands: commands.clone(),
                    });
                }
            }
        }
        for seat in &mut seats {
            seat.commit()
        }
        for e in a.events() {
            cursor = e.id;
            for l in links.iter().flatten().chain(&watch) {
                l.send(Reliable::Gate(Event::from(e)));
            }
        }
        for e in a.contact_events() {
            cursor = e.id;
            for l in links.iter().flatten().chain(&watch) {
                l.send(Reliable::Contact {
                    id: e.id,
                    slots: e.slots,
                });
            }
        }
        if let Some(items) = a.items() {
            for e in &items.events {
                cursor = e.id;
                for l in links.iter().flatten().chain(&watch) {
                    l.send(Reliable::from(e));
                }
            }
        }
        let periodic = a.steps() % 3 == 0;
        if t == 0 || periodic || a.phase() == Phase::Settling {
            let update = Broadcast::new(&a, &seats, cursor, world);
            if let Some(l) = &watch {
                if t == 0 || extended || render_watch {
                    update.baseline(l, &mut a, None, render_watch)?;
                } else if periodic {
                    update.datagram(l, &a, None, race);
                }
            }
            for (i, l) in links.iter().enumerate() {
                let Some(l) = l else { continue };
                if extended || render[i] {
                    update.baseline(l, &mut a, Some(i), render[i])?;
                } else if periodic && !a.is_dnf(seats[i].id)? {
                    update.datagram(l, &a, Some(i), race);
                }
            }
        }
        if extended {
            depths.push(
                links
                    .iter()
                    .flatten()
                    .chain(&watch)
                    .map(Link::queued)
                    .max()
                    .unwrap_or(0),
            );
        }
        let end = Instant::now();
        if end - begin > peak.0 {
            peak = (
                end - begin,
                t,
                [
                    received - begin,
                    advanced - received,
                    recorded - advanced,
                    end - recorded,
                ],
            );
        }
        times.push((
            (end - begin).as_nanos().div_ceil(1000),
            (end - next).as_nanos().div_ceil(1000),
        ));
        if a.phase() == Phase::Settling {
            break;
        }
        next += TICK;
        sleep(next.saturating_duration_since(Instant::now()));
    }
    if times.len() != a.steps() as usize {
        return Err("missing room step timing".into());
    }
    if !depths.is_empty() {
        depths.sort_unstable();
        println!(
            "queue_p50_p95_max={:?}",
            [50, 95, 100].map(|p| depths[(depths.len() * p).div_ceil(100) - 1])
        );
    }
    let [receive, advance, record, publish] = peak.2.map(|d| d.as_micros());
    println!(
        "peak_step={} receive_us={receive} advance_us={advance} record_us={record} publish_us={publish}",
        peak.1
    );
    times.sort_unstable();
    let pct = [50, 95, 99, 100].map(|p| times[(times.len() * p).div_ceil(100) - 1].0);
    let deadlines = Deadlines::measure(&times);
    println!(
        "host_us={pct:?} over16={} late16={} deadlines_met={}",
        deadlines.work,
        deadlines.late,
        deadlines.meets_budget(times.len())
    );
    let results = a.pending().ok_or("missing result")?;

    let result = rules.finish(&results);
    let receipt = store.commit_room(results.clone(), &result)?;
    if receipt != store.commit_room(results, &result)? {
        return Err("duplicate settlement".into());
    }
    a.acknowledge(receipt)?;
    println!("result={}", serde_json::to_string(&result)?);
    for l in links.iter().flatten().chain(&watch) {
        l.send(Reliable::Result(result.clone()));
        l.send(Reliable::Receipt(result.clone()));
    }
    links.push(watch);
    let limit = Instant::now() + Duration::from_secs(5);
    while Instant::now() < limit && links.iter().any(Option::is_some) {
        for (i, slot) in links.iter_mut().enumerate() {
            if let Some(l) = slot {
                if matches!(l.poll(), Some(Reliable::Receipt(r)) if r == result)
                    || l.conn.close_reason().is_some()
                {
                    stats(l, if i == seats.len() { 0 } else { i + 1 });
                    *slot = None;
                }
            }
        }
        sleep(Duration::from_millis(5));
    }
    record::save(dir, &m, rules, log, &result)?;
    ep.close(0u32.into(), b"race complete");
    Ok(times)
}
pub fn client() -> Outcome<()> {
    let (rules, mut args) = arguments()?;
    let keyboard = args.first().is_some_and(|v| v == "--drive");
    let visual = keyboard || args.first().is_some_and(|v| v == "--display");
    if visual {
        args.remove(0);
    }
    let (addr, track, source, file, pin) = match args.as_slice() {
        [selectors @ .., addr, track, file, pin] if args[0] == "--content" => {
            (addr, track, Source::content(selectors)?, file, pin)
        }
        [addr, track, data, file, pin] => (addr, track, Source::legacy(data), file, pin),
        _ => return Err("direct-client [--rules FILE] IP:PORT TRACK DATA INVITE_JSON SHA256 or \
            direct-client [--drive|--display] --content DIR --kart ID --character ID IP:PORT TRACK INVITE_JSON SHA256".into()),
    };
    let connection = native::Connection::load(addr, track, source, Path::new(file), pin, rules)?;
    let mode = if visual {
        ClientMode::Console { keyboard }
    } else {
        ClientMode::Automatic
    };
    run_client(connection, mode)
}

enum ClientMode {
    Automatic,
    Console { keyboard: bool },
    Native(native::Output),
}

// Publish a single read-only snapshot to the desktop. The timer belongs to
// the room, even for a spectator joining after the room was created.
type LobbyState = tokio::sync::watch::Sender<Option<(u8, Instant)>>;

struct Lobby {
    count: u8,
    published: Option<LobbyState>,
}

impl Lobby {
    fn report(&self, ready: u8, total: u8, remaining_ms: u32) -> Outcome<()> {
        let remaining = Duration::from_millis(u64::from(remaining_ms));
        if total != self.count || ready > total || remaining > TICK * LIMITS.loading_steps {
            return Err("invalid room loading status".into());
        }
        if let Some(published) = &self.published {
            published.send_replace(Some((ready, Instant::now() + remaining)));
        } else {
            println!("ready={ready}/{total}");
        }
        Ok(())
    }

    fn started(&self) {
        if let Some(published) = &self.published {
            published.send_replace(None);
        }
    }
}

fn run_client(connection: native::Connection, mode: ClientMode) -> Outcome<()> {
    let native::Connection {
        addr,
        track,
        source,
        file,
        pin,
        rules,
        mut invite,
        grid,
        #[cfg(test)]
        connect_gate,
    } = connection;
    let race = RaceId(invite.race);
    #[cfg(test)]
    let began = Instant::now();
    invite.prepare(addr, &pin);
    #[cfg(test)]
    let prepared = began.elapsed();
    #[cfg(test)]
    if let Some((ready, _)) = &connect_gate {
        ready.send(())?;
    }
    #[cfg(test)]
    let loading = Instant::now();
    let (mut p, a) = prepare(&rules, source, &track, invite.count, race)?;
    #[cfg(test)]
    let loaded = loading.elapsed();
    if let Some(grid) = grid {
        grid.validate(a.manifest())?;
    }
    #[cfg(test)]
    if let Some((_, resume)) = connect_gate {
        let validated = loading.elapsed();
        resume.recv_timeout(Duration::from_secs(30))?;
        eprintln!(
            "seat={} prepare={prepared:?} load={loaded:?} validate={:?} gate={:?}",
            invite.seat,
            validated - loaded,
            loading.elapsed() - validated
        );
    }
    let manifest = a.manifest().clone();
    let m = &manifest;
    let (published, lobby_ready) = match &mode {
        ClientMode::Native(output) => {
            // Validate in parallel with graphics, but never let a loading
            // window renew a seat by sending a stream of released controls.
            if let Some(ready) = &output.first_poll {
                ready
                    .recv()
                    .map_err(|_| "window closed before first poll")?;
            }
            (
                Some(output.manifest.clone()),
                Some(output.lobby_ready.clone()),
            )
        }
        _ => (None, None),
    };
    let lobby = Lobby {
        count: invite.count,
        published: lobby_ready,
    };
    let render_grid = published.is_some();
    let mut display = match mode {
        ClientMode::Automatic => None,
        ClientMode::Console { keyboard } => Some(Display::new(&p, a, keyboard)?),
        ClientMode::Native(output) => Some(Display::native(a, output)?),
    };
    let extended = requires_baselines(m) || render_grid;
    let watching = invite.seat == 0;
    let id = ParticipantId(invite.seat as u64);
    let rt = runtime()?;
    let hello = Hello {
        predict_grid: display.is_some() && !watching && extended,
        render_grid,
        seat: invite.seat,
        token: invite.token,
        loaded: Agreement::from(m),
    };
    let (_ep, mut l, token) = rt.block_on(async {
        let connect = transport::connect(addr, &invite.cert, &pin, race, hello);
        if let Some(output) = display.as_ref().and_then(|d| d.output.as_ref()) {
            tokio::select! {
                result=connect => result,
                _=output.closed() => Err("window closed".into()),
            }
        } else {
            connect.await
        }
    })?;
    if let Some(published) = published {
        let _ = published.set(m.clone());
    }
    invite.token = token;
    invite.reconnect = !watching;
    invite.save(&file)?;
    l.send(Reliable::Saved);
    if watching || extended {
        return follow(&rt, l, race, invite.seat, extended, display, lobby);
    }
    let mut pred = Prediction::new(&mut p, m, id)?;
    let mut clock = None;
    let mut commands = InputSender::default();
    let mut prior = Action::default();
    let mut cursor = EventCursor::default();
    let mut corrections = vec![];
    let mut bases = 0;
    let mut result = None;
    let mut waiting = false;
    let mut latest = 0;
    let mut retired = false;
    loop {
        while let Some(msg) = l.poll() {
            match msg {
                Reliable::Lobby {
                    ready,
                    total,
                    remaining_ms,
                } if clock.is_none() => lobby.report(ready, total, remaining_ms)?,
                Reliable::Start { first, go } => {
                    lobby.started();
                    println!("start first={first} go={go}");
                    clock = Some(Instant::now())
                }
                Reliable::Gate(e) => {
                    cursor.admit(e.id);
                }
                Reliable::Baseline(s) => {
                    pred.baseline(&mut p, m, &s)?;
                    retired = s.cars.get(id.0 as usize - 1).ok_or("missing car")?.3;
                    prior = Action::from_mask(s.held);
                    cursor.admit(s.cursor);
                    commands.rows.clear();
                    latest = s.end;
                    clock = Some(Instant::now());
                    waiting = false;
                    bases += 1;
                    println!("baseline={latest}");
                }
                Reliable::Result(r) => result = Some(r),
                Reliable::Receipt(r) if result.as_ref() == Some(&r) => {
                    stats(&l, invite.seat.into());
                    println!(
                        "corrections={} sum_m={} max_m={} bases={bases}",
                        corrections.len(),
                        corrections.iter().sum::<f64>(),
                        corrections.iter().copied().fold(0., f64::max)
                    );
                    println!("result={}", serde_json::to_string(&r)?);
                    l.send(Reliable::Receipt(r));
                    rt.block_on(async {
                        let _ = tokio::time::timeout(Duration::from_secs(5), l.conn.closed()).await;
                    });
                    return Ok(());
                }
                _ => return Err("unexpected server message".into()),
            }
        }
        if let Some(e) = l.conn.close_reason() {
            return Err(e.into());
        }
        while let Some(b) = l.packet() {
            if waiting || clock.is_none() {
                continue;
            }
            let s: NetworkSnapshot = decode(race, &b)?;
            let me = s.cars.get(id.0 as usize - 1).ok_or("missing car")?;
            // A late wake-up may leave the authority a few steps ahead.
            // Fill the gap before reconciliation so queued packets can
            // catch up without recursively replaying full baselines.
            if s.end > pred.steps() && s.end - pred.steps() <= 18 {
                while pred.steps() < s.end {
                    pred.predict(None)?;
                }
            }
            match pred.reconcile(&s)? {
                Correction::NeedBaseline => {
                    l.send(Reliable::Resync);
                    waiting = true;
                    continue;
                }
                Correction::Stale => continue,
                Correction::Replayed(d) => corrections.push(d),
                Correction::Verified => (),
            }
            retired = me.3;
            commands.rows.retain(|&(_, seq, _)| seq > me.2);
            if display.is_some() {
                println!("view={}", serde_json::to_string(&s)?);
            }
            latest = s.end;
            clock = Some(Instant::now());
        }
        if let Some(at) = clock {
            let target =
                latest + l.ahead() + (at.elapsed().as_millis() / TICK.as_millis()).min(32) as u32;
            while !waiting && !retired && pred.steps() < target {
                let t = pred.steps();
                let x = if t == 0 {
                    0.
                } else {
                    let obs = pred.observe()?;
                    obs.ahead[1]
                        .or(obs.ahead[0])
                        .or(obs.ahead[2])
                        .unwrap_or_default()[0]
                };
                let held = Action {
                    forward: true,
                    left: x > 2.,
                    right: x < -2.,
                    ..Default::default()
                };
                let mut buf = [InputEdge::default(); 8];
                let (held, c) = if let Some(d) = &mut display {
                    d.control(held, prior, t + REDUNDANCY as u32 >= target)?
                } else {
                    (
                        held,
                        Controls::from_edges(held, held.edges(prior, &mut buf))?,
                    )
                };
                prior = held;
                pred.predict(Some(c.clone()))?;
                if display.is_some() {
                    if let (Some(pos), Some(f)) = (pred.display(), pred.frame()) {
                        println!("pose={}", serde_json::to_string(&(pos, f.forward))?);
                    }
                }
                commands.push(t, c);
                l.datagram(commands.packet(race, id.0)?);
            }
        }
        sleep(Duration::from_millis(2));
    }
}

#[derive(Default)]
struct FollowDriver {
    pending: BTreeMap<u32, Controls>,
    commands: InputSender,
    next: u32,
    prior: Action,
}

impl FollowDriver {
    fn update(
        &mut self,
        end: u32,
        held: u8,
        target: u32,
        steering: f32,
        items: bool,
        mut display: Option<&mut Display>,
    ) -> Outcome<bool> {
        if self.next < end {
            self.next = end;
            self.prior = Action::from_mask(held);
        }
        self.commands.rows.retain(|&(step, _, _)| step >= end);
        self.pending.retain(|&step, _| step >= end);
        let steering = display
            .as_ref()
            .and_then(|d| d.steering)
            .unwrap_or(steering);
        let changed = self.next < target;
        while self.next < target {
            let action = Action {
                forward: true,
                left: steering > 2.,
                right: steering < -2.,
                swap: items && self.next % 8 == 0,
                ..Default::default()
            };
            let mut buf = [InputEdge::default(); 8];
            let (action, controls) = if let Some(d) = display.as_deref_mut() {
                d.control(action, self.prior, self.next + REDUNDANCY as u32 >= target)?
            } else {
                (
                    action,
                    Controls::from_edges(action, action.edges(self.prior, &mut buf))?,
                )
            };
            if display.is_some() {
                self.pending.insert(self.next, controls.clone());
            }
            self.commands.push(self.next, controls);
            self.prior = action;
            self.next += 1;
        }
        Ok(changed)
    }
}

// Start and Baseline are ordered together. The last completed authority tick
// is first + end - 1, so GO determines phase even on a late join.
fn follow(
    rt: &tokio::runtime::Runtime,
    mut l: Link,
    race: RaceId,
    seat: u8,
    extended: bool,
    mut display: Option<Display>,
    lobby: Lobby,
) -> Outcome<()> {
    let console = display.as_ref().is_none_or(|d| d.output.is_none());
    macro_rules! log {
        ($($arg:tt)*) => {if console {std::println!($($arg)*)}};
    }
    let mut start = None;
    let mut end = 0;
    let mut driver = FollowDriver::default();
    let mut route = None;
    let mut pacing = None;
    let mut state = None;
    let mut cursor = EventCursor::default();
    let mut result = None;
    loop {
        let previous_end = end;
        while let Some(msg) = l.poll() {
            match msg {
                Reliable::Applied {
                    step,
                    reloading,
                    commands,
                } => {
                    if let Some(d) = &mut display {
                        d.applied(seat, step, reloading, &commands);
                    }
                }
                Reliable::Lobby {
                    ready,
                    total,
                    remaining_ms,
                } if start.is_none() => lobby.report(ready, total, remaining_ms)?,
                Reliable::Start { first, go } => {
                    lobby.started();
                    start = Some((first, go));
                }
                Reliable::Baseline(s) => {
                    let (first, go) = start.ok_or("missing start")?;
                    if s.end <= end {
                        continue;
                    }
                    if s.world.is_some() != extended {
                        return Err("unexpected snapshot mode".into());
                    }
                    if let Some(d) = &mut display {
                        d.baseline(&s, seat)?;
                    }
                    let initial = end == 0;
                    end = s.end;
                    if let Some(world) = &s.world {
                        if seat != 0 {
                            if s.owner != seat as u64 {
                                return Err("wrong baseline owner".into());
                            }
                            let [a, b, c] = s.ahead.ok_or("missing route samples")?;
                            route = Some((
                                Instant::now(),
                                l.ahead(),
                                s.held,
                                b.or(a).or(c).unwrap_or_default(),
                                world.items.is_some(),
                            ));
                        }
                        log!(
                            "snapshot={end} race={} cursor={} cars={:?} world={}",
                            race.0,
                            s.cursor,
                            s.cars,
                            serde_json::to_string(world)?
                        );
                    }
                    cursor.admit(s.cursor);
                    if initial {
                        log!(
                            "baseline={end} racing={} cursor={} cars={:?}",
                            first + u64::from(end) > go,
                            s.cursor,
                            s.cars
                        );
                    }
                    state = Some(s);
                }
                Reliable::Gate(e) => {
                    if cursor.admit(e.id) {
                        log!("gate={e:?}")
                    }
                }
                e @ (Reliable::Item { id, .. } | Reliable::Contact { id, .. }) => {
                    if cursor.admit(id) {
                        log!("event={}", serde_json::to_string(&e)?);
                    }
                }
                Reliable::Result(r) => {
                    if extended {
                        let s = state.as_ref().ok_or("missing final snapshot")?;
                        let w = s.world.as_ref().ok_or("missing world")?;
                        if s.end != r.steps
                            || w.scores != r.teams
                            || w.ranked != r.ranked
                            || TeamScore::winner(&w.scores) != r.winning_team
                        {
                            return Err("inconsistent final snapshot".into());
                        }
                    }
                    result = Some(r)
                }
                Reliable::Receipt(r) if result.as_ref() == Some(&r) => {
                    if let Some(output) = display.as_mut().and_then(|d| d.output.as_mut()) {
                        output.receipt(r.clone())?;
                    } else {
                        stats(&l, seat.into());
                    }
                    log!("result={}", serde_json::to_string(&r)?);
                    l.send(Reliable::Receipt(r));
                    rt.block_on(async {
                        let _ = tokio::time::timeout(Duration::from_secs(5), l.conn.closed()).await;
                    });
                    return Ok(());
                }
                _ => return Err("unexpected authority message".into()),
            }
        }
        if let Some(e) = l.conn.close_reason() {
            return Err(e.into());
        }
        while let Some(b) = l.packet() {
            if extended {
                return Err("server does not support ordered race frames".into());
            }
            let s: NetworkSnapshot = decode(race, &b)?;
            if end != 0 && s.end > end {
                end = s.end;
                if display.is_some() {
                    log!("view={}", serde_json::to_string(&s)?);
                }
                log!("snapshot={end} cars={:?}", s.cars);
            }
        }
        // Send once per step between the three-step baselines. Stop
        // extrapolating if the next baseline stalls.
        if let Some((at, lead, held, steering, items)) = route {
            let elapsed = (at.elapsed().as_millis() / TICK.as_millis()).min(2) as u32;
            let offset = if display.as_ref().is_some_and(|d| d.steering.is_some()) {
                // Reliable history can stall behind a lost QUIC packet. Pace
                // the local predictor independently, bounded by the
                // local horizon. Never jump back when a delayed sample arrives.
                let (start, origin) = *pacing.get_or_insert((at, end));
                let estimate =
                    origin.saturating_add((start.elapsed().as_millis() / TICK.as_millis()) as u32);
                if estimate < end {
                    pacing = Some((at, end));
                }
                let lag = estimate.saturating_sub(end);
                (lead + 4 + lag).min(Authority::MAX_FORECAST_STEPS)
            } else {
                lead + elapsed
            };
            let target = end.checked_add(offset).ok_or("invalid baseline step")?;
            let generated = driver.update(end, held, target, steering, items, display.as_mut())?;
            if generated {
                l.datagram(driver.commands.packet(race, seat.into())?);
            }
            // A baseline can arrive just after the predictor crossed this tick.
            // Rebase even when there is no new input packet to send.
            if native::refresh_pose(generated, !console, previous_end, end) {
                if let Some(d) = &mut display {
                    d.forecast(&driver, seat)?;
                }
            }
        }
        if let Some(output) = display.as_mut().and_then(|d| d.output.as_mut()) {
            output.flush()?;
        }
        sleep(Duration::from_millis(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_room_short_name_matches_frozen_grid_for_shared_and_peer_seats() -> Outcome<()> {
        use openkart_race_host::{AssetKind, Race, RacePack};

        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        let track = "village_R01";
        let rider = |kart: &str| Rider {
            kart: Some(kart.into()),
            character: Some("dao".into()),
            ..Default::default()
        };
        let frozen = |kart: &str| -> Result<_, String> {
            let (pack, catalog) = RacePack::discover_for_race(
                &data,
                REGION,
                Some([track, kart, "dao"]),
                &mut |_| {},
            )?;
            let resolved = catalog.resolve(AssetKind::Kart, kart)?;
            if kart == "baramX" {
                assert_eq!(resolved, "kart_/baramX");
            }
            let mut race = Race::load_room_from_pack(
                pack,
                track,
                &resolved,
                "dao",
                Rules::default().options(),
                None,
                &mut |_| {},
            )?;
            race.gameplay_digests()?;
            race.frozen_grid()
        };
        let baram = frozen("baramX")?;
        let mut seats = frozen("kart/cotton_9th")?;
        seats.push(baram.clone())?;
        let shared = Rules::default().with_defaults("baramX", "dao");
        let separate = Rules {
            riders: Some(vec![rider("kart/cotton_9th"), rider("baramX")]),
            ..Default::default()
        };
        let validate =
            |rules: &Rules, grid: openkart_race_host::authority::GridBinding| -> Outcome<_> {
                let (_, room) = prepare(rules, Source::legacy(&data), track, 2, RaceId(42))?;
                Ok(grid.validate(room.manifest()))
            };
        assert_eq!(
            (validate(&shared, baram)?, validate(&separate, seats)?),
            (Ok(()), Ok(()))
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_non_room_loaders_reject_grid_options_with_records_disabled() -> Outcome<()> {
        use openkart_race_host::{Race, RacePack, Records};

        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        let [track, kart, character] = ["village_R01", "kart/cotton_9th", "dao"];
        let options = RaceOptions {
            mode: RaceMode::SpeedSolo,
            ..RaceOptions::new(LAPS)
        };
        let error = PreparedRace::load(&data, track, kart, character, options.clone(), REGION)
            .err()
            .expect("training must reject P2626 room modes");
        assert!(error.contains("ordinary time attack only"), "{error}");

        let (pack, _) = RacePack::discover_for_race(
            &data,
            REGION,
            Some([track, kart, character]),
            &mut |_| {},
        )?;
        let error = Race::load_from_pack(
            pack.with_records(Records::Disabled),
            track,
            kart,
            character,
            options,
            None,
            None,
            &mut |_| {},
        )
        .err()
        .expect("standalone loading must reject P2626 room modes");
        assert!(error.contains("ordinary time attack only"), "{error}");
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_room_prepares_each_stock_kart_in_all_four_modes() -> Outcome<()> {
        use openkart_race_host::{match_rules::RuleSource, Race, RacePack, SpeedGrade};

        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        for (kart, id, grade, speed_start_force, boost_times) in [
            ("kart/cotton_9th", 849, 6, 3636.321_f32, (2900., 4300.)),
            ("kart_/baramX", 1202, 7, 3738.788_f32, (2970., 4350.)),
        ] {
            let rider = Rider {
                kart: Some(kart.into()),
                character: Some("dao".into()),
                ..Default::default()
            };
            for (items, team) in [(false, false), (true, false), (false, true), (true, true)] {
                let track = if items { "village_I01" } else { "village_R01" };
                let mode = RaceMode::grid(items, team);
                // Exercise the shared driver loader and the ordered per-seat reader.
                let rules = Rules {
                    rider: (!team).then(|| rider.clone()),
                    riders: team.then(|| vec![rider.clone(); 2]),
                    teams: team.then(|| vec![1, 2]),
                    items: items.then(|| ItemRules {
                        seed: 1,
                        boxes: vec![],
                    }),
                    ..Default::default()
                };
                let (_, room) = prepare(&rules, Source::legacy(&data), track, 2, RaceId(42))
                    .map_err(|err| format!("{kart} in {}: {err}", mode.as_str()))?;
                let manifest = &room.manifest().rules;
                assert_eq!(manifest.mode, mode);
                assert_eq!(manifest.speed, SpeedGrade::Standard);
                assert_eq!(manifest.teams.is_some(), team);
                assert_eq!(manifest.items.is_some(), items);
                assert_eq!(manifest.peers.len(), usize::from(team));
                assert_eq!(room.team_nitro_pools().is_some(), team && !items);
                for source in std::iter::once(&manifest.source)
                    .chain(manifest.peers.iter().map(|peer| &peer.source))
                {
                    assert!(
                        matches!(source, RuleSource::Legacy { kart_id: Some(actual), .. } if *actual == id)
                    );
                }

                // The focused driver loads through the same disabled-records entry as run.
                let (mut pack, _) = RacePack::discover_for_race(
                    &data,
                    REGION,
                    Some([track, kart, "dao"]),
                    &mut |_| {},
                )?;
                let model = kart.split_once('/').unwrap().1;
                assert_eq!(pack.registered_kart(model)?, Some((id, grade)));
                let race = Race::load_room_from_pack(
                    pack,
                    track,
                    kart,
                    "dao",
                    rules.options(),
                    None,
                    &mut |_| {},
                )?;
                assert!(race.recording_disabled_reason().is_some());
                let mut driver = race.into_headless_session()?;
                let words = driver
                    .engine
                    .simulation_read(driver.session, 1, 0, 0, 0, 313)?;
                let start = if items {
                    (2300., 1000.)
                } else {
                    (f64::from(speed_start_force), 1500.)
                };
                assert_eq!((words[267], words[312]), start);
                assert_eq!((words[309], words[310]), boost_times);
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_time_attack_keeps_each_karts_stock_speed_parameters() -> Outcome<()> {
        use openkart_race_host::SpeedGrade;

        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        for (kart, standard_force, s2_force) in [
            ("kart/cotton_9th", 3636.321_f32, 3968.4092_f32),
            ("kart_/baramX", 3738.788_f32, 4078.788_f32),
        ] {
            for (speed, forward, start_force) in [
                (SpeedGrade::Standard, 2300., standard_force),
                (SpeedGrade::S2, 2500., s2_force),
            ] {
                let options = RaceOptions {
                    speed,
                    ..RaceOptions::new(LAPS)
                };
                let mut driver =
                    PreparedRace::load(&data, "village_R01", kart, "dao", options, REGION)?
                        .into_headless_session()?;
                let words = driver
                    .engine
                    .simulation_read(driver.session, 1, 0, 0, 0, 313)?;
                assert_eq!(
                    (words[72], words[267], words[312]),
                    (forward, f64::from(start_force), 1500.)
                );
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_room_does_not_use_time_attack_speeds_or_wrong_model_owners() {
        use openkart_race_host::SpeedGrade;

        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        for (kart, speed, reason) in [
            ("kart/cotton_9th", SpeedGrade::S2, "require standard speed"),
            ("kart/baramX", SpeedGrade::Standard, "missing kart asset"),
        ] {
            let options = RaceOptions {
                speed,
                mode: RaceMode::SpeedSolo,
                ..RaceOptions::new(LAPS)
            };
            let error = GridPack::new(&data, REGION, "village_R01", options)
                .driver(kart, "dao", None)
                .err()
                .unwrap();
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_room_rejects_explicit_builds_before_assembly() {
        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        for (kart, id) in [("kart/cotton_9th", 849), ("kart_/baramX", 1202)] {
            for (items, team) in [(false, false), (true, false), (false, true), (true, true)] {
                let track = if items { "village_I01" } else { "village_R01" };
                let options = RaceOptions {
                    mode: RaceMode::grid(items, team),
                    ..RaceOptions::new(LAPS)
                };
                let error = GridPack::new(&data, REGION, track, options)
                    .driver(
                        kart,
                        "dao",
                        Some(RaceEquipmentSelection {
                            kart_item_id: Some(id),
                            factory_abilities: Some(vec![101]),
                            ..Default::default()
                        }),
                    )
                    .err()
                    .unwrap();
                assert!(
                    error.contains("P2626 rooms require stock vehicles"),
                    "{error}"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_room_preflight_rejects_item_courses_without_boxes() {
        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        let rules = Rules {
            items: Some(ItemRules {
                seed: 1,
                boxes: vec![],
            }),
            ..Rules::default()
        }
        .with_defaults("kart/cotton_9th", "dao");
        let error = prepare(&rules, Source::legacy(data), "village_R01", 2, RaceId(42))
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("item-solo") && error.contains("village_R01"),
            "{error}"
        );
        assert!(error.contains("item boxes"), "{error}");
    }

    #[test]
    fn reload_is_bounded_and_rearms_only_after_input() {
        let mut seat = Reload::default();
        let grace = LIMITS.grace_steps;
        let until = LIMITS.reconnect_steps();
        assert!(!seat.active(0, grace.into(), false));
        assert!(seat.request(0, 0));
        assert!(!seat.active(grace - 1, (grace - 1).into(), false));
        assert!(seat.active(grace, grace.into(), false));
        // The original link recovers briefly, then goes quiet near expiry.
        assert!(!seat.active(until - 101, 0, true));
        assert!(seat.request(until - 1, 99));
        assert!(!seat.request(until, 100));
        assert!(!seat.request(until + 1, 101));
        let last = until + grace - 100;
        let mut abandoned = seat;
        assert!(!abandoned.active(last, grace.into(), false));
        seat.on_admission();
        assert!(!seat.request(last, grace.into()));
        assert!(!seat.active(last, grace.into(), true));
        assert!(seat.request(last + 1, 0));
        assert!(seat.active(last + 1 + grace, grace.into(), false));
    }

    #[test]
    fn admission_does_not_renew_the_reconnect_window() {
        let mut seat = Reload::default();
        let until = LIMITS.reconnect_steps();
        seat.on_admission();
        assert!(seat.request(0, 0));
        assert!(!seat.active(1, 0, true)); // Original link still driving.
        seat.on_admission();
        assert!(seat.request(until - 1, 0));
        assert!(!seat.request(until, 0));

        let mut resumed = Reload::default();
        assert!(resumed.request(0, 0));
        resumed.on_admission();
        assert!(!resumed.active(1, 0, true)); // New link actually drove.
        assert!(resumed.request(2, 0));
        assert!(resumed.request(until, 0));
    }

    #[test]
    fn late_preparation_cannot_acknowledge_an_exhausted_missing_input_budget() {
        let mut seat = Reload::default();
        let cap = LIMITS.reconnect_steps();
        assert!(seat.request(100, 100));
        assert!(seat.request(cap - 1, (cap - 1).into()));
        assert!(seat.active(cap - 1, (cap - 1).into(), false));
        assert!(!seat.request(cap, cap.into()));
        assert!(!seat.active(cap, cap.into(), false));
    }

    #[test]
    #[ignore = "P3563 and QUIC loopback"]
    fn m5_spectator_cannot_drive() -> Outcome<()> {
        spectator_room().map(drop)
    }

    #[test]
    #[ignore = "P3563"]
    fn spectator_never_inherits_a_driver_input_stream() -> Outcome<()> {
        let race = RaceId(42);
        let a = build(&mut crate::m3::load()?, 2, race)?;
        let mut seats = (1..=2)
            .map(|i| Seat::new(&a.manifest().roster, ParticipantId(i), POLICY))
            .collect::<Result<Vec<_>, _>>()?;
        seats[0].held = 1;
        seats[0].ack = 42;
        seats[0].tape.push(Some(Controls(1, vec![1])));
        let update = Broadcast::new(&a, &seats, 0, World::capture(&a));
        for full in [false, true] {
            let own = update.snapshot(&a, Some(0), full, false);
            assert_eq!((own.owner, own.held, own.cars[0].2), (1, 1, 42));
            assert_eq!(own.history, seats[0].tape);
            for render in [false, true] {
                let snapshot = update.snapshot(&a, None, full, render);
                let public: NetworkSnapshot = decode(race, &encode(race, &snapshot)?)?;
                assert_eq!((public.owner, public.held, public.cars[0].2), (0, 0, 0));
                assert!(public.history.is_empty() && public.ahead.is_none());
            }
        }
        Ok(())
    }

    pub(super) fn spectator_room() -> Outcome<(u64, usize)> {
        let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
        let dir = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
        let path = dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let source = Source::legacy(&data);
        let server = std::thread::spawn(move || {
            serve(
                &Rules::default(),
                "127.0.0.1:0",
                2,
                "village_R01",
                Source::legacy(&data),
                path.to_str().unwrap(),
                &|addr| tx.send(addr).unwrap(),
            )
        });
        let addr = rx.recv_timeout(Duration::from_secs(60))?;
        let rt = runtime()?;
        let watch = Invite::load(&dir.join("watch.json"))?;
        let race = RaceId(watch.race);
        let (_, a) = prepare(&Rules::default(), source, "village_R01", watch.count, race)?;
        let mut peers = vec![];
        for name in ["1", "2", "watch"] {
            let inv = Invite::load(&dir.join(format!("{name}.json")))?;
            assert_eq!(inv.race, race.0);
            let h = Hello {
                predict_grid: false,
                render_grid: false,
                seat: inv.seat,
                token: inv.token,
                loaded: Agreement::from(a.manifest()),
            };
            peers.push(rt.block_on(transport::connect(
                addr,
                &inv.cert,
                &transport::fingerprint(&inv.cert),
                race,
                h,
            ))?);
        }
        let mut baseline = false;
        let mut attempted = false;
        // Shared-world rooms send periodic reliable baselines instead of
        // datagrams. Exercise the same spectator restriction on either path.
        let mut inspect = |i: usize, link: &Link, s: &NetworkSnapshot, full: bool| -> Outcome<()> {
            assert_eq!(s.cars.len(), 2);
            assert!(s.cars.iter().all(|c| c.2 == 0));
            if i == 2 {
                assert_eq!((s.owner, s.held), (0, 0));
                assert!(s.history.is_empty() && s.ahead.is_none());
                if baseline {
                    let t = s.end + 5;
                    link.datagram(encode(
                        race,
                        &Inputs {
                            participant: 1,
                            rows: vec![(t, u64::from(t) + 1, Controls::default())],
                        },
                    )?);
                    attempted = true;
                }
                baseline |= full;
            }
            Ok(())
        };
        let mut results = vec![None; 3];
        let until = Instant::now() + Duration::from_secs(20);
        while results.iter().any(Option::is_none) {
            assert!(Instant::now() < until);
            for (i, (_, link, _)) in peers.iter_mut().enumerate() {
                while let Some(m) = link.poll() {
                    match m {
                        Reliable::Baseline(s) => inspect(i, link, &s, true)?,
                        Reliable::Result(r) => results[i] = Some(r),
                        _ => (),
                    }
                }
                while let Some(b) = link.packet() {
                    inspect(i, link, &decode(race, &b)?, false)?;
                }
            }
            sleep(Duration::from_millis(2));
        }
        assert!(attempted);
        assert!(results.iter().all(|r| r == &results[0]));
        assert_eq!(results[0].as_ref().unwrap().dnf, [1, 2]);
        for (_, link, _) in &peers {
            assert!(link.send(Reliable::Receipt(results[0].clone().unwrap())));
        }
        server.join().unwrap()?;
        let queued = peers
            .iter()
            .map(|(_, link, _)| link.queued())
            .sum::<usize>();
        assert_eq!(queued, 0);
        drop(peers);
        let wal = wal::Wal::open(&dir.join("results.wal"))?;
        assert_eq!(
            wal.receipts().collect::<Vec<_>>(),
            [(race, results[0].as_ref().unwrap())]
        );
        drop(wal);
        std::fs::remove_dir_all(dir)?;
        Ok((race.0, queued))
    }
}

#[cfg(test)]
#[path = "soak.rs"]
mod soak;

#[cfg(test)]
#[path = "m6.rs"]
mod m6;

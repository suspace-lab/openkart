//! Isolated LAN rooms. Invite files are bearer secrets.
mod admission;
mod cadence;
mod selections;
pub use selections::Choice;
pub(crate) use selections::Pick;
pub mod code;
mod display;
mod native;
pub use native::{NativeClient, NativeFrame};
mod record;
mod seat_profiles;
use super::*;
use admission::{preflight, prepare};
use display::Display;
use openkart_race_host::{
    authority::{valid_finish_order, AdmissionError, Limits, Phase},
    EquipmentItem, GridPack, PreparedRace, RaceEquipmentSelection, RaceMode, RaceOptions, Region,
};
#[cfg(test)]
use prediction::Prediction;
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
    // None for fixed grids, empty while choosing, populated for retries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    choices: Option<Vec<Choice>>,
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
        let data = std::fs::read(path).map_err(|e| {
            format!(
                "{} {}: {e}",
                crate::player_text("invite_path"),
                path.display()
            )
        })?;
        // An invalid invitation may contain credentials. Never echo its contents.
        let mut invite: Self = serde_json::from_slice(&data).map_err(|e| {
            format!(
                "{} {}: invalid JSON at line {}, column {}",
                crate::player_text("invite_path"),
                path.display(),
                e.line(),
                e.column()
            )
        })?;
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
        let written = (|| -> Outcome<()> {
            f.write_all(&serde_json::to_vec(self)?)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    // Hosting controls stay local and never enter the agreement or recording.
    #[serde(skip)]
    codes: code::Mode,
    #[serde(skip)]
    player_defaults: bool,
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
/// Use pack selectors and race equipment only. Profile paths stay local.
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
    equipment: Option<Box<RaceEquipmentSelection>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rider_color: Option<u32>,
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
    /// Require one rank or DNF per racer and return ranks in immutable grid order.
    /// Finishers name slots, while DNFs name participants. Neither is a row index.
    pub fn validated_ranks(&self, roster: &Roster) -> Result<Vec<Option<u8>>, String> {
        let entries = roster.entries();
        if !valid_finish_order(self.steps, self.ranked.iter().map(|e| (e.step, e.time_ms))) {
            return Err("Invalid finish order or time".into());
        }
        let mut ranks = vec![None; entries.len()];
        let mut seen = vec![false; entries.len()];
        for (index, event) in self.ranked.iter().enumerate() {
            let row = entries
                .iter()
                .position(|e| e.slot == event.slot)
                .ok_or("Unknown finisher slot")?;
            if seen[row] || usize::from(event.rank) != index + 1 {
                return Err("Invalid finish order".into());
            }
            seen[row] = true;
            ranks[row] = Some(event.rank);
        }
        for &id in &self.dnf {
            let row = roster.index(roster.race(), ParticipantId(id))?;
            if seen[row] {
                return Err("Duplicate result for DNF participant".into());
            }
            seen[row] = true;
        }
        if seen.contains(&false) {
            return Err("Incomplete race receipt".into());
        }
        Ok(ranks)
    }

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
    fn finish(
        &self,
        results: &openkart_race_host::authority::Results,
        bonuses: &[openkart_race_host::AwardBonus],
    ) -> Finish {
        let mut result = Finish::from(results);
        result.details_by_seat = self.result_details(
            results.manifest.roster.entries().len(),
            &result.ranked,
            bonuses,
        );
        result
    }

    fn result_details(
        &self,
        count: usize,
        ranked: &[Event],
        bonuses: &[openkart_race_host::AwardBonus],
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
                let bonus = bonuses
                    .get(event.slot as usize)
                    .copied()
                    .unwrap_or_default();
                (detail.rp, detail.lucci) = bonus.apply(award.rp, award.lucci);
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
            Some(path) => read_rules(path).map_err(|e| {
                format!(
                    "{} {}: {e}",
                    crate::player_text("rules_path"),
                    path.display()
                )
            }),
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

    fn validate_grid(&self, count: u8) -> Result<(), AdmissionError> {
        if !(2..=8).contains(&count) {
            return Err("Expected 2–8 driving seats".into());
        }
        if self.awards.len() > usize::from(count) {
            return Err("More awards than room seats".into());
        }
        for seat in 0..usize::from(count) {
            if let Some(guild) = self.rider_at(seat).and_then(|r| r.guild.as_deref()) {
                openkart_race_host::rider_nickname(guild)
                    .map_err(|e| AdmissionError::new(Some(seat), e))?;
            }
        }
        let count = usize::from(count);
        if let Some((slot, _)) = self
            .profile_names
            .iter()
            .enumerate()
            .skip(count)
            .find(|(_, name)| name.is_some())
        {
            return Err(AdmissionError::new(
                Some(slot),
                "Seat profile outside the room grid".into(),
            ));
        }
        if let Some(rows) = &self.riders {
            if self.rider.is_some() || rows.len() != count {
                let slot = self.rider.is_none().then_some(rows.len().min(count));
                return Err(AdmissionError::new(
                    slot,
                    "Expected one shared rider or one rider per grid slot".into(),
                ));
            }
        }
        Ok(())
    }
    // The invitation already fixes the seat count. Check the same starting
    // order and team assignments before loading any driver or reserving a seat.
    fn roster(&self, count: u8, race: RaceId) -> Result<Roster, AdmissionError> {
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
            roster = roster.with_teams(ids.clone()).map_err(|e| {
                let count = usize::from(count);
                let slot = ids
                    .iter()
                    .take(count)
                    .position(|id| !(1..=8).contains(id))
                    .or_else(|| (ids.len() != count).then_some(ids.len().min(count)));
                AdmissionError::new(slot, e.into())
            })?;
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

    fn nicknames(&self, count: u8) -> Result<Vec<String>, AdmissionError> {
        self.validate_grid(count)?;
        (0..usize::from(count))
            .map(|slot| {
                let name = self
                    .rider_at(slot)
                    .and_then(|r| r.nickname.as_deref())
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| self.profile_names.get(slot)?.as_deref());
                openkart_race_host::room_nickname(slot, name.unwrap_or_default())
                    .map_err(|e| AdmissionError::new(Some(slot), e))
            })
            .collect()
    }

    pub fn display_rider(&self, path: &Path) -> Result<Self, String> {
        let invite = Invite::load(path)?;
        self.roster(invite.count, RaceId(invite.race))
            .map_err(|e| e.to_string())?;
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

    pub fn rider_color(&self) -> Option<u32> {
        self.rider.as_ref()?.rider_color
    }

    pub fn equipment(&self) -> Option<RaceEquipmentSelection> {
        let rider = self.rider.as_ref()?;
        let mut gear = rider.equipment.as_deref().cloned().unwrap_or_default();
        for (slot, id) in [
            (&mut gear.goggle_id, rider.goggle_id),
            (&mut gear.head_band_id, rider.head_band_id),
            (&mut gear.balloon_id, rider.balloon_id),
            (&mut gear.pet_id, rider.pet_id),
            (&mut gear.flying_pet_id, rider.flying_pet_id),
        ] {
            if let Some(id) = id {
                *slot = Some(EquipmentItem::Id(id));
            }
        }
        (gear != RaceEquipmentSelection::default()).then_some(gear)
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
        let rules = Rules::load(Some(Path::new(args.get(1).ok_or("missing rules path")?)))?;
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
        let mut driver = match self {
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
        }?;
        if let Some(color) = rider.rider_color() {
            driver.set_room_rider_color(color)?;
        }
        Ok(driver)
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

#[cfg(test)]
fn build(p: &mut PreparedRace, count: u8, race: RaceId) -> Outcome<Authority> {
    configured(p, count, race, &Rules::default())
}
#[cfg(test)]
fn configured(p: &mut PreparedRace, count: u8, race: RaceId, rules: &Rules) -> Outcome<Authority> {
    let roster = rules.roster(count, race)?;
    let peers = std::iter::empty();
    Ok(admission::configure_grid(p, roster, rules, peers)?)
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
        l.send(self.baseline_message(a, driver, render)?);
        Ok(())
    }

    fn baseline_message(
        &self,
        a: &mut Authority,
        driver: Option<usize>,
        render: bool,
    ) -> Outcome<Reliable> {
        let mut s = self.snapshot(a, driver, true, true);
        if render {
            s.frames.extend_from_slice(a.frames());
            if !s.frames.iter().all(native::finite) {
                return Err("invalid authority presentation".into());
            }
        }
        if let Some(i) = driver {
            let obs = a.observe(self.seats[i].id)?;
            s.ahead = Some(std::array::from_fn(|j| obs.ahead[j].map(|point| point[0])));
        }
        Ok(Reliable::Baseline(Box::new(s)))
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

const SERVER_USAGE: &str = "direct-server [--rules FILE] [--player-defaults] [--room-codes | --guest-code] [--seat-profile SEAT FILE]... [--rounds N] (IP:PORT COUNT TRACK DATA [NEW_INVITE_DIR] | --content DIR --kart ID --character ID IP:PORT COUNT TRACK [NEW_INVITE_DIR])...";
const CLIENT_USAGE: &str = "direct-client [--rules FILE] [--drive|--display] IP:PORT TRACK DATA INVITE_JSON SHA256\n       direct-client [--rules FILE] [--drive|--display] --content DIR --kart ID --character ID IP:PORT TRACK INVITE_JSON SHA256";

fn help_requested() -> bool {
    let mut args = std::env::args_os().skip(1);
    args.len() == 1 && args.next().is_some_and(|s| s == "--help" || s == "-h")
}

pub fn server() -> Outcome<()> {
    if help_requested() {
        println!(
            "Usage: {SERVER_USAGE}
       direct-server --verify RECORDING (DATA | --content DIR --kart ID --character ID)
       direct-server --recover JOURNAL

Trusted LAN only. 127.0.0.1 is local to this machine.
--rules FILE         Use the same rules file on every client.
--player-defaults    Use each driver’s active profile equipment.
--room-codes         Print private driver codes for a trusted LAN (TCP and UDP, same port).
--guest-code         Only issue a code for seat 2 in a two-driver room.
--seat-profile SEAT FILE  Load the nickname for one seat (1-based).
NEW_INVITE_DIR       Omit for a single room to use a fresh directory under ~/.openkart/rooms.
--rounds N           Run 2–65535 races in one room, with fresh invitations and PIN each round.
Share codes privately. For file invitations, verify the PIN through a trusted channel.
{}",
            crate::player_text("server")
        );
        return Ok(());
    }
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
    if let [flag, rest @ ..] = remaining {
        if flag == "--player-defaults" {
            rules.player_defaults = true;
            remaining = rest;
        }
    }
    match remaining {
        [flag, rest @ ..] if flag == "--room-codes" || flag == "--guest-code" => {
            rules.codes = if flag == "--guest-code" {
                code::Mode::Guest
            } else {
                code::Mode::All
            };
            remaining = rest;
        }
        _ => {}
    }
    rules.load_seat_profiles(&mut remaining)?;
    let rounds = parse_rounds(&mut remaining)?;
    while !remaining.is_empty() {
        let (source, bind, n, track, tail) = match remaining {
            [flag, ..] if flag == "--content" => {
                if remaining.len() < 9 {
                    return Err("expected --content DIR --kart ID --character ID IP:PORT COUNT TRACK [NEW_INVITE_DIR]".into());
                }
                let (selectors, room) = remaining.split_at(6);
                let [bind, n, track, tail @ ..] = room else {
                    unreachable!()
                };
                (Source::content(selectors)?, bind, n, track, tail)
            }
            [bind, n, track, data, tail @ ..] => (Source::legacy(data), bind, n, track, tail),
            _ => return Err("expected IP:PORT COUNT TRACK DATA [NEW_INVITE_DIR]".into()),
        };
        let (dir, next) = match tail {
            [dir, next @ ..] => (expand_home(dir)?, next),
            [] if rooms.is_empty() => (new_invitation_path()?, tail),
            [] => return Err("expected NEW_INVITE_DIR for each room".into()),
        };
        let n = n.parse()?;
        if matches!(rules.codes, code::Mode::Guest) && n != 2 {
            return Err("--guest-code requires two drivers".into());
        }
        rules
            .validate_grid(n)
            .map_err(|e| rules.preflight_error(&source, track, e))?;
        rooms.push((source, bind, n, track, dir));
        remaining = next;
    }
    if rooms.is_empty() {
        return Err(SERVER_USAGE.into());
    }
    if let Some(rounds) = rounds {
        let [(source, bind, n, track, dir)] = rooms.as_slice() else {
            return Err("--rounds requires exactly one room".into());
        };
        return serve_series(&rules, bind, *n, track, source, dir, rounds);
    }
    run_rooms(rooms.into_iter(), |(source, bind, n, track, dir)| {
        serve(&rules, bind, n, track, source, &dir, |_| {
            println!("invites={dir}");
        })
        .map(drop)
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

/// Expand only a leading home marker, including one escaped by terminal paste.
/// Leave shell variables, interior backslashes and literal ./~/ paths alone.
pub fn expand_home(path: &str) -> Result<String, String> {
    let Some(rest) = path.strip_prefix(r"\~").or_else(|| path.strip_prefix('~')) else {
        return Ok(path.to_owned());
    };
    if !rest.is_empty() && !rest.starts_with(std::path::is_separator) {
        return Ok(path.to_owned());
    }
    let mut home = std::env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or("Cannot find home directory. Use an absolute path.")?
        .into_os_string();
    home.push(rest);
    home.into_string()
        .map_err(|_| "Invalid home directory".into())
}

/// Pick a destination without touching disk until the server is ready.
pub fn new_invitation_path() -> Outcome<String> {
    let suffix = u64::from_le_bytes(transport::random()?[..8].try_into()?);
    Ok(expand_home(&format!("~/.openkart/rooms/{suffix:016x}"))?)
}

fn create_invitation_directory(dir: &str) -> Outcome<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let path = Path::new(dir);
    if let Some(parent) = path.parent().filter(|_| path.file_name().is_some()) {
        builder.recursive(true).create(parent).map_err(|e| {
            format!(
                "{} {}: {e}",
                crate::player_text("new_directory"),
                parent.display()
            )
        })?;
    }
    // Only the parents may be shared. Never reuse invitations or recordings.
    builder.recursive(false).create(path).map_err(|e| {
        let message = if e.kind() == std::io::ErrorKind::AlreadyExists {
            crate::player_text("existing_directory")
        } else {
            crate::player_text("new_directory")
        };
        format!("{message} {dir}: {e}").into()
    })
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
    create_invitation_directory(dir)?;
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
                let hint = if matches!(rules.codes, code::Mode::Off) {
                    "round"
                } else {
                    "code_round"
                };
                println!(
                    "Round {round}/{rounds} ({}s) {}",
                    (TICK * LIMITS.loading_steps).as_secs(),
                    crate::player_text(hint)
                );
            },
        )?;
        if round < rounds {
            println!(
                "Round {round} complete. Close the previous race window. {}",
                crate::player_text("next")
            );
        }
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
        let multiple = jobs.len() > 1;
        let mut result = Ok(());
        for job in jobs {
            if let Err(e) = job.join().unwrap_or_else(|_| Err("room panicked".into())) {
                // main reports the final error. Only parallel hosts need
                // an immediate diagnostic while other rooms are running.
                if multiple {
                    eprintln!("room failed: {e}");
                }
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
    let nicknames = rules
        .nicknames(n)
        .map_err(|e| rules.preflight_error(&source, track, e))?;
    let race = RaceId(u64::from_be_bytes(transport::random()?[..8].try_into()?));
    let roster = rules.roster(n, race)?;
    let initial = if rules.player_defaults {
        None
    } else {
        Some(preflight(rules, source.clone(), track, n, race)?.1)
    };
    let rt = runtime()?;
    let _guard = rt.enter();
    let (ep, cert) = transport::server(bind.parse()?)?;
    let addr = ep.local_addr()?;
    let (mut pending, mut requests, picks) = transport::listen_room(ep.clone(), race);
    let mut reloads = [Reload::default(); 8];
    #[cfg(test)]
    let _active = soak::ActiveRoom::enter(roster.entries().len());
    let mut tickets = vec![];
    let mut seats = vec![];
    let mut links: Vec<Option<Link>> = vec![];
    create_invitation_directory(dir)?;
    let mut store = wal::Wal::open(&Path::new(dir).join("results.wal"))?;
    let mut viewer = Ticket::new(0)?;
    Invite {
        race: race.0,
        count: n,
        seat: 0,
        cert: cert.clone(),
        token: viewer.initial(),
        nicknames: nicknames.clone(),
        choices: rules.player_defaults.then(Vec::new),
        reconnect: false,
    }
    .save(&Path::new(dir).join("watch.json"))?;
    // A first finish on the last permitted step still opens the full
    // finish window. Avoid moving every seat's history on the same tick.
    let capacity = recording_capacity();
    let mut watch: Option<Link> = None;
    let mut invitations = Vec::new();
    for e in roster.entries() {
        let seat = e.slot + 1;
        let ticket = Ticket::new(seat)?;
        let invite = Invite {
            race: race.0,
            count: n,
            seat,
            cert: cert.clone(),
            token: ticket.initial(),
            nicknames: nicknames.clone(),
            choices: rules.player_defaults.then(Vec::new),
            reconnect: false,
        };
        invite.save(&Path::new(dir).join(format!("{seat}.json")))?;
        if matches!(rules.codes, code::Mode::All)
            || (matches!(rules.codes, code::Mode::Guest) && seat == 2)
        {
            invitations.push(invite);
        }
        tickets.push(ticket);
        let mut driver = Seat::new(&roster, e.participant, POLICY)?;
        driver.tape.reserve(capacity);
        seats.push(driver);
        links.push(None);
    }
    let mut lobby_codes = if invitations.is_empty() {
        None
    } else {
        Some(code::Lobby::publish(addr, track, rules, invitations)?)
    };
    println!("listen={addr} pin={}", transport::fingerprint(&cert));
    ready(addr);
    if let Some(lobby) = &lobby_codes {
        for (seat, code) in &lobby.codes {
            eprintln!("{} {seat}\n{code}", crate::player_text("private_code"));
        }
    }
    let mut selections = selections::Lobby::new(picks);
    let selected;
    let (rules, mut a) = if let Some(a) = initial {
        (rules, a)
    } else {
        selected = selections.collect(rules, race, &tickets, &viewer)?;
        let (_, a) = preflight(&selected, source, track, n, race)?;
        (&selected, a)
    };
    let m = a.manifest().clone();
    println!("ready=0/{n}");
    let lobby = Instant::now();
    a.begin_loading(0)?;
    let mut start = None;
    let mut ready_drivers = 0;
    let mut cursor = 0;
    let mut cadence = cadence::Cadence::default();
    let mut log = Vec::with_capacity(capacity);
    let mut inputs = Vec::with_capacity(usize::from(n));
    let mut digest_bytes = Vec::new();
    let mut times = Vec::with_capacity(capacity);
    let mut peak = (Duration::ZERO, 0, [Duration::ZERO; 4]);
    let mut depths = Vec::with_capacity(capacity);
    let mut predict = [false; 8];
    let mut render = [false; 8];
    let mut render_watch = false;
    let mut resync_after = [0; 8];
    let mut next = Instant::now();
    loop {
        let begin = Instant::now();
        let t = a.steps();
        selections.reply_to_late_joiners(&tickets, &viewer);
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
            predict[i] = h.predict_grid && t == 0;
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
            drop(lobby_codes.take());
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
        if cadence.due(a.steps(), &world.contacts) || a.phase() == Phase::Settling {
            let update = Broadcast::new(&a, &seats, cursor, world);
            if let Some(l) = &watch {
                update.baseline(l, &mut a, None, render_watch)?;
            }
            for (i, l) in links.iter().enumerate() {
                if let Some(l) = l {
                    update.baseline(l, &mut a, Some(i), render[i])?;
                }
            }
        }
        depths.push(
            links
                .iter()
                .flatten()
                .chain(&watch)
                .map(Link::queued)
                .max()
                .unwrap_or(0),
        );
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

    let result = rules.finish(&results, a.award_bonuses());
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
    if help_requested() {
        println!(
            "Usage: {CLIENT_USAGE}

Automatic driver by default. Use openkart run --connect for the native window.
Use the host's --rules file, your own invitation and the verified PIN for this round.
{}",
            crate::player_text("client")
        );
        return Ok(());
    }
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
        _ => return Err(CLIENT_USAGE.into()),
    };
    let connection = native::Connection::load(
        addr,
        track,
        source.clone(),
        Path::new(file),
        pin,
        rules.clone(),
    )
    .map_err(|error| match error.downcast::<AdmissionError>() {
        Ok(grid) => rules.preflight_error(&source, track, *grid).into(),
        Err(other) => other,
    })?;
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
    let (p, a) = preflight(&rules, source, &track, invite.count, race)?;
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
    let display = match mode {
        ClientMode::Automatic => None,
        ClientMode::Console { keyboard } => Some(Display::new(&p, a, keyboard)?),
        ClientMode::Native(output) => Some(Display::native(a, output)?),
    };
    let watching = invite.seat == 0;
    let rt = runtime()?;
    let hello = Hello {
        predict_grid: display.is_some() && !watching,
        render_grid,
        seat: invite.seat,
        token: invite.token,
        loaded: Agreement::from(m),
    };
    let (_ep, l, token) = rt.block_on(async {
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
    follow(&rt, l, &m.roster, invite.seat, display, lobby)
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
                boost: items && self.next.is_multiple_of(8),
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
    roster: &Roster,
    seat: u8,
    mut display: Option<Display>,
    lobby: Lobby,
) -> Outcome<()> {
    let race = roster.race();
    let console = display.as_ref().is_none_or(|d| d.output.is_none());
    macro_rules! log {
        ($($arg:tt)*) => {if console {std::println!($($arg)*)}};
    }
    let mut start = None;
    let mut end = 0;
    let mut driver = FollowDriver::default();
    let mut route = None;
    let mut pacing = None;
    let mut last_world = None;
    let mut cursor = EventCursor::default();
    let mut result = None;
    loop {
        let previous_end = end;
        while let Some(msg) = l.try_poll()? {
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
                    let world = s.world.as_ref().ok_or("unexpected snapshot mode")?;
                    if let Some(d) = &mut display {
                        d.baseline(&s, seat)?;
                    }
                    let initial = end == 0;
                    end = s.end;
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
                    cursor.admit(s.cursor);
                    if initial {
                        log!(
                            "baseline={end} racing={} cursor={} cars={:?}",
                            first + u64::from(end) > go,
                            s.cursor,
                            s.cars
                        );
                    }
                    last_world = s.world;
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
                    let world = last_world.as_ref().ok_or("missing final snapshot")?;
                    if end != r.steps
                        || world.scores != r.teams
                        || world.ranked != r.ranked
                        || TeamScore::winner(&world.scores) != r.winning_team
                    {
                        return Err("inconsistent final snapshot".into());
                    }
                    r.validated_ranks(roster)?;
                    r.validate_details(roster.entries().len())?;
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
        if l.packet().is_some() {
            return Err("server does not support ordered race frames".into());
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
mod tests;

#[cfg(test)]
#[path = "soak.rs"]
mod soak;

#[cfg(test)]
#[path = "m6.rs"]
mod m6;

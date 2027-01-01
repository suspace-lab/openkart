//! Nonblocking desktop handle for the regular direct client. Networking,
//! prediction, and input pacing stay on the same room worker as the CLI.
use super::{display::Transition, *};
use openkart_race_host::session::FieldStatus;
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{mpsc, Arc, OnceLock},
};
use tokio::sync::watch;

/// Frames are in immutable grid order. Only the local pose may be forecast.
/// A receipt is published once, after it matches the authority's result.
#[derive(Clone, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct NativeFrame {
    pub frames: Vec<RolloutFrame>,
    pub step: u32,
    pub receipt: Option<Finish>,
    pub status: FieldStatus,
}

type Update = Option<Result<NativeFrame, String>>;

pub(super) struct Output {
    pub first_poll: Option<mpsc::Receiver<()>>,
    pub manifest: Arc<OnceLock<Manifest>>,
    pub lobby_ready: LobbyState,
    pub keys: mpsc::Receiver<Transition>,
    pub frames: watch::Sender<Update>,
}

pub(super) struct Connection {
    pub addr: SocketAddr,
    pub track: String,
    pub source: Source,
    pub grid: Option<openkart_race_host::authority::GridBinding>,
    pub file: PathBuf,
    pub pin: String,
    pub rules: Arc<Rules>,
    pub invite: Invite,
    #[cfg(test)]
    pub connect_gate: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

impl Connection {
    pub fn load(
        addr: &str,
        track: &str,
        source: Source,
        file: &Path,
        pin: &str,
        rules: Rules,
    ) -> Outcome<Self> {
        let mut rules = rules;
        rules.select_drivers(addr, file, pin, || Ok(Choice::default()))?;
        let invite = Invite::load(file)?;
        rules.roster(invite.count, RaceId(invite.race))?;
        if invite.seat > invite.count {
            return Err("invalid room roster".into());
        }
        if transport::fingerprint(&invite.cert) != pin {
            return Err("certificate pin mismatch".into());
        }
        Ok(Self {
            addr: addr.parse()?,
            track: track.to_owned(),
            grid: None,
            source,
            file: file.to_owned(),
            pin: pin.to_owned(),
            rules: Arc::new(rules),
            invite,
            #[cfg(test)]
            connect_gate: None,
        })
    }
}

pub struct NativeClient {
    rules: Arc<Rules>,
    nicknames: Vec<String>,
    manifest: Arc<OnceLock<Manifest>>,
    lobby_ready: LobbyState,
    seat: u8,
    count: u8,
    connection: Option<Connection>,
    keys: Option<mpsc::SyncSender<Transition>>,
    frames: Option<watch::Receiver<Update>>,
    mask: u8,
    finished: bool,
    worker: Option<std::thread::JoinHandle<()>>,
    first_poll: Option<mpsc::Sender<()>>,
}

impl Drop for NativeClient {
    fn drop(&mut self) {
        // Releasing the receiver also cancels a pending QUIC handshake. Join
        // before another window attempts to use the same rotating invite.
        // A failed or cancelled mount must also release a worker waiting
        // for the display, without connecting or rotating the invitation.
        self.first_poll.take();
        self.frames.take();
        self.keys.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl NativeClient {
    /// Parse the invite without consuming it. A seat of zero is read-only.
    /// Start only once the window is ready to drive.
    pub fn new(
        addr: &str,
        track: &str,
        data: &Path,
        file: &Path,
        pin: &str,
        rules: Option<&Path>,
    ) -> Result<Self, String> {
        Self::with_rules(addr, track, data, file, pin, Rules::load(rules)?)
    }

    /// Use the same parsed rules for rendering and admission, even if the
    /// file changes while the native client is preparing the race.
    pub fn with_rules(
        addr: &str,
        track: &str,
        data: &Path,
        file: &Path,
        pin: &str,
        rules: Rules,
    ) -> Result<Self, String> {
        Self::with_source(addr, track, Source::legacy(data), file, pin, rules)
    }
    pub fn with_source(
        addr: &str,
        track: &str,
        source: Source,
        file: &Path,
        pin: &str,
        rules: Rules,
    ) -> Result<Self, String> {
        let connection =
            Connection::load(addr, track, source, file, pin, rules).map_err(|e| e.to_string())?;
        Ok(Self::from_connection(connection))
    }

    /// Freeze the renderer's complete starting order before the worker opens its local data.
    pub fn bind_grid(
        &mut self,
        grid: &openkart_race_host::authority::GridBinding,
    ) -> Result<(), String> {
        self.connection.as_mut().ok_or("Already connected")?.grid = Some(grid.clone());
        Ok(())
    }

    /// Use the qualified selectors resolved by the desktop. Only gameplay
    /// identity must match when the network worker reopens the collection.
    pub fn with_content(
        addr: &str,
        root: &Path,
        race: &openkart_race_host::Race,
        file: &Path,
        pin: &str,
    ) -> Result<Self, String> {
        let ([track, kart, character], _) = race.check_content()?;
        let source = Source::Content {
            root: root.into(),
            kart: kart.clone(),
            character: character.clone(),
        };
        let mut client = Self::with_source(addr, track, source, file, pin, Rules::default())?;
        client.bind_grid(&race.frozen_grid()?)?;
        Ok(client)
    }

    fn from_connection(connection: Connection) -> Self {
        Self {
            rules: connection.rules.clone(),
            nicknames: connection.invite.nicknames.clone(),
            manifest: Default::default(),
            lobby_ready: watch::Sender::new(None),
            seat: connection.invite.seat,
            count: connection.invite.count,
            connection: Some(connection),
            keys: None,
            frames: None,
            mask: 0,
            finished: false,
            worker: None,
            first_poll: None,
        }
    }
    /// True only for a saved driver ticket. First joins must not start
    /// countdown while the desktop is still loading graphics.
    pub fn reconnecting(&self) -> bool {
        self.seat != 0 && self.connection.as_ref().is_some_and(|c| c.invite.reconnect)
    }

    pub fn seat(&self) -> u8 {
        self.seat
    }
    pub fn count(&self) -> u8 {
        self.count
    }

    /// Authenticated driver's loading progress until countdown starts.
    pub fn lobby_ready(&self) -> Option<(u8, u8)> {
        self.lobby_ready
            .borrow()
            .map(|(ready, _)| (ready, self.count))
    }

    /// Remaining host loading budget, anchored to receipt of the lobby report.
    pub fn lobby_remaining(&self) -> Option<Duration> {
        self.lobby_ready
            .borrow()
            .map(|(_, deadline)| deadline.saturating_duration_since(Instant::now()))
    }

    /// Host labels in grid order. An empty list uses the display fallback.
    pub fn nicknames(&self) -> &[String] {
        &self.nicknames
    }

    /// Available after admission and retained across all display updates.
    pub fn manifest(&self) -> Option<&Manifest> {
        self.manifest.get()
    }

    pub fn item_teams(&self) -> bool {
        self.rules.teams.is_some()
    }

    /// The requested layout remains available after start. An empty slice
    /// selects local course markers, while None disables items.
    pub fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        self.rules.items.as_ref().map(|i| i.boxes.as_slice())
    }

    /// A returning driver with a bound desktop grid may start local
    /// preparation early. Its first poll releases the connection handshake.
    /// Unbound clients, first joins and spectators connect immediately.
    pub fn start(&mut self) -> Result<(), String> {
        let returning = self.reconnecting();
        let connection = self.connection.take().ok_or("room already started")?;
        let first_poll = (returning && connection.grid.is_some()).then(|| {
            let (tx, rx) = mpsc::channel();
            self.first_poll = Some(tx);
            rx
        });
        let (tx, keys) = mpsc::sync_channel(64);
        let (frames, rx) = watch::channel(None);
        // Only the newest display matters. A slow renderer must never block
        // the transport or drop an input transition or the final receipt.
        let manifest = self.manifest.clone();
        let lobby_ready = self.lobby_ready.clone();
        let worker = std::thread::Builder::new()
            .name("direct-client".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let output = Output {
                    first_poll,
                    manifest,
                    lobby_ready,
                    keys,
                    frames: frames.clone(),
                };
                if let Err(e) = run_client(connection, ClientMode::Native(output)) {
                    frames.send_replace(Some(Err(e.to_string())));
                }
            })
            .map_err(|e| e.to_string())?;
        self.worker = Some(worker);
        self.keys = Some(tx);
        self.frames = Some(rx);
        Ok(())
    }

    /// Submit changes in Action::mask order, including short taps between draws.
    pub fn drive(&mut self, mask: u8) -> Result<(), String> {
        if self.seat == 0 || self.finished || mask == self.mask {
            return Ok(());
        }
        self.enqueue(Transition::Held(mask))?;
        self.mask = mask;
        Ok(())
    }

    /// Request a checkpoint reset on the next live input step. Only the
    /// authority can accept it. Held controls survive the tap.
    pub fn reset(&mut self) -> Result<(), String> {
        if self.seat == 0 || self.finished {
            return Err("no active driver".into());
        }
        self.enqueue(Transition::Reset)
    }

    fn enqueue(&self, change: Transition) -> Result<(), String> {
        let keys = self.keys.as_ref().ok_or("room not started")?;
        match keys.try_send(change) {
            Ok(()) => (),
            Err(mpsc::TrySendError::Full(_)) => return Err("room input queue full".into()),
            // poll delivers the final result (or the worker error).
            Err(mpsc::TrySendError::Disconnected(_)) => (),
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Result<Option<NativeFrame>, String> {
        if self.finished {
            return Ok(None);
        }
        if let Some(ready) = self.first_poll.take() {
            // If local validation failed, deliver its actual error below.
            let _ = ready.send(());
        }
        let rx = self.frames.as_mut().ok_or("room not started")?;
        if matches!(rx.has_changed(), Ok(false)) {
            return Ok(None);
        }
        // A channel may already be closed when the renderer reads the receipt.
        let value = rx.borrow_and_update();
        if !value.has_changed() {
            return Err("direct client stopped before settlement".into());
        }
        let frame = value.as_ref().ok_or("missing room update")?.clone()?;
        self.finished = frame.receipt.is_some();
        Ok(Some(frame))
    }
}

pub(super) fn refresh_pose(generated: bool, native: bool, previous: u32, end: u32) -> bool {
    generated || (native && previous != end)
}

fn continuous(a: &RolloutFrame, b: &RolloutFrame) -> bool {
    a.phase == 2
        && b.phase == 2
        && a.finish_ms.is_none()
        && b.finish_ms.is_none()
        && !a.reset_kart_action
        && !b.reset_kart_action
        && !a.rider.is_some_and(|p| p.resetting)
        && !b.rider.is_some_and(|p| p.resetting)
        && a.rider.map(|p| p.pose_revision) == b.rider.map(|p| p.pose_revision)
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

// Delay peers by one short baseline interval. Only blend nearby poses;
// progress, incidents and settlement always belong to the new baseline.
fn interpolate(a: &RolloutFrame, b: &mut RolloutFrame, t: f64) {
    if !continuous(a, b) || distance_squared(a.position, b.position) > 100. {
        return;
    }
    let mix = |x: [f64; 3], y: [f64; 3]| std::array::from_fn(|i| x[i] + (y[i] - x[i]) * t);
    b.position = mix(a.position, b.position);
    b.velocity = mix(a.velocity, b.velocity);
    for (from, to) in [
        (a.forward, &mut b.forward),
        (a.right, &mut b.right),
        (a.up, &mut b.up),
    ] {
        let v = mix(from, *to);
        let length = distance_squared(v, [0.; 3]).sqrt();
        if length > 0.5 {
            *to = v.map(|x| x / length);
        }
    }
}

#[derive(Default)]
struct CorrectionOffset {
    last: Option<(u32, RolloutFrame)>,
    offset: [f64; 3],
}

impl CorrectionOffset {
    fn apply(&mut self, end: u32, frames: &[RolloutFrame], current: &mut RolloutFrame) {
        if let Some((step, last)) = self.last {
            // Compare the same step in both forecasts, never consecutive positions.
            let age = end.saturating_sub(step) as usize;
            if let Some(revised) = frames.iter().rev().nth(age).filter(|f| {
                continuous(&last, f)
                    && continuous(f, current)
                    && distance_squared(last.position, f.position) < 4.
            }) {
                let decay = 0.75_f64.powi(age as i32);
                for i in 0..3 {
                    self.offset[i] =
                        (self.offset[i] + (last.position[i] - revised.position[i])) * decay;
                    current.position[i] += self.offset[i];
                }
            } else {
                self.offset = [0.; 3];
            }
        }
        self.last = Some((end, *frames.last().unwrap()));
    }
}

/// One coherent presentation per poll. A provisional local pose must not
/// replace the authority's timing, finish, or item decisions.
pub(super) struct FrameSink {
    tx: watch::Sender<Update>,
    count: usize,
    boxes: Option<usize>,
    teams: Option<Vec<u8>>,
    accepted: Option<NativeFrame>,
    forecast: Option<(usize, RolloutFrame)>,
    changed: bool,
    smoothing: CorrectionOffset,
    impacted: [bool; 8],
    previous: Option<(Instant, NativeFrame)>,
    last_draw: Instant,
    local: Option<usize>,
}

// Ranked gate events use a zero-based step. The authority opens its
// finish window after accepting that step, before publishing the baseline.
fn finish_count_ms(end: u32, winner: u32) -> Option<u32> {
    let elapsed = end.checked_sub(winner.checked_add(1)?)?;
    (elapsed < LIMITS.finish_steps).then(|| elapsed * TICK.as_millis() as u32)
}

impl FrameSink {
    pub fn new(
        tx: watch::Sender<Update>,
        count: usize,
        boxes: Option<usize>,
        teams: Option<Vec<u8>>,
    ) -> Self {
        Self {
            tx,
            count,
            boxes,
            teams,
            accepted: None,
            forecast: None,
            changed: false,
            smoothing: Default::default(),
            impacted: [false; 8],
            previous: None,
            last_draw: Instant::now(),
            local: None,
        }
    }
    pub async fn closed(&self) {
        self.tx.closed().await;
    }
    pub fn baseline(&mut self, s: &NetworkSnapshot, seat: u8) -> Outcome<()> {
        if usize::from(seat.max(1)) > self.count
            || s.frames.len() != self.count
            || s.cars.len() != self.count
            || s.owner != u64::from(seat)
            || s.frames.iter().any(|f| !finite(f))
            || s.frames[usize::from(seat.max(1) - 1)].draft != s.state.draft
            || TeamNitroState::for_frame(&s.frames[usize::from(seat.max(1) - 1)])
                != s.state.team_nitro
        {
            return Err("invalid native presentation baseline".into());
        }
        let items = s.world.as_ref().and_then(|w| w.items.as_ref());
        if items.map(|state| state.ready.len()) != self.boxes {
            return Err("item layout disagrees with the race agreement".into());
        }
        if s.world.as_ref().and_then(|w| w.teams.as_deref()) != self.teams.as_deref() {
            return Err("teams disagree with the race agreement".into());
        }
        let pools = s.world.as_ref().and_then(|w| w.team_nitro_pools);
        if (pools.is_some() && (items.is_some() || self.teams.is_none()))
            || pools.is_some_and(|p| p.iter().any(|v| !(0. ..1.).contains(v)))
            || s.frames
                .iter()
                .any(|f| f.team_nitro.is_some() != pools.is_some())
        {
            return Err("invalid team nitro baseline".into());
        }
        let mut status = FieldStatus {
            draft: s.state.draft,
            ..Default::default()
        };
        for (out, car) in status.dnf.iter_mut().zip(&s.cars) {
            *out = car.3;
        }
        if let Some(world) = &s.world {
            let focus = usize::from(seat.max(1) - 1);
            // The observer sees the field deadline even when watching a finisher.
            if seat == 0 || (!status.dnf[focus] && s.frames[focus].finish_ms.is_none()) {
                status.finish_count_ms = world
                    .ranked
                    .first()
                    .filter(|event| {
                        event.rank == 1 && (seat == 0 || usize::from(event.slot) != focus)
                    })
                    .and_then(|event| finish_count_ms(s.end, event.step));
            }
            if let Some(teams) = &world.teams {
                status.team = Some(*teams.get(focus).ok_or("missing driver team")?);
                status.scores.clone_from(&world.scores);
            }
            if let Some(items) = &world.items {
                if items.cars.len() != self.count
                    || !items.view.validate(self.count, s.end, items.ready.len())
                {
                    return Err("invalid item presentation baseline".into());
                }
                status.item = items.cars[focus].slot;
                status.item_view = Some(items.view.clone());
            }
        }
        self.previous = self.accepted.take().map(|f| (Instant::now(), f));
        self.local = seat.checked_sub(1).map(usize::from);
        // Blending across an impulse can show a departing peer still
        // approaching. Keep the new velocity and pose for this pair only.
        self.impacted.fill(false);
        if let Some(world) = &s.world {
            for (_, pair) in &world.contacts {
                for &slot in pair {
                    if let Some(hit) = self.impacted.get_mut(usize::from(slot)) {
                        *hit = true;
                    }
                }
            }
        }
        if self.local.is_some_and(|i| self.impacted[i]) {
            self.smoothing = Default::default();
        }
        self.accepted = Some(NativeFrame {
            status,
            frames: s.frames.clone(),
            step: s.end,
            receipt: None,
        });
        self.forecast = None;
        self.changed = true;
        Ok(())
    }
    pub fn clear_forecast(&mut self) {
        self.changed |= self.forecast.take().is_some();
        self.smoothing = Default::default();
    }
    pub fn forecast(&mut self, seat: u8, end: u32, frames: &[RolloutFrame]) {
        let Some(mut frame) = frames.last().copied() else {
            return;
        };
        if seat != 0 && finite(&frame) {
            self.smoothing.apply(end, frames, &mut frame);
            frame.pose_clock = Some((end, frame.time_ms));
            self.forecast = Some((usize::from(seat - 1), frame));
            self.changed = true;
        }
    }
    pub fn flush(&mut self) -> Outcome<()> {
        if self.tx.is_closed() {
            return Err("window closed".into());
        }
        if !std::mem::take(&mut self.changed)
            && (self.previous.is_none() || self.last_draw.elapsed() < TICK)
        {
            return Ok(());
        }
        let Some(mut frame) = self.accepted.clone() else {
            return Ok(());
        };
        self.last_draw = Instant::now();
        if let Some((at, prior)) = &self.previous {
            let span = frame.step.saturating_sub(prior.step);
            let alpha = at.elapsed().as_secs_f64() / (TICK * span.max(1)).as_secs_f64();
            if span > 4 || alpha >= 1. {
                // Never coast past a missing baseline or bridge a reconnect.
                self.previous = None;
            } else {
                for (i, (car, from)) in frame.frames.iter_mut().zip(&prior.frames).enumerate() {
                    if self.local != Some(i) && !self.impacted[i] {
                        interpolate(from, car, alpha);
                    }
                }
            }
        }
        if let Some((index, guess)) = self.forecast {
            let owner = &mut frame.frames[index];
            if owner.phase == 2 && guess.phase == 2 && owner.finish_ms.is_none() {
                owner.position = guess.position;
                owner.right = guess.right;
                owner.forward = guess.forward;
                owner.up = guess.up;
                owner.velocity = guess.velocity;
                owner.speed_kmh = guess.speed_kmh;
                owner.wheel_contact = guess.wheel_contact;
                owner.drifting = guess.drifting;
                owner.average_wheel_hit_normal = guess.average_wheel_hit_normal;
                owner.motion = guess.motion;
                owner.rider = guess.rider;
                owner.booster_state = guess.booster_state;
                owner.small_boost_ready = guess.small_boost_ready;
                owner.draft = guess.draft;
                owner.camera_mode = guess.camera_mode;
                owner.pose_clock = guess.pose_clock;
                owner.drift_surface = guess.drift_surface;
            }
        }
        self.tx.send_replace(Some(Ok(frame)));
        Ok(())
    }
    pub fn receipt(&mut self, result: Finish) -> Outcome<()> {
        let frame = self
            .accepted
            .as_ref()
            .ok_or("missing final display baseline")?;
        if frame.step != result.steps {
            return Err("stale final display baseline".into());
        }
        if frame.status.scores != result.teams
            || TeamScore::winner(&frame.status.scores) != result.winning_team
        {
            return Err("final team scores disagree with the receipt".into());
        }
        result.validate_details(frame.frames.len())?;
        let mut frame = self.accepted.take().expect("baseline checked above");
        frame.status.finish_count_ms = None;
        frame.status.perfect = result.perfect;
        frame
            .status
            .details_by_seat
            .clone_from(&result.details_by_seat);
        frame.receipt = Some(result);
        self.tx.send_replace(Some(Ok(frame)));
        Ok(())
    }
}
pub(super) fn finite(f: &RolloutFrame) -> bool {
    f.valid_presentation()
        && f.camera_mode <= 2
        && [
            f.position,
            f.velocity,
            f.right,
            f.forward,
            f.up,
            f.slots,
            f.average_wheel_hit_normal,
        ]
        .into_iter()
        .flatten()
        .chain([
            f.speed_kmh,
            f.gauge_ratio,
            f.continuous_distance,
            f.elapsed_ms,
            f.time_ms,
        ])
        .chain(f.finish_ms)
        .chain(f.countdown_start_ms)
        .all(f64::is_finite)
}

#[cfg(test)]
mod tests;

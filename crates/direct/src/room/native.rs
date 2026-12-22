//! Nonblocking desktop handle for the regular direct client. Networking,
//! prediction, and input pacing stay on the same room worker as the CLI.
use super::{display::Transition, *};
use openkart_race_host::{items::Item, session::FieldStatus, TeamScore};
use std::{net::SocketAddr, path::PathBuf, sync::mpsc};
use tokio::sync::watch;

/// Frames are in immutable grid order. Only the local pose may be forecast.
/// A receipt is published once, after it matches the authority's result.
#[derive(Clone, Debug)]
pub struct NativeFrame {
    pub frames: Vec<RolloutFrame>,
    pub step: u32,
    pub receipt: Option<Finish>,
    pub status: FieldStatus,
}

type Update = Option<Result<NativeFrame, String>>;

pub(super) struct Output {
    pub keys: mpsc::Receiver<Transition>,
    pub frames: watch::Sender<Update>,
}

pub(super) struct Connection {
    pub addr: SocketAddr,
    pub track: String,
    pub data: String,
    pub file: PathBuf,
    pub pin: String,
    pub rules: Rules,
    pub invite: Invite,
}

impl Connection {
    pub fn load(
        addr: &str,
        track: &str,
        data: &str,
        file: &Path,
        pin: &str,
        rules: Rules,
    ) -> Outcome<Self> {
        let invite: Invite = serde_json::from_slice(&std::fs::read(file)?)?;
        if !(2..=8).contains(&invite.count) || invite.seat > invite.count {
            return Err("invalid room roster".into());
        }
        if transport::fingerprint(&invite.cert) != pin {
            return Err("certificate pin mismatch".into());
        }
        Ok(Self {
            addr: addr.parse()?,
            track: track.to_owned(),
            data: data.to_owned(),
            file: file.to_owned(),
            pin: pin.to_owned(),
            rules,
            invite,
        })
    }
}

pub struct NativeClient {
    seat: u8,
    count: u8,
    connection: Option<Connection>,
    keys: Option<mpsc::SyncSender<Transition>>,
    frames: Option<watch::Receiver<Update>>,
    mask: u8,
    finished: bool,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for NativeClient {
    fn drop(&mut self) {
        // Releasing the receiver also cancels a pending QUIC handshake. Join
        // before another window attempts to use the same rotating invite.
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
        let rules = rules
            .map(read_rules)
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let connection = Connection::load(
            addr,
            track,
            data.to_str().ok_or("non-UTF8 client path")?,
            file,
            pin,
            rules,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            seat: connection.invite.seat,
            count: connection.invite.count,
            connection: Some(connection),
            keys: None,
            frames: None,
            mask: 0,
            finished: false,
            worker: None,
        })
    }
    pub fn seat(&self) -> u8 {
        self.seat
    }
    pub fn count(&self) -> u8 {
        self.count
    }

    pub fn start(&mut self) -> Result<(), String> {
        let connection = self.connection.take().ok_or("room already started")?;
        let (tx, keys) = mpsc::sync_channel(64);
        let (frames, rx) = watch::channel(None);
        // Only the newest display matters. A slow renderer must never block
        // the transport or drop an input transition or the final receipt.
        let worker = std::thread::Builder::new()
            .name("direct-client".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let output = Output {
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

/// One coherent presentation per poll. A provisional local pose must not
/// replace the authority's timing, finish, or item decisions.
pub(super) struct FrameSink {
    tx: watch::Sender<Update>,
    count: usize,
    accepted: Option<NativeFrame>,
    forecast: Option<(usize, RolloutFrame)>,
    changed: bool,
}

impl FrameSink {
    pub fn new(tx: watch::Sender<Update>, count: usize) -> Self {
        Self {
            tx,
            count,
            accepted: None,
            forecast: None,
            changed: false,
        }
    }
    pub async fn closed(&self) {
        self.tx.closed().await;
    }
    pub fn baseline(&mut self, s: &NetworkSnapshot, seat: u8) -> Outcome<()> {
        if s.frames.len() != self.count
            || s.cars.len() != self.count
            || s.owner != u64::from(seat.max(1))
            || s.frames.iter().any(|f| !finite(f))
        {
            return Err("invalid native presentation baseline".into());
        }
        let mut status = FieldStatus::default();
        if let Some(world) = &s.world {
            let focus = usize::from(seat.max(1) - 1);
            if let Some(teams) = &world.teams {
                status.team = Some(*teams.get(focus).ok_or("missing driver team")?);
                status.scores = world
                    .scores
                    .iter()
                    .map(|s| TeamScore {
                        team_id: s.team_id,
                        points: s.points,
                        best_rank: s.best_rank,
                    })
                    .collect();
            }
            if let Some(items) = &world.items {
                status.item = items
                    .cars
                    .get(focus)
                    .ok_or("missing driver inventory")?
                    .slot
                    .map(|item| match item {
                        Prize::Shield => Item::Shield,
                        Prize::Rocket => Item::Rocket,
                    });
            }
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
    pub fn forecast(&mut self, seat: u8, frame: RolloutFrame) {
        if seat != 0 && finite(&frame) {
            self.forecast = Some((usize::from(seat - 1), frame));
            self.changed = true;
        }
    }
    pub fn flush(&mut self) -> Outcome<()> {
        if self.tx.is_closed() {
            return Err("window closed".into());
        }
        if !std::mem::take(&mut self.changed) {
            return Ok(());
        }
        let Some(mut frame) = self.accepted.clone() else {
            return Ok(());
        };
        if let Some((index, guess)) = self.forecast.take() {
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
            }
        }
        self.tx.send_replace(Some(Ok(frame)));
        Ok(())
    }
    pub fn receipt(&mut self, result: Finish) -> Outcome<()> {
        let mut frame = self
            .accepted
            .take()
            .ok_or("missing final display baseline")?;
        if frame.step != result.steps {
            return Err("stale final display baseline".into());
        }
        if !frame
            .status
            .scores
            .iter()
            .map(Score::from)
            .eq(result.teams.iter().cloned())
        {
            return Err("final team scores disagree with the receipt".into());
        }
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

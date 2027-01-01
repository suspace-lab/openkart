//! One explicit launcher. I/O and heartbeat timers run independently of both
//! the event writer and the presentation thread.
use serde::Deserialize;
use serde_json::{json, Value};
#[cfg(unix)]
use std::io::BufRead;
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, BufReader, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub fn launch_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

pub const CONTROL: &str = "openkart.control/1";
pub const INPUT: &str = "openkart.input/1";
pub const MAX_LINE: usize = 4096;
const SAFE: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Op {
    Seek,
    SetRate,
    SelectRider,
    SetDisplay,
    Orbit,
    Heartbeat,
    Pause,
    Resume,
    Retry,
    Reset,
    Leave,
    Dismiss,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Loading,
    Running,
    Paused,
    Settling,
    Results,
}

impl State {
    pub fn admits(self, op: Op) -> Result<bool, &'static str> {
        use Op::*;
        use State::*;
        match (self, op) {
            (_, Heartbeat) | (Paused, Pause) | (Running, Resume) => Ok(false),
            (_, Exit)
            | (Running, Pause | Reset)
            | (Paused, Resume)
            | (Running | Paused, Retry | Leave)
            | (Results, Retry | Dismiss) => Ok(true),
            (_, Dismiss) | (Settling, Retry) => Err("resultsNotReady"),
            _ => Err("invalidState"),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Settling => "settling",
            Self::Results => "results",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Command {
    schema: String,
    launch_id: String,
    pub id: u64,
    pub episode: u64,
    pub op: Op,
    #[serde(default)]
    pub args: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    deny_unknown_fields,
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum InputEvent {
    FocusGained {
        held_mask: u8,
    },
    FocusLost,
    ReleaseAll,
    LogicalAction {
        logical_action: String,
        down: bool,
    },
    KeyCode {
        key_code: String,
        down: bool,
    },
    Pointer {
        x: f64,
        y: f64,
        inside: bool,
        generation: u64,
        button: Option<Button>,
        down: Option<bool>,
    },
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Button {
    Left,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Input {
    schema: String,
    launch_id: String,
    pub episode: u64,
    pub input_seq: u64,
    pub focus_epoch: u64,
    pub time_ms: f64,
    pub event: InputEvent,
}

#[derive(Default)]
pub(crate) struct Focus {
    epoch: u64,
    seq: u64,
    time_ms: f64,
    focused: bool,
}
impl Focus {
    pub fn release(&mut self) {
        self.focused = false;
    }
    pub fn admit(&mut self, msg: &Input, episode: u64) -> Result<(), &'static str> {
        if msg.episode != episode {
            return Err("staleEpisode");
        }
        if msg.input_seq <= self.seq || msg.time_ms < self.time_ms {
            return Err("outOfOrder");
        }
        let contiguous = msg.input_seq == self.seq + 1;
        self.seq = msg.input_seq;
        self.time_ms = msg.time_ms;
        if let InputEvent::FocusGained { held_mask } = msg.event {
            if msg.focus_epoch <= self.epoch || held_mask != 0 {
                return Err("invalidFocus");
            }
            self.epoch = msg.focus_epoch;
            self.focused = true;
            return Ok(());
        }
        if !contiguous {
            return Err("gap");
        }
        if !self.focused || self.epoch != msg.focus_epoch {
            return Err("focusRequired");
        }
        Ok(())
    }
}

#[derive(Default)]
struct Signals {
    lost: AtomicBool,
    overflow: AtomicBool,
    #[cfg(test)]
    fail_heartbeat: bool,
    #[cfg(test)]
    _workers: Option<mpsc::Sender<()>>,
    #[cfg(all(test, unix))]
    reader_gate: std::sync::Mutex<()>,
}
struct Link<T> {
    #[cfg(all(unix, not(target_os = "macos")))]
    endpoint: std::os::unix::net::UnixStream,
    inbox: mpsc::Receiver<T>,
    replies: mpsc::SyncSender<Value>,
}

#[cfg(all(unix, not(target_os = "macos")))]
impl<T> Drop for Link<T> {
    fn drop(&mut self) {
        // Wake a blocked reader. Let the writer flush the final receipt.
        let _ = self.endpoint.shutdown(std::net::Shutdown::Read);
    }
}

// On macOS a read racing shutdown(Read) can stay blocked even after shutdown
// succeeds. Check cancellation between bounded reads, including mid-frame.
#[cfg(target_os = "macos")]
struct SessionReader<'a> {
    file: File,
    signals: &'a Signals,
}

#[cfg(target_os = "macos")]
impl Read for SessionReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use io::ErrorKind::{TimedOut, WouldBlock};
        while !self.signals.lost.load(Ordering::Acquire) {
            match self.file.read(buf) {
                Err(e) if matches!(e.kind(), WouldBlock | TimedOut) => continue,
                result => return result,
            }
        }
        Ok(0)
    }
}

fn send(tx: &mpsc::SyncSender<Value>, signals: &Signals, value: Value) {
    if tx.try_send(value).is_err() {
        signals.lost.store(true, Ordering::Release);
    }
}

fn read_line(
    #[cfg(unix)] reader: &mut BufReader<impl Read>,
    #[cfg(windows)] reader: &mut BufReader<File>,
    line: &mut Vec<u8>,
    _signals: &Signals,
) -> io::Result<()> {
    line.clear();
    #[cfg(unix)]
    reader.take(MAX_LINE as u64).read_until(b'\n', line)?;
    #[cfg(windows)]
    {
        line.resize(MAX_LINE, 0);
        // Message-mode NOWAIT avoids a synchronous ReadFile holding the
        // shared handle while a response is waiting to be written.
        loop {
            if _signals.lost.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match reader.read(line) {
                // File::read can collapse both an idle NOWAIT pipe and a
                // disconnected peer into Ok(0). Only retry a live pipe.
                Ok(0) => {
                    use std::{os::windows::io::AsRawHandle, ptr::null_mut};
                    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
                    let mut available = 0;
                    // SAFETY: the reader owns the handle for this call. No data
                    // is copied, and the only non-null output is a local DWORD.
                    let live = unsafe {
                        PeekNamedPipe(
                            reader.get_ref().as_raw_handle(),
                            null_mut(),
                            0,
                            null_mut(),
                            &mut available,
                            null_mut(),
                        )
                    };
                    if live == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if available != 0 {
                        continue;
                    }
                }
                Err(e) if e.raw_os_error() == Some(232) => {}
                result => {
                    line.truncate(result?);
                    break;
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
    if line.last() != Some(&b'\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

fn link<T: Send + 'static>(
    file: File,
    schema: &'static str,
    launch_id: String,
    capacity: usize,
    signals: Arc<Signals>,
    mut parse: impl FnMut(&[u8], &str) -> Option<(T, Value)> + Send + 'static,
) -> io::Result<Link<T>> {
    #[cfg(unix)]
    let endpoint =
        std::os::unix::net::UnixStream::from(std::os::fd::OwnedFd::from(file.try_clone()?));
    #[cfg(unix)]
    endpoint.set_write_timeout(Some(Duration::from_secs(1)))?;
    #[cfg(target_os = "macos")]
    endpoint.set_read_timeout(Some(Duration::from_millis(50)))?;
    let mut out = file.try_clone()?;
    let (replies, rx) = mpsc::sync_channel::<Value>(capacity * 4);
    let (tx, inbox) = mpsc::sync_channel(capacity);
    let writer = signals.clone();
    let token = launch_id.clone();
    // The first frame is the connection handshake. Write it before returning
    // from connect so a fast session failure cannot exit before this detached
    // writer thread gets scheduled.
    let hello = json!({"type":"hello","maxLineBytes":MAX_LINE,
        "schema":schema,"launchId":&launch_id});
    let mut bytes = serde_json::to_vec(&hello).unwrap();
    bytes.push(b'\n');
    out.write_all(&bytes)?;
    thread::Builder::new()
        .name(format!("{schema}-write"))
        .spawn(move || {
            for mut response in rx {
                response["schema"] = json!(schema);
                response["launchId"] = json!(token);
                let mut bytes = serde_json::to_vec(&response).unwrap();
                bytes.push(b'\n');
                if out.write_all(&bytes).is_err() {
                    writer.lost.store(true, Ordering::Release);
                    break;
                }
            }
        })?;
    let reply = replies.clone();
    thread::Builder::new()
        .name(format!("{schema}-read"))
        .spawn(move || {
            #[cfg(all(test, unix))]
            drop(signals.reader_gate.lock().unwrap());
            #[cfg(target_os = "macos")]
            let file = SessionReader {
                file,
                signals: &signals,
            };
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            let mut window = Instant::now();
            let mut count = 0;
            while !signals.lost.load(Ordering::Acquire)
                && read_line(&mut reader, &mut line, &signals).is_ok()
            {
                if window.elapsed() >= Duration::from_secs(1) {
                    window = Instant::now();
                    count = 0;
                }
                count += 1;
                let Some((request, busy)) = parse(&line, &launch_id) else {
                    if schema == INPUT {
                        signals.overflow.store(true, Ordering::Release);
                    }
                    send(&reply, &signals, json!({"applied":false,"code":"invalid"}));
                    continue;
                };
                if count > capacity * 8 || tx.try_send(request).is_err() {
                    if schema == INPUT {
                        signals.overflow.store(true, Ordering::Release);
                    }
                    send(&reply, &signals, busy);
                }
            }
            signals.lost.store(true, Ordering::Release);
        })?;
    Ok(Link {
        #[cfg(all(unix, not(target_os = "macos")))]
        endpoint,
        inbox,
        replies,
    })
}

#[derive(Default)]
struct Cache {
    highest: u64,
    results: VecDeque<(Command, Value)>,
}
impl Cache {
    fn lookup(&self, cmd: &Command, episode: u64) -> Result<Option<Value>, &'static str> {
        if let Some((prev, v)) = self.results.iter().find(|(c, _)| c.id == cmd.id) {
            return if prev == cmd {
                Ok(Some(v.clone()))
            } else {
                Err("idConflict")
            };
        }
        if cmd.id <= self.highest {
            return Err("expiredId");
        }
        if cmd.episode != episode {
            return Err("staleEpisode");
        }
        Ok(None)
    }
    fn remember(&mut self, cmd: Command, v: Value) {
        self.highest = self.highest.max(cmd.id);
        if self.results.len() == 64 {
            self.results.pop_front();
        }
        self.results.push_back((cmd, v));
    }
}

// Own cancellation from before the first link starts. Only a fully connected
// Remote takes over the guard, so an early return also stops idle pipe readers.
struct DisconnectOnDrop(Arc<Signals>);

impl std::ops::Deref for DisconnectOnDrop {
    type Target = Signals;
    fn deref(&self) -> &Signals {
        &self.0
    }
}

impl Drop for DisconnectOnDrop {
    fn drop(&mut self) {
        self.lost.store(true, Ordering::Release);
    }
}

pub struct Remote {
    signals: DisconnectOnDrop,
    control: Link<Command>,
    input: Option<Link<Input>>,
    cache: Cache,
}

impl Remote {
    pub fn connect(control: File, input: Option<File>, launch_id: String) -> io::Result<Self> {
        Self::connect_inner(control, input, launch_id, Arc::default())
    }
    fn connect_inner(
        control: File,
        input: Option<File>,
        launch_id: String,
        signals: Arc<Signals>,
    ) -> io::Result<Self> {
        let guard = DisconnectOnDrop(signals.clone());
        let (beat, beats) = mpsc::sync_channel(1);
        let control = link(
            control,
            CONTROL,
            launch_id.clone(),
            32,
            signals.clone(),
            move |bytes, id| {
                let c: Command = serde_json::from_slice(bytes).ok()?;
                if c.schema != CONTROL
                    || c.launch_id != id
                    || c.id == 0
                    || c.id > SAFE
                    || c.episode > SAFE
                {
                    return None;
                }
                if matches!(
                    c.op,
                    Op::Seek | Op::SetRate | Op::SelectRider | Op::SetDisplay | Op::Orbit
                ) != c.args.is_some()
                {
                    return None;
                }
                if c.op == Op::Heartbeat {
                    let _ = beat.try_send(());
                }
                let busy = json!({"applied":false,"code":"busy","id":c.id});
                Some((c, busy))
            },
        )?;
        let input = input
            .map(|file| {
                link(file, INPUT, launch_id, 256, signals.clone(), |bytes, id| {
                    let m: Input = serde_json::from_slice(bytes).ok()?;
                    if m.schema != INPUT
                        || m.launch_id != id
                        || m.input_seq == 0
                        || m.input_seq > SAFE
                        || m.episode > SAFE
                        || m.focus_epoch > SAFE
                        || !(0.0..=SAFE as f64).contains(&m.time_ms)
                    {
                        return None;
                    }
                    let busy = json!({"applied":false,"code":"busy","inputSeq":m.input_seq});
                    Some((m, busy))
                })
            })
            .transpose()?;
        let timer = signals.clone();
        #[cfg(test)]
        if signals.fail_heartbeat {
            return Err(io::Error::other("heartbeat spawn failed"));
        }
        thread::Builder::new()
            .name("session-heartbeat".into())
            .spawn(move || {
                while !timer.lost.load(Ordering::Acquire) {
                    if beats.recv_timeout(Duration::from_secs(1)).is_err() {
                        timer.lost.store(true, Ordering::Release);
                        break;
                    }
                }
            })?;
        Ok(Self {
            control,
            input,
            signals: guard,
            cache: Cache::default(),
        })
    }
    pub(crate) fn owns_input(&self) -> bool {
        self.input.is_some()
    }
    pub(crate) fn lost(&self) -> bool {
        self.signals.lost.load(Ordering::Acquire)
    }
    pub(crate) fn overflow(&self) -> bool {
        if self.signals.overflow.swap(false, Ordering::AcqRel) {
            if let Some(input) = &self.input {
                for m in input.inbox.try_iter().take(256) {
                    self.feedback(
                        json!({"inputSeq":m.input_seq,"applied":false,"code":"overflow"}),
                    );
                }
            }
            true
        } else {
            false
        }
    }
    pub(crate) fn command(&self) -> Option<Command> {
        if self.lost() {
            None
        } else {
            self.control.inbox.try_recv().ok()
        }
    }
    pub(crate) fn message(&self) -> Option<Input> {
        if self.lost() || self.signals.overflow.load(Ordering::Acquire) {
            None
        } else {
            self.input.as_ref()?.inbox.try_recv().ok()
        }
    }
    pub(crate) fn lookup(
        &self,
        cmd: &Command,
        episode: u64,
    ) -> Result<Option<Value>, &'static str> {
        self.cache.lookup(cmd, episode)
    }
    pub(crate) fn reply(&mut self, cmd: Option<Command>, value: Value) {
        if let Some(cmd) = cmd {
            self.cache.remember(cmd, value.clone());
        }
        send(&self.control.replies, &self.signals, value);
    }
    pub(crate) fn feedback(&self, value: Value) {
        if let Some(input) = &self.input {
            send(&input.replies, &self.signals, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TIMEOUT: Duration = Duration::from_secs(3);

    #[cfg(unix)]
    fn idle_pair() -> (File, File) {
        use std::os::{fd::OwnedFd, unix::net::UnixStream};
        let (a, b) = UnixStream::pair().unwrap();
        (File::from(OwnedFd::from(a)), File::from(OwnedFd::from(b)))
    }

    #[cfg(windows)]
    fn idle_pair() -> (File, File) {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        use windows_sys::Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            Storage::FileSystem::PIPE_ACCESS_DUPLEX,
            System::Pipes::{
                CreateNamedPipeW, SetNamedPipeHandleState, PIPE_NOWAIT, PIPE_READMODE_MESSAGE,
                PIPE_TYPE_MESSAGE,
            },
        };
        let name = format!(r"\\.\pipe\openkart-{}", launch_id());
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the name is nul-terminated and the optional security attributes are null.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE,
                1,
                8192,
                8192,
                0,
                std::ptr::null(),
            )
        };
        assert_ne!(
            handle,
            INVALID_HANDLE_VALUE,
            "{}",
            io::Error::last_os_error()
        );
        // SAFETY: adopt the new server handle exactly once.
        let peer = unsafe { File::from_raw_handle(handle) };
        let client = File::options().read(true).write(true).open(name).unwrap();
        let mode = PIPE_READMODE_MESSAGE | PIPE_NOWAIT;
        // SAFETY: client and mode live through the call. Both optional arguments are null.
        let ok = unsafe {
            SetNamedPipeHandleState(
                client.as_raw_handle(),
                &mode,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        (peer, client)
    }

    fn receipts_until_eof(mut peer: File) -> Vec<Value> {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            peer.read_to_end(&mut bytes).unwrap();
            tx.send(bytes).unwrap();
        });
        let bytes = rx
            .recv_timeout(TIMEOUT)
            .expect("session still owns a handle");
        serde_json::Deserializer::from_slice(&bytes)
            .into_iter()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn failed_start(fail_heartbeat: bool) {
        for _ in 0..4 {
            let (ctl, control) = idle_pair();
            let (inp, input) = idle_pair();
            // Closing only the input peer makes the second hello write fail.
            let inp = fail_heartbeat.then_some(inp);
            let (workers, exits) = mpsc::channel();
            let signals = Arc::new(Signals {
                fail_heartbeat,
                _workers: Some(workers),
                ..Default::default()
            });
            // Unix shutdown can otherwise let the reader set lost before we check it.
            #[cfg(unix)]
            let gate = signals.reader_gate.lock().unwrap();
            let err = Remote::connect_inner(control, Some(input), launch_id(), signals.clone())
                .err()
                .expect("startup succeeded");
            if fail_heartbeat {
                assert_eq!(err.to_string(), "heartbeat spawn failed");
            }
            let cancelled = signals.lost.load(Ordering::Acquire);
            #[cfg(unix)]
            drop(gate);
            drop(signals);
            // Each reader and writer holds Signals. The last one out closes the channel.
            assert_eq!(
                exits.recv_timeout(TIMEOUT),
                Err(mpsc::RecvTimeoutError::Disconnected)
            );
            assert!(cancelled, "connect returned without cancelling the workers");
            assert_eq!(receipts_until_eof(ctl)[0]["schema"], CONTROL);
            if let Some(inp) = inp {
                assert_eq!(receipts_until_eof(inp)[0]["schema"], INPUT);
            }
        }
    }

    #[test]
    fn at16_input_hello_failure_releases_control() {
        failed_start(false);
    }

    #[test]
    fn at16_heartbeat_spawn_failure_releases_both_links() {
        failed_start(true);
    }

    #[test]
    fn at16_close_flushes_final_receipt() {
        let (ctl, control) = idle_pair();
        let mut remote = Remote::connect(control, None, "test".into()).unwrap();
        assert!(!remote.lost());
        remote.reply(None, json!({"id":1,"applied":true}));
        drop(remote);
        let frames = receipts_until_eof(ctl);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "hello");
        assert_eq!(
            frames[1],
            json!({"schema":CONTROL,"launchId":"test","id":1,"applied":true})
        );
    }

    #[test]
    fn retry_replays_its_receipt_even_after_episode_change() {
        let mut cache = Cache::default();
        let cmd = Command {
            schema: CONTROL.into(),
            launch_id: "a".into(),
            episode: 0,
            id: 1,
            op: Op::Retry,
            args: None,
        };
        assert_eq!(cache.lookup(&cmd, 0), Ok(None));
        let result = json!({"episode":1,"applied":true});
        cache.remember(cmd.clone(), result.clone());
        assert_eq!(cache.lookup(&cmd, 1), Ok(Some(result)));
        assert_eq!(
            cache.lookup(
                &Command {
                    op: Op::Reset,
                    ..cmd.clone()
                },
                1
            ),
            Err("idConflict")
        );
        assert_eq!(
            cache.lookup(
                &Command {
                    id: 2,
                    ..cmd.clone()
                },
                1
            ),
            Err("staleEpisode")
        );
        for id in 2..=66 {
            cache.remember(Command { id, ..cmd.clone() }, Value::Null);
        }
        assert_eq!(cache.lookup(&cmd, 1), Err("expiredId"));
        assert_eq!(State::Settling.admits(Op::Dismiss), Err("resultsNotReady"));
        assert_eq!(State::Settling.admits(Op::Retry), Err("resultsNotReady"));
        assert_eq!(State::Results.admits(Op::Dismiss), Ok(true));
        assert_eq!(State::Paused.admits(Op::Pause), Ok(false));
        assert_eq!(State::Running.admits(Op::Resume), Ok(false));
        assert!(serde_json::from_str::<Op>(r#""toggle""#).is_err());
    }

    #[test]
    fn gap_or_release_requires_a_fresh_empty_focus_epoch() {
        let mut f = Focus::default();
        let msg = |seq, epoch, event| Input {
            schema: INPUT.into(),
            launch_id: "a".into(),
            episode: 1,
            input_seq: seq,
            focus_epoch: epoch,
            time_ms: seq as f64,
            event,
        };
        let gain = |i, n| msg(i, n, InputEvent::FocusGained { held_mask: 0 });
        let down = |i, n| {
            msg(
                i,
                n,
                InputEvent::LogicalAction {
                    logical_action: "forward".into(),
                    down: true,
                },
            )
        };
        assert!(f.admit(&gain(1, 1), 1).is_ok());
        assert!(f.admit(&down(2, 1), 1).is_ok());
        assert_eq!(f.admit(&down(4, 1), 1), Err("gap"));
        f.release();
        assert_eq!(f.admit(&down(5, 1), 1), Err("focusRequired"));
        assert_eq!(f.admit(&gain(6, 1), 1), Err("invalidFocus"));
        assert!(f.admit(&gain(7, 2), 1).is_ok());
        assert_eq!(f.admit(&down(8, 2), 2), Err("staleEpisode"));
        assert_eq!(f.admit(&down(6, 2), 1), Err("outOfOrder"));
        f.release();
        assert_eq!(f.admit(&down(8, 2), 1), Err("focusRequired"));
    }

    #[cfg(unix)]
    #[test]
    fn missing_heartbeat_expires_without_rendering() {
        use std::os::{fd::OwnedFd, unix::net::UnixStream};
        let (_owner, socket) = UnixStream::pair().unwrap();
        let remote = Remote::connect(File::from(OwnedFd::from(socket)), None, launch_id()).unwrap();
        let start = Instant::now();
        while !remote.lost() && start.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(remote.lost());
        // The idle reader must release its reply sender even without a shutdown.
        #[cfg(target_os = "macos")]
        assert_eq!(
            remote.control.inbox.recv_timeout(TIMEOUT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[cfg(unix)]
    #[test]
    fn sockets_have_separate_acks_and_overflow_and_eof_revoke_input() {
        use std::os::{fd::OwnedFd, unix::net::UnixStream};
        let pair = || {
            let (a, b) = UnixStream::pair().unwrap();
            a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            (BufReader::new(a), File::from(OwnedFd::from(b)))
        };
        let (mut ctl, control) = pair();
        let (mut inp, input) = pair();
        let remote = Remote::connect(control, Some(input), "test".into()).unwrap();
        let read = |stream: &mut BufReader<UnixStream>| {
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        };
        assert_eq!(read(&mut ctl)["schema"], CONTROL);
        assert_eq!(read(&mut inp)["schema"], INPUT);
        writeln!(
            ctl.get_mut(),
            "{}",
            json!({"schema":CONTROL,"launchId":"other","episode":0,"id":1,"op":"retry"})
        )
        .unwrap();
        assert_eq!(read(&mut ctl)["code"], "invalid");
        for i in 1..=33 {
            writeln!(
                ctl.get_mut(),
                "{}",
                json!({"schema":CONTROL,"launchId":"test","episode":0,"id":i,"op":"heartbeat"})
            )
            .unwrap();
        }
        assert_eq!(read(&mut ctl)["code"], "busy");
        for i in 1..=257 {
            writeln!(inp.get_mut(),"{}",json!({"schema":INPUT,"launchId":"test","episode":0,"inputSeq":i,"focusEpoch":1,"timeMs":i,"event":{"kind":"focusLost"}})).unwrap();
        }
        assert_eq!(read(&mut inp)["code"], "busy");
        assert!(remote.overflow());
        assert!(remote.message().is_none());
        drop(ctl);
        let start = Instant::now();
        while !remote.lost() && start.elapsed() < Duration::from_millis(500) {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(remote.lost());
    }

    fn heartbeat(id: u64) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(&json!({
            "schema": CONTROL, "launchId": "test", "episode": 0, "id": id, "op": "heartbeat"
        }))
        .unwrap();
        bytes.push(b'\n');
        bytes
    }

    #[test]
    fn idle_channel_accepts_a_later_message() {
        let (mut owner, control) = idle_pair();
        let remote = Remote::connect(control, None, "test".into()).unwrap();
        thread::sleep(Duration::from_millis(40));
        assert!(!remote.lost());
        owner.write_all(&heartbeat(1)).unwrap();
        assert_eq!(remote.control.inbox.recv_timeout(TIMEOUT).unwrap().id, 1);
        assert!(!remote.lost());
    }

    #[test]
    fn input_eof_revokes_control_while_heartbeats_continue() {
        let (mut owner, control) = idle_pair();
        let (input_owner, input) = idle_pair();
        let remote = Remote::connect(control, Some(input), "test".into()).unwrap();
        owner.write_all(&heartbeat(1)).unwrap();
        assert_eq!(remote.control.inbox.recv_timeout(TIMEOUT).unwrap().id, 1);
        assert!(!remote.lost());
        drop(input_owner);
        for id in 2..=11 {
            if remote.lost() || owner.write_all(&heartbeat(id)).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            remote.lost(),
            "input EOF must not wait for a heartbeat timeout"
        );
    }
}

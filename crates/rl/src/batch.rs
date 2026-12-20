use super::{Action, Env, PreparedRace, Status, Step, WIDTH};
use std::sync::{
    mpsc::{sync_channel, Receiver, SyncSender},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};

/// Borrowed until the next mutable operation on the batch.
pub struct Batch<'a> {
    pub observations: &'a [f32],
    pub statuses: &'a [Status],
}

pub struct VecEnv {
    workers: Vec<Worker>,
    rows: Vec<f32>,
    statuses: Vec<Status>,
}

#[derive(Clone, Copy)]
enum Command {
    Step(u32),
    Reset,
    ResetAt(usize),
}

// A fixed chunk travels back and forth without allocating on each step.
// Only the worker owns the worlds, including during construction and drop.
struct Chunk {
    actions: Vec<Action>,
    steps: Vec<Step>,
}

struct Worker {
    start: usize,
    send: SyncSender<Option<(Command, Chunk)>>,
    receive: Receiver<Result<Chunk, String>>,
    chunk: Option<Chunk>,
    thread: Option<JoinHandle<()>>,
}

const STOPPED: &str = "training worker stopped";

impl Worker {
    fn new(
        race: Arc<Mutex<PreparedRace>>,
        start: usize,
        len: usize,
        limit: u32,
    ) -> Result<Self, String> {
        let (send, requests) = sync_channel::<Option<(Command, Chunk)>>(1);
        let (replies, receive) = sync_channel(1);
        let thread = thread::Builder::new()
            .name(format!("kart-{start}"))
            .spawn(move || {
                let build = || -> Result<Vec<Env>, String> {
                    // The archive reader is shared only while bootstrapping.
                    let mut race = race.lock().map_err(|_| "training loader failed")?;
                    (0..len)
                        .map(|_| Env::from_session(race.session()?, limit))
                        .collect()
                };
                let mut envs = match build() {
                    Ok(envs) => envs,
                    Err(e) => {
                        let _ = replies.send(Err(e));
                        return;
                    }
                };
                drop(race);
                let initial = Chunk {
                    actions: vec![Action::default(); len],
                    steps: envs.iter().map(Env::last).collect(),
                };
                if replies.send(Ok(initial)).is_err() {
                    return;
                }
                while let Ok(Some((command, mut chunk))) = requests.recv() {
                    let result = envs.iter_mut().enumerate().try_for_each(|(i, env)| {
                        let index = start + i;
                        chunk.steps[i] = match command {
                            Command::Step(n) => env.step_repeat(chunk.actions[i], n),
                            Command::Reset => env.reset(),
                            Command::ResetAt(target) if target == index => env.reset(),
                            _ => return Ok(()),
                        }
                        .map_err(|e| format!("environment {index}: {e}"))?;
                        Ok::<(), String>(())
                    });
                    if replies.send(result.map(|_| chunk)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            start,
            send,
            receive,
            chunk: None,
            thread: Some(thread),
        })
    }

    fn collect(&mut self, rows: &mut [f32], statuses: &mut [Status]) -> Result<(), String> {
        let chunk = self.receive.recv().map_err(|_| STOPPED)??;
        for (i, step) in chunk.steps.iter().enumerate() {
            let index = self.start + i;
            rows[index * WIDTH..(index + 1) * WIDTH].copy_from_slice(&step.observation.row());
            statuses[index] = step.status;
        }
        self.chunk = Some(chunk);
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.send.send(None);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl VecEnv {
    pub fn new(
        race: PreparedRace,
        count: usize,
        limit: u32,
        threads: usize,
    ) -> Result<Self, String> {
        if count == 0 || threads == 0 || limit == 0 {
            return Err("count, threads and limit must be positive".into());
        }
        let race = Arc::new(Mutex::new(race));
        let mut workers = Vec::new();
        let mut rows = vec![0.; count * WIDTH];
        let mut statuses = vec![Status::default(); count];
        let threads = threads.min(count);
        let mut start = 0;
        for i in 0..threads {
            let len = count / threads + usize::from(i < count % threads);
            let mut worker = Worker::new(race.clone(), start, len, limit)?;
            worker.collect(&mut rows, &mut statuses)?;
            workers.push(worker);
            start += len;
        }
        Ok(Self {
            workers,
            rows,
            statuses,
        })
    }

    pub fn last(&self) -> Batch<'_> {
        Batch {
            observations: &self.rows,
            statuses: &self.statuses,
        }
    }

    pub fn reset_at(&mut self, index: usize) -> Result<Step, String> {
        if index >= self.statuses.len() {
            return Err("invalid environment index".into());
        }
        let worker = self
            .workers
            .iter_mut()
            .rev()
            .find(|w| w.start <= index)
            .ok_or(STOPPED)?;
        let chunk = worker.chunk.take().ok_or(STOPPED)?;
        worker
            .send
            .send(Some((Command::ResetAt(index), chunk)))
            .map_err(|_| STOPPED)?;
        worker.collect(&mut self.rows, &mut self.statuses)?;
        Ok(worker.chunk.as_ref().ok_or(STOPPED)?.steps[index - worker.start])
    }

    pub fn reset(&mut self) -> Result<Batch<'_>, String> {
        self.apply(Command::Reset, &[])
    }

    pub fn step(&mut self, actions: &[Action]) -> Result<Batch<'_>, String> {
        self.step_repeat(actions, 1)
    }

    pub fn step_repeat(&mut self, actions: &[Action], repeat: u32) -> Result<Batch<'_>, String> {
        if actions.len() != self.statuses.len() || repeat == 0 {
            return Err("provide one action per environment and positive repeat".into());
        }
        self.apply(Command::Step(repeat), actions)
    }

    fn apply(&mut self, command: Command, actions: &[Action]) -> Result<Batch<'_>, String> {
        if self.workers.iter().any(|w| w.chunk.is_none()) {
            return Err(STOPPED.into());
        }
        for w in &mut self.workers {
            let mut chunk = w.chunk.take().unwrap();
            if !actions.is_empty() {
                let end = w.start + chunk.actions.len();
                chunk.actions.copy_from_slice(&actions[w.start..end]);
            }
            w.send.send(Some((command, chunk))).map_err(|_| STOPPED)?;
        }
        for w in &mut self.workers {
            w.collect(&mut self.rows, &mut self.statuses)?;
        }
        Ok(self.last())
    }
}

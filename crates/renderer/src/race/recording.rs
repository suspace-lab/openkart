//! KSV recording state belongs to this App, optionally consumed by its Driver.
use crate::actor_math::{f, quat};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::app_runtime::number_word;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

type Stamp = [f64; 9];
pub type SharedRecorder = Arc<Mutex<Recorder>>;
pub type BoundRecorder = Weak<Mutex<Recorder>>;
const LIMIT: usize = 65536;
#[derive(Clone)]
struct Metadata {
    ceiling: f64,
    started: bool,
    stopped: bool,
    finish_elapsed_ms: Option<f64>,
    base: f64,
    next: f64,
    previous_time: f64,
    previous: Option<Stamp>,
}
pub struct Recorder {
    state: Metadata,
    stamps: Vec<Stamp>,
}
#[derive(Clone)]
pub struct PracticeRecording {
    owner: BoundRecorder,
    state: Metadata,
    length: usize,
    durable: Option<Vec<Stamp>>,
}
pub fn practice_metadata(snapshot: &PracticeRecording) -> serde_json::Value {
    let s = &snapshot.state;
    serde_json::json!({"zCeiling":s.ceiling,"started":s.started,"stopped":s.stopped,"baseTime":s.base,"nextGrid":s.next,"previousTime":s.previous_time,"length":snapshot.length,"previous":s.previous.map(|p|serde_json::json!({"timeMs":p[0],"x":p[1],"y":p[2],"z":p[3],"w":p[4],"qx":p[5],"qy":p[6],"qz":p[7],"status":p[8]}))})
}
pub fn capture_practice(bound: &BoundRecorder) -> Result<PracticeRecording, &'static str> {
    let owner = bound.upgrade().ok_or("Stale practice recorder")?;
    let recorder = owner.lock().map_err(|_| "Busy practice recorder")?;
    Ok(PracticeRecording {
        owner: bound.clone(),
        state: recorder.state.clone(),
        length: recorder.stamps.len(),
        durable: None,
    })
}
pub fn retain_practice(snapshot: &PracticeRecording) -> Result<PracticeRecording, &'static str> {
    if snapshot.durable.is_some() {
        return Ok(snapshot.clone());
    }
    let owner = snapshot.owner.upgrade().ok_or("Stale practice recorder")?;
    let recorder = owner.lock().map_err(|_| "Busy practice recorder")?;
    if snapshot.length > recorder.stamps.len() {
        return Err("Practice recorder prefix was discarded");
    }
    let mut retained = snapshot.clone();
    retained.durable = Some(recorder.stamps[..snapshot.length].to_vec());
    Ok(retained)
}
pub fn validate_practice(
    bound: &BoundRecorder,
    snapshot: &PracticeRecording,
) -> Result<(), &'static str> {
    if !bound.ptr_eq(&snapshot.owner) {
        return Err("Foreign practice recorder");
    }
    let owner = bound.upgrade().ok_or("Stale practice recorder")?;
    let recorder = owner.lock().map_err(|_| "Busy practice recorder")?;
    if snapshot.durable.is_none() && snapshot.length > recorder.stamps.len() {
        return Err("Practice recorder prefix was discarded");
    }
    Ok(())
}
pub fn restore_practice(
    bound: &BoundRecorder,
    snapshot: &PracticeRecording,
) -> Result<(), &'static str> {
    validate_practice(bound, snapshot)?;
    let owner = bound.upgrade().ok_or("Stale practice recorder")?;
    let mut recorder = owner.lock().map_err(|_| "Busy practice recorder")?;
    recorder.state = snapshot.state.clone();
    if let Some(stamps) = &snapshot.durable {
        recorder.stamps.clone_from(stamps);
    } else {
        recorder.stamps.truncate(snapshot.length);
    }
    Ok(())
}
#[derive(Resource, Default)]
struct Recorders {
    next: u32,
    entries: BTreeMap<u32, SharedRecorder>,
}
fn fail(s: &'static str) -> RuntimeError {
    RuntimeError::message(s)
}
fn stamp(a: &[f64]) -> Result<Stamp, &'static str> {
    if a.len() != 9 || a.iter().any(|v| !v.is_finite()) {
        return Err("Invalid KSV stamp");
    }
    Ok(a.try_into().unwrap())
}
impl Recorder {
    fn new(ceiling: f64) -> Self {
        Self {
            state: Metadata {
                ceiling,
                started: false,
                stopped: false,
                finish_elapsed_ms: None,
                base: 0.,
                next: 0.,
                previous_time: 0.,
                previous: None,
            },
            stamps: Vec::new(),
        }
    }
    fn push(&mut self, value: Stamp) -> Result<(), &'static str> {
        if self.stamps.len() >= LIMIT {
            return Err("KSV stamp budget");
        }
        self.stamps.push(value);
        Ok(())
    }
    fn begin(&mut self, mut value: Stamp) -> Result<(), &'static str> {
        value[0] = 0.;
        value[8] = 0.;
        self.push(value)
    }
    fn update(&mut self, value: Stamp) -> Result<bool, &'static str> {
        let s = &mut self.state;
        if s.stopped || s.finish_elapsed_ms.is_some() {
            return Ok(false);
        }
        if self.stamps.len() >= LIMIT {
            s.stopped = true;
            return Ok(false);
        }
        if !s.started {
            s.started = true;
            s.base = value[0];
            s.next = value[0];
            s.previous_time = value[0];
            s.previous = Some(value);
            let mut seed = value;
            seed[0] = 0.;
            self.push(seed)?;
            return Ok(true);
        }
        if value[0] - s.next < 100. {
            s.previous_time = value[0];
            s.previous = Some(value);
            return Ok(false);
        }
        let next = s.next + ((value[0] - s.next) / 100.).floor() * 100.;
        let previous = s.previous.ok_or("KSV recorder missing previous pose")?;
        let elapsed = value[0] - s.previous_time;
        let amount = if elapsed <= 0. {
            1.
        } else {
            f(f(next - s.previous_time) / f(elapsed))
        };
        let mut pose = interpolate(previous, value, amount);
        pose[0] = next - s.base;
        self.push(pose)?;
        let s = &mut self.state;
        s.next = next;
        // Original KSV advances the cursor to the emitted grid while retaining
        // the last pre-grid pose. Keep this state/byte contract across skipped
        // grids; changing resampling semantics requires separate behavior work.
        s.previous_time = next;
        Ok(true)
    }
    fn finish_frame(
        &mut self,
        mut value: Stamp,
        finish_elapsed_ms: f64,
    ) -> Result<(), &'static str> {
        if self.state.finish_elapsed_ms.is_some() || self.state.stopped || !self.state.started {
            return Ok(());
        }
        if finish_elapsed_ms <= 0. || !finish_elapsed_ms.is_finite() {
            return Err("Invalid KSV finish time");
        }
        value[0] -= self.state.base;
        if self.stamps.last().is_some_and(|last| value[0] < last[0]) {
            return Err("KSV finish precedes the latest recorded sample");
        }
        if let Some(last) = self.stamps.last_mut().filter(|last| last[0] == value[0]) {
            *last = value;
        } else if self.stamps.len() < LIMIT {
            self.push(value)?;
        }
        self.state.finish_elapsed_ms = Some(finish_elapsed_ms);
        Ok(())
    }

    fn completion(&self) -> Vec<f64> {
        if let Some(elapsed) = self.state.finish_elapsed_ms {
            vec![1., elapsed]
        } else if self.state.stopped {
            vec![2.]
        } else {
            vec![0.]
        }
    }

    fn metadata(&self) -> Vec<f64> {
        let s = &self.state;
        let mut out = vec![
            s.ceiling,
            s.started as u8 as f64,
            s.stopped as u8 as f64,
            s.base,
            s.next,
            s.previous_time,
            self.stamps.len() as f64,
            s.previous.is_some() as u8 as f64,
        ];
        out.extend(s.previous.unwrap_or([0.; 9]));
        out
    }
    fn parsed_metadata(values: &[f64]) -> Result<(Metadata, usize), &'static str> {
        if values.len() != 17
            || values.iter().any(|v| !v.is_finite())
            || [1, 2, 7].iter().any(|&i| ![0., 1.].contains(&values[i]))
            || values[6] < 0.
            || values[6] > LIMIT as f64
            || values[6].fract() != 0.
        {
            return Err("Invalid KSV metadata");
        }
        Ok((
            Metadata {
                ceiling: values[0],
                started: values[1] != 0.,
                stopped: values[2] != 0.,
                finish_elapsed_ms: None,
                base: values[3],
                next: values[4],
                previous_time: values[5],
                previous: if values[7] == 0. {
                    None
                } else {
                    Some(values[8..].try_into().unwrap())
                },
            },
            values[6] as usize,
        ))
    }
}
// PARITY-LOCK(recording-quaternion): reuse the existing ordered f32 polynomial
// and original position rounding, rather than glam/slerp/FMA. NOT_MEASURED;
// replacing them needs KSV-byte, antipodal/near-zero/threshold and CPU A/B.
fn interpolate(a: Stamp, b: Stamp, t: f64) -> Stamp {
    let mut qa = [a[5], a[6], a[7], a[4]];
    let qb = [b[5], b[6], b[7], b[4]];
    if crate::actor_math::dot(qb, qa) < 0. {
        qa = qa.map(|v| -v);
    }
    let q = quat(qa, qb, t);
    let mut out = b;
    for i in 1..4 {
        out[i] = f(f(f(b[i] - a[i]) * t) + a[i]);
    }
    out[4] = q[3];
    out[5..8].copy_from_slice(&q[..3]);
    out
}
fn encoded(s: Stamp, ceiling: f64) -> Stamp {
    let clamp = |x: f64, lo: f64, hi: f64| {
        let v = f(x);
        if v > hi {
            f(hi)
        } else if v < lo {
            f(lo)
        } else {
            v
        }
    };
    let mut out = s;
    out[0] = (number_word(s[0]) as f64 / 100.).trunc();
    out[1] = f(clamp(s[1], -3000., 3000.) * 10.).trunc();
    out[2] = f(clamp(s[2], -3000., 3000.) * 10.).trunc();
    out[3] = f(f(clamp(s[3], -10., ceiling) - 590.) * 50.).trunc();
    for i in 4..8 {
        out[i] = f(f(s[i]) * 10000.).trunc();
    }
    out[8] = (number_word(s[8]) & 65535) as f64;
    out
}
pub fn bound(world: &World, id: u32) -> Result<BoundRecorder, RuntimeError> {
    let records = world
        .get_resource::<Recorders>()
        .ok_or_else(|| fail("Stale KSV recorder"))?;
    let value = records
        .entries
        .get(&id)
        .ok_or_else(|| fail("Stale KSV recorder"))?;
    Ok(Arc::downgrade(value))
}
pub fn command(
    world: &mut World,
    id: u32,
    op: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    if values.len() > 17 + LIMIT * 9 || (op != 10 && values.iter().any(|v| !v.is_finite())) {
        return Err(fail("Invalid KSV request"));
    }
    if op == 9 && id == 0 && values.is_empty() {
        return Ok(world
            .get_resource::<Recorders>()
            .map(|r| {
                vec![
                    r.entries.len() as f64,
                    r.entries
                        .values()
                        .map(|v| v.lock().map(|v| v.stamps.len()).unwrap_or(0))
                        .sum::<usize>() as f64,
                ]
            })
            .unwrap_or_else(|| vec![0., 0.]));
    }
    if op == 0 {
        if id != 0 || values.len() != 1 {
            return Err(fail("Invalid KSV configuration"));
        }
        world.init_resource::<Recorders>();
        let mut records = world.resource_mut::<Recorders>();
        if records.entries.len() >= 128 {
            return Err(fail("KSV owner budget"));
        }
        let next = records
            .next
            .checked_add(1)
            .ok_or_else(|| fail("KSV identity exhausted"))?;
        records.next = next;
        records
            .entries
            .insert(next, Arc::new(Mutex::new(Recorder::new(values[0]))));
        return Ok(vec![next as f64]);
    }
    if op == 8 {
        if !values.is_empty() {
            return Err(fail("Invalid KSV release"));
        }
        let removed = world
            .get_resource_mut::<Recorders>()
            .and_then(|mut r| r.entries.remove(&id));
        if removed.is_none() {
            return Err(fail("Stale KSV recorder"));
        }
        return Ok(vec![]);
    }
    let handle = world
        .get_resource::<Recorders>()
        .and_then(|r| r.entries.get(&id))
        .cloned()
        .ok_or_else(|| fail("Stale KSV recorder"))?;
    let mut r = handle.lock().map_err(|_| fail("KSV state poisoned"))?;
    let result = (|| -> Result<Vec<f64>, &'static str> {
        match op {
            1 => {
                r.begin(stamp(values)?)?;
                Ok(vec![])
            }
            2 => Ok(vec![r.update(stamp(values)?)? as u8 as f64]),
            10 => {
                if values.is_empty()
                    || (values.len() - 1) % 13 != 0
                    || values.len() > 1 + 4096 * 13
                    || ![0., 1.].contains(&values[0])
                {
                    return Err("Invalid KSV frame batch");
                }
                let rows = &values[1..];
                for row in rows.chunks_exact(13) {
                    if row[0].is_nan()
                        || row[0] == f64::INFINITY
                        || row[1..8].iter().any(|v| !v.is_finite())
                        || [9, 10, 11].iter().any(|i| ![0., 1.].contains(&row[*i]))
                    {
                        return Err("Invalid recorded KSV frame");
                    }
                }
                let sample = |row: &[f64]| {
                    let state = if row[8].is_finite()
                        && row[8] >= 0.
                        && row[8] <= u32::MAX as f64
                        && row[8].fract() == 0.
                    {
                        row[8] as u32
                    } else {
                        u32::MAX
                    };
                    let status = openkart_simulation::app_runtime::runtime_status(
                        state,
                        row[9] != 0.,
                        row[10] != 0.,
                        (row[11] != 0.).then_some(row[12]),
                    );
                    [
                        if row[0] <= 0. { 0. } else { row[0] },
                        row[1],
                        -row[3],
                        row[2],
                        row[4],
                        row[5],
                        row[6],
                        row[7],
                        status as f64,
                    ]
                };
                if values[0] != 0. && !rows.is_empty() {
                    r.begin(sample(&rows[..13]))?;
                }
                let mut captured = 0.;
                for row in rows.chunks_exact(13) {
                    captured += r.update(sample(row))? as u8 as f64;
                }
                Ok(vec![captured])
            }
            11 if values.is_empty() => Ok(r.completion()),
            3..=5 => {
                if !values.is_empty() {
                    return Err("Invalid KSV snapshot request");
                }
                if op == 3 {
                    return Ok(r.metadata());
                }
                Ok(r.stamps
                    .iter()
                    .flat_map(|&s| {
                        if op == 4 {
                            s
                        } else {
                            encoded(s, r.state.ceiling)
                        }
                    })
                    .collect())
            }
            6 => {
                let (state, len) = Recorder::parsed_metadata(values)?;
                if len > r.stamps.len() {
                    return Err("The replay rewind target was discarded");
                }
                r.stamps.truncate(len);
                r.state = state;
                Ok(vec![])
            }
            7 => {
                let meta = values.get(..17).ok_or("Invalid KSV restore")?;
                let (state, len) = Recorder::parsed_metadata(meta)?;
                if values.len() != 17 + len * 9 {
                    return Err("Invalid KSV restore length");
                }
                let stamps = values[17..]
                    .chunks_exact(9)
                    .map(stamp)
                    .collect::<Result<Vec<_>, _>>()?;
                r.state = state;
                r.stamps = stamps;
                Ok(vec![])
            }
            _ => Err("Unknown KSV operation"),
        }
    })();
    result.map_err(fail)
}
pub fn seed(bound: &BoundRecorder, sample: Stamp) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        let mut r = r.lock().map_err(|_| "KSV state poisoned")?;
        let ceiling = r.state.ceiling;
        *r = Recorder::new(ceiling);
        r.begin(sample)?;
    }
    Ok(())
}
pub fn advance(bound: &BoundRecorder, sample: Stamp) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        r.lock().map_err(|_| "KSV state poisoned")?.update(sample)?;
    }
    Ok(())
}

/// Start native race sampling on the GO frame. The initial pose was seeded
/// when the recorder was bound during countdown, and the 100 ms grid is
/// anchored to the race clock even if the first step lands just after GO.
pub fn advance_from_start(
    bound: &BoundRecorder,
    sample: Stamp,
    start_time: f64,
) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        let mut r = r.lock().map_err(|_| "KSV state poisoned")?;
        if !r.state.started {
            r.state.started = true;
            r.state.base = start_time;
            r.state.next = start_time;
            r.state.previous_time = sample[0];
            r.state.previous = Some(sample);
        }
        r.update(sample)?;
    }
    Ok(())
}

/// Record the final pose exactly once, when the native race owns a finish time.
pub fn finish(bound: &BoundRecorder, sample: Stamp, elapsed_ms: f64) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        r.lock()
            .map_err(|_| "KSV state poisoned")?
            .finish_frame(sample, elapsed_ms)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(time: f64) -> Stamp {
        [time, time / 1000., 0., 0., 1., 0., 0., 0., 0.]
    }

    #[test]
    fn completion_accepts_long_races_and_a_rounded_terminal_sample() {
        let mut recorder = Recorder::new(1500.);
        recorder.update(pose(7000.)).unwrap();
        recorder.update(pose(7300.)).unwrap();
        assert_eq!(recorder.completion(), [0.]);
        recorder.finish_frame(pose(7350.), 350.).unwrap();
        assert_eq!(recorder.completion(), [1., 350.]);
        recorder.update(pose(7800.)).unwrap();
        assert_eq!(recorder.stamps.last().unwrap()[0], 350.);

        let mut recorder = Recorder::new(1500.);
        recorder.update(pose(7000.)).unwrap();
        recorder.update(pose(607000.)).unwrap();
        recorder.finish_frame(pose(607150.), 600100.).unwrap();
        assert_eq!(recorder.completion(), [1., 600100.]);
        assert_eq!(recorder.stamps.len(), 3);
    }

    #[test]
    fn stamp_limit_stops_ghost_capture_without_failing_the_race() {
        let mut recorder = Recorder::new(1500.);
        recorder.state.started = true;
        recorder.stamps.resize(LIMIT, pose(0.));
        assert!(!recorder.update(pose(100.)).unwrap());
        assert_eq!(recorder.completion(), [2.]);
    }
}

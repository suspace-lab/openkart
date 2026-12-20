//! Thread-local C ABI for NumPy and native trainers. See openkart_rl.h.
mod policy;
use openkart_rl::{
    Action, Env, PreparedRace, RaceMode, RaceOptions, Region, Snapshot, SpeedGrade, Status, VecEnv,
    WIDTH,
};
use policy::{project, FEATURES, TAIL};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{c_char, CStr, CString},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    data: String,
    track: String,
    kart: String,
    character: String,
    region: Region,
    speed: String,
    #[serde(default)]
    era: openkart_rl::Era,
    mode: String,
    laps: u32,
    count: usize,
    threads: usize,
    limit: u32,
    preroll: u32,
    policy: bool,
}

impl Config {
    fn options(&self) -> Result<RaceOptions, String> {
        let mut options = RaceOptions::new(self.laps);
        options.era = self.era;
        options.mode = RaceMode::parse(&self.mode)?;
        options.speed = SpeedGrade::parse(&self.speed)?;
        Ok(options)
    }
}

#[test]
fn v1_uses_shared_era_selection() {
    let mut value = serde_json::json!({
        "data":"pack","track":"course","kart":"example","character":"driver",
        "region":"auto","speed":"standard","mode":"time-attack","laps":1,
        "count":1,"threads":1,"limit":10,"preroll":0,"policy":false
    });
    let options = |v: &serde_json::Value| {
        serde_json::from_value::<Config>(v.clone())
            .unwrap()
            .options()
            .unwrap()
    };
    let defaults = options(&value);
    assert_eq!(defaults, RaceOptions::new(1));
    assert_eq!(defaults.era, openkart_rl::Era::Auto);
    assert_eq!(
        defaults.speed.driving_era(defaults.era),
        openkart_rl::Era::Modern
    );
    let caps: serde_json::Value =
        serde_json::from_slice(unsafe { CStr::from_ptr(okrl_v1_describe()) }.to_bytes()).unwrap();
    assert_eq!(caps["era"]["default"], "auto");
    for era in openkart_rl::Era::ALL {
        value["era"] = serde_json::json!(era);
        assert!(caps["era"]["enum"]
            .as_array()
            .unwrap()
            .contains(&value["era"]));
        assert_eq!(options(&value).era, era);
    }
    value["era"] = serde_json::json!("unknown");
    assert!(serde_json::from_value::<Config>(value).is_err());
}

enum Backend {
    One(Box<Env>, Option<Box<Snapshot>>),
    Many(VecEnv),
}

struct Trainer {
    backend: Backend,
    actions: Vec<Action>,
    distances: Vec<f32>,
    policy: bool,
    preroll: u32,
    failed: bool,
}

impl Trainer {
    fn new(c: Config) -> Result<Self, String> {
        if c.count == 0
            || c.threads == 0
            || c.laps == 0
            || c.limit <= c.preroll
            || c.count > isize::MAX as usize / (4 * (2 * FEATURES + TAIL))
        {
            return Err("invalid batch size, thread count, laps or episode length".into());
        }
        let options = c.options()?;
        let race = PreparedRace::load(
            c.data.as_ref(),
            &c.track,
            &c.kart,
            &c.character,
            options,
            c.region,
        )?;
        let backend = if c.count == 1 {
            Backend::One(Box::new(Env::new(race, c.limit)?), None)
        } else {
            Backend::Many(VecEnv::new(race, c.count, c.limit, c.threads)?)
        };
        let mut trainer = Self {
            backend,
            actions: vec![Action::default(); c.count],
            distances: vec![0.; c.count],
            policy: c.policy,
            preroll: c.preroll,
            failed: false,
        };
        if c.preroll != 0 {
            trainer.reset(None)?;
        }
        Ok(trainer)
    }

    fn reset(&mut self, row: Option<usize>) -> Result<(), String> {
        match &mut self.backend {
            Backend::One(e, _) => {
                e.reset_with_preroll(self.preroll)?;
            }
            Backend::Many(e) => match row {
                Some(i) => {
                    e.reset_at_with_preroll(i, self.preroll)?;
                }
                None => {
                    e.reset_with_preroll(self.preroll)?;
                }
            },
        }
        Ok(())
    }

    fn visit(&self, mut f: impl FnMut(usize, &[f32], Status)) {
        match &self.backend {
            Backend::One(e, _) => {
                let step = e.last();
                f(0, &step.observation.row(), step.status);
            }
            Backend::Many(e) => {
                let b = e.last();
                for (i, row) in b.observations.chunks_exact(WIDTH).enumerate() {
                    f(i, row, b.statuses[i]);
                }
            }
        }
    }

    fn run(&mut self, op: u32, arg: u32, masks: &[u8], output: &mut [f32]) -> Result<(), String> {
        let count = self.actions.len();
        let stepping = op == 1;
        match op {
            0 => self.reset(None)?,
            1 => {
                if arg == 0 {
                    return Err("repeat must be positive".into());
                }
                for (action, &mask) in self.actions.iter_mut().zip(masks) {
                    *action = Action::from_mask(mask);
                }
                match &mut self.backend {
                    Backend::One(e, _) => {
                        self.distances[0] = e.last().observation.distance;
                        e.step_repeat(self.actions[0], arg)?;
                    }
                    Backend::Many(e) => {
                        for (dst, row) in self
                            .distances
                            .iter_mut()
                            .zip(e.last().observations.chunks_exact(WIDTH))
                        {
                            *dst = row[18];
                        }
                        e.step_repeat(&self.actions, arg)?;
                    }
                }
            }
            2 if (arg as usize) < count => self.reset(Some(arg as usize))?,
            3 | 4 => {
                let Backend::One(e, slot) = &mut self.backend else {
                    return Err("checkpoint requires one row".into());
                };
                if op == 3 {
                    *slot = Some(Box::new(e.snapshot()?));
                } else {
                    e.restore(slot.as_ref().ok_or("no checkpoint")?)?;
                }
            }
            5 => {}
            _ => return Err("invalid operation or row".into()),
        }
        if !self.policy {
            self.visit(|i, row, s| {
                let dst = &mut output[i * (WIDTH + 7)..][..WIDTH + 7];
                dst[..WIDTH].copy_from_slice(row);
                dst[WIDTH..].copy_from_slice(&s.row());
            });
            return Ok(());
        }
        let (next, rest) = output.split_at_mut(count * FEATURES);
        let (last, tails) = rest.split_at_mut(count * FEATURES);
        let mut done = false;
        self.visit(|i, row, status| {
            project(&mut last[i * FEATURES..][..FEATURES], row, status);
            let tail = &mut tails[i * TAIL..][..TAIL];
            if stepping {
                tail.copy_from_slice(&policy::transition(
                    row,
                    status,
                    self.distances[i],
                    arg,
                    self.preroll,
                ));
                done |= status.done();
            } else {
                tail.fill(0.);
            }
        });
        if done {
            match &mut self.backend {
                Backend::One(e, _) => {
                    e.reset_with_preroll(self.preroll)?;
                }
                Backend::Many(e) => {
                    e.reset_done(self.preroll)?;
                }
            }
            self.visit(|i, row, status| {
                project(&mut next[i * FEATURES..][..FEATURES], row, status)
            });
        } else {
            next.copy_from_slice(last);
        }
        Ok(())
    }
}

// A handle never dereferences a foreign pointer or transfers a Bevy world.
// An ID from another thread cannot resolve, even if the row count matches.
thread_local! {
    static HANDLES:RefCell<HashMap<u64,Trainer>>=RefCell::new(HashMap::new());
    static ERROR:RefCell<CString>=RefCell::new(CString::default());
}
static NEXT: AtomicU64 = AtomicU64::new(1);

fn guard<T: Default>(f: impl FnOnce() -> Result<T, String>) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("training panic".into()))
    {
        Ok(value) => value,
        Err(message) => {
            ERROR.with(|e| *e.borrow_mut() = CString::new(message.replace('\0', " ")).unwrap());
            T::default()
        }
    }
}

/// Borrowed immutable JSON, valid until the library unloads.
#[no_mangle]
pub extern "C" fn okrl_v1_describe() -> *const c_char {
    static DESCRIPTION: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    guard(|| {
        Ok(DESCRIPTION
            .get_or_init(|| {
                use openkart_rl::{Era, TICK_MS};
                let by_speed: serde_json::Map<_, _> = SpeedGrade::ALL
                    .into_iter()
                    .map(|speed| {
                        (
                            speed.as_str().to_owned(),
                            serde_json::json!(speed.driving_era(Era::Auto)),
                        )
                    })
                    .collect();
                CString::new(serde_json::json!({
            "abi":"okrl_v1","driveSchema":"openkart.drive/1","tickMs":TICK_MS,
            "rawWidths":[WIDTH,7],"policyWidths":[FEATURES,FEATURES,TAIL],
            "featureRevision":1,"rewardRevision":1,"threadAffine":true,
            "actionBits":["forward","brake","left","right","drift","boost","instantBoost","swap"],
            "snapshot":{"singleRow":true,"staticSceneOnly":true},
            "era":{"optional":true,"default":Era::default(),"enum":Era::ALL,"autoBySpeed":by_speed}
        }).to_string()).unwrap()
            })
            .as_ptr())
    })
}

#[no_mangle]
pub extern "C" fn okrl_v1_error() -> *const c_char {
    ERROR.with(|e| e.borrow().as_ptr())
}

/// # Safety
/// config must point to a readable NUL-terminated JSON string.
#[no_mangle]
pub unsafe extern "C" fn okrl_v1_create(config: *const c_char) -> u64 {
    guard(|| {
        if config.is_null() {
            return Err("null configuration".into());
        }
        let config = unsafe { CStr::from_ptr(config) };
        let trainer =
            Trainer::new(serde_json::from_slice(config.to_bytes()).map_err(|e| e.to_string())?)?;
        let id = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "handle exhaustion")?;
        HANDLES.with(|handles| handles.borrow_mut().insert(id, trainer));
        Ok(id)
    })
}

/// # Safety
/// Provide disjoint buffers of the declared lengths. Input contains valid
/// bytes. Output is aligned, writable float storage, exclusive for this call.
#[no_mangle]
pub unsafe extern "C" fn okrl_v1_call(
    id: u64,
    op: u32,
    arg: u32,
    input: *const u8,
    n: usize,
    output: *mut f32,
    len: usize,
) -> i32 {
    guard(|| {
        HANDLES.with(|handles| {
            let mut handles = handles.borrow_mut();
            let t = handles.get_mut(&id).ok_or("closed or foreign handle")?;
            if t.failed {
                return Err("discard failed environment".into());
            }
            let count = t.actions.len();
            let width = if t.policy {
                2 * FEATURES + TAIL
            } else {
                WIDTH + 7
            };
            if len != count * width
                || output.is_null()
                || !output.is_aligned()
                || (op == 1 && (n != count || input.is_null()))
            {
                return Err("invalid training buffer".into());
            }
            let masks = if op == 1 {
                unsafe { std::slice::from_raw_parts(input, n) }
            } else {
                &[]
            };
            // Callers may provide uninitialized storage (e.g. numpy.empty).
            let out = unsafe {
                output.write_bytes(0, len);
                std::slice::from_raw_parts_mut(output, len)
            };
            t.failed = true;
            let result = t.run(op, arg, masks, out);
            t.failed = result.is_err() && matches!(op, 0..=2);
            result.map(|_| 1)
        })
    })
}

#[no_mangle]
pub extern "C" fn okrl_v1_drop(id: u64) -> i32 {
    guard(|| {
        HANDLES.with(|handles| {
            handles
                .borrow_mut()
                .remove(&id)
                .map(|_| 1)
                .ok_or_else(|| "closed or foreign handle".into())
        })
    })
}

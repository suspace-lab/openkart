//! Original linked vehicle visibility/deadline owner (no host frame reducer).
use crate::RuntimeErrorExt;
use serde_json::Value;
type R<T> = Result<T, String>;
fn integer(v: &Value) -> R<f64> {
    v.as_f64()
        .filter(|n| n.is_finite() && n.fract() == 0.)
        .ok_or("Linked state integer invalid".into())
}
fn node(v: &Value, count: usize) -> R<usize> {
    let n = integer(v)?;
    if n < 0. || n >= count as f64 {
        Err("Linked node owner invalid".into())
    } else {
        Ok(n as usize)
    }
}
pub struct Linked {
    pub normal: Vec<usize>,
    pub mount: usize,
    pub character: usize,
    always: bool,
    mode: i32,
    previous: u32,
    deadline: u32,
    shadow: bool,
    speed: bool,
    reset_mode: i32,
    dirty: bool,
}
impl Linked {
    pub fn read(v: &Value, count: usize) -> R<Self> {
        let normal = v["normalPrefixNodes"]
            .as_array()
            .ok_or("Linked prefix nodes missing")?
            .iter()
            .map(|v| node(v, count))
            .collect::<R<Vec<_>>>()?;
        let mode = integer(&v["mode"])?;
        let previous = integer(&v["previousState"])?;
        let deadline = integer(&v["deadline"])?;
        if !(-2147483648. ..=2147483647.).contains(&mode)
            || !(0. ..=4294967295.).contains(&previous)
            || !(0. ..=4294967295.).contains(&deadline)
        {
            return Err("Linked state range invalid".into());
        }
        Ok(Self {
            normal,
            mount: node(&v["linkedMountNode"], count)?,
            character: node(&v["linkedCharacterNode"], count)?,
            always: v["alwaysLinked"] == true,
            mode: mode as i32,
            previous: previous as u32,
            deadline: deadline as u32,
            shadow: v["shadowEnabled"] != false,
            speed: v["speedRace"] == true,
            reset_mode: v["resetMode"].as_i64().unwrap_or(3) as i32,
            dirty: false,
        })
    }
    pub fn set_mode(&mut self, mode: i32) -> bool {
        if self.always || mode == 2 || (self.mode == 2 && mode < 2) {
            return false;
        }
        let next = if mode == 4 { 0 } else { mode };
        if next == self.mode {
            return false;
        }
        self.mode = next;
        self.shadow = !(self.mode == 1 || self.mode == 3);
        self.dirty = true;
        true
    }
    pub fn frame(&mut self, state: u32, now: u32) -> Option<u32> {
        let repeat = self.speed && state == 11 && self.previous != 0;
        let mut motion = None;
        if state != self.previous || repeat {
            if self.previous != 0 {
                self.deadline = 0;
                if self.set_mode(0) {
                    motion = Some(18)
                }
            }
            self.previous = state;
            let arm = if self.speed {
                state != 0 && !repeat && ![1, 2, 13, 14, 15, 16, 18, 19].contains(&state)
            } else {
                state == 3
            };
            if arm {
                self.deadline = now.wrapping_add(100)
            }
        }
        if self.deadline != 0 && self.deadline < now {
            self.deadline = 0;
            if self.set_mode(1) {
                motion = Some(14)
            }
        }
        motion
    }
    pub fn updates(&mut self) -> Option<Vec<(usize, bool)>> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        let linked = self.mode == 1 || self.mode == 3;
        let mut out = self
            .normal
            .iter()
            .map(|node| (*node, !linked))
            .collect::<Vec<_>>();
        out.push((self.mount, true));
        out.push((self.character, linked));
        Some(out)
    }
    pub fn reset(&mut self) {
        self.previous = 0;
        self.deadline = 0;
        self.set_mode(3);
        self.set_mode(self.reset_mode);
    }
    pub fn command(&mut self, op: u32, mode: i32) -> Result<(), &'static str> {
        match op {
            0 => {
                self.previous = 0;
                self.deadline = 0;
                self.set_mode(3);
            }
            1 => {
                self.set_mode(mode);
            }
            _ => return Err("Unknown linked presentation command"),
        };
        Ok(())
    }
    pub fn shadow(&self) -> bool {
        self.shadow
    }
    pub fn state(&self) -> Vec<f64> {
        vec![
            self.mode as f64,
            self.previous as f64,
            self.deadline as f64,
            if self.shadow { 1. } else { 0. },
        ]
    }
}
pub struct ResourceLinkedPresentation {
    inner: Linked,
}
impl ResourceLinkedPresentation {
    pub fn new(
        config: &str,
        count: u32,
    ) -> Result<ResourceLinkedPresentation, crate::RuntimeError> {
        let v = serde_json::from_str(config)
            .map_err(|e| crate::RuntimeError::message(&e.to_string()))?;
        Ok(Self {
            inner: Linked::read(&v, count as usize)
                .map_err(|e| crate::RuntimeError::message(&e))?,
        })
    }
    pub fn frame(&mut self, state: u32, time: u32) -> Vec<f64> {
        let motion = self.inner.frame(state, time);
        let mut out = vec![motion.map(|n| n as f64).unwrap_or(-1.)];
        out.extend(self.inner.state());
        let updates = self.inner.updates().unwrap_or_default();
        out.push(updates.len() as f64);
        for (node, visible) in updates {
            out.extend([node as f64, if visible { 1. } else { 0. }])
        }
        out
    }
    pub fn command(&mut self, op: u32, mode: i32) -> Result<(), crate::RuntimeError> {
        self.inner
            .command(op, mode)
            .map_err(crate::RuntimeError::message)
    }
    pub fn state(&self) -> Vec<f64> {
        self.inner.state()
    }
}
// PARITY-LOCK(linked-absolute-deadline): preserve the original strict unsigned
// deadline<now comparison, repeated speed-race11 rule and mode2 guards. Modular
// clocks/state consolidation may change wrap-boundary behavior; NOT_MEASURED,
// require independent transition/seek/reset/visibility and CPU/GPU A/B first.

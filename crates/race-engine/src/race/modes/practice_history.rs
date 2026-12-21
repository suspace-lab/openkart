//! Original bounded practice timeline. host retains only snapshot capabilities.
use crate::{RuntimeError, RuntimeErrorExt};
use serde_json::{json, Value};
pub struct History {
    times: [Option<f64>; 500],
    head: usize,
    size: usize,
    last: f64,
}
impl Default for History {
    fn default() -> Self {
        Self {
            times: [None; 500],
            head: 0,
            size: 0,
            last: f64::NEG_INFINITY,
        }
    }
}
impl History {
    fn at(&self, index: usize) -> f64 {
        self.times[(self.head + index) % 500].unwrap()
    }
    fn state(&self) -> Value {
        json!({"head":self.head,"size":self.size,"lastCaptureMs":if self.last.is_finite(){Some(self.last)}else{None}})
    }
    pub fn command(&mut self, c: &Value) -> Result<Value, RuntimeError> {
        let fail = || RuntimeError::message("Invalid practice history command");
        let time = || {
            c["time"]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(fail)
        };
        Ok(match c["op"].as_str().unwrap_or("") {
            "wants" => json!(time().is_ok_and(|t| t - self.last >= 32.)),
            "capture" => {
                let t = time()?;
                let mut evicted = Vec::new();
                let mut slot = None;
                if t >= 0. && t > self.last {
                    while self.size > 0 && (t - self.at(0) > 16000. || self.size == 500) {
                        evicted.push(self.head);
                        self.times[self.head] = None;
                        self.head = (self.head + 1) % 500;
                        self.size -= 1;
                    }
                    let i = (self.head + self.size) % 500;
                    self.times[i] = Some(t);
                    self.size += 1;
                    self.last = t;
                    slot = Some(i);
                }
                json!({"state":self.state(),"slot":slot,"evicted":evicted})
            }
            "select" => {
                let t = time()?;
                let mut i = self.size.saturating_sub(1);
                while i > 0 && self.at(i) > t - 1000. {
                    i -= 1;
                }
                if self.size == 0 || self.at(i) >= t || t - self.at(i) > 16000. {
                    Value::Null
                } else {
                    json!(i)
                }
            }
            "truncate" => {
                let i = c["index"]
                    .as_u64()
                    .filter(|i| *i < (self.size as u64))
                    .ok_or_else(fail)? as usize;
                let mut evicted = Vec::new();
                while self.size > i + 1 {
                    self.size -= 1;
                    let slot = (self.head + self.size) % 500;
                    self.times[slot] = None;
                    evicted.push(slot);
                }
                self.last = self.at(i);
                json!({"state":self.state(),"evicted":evicted})
            }
            "at" => {
                let i = c["index"]
                    .as_u64()
                    .filter(|i| *i < (self.size as u64))
                    .ok_or_else(fail)? as usize;
                json!((self.head + i) % 500)
            }
            "clear" => {
                *self = Self::default();
                self.state()
            }
            _ => return Err(fail()),
        })
    }
}

//! Infinite drift-charge queue using f64 entries with f32 arithmetic at update
//! sites; shared by the resident kart and isolated mode API. Queue entries retain
//! f64 precision until update.
#[cfg(feature = "app-world")]
use serde_json::{json, Value};
#[derive(Clone)]
pub struct Charge {
    #[cfg(feature = "app-world")]
    pub gauge: f64,
    pub scale: f64,
    pub auto_per_second: f64,
    pub event_per_second: f64,
    pub pending: Vec<f64>,
    #[cfg(feature = "app-world")]
    pub drafting: bool,
}
fn f(x: f64) -> f64 {
    x as f32 as f64
}
impl Charge {
    #[cfg(feature = "app-world")]
    pub fn new(gauge: f64) -> Self {
        let scale = gauge / 3750.;
        Self {
            gauge,
            scale,
            auto_per_second: f((350. * 2.967272996902466) * scale),
            event_per_second: f(6000. * scale),
            pending: vec![],
            drafting: false,
        }
    }
    #[cfg(feature = "app-world")]
    pub fn start(&mut self, elapsed: f64) -> Result<(), &'static str> {
        if !elapsed.is_finite() || !(0. ..=0.100001).contains(&elapsed) {
            return Err("Infinite drift start charge requires a valid start delta.");
        }
        self.pending
            .push(f((1. - 7.5 * (elapsed - 0.05)) * self.gauge));
        Ok(())
    }
    pub fn small(&mut self) {
        self.pending.push(550. * self.scale);
    }
    #[cfg(feature = "app-world")]
    pub fn draft(&mut self, on: bool) {
        if on && !self.drafting {
            self.pending.push(962.5 * self.scale);
        }
        self.drafting = on;
    }
    pub fn update(&mut self, dt: f64, speed: f64, extra: f64) -> f64 {
        let mut amount = 0.;
        let mut retained = 0;
        for i in 0..self.pending.len() {
            let entry = self.pending[i];
            let step = entry.min(f(dt * self.event_per_second));
            amount = f(amount + step);
            let remaining = f(entry - step);
            if remaining > 0. {
                self.pending[retained] = remaining;
                retained += 1;
            }
        }
        self.pending.truncate(retained);
        if speed.trunc() >= 100. {
            amount = f(amount + f(dt * f(self.auto_per_second + f(extra))));
        }
        amount
    }
    #[cfg(feature = "app-world")]
    pub fn clear(&mut self) {
        self.pending.clear();
    }
    #[cfg(feature = "app-world")]
    pub fn reset(&mut self) {
        self.clear();
        self.drafting = false;
    }
    #[cfg(feature = "app-world")]
    pub fn snapshot(&self) -> Value {
        json!({"gauge":self.gauge,"scale":self.scale,"autoPerSecond":self.auto_per_second,"eventPerSecond":self.event_per_second,"pending":self.pending,"drafting":self.drafting})
    }
    #[cfg(feature = "app-world")]
    pub fn command(&mut self, c: &Value) -> Result<Value, &'static str> {
        let num = |key: &str| c[key].as_f64().unwrap_or(0.);
        match c["op"].as_str().unwrap_or("") {
            "start" => self.start(num("elapsed"))?,
            "small" => self.small(),
            "draft" => self.draft(c["on"].as_bool().unwrap_or(false)),
            "update" => return Ok(json!(self.update(num("dt"), num("speed"), num("extra")))),
            "clear" => self.clear(),
            "reset" => self.reset(),
            "snapshot" => return Ok(self.snapshot()),
            "capture" => return Ok(json!({"pending":self.pending,"drafting":self.drafting})),
            "restore" => {
                self.pending = serde_json::from_value(c["state"]["pending"].clone())
                    .map_err(|_| "Invalid DriftInfinite snapshot")?;
                self.drafting = c["state"]["drafting"]
                    .as_bool()
                    .ok_or("Missing DriftInfinite draft snapshot")?;
            }
            _ => return Err("Unknown DriftInfinite charge command"),
        };
        Ok(Value::Null)
    }
}
// Deferred optimization (drift-infinite-queue): preserve retained entry order and
// f64 queue precision until the f32 update. VecDeque/batched grants are
// not yet measured; require start/boost/draft/reset boundaries, accumulated gauge
// and independent CPU/frame A/B before replacing this scalar owner.

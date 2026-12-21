//! Remaining existing mode state and pure policy mathematics. No host objects.
use crate::{RuntimeError, RuntimeErrorExt};
use openkart_rules::wire::{boolean_or_false, number_or_zero, text_or_empty};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
fn err(s: &str) -> RuntimeError {
    RuntimeError::message(s)
}
fn f(x: f64) -> f64 {
    x as f32 as f64
}
fn tick(v: f64) -> u32 {
    openkart_simulation::app_runtime::number_word(v)
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
pub(crate) struct V {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}
impl V {
    fn one() -> Self {
        Self {
            x: 1.,
            y: 1.,
            z: 1.,
        }
    }
    fn value(v: &Value) -> Self {
        Self {
            x: number_or_zero(&v["x"]),
            y: number_or_zero(&v["y"]),
            z: number_or_zero(&v["z"]),
        }
    }
    fn includes(self, v: f64) -> bool {
        [self.x, self.y, self.z].contains(&v)
    }
}
fn interpolate(nodes: &[V], times: &[u32], elapsed: f64) -> V {
    let Some(next) = times.iter().position(|v| *v as f64 > elapsed) else {
        return *nodes.last().unwrap();
    };
    if next == 0 {
        return nodes[0];
    }
    let previous = next - 1;
    let fraction = f((elapsed - times[previous] as f64) / (times[next] - times[previous]) as f64);
    let inverse = f(1. - fraction);
    let a = nodes[previous];
    let b = nodes[next];
    V {
        x: f(f(a.x * inverse) + f(b.x * fraction)),
        y: f(f(a.y * inverse) + f(b.y * fraction)),
        z: f(f(a.z * inverse) + f(b.z * fraction)),
    }
}
const RESTORE: [[f64; 3]; 7] = [
    [0.9, 0.9, 1.4],
    [1.4, 1., 0.6],
    [0.7, 1., 1.3],
    [1.1, 1., 0.9],
    [0.8, 1., 1.2],
    [1.2, 1., 0.8],
    [1.2, 1.2, 1.2],
];
const OFFSETS: [[f64; 3]; 8] = [
    [1., 1., 1.],
    [7., 7., 7.],
    [9., 7., 5.],
    [5., 7., 9.],
    [8., 7., 6.],
    [6., 7., 8.],
    [7.5, 7., 6.5],
    [7., 7., 7.],
];
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Giant {
    pub local: bool,
    pub main: u32,
    pub extra: u32,
    stamp: u32,
    pub main_scale: V,
    camera_scale: V,
    pub flatten: V,
    pub frozen: bool,
    size_pending: bool,
    size_anchor: u32,
    size_nodes: Vec<V>,
    size_start: V,
    target: f64,
    press_duration: u32,
    press_start: u32,
    restore_requested: bool,
    restore_anchor: Option<u32>,
    resets: Vec<Reset>,
    packets: Vec<Value>,
    visuals: Vec<Value>,
    released: bool,
    behind: bool,
    published_scale: V,
    driving_active: bool,
    #[serde(skip)]
    compensations: u32,
}
#[derive(Serialize)]
struct Reset {
    start: u32,
    latched: bool,
}
impl Giant {
    pub fn new(local: bool) -> Self {
        Self {
            local,
            main: 0,
            extra: 0,
            stamp: 0,
            main_scale: V::one(),
            camera_scale: V::one(),
            flatten: V::one(),
            frozen: false,
            size_pending: false,
            size_anchor: 0,
            size_nodes: vec![],
            size_start: V::one(),
            target: 1.,
            press_duration: 0,
            press_start: 0,
            restore_requested: false,
            restore_anchor: None,
            resets: vec![],
            packets: vec![],
            visuals: vec![],
            released: false,
            behind: false,
            published_scale: V::one(),
            driving_active: false,
            compensations: 0,
        }
    }
    pub fn scale(&self) -> [f64; 3] {
        [
            self.published_scale.x,
            self.published_scale.y,
            self.published_scale.z,
        ]
    }
    pub fn force_bonus(&self) -> f64 {
        if self.behind {
            self.main as f64 * 500.
        } else {
            0.
        }
    }
    pub fn set_driving(&mut self, value: bool) {
        self.driving_active = value;
    }
    pub fn native_frame(
        &mut self,
        frame: openkart_simulation::app_runtime::ModeFrame<'_>,
    ) -> Result<(), &'static str> {
        let time = frame.values[32 + 19];
        if frame.stage == 0 {
            self.flatten = V {
                x: frame.packet[18],
                y: frame.packet[19],
                z: frame.packet[20],
            };
            if frame.io[23] != 0. || frame.io[25] != 0. {
                if self.gate(
                    time,
                    if [1., 2., 3., 7., 8., 11.].contains(&frame.values[32 + 35]) {
                        1
                    } else {
                        0
                    },
                ) && frame.flags[29] == 0
                {
                    self.grow(time);
                }
            }
        }
        if frame.stage == 1 {
            if frame.flags[31] != 0 {
                frame.flags[31] = 0;
                self.restore_requested = true;
            }
            if let Some([primary, secondary, visual]) = self.vehicle(time) {
                frame.packet[23..26].copy_from_slice(&[primary.x, primary.y, primary.z]);
                frame.packet[26..29].copy_from_slice(&[secondary.x, secondary.y, secondary.z]);
                frame.packet[18..21].copy_from_slice(&[visual.x, visual.y, visual.z]);
            }
        }
        frame.mode[8] = self.force_bonus();
        frame.mode[9] = self.frozen as u8 as f64;
        frame.mode[19] += std::mem::take(&mut self.compensations) as f64;
        Ok(())
    }
    pub(crate) fn flattened(&self) -> bool {
        self.flatten.y != f(0.2) && self.flatten.x != f(0.2) && self.flatten.z == f(0.2)
    }
    fn gate(&self, time: f64, kind: u32) -> bool {
        self.local
            && self.driving_active
            && !self.released
            && !(self.main == 4 && kind == 1)
            && (self.stamp == 0 || tick(time - self.stamp as f64) >= 800)
    }
    fn stage(&mut self, time: f64) {
        if self.extra != 0 {
            return;
        }
        if self.main == 0 {
            self.resets.push(Reset {
                start: tick(time),
                latched: self.local,
            });
            if self.local {
                self.frozen = true;
                self.compensations += 1;
            }
            self.visuals.push(json!({"kind":"reset","atMs":time}));
        } else {
            self.visuals.push(json!({"kind":"scale","atMs":time}));
        }
        self.target = [1., 1.5, f(2.1), f(2.8), f(4.4)][self.main as usize];
        self.size_anchor = 0;
        self.size_nodes.clear();
        self.size_pending = true;
    }
    fn grow(&mut self, time: f64) {
        let cells = (self.main + self.extra + 1) % 7;
        self.main = cells.min(4);
        self.extra = cells.saturating_sub(4);
        self.stamp = tick(time);
        self.stage(time);
        self.packets
            .push(json!({"main":self.main,"extra":self.extra,"status":0}));
        self.visuals
            .push(json!({"kind":"stage","cells":cells,"atMs":time}));
    }
    fn press_visual(&mut self) {
        self.flatten = V {
            x: f(1. + f(0.2)),
            y: f(1. + f(0.2)),
            z: f(0.2),
        };
    }
    fn press_timed(&mut self) {
        self.press_visual();
        self.press_duration = 500;
        self.press_start = 0;
        if self.local {
            self.frozen = true;
        }
    }
    pub fn contact(
        &mut self,
        other: &mut Self,
        speed: f64,
        other_speed: f64,
        time: f64,
        suppressed: bool,
    ) {
        if !self.gate(time, 0) {
            return;
        }
        if speed > other_speed && self.main == 4 && self.main > other.main {
            self.stamp = tick(time);
            if suppressed {
                return;
            }
            other.press_visual();
            self.visuals.push(json!({"kind":"press","atMs":time}));
        } else if other_speed > speed && other.main == 4 && other.main > self.main {
            self.stamp = tick(time);
            if suppressed {
                return;
            }
            self.press_timed();
            self.visuals.push(json!({"kind":"press","atMs":time}));
            self.packets
                .push(json!({"main":self.main,"extra":self.extra,"status":1}));
        } else if !suppressed {
            self.grow(time);
        }
    }
    pub fn vehicle(&mut self, time: f64) -> Option<[V; 3]> {
        if self.released {
            return None;
        }
        let time = tick(time);
        if self.restore_requested {
            let anchor = *self.restore_anchor.get_or_insert(time);
            let nodes = RESTORE.map(|[x, y, z]| V {
                x: f(x),
                y: f(y),
                z: f(z),
            });
            self.flatten = interpolate(
                &nodes,
                &[0, 100, 200, 300, 400, 500, 600],
                time.saturating_sub(anchor) as f64,
            );
            if self.flatten.x >= 1. && self.flatten.y >= 1. && self.flatten.z >= 1. {
                self.flatten = V::one();
                self.restore_requested = false;
                self.restore_anchor = None;
            }
        }
        if self.size_pending {
            if self.size_anchor == 0 {
                self.size_anchor = time;
                self.size_start = self.main_scale;
                self.camera_scale = self.size_start;
                let node = |offset: [f64; 3]| {
                    let component = |start: f64, index: usize| {
                        f(start + f(f(self.target - start) / 7.) * offset[index])
                    };
                    V {
                        x: component(self.size_start.x, 0),
                        y: component(self.size_start.y, 1),
                        z: component(self.size_start.z, 2),
                    }
                };
                self.size_nodes = OFFSETS.map(node).to_vec();
                self.size_nodes.push(V {
                    x: self.target,
                    y: self.target,
                    z: self.target,
                });
            }
            let age = time.wrapping_sub(self.size_anchor);
            let elapsed = time.saturating_sub(self.size_anchor) as f64;
            self.main_scale = interpolate(
                &self.size_nodes,
                &[0, 400, 500, 600, 700, 800, 850, 900, 950],
                elapsed,
            );
            let target = V {
                x: self.target,
                y: self.target,
                z: self.target,
            };
            self.camera_scale = interpolate(&[self.size_start, target], &[0, 600], elapsed);
            if age > 950 {
                self.main_scale = target;
                self.camera_scale = target;
                self.size_pending = false;
                self.size_anchor = 0;
            }
        }
        let publish = [self.main_scale, self.camera_scale, self.flatten];
        self.published_scale = V {
            x: f(self.flatten.x * self.main_scale.x),
            y: f(self.flatten.z * self.main_scale.z),
            z: f(self.flatten.y * self.main_scale.y),
        };
        if self.press_duration > 0 {
            if self.press_start == 0 {
                self.press_start = time;
            }
            if time.wrapping_sub(self.press_start) > self.press_duration {
                if self.flatten.includes(f(0.2)) {
                    self.restore_requested = true;
                }
                self.press_duration = 0;
                self.press_start = 0;
                if self.local {
                    self.frozen = false;
                }
            }
        }
        Some(publish)
    }
    pub fn command(&mut self, c: &Value) -> Result<Value, RuntimeError> {
        let time = number_or_zero(&c["time"]);
        let mut value = Value::Null;
        match text_or_empty(&c["op"]) {
            "rank" => self.behind = !c["rank"].is_null() && number_or_zero(&c["rank"]) > 0.,
            "driving" => self.driving_active = boolean_or_false(&c["active"]),
            "flatten" => self.flatten = V::value(&c["scale"]),
            "restore" => self.restore_requested = true,
            "flatten-mode" => {
                if !self.released {
                    let mode = number_or_zero(&c["mode"]);
                    if mode == 0. {
                        if self.flatten.includes(f(0.2)) {
                            self.restore_requested = true;
                        }
                    } else {
                        let wide = f(1. + f(0.2));
                        let narrow = f(0.2);
                        self.flatten = V {
                            x: if mode == 2. { narrow } else { wide },
                            y: if mode == 3. { narrow } else { wide },
                            z: if mode == 1. { narrow } else { wide },
                        };
                    }
                }
            }
            "gate" => value = json!(self.gate(time, number_or_zero(&c["kind"]) as u32)),
            "wall" => {
                if self.gate(
                    time,
                    if [1., 2., 3., 7., 8., 11.].contains(&number_or_zero(&c["physicsState"])) {
                        1
                    } else {
                        0
                    },
                ) && !boolean_or_false(&c["protected"])
                {
                    self.grow(time);
                }
            }
            "contact" => {
                let mut other = Self::new(false);
                other.main = number_or_zero(&c["otherMain"]) as u32;
                self.contact(
                    &mut other,
                    number_or_zero(&c["speed"]),
                    number_or_zero(&c["otherSpeed"]),
                    time,
                    boolean_or_false(&c["suppressed"]),
                );
                value = json!({"otherPressVisual":other.flattened()});
            }
            "grow" => self.grow(time),
            "stage" => self.stage(time),
            "receive" => {
                if !self.released && !self.local {
                    let p = &c["packet"];
                    if number_or_zero(&p["status"]) == 1. {
                        self.press_timed();
                    } else {
                        self.main = number_or_zero(&p["main"]) as u32;
                        self.extra = number_or_zero(&p["extra"]) as u32;
                        self.stage(time);
                    }
                }
            }
            "press-visual" => self.press_visual(),
            "press-timed" => self.press_timed(),
            "vehicle" => value = json!(self.vehicle(time)),
            "effects" => {
                let time = tick(time);
                for reset in &mut self.resets {
                    if reset.latched && time.wrapping_sub(reset.start) > 100 {
                        self.frozen = false;
                        reset.latched = false;
                    }
                }
                self.resets.retain(|v| time.wrapping_sub(v.start) < 1000);
            }
            "packets" => value = json!(std::mem::take(&mut self.packets)),
            "visuals" => value = json!(std::mem::take(&mut self.visuals)),
            "scale" => value = json!(self.published_scale),
            "reset" | "dispose" => {
                let local = self.local;
                let released = self.released;
                let size_start = self.size_start;
                *self = Self::new(local);
                self.size_start = size_start;
                self.released = released || text_or_empty(&c["op"]) == "dispose";
            }
            _ => return Err(err("Unknown giant rule command")),
        }
        let compensate = std::mem::take(&mut self.compensations);
        Ok(json!({"value":value,"compensate":compensate}))
    }
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Lte {
    direction: f64,
    pending: bool,
    elapsed: f64,
    disposed: bool,
    interrupted: bool,
    lock_tick: Option<u32>,
}
impl Lte {
    pub fn from_core(&mut self, mode: &[f64]) {
        self.direction = mode[3];
        self.pending = mode[4] != 0.;
        self.elapsed = mode[5];
        self.interrupted = mode[6] != 0.;
    }
    pub fn to_core(&self, mode: &mut [f64]) {
        mode[3] = self.direction;
        mode[4] = self.pending as u8 as f64;
        mode[5] = self.elapsed;
        mode[6] = self.interrupted as u8 as f64;
    }
    fn cancel(&mut self) {
        self.direction = 0.;
        self.pending = false;
        self.elapsed = 0.;
    }
    fn begin(&mut self, direction: f64) -> bool {
        if self.disposed || self.direction != 0. {
            return false;
        }
        self.direction = direction;
        self.pending = true;
        self.elapsed = 0.;
        true
    }
    fn available(&mut self, available: bool) {
        let interrupted = std::mem::take(&mut self.interrupted);
        if !available || interrupted {
            self.cancel();
            self.lock_tick = None;
        }
    }
    pub fn command(&mut self, c: &Value) -> Result<Value, RuntimeError> {
        let mut value = Value::Null;
        match text_or_empty(&c["op"]) {
            "begin" => value = json!(self.begin(number_or_zero(&c["direction"]))),
            "cancel" => self.cancel(),
            "interrupt" => {
                self.cancel();
                self.interrupted = true;
            }
            "interrupted" => value = json!(std::mem::take(&mut self.interrupted)),
            "dispose" => {
                self.cancel();
                self.interrupted = false;
                self.disposed = true;
                self.lock_tick = None;
            }
            "availability" => self.available(boolean_or_false(&c["available"])),
            "update-input" => {
                if !self.disposed {
                    self.available(boolean_or_false(&c["available"]));
                    if self
                        .lock_tick
                        .is_some_and(|v| tick(number_or_zero(&c["time"]) - v as f64) >= 250)
                    {
                        self.lock_tick = None;
                    }
                }
            }
            "cancel-input" => {
                self.cancel();
                self.lock_tick = None;
            }
            "dispatch" => {
                let action = number_or_zero(&c["action"]);
                if text_or_empty(&c["kind"]) != "unsupported-action"
                    || ![-1., 1.].contains(&number_or_zero(&c["direction"]))
                {
                    return Ok(json!(false));
                }
                if !self.disposed {
                    self.available(boolean_or_false(&c["available"]));
                    if boolean_or_false(&c["available"]) {
                        let time = number_or_zero(&c["time"]);
                        if !time.is_finite() || time < 0. {
                            return Err(err("Invalid LTE input clock"));
                        }
                        let now = tick(time);
                        if !self.lock_tick.is_some_and(|v| now.wrapping_sub(v) < 250)
                            && self.begin(number_or_zero(&c["direction"]))
                        {
                            self.lock_tick = Some(now);
                        }
                    }
                }
                let _ = action;
                value = json!(true);
            }
            "start" => {
                let time = number_or_zero(&c["time"]);
                if !time.is_finite() || time < 0. {
                    return Err(err("Invalid LTE input clock"));
                }
                let now = tick(time);
                if !self.lock_tick.is_some_and(|v| now.wrapping_sub(v) < 250)
                    && self.begin(number_or_zero(&c["direction"]))
                {
                    self.lock_tick = Some(now);
                }
            }
            "step" => {
                let mut force = V::value(&c["force"]);
                if !self.disposed && self.direction != 0. {
                    let delta = f(number_or_zero(&c["delta"]));
                    if !(delta > 0.) || delta > f(0.002) {
                        return Err(err("LTE avoidance substep must be in (0, 2ms]"));
                    }
                    let right = V::value(&c["right"]);
                    let acceleration = number_or_zero(&c["acceleration"]);
                    let scale = number_or_zero(&c["driveScale"]);
                    if ![right.x, right.y, right.z, acceleration, scale]
                        .iter()
                        .all(|v| v.is_finite())
                    {
                        return Err(err("LTE avoidance requires finite vehicle parameters"));
                    }
                    if self.pending {
                        self.pending = false;
                    } else {
                        let envelope = f(1. - f(f(self.elapsed / f(0.6)) * f(1.2)));
                        self.elapsed = f(self.elapsed + delta);
                        if self.elapsed > f(0.6) {
                            self.cancel();
                        } else {
                            let base = f(f(f(acceleration * scale) * f(1.5)) * f(4.));
                            let scaled = f(f(envelope * base)
                                * f(if boolean_or_false(&c["drifting"]) {
                                    0.05
                                } else {
                                    1.
                                }));
                            let lateral = f(scaled * self.direction);
                            force = V {
                                x: f(force.x + f(right.x * lateral)),
                                y: f(force.y + f(right.y * lateral)),
                                z: f(force.z + f(right.z * lateral)),
                            };
                        }
                    }
                }
                value = json!(force);
            }
            _ => return Err(err("Unknown LTE command")),
        }
        Ok(value)
    }
}

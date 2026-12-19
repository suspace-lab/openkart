use super::*;
#[derive(Clone, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GaugeSpec {
    pub degree: f64,
    pub full_length_ms: u32,
    pub mask_minimum: f64,
    pub mask_maximum: f64,
    pub masks: Vec<f64>,
    pub bar: f64,
    pub gauge_visible: bool,
    pub frame_visible: bool,
}
#[derive(Clone, Debug)]
struct Gauge {
    spec: GaugeSpec,
    start: Option<u32>,
    previous: f64,
    bar: f64,
    visible: bool,
    full: bool,
    alpha: Option<u32>,
    masks: Vec<(f64, bool)>,
}
impl Gauge {
    fn new(spec: GaugeSpec) -> Self {
        Self {
            start: None,
            previous: 0.,
            bar: spec.bar,
            visible: spec.gauge_visible,
            full: spec.frame_visible,
            alpha: None,
            masks: spec.masks.iter().map(|&v| (v, true)).collect(),
            spec,
        }
    }
    fn set(&mut self, ratio: f64, draining: bool) {
        let n = self.masks.len();
        let v = ratio as f32 * self.spec.degree as f32;
        let step = self.spec.degree as f32 / n as f32;
        for (index, (value, visible)) in self.masks.iter_mut().enumerate() {
            *value = v as f64;
            let boundary = (n - index) as f32 * step;
            if draining {
                if boundary >= v && ratio != 1. && index != 0 {
                    *visible = true
                }
            } else if v >= boundary + 10. && index != 0 {
                *visible = false
            } else if self.previous > v as f64 {
                *visible = true
            }
        }
        self.previous = v as f64;
        self.bar = self.previous;
    }
    fn start(&mut self, at: u32) {
        if self.start.is_none() {
            self.set(1., false)
        }
        self.start = Some(at);
        let n = self.masks.len();
        for (index, (value, visible)) in self.masks.iter_mut().enumerate() {
            if *value > ((n - index) as f32 * self.spec.mask_maximum as f32) as f64 {
                *visible = false
            }
        }
    }
    fn drain(&mut self, now: u32) -> Result<(), String> {
        let Some(start) = self.start.as_mut() else {
            return Ok(());
        };
        if *start == 0 {
            *start = now
        }
        let t = now.wrapping_sub(*start);
        if t >= self.spec.full_length_ms {
            self.start = None;
            self.previous = 0.;
            self.full = false;
            self.bar = self.spec.mask_minimum;
            self.masks.fill((self.bar, true));
        } else {
            self.full = true;
            self.alpha = Some(
                *ALPHA
                    .get(t as usize)
                    .ok_or("XGen drain exceeds alpha table")? as u32,
            );
            self.set(
                (1. - t as f32 / self.spec.full_length_ms as f32) as f64,
                true,
            );
        }
        Ok(())
    }
    fn emit(&self, c: &mut Commands, p: &str) {
        c.set(&format!("{p}BoostGauge"), self.visible);
        let frame = format!("{p}BoostFullFrame");
        c.set(&frame, self.full);
        if let Some(a) = self.alpha {
            c.alpha.insert(frame, a);
        }
        if p == "indi" {
            c.values.insert("indiBoostBar".into(), self.bar);
            c.set("indiBoostBar", true)
        }
        for (idx, &(v, on)) in self.masks.iter().enumerate() {
            let name = format!("{p}BoostMask{}", idx + 1);
            c.set(&name, on);
            c.values.insert(name, v);
        }
    }
}
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct XSpec {
    pub individual: GaugeSpec,
    pub team: GaugeSpec,
    pub alarm_blink_time_ms: f64,
    pub visible: Flags,
}
#[derive(Clone, Debug)]
pub struct Xgen {
    individual: Gauge,
    team: Gauge,
    visible: Flags,
    interval: f64,
    road: Road,
    settled: u32,
    active: u32,
    release: u32,
    deadline: u32,
    alarm: u32,
}
impl Xgen {
    pub fn new(s: XSpec) -> Self {
        Self {
            individual: Gauge::new(s.individual),
            team: Gauge::new(s.team),
            visible: s.visible,
            interval: s.alarm_blink_time_ms,
            road: Road::default(),
            settled: 0,
            active: 0,
            release: 0,
            deadline: 0,
            alarm: 0,
        }
    }
    fn on(&self, k: &str) -> bool {
        self.visible.get(k) == Some(&true)
    }
    fn show(&mut self, k: &str, v: bool, play: Option<u32>, c: &mut Commands) {
        if let Some(old) = self.visible.get_mut(k) {
            if v && !*old {
                if let Some(t) = play {
                    c.play(k, t)
                }
            }
            *old = v;
            c.set(k, v)
        }
    }
    pub fn update(&mut self, i: &Input) -> Result<Commands, String> {
        let mut c = Commands::default();
        let now = i.frame_tick_ms;
        let play = Some(i.source_tick_ms);
        let fast = c.speed(i, false, false)? == "kmh2";
        if self.alarm == 0 {
            self.alarm = now
        }
        if fast && self.active == 0 {
            self.active = now
        }
        if self.active != 0 {
            if fast {
                self.show("xgen_bg1", false, None, &mut c);
                self.show("xgen_bg3", false, None, &mut c);
                self.show("xgen_bg2", true, play, &mut c)
            } else {
                self.show("xgen_bg2", false, None, &mut c);
                if !self.on("xgen_bg3") && !self.on("xgen_bg1") {
                    self.show("xgen_bg3", true, play, &mut c);
                    self.release = now
                }
                if now.wrapping_sub(self.release) > 434 {
                    self.show("xgen_bg3", false, None, &mut c);
                    self.show("xgen_bg1", true, None, &mut c);
                    self.release = 0;
                    self.active = 0;
                }
            }
            if i.manual
                && self.on("dualBoostManualAlarm")
                && now.wrapping_sub(self.alarm) as f64 > self.interval
            {
                let first = self.on("BoostAlarmPanel1");
                self.show("BoostAlarmPanel1", !first, None, &mut c);
                self.show("BoostAlarmPanel2", first, None, &mut c);
                self.alarm = now;
            }
        }
        if i.manual {
            self.show(
                "dualBoostManualAlarm",
                matches!(i.dual_booster_state, Some(7 | 8)),
                None,
                &mut c,
            )
        }
        for k in [
            "xgen_bg1",
            "xgen_bg2",
            "xgen_bg3",
            "dualBoostManualAlarm",
            "BoostAlarmPanel1",
            "BoostAlarmPanel2",
        ] {
            if let Some(&v) = self.visible.get(k) {
                c.set(k, v)
            }
        }
        self.show("dualBoostReady", i.dual_booster_mode == 1, play, &mut c);
        self.show("dualboostUse", i.state_code == 10, play, &mut c);
        if i.state_code == 10 {
            self.show("dualBoostReady", false, None, &mut c)
        }
        if self.road.anchor == 0 {
            self.road.anchor = now;
            self.road.layer = 0
        }
        self.road.update(i, &mut c);
        if let Some(at) = i.drain {
            if self.individual.start.is_none() {
                self.deadline = if at == 0 { now } else { at }.wrapping_add(1000)
            }
            self.individual.start(at)
        }
        if self.individual.start.is_none() {
            self.individual.set(i.main_ratio, false);
            self.deadline = now.wrapping_add(1000)
        }
        self.individual.drain(now)?;
        if i.team_settled_at_ms != self.settled {
            self.settled = i.team_settled_at_ms;
            if self.settled == 0 {
                self.team.start = None;
                self.team.previous = 0.;
                self.team.bar = self.team.spec.bar;
                self.team.visible = self.team.spec.gauge_visible;
                self.team.full = self.team.spec.frame_visible;
                self.team.alpha = None;
                for (mask, &value) in self.team.masks.iter_mut().zip(&self.team.spec.masks) {
                    *mask = (value, true)
                }
            } else {
                self.team.start = None;
                self.team.start(self.settled)
            }
        }
        if self.team.start.is_some() {
            self.team.drain(now)?
        } else if i.team_booster {
            self.team.set(i.team_ratio, false);
            self.team.visible = true;
            self.team.full = i.team_ratio >= 1.
        } else if self.team.visible || self.team.full {
            self.team.set(0., false);
            self.team.visible = self.team.spec.gauge_visible;
            self.team.full = self.team.spec.frame_visible
        }
        self.individual.emit(&mut c, "indi");
        self.team.emit(&mut c, "team");
        let a = if now >= self.deadline {
            self.deadline = 0;
            255
        } else {
            crate::gauge::gauge_pulse_alpha(now)?
        };
        for k in ["indiBoostBar", "teamBoostBar"] {
            c.alpha.insert(k.into(), a);
        }
        c.set("n2o/on", matches!(i.state_code, 3..=5 | 10));
        c.set("draft/on", i.draft_on);
        Ok(c)
    }
}

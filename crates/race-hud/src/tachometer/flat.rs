use super::*;
use crate::gauge::{update_gauge_pulse, GaugePulse};
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Collision {
    pub crash: bool,
    pub charging: bool,
    pub timer_enabled: bool,
    pub collision_anchor_ms: u32,
    pub refill_anchor_ms: u32,
    pub cooldown_ms: u32,
}
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Exceed {
    pub active: bool,
    pub usable: bool,
    pub full: bool,
    pub usable_threshold_ratio: Option<f64>,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct FlatSpec {
    pub xun: bool,
    pub visible: Flags,
    pub features: Flags,
    pub panels: Vec<String>,
    pub manual_blink: Option<f64>,
    pub exceed_blink: Option<f64>,
}
#[derive(Clone, Default, Debug)]
struct Instant {
    last: Option<u32>,
    display: f64,
    anchor: f64,
    target: f64,
    elapsed: f64,
    animating: bool,
    wall: f64,
    event: u32,
}
impl Instant {
    fn update(&mut self, i: &Input) -> f64 {
        let target = i.instant_ratio.clamp(0., 1.);
        let wall = i.wall_compensation_ratio.clamp(0., 1.);
        let event = i.wall_compensation_event_id;
        let changed = wall > self.wall || event != 0 && event != self.event;
        self.wall = wall;
        self.event = event;
        let Some(last) = self.last.replace(i.frame_tick_ms) else {
            self.display = target;
            self.anchor = target;
            self.target = target;
            return target;
        };
        let duration = i.instant_interpolation_ms.trunc().max(0.);
        let was = self.animating;
        if was && duration > 0. {
            self.elapsed =
                (self.elapsed + i.frame_tick_ms.wrapping_sub(last).min(1000) as f64).min(duration);
            let f = self.elapsed as f32 / duration as f32;
            self.display =
                (self.anchor + ((self.target - self.anchor) as f32 * f) as f64) as f32 as f64;
            if self.elapsed >= duration {
                self.display = self.target;
                self.animating = false
            }
        }
        if duration == 0. {
            self.display = target;
            self.animating = false
        } else if target < self.display {
            self.display = target;
            self.anchor = target;
            self.target = target;
            self.elapsed = 0.;
            self.animating = false
        } else if changed || was && target != self.target {
            self.anchor = self.display;
            self.target = target;
            self.elapsed = 0.;
            self.animating = true
        } else if !self.animating {
            self.display = target;
            self.anchor = target;
            self.target = target;
            self.elapsed = 0.
        }
        self.display.clamp(0., 1.)
    }
}
#[derive(Clone, Debug, Default)]
pub struct Flat {
    spec: FlatSpec,
    instant: Instant,
    charger: charger::Charger,
    pulse: GaugePulse,
    road: Road,
    main: Option<u32>,
    warn: u32,
    refill: u32,
    cool: u32,
    full: bool,
    using: bool,
    mode: u8,
    manual_at: u32,
    exceed_at: u32,
    background: u32,
}
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FlatFrame {
    #[serde(flatten)]
    pub commands: Commands,
    pub main_ratio: f64,
    pub team_ratio: f64,
    pub instant_ratio: f64,
    pub bar_alpha: u32,
    pub team_full_alpha: u8,
    pub main_full_alpha: u8,
    pub infinite_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charger_ratio: Option<f64>,
    pub charger_icon_armed: bool,
}
fn drain(t: u32, ratio: f64) -> (f64, u8) {
    if t >= 1000 {
        (ratio, 0)
    } else {
        ((1. - t as f32 / 1000.) as f64, ALPHA[t as usize])
    }
}
impl Flat {
    pub fn new(mut spec: FlatSpec) -> Self {
        if spec.features.get("boostFeatures") != Some(&true) {
            spec.features.insert("n2o".into(), false);
            spec.features.insert("itemIcon".into(), true);
            spec.features.insert("n2o_always".into(), true);
            if spec.visible.contains_key("v1gen_bg1_alt")
                && spec.visible.contains_key("v1gen_bg2_alt")
            {
                spec.features.insert("v1gen_bg1_alt".into(), true);
            }
        }
        if spec.visible.contains_key("n2o_always") {
            spec.features.insert("n2o_always".into(), false);
        }
        Self {
            spec,
            ..Self::default()
        }
    }
    fn has(&self, k: &str) -> bool {
        self.spec.visible.contains_key(k)
    }
    fn feature(&self, k: &str) -> bool {
        self.spec.features.get(k) == Some(&true)
    }
    pub(crate) fn owns_boost(&self) -> bool {
        self.feature("boostFeatures")
            && ["indiBoostGauge", "indiBoostMask1", "indiBoostBar"]
                .iter()
                .any(|key| self.has(key))
    }
    fn alarms(&mut self, i: &Input, c: &mut Commands) -> Result<(), String> {
        let now = i.frame_tick_ms;
        for (manual, key, interval) in [
            (true, "dualBoostManualAlarm", self.spec.manual_blink),
            (false, "exceedBoostAlarm", self.spec.exceed_blink),
        ] {
            let Some(interval) = interval else { continue };
            let at = if manual {
                &mut self.manual_at
            } else {
                &mut self.exceed_at
            };
            if *at == 0 {
                *at = now
            }
            let fast = i.display_speed >= i.auto_charge_low_speed;
            if fast && self.background == 0 {
                self.background = now
            }
            let blink = !manual || self.background != 0 && i.manual;
            if !fast {
                self.background = 0
            }
            let first = format!("{key}/BoostAlarmPanel1");
            let second = format!("{key}/BoostAlarmPanel2");
            let on = |k: &str| self.spec.visible.get(k) == Some(&true);
            let (mut active, mut a, mut b) = (on(key), on(&first), on(&second));
            if blink && active && now.wrapping_sub(*at) as f64 > interval {
                b = a;
                a = !a;
                *at = now
            }
            if manual {
                if i.manual {
                    active = matches!(i.dual_booster_state.ok_or("Missing dual state")?, 7 | 8)
                }
            } else {
                let mode = if i.exceed.active {
                    2
                } else {
                    u8::from(i.exceed.usable)
                };
                active = active && self.mode == mode || i.exceed.full;
                self.mode = mode
            }
            c.set(key, active);
            c.set(&first, a);
            c.set(&second, b);
        }
        Ok(())
    }
    fn collision(&mut self, i: &Input, c: &mut Commands) {
        let s = &i.collision;
        let now = i.frame_tick_ms;
        if s.charging && now >= self.warn {
            self.warn = s.collision_anchor_ms.wrapping_add(500)
        }
        if s.timer_enabled {
            if now >= self.refill {
                self.refill = s.refill_anchor_ms.wrapping_add(500)
            }
            if now >= self.cool {
                self.cool = s.refill_anchor_ms.wrapping_add(s.cooldown_ms)
            }
        }
        let (warn, refill, cool) = (now < self.warn, now < self.refill, now < self.cool);
        // Xun's static backgrounds are hidden in the template. Its Play1S
        // panels show collision feedback for the warning and cooldown windows.
        if !self.spec.xun {
            c.set("crashBg", s.crash);
            c.set("warnBg", cool);
        }
        for (key, on) in [
            ("playWarnBg", warn),
            ("playCrashBg", cool),
            ("playCrashBg_Inside", cool),
        ] {
            c.set(key, on);
            if on
                && self.spec.panels.iter().any(|p| p == key)
                && self.spec.visible.get(key) == Some(&false)
            {
                c.play(key, i.source_tick_ms)
            }
        }
        c.set("temp_bg1", !refill && !cool && !s.crash);
        c.set("chargeable", !refill && !cool && s.crash);
        c.set("charging", refill);
        c.set("resetting", !refill && cool);
        if refill || cool || s.crash {
            c.set("incGauge", false);
            c.set("incGauge/on", false)
        }
    }
    fn exceed(&mut self, i: &Input, c: &mut Commands, instant: f64) {
        let e = &i.exceed;
        let usable = e
            .usable_threshold_ratio
            .map_or(e.usable, |v| instant >= v.clamp(0., 1.));
        let full = if self.full {
            (!e.active || e.full) && e.usable
        } else {
            instant >= 1.
        };
        for (k, v) in [
            ("idling", !usable),
            ("usable", usable),
            ("instAccelGauge", !e.active && !usable),
            ("instAccelGaugeUsable", !e.active && usable),
            ("instAccelGaugeOn", e.active),
            ("playFull", full),
        ] {
            c.set(k, v)
        }
        if !self.spec.xun {
            c.set("playUsing", e.active)
        }
        for (key, on) in [
            ("playFull", full && !self.full),
            ("playUsing", !self.spec.xun && e.active && !self.using),
        ] {
            if on && self.spec.panels.iter().any(|p| p == key) {
                c.play(key, i.source_tick_ms)
            }
        }
        self.full = full;
        self.using = e.active;
    }
    pub fn update(&mut self, i: &Input) -> Result<FlatFrame, String> {
        let mut c = Commands::default();
        let now = i.frame_tick_ms;
        let xun = self.spec.xun;
        self.alarms(i, &mut c)?;
        c.visibility.extend(self.spec.features.clone());
        let layer = c.speed(i, xun, false)?;
        for k in [
            "bg_engineIcon1",
            "bg_engineIcon2",
            "xungen_bg1",
            "xungen_bg2",
            "v1gen_bg1",
            "v1gen_bg2",
        ] {
            if self.has(k) {
                c.set(
                    k,
                    k.ends_with('1') == (i.display_speed < i.auto_charge_low_speed),
                )
            }
        }
        c.set("n2o", self.spec.features.get("n2o") != Some(&false));
        if self.has("draft") {
            c.set("draft/on", i.draft_on)
        }
        c.set("n2o/on", matches!(i.state_code, 3..=5 | 10));
        if self.has("incGauge") {
            c.set(
                "incGauge/on",
                layer != "kmh"
                    && (i.state_code != 3 || i.collision.crash)
                    && i.display_speed <= 200.,
            )
        }
        if ["blinkRoad1", "blinkRoad2", "blinkRoad3"]
            .iter()
            .all(|k| self.has(k))
        {
            self.road.update(i, &mut c)
        }
        if self.feature("collisionFeatures") {
            self.collision(i, &mut c)
        }
        if i.booster_unlimited {
            if self.has("infinite") {
                c.set("infinite", true)
            }
            for k in ["incGauge", "incGauge/on", "chargeable"] {
                c.set(k, false)
            }
        }
        let instant_ratio = self.instant.update(i);
        if self.feature("exceedFeatures") {
            self.exceed(i, &mut c, instant_ratio)
        }
        let (charger_ratio, charger_icon_armed) = if xun {
            let (ratio, armed) = self.charger.update(i, &self.spec.visible, &mut c);
            (Some(ratio), armed)
        } else {
            (None, false)
        };
        let (pulse, bar_alpha) = update_gauge_pulse(
            self.pulse,
            now,
            i.main_ratio,
            i.instant_ratio,
            if xun { "XunGenTacho" } else { "V1GenTacho" },
        )?;
        self.pulse = pulse;
        for k in ["teamBoost", "boostGauegeBg_Team", "teamBoostGauge"] {
            if self.has(k) {
                c.set(k, i.team_booster)
            }
        }
        if xun && self.has("boostGauegeBg_Indi") {
            c.set(
                "boostGauegeBg_Indi",
                self.feature("boostFeatures") && !i.team_booster,
            )
        }
        let team = if i.team_settled_at_ms == 0 {
            1000
        } else {
            now.wrapping_sub(i.team_settled_at_ms)
        };
        if self.has("teamBoostFullFrame") {
            c.set("teamBoostFullFrame", i.team_booster && team < 1000)
        }
        if let Some(t) = i.drain {
            self.main = Some(t)
        }
        if self.has("indiBoostFullFrame") {
            if self.main == Some(0) {
                self.main = Some(now)
            }
            if self.main.is_some_and(|t| now.wrapping_sub(t) >= 1000) {
                self.main = None
            }
            c.set("indiBoostFullFrame", self.main.is_some())
        }
        let elapsed = self.main.map_or(1000, |t| now.wrapping_sub(t));
        let (mut main_ratio, main_full_alpha) = drain(elapsed, i.main_ratio);
        if self.main.is_some() && elapsed >= 1000 {
            main_ratio = 0.
        }
        let (team_ratio, team_full_alpha) = drain(team, i.team_ratio);
        self.spec.visible.extend(c.visibility.clone());
        for (key, alpha) in [
            ("indiBoostBar", bar_alpha),
            ("instAccelBar", bar_alpha),
            ("indiBoostFullFrame", main_full_alpha as u32),
            ("teamBoostFullFrame", team_full_alpha as u32),
        ] {
            c.alpha.insert(key.into(), alpha);
        }
        for (key, ratio) in [
            ("indiBoostGauge", main_ratio),
            ("teamBoostGauge", team_ratio),
            ("instAccelGauge", instant_ratio),
            ("instAccelGaugeUsable", instant_ratio),
            ("instAccelGaugeOn", instant_ratio),
        ] {
            c.fills.insert(key.into(), ratio);
        }
        for (key, ratio) in [
            ("indiBoostBar", main_ratio),
            ("teamBoostBar", team_ratio),
            ("instAccelBar", instant_ratio),
        ] {
            c.markers.insert(key.into(), ratio);
        }
        if let Some(ratio) = charger_ratio {
            c.fills.insert("instChargerGauge".into(), ratio);
        }
        Ok(FlatFrame {
            charger_ratio,
            charger_icon_armed,
            commands: c,
            main_ratio,
            team_ratio,
            instant_ratio,
            bar_alpha,
            team_full_alpha,
            main_full_alpha,
            infinite_mode: i.booster_unlimited,
        })
    }
}

/// Keep the original single-precision rounding after every operation.
pub fn scaled_ratio(ratio: f64, v1: bool) -> f32 {
    if v1 {
        ratio as f32 * 0.99_f32
    } else {
        ratio as f32
    }
}
pub fn clip(ratio: f64, v1: bool, reverse: bool, edges: [f64; 6]) -> [f64; 3] {
    let t = scaled_ratio(ratio, v1);
    std::array::from_fn(|n| {
        let a = edges[2 * n] as f32;
        let b = edges[2 * n + 1] as f32;
        let d = (b - a) * t;
        if reverse {
            (b - d) as f64
        } else {
            (a + d) as f64
        }
    })
}
pub fn marker(ratio: f64, v1: bool, edges: [f64; 8]) -> [f64; 4] {
    let [a, b, left, right, x, y, size, relative] = edges.map(|v| v as f32);
    let half = (right - left) * 0.5;
    let target = a + (b - a) * scaled_ratio(ratio, v1) - half;
    let start = target
        .max(a - half + relative)
        .min((b - a) * 0.99 + a - half + size);
    let offset = start - left;
    [start, right + offset, x + offset, y + offset].map(f64::from)
}

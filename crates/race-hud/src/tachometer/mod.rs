//! Named dashboard patches. Hosts own authored node identities and textures.
mod alpha;
mod charger;
pub use charger::ChargeInput;
mod flat;
mod xgen;
use alpha::ALPHA;
pub use flat::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub use xgen::*;
type Flags = BTreeMap<String, bool>;

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BoosterHudEvent {
    pub sequence: u32,
    pub at_ms: u32,
    pub duration_ms: Option<u32>,
}

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Input {
    #[serde(alias = "tickMs")]
    pub frame_tick_ms: u32,
    pub source_tick_ms: u32,
    pub wall_clock_ms: u32,
    pub charger: ChargeInput,
    pub display_speed: f64,
    pub auto_charge_low_speed: f64,
    pub draft_on: bool,
    pub inc_gauge: bool,
    pub state_code: u32,
    pub animation_state: u32,
    pub normal_booster: Option<(u32, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub booster_hud_event: Option<BoosterHudEvent>,
    pub dual_booster_state: Option<u32>,
    pub dual_booster_mode: u32,
    pub main_ratio: f64,
    pub team_ratio: f64,
    pub team_booster: bool,
    pub team_settled_at_ms: u32,
    pub drain: Option<u32>,
    pub manual: bool,
    pub instant_ratio: f64,
    pub wall_compensation_ratio: f64,
    pub wall_compensation_event_id: u32,
    pub instant_interpolation_ms: f64,
    pub booster_unlimited: bool,
    pub collision: Collision,
    pub exceed: Exceed,
}
#[derive(Default, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Commands {
    pub visibility: Flags,
    pub text: BTreeMap<String, String>,
    pub values: BTreeMap<String, f64>,
    pub alpha: BTreeMap<String, u32>,
    pub fills: BTreeMap<String, f64>,
    pub markers: BTreeMap<String, f64>,
    pub play: Vec<Play>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Play {
    pub name: String,
    pub duration_ms: u32,
    pub source_tick_ms: u32,
}
impl Commands {
    fn set(&mut self, key: &str, v: bool) {
        self.visibility.insert(key.into(), v);
    }
    fn play(&mut self, key: &str, time: u32) {
        self.play.push(Play {
            name: key.into(),
            duration_ms: 0,
            source_tick_ms: time,
        });
    }
    fn speed(&mut self, i: &Input, xun: bool, pad: bool) -> Result<&'static str, String> {
        if !i.display_speed.is_finite()
            || i.display_speed < 0.
            || !i.auto_charge_low_speed.is_finite()
            || i.auto_charge_low_speed < 0.
        {
            return Err("Invalid displaySpeed/autoChargeLowSpeed".into());
        }
        let layer = if xun && i.display_speed >= 300. {
            "kmh3"
        } else if i.display_speed >= i.auto_charge_low_speed {
            "kmh2"
        } else {
            "kmh"
        };
        self.set("kmh", layer == "kmh");
        self.set("kmh2", layer == "kmh2");
        if xun {
            self.set("kmh3", layer == "kmh3")
        }
        self.text.insert(
            layer.into(),
            if pad {
                crate::format_speed_text(i.display_speed)
            } else {
                (i.display_speed as i64).to_string()
            },
        );
        Ok(layer)
    }
}
pub fn classic(speed: f64, w: f64, h: f64) -> Result<(String, [f64; 4]), String> {
    if !speed.is_finite() || w <= 0. || h <= 0. || !(w + h).is_finite() {
        return Err("Invalid classic speed or viewport".into());
    }
    let s = (w / 800.).min(h / 600.);
    Ok((
        crate::format_speed_text(speed),
        [speed as f32 as f64, s, w - 800. * s, h - 600. * s],
    ))
}
#[derive(Clone, Default, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Nine {
    pub anchor_ms: u32,
    pub side_effect_visible: bool,
}
impl Nine {
    pub fn update(&mut self, i: &Input) -> Result<Commands, String> {
        let mut c = Commands::default();
        let fast = c.speed(i, false, true)? == "kmh2";
        let now = i.frame_tick_ms;
        c.set("draftOn", i.draft_on);
        c.set("incGaugeOn", i.inc_gauge);
        if !fast {
            *self = Self::default();
            for k in [
                "bg2",
                "transformerFace",
                "sideBar",
                "sideEffect",
                "side1",
                "side2",
                "side3",
                "side4",
                "side5",
            ] {
                c.set(k, false)
            }
        } else {
            if self.anchor_ms == 0 {
                self.anchor_ms = now
            }
            if self.anchor_ms != 0 {
                let step = (1..5)
                    .find(|n| now < self.anchor_ms.wrapping_add(n * 100))
                    .unwrap_or(5);
                for n in 1..=5 {
                    c.set(&format!("side{n}"), n == step)
                }
                for k in ["bg2", "transformerFace", "sideEffect"] {
                    c.set(k, step == 5);
                }
                if step == 5 {
                    if !self.side_effect_visible {
                        c.play("sideEffect", 0)
                    }
                    self.side_effect_visible = true;
                }
            }
        }
        Ok(c)
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Tacho1 {
    pub mode: u8,
    pub value: f64,
    pub rect: [u8; 4],
    pub boost_on: bool,
    pub duration_ms: u32,
    pub entered_at_ms: u32,
    pub pulse_at_ms: u32,
}
const EMPTY: [u8; 4] = [2, 0, 4, 2];
impl Default for Tacho1 {
    fn default() -> Self {
        Self {
            mode: 0,
            value: 0.,
            rect: EMPTY,
            boost_on: false,
            duration_ms: 0,
            entered_at_ms: 0,
            pulse_at_ms: 0,
        }
    }
}
impl Tacho1 {
    fn approach(&mut self, target: f64) {
        let v = (self.value + ((target - self.value) as f32 * 0.25) as f64) as f32;
        self.value = if target == 0. && v < 10. {
            0.
        } else if target > 0. && v >= 280. {
            300.
        } else {
            v as f64
        };
        self.rect = if self.value >= 300. {
            [0, 1, 2, 3]
        } else if v > 180. {
            [0, 3, 2, 5]
        } else if v > 90. {
            [0, 0, 2, 2]
        } else {
            EMPTY
        };
    }
    pub fn reset(&mut self, now: u32) {
        self.idle(now);
        self.duration_ms = 0;
    }
    fn idle(&mut self, now: u32) {
        self.mode = 0;
        self.boost_on = false;
        self.entered_at_ms = now;
        if self.value < 10. {
            self.value = 0.;
            self.rect = EMPTY
        }
    }
    pub fn update(&mut self, frame: u32, source: u32, code: u32, duration: Option<u32>) {
        if let Some(d) = duration {
            self.mode = 1;
            self.boost_on = false;
            self.value = 300.;
            self.duration_ms = d;
            self.entered_at_ms = source;
            self.pulse_at_ms = source;
        }
        match self.mode {
            1 => {
                if frame.wrapping_sub(self.pulse_at_ms) > 60 {
                    self.boost_on = !self.boost_on;
                    self.pulse_at_ms = frame
                }
                self.approach(0.);
                if code == 2 {
                    self.mode = 2;
                    self.boost_on = true;
                    self.entered_at_ms = source;
                }
            }
            2 => {
                if frame.wrapping_sub(self.entered_at_ms) > self.duration_ms {
                    self.idle(frame)
                }
            }
            _ => {
                if self.value < 300. {
                    self.approach(300.)
                }
            }
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize, Debug)]
struct Road {
    anchor: u32,
    layer: u8,
}
impl Road {
    fn update(&mut self, i: &Input, c: &mut Commands) {
        let v = i.display_speed as f32;
        let interval = if v < 1. {
            self.layer = 1;
            0
        } else if v == 1. || v == 250. {
            0
        } else if v < 100. {
            1000
        } else if v < 150. {
            700
        } else if v < 200. {
            500
        } else if v < 250. {
            300
        } else {
            200
        };
        if interval != 0 && self.anchor.wrapping_add(interval) < i.frame_tick_ms {
            self.anchor = i.frame_tick_ms;
            if self.layer != 0 {
                self.layer = self.layer % 3 + 1
            }
        }
        if self.layer != 0 {
            for n in 1..=3 {
                c.set(&format!("blinkRoad{n}"), n == self.layer)
            }
        }
    }
}

// Suffixes of the two localized template variants in external packs.
const MQ_FACE_A: &str = "\u{b514}\u{c149}\u{d2f0}\u{cf58}";
const MQ_FACE_B: &str = "\u{c624}\u{d1a0}\u{bd07}";

/// Resolve the authored vehicle dashboard. Unthemed MQ uses the stage default.
pub fn template(kind: &str, folder: &str, grade: u16) -> Option<String> {
    let kind = if kind.is_empty() || folder == "ht" {
        match grade {
            7 => "XGenTacho",
            8 => "V1GenTacho",
            9 => "XunGenTacho",
            _ => kind,
        }
    } else {
        kind
    };
    if matches!(kind, "" | "MqTacho") && matches!(folder, MQ_FACE_A | MQ_FACE_B) {
        return Some(format!("stage_/speedIndiGame/tachometer{folder}.bml"));
    }
    let dir = match (kind, folder) {
        ("NineTacho", name) if name.is_empty() || matches!(name.strip_prefix("nine"), Some(MQ_FACE_A | MQ_FACE_B)) => "nine",
        ("XGenTacho", "") => "dual",
        ("V1GenTacho", "") => "v1",
        ("XunGenTacho", "") => "xun",
        ("NineTacho" | "XGenTacho" | "V1GenTacho" | "XunGenTacho" | "Tacho1", name) => name,
        _ => return None,
    };
    Some(format!("gui_/tachometer/{dir}/tacho.bml"))
}

pub fn nine_face_textures(folder: &str) -> Option<[&'static str; 2]> {
    match folder.strip_prefix("nine") {
        Some(MQ_FACE_A) => Some(["decepticonFace_1", "decepticonFace_2"]),
        Some(MQ_FACE_B | "_lodi") => Some(["autobotFace_1", "autobotFace_2"]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nine_thresholds_rearm_and_edge_play() {
        let mut n = Nine::default();
        let mut i = Input {
            display_speed: 99.9,
            auto_charge_low_speed: 99.,
            ..Input::default()
        };
        for (tick, step, events) in [
            (1, 1, 0),
            (100, 1, 0),
            (101, 2, 0),
            (400, 4, 0),
            (401, 5, 1),
            (402, 5, 0),
        ] {
            i.frame_tick_ms = tick;
            let c = n.update(&i).unwrap();
            assert!(c.visibility[&format!("side{step}")]);
            assert_eq!(c.text["kmh2"], "099");
            assert_eq!(c.play.len(), events);
        }
        i.display_speed = 98.;
        let c = n.update(&i).unwrap();
        assert!(!c.visibility["sideEffect"]);
        assert_eq!(n.anchor_ms, 0);
    }
    #[test]
    fn bike_wraps_and_expires_strictly_after_duration() {
        let mut t = Tacho1::default();
        t.update(u32::MAX, u32::MAX, 0, Some(80));
        assert_eq!(t.value, 225.);
        t.update(60, 60, 2, None);
        assert!(t.boost_on);
        assert_eq!(t.value, 168.75);
        t.update(140, 140, 0, None);
        assert_eq!(t.mode, 2);
        t.update(141, 141, 0, None);
        assert_eq!(t.mode, 0);
        assert_eq!(
            classic(12.8, 1600., 900.).unwrap(),
            ("012".into(), [12.8f32 as f64, 1.5, 400., 0.])
        );
    }
    #[test]
    fn flat_uses_independent_speed_threshold_and_interpolated_wall_charge() {
        let mut f = Flat::new(FlatSpec {
            xun: true,
            visible: Flags::from([
                ("bg_engineIcon1".into(), true),
                ("indiBoostFullFrame".into(), false),
            ]),
            ..Default::default()
        });
        let mut i = Input {
            display_speed: 300.,
            auto_charge_low_speed: 320.,
            frame_tick_ms: 1,
            instant_interpolation_ms: 100.,
            drain: Some(1),
            ..Default::default()
        };
        let c = f.update(&i).unwrap();
        assert!(c.commands.visibility["bg_engineIcon1"]);
        assert_eq!(c.commands.text["kmh3"], "300");
        i.drain = None;
        i.instant_ratio = 1.;
        i.wall_compensation_event_id = 1;
        i.frame_tick_ms = 2;
        assert_eq!(f.update(&i).unwrap().instant_ratio, 0.);
        i.frame_tick_ms = 52;
        assert_eq!(f.update(&i).unwrap().instant_ratio, 0.5);
        i.frame_tick_ms = 1001;
        assert!(!f.update(&i).unwrap().commands.visibility["indiBoostFullFrame"]);
        assert_eq!(
            clip(0.5, false, true, [0., 10., 1., 5., 0., 1.]),
            [5., 3., 0.5]
        );
    }
    #[test]
    fn xun_collision_plays_until_deadline_without_enabling_static_backgrounds() {
        let panels = ["playWarnBg", "playCrashBg", "playCrashBg_Inside"];
        let mut dash = Flat::new(FlatSpec {
            xun: true,
            visible: panels
                .into_iter()
                .chain(["crashBg", "warnBg"])
                .map(|name| (name.into(), false))
                .collect(),
            features: Flags::from([("collisionFeatures".into(), true)]),
            panels: panels.into_iter().map(str::to_owned).collect(),
            ..Default::default()
        });
        let mut input = Input {
            display_speed: 210.,
            collision: Collision {
                crash: true,
                collision_anchor_ms: 200,
                refill_anchor_ms: 700,
                cooldown_ms: 1500,
                ..Default::default()
            },
            ..Default::default()
        };
        for (tick, charging, timer, warning, cooldown, plays) in [
            (100, false, false, false, false, 0),
            (200, true, false, true, false, 1),
            (699, true, false, true, false, 0),
            (700, false, true, false, true, 2),
            (2199, false, true, false, true, 0),
            (2200, false, true, false, false, 0),
        ] {
            input.frame_tick_ms = tick;
            input.collision.charging = charging;
            input.collision.timer_enabled = timer;
            let frame = dash.update(&input).unwrap().commands;
            assert!(!frame.visibility.contains_key("crashBg"));
            assert!(!frame.visibility.contains_key("warnBg"));
            assert_eq!(frame.visibility["playWarnBg"], warning, "{tick}");
            assert_eq!(frame.visibility["playCrashBg"], cooldown, "{tick}");
            assert_eq!(frame.visibility["playCrashBg_Inside"], cooldown, "{tick}");
            assert_eq!(frame.play.len(), plays, "{tick}");
        }
    }
    #[test]
    fn v1_collision_fallback_and_ex_full_follow_vehicle_state() {
        for dynamic in [false, true] {
            let mut dash = Flat::new(FlatSpec {
                visible: ["crashBg", "warnBg", "playCrashBg", "playWarnBg", "playFull"]
                    .into_iter()
                    .map(|k| (k.into(), false))
                    .collect(),
                panels: if dynamic {
                    vec!["playCrashBg".into(), "playWarnBg".into(), "playFull".into()]
                } else {
                    vec![]
                },
                features: Flags::from([
                    ("collisionFeatures".into(), true),
                    ("exceedFeatures".into(), true),
                ]),
                ..Default::default()
            });
            let mut i = Input::default();
            i.frame_tick_ms = 1000;
            i.collision.crash = true;
            let c = dash.update(&i).unwrap().commands;
            assert!(!c.visibility.get("crashBg").copied().unwrap_or(false));
            i.frame_tick_ms = 1010;
            i.collision.charging = true;
            i.collision.collision_anchor_ms = 1010;
            i.exceed.usable = true;
            i.exceed.full = true;
            i.instant_ratio = 1.;
            i.instant_interpolation_ms = 500.;
            i.wall_compensation_event_id = 1;
            let frame = dash.update(&i).unwrap();
            assert_eq!(frame.instant_ratio, 0.);
            let c = frame.commands;
            assert_eq!(
                c.visibility.get("warnBg").copied(),
                (!dynamic).then_some(true)
            );
            assert!(c.visibility["usable"] && c.visibility["playFull"]);
            i.frame_tick_ms = 1510;
            i.collision.charging = false;
            i.exceed.full = false;
            i.instant_ratio = 0.8;
            let c = dash.update(&i).unwrap().commands;
            assert!(c.visibility["usable"] && !c.visibility["playFull"]);
        }
    }
    #[test]
    fn xun_time_attack_collision_and_ex_use_the_event_tick() {
        let names = [
            "playWarnBg",
            "playCrashBg",
            "playCrashBg_Inside",
            "playFull",
        ];
        let mut dash = Flat::new(FlatSpec {
            xun: true,
            visible: names
                .into_iter()
                .chain(["incGauge", "infinite"])
                .map(|key| (key.to_owned(), key == "incGauge"))
                .collect(),
            panels: names.into_iter().map(str::to_owned).collect(),
            features: Flags::from([
                ("collisionFeatures".into(), true),
                ("exceedFeatures".into(), true),
            ]),
            ..Default::default()
        });
        let mut i = Input {
            auto_charge_low_speed: 110.,
            collision: Collision {
                collision_anchor_ms: 10000,
                refill_anchor_ms: 10500,
                cooldown_ms: 3000,
                ..Default::default()
            },
            ..Default::default()
        };
        for (tick, speed, charge, refill, expected) in [
            (9999, 230., false, false, &names[0..0]),
            (10000, 230., true, false, &names[..1]),
            (10499, 150., true, false, &names[0..0]),
            (10500, 150., false, true, &names[1..3]),
            (11000, 150., false, false, &names[0..0]),
            (13500, 150., false, false, &names[3..]),
        ] {
            i.frame_tick_ms = tick;
            i.wall_clock_ms = tick;
            i.source_tick_ms = 0;
            i.display_speed = speed;
            i.inc_gauge = tick == 13500;
            i.collision.crash = speed >= 200.;
            i.collision.charging = charge;
            i.collision.timer_enabled = refill;
            if tick == 13500 {
                i.instant_ratio = 1.;
                i.exceed.usable = true;
                i.exceed.full = true;
            }
            let c = dash.update(&i).unwrap().commands;
            assert_eq!(
                c.play.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
                expected
            );
            assert!(c.play.iter().all(|p| p.source_tick_ms == 0));
            assert_eq!(c.visibility["incGauge"], tick == 10499 || tick == 13500);
            assert_eq!(c.visibility["incGauge/on"], i.inc_gauge);
            assert_eq!(c.visibility["playCrashBg"], (10500..13500).contains(&tick));
        }
        for unlimited in [true, false] {
            i.booster_unlimited = unlimited;
            i.frame_tick_ms += 1;
            let c = dash.update(&i).unwrap().commands;
            assert_eq!(c.visibility["infinite"], unlimited);
            assert_eq!(c.visibility["incGauge"], !unlimited);
            assert!(c.play.is_empty());
        }
    }
    #[test]
    fn xun_same_tick_redraw_does_not_advance_charger() {
        let mut dash = Flat::new(FlatSpec {
            xun: true,
            ..Default::default()
        });
        let mut i = Input::default();
        i.charger.capacity = 4;
        dash.update(&i).unwrap();
        i.frame_tick_ms = 100;
        i.charger.count = 1;
        let first = dash.update(&i).unwrap().charger_ratio.unwrap();
        for _ in 0..12 {
            assert_eq!(dash.update(&i).unwrap().charger_ratio, Some(first));
        }
        i.frame_tick_ms += 1;
        assert!(dash.update(&i).unwrap().charger_ratio.unwrap() > first);
    }
    #[test]
    fn xun_charger_background_follows_ability_and_replays_on_activation() {
        let mut dash = Flat::new(FlatSpec {
            xun: true,
            visible: Flags::from([("charger_bg".into(), false)]),
            panels: vec!["charger_bg".into()],
            ..Default::default()
        });
        let mut input = Input {
            charger: ChargeInput {
                capacity: 4,
                duration_ms: 3000,
                ..Default::default()
            },
            ..Default::default()
        };
        // The fourth use resets the counter. A sparse sample can also miss
        // the intervening counter changes before the next activation.
        for (tick, count, active, plays) in [
            (100, 0, false, 0),
            (150, 3, false, 0),
            (200, 0, true, 1),
            (3200, 0, true, 0),
            (3202, 0, false, 0),
            (3300, 0, false, 0),
            (3400, 0, true, 1),
        ] {
            input.frame_tick_ms = tick;
            input.wall_clock_ms = tick;
            input.charger.count = count;
            input.charger.active = active;
            let frame = dash.update(&input).unwrap();
            assert_eq!(frame.commands.visibility["charger_bg"], active, "{tick}");
            assert_eq!(frame.commands.play.len(), plays, "{tick}");
            if let Some(play) = frame.commands.play.first() {
                assert_eq!(play.name, "charger_bg");
                assert_eq!(play.duration_ms, input.charger.duration_ms);
            }
        }
    }
    #[test]
    fn xun_charger_uses_effective_duration_and_clamps_remaining_fill() {
        let mut dash = Flat::new(FlatSpec {
            xun: true,
            ..Default::default()
        });
        let mut input = Input {
            frame_tick_ms: 1000,
            charger: ChargeInput {
                active: true,
                duration_ms: 4500,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(dash.update(&input).unwrap().charger_ratio, Some(1.));
        input.frame_tick_ms = 4000;
        let ratio = dash.update(&input).unwrap().charger_ratio.unwrap();
        assert!((ratio - 1. / 3.).abs() < 1e-6);
        input.frame_tick_ms = 5501;
        assert_eq!(dash.update(&input).unwrap().charger_ratio, Some(0.));
    }

    #[test]
    fn xun_charger_initial_icons_are_mutually_exclusive_and_activation_clears_interpolation() {
        for (count, armed) in [(1, false), (3, true)] {
            let mut dash = Flat::new(FlatSpec {
                xun: true,
                visible: Flags::from([("charger".into(), true), ("charger2".into(), true)]),
                ..Default::default()
            });
            let mut input = Input {
                charger: ChargeInput {
                    count,
                    capacity: 4,
                    duration_ms: 4500,
                    active: false,
                },
                ..Default::default()
            };
            let first = dash.update(&input).unwrap();
            assert_eq!(first.commands.visibility["charger"], !armed);
            assert_eq!(first.commands.visibility["charger2"], armed);
            input.frame_tick_ms = 100;
            input.charger.count += 1;
            dash.update(&input).unwrap();

            input.frame_tick_ms = 200;
            input.charger.active = true;
            input.charger.count = 0;
            dash.update(&input).unwrap();
            input.frame_tick_ms = 300;
            input.charger.active = false;
            dash.update(&input).unwrap();
            input.frame_tick_ms = 400;
            input.charger.count = 1;
            let ratio = dash.update(&input).unwrap().charger_ratio.unwrap();
            assert!((ratio - 0.025).abs() < 1e-6);
        }
    }

    #[test]
    fn xgen_release_mask_drain_and_settlement() {
        let gauge = |length| GaugeSpec {
            degree: 360.,
            full_length_ms: length,
            mask_minimum: 0.,
            mask_maximum: 120.,
            masks: vec![0.; 3],
            bar: 0.,
            gauge_visible: true,
            frame_visible: false,
        };
        let mut x = Xgen::new(XSpec {
            individual: gauge(500),
            team: gauge(1000),
            alarm_blink_time_ms: 100.,
            visible: Flags::from([
                ("xgen_bg1".into(), true),
                ("xgen_bg2".into(), false),
                ("xgen_bg3".into(), false),
                ("dualBoostReady".into(), false),
                ("dualboostUse".into(), false),
            ]),
        });
        let mut i = Input {
            frame_tick_ms: 100,
            display_speed: 100.,
            auto_charge_low_speed: 100.,
            drain: Some(100),
            team_settled_at_ms: 100,
            ..Default::default()
        };
        let c = x.update(&i).unwrap();
        assert!(!c.visibility["indiBoostMask2"]);
        assert!(c.visibility["blinkRoad1"]);
        assert_eq!(c.play[0].name, "xgen_bg2");
        i.dual_booster_mode = 1;
        i.dual_booster_state = Some(0);
        i.drain = None;
        i.display_speed = 0.;
        i.frame_tick_ms = 350;
        let c = x.update(&i).unwrap();
        assert_eq!(c.values["indiBoostBar"], 180.);
        assert_eq!(c.values["teamBoostMask1"], 270.);
        assert_eq!(c.values["teamBoostBar"], 270.);
        assert!(c.visibility["teamBoostBar"]);
        assert!(c.visibility["indiBoostMask2"]);
        assert!(!c.visibility["dualBoostReady"]);
        i.dual_booster_mode = 0;
        i.dual_booster_state = Some(6);
        i.frame_tick_ms = 784;
        let c = x.update(&i).unwrap();
        assert!(c.visibility["xgen_bg3"]);
        assert!(c.visibility["dualBoostReady"]);
        assert_eq!(c.play[0].name, "dualBoostReady");
        i.frame_tick_ms = 785;
        i.state_code = 10;
        let c = x.update(&i).unwrap();
        assert!(c.visibility["xgen_bg1"]);
        assert!(!c.visibility["dualBoostReady"]);
        assert!(c.visibility["dualboostUse"]);
        assert_eq!(c.play[0].name, "dualboostUse");

        i.frame_tick_ms = 1200;
        i.display_speed = 180.;
        assert!(x.update(&i).unwrap().visibility["blinkRoad2"]);
    }
}

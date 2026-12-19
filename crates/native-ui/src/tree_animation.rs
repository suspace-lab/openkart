//! Batched native window/tab/icon clocks. Pointer changes arrive as one ordered
//! event batch, and each control samples its animation within that batch.
use crate::tree::{at, yes, Node, Result};
use crate::tree_source::source_field::{SourceFieldValue, SourceFieldWriter};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct CurveKey {
    time: f64,
    value: f64,
}

impl CurveKey {
    fn read(wire: &Value) -> Self {
        Self {
            time: at(wire, "time"),
            value: at(wire, "value"),
        }
    }
}

impl SourceFieldValue for CurveKey {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(2);
        out.field("time", &self.time);
        out.field("value", &self.value);
    }
}

#[derive(Clone, Debug)]
struct Phase<const N: usize> {
    duration: f64,
    keys: [Vec<CurveKey>; N],
}

impl<const N: usize> Phase<N> {
    fn read(wire: &Value) -> Result<Self> {
        let duration = at(wire, "duration");
        if !duration.is_finite()
            || duration < 0.
            || duration > u32::MAX as f64
            || duration.fract() != 0.
        {
            return Err("Invalid UI animation duration".into());
        }
        let keys = wire["keys"]
            .as_array()
            .ok_or("Invalid UI animation channels")?;
        if keys.len() != N {
            return Err("Invalid UI animation channel count".into());
        }
        let mut channels = std::array::from_fn(|_| Vec::new());
        for (output, input) in channels.iter_mut().zip(keys) {
            let keys = input.as_array().ok_or("Invalid UI animation keys")?;
            if keys.is_empty() || at(&keys[0], "time") != 0. {
                return Err("Invalid UI animation start".into());
            }
            let mut previous = -1.;
            for wire in keys {
                let key = CurveKey::read(wire);
                if !key.time.is_finite()
                    || !key.value.is_finite()
                    || key.time <= previous
                    || key.time.fract() != 0.
                    || key.time > duration
                {
                    return Err("Invalid UI animation key".into());
                }
                previous = key.time;
                output.push(key);
            }
        }
        Ok(Self {
            duration,
            keys: channels,
        })
    }
}

fn phases<const N: usize>(wire: &Value) -> Result<BTreeMap<String, Phase<N>>> {
    wire.as_object()
        .ok_or("Invalid UI animation definition")?
        .iter()
        .map(|(name, wire)| Ok((name.clone(), Phase::read(wire)?)))
        .collect()
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WindowPhases(Arc<BTreeMap<String, Phase<4>>>);

impl WindowPhases {
    pub(crate) fn choice(wire: &Value) -> Result<Self> {
        if wire["Show"].is_null() || wire["Hide"].is_null() {
            return Err("Missing choice animation".into());
        }
        // The old authored definition validated phases in BTreeMap order.
        let hidden = Phase::read(&wire["Hide"])?;
        let shown = Phase::read(&wire["Show"])?;
        Ok(Self(Arc::new(BTreeMap::from([
            ("MouseOn".into(), hidden),
            ("Normal".into(), shown),
        ]))))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AnimationInputs {
    pub(crate) icon: Option<WindowPhases>,
    icon_generation: u64,
    tab: Option<Arc<BTreeMap<String, Phase<3>>>>,
    tab_generation: u64,
    tab_initial: bool,
    pub(crate) panel: Option<Arc<PanelScale>>,
}

#[derive(Clone)]
pub(crate) struct AnimationEdits {
    icon: Option<Option<WindowPhases>>,
    tab: Option<Option<Arc<BTreeMap<String, Phase<3>>>>>,
    icon_generation: Option<u64>,
    tab_generation: Option<u64>,
    tab_initial: Option<bool>,
    panel: Option<Option<Arc<PanelScale>>>,
}

impl AnimationEdits {
    pub(crate) fn take(wire: &mut serde_json::Map<String, Value>) -> Result<Self> {
        let icon = wire
            .remove("iconDefinition")
            .map(|icon| {
                (!icon.is_null())
                    .then(|| phases(&icon).map(|phases| WindowPhases(Arc::new(phases))))
                    .transpose()
            })
            .transpose()?;
        let tab = wire
            .remove("tabDefinition")
            .map(|tab| {
                if tab.is_null() {
                    return Ok(None);
                }
                if tab["Normal"].is_null() || tab["Clicked"].is_null() {
                    return Err("Missing UI tab animation phase".to_owned());
                }
                Ok(Some(Arc::new(phases(&tab)?)))
            })
            .transpose()?;
        Ok(Self {
            icon,
            tab,
            icon_generation: wire
                .remove("iconGeneration")
                .map(|value| value.as_u64().unwrap_or(0)),
            tab_generation: wire
                .remove("tabGeneration")
                .map(|value| value.as_u64().unwrap_or(0)),
            tab_initial: wire.remove("tabInitial").map(|value| yes(&value)),
            panel: wire
                .remove("panelPhase")
                .map(|value| (!value.is_null()).then(|| Arc::new(PanelScale::read(&value)))),
        })
    }

    pub(crate) fn apply(self, inputs: &mut AnimationInputs) {
        if let Some(icon) = self.icon {
            inputs.icon = icon;
        }
        if let Some(tab) = self.tab {
            inputs.tab = tab;
        }
        if let Some(generation) = self.icon_generation {
            inputs.icon_generation = generation;
        }
        if let Some(generation) = self.tab_generation {
            inputs.tab_generation = generation;
        }
        if let Some(initial) = self.tab_initial {
            inputs.tab_initial = initial;
        }
        if let Some(panel) = self.panel {
            inputs.panel = panel;
        }
    }
}

fn f(n: f64) -> f64 {
    n as f32 as f64
}

fn tick(n: f64) -> u32 {
    n.trunc().rem_euclid(4294967296.) as u32
}

// Sample curve keys through the clamped u32/f32 time domain so key boundaries,
// time wrap, interruption and interpolation rounding stay stable.
fn sample(keys: &[CurveKey], time: f64) -> Result<f64> {
    let Some(first) = keys.first() else {
        return Err("Empty UI animation channel".into());
    };
    if keys.len() == 1 {
        return Ok(f(first.value));
    }
    let mut left = 0;
    while left + 1 < keys.len() && time > keys[left + 1].time {
        left += 1
    }
    if left + 1 == keys.len() {
        return Ok(f(keys[left].value));
    }
    let a = &keys[left];
    let b = &keys[left + 1];
    let span = tick(b.time - a.time);
    let t = if span == 0 {
        0.
    } else {
        f(f(tick(time - a.time) as f64) / f(span as f64))
    };
    Ok(f(f(a.value * f(1. - t)) + f(b.value * t)))
}

pub fn character_panel(kind: &str) -> bool {
    matches!(
        kind,
        "CharPanel" | "DashboardPanel" | "TpBoard" | "TonCharPanel"
    )
}

fn bml_attr<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node["attributes"].as_array()?.iter().find_map(|attr| {
        (attr["name"].as_str() == Some(key))
            .then(|| attr["value"].as_str())
            .flatten()
    })
}

// TonPanel and TonCharPanel read panelAnimPack; the drawing scale uses the
// X and Z channels.
pub fn panel_phase(pack: &Value) -> Result<Value> {
    PanelScale::from_pack(pack).map(|phase| phase.authored_json())
}

impl PanelScale {
    pub(crate) fn from_pack(pack: &Value) -> Result<Self> {
        let invalid = || "Invalid UI panel scale animation".to_owned();
        let children = |node: &Value| node["children"].as_array().map(Vec::len);
        if pack["name"] != "ButtonAni" || children(pack) != Some(1) {
            return Err(invalid());
        }
        let normal = &pack["children"][0];
        if normal["name"] != "Normal" || children(normal) != Some(1) {
            return Err(invalid());
        }
        let scale = &normal["children"][0];
        if scale["name"] != "ScaleTon" || bml_attr(scale, "type").is_some() {
            return Err(invalid());
        }
        let phases = scale["children"].as_array().ok_or_else(invalid)?;
        if !(2..=256).contains(&phases.len()) {
            return Err(invalid());
        }
        let mut channels = [
            Vec::with_capacity(phases.len()),
            Vec::with_capacity(phases.len()),
        ];
        let mut previous = None;
        for phase in phases {
            let tick: u32 = bml_attr(phase, "tick")
                .and_then(|raw| raw.parse().ok())
                .ok_or_else(invalid)?;
            let values = crate::tree::parse_numbers(bml_attr(phase, "scale").ok_or_else(invalid)?)?;
            if phase["name"] != "Phase"
                || children(phase) != Some(0)
                || previous.map_or(tick != 0, |prior| tick <= prior)
                || values.len() != 3
                || values.iter().any(|value| !(0. ..=16.).contains(value))
            {
                return Err(invalid());
            }
            previous = Some(tick);
            for (channel, value) in channels.iter_mut().zip([values[0], values[2]]) {
                channel.push(CurveKey {
                    time: tick.into(),
                    value: f(value),
                });
            }
        }
        Ok(Self {
            duration: previous.expect("validated panel phases").into(),
            keys: channels.map(Some),
        })
    }

    pub(crate) fn authored_json(&self) -> Value {
        let keys = self.keys.each_ref().map(|keys| {
            keys.as_ref().map(|keys| {
                keys.iter()
                    .map(|key| PanelKey {
                        time: key.time as u32,
                        value: key.value,
                    })
                    .collect::<Vec<_>>()
            })
        });
        json!({"duration":self.duration as u32,"keys":keys})
    }
}

#[derive(Serialize)]
struct PanelKey {
    time: u32,
    value: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct PanelScale {
    duration: f64,
    keys: [Option<Vec<CurveKey>>; 2],
}

impl SourceFieldValue for PanelScale {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(2);
        out.field("duration", &self.duration);
        out.field("keys", self.keys.as_slice());
    }
}

impl PanelScale {
    fn read(wire: &Value) -> Self {
        Self {
            duration: at(wire, "duration"),
            keys: [0, 1].map(|index| {
                wire["keys"][index]
                    .as_array()
                    .map(|keys| keys.iter().map(CurveKey::read).collect())
            }),
        }
    }

    pub(crate) fn sample(&self, elapsed: f64) -> Result<[f64; 2]> {
        let time = elapsed.min(self.duration);
        let channel = |index: usize| {
            sample(
                self.keys[index]
                    .as_deref()
                    .ok_or("Missing UI animation channel")?,
                time,
            )
        };
        Ok([channel(0)?, channel(1)?])
    }
}

// Sample a presentation window from the race clock. Using its authored phase
// boundaries makes the same tick reproducible on paused and historical frames.
pub fn control_sample(control: &Node, time: f64) -> Result<Option<(f64, f64)>> {
    let begin = control
        .a("nativeControlStartMs")
        .and_then(|raw| raw.parse::<f64>().ok())
        .filter(|time| time.is_finite() && *time >= 0.)
        .ok_or("Invalid UI control start time")?;
    let elapsed = (time - begin).floor();
    let duration = |key| {
        control
            .a(key)
            .unwrap_or("0")
            .parse::<u32>()
            .map(f64::from)
            .map_err(|_| "Invalid UI control duration")
    };
    let fade_in = duration("fadeInLength")?;
    let show = duration("showLength")?;
    let fade_out = duration("fadeOutLength")?;
    if elapsed < 0. || elapsed >= fade_in + show + fade_out {
        return Ok(None);
    }
    let alpha = if elapsed < fade_in {
        f(f(elapsed) / f(fade_in))
    } else if elapsed < fade_in + show {
        1.
    } else {
        f(1. - f(f(elapsed - fade_in - show) / f(fade_out)))
    };
    Ok(Some((elapsed, alpha)))
}

pub fn panel_text<'a>(panel: &'a Node, elapsed: Option<f64>) -> Result<&'a str> {
    let text = panel.s("text", "");
    let Some(time) = elapsed.filter(|_| panel.kind == "TonCharPanel" && panel.is("autoScroll"))
    else {
        return Ok(text);
    };
    let tick = panel
        .a("autoScrollTick")
        .and_then(|raw| raw.parse::<u32>().ok())
        .filter(|tick| *tick != 0)
        .ok_or("Invalid UI scroll glyph interval")?;
    let font = panel
        .a("fontStr")
        .filter(|font| !font.is_empty())
        .ok_or("Missing UI scroll glyphs")?;
    // TonCharPanel steps through fontStr in order at i * tick and selects one
    // UTF-16 glyph for each update.
    let index = ((time / f64::from(tick)) as usize).min(font.chars().count() - 1);
    let (start, glyph) = font.char_indices().nth(index).unwrap();
    Ok(&font[start..start + glyph.len_utf8()])
}

#[derive(Clone, Default)]
pub struct Window {
    selected: Option<u32>,
    phase: Option<&'static str>,
    epoch: u32,
    pub active: bool,
    state: u32,
    generation: u64,
    last: Option<[f64; 4]>,
}

impl Window {
    pub(crate) fn update(&mut self, defs: &WindowPhases, time: f64) -> Result<[f64; 4]> {
        let mut out = self.last.unwrap_or([0., 0., 1., 1.]);
        let Some(phase) = self.phase else {
            return Ok(out);
        };
        if self.active {
            let p = defs.0.get(phase).ok_or("Missing UI animation channel")?;
            let elapsed = (tick(time).wrapping_sub(self.epoch) as f64).min(p.duration);
            for (i, v) in out.iter_mut().enumerate() {
                *v = sample(&p.keys[i], elapsed)?;
            }
            self.last = Some(out);
            if elapsed == p.duration {
                self.active = false;
            }
        }
        Ok(out)
    }
    pub(crate) fn select(
        &mut self,
        defs: &WindowPhases,
        state: u32,
        time: f64,
    ) -> Result<[f64; 4]> {
        self.state = state;
        if self.selected == Some(state) {
            return Ok([0., 0., 1., 1.]);
        }
        self.selected = Some(state);
        let name = ["Normal", "MouseOn", "Clicked", "Disable"]
            .get(state as usize)
            .ok_or("Invalid UI icon state")?;
        let next = defs.0.contains_key(*name);
        if next {
            self.phase = Some(*name)
        }
        if self.phase.is_some() && (next || !self.active) {
            self.epoch = tick(time);
            self.active = true;
        }
        self.update(defs, time)
    }
}

#[derive(Clone)]
struct Tab {
    selected: bool,
    epoch: Option<f64>,
    generation: u64,
}

#[derive(Clone, Default)]
pub struct Animations {
    windows: BTreeMap<u32, Window>,
    tabs: BTreeMap<u32, Tab>,
}

fn sampled_words<const N: usize>(sample: [f64; N]) -> [f64; N] {
    // Non-finite output previously crossed the JSON null boundary.
    sample.map(|value| if value.is_finite() { value } else { f64::NAN })
}

impl Animations {
    pub fn advance(
        &mut self,
        nodes: &mut BTreeMap<u32, Node>,
        time: f64,
        pressed: u32,
        events: &[f64],
    ) -> Result<(bool, bool)> {
        let mut geometry = false;
        let mut paint = false;
        self.windows.retain(|id, state| {
            nodes.get(id).is_some_and(|n| {
                n.animation_inputs.icon.is_some()
                    && n.animation_inputs.icon_generation == state.generation
            })
        });
        self.tabs.retain(|id, state| {
            nodes.get(id).is_some_and(|n| {
                n.animation_inputs.tab.is_some()
                    && n.animation_inputs.tab_generation == state.generation
            })
        });
        for e in events.chunks_exact(3) {
            let id = e[0] as u32;
            if let Some(n) = nodes.get(&id) {
                if let Some(defs) = &n.animation_inputs.icon {
                    self.windows
                        .entry(id)
                        .or_insert_with(|| Window {
                            generation: n.animation_inputs.icon_generation,
                            ..Window::default()
                        })
                        .select(defs, e[1] as u32, e[2])?;
                }
            }
        }
        self.windows.retain(|id, _| nodes.contains_key(id));
        self.tabs.retain(|id, _| nodes.contains_key(id));
        for n in nodes.values_mut() {
            if let Some(defs) = &n.animation_inputs.icon {
                let window = self.windows.entry(n.id).or_insert_with(|| Window {
                    generation: n.animation_inputs.icon_generation,
                    ..Window::default()
                });
                if n.a("enable") == Some("false") && window.state != 3 {
                    window.select(defs, 3, time)?;
                } else if n.a("enable") != Some("false") && window.state == 3 {
                    window.select(defs, 0, time)?;
                }
                let v = window.update(defs, time)?;
                if window.active {
                    if n.animation
                        .icon_motion
                        .is_none_or(|motion| motion.map(f64::to_bits) != v.map(f64::to_bits))
                    {
                        n.animation.icon_motion = Some(sampled_words(v));
                        paint = true;
                    }
                } else if n.animation.icon_motion.take().is_some() {
                    paint = true;
                }
                if n.animation.icon_state_word != Some(window.state.into()) {
                    n.animation.icon_state = window.state;
                    n.animation.icon_state_word = Some(window.state.into());
                    paint = true;
                }
            }
            if let Some(defs) = &n.animation_inputs.tab {
                let state = self.tabs.entry(n.id).or_insert(Tab {
                    selected: n.animation_inputs.tab_initial,
                    epoch: None,
                    generation: n.animation_inputs.tab_generation,
                });
                let selected = n.a("enable") != Some("false")
                    && (n.is("selected") || n.a("selected").is_none() && pressed == n.id);
                if state.selected != selected {
                    state.selected = selected;
                    state.epoch = Some(time)
                }
                let p = &defs[if state.selected { "Clicked" } else { "Normal" }];
                let elapsed = state.epoch.map_or(p.duration, |epoch| {
                    p.duration.min((time - epoch).trunc().max(0.))
                });
                let x = sample(&p.keys[0], elapsed)?;
                let y = sample(&p.keys[1], elapsed)?;
                let s = sample(&p.keys[2], elapsed)?;
                let sample = [x, y, s];
                if n.animation.tab.unwrap_or([f64::NAN; 3]).map(f64::to_bits)
                    != sample.map(f64::to_bits)
                {
                    geometry = true;
                }
                n.animation.tab = Some(sampled_words(sample));
            }
        }
        Ok((geometry, paint))
    }
}

#[cfg(test)]
mod control_window_tests {
    use super::*;

    #[test]
    fn cached_icon_phases_preserve_clock_wrap_and_patch_validation() {
        let curve = json!([{"time":"0","value":"0.1"},{"time":8,"value":"0.3"}]);
        let phase = json!({"duration":8,"keys":[&curve, &curve, &curve, &curve]});
        let node = Node::parse(&json!({
            "id": 1, "kind": "IconButton", "attrs": [], "children": [],
            "meta": {"iconDefinition":{"Normal":phase}, "iconGeneration":1},
        }))
        .unwrap();
        let mut nodes = BTreeMap::from([(1, node)]);
        let mut animation = Animations::default();
        animation
            .advance(&mut nodes, 1., 0, &[1., 0., f64::from(u32::MAX) - 2.])
            .unwrap();
        let middle = 0.20000000298023224_f64.to_bits();
        assert_eq!(
            nodes[&1].animation.icon_motion.unwrap().map(f64::to_bits),
            [middle; 4]
        );
        let error = nodes[&1]
            .patch(&json!({"metaPatch":{"iconDefinition":{"Normal":{"duration":8,"keys":[]}}}}))
            .unwrap_err();
        assert_eq!(error, "Invalid UI animation channel count");
        let next = nodes[&1]
            .patch(&json!({"metaPatch":{"iconGeneration":2}}))
            .unwrap();
        nodes.insert(1, next);
        animation.advance(&mut nodes, 1., 0, &[]).unwrap();
        assert!(nodes[&1].animation.icon_motion.is_none());
    }

    #[test]
    fn action_samples_follow_the_requested_race_tick_in_both_directions() {
        let window = Node::parse(&json!({
            "id": 1, "kind": "ControlWindow", "children": [],
            "attrs": [["nativeControlStartMs", "400"], ["fadeInLength", "100"],
                ["showLength", "3900"], ["fadeOutLength", "300"]], "meta": {},
        }))
        .unwrap();
        let glyphs = Node::parse(&json!({
            "id": 2, "kind": "TonCharPanel", "children": [],
            "attrs": [["text", "0"], ["fontStr", "3210"], ["autoScroll", "true"],
                ["autoScrollTick", "1000"]], "meta": {},
        }))
        .unwrap();
        for (tick, expected) in [
            (3590., "0"),
            (1410., "2"),
            (2410., "1"),
            (500., "3"),
            (3590., "0"),
        ] {
            let (elapsed, opacity) = control_sample(&window, tick).unwrap().unwrap();
            assert_eq!(opacity, 1.);
            assert_eq!(panel_text(&glyphs, Some(elapsed)).unwrap(), expected);
        }
        assert_eq!(control_sample(&window, 399.).unwrap(), None);
        assert_eq!(control_sample(&window, 450.).unwrap(), Some((50., 0.5)));
        assert_eq!(control_sample(&window, 4550.).unwrap(), Some((4150., 0.5)));
        assert_eq!(control_sample(&window, 4700.).unwrap(), None);
    }

    #[test]
    fn panel_scale_uses_zero_to_one_keyframes_and_rejects_repeated_ticks() {
        let key = |tick, scale| {
            json!({
                "name": "Phase", "attributes": [{"name": "tick", "value": tick}, {"name": "scale", "value": scale}],
                "children": [],
            })
        };
        let mut pack = json!({"name": "ButtonAni", "children": [{"name": "Normal", "children": [{
            "name": "ScaleTon", "children": [key("0", "0 0 0"), key("100", "1 0 2")],
        }]}]});
        let phase = PanelScale::from_pack(&pack).unwrap();
        let wire = panel_phase(&pack).unwrap();
        assert_eq!(wire["duration"], json!(100));
        assert_eq!(wire["keys"][0][1], json!({"time":100,"value":1.}));
        let previous = PanelScale::read(&wire);
        for tick in [0., 50., 100., 160., f64::from(u32::MAX) + 4.] {
            assert_eq!(
                phase.sample(tick).unwrap().map(f64::to_bits),
                previous.sample(tick).unwrap().map(f64::to_bits),
            );
        }
        assert_eq!(phase.sample(0.).unwrap(), [0., 0.]);
        assert_eq!(phase.sample(50.).unwrap(), [0.5, 1.]);
        assert_eq!(phase.sample(160.).unwrap(), [1., 2.]);
        pack["children"][0]["children"][0]["children"][1] = key("0", "1 0 2");
        assert!(panel_phase(&pack).is_err());
    }
}

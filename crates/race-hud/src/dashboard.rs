//! Bind the selected vehicle template to retained NativeUI node IDs.
use crate::{document::row_attr, tachometer::*, AttributeKind, NodePatch};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelPlay {
    pub node: u32,
    pub name: String,
    pub duration_ms: u32,
    pub source_tick_ms: u32,
}

/// Camera and depth policy for an authored Play1S dashboard panel.
#[derive(Clone, Copy)]
pub struct PanelPaint {
    pub transformation_card: bool,
    pub clear_before: bool,
}

impl PanelPaint {
    pub fn from_node(row: &Value) -> Self {
        let transformation_card = matches!(
            row_attr(row, "name"),
            Some("xgen_bg1" | "xgen_bg2" | "xgen_bg3")
        );
        Self {
            transformation_card,
            clear_before: transformation_card || row_attr(row, "clearZBefore") == Some("true"),
        }
    }
}

pub fn panel_field_of_view(rows: &[Value], template: &str) -> u32 {
    if rows.iter().any(|row| {
        row_attr(row, "hudSourceTemplate") == Some(template)
            && matches!(row_attr(row, "name"), Some("indiBoostMask1" | "sideEffect"))
    }) {
        90
    } else {
        75
    }
}

#[derive(Clone)]
enum Owner {
    Nine { state: Nine, themed_face: bool },
    X(Xgen),
    Flat(Flat),
    Bike(Tacho1),
    Mq,
}

const INFINITE_EXCLUDED: &[&str] = &[
    "incCharger_none", "charger_bg", "charger", "charger2", "chargerDetail",
];
const INFINITE_COVERED: &[&str] = &[
    "n2o", "n2o_always", "itemIcon", "draft", "auto", "AUTO", "warnBg", "crashBg",
    "crash", "stop", "resetting", "playWarnBg", "playCrashBg", "playCrashBg_Inside",
    "incGauge", "chargeable", "charging", "icnExceed", "idling", "usable",
];

fn infinite_covered_nodes(source: &Value, geometry: &[f64]) -> BTreeSet<u32> {
    let Some(rows) = source["nodes"].as_array() else { return BTreeSet::new() };
    let Some(overlay) = rows.iter().find(|row| row_attr(row, "name") == Some("infinite")) else {
        return BTreeSet::new();
    };
    let Some(overlay_id) = overlay["id"].as_u64().and_then(|id| u32::try_from(id).ok()) else {
        return BTreeSet::new();
    };
    let Some(overlay_rect) = openkart_native_ui::tree::decode_geometry_bounds(geometry, overlay_id) else {
        return BTreeSet::new();
    };
    let by_id: BTreeMap<u32, &Value> = rows
        .iter()
        .filter_map(|row| row["id"].as_u64().and_then(|id| u32::try_from(id).ok()).map(|id| (id, row)))
        .collect();
    let mut children = BTreeMap::<u32, Vec<u32>>::new();
    let mut child_ids = BTreeSet::new();
    for (&id, row) in &by_id {
        for child in row["children"].as_array().into_iter().flatten() {
            if let Some(child) = child.as_u64().and_then(|child| u32::try_from(child).ok()) {
                children.entry(id).or_default().push(child);
                child_ids.insert(child);
            }
        }
    }
    fn visit(
        id: u32,
        inherited: bool,
        by_id: &BTreeMap<u32, &Value>,
        children: &BTreeMap<u32, Vec<u32>>,
        overlay: [f64; 4],
        geometry: &[f64],
        found: &mut BTreeSet<u32>,
    ) {
        let Some(row) = by_id.get(&id) else { return };
        let name = row_attr(row, "name");
        let hidden = if name.is_some_and(|name| INFINITE_EXCLUDED.contains(&name)) {
            false
        } else {
            inherited || name.is_some_and(|name| INFINITE_COVERED.contains(&name))
        };
        let drawable = matches!(row["kind"].as_str(), Some("Panel" | "BlinkButton" | "Play1SPanel"));
        let intersects = openkart_native_ui::tree::decode_geometry_bounds(geometry, id)
            .is_some_and(|rect| {
                rect[0] < overlay[0] + overlay[2]
                    && rect[0] + rect[2] > overlay[0]
                    && rect[1] < overlay[1] + overlay[3]
                    && rect[1] + rect[3] > overlay[1]
            });
        if hidden && drawable && intersects {
            found.insert(id);
        }
        for child in children.get(&id).into_iter().flatten() {
            visit(*child, hidden, by_id, children, overlay, geometry, found);
        }
    }
    let mut found = BTreeSet::new();
    for id in by_id.keys().filter(|id| !child_ids.contains(id)) {
        visit(*id, false, &by_id, &children, overlay_rect, geometry, &mut found);
    }
    found
}

#[derive(Clone)]
struct ResettingButton {
    node: u32,
    gap_ms: u32,
    visible: bool,
    blinking: bool,
    blink_frame: bool,
    last_blink_at: u32,
    patched_frame: Option<bool>,
}

impl ResettingButton {
    fn from_row(row: &Value) -> Result<Option<Self>, String> {
        if row["kind"] != "BlinkButton" || row_attr(row, "name") != Some("resetting") {
            return Ok(None);
        }
        let boolean = |name: &str, fallback| match row_attr(row, name) {
            None => Ok(fallback),
            Some("true") => Ok(true),
            Some("false") => Ok(false),
            Some(_) => Err(format!("Invalid resetting BlinkButton {name}")),
        };
        let gap_ms = row_attr(row, "blinkGap")
            .unwrap_or("500")
            .parse::<u32>()
            .map_err(|_| "Invalid resetting BlinkButton blinkGap")?;
        Ok(Some(Self {
            node: row["id"].as_u64().ok_or("Missing resetting BlinkButton id")? as u32,
            gap_ms,
            visible: boolean("visible", true)?,
            blinking: boolean("autoStart", false)?,
            blink_frame: false,
            last_blink_at: 0,
            patched_frame: None,
        }))
    }

    fn update(&mut self, now: u32, visible: bool) -> Option<bool> {
        if visible != self.visible {
            self.blinking = visible;
            self.blink_frame = false;
        }
        self.visible = visible;
        if self.blinking && now.wrapping_sub(self.last_blink_at) > self.gap_ms {
            self.blink_frame = !self.blink_frame;
            self.last_blink_at = now;
        }
        let frame = self.blinking && self.blink_frame;
        if self.patched_frame == Some(frame) {
            None
        } else {
            self.patched_frame = Some(frame);
            Some(frame)
        }
    }
}

#[derive(Clone)]
pub struct Dashboard {
    item_mode: bool,
    owner: Owner,
    initial_owner: Owner,
    ids: BTreeMap<String, u32>,
    marker_bounds: BTreeMap<String, [f64; 8]>,
    panels: BTreeMap<String, u32>,
    panel_paint: BTreeMap<u32, PanelPaint>,
    last_boost: Option<u32>,
    last_booster_sequence: Option<u32>,
    bike_screen_visible: Option<bool>,
    last_tick: Option<u32>,
    resetting_button: Option<ResettingButton>,
    initial_resetting_button: Option<ResettingButton>,
    infinite_nodes: Vec<u32>,
    infinite_painted: BTreeMap<u32, bool>,
}
impl Dashboard {
    pub fn set_item_mode(&mut self, enabled: bool) {
        self.item_mode = enabled;
    }

    pub fn owns_boost(&self) -> bool {
        match &self.owner {
            Owner::X(_) => true,
            Owner::Flat(flat) => flat.owns_boost(),
            _ => false,
        }
    }

    pub fn bind(
        source: &Value,
        path: Option<&str>,
        geometry: &[f64],
    ) -> Result<Option<Self>, String> {
        let Some(path) = path else { return Ok(None) };
        let rows = source["nodes"].as_array().ok_or("Missing dashboard rows")?;
        let mut ids = BTreeMap::new();
        let mut visible = BTreeMap::new();
        let mut panels = vec![];
        let mut panel_paint = BTreeMap::new();
        let mut attrs = BTreeMap::new();
        let mut resetting_button = None;
        for row in rows
            .iter()
            .filter(|r| row_attr(r, "hudSourceTemplate") == Some(path))
        {
            for pair in row["attrs"].as_array().into_iter().flatten() {
                if let (Some(k), Some(v)) = (pair[0].as_str(), pair[1].as_str()) {
                    attrs.insert(k, v);
                }
            }
            let Some(name) = row_attr(row, "name") else {
                continue;
            };
            let id = row["id"].as_u64().ok_or("Missing dashboard id")? as u32;
            if let Some(button) = ResettingButton::from_row(row)? {
                resetting_button = Some(button);
            }
            ids.insert(name.to_owned(), id);
            visible.insert(name.to_owned(), row_attr(row, "visible") != Some("false"));
            if row["kind"] == "Play1SPanel" {
                panels.push(name.to_owned());
                panel_paint.insert(id, PanelPaint::from_node(row));
            }
            for child in row["children"].as_array().into_iter().flatten() {
                if let Some(r) = rows.iter().find(|r| r["id"] == *child) {
                    if let Some(k) = row_attr(r, "name") {
                        if matches!(k, "on" | "BoostAlarmPanel1" | "BoostAlarmPanel2") {
                            let key = format!("{name}/{k}");
                            ids.insert(
                                key.clone(),
                                child.as_u64().ok_or("Invalid child id")? as u32,
                            );
                            visible.insert(key, row_attr(r, "visible") != Some("false"));
                        }
                    }
                }
            }
        }
        let number = |k: &str, d: f64| -> Result<f64, String> {
            attrs.get(k).map_or(Ok(d), |v| {
                v.parse::<f64>().map_err(|_| format!("Invalid {path} {k}"))
            })
        };
        let panel_nodes = panels.iter().map(|name| (name.clone(), ids[name])).collect();
        let infinite_nodes: Vec<u32> = infinite_covered_nodes(source, geometry).into_iter().collect();
        let infinite_painted = infinite_nodes.iter().map(|id| (*id, false)).collect();
        let owner = if ids.contains_key("hand") || ids.contains_key("boostHand") {
            Owner::Bike(Tacho1::default())
        } else if ids.contains_key("speedGauge") {
            Owner::Mq
        } else if ids.contains_key("sideEffect") {
            let themed_face = rows.iter().any(|row| {
                row_attr(row, "hudSourceTemplate") == Some(path)
                    && row_attr(row, "hudThemedNineFace") == Some("true")
            });
            Owner::Nine { state: Nine::default(), themed_face }
        } else if ids.contains_key("indiBoostMask1") {
            let spec = |prefix: &str, length: f64| -> Result<GaugeSpec, String> {
                let field = |k: &str, a: &str, d: f64| -> Result<f64, String> {
                    let name = format!("{prefix}Boost{k}");
                    let id = ids
                        .get(&name)
                        .ok_or_else(|| format!("{path} missing {name}"))?;
                    let row = rows
                        .iter()
                        .find(|r| r["id"] == *id)
                        .ok_or("Missing graduation")?;
                    row_attr(row, a).map_or(Ok(d), |v| {
                        v.parse().map_err(|_| format!("Invalid {name} {a}"))
                    })
                };
                let count = number(&format!("{prefix}BoostMaskCount"), 3.)? as usize;
                if count == 0 || count > ids.len() {
                    return Err(format!("Invalid {prefix} mask count"));
                }
                Ok(GaugeSpec {
                    degree: number(&format!("{prefix}GaugeDegree"), 360.)?,
                    full_length_ms: number(&format!("{prefix}GaugeFullLenth"), length)? as u32,
                    mask_minimum: field("Mask1", "minValue", 0.)?,
                    mask_maximum: field("Mask1", "maxValue", 1.)?,
                    bar: field("Bar", "defaultVal", 0.)?,
                    masks: (1..=count)
                        .map(|n| field(&format!("Mask{n}"), "defaultVal", 0.))
                        .collect::<Result<_, _>>()?,
                    gauge_visible: visible.get(&format!("{prefix}BoostGauge")) == Some(&true),
                    frame_visible: visible.get(&format!("{prefix}BoostFullFrame")) == Some(&true),
                })
            };
            Owner::X(Xgen::new(XSpec {
                individual: spec("indi", 500.)?,
                team: spec("team", 1000.)?,
                alarm_blink_time_ms: number("alarmBlinkTime", 100.)?,
                visible,
            }))
        } else {
            let features = ["boostFeatures", "collisionFeatures", "exceedFeatures"]
                .into_iter()
                .filter(|k| ids.contains_key(*k))
                .map(|k| (k.to_owned(), true))
                .collect();
            let blink = number("alarmBlinkTime", 100.)?;
            Owner::Flat(Flat::new(FlatSpec {
                xun: ids.contains_key("kmh3"),
                visible,
                features,
                panels,
                manual_blink: ids.contains_key("dualBoostManualAlarm").then_some(blink),
                exceed_blink: ids.contains_key("exceedBoostAlarm").then_some(blink),
            }))
        };
        let mut marker_bounds = BTreeMap::new();
        let bounds =
            |key: &str| openkart_native_ui::tree::decode_geometry_bounds(geometry, *ids.get(key)?);
        for (key, gauge) in [
            ("indiBoostBar", "indiBoostGauge"),
            ("teamBoostBar", "teamBoostGauge"),
            ("instAccelBar", "instAccelGauge"),
        ] {
            let (Some([x, _, w, _]), Some([a, _, width, _])) = (bounds(key), bounds(gauge)) else {
                continue;
            };
            let Some(row) = rows.iter().find(|r| r["id"] == ids[key]) else {
                continue;
            };
            let first = |k: &str| {
                row_attr(row, k)?
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            };
            if let (Some(size), Some(relative)) = (first("altSize"), first("altRelativePos")) {
                marker_bounds.insert(
                    key.to_owned(),
                    [a, a + width, x, x + w, x, x + w, size, relative],
                );
            }
        }
        Ok(Some(Self {
            item_mode: false,
            panels: panel_nodes,
            panel_paint,
            marker_bounds,
            initial_owner: owner.clone(),
            owner,
            ids,
            last_boost: None,
            last_booster_sequence: None,
            bike_screen_visible: None,
            last_tick: None,
            initial_resetting_button: resetting_button.clone(),
            resetting_button,
            infinite_nodes,
            infinite_painted,
        }))
    }

    pub(crate) fn reset(&mut self) {
        self.owner = self.initial_owner.clone();
        self.last_boost = None;
        self.last_booster_sequence = None;
        self.bike_screen_visible = None;
        self.last_tick = None;
        self.resetting_button = self.initial_resetting_button.clone();
        self.infinite_painted = self.infinite_nodes.iter().map(|id| (*id, false)).collect();
    }
    pub(crate) fn screen_visibility_patches(&mut self, visible: bool) -> Vec<NodePatch> {
        // Keep the authored initial visibility until the first hide/show cycle.
        if !matches!(self.owner, Owner::Bike(_)) || (visible && self.bike_screen_visible.is_none())
        {
            return Vec::new();
        }
        self.bike_screen_visible = Some(visible);
        ["mask", "boostHand"]
            .into_iter()
            .filter_map(|name| {
                self.ids.get(name).map(|&node| NodePatch {
                    node,
                    kind: AttributeKind::Visible,
                    value: visible.to_string(),
                })
            })
            .collect()
    }

    pub fn panel_node(&self, name: &str) -> Option<u32> {
        self.panels.get(name).copied()
    }

    pub fn panel_paint(&self, node: u32) -> Option<PanelPaint> {
        self.panel_paint.get(&node).copied()
    }

    pub(crate) fn bind_plays(&self, plays: Vec<Play>) -> Result<Vec<PanelPlay>, String> {
        plays.into_iter().map(|play| {
            let node = self.panel_node(&play.name)
                .ok_or_else(|| format!("Missing authored dashboard panel {}", play.name))?;
            Ok(PanelPlay { node, name: play.name, duration_ms: play.duration_ms, source_tick_ms: play.source_tick_ms })
        }).collect()
    }

    pub fn plan(
        &mut self,
        input: &Input,
        full: bool,
    ) -> Result<(Vec<NodePatch>, Vec<Play>), String> {
        let mut input = input.clone();
        let now = input.frame_tick_ms;
        if full && self.last_tick != Some(now) {
            // X starts its full-gauge sweep from the previous HUD sample.
            // The settlement receipt reaches the dashboard before it samples
            // the new frame, so the first draw includes the elapsed portion.
            input.drain = Some(self.last_tick.unwrap_or(now));
        }
        let mut patches = Vec::new();
        let mut patch = |key: &str, kind: AttributeKind, value: String| {
            if let Some(&id) = self.ids.get(key) {
                patches.push(NodePatch {
                    node: id,
                    kind,
                    value,
                });
            }
        };
        let mut c = match &mut self.owner {
            Owner::Nine {state, themed_face} => {
                let mut c = state.update(&input)?;
                c.visibility
                    .insert("transformerFaceBg".into(), *themed_face);
                c
            }
            Owner::X(x) => x.update(&input)?,
            Owner::Flat(f) => f.update(&input)?.commands,
            Owner::Mq => {
                let (speed, gauge) = crate::mq_speed_text(input.display_speed);
                let mut c = Commands::default();
                c.text.insert("kmh".into(), speed);
                c.text.insert("speedGauge".into(), gauge);
                c
            }
            Owner::Bike(t) => {
                let event = input
                    .booster_hud_event
                    .filter(|event| self.last_booster_sequence != Some(event.sequence));
                let mut duration = None;
                if let Some(event) = event {
                    self.last_booster_sequence = Some(event.sequence);
                    duration = event.duration_ms;
                    if duration.is_none() {
                        t.reset(event.at_ms);
                    }
                } else if input.booster_hud_event.is_none() && self.last_tick != Some(now) {
                    duration = input.normal_booster.and_then(|(at, duration)| {
                        let new = self.last_boost != Some(at);
                        self.last_boost = Some(at);
                        new.then_some(duration)
                    });
                }
                if self.last_tick != Some(now) || event.is_some() {
                    t.update(now, now, input.animation_state, duration);
                }
                let mut c = Commands::default();
                c.text
                    .insert("kmh".into(), crate::format_speed_text(input.display_speed));
                c.values.insert("hand".into(), input.display_speed);
                c.values.insert("boostHand".into(), t.value);
                c.visibility.insert("boost_On".into(), t.boost_on);
                c.visibility.insert("boost_Off".into(), !t.boost_on);
                patch(
                    "boostHand",
                    AttributeKind::UvRect,
                    t.rect.map(|v| v.to_string()).join(" "),
                );
                c
            }
        };
        // Some tachometers embed their charge gauges. Keep speed, boost
        // activation and the instant-acceleration meter independent.
        if self.item_mode && self.owns_boost() {
            for key in self.ids.keys().filter(|name| {
                name.starts_with("indiBoost")
                    || name.starts_with("teamBoost")
                    || name.starts_with("boostGauegeBg_")
            }) {
                c.visibility.insert(key.clone(), false);
            }
        }
        let resetting_visible = c.visibility.get("resetting").copied();
        self.last_tick = Some(now);
        for (name, v) in c.visibility {
            patch(
                match name.as_str() {
                    "draftOn" => "draft/on",
                    "incGaugeOn" => "incGauge/on",
                    k => k,
                },
                AttributeKind::Visible,
                v.to_string(),
            )
        }
        for (name, text) in c.text {
            patch(&name, AttributeKind::Text, text)
        }
        for (name, value) in c.values {
            patch(&name, AttributeKind::DefaultValue, value.to_string())
        }
        for (name, ratio) in c.fills {
            let vertical = name == "instChargerGauge";
            let value = scaled_ratio(ratio, !vertical && !self.ids.contains_key("kmh3"));
            patch(
                &name,
                if vertical {
                    AttributeKind::FillY
                } else {
                    AttributeKind::FillX
                },
                value.to_string(),
            );
        }
        for (name, ratio) in c.markers {
            if let Some(&bounds) = self.marker_bounds.get(&name) {
                let [left, ..] = marker(ratio, !self.ids.contains_key("kmh3"), bounds);
                patch(
                    &name,
                    AttributeKind::OffsetX,
                    (left - bounds[2]).to_string(),
                );
            }
        }
        for (name, alpha) in c.alpha {
            patch(
                &name,
                AttributeKind::Opacity,
                (alpha as f64 / 255.).to_string(),
            )
        }
        if let Some(button) = &mut self.resetting_button {
            let visible = resetting_visible.unwrap_or(button.visible);
            if let Some(frame) = button.update(now, visible) {
                patches.push(NodePatch {
                    node: button.node,
                    kind: AttributeKind::BlinkFrame,
                    value: frame.to_string(),
                });
            }
        }
        let hide_infinite = input.booster_unlimited && self.ids.contains_key("infinite");
        for &node in &self.infinite_nodes {
            if self.infinite_painted.get(&node).copied() != Some(hide_infinite) {
                patches.push(NodePatch {
                    node,
                    kind: AttributeKind::SkipPaint,
                    value: hide_infinite.to_string(),
                });
                self.infinite_painted.insert(node, hide_infinite);
            }
        }
        Ok((patches, c.play))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn selected_template_owns_digits_and_fires_nine_once() {
        let path = "gui_/tachometer/nine/tacho.bml";
        let rows=["kmh","kmh2","sideEffect","side5"].into_iter().enumerate().map(|(id,k)|json!({"id":id+1,"kind":"Panel","attrs":[["name",k],["hudSourceTemplate",path]],"children":[]})).collect::<Vec<_>>();
        let mut d = Dashboard::bind(&json!({"nodes":rows}), Some(path), &[])
            .unwrap()
            .unwrap();
        let mut input = Input::default();
        input.display_speed = 89.9;
        input.auto_charge_low_speed = 80.;
        let mut patches = vec![];
        for (time, count) in [(1, 0), (400, 0), (401, 1), (402, 0)] {
            input.frame_tick_ms = time;
            let (rows, plays) = d.plan(&input, false).unwrap();
            assert_eq!(plays.len(), count);
            patches = rows;
        }
        assert!(patches
            .iter()
            .any(|p| p.node == 2 && p.kind == AttributeKind::Text && p.value == "089"));
        assert!(patches
            .iter()
            .any(|p| p.node == 3 && p.kind == AttributeKind::Visible && p.value == "true"));
    }

    #[test]
    fn flat_collision_restores_backgrounds_and_blinks_resetting() {
        let path = "gui_/tachometer/v1/tacho.bml";
        let rows = json!({"nodes":[
            {"id":1,"kind":"Panel","attrs":[["name","collisionFeatures"],["hudSourceTemplate",path]]},
            {"id":2,"kind":"Panel","attrs":[["name","crashBg"],["visible","false"],["hudSourceTemplate",path]]},
            {"id":3,"kind":"Panel","attrs":[["name","warnBg"],["visible","false"],["hudSourceTemplate",path]]},
            {"id":4,"kind":"BlinkButton","attrs":[["name","resetting"],["visible","false"],["blinkGap","200"],["autoLoadImage","reset_"] , ["hudSourceTemplate",path]]}
        ]});
        let mut dashboard = Dashboard::bind(&rows, Some(path), &[]).unwrap().unwrap();
        let mut input = Input {
            frame_tick_ms: 1000,
            collision: crate::tachometer::Collision {
                crash: true,
                timer_enabled: true,
                refill_anchor_ms: 0,
                cooldown_ms: 2000,
                ..Default::default()
            },
            ..Default::default()
        };
        let (patches, _) = dashboard.plan(&input, false).unwrap();
        for (node, value) in [(2, "true"), (3, "false"), (4, "true")] {
            assert!(patches.iter().any(|patch| patch.node == node
                && patch.kind == AttributeKind::Visible && patch.value == value));
        }
        assert!(patches.iter().any(|patch| patch.node == 4
            && patch.kind == AttributeKind::BlinkFrame && patch.value == "true"));
        input.frame_tick_ms = 1201;
        let (patches, _) = dashboard.plan(&input, false).unwrap();
        assert!(patches.iter().any(|patch| patch.node == 4
            && patch.kind == AttributeKind::BlinkFrame && patch.value == "false"));
    }

    #[test]
    fn tacho1_cancels_and_restarts_at_the_same_tick_and_restores_ht_layers() {
        let path = "gui_/tachometer/ht/tacho.bml";
        let rows = json!({"nodes":[
            {"id":1,"attrs":[["name","boostHand"],["visible","false"],["hudSourceTemplate",path]]},
            {"id":2,"attrs":[["name","mask"],["visible","false"],["hudSourceTemplate",path]]},
            {"id":3,"attrs":[["name","boost_On"],["hudSourceTemplate",path]]}
        ]});
        let mut dashboard = Dashboard::bind(&rows, Some(path), &[]).unwrap().unwrap();
        assert!(dashboard.screen_visibility_patches(true).is_empty());
        for visible in [false, true] {
            let patches = dashboard.screen_visibility_patches(visible);
            assert_eq!(patches.len(), 2);
            assert_eq!(patches.iter().map(|p| p.node).collect::<Vec<_>>(), [2, 1]);
            assert!(patches
                .iter()
                .all(|p| p.kind == AttributeKind::Visible && p.value == visible.to_string()));
        }
        let mut input = Input {
            frame_tick_ms: 100,
            ..Default::default()
        };
        dashboard.plan(&input, false).unwrap();
        for (sequence, duration_ms, mode, lamp, hand) in [
            (1, Some(2400), 1, false, 225.),
            (2, None, 0, false, 243.75),
            (3, Some(3000), 2, true, 225.),
            (3, Some(3000), 2, true, 225.),
            (4, None, 0, false, 243.75),
        ] {
            input.animation_state = if sequence >= 3 { 2 } else { 0 };
            input.booster_hud_event = Some(BoosterHudEvent {
                sequence,
                at_ms: 100,
                duration_ms,
            });
            let (patches, _) = dashboard.plan(&input, false).unwrap();
            let Owner::Bike(tacho) = &dashboard.owner else {
                panic!("Missing Tacho1")
            };
            assert_eq!(
                (tacho.mode, tacho.boost_on, tacho.value),
                (mode, lamp, hand)
            );
            assert!(patches.iter().any(|p| p.node == 3
                && p.kind == AttributeKind::Visible
                && p.value == lamp.to_string()));
        }
        dashboard.reset();
        assert!(dashboard.screen_visibility_patches(true).is_empty());
    }

    #[test]
    fn flat_full_gauge_drain_uses_the_previous_hud_sample() {
        let path = "gui_/tachometer/v1/tacho.bml";
        let rows = json!({"nodes":[
            {"id":1,"kind":"Panel","attrs":[["name","boostFeatures"],["hudSourceTemplate",path]]},
            {"id":2,"kind":"Graduation","attrs":[["name","indiBoostGauge"],["hudSourceTemplate",path]]},
            {"id":3,"kind":"Panel","attrs":[["name","indiBoostFullFrame"],["hudSourceTemplate",path]]}
        ]});
        let mut dashboard = Dashboard::bind(&rows, Some(path), &[]).unwrap().unwrap();
        let mut input = Input { frame_tick_ms: 100, main_ratio: 0.8, ..Default::default() };
        dashboard.plan(&input, true).unwrap();
        input.frame_tick_ms = 200;
        let (patches, _) = dashboard.plan(&input, true).unwrap();
        let alpha = patches.iter().find(|patch| patch.node == 3
            && patch.kind == AttributeKind::Opacity).unwrap().value.parse::<f64>().unwrap();
        assert!(alpha > 0. && alpha < 1.);
        dashboard.set_item_mode(true);
        dashboard.reset();
        let (patches, _) = dashboard.plan(&input, true).unwrap();
        for id in [2, 3] {
            assert!(patches
                .iter()
                .any(|p| p.node == id && p.kind == AttributeKind::Visible && p.value == "false"));
        }
    }

    #[test]
    fn infinite_boost_only_suppresses_overlapping_covered_descendants() {
        let path = "gui_/tachometer/v1/tacho.bml";
        let row = |id, kind, name, children| json!({"id":id,"kind":kind,
            "attrs":[["name",name],["hudSourceTemplate",path]],"children":children});
        let source = json!({"nodes":[
            row(1,"Container","root",json!([2,3,4,5,7])),
            row(2,"Panel","infinite",json!([])),
            row(3,"Panel","n2o",json!([6])),
            row(4,"Panel","itemIcon",json!([])),
            row(5,"Panel","charger",json!([])),
            row(6,"Panel","on",json!([])),
            row(7,"Panel","notCovered",json!([]))
        ]});
        let mut geometry = vec![0.; 17 * 7];
        for (id, x, y, width, height) in [
            (1, 0., 0., 100., 100.), (2, 10., 10., 30., 30.),
            (3, 12., 12., 5., 5.), (4, 15., 15., 5., 5.),
            (5, 18., 18., 5., 5.), (6, 19., 19., 2., 2.),
            (7, 80., 80., 5., 5.),
        ] {
            let start = (id as usize - 1) * 17;
            geometry[start..start + 5].copy_from_slice(&[f64::from(id), x, y, width, height]);
        }
        assert_eq!(infinite_covered_nodes(&source, &geometry), BTreeSet::from([3, 4, 6]));
        let mut dashboard = Dashboard::bind(&source, Some(path), &geometry).unwrap().unwrap();
        for (frame_tick_ms, unlimited) in [(1, true), (2, false)] {
            let (patches, _) = dashboard
                .plan(
                    &Input {
                        frame_tick_ms,
                        booster_unlimited: unlimited,
                        ..Default::default()
                    },
                    false,
                )
                .unwrap();
            assert!(patches.iter().any(|p| p.node == 2
                && p.kind == AttributeKind::Visible
                && p.value == unlimited.to_string()));
            let suppressed = patches
                .iter()
                .filter(|p| p.kind == AttributeKind::SkipPaint)
                .map(|p| {
                    assert_eq!(p.value, unlimited.to_string());
                    p.node
                })
                .collect::<BTreeSet<_>>();
            assert_eq!(suppressed, BTreeSet::from([3, 4, 6]));
        }
    }

    #[test]
    fn nine_face_backing_stays_visible_on_themed_dashboards() {
        let path = "gui_/tachometer/nine/tacho.bml";
        for themed in [false, true] {
            let rows = json!({"nodes":[
                {"id":1,"kind":"Play1SPanel","attrs":[["name","sideEffect"],["hudSourceTemplate",path]]},
                {"id":2,"kind":"Panel","attrs":[["name","transformerFaceBg"],["hudSourceTemplate",path],
                                               ["hudThemedNineFace",themed.to_string()]]},
            ]});
            let mut dashboard = Dashboard::bind(&rows, Some(path), &[]).unwrap().unwrap();
            let mut input = Input {
                frame_tick_ms: 100,
                display_speed: 160.,
                auto_charge_low_speed: 160.,
                ..Default::default()
            };
            for (tick, speed, visible) in [
                (100, 160., themed),
                (500, 160., themed),
                (516, 159., themed),
            ] {
                input.frame_tick_ms = tick;
                input.display_speed = speed;
                let (patches, _) = dashboard.plan(&input, false).unwrap();
                assert!(patches.iter().any(|patch| {
                    patch.node == 2 && patch.kind == AttributeKind::Visible && patch.value == visible.to_string()
                }));
            }
        }
    }

    #[test]
    fn x_dashboard_retry_restores_idle_without_playing_release() {
        let path = "gui_/tachometer/dual/tacho.bml";
        let rows = [
            "xgen_bg1", "xgen_bg2", "xgen_bg3",
            "indiBoostBar", "indiBoostMask1", "indiBoostMask2", "indiBoostMask3",
            "teamBoostBar", "teamBoostMask1", "teamBoostMask2", "teamBoostMask3",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            json!({"id":index+1, "kind":if index < 3 {"Play1SPanel"} else {"Graduation"},
                "attrs":[["name",name],["hudSourceTemplate",path],
                         ["visible", if matches!(index,1|2) {"false"} else {"true"}]]})
        })
        .collect::<Vec<_>>();
        let mut dashboard = Dashboard::bind(&json!({"nodes":rows}), Some(path), &[])
            .unwrap()
            .unwrap();
        let mut input = Input {
            frame_tick_ms: 17808,
            source_tick_ms: 17808,
            display_speed: 161.2,
            auto_charge_low_speed: 160.,
            ..Default::default()
        };
        assert_eq!(dashboard.plan(&input, false).unwrap().1[0].name, "xgen_bg2");

        dashboard.reset();
        input.frame_tick_ms = 10000;
        input.source_tick_ms = 10000;
        input.display_speed = 0.;
        let (patches, plays) = dashboard.plan(&input, false).unwrap();
        assert!(plays.is_empty());
        for (id, visible) in [(1, "true"), (2, "false"), (3, "false")] {
            assert!(patches.iter().any(|patch| {
                patch.node == id && patch.kind == AttributeKind::Visible && patch.value == visible
            }));
        }

        input.frame_tick_ms = 17808;
        input.source_tick_ms = 17808;
        input.display_speed = 161.2;
        assert_eq!(dashboard.plan(&input, false).unwrap().1[0].name, "xgen_bg2");
    }

    #[test]
    fn solo_plan_writes_dashboard_digits_once_and_skips_generic_digits() {
        use crate::presentation::{HudPresentation, HudTiming};
        use crate::{DisplayLayout, HudInput, HudStyle, OverlayNodes, PackNodes, RaceHud};
        let path = "gui_/tachometer/nine/tacho.bml";
        let nodes = ["kmh", "kmh2", "sideEffect"].into_iter().enumerate().map(|(i, name)| {
            json!({"id": i + 1, "attrs": [["name", name], ["hudSourceTemplate", path]]})
        }).collect::<Vec<_>>();
        let owner = Dashboard::bind(&json!({"nodes":nodes}), Some(path), &[])
            .unwrap()
            .unwrap();
        let mut hud = RaceHud::new(
            HudStyle::Modern,
            PackNodes {
                speed_text: Some(1),
                mq_gauge: Some(2),
                ..Default::default()
            },
            OverlayNodes::default(),
            vec![],
        );
        hud.bind_dashboard(owner);
        let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], true);
        let presentation = HudPresentation::new(HudTiming::default(), true, Default::default());
        let input = HudInput {
            speed_kmh: 5.,
            ..Default::default()
        };
        let sample = Input {
            display_speed: 89.9,
            auto_charge_low_speed: 80.,
            ..Default::default()
        };
        let first = hud
            .plan_solo_presented(input, &sample, &layout, presentation, Default::default())
            .unwrap();
        let speed = |patch: &&NodePatch| patch.node <= 2 && patch.kind == AttributeKind::Text;
        let digits: Vec<_> = first.patches.iter().filter(speed).collect();
        assert_eq!(digits.len(), 1);
        assert_eq!((digits[0].node, digits[0].value.as_str()), (2, "089"));
        let redraw = hud
            .plan_solo_presented(input, &sample, &layout, presentation, Default::default())
            .unwrap();
        assert!(!redraw.patches.iter().any(|patch| speed(&patch)));
        assert!(redraw.dashboard_plays.is_empty());
    }
}

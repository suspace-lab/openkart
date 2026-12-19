//! Bind the selected vehicle template to retained NativeUI node IDs.
use crate::{document::row_attr, tachometer::*, AttributeKind, NodePatch};
use serde_json::Value;
use std::collections::BTreeMap;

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
#[derive(Clone)]
pub struct Dashboard {
    owner: Owner,
    initial_owner: Owner,
    ids: BTreeMap<String, u32>,
    marker_bounds: BTreeMap<String, [f64; 8]>,
    panels: BTreeMap<String, u32>,
    panel_paint: BTreeMap<u32, PanelPaint>,
    last_boost: Option<u32>,
    last_tick: Option<u32>,
}
impl Dashboard {
    pub fn owns_boost(&self) -> bool {
        matches!(self.owner, Owner::Flat(_) | Owner::X(_))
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
            panels: panel_nodes,
            panel_paint,
            marker_bounds,
            initial_owner: owner.clone(),
            owner,
            ids,
            last_boost: None,
            last_tick: None,
        }))
    }

    pub(crate) fn reset(&mut self) {
        self.owner = self.initial_owner.clone();
        self.last_boost = None;
        self.last_tick = None;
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
            input.drain = Some(if matches!(self.owner, Owner::X(_)) {
                self.last_tick.unwrap_or(now)
            } else {
                now
            });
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
        let c = match &mut self.owner {
            Owner::Nine {state, themed_face} => {
                let mut c = state.update(&input)?;
                c.visibility.insert("transformerFaceBg".into(), *themed_face && state.side_effect_visible);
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
                if self.last_tick != Some(now) {
                    let duration = input.normal_booster.and_then(|(at, d)| {
                        let new = self.last_boost != Some(at);
                        self.last_boost = Some(at);
                        new.then_some(d)
                    });
                    t.update(now, now, input.animation_state, duration)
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
    fn nine_face_backing_tracks_transformation_only_on_themed_dashboards() {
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
            for (tick, speed, visible) in [(100, 160., false), (500, 160., themed), (516, 159., false)] {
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

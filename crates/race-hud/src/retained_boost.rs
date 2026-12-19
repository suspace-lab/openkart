//! Retained NativeUI bindings for the authored solo boost gauges.

use crate::document::row_attr;
use crate::orchestrator::{AttributeKind, NodePatch};
use crate::{update_gauge_pulse, BoostGaugeController};
use serde_json::Value;

pub const NINE_SOLO_TEMPLATE: &str = "stage_/speedIndiGame/boostGaugeNine.bml";
pub(crate) const TRANSFORMER_SOLO_TEMPLATE: &str = "stage_/speedIndiGame/boostGaugeTransformer.bml";
pub(crate) const BASE_SOLO_TEMPLATE: &str = "stage_/speedIndiGame/boostGauge.bml";

#[derive(Clone)]
pub struct RetainedNineBoost {
    gauge: u32,
    bar: u32,
    full: u32,
    offset: f32,
    width: f32,
    controller: BoostGaugeController,
}

impl RetainedNineBoost {
    pub fn bind(source: &Value, geometry: &[f64]) -> Result<Option<Self>, String> {
        Self::bind_template(source, NINE_SOLO_TEMPLATE, geometry)
    }

    pub fn bind_template(
        source: &Value,
        template: &str,
        geometry: &[f64],
    ) -> Result<Option<Self>, String> {
        if !matches!(
            template,
            NINE_SOLO_TEMPLATE | TRANSFORMER_SOLO_TEMPLATE | BASE_SOLO_TEMPLATE
        ) {
            return Err(format!(
                "Unsupported retained solo boost template: {template}"
            ));
        }
        let rows = source["nodes"].as_array().ok_or("Missing HUD nodes")?;
        let mut rows = rows
            .iter()
            .filter(|node| row_attr(node, "hudSourceTemplate") == Some(template))
            .peekable();
        if rows.peek().is_none() {
            return Ok(None);
        }
        let rows: Vec<_> = rows.collect();
        let id = |name| {
            rows.iter()
                .find(|node| row_attr(node, "name") == Some(name))
                .and_then(|node| node["id"].as_u64())
                .and_then(|id| u32::try_from(id).ok())
                .ok_or_else(|| format!("{template}: missing {name}"))
        };
        let gauge = id("gauge")?;
        let bar = id("bar")?;
        let bounds = |node| {
            openkart_native_ui::tree::decode_geometry_bounds(geometry, node)
                .ok_or_else(|| format!("{template}: invalid authored bounds for {node}"))
        };
        let [gauge_x, _, width, _] = bounds(gauge)?;
        let [bar_x, _, bar_width, _] = bounds(bar)?;
        Ok(Some(Self {
            gauge,
            bar,
            full: id("full")?,
            offset: gauge_x as f32 - bar_x as f32 - bar_width as f32 * 0.5,
            width: width as f32,
            controller: BoostGaugeController::default(),
        }))
    }

    pub(crate) fn nodes(&self) -> [u32; 3] {
        [self.gauge, self.bar, self.full]
    }

    pub fn reset(&mut self) {
        self.controller.reset();
    }

    pub fn patches(
        &mut self,
        tick: u32,
        ratio: f64,
        request_full: bool,
    ) -> Result<[NodePatch; 5], String> {
        if request_full {
            self.controller.request_main_full();
        }
        let frame = self.controller.main_frame(tick, ratio.clamp(0.0, 1.0))?;
        let (pulse, alpha) =
            update_gauge_pulse(self.controller.pulse, tick, frame.ratio, 0., "V1GenTacho")?;
        self.controller.pulse = pulse;
        let make = |node, kind, value| NodePatch { node, kind, value };
        let fill = crate::tachometer::scaled_ratio(frame.ratio, true);
        Ok([
            make(self.gauge, AttributeKind::FillX, fill.to_string()),
            make(
                self.bar,
                AttributeKind::OffsetX,
                (self.offset + self.width * fill).to_string(),
            ),
            make(
                self.bar,
                AttributeKind::Opacity,
                (f64::from(alpha) / 255.).to_string(),
            ),
            make(
                self.full,
                AttributeKind::Visible,
                frame.full_visible.to_string(),
            ),
            make(
                self.full,
                AttributeKind::Opacity,
                (f64::from(frame.full_alpha) / 255.).to_string(),
            ),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_selected_solo_template_can_supply_nodes() {
        let source = json!({"nodes": [
            {"id": 1, "attrs": [["name", "gauge"], ["hudSourceTemplate", NINE_SOLO_TEMPLATE]]}
        ]});
        assert!(
            RetainedNineBoost::bind_template(&source, BASE_SOLO_TEMPLATE, &[])
                .unwrap()
                .is_none()
        );
        assert!(RetainedNineBoost::bind_template(&source, "teamBoostGauge.bml", &[]).is_err());
    }

    #[test]
    fn nine_boost_clips_and_moves_the_authored_marker_then_clears_on_reset() {
        let nodes = ["gauge", "bar", "full"].iter().enumerate().map(|(i, name)| {
            json!({"id": i+1, "attrs": [["name", name], ["hudSourceTemplate", NINE_SOLO_TEMPLATE]]})
        }).collect::<Vec<_>>();
        let mut geometry = vec![0.0; 34];
        geometry[..5].copy_from_slice(&[1., 34., 10., 149., 14.]);
        geometry[17..22].copy_from_slice(&[2., 0., 6., 8., 19.]);
        let mut boost = RetainedNineBoost::bind(&json!({"nodes":nodes}), &geometry)
            .unwrap()
            .unwrap();
        let patches = boost.patches(100, 0.5, false).unwrap();
        assert_eq!(patches[0].value, "0.495");
        assert!((patches[1].value.parse::<f32>().unwrap() - (30. + 149. * 0.495)).abs() < 1e-3);
        assert_eq!(patches[3].value, "false");
        assert_eq!(boost.patches(200, 1., true).unwrap()[3].value, "true");
        assert_eq!(boost.patches(1200, 0., false).unwrap()[3].value, "false");
        boost.reset();
        assert_eq!(boost.patches(20, 0., false).unwrap()[1].value, "30");
    }
}

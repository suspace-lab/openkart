//! Retained team boost gauge for dashboards without an integrated team bar.
use super::{load_bml_xml, Client, HashMap, Value};
use openkart_native_ui::{
    host_tree::{set_xml_attr, xml_attr},
    tree::decode_geometry_bounds,
};
use openkart_race_hud::{
    document::row_attr,
    gauge::BoostGaugeFrame,
    tachometer::{scaled_ratio, Input},
};

pub(super) const ROOT: &str = "stage_/speedTeamGame";
const BASE: &str = "stage_/speedTeamGame/teamBoostGauge.bml";
const NINE: &str = "stage_/speedTeamGame/teamBoostGaugeNine.bml";
const TRANSFORMER: &str = "stage_/speedTeamGame/teamBoostGaugeTransformer.bml";
const NAME: &str = "mqBoostTeam";

fn template(tachometer: Option<&str>) -> Option<&'static str> {
    let path = tachometer.unwrap_or_default();
    let dashboard = path.strip_prefix("gui_/tachometer/");
    match dashboard.and_then(|path| path.strip_suffix("/tacho.bml")) {
        Some("dual" | "v1" | "v1_exceed" | "xun") => None,
        Some("nine" | "nine_lodi") => Some(NINE),
        _ if matches!(
            path.rsplit('/').next(),
            Some(
                "tachometer\u{c624}\u{d1a0}\u{bd07}.bml"
                    | "tachometer\u{b514}\u{c149}\u{d2f0}\u{cf58}.bml"
            )
        ) =>
        {
            Some(TRANSFORMER)
        }
        _ => Some(BASE),
    }
}

pub(super) fn window(
    client: &mut Client<'_>,
    tachometer: Option<&str>,
) -> Result<Option<Value>, String> {
    template(tachometer)
        .map(|path| {
            let (_, mut root) = load_bml_xml(client, &[path.into()])?
                .ok_or_else(|| format!("Missing team boost gauge {path}"))?;
            if xml_attr(&root, "name") != Some(NAME) {
                return Err(format!("Missing {NAME} in {path}"));
            }
            set_xml_attr(&mut root, "visible", "false");
            Ok(root)
        })
        .transpose()
}

pub(in crate::host::hud) struct Bindings {
    root: u32,
    gauge: u32,
    marker: u32,
    full: u32,
    width: f32,
    offset: f32,
}

impl Bindings {
    pub(super) fn bind(source: &Value, geometry: &[f64]) -> Result<Self, String> {
        let rows = source["nodes"].as_array().ok_or("Missing HUD nodes")?;
        let id = |name| {
            rows.iter()
                .find(|row| row_attr(row, "name") == Some(name))
                .and_then(|row| row["id"].as_u64())
                .and_then(|id| u32::try_from(id).ok())
                .ok_or_else(|| format!("Missing team boost gauge widget {name}"))
        };
        let root = id(NAME)?;
        let gauge = id("teamGauge")?;
        let marker = id("teamBar")?;
        let full = id("teamFull")?;
        let [gauge_left, _, width, _] =
            decode_geometry_bounds(geometry, gauge).ok_or("Invalid team gauge geometry")?;
        let [marker_left, _, marker_width, _] =
            decode_geometry_bounds(geometry, marker).ok_or("Invalid team marker geometry")?;
        Ok(Self {
            root,
            gauge,
            marker,
            full,
            width: width as f32,
            offset: (gauge_left - marker_left - marker_width * 0.5) as f32,
        })
    }

    pub(super) fn patch(
        &self,
        input: &Input,
        screen_visible: bool,
        pending: &mut HashMap<(u32, &'static str), String>,
    ) -> Result<(), String> {
        let visible = screen_visible && input.team_booster;
        pending.insert((self.root, "visible"), visible.to_string());
        if !visible {
            return Ok(());
        }
        let tick = input.frame_tick_ms;
        let frame =
            BoostGaugeFrame::from_team_settlement(tick, input.team_settled_at_ms, input.team_ratio);
        let fill = scaled_ratio(frame.ratio.clamp(0., 1.), true);
        let wave = openkart_race_hud::sine::native_sine((tick as f32 * 0.003) as f64)? as f32;
        let alpha = (wave.abs() * 255.) as u8;
        pending.insert((self.gauge, "hudFillX"), fill.to_string());
        pending.insert(
            (self.marker, "hudOffsetX"),
            (self.offset + self.width * fill).to_string(),
        );
        pending.insert(
            (self.marker, "hudOpacity"),
            (f64::from(alpha) / 255.).to_string(),
        );
        pending.insert((self.full, "visible"), frame.full_visible.to_string());
        pending.insert(
            (self.full, "hudOpacity"),
            (f64::from(frame.full_alpha) / 255.).to_string(),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_team_gauge_follows_the_confirmed_settlement_clock() -> Result<(), String> {
        let boost = Bindings {
            root: 1,
            gauge: 2,
            marker: 3,
            full: 4,
            width: 146.,
            offset: 40.,
        };
        let mut input = Input {
            frame_tick_ms: 100,
            team_booster: true,
            team_ratio: 0.5,
            ..Default::default()
        };
        let mut patches = HashMap::new();
        boost.patch(&input, true, &mut patches)?;
        assert_eq!(patches[&(1, "visible")], "true");
        assert_eq!(patches[&(2, "hudFillX")], "0.495");
        assert_eq!(patches[&(4, "visible")], "false");

        input.team_settled_at_ms = 100;
        input.frame_tick_ms = 350;
        input.team_ratio = 0.1;
        boost.patch(&input, true, &mut patches)?;
        assert_eq!(patches[&(4, "visible")], "true");
        assert_eq!(
            patches[&(2, "hudFillX")],
            scaled_ratio(0.75, true).to_string()
        );

        input.frame_tick_ms = 1100;
        boost.patch(&input, true, &mut patches)?;
        assert_eq!(patches[&(4, "visible")], "false");
        assert_eq!(
            patches[&(2, "hudFillX")],
            scaled_ratio(0.1, true).to_string()
        );

        input.team_booster = false;
        boost.patch(&input, true, &mut patches)?;
        assert_eq!(patches[&(1, "visible")], "false");
        Ok(())
    }

    #[test]
    #[ignore = "requires the original P3563 Data directory"]
    fn p3563_standalone_team_gauge_templates_contain_the_dynamic_panels() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("Missing P3563 Data")?;
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        for vehicle in [
            None,
            Some("gui_/tachometer/nine/tacho.bml"),
            Some("stage_/speedIndiGame/tachometer오토봇.bml"),
        ] {
            let mut root = window(&mut client, vehicle)?.ok_or("Expected standalone gauge")?;
            for name in ["teamGauge", "teamBar", "teamFull"] {
                let panel = openkart_native_ui::host_tree::find_xml_mut(&mut root, name)
                    .ok_or_else(|| format!("Missing {name} for {vehicle:?}"))?;
                let texture = xml_attr(panel, "texture").ok_or("Missing panel texture")?;
                let artwork = super::super::pack_image_candidates(
                    &[ROOT.into(), "stage_/common".into()],
                    texture,
                );
                assert!(client.find_ui(&artwork)?.is_some(), "Missing {texture}");
            }
        }
        assert!(window(&mut client, Some("gui_/tachometer/dual/tacho.bml"))?.is_none());
        Ok(())
    }
}

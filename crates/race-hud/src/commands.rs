//! Encode the ordered minimap, boost and NativeUI passes for the render port.
use crate::{scene::boost_rect, DisplayLayout};

pub fn emit_commands(
    target: u32,
    layout: &DisplayLayout,
    minimap: Option<(u32, [f64; 4])>,
    boost: Option<u32>,
    ui: Option<(u32, u32, u32)>,
    commands: &mut Vec<u32>,
) {
    let [width, height] = layout.physical.map(|v| v as u32);
    for (group_id, [left, top, w, h]) in minimap
        .into_iter()
        .chain(boost.map(|group| (group, boost_rect(layout))))
    {
        emit_scene(
            target,
            group_id,
            [width, height],
            [left, top, w, h],
            commands,
        );
    }
    if let Some((tree_id, version, barriers)) = ui {
        if version > 0 {
            for segment in 0..=barriers {
                let mut row = [0u32; 40];
                row[..6].copy_from_slice(&[17, target, tree_id, version, segment, 0]);
                commands.extend_from_slice(&row);
            }
        }
    }
}

pub fn emit_scene(
    target: u32,
    group: u32,
    [width, height]: [u32; 2],
    [left, top, w, h]: [f64; 4],
    commands: &mut Vec<u32>,
) {
    let vx = (left.round().max(0.0) as u32).min(width.saturating_sub(1));
    let vw = (w.round().max(1.0) as u32).min(width.saturating_sub(vx));
    let vh = (h.round().max(1.0) as u32).min(height);
    // Port target coordinates are bottom-up (y=0 at bottom).
    let vy = ((height as f64 - (top + h)).round().max(0.0) as u32).min(height.saturating_sub(vh));
    if vw > 0 && vh > 0 {
        let mut row = [0u32; 40];
        row[..10].copy_from_slice(&[18, target, group, vx, vy, vw, vh, 0, 0, 0]);
        commands.extend_from_slice(&row);
    }
}

pub fn emit_rider_portrait(
    target: u32,
    view: u32,
    [width, height]: [u32; 2],
    [left, top, w, h]: [f64; 4],
    commands: &mut Vec<u32>,
) {
    let x = left.round().max(0.) as u32;
    let y = (f64::from(height) - top - h).round().max(0.) as u32;
    let w = (w.round() as u32).min(width.saturating_sub(x));
    let h = (h.round() as u32).min(height.saturating_sub(y));
    if w == 0 || h == 0 {
        return;
    }
    // The port clears depth on the whole image. Earlier passes keep their color;
    // later NativeUI segments retain their authored order over the portrait.
    let mut clear = [0; 40];
    clear[..8].copy_from_slice(&[0, target, 2, 0, 0, 0, width, height]);
    commands.extend(clear);
    let mut draw = [0; 40];
    draw[..7].copy_from_slice(&[11, target, view, x, y, w, h]);
    commands.extend(draw);
}

/// Scene overlays that render above the world and before the retained tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "layer", rename_all = "camelCase")]
pub enum HudLayer {
    ClassicFinish,
    ClassicStart,
    Minimap,
    Boost,
    Portrait,
}

pub fn overlay_layers(instruments: bool, finish: bool, start: bool) -> Vec<HudLayer> {
    let mut layers = Vec::new();
    if finish {
        layers.push(HudLayer::ClassicFinish);
    }
    if start {
        layers.push(HudLayer::ClassicStart);
    }
    if instruments {
        layers.extend([
            HudLayer::Minimap,
            HudLayer::Boost,
            HudLayer::Portrait,
        ]);
    }
    layers
}

/// A native scene painted by a marker occupies the gap after its segment.
/// Absent scene handles leave the gap empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "layer", rename_all = "camelCase")]
pub enum RetainedLayer {
    Ui { segment: u32 },
    Panel { segment: u32 },
}

pub fn retained_layers(barriers: u32) -> impl Iterator<Item = RetainedLayer> {
    (0..barriers)
        .flat_map(|segment| {
            [
                RetainedLayer::Ui { segment },
                RetainedLayer::Panel { segment },
            ]
        })
        .chain([RetainedLayer::Ui { segment: barriers }])
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindOverviewDraw {
    /// Selected race time samples the track and trail.
    pub world_time_ms: f64,
    /// The authored mirror panel runs on the render clock during scrubbing.
    pub panel_time_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composition: Option<crate::rewind_overview::RewindOverviewComposition>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub enter: bool,
}

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedPaint {
    #[serde(flatten)]
    pub layer: RetainedLayer,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rewind_overview: Option<RewindOverviewDraw>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dashboard_panel: Option<DashboardPanelDraw>,
}

/// Annotate the actual NativeUI owner seam, keeping every segment in tree order.
pub fn retained_paint(
    barriers: &[u32],
    overview: Option<(u32, Option<RewindOverviewDraw>)>,
) -> Result<Vec<RetainedPaint>, &'static str> {
    let pairs = barriers.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Invalid NativeUI barrier pairs");
    }
    let count = pairs.len() as u32;
    let mut draw = None;
    if let Some((node, expected)) = overview {
        for (segment, pair) in pairs.enumerate().filter(|(_, pair)| pair[0] == node) {
            let sample = expected.as_ref().cloned().ok_or("Unexpected rewind overview barrier on a live frame")?;
            if pair[1] != 0 || draw.is_some() {
                return Err("Invalid rewind overview paint owner");
            }
            draw = Some((segment as u32, sample));
        }
        if expected.is_some() && draw.is_none() {
            return Err("Missing rewind overview barrier in the selected HUD frame");
        }
    }
    Ok(retained_layers(count)
        .map(|layer| RetainedPaint {
            rewind_overview: match (layer, draw.as_ref()) {
                (RetainedLayer::Panel { segment }, Some((owner, sample))) if *owner == segment => {
                    Some((*sample).clone())
                }
                _ => None,
            },
            dashboard_panel: None,
            layer,
        })
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PanelPass {
    ClearDepth,
    Draw,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardPanelDraw {
    pub node: u32,
    pub viewport: [f64; 4],
    pub clip: [f64; 4],
    pub source_size: [f64; 2],
    pub steps: Vec<PanelPass>,
}

pub fn dashboard_panel_draw(
    barrier: &openkart_native_ui::tree_paint::PaintBarrier,
    paint: crate::dashboard::PanelPaint,
    live: bool,
) -> DashboardPanelDraw {
    use openkart_native_ui::tree::Rect;
    let rect = |[x, y, w, h]: [f64; 4]| Rect { x, y, w, h };
    let overlap = rect(barrier.viewport).intersect(rect(barrier.clip));
    let mut steps = Vec::new();
    if live && overlap.w > 0. && overlap.h > 0. {
        if paint.clear_before {
            steps.push(PanelPass::ClearDepth);
        }
        steps.push(PanelPass::Draw);
        // The original generation compositor isolates the next panel even
        // when the template did not request an explicit clear after.
        steps.push(PanelPass::ClearDepth);
    }
    DashboardPanelDraw {
        node: barrier.node,
        viewport: barrier.viewport,
        clip: barrier.clip,
        source_size: barrier.source_size,
        steps,
    }
}

pub fn classic_action_rect(layout: &DisplayLayout) -> [f64; 4] {
    let [width, height] = layout.physical;
    let scale = (width / 800.).min(height / 600.);
    let w = 800. * scale;
    let h = 600. * scale;
    [(width - w) / 2., height - h, w, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_panels_interleave_and_stop_before_the_last_ui_segment() {
        use RetainedLayer::*;
        assert_eq!(
            retained_layers(2).collect::<Vec<_>>(),
            [
                Ui { segment: 0 },
                Panel { segment: 0 },
                Ui { segment: 1 },
                Panel { segment: 1 },
                Ui { segment: 2 },
            ]
        );
        assert_eq!(retained_layers(0).collect::<Vec<_>>(), [Ui { segment: 0 }]);
        assert_eq!(overlay_layers(false, true, false), [HudLayer::ClassicFinish]);
        assert_eq!(overlay_layers(false, false, true), [HudLayer::ClassicStart]);
    }

    #[test]
    fn rewind_overview_stays_inside_its_actual_tree_seam() {
        let sample = RewindOverviewDraw { world_time_ms: 4321.25, panel_time_ms: 8765, composition: None, enter: false };
        let expected = Some((5, Some(sample)));
        let order = retained_paint(&[1, 0, 5, 0, 9, 0], expected.clone()).unwrap();
        assert_eq!(order.iter().map(|step| step.layer).collect::<Vec<_>>(),
            retained_layers(3).collect::<Vec<_>>());
        assert_eq!(order.iter().position(|step| step.rewind_overview.is_some()), Some(3));
        assert_eq!(serde_json::to_value(&order[3]).unwrap(), serde_json::json!({
            "layer":"panel","segment":1,"rewindOverview":{"worldTimeMs":4321.25,"panelTimeMs":8765}
        }));
        assert!(retained_paint(&[1, 0, 9, 0], expected.clone()).is_err());
        assert!(retained_paint(&[5, 1], expected.clone()).is_err());
        assert!(retained_paint(&[5, 0, 5, 0], expected).is_err());
        assert!(retained_paint(&[5, 0], Some((5, None))).is_err());
        assert!(retained_paint(&[9, 0], Some((5, None))).unwrap()
            .iter().all(|step| step.rewind_overview.is_none()));
    }
}

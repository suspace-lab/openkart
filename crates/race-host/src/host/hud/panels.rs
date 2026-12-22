//! Play1S views occupy the paint barriers of their authored dashboard nodes.
use super::*;
use openkart_race_hud::{
    commands::{DashboardPanelDraw, PanelPass},
    dashboard::{panel_field_of_view, PanelPaint, PanelPlay},
    document::row_attr,
};

struct Panel {
    view: u32,
}
#[derive(Default)]
pub(super) struct Panels {
    views: BTreeMap<u32, Panel>,
    draws: BTreeMap<u32, DashboardPanelDraw>,
}
impl Panels {
    pub(super) fn load(
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        session: u32,
        source: &Value,
        path: Option<&str>,
        tree: u32,
        logical_size: [f64; 2],
    ) -> Result<Self, String> {
        let mut panels = Self::default();
        let Some(path) = path else { return Ok(panels) };
        let (directory, _) = path.rsplit_once('/').ok_or("Missing dashboard directory")?;
        let rows = source["nodes"].as_array().ok_or("Missing dashboard rows")?;
        let field_of_view = panel_field_of_view(rows, path);
        for row in rows.iter().filter(|r| {
            r["kind"] == "Play1SPanel" && row_attr(r, "hudSourceTemplate") == Some(path)
        }) {
            let result = Self::bind(
                renderer,
                client,
                session,
                directory,
                row,
                field_of_view,
                tree,
                logical_size,
            );
            match result {
                Ok((id, panel)) => {
                    panels.views.insert(id, panel);
                }
                Err(e) => {
                    panels.dispose(renderer);
                    return Err(format!("{path} Play1S: {e}"));
                }
            }
        }
        Ok(panels)
    }
    fn bind(
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        session: u32,
        dir: &str,
        row: &Value,
        field_of_view: u32,
        tree: u32,
        logical_size: [f64; 2],
    ) -> Result<(u32, Panel), String> {
        let attr = |k: &str| row_attr(row, k);
        let id = row["id"].as_u64().ok_or("Missing panel ID")? as u32;
        let name = attr("name").ok_or("Missing panel name")?.to_owned();
        let file = format!("{dir}/{}.1s", attr("scene").ok_or("Missing panel scene")?);
        let boolean = |k: &str| attr(k) == Some("true");
        let num = |k: &str, d: f64| {
            attr(k).map_or(Ok(d), |v| {
                v.parse::<f64>().map_err(|_| format!("Invalid {name} {k}"))
            })
        };
        let position = attr("defaultCameraPos")
            .ok_or("Missing panel camera")?
            .split_whitespace()
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let near = num("nearPlane", 1.)? as f32;
        let far = num("farPlane", 1000.)? as f32;
        let mut config = json!({"position":position,"stop":boolean("stop"),"loop":boolean("loop"),"playTickMs":num("playTick",0.)? as u32,"delayedPlayMs":num("delayedPlay",0.)? as u32,"near":near,"far":far,"fieldOfViewDegrees":field_of_view});
        let paint = PanelPaint::from_node(row);
        if paint.transformation_card {
            // Hidden transformation cards have no paint bounds yet. Query their
            // intrinsic NativeUI extent, including leftTopWH, before first playback.
            let [width, height] = logical_size;
            let rect = renderer
                .ui_tree_rectangle(tree, id, &[0., 0., width, height], "")
                .map_err(msg)?;
            let [_, _, w, h] = rect[..] else {
                return Err(format!("Invalid card rectangle for {name}"));
            };
            if !(w > 0. && h >= 1.) {
                return Err(format!("Invalid card size for {name}: {w} x {h}"));
            }
            let scale = -position.get(1).ok_or("Invalid panel position")? / 2.;
            let depth = far / (far - near);
            let mut projection = [0f32; 16];
            projection[0] = scale;
            projection[5] = (scale as f64 * w / h) as f32;
            projection[6] = -2. / (h as f32).trunc();
            projection[10] = depth;
            projection[11] = -depth * near;
            projection[14] = 1.;
            config["projection"] = json!(projection);
        }
        let view = scene::panel_view(renderer, client, session, &file, dir)?;
        if let Err(e) = renderer.panel_create(view, &config.to_string(), 0.) {
            let _ = renderer.remove_view(view);
            return Err(msg(e));
        }
        Ok((id, Panel { view }))
    }
    pub(super) fn advance(
        &self,
        renderer: &mut BevyRenderer,
        events: Vec<PanelPlay>,
        time: f64,
    ) -> Result<(), String> {
        for event in events {
            let panel = self
                .views
                .get(&event.node)
                .ok_or_else(|| format!("Missing dashboard panel {}", event.name))?;
            renderer
                .panel_command(
                    panel.view,
                    1,
                    time,
                    event.duration_ms as f64,
                    event.source_tick_ms as f64,
                )
                .map_err(msg)?;
        }
        for panel in self.views.values() {
            renderer
                .panel_command(panel.view, 0, time, 0., 0.)
                .map_err(msg)?
        }
        Ok(())
    }
    pub(super) fn reset(
        &self,
        renderer: &mut BevyRenderer,
        time: u32,
    ) -> Result<(), String> {
        for panel in self.views.values() {
            renderer
                .panel_command(panel.view, 3, f64::from(time), 0., 0.)
                .map_err(msg)?;
        }
        Ok(())
    }
    pub(super) fn prepare(
        &mut self,
        renderer: &mut BevyRenderer,
        tree: u32,
        version: u32,
        hud: &RaceHud,
    ) -> Result<(), String> {
        self.draws.clear();
        if self.views.is_empty() || version == 0 {
            return Ok(());
        }
        for (segment, draw) in renderer
            .hud_dashboard_panels(tree, version, hud)
            .map_err(msg)?
        {
            let panel = self
                .views
                .get(&draw.node)
                .ok_or("Missing dashboard panel view")?;
            if draw.steps.is_empty() {
                continue;
            }
            let [width, height] = draw.source_size;
            renderer
                .panel_prepare(panel.view, width, height)
                .map_err(msg)?;
            self.draws.insert(segment, draw);
        }
        Ok(())
    }
    pub(super) fn emit(
        &self,
        segment: u32,
        target: u32,
        layout: &DisplayLayout,
        commands: &mut Vec<u32>,
        floats: &mut Vec<f32>,
        semantics: &mut Vec<u8>,
    ) {
        let Some(plan) = self.draws.get(&segment) else {
            return;
        };
        Self::emit_panel(
            self.views[&plan.node].view,
            plan,
            target,
            layout,
            commands,
            floats,
            semantics,
        );
    }
    pub(super) fn emit_panel(
        view: u32,
        plan: &DashboardPanelDraw,
        target: u32,
        layout: &DisplayLayout,
        commands: &mut Vec<u32>,
        floats: &mut Vec<f32>,
        semantics: &mut Vec<u8>,
    ) {
        let [width, height] = layout.physical;
        let bottom_up = |[x, y, w, h]: [f64; 4]| {
            [
                x.round(),
                height - y.round() - h.round(),
                w.round(),
                h.round(),
            ]
        };
        let rect = |[x, y, w, h]: [f64; 4]| openkart_native_ui::tree::Rect { x, y, w, h };
        let viewport = bottom_up(plan.viewport);
        let clip = rect(bottom_up(plan.clip)).intersect(rect([0., 0., width, height]));
        let [left, bottom, w, h] = rect(viewport).intersect(clip).array();
        if w < 1. || h < 1. {
            return;
        }
        let mut draw = [0; 40];
        draw[..7].copy_from_slice(&[
            11,
            target,
            view,
            left as u32,
            bottom as u32,
            w as u32,
            h as u32,
        ]);
        if [left, bottom, w, h] != viewport {
            draw[7] = floats.len() as u32;
            draw[8] = 2;
            floats.extend(viewport.map(|value| value as f32));
            floats.extend([0., 1.]);
        }
        let mut clear = [0; 40];
        if clip.array() == [0., 0., width, height] {
            clear[..8].copy_from_slice(&[0, target, 2, 0, 0, 0, width as u32, height as u32]);
        } else {
            clear[..8].copy_from_slice(&[
                14,
                target,
                2,
                semantics.len() as u32,
                clip.x as u32,
                clip.y as u32,
                clip.w as u32,
                clip.h as u32,
            ]);
            semantics.extend(
                [0., 0., 0., 0., 0., 1.0_f64]
                    .into_iter()
                    .flat_map(f64::to_le_bytes),
            );
        }
        for step in &plan.steps {
            commands.extend(match step {
                PanelPass::ClearDepth => clear,
                PanelPass::Draw => draw,
            });
        }
    }
    pub(super) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        for panel in std::mem::take(&mut self.views).into_values() {
            let _ = renderer.panel_remove(panel.view);
            let _ = renderer.remove_view(panel.view);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cropped_barrier_keeps_original_scope_and_depth_clear_order() {
        let mut panels = Panels::default();
        panels.views.insert(2, Panel { view: 8 });
        panels.draws.insert(
            3,
            DashboardPanelDraw {
                node: 2,
                viewport: [750., 500., 100., 125.],
                clip: [700., 450., 100., 150.],
                source_size: [100., 125.],
                steps: vec![
                    PanelPass::ClearDepth,
                    PanelPass::Draw,
                    PanelPass::ClearDepth,
                ],
            },
        );
        let layout = DisplayLayout::from_metrics([800, 600], 1., [800., 600.], true);
        let mut commands = vec![];
        let mut floats = vec![0.; 4];
        let mut semantics = vec![];
        panels.emit(3, 4, &layout, &mut commands, &mut floats, &mut semantics);
        assert_eq!(commands.len(), 120);
        assert_eq!(&commands[40..49], &[11, 4, 8, 750, 0, 50, 100, 4, 2]);
        assert_eq!(&floats[4..], &[750., -25., 100., 125., 0., 1.]);
        assert_eq!(&commands[..8], &[14, 4, 2, 0, 700, 0, 100, 150]);
        assert_eq!(&commands[80..88], &commands[..8]);
        assert_eq!(semantics.len(), 48);
    }
}

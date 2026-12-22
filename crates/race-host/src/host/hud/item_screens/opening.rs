//! Opening grants use the current (type 2) slot, never the reserve frames.
use super::*;
use openkart_race_hud::{
    commands::{DashboardPanelDraw, PanelPass},
    slots::slot_layouts_with,
};

const SIDE: f64 = 128.;

#[derive(Default)]
pub(super) struct Opening {
    panel: Option<(u32, f64)>,
    started: Option<(u32, u32)>,
    pub(super) elapsed: Option<f64>,
}

impl Opening {
    pub(super) fn load(
        &mut self,
        r: &mut BevyRenderer,
        c: &mut Client<'_>,
        session: u32,
    ) -> Result<(), String> {
        let file = c
            .find_exact("item/slot/12thEngineEffect_Big.bml")?
            .ok_or("Missing current slot panel")?;
        let panel = read_pack_document(&file.bytes)?;
        let position = table_attr(&panel, "defaultCameraPos")
            .ok_or("Missing slot camera")?
            .split_whitespace()
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let scene = table_attr(&panel, "scene").ok_or("Missing slot scene")?;
        let config = json!({"position":position,"stop":false,"loop":false,"playTickMs":0,"delayedPlayMs":0,"near":1.,"far":1000.,"fieldOfViewDegrees":75});
        let (view, duration) =
            scene::timed_panel_view(r, c, session, &format!("item/slot/{scene}.1s"), "item/slot")?;
        if let Err(e) = r.panel_create(view, &config.to_string(), 0.) {
            let _ = r.remove_view(view);
            return Err(msg(e));
        }
        self.panel = Some((view, duration));
        Ok(())
    }

    pub(super) fn dispose(&mut self, r: &mut BevyRenderer) {
        if let Some((view, _)) = self.panel.take() {
            let _ = r.panel_remove(view);
            let _ = r.remove_view(view);
        }
    }

    // Sample the scheduled race clock so repeated and late baselines cannot
    // restart the animation. Only the first number can trigger the sound.
    pub(super) fn observe(&mut self, obs: &FrameObservation) -> bool {
        self.elapsed = None;
        let Some(at) = obs.countdown_start_ms else {
            return false;
        };
        if obs.phase != 1 || obs.countdown_step < 2 || obs.slots[0] < 0. || obs.time_ms < at {
            return false;
        }
        let elapsed = obs.time_ms - at;
        self.elapsed = Some(elapsed);
        let key = (obs.revision.generation, at as u32);
        self.started.replace(key) != Some(key) && obs.countdown_step == 2
    }
}

impl ItemScreens {
    pub(crate) fn emit_opening(
        &self,
        r: &mut BevyRenderer,
        hud: &HudRenderer,
        target: u32,
        count: u32,
        commands: &mut Vec<u32>,
        floats: &mut Vec<f32>,
        semantics: &mut Vec<u8>,
    ) -> Result<(), RuntimeError> {
        let (Some((view, duration)), Some(elapsed), Some(ui)) =
            (self.opening.panel, self.opening.elapsed, hud.ui.as_ref())
        else {
            return Ok(());
        };
        if elapsed >= duration || count == 0 {
            return Ok(());
        }
        let slot = slot_layouts_with(
            ui.hud.slot_style,
            ui.hud.slot_definitions,
            count as usize,
            None,
        )[0]
        .frame;
        let rect = Rect::new(
            slot.x + (slot.width - SIDE) / 2.,
            slot.y + (slot.height - SIDE) / 2.,
            SIDE,
            SIDE,
        );
        let viewport = ui.layout.project_rect(rect, 0.);
        let draw = DashboardPanelDraw {
            node: 0,
            viewport,
            clip: viewport,
            source_size: [SIDE; 2],
            steps: vec![
                PanelPass::ClearDepth,
                PanelPass::Draw,
                PanelPass::ClearDepth,
            ],
        };
        // The non-looping panel uses a local clock starting at zero.
        r.panel_command(view, 0, elapsed, 0., 0.)?;
        r.panel_prepare(view, SIDE, SIDE)?;
        panels::Panels::emit_panel(view, &draw, target, &ui.layout, commands, floats, semantics);
        Ok(())
    }
}

#[test]
fn opening_slot_requires_visible_grant_and_uses_the_countdown_clock() {
    let mut media = ItemMedia::default();
    let mut screens = ItemScreens::default();
    let mut obs = FrameObservation {
        phase: 1,
        countdown_step: 2,
        countdown_start_ms: Some(2000.),
        time_ms: 2320.,
        ..Default::default()
    };
    media.opening_slot = true;
    screens.observe(&mut media, &obs);
    assert!(screens.opening.elapsed.is_none());
    obs.slots[0] = 8.;
    media.spectator = true;
    screens.observe(&mut media, &obs);
    assert!(screens.opening.elapsed.is_none());
    media.spectator = false;
    media.opening_slot = false;
    screens.observe(&mut media, &obs);
    assert!(media.cues.is_empty());
    media.opening_slot = true;
    screens.observe(&mut media, &obs);
    screens.observe(&mut media, &obs);
    assert_eq!(screens.opening.elapsed, Some(320.));
    assert_eq!(media.cues, ["opening-slot"]);
    obs.countdown_step = 3;
    obs.time_ms = 3150.;
    let mut late = ItemScreens::default();
    late.observe(&mut media, &obs);
    assert_eq!(late.opening.elapsed, Some(1150.));
    assert_eq!(media.cues.len(), 1);
    obs.phase = 2;
    screens.observe(&mut media, &obs);
    assert!(screens.opening.elapsed.is_none());
}

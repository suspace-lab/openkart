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
        let (view, duration) = scene::timed_panel_view(
            r,
            c,
            session,
            &format!("item/slot/{scene}.1s"),
            &["item/slot".into()],
        )?;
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
}

impl ItemMedia {
    // A rebuilt panel resumes at the scheduled race time.
    pub(crate) fn opening_elapsed(&self, obs: &FrameObservation) -> Option<f64> {
        let at = obs.countdown_start_ms?;
        (self.opening_slot
            && !self.spectator
            && !obs.finished
            && !obs.reset_kart_action
            && obs.phase == 1
            && obs.countdown_step >= 2
            && obs.slots[0] >= 0.
            && obs.time_ms >= at)
            .then_some(obs.time_ms - at)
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
    let mut cue = crate::session::feed::OpeningCue::default();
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
    cue.observe(&mut media, &obs);
    screens.observe(&media, &obs);
    assert!(screens.opening.elapsed.is_none());
    obs.slots[0] = 8.;
    media.spectator = true;
    cue.observe(&mut media, &obs);
    screens.observe(&media, &obs);
    assert!(screens.opening.elapsed.is_none());
    media.spectator = false;
    media.opening_slot = false;
    cue.observe(&mut media, &obs);
    screens.observe(&media, &obs);
    assert!(media.cues.is_empty());
    media.opening_slot = true;
    cue.observe(&mut media, &obs);
    screens.observe(&media, &obs);
    cue.observe(&mut media, &obs);
    screens.observe(&media, &obs);
    assert_eq!(screens.opening.elapsed, Some(320.));
    assert_eq!(media.cues, ["opening-slot"]);
    obs.countdown_step = 3;
    obs.time_ms = 3150.;
    let mut late = ItemScreens::default();
    let mut rejoined = crate::session::feed::OpeningCue::default();
    rejoined.observe(&mut media, &obs);
    late.observe(&media, &obs);
    assert_eq!(late.opening.elapsed, Some(1150.));
    assert_eq!(media.cues.len(), 1);
    obs.phase = 2;
    cue.observe(&mut media, &obs);
    screens.observe(&media, &obs);
    assert!(screens.opening.elapsed.is_none());
}

#[test]
fn opening_sound_survives_screen_and_media_rebuild() {
    let mut obs = FrameObservation {
        phase: 1,
        countdown_step: 2,
        countdown_start_ms: Some(2000.),
        ..Default::default()
    };
    obs.slots[0] = 8.;
    // Each new subscription can hear the same grant on an identical clock.
    for _race in 0..2 {
        let mut cue = crate::session::feed::OpeningCue::default();
        // Repeated baseline, then a later baseline within the first number.
        for (step, count) in [(18, 1), (18, 0), (23, 0)] {
            obs.revision.simulation = step;
            obs.time_ms = 2000. + f64::from(step) * 16.;
            let mut media = ItemMedia::default();
            media.opening_slot = true;
            let mut screens = ItemScreens::default();
            cue.observe(&mut media, &obs);
            screens.observe(&media, &obs);
            assert_eq!(screens.opening.elapsed, Some(obs.time_ms - 2000.));
            assert_eq!(media.cues.len(), count);
            obs.revision.generation += 1;
        }
    }
}

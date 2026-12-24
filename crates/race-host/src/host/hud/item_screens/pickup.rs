//! One local pickup panel, sampled from the accepted race snapshot.
use super::*;

fn panel(layout: &DisplayLayout) -> [f64; 4] {
    // The 800 x 600 panel spans (368, 200)..(432, 264). Keep it centered
    // horizontally when the HUD canvas expands on wide screens.
    let unit = layout.canvas_height / 600.;
    let side = 64. * unit;
    layout.project_rect(
        Rect::new((layout.canvas_width - side) / 2., 200. * unit, side, side),
        0.,
    )
}

impl ItemScreens {
    pub(crate) fn emit_pickup(
        &self,
        hud: &HudRenderer,
        target: u32,
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) {
        let (Some(icon), Some(ui)) = (self.pickup, &hud.ui) else {
            return;
        };
        let Some(&image) = ui.pickup_images.get(&icon) else {
            return;
        };
        let [w, h] = ui.layout.physical;
        if let Some(quad) = openkart_native_ui::quads::encode(
            panel(&ui.layout),
            [1., 0., 0., 1., 0., 0.],
            [0., 0., 1., 1.],
            [1.; 4],
            [0., 0., w, h],
        ) {
            let mut row = [0; 40];
            row[..5].copy_from_slice(&[12, target, image, 1, bytes.len() as u32]);
            commands.extend(row);
            bytes.extend(quad);
        }
    }
}

#[test]
fn pickup_notice_tracks_the_local_driver_and_clears_on_reset() {
    let mut media = ItemMedia::default();
    let mut screens = ItemScreens::default();
    let mut obs = FrameObservation::default();
    media.view.pickups[0] = Some(7);
    media.focus = 1;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
    media.view.pickups[1] = Some(0);
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, Some(0));
    media.spectator = true;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
    media.spectator = false;
    screens.observe(&media, &obs);
    obs.finished = true;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
    obs.finished = false;
    screens.observe(&media, &obs);
    obs.reset_kart_action = true;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
}

#[test]
fn pickup_notice_scales_with_the_hud() {
    for (screen, dpi, logical, expected) in [
        ([800, 600], 1., [800., 600.], [368., 200., 64., 64.]),
        ([1920, 900], 1., [1024., 768.], [912., 300., 96., 96.]),
        ([1600, 1200], 2., [800., 600.], [736., 400., 128., 128.]),
        ([800, 800], 1., [800., 600.], [368., 300., 64., 64.]),
    ] {
        let layout = DisplayLayout::from_metrics(screen, dpi, logical, true);
        for (a, b) in panel(&layout).into_iter().zip(expected) {
            assert!((a - b).abs() < 1e-6, "{screen:?}: {a} != {b}");
        }
    }
}

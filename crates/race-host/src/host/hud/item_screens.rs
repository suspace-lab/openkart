//! Receiver-only item HUD. Cloud2 uses a Play1SPanel with an external
//! camera. Talisman panels are sprites selected by the accepted key sequence.
use super::*;
mod opening;
mod pickup;
use crate::assets::{read_pack_document, table_attr};
use crate::item_media::ItemMedia;
use openkart_rules::race_items::{Item, Talisman};

#[derive(Default)]
pub(crate) struct ItemScreens {
    opening: opening::Opening,
    pickup: Option<u8>,
    pub(crate) slot_lock: Option<openkart_race_hud::slots::SlotLockOverlay>,
    panels: [Option<u32>; 3],
    arrows: [[Option<u32>; 4]; 4],
    active: Option<(usize, u32)>,
    playing: Option<(usize, u32)>,
    talisman: Option<Talisman>,
    now: u32,
}
impl ItemScreens {
    pub(crate) fn load(
        &mut self,
        r: &mut BevyRenderer,
        c: &mut Client<'_>,
        session: u32,
        items: &ItemMedia,
    ) {
        if items.opening_slot && !items.spectator {
            if let Err(e) = self.opening.load(r, c, session) {
                eprintln!("opening slot panel: {e}");
            }
        }
        for name in items.models.keys() {
            if let Some(i) = Item::parse(name).and_then(Item::cloud_profile) {
                match cloud(r, c, session, i) {
                    Ok(view) => self.panels[i] = Some(view),
                    Err(e) => eprintln!("cloud2 panel {i}: {e}"),
                }
            }
        }
        if items.models.contains_key("talisman") {
            for (images, dir) in self.arrows.iter_mut().zip(["left", "right", "up", "down"]) {
                for (slot, suffix) in
                    images
                        .iter_mut()
                        .zip(["normal", "normal_big", "press", "press_big"])
                {
                    let path = format!("item/talisman/talisman_{dir}_{suffix}.png");
                    let Some(file) = c.find_exact(&path).ok().flatten() else {
                        continue;
                    };
                    let Ok(([w, h], pixels)) = decode_image(&path, &file.bytes) else {
                        continue;
                    };
                    *slot = r
                        .port_image(w, h, &[1001, 1001, 1006, 1006], &pixels, false)
                        .ok();
                }
            }
        }
    }
    pub(crate) fn observe(&mut self, items: &ItemMedia, obs: &FrameObservation) {
        let view = &items.view;
        if items.spectator || obs.finished || obs.reset_kart_action {
            self.reset();
            return;
        }
        if view.now < self.now {
            self.reset();
        }
        self.now = view.now;
        self.opening.elapsed = items.opening_elapsed(obs);
        self.pickup = view.pickups.get(items.focus).copied().flatten();
        self.slot_lock = view
            .slot_locks
            .get(items.focus)
            .copied()
            .flatten()
            .map(|lock| {
                use openkart_race_hud::slots::{LockArt, SlotLockOverlay};
                use openkart_rules::race_items::LockArt as Source;
                SlotLockOverlay {
                    art: match lock.art {
                        Source::Freeze => LockArt::Freeze,
                        Source::Pumpkin => LockArt::Pumpkin,
                        Source::Talisman => LockArt::Talisman,
                    },
                    covered: lock.covered,
                    opacity: lock.opacity,
                }
            });
        self.active = view.cloud_screen(items.focus);
        self.talisman = view.talismans.get(items.focus).copied().flatten();
    }
    pub(crate) fn reset(&mut self) {
        self.opening.elapsed = None;
        self.pickup = None;
        self.slot_lock = None;
        self.active = None;
        self.playing = None;
        self.talisman = None;
    }
    pub(crate) fn dispose(&mut self, r: &mut BevyRenderer) {
        self.opening.dispose(r);
        for view in self.panels.iter_mut().filter_map(Option::take) {
            let _ = r.panel_remove(view);
            let _ = r.remove_view(view);
        }
        for id in self.arrows.iter_mut().flatten().filter_map(Option::take) {
            let _ = r.port_remove(2, id);
        }
    }
    pub(crate) fn emit(
        &mut self,
        r: &mut BevyRenderer,
        target: u32,
        [w, h]: [u32; 2],
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) -> Result<(), RuntimeError> {
        let [width, height] = [w, h].map(f64::from);
        if let Some((i, at)) = self.active {
            if let Some(view) = self.panels[i] {
                if self.playing != self.active {
                    r.panel_command(view, 1, at.into(), 0., 0.)?;
                }
                r.panel_command(view, 0, self.now.into(), 0., 0.)?;
                // The panel camera only needs the aspect ratio. The port
                // viewport below spans the entire physical back buffer.
                let scale = (width.max(height) / 1024.).max(1.);
                r.panel_prepare(view, width / scale, height / scale)?;
                let mut clear = [0; 40];
                clear[..8].copy_from_slice(&[0, target, 2, 0, 0, 0, w, h]);
                let mut draw = [0; 40];
                draw[..7].copy_from_slice(&[11, target, view, 0, 0, w, h]);
                commands.extend(clear);
                commands.extend(draw);
                commands.extend(clear);
            }
        }
        self.playing = self.active;
        if let Some(t) = self.talisman {
            // item/talisman/uiEffect.bml, five centered panels with a big child.
            let scale = (width / 1024.).min(height / 768.);
            for (i, key) in t.keys.into_iter().enumerate() {
                let big = (usize::from(t.settled)..=usize::from(t.matched)).contains(&i);
                let pressed =
                    i < usize::from(t.matched) || (i == usize::from(t.matched) && t.wrong());
                let Some(image) =
                    self.arrows[key as usize][usize::from(big) + 2 * usize::from(pressed)]
                else {
                    continue;
                };
                let [x, y] = [
                    width * 0.5 + (i as f64 - 2.) * 154. * scale,
                    height * 0.5 - 165. * scale,
                ];
                let [a, b] = if big { [162., 248.] } else { [104., 160.] };
                if let Some(quad) = openkart_native_ui::quads::encode(
                    [-a / 2., -b / 2., a, b],
                    [scale, 0., 0., scale, x, y],
                    [0., 0., 1., 1.],
                    [1.; 4],
                    [0., 0., width, height],
                ) {
                    let mut row = [0; 40];
                    row[..5].copy_from_slice(&[12, target, image, 1, bytes.len() as u32]);
                    commands.extend(row);
                    bytes.extend(quad);
                }
            }
        }
        Ok(())
    }
}
fn cloud(r: &mut BevyRenderer, c: &mut Client<'_>, session: u32, i: usize) -> Result<u32, String> {
    let file = c
        .find_exact("item/cloud2/cloud2Effect.bml")?
        .ok_or("Missing cloud2Effect")?;
    let doc = read_pack_document(&file.bytes)?;
    let name = format!("cloud2Effect_{i}");
    let panel = doc["children"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|row| {
                row["name"] == "Play1SPanel" && table_attr(row, "name") == Some(name.as_str())
            })
        })
        .ok_or("Missing cloud panel")?;
    let position = table_attr(panel, "defaultCameraPos")
        .ok_or("Missing cloud camera")?
        .split_whitespace()
        .map(str::parse::<f32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let config = json!({"position":position,"stop":true,"loop":false,"playTickMs":0,"delayedPlayMs":0,"near":1.,"far":1000.,"fieldOfViewDegrees":75});
    let scene = table_attr(panel, "scene").ok_or("Missing cloud scene")?;
    let view = scene::panel_view(
        r,
        c,
        session,
        &format!("item/cloud2/{scene}.1s"),
        "item/cloud2",
    )?;
    if let Err(e) = r.panel_create(view, &config.to_string(), 0.) {
        let _ = r.remove_view(view);
        return Err(msg(e));
    }
    Ok(view)
}

#[test]
fn slot_lock_samples_only_the_focused_driver_and_clears_on_reset() {
    use openkart_rules::race_items::{LockArt, SlotLockView};
    let mut media = ItemMedia::default();
    let mut screens = ItemScreens::default();
    let obs = FrameObservation::default();
    media.view.slot_locks[1] = Some(SlotLockView {
        art: LockArt::Pumpkin,
        covered: [true; 3],
        opacity: 127,
    });
    screens.observe(&media, &obs);
    assert!(screens.slot_lock.is_none());
    media.focus = 1;
    screens.observe(&media, &obs);
    let lock = screens.slot_lock.unwrap();
    assert_eq!(lock.art, openkart_race_hud::slots::LockArt::Pumpkin);
    assert_eq!(lock.opacity, 127);
    media.spectator = true;
    screens.observe(&media, &obs);
    assert!(screens.slot_lock.is_none());
}

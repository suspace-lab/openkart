//! Pack-independent room controls and a persistent, single-page receipt.
use super::*;
use crate::host::hud::{RoomNotice, RoomNoticeAction};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct RoomOverlay {
    atlas: Option<u32>,
    font_unavailable: bool,
    labels: HashMap<String, (u32, f64)>,
    hover: Option<RoomNoticeAction>,
    pressed: Option<RoomNoticeAction>,
}

fn buttons(notice: RoomNotice) -> &'static [(RoomNoticeAction, f64, &'static str)] {
    use RoomNoticeAction::*;
    match notice {
        RoomNotice::Leave => &[
            (ConfirmLeave, -160., "ENTER  LEAVE"),
            (CancelLeave, 160., "ESC  STAY"),
        ],
        RoomNotice::Disconnected => &[(AcknowledgeDisconnect, 0., "ESC  EXIT")],
        _ => &[],
    }
}

fn button(x: f64, y: f64, offset: f64) -> [f64; 4] {
    [x + offset - 148., y + 10., 296., 60.]
}

pub(crate) fn hit(
    size: [u32; 2],
    notice: RoomNotice,
    [px, py]: [f64; 2],
) -> Option<RoomNoticeAction> {
    let [w, h, s] = layout(size);
    buttons(notice).iter().find_map(|&(action, offset, _)| {
        let [x, y, a, b] = button(w / 2., h / 2., offset);
        ((x..x + a).contains(&(px / s)) && (y..y + b).contains(&(py / s))).then_some(action)
    })
}

fn title(notice: RoomNotice) -> String {
    match notice {
        RoomNotice::Waiting => "WAITING FOR DRIVERS".into(),
        RoomNotice::WaitingForDrivers(seconds) => format!("WAITING FOR DRIVERS   {seconds} S"),
        RoomNotice::Leave => "LEAVE ROOM".into(),
        RoomNotice::Disconnected => "ROOM DISCONNECTED".into(),
    }
}

fn rewards(detail: &crate::ResultDetail) -> String {
    let mut text = String::new();
    if let Some(rp) = detail.rp {
        text.push_str(&format!("RP {rp}  "));
    }
    if let Some(lucci) = detail.lucci {
        text.push_str(&format!("LUCCI {lucci}"));
    }
    text
}

impl RoomOverlay {
    pub(crate) fn interaction(
        &mut self,
        hover: Option<RoomNoticeAction>,
        pressed: Option<RoomNoticeAction>,
    ) {
        self.hover = hover;
        self.pressed = pressed;
    }

    pub(crate) fn dispose(&mut self, renderer: &mut Gpu) {
        for id in self
            .atlas
            .take()
            .into_iter()
            .chain(self.labels.drain().map(|(_, (id, _))| id))
        {
            let _ = renderer.port_remove(2, id);
        }
    }

    pub(crate) fn emit(
        &mut self,
        renderer: &mut Gpu,
        target: u32,
        size: [u32; 2],
        room: &room::Results,
        notice: Option<RoomNotice>,
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) -> ResultGpu<()> {
        let receipt = !room.native_pages && room.page().is_some();
        if !receipt && notice.is_none() {
            return Ok(());
        }
        let atlas = match self.atlas {
            Some(id) => id,
            None => *self.atlas.insert(renderer.port_image(
                128,
                64,
                &[1001, 1001, 1003, 1003],
                &alphabet(),
                false,
            )?),
        };
        let [w, h, s] = layout(size);
        let (x, y) = (w / 2., h / 2.);
        let mut ui = Painter {
            atlas,
            target,
            s,
            clip: [0., 0., size[0].into(), size[1].into()],
            commands,
            bytes,
            batch: None,
        };
        if receipt {
            let font = std::cell::OnceCell::new();
            ui.rect([x - 600., y - 302., 1200., 604.], INK);
            ui.text(x - 560., y - 265., 4., "RESULTS", GOLD);
            ui.text(x + 345., y - 260., 3., "ESC TO EXIT", WHITE);
            for (i, row) in room.rows.iter().enumerate() {
                let top = y - 195. + i as f64 * 54.;
                let color = if room.slot == Some(row.slot) {
                    GOLD
                } else {
                    WHITE
                };
                if let Some(rank) = row.rank {
                    ui.text(x - 560., top, 3., &rank.to_string(), color);
                }
                if let Some(team) = row.team {
                    ui.text(x - 504., top, 3., &format!("T{team}"), CYAN);
                }
                let detail = room.details_by_seat.get(row.slot);
                let guild = detail.and_then(|d| d.guild.as_deref()).unwrap_or_default();
                let name = format!("{}  {}", row.name, guild);
                let name = name.trim().chars().take(48).collect::<String>();
                // Use system glyphs for player text. Keep a seat identifier on
                // stripped systems without a usable font.
                if !self.font_unavailable && !self.labels.contains_key(&name) && !name.is_empty() {
                    if let Some(font) = font.get_or_init(|| notice::system_font().ok()) {
                        let ([a, b], pixels) = notice::line(font, &name, 32.);
                        let id =
                            renderer.port_image(a, b, &[1001, 1001, 1006, 1006], &pixels, false)?;
                        self.labels
                            .insert(name.clone(), (id, f64::from(a) / f64::from(b)));
                    } else {
                        self.font_unavailable = true;
                        eprintln!("Room results: no system font, using bitmap seat labels");
                    }
                }
                if let Some(&(id, aspect)) = self.labels.get(&name) {
                    ui.image(
                        id,
                        [x - 440., top - 6., (34. * aspect).min(335.), 34.],
                        color,
                    );
                } else {
                    let safe: String = name
                        .to_ascii_uppercase()
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .take(14)
                        .collect();
                    ui.text(
                        x - 440.,
                        top,
                        3.,
                        &format!("P{} {safe}", row.slot + 1),
                        color,
                    );
                }
                ui.text(
                    x - 85.,
                    top,
                    3.,
                    &row.finish.map_or_else(|| "DNF".into(), clock),
                    color,
                );
                if let Some(detail) = detail {
                    ui.text(x + 144., top + 4., 2., &rewards(detail), CYAN);
                }
            }
            for (i, score) in room.scores.iter().enumerate() {
                ui.text(
                    x - 560. + i as f64 * 280.,
                    y + 242.,
                    3.,
                    &format!("T{}  {} PTS", score.team_id, score.points),
                    CYAN,
                );
            }
        }
        if let Some(notice) = notice {
            let controls = buttons(notice);
            ui.rect([x - 390., y - 94., 780., 188.], INK);
            ui.center(
                x,
                y - if controls.is_empty() { 14. } else { 56. },
                4.,
                &title(notice),
                WHITE,
            );
            for &(action, offset, label) in controls {
                let color = if self.pressed == Some(action) {
                    WHITE
                } else if self.hover == Some(action) {
                    GOLD
                } else {
                    CYAN
                };
                ui.rect(button(x, y, offset), color);
                ui.center(x + offset, y + 30., 3., label, INK);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RoomNotice::*;
    use RoomNoticeAction::*;

    #[test]
    fn ui_fallback_buttons_match_scaled_dialog_and_keyboard() {
        for size in [[1280, 720], [800, 600], [2560, 1080]] {
            let [w, h, s] = layout(size);
            let at =
                |notice, offset| hit(size, notice, [(w / 2. + offset) * s, (h / 2. + 36.) * s]);
            assert_eq!(at(Leave, -160.), Some(ConfirmLeave));
            assert_eq!(at(Leave, 160.), Some(CancelLeave));
            assert_eq!(at(Leave, 0.), None);
            assert_eq!(at(Disconnected, 0.), Some(AcknowledgeDisconnect));
            assert_eq!(at(Waiting, 0.), None);
            assert_eq!(at(WaitingForDrivers(14), 0.), None);
        }
        assert!(title(WaitingForDrivers(14)).contains("14"));
        assert_eq!(
            rewards(&crate::ResultDetail {
                rp: Some(0),
                lucci: Some(25),
                guild: None
            }),
            "RP 0  LUCCI 25"
        );
    }
}

#[test]
#[ignore = "requires a desktop GPU"]
fn ui_fallback_submits_dialog_and_dnf_receipt_without_pack_art() -> ResultGpu<()> {
    use openkart_race_engine::{
        race_display_handoff::NormalRaceDisplay, race_frame_presentation::FramePass,
    };
    let size = [960, 540];
    let mut renderer = pollster::block_on(Gpu::offscreen(size, true))?;
    let target = renderer.port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &[], true)?;
    let mut overlay = RoomOverlay::default();
    let mut room = room::Results::default();
    for notice in [
        Some(RoomNotice::WaitingForDrivers(12)),
        Some(RoomNotice::Leave),
        Some(RoomNotice::Disconnected),
        None,
    ] {
        if notice.is_none() {
            room.rows = (0..8)
                .map(|slot| room::Row {
                    slot,
                    name: format!("Rider {slot}"),
                    team: Some(1),
                    rank: (slot < 7).then_some(slot as u8 + 1),
                    finish: (slot < 7).then_some(60000. + slot as f64),
                })
                .collect();
            room.slot = Some(7);
            room.scores.push(crate::TeamScore {
                team_id: 1,
                points: 24,
                best_rank: Some(1),
            });
        }
        let mut commands = FramePass::Clear.port_row(target, 0, size).unwrap().to_vec();
        let mut bytes = Vec::new();
        overlay.emit(
            &mut renderer,
            target,
            size,
            &room,
            notice,
            &mut commands,
            &mut bytes,
        )?;
        assert!(commands.len() > 40 && !bytes.is_empty());
        renderer.port_frame(
            0.,
            &commands,
            &NormalRaceDisplay::CLEAR_RGBA,
            &bytes,
            target,
            &[],
            4, // Offscreen submission, as in WorldScene.
        )?;
    }
    overlay.dispose(&mut renderer);
    renderer.port_remove(2, target)?;
    Ok(())
}

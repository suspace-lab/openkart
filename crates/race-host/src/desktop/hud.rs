//! NativeUI quads with a procedural bitmap alphabet and a cached route.
use super::*;
pub(crate) mod room_overlay;
use crate::host::FrameObservation;
use openkart_race_engine::RuntimeError;
type Gpu = BevyRenderer;
type ResultGpu<T> = Result<T, RuntimeError>;
use openkart_content::SceneData;
use openkart_native_ui::quads;
pub(crate) const MENU: [PauseIntent; 3] =
    [PauseIntent::Resume, PauseIntent::Retry, PauseIntent::Leave];
const INK: [f64; 4] = [0.035, 0.08, 0.16, 0.91];
const GOLD: [f64; 4] = [1., 0.83, 0.16, 1.];
const WHITE: [f64; 4] = [1.; 4];
const CYAN: [f64; 4] = [0.29, 0.94, 1., 1.];
const MAP: usize = 384;

struct Projection {
    center: [f64; 2],
    side: f64,
}
impl Projection {
    fn new([(x0, x1), (z0, z1)]: [(f64, f64); 2]) -> ResultGpu<Self> {
        let side = 1.1 * (x1 - x0).max(z1 - z0);
        if side <= 0. || !side.is_finite() {
            return Err("Invalid minimap extent".into());
        }
        Ok(Self {
            center: [(x0 + x1) * 0.5, (z0 + z1) * 0.5],
            side,
        })
    }
    fn project(&self, [x, _, z]: [f64; 3]) -> [f64; 2] {
        std::array::from_fn(|i| 0.5 + ([x, z][i] - self.center[i]) / self.side)
    }
    fn route(&self, lines: Vec<Vec<[f64; 3]>>) -> Vec<u8> {
        let mut pixels = vec![0; MAP * MAP * 4];
        for line in lines {
            for pair in line.windows(2) {
                let [x, y] = self.project(pair[0]);
                let [u, v] = self.project(pair[1]);
                let steps = ((x - u).hypot(y - v) * MAP as f64)
                    .ceil()
                    .clamp(1., 2. * MAP as f64) as i32;
                for step in 0..=steps {
                    let t = f64::from(step) / f64::from(steps);
                    let px = ((x + (u - x) * t) * MAP as f64) as i32;
                    let py = ((y + (v - y) * t) * MAP as f64) as i32;
                    for j in py - 4..=py + 4 {
                        for i in px - 4..=px + 4 {
                            if (0..MAP as i32).contains(&i) && (0..MAP as i32).contains(&j) {
                                let at = (j as usize * MAP + i as usize) * 4;
                                pixels[at..at + 4].fill(255);
                            }
                        }
                    }
                }
            }
        }
        pixels
    }
}

#[derive(Debug, PartialEq, Default)]
pub(crate) enum Standing {
    #[default]
    Pending,
    Local(Vec<Option<u8>>),
    Projected(Option<u8>),
}

pub(crate) struct Hud {
    map: Projection,
    route: Vec<u8>,
    atlas: Option<u32>,
    line: Option<u32>,
    minimap: Option<u32>,
    preview: Option<u32>,
    pub(crate) focus: Option<PauseIntent>,
    pub(crate) ranks: Vec<Option<u32>>,
    pub(crate) focus_slot: usize,
    pub(crate) replay: bool,
    pub(crate) room_peers: Vec<[f64; 3]>,
}
impl Hud {
    pub(crate) fn new(c: &crate::content::StaticRace) -> ResultGpu<Self> {
        let map = Projection::new(c.inputs.course.road_bounds_xz())?;
        Self::with_map(map, c.lines())
    }
    pub(crate) fn from_lines(lines: Vec<Vec<[f64; 3]>>) -> ResultGpu<Self> {
        let bounds = [0, 2].map(|i| {
            lines
                .iter()
                .flatten()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v[i]), hi.max(v[i]))
                })
        });
        Self::with_map(Projection::new(bounds)?, lines)
    }
    fn with_map(map: Projection, lines: Vec<Vec<[f64; 3]>>) -> ResultGpu<Self> {
        let route = map.route(lines);
        Ok(Self {
            map,
            route,
            atlas: None,
            line: None,
            minimap: None,
            preview: None,
            focus: None,
            ranks: Vec::new(),
            focus_slot: 0,
            replay: false,
            room_peers: Vec::new(),
        })
    }
    pub(crate) fn upload(
        &mut self,
        g: &mut Gpu,
        data: Option<&SceneData>,
        allocated: &mut impl FnMut() -> ResultGpu<()>,
    ) -> ResultGpu<()> {
        let mut image = |slot: &mut Option<u32>, w, h, bytes: &[u8]| {
            *slot = Some(g.port_image(w, h, &[1001, 1001, 1003, 1003], bytes, false)?);
            allocated()
        };
        image(&mut self.atlas, 128, 64, &alphabet())?;
        image(&mut self.line, MAP as u32, MAP as u32, &self.route)?;
        let Some(data) = data else { return Ok(()) };
        for (slot, img) in [
            (&mut self.minimap, &data.minimap),
            (&mut self.preview, &data.preview),
        ] {
            if let Some(i) = img {
                image(slot, i.width, i.height, &i.rgba)?
            }
        }
        Ok(())
    }
    pub(crate) fn dispose(&mut self, g: &mut Gpu) {
        for slot in [
            &mut self.atlas,
            &mut self.line,
            &mut self.minimap,
            &mut self.preview,
        ] {
            if let Some(id) = slot.take() {
                let _ = g.port_remove(2, id);
            }
        }
    }
    pub(crate) fn hit(&self, size: [u32; 2], [x, y]: [f64; 2]) -> Option<PauseIntent> {
        let [w, h, s] = layout(size);
        let x = x / s - w / 2.;
        let y = y / s - h / 2.;
        MENU.into_iter().enumerate().find_map(|(i, m)| {
            (x.abs() <= 126. && (y - i as f64 * 58. + 20.).abs() <= 24.).then_some(m)
        })
    }
    pub(crate) fn draw(
        &self,
        size: [u32; 2],
        target: u32,
        obs: &FrameObservation,
        hud: openkart_race_hud::presentation::HudPresentation,
        laps: u32,
        standing: &Standing,
        local: &[crate::RolloutFrame],
        player: Option<usize>,
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) -> ResultGpu<()> {
        let [w, h, s] = if player.is_some() {
            // Give each driver readable instruments on a narrow half-window.
            let [w, h] = size.map(f64::from);
            let scale = (w / 880.).min(h / 720.);
            [w / scale, h / scale, scale]
        } else {
            layout(size)
        };
        let atlas = self.atlas.ok_or("Missing content glyphs")?;
        let mut ui = Painter {
            atlas,
            target,
            s,
            clip: [0., 0., size[0].into(), size[1].into()],
            commands,
            bytes,
            batch: None,
        };
        if let Some(slot) = player {
            let color = if slot == 0 { GOLD } else { CYAN };
            ui.rect([if slot == 0 { w - 3. } else { 0. }, 0., 3., h], INK);
            ui.rect([28., h - 106., 118., 78.], INK);
            ui.text(52., h - 88., 6., if slot == 0 { "P1" } else { "P2" }, color);
            if let Some(ms) = local[slot].finish_ms {
                ui.rect([28., 26., 424., 76.], INK);
                ui.text(48., 50., 4., &format!("FINISH {}", clock(ms)), color);
                ui.rect([28., 102., 424., 48.], INK);
                ui.text(48., 112., 3., "ESC PAUSES BOTH", WHITE);
                return Ok(());
            }
        }
        let input = obs.hud_input(hud, laps);
        let time = clock(input.results.map_or(input.elapsed_ms, |r| r.finish_ms));
        // The shared pause/results layer has no focused driver.
        if hud.screen_visible && (player.is_some() || local.len() != 2) {
            ui.rect([28., 26., 250., 102.], INK);
            ui.rect([28., 26., 6., 102.], CYAN);
            ui.text(52., 42., 3., "LAP", CYAN);
            ui.text(
                120.,
                40.,
                4.,
                &format!(
                    "{}/{}",
                    input.lap.clamp(1, input.total_laps),
                    input.total_laps
                ),
                WHITE,
            );
            ui.text(52., 86., 3., &time, WHITE);
            ui.rect([w - 230., 26., 202., 202.], INK);
            let map = [w - 224., 32., 190., 190.];
            if let Some(id) = self.minimap {
                ui.image(id, map, WHITE)
            }
            if let Some(id) = self.line {
                ui.image(id, map, CYAN)
            }
            let mut marker = |position, radius, color| {
                let [x, y] = self.map.project(position);
                let x = map[0] + x.clamp(0., 1.) * map[2];
                let y = map[1] + y.clamp(0., 1.) * map[3];
                let square = |r| [x - r, y - r, 2. * r, 2. * r];
                ui.rect(square(radius + 3.), INK);
                ui.rect(square(radius), color);
            };
            // A larger outline keeps both colours visible at the same pixel.
            for (i, peer) in local.iter().enumerate() {
                if i != player.unwrap_or(0) {
                    marker(peer.position, 12., WHITE);
                }
            }
            for &position in &self.room_peers {
                marker(position, 12., WHITE);
            }
            marker(obs.position, 6., GOLD);
            // Other field sizes still have only one focused HUD.
            for (i, peer) in local
                .iter()
                .enumerate()
                .skip(1)
                .filter(|_| player.is_none())
            {
                let y = h - 82. - 52. * (i - 1) as f64;
                ui.rect([28., y, 354., 46.], INK);
                ui.text(48., y + 12., 3., &format!("P{}", i + 1), WHITE);
                let status = match peer.finish_ms {
                    Some(ms) => clock(ms),
                    None => format!(
                        "LAP {}/{}  {} KM/H",
                        peer.lap.clamp(1, laps),
                        laps,
                        openkart_race_hud::format_speed_text(peer.speed_kmh)
                    ),
                };
                ui.text(104., y + 16., 2., &status, CYAN);
            }
            let empty = [0.27, 0.37, 0.48, 1.];
            ui.rect([w - 270., h - 152., 242., 124.], INK);
            ui.text(
                w - 248.,
                h - 137.,
                6.,
                &openkart_race_hud::format_speed_text(input.speed_kmh),
                WHITE,
            );
            ui.text(w - 102., h - 112., 2., "KM/H", CYAN);
            // Pending charge is already part of the driver's gauge. Only a
            // settled, usable nitro belongs in the inventory row.
            ui.rect([w - 248., h - 82., 198., 8.], empty);
            if input.gauge_ratio > 0. {
                ui.rect([w - 248., h - 82., 198. * input.gauge_ratio, 8.], CYAN);
            }
            if obs.dashboard.team_booster {
                ui.text(w - 248., h - 72., 1., "TEAM", GOLD);
                ui.rect([w - 219., h - 71., 169., 5.], empty);
                if obs.dashboard.team_ratio > 0. {
                    ui.rect(
                        [w - 219., h - 71., 169. * obs.dashboard.team_ratio, 5.],
                        GOLD,
                    );
                }
            }
            ui.text(w - 248., h - 59., 2., "BOOST", CYAN);
            let slots = openkart_race_hud::touch::nitro_slots(
                input.slots.into_iter().zip(input.slot_disabled),
            );
            for (i, available) in slots.into_iter().take(input.slot_count).enumerate() {
                ui.rect(
                    [w - 170. + i as f64 * 42., h - 60., 34., 16.],
                    if obs.dashboard.team_booster && input.slots[i] == 14. && !input.slot_disabled[i] {
                        CYAN
                    } else if available {
                        GOLD
                    } else {
                        empty
                    },
                );
            }
            if !hud.pause_menu_visible {
                let cue = if obs.wrong_way_since.is_some() {
                    Some(("WRONG WAY", GOLD))
                } else if obs.small_boost_ready == Some(true) {
                    Some(("MINI READY", CYAN))
                } else if obs.booster_state == 4 {
                    Some(("TEAM BOOST", CYAN))
                } else if obs.booster_state != 0 {
                    Some(("BOOST", GOLD))
                } else {
                    None
                };
                if let Some((label, color)) = cue {
                    ui.rect([w / 2. - 120., 94., 240., 48.], INK);
                    ui.center(w / 2., 108., 3., label, color);
                }
                if obs.dashboard.draft_on && !obs.finished && !hud.timing.paused {
                    ui.rect([w - 148., h - 190., 120., 32.], INK);
                    ui.center(w - 88., h - 182., 2., "DRAFT", CYAN);
                }
            }
        }
        if !hud.pause_menu_visible && (hud.screen_visible || hud.finish.is_some()) {
            let split;
            let ranks = if player.is_some() {
                split =
                    crate::host::hud::ParticipantProgress::grid_ranks(local, 0, None, [false; 8]);
                &split
            } else {
                &self.ranks
            };
            if ranks.len() > 1 {
                let mut order: Vec<_> = ranks.iter().copied().enumerate().collect();
                order.sort_by_key(|(_, rank)| rank.unwrap_or(u32::MAX));
                for (index, (slot, rank)) in order.into_iter().enumerate() {
                    let y = 154. + index as f64 * 36.;
                    let color = if slot == player.unwrap_or(self.focus_slot) {
                        GOLD
                    } else {
                        WHITE
                    };
                    let name = if self.replay && slot > 0 {
                        format!("G{slot}")
                    } else {
                        format!("P{}", slot + 1)
                    };
                    let place = rank.map_or_else(|| "DNF".into(), |v| v.to_string());
                    ui.rect([28., y - 8., 148., 34.], INK);
                    ui.text(40., y, 3., &name, color);
                    ui.text(106., y, 3., &place, color);
                }
            }
        }
        let x = w / 2.;
        let y = h / 2.;
        if hud.pause_menu_visible {
            ui.rect([x - 188., y - 152., 376., 320.], INK);
            ui.center(x, y - 122., 5., "PAUSED", GOLD);
            for (i, label) in ["RESUME", "RETRY", "LEAVE"].into_iter().enumerate() {
                let cy = y + i as f64 * 58. - 20.;
                let active = self.focus == Some(MENU[i]);
                ui.rect(
                    [x - 126., cy - 24., 252., 48.],
                    if active { CYAN } else { [0.12, 0.22, 0.34, 1.] },
                );
                ui.center(x, cy - 10., 3., label, if active { INK } else { WHITE });
            }
        } else if let Some(finish) = hud.finish.filter(|_| !local.is_empty()) {
            let Standing::Local(ranks) = standing else {
                return Ok(());
            };
            let top = y - 84. - 25. * local.len() as f64;
            ui.rect([x - 276., top, 552., (y - top) * 2.], INK);
            ui.rect([x - 276., top, 552., 6.], GOLD);
            ui.center(x, top + 30., 5., "RESULTS", GOLD);
            for (i, f) in local.iter().enumerate() {
                let row = top + 94. + 50. * i as f64;
                ui.text(
                    x - 224.,
                    row,
                    3.,
                    &format!("P{}", i + 1),
                    if i == 0 { GOLD } else { WHITE },
                );
                let status = f.finish_ms.map_or_else(|| "RACING".into(), clock);
                ui.text(x - 136., row, 3., &status, WHITE);
                if let Some(rank) = ranks[i] {
                    ui.text(x + 112., row, 3., &format!("RANK {rank}"), CYAN);
                }
            }
            if finish.lifecycle_complete {
                ui.center(x, 2. * y - top - 46., 2., "ENTER RETRY   ESC EXIT", CYAN);
            }
        } else if let Some(finish) = hud.finish {
            ui.rect([x - 276., y - 145., 552., 290.], INK);
            ui.rect([x - 276., y - 145., 552., 6.], GOLD);
            // The finish animation can precede a result. Only a settled
            // frame without a personal time means the driver did not finish.
            if finish.lifecycle_complete && finish.results.is_none() {
                ui.center(x, y - 27., 7., "DNF", GOLD);
            } else {
                ui.center(x, y - 109., 5., "FINISH", GOLD);
                ui.center(x, y - 27., 7., &time, WHITE);
                if let Standing::Projected(Some(rank)) = standing {
                    ui.center(x, y + 51., 3., &format!("RANK {rank}"), CYAN);
                } else if let Some(result) = finish.results.filter(|r| r.whole_race_best_ms > 0.) {
                    let label = if finish.record_at_ms.is_some() {
                        "NEW BEST"
                    } else {
                        "BEST"
                    };
                    ui.center(
                        x,
                        y + 51.,
                        3.,
                        &format!("{label} {}", clock(result.whole_race_best_ms)),
                        CYAN,
                    );
                }
            }
            if finish.lifecycle_complete {
                let prompt = if matches!(standing, Standing::Projected(_)) {
                    "ESC EXIT"
                } else {
                    "ENTER RETRY   ESC EXIT"
                };
                ui.center(x, y + 93., 2., prompt, CYAN)
            }
            if let Some(id) = self.preview {
                ui.image(id, [28., h - 155., 208., 127.], WHITE)
            }
        } else if hud.screen_visible && hud.timing.countdown.visible {
            ui.rect([x - 52., 100., 104., 112.], INK);
            ui.center(
                x,
                117.,
                11.,
                &hud.timing.countdown.seconds_remaining.to_string(),
                GOLD,
            );
        }
        Ok(())
    }
}

fn layout([w, h]: [u32; 2]) -> [f64; 3] {
    let s = (w as f64 / 1280.).min(h as f64 / 720.);
    [w as f64 / s, h as f64 / s, s]
}
fn clock(ms: f64) -> String {
    let n = ms as u64;
    format!("{:02}:{:02}.{:03}", n / 60000, n / 1000 % 60, n % 1000)
}
struct Painter<'a> {
    atlas: u32,
    target: u32,
    s: f64,
    clip: [f64; 4],
    commands: &'a mut Vec<u32>,
    bytes: &'a mut Vec<u8>,
    batch: Option<usize>,
}
impl Painter<'_> {
    fn quad(&mut self, id: u32, rect: [f64; 4], uv: [f64; 4], color: [f64; 4]) {
        let Some(quad) = quads::encode(
            rect.map(|v| v * self.s),
            [1., 0., 0., 1., 0., 0.],
            uv,
            color,
            self.clip,
        ) else {
            return;
        };
        if !self.batch.is_some_and(|i| {
            self.commands[i + 2] == id && self.commands[i + 3] < quads::CAPACITY as u32
        }) {
            self.batch = Some(self.commands.len());
            let mut row = [0; 40];
            row[..5].copy_from_slice(&[12, self.target, id, 0, self.bytes.len() as u32]);
            self.commands.extend(row);
        }
        self.commands[self.batch.unwrap() + 3] += 1;
        self.bytes.extend(quad);
    }
    fn image(&mut self, id: u32, r: [f64; 4], c: [f64; 4]) {
        self.quad(id, r, [0., 0., 1., 1.], c)
    }
    fn rect(&mut self, r: [f64; 4], c: [f64; 4]) {
        self.quad(self.atlas, r, [0., 0., 0.02, 0.04], c)
    }
    fn center(&mut self, x: f64, y: f64, s: f64, t: &str, c: [f64; 4]) {
        self.text(x - (t.len() as f64 * 6. - 1.) * s * 0.5, y, s, t, c)
    }
    fn text(&mut self, x: f64, y: f64, s: f64, t: &str, c: [f64; 4]) {
        for (i, b) in t.bytes().enumerate() {
            if b == b' ' {
                continue;
            }
            let u = f64::from(b % 16) * 8.;
            let v = f64::from(b / 16) * 8.;
            self.quad(
                self.atlas,
                [x + i as f64 * s * 6., y, s * 5., s * 7.],
                [u / 128., v / 64., (u + 5.) / 128., (v + 7.) / 64.],
                c,
            );
        }
    }
}
fn alphabet() -> Vec<u8> {
    let mut pixels = vec![0; 128 * 64 * 4];
    for (b, rows) in [
        (0, [31; 7]),
        (b'0', [14, 17, 19, 21, 25, 17, 14]),
        (b'1', [4, 12, 4, 4, 4, 4, 14]),
        (b'2', [14, 17, 1, 2, 4, 8, 31]),
        (b'3', [30, 1, 1, 14, 1, 1, 30]),
        (b'4', [2, 6, 10, 18, 31, 2, 2]),
        (b'5', [31, 16, 16, 30, 1, 1, 30]),
        (b'6', [14, 16, 16, 30, 17, 17, 14]),
        (b'7', [31, 1, 2, 4, 8, 8, 8]),
        (b'8', [14, 17, 17, 14, 17, 17, 14]),
        (b'9', [14, 17, 17, 15, 1, 1, 14]),
        (b'/', [1, 1, 2, 4, 8, 16, 16]),
        (b':', [0, 4, 4, 0, 4, 4, 0]),
        (b'.', [0, 0, 0, 0, 0, 6, 6]),
        (b'A', [14, 17, 17, 31, 17, 17, 17]),
        (b'B', [30, 17, 17, 30, 17, 17, 30]),
        (b'C', [15, 16, 16, 16, 16, 16, 15]),
        (b'D', [30, 17, 17, 17, 17, 17, 30]),
        (b'E', [31, 16, 16, 30, 16, 16, 31]),
        (b'F', [31, 16, 16, 30, 16, 16, 16]),
        (b'G', [15, 16, 16, 23, 17, 17, 15]),
        (b'H', [17, 17, 17, 31, 17, 17, 17]),
        (b'I', [14, 4, 4, 4, 4, 4, 14]),
        (b'J', [7, 2, 2, 2, 2, 18, 12]),
        (b'K', [17, 18, 20, 24, 20, 18, 17]),
        (b'L', [16, 16, 16, 16, 16, 16, 31]),
        (b'M', [17, 27, 21, 21, 17, 17, 17]),
        (b'N', [17, 25, 25, 21, 19, 19, 17]),
        (b'O', [14, 17, 17, 17, 17, 17, 14]),
        (b'P', [30, 17, 17, 30, 16, 16, 16]),
        (b'Q', [14, 17, 17, 17, 21, 18, 13]),
        (b'R', [30, 17, 17, 30, 20, 18, 17]),
        (b'S', [15, 16, 16, 14, 1, 1, 30]),
        (b'T', [31, 4, 4, 4, 4, 4, 4]),
        (b'U', [17, 17, 17, 17, 17, 17, 14]),
        (b'V', [17, 17, 17, 17, 17, 10, 4]),
        (b'W', [17, 17, 17, 21, 21, 21, 10]),
        (b'X', [17, 17, 10, 4, 10, 17, 17]),
        (b'Y', [17, 17, 10, 4, 4, 4, 4]),
        (b'Z', [31, 1, 2, 4, 8, 16, 31]),
    ] {
        for (j, row) in rows.into_iter().enumerate() {
            for i in 0..5 {
                if row & (16 >> i) != 0 {
                    let at =
                        ((usize::from(b / 16) * 8 + j) * 128 + usize::from(b % 16) * 8 + i) * 4;
                    pixels[at..at + 4].fill(255);
                }
            }
        }
    }
    pixels
}

#[cfg(test)]
impl Hud {
    pub(crate) fn handles(&self, target: u32) -> Vec<u32> {
        [
            Some(target),
            self.line,
            self.atlas,
            self.minimap,
            self.preview,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}
#[test]
#[cfg(unix)]
fn content_projection_admits_boundary_ramp() {
    use super::content::tests::{ramps, EDGE, STEEP};
    let (_tmp, path) = ramps(EDGE, STEEP);
    let race = Race::load_content(&path, "ring", "box", "pilot", None).unwrap();
    let course = &race.content().unwrap().inputs.course;
    let edge = course.triangles.iter().find(|t| t[0] == 100.).unwrap();
    let wall = course.triangles.iter().find(|t| t[0] == 200.).unwrap();
    assert_eq!(edge[10], f64::from(0.65_f32));
    assert_eq!(wall[10], f64::from(f32::from_bits(0.65_f32.to_bits() - 1)));
    let map = Hud::new(race.content().unwrap()).unwrap().map;
    assert_eq!(map.center, [14.5, 0.]);
    assert_eq!(map.side, 1.1 * 173.);
    assert!(map.project([101., 0., 0.])[0] < 1.);
    assert!(map.project([200., 0., 0.])[0] > 1.);
    // Reject each wrong label independently, including equality as wall.
    for (road, wall) in [(STEEP, STEEP), (EDGE, EDGE)] {
        let (_tmp, path) = ramps(road, wall);
        let err = Race::load_content(&path, "ring", "box", "pilot", None)
            .err()
            .unwrap();
        assert!(err.contains("invalid_glb"), "{err}");
    }
}

#[test]
fn content_projection_centers_and_preserves_aspect() {
    let map = Projection::new([(1., 11.), (1., 3.)]).unwrap();
    assert_eq!(map.center, [6., 2.]);
    assert_eq!(map.side, 11.);
    assert_eq!(map.project([6., 1., 2.]), [0.5; 2]);
    assert!(map.project([7., 0., 3.]).iter().all(|v| *v > 0.5));
    assert!(Projection::new([(0., 0.); 2]).is_err());
}

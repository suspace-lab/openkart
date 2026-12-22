//! NativeUI quads with a procedural bitmap alphabet and a cached route.
use super::*;
use openkart_content::SceneData;
use openkart_native_ui::quads;
const MENU: [PauseIntent; 3] = [PauseIntent::Resume, PauseIntent::Retry, PauseIntent::Leave];
const INK: [f64; 4] = [0.035, 0.08, 0.16, 0.91];
const GOLD: [f64; 4] = [1., 0.83, 0.16, 1.];
const WHITE: [f64; 4] = [1.; 4];
const CYAN: [f64; 4] = [0.29, 0.94, 1., 1.];
const MAP: usize = 384;

pub(super) fn next(c: Option<PauseIntent>, d: i8) -> PauseIntent {
    let i = MENU
        .iter()
        .position(|i| Some(*i) == c)
        .map_or(if d < 0 { 2 } else { 0 }, |i| {
            (i as i8 + d).rem_euclid(3) as usize
        });
    MENU[i]
}
struct Projection {
    center: [f64; 2],
    side: f64,
}
impl Projection {
    fn new(triangles: &[[f64; 12]]) -> ResultGpu<Self> {
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for row in triangles.iter().filter(|r| r[10] >= 0.65) {
            for p in row[..9].chunks_exact(3) {
                for (i, v) in [p[0], p[2]].into_iter().enumerate() {
                    lo[i] = lo[i].min(v);
                    hi[i] = hi[i].max(v);
                }
            }
        }
        let side = 1.1 * (hi[0] - lo[0]).max(hi[1] - lo[1]);
        if side <= 0. || !side.is_finite() {
            return Err("Invalid minimap extent".into());
        }
        Ok(Self {
            center: std::array::from_fn(|i| (hi[i] + lo[i]) * 0.5),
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

pub(super) struct Hud {
    map: Projection,
    route: Vec<u8>,
    atlas: Option<u32>,
    line: Option<u32>,
    minimap: Option<u32>,
    preview: Option<u32>,
    pub(super) focus: Option<PauseIntent>,
}
impl Hud {
    pub(super) fn new(c: &crate::content::StaticRace) -> ResultGpu<Self> {
        let map = Projection::new(&c.inputs.course.triangles)?;
        let route = map.route(c.lines());
        Ok(Self {
            map,
            route,
            atlas: None,
            line: None,
            minimap: None,
            preview: None,
            focus: None,
        })
    }
    pub(super) fn upload(
        &mut self,
        g: &mut Gpu,
        data: &SceneData,
        allocated: &mut impl FnMut() -> ResultGpu<()>,
    ) -> ResultGpu<()> {
        let mut image = |slot: &mut Option<u32>, w, h, bytes: &[u8]| {
            *slot = Some(g.port_image(w, h, &[1001, 1001, 1003, 1003], bytes, false)?);
            allocated()
        };
        image(&mut self.atlas, 128, 64, &alphabet())?;
        image(&mut self.line, MAP as u32, MAP as u32, &self.route)?;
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
    pub(super) fn dispose(&mut self, g: &mut Gpu) {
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
    pub(super) fn hit(&self, size: [u32; 2], [x, y]: [f64; 2]) -> Option<PauseIntent> {
        let [w, h, s] = layout(size);
        let x = x / s - w / 2.;
        let y = y / s - h / 2.;
        MENU.into_iter().enumerate().find_map(|(i, m)| {
            (x.abs() <= 126. && (y - i as f64 * 58. + 20.).abs() <= 24.).then_some(m)
        })
    }
    pub(super) fn draw(
        &self,
        size: [u32; 2],
        target: u32,
        obs: &FrameObservation,
        hud: openkart_race_hud::presentation::HudPresentation,
        laps: u32,
        ranks: Option<&[Option<u8>]>,
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) -> ResultGpu<()> {
        let [w, h, s] = layout(size);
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
        let time = clock(
            hud.finish
                .and_then(|f| f.results)
                .map_or(hud.timing.elapsed_ms, |r| r.finish_ms),
        );
        ui.rect([28., 26., 250., 102.], INK);
        ui.rect([28., 26., 6., 102.], CYAN);
        ui.text(52., 42., 3., "LAP", CYAN);
        ui.text(
            120.,
            40.,
            4.,
            &format!("{}/{}", obs.lap.clamp(1, laps), laps),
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
        let [x, y] = self.map.project(obs.position);
        let x = map[0] + x.clamp(0., 1.) * map[2];
        let y = map[1] + y.clamp(0., 1.) * map[3];
        ui.rect([x - 9., y - 9., 18., 18.], INK);
        ui.rect([x - 6., y - 6., 12., 12.], GOLD);
        ui.rect([w - 270., h - 132., 242., 104.], INK);
        ui.text(
            w - 248.,
            h - 117.,
            6.,
            &format!("{:03}", obs.speed_kmh.abs().round() as u32),
            WHITE,
        );
        ui.text(w - 102., h - 94., 2., "KM/H", CYAN);
        ui.text(w - 248., h - 59., 2., "BOOST", CYAN);
        for i in 0..obs.slot_count.min(3) as usize {
            ui.rect(
                [w - 170. + i as f64 * 42., h - 60., 34., 16.],
                if obs.slots[i] > 0. {
                    GOLD
                } else {
                    [0.27, 0.37, 0.48, 1.]
                },
            );
        }
        let x = w / 2.;
        let y = h / 2.;
        if hud.timing.paused {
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
        } else if let Some(finish) = hud.finish {
            ui.rect([x - 276., y - 145., 552., 290.], INK);
            ui.rect([x - 276., y - 145., 552., 6.], GOLD);
            ui.center(x, y - 109., 5., "FINISH", GOLD);
            ui.center(x, y - 27., 7., &time, WHITE);
            if let Some(Some(rank)) = ranks.and_then(|r| r.first()) {
                ui.center(x, y + 51., 3., &format!("RANK {rank}"), CYAN);
            }
            if finish.lifecycle_complete {
                ui.center(x, y + 93., 2., "ENTER RETRY   ESC EXIT", CYAN)
            }
            if let Some(id) = self.preview {
                ui.image(id, [28., h - 155., 208., 127.], WHITE)
            }
        } else if hud.timing.countdown.visible {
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
        (b'H', [17, 17, 17, 31, 17, 17, 17]),
        (b'I', [14, 4, 4, 4, 4, 4, 14]),
        (b'K', [17, 18, 20, 24, 20, 18, 17]),
        (b'L', [16, 16, 16, 16, 16, 16, 31]),
        (b'M', [17, 27, 21, 21, 17, 17, 17]),
        (b'N', [17, 25, 25, 21, 19, 19, 17]),
        (b'O', [14, 17, 17, 17, 17, 17, 14]),
        (b'P', [30, 17, 17, 30, 16, 16, 16]),
        (b'R', [30, 17, 17, 30, 20, 18, 17]),
        (b'S', [15, 16, 16, 14, 1, 1, 30]),
        (b'T', [31, 4, 4, 4, 4, 4, 4]),
        (b'U', [17, 17, 17, 17, 17, 17, 14]),
        (b'V', [17, 17, 17, 17, 17, 10, 4]),
        (b'X', [17, 17, 10, 4, 10, 17, 17]),
        (b'Y', [17, 17, 10, 4, 4, 4, 4]),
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
    pub(super) fn handles(&self, target: u32) -> Vec<u32> {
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
fn content_projection_uses_road_only() {
    let road = [1., 0., 1., 11., 0., 1., 1., 0., 3., 0., 1., 0.];
    let map = Projection::new(&[road, [0.; 12]]).unwrap();
    assert_eq!(map.center, [6., 2.]);
    assert_eq!(map.side, 11.);
    assert_eq!(map.project([6., 1., 2.]), [0.5; 2]);
    assert!(map.project([7., 0., 3.]).iter().all(|v| *v > 0.5));
    assert!(Projection::new(&[]).is_err());
}

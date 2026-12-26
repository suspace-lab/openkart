use super::*;
use openkart_native_ui::host_tree::viewport_rect_for_logical_bounds;

type Rect = [f64; 4];
pub(super) struct View {
    pub window: Arc<Window>,
    pub gpu: Option<BevyRenderer>,
    font: ab_glyph::FontVec,
    buttons: Vec<(Rect, KeyCode)>,
}

impl View {
    pub fn new(events: &ActiveEventLoop) -> Result<Self, String> {
        let window = Arc::new(
            events
                .create_window(
                    Window::default_attributes()
                        .with_title("OpenKart · Garage")
                        .with_inner_size(LogicalSize::new(1120, 720))
                        .with_min_inner_size(LogicalSize::new(640, 480)),
                )
                .map_err(|e| e.to_string())?,
        );
        let gpu = pollster::block_on(BevyRenderer::create_desktop_with_options(
            window.clone(),
            window.inner_size().into(),
            false,
            true,
        ))
        .map_err(|e| e.to_string())?;
        let font = notice::system_font().map_err(|e| e.to_string())?;
        window.request_redraw();
        Ok(Self {
            window,
            gpu: Some(gpu),
            font,
            buttons: vec![],
        })
    }

    pub fn hit(&self, [x, y]: [f64; 2]) -> Option<KeyCode> {
        self.buttons
            .iter()
            .find(|([l, t, w, h], _)| x >= *l && x < l + w && y >= *t && y < t + h)
            .map(|(_, key)| *key)
    }

    pub fn draw(&mut self, menu: &Menu) -> Result<(), String> {
        let size: [u32; 2] = self.window.inner_size().into();
        if size.contains(&0) {
            return Ok(());
        }
        let page = &menu.pages[menu.page];
        let stage = &page.stage;
        let [w, h] = stage.size;
        let project = |rect| {
            let (x, y, w, h) = viewport_rect_for_logical_bounds(size, stage.size, rect);
            [x, y, w, h]
        };
        let accent = match stage.dialect {
            "Classic2009" => [1., 0.72, 0.16, 1.],
            "Revolution2012" => [0.42, 0.88, 0.49, 1.],
            _ => [0.21, 0.81, 1., 1.],
        };
        let dark = [0.035, 0.073, 0.14, 1.];
        let muted = [0.62, 0.74, 0.89, 1.];
        let bright = [1.; 4];
        let panel = [0.08, 0.15, 0.26, 1.];
        let garage = menu.page == 0;
        let [ax, ay, aw, ah] = stage.anchor;
        // Fit a readable selector around the authored slot even on tiny cards.
        let x = (ax + aw / 2.).clamp(w * 0.36, w * 0.64);
        let y = (ay + ah / 2.).clamp(h * 0.425, h * 0.49);
        self.buttons.clear();
        let hint =
            "Arrows   Browse       PgUp / PgDn   Skip 10       Enter   Confirm       Esc   Back";
        let gpu = self.gpu.as_mut().ok_or("Missing garage renderer")?;
        let shown = notice::paint(gpu, size, None, |gpu, images, white, quad| {
            let mut labels = Vec::new();
            let mut label = |text: &str, cx: f64, cy: f64, px: f64, max: f64, color| {
                let [x, y, width, height] = project([cx, cy, max, px]);
                let ([tw, th], pixels) =
                    notice::fitted_title(&self.font, text, height as f32, width as u32);
                let id = gpu.port_image(tw, th, &notice::SAMPLER, &pixels, false)?;
                images.push(id);
                let (tw, th) = (tw as f64, th as f64);
                labels.push((id, [x - tw / 2., y - th / 2., tw, th], color));
                Ok::<_, openkart_race_engine::RuntimeError>(())
            };
            quad(white, project([0., 0., w, h]), dark);
            quad(white, project([0., 0., w, h * 0.009]), accent);
            let heading = if garage {
                "01   /   Garage"
            } else {
                "02   /   Time attack"
            };
            label(heading, w * 0.5, h * 0.105, h * 0.056, w * 0.85, bright)?;
            let other = menu.pages[1 - menu.page].selected();
            let context = if garage { "Track" } else { "Kart" };
            label(
                &format!("{context}   ·   {}", other.display_name()),
                w * 0.5,
                h * 0.18,
                h * 0.032,
                w * 0.8,
                muted,
            )?;
            quad(
                white,
                project([x - w * 0.32, y - h * 0.145, w * 0.64, h * 0.29]),
                panel,
            );
            let entry = page.selected();
            label(
                &format!("{}   /   {}", page.cursor + 1, page.entries.len()),
                x,
                y - h * 0.09,
                h * 0.03,
                w * 0.4,
                accent,
            )?;
            label(entry.display_name(), x, y, h * 0.058, w * 0.42, bright)?;
            if entry.name.is_some() {
                label(&entry.id, x, y + h * 0.086, h * 0.03, w * 0.42, muted)?;
            }
            let mut button = |key, text, cx, cy, width, primary| {
                let rect = project([cx - width / 2., cy - h * 0.046, width, h * 0.092]);
                self.buttons.push((rect, key));
                quad(
                    white,
                    rect,
                    if primary {
                        accent
                    } else {
                        [0.13, 0.24, 0.38, 1.]
                    },
                );
                label(
                    text,
                    cx,
                    cy,
                    h * 0.036,
                    width * 0.88,
                    if primary { dark } else { bright },
                )
            };
            button(KeyCode::ArrowLeft, "<", x - w * 0.265, y, w * 0.072, false)?;
            button(KeyCode::ArrowRight, ">", x + w * 0.265, y, w * 0.072, false)?;
            button(
                KeyCode::Escape,
                if garage { "Exit" } else { "Back" },
                w * 0.32,
                h * 0.8,
                w * 0.20,
                false,
            )?;
            button(
                KeyCode::Enter,
                if garage {
                    "Choose track"
                } else {
                    "Save & race"
                },
                w * 0.61,
                h * 0.8,
                w * 0.32,
                true,
            )?;
            if !menu.message.is_empty() {
                label(
                    &menu.message,
                    w * 0.5,
                    h * 0.69,
                    h * 0.033,
                    w * 0.92,
                    accent,
                )?;
            }
            label(hint, w * 0.5, h * 0.93, h * 0.028, w * 0.92, muted)?;
            for (id, rect, color) in labels {
                quad(id, rect, color);
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        if !shown {
            self.window.request_redraw();
        }
        Ok(())
    }
}

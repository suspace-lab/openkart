//! Local garage and time attack share one window and one Bevy renderer.
use super::*;
use crate::{AssetEntry, AssetKind, Catalog, RacePack};
mod paint;
mod stage;
use stage::Stage;

struct Page {
    stage: Stage,
    entries: Vec<AssetEntry>,
    cursor: usize,
}

impl Page {
    fn new(stage: Stage, entries: &[AssetEntry], saved: Option<&str>) -> Result<Self, String> {
        if entries.is_empty() {
            return Err("No choices in this pack".into());
        }
        let cursor = entries
            .iter()
            .position(|entry| Some(entry.id.as_str()) == saved)
            .unwrap_or(0);
        Ok(Self {
            stage,
            entries: entries.to_vec(),
            cursor,
        })
    }

    fn step(&mut self, delta: isize) {
        self.cursor =
            (self.cursor as isize + delta).rem_euclid(self.entries.len() as isize) as usize;
    }

    fn selected(&self) -> &AssetEntry {
        &self.entries[self.cursor]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Exit,
}

pub struct Menu {
    pages: [Page; 2],
    page: usize,
    message: String,
}

impl Menu {
    pub fn new(
        pack: &mut RacePack,
        catalog: &Catalog,
        kart: Option<&str>,
        track: Option<&str>,
    ) -> Result<Self, String> {
        let client = pack.prepared.as_mut().ok_or("Pack already consumed")?;
        let [garage, ready] = Stage::load(client)?;
        Ok(Self {
            pages: [
                Page::new(garage, catalog.entries(AssetKind::Kart), kart)?,
                Page::new(ready, catalog.entries(AssetKind::Track), track)?,
            ],
            page: 0,
            message: String::new(),
        })
    }

    pub fn selection(&self) -> (&str, &str) {
        (&self.pages[0].selected().id, &self.pages[1].selected().id)
    }

    pub fn browse(&mut self, delta: i32) {
        self.pages[self.page].step(delta as isize);
        self.message.clear();
    }

    pub fn confirm(&mut self) -> Option<Action> {
        if self.page == 0 {
            self.page = 1;
            self.message.clear();
            None
        } else {
            Some(Action::Start)
        }
    }

    pub fn returned(&mut self, summary: &Summary) {
        self.page = 0;
        self.message = format!("{:?}   ·   {} ms", summary.outcome, summary.elapsed_ms);
    }

    fn key(&mut self, key: KeyCode) -> Option<Action> {
        use KeyCode::*;
        let page = &mut self.pages[self.page];
        match key {
            ArrowUp | ArrowLeft => self.browse(-1),
            ArrowDown | ArrowRight => self.browse(1),
            PageUp => self.browse(-10),
            PageDown => self.browse(10),
            Home => page.cursor = 0,
            End => page.cursor = page.entries.len() - 1,
            Enter | NumpadEnter => return self.confirm(),
            Escape if self.page == 1 => self.page = 0,
            Escape => return Some(Action::Exit),
            _ => return None,
        }
        self.message.clear();
        None
    }

    pub fn run(
        mut self,
        mut prepare: impl FnMut(&str, &str) -> Result<Race, String>,
    ) -> Result<(), String> {
        let events = EventLoop::new().map_err(|e| e.to_string())?;
        let mut picker = Picker {
            menu: &mut self,
            view: None,
            prepare: &mut prepare,
            race: None,
            result: Ok(()),
            pointer: None,
        };
        events.run_app(&mut picker).map_err(|e| e.to_string())?;
        picker.result
    }
}

struct Picker<'a> {
    menu: &'a mut Menu,
    view: Option<paint::View>,
    prepare: &'a mut dyn FnMut(&str, &str) -> Result<Race, String>,
    race: Option<Box<Desktop>>,
    result: Result<(), String>,
    pointer: Option<[f64; 2]>,
}

impl Picker<'_> {
    // A process can initialize Bevy only once. Transfer the renderer into the
    // desktop's existing load/retry path and recover it after session teardown.
    fn start(&mut self) -> Result<(), String> {
        let (kart, track) = self.menu.selection();
        let race = (self.prepare)(kart, track)?;
        let view = self.view.as_mut().ok_or("Missing garage window")?;
        let mut app = Box::new(Desktop::new(
            Some(race),
            DesktopOptions::new(1120, 720),
            None,
            None,
        )?);
        app.return_to_garage = true;
        app.entry_renderer = view.gpu.take();
        app.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        app.attach_window(view.window.clone());
        self.race = Some(app);
        Ok(())
    }

    fn resume_menu(&mut self, events: &ActiveEventLoop) {
        let Some(app) = &mut self.race else { return };
        let Some(result) = app.result.take() else {
            return;
        };
        let view = self.view.as_mut().expect("race owns a garage window");
        view.gpu = app.entry_renderer.take();
        self.race = None;
        self.pointer = None;
        match result {
            Ok(summary) => self.menu.returned(&summary),
            Err(e) => self.menu.message = e,
        }
        events.set_control_flow(ControlFlow::Wait);
        view.window.set_title("OpenKart · Garage");
        view.window.request_redraw();
    }
}

impl ApplicationHandler for Picker<'_> {
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let Some(app) = &mut self.race {
            app.about_to_wait(events);
            self.resume_menu(events);
        }
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.view.is_none() {
            match paint::View::new(events) {
                Ok(view) => self.view = Some(view),
                Err(e) => {
                    self.result = Err(e);
                    events.exit();
                }
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(app) = &mut self.race {
            app.window_event(events, id, event);
            self.resume_menu(events);
            return;
        }
        let Some(view) = &mut self.view else { return };
        if view.window.id() != id || events.exiting() {
            return;
        }
        let key = match event {
            WindowEvent::CloseRequested => {
                events.exit();
                return;
            }
            WindowEvent::Resized(_) => {
                view.window.request_redraw();
                return;
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = view.draw(self.menu) {
                    self.result = Err(e);
                    events.exit();
                }
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Some(position.into());
                return;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.pointer.and_then(|p| view.hit(p)),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                if event.repeat
                    && matches!(key, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape)
                {
                    return;
                }
                Some(key)
            }
            _ => None,
        };
        if let Some(key) = key {
            match self.menu.key(key) {
                Some(Action::Exit) => events.exit(),
                Some(Action::Start) => {
                    if let Err(e) = self.start() {
                        eprintln!("Garage: {e}");
                        self.menu.message = e;
                        if let Some(view) = &self.view {
                            view.window.request_redraw();
                        }
                    }
                }
                None => view.window.request_redraw(),
            }
        }
    }
}

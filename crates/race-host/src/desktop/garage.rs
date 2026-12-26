//! Local races, lessons and story missions share the garage window and renderer.
use super::*;
use crate::{lessons, story, Region};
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    TimeAttack,
    Lesson(lessons::Id),
    Story(String),
}

pub struct Launch {
    pub race: Race,
    pub lesson: Option<Box<lessons::Session>>,
}

enum Choice {
    Chapter(String),
    Launch(Event),
    Disabled,
    DefinitionError(String),
}

struct Activities {
    data: PathBuf,
    region: Region,
    progress: PathBuf,
    rows: Vec<(String, Choice)>,
    cursor: usize,
}

impl Activities {
    fn open(&mut self, key: KeyCode, chapter: Option<&str>) -> Result<(), String> {
        let mut rows = Vec::new();
        if key == KeyCode::KeyL {
            let progress = lessons::Progress::read(&self.progress).map_err(|e| e.to_string())?;
            for course in lessons::list(&self.data)? {
                let id = match course.key {
                    lessons::Id::Exam(id) => format!("Exam 0x{id:02X}"),
                    lessons::Id::School(id) => format!("School {id}"),
                };
                let mut label = format!("{id} · {}", course.title);
                let choice = if course.kind == lessons::Kind::Unsupported {
                    Choice::Disabled
                } else {
                    if let Some(ms) = progress.completion_ms(&course) {
                        label.push_str(&format!(" · PASS {ms} ms"));
                    }
                    Choice::Launch(Event::Lesson(course.key))
                };
                rows.push((label, choice));
            }
        } else {
            rows = Self::story_rows(story::list(&self.data, self.region, chapter)?, chapter)?;
        }
        if rows.is_empty() {
            return Err("No activities in this pack".into());
        }
        self.rows = rows;
        self.cursor = 0;
        Ok(())
    }

    fn story_rows(
        source: Vec<serde_json::Value>,
        chapter: Option<&str>,
    ) -> Result<Vec<(String, Choice)>, String> {
        let mut rows = Vec::new();
        for row in source {
            let id = row["id"].as_str().ok_or("Missing story id")?;
            let title = row["title"].as_str().unwrap_or(id);
            if chapter.is_none() {
                rows.push((format!("Story · {title}"), Choice::Chapter(id.into())));
                continue;
            }
            if row["status"] == "definition_error" {
                let reason = row["error"].as_str().unwrap_or("Invalid story definition");
                rows.push((
                    format!("{id} · {title}"),
                    Choice::DefinitionError(reason.into()),
                ));
                continue;
            }
            let levels = row["levels"].as_array().ok_or("Missing story levels")?;
            if levels.is_empty() {
                rows.push((format!("{id} · {title}"), Choice::Disabled));
            }
            for level in levels {
                let selector = level["launchSelector"]
                    .as_str()
                    .ok_or("Missing story selector")?;
                rows.push((
                    format!("{selector} · {title}"),
                    Choice::Launch(Event::Story(selector.into())),
                ));
            }
        }
        Ok(rows)
    }

    fn label(&self) -> String {
        let (title, choice) = &self.rows[self.cursor];
        let hint = match choice {
            Choice::Disabled => "Disabled · unsupported",
            Choice::DefinitionError(reason) => reason.as_str(),
            Choice::Chapter(_) => "Enter · steps",
            Choice::Launch(_) => "Enter · start",
        };
        format!(
            "‹ {} / {} ›  {title}  ·  {hint}",
            self.cursor + 1,
            self.rows.len()
        )
    }
}

const SHORTCUTS: &str = "L · Lessons     S · Story";

pub struct Menu {
    pages: [Page; 2],
    page: usize,
    message: String,
    activities: Option<Activities>,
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
            activities: None,
        })
    }

    pub fn set_activities(&mut self, data: PathBuf, region: Region, progress: PathBuf) {
        self.activities = Some(Activities {
            data,
            region,
            progress,
            rows: Vec::new(),
            cursor: 0,
        });
        self.message = SHORTCUTS.into();
    }

    fn event(&self) -> Result<Event, String> {
        let Some(a) = self.activities.as_ref().filter(|a| !a.rows.is_empty()) else {
            return Ok(Event::TimeAttack);
        };
        match &a.rows[a.cursor].1 {
            Choice::Launch(event) => Ok(event.clone()),
            _ => Err("Activity unavailable".into()),
        }
    }

    /// The selected rider, equipment and independent rider paint, if configured.
    pub fn preview_selection(&self) -> Option<(&str, &crate::RaceEquipmentSelection, Option<u32>)> {
        let rider = self.pages[0].stage.rider.as_ref()?;
        Some((&rider.id, &rider.equipment, rider.color))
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
            self.message = if self.activities.is_some() {
                SHORTCUTS.into()
            } else {
                String::new()
            };
            None
        } else {
            Some(Action::Start)
        }
    }

    pub fn returned(&mut self, summary: &Summary) {
        self.page = 0;
        if let Some(a) = &mut self.activities {
            a.rows.clear();
        }
        self.message = format!("{:?}   ·   {} ms", summary.outcome, summary.elapsed_ms);
    }

    fn key(&mut self, key: KeyCode) -> Option<Action> {
        use KeyCode::*;
        if let Some(a) = &mut self.activities {
            if matches!(key, KeyL | KeyS) {
                a.rows.clear();
                self.message = a.open(key, None).map_or_else(|e| e, |_| a.label());
                return None;
            }
            if !a.rows.is_empty() {
                let len = a.rows.len();
                match key {
                    Escape => {
                        a.rows.clear();
                        self.message = SHORTCUTS.into();
                        return None;
                    }
                    ArrowLeft | ArrowUp => a.cursor = (a.cursor + len - 1) % len,
                    ArrowRight | ArrowDown => a.cursor = (a.cursor + 1) % len,
                    Home => a.cursor = 0,
                    End => a.cursor = len - 1,
                    Enter | NumpadEnter => match &a.rows[a.cursor].1 {
                        Choice::Launch(_) => return Some(Action::Start),
                        Choice::Disabled | Choice::DefinitionError(_) => return None,
                        Choice::Chapter(chapter) => {
                            let id = chapter.clone();
                            if let Err(e) = a.open(KeyS, Some(&id)) {
                                self.message = e;
                                return None;
                            }
                        }
                    },
                    _ => return None,
                }
                self.message = a.label();
                return None;
            }
        }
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
        self.message = if self.activities.is_some() {
            SHORTCUTS.into()
        } else {
            String::new()
        };
        None
    }

    pub fn run(
        mut self,
        mut prepare: impl FnMut(&str, &str) -> Result<Race, String>,
    ) -> Result<(), String> {
        self.activities = None;
        self.message.clear();
        self.run_events(|kart, track, _| {
            Ok(Launch {
                race: prepare(kart, track)?,
                lesson: None,
            })
        })
    }

    pub fn run_events(
        mut self,
        mut prepare: impl FnMut(&str, &str, Event) -> Result<Launch, String>,
    ) -> Result<(), String> {
        let events = EventLoop::new().map_err(|e| e.to_string())?;
        let mut picker = Picker {
            menu: &mut self,
            view: None,
            prepare: &mut prepare,
            race: None,
            result: Ok(()),
            pointer: Pointer::default(),
        };
        events.run_app(&mut picker).map_err(|e| e.to_string())?;
        picker.result
    }
}

struct Picker<'a> {
    menu: &'a mut Menu,
    view: Option<paint::View>,
    prepare: &'a mut dyn FnMut(&str, &str, Event) -> Result<Launch, String>,
    race: Option<Box<Desktop>>,
    result: Result<(), String>,
    pointer: Pointer,
}

#[derive(Default)]
struct Pointer {
    position: Option<[f64; 2]>,
    down: bool,
}

impl Pointer {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => self.position = Some((*position).into()),
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => self.clear(),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.down = state.is_pressed() && self.position.is_some();
            }
            _ => return false,
        }
        true
    }
}

impl Picker<'_> {
    // A process can initialize Bevy only once. Transfer the renderer into the
    // desktop's existing load/retry path and recover it after session teardown.
    fn start(&mut self) -> Result<(), String> {
        let (kart, track) = self.menu.selection();
        let Launch { mut race, lesson } = (self.prepare)(kart, track, self.menu.event()?)?;
        if lesson.is_some() {
            if let crate::RaceSource::Legacy(pack) = &mut race.source {
                pack.preparation
                    .get_or_insert_with(Default::default)
                    .lesson_hints = true;
            }
        }
        let view = self.view.as_mut().ok_or("Missing garage window")?;
        let mut app = Box::new(Desktop::new(
            Some(race),
            DesktopOptions::new(1120, 720),
            None,
            None,
        )?);
        app.return_to_garage = true;
        app.lesson = lesson.map(super::lesson::Run::new);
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
        let lesson = app
            .lesson
            .as_ref()
            .filter(|l| l.finished())
            .map(|l| l.summary());
        self.race = None;
        self.pointer.clear();
        view.pointer(None, false);
        match result {
            Ok(summary) => {
                self.menu.returned(&summary);
                if let Some(text) = lesson {
                    self.menu.message = text;
                }
            }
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
        if self.pointer.update(&event) {
            view.pointer(self.pointer.position, self.pointer.down);
            view.window.request_redraw();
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
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.pointer.position.and_then(|p| view.hit(p)),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                if event.repeat
                    && matches!(
                        key,
                        KeyCode::Enter
                            | KeyCode::NumpadEnter
                            | KeyCode::Escape
                            | KeyCode::KeyL
                            | KeyCode::KeyS
                    )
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

#[test]
fn garage_review_story_definition_error_is_visible() {
    let rows = Activities::story_rows(vec![
        serde_json::json!({"id":"1","levels":[],"status":"definition_error","error":"Missing level table"}),
        serde_json::json!({"id":"2","levels":[],"status":"requires_multiplayer"}),
    ],Some("chapter")).unwrap();
    let mut menu = Activities {
        data: Default::default(),
        region: Region::Cn,
        progress: Default::default(),
        rows,
        cursor: 0,
    };
    assert!(menu.label().contains("Missing level table"));
    assert!(!menu.label().contains("unsupported"));
    menu.cursor = 1;
    assert!(menu.label().contains("unsupported"));
}

#[test]
fn garage_wiring_pointer_tracks_drag_release_and_reset() {
    let device_id = winit::event::DeviceId::dummy();
    let moved = |x| WindowEvent::CursorMoved {
        device_id,
        position: winit::dpi::PhysicalPosition::new(x, 24.),
    };
    let mouse = |state| WindowEvent::MouseInput {
        device_id,
        state,
        button: MouseButton::Left,
    };
    let mut pointer = Pointer::default();
    for event in [
        WindowEvent::CursorLeft { device_id },
        WindowEvent::Focused(false),
    ] {
        assert!(pointer.update(&moved(10.)));
        assert_eq!(pointer.position, Some([10., 24.]));
        assert!(pointer.update(&mouse(ElementState::Pressed)));
        assert!(pointer.update(&moved(18.)));
        assert!(pointer.down);
        assert_eq!(pointer.position, Some([18., 24.]));
        assert!(pointer.update(&mouse(ElementState::Released)));
        assert!(!pointer.down);
        assert_eq!(pointer.position, Some([18., 24.]));
        pointer.update(&mouse(ElementState::Pressed));
        assert!(pointer.update(&event));
        assert_eq!(pointer.position, None);
        assert!(!pointer.down);
    }
    pointer.update(&moved(20.));
    pointer.update(&mouse(ElementState::Pressed));
    pointer.clear();
    assert_eq!(pointer.position, None);
    assert!(!pointer.down);
}

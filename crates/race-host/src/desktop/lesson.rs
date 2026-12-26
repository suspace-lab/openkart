//! Project the lesson grid's committed driver into the garage window.
//! The desktop scene owns rendering only. Never advance a second driver.
use super::*;
use crate::{lessons, session::Action, TICK_MS};
use openkart_rules::lesson::LessonAction;

pub(super) struct Run {
    session: Box<lessons::Session>,
    held: Action,
    change: bool,
    hint: Option<&'static str>,
    next_ms: f64,
}

impl Run {
    pub(super) fn new(session: Box<lessons::Session>) -> Self {
        Self {
            session,
            held: Action::default(),
            change: false,
            hint: None,
            next_ms: f64::from(TICK_MS),
        }
    }

    pub(super) fn retry(&mut self, now: f64) -> Result<(), String> {
        self.session.retry()?;
        self.clear();
        self.hint = None;
        self.next_ms = now + f64::from(TICK_MS);
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        self.held = Action::default();
        self.change = false;
    }

    pub(super) fn change(&mut self) {
        self.change = true;
    }

    pub(super) fn finished(&self) -> bool {
        self.session.verdict().is_some()
    }

    pub(super) fn summary(&self) -> String {
        let Some(result) = self.session.verdict() else {
            return String::new();
        };
        let verdict = if result.passed { "PASS" } else { "FAIL" };
        format!(
            "{} · {verdict} {} ms",
            self.session.course().title,
            result.elapsed_ms
        )
    }

    pub(super) fn title(&self) -> String {
        let course = self.session.course();
        let mut title = format!("{} · {}", course.title, course.track);
        if self.finished() {
            return format!("{} · Enter: retry · Esc: garage", self.summary());
        }
        if let Some(limit) = course.limit_ms {
            title.push_str(&format!(" · {:.2} s", f64::from(limit) / 1000.));
        }
        if let Some((item, remaining)) = self.session.inventory() {
            title.push_str(&format!(" · {item} · X: change ({remaining})"));
        }
        if let Some(hint) = self.hint {
            title.push_str(&format!(" · {hint}"));
        }
        title
    }

    pub(super) fn drive(
        &mut self,
        input: &mut DesktopInput,
        now: f64,
        ticks: &mut u32,
    ) -> Result<Option<crate::RolloutFrame>, String> {
        let mut latest = None;
        while self.next_ms <= now && !self.finished() {
            for edge in input.take_edges_through(self.next_ms) {
                self.held.apply_edge(edge.action, edge.down);
            }
            let frame = self
                .session
                .advance(self.held, std::mem::take(&mut self.change), false)?;
            for cue in frame.cues {
                match cue {
                    LessonAction::ShowAction { name, .. } => self.hint = Some(name),
                    LessonAction::ClearActions => self.hint = None,
                    _ => {}
                }
            }
            latest = Some(frame.driver);
            *ticks += 1;
            self.next_ms += f64::from(TICK_MS);
        }
        Ok(latest)
    }
}

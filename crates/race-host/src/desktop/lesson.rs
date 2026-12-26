//! Project the lesson grid's committed driver into the garage window.
//! The desktop scene owns rendering only. Never advance a second driver.
use super::*;
use crate::{lessons, session::Action, TICK_MS};
use openkart_rules::lesson::LessonAction;

pub(super) struct Run {
    session: Box<lessons::Session>,
    held: Action,
    change_at: Option<f64>,
    hint: Option<&'static str>,
    next_ms: f64,
}

impl Run {
    pub(super) fn new(session: Box<lessons::Session>) -> Self {
        Self {
            session,
            held: Action::default(),
            change_at: None,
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
        self.change_at = None;
    }

    pub(super) fn change(&mut self, event_at_ms: f64) -> bool {
        if self.session.course().kind != lessons::Kind::ChangeItem {
            return false;
        }
        // The single replacement card only needs the first press.
        self.change_at.get_or_insert(event_at_ms);
        true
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
            let change = self.change_at.take_if(|at| *at <= self.next_ms).is_some();
            let frame = self.session.advance_local(self.held, change)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    fn enter(id: lessons::Id, dir: &std::path::Path) -> Result<Run, String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        Ok(Run::new(Box::new(lessons::Session::enter(
            data.as_ref(),
            dir,
            id,
            "monster10",
            "dao",
        )?)))
    }

    #[test]
    #[ignore = "requires local CN school pack"]
    fn garage_review_change_waits_for_its_step() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut run = enter(lessons::Id::School(19), dir.path())?;
        let mut input = DesktopInput::new(Default::default());
        let mut ticks = 0;
        assert_eq!(run.drive(&mut input, 4000., &mut ticks)?.unwrap().phase, 2);
        assert!(run.change(4064.));
        run.drive(&mut input, 4048., &mut ticks)?;
        assert_eq!(run.session.inventory(), Some(("timeBomb", 1)));
        run.drive(&mut input, 4064., &mut ticks)?;
        assert_eq!(run.session.inventory(), Some(("magnet", 0)));
        run.retry(4064.)?;
        assert!(run.change(8064.));
        run.clear();
        run.drive(&mut input, 8080., &mut ticks)?;
        assert_eq!(run.session.inventory(), Some(("timeBomb", 1)));
        Ok(())
    }

    #[test]
    #[ignore = "requires local CN school pack"]
    fn garage_review_timed_keeps_instant_boost() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut run = enter(lessons::Id::School(3), dir.path())?;
        let mut input = DesktopInput::new(Default::default());
        if !run.change(16.) {
            input.press(KeyCode::KeyX, false, 16.);
        }
        let mut ticks = 0;
        run.drive(&mut input, 16., &mut ticks)?;
        assert!(run.held.instant_boost);
        Ok(())
    }
}

//! Apply validated requests on the race thread, before the next draw.
use super::*;
use crate::session::remote::{InputEvent, Op, State};
use serde_json::json;

impl Desktop {
    fn state(&self) -> State {
        if self.window.is_none() && self.preview.as_ref().is_some_and(|p| !p.confirmed()) {
            return State::Loading;
        }
        if self.results_ready() {
            return State::Results;
        }
        let Some(s) = self.session.as_ref() else {
            return State::Loading;
        };
        if s.last.finished {
            return State::Settling;
        }
        if !self.display.plan().input_active
            || !matches!(
                self.display.plan().action,
                RaceDisplayAction::Draw {
                    advance_clock: true
                }
            )
        {
            return State::Loading;
        }
        match s.last.phase {
            1 | 2 => State::Running,
            5 => State::Paused,
            _ => State::Loading,
        }
    }

    pub(super) fn release_all(&mut self, reason: &'static str) {
        self.focus.release();
        self.input.clear();
        self.pointer = None;
        self.pause_pointer.press(None);
        self.pause_keyboard.cancel();
        self.pause_key = None;
        self.set_pause_ui_interaction(None, None, None);
        if let Some(s) = &mut self.session {
            s.cancel_inputs();
        }
        if let Some(o) = &mut self.observer {
            o.release(reason);
        }
    }

    fn operate(&mut self, op: Op) -> Result<(&'static str, Option<Outcome>), String> {
        match self.state().admits(op) {
            Err(code) => return Ok((code, None)),
            Ok(false) => return Ok(("ok", None)),
            Ok(true) => {}
        }
        match op {
            Op::Pause => {
                self.pause_input(PauseIntent::Toggle)?;
                if !self.pause_menu_open() {
                    return Ok(("invalidState", None));
                }
            }
            Op::Resume => {
                self.pause_input(PauseIntent::Resume)?;
                if self.pause_menu_open() {
                    return Ok(("invalidState", None));
                }
            }
            Op::Retry => {
                self.share_status = None;
                if self.results_ready() {
                    self.replay_after_results()?;
                } else {
                    self.restart_race()?;
                    self.send_display(RaceDisplayEvent::RaceRestarted);
                }
            }
            Op::Reset => {
                if !self.manual_reset()? {
                    return Ok(("invalidState", None));
                }
            }
            Op::Dismiss => return Ok(("ok", Some(Outcome::Finished))),
            Op::Exit | Op::Leave => return Ok(("ok", Some(Outcome::Quit))),
            Op::Heartbeat => {}
            _ => return Ok(("invalidState", None)),
        }
        Ok(("ok", None))
    }

    fn pointer_generation(&self) -> u64 {
        self.preview.as_ref().map_or(0, |p| p.generation())
    }

    fn external_input(
        &mut self,
        event: InputEvent,
    ) -> Result<(&'static str, Option<Outcome>), String> {
        let now = self.clock.sim_ms();
        match event {
            InputEvent::FocusLost => self.release_all("focusLost"),
            InputEvent::ReleaseAll => self.release_all("releaseAll"),
            InputEvent::FocusGained { .. } => {
                self.input.clear();
                self.pointer = None;
                self.pause_pointer.press(None);
                if let Some(s) = &mut self.session {
                    s.cancel_inputs();
                }
                if let Some(o) = &mut self.observer {
                    o.release("focusGained");
                }
            }
            InputEvent::Pointer {
                x,
                y,
                inside,
                generation,
                button,
                down,
            } => {
                if generation != self.pointer_generation() {
                    return Ok(("staleGeneration", None));
                }
                if button.is_some() != down.is_some()
                    || (inside && (!(0.0..=1.).contains(&x) || !(0.0..=1.).contains(&y)))
                {
                    return Ok(("invalidPointer", None));
                }
                self.pointer = inside.then_some([
                    x * f64::from(self.physical_size[0]),
                    y * f64::from(self.physical_size[1]),
                ]);
                let hit = match (&self.world, &mut self.session, self.pointer) {
                    (Some(world), Some(s), Some(point)) if s.last.phase == 5 => {
                        world.pause_hit(&mut s.engine, point)?
                    }
                    _ => None,
                };
                if self.pause_pointer.pressed() != hit || !inside {
                    self.pause_pointer.press(None);
                }
                if let Some(pressed) = down {
                    if pressed {
                        self.pause_pointer.press(hit);
                    } else if let Some(intent) = self.pause_pointer.release(hit) {
                        return Ok(("ok", self.pause_input(intent)?));
                    }
                }
                self.set_pause_ui_interaction(hit, self.pause_pointer.pressed(), None);
            }
            _ if self.state() != State::Running => return Ok(("invalidState", None)),
            InputEvent::LogicalAction {
                logical_action,
                down,
            } => {
                if !self.input.logical(&logical_action, down, now) {
                    return Ok(("invalidAction", None));
                }
            }
            InputEvent::KeyCode { key_code, down } => {
                let Some(key) = crate::controls::key_code_from_canonical(&key_code)
                    .filter(|k| self.input.is_bound(*k))
                else {
                    return Ok(("unbound", None));
                };
                if down {
                    if self.input.press(key, false, now) && !self.manual_reset()? {
                        return Ok(("invalidState", None));
                    }
                } else {
                    self.input.release(key, now);
                }
            }
        }
        Ok(("ok", None))
    }

    pub(super) fn pump_channels(&mut self) -> Result<Option<Outcome>, String> {
        if self.remote.as_ref().is_some_and(Remote::lost) {
            if self.window.is_none() {
                self.release_all("disconnect");
                return Ok(Some(Outcome::Quit));
            }
            self.remote = None;
            self.release_all("disconnect");
            if let Some(race) = &mut self.race {
                if race.origin.input_source == "external" {
                    race.origin.input_source = "mixed";
                }
            }
            if let Some(o) = &mut self.observer {
                o.handover();
            }
            self.handover = true;
        }
        if self.handover {
            // A disconnect during loading must also pause the first playable frame.
            if self
                .session
                .as_ref()
                .is_some_and(|s| matches!(s.last.phase, 1 | 2))
            {
                race_pause(
                    &mut self.observer,
                    self.session.as_mut().unwrap(),
                    self.clock.sim_ms(),
                    PauseIntent::Toggle,
                )?;
                self.handover = false;
            } else if self.session.as_ref().is_some_and(|s| s.last.phase >= 3) {
                self.handover = false;
            }
            return Ok(None);
        }
        let Some(mut remote) = self.remote.take() else {
            return Ok(None);
        };
        let outcome = self.process_channels(&mut remote);
        self.remote = Some(remote);
        outcome
    }

    fn process_channels(&mut self, remote: &mut Remote) -> Result<Option<Outcome>, String> {
        for _ in 0..32 {
            let Some(cmd) = remote.command() else {
                break;
            };
            let (code, outcome, store) = match remote.lookup(&cmd, self.episode) {
                Ok(Some(cached)) => {
                    remote.reply(None, cached);
                    continue;
                }
                Err(code) => (code, None, code == "staleEpisode"),
                Ok(None) => {
                    let (code, outcome) = self.operate(cmd.op)?;
                    (code, outcome, true)
                }
            };
            let receipt = json!({"id":cmd.id,"applied":code=="ok","code":code,"episode":self.episode,"simMs":self.clock.sim_ms(),"state":self.state().name(),"resultsReady":self.results_ready(),"generation":self.pointer_generation()});
            remote.reply(store.then_some(cmd), receipt);
            if outcome.is_some() {
                return Ok(outcome);
            }
        }
        if remote.overflow() {
            self.release_all("overflow");
            return Ok(None);
        }
        if !remote.owns_input() {
            return Ok(None);
        }
        let mut through = None;
        for _ in 0..256 {
            let Some(msg) = remote.message() else {
                break;
            };
            let (code, outcome) = match self.focus.admit(&msg, self.episode) {
                Err(code) => (code, None),
                Ok(()) => self.external_input(msg.event)?,
            };
            if code != "ok" {
                self.release_all(code);
                through = None;
                remote.feedback(json!({"inputSeq":msg.input_seq,"code":code,"applied":false,"episode":self.episode}));
            } else {
                through = Some(msg.input_seq);
            }
            if outcome.is_some() {
                return Ok(outcome);
            }
        }
        if remote.lost() || remote.overflow() {
            self.release_all("interrupted");
            return Ok(None);
        }
        if let Some(seq) = through {
            let now = self.clock.sim_ms();
            if let Some(session) = &mut self.session {
                if !session.last.finished
                    && (self.input.has_pending_edges() || session.has_pending_cancel())
                {
                    let edges = self.input.take_edges_through(now);
                    live::advance_observed(session, &mut self.observer, now, &edges)?;
                    if session.last.finished {
                        self.display.stage_finish_event();
                    }
                }
            }
            remote.feedback(json!({"applied":true,"code":"ok","appliedThrough":seq,"appliedSimMs":now,"episode":self.episode,"generation":self.pointer_generation()}));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revocation_clears_keys_pending_actions_pointer_and_capture() {
        let mut app = Desktop::new(None, DesktopOptions::new(800, 600), None, None).unwrap();
        for reason in ["focusLost", "overflow", "disconnect", "pause", "retry"] {
            app.input.press(KeyCode::ArrowUp, false, 0.);
            app.input.logical("boost", true, 0.);
            app.pointer = Some([1., 1.]);
            app.pause_pointer.press(Some(PauseIntent::Resume));
            app.release_all(reason);
            assert!(!app.input.has_pending_edges());
            assert!(app.input.keys.is_empty());
            assert_eq!(app.input.action_state, [false; 8]);
            assert!(app.pointer.is_none() && app.pause_pointer.pressed().is_none());
            app.input.press(KeyCode::ArrowUp, true, 1.);
            assert!(!app.input.has_pending_edges());
        }
    }
}

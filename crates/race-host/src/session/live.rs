//! Real-time race operations independent of the presentation target.
use super::{Observer, Settlement};
use crate::{
    host::{action, ghost::BestRecorder, session::SimulationClock, TimedInputEdge},
    KeyCode, NativeSession, Race,
};
use openkart_race_engine::BevyRenderer;
use openkart_race_hud::presentation::{PauseCommand, PauseIntent};
use std::collections::HashSet;
pub(crate) const ACTION_SLOTS: [u32; 8] = [
    action::LEFT,
    action::RIGHT,
    action::FORWARD,
    action::BRAKE,
    action::DRIFT,
    action::BOOST,
    action::SWAP_SLOT,
    action::INSTANT_BOOST,
];

pub(crate) fn manual_reset_allowed(phase: u32, finished: bool) -> bool {
    phase == 2 && !finished
}

pub(crate) struct DrivingInput {
    logical: [bool; 8],
    controls: crate::ControlBindings,
    pub(crate) keys: HashSet<KeyCode>,
    pub(crate) action_state: [bool; 8],
    pub(crate) pending_edges: Vec<TimedInputEdge>,
}

impl DrivingInput {
    pub(crate) fn new(controls: crate::ControlBindings) -> Self {
        Self {
            logical: [false; 8],
            controls,
            keys: HashSet::new(),
            action_state: [false; 8],
            pending_edges: Vec::new(),
        }
    }

    pub(crate) fn action_bindings(&self) -> [&HashSet<KeyCode>; 8] {
        [
            &self.controls.left,
            &self.controls.right,
            &self.controls.accelerate,
            &self.controls.brake,
            &self.controls.drift,
            &self.controls.boost,
            &self.controls.reorder,
            &self.controls.instant,
        ]
    }

    pub(crate) fn logical(&mut self, name: &str, down: bool, time: f64) -> bool {
        let Some(index) = [
            "left",
            "right",
            "forward",
            "brake",
            "drift",
            "boost",
            "swap",
            "instantBoost",
        ]
        .iter()
        .position(|n| *n == name) else {
            return false;
        };
        self.logical[index] = down;
        self.sync_action_edges(time);
        true
    }

    pub(crate) fn is_bound(&self, key: KeyCode) -> bool {
        self.controls.reset.contains(&key)
            || self
                .action_bindings()
                .iter()
                .any(|keys| keys.contains(&key))
    }

    pub(crate) fn is_pause_key(&self, key: KeyCode) -> bool {
        matches!(key, KeyCode::Pause | KeyCode::F10) && !self.is_bound(key)
    }

    pub(crate) fn sync_action_edges(&mut self, event_at_ms: f64) {
        let active = self
            .action_bindings()
            .map(|keys| keys.iter().any(|k| self.keys.contains(k)));
        for (slot, pressed) in active.into_iter().enumerate() {
            let pressed = pressed || self.logical[slot];
            if pressed != self.action_state[slot] {
                self.action_state[slot] = pressed;
                self.pending_edges.push(TimedInputEdge {
                    action: ACTION_SLOTS[slot],
                    down: pressed,
                    event_at_ms,
                });
            }
        }
    }

    /// Returns true for a checkpoint request, independent of held driving actions.
    pub(crate) fn press(&mut self, key: KeyCode, repeat: bool, event_at_ms: f64) -> bool {
        if repeat {
            return false;
        }
        if self.controls.reset.contains(&key) {
            return self.keys.insert(key);
        }
        self.keys.insert(key);
        self.sync_action_edges(event_at_ms);
        false
    }

    // Additional drivers submit resets in their own input packet. Only the
    // primary driver uses the desktop session's immediate reset command.
    pub(crate) fn press_peer(&mut self, key: KeyCode, repeat: bool, event_at_ms: f64) {
        if self.press(key, repeat, event_at_ms) {
            self.pending_edges
                .extend([true, false].map(|down| TimedInputEdge {
                    action: action::RESET,
                    down,
                    event_at_ms,
                }));
        }
    }

    pub(crate) fn release(&mut self, key: KeyCode, event_at_ms: f64) {
        self.keys.remove(&key);
        self.sync_action_edges(event_at_ms);
    }

    pub(crate) fn clear(&mut self) {
        self.keys.clear();
        self.logical = [false; 8];
        self.action_state = [false; 8];
        self.pending_edges.clear();
    }

    pub(crate) fn take_edges_through(&mut self, time_ms: f64) -> Vec<TimedInputEdge> {
        let ready = self
            .pending_edges
            .partition_point(|edge| edge.event_at_ms <= time_ms);
        self.pending_edges.drain(..ready).collect()
    }

    pub(crate) fn has_pending_edges(&self) -> bool {
        !self.pending_edges.is_empty()
    }
}

pub(crate) fn advance_observed(
    session: &mut NativeSession<BevyRenderer>,
    observer: &mut Option<Observer>,
    sim_ms: f64,
    edges: &[TimedInputEdge],
) -> Result<(), String> {
    session.advance_timed(sim_ms, edges)?;
    if let Some(observer) = observer {
        observer.advance(
            session,
            sim_ms,
            edges.iter().map(|edge| (edge.action, edge.down)),
            false,
        );
    }
    Ok(())
}

pub(crate) fn race_pause(
    observer: &mut Option<Observer>,
    session: &mut NativeSession<BevyRenderer>,
    now: f64,
    intent: PauseIntent,
) -> Result<Option<PauseCommand>, String> {
    let command = session
        .engine
        .normal_race_pause_command(session.session, session.race, intent)
        .map_err(|error| error.to_string())?;
    match command {
        Some(PauseCommand::Pause | PauseCommand::Resume) => {
            // The native pause control cancels the driver and its input map.
            session.toggle_menu_pause(now)?;
        }
        Some(PauseCommand::CancelInput) => session.cancel_inputs(),
        _ => {}
    }
    if let Some(observer) = observer {
        observer.hud(&session.last, now);
        match command {
            Some(PauseCommand::Pause) => observer.pause(true),
            Some(PauseCommand::Resume) => observer.pause(false),
            Some(PauseCommand::CancelInput) => observer.clear_input(),
            _ => {}
        }
    }
    Ok(command)
}

pub(crate) fn drive(
    session: &mut NativeSession<BevyRenderer>,
    observer: &mut Option<Observer>,
    clock: &mut SimulationClock,
    input: &mut DrivingInput,
    ticks: &mut u32,
    elapsed_ms: f64,
) -> Result<(), String> {
    if let Some(sim_ms) = clock.accumulate(elapsed_ms) {
        let edges = input.take_edges_through(sim_ms);
        *ticks += 1;
        advance_observed(session, observer, sim_ms, &edges)?;
    } else if input.has_pending_edges()
        || session.has_pending_cancel()
        || session
            .local_drivers
            .iter()
            .any(DrivingInput::has_pending_edges)
    {
        let edges = input.take_edges_through(clock.sim_ms());
        let sim_ms = clock.sim_ms();
        advance_observed(session, observer, sim_ms, &edges)?;
    }

    Ok(())
}

pub(crate) fn settle(
    session: &mut NativeSession<impl crate::host::RaceEngine>,
    race: &mut Race,
    recorder: Option<&mut BestRecorder>,
    observer: &mut Option<Observer>,
) {
    race.new_record = false;
    let mut settlement = Settlement::new(race, &session.last, false);
    let target = race.export_path.take();
    if target.is_some() {
        race.export_status = Some("noSamples");
    }
    if let Some(recorder) = recorder {
        recorder.set_origin(race.origin);
        let saved = recorder.finish(
            session,
            target.as_deref(),
            race.recording_allowed,
            &mut race.export_status,
        );
        if race.recording_allowed {
            settlement.record(&saved);
            race.apply_save_result(saved);
        }
    }
    if let Some(observer) = observer {
        settlement.recording = race.export_status;
        observer.settle(settlement);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_and_logical_presses_share_one_held_state() {
        let controls = crate::ControlBindings::default();
        let mut input = DrivingInput::new(controls);
        input.press(KeyCode::KeyW, false, 10.);
        input.press(KeyCode::ShiftLeft, false, 10.);
        input.logical("drift", true, 10.);
        input.release(KeyCode::KeyW, 10.);
        input.release(KeyCode::ShiftLeft, 10.);
        input.logical("drift", false, 10.);
        let edges = input.take_edges_through(10.);
        assert_eq!(edges.len(), 2);
        assert!(edges[0].down && !edges[1].down);
        assert!(edges
            .iter()
            .all(|e| e.action == action::DRIFT && e.event_at_ms == 10.));
    }
}

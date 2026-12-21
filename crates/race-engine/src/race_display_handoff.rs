//! Presentation handoff around the ordinary race lifecycle.
//!
//! Resources and device/surface events come from the host. This owner never
//! advances the race or duplicates its countdown, pause, finish or result
//! state. A ready frame still comes from `NormalRaceFrame`.

use openkart_race_hud::finish::{FinishPresentation, FinishStage};
use serde::{Deserialize, Serialize};

mod notice_card;
pub use notice_card::{NoticeLine, NoticeRectangle, RaceNoticeCard};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RaceDisplayEvent {
    /// Update the single transient notice title shown while a race loads.
    LoadingStatus {
        message: String,
    },
    /// Opt into the managed entry prompt and stop the old simulation before
    /// requesting exclusive resources. The old presentation stays retained.
    BeginEntry {
        previous_owns_simulation: bool,
    },
    BackdropUnavailable {
        backdrop: RaceBackdrop,
    },
    ResourcesReady {
        attempt: u32,
    },
    ResourceFailed {
        attempt: u32,
        retryable: bool,
    },
    RetryResources,
    FocusChanged {
        focused: bool,
    },
    VisibilityChanged {
        visible: bool,
    },
    PromptInput {
        intent: RaceDisplayPromptIntent,
    },
    SurfaceAvailable {
        available: bool,
    },
    SurfaceRetry,
    RaceRestarted,
    DeviceLost,
    DeviceRestored,
    DeviceFailed,
    FramePresented,
    FinishPresented {
        stage: FinishStage,
        results_visible: bool,
        lifecycle_complete: bool,
        cue_complete: bool,
        settlement_complete: bool,
    },
    DismissResults {
        lifecycle_complete: bool,
        cue_complete: bool,
        settlement_complete: bool,
    },
    FrameFailed,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RaceBackdrop {
    Clear,
    RetainPrevious,
    RetainRace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RaceDisplayNotice {
    Loading,
    RetryResources,
    RecoveringGraphics,
    ResourceError,
    GraphicsError,
}

impl RaceDisplayNotice {
    pub fn title(self) -> &'static str {
        match self {
            Self::Loading => "Loading race",
            Self::RetryResources => "Race resources unavailable",
            Self::RecoveringGraphics => "Restoring race graphics",
            Self::ResourceError => "Race loading failed",
            Self::GraphicsError => "Race graphics failed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RaceDisplayAction {
    LoadResources { attempt: u32 },
    Wait,
    RestoreDevice,
    Draw { advance_clock: bool },
    ReturnToPrevious,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RaceDisplayPrompt {
    RetryOrLeave,
    Dismiss,
}

impl RaceDisplayPrompt {
    pub fn hint(self) -> &'static str {
        match self {
            Self::RetryOrLeave => "Enter to retry   Esc to leave",
            Self::Dismiss => "Enter or Esc to dismiss",
        }
    }

    fn accept_text(self) -> &'static str {
        match self {
            Self::RetryOrLeave => "Retry",
            Self::Dismiss => "OK",
        }
    }

    fn dismiss_text(self) -> Option<&'static str> {
        match self {
            Self::RetryOrLeave => Some("Leave race"),
            Self::Dismiss => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RaceDisplayPromptIntent {
    Accept,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceDisplayPlan {
    pub frame_epoch: u32,
    pub prompt: Option<RaceDisplayPrompt>,
    pub restart_previous_simulation: bool,
    pub backdrop: RaceBackdrop,
    pub notice: Option<RaceDisplayNotice>,
    pub notice_text: Option<&'static str>,
    pub prompt_text: Option<&'static str>,
    pub prompt_accept_text: Option<&'static str>,
    pub prompt_dismiss_text: Option<&'static str>,
    pub fatal_device: bool,
    pub input_active: bool,
    pub action: RaceDisplayAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixedRaceDraw {
    /// Sample the unstarted lifecycle at the current device clock, without input.
    Prime,
    /// Render the previously primed observation, without advancing or interpolating.
    Repeat,
    Advance,
}

impl RaceDisplayPlan {
    /// The fixed-step host supplies the accepted lifecycle phase. On entry and
    /// retry it primes only before the lifecycle enters its initial countdown.
    /// Failed submissions can repeat that observation without priming again.
    pub fn fixed_draw(self, phase: u32) -> Option<FixedRaceDraw> {
        match self.action {
            RaceDisplayAction::Draw { advance_clock: true } => Some(FixedRaceDraw::Advance),
            RaceDisplayAction::Draw { advance_clock: false } if phase == 0 => {
                Some(FixedRaceDraw::Prime)
            }
            RaceDisplayAction::Draw { advance_clock: false } => Some(FixedRaceDraw::Repeat),
            _ => None,
        }
    }
}

impl FixedRaceDraw {
    pub fn render_remainder_ms(self, remainder_ms: f64) -> f64 {
        if self == Self::Advance {
            remainder_ms
        } else {
            0.
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceDisplayUpdate {
    pub plan: RaceDisplayPlan,
    /// Edges are delivered once, with the event that changed ownership.
    pub release_previous_simulation: bool,
    pub release_previous: bool,
    pub release_candidate: bool,
    pub suspend_input: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Loading,
    RetryResources,
    Entering,
    Active,
    Failed(RaceDisplayNotice),
    Exited(Option<RaceDisplayNotice>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameHold {
    Recovery,
    Restart,
}

/// A host draw can sample the wall clock without stepping simulation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceDrawClock {
    pub update_at_ms: f64,
    pub advance_input: bool,
    pub origin_adjustment_ms: f64,
}

/// One ordinary-race entry, including its later surface recovery. Keep the
/// same owner with the stage. Stop forwarding events after disposing it.
pub struct NormalRaceDisplay {
    entry: Entry,
    managed_entry: bool,
    previous_simulation_released: bool,
    frame_epoch: u32,
    attempt: u32,
    previous_frame: bool,
    race_frame: bool,
    surface_available: bool,
    focused: bool,
    visible: bool,
    device_lost: bool,
    fatal_device: bool,
    hold: Option<FrameHold>,
    last_draw_wall_ms: Option<f64>,
    last_draw_request_wall_ms: Option<f64>,
    last_held_wall_ms: Option<f64>,
    finish: FinishPresentation,
    loading_status: Option<String>,
    confirm_results: bool,
}

impl NormalRaceDisplay {
    pub const CLEAR_RGBA: [f32; 4] = [0.015, 0.021, 0.035, 1.0];

    pub fn new(previous_frame: bool) -> Self {
        Self {
            entry: Entry::Loading,
            managed_entry: false,
            previous_simulation_released: false,
            frame_epoch: 0,
            attempt: 1,
            previous_frame,
            race_frame: false,
            surface_available: true,
            focused: true,
            visible: true,
            device_lost: false,
            fatal_device: false,
            hold: None,
            last_draw_wall_ms: None,
            last_draw_request_wall_ms: None,
            last_held_wall_ms: None,
            finish: FinishPresentation::default(),
            loading_status: None,
            confirm_results: false,
        }
    }

    pub fn with_result_confirmation(mut self) -> Self {
        self.confirm_results = true;
        self
    }

    pub fn can_dismiss_results(
        &self,
        lifecycle_complete: bool,
        cue_complete: bool,
        settlement_complete: bool,
    ) -> bool {
        matches!(self.plan().action, RaceDisplayAction::Draw { .. })
            && self
                .finish
                .can_dismiss(lifecycle_complete, cue_complete && settlement_complete)
    }

    /// The most recent loading status, if one has been published.
    pub fn loading_status(&self) -> Option<&str> {
        self.loading_status.as_deref()
    }

    pub fn plan(&self) -> RaceDisplayPlan {
        use RaceDisplayAction as Action;
        use RaceDisplayNotice as Notice;
        let (action, notice) = match self.entry {
            Entry::Loading | Entry::Entering | Entry::Active if self.device_lost => {
                let action = if self.surface_available {
                    Action::RestoreDevice
                } else {
                    Action::Wait
                };
                (action, Some(Notice::RecoveringGraphics))
            }
            Entry::Loading if !self.surface_available => (Action::Wait, Some(Notice::Loading)),
            Entry::Loading => (
                Action::LoadResources {
                    attempt: self.attempt,
                },
                Some(Notice::Loading),
            ),
            Entry::RetryResources => (Action::Wait, Some(Notice::RetryResources)),
            Entry::Failed(reason) => (
                if self.managed_entry {
                    Action::Wait
                } else {
                    self.exit_action()
                },
                Some(reason),
            ),
            Entry::Exited(reason) => (self.exit_action(), reason),
            Entry::Entering | Entry::Active if !self.surface_available => (Action::Wait, None),
            Entry::Entering | Entry::Active => (
                Action::Draw {
                    advance_clock: self.entry == Entry::Active && self.hold.is_none(),
                },
                if self.hold == Some(FrameHold::Recovery) {
                    Some(Notice::RecoveringGraphics)
                } else if self.entry == Entry::Entering {
                    Some(Notice::Loading)
                } else {
                    None
                },
            ),
        };
        let backdrop = if self.previous_frame {
            RaceBackdrop::RetainPrevious
        } else if self.race_frame && !matches!(self.entry, Entry::Failed(_) | Entry::Exited(_)) {
            RaceBackdrop::RetainRace
        } else {
            RaceBackdrop::Clear
        };
        let prompt = match self.entry {
            Entry::RetryResources => Some(RaceDisplayPrompt::RetryOrLeave),
            Entry::Failed(_) if self.managed_entry => Some(RaceDisplayPrompt::Dismiss),
            _ => None,
        };
        RaceDisplayPlan {
            frame_epoch: self.frame_epoch,
            prompt,
            restart_previous_simulation: action == Action::ReturnToPrevious
                && self.previous_simulation_released,
            backdrop,
            notice,
            notice_text: notice.map(RaceDisplayNotice::title),
            prompt_text: prompt.map(RaceDisplayPrompt::hint),
            prompt_accept_text: prompt.map(RaceDisplayPrompt::accept_text),
            prompt_dismiss_text: prompt.and_then(RaceDisplayPrompt::dismiss_text),
            fatal_device: self.fatal_device,
            input_active: self.focused && self.visible,
            action,
        }
    }

    fn exit_action(&self) -> RaceDisplayAction {
        if self.previous_frame {
            RaceDisplayAction::ReturnToPrevious
        } else {
            RaceDisplayAction::Exit
        }
    }

    pub fn stage_finish_event(&mut self) {
        self.finish.stage_finish_event();
    }

    pub fn finish_step(&mut self, elapsed_ms: f64, budget_ms: f64) -> Option<f64> {
        let visible = matches!(
            self.plan().action,
            RaceDisplayAction::Draw {
                advance_clock: true
            }
        );
        self.finish.stage_frame(visible, elapsed_ms, budget_ms)
    }

    /// Project one draw onto the host session clock. Supply the existing finish
    /// frame budget only while presenting a finished race. The lifecycle
    /// already accounts for a paused race using its own clock.
    pub fn draw_clock(
        &mut self,
        now_ms: f64,
        paused: bool,
        finish_budget_ms: Option<f64>,
    ) -> Result<Option<RaceDrawClock>, &'static str> {
        let RaceDisplayAction::Draw { advance_clock } = self.plan().action else {
            return Ok(None);
        };
        if !now_ms.is_finite()
            || now_ms < 0.
            || self
                .last_draw_request_wall_ms
                .is_some_and(|last| now_ms < last)
            || finish_budget_ms.is_some_and(|budget| !budget.is_finite() || budget < 0.)
        {
            return Err("Invalid ordinary race presentation clock");
        }
        self.last_draw_request_wall_ms = Some(now_ms);
        let mut adjustment_ms = 0.;
        if let Some(last) = self.last_draw_wall_ms {
            let frozen = Some(RaceDrawClock {
                update_at_ms: last,
                advance_input: false,
                origin_adjustment_ms: 0.,
            });
            if !advance_clock {
                self.last_held_wall_ms = Some(now_ms);
                return Ok(frozen);
            }
            if !paused {
                adjustment_ms = self.last_held_wall_ms.map_or(0., |held| held - last);
            }
            if let Some(budget) = finish_budget_ms {
                let elapsed = now_ms - last - adjustment_ms;
                let Some(step) = self.finish_step(elapsed, budget) else {
                    return Ok(frozen);
                };
                adjustment_ms += elapsed - step;
            }
        }
        self.last_held_wall_ms = None;
        self.last_draw_wall_ms = Some(now_ms);
        Ok(Some(RaceDrawClock {
            update_at_ms: now_ms,
            advance_input: true,
            origin_adjustment_ms: adjustment_ms,
        }))
    }

    pub fn draw_clock_json(
        &mut self,
        now_ms: f64,
        paused: bool,
        finish_budget_ms: Option<f64>,
    ) -> Result<String, &'static str> {
        serde_json::to_string(&self.draw_clock(now_ms, paused, finish_budget_ms)?)
            .map_err(|_| "Invalid ordinary race presentation clock")
    }

    fn accept_frame(&mut self) -> bool {
        self.hold = None;
        self.race_frame = true;
        self.entry = Entry::Active;
        std::mem::take(&mut self.previous_frame)
    }

    pub fn event(&mut self, event: RaceDisplayEvent) -> RaceDisplayUpdate {
        use RaceDisplayEvent::*;
        let mut release_previous_simulation = false;
        let mut release_previous = false;
        let mut release_candidate = false;
        let previous = self.plan();
        let can_draw = matches!(previous.action, RaceDisplayAction::Draw { .. });
        let event = match (event.clone(), previous.prompt) {
            (
                PromptInput { intent: RaceDisplayPromptIntent::Accept },
                Some(RaceDisplayPrompt::RetryOrLeave),
            ) if previous.input_active => RetryResources,
            (PromptInput { .. }, Some(_)) if previous.input_active => Exit,
            _ => event,
        };
        match event {
            LoadingStatus { message } => self.loading_status = Some(message),
            FocusChanged { focused } => self.focused = focused,
            VisibilityChanged { visible } => self.visible = visible,
            BeginEntry {
                previous_owns_simulation,
            } if self.entry == Entry::Loading && self.attempt == 1 && !self.managed_entry => {
                self.managed_entry = true;
                self.previous_simulation_released = previous_owns_simulation;
                release_previous_simulation = previous_owns_simulation;
            }
            BackdropUnavailable {
                backdrop: RaceBackdrop::RetainPrevious,
            } if self.previous_frame => {
                self.previous_frame = false;
                release_previous = true;
            }
            BackdropUnavailable {
                backdrop: RaceBackdrop::RetainRace,
            } => {
                self.race_frame = false;
            }
            ResourcesReady { attempt }
                if self.entry == Entry::Loading && attempt == self.attempt =>
            {
                self.loading_status = None;
                self.entry = Entry::Entering;
            }
            ResourceFailed { attempt, retryable }
                if self.entry == Entry::Loading && attempt == self.attempt =>
            {
                self.entry = if retryable {
                    Entry::RetryResources
                } else {
                    Entry::Failed(RaceDisplayNotice::ResourceError)
                };
                release_candidate = true;
            }
            RetryResources if self.entry == Entry::RetryResources && previous.input_active => {
                self.attempt = self.attempt.saturating_add(1);
                self.frame_epoch = self.frame_epoch.wrapping_add(1);
                self.entry = Entry::Loading;
            }
            SurfaceAvailable { available }
                if !self.fatal_device && !matches!(self.entry, Entry::Exited(_)) =>
            {
                if self.surface_available != available {
                    self.surface_available = available;
                    self.frame_epoch = self.frame_epoch.wrapping_add(1);
                    if self.entry == Entry::Active {
                        self.hold = Some(FrameHold::Recovery);
                    }
                }
            }
            SurfaceRetry if can_draw => {
                self.hold = Some(FrameHold::Recovery);
                self.frame_epoch = self.frame_epoch.wrapping_add(1);
            }
            RaceRestarted if self.entry == Entry::Active => {
                self.finish = FinishPresentation::default();
                self.last_draw_wall_ms = None;
                self.last_draw_request_wall_ms = None;
                self.last_held_wall_ms = None;
                if self.hold != Some(FrameHold::Recovery) {
                    self.hold = Some(FrameHold::Restart);
                }
                self.frame_epoch = self.frame_epoch.wrapping_add(1);
            }
            FramePresented if can_draw => {
                release_previous = self.accept_frame();
            }
            FinishPresented {
                stage,
                results_visible,
                lifecycle_complete,
                cue_complete,
                settlement_complete,
            } if can_draw => {
                release_previous = self.accept_frame();
                let visible_stage = if results_visible {
                    stage
                } else {
                    FinishStage::Finish
                };
                if self.finish.presented(
                    visible_stage,
                    lifecycle_complete,
                    cue_complete && settlement_complete,
                ) && !self.confirm_results
                {
                    self.entry = Entry::Exited(None);
                    release_candidate = true;
                }
            }
            DismissResults {
                lifecycle_complete,
                cue_complete,
                settlement_complete,
            } if can_draw
                && self.finish.can_dismiss(
                    lifecycle_complete,
                    cue_complete && settlement_complete,
                ) => {
                self.entry = Entry::Exited(None);
                release_candidate = true;
            }
            DeviceLost
                if !self.device_lost
                    && !matches!(self.entry, Entry::Failed(_) | Entry::Exited(_)) =>
            {
                self.device_lost = true;
                self.frame_epoch = self.frame_epoch.wrapping_add(1);
                self.hold = Some(FrameHold::Recovery);
            }
            DeviceRestored
                if self.device_lost
                    && !matches!(self.entry, Entry::Failed(_) | Entry::Exited(_)) =>
            {
                self.device_lost = false;
            }
            DeviceFailed if !self.fatal_device && !matches!(self.entry, Entry::Exited(_)) => {
                release_candidate =
                    matches!(self.entry, Entry::Loading | Entry::Entering | Entry::Active);
                release_previous = std::mem::take(&mut self.previous_frame);
                self.race_frame = false;
                self.surface_available = false;
                self.device_lost = false;
                self.fatal_device = true;
                self.frame_epoch = self.frame_epoch.wrapping_add(1);
                self.entry = Entry::Failed(RaceDisplayNotice::GraphicsError);
            }
            FrameFailed if can_draw => {
                self.entry = Entry::Failed(RaceDisplayNotice::GraphicsError);
                release_candidate = true;
            }
            Exit if self.managed_entry && matches!(self.entry, Entry::Failed(_)) => {
                self.entry = Entry::Exited(self.plan().notice);
            }
            Exit if matches!(
                self.entry,
                Entry::Loading | Entry::Entering | Entry::Active | Entry::RetryResources
            ) =>
            {
                release_candidate = self.entry != Entry::RetryResources;
                self.entry = Entry::Exited(None);
            }
            _ => {}
        }
        let plan = self.plan();
        RaceDisplayUpdate {
            plan,
            release_previous_simulation,
            release_previous,
            release_candidate,
            suspend_input: previous.input_active && !plan.input_active
                && matches!(self.entry, Entry::Entering | Entry::Active),
        }
    }

    /// Adapter for the existing WASM host binding. Frame replies echo the
    /// plan epoch from dispatch. Resource attempts and device work have their
    /// own scoped lifetimes and do not use a frame epoch.
    pub fn event_json(&mut self, event: &str) -> Result<String, serde_json::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Report {
            frame_epoch: Option<u32>,
            #[serde(flatten)]
            event: RaceDisplayEvent,
        }
        let report: Report = serde_json::from_str(event)?;
        let frame_reply = matches!(
            report.event,
            RaceDisplayEvent::FramePresented
                | RaceDisplayEvent::FinishPresented { .. }
                | RaceDisplayEvent::FrameFailed
                | RaceDisplayEvent::SurfaceRetry
        );
        let update = if frame_reply
            && report
                .frame_epoch
                .is_some_and(|epoch| epoch != self.frame_epoch)
        {
            RaceDisplayUpdate {
                plan: self.plan(),
                release_previous_simulation: false,
                release_previous: false,
                release_candidate: false,
                suspend_input: false,
            }
        } else {
            self.event(report.event)
        };
        serde_json::to_string(&update)
    }

    pub fn plan_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.plan())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RaceDisplayAction::*;
    use RaceDisplayEvent::*;

    #[test]
    fn visibility_and_focus_suspend_once_and_surface_or_device_never_send_pause() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(ResourcesReady { attempt: 1 });
        display.event(FramePresented);
        assert!(display.event(FocusChanged { focused: false }).suspend_input);
        assert!(!display.event(VisibilityChanged { visible: false }).suspend_input);
        assert!(!display.event(FocusChanged { focused: true }).plan.input_active);
        assert!(!display.event(SurfaceAvailable { available: false }).suspend_input);
        assert!(!display.event(DeviceLost).suspend_input);
        let visible = display.event(VisibilityChanged { visible: true });
        assert!(visible.plan.input_active);
        assert!(!visible.suspend_input);
        assert_eq!(visible.plan.action, Wait);
        assert_eq!(display.event(SurfaceAvailable { available: true }).plan.action, RestoreDevice);
        assert!(!display.event(DeviceRestored).suspend_input);
        assert!(display.event(FocusChanged { focused: false }).suspend_input);
    }

    #[test]
    fn prompt_input_follows_the_shared_notice_and_ignores_inactive_input() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(BeginEntry {
            previous_owns_simulation: false,
        });
        display.event(ResourceFailed {
            attempt: 1,
            retryable: true,
        });
        let enter = PromptInput {
            intent: RaceDisplayPromptIntent::Accept,
        };
        display.event(FocusChanged { focused: false });
        assert_eq!(display.event(enter.clone()).plan.action, Wait);
        assert_eq!(display.event(RetryResources).plan.action, Wait);
        assert_eq!(display.plan().prompt_accept_text, Some("Retry"));
        assert_eq!(display.plan().prompt_dismiss_text, Some("Leave race"));
        display.event(FocusChanged { focused: true });
        assert_eq!(
            display.event(enter.clone()).plan.action,
            LoadResources { attempt: 2 }
        );
        display.event(ResourceFailed {
            attempt: 2,
            retryable: false,
        });
        assert_eq!(display.plan().prompt_text, Some("Enter or Esc to dismiss"));
        assert_eq!(display.event(enter).plan.action, RaceDisplayAction::Exit);
    }

    #[test]
    fn failed_first_frame_can_return_to_the_usable_previous_screen() {
        let mut display = NormalRaceDisplay::new(true);
        display.event(BeginEntry {
            previous_owns_simulation: true,
        });
        let ready = display.event(ResourcesReady { attempt: 1 });
        assert_eq!(ready.plan.backdrop, RaceBackdrop::RetainPrevious);
        assert!(!ready.release_previous);
        let failed = display.event(FrameFailed);
        assert!(failed.release_candidate && !failed.release_previous);
        assert!(!failed.plan.fatal_device);
        assert_eq!(failed.plan.backdrop, RaceBackdrop::RetainPrevious);
        assert_eq!(failed.plan.prompt_accept_text, Some("OK"));
        assert_eq!(failed.plan.prompt_dismiss_text, None);
        let closed = display.event(PromptInput {
            intent: RaceDisplayPromptIntent::Dismiss,
        });
        assert_eq!(closed.plan.action, ReturnToPrevious);
        assert!(closed.plan.restart_previous_simulation);
        assert!(!closed.release_candidate && !closed.release_previous);
    }

    #[test]
    fn terminal_device_failure_without_loss_releases_once_and_cannot_restore() {
        for entry in [
            Entry::Loading,
            Entry::Entering,
            Entry::Active,
            Entry::RetryResources,
        ] {
            let mut display = NormalRaceDisplay::new(true);
            display.event(BeginEntry {
                previous_owns_simulation: true,
            });
            if entry == Entry::RetryResources {
                display.event(ResourceFailed {
                    attempt: 1,
                    retryable: true,
                });
            } else if entry != Entry::Loading {
                display.event(ResourcesReady { attempt: 1 });
                if entry == Entry::Active {
                    display.event(FramePresented);
                }
            }
            let epoch = display.plan().frame_epoch;
            let failed = display.event(DeviceFailed);
            assert_eq!(failed.release_candidate, entry != Entry::RetryResources);
            assert_eq!(failed.release_previous, entry != Entry::Active);
            assert!(failed.plan.fatal_device);
            assert_ne!(failed.plan.frame_epoch, epoch);
            assert_eq!(failed.plan.action, Wait);
            assert_eq!(failed.plan.backdrop, RaceBackdrop::Clear);
            assert_eq!(failed.plan.notice, Some(RaceDisplayNotice::GraphicsError));
            for event in [
                DeviceFailed,
                DeviceRestored,
                SurfaceAvailable { available: true },
                FrameFailed,
            ] {
                let ignored = display.event(event);
                assert_eq!(ignored.plan, failed.plan);
                assert!(!ignored.release_candidate && !ignored.release_previous);
            }
            let closed = display.event(PromptInput {
                intent: RaceDisplayPromptIntent::Accept,
            });
            assert_eq!(closed.plan.action, RaceDisplayAction::Exit);
            assert!(closed.plan.fatal_device && !closed.plan.restart_previous_simulation);
        }

        let mut display = NormalRaceDisplay::new(true);
        display.event(ResourcesReady { attempt: 1 });
        assert!(display.event(FrameFailed).release_candidate);
        let upgrade = display.event(DeviceFailed);
        assert!(upgrade.plan.fatal_device && upgrade.release_previous);
        assert!(!upgrade.release_candidate);
    }

    #[test]
    fn recovery_draw_clock_reuses_the_last_sample_and_rebases_only_once() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(ResourcesReady { attempt: 1 });
        let initial = display.draw_clock(100., false, None).unwrap().unwrap();
        assert_eq!(initial.update_at_ms, 100.);
        display.event(FramePresented);
        display.draw_clock(116., false, None).unwrap();
        display.event(DeviceLost);
        assert!(display.draw_clock(400., false, None).unwrap().is_none());
        display.event(DeviceRestored);
        let held = display.draw_clock(516., false, None).unwrap().unwrap();
        assert_eq!(
            held,
            RaceDrawClock {
                update_at_ms: 116.,
                advance_input: false,
                origin_adjustment_ms: 0.
            }
        );
        assert_eq!(display.draw_clock(532., false, None).unwrap(), Some(held));
        display.event(FramePresented);
        let resumed = display.draw_clock(548., false, None).unwrap().unwrap();
        assert_eq!(resumed.update_at_ms, 548.);
        assert!(resumed.advance_input);
        assert_eq!(resumed.origin_adjustment_ms, 416.);
        assert_eq!(
            resumed.update_at_ms - resumed.origin_adjustment_ms - held.update_at_ms,
            16.
        );
        assert_eq!(
            display
                .draw_clock(564., false, None)
                .unwrap()
                .unwrap()
                .origin_adjustment_ms,
            0.
        );

        display.event(SurfaceAvailable { available: false });
        display.event(SurfaceAvailable { available: true });
        let held = display.draw_clock(800., true, None).unwrap().unwrap();
        assert!(!held.advance_input);
        assert_eq!(held.update_at_ms, 564.);
        display.event(FramePresented);
        assert_eq!(
            display
                .draw_clock(816., true, None)
                .unwrap()
                .unwrap()
                .origin_adjustment_ms,
            0.
        );
        assert!(display.draw_clock(815., true, None).is_err());
        display.event(RaceRestarted);
        assert_eq!(
            display
                .draw_clock(832., false, None)
                .unwrap()
                .unwrap()
                .update_at_ms,
            832.
        );
    }

    #[test]
    fn finished_race_recovery_keeps_the_pending_pose_and_applies_one_frame_budget() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(ResourcesReady { attempt: 1 });
        display.draw_clock(100., false, None).unwrap();
        display.event(FramePresented);
        display.stage_finish_event();
        display.event(DeviceLost);
        display.event(DeviceRestored);
        for now in [480., 500.] {
            let json = display.draw_clock_json(now, false, Some(100.)).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&json).unwrap(),
                serde_json::json!({
                    "updateAtMs": 100., "advanceInput": false, "originAdjustmentMs": 0.,
                })
            );
        }
        display.event(FinishPresented {
            stage: FinishStage::Finish,
            results_visible: false,
            lifecycle_complete: false,
            cue_complete: false,
            settlement_complete: false,
        });
        let resumed = display
            .draw_clock(680., false, Some(100.))
            .unwrap()
            .unwrap();
        assert_eq!(resumed.update_at_ms - resumed.origin_adjustment_ms, 200.);
        let still_pending = display
            .draw_clock(696., false, Some(100.))
            .unwrap()
            .unwrap();
        assert!(!still_pending.advance_input);
        assert_eq!(still_pending.update_at_ms, 680.);
    }

    #[test]
    fn previous_frame_survives_resource_retry_and_unaccepted_first_frame() {
        let mut display = NormalRaceDisplay::new(true);
        assert_eq!(display.plan().action, LoadResources { attempt: 1 });
        let failed = display.event(ResourceFailed {
            attempt: 1,
            retryable: true,
        });
        assert!(failed.release_candidate);
        assert_eq!(failed.plan.backdrop, RaceBackdrop::RetainPrevious);
        assert_eq!(
            display.event(RetryResources).plan.action,
            LoadResources { attempt: 2 }
        );
        assert_eq!(
            display.event(ResourcesReady { attempt: 1 }).plan.action,
            LoadResources { attempt: 2 }
        );
        assert_eq!(
            display.event(ResourcesReady { attempt: 2 }).plan.action,
            Draw {
                advance_clock: false
            }
        );
        assert!(!display.event(SurfaceRetry).release_previous);
        let submitted = display.event(FramePresented);
        assert!(submitted.release_previous);
        assert_eq!(submitted.plan.backdrop, RaceBackdrop::RetainRace);
        assert_eq!(
            submitted.plan.action,
            Draw {
                advance_clock: true
            }
        );
        assert!(!display.event(FramePresented).release_previous);
    }

    #[test]
    fn managed_entry_releases_simulation_before_load_and_reopens_previous_after_dismissal() {
        let mut display = NormalRaceDisplay::new(true);
        let begin = BeginEntry {
            previous_owns_simulation: true,
        };
        let opening = display.event(begin.clone());
        assert!(opening.release_previous_simulation && !opening.release_previous);
        assert_eq!(opening.plan.backdrop, RaceBackdrop::RetainPrevious);
        assert!(!display.event(begin).release_previous_simulation);
        let failed = display.event(ResourceFailed {
            attempt: 1,
            retryable: false,
        });
        assert!(failed.release_candidate && !failed.release_previous);
        assert_eq!(failed.plan.action, Wait);
        assert_eq!(failed.plan.prompt, Some(RaceDisplayPrompt::Dismiss));
        assert_eq!(failed.plan.notice, Some(RaceDisplayNotice::ResourceError));
        let left = display.event(RaceDisplayEvent::Exit);
        assert_eq!(left.plan.action, ReturnToPrevious);
        assert!(left.plan.restart_previous_simulation);
        assert_eq!(left.plan.backdrop, RaceBackdrop::RetainPrevious);
        assert!(!left.release_candidate && !left.release_previous);
    }

    #[test]
    fn managed_retry_waits_for_surface_and_expired_backdrop_releases_once() {
        let mut display = NormalRaceDisplay::new(true);
        display.event(BeginEntry {
            previous_owns_simulation: false,
        });
        display.event(SurfaceAvailable { available: false });
        assert_eq!(display.plan().action, Wait);
        let fail = display.event(ResourceFailed {
            attempt: 1,
            retryable: true,
        });
        assert!(fail.release_candidate);
        assert_eq!(fail.plan.prompt, Some(RaceDisplayPrompt::RetryOrLeave));
        assert_eq!(display.event(RetryResources).plan.action, Wait);
        assert!(
            display
                .event(BackdropUnavailable {
                    backdrop: RaceBackdrop::RetainPrevious
                })
                .release_previous
        );
        assert!(
            !display
                .event(BackdropUnavailable {
                    backdrop: RaceBackdrop::RetainPrevious
                })
                .release_previous
        );
        assert_eq!(
            display
                .event(SurfaceAvailable { available: true })
                .plan
                .action,
            LoadResources { attempt: 2 }
        );
        assert_eq!(
            display.event(ResourcesReady { attempt: 1 }).plan.action,
            LoadResources { attempt: 2 }
        );
        assert_eq!(
            display.event(RaceDisplayEvent::Exit).plan.action,
            RaceDisplayAction::Exit
        );
    }

    #[test]
    fn late_frame_notifications_cannot_acknowledge_a_recovered_surface() {
        let mut display = NormalRaceDisplay::new(true);
        display.event(ResourcesReady { attempt: 1 });
        let invalidated = display.plan().frame_epoch;
        display.event(DeviceLost);
        display.event(DeviceRestored);
        let stale = |name| format!(r#"{{"event":"{name}","frameEpoch":{invalidated}}}"#);
        for name in ["framePresented", "frameFailed", "surfaceRetry"] {
            let result: serde_json::Value =
                serde_json::from_str(&display.event_json(&stale(name)).unwrap()).unwrap();
            assert_eq!(result["releasePrevious"], false);
            assert_eq!(result["releaseCandidate"], false);
            assert_eq!(result["plan"]["action"]["advanceClock"], false);
        }
        assert!(display.event(FramePresented).release_previous);
    }

    #[test]
    fn restart_waits_for_the_new_countdown_without_a_graphics_notice() {
        let mut display = NormalRaceDisplay::new(false);
        assert_eq!(display.plan().fixed_draw(0), None);
        let first = display.event(ResourcesReady { attempt: 1 });
        assert_eq!(first.plan.fixed_draw(0), Some(FixedRaceDraw::Prime));
        assert_eq!(first.plan.fixed_draw(1), Some(FixedRaceDraw::Repeat));
        assert_eq!(FixedRaceDraw::Prime.render_remainder_ms(1.75), 0.);
        assert_eq!(FixedRaceDraw::Repeat.render_remainder_ms(1.75), 0.);
        display.event(FramePresented);
        assert_eq!(display.plan().fixed_draw(2), Some(FixedRaceDraw::Advance));
        assert_eq!(FixedRaceDraw::Advance.render_remainder_ms(1.75), 1.75);
        let previous = display.plan().frame_epoch;
        let retry = display.event(RaceRestarted);
        assert_eq!(retry.plan.backdrop, RaceBackdrop::RetainRace);
        assert_eq!(retry.plan.notice, None);
        assert_eq!(
            retry.plan.action,
            Draw {
                advance_clock: false
            }
        );
        assert_ne!(retry.plan.frame_epoch, previous);
        assert_eq!(retry.plan.fixed_draw(0), Some(FixedRaceDraw::Prime));
        let recovering = display.event(SurfaceRetry).plan;
        assert_eq!(recovering.fixed_draw(1), Some(FixedRaceDraw::Repeat));
        assert_eq!(recovering.fixed_draw(5), Some(FixedRaceDraw::Repeat));
        assert_eq!(
            display.event(FramePresented).plan.action,
            Draw {
                advance_clock: true
            }
        );
    }

    #[test]
    fn loss_during_resource_prompt_restores_before_the_next_attempt() {
        let mut display = NormalRaceDisplay::new(true);
        display.event(BeginEntry {
            previous_owns_simulation: false,
        });
        display.event(ResourceFailed {
            attempt: 1,
            retryable: true,
        });
        assert_eq!(
            display.event(DeviceLost).plan.prompt,
            Some(RaceDisplayPrompt::RetryOrLeave)
        );
        assert_eq!(display.event(RetryResources).plan.action, RestoreDevice);
        assert_eq!(
            display.event(DeviceRestored).plan.action,
            LoadResources { attempt: 2 }
        );
    }

    #[test]
    fn loss_and_hidden_surface_hold_the_race_clock_until_a_frame_is_accepted() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(ResourcesReady { attempt: 1 });
        display.event(FramePresented);
        display.event(SurfaceAvailable { available: false });
        assert_eq!(display.event(DeviceLost).plan.action, Wait);
        assert_eq!(display.event(FramePresented).plan.action, Wait);
        assert_eq!(
            display
                .event(SurfaceAvailable { available: true })
                .plan
                .action,
            RestoreDevice
        );
        assert_eq!(
            display.event(DeviceRestored).plan.action,
            Draw {
                advance_clock: false
            }
        );
        assert_eq!(
            display.event(SurfaceRetry).plan.action,
            Draw {
                advance_clock: false
            }
        );
        assert_eq!(
            display.event(FramePresented).plan.action,
            Draw {
                advance_clock: true
            }
        );
    }

    #[test]
    fn loading_rebuild_keeps_the_pending_resource_attempt() {
        let mut display = NormalRaceDisplay::new(true);
        assert_eq!(display.event(DeviceLost).plan.action, RestoreDevice);
        let ready = display
            .event_json(r#"{"event":"resourcesReady","attempt":1}"#)
            .unwrap();
        let wire: serde_json::Value = serde_json::from_str(&ready).unwrap();
        assert_eq!(wire["plan"]["action"]["action"], "restoreDevice");
        assert_eq!(wire["plan"]["backdrop"], "retainPrevious");
        let recovered = display.event(DeviceRestored);
        assert_eq!(
            recovered.plan.action,
            Draw {
                advance_clock: false
            }
        );
        assert_eq!(recovered.plan.backdrop, RaceBackdrop::RetainPrevious);
        assert!(display.event(FramePresented).release_previous);
    }

    #[test]
    fn loading_status_replaces_the_previous_title_and_clears_when_ready() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(BeginEntry {
            previous_owns_simulation: false,
        });
        display.event(LoadingStatus {
            message: "正在读取客户端资源包…".into(),
        });
        assert_eq!(display.loading_status(), Some("正在读取客户端资源包…"));

        display.event(LoadingStatus {
            message: "正在解析赛道 village_R01…".into(),
        });
        assert_eq!(display.loading_status(), Some("正在解析赛道 village_R01…"));

        display.event(ResourcesReady { attempt: 1 });
        assert_eq!(display.loading_status(), None);
    }

    #[test]
    fn result_confirmation_keeps_the_race_owned_until_the_player_acts() {
        let mut display = NormalRaceDisplay::new(false).with_result_confirmation();
        display.event(ResourcesReady { attempt: 1 });
        display.event(FramePresented);
        assert!(!display.can_dismiss_results(true, true, true));
        let update = display.event(FinishPresented {
            stage: FinishStage::Results,
            results_visible: true,
            lifecycle_complete: true,
            cue_complete: true,
            settlement_complete: true,
        });
        assert!(!update.release_candidate);
        assert_eq!(
            update.plan.action,
            Draw {
                advance_clock: true
            }
        );
        assert!(!display.can_dismiss_results(true, false, true));
        assert!(!display.can_dismiss_results(true, true, false));
        assert!(!display.can_dismiss_results(false, true, true));
        assert!(display.can_dismiss_results(true, true, true));
        display.event(RaceRestarted);
        assert!(!display.can_dismiss_results(true, true, true));
    }

    #[test]
    fn finish_waits_for_visible_results_audio_settlement_and_lifecycle() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(ResourcesReady { attempt: 1 });
        display.event(FramePresented);
        display.stage_finish_event();
        assert_eq!(display.finish_step(500., 100.), None);
        let presented = |results_visible, lifecycle_complete, cue_complete, settlement_complete| {
            FinishPresented {
                stage: FinishStage::Results,
                results_visible,
                lifecycle_complete,
                cue_complete,
                settlement_complete,
            }
        };
        assert!(
            !display
                .event(presented(false, true, true, true))
                .release_candidate
        );
        assert_eq!(display.finish_step(500., 100.), Some(100.));
        display.event(SurfaceRetry);
        assert_eq!(display.finish_step(500., 100.), None);
        assert!(
            !display
                .event(presented(true, false, true, true))
                .release_candidate
        );
        assert!(
            !display
                .event(presented(true, true, false, true))
                .release_candidate
        );
        assert!(
            !display
                .event(presented(true, true, true, false))
                .release_candidate
        );

        let mut dismiss = NormalRaceDisplay::new(false);
        dismiss.event(ResourcesReady { attempt: 1 });
        dismiss.event(FramePresented);
        dismiss.stage_finish_event();
        dismiss.event(presented(true, false, true, true));
        assert_eq!(
            dismiss
                .event(DismissResults {
                    lifecycle_complete: false,
                    cue_complete: true,
                    settlement_complete: true,
                })
                .plan
                .action,
            Draw { advance_clock: true }
        );
        assert_eq!(
            dismiss
                .event(DismissResults {
                    lifecycle_complete: true,
                    cue_complete: true,
                    settlement_complete: false,
                })
                .plan
                .action,
            Draw { advance_clock: true }
        );
        assert_eq!(
            dismiss
                .event(DismissResults {
                    lifecycle_complete: true,
                    cue_complete: true,
                    settlement_complete: true,
                })
                .plan
                .action,
            RaceDisplayAction::Exit
        );
        let done = display.event(presented(true, true, true, true));
        assert_eq!(done.plan.action, RaceDisplayAction::Exit);
        assert!(done.release_candidate);
        assert!(
            !display
                .event(presented(true, true, true, true))
                .release_candidate
        );
    }

    #[test]
    fn terminal_failures_release_only_the_candidate_and_keep_fallback() {
        let mut display = NormalRaceDisplay::new(true);
        display.event(ResourcesReady { attempt: 1 });
        let failed = display.event(FrameFailed);
        assert_eq!(failed.plan.action, ReturnToPrevious);
        assert!(failed.release_candidate && !failed.release_previous);
        assert!(!display.event(RaceDisplayEvent::Exit).release_candidate);

        let mut display = NormalRaceDisplay::new(false);
        display.event(ResourcesReady { attempt: 1 });
        display.event(FramePresented);
        display.event(DeviceLost);
        assert_eq!(
            display.event(DeviceFailed).plan.action,
            RaceDisplayAction::Exit
        );
        assert!(!display.event(DeviceFailed).release_candidate);

        let mut display = NormalRaceDisplay::new(false);
        let failed = display.event(ResourceFailed {
            attempt: 1,
            retryable: false,
        });
        assert_eq!(failed.plan.notice, Some(RaceDisplayNotice::ResourceError));
        assert_eq!(failed.plan.action, RaceDisplayAction::Exit);
    }
}

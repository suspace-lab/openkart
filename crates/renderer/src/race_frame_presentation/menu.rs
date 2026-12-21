//! Arbitration for ordinary browser-race menus. The existing lifecycle owns
//! the clock, and the host executes each accepted command synchronously.
use openkart_race_hud::presentation::{pause_command, PauseCommand, PauseIntent, PauseMenuInput};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Rewind {
    #[default]
    None,
    Waiting,
    Animating,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Context {
    pub input_active: bool,
    pub surface_ready: bool,
    #[serde(default)]
    pub finish_menu: bool,
    #[serde(default)]
    pub rewind: Rewind,
    #[serde(default)]
    pub touch_enabled: bool,
}

impl Context {
    fn available(self) -> bool {
        self.input_active && self.surface_ready
    }

    fn settings_phase(self, phase: u32) -> bool {
        self.touch_enabled && self.rewind == Rewind::None && matches!(phase, 1 | 2 | 5)
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Intent {
    Escape,
    Toggle,
    Resume,
    Retry,
    Leave,
    Suspend,
    InvalidateTouchResume,
    OpenTouchSettings,
    CloseTouchSettings,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    pub intent: Intent,
    pub context: Context,
    /// The dialog that issued a close callback.
    pub settings_id: Option<u32>,
    #[serde(default)]
    pub editing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Action {
    OpenTouchSettings,
    CloseTouchSettings,
    CancelTouchEdit,
    CancelRewind,
    DismissResults,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Decision {
    command: Option<PauseCommand>,
    action: Option<Action>,
    settings_id: Option<u32>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct View {
    pub settings_id: Option<u32>,
    pub settings_available: bool,
    #[serde(skip)]
    pub pause: PauseMenuInput,
}

struct Settings {
    id: u32,
    was_driving: bool,
}

#[derive(bevy::prelude::Component, Default)]
pub(super) struct State {
    generation: u32,
    next_id: u32,
    settings: Option<Settings>,
}

pub(super) fn update<T>(
    world: &mut bevy::prelude::World,
    session: u32,
    race: u32,
    project: impl FnOnce(&mut State, u32, u32, u32) -> T,
) -> Result<T, crate::RuntimeError> {
    use crate::{engine_frame, race_lifecycle, RuntimeError, RuntimeErrorExt};
    let entity = race_lifecycle::race_entity(world, session, race)
        .ok_or_else(|| RuntimeError::message("Foreign or stale ordinary menu owner"))?;
    let life = world
        .get::<race_lifecycle::Lifecycle>(entity)
        .filter(|life| life.is_ordinary_solo())
        .ok_or_else(|| RuntimeError::message("Ordinary menu requires a solo race"))?;
    let (phase, resume_phase) = life.menu_phases();
    let generation = engine_frame::revision(world, session, race)?.generation;
    if let Some(mut state) = world.get_mut::<State>(entity) {
        return Ok(project(&mut state, generation, phase, resume_phase));
    }
    let mut state = State::default();
    let result = project(&mut state, generation, phase, resume_phase);
    world.entity_mut(entity).insert(state);
    Ok(result)
}

impl State {
    fn sync(&mut self, generation: u32, phase: u32, context: Context) {
        if self.generation != generation || !context.settings_phase(phase) {
            self.settings = None;
        } else if !context.available() {
            self.invalidate_resume();
        }
        self.generation = generation;
    }

    fn invalidate_resume(&mut self) {
        if let Some(settings) = &mut self.settings {
            settings.was_driving = false;
        }
    }

    pub fn view(&mut self, generation: u32, phase: u32, context: Context) -> View {
        self.sync(generation, phase, context);
        View {
            settings_id: self.settings.as_ref().map(|settings| settings.id),
            settings_available: self.settings.is_none()
                && context.available()
                && context.settings_phase(phase),
            pause: PauseMenuInput {
                requested: false,
                finish_menu: context.finish_menu && phase == 4,
                suppressed: context.rewind != Rewind::None || self.settings.is_some(),
            },
        }
    }

    pub fn decide(
        &mut self,
        generation: u32,
        phase: u32,
        resume_phase: u32,
        request: Request,
    ) -> Decision {
        use Intent::*;
        let context = request.context;
        let view = self.view(generation, phase, context);
        let mut decision = Decision {
            settings_id: view.settings_id,
            ..Default::default()
        };
        match request.intent {
            Suspend | InvalidateTouchResume => {
                self.invalidate_resume();
                if matches!(request.intent, Suspend) {
                    decision.command = pause_command(phase, PauseIntent::Suspend);
                }
            }
            CloseTouchSettings
                if self
                    .settings
                    .as_ref()
                    .is_some_and(|entry| Some(entry.id) == request.settings_id) =>
            {
                return self.close(phase, resume_phase, context);
            }
            _ if !context.available() => {}
            Escape if self.settings.is_some() => {
                if request.editing {
                    decision.action = Some(Action::CancelTouchEdit);
                } else {
                    return self.close(phase, resume_phase, context);
                }
            }
            Escape if context.rewind == Rewind::Waiting => {
                decision.action = Some(Action::CancelRewind)
            }
            _ if context.rewind != Rewind::None || self.settings.is_some() => {}
            Escape | Toggle | Leave if view.pause.finish_menu => {
                decision.action = Some(Action::DismissResults)
            }
            Retry if view.pause.finish_menu => decision.command = Some(PauseCommand::Retry),
            OpenTouchSettings if view.settings_available => {
                self.next_id = self.next_id.wrapping_add(1);
                let id = self.next_id;
                self.settings = Some(Settings {
                    id,
                    was_driving: phase == 2,
                });
                decision = Decision {
                    command: pause_command(phase, PauseIntent::Toggle).filter(|_| phase != 5),
                    action: Some(Action::OpenTouchSettings),
                    settings_id: Some(id),
                };
            }
            Escape | Toggle => decision.command = pause_command(phase, PauseIntent::Toggle),
            Resume => decision.command = pause_command(phase, PauseIntent::Resume),
            Retry => decision.command = pause_command(phase, PauseIntent::Retry),
            Leave => decision.command = pause_command(phase, PauseIntent::Leave),
            OpenTouchSettings | CloseTouchSettings => {}
        }
        decision
    }

    fn close(&mut self, phase: u32, resume_phase: u32, context: Context) -> Decision {
        let settings = self.settings.take().expect("accepted touch settings");
        Decision {
            command: (settings.was_driving
                && phase == 5
                && resume_phase == 2
                && context.available())
            .then_some(PauseCommand::Resume),
            action: Some(Action::CloseTouchSettings),
            settings_id: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context {
            input_active: true,
            surface_ready: true,
            finish_menu: false,
            rewind: Rewind::None,
            touch_enabled: true,
        }
    }

    fn request(intent: Intent, context: Context) -> Request {
        Request {
            intent,
            context,
            settings_id: None,
            editing: false,
        }
    }

    fn close(context: Context, settings_id: Option<u32>) -> Request {
        Request {
            settings_id,
            ..request(Intent::CloseTouchSettings, context)
        }
    }

    #[test]
    fn touch_settings_resumes_only_a_pause_it_took_from_driving() {
        for (phase, resume_phase, should_resume) in [(1, 1, false), (2, 2, true), (5, 2, false)] {
            let mut state = State::default();
            let context = context();
            let opened = state.decide(
                1,
                phase,
                resume_phase,
                request(Intent::OpenTouchSettings, context),
            );
            assert_eq!(opened.action, Some(Action::OpenTouchSettings));
            assert_eq!(opened.command, (phase != 5).then_some(PauseCommand::Pause));
            assert!(!state.view(1, 5, context).settings_available);
            assert!(state.view(1, 5, context).pause.suppressed);
            assert_eq!(
                state
                    .decide(1, 5, resume_phase, request(Intent::Resume, context))
                    .command,
                None
            );
            let closed = state.decide(1, 5, resume_phase, close(context, opened.settings_id));
            assert_eq!(closed.action, Some(Action::CloseTouchSettings));
            assert_eq!(
                closed.command,
                should_resume.then_some(PauseCommand::Resume)
            );
            assert!(!state.view(1, 5, context).pause.suppressed);
            assert_eq!(
                state.decide(1, 5, resume_phase, close(context, opened.settings_id)),
                Decision::default()
            );
        }
    }

    #[test]
    fn touch_settings_loses_resume_on_focus_device_and_generation_changes() {
        let active = context();
        let mut state = State::default();
        for intent in [Intent::Suspend, Intent::InvalidateTouchResume] {
            let open = state.decide(5, 2, 2, request(Intent::OpenTouchSettings, active));
            assert_eq!(state.decide(5, 5, 2, request(intent, active)).command, None);
            assert_eq!(
                state
                    .decide(5, 5, 2, close(active, open.settings_id))
                    .command,
                None
            );
        }
        for context in [
            Context {
                input_active: false,
                ..active
            },
            Context {
                surface_ready: false,
                ..active
            },
        ] {
            let open = state.decide(5, 2, 2, request(Intent::OpenTouchSettings, active));
            assert!(!state.view(5, 5, context).settings_available);
            assert_eq!(
                state
                    .decide(5, 5, 2, close(active, open.settings_id))
                    .command,
                None
            );
        }
        let old = state.decide(5, 2, 2, request(Intent::OpenTouchSettings, active));
        assert_eq!(state.view(6, 1, active).settings_id, None);
        let next = state.decide(6, 2, 2, request(Intent::OpenTouchSettings, active));
        assert_ne!(old.settings_id, next.settings_id);
        assert_eq!(
            state
                .decide(6, 5, 2, close(active, old.settings_id))
                .command,
            None
        );
        assert_eq!(
            state
                .decide(6, 5, 2, close(active, next.settings_id))
                .command,
            Some(PauseCommand::Resume)
        );
    }

    #[test]
    fn escape_orders_editor_rewind_results_and_ordinary_pause() {
        let active = context();
        let mut state = State::default();
        assert_eq!(
            state
                .decide(1, 2, 2, request(Intent::Escape, active))
                .command,
            Some(PauseCommand::Pause)
        );
        assert_eq!(
            state
                .decide(1, 5, 2, request(Intent::Escape, active))
                .command,
            Some(PauseCommand::Resume)
        );
        state.decide(1, 5, 2, request(Intent::OpenTouchSettings, active));
        let editing = Request {
            editing: true,
            ..request(Intent::Escape, active)
        };
        assert_eq!(
            state.decide(1, 5, 2, editing).action,
            Some(Action::CancelTouchEdit)
        );
        assert_eq!(
            state
                .decide(1, 5, 2, request(Intent::Escape, active))
                .action,
            Some(Action::CloseTouchSettings)
        );

        for rewind in [Rewind::Waiting, Rewind::Animating] {
            let context = Context { rewind, ..active };
            assert!(state.view(1, 5, context).pause.suppressed);
            assert_eq!(
                state.decide(1, 5, 2, request(Intent::OpenTouchSettings, context)),
                Decision::default()
            );
            assert_eq!(
                state
                    .decide(1, 5, 2, request(Intent::Escape, context))
                    .action,
                (rewind == Rewind::Waiting).then_some(Action::CancelRewind)
            );
        }

        assert_eq!(
            state.decide(1, 3, 2, request(Intent::OpenTouchSettings, active)),
            Decision::default()
        );
        let finish = Context {
            finish_menu: true,
            ..active
        };
        assert_eq!(
            state.decide(1, 4, 2, request(Intent::OpenTouchSettings, finish)),
            Decision::default()
        );
        assert_eq!(
            state
                .decide(1, 4, 2, request(Intent::Escape, finish))
                .action,
            Some(Action::DismissResults)
        );
        assert_eq!(
            state
                .decide(1, 4, 2, request(Intent::Retry, finish))
                .command,
            Some(PauseCommand::Retry)
        );
        assert_eq!(
            state.decide(1, 4, 2, request(Intent::Leave, finish)).action,
            Some(Action::DismissResults)
        );
        assert_eq!(
            state.decide(1, 4, 2, request(Intent::Resume, finish)),
            Decision::default()
        );
        assert!(state.view(1, 4, finish).pause.finish_menu);
    }
}

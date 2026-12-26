//! HUD timing and visibility projected from the running race lifecycle.
use crate::orchestrator::{AttributeKind, NodePatch};
use serde::{Deserialize, Serialize};

pub const COUNTDOWN_MS: f64 = 3000.;

/// Camera selection is independent of the field clock used by both HUD and sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObserverView {
    pub seat: usize,
    pub fixed_camera: bool,
    pub settled: bool,
}

impl ObserverView {
    /// Only the final receipt ends spectating, even if the primary driver retires.
    pub fn phase(self, primary: u32) -> u32 {
        match primary {
            _ if self.settled => 4,
            3 | 4 => 2,
            _ => primary,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CountdownDisplay {
    /// Anchor for the pack's ControlWindow or classic 1s action. The asset
    /// controls its own duration, which can include the GO tail.
    pub control_start_ms: Option<f64>,
    /// Numeric/touch countdown before GO, independent of the authored tail.
    pub visible: bool,
    pub elapsed_seconds: f64,
    pub seconds_remaining: u32,
}

impl CountdownDisplay {
    pub fn scheduled_start(phase: u32, step: u32, go_ms: f64) -> Option<f64> {
        ((phase == 1 && step >= 2) || phase == 2)
            .then_some(go_ms - COUNTDOWN_MS)
            .filter(|start| *start >= 0.)
    }

    pub fn from_lifecycle(phase: u32, step: u32, go_ms: f64, time_ms: f64) -> Self {
        let control_start_ms =
            Self::scheduled_start(phase, step, go_ms).filter(|start| *start <= time_ms);
        Self {
            control_start_ms,
            visible: control_start_ms.is_some() && phase == 1 && time_ms < go_ms,
            elapsed_seconds: control_start_ms
                .map_or(0., |start| ((time_ms - start) / 1000.).clamp(0., 3.)),
            seconds_remaining: if phase == 1 {
                ((go_ms - time_ms) / 1000.).ceil().clamp(0., 3.) as u32
            } else {
                0
            },
        }
    }

    pub fn scene_start(self, time_ms: f64, authored_duration: f64) -> Option<f64> {
        self.control_start_ms
            .filter(|start| time_ms >= *start && time_ms < *start + authored_duration)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudTiming {
    pub phase: u32,
    pub time_ms: f64,
    pub elapsed_ms: f64,
    pub paused: bool,
    pub resetting: bool,
    pub countdown: CountdownDisplay,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PauseMenuInput {
    /// A menu request independent of the running clock, such as multiplayer.
    pub requested: bool,
    pub finish_menu: bool,
    pub suppressed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudPresentation {
    pub timing: HudTiming,
    pub screen_visible: bool,
    pub pause_menu_visible: bool,
    pub pause_cancel_visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<crate::finish::FinishFrame>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct HudPresentationNodes {
    pub screen: Option<u32>,
    pub pause: Option<u32>,
    pub cancel: Option<u32>,
    pub countdown: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PauseButtons {
    pub resume: Option<u32>,
    pub retry: Option<u32>,
    pub leave: Option<u32>,
}

impl PauseButtons {
    pub fn node(self, intent: PauseIntent) -> Option<u32> {
        match intent {
            PauseIntent::Resume => self.resume,
            PauseIntent::Retry => self.retry,
            PauseIntent::Leave => self.leave,
            _ => None,
        }
    }

    pub fn intent(self, node: u32) -> Option<PauseIntent> {
        [
            (self.resume, PauseIntent::Resume),
            (self.retry, PauseIntent::Retry),
            (self.leave, PauseIntent::Leave),
        ]
        .into_iter()
        .find_map(|(id, intent)| (id == Some(node)).then_some(intent))
    }

    pub fn contains(self, node: u32) -> bool {
        self.intent(node).is_some()
    }

    /// Move through the authored pause actions in visual order: retry, leave,
    /// then the caption's resume button. Direction selects which way to cycle.
    pub fn next_focus(self, current: Option<PauseIntent>, direction: i8) -> Option<PauseIntent> {
        let actions = [PauseIntent::Retry, PauseIntent::Leave, PauseIntent::Resume]
            .into_iter()
            .filter(|intent| self.node(*intent).is_some())
            .collect::<Vec<_>>();
        next_pause_focus(&actions, current, direction)
    }
}

/// Cycle through the actions offered by a menu in its visual order.
pub fn next_pause_focus(
    actions: &[PauseIntent],
    current: Option<PauseIntent>,
    direction: i8,
) -> Option<PauseIntent> {
    if actions.is_empty() {
        return None;
    }
    let index = current
        .and_then(|focus| actions.iter().position(|action| *action == focus))
        .map(|index| {
            (index as isize + isize::from(direction)).rem_euclid(actions.len() as isize) as usize
        })
        .unwrap_or_else(|| if direction < 0 { actions.len() - 1 } else { 0 });
    Some(actions[index])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseIntent {
    Suspend,
    Toggle,
    Escape,
    Resume,
    Retry,
    Leave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseCommand {
    CancelInput,
    Pause,
    Resume,
    Retry,
    Leave,
}

#[derive(Default)]
pub struct PausePointer {
    pressed: Option<PauseIntent>,
}

impl PausePointer {
    pub fn pressed(&self) -> Option<PauseIntent> {
        self.pressed
    }

    pub fn press(&mut self, hit: Option<PauseIntent>) {
        self.pressed = hit;
    }

    pub fn release(&mut self, hit: Option<PauseIntent>) -> Option<PauseIntent> {
        self.pressed.take().filter(|pressed| Some(*pressed) == hit)
    }
}

#[derive(Default)]
pub struct PauseKeyboard {
    focused: Option<PauseIntent>,
    pressed: Option<PauseIntent>,
}

impl PauseKeyboard {
    pub fn focused(&self) -> Option<PauseIntent> {
        self.focused
    }

    pub fn pressed(&self) -> Option<PauseIntent> {
        self.pressed
    }

    pub fn select(&mut self, focus: Option<PauseIntent>) {
        if self.focused != focus {
            self.pressed = None;
        }
        self.focused = focus;
    }

    /// Start the visual pressed state for the focused action. Activation is
    /// returned only by `release`, so holding Enter/Space never fires early.
    pub fn press(&mut self) -> Option<PauseIntent> {
        self.pressed = self.focused;
        self.pressed
    }

    pub fn release(&mut self) -> Option<PauseIntent> {
        self.pressed
            .take()
            .filter(|pressed| Some(*pressed) == self.focused)
    }

    pub fn cancel(&mut self) {
        self.focused = None;
        self.pressed = None;
    }
}

/// Ordinary single-player menu policy. Escape toggles driving pause and is
/// ignored during countdown; the pause menu owns its explicit leave action.
pub fn pause_command(phase: u32, intent: PauseIntent) -> Option<PauseCommand> {
    match (phase, intent) {
        (2, PauseIntent::Suspend) => Some(PauseCommand::Pause),
        (0 | 1 | 3 | 4, PauseIntent::Suspend) => Some(PauseCommand::CancelInput),
        (5, PauseIntent::Toggle | PauseIntent::Escape | PauseIntent::Resume) => {
            Some(PauseCommand::Resume)
        }
        (5, PauseIntent::Retry) => Some(PauseCommand::Retry),
        (5, PauseIntent::Leave) => Some(PauseCommand::Leave),
        (2, PauseIntent::Escape) => Some(PauseCommand::Pause),
        (1 | 2, PauseIntent::Toggle) => Some(PauseCommand::Pause),
        _ => None,
    }
}

impl HudPresentation {
    pub fn new(timing: HudTiming, screen_visible: bool, menu: PauseMenuInput) -> Self {
        let pause_menu_visible =
            (timing.paused || menu.requested || menu.finish_menu) && !menu.suppressed;
        Self {
            timing,
            screen_visible,
            pause_menu_visible,
            pause_cancel_visible: pause_menu_visible && !menu.finish_menu,
            finish: None,
        }
    }

    pub fn with_finish(mut self, finish: Option<crate::finish::FinishFrame>) -> Self {
        if finish.is_some() {
            self.screen_visible = false;
        }
        self.finish = finish;
        self
    }

    pub fn countdown_start_ms(self) -> Option<f64> {
        self.screen_visible
            .then_some(self.timing.countdown.control_start_ms)
            .flatten()
    }

    /// Attribute changes for the existing NativeUI screen, pause and countdown
    /// owners. Node IDs belong to the caller's authored tree.
    pub fn patches(self, nodes: HudPresentationNodes) -> Vec<NodePatch> {
        let countdown = self.countdown_start_ms();
        let mut patches = Vec::new();
        for (node, visible) in [
            (nodes.screen, self.screen_visible),
            (nodes.pause, self.pause_menu_visible),
            (nodes.cancel, self.pause_cancel_visible),
            (nodes.countdown, countdown.is_some()),
        ] {
            if let Some(node) = node {
                patches.push(NodePatch {
                    node,
                    kind: AttributeKind::Visible,
                    value: visible.to_string(),
                });
            }
        }
        if let Some((node, start)) = nodes.countdown.zip(countdown) {
            patches.push(NodePatch {
                node,
                kind: AttributeKind::ControlStartMs,
                value: start.to_string(),
            });
        }
        patches
    }

    pub fn native_ui_patch(self, nodes: HudPresentationNodes) -> serde_json::Value {
        native_ui_patch(self.patches(nodes))
    }
}

pub fn native_ui_patch(patches: impl IntoIterator<Item = NodePatch>) -> serde_json::Value {
    native_ui_patch_with_offsets(patches, [])
}

pub fn native_ui_patch_with_offsets(
    patches: impl IntoIterator<Item = NodePatch>,
    offsets: impl IntoIterator<Item = (u32, f64)>,
) -> serde_json::Value {
    native_ui_patch_with_motion(patches, offsets, [])
}

pub(crate) fn native_ui_patch_with_motion(
    patches: impl IntoIterator<Item = NodePatch>,
    offsets: impl IntoIterator<Item = (u32, f64)>,
    motions: impl IntoIterator<Item = (u32, [f64; 2])>,
) -> serde_json::Value {
    use std::collections::BTreeMap;

    let mut rows = BTreeMap::<u32, serde_json::Value>::new();
    for patch in patches {
        let attribute = patch.attribute_name();
        rows.entry(patch.node).or_insert_with(|| serde_json::json!({"id": patch.node}))
            ["attrsPatch"][attribute] = patch.value.into();
    }
    for (id, horizontal) in offsets {
        rows.entry(id).or_insert_with(|| serde_json::json!({"id": id}))
            ["metaPatch"]["horizontal"] = horizontal.into();
    }
    for (id, offset) in motions {
        rows.entry(id).or_insert_with(|| serde_json::json!({"id": id}))
            ["metaPatch"]["motion"] = serde_json::json!({"offset": offset});
    }
    serde_json::json!({"nodes": rows.into_values().collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_menu_consumes_only_live_actions_and_matching_pointer_release() {
        assert_eq!(
            pause_command(1, PauseIntent::Toggle),
            Some(PauseCommand::Pause)
        );
        assert_eq!(pause_command(2, PauseIntent::Retry), None);
        assert_eq!(pause_command(1, PauseIntent::Escape), None);
        assert_eq!(pause_command(0, PauseIntent::Escape), None);
        assert_eq!(pause_command(2, PauseIntent::Escape), Some(PauseCommand::Pause));
        assert_eq!(pause_command(3, PauseIntent::Escape), None);
        assert_eq!(
            pause_command(5, PauseIntent::Escape),
            Some(PauseCommand::Resume)
        );
        assert_eq!(
            pause_command(5, PauseIntent::Retry),
            Some(PauseCommand::Retry)
        );
        assert_eq!(
            pause_command(5, PauseIntent::Leave),
            Some(PauseCommand::Leave)
        );
        assert_eq!(pause_command(4, PauseIntent::Toggle), None);
        let bindings = PauseButtons {
            retry: Some(3),
            leave: Some(4),
            resume: Some(5),
        };
        let mut pointer = PausePointer::default();
        pointer.press(bindings.intent(3));
        assert_eq!(pointer.release(bindings.intent(4)), None);
        pointer.press(bindings.intent(5));
        assert_eq!(
            pointer.release(bindings.intent(5)),
            Some(PauseIntent::Resume)
        );
        assert_eq!(pointer.release(bindings.intent(5)), None);
    }

    #[test]
    fn pause_keyboard_focus_cycles_and_activates_only_on_release() {
        let buttons = PauseButtons {
            resume: Some(1),
            retry: Some(2),
            leave: Some(3),
        };
        assert_eq!(buttons.next_focus(None, 1), Some(PauseIntent::Retry));
        assert_eq!(
            buttons.next_focus(Some(PauseIntent::Retry), 1),
            Some(PauseIntent::Leave)
        );
        assert_eq!(
            buttons.next_focus(Some(PauseIntent::Retry), -1),
            Some(PauseIntent::Resume)
        );

        let vertical = [PauseIntent::Resume, PauseIntent::Retry, PauseIntent::Leave];
        assert_eq!(
            next_pause_focus(&vertical, None, 1),
            Some(PauseIntent::Resume)
        );
        assert_eq!(
            next_pause_focus(&vertical, None, -1),
            Some(PauseIntent::Leave)
        );
        assert_eq!(
            next_pause_focus(&vertical, Some(PauseIntent::Leave), 1),
            Some(PauseIntent::Resume)
        );
        assert_eq!(next_pause_focus(&[], None, 1), None);

        let mut keyboard = PauseKeyboard::default();
        keyboard.select(Some(PauseIntent::Retry));
        assert_eq!(keyboard.press(), Some(PauseIntent::Retry));
        assert_eq!(keyboard.pressed(), Some(PauseIntent::Retry));
        assert_eq!(keyboard.release(), Some(PauseIntent::Retry));
        assert_eq!(keyboard.pressed(), None);

        keyboard.press();
        keyboard.select(Some(PauseIntent::Leave));
        assert_eq!(keyboard.pressed(), None);
        assert_eq!(keyboard.release(), None);
        keyboard.cancel();
        assert_eq!(keyboard.focused(), None);
    }

    #[test]
    fn countdown_uses_one_anchor_for_touch_native_ui_and_classic_action() {
        let early = CountdownDisplay::from_lifecycle(1, 1, 7000., 3999.);
        assert_eq!(early.control_start_ms, None);
        let count = CountdownDisplay::from_lifecycle(1, 2, 7000., 4750.);
        assert!(count.visible);
        assert_eq!(count.seconds_remaining, 3);
        assert_eq!(count.elapsed_seconds, 0.75);
        assert_eq!(count.scene_start(4750., 4000.), Some(4000.));
        let go = CountdownDisplay::from_lifecycle(2, 4, 7000., 7000.);
        assert!(!go.visible);
        assert_eq!(go.scene_start(7000., 4000.), Some(4000.));
        assert_eq!(go.scene_start(8000., 4000.), None);
    }

    #[test]
    fn native_ui_patches_hide_warp_countdown_and_gate_pause_controls() {
        let nodes = HudPresentationNodes {
            screen: Some(1),
            pause: Some(2),
            cancel: Some(3),
            countdown: Some(4),
        };
        let timing = HudTiming {
            paused: true,
            countdown: CountdownDisplay::from_lifecycle(1, 2, 7000., 4750.),
            ..Default::default()
        };
        let paused = HudPresentation::new(timing, true, PauseMenuInput::default());
        let patch = paused.native_ui_patch(nodes);
        assert_eq!(patch["nodes"][1]["attrsPatch"]["visible"], "true");
        assert_eq!(
            patch["nodes"][3]["attrsPatch"]["nativeControlStartMs"],
            "4000"
        );
        let suppressed = HudPresentation::new(
            timing,
            false,
            PauseMenuInput {
                suppressed: true,
                ..Default::default()
            },
        )
        .native_ui_patch(nodes);
        assert_eq!(suppressed["nodes"][0]["attrsPatch"]["visible"], "false");
        assert_eq!(suppressed["nodes"][1]["attrsPatch"]["visible"], "false");
        assert_eq!(suppressed["nodes"][3]["attrsPatch"]["visible"], "false");
        let finish = HudPresentation::new(
            HudTiming::default(),
            true,
            PauseMenuInput {
                finish_menu: true,
                ..Default::default()
            },
        )
        .native_ui_patch(nodes);
        assert_eq!(finish["nodes"][1]["attrsPatch"]["visible"], "true");
        assert_eq!(finish["nodes"][2]["attrsPatch"]["visible"], "false");
    }

    #[test]
    fn suspension_pauses_driving_once_and_preserves_an_existing_pause() {
        assert_eq!(pause_command(1, PauseIntent::Suspend), Some(PauseCommand::CancelInput));
        assert_eq!(pause_command(2, PauseIntent::Suspend), Some(PauseCommand::Pause));
        assert_eq!(pause_command(5, PauseIntent::Suspend), None);
        assert_eq!(pause_command(5, PauseIntent::Resume), Some(PauseCommand::Resume));
    }
}

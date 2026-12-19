//! The outer-frame ABI remains contiguous. Driver clients use semantic fields.
use super::{frame_word as word, Driver};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct DrivePacket {
    words: Vec<f64>,
}

pub(super) struct DriveFrameResult<'a> {
    pub(super) elapsed: f64,
    pub(super) append_team_charge: bool,
    pub(super) pop_team_charge: bool,
    pub(super) events: &'a [f64],
}

impl DrivePacket {
    pub(super) fn new(words: &[f64]) -> Self {
        Self {
            words: words.to_vec(),
        }
    }

    pub(super) fn header(&self) -> [f64; word::HEADER_WORDS] {
        self.words[..word::HEADER_WORDS].try_into().unwrap()
    }

    pub(super) fn accept_header(&mut self, words: &[f64]) {
        self.words[..word::HEADER_WORDS].copy_from_slice(&words[..word::HEADER_WORDS]);
    }

    pub(super) fn accept_frame<'a>(&mut self, words: &'a [f64]) -> DriveFrameResult<'a> {
        self.accept_header(words);
        let [elapsed, team_queue, _event_count, events @ ..] = &words[word::HEADER_WORDS..] else {
            unreachable!("Native outer frame returned an incomplete result")
        };
        let team_queue = *team_queue as u32;
        DriveFrameResult {
            elapsed: *elapsed,
            append_team_charge: team_queue & 2 != 0,
            pop_team_charge: team_queue & 1 != 0,
            events,
        }
    }

    pub(super) fn prepare_frame(
        &mut self,
        time: f64,
        input: &[f64],
        collision_scale: [f64; 3],
        team_queue: &[f64],
    ) {
        self.words[word::TIME] = time;
        let controls = &mut self.words[word::THROTTLE..word::COLLISION_X];
        controls.copy_from_slice(&input[..controls.len()]);
        self.words[word::COLLISION_X..word::WHEEL_POSITION].copy_from_slice(&collision_scale);
        self.words[word::TEAM_QUEUE_COUNT] = team_queue.len() as f64;
        self.words[word::TEAM_QUEUE_FRONT] = team_queue.first().copied().unwrap_or(0.);
    }

    pub(super) fn primary_scale(&self) -> [f64; 3] {
        self.words[word::PRIMARY_SCALE..word::SECONDARY_SCALE]
            .try_into()
            .unwrap()
    }

    pub(super) fn set_target_scale(&mut self, value: f64) {
        self.words[word::TARGET_SCALE..word::START_SCALE].fill(value);
    }

    pub(super) fn set_current_scales(&mut self, value: f64) {
        self.words[word::PRIMARY_SCALE..word::TARGET_SCALE].fill(value);
    }

    pub(super) fn event_rows(&self) -> usize {
        self.words[word::EVENT_ROWS] as usize
    }

    pub(super) fn has_rail_rows(&self) -> bool {
        self.words[word::RAIL_ROWS] != 0.
    }

    pub(super) fn as_wire(&self) -> &[f64] {
        &self.words
    }

    pub(super) fn hard_press(
        &mut self,
        phase: &mut crate::app_runtime::physics::PhysicsPhase<'_>,
        events: &mut Vec<f64>,
    ) {
        phase.hard_press(&mut self.words, events);
    }

    #[cfg(test)]
    pub(super) fn set_fixture_rows(&mut self, events: f64, rail: f64) {
        self.words[word::EVENT_ROWS] = events;
        self.words[word::RAIL_ROWS] = rail;
    }
}

impl Driver {
    pub fn frame_time(&self) -> f64 {
        self.packet.words[word::TIME]
    }

    pub fn frame_collision_shape(&self) -> [f64; 3] {
        self.packet.words[word::COLLISION_X..word::WHEEL_POSITION]
            .try_into()
            .unwrap()
    }

    pub fn visual_scale(&self) -> [f64; 3] {
        self.packet.words[word::VISUAL_X..word::HAS_TRANSITION_ANCHOR]
            .try_into()
            .unwrap()
    }

    pub fn secondary_visual_scale(&self) -> [f64; 3] {
        self.packet.words[word::SECONDARY_SCALE..word::TARGET_SCALE]
            .try_into()
            .unwrap()
    }

    pub fn visual_scale_mode(&self) -> u8 {
        let [x, y, z] = self.visual_scale();
        let pressed = crate::f(0.2);
        if y == pressed {
            3
        } else if x == pressed {
            2
        } else if z == pressed {
            1
        } else {
            0
        }
    }

    pub fn set_visual_scale(&mut self, scale: [f64; 3]) {
        self.packet.words[word::VISUAL_X..word::HAS_TRANSITION_ANCHOR].copy_from_slice(&scale);
    }

    pub fn set_collision_effect_scale(&mut self, scale: [f64; 3]) {
        self.packet.words[word::PRIMARY_SCALE..word::SECONDARY_SCALE].copy_from_slice(&scale);
    }

    pub fn reset_visual_scale_effects(&mut self) {
        self.set_visual_scale([1.; 3]);
        self.packet.words[word::PRIMARY_SCALE..word::TARGET_SCALE].fill(1.);
        self.packet.words[word::HAS_TRANSITION_ANCHOR] = 0.;
        self.packet.words[word::TRANSITION_ANCHOR_MS] = 0.;
    }

    pub fn set_dual_boost_automatic(&mut self, enabled: bool, arm: bool) {
        self.packet.words[word::DUAL_AUTO] = f64::from(enabled);
        self.packet.words[word::DUAL_AUTO_ARM] = f64::from(arm);
    }

    #[doc(hidden)]
    pub fn frame_storage_address(&self) -> *const f64 {
        self.packet.words.as_ptr()
    }
}

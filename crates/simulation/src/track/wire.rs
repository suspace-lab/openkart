//! The Track ABI multiplexes command inputs and outputs in one resident buffer.
//! Field names apply to their individual command, even when the wire words alias.
use super::{f, geometry::Frame, v, V};
use std::ops::{Index, IndexMut, Range};

#[derive(Clone, Default)]
pub(super) struct TrackIo(Vec<f64>);

#[derive(Clone, Copy)]
pub(super) struct Word(usize);

impl TrackIo {
    pub(super) fn configured() -> Self {
        Self(vec![0.; 128])
    }

    pub(super) fn words(&self) -> &[f64] {
        &self.0
    }

    pub(super) fn words_mut(&mut self) -> &mut [f64] {
        &mut self.0
    }

    #[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
    pub(super) fn capacity(&self) -> usize {
        self.0.capacity()
    }

    pub(super) fn write_input_prefix(&mut self, input: &[f64]) {
        self.0[..input.len()].copy_from_slice(input);
    }

    pub(super) fn vector(&self, first: Word) -> V {
        v(&self.0, first.0)
    }

    pub(super) fn set_vector(&mut self, first: Word, vector: V) {
        self.0[first.0..first.0 + vector.len()].copy_from_slice(&vector);
    }

    pub(super) fn write_pose(&mut self, position: V, frame: Frame<'_>) {
        self.set_vector(route::POSE_POSITION, position);
        self.set_vector(route::POSE_FORWARD, frame.forward().map(f));
        self.set_vector(route::POSE_UP, frame.up().map(f));
    }

    #[cfg(feature = "app-world")]
    pub(super) fn pose(&self) -> [f64; 9] {
        self.0[route::POSE_POSITION.0..route::POSE_UP.0 + 3]
            .try_into()
            .unwrap()
    }

    pub(super) fn set_sample_axis(&mut self, axis: usize, value: V) {
        self.set_vector(Word(route::SAMPLE_POSITION.0 + axis * value.len()), value);
    }

    #[cfg(feature = "app-world")]
    pub(super) fn sample_frame(&self) -> [f64; 9] {
        self.0[route::SAMPLE_POSITION.0..route::SAMPLE_POSITION.0 + 9]
            .try_into()
            .unwrap()
    }

    const BOX_AXES: usize = 3;
    const BOX_HALF_EXTENT: Word = Word(12);
    const BOX_WORDS: usize = 15;

    pub(super) fn write_event_box(&mut self, values: &[f64]) {
        self.write_input_prefix(&values[..Self::BOX_WORDS]);
    }

    pub(super) fn box_center(&self) -> V {
        self.vector(Word(0))
    }

    pub(super) fn box_axis(&self, axis: usize) -> V {
        self.vector(Word(Self::BOX_AXES + axis * 3))
    }

    pub(super) fn box_half_extent(&self) -> V {
        self.vector(Self::BOX_HALF_EXTENT)
    }

    pub(super) fn write_reset_actions(&mut self, actions: [f64; 4]) {
        self.0[route::RESET_ACTIONS].copy_from_slice(&actions);
    }

    #[cfg(feature = "app-world")]
    pub(super) fn reset_actions(&self) -> [f64; 4] {
        self.0[route::RESET_ACTIONS].try_into().unwrap()
    }

    #[cfg(feature = "app-world")]
    pub(super) fn write_rail_transfer(
        &mut self,
        section: usize,
        position: V,
        lap_trigger: f64,
        zero_local: bool,
    ) {
        self[route::SECTION_OR_GATE] = section as f64;
        self[route::TRANSFER_LAP_RULE] = 2.;
        self[route::TRANSFER_COMPLETED_DISTANCE] = 0.;
        self[route::TRANSFER_DISTANCE_RULE] = 0.;
        self.set_vector(route::OTHER_POSITION, position);
        self[route::TRANSFER_CLEAR_RESET] = 0.;
        self[route::TRANSFER_LAP_GATE] = lap_trigger;
        self[route::TRANSFER_ZERO_LOCAL] = u8::from(zero_local) as f64;
    }

    pub(super) fn query_reply(&self, status: i32) -> [f64; 23] {
        let mut reply = [0.; 23];
        let (status_word, payload) = reply.split_last_mut().unwrap();
        payload.copy_from_slice(&self.0[route::QUERY_RESULT]);
        *status_word = status as f64;
        reply
    }
}

pub(crate) struct SampledFrame {
    pub(crate) section: usize,
    pub(crate) found: bool,
    pub(crate) position: V,
    pub(crate) forward: V,
    pub(crate) up: V,
}
impl SampledFrame {
    pub(crate) fn from_query_reply(reply: [f64; 23]) -> Self {
        let offset = |word: Word| word.0 - route::QUERY_RESULT.start;
        Self {
            section: reply[offset(route::SAMPLED_SECTION)] as usize,
            found: reply[offset(route::SAMPLE_FOUND)] != 0.,
            position: v(&reply, offset(route::SAMPLE_POSITION)),
            forward: v(&reply, offset(route::SAMPLE_FORWARD)),
            up: v(&reply, offset(route::SAMPLE_UP)),
        }
    }
}

impl Index<Word> for TrackIo {
    type Output = f64;
    fn index(&self, word: Word) -> &Self::Output {
        &self.0[word.0]
    }
}

impl IndexMut<Word> for TrackIo {
    fn index_mut(&mut self, word: Word) -> &mut Self::Output {
        &mut self.0[word.0]
    }
}

pub(super) mod route {
    use super::{Range, Word};

    pub(in crate::track) const SECTION_OR_GATE: Word = Word(0);
    pub(in crate::track) const POSITION: Word = Word(1);
    pub(in crate::track) const OTHER_POSITION: Word = Word(4);
    pub(in crate::track) const PROJECTED_DISTANCE: Word = Word(10);
    pub(in crate::track) const NEAREST_SECTION: Word = Word(10);
    pub(in crate::track) const CROSSED_GATE: Word = Word(10);

    pub(in crate::track) const SAMPLE_DISTANCE: Word = Word(0);
    pub(in crate::track) const SAMPLE_BRANCH: Word = Word(1);
    pub(in crate::track) const SAMPLED_SECTION: Word = Word(10);
    pub(in crate::track) const SAMPLE_FOUND: Word = Word(11);
    pub(in crate::track) const SAMPLE_POSITION: Word = Word(12);
    pub(in crate::track) const SAMPLE_FORWARD: Word = Word(15);
    pub(in crate::track) const SAMPLE_UP: Word = Word(18);
    pub(in crate::track) const POSE_POSITION: Word = Word(10);
    pub(in crate::track) const POSE_FORWARD: Word = Word(13);
    pub(in crate::track) const POSE_UP: Word = Word(16);

    pub(in crate::track) const TRANSITION_SECTION: Word = Word(10);
    pub(in crate::track) const TRANSITION_DIRECTION: Word = Word(11);
    pub(in crate::track) const TRANSFER_LAP_RULE: Word = Word(1);
    pub(in crate::track) const TRANSFER_COMPLETED_DISTANCE: Word = Word(2);
    pub(in crate::track) const TRANSFER_DISTANCE_RULE: Word = Word(3);
    pub(in crate::track) const TRANSFER_CLEAR_RESET: Word = Word(7);
    pub(in crate::track) const TRANSFER_LAP_GATE: Word = Word(8);
    pub(in crate::track) const TRANSFER_ZERO_LOCAL: Word = Word(9);
    pub(in crate::track) const PATH_DESTINATION: Word = Word(0);
    pub(in crate::track) const PATH_COUNT: Word = Word(1);
    pub(in crate::track) const PATH_INTERMEDIATE: Word = Word(2);

    pub(in crate::track) const RESET_PHASE: Word = Word(0);
    pub(in crate::track) const RESET_START: Word = Word(1);
    pub(in crate::track) const RESET_NOW: Word = Word(2);
    pub(in crate::track) const NEXT_RESET_PHASE: Word = Word(10);
    pub(in crate::track) const NEXT_RESET_START: Word = Word(11);
    pub(in crate::track) const RESET_ACTION_COUNT: Word = Word(12);
    pub(in crate::track) const RESET_ACTIONS: Range<usize> = 13..17;
    pub(in crate::track) const RAIL_CAPTURE_RADIUS: Word = Word(0);
    pub(in crate::track) const CAPTURED_RAIL_EXIT: Word = Word(10);
    pub(in crate::track) const SINGLE_EXIT_SECTION: Word = Word(10);
    pub(in crate::track) const SINGLE_EXIT_STATUS: Word = Word(11);

    pub(in crate::track) const QUERY_RESULT: Range<usize> = 10..32;
    pub(in crate::track) const FINISH_SECTION: Word = Word(120);
    pub(in crate::track) const START_SECTION: Word = Word(121);
    pub(in crate::track) const LAP_TARGET: Word = Word(122);
    pub(in crate::track) const RULE_FLAGS: Word = Word(123);
    pub(in crate::track) const ENABLE_FINAL_GATE: Word = Word(124);
}

#[cfg(feature = "app-world")]
pub(super) const EVENT_PROBE_WORDS: usize = 10;

pub(super) mod event {
    use super::Word;

    pub(in crate::track) const TICK: Word = Word(0);
    pub(in crate::track) const SKIP_REARM: Word = Word(1);
    pub(in crate::track) const REARM_ANCHOR: Word = Word(1);
    pub(in crate::track) const EFFECT_DURATION: Word = Word(1);
    pub(in crate::track) const GEOMETRY_TICK: Word = Word(1);
    pub(in crate::track) const HAS_CACHED_POSITION: Word = Word(2);
    pub(in crate::track) const CENTER: Word = Word(3);
    pub(in crate::track) const RADIUS: Word = Word(6);
    pub(in crate::track) const CACHED_POSITION: Word = Word(7);
    pub(in crate::track) const CONTACT_TICK: Word = Word(15);
    pub(in crate::track) const CONTACT_EFFECT_DURATION: Word = Word(16);
    pub(in crate::track) const HAS_CONTACT_EFFECT: Word = Word(17);
}

pub(super) mod map {
    use super::Word;

    pub(in crate::track) const TICK: Word = Word(0);
    pub(in crate::track) const NEXT_PHASE: Word = Word(1);
    pub(in crate::track) const CAN_AFFECT: Word = Word(1);
    pub(in crate::track) const PHASE_END: Word = Word(10);
    pub(in crate::track) const EFFECT_SAMPLE_TIME: Word = Word(10);
    pub(in crate::track) const EFFECT_END: Word = Word(11);
}

pub(super) const EFFECT_CAPACITY: usize = 256;
const EVENT_EFFECTS_BASE: usize = 6;

#[repr(usize)]
pub(super) enum EventField {
    Armed = 0,
    HasRearmAnchor = 1,
    RearmAnchor = 2,
    HasUnresolvedResidue = 3,
    UnresolvedResidueSince = 4,
    EffectCount = 5,
}

#[derive(Clone)]
pub(super) struct EventState([f64; EVENT_EFFECTS_BASE + EFFECT_CAPACITY]);

impl EventState {
    pub(super) fn armed() -> Self {
        let mut state = Self([0.; EVENT_EFFECTS_BASE + EFFECT_CAPACITY]);
        state[EventField::Armed] = 1.;
        state
    }

    #[cfg(not(feature = "app-world"))]
    pub(super) fn words(&self) -> &[f64] {
        &self.0
    }

    #[cfg(feature = "app-world")]
    pub(super) fn words_mut(&mut self) -> &mut [f64] {
        &mut self.0
    }

    pub(super) fn effect_times(&self, count: usize) -> &[f64] {
        &self.0[EVENT_EFFECTS_BASE..EVENT_EFFECTS_BASE + count]
    }

    pub(super) fn effect_time(&self, index: usize) -> f64 {
        self.0[EVENT_EFFECTS_BASE + index]
    }

    pub(super) fn set_effect_time(&mut self, index: usize, start: f64) {
        self.0[EVENT_EFFECTS_BASE + index] = start;
    }
}

impl Index<EventField> for EventState {
    type Output = f64;
    fn index(&self, field: EventField) -> &Self::Output {
        &self.0[field as usize]
    }
}

impl IndexMut<EventField> for EventState {
    fn index_mut(&mut self, field: EventField) -> &mut Self::Output {
        &mut self.0[field as usize]
    }
}

#[repr(usize)]
pub(super) enum MapField {
    Phase = 0,
    Tick = 1,
    HasPhaseStart = 2,
    PhaseStart = 3,
    EffectActive = 4,
    EffectStart = 5,
    WaterContactRegistered = 6,
    ContactReserved = 7,
    Kind = 8,
}

#[derive(Clone, Copy)]
pub(super) struct MapState([f64; 9]);

impl MapState {
    pub(super) fn ready() -> Self {
        let mut state = Self([0.; 9]);
        state[MapField::Phase] = 1.;
        state
    }

    #[cfg(not(feature = "app-world"))]
    pub(super) fn words(&self) -> &[f64] {
        &self.0
    }

    #[cfg(feature = "app-world")]
    pub(super) fn words_mut(&mut self) -> &mut [f64] {
        &mut self.0
    }
}

impl Index<MapField> for MapState {
    type Output = f64;
    fn index(&self, field: MapField) -> &Self::Output {
        &self.0[field as usize]
    }
}

impl IndexMut<MapField> for MapState {
    fn index_mut(&mut self, field: MapField) -> &mut Self::Output {
        &mut self.0[field as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::super::{track_event_state, track_map_state, track_query_state, Geometry, World};
    use std::sync::Arc;

    #[test]
    fn commands_keep_the_uploaded_clock_words_and_partial_write_boundaries() {
        let mut track = World::with_geometry(Arc::new(Geometry::default()), &[0], 1);
        let payload = f64::from_bits(0x7ff8000000000042);
        track.io.words_mut()[17] = payload;
        track.io.words_mut()[120] = -0.;
        track.io.write_input_prefix(&[1., 100., 601.]);

        assert_eq!(track_query_state(&mut track, 7, 0), 0);
        assert_eq!(&track.io.words()[10..17], &[2., 100., 2., 2., 1., 0., 0.]);
        assert_eq!(track.io.words()[17].to_bits(), payload.to_bits());
        assert_eq!(track.io.words()[120].to_bits(), (-0f64).to_bits());

        // Effect expiration retains the compacted times and leaves the old tail intact.
        track.io.write_input_prefix(&[100., 251.]);
        assert_eq!(track_event_state(&mut track, 2, 0), 1);
        track.io.write_input_prefix(&[400., 251.]);
        assert_eq!(track_event_state(&mut track, 2, 0), 1);
        track.io.write_input_prefix(&[500., 251.]);
        assert_eq!(track_event_state(&mut track, 3, 0), 1);
        let state = &track.events.get(0).unwrap().state;
        assert_eq!(state.effect_times(2), &[400., 400.]);

        track.io.write_input_prefix(&[101., 2.]);
        assert_eq!(track_map_state(&mut track, 4, 0), 0);
        track.io.write_input_prefix(&[u32::MAX as f64, 0.]);
        assert_eq!(track_map_state(&mut track, 9, 0), 0);
        track.maps.get_mut(0).unwrap().life[2] = 3.;
        track.io.write_input_prefix(&[0., -0.]);
        assert_eq!(track_map_state(&mut track, 5, 0), 1);
        assert_eq!(&track.io.words()[10..12], &[0., 2.]);
        assert_eq!(track.io.words()[1].to_bits(), (-0f64).to_bits());
    }
}

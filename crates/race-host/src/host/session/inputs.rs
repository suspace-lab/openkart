//! Accepted driving input. Keep logical buttons separate from native action codes.
mod journal;
mod queue;
pub(crate) use journal::InputBinding;
pub(super) use journal::Journal;
pub use journal::{Header, InputLog, Record, INPUT_FORMAT};
pub use queue::InputQueue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub ahead: u64,
    pub hold_steps: u64,
}

use super::{action, input_packet};
use crate::session::Action;
pub use openkart_race_core::protocol::{
    ControlFrame, Entry, InputFrame, ParticipantId, RaceId, Roster, VehicleId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Received(u64),
    Hold,
    Release,
    Neutral,
}

/// Stored in commit order. Controls do not consume a simulation step.
#[derive(Clone, Debug)]
pub enum Operation {
    Drive(StepInput),
    Control(ControlFrame),
}

#[derive(Clone, Debug)]
pub struct StepInput {
    pub race: RaceId,
    pub participant: ParticipantId,
    pub step: u64,
    pub decision: Decision,
    pub held: u8,
    frame: InputFrame,
    // A timed packet can contain only absent (-1) event times.
    timed: bool,
}

impl StepInput {
    /// Adapt the existing digital controls without losing same-step taps.
    pub fn from_edges(
        race: RaceId,
        participant: ParticipantId,
        step: u64,
        seq: u64,
        held: Action,
        edges: &[crate::InputEdge],
    ) -> Result<Self, &'static str> {
        let mut packet = Vec::with_capacity(3 + 2 * edges.len());
        input_packet(
            &mut packet,
            step as f64 * f64::from(crate::TICK_MS),
            false,
            edges.iter().map(|e| (e.action, e.down, None)),
        );
        Self::decode(race, participant, step, seq, held.mask(), &packet)
    }

    pub fn decode(
        race: RaceId,
        participant: ParticipantId,
        step: u64,
        seq: u64,
        held: u8,
        packet: &[f64],
    ) -> Result<Self, &'static str> {
        let frame = InputFrame::decode(packet, false)?;
        if frame.now < 0.
            || frame.edges.iter().any(|edge| {
                !matches!(
                    edge.action as u32,
                    action::LEFT
                        | action::RIGHT
                        | action::FORWARD
                        | action::BRAKE
                        | action::DRIFT
                        | action::BOOST
                        | action::SWAP_SLOT
                        | action::INSTANT_BOOST
                        | action::RESET
                )
            })
        {
            return Err("Invalid driving input");
        }
        Ok(Self {
            race,
            participant,
            step,
            decision: Decision::Received(seq),
            held,
            frame,
            timed: packet.get(3) == Some(&f64::NEG_INFINITY),
        })
    }

    pub fn frame(&self) -> &InputFrame {
        &self.frame
    }

    pub fn validate(
        &self,
        roster: &Roster,
        current: u64,
        ahead: u64,
        last_seq: Option<u64>,
    ) -> Result<usize, &'static str> {
        let index = roster.index(self.race, self.participant)?;
        let Decision::Received(seq) = self.decision else {
            return Err("Only received inputs can be submitted");
        };
        if last_seq.is_some_and(|last| seq <= last) {
            return Err("Stale input sequence");
        }
        if self.step < current || self.step - current > ahead {
            return Err("Input outside step window");
        }
        Ok(index)
    }

    pub fn resulting_mask(&self, previous: u8) -> u8 {
        let mut buttons = Action::from_mask(if self.frame.cancel { 0 } else { previous });
        for edge in &self.frame.edges {
            buttons.apply_edge(edge.action as u32, edge.down != 0.);
        }
        buttons.mask()
    }

    pub fn encode(&self, packet: &mut Vec<f64>) {
        input_packet(
            packet,
            self.frame.now,
            self.frame.cancel,
            self.frame.edges.iter().map(|e| {
                (
                    e.action as u32,
                    e.down != 0.,
                    self.timed.then_some(e.event_at.unwrap_or(-1.)),
                )
            }),
        );
        packet[2] = self.frame.acknowledged.into();
        if self.timed && self.frame.edges.is_empty() {
            packet.push(f64::NEG_INFINITY);
        }
    }
}

#[cfg(test)]
mod m0_input {
    use super::*;
    use crate::InputEdge;

    const RACE: RaceId = RaceId(1);
    const DRIVER: ParticipantId = ParticipantId(2);

    fn roundtrip(old: &[f64], before: u8, after: u8) {
        let input = StepInput::decode(RACE, DRIVER, 1, 5, after, old).unwrap();
        assert_eq!(input.resulting_mask(before), after);
        let mut new = vec![];
        input.encode(&mut new);
        assert!(old
            .iter()
            .map(|v| v.to_bits())
            .eq(new.iter().map(|v| v.to_bits())));
    }

    #[test]
    fn all_held_transitions() {
        let mut packet = vec![];
        let mut storage = [InputEdge::default(); 8];
        for before in 0..=255 {
            for after in 0..=255 {
                let edges = Action::from_mask(after).edges(Action::from_mask(before), &mut storage);
                input_packet(
                    &mut packet,
                    0.,
                    false,
                    edges.iter().map(|e| (e.action, e.down, None)),
                );
                roundtrip(&packet, before, after);
            }
        }
    }

    #[test]
    fn ordered_taps_reset_cancel_and_subframe_times() {
        let mut packet = vec![];
        input_packet(
            &mut packet,
            16.,
            true,
            [
                (action::BOOST, true, Some(-0.)),
                (action::BOOST, false, Some(0.)),
                (action::BOOST, true, Some(1.25)),
                (action::BOOST, false, Some(1.25)),
                (action::RESET, true, Some(16.)),
            ]
            .into_iter(),
        );
        packet[2] = 63.;
        roundtrip(&packet, 255, 0);
        roundtrip(&[-0., 0., 1., f64::NEG_INFINITY, 11., 0., -1.], 1, 1);
        roundtrip(&[0., 0., 0.], 255, 255);
    }

    #[test]
    fn queued_steps_preserve_gaps_and_reject_duplicates_atomically() -> Result<(), &'static str> {
        let roster = Roster::new(
            RACE,
            vec![Entry {
                participant: DRIVER,
                vehicle: VehicleId(3),
                slot: 0,
            }],
        )?;
        let mut queue = InputQueue::new(
            roster,
            Policy {
                ahead: 5,
                hold_steps: 1,
            },
        );
        let press = [InputEdge {
            action: action::FORWARD,
            down: true,
        }];
        let drive = |step, seq, edges: &[InputEdge]| {
            StepInput::from_edges(RACE, DRIVER, step, seq, Action::from_mask(1), edges)
        };

        queue.submit(drive(0, 1, &press)?)?;
        queue.submit(drive(2, 2, &[])?)?;
        for step in [1, 2] {
            assert_eq!(
                queue.submit(drive(step, 3, &[])?),
                Err("Duplicate or stale input step")
            );
        }
        // The first gap holds the button. The longer gap requires a new press.
        assert!(queue.submit(drive(5, 3, &[])?).is_err());
        let next = drive(5, 3, &press)?;
        assert_eq!(
            queue.submit_batch(&[next.clone(), next.clone()]),
            Err("Duplicate participant in batch")
        );
        queue.submit(next)?;
        for (step, decision) in [
            Decision::Received(1),
            Decision::Hold,
            Decision::Received(2),
            Decision::Hold,
            Decision::Release,
            Decision::Received(3),
        ]
        .into_iter()
        .enumerate()
        {
            let batch = queue.freeze()?;
            assert_eq!(batch[0].step, step as u64);
            assert_eq!(batch[0].decision, decision);
            assert_eq!(batch[0].held, u8::from(decision != Decision::Release));
        }
        assert_eq!(
            queue.submit(drive(5, 4, &press)?),
            Err("Input outside step window")
        );
        Ok(())
    }

    #[test]
    fn reject_wrong_identity_sequence_window_and_words() {
        let first = Entry {
            participant: DRIVER,
            vehicle: VehicleId(3),
            slot: 0,
        };
        let other = Entry {
            participant: ParticipantId(4),
            vehicle: VehicleId(5),
            slot: 1,
        };
        for bad in [
            Entry { slot: 0, ..other },
            Entry {
                participant: DRIVER,
                ..other
            },
            Entry {
                vehicle: first.vehicle,
                ..other
            },
        ] {
            assert!(Roster::new(RACE, vec![first, bad]).is_err());
        }
        let roster = Roster::new(RACE, vec![other, first]).unwrap();
        assert_eq!(roster.entries(), &[first, other]);
        let input = StepInput::decode(RACE, DRIVER, 10, 7, 0, &[0.; 3]).unwrap();
        assert_eq!(input.validate(&roster, 8, 2, Some(6)), Ok(0));
        assert!(input.validate(&roster, 8, 1, None).is_err());
        assert!(input.validate(&roster, 11, 2, None).is_err());
        assert!(input.validate(&roster, 10, 0, Some(7)).is_err());
        assert!(roster.index(RaceId(2), DRIVER).is_err());
        assert!(roster.index(RACE, ParticipantId(99)).is_err());
        for packet in [
            &[f64::NAN, 0., 0.][..],
            &[0., 0., 0., 7., 1.],
            &[0., 0., 0., 1., 2.],
            &[0., 0., 0., f64::NEG_INFINITY, 1., 1., f64::INFINITY],
        ] {
            assert!(StepInput::decode(RACE, DRIVER, 1, 1, 0, packet).is_err());
        }
        assert!(ControlFrame::decode(&[5., 0., 0., 0., 0.]).is_err());
    }
}

#[cfg(test)]
mod m0_replay;

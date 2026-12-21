//! Native frame handoffs. Only the public compatibility adapters encode words.
//! Edge validation stays at its original phase for multiplayer partial errors.
use openkart_simulation::race_driver::{DriverFrame, DriverObservation};

pub use openkart_rules::input_edge::InputEdge;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RaceId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParticipantId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VehicleId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub participant: ParticipantId,
    pub vehicle: VehicleId,
    pub slot: u8,
}

/// Immutable starting order. Actor indices and ECS handles never identify a racer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roster {
    teams: Option<Vec<u8>>,
    race: RaceId,
    entries: Vec<Entry>,
}

impl Roster {
    pub fn new(race: RaceId, mut entries: Vec<Entry>) -> Result<Self, &'static str> {
        if entries.is_empty() || entries.len() > 8 {
            return Err("Expected one to eight racers");
        }
        entries.sort_unstable_by_key(|entry| entry.slot);
        for (i, entry) in entries.iter().enumerate() {
            if entries[..i].iter().any(|prior| {
                prior.slot == entry.slot
                    || prior.participant == entry.participant
                    || prior.vehicle == entry.vehicle
            }) {
                return Err("Duplicate participant, vehicle or grid slot");
            }
        }
        Ok(Self {
            race,
            entries,
            teams: None,
        })
    }

    /// Assign team IDs 1..=8 in sorted grid order.
    pub fn with_teams(mut self, ids: Vec<u8>) -> Result<Self, &'static str> {
        if ids.len() != self.entries.len()
            || ids.iter().any(|id| !(1..=8).contains(id))
            || ids.iter().all(|id| *id == ids[0])
        {
            return Err("Expected at least two teams and one valid ID per racer");
        }
        self.teams = Some(ids);
        Ok(self)
    }

    pub fn teams(&self) -> Option<&[u8]> {
        self.teams.as_deref()
    }

    pub fn race(&self) -> RaceId {
        self.race
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn index(&self, race: RaceId, participant: ParticipantId) -> Result<usize, &'static str> {
        if self.race != race {
            return Err("Wrong race");
        }
        self.entries
            .iter()
            .position(|entry| entry.participant == participant)
            .ok_or("Unknown participant")
    }
}

#[derive(Clone, Debug)]
pub struct InputFrame {
    pub now: f64,
    pub cancel: bool,
    pub acknowledged: u32,
    pub edges: smallvec::SmallVec<[InputEdge; 4]>,
}
impl InputFrame {
    pub fn has_timed_edges(&self) -> bool {
        !self.cancel && self.edges.iter().any(|edge| edge.event_at.is_some())
    }

    pub fn decode(values: &[f64], multiplayer: bool) -> Result<Self, &'static str> {
        let invalid = if multiplayer {
            "Invalid native multiplayer input frame"
        } else {
            "Invalid native race frame"
        };
        let timed = values.get(3) == Some(&f64::NEG_INFINITY);
        let header = if timed { 4 } else { 3 };
        let stride = if timed { 3 } else { 2 };
        if values.len() < header
            || (values.len() - header) % stride != 0
            || (values.len() - header) / stride > if multiplayer { 512 } else { 1024 }
            || values[..3]
                .iter()
                .chain(&values[header..])
                .any(|v| !v.is_finite())
            || (multiplayer && values[0] < 0.)
        {
            return Err(invalid);
        }
        if !multiplayer
            && (![0., 1.].contains(&values[1])
                || values[2] < 0.
                || values[2] > 63.
                || values[2].fract() != 0.
                || values[header..].chunks_exact(stride).any(|e| {
                    e[0] < 0.
                        || e[0] > u32::MAX as f64
                        || e[0].fract() != 0.
                        || ![0., 1.].contains(&e[1])
                }))
        {
            return Err(invalid);
        }
        if timed
            && values[header..]
                .chunks_exact(stride)
                .any(|edge| edge[2] < 0. && edge[2] != -1.)
        {
            return Err(invalid);
        }
        Ok(Self {
            now: values[0],
            cancel: values[1] != 0.,
            acknowledged: values[2] as u32,
            edges: values[header..]
                .chunks_exact(stride)
                .map(|v| InputEdge {
                    action: v[0],
                    down: v[1],
                    event_at: v.get(2).copied().filter(|at| *at >= 0.),
                })
                .collect(),
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Pause,
    Cancel,
    Reset,
    Restart,
    RestoreObservation,
}
#[derive(Clone, Copy, Debug)]
pub struct ControlFrame {
    pub kind: ControlKind,
    pub now: f64,
    pub flag: bool,
    pub observation_time: f64,
    pub acknowledged: u32,
    /// Menu pause during the countdown. Absent on the original five-word frame.
    pub allow_countdown: bool,
}
impl ControlFrame {
    pub fn decode(values: &[f64]) -> Result<Self, &'static str> {
        if !(values.len() == 5 || values.len() == 6)
            || values.iter().any(|v| !v.is_finite())
            || ![0., 1., 2., 3., 4.].contains(&values[0])
            || ![0., 1.].contains(&values[2])
            || values[4] < 0.
            || values[4] > 63.
            || values[4].fract() != 0.
            || values.get(5).is_some_and(|v| *v != 0. && *v != 1.)
        {
            return Err("Invalid native race control");
        }
        Ok(Self {
            kind: match values[0] as u32 {
                0 => ControlKind::Pause,
                1 => ControlKind::Cancel,
                2 => ControlKind::Reset,
                3 => ControlKind::Restart,
                _ => ControlKind::RestoreObservation,
            },
            now: values[1],
            flag: values[2] != 0.,
            observation_time: values[3],
            acknowledged: values[4] as u32,
            allow_countdown: values.get(5).copied().unwrap_or(0.) != 0.,
        })
    }
    pub fn discontinuity(self) -> bool {
        matches!(
            self.kind,
            ControlKind::Restart | ControlKind::RestoreObservation
        )
    }
}
#[derive(Debug)]
pub enum Request {
    Race(InputFrame),
    Multiplayer(InputFrame),
    Control(ControlFrame),
}
/// Consumed once by observation. It contains outputs, never a mutable owner.
pub struct FrameResult<D = DriverFrame> {
    pub time: f64,
    pub origin: Option<f64>,
    pub low_speed: u32,
    pub life: [f64; 15],
    pub input: [f64; 24],
    pub elapsed: f64,
    pub actions: Vec<[f64; 5]>,
    pub driver: D,
}
impl<D> FrameResult<D> {
    pub fn action_words(&self) -> Vec<f64> {
        self.actions.iter().flatten().copied().collect()
    }
    pub fn map_driver<T>(self, map: impl FnOnce(D) -> T) -> FrameResult<T> {
        FrameResult {
            time: self.time,
            origin: self.origin,
            low_speed: self.low_speed,
            life: self.life,
            input: self.input,
            elapsed: self.elapsed,
            actions: self.actions,
            driver: map(self.driver),
        }
    }
}
impl FrameResult<DriverObservation> {
    /// Explicit legacy public API; the native schedule never calls this encoder.
    pub fn into_wire(self) -> Vec<f64> {
        let mut out = vec![
            self.time,
            self.origin.is_some() as u8 as f64,
            self.origin.unwrap_or(0.),
            self.low_speed as f64,
        ];
        out.extend(self.life);
        out.extend(self.input);
        let driver = self.driver.into_wire();
        out.extend([self.actions.len() as f64, driver.len() as f64, self.elapsed]);
        out.extend(self.actions.into_iter().flatten());
        out.extend(driver);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timed_edges_preserve_order_across_inline_capacity() {
        for count in [4, 5, 1024] {
            let mut packet = vec![64., 0., 0., f64::NEG_INFINITY];
            for i in 0..count {
                packet.extend([(i % 5) as f64, (i % 2) as f64, 32.]);
            }
            let frame = InputFrame::decode(&packet, false).unwrap();
            assert_eq!(frame.edges.spilled(), count > 4);
            assert_eq!(frame.edges.len(), count);
            for (i, edge) in frame.edges.iter().enumerate() {
                assert_eq!(edge.words(), [(i % 5) as f64, (i % 2) as f64]);
                assert_eq!(edge.event_at, Some(32.));
            }
        }
    }

    #[test]
    fn ordinary_admission_and_multiplayer_deferred_edges_keep_distinct_contracts() {
        assert!(InputFrame::decode(&[0., 0., 0., 1.5, 2.], false).is_err());
        let frame = InputFrame::decode(&[0., 2., -3., 1.5, 2.], true).unwrap();
        assert!(frame.cancel);
        assert_eq!(frame.acknowledged, 0);
        assert_eq!(frame.edges[0].words(), [1.5, 2.]);
        assert!(InputFrame::decode(&[-1., 0., 0.], true).is_err());
        assert!(InputFrame::decode(&[-1., 0., 0.], false).is_ok());
        for values in [&[][..], &[0., 0.], &[0., 0., 0., 1.], &[f64::NAN, 0., 0.]] {
            assert!(InputFrame::decode(values, false).is_err());
            assert!(InputFrame::decode(values, true).is_err());
        }
    }
    #[test]
    fn control_identity_and_clocks_preserve_signed_zero() {
        let c = ControlFrame::decode(&[4., -0., 0., -0., 63.]).unwrap();
        assert!(c.discontinuity());
        assert_eq!(c.now.to_bits(), (-0f64).to_bits());
        assert_eq!(c.observation_time.to_bits(), (-0f64).to_bits());
        assert_eq!(c.acknowledged, 63);
        assert!(!ControlFrame::decode(&[0., 1., 0., 2., 0.])
            .unwrap()
            .discontinuity());
        assert!(ControlFrame::decode(&[4., 0., 0., 0., 64.]).is_err());
    }
    #[test]
    fn frame_wire_matches_original_header_action_rows_and_driver_boundaries() {
        // These are the original public FrameView v1 offsets, independent of
        // either current encoder. Distinct ranges expose swapped/shifted rows.
        let mut expected_driver = vec![0.; 366];
        expected_driver[0] = 1.;
        for (start, count, base) in [
            (1, 18, 100.),
            (19, 94, 200.),
            (113, 18, 300.),
            (131, 56, 400.),
            (187, 5, 500.),
            (192, 9, 600.),
            (236, 64, 700.),
            (300, 38, 800.),
            (338, 9, 900.),
        ] {
            for i in 0..count {
                expected_driver[start + i] = base + i as f64;
            }
        }
        for i in 0..35 {
            expected_driver[201 + i] = (i % 3) as f64;
        }
        let nan = f64::from_bits(0x7ff8_0000_0000_0042);
        expected_driver[1] = -0.;
        expected_driver[19] = nan;
        expected_driver[347..354].copy_from_slice(&[2., 123., 0., u32::MAX as f64, -0., 1., 2.]);
        expected_driver[354..].copy_from_slice(&[5., 15., 3., -0., 4., 5., 9., 0., 2., 7., 8., 9.]);
        let mut driver = DriverObservation {
            body: std::array::from_fn(|i| 100. + i as f64),
            runtime: std::array::from_fn(|i| 200. + i as f64),
            environment: std::array::from_fn(|i| 300. + i as f64),
            wheels: std::array::from_fn(|i| 400. + i as f64),
            animation: std::array::from_fn(|i| 500. + i as f64),
            rail: std::array::from_fn(|i| 600. + i as f64),
            flags: std::array::from_fn(|i| (i % 3) as u8),
            io: std::array::from_fn(|i| 700. + i as f64),
            packet: std::array::from_fn(|i| 800. + i as f64),
            route: std::array::from_fn(|i| 900. + i as f64),
            reset_phase: 2.,
            reset_start: 123.,
            interaction: false,
            pose_revision: u32::MAX,
            elapsed: -0.,
            gauge_full: true,
            effects: vec![[5., 15., 3., -0., 4., 5.], [9., 0., 2., 7., 8., 9.]],
        };
        driver.body[0] = -0.;
        driver.runtime[0] = nan;
        let life = std::array::from_fn(|i| 1000. + i as f64);
        let input = std::array::from_fn(|i| 1100. + i as f64);
        let actions = [
            [17., -0., 0., 1., 2.],
            [3., 4., 5., 6., 7.],
            [9., 10., 11., 12., 13.],
        ];
        for (origin, origin_words) in [(None, [0., 0.]), (Some(-0.), [1., -0.])] {
            for count in [0, 1, 3] {
                let mut expected = vec![0.; 46 + count * 5];
                expected[0] = -0.;
                expected[1..3].copy_from_slice(&origin_words);
                expected[3] = u32::MAX as f64;
                expected[4..19].copy_from_slice(&life);
                expected[19..43].copy_from_slice(&input);
                expected[43..46].copy_from_slice(&[count as f64, 366., -0.]);
                for (i, row) in actions[..count].iter().enumerate() {
                    expected[46 + i * 5..51 + i * 5].copy_from_slice(row);
                }
                expected.extend_from_slice(&expected_driver);
                let actual = FrameResult {
                    time: -0.,
                    origin,
                    low_speed: u32::MAX,
                    life,
                    input,
                    elapsed: -0.,
                    actions: actions[..count].to_vec(),
                    driver: driver.clone(),
                }
                .into_wire();
                let bits = |values: &[f64]| values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&actual), bits(&expected));
                assert_eq!(actual[43], count as f64);
                assert_eq!(actual[44], 366.);
                assert_eq!(actual[45].to_bits(), (-0f64).to_bits());
                assert_eq!(actual[38], input[19]);
                let start = 46 + actual[43] as usize * 5;
                assert_eq!(actual[start], 1.);
                assert_eq!(actual[start + 353], 2.);
                assert_eq!(actual.len(), start + actual[44] as usize);
            }
        }
    }
}

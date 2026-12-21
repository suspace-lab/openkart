//! A pack-free consumer of the v1 training layout. Expected offsets are
//! independent of the producer so an accidental reorder fails this test.
use openkart_rl::{Action, Observation, Status, DISTANCES, TICK_MS, WIDTH};

#[test]
fn v1_action_bits() {
    for mask in 0..=u8::MAX {
        let action = Action::from_mask(mask);
        assert_eq!(
            action,
            Action {
                forward: mask & 1 != 0,
                brake: mask & 2 != 0,
                left: mask & 4 != 0,
                right: mask & 8 != 0,
                drift: mask & 16 != 0,
                boost: mask & 32 != 0,
                instant_boost: mask & 64 != 0,
                swap: mask & 128 != 0,
            }
        );
        assert_eq!(action.mask(), mask);
    }
}

#[test]
fn v1_raw_row_and_status() {
    assert_eq!(TICK_MS, 16);
    assert_eq!(WIDTH, 48);
    assert_eq!(DISTANCES, [10., 25., 50., 100.]);
    // Use each numeric column's own index as its value. Exercise each
    // boolean separately and include a missing route point.
    for flag in [24, 25, 26, 27, 31] {
        let observation = Observation {
            position: [0., 1., 2.],
            velocity: [3., 4., 5.],
            forward: [6., 7., 8.],
            right: [9., 10., 11.],
            up: [12., 13., 14.],
            speed_kmh: 15.,
            lap: 16,
            section: 17,
            distance: 18.,
            slots: [19., 20., 21.],
            gauge: 22.,
            booster_state: 23,
            grounded: flag == 24,
            wrong_way: flag == 25,
            finished: flag == 26,
            drifting: flag == 27,
            crashes: 28,
            phase: 29,
            elapsed_ms: 30.,
            reset_kart: flag == 31,
            ahead: [
                Some([32., 33., 34.]),
                None,
                Some([40., 41., 42.]),
                Some([44., 45., 46.]),
            ],
        };
        let expected: [f32; 48] = std::array::from_fn(|i| match i {
            24..=27 | 31 => (i == flag).into(),
            35 | 43 | 47 => 1.,
            36..=39 => 0.,
            _ => i as f32,
        });
        assert_eq!(observation.row(), expected);
    }
    let status = Status {
        advanced: 1,
        ticks: 2,
        collisions: 3,
        drift_starts: 4,
        terminated: true,
        truncated: false,
        finish_ms: Some(1234.),
    };
    assert_eq!(status.row(), [1., 2., 3., 4., 1., 0., 1234.]);
}

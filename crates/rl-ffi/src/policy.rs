//! Versioned compact features and progress reward, separate from raw simulation.
use openkart_rl::{Status, DISTANCES};

pub const FEATURES: usize = 40;
pub const TAIL: usize = 6;

pub fn project(f: &mut [f32], o: &[f32], s: Status) {
    f[0] = o[15] / 300.;
    for (j, k) in [6, 9, 12].into_iter().enumerate() {
        f[1 + j] = (o[3] * o[k] + o[4] * o[k + 1] + o[5] * o[k + 2]) / 80.;
    }
    f[4..8].copy_from_slice(&o[24..28]);
    f[8] = o[18] / 3500.;
    f[9] = o[17] / 61.;
    f[10] = o[31];
    f[11] = o[22];
    f[12] = 0.5 * o[19..21].iter().filter(|x| **x >= 0.).count() as f32;
    f[13] = o[19] / 10.;
    f[14] = o[20] / 10.;
    f[15] = (s.collisions > 0).into();
    f[16] = 0.;
    f[17] = (o[23] > 0.).into();
    f[18] = o[23] / 10.;
    f[19] = o[30] / 100000.;
    f[20] = (s.drift_starts > 0).into();
    f[21] = 0.;
    f[22] = o[28] / 10.;
    f[23] = o[16];
    for (j, d) in DISTANCES.into_iter().enumerate() {
        for k in 0..3 {
            f[24 + j * 4 + k] = o[32 + j * 4 + k] / d as f32;
        }
        f[27 + j * 4] = o[35 + j * 4];
    }
}

pub fn transition(o: &[f32], s: Status, prev: f32, repeat: u32, preroll: u32) -> [f32; TAIL] {
    let bound = 3. * s.advanced as f32;
    let reward = (o[18] - prev).clamp(-bound, bound) - 0.4 * s.collisions as f32
        + if s.terminated { 10. } else { 0. };
    [
        reward,
        if s.terminated {
            1.
        } else if s.truncated {
            2.
        } else {
            0.
        },
        if s.terminated {
            1.
        } else if s.truncated {
            5.
        } else {
            0.
        },
        o[18],
        s.ticks.saturating_sub(preroll).div_ceil(repeat) as f32,
        s.finish_ms.unwrap_or_default() as _,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn early_finish_and_timeout_use_actual_ticks() {
        let mut o = [0.; 48];
        o[18] = 15.;
        let mut s = Status {
            ticks: 196,
            advanced: 1,
            terminated: true,
            collisions: 1,
            finish_ms: Some(136.),
            ..Default::default()
        };
        assert_eq!(transition(&o, s, 2., 8, 187), [12.6, 1., 1., 15., 2., 136.]);
        s.terminated = false;
        s.truncated = true;
        s.finish_ms = None;
        assert_eq!(transition(&o, s, 20., 8, 187), [-3.4, 2., 5., 15., 2., 0.]);
    }

    #[test]
    fn layout_overwrites_every_column() {
        let mut o = [0.; 48];
        o[36] = 2.5;
        o[39] = 1.;
        let mut features = [f32::NAN; FEATURES];
        project(&mut features, &o, Status::default());
        assert!(features.iter().all(|f| f.is_finite()));
        assert_eq!(&features[28..32], &[0.1, 0., 0., 1.]);
    }
}

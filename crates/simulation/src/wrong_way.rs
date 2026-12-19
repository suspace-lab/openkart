//! Player wrong-way timing belongs to the same Driver/checkpoint as route state.
//! Route frames are already in the numerical owner's world coordinate system.
use crate::f;
type V = [f64; 3];
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(v: V) -> V {
    let n = f(f(dot(v, v)).sqrt());
    if n == 0. {
        v
    } else {
        v.map(|x| f(x / n))
    }
}
pub(crate) fn opposing(frames: &[(V, V)], forward: V, velocity: V) -> bool {
    !frames.is_empty()
        && dot(velocity, velocity) >= 5.
        && frames.iter().all(|(exit, entry)| {
            let heading = unit(std::array::from_fn(|i| f(exit[i] - entry[i])));
            dot(heading, forward) <= -0.5 && dot(heading, unit(velocity)) <= -0.5
        })
}
#[derive(Clone, Default)]
pub(crate) struct WrongWay {
    candidate: Option<u32>,
    warning: Option<u32>,
    interrupted: Option<u32>,
    previous: u32,
    pub state: u32,
}
impl WrongWay {
    #[cfg(test)]
    pub(crate) fn test_bits(&self) -> [u64; 5] {
        let clock = |value: Option<u32>| value.map_or(u64::MAX, u64::from);
        [
            clock(self.candidate),
            clock(self.warning),
            clock(self.interrupted),
            u64::from(self.previous),
            u64::from(self.state),
        ]
    }

    #[cfg(any(test, feature = "app-world"))]
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn update(&mut self, wrong: bool, now: u32) -> u32 {
        if !wrong {
            if let Some(at) = self.warning {
                self.interrupted = Some(now);
                self.previous = now.wrapping_sub(at);
            }
            self.candidate = None;
            self.warning = None;
            self.state = 0;
            return 0;
        }
        let candidate = *self.candidate.get_or_insert(now);
        if now.wrapping_sub(candidate) <= 1000 {
            self.state = 0;
            return 0;
        }
        let resume = self
            .interrupted
            .is_some_and(|at| now.wrapping_sub(at) < 5000);
        let warning =
            *self
                .warning
                .get_or_insert(now.wrapping_sub(if resume { self.previous } else { 0 }));
        self.state = if now.wrapping_sub(warning) > 5000 {
            2
        } else {
            1
        };
        self.state
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds_resume_and_wrap_follow_the_accepted_main_clock() {
        let mut s = WrongWay::default();
        assert_eq!(s.update(true, 0), 0);
        assert_eq!(s.update(true, 1000), 0);
        assert_eq!(s.update(true, 1001), 1);
        assert_eq!(s.update(true, 6001), 1);
        assert_eq!(s.update(true, 6002), 2);
        s.reset();
        s.update(true, 0);
        s.update(true, 1001);
        s.update(false, 4001);
        s.update(true, 4500);
        assert_eq!(s.update(true, 5501), 1);
        assert_eq!(s.update(true, 7502), 2);
        s.reset();
        s.update(true, u32::MAX - 500);
        assert_eq!(s.update(true, 500), 1);
        assert_eq!(s.update(false, 501), 0);
    }
    #[test]
    fn every_legal_route_branch_must_oppose_both_heading_and_motion() {
        let route = vec![([0., 0., 10.], [0., 0., 0.])];
        assert!(opposing(&route, [0., 0., -1.], [0., 0., -3.]));
        assert!(!opposing(&route, [0., 0., -1.], [0., 0., 3.]));
        assert!(!opposing(&route, [0., 0., -1.], [0., 0., -2.]));
        assert!(!opposing(&[], [0., 0., -1.], [0., 0., -3.]));
        let branches = vec![route[0], ([0., 0., -10.], [0., 0., 0.])];
        assert!(!opposing(&branches, [0., 0., -1.], [0., 0., -3.]));
    }
}

//! P872 race Pet policy. The existing PetState/sequence owner stores this state;
//! the actor's native publication applies its placement and accepted motion.
//! Host calls are scoped semantic commands, never pose/idle decisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Motion {
    pub clip: u32,
    pub enter: u32,
    pub restore: bool,
    pub back: u32,
    pub span: u32,
}
impl Motion {
    fn plain(clip: u32, enter: u32) -> Self {
        Self {
            clip,
            enter,
            restore: false,
            back: 300,
            span: 0,
        }
    }
}
#[derive(Clone, Copy)]
struct Idle {
    weight: u32,
    clip: u32,
    min: u32,
    max: u32,
    restore: bool,
    interval: bool,
    cue: u32,
}
// P872 0xa00978 and the final c3be79d5 idle policy. Equal bounds use the
// original sixty-second interval, including motions 12 and 13.
const IDLE: [Idle; 14] = [
    Idle {
        weight: 10,
        clip: 0,
        min: 2,
        max: 5,
        restore: false,
        interval: false,
        cue: 0,
    },
    Idle {
        weight: 10,
        clip: 10,
        min: 2,
        max: 5,
        restore: false,
        interval: false,
        cue: 0,
    },
    Idle {
        weight: 10,
        clip: 1,
        min: 2,
        max: 5,
        restore: true,
        interval: false,
        cue: 2,
    },
    Idle {
        weight: 50,
        clip: 11,
        min: 60,
        max: 60,
        restore: true,
        interval: true,
        cue: 0,
    },
    Idle {
        weight: 10,
        clip: 21,
        min: 2,
        max: 5,
        restore: true,
        interval: false,
        cue: 3,
    },
    Idle {
        weight: 10,
        clip: 20,
        min: 10,
        max: 60,
        restore: true,
        interval: true,
        cue: 4,
    },
    Idle {
        weight: 10,
        clip: 8,
        min: 1,
        max: 4,
        restore: false,
        interval: false,
        cue: 0,
    },
    Idle {
        weight: 10,
        clip: 6,
        min: 2,
        max: 5,
        restore: true,
        interval: false,
        cue: 5,
    },
    Idle {
        weight: 10,
        clip: 5,
        min: 2,
        max: 5,
        restore: true,
        interval: false,
        cue: 6,
    },
    Idle {
        weight: 10,
        clip: 7,
        min: 2,
        max: 5,
        restore: true,
        interval: false,
        cue: 7,
    },
    Idle {
        weight: 0,
        clip: 3,
        min: 2,
        max: 5,
        restore: true,
        interval: false,
        cue: 0,
    },
    Idle {
        weight: 0,
        clip: 4,
        min: 2,
        max: 5,
        restore: true,
        interval: false,
        cue: 0,
    },
    Idle {
        weight: 10,
        clip: 12,
        min: 1,
        max: 1,
        restore: true,
        interval: false,
        cue: 0,
    },
    Idle {
        weight: 10,
        clip: 13,
        min: 1,
        max: 1,
        restore: true,
        interval: false,
        cue: 0,
    },
];
pub(crate) fn equipped_motion(state: u32) -> Option<Motion> {
    let (clip, enter, back, span) = match state {
        3 => (40, 250, None, 0),
        4 => (41, 400, None, 0),
        5 => (42, 400, None, 0),
        8 => (45, 250, None, 0),
        9 => (46, 250, None, 0),
        10 => (47, 50, Some(150), 0),
        11 => (48, 50, Some(150), 0),
        12 => (49, 250, Some(250), 5000),
        13 => (50, 250, Some(250), 5000),
        14 | 19 => (51, 100, None, 0),
        15 => (52, 50, Some(50), 0),
        16 => (53, 250, None, 0),
        17 => (50, 250, Some(250), 0),
        _ => return None,
    };
    Some(Motion {
        clip,
        enter,
        restore: back.is_some(),
        back: back.unwrap_or(300),
        span,
    })
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    pub phase: u32,
    pub fraction: f64,
}
pub(crate) struct Frame {
    pub generation: u32,
    pub placement: Placement,
    pub ground: Option<Motion>,
    pub head: Option<Motion>,
}
pub(crate) struct RacePet {
    generation: u32,
    seed: u32,
    event: u32,
    phase: u32,
    jump_at: u32,
    next_idle: usize,
    idle_due: Option<u32>,
    rider: Option<u32>,
    ground: Option<Motion>,
    head: Option<Motion>,
    special_pending: bool,
    absorbed: std::collections::BTreeSet<String>,
    cue_serial: u32,
    cues: Vec<[u32; 3]>,
}
impl RacePet {
    pub fn new(generation: u32, seed: u32) -> Self {
        Self {
            generation,
            seed: seed.max(1),
            event: 0,
            phase: 0,
            jump_at: 0,
            next_idle: 0,
            idle_due: None,
            rider: None,
            ground: Some(Motion::plain(0, 0)),
            head: Some(Motion::plain(40, 0)),
            special_pending: false,
            absorbed: std::collections::BTreeSet::new(),
            cue_serial: 0,
            cues: vec![],
        }
    }
    pub fn reset(&mut self, generation: u32, seed: u32) -> bool {
        if generation <= self.generation {
            return false;
        }
        *self = Self::new(generation, seed);
        true
    }
    fn random(&mut self, bound: u32) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed as u64 * bound as u64 >> 32) as u32
    }
    fn cue(&mut self, id: u32) {
        if id == 0 {
            return;
        }
        self.cue_serial = self.cue_serial.wrapping_add(1).max(1);
        // An unobserved device never grows the animation owner without bound.
        if self.cues.len() == 32 {
            self.cues.remove(0);
        }
        self.cues.push([self.generation, self.cue_serial, id]);
    }
    /// 1 = accepted countdown two; 2 = countdown one/resumed racing;
    /// 3 = this rider's accepted SpecialShield absorption. All are idempotent.
    pub fn event(&mut self, generation: u32, serial: u32, kind: u32, at: u32) -> bool {
        if generation != self.generation
            || serial == 0
            || serial <= self.event
            || !(1..=3).contains(&kind)
        {
            return false;
        }
        self.event = serial;
        match kind {
            1 if self.phase == 0 => {
                self.phase = 1;
                self.jump_at = at;
                self.ground = Some(Motion::plain(30, 300));
                self.cue(1);
                true
            }
            2 if self.phase != 2 => {
                self.phase = 2;
                self.rider = None;
                true
            }
            3 if self.phase == 2 => {
                self.head = equipped_motion(12);
                self.special_pending = true;
                true
            }
            _ => false,
        }
    }
    pub fn absorb(&mut self, generation: u32, event: &str) -> bool {
        if generation != self.generation
            || self.phase != 2
            || event.is_empty()
            || event.len() > 128
            || self.absorbed.len() >= 4096
            || !self.absorbed.insert(event.to_owned())
        {
            return false;
        }
        self.head = equipped_motion(12);
        self.special_pending = true;
        true
    }
    pub fn frame(&mut self, time: u32, accepted_rider: Option<u32>) -> Frame {
        let elapsed = time.wrapping_sub(self.jump_at);
        if self.phase == 1 && elapsed < (1 << 31) && elapsed >= 1000 {
            self.phase = 2;
            self.rider = None;
        }
        if self.phase == 0
            && self
                .idle_due
                .is_none_or(|due| time.wrapping_sub(due) < (1 << 31))
        {
            let idle = IDLE[self.next_idle];
            let mut selection = self.random(IDLE.iter().map(|motion| motion.weight).sum());
            self.next_idle = IDLE
                .iter()
                .position(|motion| {
                    if selection <= motion.weight {
                        true
                    } else {
                        selection -= motion.weight;
                        false
                    }
                })
                .unwrap_or(0);
            let interval = if idle.min == idle.max {
                60_000
            } else {
                (idle.min + self.random(idle.max - idle.min)) * 1000
            };
            self.idle_due = Some(time.wrapping_add(interval));
            self.ground = Some(Motion {
                clip: idle.clip,
                enter: 300,
                restore: idle.restore,
                back: 300,
                span: if idle.interval { interval } else { 0 },
            });
            self.cue(idle.cue);
        }
        if self.phase == 2 && accepted_rider != self.rider {
            self.rider = accepted_rider;
            // An accepted SpecialShield event in this publication takes priority.
            if !self.special_pending {
                self.head = accepted_rider.and_then(equipped_motion);
            }
        }
        self.special_pending = false;
        Frame {
            generation: self.generation,
            placement: Placement {
                phase: self.phase,
                fraction: if self.phase == 1 {
                    if elapsed < (1 << 31) {
                        (elapsed as f64 / 1000.).min(1.)
                    } else {
                        0.
                    }
                } else if self.phase == 2 {
                    1.
                } else {
                    0.
                },
            },
            ground: self.ground.take(),
            head: self.head.take(),
        }
    }
    pub fn drain_cues(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.cues)
            .into_iter()
            .flatten()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn countdown_retry_and_generation_have_one_cue() {
        let mut pet = RacePet::new(4, 7);
        pet.frame(100, None);
        assert!(pet.event(4, 1, 1, 2000));
        assert!(!pet.event(4, 1, 1, 2000));
        assert!(!pet.event(4, 2, 1, 2000));
        assert_eq!(pet.drain_cues(), vec![4, 1, 1]);
        assert!(pet.drain_cues().is_empty());
        assert_eq!(
            pet.frame(2500, None).placement,
            Placement {
                phase: 1,
                fraction: 0.5
            }
        );
        assert_eq!(pet.frame(3000, Some(3)).placement.phase, 2);
        assert!(!pet.event(4, 3, 1, 2000));
        assert!(pet.reset(5, 8));
        assert!(!pet.reset(5, 9));
        assert!(!pet.event(4, 99, 1, 0));
        assert_eq!(pet.frame(0, None).placement.phase, 0);
        assert!(pet.event(5, 1, 1, 0));
        assert_eq!(pet.drain_cues(), vec![5, 1, 1]);
    }
    #[test]
    fn accepted_motion_and_targeted_shield_are_once() {
        let mut rider = RacePet::new(1, 1);
        let mut other = RacePet::new(1, 2);
        rider.frame(0, None);
        other.frame(0, None);
        rider.event(1, 1, 2, 0);
        other.event(1, 1, 2, 0);
        assert_eq!(rider.frame(100, Some(4)).head.unwrap().clip, 41);
        assert!(rider.frame(100, Some(4)).head.is_none());
        assert!(rider.event(1, 2, 3, 100));
        let success = rider.frame(100, Some(4)).head.unwrap();
        assert_eq!(
            (success.clip, success.span, success.restore),
            (49, 5000, true)
        );
        assert_eq!(other.frame(100, Some(3)).head.unwrap().clip, 40);
        assert!(!rider.event(1, 2, 3, 101));
        assert!(rider.absorb(1, "accepted-hit-44"));
        assert!(!rider.absorb(1, "accepted-hit-44"));
        assert!(!rider.absorb(0, "accepted-hit-45"));
        assert_eq!(rider.frame(102, Some(13)).head.unwrap().clip, 49);
        assert_eq!(rider.frame(103, Some(12)).head.unwrap().clip, 49);
        assert_eq!(rider.frame(104, Some(13)).head.unwrap().clip, 50);
        assert!(rider.frame(104, Some(13)).head.is_none());
    }
    #[test]
    fn native_idle_uses_bounded_authored_policy_and_same_frame_is_stable() {
        let mut pet = RacePet::new(1, 11);
        assert_eq!(pet.frame(0, None).ground.unwrap().clip, 0);
        assert!(pet.frame(0, None).ground.is_none());
        let mut seen = std::collections::BTreeSet::new();
        for time in (60_000..60_000_000).step_by(60_000) {
            let motion = pet.frame(time, None).ground.unwrap();
            assert!(!matches!(motion.clip, 3 | 4));
            seen.insert(motion.clip);
        }
        assert!(seen.len() > 8);
        assert!(pet.drain_cues().len() <= 32 * 3);
    }
}

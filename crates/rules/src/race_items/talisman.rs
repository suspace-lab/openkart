//! The talisman UI has five direct panels. Each draws one of four arrows
//! with replacement. The current arrow advances on a match, but the last
//! panel must finish its pressed animation before it can release the hit.
use super::*;
const FEEDBACK_MS: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Talisman {
    cast: u64,
    pub keys: [u8; 5],
    pub matched: u8,
    pub settled: u8,
    wrong: bool,
    feedback: Option<u32>,
}
impl Talisman {
    pub(super) fn new(cast: u64, mut seed: u32) -> Self {
        // Local deterministic stream, independent of later item draws.
        Self {
            cast,
            keys: std::array::from_fn(|_| [2, 3, 0, 1][roll(&mut seed, 4) as usize]),
            matched: 0,
            settled: 0,
            wrong: false,
            feedback: None,
        }
    }
    pub fn wrong(&self) -> bool {
        self.wrong
    }
    fn press(&mut self, key: u32, now: u32) {
        if key >= 4 || self.wrong || self.matched == 5 {
            return;
        }
        if self.keys[self.matched as usize] == key as u8 {
            self.matched += 1;
        } else {
            self.wrong = true;
        }
        self.feedback.get_or_insert(now);
    }
    fn complete(&mut self, now: u32) -> bool {
        let Some(at) = self.feedback else {
            return false;
        };
        let age = now.saturating_sub(at);
        // The native panel loop uses one shared timer. More keys may
        // arrive while a correct arrow is still in its pressed state.
        if self.settled < self.matched {
            if age > FEEDBACK_MS {
                self.settled += 1;
                self.feedback = (self.settled < self.matched || self.wrong).then_some(now);
            }
        } else if self.wrong && age > 2 * FEEDBACK_MS {
            // Wrong key: a blocked interval followed by error feedback.
            // Reset the cursor, preserving the original five draws.
            self.settled = 0;
            self.matched = 0;
            self.wrong = false;
            self.feedback = None;
        }
        self.settled == 5
    }
}
impl ItemState {
    pub fn talisman_press(&mut self, slot: usize, key: u32, now: u32) {
        if let Some(t) = self.cars[slot].talisman.as_mut() {
            t.press(key, now);
        }
    }
    pub(super) fn advance_talisman(
        &mut self,
        c: &mut Cast,
        d: &Definition,
        actions: &mut Vec<Action>,
    ) {
        let car = &mut self.cars[c.target];
        let Some(t) = car.talisman.as_mut().filter(|t| t.cast == c.id) else {
            return;
        };
        if self.now >= c.end {
            car.talisman = None;
            car.talisman_until = Some(self.step + steps(d.life("post")));
        } else if t.complete(self.now) {
            let life = d.life("escape");
            car.talisman = None;
            car.hit_until = self.step + steps(life);
            car.talisman_until = Some(car.hit_until + steps(d.life("post")));
            self.phase(c, "escape", life);
            actions.push(Action::Impact(self.casts.len()));
        }
    }
}

#[test]
fn ordered_arrows_wrong_key_and_strict_feedback() {
    let mut t = Talisman::new(42, 7);
    t.press(4, 0);
    t.press((t.keys[0] as u32 + 1) % 4, 1);
    t.press(t.keys[0].into(), 2);
    assert!(t.wrong() && !t.complete(201) && t.wrong());
    assert!(!t.complete(202) && !t.wrong());
    for k in t.keys {
        t.press(k.into(), 203);
    }
    assert!(!t.complete(303));
    for index in 1..=5 {
        assert_eq!(t.complete(203 + index * 101), index == 5);
    }
}

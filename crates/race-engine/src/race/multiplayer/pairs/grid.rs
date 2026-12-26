//! Ordinary fixed-step grids have exact peer poses (confidence 1) and no
//! render history. Freeze the integrated bodies before accumulating any hits.
use super::*;
use crate::RolloutFrame;

/// One joint event per pair. Ordinals follow this step's accepted gate events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContactEvent {
    pub id: u64,
    pub step: u32,
    pub slots: [u8; 2],
}

pub(crate) struct Snapshot {
    body: PairBody,
    half: [f64; 2],
    balance: f64,
}

impl Snapshot {
    pub(crate) fn read<K: core::Kernel>(driver: &mut DriverKernel<'_, K>) -> Result<Self> {
        let shape = get_native(driver.kernel(), 0, 256, 3)?;
        let scale = driver.collision_scale();
        Ok(Self {
            body: local_body(driver, &shape, scale)?,
            half: [shape[1], shape[2]],
            balance: balance(driver.kernel(), None, None)?,
        })
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Change {
    overlaps: bool,
    linear: V,
    angular: V,
    strength: Option<f64>,
    pub(crate) sources: u8,
}

impl Change {
    fn accumulate(&mut self, (linear, angular, strength): (V, V, f64), balance: f64) {
        self.linear = self.linear.add(scale_impulse(linear, 1., balance, 1.));
        self.angular = self.angular.add(scale_impulse(angular, 1., balance, 1.));
        self.strength = Some(self.strength.unwrap_or_default().max(strength));
    }
    pub(crate) fn apply<K: core::Kernel>(
        self,
        driver: &mut DriverKernel<'_, K>,
        frame: &mut RolloutFrame,
    ) -> Result<()> {
        if !self.overlaps {
            return Ok(());
        }
        driver.kernel().physics(|phase| {
            phase.apply_multiplayer_overlap();
            if let Some(strength) = self.strength {
                phase.apply_pair_impulse(
                    self.linear.course().values(),
                    self.angular.course().values(),
                    strength,
                );
                frame.velocity = phase.velocity();
            }
            Ok(())
        })
    }
}

pub(crate) fn solve(
    cars: &[Option<Snapshot>],
    slots: &[u8],
    step: u32,
    gate_count: usize,
) -> ([Change; 8], Vec<ContactEvent>) {
    let mut changes = [Change::default(); 8];
    let mut events = Vec::new();
    for (i, a) in cars.iter().enumerate() {
        let Some(a) = a else { continue };
        for (j, b) in cars.iter().enumerate().skip(i + 1) {
            let Some(b) = b else { continue };
            // Use the integrated boxes for both latch and impulse. A swept entry or a
            // penetration correction here would move cars outside the native box.
            let first = pair_contact(&a.body, &b.body, a.half, b.half);
            let second = pair_contact(&b.body, &a.body, b.half, a.half);
            changes[i].overlaps |= first.overlaps;
            changes[j].overlaps |= second.overlaps;
            let (first, second) = (first.impulse, second.impulse);
            if first.is_none() && second.is_none() {
                continue;
            }
            if let Some(response) = first {
                changes[i].sources |= 1 << j;
                changes[i].accumulate(response, a.balance);
            }
            if let Some(response) = second {
                changes[j].sources |= 1 << i;
                changes[j].accumulate(response, b.balance);
            }
            events.push(ContactEvent {
                id: (u64::from(step) << 32) | (gate_count + events.len()) as u64,
                step,
                slots: [slots[i], slots[j]],
            });
        }
    }
    (changes, events)
}

#[cfg(test)]
fn car(x: f64, speed: f64) -> Option<Snapshot> {
    let position = V::new(x, 0., 0.);
    Some(Snapshot {
        body: PairBody {
            position,
            matrix: [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            velocity: V::new(speed, 0., 0.),
            angular: V::default(),
            mass: 100.,
            half: [0.75, 1., 1.],
        },
        half: [0.75, 1.],
        balance: 1.,
    })
}

#[test]
fn separating_overlap_has_no_hit_or_source() {
    let separating = [car(0., -1.), car(1., 1.), car(5., 0.)];
    let (changes, events) = solve(&separating, &[1, 4, 7], 4, 0);
    assert!(events.is_empty());
    assert_eq!(
        changes.map(|c| c.overlaps),
        [true, true, false, false, false, false, false, false]
    );
    assert!(changes
        .iter()
        .all(|c| c.strength.is_none() && c.sources == 0));
}

#[test]
fn m4b_opposing_hits_cancel_on_frozen_middle_body() {
    let cars = [car(-1., 10.), car(0., 0.), car(1., -10.)];
    let (changes, events) = solve(&cars, &[1, 4, 7], 5, 2);
    assert_eq!(events.len(), 2);
    assert_eq!(changes.map(|c| c.sources), [2, 5, 2, 0, 0, 0, 0, 0]);
    assert_eq!(events[0].slots, [1, 4]);
    assert_eq!(events[1].slots, [4, 7]);
    assert_eq!(events[0].id, (5 << 32) + 2);
    assert!(changes[0].linear.x < 0.);
    assert_eq!(changes[0].linear.x, -changes[2].linear.x);
    assert!(changes[1].linear.zero());
    assert!(changes[1].strength.unwrap() > 0.);
}

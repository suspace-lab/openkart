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
        if let Some(strength) = self.strength {
            let mut impulse = [0.; 6];
            impulse[..3].copy_from_slice(&self.linear.course().values());
            impulse[3..].copy_from_slice(&self.angular.course().values());
            put_native(driver.kernel(), 0, 400, &impulse)?;
            command_native(driver.kernel(), 77, strength, 1)?;
            frame
                .velocity
                .copy_from_slice(&get_native(driver.kernel(), 0, 3, 3)?);
        }
        Ok(())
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
            // P3563 applies velocity changes only. A swept entry or a
            // penetration correction here would move cars outside the native box.
            let first = p3563_pair_response(&a.body, &b.body, a.half, b.half);
            let second = p3563_pair_response(&b.body, &a.body, b.half, a.half);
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

#[test]
fn m4b_opposing_hits_cancel_on_frozen_middle_body() {
    let car = |x, speed| {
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
    };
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

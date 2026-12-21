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
    start: V,
    half: [f64; 2],
    balance: f64,
}

impl Snapshot {
    pub(crate) fn read<K: core::Kernel>(
        driver: &mut DriverKernel<'_, K>,
        start: [f64; 3],
    ) -> Result<Self> {
        let shape = get_native(driver.kernel(), 0, 256, 3)?;
        let scale = driver.collision_scale();
        Ok(Self {
            body: local_body(driver, &shape, scale)?,
            start: V::read(&start).ai(),
            half: [shape[1], shape[2]],
            balance: balance(driver.kernel(), None, None)?,
        })
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Change {
    shift: V,
    linear: V,
    angular: V,
    strength: Option<f64>,
}

impl Change {
    fn accumulate(&mut self, a: &Snapshot, b: &Snapshot, normal: V, separation: V) {
        self.shift = self
            .shift
            .add(separation.scale(-b.body.mass / (a.body.mass + b.body.mass)));
        if pair_is_closing(&a.body, &b.body, a.half, b.half, Some(normal)) {
            let (linear, angular, strength) =
                pair_response_with_normal(&a.body, &b.body, a.half, b.half, Some(normal));
            self.linear = self.linear.add(scale_impulse(linear, 1., a.balance, 1.));
            self.angular = self.angular.add(scale_impulse(angular, 1., a.balance, 1.));
            self.strength = Some(self.strength.unwrap_or_default().max(strength));
        }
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
        if !self.shift.zero() {
            let position = V::read(&frame.position).add(self.shift.course()).values();
            put_native(driver.kernel(), 0, 0, &position)?;
            // Separation isn't a travelled gate segment, including on the next tick.
            driver.previous = position;
            frame.position = position;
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
            // Both endpoints belong to this tick. Reset and pose discontinuities
            // were excluded before capture, so no inter-frame sample cache.
            let Some(hit) =
                relay_contact::swept_contact(&a.body, &b.body, Some((a.start, b.start)))
            else {
                continue;
            };
            let separation = if hit.depth > 0. {
                hit.normal.scale(hit.depth + 0.001)
            } else {
                V::default()
            };
            changes[i].accumulate(a, b, hit.normal, separation);
            changes[j].accumulate(b, a, hit.normal.scale(-1.), separation.scale(-1.));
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
            start: position,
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
    assert_eq!(events[0].slots, [1, 4]);
    assert_eq!(events[1].slots, [4, 7]);
    assert_eq!(events[0].id, (5 << 32) + 2);
    assert!(changes[0].linear.x < 0.);
    assert_eq!(changes[0].linear.x, -changes[2].linear.x);
    assert!(changes[1].linear.zero() && changes[1].shift.zero());
    assert!(changes[1].strength.unwrap() > 0.);
}

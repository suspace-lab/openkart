//! Team speed races publish targets for the resident kart gauge queues.
use super::*;

#[derive(Clone)]
pub(super) struct TeamNitro {
    teams: Vec<u8>,
    pub(super) pools: [f32; 8],
}

impl TeamNitro {
    pub(super) fn new(teams: &[u8], len: usize) -> core::Result<Self> {
        if teams.len() != len || teams.iter().any(|id| !(1..=8).contains(id)) {
            return Err("Invalid team nitro lineup");
        }
        Ok(Self {
            teams: teams.to_vec(),
            pools: [0.; 8],
        })
    }

    pub(super) fn same_lineup(&self, saved: &Self) -> bool {
        self.teams == saved.teams
    }

    fn targets(&mut self, charges: [f64; 8]) -> [Option<f64>; 8] {
        // Sum a committed batch before clamping any team's target. One full
        // gauge consumes the entire batch, including the excess.
        let mut sums = [0.; 8];
        for (&team, charge) in self.teams.iter().zip(charges) {
            if charge.is_finite() && charge > 0. {
                sums[usize::from(team - 1)] += charge;
            }
        }
        let next: [Option<f64>; 8] = std::array::from_fn(|i| {
            let pool = &mut self.pools[i];
            let target = (*pool + (sums[i] / 8_000.) as f32).min(1.);
            if target == *pool {
                return None;
            }
            *pool = if target == 1. { 0. } else { target };
            Some(f64::from(target))
        });
        let mut per_driver = [None; 8];
        for (target, &team) in per_driver.iter_mut().zip(&self.teams) {
            *target = next[usize::from(team - 1)];
        }
        per_driver
    }

    pub(super) fn publish<'a>(
        &mut self,
        kernel: &mut core::KernelParams<'_, '_>,
        drivers: impl Iterator<Item = (core::VehicleBinding, bool, &'a mut Lifecycle)>,
        charges: [f64; 8],
    ) -> core::Result<()> {
        for ((binding, racing, life), target) in drivers.zip(self.targets(charges)) {
            if let (true, Some(target)) = (racing, target) {
                kernel.with_vehicle(binding, |k| {
                    life.driver
                        .as_mut()
                        .ok_or("Missing grid car")?
                        .with_kernel(k)
                        .enqueue_team_target(target)
                })?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn a_shared_gauge_publishes_one_target_per_team_and_discards_excess() {
    let mut gauge = TeamNitro::new(&[2, 1, 2, 1], 4).unwrap();
    let first = gauge.targets([1000., 1200., 3000., 800., 0., 0., 0., 0.]);
    assert_eq!(first[..4], [Some(0.5), Some(0.25), Some(0.5), Some(0.25)]);
    let mut swapped = TeamNitro::new(&[1, 2, 1, 2], 4).unwrap();
    let alternate = swapped.targets([800., 3000., 1200., 1000., 0., 0., 0., 0.]);
    assert_eq!(alternate[..4], [Some(0.25), Some(0.5), Some(0.25), Some(0.5)]);
    let full = gauge.targets([3000., 0., 3000., 0., 0., 0., 0., 0.]);
    assert_eq!(full[..4], [Some(1.), None, Some(1.), None]);
    assert_eq!(gauge.pools[..2], [0.25, 0.]);
    let next = gauge.targets([800., 0., 0., 0., 0., 0., 0., 0.]);
    assert_eq!(next[0], Some(f64::from(0.1_f32)));
    assert_eq!(gauge.targets([0.; 8]), [None; 8]);
}

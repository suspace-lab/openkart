//! Freeze every trail before stepping any car. Timers and samples belong to
//! the same committed grid progress as the vehicle checkpoint.
use super::*;
use openkart_rules::slipstream::{Follower, Output, Slipstream, Trail};
use openkart_simulation::peer_driving;

#[derive(Clone, Default)]
pub(super) struct Car {
    trail: Trail,
    timer: Slipstream,
}

pub(super) fn advance(
    cars: &mut [Car],
    kernel: &mut core::KernelParams<'_, '_>,
    drivers: impl Iterator<Item = (core::VehicleBinding, bool)>,
    now: u32,
) -> core::Result<[Output; 8]> {
    let mut followers = [None; 8];
    let mut outputs = [Output::default(); 8];
    for (i, (binding, eligible)) in drivers.enumerate() {
        let car = &mut cars[i];
        if !eligible {
            *car = Car::default();
            continue;
        }
        kernel.physics_for(binding, |phase| {
            let body = phase.body();
            let position = body.position.map(|x| x as f32);
            let locked = phase.draft_locked();
            // Even a car without its own draft ability can lead another car.
            car.trail
                .sample(position, body.forward.map(|x| x as f32), locked);
            let values = phase.values();
            let duration_ms = core::number_word(values[peer_driving::DRAFT_TICK]);
            if duration_ms != 0 {
                if let Some(params) = peer_driving::Parameters::decode(
                    &values[peer_driving::CONFIG_OFFSET..][..peer_driving::CONFIG_LEN],
                ) {
                    followers[i] = Some(Follower {
                        position,
                        velocity: body.velocity.map(|x| x as f32),
                        locked,
                        duration_ms,
                        multiplier: params.draft_multiplier as f32,
                    });
                }
            }
            Ok(())
        })?;
    }
    for (i, driver) in followers.into_iter().take(cars.len()).enumerate() {
        let Some(driver) = driver else {
            cars[i].timer = Slipstream::default();
            continue;
        };
        let (before, rest) = cars.split_at_mut(i);
        let (own, after) = rest.split_first_mut().unwrap();
        let others = before.iter().chain(after.iter()).map(|car| &car.trail);
        outputs[i] = own.timer.advance(now, driver, others);
    }
    Ok(outputs)
}

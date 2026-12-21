//! Explicit diagnostic-build interventions. Ordinary builds contain no export.
#[cfg(feature = "diagnostics")]
use crate::{RuntimeError, RuntimeErrorExt};
#[cfg(feature = "diagnostics")]
use bevy::prelude::World;
#[cfg(feature = "diagnostics")]
use openkart_simulation::app_runtime::Kernel;

fn validate(values: &[f64]) -> Result<(), &'static str> {
    if values.len() != 12 || values.iter().any(|v| !v.is_finite()) {
        return Err("Invalid automation teleport packet");
    }
    if values[9] < 0.
        || values[9].fract() != 0.
        || values[9] > u32::MAX as f64
        || ![0., 1.].contains(&values[10])
        || values[11] < 0.
        || values[11].fract() != 0.
        || values[11] > u32::MAX as f64
    {
        return Err("Invalid automation route override");
    }
    if (values[9] as u32).checked_mul(8).is_none() {
        return Err("Automation section offset overflow");
    }
    Ok(())
}
#[cfg(feature = "diagnostics")]
pub fn teleport(
    world: &mut World,
    session: u32,
    race: u32,
    values: &[f64],
) -> Result<(), RuntimeError> {
    validate(values).map_err(RuntimeError::message)?;
    crate::race_lifecycle::closed::with_driver(world, session, race, |driver| {
        // Validate the selected original road before changing either owner.
        driver
            .kernel()
            .buffer(3, 0, 0, values[9] as usize * 8, 8, None)?;
        let actor = driver.actor;
        let mut route = driver.route()?;
        route[0] = values[9];
        if values[10] == 1. {
            route[1] = values[11];
        }
        route[2..].fill(0.);
        driver.complete_checkpoint_pose(&values[..9], true)?;
        driver.kernel().route(|phase| {
            phase.replace_state(
                actor,
                route.try_into().map_err(|_| "Automation route layout")?,
            )
        })?;
        Ok(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interventions_require_a_finite_explicit_route_packet() {
        let mut values = [0.; 12];
        assert_eq!(validate(&values), Ok(()));
        values[10] = 2.;
        assert!(validate(&values).is_err());
        values[10] = 1.;
        values[11] = 4.;
        assert_eq!(validate(&values), Ok(()));
        values[11] = f64::NAN;
        assert!(validate(&values).is_err());
        assert!(validate(&[]).is_err());
        values[11] = 0.;
        values[9] = u32::MAX as f64;
        assert!(validate(&values).is_err());
    }
}

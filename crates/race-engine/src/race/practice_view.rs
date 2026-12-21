//! Read-only practice presentation from the resident Driver and lifecycle.
//! No checkpoint, event acknowledgement, RNG draw or extra simulation tick.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::app_runtime as core;
use openkart_simulation::app_runtime::Kernel;
use serde_json::{json, Value};
fn error(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
fn f(value: f64) -> f64 {
    value as f32 as f64
}
fn vector(values: &[f64]) -> Value {
    json!({"x":values[0],"y":values[1],"z":values[2]})
}

pub fn value(world: &mut World, session: u32, race: u32, time: f64) -> Result<Value, RuntimeError> {
    if !time.is_finite() {
        return Err(error("Invalid practice presentation time"));
    }
    let best_lap = crate::race_lifecycle::closed::practice_best_lap(world, session, race)?;
    let frame = crate::race_frame::read_driver(world, session, race, time)?;
    let (pose, direction, affect_basis) =
        crate::race_lifecycle::closed::with_driver(world, session, race, |driver| {
            let pose = driver.recording_sample(time)?;
            let route = driver.route()?;
            let actor = driver.actor;
            // Use the authoritative existing sampler, restoring ALL its scratch
            // IO on success and failure. Route actor/state is never written.
            let saved_io = driver.kernel().buffer(3, 5, 0, 0, 128, None)?;
            let sampled = (|| {
                driver.kernel().buffer(3, 5, 0, 0, 2, Some(&[0., 0.]))?;
                if driver.kernel().track_query(1, actor) != 0 {
                    return Err("Practice route sample rejected");
                }
                let io = driver.kernel().buffer(3, 5, 0, 10, 11, None)?;
                if io[1] != 0. {
                    return Ok([io[5], io[6], io[7]]);
                }
                let section = driver
                    .kernel()
                    .buffer(3, 0, 0, route[0] as usize * 8, 8, None)?;
                let count = section[2] as usize;
                if count == 0 {
                    return Err("Practice route frame missing");
                }
                let at = (section[1] as usize + count - 1) * 9 + 3;
                let direction = driver.kernel().buffer(3, 1, 0, at, 3, None)?;
                Ok([direction[0], direction[1], direction[2]])
            })();
            driver
                .kernel()
                .buffer(3, 5, 0, 0, saved_io.len(), Some(&saved_io))?;
            Ok((pose, sampled?, driver.affect_basis))
        })?;
    // Route sampling finishes and restores its scratch before read-only physics
    // projection. These reads keep their original order without a Core scope.
    let (a, flags) = crate::physics_observation::snapshot(world).map_err(error)?;
    let charger = crate::physics_observation::charger(world).map_err(error)?;
    let n = |slot: usize| a[32 + slot];
    let flag = |slot: usize| flags[slot] != 0;
    let mut state = frame["compat"]["state"].clone();
    // Original KartState's optional basis is absent until a map effect owns it.
    state
        .as_object_mut()
        .ok_or_else(|| error("Practice state missing"))?
        .remove("mapItemAffectBasis");
    if let Some(basis) = affect_basis {
        state["mapItemAffectBasis"] = json!(basis);
    }
    let motion = frame["semantic"]["motion"].clone();
    let mut rider = frame["semantic"]["rider"].clone();
    // Compatibility frame reads have no host input argument. The resident
    // presentation input is the same value consumed by map_kart_prepare.
    rider["rawSteer"] = json!(a[387]);
    let mut hud = frame["semantic"]["hud"].clone();
    let mut tachometer = json!({"speed":{"displaySpeed":n(57),"layerThreshold":a[300]},
        "incGauge":flag(7),"draftOn":false});
    if a[325] != 0. {
        let gauge = f(n(7));
        let length = f(a[301]);
        let minimum = f(a[314]);
        let speed = f(n(57));
        let collision_minimum = f(a[276]);
        tachometer["generation"] = json!({"stateCode":n(35),"dualBoosterMode":n(37),"dualBoosterState":n(38),
            "collision":{"crash":!speed.is_nan() && !collision_minimum.is_nan() && speed>=collision_minimum,
                "charging":n(15)!=0. && n(13)==0.,"timerEnabled":f(n(12))>0.,
                "collisionAnchorMs":core::number_word(n(15)),"refillAnchorMs":core::number_word(n(13)),
                "cooldownMs":core::number_word(a[320])},
            "exceed":{"active":flag(6),"usable":gauge>=minimum,
                "usableThresholdRatio":if length==0.{0.}else{{let ratio=f(minimum/length);if ratio<=0.{0.}else if ratio>1.{1.}else{ratio}}},"full":gauge==length},
            "charger":{"count":core::number_word(n(48)),"capacity":core::number_word(a[323]),
                "active":charger.0,"durationMs":charger.1},
            "teamSettledAtMs":core::number_word(n(83)),"driftMaxGauge":a[292]});
    }
    hud["tachometer"] = tachometer;
    Ok(
        json!({"timeMs":time,"pose":{"timeMs":pose[0],"x":pose[1],"y":pose[2],"z":pose[3],
        "w":pose[4],"qx":pose[5],"qy":pose[6],"qz":pose[7],"status":pose[8]},
        "state":state,"body":frame["compat"]["body"],"motion":motion,"rider":rider,"routeDirection":vector(&direction),
        "lap":frame["semantic"]["lap"],"route":frame["semantic"]["route"],"bestLapMs":best_lap,"hud":hud,
        // The full current semantic HUD accompanies the legacy nested shape.
        // Both are from this read; host browsing never rereads the live Driver.
        "nativeHud":frame["semantic"]["hud"],
        "animation":{"physicsState":a[424],"dualMode":a[426],"displaySpeedKmh":a[425],"chargerActive":charger.0}}),
    )
}
pub fn read(world: &mut World, session: u32, race: u32, time: f64) -> Result<String, RuntimeError> {
    serde_json::to_string(&value(world, session, race, time)?)
        .map_err(|_| error("Practice presentation serialization failed"))
}
// Optimization note (practice-presentation-readback): this cold snapshot retains the
// existing R1 owned JSON frame projection for compatibility. A typed shared
// observation could avoid unused fields and one Driver clone. Candidate/risk:
// keep event expiry, affect-basis and sampler scratch strictly read-only and
// compare every Number/optional field against the independent host snapshot.
// CPU/init/memory benefit NOT_MEASURED; no speculative optimization claimed.

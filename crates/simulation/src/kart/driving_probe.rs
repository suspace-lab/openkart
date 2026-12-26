//! Headless fixed-input probes shared with runtime wiring tests. This drives
//! the same Kart kernels used in production, with no renderer or app world.
use super::*;

#[derive(Clone, Copy, Debug)]
pub enum DrivingProbe {
    Acceleration,
    Coast,
    Reverse,
    GripBrake,
    SlipBrake,
    Steering,
    TriggerDrift,
    ActiveDrift,
    DriftGauge,
    ChargedDriftGauge,
    SpeedGauge,
    ChargedSpeedGauge,
    DraftGate,
    PreserveGauge,
    LandingRecovery,
    StartBoost,
    NormalBoost,
    TeamBoost,
    DriftBoostWindow,
    BoostAcceleration,
    TransformAcceleration,
    DriftBoostAcceleration,
    CollisionBox,
    InstantAcceleration,
    InstantAcceptance,
    InstantGripCharge,
    InstantBoostCharge,
    ChargedInstantBoostCharge,
    InstantWallCharge,
    ChargedInstantWallCharge,
    WallRefill,
    WallBoundRefill,
    DriftEscapeForce,
    DualClassifier,
    DualAcceleration,
    SlotCount,
    ChargerUses,
    ChargerDuration,
}

fn seeded(values: &[f64; LEN]) -> Kart {
    let mut kart = fresh_kart();
    kart.values = *values;
    kart.values[kart_word::MASS] = kart.values[kart_word::MASS].max(1.0);
    kart.values[kart_word::RIGHT..kart_word::RIGHT + 3].copy_from_slice(&[1.0, 0.0, 0.0]);
    kart.values[kart_word::FORWARD..kart_word::FORWARD + 3].copy_from_slice(&[0.0, 0.0, 1.0]);
    kart.values[kart_word::UP..kart_word::UP + 3].copy_from_slice(&[0.0, 1.0, 0.0]);
    kart.values[AVERAGE..AVERAGE + 3].copy_from_slice(&[0.0, 1.0, 0.0]);
    kart.values[GROUNDED] = 1.0;
    kart.values[kart_word::THROTTLE] = 1.0;
    kart.values[kart_word::SURFACE_DRAG] = 1.0;
    kart.values[kart_word::SPEED_SLOT_COUNT] =
        if (1.0..=3.0).contains(&kart.values[kart_word::SPEED_SLOT_COUNT]) {
            kart.values[kart_word::SPEED_SLOT_COUNT]
        } else {
            2.0
        };
    kart.flags[Flag::ContactWorking as usize] = 1;
    kart.set(RuntimeField::LiveForwardAccel, values[32 + 40]);
    kart.set(RuntimeField::LiveDragFactor, values[32 + 41]);
    kart.set(RuntimeField::DriveScale, 1.0);
    kart.set(RuntimeField::DraftAccelerationScale, 1.0);
    kart.set(RuntimeField::DragScale, 1.0);
    kart.set(RuntimeField::CatchupDragScale, 1.0);
    kart.set(RuntimeField::GravityDivisor, 1.0);
    kart.set(RuntimeField::SteeringExponentialScale, 1.0);
    kart.set(RuntimeField::CatchupSteeringScale, 1.0);
    kart.set(RuntimeField::ChargerDurationScale, 1.0);
    kart.set(
        RuntimeField::MassGravityForce,
        f(kart.values[kart_word::MASS] * 9.8),
    );
    kart
}

fn step_longitudinal(kart: &mut Kart, frames: u32) -> f64 {
    const DT: f64 = 0.016;
    for frame in 0..frames {
        put(&mut kart.values, FORCE, [0.0; 3]);
        put(&mut kart.values, TORQUE, [0.0; 3]);
        kart.rebuild();
        kart.longitudinal(DT);
        kart.drag(false);
        kart.velocity(DT);
        kart.finish_frame(1000.0 + f64::from(frame) * 16.0);
        kart.rebuild();
    }
    kart.n(RuntimeField::LocalForwardSpeed)
}

fn speed_along(kart: &mut Kart, forward: f64, right: f64) {
    let mut velocity = [0.0; 3];
    for axis in 0..3 {
        velocity[axis] = f(kart.values[kart_word::FORWARD + axis] * forward
            + kart.values[kart_word::RIGHT + axis] * right);
    }
    put(&mut kart.values, VELOCITY, velocity);
    kart.rebuild();
}

pub fn simulate_driving_probe(values: &[f64; LEN], probe: DrivingProbe) -> f64 {
    let mut kart = seeded(values);
    match probe {
        DrivingProbe::Acceleration => step_longitudinal(&mut kart, 12),
        DrivingProbe::Coast => {
            kart.values[kart_word::THROTTLE] = 0.0;
            speed_along(&mut kart, 40.0, 0.0);
            step_longitudinal(&mut kart, 12)
        }
        DrivingProbe::Reverse => {
            kart.values[kart_word::THROTTLE] = 0.0;
            kart.values[kart_word::REVERSE] = 1.0;
            kart.set(RuntimeField::ReverseAccumulator, 0.3);
            step_longitudinal(&mut kart, 12)
        }
        DrivingProbe::GripBrake => {
            kart.values[kart_word::THROTTLE] = 0.0;
            kart.values[kart_word::REVERSE] = 1.0;
            speed_along(&mut kart, 35.0, 0.0);
            step_longitudinal(&mut kart, 8);
            kart.n(RuntimeField::BodySpeed)
        }
        DrivingProbe::SlipBrake => {
            kart.values[kart_word::THROTTLE] = 0.0;
            kart.values[kart_word::REVERSE] = 1.0;
            speed_along(&mut kart, 0.0, 35.0);
            kart.set(RuntimeField::LocalForwardSpeed, 35.0);
            step_longitudinal(&mut kart, 8);
            kart.n(RuntimeField::BodySpeed)
        }
        DrivingProbe::Steering => {
            speed_along(&mut kart, 30.0, 3.0);
            kart.values[kart_word::RAW_STEERING] = 0.7;
            kart.steering(0.016);
            kart.n(RuntimeField::SteeringAngle)
                + kart.values[TORQUE + 1]
                + kart.values[TORQUE + 2]
                + kart.values[FORCE..FORCE + 3].iter().sum::<f64>()
        }
        DrivingProbe::TriggerDrift => {
            speed_along(&mut kart, 30.0, 10.0);
            kart.values[kart_word::RAW_STEERING] = 0.7;
            kart.flags[Flag::TriggerPhase as usize] = 1;
            kart.steering(0.016);
            kart.values[TORQUE + 1] + kart.values[TORQUE + 2] + kart.n(RuntimeField::TriggerTimer)
        }
        DrivingProbe::ActiveDrift => {
            speed_along(&mut kart, 30.0, 10.0);
            kart.values[kart_word::RAW_STEERING] = 0.7;
            kart.flags[Flag::ActiveDrift as usize] = 1;
            kart.steering(0.016);
            kart.values[TORQUE + 1]
                + kart.values[TORQUE + 2]
                + kart.values[FORCE..FORCE + 3].iter().sum::<f64>()
        }
        DrivingProbe::DriftGauge | DrivingProbe::ChargedDriftGauge => {
            kart.set(RuntimeField::LocalForwardSpeed, 30.0);
            kart.set(RuntimeField::LocalRightSpeed, 20.0);
            kart.flags[Flag::DriftGaugeWindow as usize] = 1;
            if matches!(probe, DrivingProbe::ChargedDriftGauge) {
                kart.flags[Flag::ChargerEnabled as usize] = 1;
                kart.flags[Flag::ChargerActive as usize] = 1;
            }
            kart.drift_gauge(0.05, false);
            kart.n(RuntimeField::PendingGauge)
        }
        DrivingProbe::SpeedGauge | DrivingProbe::ChargedSpeedGauge => {
            kart.values[kart_word::DRIFT_MAX_GAUGE] =
                kart.values[kart_word::DRIFT_MAX_GAUGE].max(2.0);
            kart.set(
                RuntimeField::CommittedGauge,
                (kart.values[kart_word::DRIFT_MAX_GAUGE] - 500.0).max(0.0),
            );
            kart.flags[Flag::TachometerIncGauge as usize] = 1;
            if matches!(probe, DrivingProbe::ChargedSpeedGauge) {
                kart.flags[Flag::ChargerEnabled as usize] = 1;
                kart.flags[Flag::ChargerActive as usize] = 1;
            }
            kart.speed_gauge(1.0, false);
            kart.n(RuntimeField::CommittedGauge)
        }
        DrivingProbe::DraftGate => {
            kart.values[kart_word::SPEED_GAUGE_USES_DRAFT_TICK] = 1.0;
            kart.set(RuntimeField::PhysicsState, 0.0);
            kart.set(RuntimeField::CachedDisplaySpeedKmh, 200.0);
            kart.tachometer_inc(false);
            if kart.flag(Flag::TachometerIncGauge) {
                1.0
            } else {
                0.0
            }
        }
        DrivingProbe::PreserveGauge => {
            kart.set(RuntimeField::PendingGauge, 100.0);
            kart.flags[Flag::DriftGaugeWindow as usize] = 1;
            kart.preserve_gauge(true);
            kart.n(RuntimeField::PendingGauge)
        }
        DrivingProbe::LandingRecovery => {
            let mut recovery = crate::race_driver::Recovery::default();
            recovery.start(2000., 1500., 0.);
            recovery.forward(1000.);
            recovery.update_map(2000., &kart.values) as u8 as f64
        }
        DrivingProbe::StartBoost => {
            kart.start_booster();
            kart.values[kart_word::THROTTLE] = 1.0;
            let speed = step_longitudinal(&mut kart, 10);
            speed + kart.n(RuntimeField::StateRemainingMs) * 0.000001
        }
        DrivingProbe::NormalBoost | DrivingProbe::TeamBoost => {
            let team = matches!(probe, DrivingProbe::TeamBoost);
            kart.values[kart_word::SPEED_SLOT_COUNT] = 2.0;
            kart.values[kart_word::TEAM_BOOSTER] = f64::from(u8::from(team));
            kart.values[kart_word::SPEED_SLOTS] = if team { 14. } else { 6. };
            kart.normal_booster(false);
            let speed = step_longitudinal(&mut kart, 10);
            speed + kart.n(RuntimeField::StateRemainingMs) * 0.000001
        }
        DrivingProbe::DriftBoostWindow => {
            kart.set(RuntimeField::PhysicsState, 2.0);
            kart.set(RuntimeField::DriftLifecycleB50, 1.0);
            kart.start_button_boost();
            kart.n(RuntimeField::DriftLifecycleB44)
        }
        DrivingProbe::BoostAcceleration => {
            kart.set(RuntimeField::PhysicsState, 3.0);
            step_longitudinal(&mut kart, 12)
        }
        DrivingProbe::TransformAcceleration => {
            kart.values[kart_word::TRANSFORM_FORCE_DRIVEN] = 1.0;
            kart.set(RuntimeField::AnimationSlot, 2.0);
            kart.set(RuntimeField::PhysicsState, 3.0);
            step_longitudinal(&mut kart, 12)
        }
        DrivingProbe::DriftBoostAcceleration => {
            kart.set(RuntimeField::PhysicsState, 2.0);
            kart.flags[Flag::OneSubstepDrift as usize] = 1;
            step_longitudinal(&mut kart, 12)
        }
        DrivingProbe::InstantAcceleration => {
            kart.set(RuntimeField::PhysicsState, 3.0);
            kart.set(RuntimeField::CachedDisplaySpeedKmh, 100.0);
            kart.flags[Flag::InstantAccelerationActive as usize] = 1;
            step_longitudinal(&mut kart, 12)
        }
        DrivingProbe::InstantAcceptance => {
            kart.set(RuntimeField::InstantGauge, 700.0);
            kart.try_instant_acceleration();
            if kart.flag(Flag::InstantAccelerationActive) {
                1.0
            } else {
                0.0
            }
        }
        DrivingProbe::InstantGripCharge
        | DrivingProbe::InstantBoostCharge
        | DrivingProbe::ChargedInstantBoostCharge => {
            kart.set(
                RuntimeField::PhysicsState,
                if matches!(probe, DrivingProbe::InstantGripCharge) {
                    0.0
                } else {
                    3.0
                },
            );
            kart.set(RuntimeField::CachedDisplaySpeedKmh, 200.0);
            kart.set(RuntimeField::InstantGauge, 100.0);
            if matches!(probe, DrivingProbe::ChargedInstantBoostCharge) {
                kart.flags[Flag::ChargerEnabled as usize] = 1;
                kart.flags[Flag::ChargerActive as usize] = 1;
            }
            kart.instant_gauge(0.1);
            kart.n(RuntimeField::InstantGauge)
        }
        DrivingProbe::InstantWallCharge | DrivingProbe::ChargedInstantWallCharge => {
            kart.set(RuntimeField::CurrentUpdateMs, 1500.0);
            kart.set(RuntimeField::CachedDisplaySpeedKmh, 300.0);
            kart.set(RuntimeField::InstantWallPreSpeedKmh, 400.0);
            kart.set(RuntimeField::InstantWallCooldownAnchorMs, 1000.0);
            kart.set(RuntimeField::InstantGauge, 100.0);
            if matches!(probe, DrivingProbe::ChargedInstantWallCharge) {
                kart.flags[Flag::ChargerEnabled as usize] = 1;
                kart.flags[Flag::ChargerActive as usize] = 1;
            }
            kart.begin_instant_wall(1500);
            kart.instant_wall(2000);
            kart.n(RuntimeField::InstantGauge)
        }
        DrivingProbe::WallRefill => {
            kart.set(RuntimeField::CurrentUpdateMs, 600.0);
            kart.set(RuntimeField::CachedDisplaySpeedKmh, 300.0);
            kart.set(RuntimeField::WallCollisionPreSpeedKmh, 400.0);
            kart.set(RuntimeField::WallCollisionAnchorMs, 100.0);
            kart.set(RuntimeField::ResetRefillAnchorMs, 0.0);
            kart.set(RuntimeField::CommittedGauge, 0.0);
            kart.settle_wall(600);
            kart.n(RuntimeField::ResetRefillRemaining)
        }
        DrivingProbe::WallBoundRefill => {
            kart.set(RuntimeField::CurrentUpdateMs, 3000.0);
            kart.set(RuntimeField::CachedDisplaySpeedKmh, 300.0);
            kart.set(RuntimeField::WallCollisionPreSpeedKmh, 400.0);
            kart.set(RuntimeField::ResetRefillAnchorMs, 0.0);
            kart.begin_wall();
            kart.settle_wall(3500);
            kart.n(RuntimeField::ResetRefillRemaining)
        }
        DrivingProbe::DriftEscapeForce => {
            speed_along(&mut kart, 20.0, 30.0);
            kart.values[kart_word::RAW_STEERING] = 0.2;
            kart.steering(0.016);
            put(&mut kart.values, FORCE, [0.0; 3]);
            kart.longitudinal(0.016);
            kart.values[FORCE..FORCE + 3].iter().sum::<f64>()
        }
        DrivingProbe::CollisionBox => {
            kart.values[kart_word::CONTACT_MOTION] = 1.0;
            kart.values[kart_word::CONTACT_MOTION_Y] = 1.0;
            kart.collision_box(1.0, 2);
            kart.values[kart_word::BOX_HALF_WIDTH] + kart.values[kart_word::BOX_HALF_HEIGHT]
        }
        DrivingProbe::DualClassifier => {
            kart.values[kart_word::DUAL_BOOSTER_ENABLED] = 1.0;
            kart.set(RuntimeField::PhysicsState, 3.0);
            kart.set(RuntimeField::StateRemainingMs, 1700.0);
            kart.set(RuntimeField::CachedDisplaySpeedKmh, 200.0);
            kart.set(RuntimeField::DualBoosterState, 0.0);
            kart.refresh_dual();
            kart.n(RuntimeField::DualBoosterState)
        }
        DrivingProbe::DualAcceleration => {
            kart.set(RuntimeField::PhysicsState, 10.0);
            step_longitudinal(&mut kart, 12)
        }
        DrivingProbe::SlotCount => {
            let count = (kart.values[kart_word::SPEED_SLOT_COUNT] as usize).clamp(1, 3);
            for slot in 0..count {
                kart.values[kart_word::SPEED_SLOTS + slot] = 6.0;
            }
            kart.normal_booster(false);
            kart.values[kart_word::NITRO_COUNT]
        }
        DrivingProbe::ChargerUses | DrivingProbe::ChargerDuration => {
            kart.flags[Flag::ChargerEnabled as usize] = 1;
            kart.set(RuntimeField::CurrentUpdateMs, 1000.0);
            let configured = kart.values[kart_word::CHARGER_SYSTEM_BOOSTER_USE_COUNT];
            let uses = if matches!(probe, DrivingProbe::ChargerUses) {
                2.0
            } else {
                configured.max(1.0)
            };
            kart.set(RuntimeField::ChargerBoosterUses, uses);
            kart.set(RuntimeField::ChargerPendingUses, uses);
            kart.activate_charger();
            kart.n(RuntimeField::ChargerExpiryMs)
        }
    }
}

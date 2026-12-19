//! Capability gate regressions (standard dual gating vs modern V1/adaptive).
use super::*;
use serde_json::Value;

fn fixture(name: &str) -> Value {
    let source = match name {
        "modern" => include_str!("../../tests/fixtures/modern-driving-capabilities.json"),
        "standard" => include_str!("../../tests/fixtures/standard-driving-capabilities.json"),
        _ => unreachable!(),
    };
    serde_json::from_str(source).unwrap()
}
fn num(v: &Value, key: &str) -> f64 {
    v[key]
        .as_f64()
        .unwrap_or_else(|| panic!("missing {key} in {v}"))
}
fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}
fn close(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= 1e-5_f64.max(expected.abs() * 3e-7),
        "{label}: {actual} / {expected}"
    );
}

fn modern_kart(grade: f64) -> Kart {
    let data = fixture("modern");
    let params = if grade == 8. {
        &data["v1"]["parameters"]
    } else {
        &data["parameters"]
    };
    let mut kart = fresh_kart();
    let mut set = |word: usize, value: f64| kart.values[word] = value;
    set(
        kart_word::INST_ACCEL_GAUGE_LENGTH,
        num(params, "instAccelGaugeLength"),
    );
    set(
        kart_word::INST_ACCEL_GAUGE_MIN_USABLE,
        num(params, "instAccelGaugeMinUsable"),
    );
    set(kart_word::INST_ACCEL_FACTOR, num(params, "instAccelFactor"));
    set(
        kart_word::CHARGE_INST_ACCEL_GAUGE_BY_GRIP,
        num(params, "chargeInstAccelGaugeByGrip"),
    );
    set(
        kart_word::CHARGE_INST_ACCEL_GAUGE_BY_BOOST,
        num(params, "chargeInstAccelGaugeByBoost"),
    );
    set(
        kart_word::CHARGE_INST_ACCEL_GAUGE_BY_BOOST_ADDED,
        num(params, "chargeInstAccelGaugeByBoostAdded"),
    );
    set(
        kart_word::CHARGER_SYSTEM_BOOSTER_USE_COUNT,
        num(params, "chargerSystemBoosterUseCount"),
    );
    set(
        kart_word::CHARGER_SYSTEM_USE_TIME,
        num(params, "chargerSystemUseTime"),
    );
    set(
        kart_word::DUAL_BOOSTER_TICK_MIN,
        num(params, "dualBoosterTickMin"),
    );
    set(
        kart_word::DUAL_BOOSTER_TICK_MAX,
        num(params, "dualBoosterTickMax"),
    );
    set(
        kart_word::DUAL_MUL_ACCEL_FACTOR,
        num(params, "dualMulAccelFactor"),
    );
    set(
        kart_word::DUAL_TRANS_LOW_SPEED,
        num(params, "dualTransLowSpeed"),
    );
    set(
        kart_word::INST_ACCEL_GAUGE_COOLDOWN_TIME,
        num(params, "instAccelGaugeCooldownTime"),
    );
    set(
        kart_word::INST_ACCEL_GAUGE_MIN_VEL_BOUND,
        num(params, "instAccelGaugeMinVelBound"),
    );
    set(
        kart_word::INST_ACCEL_GAUGE_MIN_VEL_LOSS,
        num(params, "instAccelGaugeMinVelLoss"),
    );
    set(
        kart_word::CHARGE_INST_ACCEL_GAUGE_BY_WALL,
        num(params, "chargeInstAccelGaugeByWall"),
    );
    set(
        kart_word::CHARGE_INST_ACCEL_GAUGE_BY_WALL_ADDED,
        num(params, "chargeInstAccelGaugeByWallAdded"),
    );
    set(
        kart_word::AUTO_CHARGE_LOW_SPEED,
        num(&data, "autoChargeLowSpeed"),
    );
    set(kart_word::INSTANT_WALL_CHARGE_GRADUAL, 1.0);
    set(kart_word::INSTANT_GAUGE_RECHARGE_ON_DEPLETION, 1.0);
    kart.values[kart_word::SPEED_SLOT_COUNT] = 2.0;
    kart.set(RuntimeField::ChargerDurationScale, 1.0);
    kart.flags[Flag::ChargerEnabled as usize] = u8::from(grade == 9.);
    kart
}

#[test]
fn p3563_shared_instant_gauge_matches_fixture_consumers() {
    let data = fixture("modern");
    for row in data["gauge"].as_array().unwrap() {
        let mut kart = modern_kart(9.0);
        kart.set(RuntimeField::PhysicsState, num(row, "state"));
        kart.set(RuntimeField::CachedDisplaySpeedKmh, f(num(row, "speedKmh")));
        kart.flags[Flag::ChargerEnabled as usize] = 1;
        kart.flags[Flag::ChargerActive as usize] = u8::from(flag(row, "charger"));
        kart.set(RuntimeField::InstantGauge, f(num(row, "initialGauge")));
        kart.flags[Flag::InstantAccelerationActive as usize] = u8::from(flag(row, "initialActive"));
        kart.command(17, f(num(row, "delta")), 0);
        close(
            kart.n(RuntimeField::InstantGauge),
            num(row, "gauge"),
            "gauge",
        );
        assert_eq!(
            kart.flag(Flag::InstantAccelerationActive),
            flag(row, "active"),
            "{row}"
        );
    }
}

#[test]
fn p3563_shared_instant_acceptance_matches_press_edges() {
    let data = fixture("modern");
    for row in data["acceptance"].as_array().unwrap() {
        let mut kart = modern_kart(9.0);
        kart.values[kart_word::INST_ACCEL_GAUGE_LENGTH] = num(row, "length");
        kart.set(RuntimeField::InstantGauge, num(row, "gauge"));
        kart.flags[Flag::ChargerEnabled as usize] = 1;
        if flag(row, "pressed") {
            kart.command(30, 0.0, 4);
        }
        assert_eq!(
            kart.flag(Flag::InstantAccelerationActive),
            flag(row, "active"),
            "{row}"
        );
    }
}

#[test]
fn p3563_charger_activation_and_expiry_match_fixture() {
    let data = fixture("modern");
    for row in data["charger"].as_array().unwrap() {
        let mut kart = modern_kart(9.0);
        kart.set(RuntimeField::ChargerBoosterUses, num(row, "uses"));
        kart.set(RuntimeField::ChargerPendingUses, num(row, "pending"));
        kart.set(RuntimeField::ChargerActivations, num(row, "activations"));
        kart.flags[Flag::ChargerActive as usize] = u8::from(flag(row, "active"));
        kart.flags[Flag::ChargerEnabled as usize] = u8::from(flag(row, "enabled"));
        kart.set(RuntimeField::ChargerExpiryMs, num(row, "expiry"));
        kart.set(RuntimeField::CurrentUpdateMs, num(row, "now"));
        kart.command(50, 0.0, 0);
        let result = &row["result"];
        assert_eq!(
            kart.flag(Flag::ChargerActive),
            flag(result, "active"),
            "{row}"
        );
        close(
            kart.n(RuntimeField::ChargerPendingUses),
            num(result, "pending"),
            "pending",
        );
        close(
            kart.n(RuntimeField::ChargerActivations),
            num(result, "activations"),
            "activations",
        );
        close(
            kart.n(RuntimeField::ChargerExpiryMs),
            num(result, "expiry"),
            "expiry",
        );
    }
    for row in data["expiry"].as_array().unwrap() {
        let mut kart = modern_kart(9.0);
        kart.flags[Flag::ChargerActive as usize] = u8::from(flag(row, "active"));
        kart.flags[Flag::ChargerEnabled as usize] = u8::from(flag(row, "enabled"));
        kart.set(RuntimeField::ChargerExpiryMs, num(row, "expiry"));
        kart.set(RuntimeField::ChargerPendingUses, num(row, "pending"));
        kart.set(RuntimeField::CurrentUpdateMs, num(row, "now"));
        kart.command(44, num(row, "now"), 0);
        let result = &row["result"];
        assert_eq!(
            kart.flag(Flag::ChargerActive),
            flag(result, "active"),
            "{row}"
        );
        close(
            kart.n(RuntimeField::ChargerPendingUses),
            num(result, "pending"),
            "pending",
        );
        close(
            kart.n(RuntimeField::ChargerExpiryMs),
            num(result, "expiry"),
            "expiry",
        );
    }
}

#[test]
fn p3563_instant_wall_begin_and_update_match_fixture() {
    let data = fixture("modern");
    for row in data["wallBegin"].as_array().unwrap() {
        let mut kart = modern_kart(9.0);
        kart.set(RuntimeField::CachedDisplaySpeedKmh, num(row, "speedKmh"));
        kart.set(
            RuntimeField::InstantWallCollisionAnchorMs,
            num(row, "anchor"),
        );
        kart.set(
            RuntimeField::InstantWallCooldownAnchorMs,
            num(row, "cooldownAnchor"),
        );
        kart.command(33, num(row, "now"), 0);
        let result = &row["result"];
        close(
            kart.n(RuntimeField::InstantWallCollisionAnchorMs),
            num(result, "anchor"),
            "anchor",
        );
        close(
            kart.n(RuntimeField::InstantWallCooldownAnchorMs),
            num(result, "cooldownAnchor"),
            "cooldownAnchor",
        );
    }
    for row in data["wallUpdate"].as_array().unwrap() {
        let mut kart = modern_kart(9.0);
        kart.set(
            RuntimeField::InstantWallCollisionAnchorMs,
            num(row, "anchor"),
        );
        kart.set(
            RuntimeField::InstantWallCooldownAnchorMs,
            num(row, "cooldownAnchor"),
        );
        kart.set(
            RuntimeField::InstantWallPreSpeedKmh,
            num(row, "preSpeedKmh"),
        );
        kart.set(RuntimeField::CachedDisplaySpeedKmh, num(row, "speedKmh"));
        kart.set(RuntimeField::InstantGauge, num(row, "initialGauge"));
        kart.flags[Flag::ChargerEnabled as usize] = u8::from(flag(row, "chargerEnabled"));
        kart.flags[Flag::ChargerActive as usize] = u8::from(flag(row, "chargerActive"));
        kart.command(32, num(row, "now"), 0);
        let result = &row["result"];
        close(
            kart.n(RuntimeField::InstantGauge),
            num(result, "gauge"),
            "gauge",
        );
        close(
            kart.n(RuntimeField::InstantWallCollisionAnchorMs),
            num(result, "anchor"),
            "anchor",
        );
        close(
            kart.n(RuntimeField::InstantWallCooldownAnchorMs),
            num(result, "cooldownAnchor"),
            "cooldownAnchor",
        );
        close(
            kart.n(RuntimeField::InstantWallPreSpeedKmh),
            num(result, "preSpeedKmh"),
            "preSpeed",
        );
        close(
            kart.n(RuntimeField::InstantGaugeRecoveryRate),
            num(result, "chargeRate"),
            "chargeRate",
        );
        close(
            kart.n(RuntimeField::InstantGaugeRecoveryRemaining),
            num(result, "chargeRemaining"),
            "chargeRemaining",
        );
    }
}

#[test]
fn p3563_natural_instant_and_recovery_sequence_match_fixture() {
    let data = fixture("modern");
    for row in data["naturalInstant"]["cases"].as_array().unwrap() {
        let before = &row["before"];
        let after = &row["nativeAfter"];
        let mut kart = modern_kart(9.0);
        kart.flags[Flag::ChargerEnabled as usize] = 1;
        kart.flags[Flag::ChargerActive as usize] = u8::from(flag(before, "charger"));
        kart.set(RuntimeField::PhysicsState, num(before, "state"));
        kart.set(RuntimeField::CachedDisplaySpeedKmh, num(before, "speed"));
        kart.set(RuntimeField::InstantGauge, num(before, "gauge"));
        kart.flags[Flag::InstantAccelerationActive as usize] = u8::from(flag(before, "active"));
        kart.set(
            RuntimeField::InstantGaugeRecoveryRate,
            num(before, "recoveryRate"),
        );
        kart.set(
            RuntimeField::InstantGaugeRecoveryRemaining,
            num(before, "recoveryRemaining"),
        );
        kart.set(
            RuntimeField::InstantWallCollisionAnchorMs,
            num(before, "anchor"),
        );
        kart.set(
            RuntimeField::InstantWallCooldownAnchorMs,
            num(before, "cooldown"),
        );
        kart.set(
            RuntimeField::InstantWallPreSpeedKmh,
            num(before, "preSpeed"),
        );
        match row["kind"].as_str().unwrap() {
            "substep" => {
                kart.command(17, f(num(row, "delta")), 0);
            }
            "beginInstantWallCharge" => {
                kart.command(33, num(row, "time"), 0);
            }
            "updateInstantWallCharge" => {
                kart.command(32, num(row, "time"), 0);
            }
            other => panic!("unexpected natural kind {other}"),
        }
        close(
            kart.n(RuntimeField::InstantGauge),
            num(after, "gauge"),
            "gauge",
        );
        assert_eq!(
            kart.flag(Flag::InstantAccelerationActive),
            flag(after, "active"),
            "{row}"
        );
        close(
            kart.n(RuntimeField::InstantGaugeRecoveryRate),
            num(after, "recoveryRate"),
            "recoveryRate",
        );
        close(
            kart.n(RuntimeField::InstantGaugeRecoveryRemaining),
            num(after, "recoveryRemaining"),
            "recoveryRemaining",
        );
        close(
            kart.n(RuntimeField::InstantWallCollisionAnchorMs),
            num(after, "anchor"),
            "anchor",
        );
        close(
            kart.n(RuntimeField::InstantWallCooldownAnchorMs),
            num(after, "cooldown"),
            "cooldown",
        );
        close(
            kart.n(RuntimeField::InstantWallPreSpeedKmh),
            num(after, "preSpeed"),
            "preSpeed",
        );
        close(
            kart.n(RuntimeField::CachedDisplaySpeedKmh),
            num(after, "speed"),
            "speed",
        );
        close(
            kart.n(RuntimeField::PhysicsState),
            num(after, "state"),
            "state",
        );
        assert_eq!(
            kart.flag(Flag::ChargerActive),
            flag(after, "charger"),
            "{row}"
        );
    }
    for row in data["wallRecovery"].as_array().unwrap() {
        let mut kart = modern_kart(9.0);
        kart.flags[Flag::ChargerEnabled as usize] = 1;
        kart.flags[Flag::ChargerActive as usize] = u8::from(flag(row, "charger"));
        kart.set(RuntimeField::PhysicsState, num(row, "state"));
        kart.set(RuntimeField::InstantGauge, num(row, "initialGauge"));
        kart.flags[Flag::InstantAccelerationActive as usize] = u8::from(flag(row, "initialActive"));
        kart.set(RuntimeField::CachedDisplaySpeedKmh, 250.0);
        kart.command(32, 4000.0, 0);
        kart.command(33, 4001.0, 0);
        kart.set(RuntimeField::CachedDisplaySpeedKmh, num(row, "speedKmh"));
        kart.command(32, 4501.0, 0);
        let scheduled = &row["scheduled"];
        close(
            kart.n(RuntimeField::InstantGauge),
            num(scheduled, "gauge"),
            "scheduled gauge",
        );
        close(
            kart.n(RuntimeField::InstantGaugeRecoveryRate),
            num(scheduled, "rate"),
            "scheduled rate",
        );
        close(
            kart.n(RuntimeField::InstantGaugeRecoveryRemaining),
            num(scheduled, "remaining"),
            "scheduled remaining",
        );
        for frame in row["frames"].as_array().unwrap() {
            let steps = frame["advanceSteps"].as_u64().unwrap_or(1);
            for _ in 0..steps {
                kart.command(17, f(num(frame, "delta")), 0);
            }
            close(
                kart.n(RuntimeField::InstantGauge),
                num(frame, "gauge"),
                "frame gauge",
            );
            close(
                kart.n(RuntimeField::InstantGaugeRecoveryRemaining),
                num(frame, "remaining"),
                "frame remaining",
            );
            assert_eq!(
                kart.flag(Flag::InstantAccelerationActive),
                flag(frame, "active"),
                "{row} {frame}"
            );
            if frame.get("active").is_none() {
                continue;
            }
        }
    }
}

#[test]
fn v1_capability_flag_isolates_charger_activation_from_xun() {
    // V1 grade 8 shares the instant/collision consumers, but its own factory
    // keeps chargerEnabled false. Even with a seeded Adaptive-like capacity and use
    // count, an unenabled V1 kart cannot activate the charger.
    let mut v1 = modern_kart(8.0);
    v1.values[kart_word::CHARGER_SYSTEM_BOOSTER_USE_COUNT] = 4.0;
    v1.values[kart_word::CHARGER_SYSTEM_USE_TIME] = 3000.0;
    v1.flags[Flag::ChargerEnabled as usize] = 0;
    v1.set(RuntimeField::CurrentUpdateMs, 1000.0);
    v1.set(RuntimeField::ChargerBoosterUses, 4.0);
    v1.set(RuntimeField::ChargerPendingUses, 4.0);
    v1.command(50, 0.0, 0);
    assert!(!v1.flag(Flag::ChargerActive));
    let mut xun = modern_kart(9.0);
    xun.set(RuntimeField::CurrentUpdateMs, 1000.0);
    xun.set(RuntimeField::ChargerBoosterUses, 4.0);
    xun.set(RuntimeField::ChargerPendingUses, 4.0);
    xun.command(50, 0.0, 0);
    assert!(xun.flag(Flag::ChargerActive));
}

#[test]
fn p2626_draft_tick_gate_matches_fixture_and_is_isolated_from_p3563_rate_gate() {
    let data = fixture("standard");
    for grade in [6.0, 7.0] {
        for row in data["speedGauge"]["cases"].as_array().unwrap() {
            let input = &row["input"];
            let after = &row["after"];
            let mut kart = fresh_kart();
            kart.values[kart_word::SPEED_GAUGE_USES_DRAFT_TICK] = 1.0;
            kart.values[kart_word::DRAFT_TICK] = num(input, "draftTick");
            kart.values[kart_word::CHARGE_BOOST_BY_SPEED] = num(input, "rate");
            kart.values[kart_word::DRIFT_MAX_GAUGE] = num(input, "maxGauge");
            kart.values[kart_word::AUTO_CHARGE_LOW_SPEED] = num(input, "threshold");
            kart.values[kart_word::DRIFT_GAUGE_RESET] = 1.0;
            kart.set(RuntimeField::CommittedGauge, f(num(input, "gauge")));
            kart.set(RuntimeField::DriftGaugeElapsed, f(num(input, "elapsed")));
            kart.set(RuntimeField::PhysicsState, num(input, "state"));
            kart.set(RuntimeField::CachedDisplaySpeedKmh, f(num(input, "speed")));
            kart.flags[Flag::ContactWorking as usize] = u8::from(flag(input, "grounded"));
            kart.flags[Flag::DriftGaugeWindow as usize] = u8::from(flag(input, "window"));
            kart.flags[Flag::TachometerIncGauge as usize] = 1;
            let doubled = flag(input, "doubled");
            kart.command(41, 0.0, u32::from(doubled));
            kart.command(16, f(num(input, "delta")), u32::from(doubled));
            close(
                kart.n(RuntimeField::CommittedGauge),
                num(after, "gauge"),
                "gauge",
            );
            close(
                kart.n(RuntimeField::DriftGaugeElapsed),
                num(after, "elapsed"),
                "elapsed",
            );
            assert_eq!(
                kart.flag(Flag::TachometerIncGauge),
                flag(after, "marker"),
                "grade {grade} {row}"
            );
        }
    }
    for grade in [4.0, 5.0, 8.0, 9.0] {
        let mut kart = fresh_kart();
        kart.values[kart_word::SPEED_GAUGE_USES_DRAFT_TICK] = 0.0;
        kart.values[kart_word::DRAFT_TICK] = 0.0;
        kart.values[kart_word::CHARGE_BOOST_BY_SPEED] = 350.0;
        kart.values[kart_word::AUTO_CHARGE_LOW_SPEED] = 100.0;
        kart.values[kart_word::DRIFT_MAX_GAUGE] = 3000.0;
        kart.flags[Flag::ContactWorking as usize] = 1;
        kart.set(RuntimeField::CachedDisplaySpeedKmh, 200.0);
        kart.command(41, 0.0, 0);
        assert!(
            kart.flag(Flag::TachometerIncGauge),
            "grade {grade} rate gate"
        );
        kart.values[kart_word::CHARGE_BOOST_BY_SPEED] = 0.0;
        kart.command(41, 0.0, 0);
        assert!(
            !kart.flag(Flag::TachometerIncGauge),
            "grade {grade} zero rate"
        );
    }
    let mut standard = fresh_kart();
    standard.values[kart_word::SPEED_GAUGE_USES_DRAFT_TICK] = 1.0;
    standard.values[kart_word::DRAFT_TICK] = 0.0;
    standard.values[kart_word::CHARGE_BOOST_BY_SPEED] = 350.0;
    standard.values[kart_word::AUTO_CHARGE_LOW_SPEED] = 100.0;
    standard.values[kart_word::DRIFT_MAX_GAUGE] = 3000.0;
    standard.flags[Flag::ContactWorking as usize] = 1;
    standard.set(RuntimeField::CachedDisplaySpeedKmh, 200.0);
    standard.command(41, 0.0, 0);
    assert!(
        !standard.flag(Flag::TachometerIncGauge),
        "Standard draftTick=0 must close the auto-gauge gate even with a non-zero rate"
    );
}

#[test]
fn p872_motorcycle_tire_recovery_and_700ms_lean_gating_match_production_owner() {
    let mut kart = fresh_kart();
    kart.values[kart_word::MOTORCYCLE_TYPE] = 1.0;
    kart.values[kart_word::RAW_STEERING] = 1.0;
    kart.values[kart_word::STEERING_INVERTED] = 0.0;
    kart.values[kart_word::MAX_STEER_DEG] = 30.0;
    kart.values[kart_word::STEER_CONSTRAINT] = 100.0;
    kart.values[kart_word::FRONT_GRIP_FACTOR] = 1.0;
    kart.values[kart_word::REAR_GRIP_FACTOR] = 1.0;
    kart.values[kart_word::DRIFT_SLIP_FACTOR] = 1.0;
    kart.values[kart_word::STEER_LEAN_FACTOR] = 1.0;
    kart.set(RuntimeField::MassGravityForce, 980.0);
    kart.set(RuntimeField::LocalForwardSpeed, 30.0);
    kart.set(RuntimeField::LocalRightSpeed, 0.0);
    kart.set(RuntimeField::BodySpeed, 30.0);
    kart.set(RuntimeField::TireTransient, f(0.3));
    kart.set(RuntimeField::CurrentUpdateMs, 10699.0);
    kart.set(RuntimeField::MotorcycleDriftTimestampMs, 10000.0);
    let step = |kart: &mut Kart| {
        put(&mut kart.values, TORQUE, [0.0; 3]);
        kart.steering(f(0.002));
        v(&kart.values, TORQUE)
    };
    let torque = step(&mut kart);
    close(torque[2], 0.0, "lean suppressed within 700ms");
    close(
        kart.n(RuntimeField::TireTransient),
        0.298,
        "normal recovery",
    );
    kart.set(RuntimeField::CurrentUpdateMs, 10701.0);
    let torque = step(&mut kart);
    assert_ne!(torque[2], 0.0, "native lean resumes strictly after 700ms");
    kart.set(RuntimeField::LocalForwardSpeed, 0.0);
    kart.set(RuntimeField::LocalRightSpeed, 0.0);
    kart.set(RuntimeField::TireTransient, f(0.3));
    step(&mut kart);
    close(
        kart.n(RuntimeField::TireTransient),
        0.296,
        "low-speed recovery",
    );
    close(
        kart.values[kart_word::MOTORCYCLE_PRESENTATION],
        -0.888,
        "native rider presentation",
    );
}

#[test]
fn p3563_v1_production_gauge_fixture_matches_shared_consumer_without_charger() {
    let data = fixture("modern");
    for row in data["v1"]["gauge"].as_array().unwrap() {
        let mut kart = modern_kart(8.0);
        assert!(
            !kart.flag(Flag::ChargerEnabled),
            "V1 factory never enables the charger"
        );
        kart.set(RuntimeField::PhysicsState, 0.0);
        kart.set(RuntimeField::CachedDisplaySpeedKmh, num(row, "speed"));
        kart.set(RuntimeField::InstantGauge, num(row, "gauge"));
        kart.flags[Flag::InstantAccelerationActive as usize] = u8::from(flag(row, "initialActive"));
        kart.command(30, 0.0, 4);
        assert_eq!(
            kart.flag(Flag::InstantAccelerationActive),
            flag(row, "accepted"),
            "{row}"
        );
        kart.command(17, f(num(row, "delta")), 0);
        let after = &row["after"];
        close(
            kart.n(RuntimeField::InstantGauge),
            num(after, "gauge"),
            "V1 gauge",
        );
        assert_eq!(
            kart.flag(Flag::InstantAccelerationActive),
            flag(after, "active"),
            "{row}"
        );
    }
}

fn standard_kart() -> Kart {
    let data = fixture("standard");
    let params = &data["parameters"];
    let mut kart = fresh_kart();
    kart.values[kart_word::DUAL_BOOSTER_ENABLED] = 1.0;
    kart.values[kart_word::DUAL_BOOSTER_TICK_MIN] = num(params, "dualBoosterTickMin");
    kart.values[kart_word::DUAL_BOOSTER_TICK_MAX] = num(params, "dualBoosterTickMax");
    kart.values[kart_word::DUAL_MUL_ACCEL_FACTOR] = num(params, "dualMulAccelFactor");
    kart.values[kart_word::DUAL_TRANS_LOW_SPEED] = num(params, "dualTransLowSpeed");
    kart.values[kart_word::DUAL_BOOSTER_SPEED_RECOVERY_REARM] = 1.0;
    kart.values[kart_word::SPEED_SLOT_COUNT] = 2.0;
    kart
}

#[test]
fn p2626_dual_classifier_and_speed_recovery_match_fixture() {
    let data = fixture("standard");
    for row in data["cases"].as_array().unwrap() {
        let mut kart = standard_kart();
        let state = num(row, "state");
        let duration = num(row, "duration");
        let option_auto = flag(row, "optionAuto");
        kart.values[kart_word::DUAL_BOOST_AUTO] = f64::from(option_auto);
        kart.values[kart_word::DUAL_BOOST_AUTO_ARM] = f64::from(option_auto);
        if state == 4.0 {
            kart.values[kart_word::TEAM_BOOSTER_TIME] = duration;
        } else {
            kart.values[kart_word::NORMAL_BOOSTER_TIME] = duration;
        }
        kart.set(RuntimeField::PhysicsState, state);
        kart.set(
            RuntimeField::StateRemainingMs,
            f(duration - num(row, "elapsed")),
        );
        kart.set(RuntimeField::CachedDisplaySpeedKmh, num(row, "speedKmh"));
        kart.set(RuntimeField::DualBoosterState, num(row, "initialDualState"));
        kart.command(45, 0.0, 0);
        assert_eq!(
            kart.n(RuntimeField::DualBoosterState),
            num(row, "classification"),
            "{row}"
        );
        kart.command(47, 0.0, 0);
        let stage_ready = kart.n(RuntimeField::DualBoosterState) == 6.0
            || kart.n(RuntimeField::PhysicsState) == 10.0;
        assert_eq!(stage_ready, flag(row, "stageReady"), "{row}");
        assert_eq!(
            kart.n(RuntimeField::PhysicsState) == 10.0,
            flag(row, "startReady"),
            "{row}"
        );
        if flag(row, "startReady") {
            assert_eq!(kart.flag(Flag::DualBoosterTeam), state == 4.0, "{row}");
        }
    }
    for sequence in data["speedRecovery"].as_array().unwrap() {
        for recovery in sequence["recovery"].as_array().unwrap() {
            let previous_state = num(sequence, "previousState");
            let duration = num(sequence, "duration");
            let mut kart = standard_kart();
            kart.values[kart_word::DUAL_BOOST_AUTO] = 1.0;
            kart.values[kart_word::DUAL_BOOST_AUTO_ARM] = 1.0;
            if previous_state == 4.0 {
                kart.values[kart_word::TEAM_BOOSTER_TIME] = duration;
            } else {
                kart.values[kart_word::NORMAL_BOOSTER_TIME] = duration;
            }
            kart.set(RuntimeField::PhysicsState, 10.0);
            kart.set(
                RuntimeField::StateRemainingMs,
                f(duration - num(sequence, "maximum")),
            );
            kart.set(RuntimeField::DualBoosterState, 5.0);
            kart.set(RuntimeField::DualBoosterMode, 3.0);
            kart.flags[Flag::DualBoosterTeam as usize] = u8::from(previous_state == 4.0);
            kart.set(
                RuntimeField::CachedDisplaySpeedKmh,
                num(sequence, "cancelSpeedKmh"),
            );
            kart.command(47, 0.0, 0);
            let cancelled = &sequence["cancelled"];
            close(
                kart.n(RuntimeField::PhysicsState),
                num(cancelled, "state"),
                "cancelled state",
            );
            close(
                kart.n(RuntimeField::StateRemainingMs),
                num(cancelled, "remainingMs"),
                "cancelled remaining",
            );
            kart.set(
                RuntimeField::CachedDisplaySpeedKmh,
                num(recovery, "speedKmh"),
            );
            kart.set(
                RuntimeField::StateRemainingMs,
                f(duration - num(recovery, "elapsed")),
            );
            kart.command(45, 0.0, 0);
            assert_eq!(
                kart.n(RuntimeField::DualBoosterState),
                num(recovery, "classification"),
                "{sequence} {recovery}"
            );
            kart.command(47, 0.0, 0);
            assert_eq!(
                kart.n(RuntimeField::PhysicsState) == 10.0,
                flag(recovery, "stageReady"),
                "{recovery}"
            );
        }
    }
}

#[test]
fn p3563_automatic_dual_boost_matches_original_stage_states() {
    let data = fixture("modern");
    for row in data["dual"].as_array().unwrap() {
        let mut kart = modern_kart(9.);
        kart.values[kart_word::DUAL_BOOSTER_ENABLED] = 1.;
        let automatic = flag(row, "bodyAuto") || flag(row, "optionAuto");
        kart.values[kart_word::DUAL_BOOST_AUTO] = f64::from(automatic);
        kart.values[kart_word::DUAL_BOOST_AUTO_ARM] = f64::from(automatic);
        let state = num(row, "state");
        let duration = num(row, "duration");
        let duration_word = if state == 4. {
            kart_word::TEAM_BOOSTER_TIME
        } else {
            kart_word::NORMAL_BOOSTER_TIME
        };
        kart.values[duration_word] = duration;
        kart.set(RuntimeField::PhysicsState, state);
        kart.set(
            RuntimeField::StateRemainingMs,
            duration - num(row, "elapsed"),
        );
        kart.set(RuntimeField::CachedDisplaySpeedKmh, num(row, "speedKmh"));
        kart.set(RuntimeField::DualBoosterState, num(row, "initialDualState"));
        kart.command(45, 0., 0);
        assert_eq!(
            kart.n(RuntimeField::DualBoosterState),
            num(row, "classification"),
            "{row}"
        );
        kart.command(47, 0., 0);
        let started = kart.n(RuntimeField::PhysicsState) == 10.;
        assert_eq!(started, flag(row, "startReady"), "{row}");
        assert_eq!(
            started || kart.n(RuntimeField::DualBoosterState) == 6.,
            flag(row, "stageReady"),
            "{row}"
        );
    }
}

#[test]
fn wall_contact_retains_the_original_fraction_and_drift_window() {
    let mut kart = fresh_kart();
    kart.values[kart_word::DRIFT_GAUGE_RESET] = 1.;
    kart.values[kart_word::DRIFT_GAGUE_PRESERVE_PERCENT] = 0.5;
    kart.values[kart_word::NORMAL] = 1.;
    kart.values[kart_word::VELOCITY] = -2.;
    kart.set(RuntimeField::PendingGauge, 1200.);
    kart.set(RuntimeField::DriftGaugeElapsed, 15.);
    kart.flags[Flag::DriftGaugeWindow as usize] = 1;
    kart.flags[Flag::DriftTailLatch as usize] = 1;
    assert_eq!(kart.collision(), 2);
    assert_eq!(kart.n(RuntimeField::PendingGauge), 600.);
    assert_eq!(kart.n(RuntimeField::DriftGaugeElapsed), 15.);
    assert!(kart.flag(Flag::DriftGaugeWindow));
    assert!(kart.flag(Flag::DriftTailLatch));
}

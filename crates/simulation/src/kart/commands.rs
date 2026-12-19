use super::*;

impl Kart {
    pub(crate) fn command(&mut self, operation: u32, delta: f64, parameter: u32) -> u32 {
        let k = self;
        if (87..=89).contains(&operation) && !(delta > 0.0 && delta <= f(0.0020000000949949026)) {
            return u32::MAX;
        }
        if [26, 27, 48, 49, 51, 79, 80, 81, 90].contains(&operation)
            && ![1.0, 2.0, 3.0].contains(&k.values[kart_word::SPEED_SLOT_COUNT])
        {
            return u32::MAX;
        }
        match operation {
            0 => k.rebuild(),
            1 => {
                if !(delta > 0.0 && delta <= f(0.0020000000949949026)) {
                    return u32::MAX;
                }
                k.suspension(delta);
            }
            2 => k.air(),
            3 => k.drag(parameter != 0),
            4 => {
                if !(delta > 0.0 && delta <= f(0.0020000000949949026)) {
                    return u32::MAX;
                }
                k.velocity(delta);
            }
            5 => return k.collision(),
            6 => {
                let normal = v(&k.values, NORMAL);
                k.angular_high(normal);
            }
            7 => {
                let normal = v(&k.values, NORMAL);
                k.angular_wall(normal);
            }
            8 => k.longitudinal(delta),
            9 => {
                let speed = f(length(v(&k.values, VELOCITY)) * f(3.5999999046325684));
                k.set(RuntimeField::CachedDisplaySpeedKmh, speed);
            }
            10 => k.orientation(delta, parameter),
            11 => k.full3d(delta),
            12 => return k.steering(delta),
            13 => k.state_timer(delta),
            14 => k.drift_timers(delta),
            15 => k.drift_gauge(delta, parameter != 0),
            16 => k.speed_gauge(delta, parameter != 0),
            17 => k.instant_gauge(delta),
            // delta != 0 retires pending energy without committing it (closed window).
            18 => k.retire_gauge(delta == 0.0),
            19 => k.preserve_gauge(parameter != 0),
            20 => k.clock(delta as u32),
            21 => return k.obstacle(),
            22 => {
                k.state_timer((delta * 1000.0).round());
                k.drift_timers(delta);
            }
            23 => {
                k.instant_gauge(delta);
                k.drift_gauge(delta, parameter != 0);
                k.speed_gauge(delta, parameter != 0);
            }
            24 => k.wheels(parameter != 0),
            26 => return k.consume_item(delta),
            27 => return k.normal_booster_with_charger(parameter != 0),
            91 => return k.item_boost(parameter != 0, delta),
            28 => k.start_booster(),
            30 => return k.driving_command(parameter, delta),
            31 => k.stop_drift(),
            32 => k.instant_wall(uint(delta)),
            33 => k.begin_instant_wall(uint(delta)),
            34 => k.begin_wall(),
            35 => k.settle_wall(uint(delta)),
            36 => k.refill(delta, parameter),
            37 => k.event_gravity(uint(delta)),
            38 => k.count_crash(),
            39 => {
                k.reset_timer(
                    RuntimeField::AutomaticResetLowCollisionTime,
                    parameter & 1 == 0 || parameter & 2 == 0,
                    delta,
                    1.0,
                );
                k.reset_timer(
                    RuntimeField::AutomaticResetHighCollisionTime,
                    parameter & 1 == 0 || parameter & 2 != 0,
                    delta,
                    1.0,
                );
            }
            40 => k.reset_timer(
                RuntimeField::AutomaticResetObstacleTime,
                parameter == 0,
                delta,
                f(0.4),
            ),
            41 => k.tachometer_inc(parameter != 0),
            42 => {
                let now = uint(delta);
                k.event_gravity(now);
                k.instant_wall(now);
            }
            43 => {
                k.begin_wall();
                k.begin_instant_wall(uint(delta));
            }
            44 => k.charger_expiry(delta),
            45 => return if k.refresh_dual() { 1 } else { 0 },
            46 => k.arm_dual(),
            47 => k.update_dual(),
            48 => return k.team_gauge(delta),
            49 => k.team_slot_window(delta),
            50 => k.activate_charger(),
            51 => return if k.mode_inventory() { 1 } else { 0 },
            52 => k.enter_rail(),
            53 => return if k.rail_frame(delta) { 1 } else { 0 },
            54 => k.request_mode(delta != 0.0, parameter as f64),
            55 => {
                let next = f(k.n(RuntimeField::RailReturnTimer) - delta);
                k.set(RuntimeField::RailReturnTimer, next);
                return if next < 0.0 { 1 } else { 0 };
            }
            56 => {
                return if k.capture_rail_timer(delta, parameter != 0) {
                    1
                } else {
                    0
                }
            }
            57 => k.rail_accepted(),
            58 => k.rail_force(delta),
            59 => k.special_probe(),
            60 => k.special_miss(parameter != 0),
            61 => return k.special_begin(parameter != 0, delta),
            62 => k.special_finish(parameter != 0),
            63 => k.road_consumers(delta, parameter),
            64 => {
                let axis = v(&k.values, kart_word::CONTACT_MOTION);
                k.boost_surface(delta, axis);
            }
            65 => k.road_action(parameter as f64, delta),
            66 => k.booster_charge(),
            67 => {
                k.set(RuntimeField::LiveForwardAccel, 6000.0);
                k.set(RuntimeField::LiveDragFactor, 0.5);
            }
            68 => k.slip_alignment(parameter != 0),
            69 => return k.recovery_queries(),
            70 => k.recovery_finish(parameter),
            71 => k.hardware_force(),
            72 => return k.ground_forces(delta),
            73 => {
                k.air();
                k.flags[Flag::ActiveDrift as usize] = 0;
                k.flags[Flag::OneSubstepDrift as usize] = 0;
                k.flags[Flag::TriggerPhase as usize] = 0;
                k.set(RuntimeField::SteeringEnvelope, 0.0);
            }
            74 => k.end_substep(delta, parameter != 0),
            75 => {
                let strength = k.values[kart_word::NORMAL];
                let remaining = k.values[kart_word::NORMAL_Y];
                let axis = v(&k.values, FORWARD);
                k.boost_surface(strength, axis);
                k.values[kart_word::RHYTHM_BOOST_MS] = max(0.0, remaining - delta * 1000.0);
            }
            76 => {
                if k.n(RuntimeField::ObstacleSuppressionRemainingMs) <= 0.0 {
                    return 0;
                }
                let remaining = max(
                    0.0,
                    k.n(RuntimeField::ObstacleSuppressionRemainingMs) - max(0.0, delta.trunc()),
                );
                k.set(RuntimeField::ObstacleSuppressionRemainingMs, remaining);
                if k.n(RuntimeField::ObstacleSuppressionRemainingMs) == 0.0 {
                    if !k.flag(Flag::RaceMotionLocked) {
                        k.flags[Flag::PressProtected1C0 as usize] = 0;
                    }
                    k.set(RuntimeField::PressState, 0.0);
                    k.flags[Flag::ObstacleSuppressionLatch as usize] = 0;
                    if k.values[kart_word::RHYTHM_BOOST_TRIGGER] != 0.0 {
                        k.flags[Flag::VisualScaleRestorePending as usize] = 1;
                    }
                    return 1;
                }
            }
            77 => k.apply_pair_impulse(delta, parameter != 0),
            78 => {
                for axis in 0..3 {
                    k.values[VELOCITY + axis] = f(f(k.values[VELOCITY + axis]) / 4.0);
                    k.values[ANGULAR + axis] = f(f(k.values[ANGULAR + axis]) / 5.0);
                }
                k.set(RuntimeField::GravityDivisor, f(delta));
            }
            79 => return if k.reorder() { 1 } else { 0 },
            80 => return if k.can_reorder() { 1 } else { 0 },
            81 => return if k.grant_booster() { 1 } else { 0 },
            82 => k.add_gauge(delta),
            83 => k.publish_gauge(),
            84 => k.values[kart_word::PROJECTED_GAUGE] = k.gauge_ratio(),
            85 => k.collision_box(delta, parameter),
            86 => {
                let a = &k.values;
                let queries = crate::wheel_queries(
                    v(a, kart_word::POSITION),
                    v(a, RIGHT),
                    v(a, FORWARD),
                    v(a, UP),
                    a[kart_word::HALF_WIDTH],
                    a[kart_word::HALF_LENGTH],
                    delta,
                );
                for (i, (origin, direction)) in queries.into_iter().enumerate() {
                    k.special_queries[i * 6..i * 6 + 3].copy_from_slice(&origin);
                    k.special_queries[i * 6 + 3..i * 6 + 6].copy_from_slice(&direction);
                }
            }
            87 => {
                let full = parameter & 1 != 0;
                let grounded =
                    k.values[GROUNDED] != 0.0 || k.flag(Flag::MrContact) || k.flag(Flag::HwContact);
                let mut events = 0;
                if grounded {
                    if !full {
                        events = k.ground_forces(delta);
                    }
                    k.road_consumers(delta, parameter >> 2);
                    if parameter & 2 != 0 {
                        k.booster_charge();
                    }
                } else if !full {
                    k.air();
                    k.flags[Flag::ActiveDrift as usize] = 0;
                    k.flags[Flag::OneSubstepDrift as usize] = 0;
                    k.flags[Flag::TriggerPhase as usize] = 0;
                    k.set(RuntimeField::SteeringEnvelope, 0.0);
                }
                k.tachometer_inc(full);
                return events;
            }
            88 => {
                k.velocity(delta);
                k.instant_gauge(delta);
                k.drift_gauge(delta, parameter != 0);
                k.speed_gauge(delta, parameter != 0);
                let now = uint(k.n(RuntimeField::CurrentUpdateMs));
                k.refill(delta, now);
            }
            89 => {
                let full = parameter & 1 != 0;
                if full {
                    k.full3d(delta);
                } else {
                    k.slip_alignment(parameter & 2 != 0);
                    k.orientation(delta, (parameter >> 2) & 3);
                    if k.flag(Flag::CollisionMotionHit) || parameter & 16 != 0 {
                        k.begin_wall();
                        let now = uint(k.n(RuntimeField::CurrentUpdateMs));
                        k.begin_instant_wall(now);
                    }
                }
                k.end_substep(delta, full);
            }
            90 => {
                return k.finish_frame(delta);
            }
            _ => return u32::MAX,
        }
        0
    }
}

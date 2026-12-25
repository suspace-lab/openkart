use super::*;

impl Kart {
    pub(super) fn wheels(&mut self, flatten: bool) {
        let previous = self.values[kart_word::PREVIOUS_CONTACT] != 0.0;
        self.flags[Flag::ContactWorking as usize] = 0;
        self.values[GROUNDED] = 0.0;
        let a = &mut self.values;
        put(a, AVERAGE, [0.0; 3]);
        let up = v(a, UP);
        let base = f(dot(v(a, kart_word::POSITION), up) - 0.5);
        let mut hits = 0;
        for wheel in 0..4 {
            let Some(query) = wheel_query(a, wheel) else {
                a[HIT + wheel] = 0.0;
                a[COMPRESSION + wheel] = 0.0;
                a[CHANGE + wheel] = 0.0;
                put(a, NORMALS + wheel * 3, [0.0; 3]);
                continue;
            };
            a[HIT + wheel] = 1.0;
            a[GROUNDED] = 1.0;
            hits += 1;
            let normal = query.normal;
            put(a, NORMALS + wheel * 3, normal);
            plus(a, AVERAGE, normal);
            let raw = f(dot(query.point, up) - base);
            let adjusted = if flatten { f(raw + f(0.001)) } else { raw };
            let compression = min(1.0, max(0.0, adjusted));
            a[CHANGE + wheel] = f(compression - a[COMPRESSION + wheel]);
            a[COMPRESSION + wheel] = compression;
            if wheel == 0 {
                let motion = query.motion;
                plus(a, SURFACE, motion);
            }
        }
        if hits > 0 {
            for axis in 0..3 {
                a[AVERAGE + axis] = f(a[AVERAGE + axis] / f(hits as f64));
            }
        }
        self.flags[Flag::ContactWorking as usize] = if hits > 0 { 1 } else { 0 };
        self.flags[Flag::ContactRisingEdge as usize] = if hits > 0 && !previous { 1 } else { 0 };
        if self.flags[Flag::ContactRisingEdge as usize] != 0 {
            self.flags[Flag::LandingMotionTrigger as usize] = 1;
            self.flags[Flag::ShockWaveRequest as usize] = 1;
        }
        if hits > 2 {
            self.flags[Flag::FreeOrientationLatch as usize] = 0;
        }
    }
    pub(super) fn enter_rail(&mut self) {
        if self.n(RuntimeField::MotionMode) == 2.0 || self.n(RuntimeField::MotionMode) == 3.0 {
            return;
        }
        self.set(RuntimeField::MotionMode, 1.0);
        self.set(RuntimeField::RailCaptureDelay, f(0.009999999776482582));
        let mut timeout = f(1.6180000305175781);
        let speed = f(self.n(RuntimeField::BodySpeed) * f(3.5999999046325684));
        if speed < 100.0 {
            let deficit = f(100.0 - speed);
            timeout = f(timeout + f(f(deficit * deficit) / 1000.0));
        }
        self.set(RuntimeField::RailCaptureTimeout, timeout);
        for i in 0..9 {
            self.values[kart_word::RAIL_RELATIVE_ORIENTATION + i] =
                if i % 4 == 0 { 1.0 } else { 0.0 };
        }
        for slot in [
            RuntimeField::RailScalar0,
            RuntimeField::RailScalar1,
            RuntimeField::RailScalar2,
            RuntimeField::RailBadGeometryTimer,
        ] {
            self.set(slot, 0.0);
        }
    }
    pub(super) fn request_mode(&mut self, impulse: bool, mode: f64) {
        let previous = self.n(RuntimeField::MotionMode);
        if impulse && (previous == 2.0 || previous == 3.0) {
            let force = scale(v(&self.values, UP), 600000.0);
            put(&mut self.values, STAGED_FORCE, force);
        }
        if previous != 0.0 {
            self.set(
                RuntimeField::RailReturnTimer,
                f(if mode == 5.0 {
                    1.0
                } else {
                    0.10000000149011612
                }),
            );
            self.set(RuntimeField::MotionMode, mode);
        }
    }
    pub(super) fn rail_frame(&mut self, dt: f64) -> bool {
        let a = &self.values;
        let offset = sub(v(a, kart_word::RAIL_POINT), v(a, kart_word::POSITION));
        let direction = v(a, kart_word::CONTACT_MOTION);
        let source_up = v(a, kart_word::CONTACT_AUX);
        if length(offset) < f(0.30000001192092896) || dot(offset, direction) < 0.0 {
            self.set(
                RuntimeField::RailBadGeometryTimer,
                f(self.n(RuntimeField::RailBadGeometryTimer) + dt),
            );
            if self.n(RuntimeField::RailBadGeometryTimer) > 0.5 {
                self.flags[Flag::RailResetRequest as usize] = 1;
            }
            return false;
        }
        self.set(RuntimeField::RailBadGeometryTimer, 0.0);
        let right = cross(scale(direction, -1.0), source_up);
        let up = cross(right, scale(direction, -1.0));
        let frame = [
            [right[0], f(-direction[0]), up[0]],
            [f(-right[2]), direction[2], f(-up[2])],
            [right[1], f(-direction[1]), up[1]],
        ];
        for i in 0..3 {
            put(&mut self.values, kart_word::RAIL_FRAME + i * 3, frame[i]);
        }
        true
    }
    pub(super) fn capture_rail_timer(&mut self, dt: f64, has_rail: bool) -> bool {
        if !has_rail {
            self.set(
                RuntimeField::RailCaptureTimeout,
                f(self.n(RuntimeField::RailCaptureTimeout) - dt),
            );
            if self.n(RuntimeField::RailCaptureTimeout) < 0.0 {
                self.request_mode(false, 5.0);
            }
            return false;
        }
        self.set(
            RuntimeField::RailCaptureDelay,
            f(self.n(RuntimeField::RailCaptureDelay) - dt),
        );
        self.n(RuntimeField::RailCaptureDelay) < 0.0
    }
    pub(super) fn rail_accepted(&mut self) {
        self.set(
            RuntimeField::RailEntryTimerA,
            f(f(self.values[kart_word::DRIFT_TRIG_TIME] * self.n(RuntimeField::BodySpeed)) / 20.0),
        );
        self.set(
            RuntimeField::RailEntryTimerB,
            f(self.values[kart_word::DRIFT_TRIG_TIME] * 0.5),
        );
        self.set(RuntimeField::MotionMode, 2.0);
    }
    pub(super) fn rail_force(&mut self, dt: f64) {
        let a = &self.values;
        let target = add(
            v(a, kart_word::RAIL_POINT),
            scale(v(a, UP), self.n(RuntimeField::RailScalar0)),
        );
        let offset = sub(target, v(a, kart_word::POSITION));
        let offset_length = length(offset);
        let direction = if dot(offset, offset) > 0.0 {
            if offset_length > 0.0 {
                [
                    f(offset[0] / offset_length),
                    f(offset[1] / offset_length),
                    f(offset[2] / offset_length),
                ]
            } else {
                [1.0; 3]
            }
        } else {
            v(a, FORWARD)
        };
        let speed = length(v(a, VELOCITY));
        let bounded = if speed < a[kart_word::RAIL_MIN_SPEED] {
            a[kart_word::RAIL_MIN_SPEED]
        } else if speed > a[kart_word::RAIL_MAX_SPEED] {
            a[kart_word::RAIL_MAX_SPEED]
        } else {
            speed
        };
        put(&mut self.values, VELOCITY, scale(direction, bounded));
        if self.n(RuntimeField::MotionMode) == 3.0
            && !self.flag(Flag::RaceMotionLocked)
            && !self.flag(Flag::PressProtected1C0)
        {
            let a = &self.values;
            if a[kart_word::THROTTLE] > 0.0 {
                let driven = a[kart_word::TRANSFORM_FORCE_DRIVEN] != 0.0
                    || a[kart_word::TRANSFORM_FORCE_FOLLOWS_ANIMATION] != 0.0;
                let multiplier = if driven {
                    if a[kart_word::USE_TRANSFORM_BOOSTER] != 0.0
                        && self.n(RuntimeField::AnimationSlot) == 2.0
                    {
                        Some(f(a[kart_word::TRANS_ACCEL_FACTOR]))
                    } else if [1.0, 2.0, 3.0, 4.0].contains(&self.n(RuntimeField::PhysicsState)) {
                        Some(f(a[kart_word::BOOST_ACCEL_FACTOR]))
                    } else {
                        None
                    }
                } else if (1.0..=11.0).contains(&self.n(RuntimeField::PhysicsState)) {
                    Some(f(
                        if a[kart_word::USE_TRANSFORM_BOOSTER] != 0.0
                            && [2.0, 4.0, 5.0, 6.0].contains(&self.n(RuntimeField::AnimationSlot))
                        {
                            a[kart_word::TRANS_ACCEL_FACTOR]
                        } else {
                            a[kart_word::BOOST_ACCEL_FACTOR]
                        },
                    ))
                } else {
                    None
                };
                let mut drive = scale(
                    scale(
                        scale(direction, a[kart_word::THROTTLE]),
                        a[kart_word::RAIL_DRIVE_SCALE],
                    ),
                    self.n(RuntimeField::LiveForwardAccel),
                );
                if let Some(multiplier) = multiplier {
                    drive = scale(drive, self.policy_multiplier(multiplier));
                }
                plus(&mut self.values, FORCE, drive);
            } else if a[kart_word::REVERSE] != 0.0 {
                let brake = scale(
                    scale(direction, a[kart_word::RAIL_DRIVE_SCALE]),
                    a[kart_word::GRIP_BRAKE],
                );
                minus(&mut self.values, FORCE, brake);
            }
        }
        if f(self.n(RuntimeField::RailScalar0) + self.n(RuntimeField::RailScalar1)) < 0.0 {
            self.set(RuntimeField::RailScalar0, 0.0);
            self.set(RuntimeField::RailScalar1, 0.0);
        } else if self.n(RuntimeField::RailScalar2) < 0.0 {
            let change = f(
                f(self.n(RuntimeField::RailScalar0) * self.n(RuntimeField::RailScalar0))
                    * f(-0.000009999999747378752),
            );
            self.set(
                RuntimeField::RailScalar1,
                f(self.n(RuntimeField::RailScalar1) + change),
            );
            self.set(
                RuntimeField::RailScalar0,
                f(self.n(RuntimeField::RailScalar0) + self.n(RuntimeField::RailScalar1)),
            );
        } else {
            self.set(
                RuntimeField::RailScalar2,
                f(self.n(RuntimeField::RailScalar2) - dt),
            );
        }
        let angle = f(f(f(3.141592025756836) * f(self.values[kart_word::MAX_STEER_DEG])) / 180.0);
        if self.n(RuntimeField::MotionMode) == 2.0 {
            if !self.flag(Flag::DriftGaugeWindow) {
                self.flags[Flag::DriftGaugeWindow as usize] = 1;
                self.set(RuntimeField::DriftGaugeElapsed, 0.0);
                self.set(RuntimeField::PendingGauge, 0.0);
            }
            self.values[TORQUE + 1] = f(
                self.values[TORQUE + 1] + f(f(self.values[kart_word::STEERING] * angle) * 600.0)
            );
            self.set(
                RuntimeField::RailEntryTimerA,
                f(self.n(RuntimeField::RailEntryTimerA) - dt),
            );
            if f(self.n(RuntimeField::LocalForwardSpeed) * f(0.2))
                > self.n(RuntimeField::LocalRightSpeed).abs()
            {
                self.set(
                    RuntimeField::RailEntryTimerB,
                    f(self.n(RuntimeField::RailEntryTimerB) - dt),
                );
                if self.n(RuntimeField::RailEntryTimerA) < 0.0
                    && self.n(RuntimeField::RailEntryTimerB) < 0.0
                {
                    self.set(RuntimeField::MotionMode, 3.0);
                    self.set(RuntimeField::DriftLifecycleB50, 0.5);
                    self.commit_gauge();
                }
            } else {
                self.values[TORQUE + 1] =
                    f(self.values[TORQUE + 1] + f(self.n(RuntimeField::LocalRightSpeed) * f(1.6)));
                self.values[TORQUE] = f(self.values[TORQUE]
                    + f(self.n(RuntimeField::LocalUpSpeed)
                        * if self.n(RuntimeField::LocalForwardSpeed) > 0.0 {
                            -2.0
                        } else {
                            2.0
                        }));
                let damping = scale(v(&self.values, ANGULAR), 20.0);
                minus(&mut self.values, TORQUE, damping);
            }
        } else if self.n(RuntimeField::MotionMode) == 3.0 {
            self.values[TORQUE + 2] = f(
                self.values[TORQUE + 2] - f(f(self.values[kart_word::STEERING] * angle) * 200.0)
            );
            let damping = scale(v(&self.values, ANGULAR), 30.0);
            minus(&mut self.values, TORQUE, damping);
            let relative = [
                v(&self.values, kart_word::RAIL_RELATIVE_ORIENTATION),
                v(&self.values, kart_word::RAIL_RELATIVE_ORIENTATION + 3),
                v(&self.values, kart_word::RAIL_RELATIVE_ORIENTATION + 6),
            ];
            let relative = crate::kart_basis::relax(relative, min(f(dt * 3.0), 1.0));
            for i in 0..3 {
                put(
                    &mut self.values,
                    kart_word::RAIL_RELATIVE_ORIENTATION + i * 3,
                    relative[i],
                );
            }
        }
        let gravity = scale(
            scale(v(&self.values, GRAVITY), self.values[kart_word::MASS]),
            self.values[kart_word::RAIL_LOOKAHEAD],
        );
        plus(&mut self.values, FORCE, gravity);
    }
    pub(super) fn special_probe(&mut self) {
        let a = &mut self.values;
        let offset = scale(v(a, UP), 0.5);
        let end = scale(
            scale(v(a, FORWARD), a[kart_word::HALF_LENGTH]),
            f(0.800000011920929),
        );
        let origin = add(add(v(a, kart_word::POSITION), end), offset);
        put(a, kart_word::NORMAL, origin);
        put(a, kart_word::CONTACT_MOTION, scale(offset, -2.0));
    }
    pub(super) fn special_miss(&mut self, hw: bool) {
        let contact = if hw { Flag::HwContact } else { Flag::MrContact };
        self.flags[contact as usize] = 0;
        put(
            &mut self.values,
            GRAVITY,
            [0.0, f(-58.80000305175781), -0.0],
        );
    }
    pub(super) fn special_begin(&mut self, hw: bool, depth: f64) -> u32 {
        self.flags[Flag::ContactWorking as usize] = 1;
        let contact = if hw { Flag::HwContact } else { Flag::MrContact };
        self.flags[contact as usize] = 1;
        put(&mut self.values, SPECIAL, [0.0, 0.0, -0.0]);
        let speed = self.n(RuntimeField::CachedDisplaySpeedKmh);
        let count = if speed <= 50.0 {
            25usize
        } else if speed <= 100.0 {
            18
        } else if speed <= 180.0 {
            14
        } else {
            10
        };
        self.values[kart_word::SPECIAL_QUERY_COUNT] = count as f64;
        let a = &self.values;
        let side = scale(
            scale(v(a, RIGHT), a[kart_word::HALF_WIDTH]),
            f(0.800000011920929),
        );
        let end = scale(
            scale(v(a, FORWARD), a[kart_word::HALF_LENGTH]),
            f(0.800000011920929),
        );
        let offset = scale(v(a, UP), 0.5);
        let center = add(v(a, kart_word::POSITION), offset);
        let direction = scale(offset, depth);
        let step = f(2.0 / f((count - 1) as f64));
        for i in 0..count {
            let progress = f(step * f(i as f64));
            let longitudinal = f(f(progress * -1.0) + 1.0);
            let lateral = if i % 2 == 0 {
                f(progress - 1.0)
            } else {
                longitudinal
            };
            let origin = add(add(center, scale(end, longitudinal)), scale(side, lateral));
            self.special_queries[i * 6..i * 6 + 3].copy_from_slice(&origin);
            self.special_queries[i * 6 + 3..i * 6 + 6].copy_from_slice(&direction);
            self.special_hits[i * 4] = 0.0;
        }
        count as u32
    }
    pub(super) fn special_finish(&mut self, hw: bool) {
        let count = self.values[kart_word::SPECIAL_QUERY_COUNT] as usize;
        let mut hits = 0;
        for i in 0..count {
            if self.special_hits[i * 4] != 0.0 {
                let normal = v(&self.special_hits, i * 4 + 1);
                plus(&mut self.values, SPECIAL, normal);
                hits += 1;
            }
        }
        if hits == 0 {
            return;
        }
        for axis in 0..3 {
            self.values[SPECIAL + axis] = f(self.values[SPECIAL + axis] / f(hits as f64));
        }
        let normal = v(&self.values, SPECIAL);
        put(&mut self.values, UP, normal);
        let forward = cross(v(&self.values, RIGHT), normal);
        put(&mut self.values, FORWARD, forward);
        if hw {
            let right = cross(normal, forward);
            let length = length(right);
            let right = if length == 0.0 {
                [1.0; 3]
            } else {
                [
                    f(right[0] / length),
                    f(right[1] / length),
                    f(right[2] / length),
                ]
            };
            put(&mut self.values, RIGHT, right);
        }
        let gravity = scale(scale(normal, f(-9.800000190734863)), 6.0);
        put(&mut self.values, GRAVITY, gravity);
    }
    pub(super) fn road_action(&mut self, state: f64, time: f64) {
        if !(13.0..=16.0).contains(&self.n(RuntimeField::PhysicsState)) {
            self.set(RuntimeField::PhysicsState, state);
            self.set(RuntimeField::StateRemainingMs, time);
            self.values[kart_word::BOOST_SECONDS] = 0.0;
        }
    }
    pub(super) fn boost_surface(&mut self, strength: f64, axis: V) {
        let velocity = v(&self.values, VELOCITY);
        let speed = length(velocity);
        let direction = if speed > 0.0 {
            [
                f(velocity[0] / speed),
                f(velocity[1] / speed),
                f(velocity[2] / speed),
            ]
        } else {
            [0.0; 3]
        };
        let target = scale(axis, strength);
        let drag = scale(scale(direction, strength), f(0.699999988079071));
        put(&mut self.values, FORCE, sub(target, drag));
        self.road_action(13.0, 1000.0);
    }
    pub(super) fn road_consumers(&mut self, dt: f64, kind: u32) {
        let strength = self.values[kart_word::NORMAL_Y];
        let target = v(&self.values, kart_word::CONTACT_MOTION);
        if kind == 1 {
            let offset = sub(target, v(&self.values, kart_word::POSITION));
            let distance = length(offset);
            let direction = if distance != 0.0 {
                [
                    f(offset[0] / distance),
                    f(offset[1] / distance),
                    f(offset[2] / distance),
                ]
            } else {
                offset
            };
            let attraction = [
                f(direction[0] / distance),
                f(direction[1] / distance),
                f(direction[2] / distance),
            ];
            let mut impulse = scale(attraction, f(strength * 25.0));
            impulse[1] = 0.0;
            plus(&mut self.values, VELOCITY, impulse);
        }
        if kind == 2 {
            let mut offset = sub(target, v(&self.values, kart_word::POSITION));
            offset[1] = 0.0;
            put(&mut self.values, VELOCITY, scale(offset, strength));
            self.road_action(16.0, 3000.0);
        }
        if kind == 3 {
            self.boost_surface(strength, target);
        }
        let step = f(dt);
        self.set(
            RuntimeField::RoadCooldown,
            if step <= self.n(RuntimeField::RoadCooldown) {
                f(self.n(RuntimeField::RoadCooldown) - step)
            } else {
                0.0
            },
        );
        if self.n(RuntimeField::RoadCooldown) == 0.0 && self.values[kart_word::CONTACT_AUX] != 0.0 {
            if kind == 4 {
                let impulse = add(
                    scale([0.0, 1.0, 0.0], strength),
                    scale(target, self.values[kart_word::NORMAL_Z]),
                );
                plus(&mut self.values, VELOCITY, impulse);
                self.set(RuntimeField::RoadCooldown, f(0.30000001192092896));
                self.road_action(14.0, 1000.0);
                self.request_mode(false, 6.0);
            }
            if kind == 5 {
                put(&mut self.values, VELOCITY, target);
                self.set(RuntimeField::RoadCooldown, f(0.30000001192092896));
                self.road_action(15.0, 1000.0);
                self.request_mode(false, 6.0);
            }
        }
    }
    pub(super) fn booster_charge(&mut self) {
        let maximum = f(max(self.values[kart_word::DRIFT_MAX_GAUGE], 1.0));
        self.set(
            RuntimeField::CommittedGauge,
            f(min(
                maximum,
                f(self.n(RuntimeField::CommittedGauge) + f(1.6)),
            )),
        );
    }
    pub(super) fn slip_alignment(&mut self, slip: bool) {
        if self.flag(Flag::ForwardOneShot)
            && (if self.values[kart_word::SLIP_MODE] != 0.0 {
                self.values[GROUNDED] != 0.0
            } else {
                slip
            })
            && self.n(RuntimeField::DriftLifecycleB44) > 0.0
        {
            let aligned = scale(
                scale(
                    z_up_cross(v(&self.values, RIGHT), v(&self.values, AVERAGE)),
                    length(v(&self.values, VELOCITY)),
                ),
                0.5,
            );
            let velocity = scale(v(&self.values, VELOCITY), 0.5);
            put(&mut self.values, VELOCITY, add(velocity, aligned));
        }
        self.flags[Flag::ForwardOneShot as usize] = 0;
    }
    pub(super) fn recovery_queries(&mut self) -> u32 {
        if self.values[GROUNDED] == 0.0 {
            return 0;
        }
        let hits = (0..4).filter(|i| self.values[HIT + i] != 0.0).count();
        self.values[kart_word::RECOVERY_HIT_COUNT] = hits as f64;
        if hits == 0 || hits == 4 {
            return 0;
        }
        let a = &self.values;
        let mut mask = 0;
        for i in 0..4 {
            if a[HIT + i] != 0.0 {
                continue;
            }
            mask |= 1 << i;
            let side = if i % 2 == 0 { 1.0 } else { -1.0 };
            let end = if i < 2 { 1.0 } else { -1.0 };
            let mut origin = v(a, kart_word::POSITION);
            origin = add(
                origin,
                scale(
                    scale(scale(v(a, RIGHT), a[kart_word::HALF_WIDTH]), side),
                    f(0.800000011920929),
                ),
            );
            origin = add(
                origin,
                scale(
                    scale(scale(v(a, FORWARD), a[kart_word::HALF_LENGTH]), end),
                    f(0.800000011920929),
                ),
            );
            origin = add(origin, scale(v(a, UP), 0.5));
            origin[1] = f(origin[1] + 1.0);
            self.special_queries[i * 6..i * 6 + 3].copy_from_slice(&origin);
            self.special_queries[i * 6 + 3..i * 6 + 6].copy_from_slice(&[0.0, -2.0, -0.0]);
        }
        mask
    }
    pub(super) fn recovery_finish(&mut self, extra: u32) {
        if self.values[kart_word::RECOVERY_HIT_COUNT] + extra as f64 == 4.0 {
            self.values[VELOCITY + 1] = f(self.values[VELOCITY + 1] + f(0.18000000715255737));
        }
    }
    pub(super) fn hardware_force(&mut self) {
        let force = scale(
            scale(
                scale(
                    scale(v(&self.values, SPECIAL), -10.0),
                    self.n(RuntimeField::LiveForwardAccel),
                ),
                self.n(RuntimeField::DriveScale),
            ),
            1.5,
        );
        plus(&mut self.values, FORCE, force);
    }
    pub(super) fn ground_forces(&mut self, dt: f64) -> u32 {
        if self.flag(Flag::HwContact) && self.values[GROUNDED] == 0.0 {
            self.hardware_force();
        }
        self.suspension(dt);
        if !self.flag(Flag::DriveSteeringSuppressed) {
            self.longitudinal(dt);
        }
        let mut events = 0;
        if self.flag(Flag::DelayedDriftRequest) && self.values[kart_word::GRIP_MODE] == 0.0 {
            self.flags[Flag::DelayedDriftRequest as usize] = 0;
            if self.values[kart_word::CLASSIC_PHYSICS] == 0.0
                && self.values[kart_word::AIRBORNE_DRIFT_REQUEST] == 0.0
                && self.n(RuntimeField::DriftDecay) <= 0.0
            {
                self.flags[Flag::ActiveDrift as usize] = 1;
                self.flags[Flag::TriggerPhase as usize] = 1;
                self.flags[Flag::DriftTailLatch as usize] =
                    if self.n(RuntimeField::LocalForwardSpeed) > 0.0 {
                        1
                    } else {
                        0
                    };
                // requestDrift() also queues a fresh airborne request while no
                // wheel contact is working.
                if !self.flag(Flag::ContactWorking) {
                    self.flags[Flag::DelayedDriftRequest as usize] = 1;
                }
            }
            events |= 16;
        }
        if !self.flag(Flag::DriveSteeringSuppressed) {
            events |= self.steering(dt);
        }
        events
    }
    pub(super) fn end_substep(&mut self, dt: f64, full3d: bool) {
        if !full3d {
            let surface = v(&self.values, SURFACE);
            minus(&mut self.values, VELOCITY, surface);
        }
        let drifting = self.flag(Flag::ActiveDrift)
            || self.n(RuntimeField::DriftDecay) > 0.0
            || self.flag(Flag::OneSubstepDrift);
        self.values[kart_word::DRIFTING] = if drifting { 1.0 } else { 0.0 };
        self.values[kart_word::DRIFT_TIME] = if drifting {
            f(self.values[kart_word::DRIFT_TIME] + dt)
        } else {
            0.0
        };
        if !drifting {
            self.values[kart_word::DRIFT_DIRECTION] = 0.0;
        }
    }
    #[cfg(feature = "app-world")]
    pub(super) fn can_reorder(&self) -> bool {
        self.values[kart_word::TEAM_BOOSTER] != 0.0
            && self.values[kart_word::SPEED_SLOT_COUNT] >= 2.0
            && !(self.n(RuntimeField::SpeedSlotReorderedAtMs) >= 0.0
                && self.n(RuntimeField::CurrentUpdateMs)
                    - self.n(RuntimeField::SpeedSlotReorderedAtMs)
                    <= 350.0)
            && self.values[kart_word::SPEED_SLOTS] != -1.0
            && self.values[kart_word::SPEED_SLOTS + 1] != -1.0
            && self.values[kart_word::SPEED_SLOTS] != self.values[kart_word::SPEED_SLOTS + 1]
    }
    #[cfg(feature = "app-world")]
    pub(super) fn reorder(&mut self) -> bool {
        if !self.can_reorder() {
            return false;
        }
        self.values
            .swap(kart_word::SPEED_SLOTS, kart_word::SPEED_SLOTS + 1);
        self.values
            .swap(kart_word::SLOT_DISABLED, kart_word::SLOT_DISABLED + 1);
        self.flags[Flag::SpeedSlotReorderedEdge as usize] = 1;
        self.set(
            RuntimeField::SpeedSlotReorderedAtMs,
            self.n(RuntimeField::CurrentUpdateMs),
        );
        true
    }
    pub(super) fn grant_booster(&mut self) -> bool {
        let count = self.values[kart_word::SPEED_SLOT_COUNT] as usize;
        let mut granted = false;
        for i in 0..count {
            if self.values[kart_word::SPEED_SLOTS + i] == -1.0
                && self.values[kart_word::SLOT_DISABLED + i] == 0.0
            {
                self.values[kart_word::SPEED_SLOTS + i] = if self.mode[mode_word::POLICY_ENABLED]
                    != 0.
                    && self.mode[mode_word::MODE_GAUGE_FACTOR] == 5.
                {
                    5.
                } else {
                    6.
                };
                granted = true;
                break;
            }
        }
        self.recount_boosters();
        granted
    }
    #[cfg(feature = "app-world")]
    pub(super) fn add_gauge(&mut self, fraction: f64) {
        let maximum = f(max(self.values[kart_word::DRIFT_MAX_GAUGE], 1.0));
        self.set(
            RuntimeField::CommittedGauge,
            f(min(
                maximum,
                f(self.n(RuntimeField::CommittedGauge) + f(f(fraction) * maximum)),
            )),
        );
    }
    pub(super) fn gauge_ratio(&self) -> f64 {
        let maximum = f(max(self.values[kart_word::DRIFT_MAX_GAUGE], 1.0));
        f(min(
            maximum,
            f(self.n(RuntimeField::CommittedGauge) + self.n(RuntimeField::PendingGauge)),
        ) / maximum)
    }
    pub(super) fn collision_box(&mut self, raw_height: f64, parameter: u32) {
        let a = &mut self.values;
        if parameter & 1 != 0 {
            let surface = v(a, SURFACE);
            plus(a, VELOCITY, surface);
        }
        let height = if parameter & 2 != 0 {
            f(raw_height)
        } else if raw_height > 1.0 {
            f(f(0.4) * raw_height)
        } else {
            raw_height
        };
        let center = add(v(a, kart_word::POSITION), scale(v(a, UP), height));
        put(a, kart_word::COLLISION_BOX, center);
        for (i, source) in [RIGHT, FORWARD, UP].iter().enumerate() {
            let axis = v(a, *source);
            put(a, kart_word::COLLISION_BOX + (i + 1) * 3, axis);
        }
        a[kart_word::BOX_HALF_WIDTH] = f(a[kart_word::HALF_WIDTH] * a[kart_word::CONTACT_MOTION]);
        a[kart_word::BOX_HALF_HEIGHT] =
            f(a[kart_word::HALF_LENGTH] * a[kart_word::CONTACT_MOTION_Y]);
        a[kart_word::BOX_HALF_LENGTH] = f(f(0.699999988079071) * height);
    }
    pub(super) fn longitudinal(&mut self, dt: f64) {
        let threshold = self.n(RuntimeField::ItemBrakeUntilSpeed);
        if threshold > 0.0 {
            let velocity = v(&self.values, VELOCITY);
            if dot(velocity, velocity) >= f(threshold * threshold) {
                self.set(RuntimeField::ItemBrakeUntilSpeed, 0.0);
            }
        }
        let a = &self.values;
        let forward_speed = self.n(RuntimeField::LocalForwardSpeed);
        let right_speed = self.n(RuntimeField::LocalRightSpeed);
        let direction = if self.flag(Flag::HwContact) && a[GROUNDED] == 0.0 {
            scale(v(a, SPECIAL), f(-10.0))
        } else {
            z_up_cross(v(a, RIGHT), v(a, AVERAGE))
        };
        let locked = self.flag(Flag::RaceMotionLocked) || self.flag(Flag::PressProtected1C0);
        if a[kart_word::THROTTLE] > 0.0 && !locked {
            let mut acceleration = f(f(
                self.n(RuntimeField::LiveForwardAccel) + a[kart_word::ADDED_ACCELERATION]
            ) * f(self.n(RuntimeField::DriveScale)));
            // Grades 4 and 5 follow the transform animation.
            let driven = a[kart_word::TRANSFORM_FORCE_DRIVEN] != 0.0
                || a[kart_word::TRANSFORM_FORCE_FOLLOWS_ANIMATION] != 0.0;
            let transformed = driven
                && a[kart_word::USE_TRANSFORM_BOOSTER] != 0.0
                && self.n(RuntimeField::AnimationSlot) == 2.0;
            if self.n(RuntimeField::PhysicsState) == 1.0
                && !self.flag(Flag::ItemRecoveryBoost)
                && !transformed
            {
                acceleration = f(a[kart_word::START_FORWARD_ACCEL_SPEED]);
            }
            let mut multiplier = f(1.0);
            let state = self.n(RuntimeField::PhysicsState);
            if driven {
                if transformed {
                    multiplier = f(a[kart_word::TRANS_ACCEL_FACTOR]);
                } else if [1.0, 2.0, 3.0, 4.0].contains(&state) {
                    multiplier = f(a[kart_word::BOOST_ACCEL_FACTOR]);
                }
            } else if (1.0..=11.0).contains(&state) {
                let trans = state != 2.0
                    && [2.0, 4.0, 5.0, 6.0].contains(&self.n(RuntimeField::AnimationSlot));
                multiplier = if a[kart_word::USE_TRANSFORM_BOOSTER] != 0.0 && trans {
                    f(a[kart_word::TRANS_ACCEL_FACTOR])
                } else {
                    f(a[kart_word::BOOST_ACCEL_FACTOR])
                };
            }
            if a[kart_word::TRANSFORM_FORCE_DRIVEN] == 0.0
                && state == 2.0
                && a[kart_word::GRIP_MODE] == 0.0
            {
                multiplier = f(multiplier * f(a[kart_word::DRIFT_BOOST_MUL_ACCEL_FACTOR]));
            }
            multiplier = self.policy_multiplier(multiplier);
            // Callers may explicitly supply an already projected surface acceleration.
            if a[kart_word::SURFACE_KIND] != 0.0 {
                multiplier = a[kart_word::RESERVED_SURFACE_ACCELERATION];
            }
            multiplier = f(multiplier * f(self.n(RuntimeField::DraftAccelerationScale)));
            if state == 10.0 {
                multiplier = f(multiplier * f(a[kart_word::DUAL_MUL_ACCEL_FACTOR]));
            }
            if self.flag(Flag::InstantAccelerationActive) {
                let mut instant = f(a[kart_word::INST_ACCEL_FACTOR]);
                if f(a[kart_word::WALL_COLL_GAUGE_MIN_VEL_BOUND])
                    > self.n(RuntimeField::CachedDisplaySpeedKmh)
                {
                    instant = f(instant * 2.0);
                }
                multiplier = f(multiplier * instant);
            }
            if self.flag(Flag::OneSubstepDrift) {
                acceleration = f(a[kart_word::DRIFT_ESCAPE_FORCE]);
            }
            let drive = scale(
                scale(scale(direction, acceleration), a[kart_word::THROTTLE]),
                multiplier,
            );
            plus(&mut self.values, FORCE, drive);
            if forward_speed < 0.0 {
                let speed = if self.flag(Flag::ActiveDrift) || self.flag(Flag::OneSubstepDrift) {
                    self.n(RuntimeField::BodySpeed)
                } else {
                    min(5.0, self.n(RuntimeField::BodySpeed))
                };
                let recovery = scale(
                    scale(v(&self.values, FORWARD), speed),
                    self.n(RuntimeField::MassGravityForce),
                );
                plus(&mut self.values, FORCE, recovery);
            }
            self.set(RuntimeField::ReverseAccumulator, 0.0);
            return;
        }
        let mut braking = locked;
        if a[kart_word::REVERSE] > 0.0 || locked {
            braking = true;
            if forward_speed < 0.5 {
                self.set(
                    RuntimeField::ReverseAccumulator,
                    f(self.n(RuntimeField::ReverseAccumulator) + dt),
                );
                if forward_speed < -0.5 {
                    self.set(RuntimeField::ReverseAccumulator, 1.0);
                }
                if self.n(RuntimeField::ReverseAccumulator) > 0.2 && !locked {
                    let a = &self.values;
                    let reverse = scale(
                        scale(
                            direction,
                            f(-f(f(
                                a[kart_word::BACKWARD_ACCEL] + a[kart_word::ADDED_ACCELERATION]
                            ) * f(self.n(RuntimeField::DriveScale)))),
                        ),
                        a[kart_word::REVERSE],
                    );
                    plus(&mut self.values, FORCE, reverse);
                    braking = false;
                }
                let held = self.n(RuntimeField::ReverseAccumulator) > 0.2;
                if braking
                    && (!held && right_speed.abs() < 0.2 || held && locked && forward_speed >= -0.5)
                {
                    put(&mut self.values, VELOCITY, [0.0; 3]);
                    braking = false;
                }
            }
        } else if (-0.5..=0.5).contains(&forward_speed) {
            self.set(
                RuntimeField::ReverseAccumulator,
                f(self.n(RuntimeField::ReverseAccumulator) + dt),
            );
        }
        if !braking && self.n(RuntimeField::ItemBrakeUntilSpeed) > 0.0 {
            let velocity = v(&self.values, VELOCITY);
            if dot(velocity, velocity) > 0.0 {
                braking = true;
            }
        }
        if !braking {
            return;
        }
        let a = &mut self.values;
        let speed = length(v(a, VELOCITY));
        let planar = if speed > 0.0 {
            let velocity = v(a, VELOCITY);
            [
                f(velocity[0] / speed),
                f(velocity[1] / speed),
                f(velocity[2] / speed),
            ]
        } else {
            [1.0; 3]
        };
        let planar = sub(planar, scale(v(a, UP), dot(planar, v(a, UP))));
        let brake = if dot(planar, direction) > f(0.800000011920929) {
            f(a[kart_word::GRIP_BRAKE])
        } else {
            f(a[kart_word::SLIP_BRAKE])
        };
        minus(a, FORCE, scale(planar, brake));
    }
}

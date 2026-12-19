use super::*;

// Steering exponent scaling: the classic profile keeps the raw exponent scale,
// while newer profiles narrow the scale to f32 before multiplying the angle.
fn apply_steering_exponent(angle: f64, exponent: f64, keep_scale_precision: bool) -> f64 {
    let scale = f(exponent).exp();
    f(if keep_scale_precision {
        scale
    } else {
        f(scale)
    } * angle)
}

impl Kart {
    pub(super) fn suspension(&mut self, dt: f64) {
        let a = &mut self.values;
        let mut force = to_z_up(v(a, FORCE));
        let mut torque = to_z_up(v(a, TORQUE));
        let up = to_z_up(v(a, UP));
        for wheel in 0..4 {
            let mut load = 0.0;
            if a[HIT + wheel] != 0.0 {
                let change = a[CHANGE + wheel];
                let damping = if change > 0.0 {
                    a[kart_word::COMPRESSION_DAMPING]
                } else {
                    a[kart_word::REBOUND_DAMPING]
                };
                load = f(f(a[kart_word::SUSPENSION_SPRING] * a[COMPRESSION + wheel])
                    + f(f(change / dt) * damping));
            }
            let projected = if load > 0.0 {
                f(dot_xyz(to_z_up(v(a, NORMALS + wheel * 3)), up) * load)
            } else {
                0.0
            };
            force = add(force, scale(up, projected));
            let side = if wheel % 2 == 0 { 1.0 } else { -1.0 };
            let end = if wheel < 2 { 1.0 } else { -1.0 };
            let offset = [
                f(a[kart_word::HALF_WIDTH] * side),
                f(f(-a[kart_word::HALF_LENGTH]) * end),
                0.0,
            ];
            torque = add(
                torque,
                scale(cross(offset, [0.0, 0.0, projected]), f(0.10000000149011612)),
            );
        }
        force = add(force, scale(to_z_up(v(a, GRAVITY)), f(a[kart_word::MASS])));
        put(a, FORCE, to_y_up(force));
        put(a, TORQUE, to_y_up(torque));
    }
    pub(super) fn air(&mut self) {
        let mass = f(self.values[kart_word::MASS]);
        let divisor = self.n(RuntimeField::GravityDivisor);
        for axis in 0..3 {
            self.values[FORCE + axis] =
                f(self.values[FORCE + axis] + f(f(self.values[GRAVITY + axis] * mass) / divisor));
        }
        let a = &mut self.values;
        let damping = scale(v(a, ANGULAR), f(30.0));
        minus(a, TORQUE, damping);
        if !self.flag(Flag::FreeOrientationLatch) && self.n(RuntimeField::MotionMode) != 6.0 {
            return;
        }
        let a = &mut self.values;
        let up = f(a[UP + 1]);
        if up < f(0.5) {
            let correction = f(f(1.0 - up)
                * if a[RIGHT + 1] > 0.0 {
                    f(90.0)
                } else {
                    f(-90.0)
                });
            a[TORQUE + 2] = f(a[TORQUE + 2] - correction);
        }
        let forward = f(a[FORWARD + 1]);
        if forward > f(0.5) {
            a[TORQUE] = f(a[TORQUE] + f(f(forward + 1.0) * 90.0));
        } else if forward < f(-0.5) {
            a[TORQUE] = f(a[TORQUE] - f(f(1.0 - forward) * 90.0));
        }
    }
    pub(super) fn drag(&mut self, full3d: bool) {
        let a = &mut self.values;
        let friction = f(a[kart_word::AIR_FRICTION]);
        // clear -> subtract deliberately retains the original signed-zero order.
        let mut drag = sub([0.0; 3], scale(v(a, VELOCITY), friction));
        let angular = sub([0.0; 3], scale(v(a, ANGULAR), friction));
        if full3d || a[GROUNDED] != 0.0 {
            let mut scaled = scale(v(a, VELOCITY), length(v(a, VELOCITY)));
            for factor in [
                f(a[RuntimeField::LiveDragFactor.word()]),
                f(a[RuntimeField::DragScale.word()]),
                f(a[RuntimeField::CatchupDragScale.word()]),
                a[kart_word::SURFACE_DRAG],
            ] {
                scaled = scale(scaled, factor);
            }
            drag = sub(drag, scaled);
        }
        plus(a, FORCE, drag);
        plus(a, TORQUE, angular);
    }
    pub(super) fn policy_multiplier(&self, mut base: f64) -> f64 {
        if self.mode[mode_word::POLICY_ENABLED] == 0. {
            return base;
        }
        if self.mode[mode_word::BOOST_POLICY] == 1. && self.n(RuntimeField::PhysicsState) == 2. {
            base = f(base * 1.5);
        }
        if self.mode[mode_word::BOOST_POLICY] == 2.
            && [3., 4., 10.].contains(&self.n(RuntimeField::PhysicsState))
        {
            let team = self.n(RuntimeField::PhysicsState) == 4.
                || self.n(RuntimeField::PhysicsState) == 10. && self.flag(Flag::DualBoosterTeam);
            let duration = max(0., self.values[if team { 310 } else { 309 }].trunc());
            if duration > 0. {
                let progress = f(max(
                    0.,
                    min(1., 1. - self.n(RuntimeField::StateRemainingMs) / duration),
                ));
                let extra = f(base - 1.);
                base = f(1. + f(extra * f(1. + f(f(progress * progress) * 0.6))));
            }
        }
        base
    }
    #[cfg(any(test, feature = "app-world"))]
    pub(crate) fn force_zone(&mut self, at: f64, life: f64, velocity: [f64; 3]) {
        self.mode[mode_word::FORCE_ZONE_ENABLED..mode_word::FORCE_ZONE_VECTOR].copy_from_slice(&[
            1.,
            at,
            at + life,
        ]);
        self.mode[mode_word::FORCE_ZONE_VECTOR..mode_word::FORCE_ZONE_VECTOR_END]
            .copy_from_slice(&force_zone_vector(velocity));
    }
    pub(super) fn native_mode_forces(&mut self, dt: f64) {
        // A force zone caches the entry-velocity impulse for its accepted
        // affect interval; drag is not recalculated from current velocity.
        if self.mode[mode_word::FORCE_ZONE_ENABLED] != 0.
            && self.values[RuntimeField::CurrentUpdateMs.word()]
                >= self.mode[mode_word::FORCE_ZONE_BEGIN]
            && self.values[RuntimeField::CurrentUpdateMs.word()]
                < self.mode[mode_word::FORCE_ZONE_END]
        {
            let force: [f64; 3] = self.mode
                [mode_word::FORCE_ZONE_VECTOR..mode_word::FORCE_ZONE_VECTOR_END]
                .try_into()
                .unwrap();
            plus(&mut self.values, FORCE, force);
        }
        if self.mode[mode_word::POLICY_ENABLED] == 0. {
            return;
        }
        if self.mode[mode_word::LATERAL_POLICY_ENABLED] != 0. {
            if self.n(RuntimeField::MotionMode) != 0.
                || self.flag(Flag::RaceMotionLocked)
                || self.flag(Flag::FullPhysicsBypass)
                || self.flag(Flag::PressProtected1C0)
            {
                self.mode
                    [mode_word::LATERAL_IMPULSE_DIRECTION..mode_word::LATERAL_IMPULSE_CANCELLED]
                    .fill(0.);
                self.mode[mode_word::LATERAL_IMPULSE_CANCELLED] = 1.;
            } else if self.mode[mode_word::LATERAL_IMPULSE_DIRECTION] != 0. {
                if self.mode[mode_word::LATERAL_IMPULSE_NEW] != 0. {
                    self.mode[mode_word::LATERAL_IMPULSE_NEW] = 0.;
                } else {
                    let envelope = f(
                        1. - f(f(self.mode[mode_word::LATERAL_IMPULSE_SECONDS] / f(0.6)) * f(1.2))
                    );
                    self.mode[mode_word::LATERAL_IMPULSE_SECONDS] =
                        f(self.mode[mode_word::LATERAL_IMPULSE_SECONDS] + dt);
                    if self.mode[mode_word::LATERAL_IMPULSE_SECONDS] > f(0.6) {
                        self.mode[mode_word::LATERAL_IMPULSE_DIRECTION
                            ..mode_word::LATERAL_IMPULSE_CANCELLED]
                            .fill(0.);
                    } else {
                        let base = f(f(f(self.n(RuntimeField::LiveForwardAccel)
                            * self.n(RuntimeField::DriveScale))
                            * f(1.5))
                            * f(4.));
                        let scaled = f(f(envelope * base)
                            * f(if self.values[kart_word::DRIFTING] != 0. {
                                0.05
                            } else {
                                1.
                            }));
                        let lateral = f(scaled * self.mode[mode_word::LATERAL_IMPULSE_DIRECTION]);
                        let right = v(&self.values, RIGHT);
                        plus(&mut self.values, FORCE, scale(right, lateral));
                    }
                }
            }
        }
        if self.mode[mode_word::ATTRACTOR_ENABLED] != 0. {
            let position = v(&self.values, kart_word::POSITION);
            let x = f(self.mode[mode_word::ATTRACTOR_X] - position[0]);
            let z = f(f(-self.mode[mode_word::ATTRACTOR_Z]) - f(-position[2]));
            let y = f(self.mode[mode_word::ATTRACTOR_Y] - position[1]);
            let distance = f(f(f(f(x * x) + f(z * z)) + f(y * y)).sqrt());
            if distance > 0. && distance.is_finite() {
                plus(
                    &mut self.values,
                    FORCE,
                    [
                        f(f(x / distance) * 4000.),
                        f(f(y / distance) * 4000.),
                        f(-f(f(z / distance) * 4000.)),
                    ],
                );
            }
        }
    }
    pub(super) fn velocity(&mut self, dt: f64) {
        self.native_mode_forces(dt);
        let a = &mut self.values;
        let extra = v(a, EXTRA);
        plus(a, FORCE, extra);
        if v(a, FORCE).iter().any(|x| !x.is_finite()) {
            put(a, VELOCITY, [0.0; 3]);
        }
        let mass = f(a[kart_word::MASS]);
        for axis in 0..3 {
            a[VELOCITY + axis] = f(a[VELOCITY + axis] + f(f(a[FORCE + axis] / mass) * dt));
        }
        let inverse = f(12.0 / mass);
        let angular = v(a, ANGULAR);
        let gyroscopic = cross(angular, diagonal(angular, inverse));
        let increment = scale(diagonal(sub(v(a, TORQUE), gyroscopic), inverse), dt);
        plus(a, ANGULAR, increment);
    }
    pub(super) fn angular_high(&mut self, normal: V) {
        let a = &mut self.values;
        let c = cross(normal, v(a, UP));
        a[ANGULAR] = f(a[ANGULAR] - f(dot(c, v(a, RIGHT)) * f(0.1)));
        a[ANGULAR + 2] = f(a[ANGULAR + 2] - f(dot(c, v(a, FORWARD)) * f(0.1)));
    }
    pub(super) fn angular_wall(&mut self, normal: V) {
        let a = &mut self.values;
        let forward = dot(normal, v(a, FORWARD));
        let right = dot(normal, v(a, RIGHT));
        let strength = min(
            f(50.0),
            max(f(1.0), f(dot(normal, v(a, VELOCITY)) * f(0.5)).abs()),
        );
        let yaw = if f(forward * f(0.8)).abs() <= right.abs() {
            f(f(forward * if right <= 0.0 { 1.0 } else { -1.0 }) * strength)
        } else {
            f(f(right * if forward <= 0.0 { -1.0 } else { 1.0 }) * strength)
        };
        let response = [0.0, yaw, 0.0];
        if dot(response, v(a, ANGULAR)) <= 1.0 {
            plus(a, ANGULAR, response);
        }
    }
    // Returns 0 separating, 1 high road, 2 low wall. Effect and rail commands are
    // applied at the same point in the ordered contact loop.
    pub(super) fn collision(&mut self) -> u32 {
        let a = &self.values;
        let normal = scale(v(a, NORMAL), 1.0);
        let toward = dot(normal, v(a, VELOCITY));
        if toward >= 0.0 {
            return 0;
        }
        let normal_velocity = scale(normal, toward);
        let tangent_velocity = sub(v(a, VELOCITY), normal_velocity);
        self.set(RuntimeField::SteeringEnvelope, 0.0);
        if normal[1] > f(0.65) || self.flag(Flag::MrContact) || self.flag(Flag::HwContact) {
            let a = &mut self.values;
            let response = f(f(0.699999988079071) * dot(v(a, FORWARD), normal).abs());
            put(
                a,
                VELOCITY,
                sub(tangent_velocity, scale(normal_velocity, response)),
            );
            a[RuntimeField::CollisionResponseMagnitudeB6C.word()] = length(normal_velocity);
            self.angular_high(normal);
            return 1;
        }
        self.count_crash();
        self.preserve_gauge(true);
        let normal_speed = length(normal_velocity);
        self.values[kart_word::CONTACT_NORMAL_SPEED] = normal_speed;
        if normal_speed > f(10.0) {
            self.flags[Flag::StrongLateralCollision as usize] = 1;
        }
        self.flags[Flag::CollisionMotionHit as usize] = 1;
        self.set(
            RuntimeField::CollisionMotionStrength,
            max(self.n(RuntimeField::CollisionMotionStrength), normal_speed),
        );
        self.set(
            RuntimeField::CollisionAudioStrength,
            max(self.n(RuntimeField::CollisionAudioStrength), normal_speed),
        );
        let tangent_speed = length(tangent_velocity);
        let friction = min(
            f(f(1.5) * normal_speed),
            f(f(0.6000000238418579) * tangent_speed),
        );
        let tangent = if tangent_speed > 0.0 {
            [
                f(tangent_velocity[0] / tangent_speed),
                f(tangent_velocity[1] / tangent_speed),
                f(tangent_velocity[2] / tangent_speed),
            ]
        } else {
            [0.0; 3]
        };
        let mut response = sub(scale(normal_velocity, f(-1.5)), scale(tangent, friction));
        response[1] = 0.0;
        let a = &self.values;
        if dot(v(a, VELOCITY), v(a, VELOCITY)) < f(100.0)
            && !self.flag(Flag::ActiveDrift)
            && a[GROUNDED] != 0.0
            && a[kart_word::THROTTLE] == 1.0
            && (a[kart_word::RAW_STEERING] == 1.0 || a[kart_word::RAW_STEERING] == -1.0)
        {
            let backward = scale(v(a, FORWARD), -1.0);
            let speed = length(backward);
            let direction = [
                f(backward[0] / speed),
                f(backward[1] / speed),
                f(backward[2] / speed),
            ];
            let mut alignment = dot(normal, direction);
            let angular = if dot(normal, scale(v(a, RIGHT), a[kart_word::RAW_STEERING])) >= 0.0 {
                f(f(alignment * alignment) * alignment)
            } else {
                alignment = f(2.0 - alignment);
                max(alignment, f(1.5))
            };
            let escape = f(f(3.0 * alignment) + 1.0);
            let impact = [
                f(normal_velocity[0] / normal_speed),
                f(normal_velocity[1] / normal_speed),
                f(normal_velocity[2] / normal_speed),
            ];
            response = sub(response, scale(impact, escape));
            let steer = a[kart_word::RAW_STEERING]
                * if a[kart_word::STEERING_INVERTED] != 0.0 {
                    -1.0
                } else {
                    1.0
                };
            response = add(response, scale(scale(v(a, RIGHT), escape), steer));
            self.values[ANGULAR + 1] =
                f(self.values[ANGULAR + 1] + f(f(f(6.0 * angular) + 2.0) * steer));
            self.set(
                RuntimeField::SteeringCollisionAudioGain,
                f(f(max(alignment, 1.0) * f(0.30000001192092896)) + f(0.10000000149011612)),
            );
        }
        plus(&mut self.values, VELOCITY, response);
        self.angular_wall(normal);
        2
    }
    pub(super) fn obstacle(&mut self) -> u32 {
        let a = &self.values;
        let normal = scale(v(a, NORMAL), 1.0);
        let motion = scale(
            v(a, kart_word::CONTACT_MOTION),
            f(a[kart_word::CONTACT_AUX]),
        );
        let velocity = v(a, VELOCITY);
        let approaching = f(f(motion[0] * normal[0]) + f(motion[2] * normal[2])) < -0.7;
        let (normal_velocity, tangent_velocity) = if approaching {
            if !(dot(normal, velocity) < 0.0) {
                return 0;
            }
            let half = scale(velocity, 0.5);
            let normal_velocity = scale(normal, dot(normal, half));
            (normal_velocity, sub(half, normal_velocity))
        } else {
            let relative = sub(velocity, scale(motion, 1.6180000305175781));
            if !(dot(normal, relative) < 0.0) {
                return 0;
            }
            let normal_velocity = scale(normal, dot(normal, relative));
            (normal_velocity, sub(velocity, normal_velocity))
        };
        if normal[1] > 0.6499999761581421 {
            let response = f(f(0.699999988079071) * dot(normal, v(&self.values, FORWARD)).abs());
            put(
                &mut self.values,
                VELOCITY,
                sub(tangent_velocity, scale(normal_velocity, response)),
            );
            self.set(
                RuntimeField::CollisionResponseMagnitudeB6C,
                length(normal_velocity),
            );
            self.angular_high(normal);
            self.set(RuntimeField::SteeringEnvelope, 0.0);
            return 1;
        }
        self.preserve_gauge(false);
        let normal_speed = length(normal_velocity);
        self.values[kart_word::CONTACT_NORMAL_SPEED] = normal_speed;
        if normal_speed > 10.0 {
            self.flags[Flag::StrongLateralCollision as usize] = 1;
        }
        self.flags[Flag::CollisionMotionHit as usize] = 1;
        self.set(
            RuntimeField::CollisionMotionStrength,
            max(self.n(RuntimeField::CollisionMotionStrength), normal_speed),
        );
        self.set(
            RuntimeField::CollisionAudioStrength,
            max(self.n(RuntimeField::CollisionAudioStrength), normal_speed),
        );
        let tangent_speed = length(tangent_velocity);
        let friction = min(
            f(1.5 * normal_speed),
            f(f(0.6000000238418579) * tangent_speed),
        );
        let tangent = if tangent_speed > 0.0 {
            [
                f(tangent_velocity[0] / tangent_speed),
                f(tangent_velocity[1] / tangent_speed),
                f(tangent_velocity[2] / tangent_speed),
            ]
        } else {
            [0.0; 3]
        };
        let mut response = sub(scale(normal_velocity, -1.5), scale(tangent, friction));
        response[1] = 0.0;
        plus(&mut self.values, VELOCITY, response);
        self.angular_wall(normal);
        self.set(RuntimeField::SteeringEnvelope, 0.0);
        2
    }
    pub(super) fn orientation(&mut self, dt: f64, parameter: u32) {
        let a = &mut self.values;
        let displacement = scale(v(a, VELOCITY), dt);
        plus(a, kart_word::POSITION, displacement);
        if parameter & 2 != 0 {
            a[ANGULAR] = 0.0;
            a[ANGULAR + 2] = -0.0;
        }
        let initial_rotation = crate::kart_basis::quaternion(crate::kart_basis::body_basis(a));
        for attempt in 0..5 {
            let rotation =
                crate::kart_basis::integrate(initial_rotation, to_z_up(v(a, ANGULAR)), dt);
            let next = crate::kart_basis::basis(rotation);
            if parameter & 1 != 0 || next[2][2] >= f(0.5) || attempt == 4 {
                crate::kart_basis::put_body(a, next);
                return;
            }
            if attempt < 3 {
                a[ANGULAR] = f(a[ANGULAR] * f(0.1));
                a[ANGULAR + 2] = f(a[ANGULAR + 2] * f(0.1));
            } else {
                a[ANGULAR] = 0.0;
                a[ANGULAR + 2] = -0.0;
            }
        }
    }
    pub(super) fn full3d(&mut self, dt: f64) {
        use crate::kart_basis::{
            basis, body_basis, integrate, multiply, put_body, quaternion, transpose,
        };
        let a = &mut self.values;
        let displacement = scale(v(a, VELOCITY), dt);
        plus(a, kart_word::POSITION, displacement);
        let frame = [
            v(a, kart_word::RAIL_FRAME),
            v(a, kart_word::RAIL_FRAME + 3),
            v(a, kart_word::RAIL_FRAME + 6),
        ];
        let relative = [
            v(a, kart_word::RAIL_RELATIVE_ORIENTATION),
            v(a, kart_word::RAIL_RELATIVE_ORIENTATION + 3),
            v(a, kart_word::RAIL_RELATIVE_ORIENTATION + 6),
        ];
        let angular = to_z_up(v(a, ANGULAR));
        let relative = if a[RuntimeField::MotionMode.word()] == 3.0 {
            let next = basis(integrate(quaternion(relative), angular, dt));
            put_body(a, multiply(frame, next));
            next
        } else {
            let next = basis(integrate(quaternion(body_basis(a)), angular, dt));
            put_body(a, next);
            multiply(transpose(frame), next)
        };
        for i in 0..3 {
            put(a, kart_word::RAIL_RELATIVE_ORIENTATION + i * 3, relative[i]);
        }
    }
    pub(super) fn commit_gauge(&mut self) {
        self.retire_gauge(true);
    }
    /// An open window commits pending energy. A closed window still retires it.
    pub(super) fn retire_gauge(&mut self, commit_pending: bool) {
        if commit_pending {
            let total =
                f(self.n(RuntimeField::CommittedGauge) + self.n(RuntimeField::PendingGauge));
            let maximum = f(self.values[kart_word::DRIFT_MAX_GAUGE]);
            self.set(
                RuntimeField::CommittedGauge,
                if total < maximum { total } else { maximum },
            );
        }
        self.flags[Flag::DriftGaugeWindow as usize] = 0;
        self.set(RuntimeField::DriftGaugeElapsed, 0.0);
        if commit_pending
            && self.values[kart_word::TEAM_BOOSTER] != 0.0
            && !(self.n(RuntimeField::PendingGauge) <= 0.0)
        {
            self.set(
                RuntimeField::TeamGaugeCharge,
                self.n(RuntimeField::PendingGauge),
            );
        }
        self.set(
            RuntimeField::LastCommittedPending,
            self.n(RuntimeField::PendingGauge),
        );
        self.set(RuntimeField::PendingGauge, 0.0);
    }
    pub(super) fn steering(&mut self, dt: f64) -> u32 {
        if self.flag(Flag::DriveSteeringSuppressed) {
            return 0;
        }
        let motorcycle = self.values[kart_word::MOTORCYCLE_TYPE] != 0.0;
        let gravity = self.n(RuntimeField::MassGravityForce);
        let forward = self.n(RuntimeField::LocalForwardSpeed);
        let right = self.n(RuntimeField::LocalRightSpeed);
        let speed = f(f(f(forward * forward) + f(right * right)).sqrt());
        let sign = if forward > 0.0 { 1.0 } else { -1.0 };
        let raw = f(self.values[kart_word::RAW_STEERING]);
        let steer = f(raw
            * if self.values[kart_word::STEERING_INVERTED] != 0.0 {
                -1.0
            } else {
                1.0
            });
        let limit = f(f(f(3.141592025756836) * f(self.values[kart_word::MAX_STEER_DEG])) / 180.0);
        let mut angle = f(steer * limit);
        let exponent = f(f(f(f(forward / f(self.values[kart_word::STEER_CONSTRAINT]))
            * f(self.n(RuntimeField::SteeringExponentialScale)))
            * f(self.n(RuntimeField::CatchupSteeringScale)))
        .abs());
        angle = apply_steering_exponent(
            angle,
            -exponent,
            self.values[kart_word::UNROUNDED_STEERING_SCALE] != 0.0,
        );
        if self.values[kart_word::THROTTLE] != 0.0
            && f(self.n(RuntimeField::SteeringEnvelope) * angle) > 0.0
            && self.n(RuntimeField::SteeringEnvelope).abs() < angle.abs()
        {
            angle = self.n(RuntimeField::SteeringEnvelope);
        } else {
            self.set(RuntimeField::SteeringEnvelope, angle);
        }
        self.set(RuntimeField::SteeringAngle, angle);
        let mut front = 0.0;
        let mut rear: f64;
        let mut lean = 0.0;
        let mut ordinary = false;
        let mut surface = if self.values[kart_word::SLIP_MODE] != 0.0 {
            2usize
        } else {
            self.values[kart_word::SLIP_MODE_DRAG] as usize
        };
        let one = self.flag(Flag::OneSubstepDrift);
        let was_drifting = self.flag(Flag::ActiveDrift) || one;
        self.flags[Flag::OneSubstepDrift as usize] = 0;
        let mut event = 0;
        let front_grip = f(self.values[kart_word::FRONT_GRIP_FACTOR]);
        let rear_grip = f(self.values[kart_word::REAR_GRIP_FACTOR]);
        let slip = f(self.values[kart_word::DRIFT_SLIP_FACTOR]);
        if speed > 5.0 {
            let yaw = f(f(self.values[ANGULAR + 1] * 0.5) / speed);
            let mut lateral = f(right / speed);
            if motorcycle {
                let transient = ordered_min(
                    f(self.n(RuntimeField::TireTransient).abs() * 2.0),
                    f(0.9900000095367432),
                );
                lateral =
                    f(lateral / f(f(f(0.9000000357627869) * transient) + f(1.1399999856948853)));
            }
            if surface > 0 && self.flag(Flag::ForwardOneShot) {
                let threshold = f(0.6);
                if lateral.abs() > threshold
                    && !(self.n(RuntimeField::DriftLifecycleB44) > 0.0)
                    && self.values[kart_word::GRIP_MODE] == 0.0
                {
                    surface = 0;
                    self.set(RuntimeField::DriftLifecycleB50, 0.0);
                    self.set(RuntimeField::DriftLifecycleB44, f(0.5));
                    if self.n(RuntimeField::PhysicsState) != 2.0 {
                        event = 1;
                    }
                    self.set(RuntimeField::PhysicsState, 2.0);
                    self.set(RuntimeField::StateRemainingMs, 0.0);
                }
            }
            if !self.flag(Flag::ActiveDrift)
                && !self.flag(Flag::TriggerPhase)
                && right.abs() > f(forward.abs() * f(1.2))
                && speed > 15.0
            {
                self.flags[Flag::OneSubstepDrift as usize] = 1;
            }
            if self.flag(Flag::TriggerPhase) {
                self.set(RuntimeField::TireEnvelope, 0.0);
                self.set(RuntimeField::TireEnvelopeRate, 0.0);
                rear = f(f(f(-gravity * front_grip) * f(steer * limit))
                    * f(self.values[kart_word::DRIFT_TRIG_FACTOR]));
                if motorcycle {
                    rear = f(rear * f(1.0800000429153442));
                }
                let triggered = self.n(RuntimeField::TriggerTimer) > 0.0;
                if triggered {
                    self.set(
                        RuntimeField::TriggerTimer,
                        f(self.n(RuntimeField::TriggerTimer) - dt),
                    );
                    if !(self.n(RuntimeField::TriggerTimer) > 0.0) {
                        self.set(RuntimeField::TriggerTimer, 0.0);
                        self.flags[Flag::TriggerPhase as usize] = 0;
                        if !self.flag(Flag::DriftGaugeWindow) {
                            self.flags[Flag::DriftGaugeWindow as usize] = 1;
                            self.set(RuntimeField::DriftGaugeElapsed, 0.0);
                            self.set(RuntimeField::PendingGauge, 0.0);
                        }
                    }
                } else {
                    self.set(
                        RuntimeField::TriggerTimer,
                        f(self.values[kart_word::DRIFT_TRIG_TIME]),
                    );
                    self.set(
                        RuntimeField::DriftDecay,
                        f(self.n(RuntimeField::TriggerTimer) * 2.0),
                    );
                    self.set(RuntimeField::TriggerRawSteer, raw);
                }
                if motorcycle
                    && triggered
                    && self.n(RuntimeField::TireTransient).abs() < f(6.0 * f(0.10999999940395355))
                {
                    self.set(
                        RuntimeField::TireTransient,
                        f(self.n(RuntimeField::TireTransient)
                            + f(f(0.0020000000949949026) * self.n(RuntimeField::TriggerRawSteer))),
                    );
                }
            } else if self.flag(Flag::ActiveDrift)
                || self.n(RuntimeField::DriftDecay) > 0.0
                || self.flag(Flag::OneSubstepDrift)
                || self.n(RuntimeField::RoadTransient) > 0.0
            {
                self.set(
                    RuntimeField::MotorcycleDriftTimestampMs,
                    uint(self.n(RuntimeField::CurrentUpdateMs)) as f64,
                );
                if surface == 1 {
                    let ratio = f(speed / 120.0);
                    let envelope = ordered_min(f(ratio * ratio), 1.0);
                    if self.flag(Flag::ActiveDrift) {
                        self.set(
                            RuntimeField::TireEnvelope,
                            f(f(
                                f(f(1.0 - self.n(RuntimeField::TireEnvelope)) * f(1e-6)) * envelope
                            ) + self.n(RuntimeField::TireEnvelope)),
                        );
                        self.set(
                            RuntimeField::TireEnvelopeRate,
                            f(
                                f(f(1.0 - self.n(RuntimeField::TireEnvelopeRate)) * f(0.005))
                                    + self.n(RuntimeField::TireEnvelopeRate),
                            ),
                        );
                        let force = scale(
                            v(&self.values, FORCE),
                            f(1.0 - self.n(RuntimeField::TireEnvelopeRate)),
                        );
                        put(&mut self.values, FORCE, force);
                        if self.n(RuntimeField::TireEnvelope) > 1.0 {
                            self.set(RuntimeField::TireEnvelope, 1.0);
                        }
                        let steering = f(f(steer * limit) * 1.0);
                        let fg = f(front_grip + 0.0);
                        let rg = f(rear_grip + 0.0 - self.n(RuntimeField::TireEnvelopeRate));
                        front = f(f(gravity * fg) * f(f(f(steering * sign) - lateral) - yaw));
                        rear = f(f(gravity * rg) * f(f(-lateral) + yaw));
                        front = f(f(slip * self.n(RuntimeField::TireEnvelope)) * front);
                        rear = f(f(slip * self.n(RuntimeField::TireEnvelope)) * rear);
                    } else {
                        self.set(
                            RuntimeField::TireEnvelope,
                            f(f(1.0 - self.n(RuntimeField::TireEnvelope)) * f(0.001)
                                + self.n(RuntimeField::TireEnvelope)),
                        );
                        self.set(RuntimeField::TireEnvelopeRate, 0.0);
                        let steering = f(angle * 1.0);
                        front = f(f(gravity * f(front_grip + 0.0))
                            * f(f(f(steering * sign) - lateral) - yaw));
                        rear = f(f(gravity * f(rear_grip + 0.0)) * f(f(-lateral) + yaw));
                        front = f(f(slip * 1.0) * front);
                        rear = f(f(slip * 1.0) * rear);
                    }
                    self.set(
                        RuntimeField::RoadTransient,
                        ordered_max(f(self.n(RuntimeField::RoadTransient) - dt), 0.0),
                    );
                } else if self.flag(Flag::ActiveDrift) {
                    let fg = if surface == 2 { -2.0 } else { 0.0 };
                    let rg = fg;
                    front = f(f(gravity * f(front_grip + f(fg)))
                        * f(f(f(f(steer * limit) * sign) - lateral) - yaw));
                    rear = f(f(gravity * f(rear_grip + f(rg))) * f(f(-lateral) + yaw));
                    front = f(f(slip * 1.0) * front);
                    rear = f(f(slip * 1.0) * rear);
                } else {
                    front = f(f(gravity * front_grip) * f(f(f(angle * sign) - lateral) - yaw));
                    rear = f(f(gravity * rear_grip) * f(f(-lateral) + yaw));
                    front = f(slip * front);
                    rear = f(slip * rear);
                }
                lean = f(f(-f(front + rear)) * f(self.values[kart_word::DRIFT_LEAN_FACTOR]));
                if !(self.n(RuntimeField::BodySpeed) > 10.0) {
                    lean = f(lean * 0.5);
                }
                if motorcycle {
                    if self.n(RuntimeField::TireTransient).abs() < f(6.0 * f(0.10999999940395355)) {
                        self.set(
                            RuntimeField::TireTransient,
                            f(self.n(RuntimeField::TireTransient)
                                + f(f(0.0020000000949949026)
                                    * self.n(RuntimeField::TriggerRawSteer))),
                        );
                    }
                    lean = f(lean * f(-0.3499999940395355));
                    self.set(RuntimeField::MotorcycleTransientTorque, f(lean.abs()));
                }
                self.set(
                    RuntimeField::DriftDecay,
                    ordered_max(f(self.n(RuntimeField::DriftDecay) - dt), 0.0),
                );
            } else {
                ordinary = true;
                self.decay_transient(f(0.002));
                if surface > 0 {
                    let ratio = f(speed / if surface == 2 { 180.0 } else { 340.0 });
                    let curve = ordered_min(f(f(f(2.0 * ratio) * ratio) + 0.5), 1.0);
                    let steering = f(if surface == 2 {
                        f(steer * limit) * curve
                    } else {
                        f(1.0 + curve) * angle
                    });
                    front = f(f(gravity * front_grip) * f(f(f(steering * sign) - lateral) - yaw));
                    rear = f(f(gravity * rear_grip) * f(f(-lateral) + yaw));
                    let factor = if surface == 2 { 0.5 } else { 1.0 };
                    front = f(f(slip * f(factor)) * front);
                    rear = f(f(slip * f(factor)) * rear);
                } else {
                    front = f(f(gravity * front_grip) * f(f(f(angle * sign) - lateral) - yaw));
                    rear = f(f(gravity * rear_grip) * f(f(-lateral) + yaw));
                }
                lean = f(f(-f(front + rear)) * f(self.values[kart_word::STEER_LEAN_FACTOR]));
                if motorcycle {
                    lean = if uint(self.n(RuntimeField::CurrentUpdateMs))
                        .wrapping_sub(uint(self.n(RuntimeField::MotorcycleDriftTimestampMs)))
                        > 700
                    {
                        f(lean * f(-4.0))
                    } else {
                        0.0
                    };
                    self.set(RuntimeField::MotorcycleTransientTorque, 0.0);
                }
                if self.flag(Flag::DriftGaugeWindow) {
                    self.commit_gauge();
                }
            }
        } else {
            self.decay_transient(f(0.004));
            self.flags[Flag::ActiveDrift as usize] = 0;
            self.set(RuntimeField::TriggerTimer, 0.0);
            self.set(RuntimeField::DriftDecay, 0.0);
            self.flags[Flag::TriggerPhase as usize] = 0;
            self.flags[Flag::DriftTailLatch as usize] = 0;
            self.set(RuntimeField::MotorcycleTransientTorque, 0.0);
            self.retire_gauge(self.flag(Flag::DriftGaugeWindow));
            let yaw = f(f(self.values[ANGULAR + 1] * 0.5) / 5.0);
            let lateral = f(right / 5.0);
            let steering = if speed < 0.5 { 0.0 } else { f(angle * sign) };
            front = f(f(gravity * front_grip) * f(f(steering - lateral) - yaw));
            rear = f(f(gravity * rear_grip) * f(f(-lateral) + yaw));
        }
        let lateral = f(front + rear);
        let yaw = f(f(0.5 * front) - f(0.5 * rear));
        let longitudinal = f(if ordinary {
            f(-lateral.abs()) * f(self.values[kart_word::CORNER_DRAW_FACTOR])
        } else {
            0.0
        });
        let a = &mut self.values;
        let mut tire = [0.0; 3];
        for axis in 0..3 {
            tire[axis] = f(f(
                f(a[RIGHT + axis] * lateral) + f(f(-a[FORWARD + axis]) * longitudinal)
            ) + f(a[UP + axis] * 0.0));
        }
        plus(a, FORCE, tire);
        a[TORQUE + 1] = f(a[TORQUE + 1] + yaw);
        a[TORQUE + 2] = f(a[TORQUE + 2] - lean);
        if motorcycle {
            a[kart_word::MOTORCYCLE_PRESENTATION] =
                f(f(a[RuntimeField::TireTransient.word()] * f(-0.5)) * 6.0);
        }
        if self.flag(Flag::DriftTailLatch)
            && was_drifting
            && !self.flag(Flag::ActiveDrift)
            && !self.flag(Flag::OneSubstepDrift)
            && self.n(RuntimeField::DriftLifecycleB50) == 0.0
        {
            // Classic physics does not keep the tail latch from forward speed
            // alone.
            self.flags[Flag::DriftTailLatch as usize] =
                if forward > 0.0 && self.values[kart_word::CLASSIC_PHYSICS] == 0.0 {
                    1
                } else {
                    0
                };
            self.set(RuntimeField::DriftLifecycleB50, f(0.5));
        }
        if event & 1 != 0 {
            if let Some(charge) = self.drift_infinite.as_mut() {
                charge.small();
            }
        }
        event
    }
    pub(super) fn decay_transient(&mut self, amount: f64) {
        if self.n(RuntimeField::TireTransient) > 0.0 {
            self.set(
                RuntimeField::TireTransient,
                ordered_max(0.0, f(self.n(RuntimeField::TireTransient) - amount)),
            );
        } else if self.n(RuntimeField::TireTransient) < 0.0 {
            self.set(
                RuntimeField::TireTransient,
                ordered_min(0.0, f(self.n(RuntimeField::TireTransient) + amount)),
            );
        }
    }
}

#[cfg(test)]
mod steering_tests {
    use super::apply_steering_exponent;

    #[test]
    fn exponent_spill_changes_the_steering_product_by_one_ulp() {
        // The same operand pair distinguishes retaining the exponent scale at
        // full precision from narrowing it to f32 before the steering product.
        let angle = 0.17453289031982422;
        let exponent = -0.44909119606018066;
        assert_eq!(
            apply_steering_exponent(angle, exponent, true) as f32,
            f32::from_bits(0x3de41f88)
        );
        assert_eq!(
            apply_steering_exponent(angle, exponent, false) as f32,
            f32::from_bits(0x3de41f89)
        );
    }
}

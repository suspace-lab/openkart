use super::*;

impl Kart {
    pub(super) fn state_timer(&mut self, milliseconds: f64) {
        // Flag 35 is itemRecoveryBoost. It only survives a physicsState of 1.
        if self.n(RuntimeField::PhysicsState) != 1.0 {
            self.flags[Flag::ItemRecoveryBoost as usize] = 0;
        }
        if self.n(RuntimeField::StateRemainingMs) <= 0.0 {
            self.flags[Flag::ItemRecoveryBoost as usize] = 0;
            if self.n(RuntimeField::PhysicsState) != 0.0
                && self.n(RuntimeField::PhysicsState) != 2.0
            {
                self.set(RuntimeField::PhysicsState, 0.0);
            }
            return;
        }
        self.set(
            RuntimeField::StateRemainingMs,
            max(0.0, self.n(RuntimeField::StateRemainingMs) - milliseconds),
        );
        if self.n(RuntimeField::StateRemainingMs) == 0.0 {
            self.set(RuntimeField::PhysicsState, 0.0);
            self.flags[Flag::ItemRecoveryBoost as usize] = 0;
        }
        self.values[kart_word::BOOST_SECONDS] =
            if (1.0..=11.0).contains(&self.n(RuntimeField::PhysicsState)) {
                self.n(RuntimeField::StateRemainingMs) * 0.001
            } else {
                0.0
            };
    }
    pub(super) fn drift_timers(&mut self, dt: f64) {
        if self.n(RuntimeField::DriftLifecycleB50) > 0.0 {
            let next = f(self.n(RuntimeField::DriftLifecycleB50) - dt);
            self.set(
                RuntimeField::DriftLifecycleB50,
                if 0.0 < next { next } else { 0.0 },
            );
        }
        if !(self.n(RuntimeField::DriftLifecycleB44) > 0.0)
            && self.n(RuntimeField::PhysicsState) != 2.0
        {
            return;
        }
        self.set(
            RuntimeField::DriftLifecycleB44,
            f(self.n(RuntimeField::DriftLifecycleB44) - dt),
        );
        if self.n(RuntimeField::DriftLifecycleB44) <= 0.0 {
            self.set(RuntimeField::DriftLifecycleB44, 0.0);
            if self.n(RuntimeField::PhysicsState) == 2.0 {
                self.set(RuntimeField::PhysicsState, 0.0);
            }
        }
    }
    pub(super) fn drift_gauge(&mut self, dt: f64, doubled: bool) {
        if self.values[kart_word::DRIFT_BOOST_DISABLED] != 0.0
            || self.values[kart_word::GRIP_MODE] != 0.0
            || (self.values[GROUNDED] == 0.0 && !doubled)
            || !self.flag(Flag::DriftGaugeWindow)
            || self.n(RuntimeField::LocalForwardSpeed) < 0.0
        {
            return;
        }
        if self.values[kart_word::DRIFT_MAX_GAUGE] == 1.0 {
            self.set(RuntimeField::PendingGauge, 1.0);
            return;
        }
        let mut energy =
            f(f(self.n(RuntimeField::LocalRightSpeed) * dt)
                * self.n(RuntimeField::LocalRightSpeed));
        if doubled {
            energy = f(energy * 2.0);
        }
        self.set(
            RuntimeField::DriftGaugeElapsed,
            f(self.n(RuntimeField::DriftGaugeElapsed) + dt),
        );
        let elapsed = self.n(RuntimeField::DriftGaugeElapsed);
        let mut charge = if elapsed < 0.2 {
            f(3.0 * energy)
        } else if elapsed < 0.5 {
            f(1.5 * energy)
        } else {
            f(energy / f(2.0 * elapsed))
        };
        if self.flag(Flag::ChargerEnabled) && self.flag(Flag::ChargerActive) {
            charge = f(charge * self.values[kart_word::DRIFT_GAUGE_FACTOR]);
        }
        self.set(
            RuntimeField::PendingGauge,
            f(self.n(RuntimeField::PendingGauge) + charge),
        );
    }
    pub(super) fn speed_gauge(&mut self, dt: f64, doubled: bool) {
        if self.values[kart_word::DRIFT_INFINITE_CHARGE] != 0.0
            || !self.flag(Flag::TachometerIncGauge)
        {
            return;
        }
        self.set(
            RuntimeField::DriftGaugeElapsed,
            f(self.n(RuntimeField::DriftGaugeElapsed) + dt),
        );
        let mut rate = f(self.values[kart_word::CHARGE_BOOST_BY_SPEED]);
        if self.flag(Flag::ChargerEnabled) && self.flag(Flag::ChargerActive) {
            rate = f(rate + f(self.values[kart_word::CHARGE_BOOST_BY_SPEED_ADDED]));
        }
        let mut charge = f(dt * rate);
        if doubled {
            charge = f(charge * 2.0);
        }
        let total = f(self.n(RuntimeField::CommittedGauge) + charge);
        let maximum = f(max(f(self.values[kart_word::DRIFT_MAX_GAUGE]), 1.0));
        self.set(
            RuntimeField::CommittedGauge,
            if total >= maximum { maximum } else { total },
        );
    }
    pub(super) fn instant_gauge(&mut self, dt: f64) {
        let length = f(self.values[kart_word::INST_ACCEL_GAUGE_LENGTH]);
        if !(length > 0.0) {
            return;
        }
        // C+40 is instantWallChargeGradual. Slots 91/92 queue that compensation
        // and combine it with instant consumption before the grip/boost charge.
        let mut change = f(0.0);
        if self.values[kart_word::INSTANT_WALL_CHARGE_GRADUAL] != 0.0
            && self.n(RuntimeField::InstantGaugeRecoveryRate) != 0.0
        {
            change = f(f(self.n(RuntimeField::InstantGaugeRecoveryRate) * dt) * f(2.0));
            if change >= self.n(RuntimeField::InstantGaugeRecoveryRemaining) {
                change = self.n(RuntimeField::InstantGaugeRecoveryRemaining);
                self.set(RuntimeField::InstantGaugeRecoveryRemaining, 0.0);
            } else {
                self.set(
                    RuntimeField::InstantGaugeRecoveryRemaining,
                    f(self.n(RuntimeField::InstantGaugeRecoveryRemaining) - change),
                );
            }
        }
        let consuming = self.flag(Flag::InstantAccelerationActive);
        if consuming {
            change = f(change - f(f(1000.0) * dt));
        }
        if change != 0.0 {
            let next = f(self.n(RuntimeField::InstantGauge) + change);
            self.set(
                RuntimeField::InstantGauge,
                f(if change < 0.0 {
                    max(0.0, next)
                } else {
                    min(length, next)
                }),
            );
        }
        if !(self.n(RuntimeField::InstantGauge) > 0.0) {
            self.flags[Flag::InstantAccelerationActive as usize] = 0;
        }
        // C+55 is instantGaugeRechargeOnDepletion. A depleted instant boost may
        // fall through into the ordinary charge; an active one still returns.
        if consuming
            && (self.flag(Flag::InstantAccelerationActive)
                || self.values[kart_word::INSTANT_GAUGE_RECHARGE_ON_DEPLETION] == 0.0)
        {
            return;
        }
        if !(f(self.n(RuntimeField::CachedDisplaySpeedKmh))
            >= f(self.values[kart_word::AUTO_CHARGE_LOW_SPEED]))
        {
            return;
        }
        let mut rate = if self.n(RuntimeField::PhysicsState) == 0.0 {
            self.values[kart_word::CHARGE_INST_ACCEL_GAUGE_BY_GRIP]
        } else {
            self.values[kart_word::CHARGE_INST_ACCEL_GAUGE_BY_BOOST]
        };
        if self.n(RuntimeField::PhysicsState) != 0.0
            && self.flag(Flag::ChargerEnabled)
            && self.flag(Flag::ChargerActive)
        {
            rate = f(rate + self.values[kart_word::CHARGE_INST_ACCEL_GAUGE_BY_BOOST_ADDED]);
        }
        let charge = f(f(f(rate) * dt) * length);
        self.set(
            RuntimeField::InstantGauge,
            f(min(length, f(self.n(RuntimeField::InstantGauge) + charge))),
        );
    }
    pub(super) fn preserve_gauge(&mut self, charger: bool) {
        if self.values[kart_word::DRIFT_GAUGE_RESET] == 0.0 {
            return;
        }
        let percent = f(self.values[kart_word::DRIFT_GAGUE_PRESERVE_PERCENT]);
        if percent == 0.0 {
            self.flags[Flag::DriftTailLatch as usize] = 0;
            self.flags[Flag::DriftGaugeWindow as usize] = 0;
            self.set(RuntimeField::DriftGaugeElapsed, 0.0);
        }
        if percent != 0.0 {
            self.flags[Flag::TachometerGaugePreserveMarker as usize] =
                if self.n(RuntimeField::PendingGauge) > 0.0 {
                    1
                } else {
                    0
                };
        }
        let multiplier =
            if charger && self.flag(Flag::ChargerEnabled) && self.flag(Flag::ChargerActive) {
                100.0
            } else {
                percent
            };
        self.set(
            RuntimeField::PendingGauge,
            f(self.n(RuntimeField::PendingGauge) * multiplier),
        );
    }
    pub(super) fn clock(&mut self, now: u32) {
        let a = &mut self.values;
        let last = a[kart_word::CLOCK_MS] as u32;
        let previous = if a[kart_word::RHYTHM_PREVIOUS_PENDING] != 0.0 {
            a[kart_word::RHYTHM_PREVIOUS_MS] as u32
        } else {
            last
        };
        a[kart_word::RHYTHM_PREVIOUS_PENDING] = 0.0;
        if a[kart_word::RHYTHM_ENABLED] != 0.0 && previous != 0 {
            let elapsed = now.wrapping_sub(previous);
            let seconds = f(f(elapsed as f64) * f(0.0010000000474974513));
            a[kart_word::RHYTHM_ACCUMULATOR] = f(a[kart_word::RHYTHM_ACCUMULATOR] + seconds);
            if a[kart_word::RHYTHM_ACCUMULATOR] < 0.0 {
                a[kart_word::RHYTHM_TICK] = 0.0;
            } else {
                a[kart_word::RHYTHM_ACCUMULATOR] =
                    f(a[kart_word::RHYTHM_ACCUMULATOR] - f(0.01666666753590107));
                a[kart_word::RHYTHM_TICK] = 1.0;
            }
        }
        a[kart_word::ELAPSED_MS] = if last != 0 && now > last {
            (now - last).min(a[kart_word::MAX_ELAPSED_MS] as u32) as f64
        } else {
            0.0
        };
        a[kart_word::CLOCK_MS] = now as f64;
    }
    pub(super) fn remove_first_slot(&mut self) {
        let count = self.values[kart_word::SPEED_SLOT_COUNT] as usize;
        for i in 1..count {
            self.values[kart_word::SPEED_SLOTS + i - 1] = self.values[kart_word::SPEED_SLOTS + i];
            self.values[kart_word::SLOT_DISABLED + i - 1] =
                self.values[kart_word::SLOT_DISABLED + i];
        }
        self.values[kart_word::SPEED_SLOTS + count - 1] = -1.0;
        self.values[kart_word::SLOT_DISABLED + count - 1] = 0.0;
        self.recount_boosters();
    }
    pub(super) fn recount_boosters(&mut self) {
        let count = self.values[kart_word::SPEED_SLOT_COUNT] as usize;
        self.values[kart_word::NITRO_COUNT] = (0..count)
            .filter(|i| {
                let item = self.values[kart_word::SPEED_SLOTS + i];
                item == 6.0 || item == 14.0 || item == 31.0
            })
            .count() as f64;
    }
    pub(super) fn consume_item(&mut self, item: f64) -> u32 {
        if self.flag(Flag::RaceMotionLocked)
            || self.flag(Flag::FullPhysicsBypass)
            || self.values[kart_word::SLOT_DISABLED] != 0.0
            || self.values[kart_word::SPEED_SLOTS] != item
        {
            return 0;
        }
        self.remove_first_slot();
        1
    }
    fn publish_booster_hud_event(&mut self, duration_ms: Option<u32>) {
        self.booster_hud_event = Some(BoosterHudEvent {
            sequence: self
                .booster_hud_event
                .map_or(1, |event| event.sequence.wrapping_add(1)),
            at_ms: uint(self.n(RuntimeField::CurrentUpdateMs)),
            duration_ms,
        });
    }

    pub(super) fn cancel_booster_hud(&mut self) {
        if self
            .booster_hud_event
            .is_some_and(|event| event.duration_ms.is_some())
        {
            self.publish_booster_hud_event(None);
        }
    }

    pub(super) fn normal_booster(&mut self, force: bool) -> u32 {
        if !force
            && self.n(RuntimeField::PhysicsState) != 0.0
            && self.n(RuntimeField::PhysicsState) != 18.0
            || self.values[kart_word::THROTTLE] <= 0.0
            || self.values[kart_word::SLOT_DISABLED] != 0.0
        {
            return 0;
        }
        let item = self.values[kart_word::SPEED_SLOTS];
        let team = item == 14.0 && self.values[kart_word::TEAM_BOOSTER] != 0.0;
        // Item 31 is the item-race animal booster. mode[mode_word::FORCED_ANGULAR_MODE] is that race.
        let animal = item == 31.0 && self.mode[mode_word::FORCED_ANGULAR_MODE] != 0.0;
        if item != 6.0 && !team && !animal {
            return 0;
        }
        self.remove_first_slot();
        self.apply_booster(team, animal, None)
    }
    pub(super) fn apply_booster(&mut self, team: bool, animal: bool, duration: Option<f64>) -> u32 {
        let duration = max(
            0.0,
            if animal {
                self.values[kart_word::ANIMAL_BOOSTER_TIME]
            } else if team {
                self.values[kart_word::TEAM_BOOSTER_TIME]
            } else {
                duration.unwrap_or(self.values[kart_word::NORMAL_BOOSTER_TIME])
            }
            .trunc(),
        );
        self.values[kart_word::BOOST_DURATION] = duration;
        if !animal {
            self.publish_booster_hud_event(Some(uint(duration)));
        }
        self.set(RuntimeField::PhysicsState, if team { 4.0 } else { 3.0 });
        self.flags[Flag::DualActiveSpeedLocked as usize] = 0;
        self.set(RuntimeField::StateRemainingMs, duration);
        self.values[kart_word::BOOST_SECONDS] = duration * 0.001;
        if !self.flag(Flag::RaceMotionLocked) {
            self.set(
                RuntimeField::ResultBoosterCount,
                uint(self.n(RuntimeField::ResultBoosterCount) + 1.0) as f64,
            );
            self.set(
                RuntimeField::ChargerBoosterUses,
                self.n(RuntimeField::ChargerBoosterUses) + 1.0,
            );
            if self.flag(Flag::ChargerEnabled) && !self.flag(Flag::ChargerActive) {
                self.set(
                    RuntimeField::ChargerPendingUses,
                    self.n(RuntimeField::ChargerPendingUses) + 1.0,
                );
            }
        }
        1
    }
    pub(super) fn start_booster(&mut self) {
        let duration = max(
            0.0,
            self.values[kart_word::START_BOOSTER_TIME_SPEED].trunc(),
        );
        self.request_start_boost(duration, false);
    }
    // State 1 replaces the current timed state. The caller of a race start
    // additionally requires idle, while item recovery may replace a drift boost.
    pub(super) fn request_start_boost(&mut self, duration: f64, recovery: bool) {
        let previous = self.n(RuntimeField::PhysicsState);
        if recovery {
            if self.flag(Flag::RaceMotionLocked) || self.values[kart_word::THROTTLE] <= 0. {
                return;
            }
        } else if previous != 0. {
            return;
        }
        // Retire the displaced boost before publishing the new state to audio and FX.
        if previous == 2. {
            self.set(RuntimeField::DriftLifecycleB44, 0.);
        } else if matches!(previous, 3. | 4. | 10.) {
            self.cancel_booster_hud();
            self.set(RuntimeField::DualBoosterState, 1.);
            self.set(RuntimeField::DualBoosterMode, 0.);
            self.set(RuntimeField::DualReadyRemainingMs, 0.);
        }
        self.flags[Flag::ItemRecoveryBoost as usize] = recovery as u8;
        self.set(RuntimeField::PhysicsState, 1.0);
        self.set(RuntimeField::StateRemainingMs, duration);
        self.values[kart_word::BOOST_SECONDS] = duration * 0.001;
    }
    pub(super) fn stop_drift(&mut self) {
        if self.values[kart_word::SLIP_MODE_DRAG] == 1.0
            && self.flag(Flag::ActiveDrift)
            && self.n(RuntimeField::RoadTransient) <= 0.0
        {
            let speed = f(self.n(RuntimeField::BodySpeed) / 120.0);
            self.set(RuntimeField::RoadTransient, f(10.0 * f(speed * speed)));
        }
        self.flags[Flag::ActiveDrift as usize] = 0;
        self.flags[Flag::DelayedDriftRequest as usize] = 0;
    }
    pub(super) fn start_button_boost(&mut self) -> u32 {
        if self.n(RuntimeField::DriftLifecycleB50) <= 0.0
            || self.values[kart_word::GRIP_MODE] != 0.0
        {
            return 0;
        }
        self.set(RuntimeField::DriftLifecycleB50, 0.0);
        let tick = self.values[kart_word::DRIFT_BOOST_TICK];
        self.set(
            RuntimeField::DriftLifecycleB44,
            if tick != 0.0 {
                f(f(tick) / 1000.0)
            } else {
                f(0.5)
            },
        );
        let event = (if tick != 0.0 { 1 } else { 0 })
            | (if self.n(RuntimeField::PhysicsState) != 2.0 {
                2
            } else {
                0
            });
        if event & 2 != 0 {
            if let Some(charge) = self.drift_infinite.as_mut() {
                charge.small();
            }
        }
        self.set(RuntimeField::PhysicsState, 2.0);
        self.set(RuntimeField::StateRemainingMs, 0.0);
        self.values[kart_word::BOOST_SECONDS] = 0.0;
        event
    }
    pub(super) fn driving_command(&mut self, command: u32, direction: f64) -> u32 {
        match command {
            0 => {
                if self.values[kart_word::GRIP_MODE] != 0.0 {
                    return 0;
                }
                if self.n(RuntimeField::DriftDecay) <= 0.0 {
                    self.flags[Flag::ActiveDrift as usize] = 1;
                    self.flags[Flag::TriggerPhase as usize] = 1;
                    self.flags[Flag::DriftTailLatch as usize] =
                        if self.n(RuntimeField::LocalForwardSpeed) > 0.0 {
                            1
                        } else {
                            0
                        };
                    // Classic physics and grades 4–5 do not queue an airborne
                    // drift request.
                    if !self.flag(Flag::ContactWorking)
                        && self.values[kart_word::CLASSIC_PHYSICS] == 0.0
                        && self.values[kart_word::AIRBORNE_DRIFT_REQUEST] == 0.0
                    {
                        self.flags[Flag::DelayedDriftRequest as usize] = 1;
                    }
                }
                self.values[kart_word::DRIFT_DIRECTION] = direction;
                16
            }
            1 => {
                if self.values[kart_word::GRIP_MODE] == 0.0 {
                    self.stop_drift();
                }
                0
            }
            2 => {
                self.flags[Flag::ForwardOneShot as usize] = 1;
                self.start_button_boost()
            }
            3 => {
                if self.n(RuntimeField::PhysicsState) < 13.0
                    || self.n(RuntimeField::PhysicsState) > 16.0
                {
                    self.set(RuntimeField::PhysicsState, 0.0);
                    self.set(RuntimeField::StateRemainingMs, 0.0);
                    self.values[kart_word::BOOST_SECONDS] = 0.0;
                }
                0
            }
            4 => {
                if self.values[kart_word::INST_ACCEL_GAUGE_LENGTH] > 0.0
                    && self.n(RuntimeField::InstantGauge)
                        >= self.values[kart_word::INST_ACCEL_GAUGE_MIN_USABLE]
                {
                    self.flags[Flag::InstantAccelerationActive as usize] = 1;
                }
                0
            }
            _ => u32::MAX,
        }
    }
    pub(super) fn instant_wall(&mut self, now: u32) {
        let cooldown = uint(self.values[kart_word::INST_ACCEL_GAUGE_COOLDOWN_TIME]);
        let length = f(self.values[kart_word::INST_ACCEL_GAUGE_LENGTH]);
        if cooldown == 0 || !(length > 0.0) {
            return;
        }
        let anchor = uint(self.n(RuntimeField::InstantWallCollisionAnchorMs));
        if anchor == 0 {
            self.set(
                RuntimeField::InstantWallPreSpeedKmh,
                self.n(RuntimeField::CachedDisplaySpeedKmh),
            );
            return;
        }
        if self.n(RuntimeField::InstantWallCooldownAnchorMs) != 0.0
            || now < anchor.wrapping_add(500)
        {
            return;
        }
        self.set(RuntimeField::InstantWallCollisionAnchorMs, 0.0);
        self.set(RuntimeField::InstantWallCooldownAnchorMs, now as f64);
        if f(self.n(RuntimeField::InstantWallPreSpeedKmh)
            - self.n(RuntimeField::CachedDisplaySpeedKmh))
            < self.values[kart_word::INST_ACCEL_GAUGE_MIN_VEL_LOSS]
        {
            self.set(RuntimeField::InstantWallCooldownAnchorMs, 0.0);
            return;
        }
        let rate = if self.flag(Flag::ChargerEnabled) && self.flag(Flag::ChargerActive) {
            f(self.values[kart_word::CHARGE_INST_ACCEL_GAUGE_BY_WALL]
                + self.values[kart_word::CHARGE_INST_ACCEL_GAUGE_BY_WALL_ADDED])
        } else {
            self.values[kart_word::CHARGE_INST_ACCEL_GAUGE_BY_WALL]
        };
        let charge = f(f(rate) * length);
        if self.values[kart_word::INSTANT_WALL_CHARGE_GRADUAL] != 0.0 {
            self.set(RuntimeField::InstantGaugeRecoveryRate, charge);
            self.set(RuntimeField::InstantGaugeRecoveryRemaining, charge);
            return;
        }
        self.set(
            RuntimeField::InstantGauge,
            f(min(length, f(self.n(RuntimeField::InstantGauge) + charge))),
        );
    }
    pub(super) fn begin_instant_wall(&mut self, now: u32) {
        let cooldown = uint(self.values[kart_word::INST_ACCEL_GAUGE_COOLDOWN_TIME]);
        if cooldown == 0
            || !(self.values[kart_word::INST_ACCEL_GAUGE_LENGTH] > 0.0)
            || !(f(self.n(RuntimeField::CachedDisplaySpeedKmh))
                >= f(self.values[kart_word::INST_ACCEL_GAUGE_MIN_VEL_BOUND]))
            || self.n(RuntimeField::InstantWallCollisionAnchorMs) != 0.0
        {
            return;
        }
        if now <= uint(self.n(RuntimeField::InstantWallCooldownAnchorMs) + cooldown as f64) {
            return;
        }
        self.set(RuntimeField::InstantWallCooldownAnchorMs, 0.0);
        self.set(RuntimeField::InstantWallCollisionAnchorMs, now as f64);
    }
    pub(super) fn begin_wall(&mut self) {
        let cooldown = uint(self.values[kart_word::WALL_COLL_GAUGE_COOLDOWN_TIME]);
        let maximum = f(max(f(self.values[kart_word::DRIFT_MAX_GAUGE]), 1.0));
        let speed = f(self.n(RuntimeField::CachedDisplaySpeedKmh));
        let minimum = f(self.values[kart_word::WALL_COLL_GAUGE_MIN_VEL_BOUND]);
        if cooldown == 0
            || speed.is_nan()
            || minimum.is_nan()
            || speed < minimum
            || maximum == 1.0
            || self.n(RuntimeField::WallCollisionAnchorMs) != 0.0
        {
            return;
        }
        let now = uint(self.n(RuntimeField::CurrentUpdateMs));
        if now <= uint(self.n(RuntimeField::ResetRefillAnchorMs) + cooldown as f64) {
            return;
        }
        self.set(RuntimeField::ResetRefillAnchorMs, 0.0);
        self.set(RuntimeField::WallCollisionAnchorMs, now as f64);
    }
    pub(super) fn wall_refill(&mut self, value: f64) {
        let value = f(value);
        self.set(RuntimeField::ResetRefillInitial, value);
        self.set(RuntimeField::ResetRefillRemaining, value);
    }
    pub(super) fn clear_refill(&mut self) {
        self.set(RuntimeField::ResetRefillInitial, 0.0);
        self.set(RuntimeField::ResetRefillRemaining, 0.0);
    }
    pub(super) fn settle_wall(&mut self, now: u32) {
        if uint(self.values[kart_word::WALL_COLL_GAUGE_COOLDOWN_TIME]) == 0 {
            return;
        }
        let anchor = uint(self.n(RuntimeField::WallCollisionAnchorMs));
        if anchor == 0 {
            self.set(
                RuntimeField::WallCollisionPreSpeedKmh,
                self.n(RuntimeField::CachedDisplaySpeedKmh),
            );
            return;
        }
        if self.n(RuntimeField::ResetRefillAnchorMs) != 0.0 || now < anchor.wrapping_add(500) {
            return;
        }
        self.set(RuntimeField::WallCollisionAnchorMs, 0.0);
        self.set(RuntimeField::ResetRefillAnchorMs, now as f64);
        let loss = f(self.n(RuntimeField::WallCollisionPreSpeedKmh)
            - self.n(RuntimeField::CachedDisplaySpeedKmh));
        let maximum = f(self.values[kart_word::WALL_COLL_GAUGE_MAX_VEL_LOSS]);
        let minimum = f(self.values[kart_word::WALL_COLL_GAUGE_MIN_VEL_LOSS]);
        if loss.is_nan() || minimum.is_nan() {
            self.set(RuntimeField::ResetRefillAnchorMs, 0.0);
            return;
        }
        if loss >= maximum {
            self.wall_refill(f(1.01));
        } else if loss < minimum {
            self.set(RuntimeField::ResetRefillAnchorMs, 0.0);
        } else {
            self.wall_refill(f(f(loss - minimum) / f(maximum - minimum)));
        }
    }
    pub(super) fn refill(&mut self, dt: f64, now: u32) {
        let cooldown = uint(self.values[kart_word::WALL_COLL_GAUGE_COOLDOWN_TIME]);
        if cooldown == 0 || !(self.n(RuntimeField::ResetRefillRemaining) > 0.0) {
            return;
        }
        let anchor = uint(self.n(RuntimeField::ResetRefillAnchorMs));
        if !(now < anchor.wrapping_add(cooldown)) {
            self.clear_refill();
            return;
        }
        let maximum = f(max(self.values[kart_word::DRIFT_MAX_GAUGE], 1.0));
        let charge;
        if !(now < anchor.wrapping_add(500)) {
            charge = f(self.n(RuntimeField::ResetRefillRemaining) * maximum);
            self.clear_refill();
        } else {
            let decrement = f(f(self.n(RuntimeField::ResetRefillInitial) * dt) * 2.0);
            let remaining = self.n(RuntimeField::ResetRefillRemaining);
            if decrement < remaining {
                charge = f(decrement * maximum);
                self.set(RuntimeField::ResetRefillRemaining, f(remaining - decrement));
            } else {
                charge = f(remaining * maximum);
                self.clear_refill();
            }
        }
        self.set(
            RuntimeField::CommittedGauge,
            f(min(
                maximum,
                f(self.n(RuntimeField::CommittedGauge) + charge),
            )),
        );
    }
    pub(super) fn event_gravity(&mut self, now: u32) {
        if self.n(RuntimeField::GravityDivisor) != 1.0
            && self.n(RuntimeField::GravityAnchorMs) == 0.0
        {
            self.set(RuntimeField::GravityAnchorMs, now as f64);
            return;
        }
        if now.wrapping_sub(uint(self.n(RuntimeField::GravityAnchorMs))) > 1000
            && self.n(RuntimeField::GravityDivisor) != 1.0
            && self.values[GROUNDED] != 0.0
        {
            self.set(RuntimeField::GravityDivisor, 1.0);
            self.set(RuntimeField::GravityAnchorMs, 0.0);
        }
    }
    pub(super) fn count_crash(&mut self) {
        if self.flag(Flag::RaceMotionLocked) {
            return;
        }
        let now = uint(self.n(RuntimeField::CurrentUpdateMs));
        if self.n(RuntimeField::ResultCrashAnchorMs) != 4294967295.0
            && now.wrapping_sub(uint(self.n(RuntimeField::ResultCrashAnchorMs))) <= 2000
        {
            return;
        }
        self.set(
            RuntimeField::ResultCrashCount,
            uint(self.n(RuntimeField::ResultCrashCount) + 1.0) as f64,
        );
        self.set(RuntimeField::ResultCrashAnchorMs, now as f64);
    }
    pub(super) fn reset_timer(&mut self, slot: RuntimeField, clear: bool, dt: f64, threshold: f64) {
        if clear {
            self.set(slot, 0.0);
            return;
        }
        let next = f(self.n(slot) + dt);
        if next > threshold {
            self.flags[Flag::AutomaticResetRequest as usize] = 1;
        }
        self.set(slot, next);
    }
    pub(super) fn tachometer_inc(&mut self, full3d: bool) {
        let active = if self.values[kart_word::DRIFT_INFINITE_CHARGE] != 0.0 {
            !self.flag(Flag::RaceMotionLocked)
                && !self.flag(Flag::FullPhysicsBypass)
                && self.n(RuntimeField::CachedDisplaySpeedKmh).trunc() >= 100.0
        } else {
            let maximum = f(max(f(self.values[kart_word::DRIFT_MAX_GAUGE]), 1.0));
            (if self.values[kart_word::SPEED_GAUGE_USES_DRAFT_TICK] != 0.0 {
                uint(self.values[kart_word::DRAFT_TICK]) != 0
            } else {
                f(self.values[kart_word::CHARGE_BOOST_BY_SPEED]) != 0.0
            }) && maximum != 1.0
                && (full3d || self.flag(Flag::ContactWorking))
                && self.n(RuntimeField::PhysicsState) == 0.0
                && !self.flag(Flag::DriftGaugeWindow)
                && f(self.n(RuntimeField::CachedDisplaySpeedKmh))
                    >= f(self.values[kart_word::AUTO_CHARGE_LOW_SPEED])
        };
        self.flags[Flag::TachometerIncGauge as usize] = if active { 1 } else { 0 };
    }
    pub(super) fn activate_charger(&mut self) {
        let capacity = uint(self.values[kart_word::CHARGER_SYSTEM_BOOSTER_USE_COUNT]);
        if !self.flag(Flag::ChargerEnabled)
            || capacity == 0
            || self.n(RuntimeField::ChargerBoosterUses) == 0.0
            || (self.n(RuntimeField::ChargerBoosterUses) / capacity as f64).trunc()
                <= self.n(RuntimeField::ChargerActivations)
            || self.n(RuntimeField::ChargerExpiryMs) > self.n(RuntimeField::CurrentUpdateMs)
            || self.flag(Flag::ChargerActive)
            || self.n(RuntimeField::ChargerPendingUses) != capacity as f64
        {
            return;
        }
        self.flags[Flag::ChargerActive as usize] = 1;
        self.set(
            RuntimeField::ChargerActivations,
            self.n(RuntimeField::ChargerActivations) + 1.0,
        );
        self.set(RuntimeField::ChargerPendingUses, 0.0);
        let duration = max(
            1.0,
            f(f(self.values[kart_word::CHARGER_SYSTEM_USE_TIME])
                * self.n(RuntimeField::ChargerDurationScale)),
        )
        .trunc();
        let duration = if self.mode[mode_word::POLICY_ENABLED] != 0.
            && self.mode[mode_word::BOOST_POLICY] == 3.
        {
            (duration * 1.5).trunc()
        } else {
            duration
        };
        self.set(
            RuntimeField::ChargerExpiryMs,
            uint(self.n(RuntimeField::CurrentUpdateMs) + duration) as f64,
        );
    }
    pub(super) fn charger_expiry(&mut self, time: f64) {
        if self.n(RuntimeField::ChargerExpiryMs) == 0.0
            || !self.flag(Flag::ChargerActive)
            || !self.flag(Flag::ChargerEnabled)
            || time <= self.n(RuntimeField::ChargerExpiryMs)
        {
            return;
        }
        self.flags[Flag::ChargerActive as usize] = 0;
        self.set(RuntimeField::ChargerExpiryMs, 0.0);
        self.set(RuntimeField::ChargerPendingUses, 0.0);
    }
    pub(super) fn clear_dual(&mut self, state: f64) {
        self.set(RuntimeField::DualBoosterState, state);
        if self.n(RuntimeField::DualBoosterMode) == 1.0 {
            self.set(RuntimeField::DualBoosterMode, 0.0);
        }
    }
    pub(super) fn refresh_dual(&mut self) -> bool {
        if self.values[kart_word::DUAL_BOOSTER_ENABLED] == 0.0 {
            self.set(RuntimeField::DualReadyRemainingMs, 0.0);
            return false;
        }
        // C+90 lets grades 7–9 rearm after a speed recovery instead of locking.
        if self.flag(Flag::DualActiveSpeedLocked)
            && self.values[kart_word::DUAL_BOOSTER_SPEED_RECOVERY_REARM] == 0.0
            && (self.n(RuntimeField::PhysicsState) == 3.0
                || self.n(RuntimeField::PhysicsState) == 4.0)
        {
            self.set(RuntimeField::DualBoosterState, 4.0);
            self.set(RuntimeField::DualBoosterMode, 0.0);
            self.set(RuntimeField::DualReadyRemainingMs, 0.0);
            return false;
        }
        let team = self.n(RuntimeField::PhysicsState) == 4.0;
        if self.n(RuntimeField::PhysicsState) != 3.0 && !team {
            self.set(RuntimeField::DualReadyRemainingMs, 0.0);
            self.clear_dual(if self.n(RuntimeField::PhysicsState) == 0.0 {
                0.0
            } else {
                1.0
            });
            return false;
        }
        let duration = max(
            0.0,
            if team {
                self.values[kart_word::TEAM_BOOSTER_TIME]
            } else {
                self.values[kart_word::NORMAL_BOOSTER_TIME]
            }
            .trunc(),
        );
        let elapsed = duration - self.n(RuntimeField::StateRemainingMs);
        let ratio = f(f(duration) / 100.0);
        let minimum = f(ratio * f(self.values[kart_word::DUAL_BOOSTER_TICK_MIN])).trunc();
        let maximum = f(ratio * f(self.values[kart_word::DUAL_BOOSTER_TICK_MAX])).trunc();
        let state = if elapsed > maximum + 50.0 {
            3.0
        } else if elapsed < minimum {
            2.0
        } else if f(self.values[kart_word::DUAL_TRANS_LOW_SPEED])
            > self.n(RuntimeField::CachedDisplaySpeedKmh)
        {
            4.0
        } else if self.n(RuntimeField::DualBoosterState) == 6.0 {
            6.0
        } else if self.values[kart_word::BOOSTER_HELD] != 0.0 {
            8.0
        } else if self.values[kart_word::DUAL_BOOST_AUTO] != 0.0 {
            7.0
        } else {
            8.0
        };
        self.set(RuntimeField::DualBoosterState, state);
        if state < 6.0 {
            self.set(RuntimeField::DualReadyRemainingMs, 0.0);
            self.clear_dual(state);
            return false;
        }
        self.set(RuntimeField::DualBoosterMode, 1.0);
        self.set(
            RuntimeField::DualReadyRemainingMs,
            max(0.0, maximum - elapsed),
        );
        self.values[kart_word::DUAL_REMAINING] = maximum - elapsed;
        true
    }
    pub(super) fn arm_dual(&mut self) {
        if (self.n(RuntimeField::PhysicsState) == 3.0 || self.n(RuntimeField::PhysicsState) == 4.0)
            && self.refresh_dual()
        {
            self.set(RuntimeField::DualBoosterState, 6.0);
        }
    }
    pub(super) fn update_dual(&mut self) {
        if self.n(RuntimeField::PhysicsState) == 10.0 {
            if f(self.values[kart_word::DUAL_TRANS_LOW_SPEED])
                > self.n(RuntimeField::CachedDisplaySpeedKmh)
            {
                self.set(
                    RuntimeField::PhysicsState,
                    if self.flag(Flag::DualBoosterTeam) {
                        4.0
                    } else {
                        3.0
                    },
                );
                self.set(RuntimeField::DualBoosterState, 4.0);
                self.set(RuntimeField::DualBoosterMode, 0.0);
                self.set(RuntimeField::DualReadyRemainingMs, 0.0);
                self.flags[Flag::DualActiveSpeedLocked as usize] = 1;
                return;
            }
            self.set(RuntimeField::DualBoosterMode, 3.0);
            self.set(RuntimeField::DualReadyRemainingMs, 0.0);
            return;
        }
        if self.refresh_dual() {
            if self.values[kart_word::BOOSTER_HELD] != 2.0
                && self.values[kart_word::DUAL_BOOST_AUTO_ARM] != 0.0
            {
                self.set(RuntimeField::DualBoosterState, 6.0);
            }
            if self.n(RuntimeField::DualBoosterState) == 6.0
                && !(self.values[kart_word::DUAL_REMAINING] > 0.0)
            {
                self.flags[Flag::DualBoosterTeam as usize] =
                    if self.n(RuntimeField::PhysicsState) == 4.0 {
                        1
                    } else {
                        0
                    };
                self.set(RuntimeField::PhysicsState, 10.0);
                self.set(RuntimeField::DualBoosterState, 5.0);
                self.set(RuntimeField::DualBoosterMode, 3.0);
                self.set(RuntimeField::DualReadyRemainingMs, 0.0);
            }
        }
    }
    pub(super) fn convert_team_slots(&mut self, time: f64, disable: bool) {
        let count = self.values[kart_word::SPEED_SLOT_COUNT] as usize;
        let mut converted = false;
        for i in 0..count {
            if self.values[kart_word::SPEED_SLOTS + i] == 6.0 {
                self.values[kart_word::SPEED_SLOTS + i] = 14.0;
                if disable {
                    self.values[kart_word::SLOT_DISABLED + i] = 1.0;
                }
                converted = true;
            }
        }
        if converted {
            self.recount_boosters();
        }
        let legacy_duration = self.values[kart_word::LEGACY_TEAM_SLOT_LOCK_MS];
        if disable && (converted || legacy_duration > 0. && count > 0) {
            let duration = if legacy_duration > 0. {
                legacy_duration
            } else {
                1000.
            };
            self.set(RuntimeField::TeamSlotWindowEndMs, time + duration);
        }
    }
    // The queue is an explicit command side channel. Return append/pop commands;
    // all gauge arithmetic, slot conversion and flags remain native.
    pub(super) fn team_gauge(&mut self, time: f64) -> u32 {
        if self.values[kart_word::TEAM_BOOSTER] == 0.0 {
            return 0;
        }
        let grip = self.values[kart_word::GRIP_MODE] != 0.0;
        if self.values[kart_word::TEAM_BOOSTER_DIRECT] != 0.0 {
            self.convert_team_slots(time, false);
            if !grip {
                return 0;
            }
        }
        if grip && self.values[kart_word::TEAM_BOOSTER_DIRECT] == 0.0 {
            self.convert_team_slots(time, false);
        }
        let mut commands = 0;
        let mut length = self.values[kart_word::TEAM_QUEUE_COUNT];
        let mut target = self.values[kart_word::TEAM_QUEUE_FRONT];
        let charge = self.n(RuntimeField::TeamGaugeCharge);
        if charge > 0.0 && self.values[kart_word::EXTERNAL_TEAM_GAUGE] == 0.0 && !grip {
            let next = min(
                1.0,
                f(f(charge / 8000.0) + self.n(RuntimeField::TeamGaugeValue)),
            );
            self.values[kart_word::TEAM_QUEUE_APPEND] = next;
            commands |= 2;
            self.set(RuntimeField::TeamGaugeCharge, 0.0);
            if length == 0.0 {
                target = next;
            }
            length += 1.0;
        }
        if length == 0.0 {
            return commands;
        }
        if self.n(RuntimeField::TeamGaugeTickMs) < 0.0 {
            self.set(RuntimeField::TeamGaugeTickMs, time);
            return commands;
        }
        let delta = f(f(f(time - self.n(RuntimeField::TeamGaugeTickMs)) / 1000.0) * f(0.1));
        let next = f(self.n(RuntimeField::TeamGaugeValue) + delta);
        if target >= next {
            self.set(RuntimeField::TeamGaugeValue, next);
            return commands;
        }
        self.set(RuntimeField::TeamGaugeValue, target);
        self.set(RuntimeField::TeamGaugeTickMs, -1.0);
        commands |= 1;
        if target >= 1.0 {
            self.flags[Flag::TeamGaugeFullPending as usize] = 1;
            self.set(RuntimeField::TeamGaugeSettledAtMs, uint(time) as f64);
            self.convert_team_slots(time, true);
            self.set(RuntimeField::TeamGaugeValue, 0.0);
        }
        commands
    }
    pub(super) fn team_slot_window(&mut self, time: f64) {
        let end = self.n(RuntimeField::TeamSlotWindowEndMs);
        if end == 0. {
            return;
        }
        let legacy_duration = self.values[kart_word::LEGACY_TEAM_SLOT_LOCK_MS];
        // The classic team-slot window subtracts unsigned millisecond clocks
        // and keeps the slot locked through equality with the duration.
        let locked = if legacy_duration > 0. {
            uint(time).wrapping_sub(uint(end - legacy_duration)) <= uint(legacy_duration)
        } else {
            time < end
        };
        if locked {
            return;
        }
        self.set(RuntimeField::TeamSlotWindowEndMs, 0.0);
        for i in 0..self.values[kart_word::SPEED_SLOT_COUNT] as usize {
            self.values[kart_word::SLOT_DISABLED + i] = 0.0;
        }
    }
    pub(super) fn mode_inventory(&mut self) -> bool {
        if self.mode[mode_word::POLICY_ENABLED] != 0.
            && self.mode[mode_word::FORCED_ANGULAR_MODE] != 0.
        {
            return false;
        }
        let maximum = f(max(self.values[kart_word::DRIFT_MAX_GAUGE], 1.0));
        if self.n(RuntimeField::CommittedGauge) != maximum
            || (self.values[kart_word::DRIFT_INFINITE_CHARGE] != 0.0
                && self.flag(Flag::DriftGaugeWindow))
        {
            return false;
        }
        if let Some(charge) = self.drift_infinite.as_mut() {
            charge.clear();
        }
        self.set(
            RuntimeField::TachometerMainDrainAtMs,
            uint(self.n(RuntimeField::CurrentUpdateMs)) as f64,
        );
        self.clear_refill();
        self.set(
            RuntimeField::CommittedGauge,
            f(self.n(RuntimeField::CommittedGauge) - maximum),
        );
        let count = self.values[kart_word::SPEED_SLOT_COUNT] as usize;
        for i in 0..count {
            if self.values[kart_word::SPEED_SLOTS + i] == -1.0 {
                self.values[kart_word::SPEED_SLOTS + i] = if self.mode[mode_word::POLICY_ENABLED]
                    != 0.
                    && self.mode[mode_word::MODE_GAUGE_FACTOR] == 5.
                {
                    5.
                } else {
                    6.
                };
                break;
            }
        }
        self.recount_boosters();
        true
    }
    /// KartControls.startItemBoost: SuperShield49f9e1 guards state/forward;
    /// Siren4a039b requests the same 3000ms boost directly.
    pub(super) fn item_boost(&mut self, siren: bool, forward: f64) -> u32 {
        let state = self.n(RuntimeField::PhysicsState);
        if self.flag(Flag::RaceMotionLocked)
            || self.flag(Flag::FullPhysicsBypass)
            || !siren && (![0.0, 18.0].contains(&state) || !(forward > 0.0))
        {
            return 0;
        }
        self.values[kart_word::BOOST_DURATION] = 3000.0;
        self.set(RuntimeField::PhysicsState, 3.0);
        self.flags[Flag::DualActiveSpeedLocked as usize] = 0;
        self.set(RuntimeField::StateRemainingMs, 3000.0);
        self.values[kart_word::BOOST_SECONDS] = 3.0;
        1
    }
    pub(super) fn normal_booster_with_charger(&mut self, held: bool) -> u32 {
        let started = self.normal_booster(held);
        if started != 0 && !self.flag(Flag::RaceMotionLocked) {
            self.activate_charger();
        }
        started
    }
    pub(super) fn publish_gauge(&mut self) {
        self.values[kart_word::GAUGE_RATIO] = self.gauge_ratio();
        self.values[kart_word::DRIFT_ENERGY] = self.n(RuntimeField::PendingGauge);
    }
    pub(super) fn apply_pair_impulse(&mut self, strength: f64, angular: bool) {
        let linear = v(&self.values, kart_word::NORMAL);
        plus(&mut self.values, VELOCITY, linear);
        if angular {
            let impulse = v(&self.values, kart_word::CONTACT_MOTION);
            plus(&mut self.values, ANGULAR, impulse);
            self.flags[Flag::CollisionMotionHit as usize] = 1;
            let motion = max(self.n(RuntimeField::CollisionMotionStrength), strength);
            let audio = max(self.n(RuntimeField::CollisionAudioStrength), strength);
            self.set(RuntimeField::CollisionMotionStrength, motion);
            self.set(RuntimeField::CollisionAudioStrength, audio);
        }
    }
}

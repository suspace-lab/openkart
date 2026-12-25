//! Scenario driving, hit reactions, and road recovery.
use super::*;

impl Actor {
    pub(super) fn pose(&self) -> ([f64; 3], [[f64; 3]; 3]) {
        let state = &self.shared.state;
        (
            state.position.values(),
            std::array::from_fn(|i| axis(&state.matrix, i).values()),
        )
    }

    pub(super) fn boosted(&self, time: u32) -> bool {
        self.boost
            .is_some_and(|b| time.saturating_sub(b.started) <= b.duration)
    }
    pub(super) fn start_boost(&mut self, time: u32, duration: u32) {
        self.boost = Some(Boost {
            started: time,
            duration,
        });
    }
    pub(super) fn cancel_boost(&mut self) {
        self.boost = None;
        if self.shared.state.status == 3 {
            self.shared.state.status = 0;
        }
    }
    pub(super) fn item_active(&self) -> bool {
        self.effect.is_none() && self.last.unwrap_or_default() >= self.stun_until
    }

    pub(super) fn item_basis(&self, time: u32, current: Option<[f64; 16]>) -> Option<[f64; 16]> {
        let basis = current.or(self.affect_basis);
        if time >= self.shrink_until {
            return basis;
        }
        let mut scaled = basis.unwrap_or_else(|| {
            openkart_resources::affine_math::wide(openkart_resources::affine_math::ID)
        });
        for column in scaled[..12].chunks_exact_mut(4) {
            for axis in &mut column[..3] {
                *axis *= 0.5;
            }
        }
        Some(scaled)
    }

    pub(super) fn force_zone_speed_delta(&mut self, dt: f64, now: u32) -> f64 {
        let Some((at, until, force)) = self.force_zone else {
            return 0.;
        };
        let end = now as f64;
        let seconds = (end.min(until) - (end - dt * 1000.).max(at)).max(0.) / 1000.;
        if end >= until {
            self.force_zone = None;
        }
        let forward = axis(&self.shared.state.matrix, 1).scale(-1.);
        // Scenario motion is constrained to the route. Apply the component
        // along its travel direction using the same cached force as the kart.
        f(force.dot(forward) / self.source.mass * seconds)
    }
    fn remove_speed_effects(&mut self, remove: impl Fn(SpeedSource, u32) -> bool) {
        let mut reset = false;
        self.speed_effects.retain(|&(source, until)| {
            if remove(source, until) {
                reset |= matches!(source, SpeedSource::RouteLimit { .. });
                false
            } else {
                true
            }
        });
        // Each ending cast restores the original limit. Keep other deadlines:
        // their later resets still apply to hits received in the meantime.
        if reset {
            self.route_limit = None;
            self.route_limit_changed = true;
        }
    }

    pub(super) fn clear_speed_item(&mut self, item: u32) {
        self.remove_speed_effects(|source, _| source.item() == Some(item));
        if item == 3 {
            // EMP also released the no-motion stop when both shared a clock.
            self.fallback_stop_until = 0;
        }
    }

    pub(super) fn apply_speed_effect(&mut self, source: SpeedSource, now: u32, until: u32) {
        if until <= now {
            return;
        }
        self.remove_speed_effects(|_, end| now >= end);
        if source.item() == Some(112) {
            self.shrink_until = self.shrink_until.max(until);
        }
        let caps_route = matches!(source, SpeedSource::RouteLimit { .. });
        if let Some((_, end)) = self
            .speed_effects
            .iter_mut()
            .find(|(key, _)| *key == source)
        {
            *end = match source {
                SpeedSource::RouteLimit { .. } | SpeedSource::PauseAcceleration { .. } => {
                    (*end).max(until)
                }
                _ => until,
            };
            return;
        }
        if caps_route {
            self.route_limit = Some(f(self.route_limit.unwrap_or(self.source.speed) * 0.5));
            self.route_limit_changed = true;
        }
        self.speed_effects.push((source, until));
    }

    /// Update distance scaling and return the acceleration available this step.
    pub(super) fn update_speed_effects(&mut self, dt: f64, now: u32) -> f64 {
        self.remove_speed_effects(|_, end| now >= end);
        if !self.source.ex {
            return self.source.accel;
        }
        let mut accel = self.source.accel;
        let mut count = 0;
        for (source, _) in &self.speed_effects {
            match source {
                // GoAiKart +0x634 gates both propulsion and drag recovery
                // until the last AffectSub on this driver ends.
                SpeedSource::PauseAcceleration { .. } => accel = 0.,
                SpeedSource::RouteLimit { .. } => {}
                SpeedSource::Drag { .. } | SpeedSource::Contact | SpeedSource::AreaUfo => {
                    count += 1
                }
            }
        }
        let target = f(0.5f64.powi(count));
        let factor = &mut self.shared.state.acceleration_eased_factor;
        *factor = if *factor > target {
            target
        } else {
            target.min(f(*factor + accel / 80. * dt))
        };
        accel
    }
    pub(super) fn update_affect(
        &mut self,
        now: u32,
        sample: impl FnOnce(u32, u32, f64) -> Result<[f64; 16]>,
    ) -> Result<bool> {
        if let Some(effect) = self.effect.as_ref().filter(|e| now < e.until) {
            self.last = Some(now);
            self.shared.state.speed = 0.;
            self.shared.state.velocity = V::default();
            let sample = sample(
                effect.scene,
                effect.node,
                f64::from(now.saturating_sub(effect.at)),
            )?;
            self.affect_basis = Some(sample);
            self.affect_seen = true;
            if !effect.banana {
                let mut position = [0.; 3];
                for r in 0..3 {
                    position[r] = effect.anchor[r] * sample[12]
                        + effect.anchor[4 + r] * sample[13]
                        + effect.anchor[8 + r] * sample[14]
                        + effect.anchor[12 + r];
                }
                self.shared.state.position = V::read(&position);
            }
            self.stuck = Some(now);
            self.stuck_position = self.shared.state.position;
            return Ok(true);
        }
        if let Some(effect) = self.effect.take() {
            self.affect_basis = None;
            if effect.fall {
                // Continue with route gravity from the last authored height.
                self.fall_speed = 0.;
            } else if !effect.banana {
                self.shared.state.position = V::read(&effect.anchor[12..15]);
                self.previous = self.shared.state.position.course();
            }
        }
        Ok(false)
    }
    pub(super) fn stopped_by_item(&self, now: u32) -> bool {
        now < self.stun_until || now < self.fallback_stop_until && self.speed_effects.is_empty()
    }

    pub(super) fn update<K: core::Kernel>(
        &mut self,
        config: &Configuration,
        w: &mut Environment<'_, K>,
        index: usize,
        now: u32,
        base: u32,
        stop: bool,
    ) -> Result<()> {
        if self.stopped_by_item(now) {
            self.stuck = Some(now);
            self.stuck_position = self.shared.state.position;
            self.last = Some(now);
            self.shared.state.speed = 0.;
            self.shared.state.velocity = V::default();
            return Ok(());
        }
        let pull = self.pull.take();
        self.shared.state.force_stop |=
            stop || self.shared.route_with(w)?[1] > config.total_laps as f64;
        self.previous = self.shared.state.position.course();
        if (now as f64) < base as f64 - self.source.start_tick as f64 {
            self.last = Some(now);
            return Ok(());
        }
        if self.source.ex && self.ex_started_at.is_none() {
            // The first eligible update starts this car's clock, even after a countdown.
            self.ex_started_at = Some(now);
            self.last = Some(now);
            self.shared.state.status = 1;
        }
        if self.update_affect(now, |scene, node, elapsed| {
            w.kernel.scene_sample_authored_motion(scene, node, elapsed)
        })? {
            return Ok(());
        }
        let dt = f(f(now as f64 - self.last.unwrap_or(now) as f64) * f(0.001));
        self.last = Some(now);
        if matches!(self.recovery, Some(Recovery::Pending)) {
            // The first recovery update starts the Ex clock.
            self.recovery = Some(Recovery::Waiting(now));
        }
        if let Some(Recovery::Waiting(at)) = self.recovery {
            self.shared.state.speed = 0.;
            self.shared.state.velocity = V::default();
            if now.saturating_sub(at) <= 500 {
                return Ok(());
            }
            self.relocate(config, w)?;
            self.stuck = Some(now);
            self.stuck_position = self.shared.state.position;
            if !self.source.ex {
                self.recovery = None;
                return Ok(());
            }
            self.recovery = Some(Recovery::Relocated(at));
        }
        // Ex relocation, driving and contact have separate deadlines on one clock.
        if let Some(Recovery::Relocated(at)) = self.recovery {
            let elapsed = now.saturating_sub(at);
            if elapsed <= 1000 {
                return Ok(());
            }
            if elapsed > 3000 {
                self.recovery = None;
            }
        }
        self.drive(config, w, index, dt, now, pull)?;
        if !self.shared.state.force_stop && self.recovery.is_none() {
            let at = *self.stuck.get_or_insert(now);
            if w.driving_ray(self.shared.state.position, 1., -12.)?
                .is_none()
                && self.shared.state.speed < 3.
                || now as f64 - at as f64 > 3000.
                    && self.shared.state.position.sub(self.stuck_position).length() < 2.
            {
                self.recovery = Some(if self.source.ex {
                    Recovery::Pending
                } else {
                    Recovery::Waiting(now)
                });
                self.shared.state.speed = 0.;
            }
            if now as f64 - at as f64 > 3000. {
                self.stuck = Some(now);
                self.stuck_position = self.shared.state.position;
            }
        }
        Ok(())
    }

    fn ex_speed(&self, acceleration: f64, dt: f64) -> f64 {
        let state = &self.shared.state;
        let base = f(self.source.speed);
        let delta = f(f(acceleration) * dt);
        let (cap, gain) = match (state.status, self.boost.is_some()) {
            (1, _) => (f(1.8), 2.),
            (2, true) => (f(1.2), f(1.3)),
            (_, true) => (1.5, f(1.3)),
            (_, false) => return f(state.speed + delta).min(base),
        };
        // Boost caps stop further acceleration without braking the kart.
        let limit = f(base * cap);
        if state.speed >= limit {
            return state.speed;
        }
        f(state.speed + f(delta * gain)).min(limit)
    }

    fn drive_ex<K: core::Kernel>(
        &mut self,
        config: &Configuration,
        w: &mut Environment<'_, K>,
        dt: f64,
        now: u32,
        speed_delta: f64,
    ) -> Result<()> {
        let stop = self.shared.state.force_stop;
        let distance = if stop {
            let s = &mut self.shared.state;
            s.speed = f(s.speed - f(f(self.source.accel) * dt)).max(0.);
            f(s.speed * dt)
        } else {
            if self.shared.state.status == 1
                && self
                    .ex_started_at
                    .is_some_and(|at| now.wrapping_sub(at) >= 2000)
            {
                self.shared.state.status = 0;
            }
            let hit = w.driving_ray(self.shared.state.position, 1., -12.)?;
            self.shared.state.grounded = hit.is_some();
            let rail = route_tag(config, &self.shared, w)?.contains("rail");
            if self
                .shared
                .surface(now, hit.as_ref().map(|h| h.surface), rail, w)?
            {
                self.cancel_boost();
            }
            let acceleration = self.update_speed_effects(dt, now);
            self.shared.state.speed = f(self.ex_speed(acceleration, dt) + speed_delta).max(0.);
            self.shared.distance(dt, self.ex_contact_factor(now))
        };

        // Normal updates still sample the route, steering and contacts at zero distance.
        let advance = !stop || self.shared.state.speed > 0.;
        if advance {
            self.shared.state.previous_position = self.previous.ai();
            if self
                .shared
                .move_path(&config.paths[self.shared.path], w, distance, dt, now)?
            {
                self.contact = None;
            }
        }
        // A booster is consumed by this step before its deadline is checked.
        if self.boost.is_some() {
            self.shared.state.status = 3;
            self.shared.state.surface_factor = 1.;
            if !self.boosted(now) {
                self.cancel_boost();
            }
        }
        self.path_position = self.shared.state.position;
        if advance {
            self.tick_contact(now);
            if let Some(contact) = self.contact {
                let forward = axis(&self.shared.state.matrix, 1).scale(-1.);
                self.shared.state.position =
                    self.shared.state.position.add(contact.ex_push(forward, dt));
            }
        }
        Ok(())
    }

    fn drive<K: core::Kernel>(
        &mut self,
        config: &Configuration,
        w: &mut Environment<'_, K>,
        index: usize,
        dt: f64,
        now: u32,
        pull: Option<V>,
    ) -> Result<()> {
        // Route and spline drivers integrate the longitudinal force only,
        // just like their force-zone reactions. Never replace cruising speed.
        let pull = pull
            .filter(|_| !self.shared.state.force_stop)
            .map_or(0., |force| {
                f(
                    force.dot(axis(&self.shared.state.matrix, 1).scale(-1.)) / self.source.mass
                        * dt,
                )
            });
        let speed_delta = self.force_zone_speed_delta(dt, now) + pull;
        if self.source.ex {
            return self.drive_ex(config, w, dt, now, speed_delta);
        }

        self.update_speed_effects(dt, now);
        let limit = self.route_limit.unwrap_or(self.source.speed);
        let maximum = f(limit * if self.boosted(now) { 1.5 } else { 1. });
        let base_delta = f(self.source.accel * dt);
        self.tick_contact(now);
        // GoScenarioAiKart consumes the pending clamp only on overspeed.
        // A booster stays active and can accelerate again on the next tick.
        self.shared.state.speed = if self.shared.state.force_stop {
            f(self.shared.state.speed - f(base_delta * 4.)).max(0.)
        } else if self.route_limit_changed && self.shared.state.speed > limit {
            self.route_limit_changed = false;
            limit
        } else {
            f(self.shared.state.speed + base_delta).min(maximum)
        };
        if speed_delta != 0. {
            self.shared.state.speed = f(self.shared.state.speed + speed_delta).max(0.);
        }
        if self.shared.state.speed > 0. && dt > 0. {
            let mut distance = f(self.shared.state.speed * dt);
            if self.contact.is_some() && !self.shared.state.force_stop {
                distance = f(distance * 0.5);
            }
            self.move_route(w, index, distance, dt, now)?;
        }
        if !config.school_team() && route_tag(config, &self.shared, w)? == format!("boostAI{index}")
        {
            self.start_boost(now, 3000)
        }
        Ok(())
    }
    fn move_route<K: core::Kernel>(
        &mut self,
        w: &mut Environment<'_, K>,
        index: usize,
        distance: f64,
        dt: f64,
        now: u32,
    ) -> Result<()> {
        let sample = w
            .route_sample(self.shared.actor, 20., 0)?
            .ok_or("Scenario missing lookahead")?;
        let direction = V::read(&sample[3..]).ai();
        let backward = direction.scale(-1.);
        let right = backward.cross(V::new(0., 0., 1.)).unit();
        let up = right.cross(backward);
        self.shared.state.matrix = basis(right, backward, up);
        let target = V::read(&sample).ai().add(right.scale(slot(index)));
        let delta = target
            .sub(self.shared.state.position)
            .scale(f(distance / 20.));
        let mut proposed = self
            .shared
            .state
            .position
            .add(delta)
            .add(self.contact.map_or_else(V::default, |c| c.route_push(now)));
        let origin = proposed.add(V::new(0., 0., 4.)).course();
        let ground_direction = V::new(0., -100., 0.);
        let hit = w.road_ray(origin, ground_direction)?;
        if let Some(hit) = &hit {
            proposed = origin.add(ground_direction.scale(hit.fraction)).ai();
        }
        if self.shared.state.position.z > proposed.z {
            self.fall_speed = f(self.fall_speed + f(dt * 40.));
            proposed.z = proposed
                .z
                .max(f(self.shared.state.position.z - f(dt * self.fall_speed)))
        } else {
            self.fall_speed = 0.
        }
        self.shared.state.velocity = direction.unit().scale(f(
            self.shared.state.speed * if self.contact.is_none() { 1. } else { 0.5 }
        ));
        self.shared.state.grounded = hit.is_some();
        let (roads, obstacles) = w.contacts(&self.shared, proposed, &self.shared.state.matrix)?;
        let collision = shared::resolve(
            &self.shared.state,
            self.shared.state.velocity,
            direction,
            &roads,
            &obstacles,
        );
        self.shared.state.position = proposed.add(collision.displacement);
        if collision.hard {
            self.shared.state.speed = 0.;
            self.shared.state.velocity = V::default()
        }
        Ok(())
    }
    pub(super) fn course(
        &mut self,
        config: &Configuration,
        now: u32,
        w: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<()> {
        let current = self.shared.state.position.course();
        let job = w.route_begin(self.shared.actor, self.previous.values(), current.values())?;
        loop {
            let section = match w.route_step(job) {
                Ok(core::route::RouteStep::Complete) => break,
                Ok(core::route::RouteStep::Transition { section }) => section,
                Err(_) => {
                    let _ = w.route_cancel(job);
                    return Err("Scenario course rejected");
                }
            };
            let surface = w.route_section(section)?;
            let Some(tag) = config.surfaces.get(surface).map(String::as_str) else {
                let _ = w.route_cancel(job);
                return Err("Scenario route surface binding missing");
            };
            // The teammate's boost can start even during countdown.
            if config.school_team()
                && self.shared.actor == 1
                && tag
                    .strip_prefix("event:")
                    .unwrap_or(tag)
                    .starts_with("boostAI")
            {
                self.start_boost(now, 3000);
            }
        }
        Ok(())
    }
    fn relocate<K: core::Kernel>(
        &mut self,
        config: &Configuration,
        w: &mut Environment<'_, K>,
    ) -> Result<()> {
        if self.source.ex {
            self.shared
                .relocate_selected(&config.paths[self.shared.path], w, config.total_laps)?;
            self.path_position = self.shared.state.position;
        } else {
            let frame = w.route_relocate(self.shared.actor)?;
            let forward = V::read(&frame[3..]).ai();
            let up = V::read(&frame[6..]).ai();
            self.shared.state.position = V::read(&frame).ai();
            self.shared.state.matrix = basis(forward.cross(up).scale(-1.), forward.scale(-1.), up);
        }
        self.previous = self.shared.state.position.course();
        self.contact = None;
        self.shared.state.velocity = V::default();
        Ok(())
    }
}

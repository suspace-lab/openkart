//! Scenario driving, hit reactions, and road recovery.
use super::*;

impl Actor {
    pub(super) fn boosted(&self, time: u32) -> bool {
        self.boost
            .is_some_and(|at| time.saturating_sub(at) <= self.boost_ms)
    }
    pub(super) fn start_boost(&mut self, time: u32, duration: u32) {
        self.boost = Some(time);
        self.boost_ms = duration;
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
        if matches!(item, 3 | 26) {
            self.slow_until = self
                .speed_effects
                .iter()
                .filter(|(source, _)| matches!(source.item(), Some(3 | 26)))
                .map(|(_, end)| *end)
                .max()
                .unwrap_or(0);
        }
    }

    pub(super) fn apply_speed_effect(&mut self, source: SpeedSource, now: u32, until: u32) {
        if until <= now {
            return;
        }
        self.remove_speed_effects(|_, end| now >= end);
        match source.item() {
            Some(112) => self.shrink_until = self.shrink_until.max(until),
            Some(3 | 26) => self.slow_until = self.slow_until.max(until),
            _ => {}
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
        self.item_factor = if self.item_factor > target {
            target
        } else {
            target.min(f(self.item_factor + accel / 80. * dt))
        };
        accel
    }
    fn offset(&self, dt: f64, now: u32) -> V {
        let Some(at) = self.contact else {
            return V::default();
        };
        let elapsed = now as f64 - at as f64;
        if elapsed > 500. {
            return V::default();
        }
        let shape = f(f(-f(elapsed * elapsed) / 62500.) + f(elapsed / 125.));
        self.contact_direction
            .scale(f(f(f(self.contact_strength / 150.) * shape) * dt))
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
    pub(super) fn update<K: core::Kernel>(
        &mut self,
        config: &Configuration,
        w: &ScenarioWorld<'_, K>,
        index: usize,
        now: u32,
        base: u32,
        stop: bool,
    ) -> Result<()> {
        let pull = self.pull.take();
        self.shared.state.force_stop |=
            stop || self.shared.route_with(w)?[1] > config.total_laps as f64;
        self.previous = self.shared.state.position.course();
        if (now as f64) < base as f64 - self.source.start_tick as f64 {
            self.last = Some(now);
            return Ok(());
        }
        if self.update_affect(now, |scene, node, elapsed| {
            w.scene_sample_authored_motion(scene, node, elapsed)
        })? {
            return Ok(());
        }
        let dt = f(f(now as f64 - self.last.unwrap_or(now) as f64) * f(0.001));
        self.last = Some(now);
        if let Some(at) = self.recovery {
            self.shared.state.speed = 0.;
            self.shared.state.velocity = V::default();
            if now as f64 - at as f64 > 500. {
                self.relocate(config, w)?;
                self.recovery = None;
                self.stuck = Some(now);
                self.stuck_position = self.shared.state.position
            }
            return Ok(());
        }
        self.drive(config, w, index, dt, now, pull)?;
        if !self.shared.state.force_stop {
            let at = *self.stuck.get_or_insert(now);
            if w.ray(self.shared.state.position, 1., -12., false)?
                .is_none()
                && self.shared.state.speed < 3.
                || now as f64 - at as f64 > 3000.
                    && self.shared.state.position.sub(self.stuck_position).length() < 2.
            {
                self.recovery = Some(now);
                self.shared.state.speed = 0.;
            }
            if now as f64 - at as f64 > 3000. {
                self.stuck = Some(now);
                self.stuck_position = self.shared.state.position;
            }
        }
        Ok(())
    }
    fn drive<K: core::Kernel>(
        &mut self,
        config: &Configuration,
        w: &ScenarioWorld<'_, K>,
        index: usize,
        dt: f64,
        now: u32,
        pull: Option<V>,
    ) -> Result<()> {
        if self.contact.is_some_and(|at| now as f64 - at as f64 > 500.) {
            self.contact = None
        }
        let boosted = self.boosted(now);
        let acceleration = self.update_speed_effects(dt, now);
        let item_factor = self.item_factor;
        let limit = self.route_limit.unwrap_or(self.source.speed);
        let maximum = f(limit
            * if boosted {
                if self.source.ex {
                    2.
                } else {
                    f(1.5)
                }
            } else {
                1.
            });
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
        let base_delta = f(self.source.accel * dt);
        let speed_delta = self.force_zone_speed_delta(dt, now) + pull;
        if self.source.ex {
            let hit = w.ray(self.shared.state.position, 1., -12., false)?;
            self.shared.state.grounded = hit.is_some();
            self.shared
                .surface(now, hit.as_ref().map(|h| h.surface.as_str()), w)?;
            let tag = route_tag(config, &self.shared, w)?;
            if tag.contains("rail") {
                self.shared.state.surface_factor = 2.;
            }
            self.shared.state.speed = if self.shared.state.force_stop {
                f(self.shared.state.speed - base_delta).max(0.)
            } else if self.shared.state.speed < maximum {
                f(self.shared.state.speed
                    + f(f(acceleration * if boosted { 1.5 } else { 1. }) * dt))
                .min(maximum)
            } else {
                maximum
            };
            if speed_delta != 0. {
                self.shared.state.speed = f(self.shared.state.speed + speed_delta).max(0.);
            }
            if let Some(observed) = &mut self.ex_observed {
                observed.grounded = self.shared.state.grounded;
                observed.status = self.shared.state.status;
                observed.surface_deadline = self.shared.state.surface_deadline;
                observed.surface_factor = self.shared.state.surface_factor;
                observed.boosting = self.shared.state.boosting;
            }
            let before = self.shared.state.speed;
            self.shared.state.acceleration_eased_factor = item_factor;
            let distance = self.shared.distance(dt);
            if let Some(observed) = &mut self.ex_observed {
                observed.slope_accumulator = self.shared.state.slope_accumulator;
            }
            if self.shared.state.force_stop {
                self.shared.state.speed = before
            }
            if self.shared.state.speed > 0. && dt > 0. {
                self.shared.state.previous_position = self.previous.ai();
                self.shared.move_path(
                    &config.paths[self.shared.path],
                    w,
                    if self.shared.state.force_stop {
                        f(before * dt * item_factor)
                    } else {
                        distance
                    },
                    dt,
                    now,
                )?;
                self.ex_observed = Some(self.shared.state.clone());
                self.shared.state.position = self.shared.state.position.add(self.offset(dt, now));
            }
        } else {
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
                self.move_route(
                    w,
                    index,
                    f(self.shared.state.speed * dt * item_factor),
                    dt,
                    now,
                )?;
            }
            if !config.school_team()
                && route_tag(config, &self.shared, w)? == format!("boostAI{index}")
            {
                self.start_boost(now, 3000)
            }
        }
        Ok(())
    }
    fn move_route<K: core::Kernel>(
        &mut self,
        w: &ScenarioWorld<'_, K>,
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
            .add(self.offset(dt, now));
        let origin = proposed.add(V::new(0., 0., 4.)).course();
        let ground_direction = V::new(0., -100., 0.);
        let hit = w.course_ray(origin, ground_direction)?;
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
        self.shared.state.velocity = direction.unit().scale(f(self.shared.state.speed
            * self.item_factor
            * if self.contact.is_none() { 1. } else { 0.5 }));
        self.shared.state.grounded = hit.is_some();
        let (roads, obstacles) = w.contacts(&self.shared, proposed, &self.shared.state.matrix)?;
        let collision = shared::resolve(
            &self.shared.state,
            self.shared.state.velocity,
            direction,
            false,
            0,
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
        w: &impl AiQueries,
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
        w: &ScenarioWorld<'_, K>,
    ) -> Result<()> {
        if self.source.ex {
            self.shared
                .relocate_selected(&config.paths[self.shared.path], w, config.total_laps)?;
            if let Some(observed) = &mut self.ex_observed {
                observed.path_index = self.shared.state.path_index;
                observed.matrix = self.shared.state.matrix;
            }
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
    pub(super) fn contact_human(
        &mut self,
        now: u32,
        laps: u32,
        interaction: bool,
        w: &impl AiQueries,
    ) -> Result<bool> {
        if self.effect.is_some() || !interaction || self.shared.route_with(w)?[1] > laps as f64 {
            return Ok(false);
        }
        let body = w.physics(|phase| Ok(phase.body()))?;
        let local = PairBody {
            position: V::read(&body.position).ai(),
            matrix: basis(
                V::read(&body.right).ai(),
                V::read(&body.forward).ai().scale(-1.),
                V::read(&body.up).ai(),
            ),
            velocity: V::read(&body.velocity).ai(),
            angular: V::read(&body.angular).ai(),
            mass: body.mass,
            half: [body.half_width, body.half_length, 1.],
        };
        let remote = self.pair_body();
        if !overlap(&local, &remote) {
            return Ok(false);
        }
        let (linear, angular, strength) = pair_response(&local, &remote);
        w.physics(|phase| {
            phase.apply_pair_impulse(
                linear.course().values(),
                angular.course().values(),
                strength,
            );
            Ok(())
        })?;
        if self.contact.is_none() {
            self.contact = Some(now);
            self.contact_direction = self.shared.state.position.sub(local.position).unit();
            self.contact_strength =
                f(f(self.shared.state.velocity.sub(local.velocity).length() / 2.) + 20.);
        }
        Ok(true)
    }
    pub(super) fn pair_body(&self) -> PairBody {
        PairBody {
            position: self.shared.state.position,
            matrix: self.shared.state.matrix,
            velocity: self.shared.state.velocity,
            angular: V::default(),
            mass: self.source.mass,
            half: [self.source.half_width, self.source.half_length, 1.],
        }
    }
}

//! Vehicle pushes are separate from both player impulses and item slowdown.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Contact {
    peer: u32, // Player is route actor 0. All NPCs have nonzero route IDs.
    pub(super) started: u32,
    pub(super) direction: V,
    pub(super) strength: f64,
}

impl Contact {
    pub(super) const EX_MS: u32 = 1000;
    const ROUTE_MS: u32 = 500;

    pub(super) fn route_push(self, now: u32) -> V {
        let t = f(f(now as f64) - f(self.started as f64)).min(Self::ROUTE_MS as f64);
        let shape = f(f(-f(t * t) / 62500.) + f(t / 125.));
        self.direction.scale(shape).scale(f(self.strength / 150.))
    }

    pub(super) fn ex_push(self, forward: V, dt: f64) -> V {
        if self.started == 0 || self.direction.length() != 1. {
            return V::default();
        }
        let mut coefficient = f(0.1);
        if forward.dot(self.direction) > f(0.7) {
            coefficient = f(coefficient * f(0.01));
        }
        self.direction
            .scale(self.strength)
            .scale(coefficient)
            .scale(dt)
    }
}

pub(super) fn ex_pair(a: &mut Actor, b: &mut Actor) {
    if overlap(&a.pair_body(), &b.pair_body()) {
        a.begin_contact(
            b.shared.actor,
            b.shared.state.position,
            b.shared.state.velocity,
        );
        b.begin_contact(
            a.shared.actor,
            a.shared.state.position,
            a.shared.state.velocity,
        );
    }
}

impl Actor {
    fn ex_speed_valid(&self) -> bool {
        let speed = self.shared.state.velocity.length();
        speed > 0. && speed < 100.
    }

    pub(super) fn can_contact_ex(
        &self,
        now: u32,
        base: u32,
        laps: u32,
        w: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<bool> {
        Ok(self.source.ex
            && self.effect.is_none()
            && now as f64 >= base as f64 - self.source.start_tick as f64
            && self.ex_speed_valid()
            && self.shared.route_with(w)?[1] <= laps as f64)
    }

    pub(super) fn begin_contact(&mut self, peer: u32, position: V, velocity: V) {
        if self.contact.is_some_and(|c| c.peer == peer) {
            return;
        }
        let state = &self.shared.state;
        self.contact = Some(Contact {
            peer,
            started: 0,
            direction: state.position.sub(position).unit(),
            strength: f(
                f(state.velocity.sub(velocity).length() / 2.) + if peer == 0 { 20. } else { 15. }
            ),
        });
    }

    pub(super) fn tick_contact(&mut self, now: u32) {
        let lifetime = if self.source.ex {
            Contact::EX_MS
        } else {
            Contact::ROUTE_MS
        };
        if let Some(contact) = &mut self.contact {
            if contact.started == 0 {
                contact.started = now;
            } else if now.wrapping_sub(contact.started) > lifetime {
                self.contact = None;
            }
        }
    }

    pub(super) fn ex_contact_factor(&self, now: u32) -> f64 {
        let Some(c) = self.contact.filter(|c| c.started != 0) else {
            return 1.;
        };
        let elapsed = now.wrapping_sub(c.started);
        let alignment = self.shared.state.velocity.unit().dot(c.direction);
        let weight = elapsed.min(Contact::EX_MS.saturating_sub(elapsed));
        f(1. + f(f(weight as f64 * f(0.001)) * alignment))
    }

    pub(super) fn contact_human(
        &mut self,
        laps: u32,
        interaction: bool,
        w: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<bool> {
        if self.effect.is_some()
            || !interaction
            || (self.source.ex && !self.ex_speed_valid())
            || self.shared.route_with(w)?[1] > laps as f64
        {
            return Ok(false);
        }
        let body = w.kernel.physics(|phase| Ok(phase.body()))?;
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
        let Some((linear, angular, strength)) = story_response(&local, &remote, self.source.ex)
        else {
            return Ok(false);
        };
        // Player impulses still apply while the NPC push is on cooldown.
        let velocity = w.kernel.physics(|phase| {
            phase.apply_pair_impulse(
                linear.course().values(),
                angular.course().values(),
                strength,
            );
            Ok(V::read(&phase.body().velocity).ai())
        })?;
        self.begin_contact(0, local.position, velocity);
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

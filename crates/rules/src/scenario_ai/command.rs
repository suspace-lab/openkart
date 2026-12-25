//! Scenario command interpretation and per-actor control.
use super::*;

impl ScenarioFleet {
    pub(super) fn command_with<K: core::Kernel>(
        &mut self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
        w: &mut Environment<'_, K>,
        command: ScenarioCommand,
    ) -> Result<ScenarioResponse> {
        if command.initializes_actors() {
            self.require_ready()?;
        }
        match command {
            ScenarioCommand::Observe => self
                .observe_with(access, w)
                .map(ScenarioResponse::Observations),
            ScenarioCommand::StoryTick {
                time: now,
                racing,
                interaction,
            } => {
                // Mission time is relative to GO. A second input delivery can
                // observe the same instant without advancing the fleet again.
                if self.contacts_at != Some(now) {
                    let mut actors = access.phase(&self.actors)?;
                    self.drive_all(&mut actors, w, now, 0, false)?;
                    self.update_courses(&mut actors, w, now)?;
                    self.finish_step(&mut actors, w, now, 0, racing && now > 0, interaction)?;
                }
                self.observe_with(access, w)
                    .map(ScenarioResponse::Observations)
            }
            ScenarioCommand::Boost { actor, time, life } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor).ok_or("Foreign scenario actor")?;
                a.start_boost(time, life);
                Ok(ScenarioResponse::Empty)
            }
            ScenarioCommand::Pull { actor, force } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor).ok_or("Foreign scenario actor")?;
                let force = force.ai();
                if !force.length().is_finite() {
                    return Err("Invalid magnet force");
                }
                if a.item_active() {
                    a.pull = Some(force);
                }
                Ok(ScenarioResponse::Empty)
            }
            ScenarioCommand::ContactDrag { actor, until } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor).ok_or("Foreign scenario actor")?;
                let now = a.last.unwrap_or_default();
                if a.source.ex && now < until {
                    a.apply_speed_effect(SpeedSource::Contact, now, until);
                    a.update_speed_effects(0., now);
                }
                Ok(ScenarioResponse::Empty)
            }
            ScenarioCommand::Stop {
                actor,
                item,
                at,
                until,
            } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor).ok_or("Foreign scenario actor")?;
                // Lightning and talismans are stationary hits with no authored
                // kart node. They can overlap a speed factor without losing the stun.
                if matches!(item, 111 | 137) {
                    a.stun_until = a.stun_until.max(until);
                    a.cancel_boost();
                    a.pull = None;
                    let now = at.max(a.last.unwrap_or_default());
                    a.update_speed_effects(0., now);
                } else {
                    a.fallback_stop_until = until;
                }
                Ok(ScenarioResponse::Empty)
            }
            ScenarioCommand::Item {
                actor,
                item,
                until,
                at,
                area,
                event,
            } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor).ok_or("Foreign scenario actor")?;
                let now = at.max(a.last.unwrap_or(0));
                if let Some(source) = SpeedSource::from_item(item, event, area, a.source.ex) {
                    a.apply_speed_effect(source, now, until);
                }
                a.update_speed_effects(0., now);
                Ok(ScenarioResponse::Empty)
            }
            ScenarioCommand::ClearItem { actor, item } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor).ok_or("Foreign scenario actor")?;
                if matches!(item, 3 | 104 | 117) {
                    a.clear_speed_item(item);
                }
                Ok(ScenarioResponse::Empty)
            }
            ScenarioCommand::Affect { actor, effect } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor).ok_or("Foreign scenario actor")?;
                if effect.until < effect.at {
                    return Err("Invalid scenario affect clock");
                }
                a.cancel_boost();
                a.pull = None;
                a.effect = Some(effect);
                Ok(ScenarioResponse::Empty)
            }
            ScenarioCommand::ForceZone { actor, at, life } => {
                self.apply_force_zone(access, actor, at, life)?;
                Ok(ScenarioResponse::Empty)
            }
        }
    }
}

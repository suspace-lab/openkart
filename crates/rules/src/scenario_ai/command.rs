//! Scenario command interpretation and per-actor control.
use super::*;

impl ScenarioFleet {
    pub(super) fn command_with<A: shared::storage::Access<Actor>, K: core::Kernel>(
        &mut self,
        access: &mut A,
        w: &ScenarioWorld<'_, K>,
        command: ScenarioCommand<'_>,
    ) -> Result<ScenarioReply> {
        if command.initializes_actors() {
            self.admit(access)?;
        }
        match command {
            ScenarioCommand::Configure(patch) => {
                self.configure_patch(patch)?;
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::Initialize => self
                .observe_with(access, w)
                .map(ScenarioReply::Observations),
            ScenarioCommand::Reset => {
                #[cfg(any(test, feature = "test-fixtures"))]
                if !access.native() {
                    self.reset()?;
                    return Ok(ScenarioReply::Empty);
                }
                Err("Scenario reset requires cold admission")
            }
            ScenarioCommand::Info => self.info_with(access, w).map(ScenarioReply::Info),
            ScenarioCommand::Observe => self
                .observe_with(access, w)
                .map(ScenarioReply::Observations),
            ScenarioCommand::Receive {
                action,
                item,
                targets,
            } => {
                if matches!(action, ReceiveAction::Hit) && matches!(item, Some(0 | 7 | 13)) {
                    self.hits
                        .extend(targets.iter().map(|target| (*target).to_owned()));
                }
                if matches!(action, ReceiveAction::Blocked)
                    && item == Some(13)
                    && targets.contains(&"ai-0")
                {
                    self.protected = true;
                }
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::ClearedUfo => {
                self.cleared_ufo = true;
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::Finish { now, local } => {
                let now = now?;
                if local && !self.finishes.iter().any(|(id, _)| id == "local") {
                    self.finishes.push(("local".into(), now));
                }
                let actors = access.phase(&self.actors)?;
                for (index, a) in actors.iter().enumerate() {
                    let id = format!("ai-{index}");
                    if a.shared.route_with(w)?[1] > self.config.total_laps as f64
                        && !self.finishes.iter().any(|(v, _)| *v == id)
                    {
                        self.finishes.push((id, now));
                    }
                }
                if self.winner.is_none() {
                    self.winner = self
                        .finishes
                        .iter()
                        .min_by_key(|(_, t)| *t)
                        .map(|(id, _)| id.clone());
                }
                drop(actors);
                self.info_with(access, w).map(ScenarioReply::Info)
            }
            ScenarioCommand::StoryTick(time) => {
                let mut actors = access.phase(&self.actors)?;
                let time = time?;
                for (index, a) in actors.iter_mut().enumerate() {
                    if time < a.stun_until || time < a.slow_until && a.item_factors.is_empty() {
                        a.stuck = Some(time);
                        a.stuck_position = a.shared.state.position;
                        a.last = Some(time);
                        a.shared.state.speed = 0.;
                        a.shared.state.velocity = V::default();
                    } else {
                        a.update(&self.config, w, index, time, 0, false)?
                    }
                }
                for a in actors.iter_mut() {
                    a.course(&self.config, time, w)?
                }
                for a in actors.iter_mut() {
                    a.shared.register_with(&self.config.obstacles, w)?;
                    a.previous = a.shared.state.position.course();
                }
                drop(actors);
                self.observe_with(access, w)
                    .map(ScenarioReply::Observations)
            }
            ScenarioCommand::DiagnosticHook {
                time,
                base,
                stage,
                stop,
            } => {
                let mut actors = access.phase(&self.actors)?;
                let time = time?;
                let base = base?;
                match stage? {
                    0 => {
                        for (index, a) in actors.iter_mut().enumerate() {
                            a.update(&self.config, w, index, time, base, stop)?
                        }
                    }
                    1 => {
                        for a in actors.iter_mut() {
                            a.course(&self.config, time, w)?
                        }
                    }
                    2 => {
                        for a in actors.iter_mut() {
                            a.shared.register_with(&self.config.obstacles, w)?;
                            a.previous = a.shared.state.position.course();
                        }
                    }
                    _ => return Err("Invalid scenario diagnostic stage"),
                };
                drop(actors);
                self.observe_with(access, w)
                    .map(ScenarioReply::Observations)
            }
            ScenarioCommand::ObservePose(actor) => {
                let actors = access.phase(&self.actors)?;
                let a = actors.get(actor?).ok_or("Foreign scenario actor")?;
                let rows = openkart_simulation::kart_basis::basis(
                    a.shared.state.presentation_quaternion(),
                );
                Ok(ScenarioReply::Pose(ScenarioPose::read(
                    a.shared.state.position,
                    rows,
                )))
            }
            ScenarioCommand::Sample { actor, time } => {
                let actors = access.phase(&self.actors)?;
                let a = actors.get(actor?).ok_or("Foreign scenario actor")?;
                let quaternion = a.shared.state.presentation_quaternion();
                let time = time?;
                Ok(ScenarioReply::Sample(ScenarioSample::read(
                    a.shared.state.position,
                    quaternion,
                    time,
                    a.boosted(time),
                )))
            }
            ScenarioCommand::Boost { actor, time, life } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                a.start_boost(time?, life);
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::Pull { actor, force } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                let force = force?.ai();
                if !force.length().is_finite() {
                    return Err("Invalid magnet force");
                }
                if a.effect.is_none() && a.last.unwrap_or_default() >= a.stun_until {
                    a.pull = Some(force);
                }
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::ContactDrag { actor, until } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                let until = until?;
                let now = a.last.unwrap_or_default();
                if a.source.ex && now < until {
                    a.set_factor("contact".to_owned(), until);
                    let accel = a.source.accel;
                    a.item_speed_factor(accel, 0., now);
                }
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::Slow { actor, until } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                a.slow_until = until?;
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::Item {
                actor,
                item,
                until,
                at,
                state,
                event,
            } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                let accel = a.source.accel;
                let item = item?;
                let until = until?;
                let now = at.unwrap_or(0).max(a.last.unwrap_or(0));
                // Lightning and talismans are stationary hits with no authored
                // kart node. They can overlap a speed factor without losing the stun.
                if matches!(item, 111 | 137) {
                    a.stun_until = a.stun_until.max(until);
                    a.boost = None;
                    a.pull = None;
                }
                if item == 112 {
                    a.snowman(event, now, until);
                }
                if matches!(item, 99 | 104 | 108 | 117 | 131 | 132 | 136) {
                    a.set_factor(format!("drag{item}:{event}"), until);
                }
                if [3, 26].contains(&item) && !matches!(state, ScenarioItemState::HeadBand) {
                    a.slow_until = a.slow_until.max(until);
                    let key = if matches!(state, ScenarioItemState::Area) {
                        "areaUfo".to_owned()
                    } else {
                        format!("ufo{item}:{event}")
                    };
                    a.set_factor(key, until);
                }
                a.item_speed_factor(accel, 0., now);
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::ClearItem { actor, item } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                let item = item?;
                if item == 104 {
                    a.item_factors
                        .retain(|(key, _)| !key.starts_with("drag104:"));
                }
                if [3, 26].contains(&item) {
                    let prefix = format!("ufo{item}:");
                    a.item_factors.retain(|(key, _)| {
                        !(key.starts_with(&prefix) || item == 26 && key == "areaUfo")
                    });
                    a.slow_until = a
                        .item_factors
                        .iter()
                        .filter(|(key, _)| key.starts_with("ufo") || key == "areaUfo")
                        .map(|(_, end)| *end)
                        .max()
                        .unwrap_or(0);
                }
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::Affect { actor, effect } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                let effect = effect?;
                if effect.until < effect.at {
                    return Err("Invalid scenario affect clock");
                }
                a.boost = None;
                a.pull = None;
                a.effect = Some(effect);
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::ForceZone { actor, at, life } => {
                self.apply_force_zone(access, actor?, at?, life?)?;
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::Pose { actor, position } => {
                let mut actors = access.phase(&self.actors)?;
                let a = actors.get_mut(actor?).ok_or("Foreign scenario actor")?;
                a.shared.state.position = position?.ai();
                Ok(ScenarioReply::Empty)
            }
            ScenarioCommand::RouteTag(actor) => self
                .item_road_tag(access, w, actor)
                .map(ScenarioReply::RouteTag),
            ScenarioCommand::Placement { actor, ground_item } => {
                let kind = if ground_item {
                    PlacementKind::Ground
                } else {
                    PlacementKind::Mines
                };
                self.item_placements(access, w, actor?, kind)
                    .map(ScenarioReply::Placements)
            }
            ScenarioCommand::TrapAssignments(assignments) => {
                if let Some(slots) = assignments {
                    self.assign_traps(slots?)?;
                }
                Ok(ScenarioReply::TrapAssigned(self.trap_actors.is_some()))
            }
            ScenarioCommand::Trap { actor, active } => self
                .claim_trap(access, w, actor?, active)
                .map(ScenarioReply::Trap),
            ScenarioCommand::Support {
                owner,
                clears_slowdown,
            } => self
                .support(access, owner, clears_slowdown)
                .map(ScenarioReply::Support),
            ScenarioCommand::Target {
                owner,
                item,
                requested,
            } => {
                let Some(team) = self.team(owner) else {
                    return Ok(ScenarioReply::Target(None));
                };
                if matches!(item, Some(6 | 10 | 11 | 12 | 13)) {
                    return Ok(ScenarioReply::Target(Some(owner.to_owned())));
                }
                let mut rows = vec![ScenarioTarget::read(
                    "local".to_owned(),
                    0,
                    w.route_state(0)?,
                )];
                let actors = access.phase(&self.actors)?;
                for (index, a) in actors.iter().enumerate() {
                    rows.push(ScenarioTarget::read(
                        format!("ai-{index}"),
                        a.source.team,
                        a.shared.route_with(w)?,
                    ));
                }
                let progress = rows
                    .iter()
                    .find(|row| row.id == owner)
                    .ok_or("Foreign scenario item actor")?
                    .progress;
                let eligible = |row: &&ScenarioTarget| {
                    row.team != team && row.lap <= self.config.total_laps as f64
                };
                if let Some(row) = rows.iter().filter(eligible).find(|row| row.id == requested) {
                    return Ok(ScenarioReply::Target(Some(row.id.clone())));
                }
                let mut candidates = rows.iter().filter(eligible).collect::<Vec<_>>();
                candidates.sort_by(|a, b| {
                    (a.progress - progress)
                        .abs()
                        .total_cmp(&(b.progress - progress).abs())
                });
                Ok(ScenarioReply::Target(
                    candidates.first().map(|row| row.id.clone()),
                ))
            }
            ScenarioCommand::Team(id) => Ok(ScenarioReply::Team(self.team(id))),
            ScenarioCommand::Unknown => Err("Unknown scenario command"),
        }
    }
}

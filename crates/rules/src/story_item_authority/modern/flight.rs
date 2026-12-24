//! Flight, ground contacts, and projectile expiry.
use super::*;
use crate::race_items::area_ufo::area_ufo_outside;

impl Owner {
    pub(in crate::story_item_authority) fn update_shot_step<C: ItemContext>(
        &mut self,
        world: &mut C,
        task: &mut ShotUpdate,
        d: &mut Entropy,
    ) -> Result<Step, String> {
        let players = self.players(world)?;
        match &mut task.phase {
            UpdatePhase::EmitEvents { events, cursor } => {
                return Ok(if let Some(args) = events.get(*cursor).cloned() {
                    *cursor += 1;
                    Step::Event(args)
                } else {
                    Step::Done
                });
            }
            UpdatePhase::SelectShot => {
                let Some(shot) = task.queue.get(task.cursor).cloned() else {
                    self.shots = std::mem::take(&mut task.keep);
                    self.shot_generation += 1;
                    let mut events = self.area_ufo_contacts(&players);
                    events.extend(self.collect_scenario_cubes(&players, false));
                    task.phase = UpdatePhase::EmitEvents { events, cursor: 0 };
                    return Ok(Step::Continue);
                };
                if self.now < shot.due {
                    task.keep.push(shot);
                    task.next_shot();
                    return Ok(Step::Continue);
                }
                if (spatial(shot.item) || timer_bomb(shot.item)) && self.now >= shot.until {
                    task.next_shot();
                    return Ok(Step::Continue);
                }
                task.shot = Some(shot);
                task.phase = UpdatePhase::ResolveCarrier;
                let shot = task.shot.as_mut().unwrap();
                if shot.item == 37 && !shot.extra.water_exploded() {
                    let radius = self.state_size("37", "Set");
                    if !players.iter().any(|player| {
                        !player.finished && distance(shot.position, player.position) <= radius
                    }) {
                        task.keep.push(shot.clone());
                        task.next_shot();
                        return Ok(Step::Continue);
                    }
                    shot.extra.explode_water();
                    shot.until = self.now + self.life(37, "Explode");
                    return Ok(Step::Event(event(
                        StoryAction::Explode,
                        37,
                        vec![],
                        shot.position,
                        -1,
                        shot.event_id,
                        shot.owner(),
                        EventEffects::default(),
                    )));
                }
                return Ok(Step::Continue);
            }
            _ => (),
        }
        let shot = task
            .shot
            .as_mut()
            .ok_or_else(|| err("Missing native item shot"))?;
        let item = shot.item;
        let event_id = shot.event_id;
        let position = shot.position;
        let impact = &mut task.impact;
        match &mut task.phase {
            UpdatePhase::ResolveCarrier => {
                let timer = timer_bomb(item);
                if timer && shot.extra.timer_resolved() {
                    task.phase = UpdatePhase::FindTargets;
                    return Ok(Step::Continue);
                }
                let carrier = shot.extra.follow_target().unwrap_or_else(|| {
                    if timer {
                        shot.anchor()
                    } else {
                        ""
                    }
                });
                task.phase = UpdatePhase::FindTargets;
                if carrier.is_empty() {
                    return Ok(Step::Continue);
                }
                let Some(target) = players
                    .iter()
                    .find(|player| player.id == carrier && !player.finished)
                else {
                    task.next_shot();
                    return Ok(Step::Continue);
                };
                shot.position = target.position;
                if timer {
                    shot.extra.resolve_timer();
                }
                Ok(Step::Event(event(
                    StoryAction::BombResolved,
                    item,
                    shot.targets.clone(),
                    target.position,
                    -1,
                    event_id,
                    shot.owner(),
                    EventEffects::default(),
                )))
            }
            UpdatePhase::FindTargets => {
                let mut targets = shot.targets.clone();
                if shot.area
                    || timer_bomb(item)
                    || !shot.extra.has_follow_target() && water(item)
                    || [0, 1, 43, 8, 17, 25, 37, 45, 46].contains(&item)
                {
                    let radius = self.state_size(
                        &item.to_string(),
                        if item == 37 { "Explode" } else { "Set" },
                    );
                    targets = players
                        .iter()
                        .filter(|player| {
                            !player.finished
                                && (![17, 45].contains(&item) || player.active != Some(false))
                                && !shot.extra.is_contacted(&player.id)
                                && shot.extra.can_contact(&player.id)
                                && distance(position, player.position) <= radius
                                && (item != 46
                                    || (player.id == "local"
                                        || self
                                            .modern
                                            .oil
                                            .get(&player.id)
                                            .is_none_or(|v| *v <= self.now))
                                        && player.up.is_none_or(|up| {
                                            shot.extra.placement_up().is_some_and(|placement_up| {
                                                ((0..3)
                                                    .map(|i| up[i] * placement_up[i])
                                                    .sum::<f64>()
                                                    as f32
                                                    as f64)
                                                    > 0.5
                                            })
                                        }))
                        })
                        .map(|player| player.id.clone())
                        .collect();
                    // GoItemMine leaves Set at its first valid contact.
                    if [17, 45].contains(&item) {
                        targets.truncate(1);
                    }
                    if targets.is_empty()
                        && (shot.area || spatial(item) || timer_bomb(item))
                        && self.now < shot.until
                    {
                        task.keep.push(shot.clone());
                        task.next_shot();
                        return Ok(Step::Continue);
                    }
                }
                if item == 46 {
                    targets.truncate(1);
                }
                task.impact = ImpactResults {
                    targets,
                    ..ImpactResults::default()
                };
                task.phase = UpdatePhase::CheckTarget;
                Ok(Step::Continue)
            }
            UpdatePhase::CheckTarget => {
                let Some(id) = impact.targets.get(impact.target_cursor) else {
                    impact.coin_cursor = 0;
                    task.phase = UpdatePhase::AwardCoins;
                    return Ok(Step::Continue);
                };
                let Some(player) = players
                    .iter()
                    .find(|player| player.id == *id && !player.finished)
                else {
                    task.next_target();
                    return Ok(Step::Continue);
                };
                if !shot.area
                    && (rocket(item) || [3, 4, 5, 26].contains(&item) || devil(item))
                    && shot
                        .kart_owner()
                        .is_some_and(|owner| !self.opponent(owner, player, &players))
                {
                    task.next_target();
                    return Ok(Step::Continue);
                }
                if devil(item) {
                    let response = choose!(defense(
                        item,
                        &self.config.rules,
                        &player.equipment,
                        self.config.ice_theme,
                        self.config.enchant_context(),
                        d
                    ));
                    if let Some(response) = response {
                        impact.blocked.push(id.clone());
                        impact.responses.insert(id.clone(), response);
                        task.next_target();
                        return Ok(Step::Continue);
                    }
                }
                task.phase = UpdatePhase::ApplyProtection;
                Ok(Step::Continue)
            }
            UpdatePhase::ApplyProtection => {
                let id = &impact.targets[impact.target_cursor];
                let independent = shot.extra.independent() || item == -1;
                let life = |state| {
                    shot.extra.skill().map_or_else(
                        || self.life(item, state),
                        |skill| self.special_life(skill.special_id, state),
                    )
                };
                let shield =
                    life("Shield") > 0. || water(item) || independent && life("SpecialShield") > 0.;
                let protection = self
                    .modern
                    .defend(id, self.now, mode(item, shield, independent));
                shot.extra.record_contact(id).map_err(err)?;
                if let Some(protection) = protection {
                    impact.blocked.push(id.clone());
                    impact.defenses.insert(id.clone(), protection);
                    if [10, 18].contains(&protection.item) {
                        self.shields.retain(|row| row.player != *id);
                    }
                    task.next_target();
                } else {
                    task.phase = UpdatePhase::ApplyMitigation;
                }
                Ok(Step::Continue)
            }
            UpdatePhase::ApplyMitigation => {
                let id = &impact.targets[impact.target_cursor];
                let player = players
                    .iter()
                    .find(|player| player.id == *id)
                    .unwrap_or(&players[0]);
                let Mitigation {
                    response,
                    coins: amount,
                } = if [17, 25].contains(&item) {
                    choose!(mine(
                        item,
                        &self.config.rules,
                        &player.equipment,
                        false,
                        self.config.ice_theme,
                        self.config.enchant_context(),
                        d
                    ))
                } else if devil(item) {
                    Mitigation::default()
                } else {
                    Mitigation {
                        response: choose!(defense(
                            item,
                            &self.config.rules,
                            &player.equipment,
                            self.config.ice_theme,
                            self.config.enchant_context(),
                            d
                        )),
                        coins: 0.,
                    }
                };
                if amount > 0. {
                    impact.bonuses.insert(id.clone(), amount);
                }
                if let Some(response) = response {
                    if matches!(
                        response.phase,
                        ResponsePhase::EscapeAffect | ResponsePhase::Affect
                    ) {
                        impact.hit.push(id.clone());
                        impact.hit_responses.insert(id.clone(), response);
                        if item == 29 && id == "local" {
                            self.modern.lock(
                                event_id,
                                self.now,
                                600. + self.life(29, "PostAffect"),
                            );
                        }
                    } else {
                        impact.blocked.push(id.clone());
                        impact.responses.insert(id.clone(), response);
                    }
                    task.next_target();
                    return Ok(Step::Continue);
                }
                impact.hit.push(id.clone());
                if item == 46 && id != "local" {
                    self.modern
                        .oil
                        .insert(id.clone(), self.now + self.life(46, "Affect"));
                }
                self.remember_hit(id, item, event_id, None);
                task.phase = UpdatePhase::ApplyGear;
                Ok(Step::Continue)
            }
            UpdatePhase::ApplyGear => {
                let id = &impact.targets[impact.target_cursor];
                let player = players
                    .iter()
                    .find(|player| player.id == *id)
                    .unwrap_or(&players[0]);
                let kind = if gear_rocket(item) {
                    Some(GearKind::Balloon)
                } else if item == 3 {
                    Some(GearKind::HeadBand)
                } else {
                    None
                };
                let chance = kind.and_then(|kind| {
                    let rule = self.config.rules.gear.get(kind, player.equipment)?;
                    let ready = !matches!(kind, GearKind::Balloon)
                        || self
                            .modern
                            .balloon
                            .get(id)
                            .is_none_or(|until| *until <= self.now);
                    (ready && rule.probability > 0.).then_some((kind, rule))
                });
                if let Some((kind, rule)) = chance {
                    let success = (choose!(d.pick(100)) as f64) < rule.probability;
                    let gear = match kind {
                        GearKind::Balloon => choose!(balloon(rule.effect, success, d)),
                        GearKind::HeadBand => GearEffect::HeadBand { success },
                    };
                    if gear.starts_balloon_cooldown() {
                        self.modern.balloon.insert(
                            id.clone(),
                            self.now + self.config.rules.gear_definitions.balloon_cooldown,
                        );
                    }
                    impact.gear.insert(id.clone(), gear);
                }
                task.next_target();
                Ok(Step::Continue)
            }
            UpdatePhase::AwardCoins => {
                if let Some(id) = impact.hit.get(impact.coin_cursor) {
                    let player = players.iter().find(|player| player.id == *id).unwrap();
                    if item == 25 {
                        let fleet = self.config.scenario_handle;
                        let index = self
                            .config
                            .players
                            .iter()
                            .find(|row| row.id == *id)
                            .and_then(|row| row.actor.checked_sub(1));
                        if let Some(index) = index.filter(|_| fleet != 0) {
                            world.scenario_items(fleet, |scenario| {
                                scenario.apply_force_zone(
                                    index as usize,
                                    self.now,
                                    self.life(25, "Affect"),
                                )
                            })?;
                        }
                    }
                    if [3, 26].contains(&item)
                        && !impact
                            .gear
                            .get(id)
                            .is_some_and(GearEffect::successful_head_band)
                    {
                        let amount = choose!(coins(&self.config.rules, &player.equipment, 3, d));
                        if amount > 0. {
                            impact.bonuses.insert(id.clone(), amount);
                        }
                    }
                    impact.coin_cursor += 1;
                    return Ok(Step::Continue);
                }
                for id in &impact.hit {
                    if id != "local"
                        && gear_rocket(item)
                        && impact
                            .gear
                            .get(id)
                            .is_some_and(GearEffect::successful_balloon)
                    {
                        self.modern
                            .oil
                            .insert(id.clone(), self.now + self.life(item, "AffectSmall"));
                    }
                    if let Some(owner) = shot.kart_owner().filter(|_| item == 26) {
                        self.modern.areas.retain(|source| source.event != event_id);
                        self.modern.areas.push(AreaUfo {
                            owner: owner.into(),
                            target: id.clone(),
                            event: event_id,
                            until: self.now + self.life(26, "Affect"),
                        });
                    }
                }
                task.phase = UpdatePhase::ReportBlocked;
                Ok(if impact.hit.is_empty() {
                    Step::Continue
                } else {
                    let mut args = Owner::event_args(
                        StoryAction::Hit,
                        item,
                        impact.hit.clone(),
                        position,
                        -1,
                        event_id,
                        Some(shot.owner()),
                    );
                    args.effects = EventEffects::hit(impact).with_skill(shot.extra.skill());
                    Step::Event(args)
                })
            }
            UpdatePhase::ReportBlocked => {
                task.phase = UpdatePhase::RetainShot;
                if self.config.school_shield_lesson()
                    && item == 4
                    && shot.owner() == ItemOwner::stage(StageLauncher::None, "local")
                    && impact
                        .defenses
                        .get("local")
                        .is_some_and(|defense| defense.item == 10)
                {
                    self.shield_blocked = true;
                }
                Ok(if impact.blocked.is_empty() {
                    Step::Continue
                } else {
                    let mut args = Owner::event_args(
                        StoryAction::Blocked,
                        item,
                        impact.blocked.clone(),
                        position,
                        -1,
                        event_id,
                        Some(shot.owner()),
                    );
                    args.effects = EventEffects::blocked(impact).with_skill(shot.extra.skill());
                    Step::Event(args)
                })
            }
            UpdatePhase::RetainShot => {
                if (item == 37 || rolling(item) || timer_bomb(item)) && self.now < shot.until {
                    task.keep.push(shot.clone());
                }
                let players = impact
                    .hit
                    .iter()
                    .chain(&impact.blocked)
                    .filter(|id| !impact.defenses.contains_key(*id))
                    .cloned()
                    .collect();
                task.cursor += 1;
                task.phase = UpdatePhase::GiveGifts { players, cursor: 0 };
                Ok(Step::Continue)
            }
            UpdatePhase::GiveGifts {
                players: receivers,
                cursor,
            } => {
                let Some(id) = receivers.get(*cursor) else {
                    task.phase = UpdatePhase::SelectShot;
                    return Ok(Step::Continue);
                };
                let local = &players[0];
                let gift = if id == "local" {
                    let authored = choose!(gift(
                        &self.config.rules.fired_gains,
                        local.equipment.kart,
                        item,
                        d
                    ));
                    match authored {
                        Some(item) => Some(item),
                        None => choose!(enchant_rules::gain(
                            &self.config.rules.enchant,
                            &local.equipment,
                            enchant_rules::GainHook::Fired,
                            item,
                            self.config.enchant_context(),
                            d
                        )),
                    }
                } else {
                    None
                };
                *cursor += 1;
                Ok(if let Some(item) = gift.filter(|item| self.gain(*item)) {
                    Step::Event(event(
                        StoryAction::Gain,
                        item,
                        vec![id.clone()],
                        local.position,
                        -1,
                        event_id,
                        id,
                        EventEffects::default(),
                    ))
                } else {
                    Step::Continue
                })
            }
            UpdatePhase::SelectShot | UpdatePhase::EmitEvents { .. } => unreachable!(),
        }
    }

    fn area_ufo_contacts(&mut self, players: &[Player]) -> Vec<StoryEvent> {
        self.modern
            .children
            .retain(|_, child| self.now < child.until);
        let mut contacts = vec![];
        let radius = self.state_size("26", "Affect") as f32 as f64;
        let life = self.life(26, "AreaAffect");
        self.modern.areas.retain(|source| {
            self.now < source.until
                && players
                    .iter()
                    .any(|player| player.id == source.target && !player.finished)
        });
        for source in &self.modern.areas {
            let center = players
                .iter()
                .find(|player| player.id == source.target)
                .unwrap();
            for player in players {
                if player.id == center.id
                    || player.active == Some(false)
                    || player.finished
                    || area_ufo_outside(center.position, player.position, radius)
                {
                    continue;
                }
                let previous = self.modern.children.get(&player.id);
                if previous.is_some_and(|child| self.now - child.at < 100.) {
                    continue;
                }
                let owner =
                    previous.map_or_else(|| source.owner.clone(), |child| child.owner.clone());
                let event_id = previous.map_or(source.event, |child| child.event);
                self.modern.children.insert(
                    player.id.clone(),
                    AreaContact {
                        owner: owner.clone(),
                        event: event_id,
                        at: self.now,
                        until: self.now + life,
                    },
                );
                contacts.push(event(
                    StoryAction::Hit,
                    26,
                    vec![player.id.clone()],
                    player.position,
                    -1,
                    event_id,
                    &owner,
                    EventEffects::area_ufo(),
                ));
            }
        }
        contacts
    }
}

//! Team-script casts and scenario trap decisions.
use super::*;
use crate::scenario_ai::SchoolRoadItem;

impl Owner {
    pub(in crate::story_item_authority) fn team_script<C: ItemContext>(
        &mut self,
        world: &mut C,
        tag: &str,
    ) -> Result<Option<StoryEvent>, String> {
        if !["event:swaterbomb", "event:ufo"].contains(&tag) || self.phase(world)? != 2 {
            return Ok(None);
        }
        let players = self.players(world)?;
        let Some(target) = players.iter().find(|p| p.id == "ai-0" && !p.finished) else {
            return Ok(None);
        };
        let item = if tag == "event:swaterbomb" { 13 } else { 3 };
        self.team_attack(item, target.position, self.now).map(Some)
    }

    fn team_attack(
        &mut self,
        item: i32,
        position: [f64; 3],
        at: f64,
    ) -> Result<StoryEvent, String> {
        if self.shots.len() >= 64 {
            return Err(err("License script attack capacity"));
        }
        let partner = "ai-0";
        let event_id = self.sequence as f64 + 1.;
        let source = ItemOwner::stage(
            if item == 13 {
                StageLauncher::Kart
            } else {
                StageLauncher::Target
            },
            partner,
        );
        self.push_shot(Shot {
            item,
            targets: vec![partner.into()],
            position,
            event_id,
            owner: Some(source.clone()),
            area: false,
            due: at + self.life(item, "Use"),
            until: at + self.life(item, "Use") + self.life(item, "Set"),
            extra: if item == 13 {
                ShotEffects::follow(partner.into())
            } else {
                Default::default()
            },
        });
        Ok(event(
            StoryAction::Cast,
            item,
            vec![partner.into()],
            position,
            -1,
            event_id,
            source,
            EventEffects::default(),
        ))
    }
    pub(in crate::story_item_authority) fn scenario_ground_positions<C: ItemContext>(
        &self,
        world: &mut C,
        fleet: u32,
        index: u32,
        item: i32,
    ) -> Result<Vec<[f64; 3]>, String> {
        let kind = if item == 17 {
            PlacementKind::Mines
        } else {
            PlacementKind::Ground
        };
        world.scenario_items(fleet, |scenario| {
            scenario.placements(index as usize, kind)?.into_points()
        })
    }

    pub(in crate::story_item_authority) fn roads_step<C: ItemContext>(
        &mut self,
        world: &mut C,
        task: &mut NativeTask,
        d: &mut Entropy,
        players: &[Player],
    ) -> Result<Step, String> {
        let NativeTask::Roads(roads) = task else {
            unreachable!()
        };
        let exam = self.config.exam_id();
        let fleet = self.config.scenario_handle;
        if fleet == 0 {
            return Ok(Step::Done);
        }
        if self.config.school_team_course().is_some() {
            // The original lead rider is active during countdown. These casts
            // consume actual route transitions rather than sampling a tag
            // after the local player is released.
            if !matches!(self.phase(world)?, 1 | 2) {
                return Ok(Step::Done);
            }
            return match &mut roads.phase {
                RoadPhase::FindTrap => {
                    if let Some(cast) =
                        world.scenario_items(fleet, |scenario| scenario.take_school_road_cast())?
                    {
                        roads.phase = RoadPhase::SchoolCast(cast);
                        Ok(Step::Continue)
                    } else {
                        Ok(Step::Done)
                    }
                }
                RoadPhase::SchoolCast(cast) => {
                    let Some(position) = cast.positions.pop_front() else {
                        roads.phase = RoadPhase::FindTrap;
                        return Ok(Step::Continue);
                    };
                    let at = f64::from(cast.at);
                    let event = match cast.item {
                        SchoolRoadItem::TimeBomb => self.team_attack(13, position, at)?,
                        SchoolRoadItem::Ufo => self.team_attack(3, position, at)?,
                        SchoolRoadItem::Mines => self.school_hazard(17, position, at)?,
                        SchoolRoadItem::Banana => self.school_hazard(8, position, at)?,
                    };
                    Ok(Step::Event(event))
                }
                _ => unreachable!("School route continuation uses authored casts"),
            };
        }
        if exam == "42" && !self.modern.license_traps_initialized {
            // Choose one of two actors independently for each trap.
            let mut actors = [0; 4];
            for actor in &mut actors {
                *actor = choose!(d.pick(2)) + 1;
            }
            world.scenario_items(fleet, |scenario| {
                scenario.assign_traps(actors.map(|actor| actor as usize))
            })?;
            self.modern.license_traps_initialized = true;
            return Ok(Step::Continue);
        }
        if self.phase(world)? != 2 {
            return Ok(Step::Done);
        }
        if exam == "34" {
            let Some(partner) = players.iter().find(|p| p.id == "ai-0" && !p.finished) else {
                return Ok(Step::Done);
            };
            let source = self
                .config
                .players
                .iter()
                .find(|binding| binding.id == partner.id)
                .unwrap();
            let actor = source.actor as usize;
            let tag = world
                .scenario_items(fleet, |scenario| scenario.road_tag(actor.saturating_sub(1)))?;
            let tag = tag.as_str();
            if self.modern.road_tags.iter().any(|v| v == tag)
                || !["event:swaterbomb", "event:ufo"].contains(&tag)
            {
                return Ok(Step::Done);
            }
            self.modern.road_tags.push(tag.into());
            let Some(event) = self.team_script(world, tag)? else {
                return Ok(Step::Done);
            };
            *task = NativeTask::emit(event);
            return Ok(Step::Continue);
        }
        let cursor = roads.cursor;
        let ids = &self.config.players;
        if cursor >= ids.len() {
            return Ok(Step::Done);
        }
        let source = &ids[cursor];
        if source.team != Some(1) || source.actor == 0 {
            roads.cursor += 1;
            return Ok(Step::Continue);
        }
        let (item, position) = match &mut roads.phase {
            RoadPhase::FindTrap => {
                let trap = world.scenario_items(fleet, |scenario| {
                    scenario.claim_trap(source.actor as usize - 1)
                })?;
                if let Some(trap) = trap {
                    roads.phase = RoadPhase::Choose {
                        choices: trap.choices,
                    };
                } else {
                    roads.cursor += 1;
                }
                return Ok(Step::Continue);
            }
            RoadPhase::Choose { choices } => {
                let choice = choose!(d.pick(*choices));
                let names = ["banana", "forcezone", "mine", "darkCloud"];
                let item = self.item_id(names[choice as usize])?;
                let actor = source.actor;
                let positions = if item == 1 {
                    world
                        .item_cloud_position(actor, 0.)
                        .map_err(err)?
                        .into_iter()
                        .collect()
                } else {
                    self.scenario_ground_positions(world, fleet, actor - 1, item)?
                };
                if item != 1 && self.shots.len() + positions.len() > 64 {
                    return Err(err("License trap capacity"));
                }
                roads.phase = RoadPhase::Emit {
                    item,
                    positions: positions.into(),
                };
                return Ok(Step::Continue);
            }
            RoadPhase::Emit { item, positions } => {
                let Some(position) = positions.pop_front() else {
                    roads.cursor += 1;
                    roads.phase = RoadPhase::FindTrap;
                    return Ok(Step::Continue);
                };
                (*item, position)
            }
            RoadPhase::SchoolCast(_) => unreachable!("Classic exam road continuation"),
        };
        let owner = source.id.clone();
        let event_id = self.sequence as f64 + 1.;
        if item == 1 {
            return Ok(Step::Event(event(
                StoryAction::Cast,
                item,
                vec![],
                position,
                -1,
                event_id,
                owner,
                EventEffects::default(),
            )));
        }
        // Events yield to listeners. Recheck capacity in case a listener added a shot.
        if self.shots.len() >= 64 {
            return Err(err("License trap capacity"));
        }
        let targets = players
            .iter()
            .filter(|p| p.team == Some(0))
            .map(|p| p.id.clone())
            .collect::<Vec<_>>();
        let due = self.now + self.life(item, "Use");
        self.push_shot(Shot {
            item,
            targets: vec![],
            position,
            event_id,
            owner: Some(owner.as_str().into()),
            area: true,
            due,
            until: due + self.life(item, "Set"),
            extra: ShotEffects::contacts(targets),
        });
        Ok(Step::Event(event(
            StoryAction::Cast,
            item,
            vec![],
            position,
            -1,
            event_id,
            owner,
            EventEffects::default(),
        )))
    }

    fn school_hazard(
        &mut self,
        item: i32,
        position: [f64; 3],
        at: f64,
    ) -> Result<StoryEvent, String> {
        if self.shots.len() >= 64 {
            return Err(err("School road hazard capacity"));
        }
        let owner = ItemOwner::stage(StageLauncher::None, "ai-0");
        let event_id = self.sequence as f64 + 1.;
        let due = at + self.life(item, "Use");
        self.push_shot(Shot {
            item,
            targets: vec![],
            position,
            event_id,
            owner: Some(owner.clone()),
            area: true,
            due,
            until: due + self.life(item, "Set"),
            extra: Default::default(),
        });
        Ok(event(
            StoryAction::Cast,
            item,
            vec![],
            position,
            -1,
            event_id,
            owner,
            EventEffects::default(),
        ))
    }
}

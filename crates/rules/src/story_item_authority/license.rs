//! License surfaces and item-use/target publication.
use super::*;
use crate::scenario_ai::SchoolRoadAction;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum WaterStage {
    #[default]
    Start,
    Bombs,
    Fly,
}

impl Owner {
    pub(super) fn apply_license_event<'a, C: ItemContext>(
        &mut self,
        world: &mut C,
        local_cast: Option<i32>,
        hit_targets: impl Iterator<Item = &'a str>,
    ) -> Result<LicenseFlags, String> {
        if let Some(item) = local_cast.filter(|item| !self.item_uses.contains(item)) {
            self.item_uses.push(item);
        }
        for id in hit_targets {
            if let Some(source) = self.config.players.iter().find(|p| p.id == id) {
                if source.target_handle != 0 {
                    world.strike_license_target(
                        source.target_handle,
                        source.target_index as usize,
                    )?;
                }
            }
        }
        self.license_flags(world)
    }

    fn school_teammate_surface(&self, tag: &str) -> bool {
        self.config.school_team_course().is_some() && SchoolRoadAction::from_surface(tag).is_some()
    }

    pub(super) fn accepts_license_surface(&self, tag: &str) -> bool {
        if self.school_teammate_surface(tag) {
            return true;
        }
        if let Some(name) = tag.strip_prefix("event:") {
            return [
                "turnLeft",
                "turnRight",
                "slow",
                "slowRight",
                "driftLeft",
                "driftRight",
                "booster",
                "waterbomb",
                "waterfly",
                "devil",
                "devil0",
                "devil1",
                "devil2",
                "swaterbomb",
                "ufo",
            ]
            .contains(&name);
        }
        if [
            "devil0",
            "devil1",
            "boostAI1",
            "boostAI2",
            "trap1",
            "trap2",
            "trap3",
            "trap4",
            "banana1",
            "slowAI5008",
        ]
        .contains(&tag)
        {
            return true;
        }
        tag.strip_prefix("cloud")
            .is_some_and(|v| !v.is_empty() && v.len() <= 3 && v.bytes().all(|b| b.is_ascii_digit()))
    }
    pub(super) fn license_surface<C: ItemContext>(
        &mut self,
        world: &mut C,
        tag: &str,
        phase: f64,
        position: Option<[f64; 3]>,
        stage: Option<StageSurfaceSample>,
    ) -> Result<LicenseSurface, String> {
        let mut parts = tag.rsplitn(3, ':');
        let direction = parts.next().unwrap_or("");
        let transition = parts.next().unwrap_or("");
        let base = parts
            .next()
            .filter(|_| {
                ["next", "prev"].contains(&direction) && ["in", "out"].contains(&transition)
            })
            .unwrap_or(tag);
        if self.school_teammate_surface(base) {
            return Ok(LicenseSurface::empty(true));
        }
        if !self.accepts_license_surface(base) {
            return Ok(LicenseSurface::empty(false));
        }
        if transition != "in"
            || phase != 2.
            || self
                .entered
                .iter()
                .any(|entry| entry.tag == base && entry.at == self.now)
        {
            return Ok(LicenseSurface::empty(true));
        }
        if self.config.school_water_lesson()
            && ["event:waterbomb", "event:waterfly"].contains(&base)
        {
            let stage =
                stage.ok_or_else(|| err("School water script requires native start pose"))?;
            return self.school_water_surface(world, base, stage, position);
        }
        self.entered.retain(|entry| entry.tag != base);
        self.entered.push(SurfaceEntry {
            tag: base.into(),
            at: self.now,
        });
        let exam = self.config.exam_id().to_owned();
        let school_devil = self.config.school_devil_lesson() && base.starts_with("event:devil");
        if school_devil {
            // PARITY-LOCK(p3563-school-devil): runner 5 compares the suffix to
            //  (0xcc08fb), latches completion, and increments the index.
            let index = match base {
                "event:devil" | "event:devil0" => 0,
                "event:devil1" => 1,
                "event:devil2" => 2,
                _ => unreachable!("checked school surface"),
            };
            if index != self.school_devil_count {
                return Ok(LicenseSurface::empty(true));
            }
        }
        let position =
            position.ok_or_else(|| err("License surface lacks captured native position"))?;
        if (exam == "41" && ["devil0", "devil1"].contains(&base))
            || (self.config.school_shield_lesson() && base == "event:waterfly")
        {
            let key = format!("once:{base}");
            if self.entered.iter().any(|entry| entry.tag == key) {
                return Ok(LicenseSurface::empty(true));
            }
            self.entered.push(SurfaceEntry {
                tag: key,
                at: self.now,
            });
        }
        let initial_event = if exam == "41" && base.starts_with("cloud") {
            let key = format!("once:{base}");
            if self.entered.iter().any(|entry| entry.tag == key) {
                return Ok(LicenseSurface::empty(true));
            }
            let distance = base["cloud".len()..].parse::<f64>().map_err(err)?;
            let Some(position) = world.item_cloud_position(0, distance).map_err(err)? else {
                return Ok(LicenseSurface::empty(true));
            };
            let item = self.item_id("darkCloud")?;
            self.entered.push(SurfaceEntry {
                tag: key,
                at: self.now,
            });
            Self::event_args(
                StoryAction::Cast,
                item,
                vec![],
                position,
                -1,
                self.sequence as f64 + 1.,
                Some(ItemOwner::stage(StageLauncher::None, "local")),
            )
        } else if school_devil
            || match exam.as_str() {
                "12" => base == "event:waterfly",
                "21" => base == "event:devil",
                "23" => ["event:waterbomb", "event:waterfly"].contains(&base),
                "41" => ["devil0", "devil1"].contains(&base),
                _ => false,
            }
        {
            let name = if exam == "41" || school_devil {
                "devil"
            } else {
                base.strip_prefix("event:").unwrap()
            };
            let item = self.item_id(if name == "swaterbomb" {
                "timebomb"
            } else {
                name
            })?;
            let event_id = self.sequence as f64 + 1.;
            self.push_shot(Shot {
                item,
                targets: vec!["local".into()],
                position,
                event_id,
                owner: Some(ItemOwner::stage(StageLauncher::None, "local")),
                area: false,
                extra: if exam == "23" && item == 9 {
                    ShotEffects::follow("local".into())
                } else {
                    Default::default()
                },
                due: self.now
                    + self.life(
                        item,
                        if rules::devil(item) {
                            "Preaffect"
                        } else {
                            "Use"
                        },
                    ),
                until: self.now
                    + self.life(
                        item,
                        if rules::devil(item) {
                            "Preaffect"
                        } else {
                            "Use"
                        },
                    )
                    + self.life(item, "Set"),
            });
            if school_devil {
                self.school_devil_count += 1;
            }
            Self::event_args(
                StoryAction::Cast,
                item,
                vec!["local".into()],
                position,
                -1,
                event_id,
                Some(ItemOwner::stage(StageLauncher::None, "local")),
            )
        } else {
            return Ok(LicenseSurface::empty(true));
        };
        self.push(Program::Done, false);
        let mut effect = ContinuationEffect::Event(initial_event);
        let mut events = vec![];
        for _ in 0..16 {
            let args = match effect {
                ContinuationEffect::Done(_) => {
                    return Ok(LicenseSurface {
                        accepted: true,
                        events,
                    });
                }
                ContinuationEffect::Random { .. } => {
                    return Err(err("License surface requested unexpected entropy"));
                }
                ContinuationEffect::Event(args) => args,
            };
            events.push(self.publish_license_surface_event(world, args, self.now)?);
            // Surface events complete synchronously. Only the ABI continuation
            // accepts a listener receipt, and the surface returns its publications.
            effect = self.drive(world, None)?;
        }
        Err(err("License service event budget"))
    }
    fn publish_license_surface_event<C: ItemContext>(
        &mut self,
        world: &mut C,
        args: StoryEvent,
        at: f64,
    ) -> Result<NativeItemEvent, String> {
        if finite_vector(args.position).is_none() || !at.is_finite() {
            return Err(err("Invalid item event pose or clock"));
        }
        let local_cast = (args.action == StoryAction::Cast
            && matches!(&args.owner, ItemOwner::Kart(id) if id == "local"))
        .then_some(args.item);
        let mut header = self.publish_event_header(world, args.owner)?;
        header.at_ms = at;
        self.apply_license_event(
            world,
            local_cast,
            args.targets
                .iter()
                .filter(|_| args.action == StoryAction::Hit)
                .map(String::as_str),
        )?;
        Ok(NativeItemEvent(PublishedEvent {
            header,
            slots: self.slots.clone(),
            slot_ready_at: self.modern.ready.clone(),
            fields: EventFields {
                action: args.action,
                item: i64::from(args.item),
                targets: args.targets,
                position: args.position,
                cube: i64::from(args.cube),
                event_id: args.event_id,
                effects: args.effects,
            },
        }))
    }
    fn school_water_surface<C: ItemContext>(
        &mut self,
        world: &mut C,
        tag: &str,
        stage: StageSurfaceSample,
        position: Option<[f64; 3]>,
    ) -> Result<LicenseSurface, String> {
        // PARITY-LOCK(p3563-school-13): 0xcc0a60..0xcc0b76 launches five
        // bombs from the initial caster at 100 + 20*i metres. The clock
        // offsets are relative to the same frame as the course event.
        let (name, casts, next) = match (self.school_water_stage, tag) {
            (WaterStage::Start, "event:waterbomb") => {
                let casts = (0..5)
                    .map(|i| {
                        let end = world
                            .item_stage_route(stage.start_position, 100. + 20. * f64::from(i))
                            .map_err(err)?;
                        Ok((stage.at + (f64::from(i) - 4.) * 100., end))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                ("waterBomb", casts, WaterStage::Bombs)
            }
            (WaterStage::Bombs, "event:waterfly") => {
                // 0xcc0c9e..0xcc0cb3 latches the route objective on cast.
                let position = position.ok_or_else(|| err("School waterfly position missing"))?;
                ("waterFly", vec![(stage.at, position)], WaterStage::Fly)
            }
            _ => return Ok(LicenseSurface::empty(true)),
        };
        let item = self.item_id(name)?;
        if self.shots.len() + casts.len() > 64 {
            return Err(err("School water script attack capacity"));
        }
        let targets = if next == WaterStage::Fly {
            vec!["local".into()]
        } else {
            vec![]
        };
        let source = ItemOwner::stage(StageLauncher::None, "local");
        let mut events = Vec::with_capacity(casts.len());
        for (at, end) in casts {
            let event_id = self.sequence as f64 + 1.;
            let due = at + self.life(item, "Use");
            let cast = Self::event_args(
                StoryAction::Cast,
                item,
                targets.clone(),
                end,
                -1,
                event_id,
                Some(source.clone()),
            );
            events.push(self.publish_license_surface_event(world, cast, at)?);
            self.push_shot(Shot {
                item,
                targets: targets.clone(),
                position: end,
                event_id,
                owner: Some(source.clone()),
                area: next == WaterStage::Bombs,
                extra: ShotEffects::default(),
                due,
                until: due + self.life(item, "Set"),
            });
        }
        self.school_water_stage = next;
        Ok(LicenseSurface {
            accepted: true,
            events,
        })
    }
    pub fn license_surface_native<C: ItemContext>(
        &mut self,
        world: &mut C,
        input: LicenseSurfaceInput<'_>,
    ) -> Result<Vec<NativeItemEvent>, String> {
        finite_vector(input.driver.scales).ok_or_else(|| err("Invalid native item scales"))?;
        let context = self.next_context + 1;
        let previous = self.local_driver.replace(input.driver);
        self.config.phase = input.phase;
        let result = self.license_surface(
            world,
            input.tag,
            input.phase.into(),
            finite_vector(input.position),
            Some(input.stage),
        );
        self.local_driver = previous;
        if result.is_err() {
            self.runs.retain(|run| run.context != context);
        }
        result.map(|surface| surface.events)
    }
}

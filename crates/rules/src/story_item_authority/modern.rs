//! Complete P872 single-player item authority continuations. Each event is
//! yielded before the next decision so listeners can mutate/reenter the owner.
use super::enchant_rules;
use super::rules::*;
use super::*;
use crate::scenario_ai::PlacementKind;
use effect_wire::GearEffect;
use equipment_rules::GearKind;
pub(super) enum Step {
    Done,
    Continue,
    Draw(u32),
    Event(StoryEvent),
}

impl NativeTask {
    pub(super) fn emit(event: StoryEvent) -> Self {
        Self::Event {
            event: Some(event),
            next: None,
            transaction_id: None,
        }
    }
}
macro_rules! choose {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(total) => return Ok(Step::Draw(total)),
        }
    };
}
mod flight;
mod scenario;

pub(super) fn exact_item(v: &Value) -> Option<i32> {
    v.as_f64()
        .filter(|v| {
            v.is_finite() && v.fract() == 0. && *v >= i32::MIN as f64 && *v <= i32::MAX as f64
        })
        .map(|v| v as i32)
}
fn valid_map_contacts(rows: &[Value]) -> bool {
    rows.len() <= 2048
        && rows.iter().all(|v| {
            v.get("mapKind").is_none()
                && exact_item(&v["item"]).is_some_and(|i| [8, 17, 25, 37].contains(&i))
                && finite3(&v["position"]).is_some_and(|p| p.iter().all(|v| v.abs() <= 1e7))
                && v["radius"]
                    .as_f64()
                    .is_some_and(|r| r.is_finite() && r > 0. && r <= 1000.)
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestAction {
    Layout,
    Escape,
    MapContact,
    SirenContact,
    AimCancel,
    Reorder,
    ChangeSchoolItem,
    Skill,
    Collect,
    AimRelease,
    AimBegin,
    Use,
    Unknown,
}

struct LayoutRequest {
    slots: u32,
    map: Result<Vec<MapContact>, serde_json::Error>,
    bonus_card: Option<bool>,
    kit_count: Option<u8>,
}

impl LayoutRequest {
    fn from_wire(wire: &Value) -> Option<Self> {
        let rows = match &wire["mapItems"] {
            Value::Null => &[][..],
            Value::Array(rows) if valid_map_contacts(rows) => rows.as_slice(),
            _ => return None,
        };
        let slots = wire
            .get("slotChangerCount")
            .filter(|value| !value.is_null())
            .map_or(Some(0), Value::as_u64)?;
        Some(Self {
            slots: u32::try_from(slots).ok()?,
            map: rows.iter().map(MapContact::deserialize).collect(),
            bonus_card: wire["bonusCard"].as_bool(),
            kit_count: wire.get("kitCount").map_or(Some(0), |value| {
                value
                    .as_f64()
                    .filter(|n| (0. ..=2.).contains(n) && n.fract() == 0.)
                    .map(|n| n as u8)
            }),
        })
    }
}

#[derive(Clone, Copy)]
enum Placement {
    Missing,
    Point([f64; 3]),
    Invalid,
}

pub(super) struct ItemRequest<'a> {
    story: bool,
    action: RequestAction,
    layout: Option<LayoutRequest>,
    target: &'a str,
    event_id: f64,
    item: Option<i32>,
    strokes: Option<u32>,
    map_item: Option<usize>,
    cube: Option<usize>,
    transaction: Result<Option<&'a str>, &'static str>,
    position: Option<[f64; 3]>,
    placements: Option<Vec<Placement>>,
    placement_basis: Option<[serde_json::Number; 9]>,
    rolling: Option<RollingSource>,
    rolling_end: Option<[serde_json::Number; 9]>,
}

impl<'a> ItemRequest<'a> {
    pub(super) fn from_wire(wire: &'a Value) -> Self {
        let action = match wire["action"].as_str() {
            Some("layout") => RequestAction::Layout,
            Some("escape") => RequestAction::Escape,
            Some("map-contact") => RequestAction::MapContact,
            Some("siren-contact") => RequestAction::SirenContact,
            Some("aim-cancel") => RequestAction::AimCancel,
            Some("reorder") => RequestAction::Reorder,
            Some("change-school-item") => RequestAction::ChangeSchoolItem,
            Some("skill") => RequestAction::Skill,
            Some("collect") => RequestAction::Collect,
            Some("aim-release") => RequestAction::AimRelease,
            Some("aim-begin") => RequestAction::AimBegin,
            Some("use") => RequestAction::Use,
            _ => RequestAction::Unknown,
        };
        let transaction = match &wire["transactionId"] {
            Value::Null => Ok(None),
            Value::String(id) if !id.is_empty() && id.len() <= 160 => Ok(Some(id.as_str())),
            _ => Err("INVALID_ITEM_TRANSACTION"),
        };
        let story = wire["roomId"] == "story" && wire["raceId"] == "story";
        Self {
            story,
            action,
            layout: if story && action == RequestAction::Layout {
                LayoutRequest::from_wire(wire)
            } else {
                None
            },
            target: wire["targetId"].as_str().unwrap_or(""),
            event_id: wire["eventId"].as_f64().unwrap_or(0.),
            item: exact_item(&wire["item"]),
            strokes: wire["strokes"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok()),
            map_item: wire["mapItem"].as_u64().map(|index| index as usize),
            cube: wire["cube"].as_u64().map(|index| index as usize),
            transaction,
            position: finite3(&wire["position"]),
            placements: wire["placements"]
                .as_array()
                .filter(|points| points.len() <= 3)
                .map(|points| {
                    points
                        .iter()
                        .map(|point| {
                            if point.is_null() {
                                Placement::Missing
                            } else {
                                finite3(point).map_or(Placement::Invalid, Placement::Point)
                            }
                        })
                        .collect()
                }),
            placement_basis: placement_basis(&wire["placementBasis"]),
            rolling: RollingSource::read(&wire["rolling"]),
            rolling_end: placement_basis(&wire["rollingEnd"]),
        }
    }
}

fn event(
    action: StoryAction,
    item: i32,
    targets: Vec<String>,
    position: [f64; 3],
    cube: i32,
    event: f64,
    owner: impl Into<ItemOwner>,
    effects: EventEffects,
) -> StoryEvent {
    let mut row = Owner::event_args(
        action,
        item,
        targets,
        position,
        cube,
        event,
        Some(owner.into()),
    );
    row.effects = effects;
    row
}
fn simple(action: StoryAction, p: [f64; 3]) -> StoryEvent {
    Owner::event_args(action, -1, vec![], p, -1, 0., None)
}
impl Owner {
    pub(super) fn opponent(&self, owner: &str, p: &Player, players: &[Player]) -> bool {
        let source = players.iter().find(|p| p.id == owner);
        p.id != owner
            && !p.finished
            && (!self.config.team_mode
                || source.and_then(|p| p.team).is_none()
                || p.team.is_none()
                || source.unwrap().team != p.team)
    }
    fn allies(&self, owner: &str, players: &[Player]) -> Vec<String> {
        let team = players.iter().find(|p| p.id == owner).and_then(|p| p.team);
        players
            .iter()
            .filter(|p| {
                !p.finished
                    && (p.id == owner || self.config.team_mode && team.is_some() && p.team == team)
            })
            .map(|p| p.id.clone())
            .collect()
    }
    pub(super) fn ready(&self, i: usize) -> bool {
        self.modern.ready.get(i).copied().unwrap_or(0.) <= self.now
    }
    fn consume_slot(&mut self) {
        // P3563 RiderSchoolItemStage 0xcc45b3..0xcc45db skips the
        // inventory pop when the lesson's nonLimitItem flag is set.
        if self
            .config
            .license_exam
            .as_ref()
            .is_some_and(|exam| exam.parameters.non_limit_item)
        {
            return;
        }
        self.slots.remove(0);
        self.slots.push(-1);
        if !self.modern.ready.is_empty() {
            self.modern.ready.remove(0);
        }
        self.modern.ready.resize(self.slots.len(), 0.);
    }
    fn gain(&mut self, item: i32) -> bool {
        if let Some(i) = self.slots.iter().position(|v| *v < 0) {
            self.slots[i] = item;
            self.modern.ready.resize(self.slots.len(), 0.);
            self.modern.ready[i] = self.now + 500.;
            true
        } else {
            false
        }
    }
    pub(super) fn remember_hit(&mut self, id: &str, item: i32, event: f64, map: Option<usize>) {
        if !stroke(item)
            || self
                .modern
                .hits
                .get(id)
                .is_some_and(|v| self.now < v.at + v.life)
        {
            return;
        }
        let life = self.life(item, "Affect");
        self.modern.hits.insert(
            id.into(),
            Hit {
                item,
                event,
                at: self.now,
                life,
                map,
            },
        );
        if id == "local" && infected(item) {
            self.modern
                .lock(event, self.now, life + self.life(item, "PostAffect"));
        }
    }
    fn rocket_count(&self, p: &Player, item: i32) -> usize {
        let two = self
            .config
            .rules
            .capabilities
            .kart(p.equipment.kart)
            .has_two_rocket
            || enchant_rules::two_rocket(&self.config.rules.enchant, &p.equipment);
        if item == 7 && two {
            2
        } else {
            1
        }
    }
    pub(super) fn request_modern<C: ItemContext>(
        &mut self,
        world: &mut C,
        request: ItemRequest<'_>,
    ) -> Result<NativeTask, String> {
        if self.dead || !request.story {
            return Err(err("ITEM_RACE_NOT_ACTIVE"));
        }
        let players = self.players(world)?;
        let local = &players[0];
        let action = request.action;
        if action == RequestAction::Layout {
            let layout = request.layout.ok_or_else(|| err("INVALID_ITEM_LAYOUT"))?;
            let kit_count = self
                .config
                .ai_team_special
                .is_some()
                .then(|| layout.kit_count.ok_or_else(|| err("INVALID_ITEM_LAYOUT")))
                .transpose()?;
            self.slot_changer_count.get_or_insert(layout.slots);
            self.modern.map = layout.map.map_err(err)?;
            if let Some(count) = kit_count {
                self.modern.kit_count.get_or_insert(count);
            }
            if let Some(enabled) = layout.bonus_card {
                self.config.players[0].equipment.set_bonus_card(enabled);
            }
            return Ok(NativeTask::emit(simple(StoryAction::Sync, local.position)));
        }
        if self.phase(world)? != 2 || local.finished {
            return Err(err("ITEM_RACE_NOT_ACTIVE"));
        }
        if action == RequestAction::Skill {
            return self
                .cast_special_kit(&players)
                .map(NativeTask::emit)
                .ok_or_else(|| err("ITEM_NOT_AVAILABLE"));
        }
        if action == RequestAction::Escape {
            let Some(Hit {
                item,
                event,
                at,
                life,
                map,
            }) = self.modern.hits.get("local").copied()
            else {
                return Err(err("ITEM_NOT_AVAILABLE"));
            };
            let minimum = if item == 4 { 7 } else { 11 };
            if request.item != Some(item)
                || request.event_id != event
                || request.strokes.is_none_or(|strokes| strokes < minimum)
                || self.now
                    < at + (life as u32 >> 1) as f64
                        + if [20, 21, 22].contains(&item) {
                            250.
                        } else {
                            0.
                        }
                || self.now >= at + life
            {
                return Err(err("ITEM_NOT_AVAILABLE"));
            }
            self.modern.hits.remove("local");
            if infected(item) {
                self.modern
                    .lock(event, self.now, self.life(item, "PostAffect"));
            }
            return Ok(NativeTask::emit(event_args_escape(
                item,
                event,
                local.position,
                map,
            )));
        }
        if action == RequestAction::MapContact {
            let index = request
                .map_item
                .ok_or_else(|| err("ITEM_MAP_UNAVAILABLE"))?;
            let mut source = self
                .modern
                .map
                .get(index)
                .cloned()
                .ok_or_else(|| err("ITEM_MAP_UNAVAILABLE"))?;
            if let Some(binding) = self.config.map_sources.get(index).and_then(Option::as_ref) {
                source.position = world
                    .item_map_position(binding.scene, binding.node)
                    .ok_or_else(|| err("Missing resident map item pose"))?;
            }
            if distance(local.position, source.position) > source.radius
                || self
                    .modern
                    .map_ready
                    .get(&index)
                    .is_some_and(|v| *v > self.now)
            {
                return Err(err("ITEM_MAP_UNAVAILABLE"));
            }
            let defense = self.modern.defend("local", self.now, ProtectionMode::All);
            if defense.is_some_and(|p| [10, 18].contains(&p.item)) {
                self.shields.retain(|row| row.player != "local");
            }
            return Ok(NativeTask::MapHit(MapHit {
                source,
                index,
                protection: defense,
            }));
        }
        if action == RequestAction::SirenContact {
            return self.siren_contact(&players, request.event_id, request.target);
        }
        if action == RequestAction::AimCancel {
            if self.modern.held.is_none_or(|v| v.event != request.event_id) {
                return Err(err("ITEM_NOT_AVAILABLE"));
            }
            self.modern.held = None;
            return Ok(NativeTask::emit(simple(StoryAction::Sync, local.position)));
        }
        if action == RequestAction::ChangeSchoolItem {
            // PARITY-LOCK(p3563-school-19): runner 9 consumes the held item
            // at 0xcc48ea, clears its single card at 0xcc491b, and issues
            // the authored replacement from  at 0xcc4947.
            let name = self
                .config
                .school_change_item()
                .ok_or_else(|| err("ITEM_NOT_AVAILABLE"))?;
            if self.slot_changer_count != Some(1)
                || self.slots[0] < 0
                || !self.ready(0)
                || self.modern.blocked(self.now)
            {
                return Ok(NativeTask::emit(simple(StoryAction::Sync, local.position)));
            }
            self.slots[0] = self.item_id(name)?;
            self.modern.ready[0] = self.now;
            self.slot_changer_count = Some(0);
            return Ok(NativeTask::emit(simple(StoryAction::Sync, local.position)));
        }
        if action == RequestAction::Reorder {
            if self.modern.blocked(self.now) {
                return Err(err("ITEM_NOT_AVAILABLE"));
            }
            let transaction_id = request.transaction.map_err(err)?.map(str::to_owned);
            let action = if self.slot_changer_count.unwrap_or(0) == 0
                || self.slots.len() < 2
                || self.slots[0] < 0
                || self.slots[1] < 0
                || self.slots[0] == self.slots[1]
                || !self.ready(0)
                || !self.ready(1)
            {
                StoryAction::Sync
            } else {
                self.slot_changer_count = self.slot_changer_count.map(|v| v - 1);
                self.slots.swap(0, 1);
                self.modern.ready.resize(self.slots.len(), 0.);
                self.modern.ready.swap(0, 1);
                StoryAction::Reorder
            };
            return Ok(NativeTask::Event {
                event: Some(simple(action, local.position)),
                next: None,
                transaction_id,
            });
        }
        if action == RequestAction::Collect {
            let index = request.cube.ok_or_else(|| err("ITEM_CUBE_UNAVAILABLE"))?;
            let cube = self
                .config
                .cubes
                .get(index)
                .copied()
                .ok_or_else(|| err("ITEM_CUBE_UNAVAILABLE"))?;
            if self.config.effects_only
                || !self.cube_available(index)
                || distance(local.position, cube) > self.cube_radius()
            {
                return Err(err("ITEM_CUBE_UNAVAILABLE"));
            }
            if let Some(empty) = self.slots.iter().position(|v| *v == -1) {
                let gap = self.order(world)?.first().map_or(0., |p| p.progress) - local.progress;
                let group = if gap >= 500. {
                    CubeRank::LowRank
                } else if gap >= 300. {
                    CubeRank::MidRank
                } else {
                    CubeRank::HighRank
                };
                let rows = self.weights(index)?;
                let total = rows.total(group);
                if total <= 0. {
                    return Err(err("Original story item probability empty"));
                }
                return Ok(NativeTask::Collect(Collect {
                    input: CollectInput {
                        cube: index,
                        empty,
                        group,
                        rows,
                        total: if total.is_finite() { total as u32 } else { 0 },
                        kart: local.equipment.kart,
                    },
                    phase: CollectPhase::Select,
                }));
            }
            self.eat_cube(index);
            return Ok(NativeTask::emit(event(
                StoryAction::Collect,
                -1,
                vec![],
                cube,
                index as i32,
                0.,
                "local",
                EventEffects::default(),
            )));
        }
        if self.modern.blocked(self.now) {
            return Err(err("ITEM_NOT_AVAILABLE"));
        }
        let release = action == RequestAction::AimRelease;
        if if release {
            self.modern.held.is_none_or(|v| v.event != request.event_id)
        } else {
            !matches!(action, RequestAction::Use | RequestAction::AimBegin)
                || self.modern.held.is_some()
                || self.slots[0] < 0
                || !self.ready(0)
        } {
            return Err(err("ITEM_NOT_AVAILABLE"));
        }
        let item = if release {
            self.modern.held.unwrap().item
        } else {
            self.slots[0]
        };
        let count = if item == 37 {
            2
        } else if [17, 45].contains(&item) {
            3
        } else {
            self.rocket_count(local, item)
        };
        if action == RequestAction::AimBegin {
            if !aimed(item) || self.shots.len() + count > 64 {
                return Err(err("ITEM_NOT_AVAILABLE"));
            }
            self.consume_slot();
            let event_id = self.sequence as f64 + 1.;
            self.modern.held = Some(HeldAim {
                item,
                event: event_id,
            });
            return Ok(NativeTask::emit(event(
                StoryAction::Aim,
                item,
                vec![],
                local.position,
                -1,
                event_id,
                "local",
                EventEffects::default(),
            )));
        }
        let order = self.order(world)?;
        let peers = order
            .iter()
            .filter(|p| self.opponent("local", p, &players))
            .collect::<Vec<_>>();
        let target = peers.iter().find(|p| p.id == request.target);
        let local_index = order.iter().position(|p| p.id == "local").unwrap_or(0);
        let ahead = order[..local_index]
            .iter()
            .filter(|p| self.opponent("local", p, &players))
            .collect::<Vec<_>>();
        let mut position = local.position;
        let mut positions = None;
        let mut missing_oil_placement = false;
        let mut effects = CastEffects::default();
        let targets = if [6, 31, 10, 18, 36, 24].contains(&item) || timer_bomb(item) {
            vec!["local".into()]
        } else if [11, 12].contains(&item) {
            self.allies("local", &players)
        } else if devil(item) {
            peers.iter().map(|p| p.id.clone()).collect()
        } else if [26, 33].contains(&item) {
            order
                .first()
                .filter(|p| self.opponent("local", p, &players))
                .map(|p| vec![p.id.clone()])
                .unwrap_or_default()
        } else if [3, 4].contains(&item) {
            vec![if item == 3 {
                ahead.first()
            } else {
                ahead.last()
            }
            .ok_or_else(|| err("ITEM_NO_TARGET"))?
            .id
            .clone()]
        } else if aimed(item) {
            if !request.target.is_empty() && target.is_none() && !release {
                return Err(err("ITEM_NO_TARGET"));
            }
            target.map(|p| vec![p.id.clone()]).unwrap_or_default()
        } else if [17, 37, 45].contains(&item) {
            let points = request
                .placements
                .filter(|points| points.len() == count)
                .ok_or_else(|| err("INVALID_ITEM_POSITION"))?;
            let radius = if item == 37 { 104. } else { 162. };
            positions = Some(
                points
                    .into_iter()
                    .map(|point| match point {
                        Placement::Missing => Ok(None),
                        Placement::Point(point) => {
                            if distance(position, point) > radius {
                                Err(err("INVALID_ITEM_POSITION"))
                            } else {
                                Ok(Some(point))
                            }
                        }
                        Placement::Invalid => Err(err("INVALID_ITEM_POSITION")),
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            );
            vec![]
        } else if item == 46 {
            let points = request
                .placements
                .filter(|points| points.len() == 1)
                .ok_or_else(|| err("INVALID_ITEM_POSITION"))?;
            effects.placement_basis = Some(
                request
                    .placement_basis
                    .ok_or_else(|| err("INVALID_ITEM_POSITION"))?,
            );
            match points[0] {
                Placement::Missing => missing_oil_placement = true,
                Placement::Point(point) if distance(local.position, point) <= 101. => {
                    position = point
                }
                _ => return Err(err("INVALID_ITEM_POSITION")),
            }
            vec![]
        } else if [0, 1, 43, 8, 25].contains(&item) {
            position = request
                .position
                .filter(|p| distance(local.position, *p) <= self.state_size("cube", "Stay") * 2.)
                .ok_or_else(|| err("Invalid story item drop"))?;
            vec![]
        } else if rolling(item) {
            let end = request
                .position
                .ok_or_else(|| err("Original rolling bomb lacks road sampling"))?;
            let invalid = || err("Original rolling bomb lacks road sampling");
            let source = request.rolling.ok_or_else(invalid)?;
            let end_basis = request.rolling_end.ok_or_else(invalid)?;
            let life = self.life(item, "Use");
            if distance(source.position, position) > 25.
                || distance(source.position, end)
                    > 4. + (source.speed + 55.) * life / 1000. + 3. * (life / 2.).ceil()
            {
                return Err(invalid());
            }
            effects.rolling = Some(source.words);
            effects.rolling_end = Some(end_basis);
            position = end;
            vec![]
        } else if route_bomb(item) {
            position = if let Some(p) = local.water_bomb_position {
                p
            } else {
                world
                    .item_route(
                        local
                            .route_actor
                            .ok_or_else(|| err("Original water bomb lacks native route owner"))?,
                    )
                    .map_err(err)?
            };
            vec![]
        } else {
            return Err(err("Original story item kind not admitted"));
        };
        if ![6, 31, 10, 18, 36, 11, 12].contains(&item)
            && self.shots.len() + self.modern.sirens.len() + self.modern.areas.len() + count > 64
        {
            return Err(err("Story item capacity"));
        }
        if release {
            self.modern.held = None;
        } else {
            self.consume_slot();
        }
        if !(aimed(item) || [33, 26].contains(&item)) || !targets.is_empty() {
            let event_id = self.sequence as f64 + 1.;
            if [10, 18, 36, 11].contains(&item) {
                let life = self.life(
                    item,
                    if [10, 18].contains(&item) {
                        "Use"
                    } else {
                        "Affect"
                    },
                );
                for id in &targets {
                    self.modern
                        .protect(id.clone(), item, event_id, self.now, life);
                    if item == 11 {
                        set_protection_deadline(&mut self.angels, id.clone(), self.now + life);
                    } else if item != 36 {
                        set_protection_deadline(&mut self.shields, id.clone(), self.now + life);
                    }
                }
            }
            if item == 12 {
                self.cancel_ufo(&targets);
            }
            if item == 24 {
                self.modern
                    .siren_enter("local".into(), event_id, self.now, self.life(24, "Use"));
            }
        }
        let positions = positions.unwrap_or_else(|| vec![Some(position); count]);
        Ok(NativeTask::Cast(Cast {
            item,
            npc: None,
            equipment_kart: local.equipment.kart,
            targets,
            positions,
            missing_oil_placement,
            effects,
            cursor: 0,
            phase: CastPhase::Equipment,
            emitted: false,
        }))
    }
    fn cube_radius(&self) -> f64 {
        let radius = self.config.cube_radius;
        if radius.is_finite() && radius > 0. {
            radius
        } else {
            self.state_size("cube", "Stay")
        }
    }
    fn cube_available(&self, index: usize) -> bool {
        !self
            .eaten
            .iter()
            .any(|row| row.cube == index && self.now < row.ready_at)
    }
    fn eat_cube(&mut self, index: usize) {
        let ready_at = self.now
            + self
                .item_state("cube", "Eaten")
                .map_or(0., |state| state.life);
        self.eaten.retain(|row| row.cube != index);
        self.eaten.push(CubeCooldown {
            cube: index,
            ready_at,
        });
    }
    pub(super) fn scenario_cubes_enabled(&self) -> bool {
        !self.config.effects_only
            && !self
                .config
                .license_exam
                .as_ref()
                .is_some_and(|exam| exam.kind == 4)
            && self.config.scenario_handle > 0
            && !self.config.cubes.is_empty()
    }
    pub(super) fn collect_scenario_cubes(
        &mut self,
        players: &[Player],
        countdown: bool,
    ) -> Vec<StoryEvent> {
        if !self.scenario_cubes_enabled() {
            return vec![];
        }
        let radius = self.state_size("cube", "Stay");
        let roster = self.config.players.iter();
        let drivers = players
            .iter()
            .filter(|player| {
                player.id != "local"
                    && player.active == Some(true)
                    && !player.finished
                    && (!countdown || player.moving)
                    && roster.clone().any(|binding| {
                        binding.id.as_str() == player.id
                            && binding.actor > 0
                            && binding.target_handle == 0
                    })
            })
            .collect::<Vec<_>>();
        if drivers.is_empty() {
            return vec![];
        }
        let count = self.config.cubes.len();
        let mut events = vec![];
        for index in 0..count {
            let Some(position) = self.config.cubes.get(index).copied() else {
                continue;
            };
            if !self.cube_available(index) {
                continue;
            }
            if let Some(driver) = drivers
                .iter()
                .find(|driver| distance(driver.position, position) <= radius)
            {
                self.eat_cube(index);
                events.push(event(
                    StoryAction::Collect,
                    -1,
                    vec![],
                    position,
                    index as i32,
                    0.,
                    &driver.id,
                    EventEffects::default(),
                ));
            }
        }
        events
    }
    pub(super) fn cancel_ufo(&mut self, targets: &[String]) {
        self.modern.clear_ufo_area(targets);
        for shot in &mut self.shots {
            clear_ufo_targets(shot.item, &mut shot.targets, targets);
        }
        for update in self
            .runs
            .iter_mut()
            .filter_map(|run| run.program.shot_update())
        {
            for shot in &mut update.queue {
                clear_ufo_targets(shot.item, &mut shot.targets, targets);
            }
        }
    }
    pub(super) fn modern_npc<C: ItemContext>(
        &mut self,
        world: &mut C,
        item: Option<i32>,
        actor_id: &str,
        target_id: &str,
    ) -> Result<Program, String> {
        let Some(item) = item else {
            return Ok(Program::Done);
        };
        if self.shots.len() > 60
            || self.phase(world)? != 2
            || self
                .config
                .rules
                .definitions
                .get(&item.to_string())
                .is_none()
        {
            return Ok(Program::Done);
        }
        let players = self.players(world)?;
        let Some(actor) = players.iter().find(|p| p.id == actor_id) else {
            return Ok(Program::Done);
        };
        let Some(target) = players.iter().find(|p| p.id == target_id) else {
            return Ok(Program::Done);
        };
        if actor.id == "local"
            || actor.finished
            || target.finished
            || ![6, 10, 11, 12, 13].contains(&item) && !self.opponent(&actor.id, target, &players)
        {
            return Ok(Program::Done);
        }
        let targets = vec![if [6, 10, 11, 12, 13].contains(&item) {
            actor.id.clone()
        } else {
            target.id.clone()
        }];
        if item == 10 {
            let life = self.life(10, "Use");
            self.modern.protect(
                actor.id.clone(),
                10,
                self.sequence as f64 + 1.,
                self.now,
                life,
            );
            set_protection_deadline(&mut self.shields, actor.id.clone(), self.now + life);
        }
        let center =
            if item == 9 {
                if let Some(p) = actor.water_bomb_position {
                    p
                } else {
                    world
                        .item_route(actor.route_actor.ok_or_else(|| {
                            err("Original AI water bomb lacks native route owner")
                        })?)
                        .map_err(err)?
                }
            } else if [0, 4, 7, 8, 17].contains(&item) {
                actor.position
            } else {
                target.position
            };
        let positions = if [8, 17, 25].contains(&item) {
            let fleet = self.config.scenario_handle;
            let index = actor
                .route_actor
                .and_then(|id| id.checked_sub(1))
                .ok_or_else(|| err("Ground item lacks a scenario actor"))?;
            self.scenario_ground_positions(world, fleet, index, item)?
        } else {
            vec![center; self.rocket_count(actor, item)]
        };
        Ok(Program::native(NativeTask::Cast(Cast {
            item,
            npc: Some(actor.id.clone()),
            equipment_kart: actor.equipment.kart,
            targets,
            positions: positions.into_iter().map(Some).collect(),
            missing_oil_placement: item == 46,
            effects: CastEffects::default(),
            cursor: 0,
            phase: CastPhase::Equipment,
            emitted: false,
        })))
    }
    pub(super) fn collect_step<C: ItemContext>(
        &mut self,
        world: &mut C,
        task: &mut Collect,
        d: &mut Entropy,
    ) -> Result<Step, String> {
        let players = self.players(world)?;
        let local = &players[0];
        let context = self.config.enchant_context();
        let input = &task.input;
        let fixed = input.rows.fixed_item();
        match task.phase {
            CollectPhase::Select => {
                let selected = if let Some(item) = fixed {
                    item
                } else {
                    let roll = choose!(d.pick(input.total));
                    input
                        .rows
                        .choose(input.group, roll)
                        .filter(|item| *item >= 0)
                        .ok_or_else(|| err("Original story item probability exhausted"))?
                };
                task.phase = CollectPhase::Transform(selected);
                Ok(Step::Continue)
            }
            CollectPhase::Transform(selected) => {
                let mut item = if fixed.is_some() {
                    selected
                } else {
                    choose!(acquisition(
                        &self.config.rules,
                        input.kart,
                        &self.config.cloud_theme,
                        self.config.cloud_level,
                        selected,
                        d
                    ))
                };
                if let Some(gain) = choose!(enchant_rules::gain(
                    &self.config.rules.enchant,
                    &local.equipment,
                    enchant_rules::GainHook::Acquire,
                    item,
                    context,
                    d
                )) {
                    item = gain;
                }
                self.slots[input.empty] = item;
                self.modern.ready.resize(self.slots.len(), 0.);
                self.modern.ready[input.empty] = self.now + 500.;
                self.eat_cube(input.cube);
                task.phase = CollectPhase::Award(item);
                Ok(Step::Continue)
            }
            CollectPhase::Award(item) => {
                let amount = choose!(cube_coins(
                    &self.config.rules,
                    input.kart,
                    &local.equipment,
                    context,
                    d
                ));
                let position = self.config.cubes[input.cube];
                task.phase = CollectPhase::Done;
                Ok(Step::Event(event(
                    StoryAction::Collect,
                    item,
                    vec![],
                    position,
                    input.cube as i32,
                    0.,
                    "local",
                    EventEffects::collection(amount),
                )))
            }
            CollectPhase::Done => Ok(Step::Done),
        }
    }

    pub(super) fn cast_step<C: ItemContext>(
        &mut self,
        world: &mut C,
        task: &mut Cast,
        entropy: &mut Entropy,
    ) -> Result<Step, String> {
        let players = self.players(world)?;
        let local = &players[0];
        let item = task.item;
        let npc = task.npc.is_some();
        let owner = task.npc.as_deref().unwrap_or("local");
        let misfire = !npc && (aimed(item) || [26, 33].contains(&item)) && task.targets.is_empty();
        if matches!(task.phase, CastPhase::Done) {
            return Ok(Step::Done);
        }
        if task.cursor >= task.positions.len() {
            task.phase = CastPhase::Done;
            return Ok(if task.emitted {
                Step::Done
            } else if misfire {
                Step::Event(event(
                    StoryAction::Misfire,
                    item,
                    vec![],
                    local.position,
                    -1,
                    0.,
                    "local",
                    EventEffects::default(),
                ))
            } else {
                Step::Event(simple(StoryAction::Sync, local.position))
            });
        }
        if matches!(task.phase, CastPhase::Equipment) {
            if !npc && (misfire && aimed(item) || [5, 7].contains(&item)) {
                let gift = choose!(gift(
                    self.config.rules.firing_gains.gifts(),
                    task.equipment_kart,
                    item,
                    entropy
                ));
                if let Some(gift) = gift {
                    self.gain(gift);
                }
                if let Some(gift) = choose!(enchant_rules::gain(
                    &self.config.rules.enchant,
                    &local.equipment,
                    enchant_rules::GainHook::Firing,
                    item,
                    self.config.enchant_context(),
                    entropy
                )) {
                    self.gain(gift);
                }
            }
            task.phase = CastPhase::Emit;
            return Ok(Step::Continue);
        }
        let position = task.positions[task.cursor];
        task.cursor += 1;
        task.phase = CastPhase::Equipment;
        let Some(position) = position.filter(|_| !misfire) else {
            return Ok(Step::Continue);
        };
        let event_id = self.sequence as f64 + 1.;
        if task.missing_oil_placement {
            task.phase = CastPhase::Done;
            return Ok(Step::Event(event(
                StoryAction::Misfire,
                46,
                vec![],
                position,
                -1,
                event_id,
                "local",
                EventEffects::default(),
            )));
        }
        if ![6, 31, 10, 18, 36, 11, 12, 24].contains(&item) {
            self.push_shot(Shot {
                item,
                targets: task.targets.clone(),
                position,
                event_id,
                due: self.now + self.life(item, if devil(item) { "Preaffect" } else { "Use" }),
                until: self.now + self.life(item, "Use") + self.life(item, "Set"),
                owner: task.npc.as_ref().map(ItemOwner::from),
                area: false,
                extra: ShotEffects::cast(rolling(item), task.effects.placement_basis.clone()),
            });
        }
        task.emitted = true;
        let mut args = Owner::event_args(
            StoryAction::Cast,
            item,
            task.targets.clone(),
            position,
            -1,
            event_id,
            Some(owner.into()),
        );
        args.effects = task.effects.for_event();
        Ok(Step::Event(args))
    }

    pub(super) fn native_step<C: ItemContext>(
        &mut self,
        world: &mut C,
        task: &mut NativeTask,
        entropy: &mut Entropy,
        reply: &ContinuationReply,
    ) -> Result<Step, String> {
        match task {
            NativeTask::Collect(collect) => self.collect_step(world, collect, entropy),
            NativeTask::Cast(cast) => self.cast_step(world, cast, entropy),
            NativeTask::Event { event, next, .. } => {
                self.players(world)?;
                let Some(args) = event.take() else {
                    return Ok(Step::Done);
                };
                if let Some(gift) = next.take() {
                    *task = NativeTask::ReceivedGift(gift);
                }
                Ok(Step::Event(args))
            }
            NativeTask::Roads(_) => {
                let players = self.players(world)?;
                self.roads_step(world, task, entropy, &players)
            }
            NativeTask::Events { events, cursor } => {
                self.players(world)?;
                Ok(if let Some(args) = events.get(*cursor).cloned() {
                    *cursor += 1;
                    Step::Event(args)
                } else {
                    Step::Done
                })
            }
            NativeTask::MapHit(_) => self.map_hit_step(world, task, entropy),
            NativeTask::ReceivedGift(gift_task) => {
                let players = self.players(world)?;
                let local = &players[0];
                gift_task.contact_reply.get_or_insert_with(|| reply.clone());
                if !gift_task.pending {
                    return Ok(Step::Done);
                }
                let mut item = choose!(gift(
                    &self.config.rules.fired_gains,
                    local.equipment.kart,
                    gift_task.item,
                    entropy
                ));
                if item.is_none() {
                    item = choose!(enchant_rules::gain(
                        &self.config.rules.enchant,
                        &local.equipment,
                        enchant_rules::GainHook::Fired,
                        gift_task.item,
                        self.config.enchant_context(),
                        entropy
                    ));
                }
                gift_task.pending = false;
                Ok(if let Some(item) = item.filter(|item| self.gain(*item)) {
                    Step::Event(event(
                        StoryAction::Gain,
                        item,
                        vec!["local".into()],
                        local.position,
                        -1,
                        gift_task.event_id,
                        "local",
                        EventEffects::default(),
                    ))
                } else {
                    Step::Continue
                })
            }
        }
    }

    fn map_hit_step<C: ItemContext>(
        &mut self,
        world: &mut C,
        task: &mut NativeTask,
        d: &mut Entropy,
    ) -> Result<Step, String> {
        let NativeTask::MapHit(contact) = task else {
            unreachable!()
        };
        let players = self.players(world)?;
        let local = &players[0];
        let item = contact.source.item;
        let protection = contact.protection;
        let defense = protection.map(|p| p.item);
        let Mitigation {
            response,
            coins: amount,
        } = if defense.is_some() {
            Mitigation::default()
        } else if [17, 25].contains(&item) {
            choose!(mine(
                item,
                &self.config.rules,
                &local.equipment,
                true,
                self.config.ice_theme,
                self.config.enchant_context(),
                d
            ))
        } else {
            Mitigation {
                response: choose!(rules::defense(
                    item,
                    &self.config.rules,
                    &local.equipment,
                    self.config.ice_theme,
                    self.config.enchant_context(),
                    d
                )),
                coins: 0.,
            }
        };
        let phase = if amount > 0. {
            "EatBonus"
        } else if let Some(response) = response {
            response.phase.name()
        } else if defense.is_some() {
            if item == 25 {
                "Disappear"
            } else {
                "Shield"
            }
        } else {
            "Affect"
        };
        let index = contact.index;
        let duration = self.life(item, phase)
            + if item == 17 && phase == "Affect" {
                self.life(item, "AfterBoost")
            } else if item == 25 && phase == "Affect" {
                self.life(item, "Disappear")
            } else {
                0.
            };
        self.modern.map_ready.insert(index, self.now + duration);
        let blocked = defense.is_some()
            || response.is_some_and(|response| response.phase != ResponsePhase::EscapeAffect);
        let event_id = self.sequence as f64 + 1.;
        if !blocked && response.is_none() {
            self.remember_hit("local", item, event_id, Some(index));
        }
        let args = event(
            if blocked {
                StoryAction::Blocked
            } else {
                StoryAction::Hit
            },
            item,
            vec!["local".into()],
            contact.source.position,
            -1,
            event_id,
            "local",
            EventEffects::map_contact(index, protection, response, amount),
        );
        *task = NativeTask::ReceivedGift(ReceivedGift {
            item,
            event_id,
            pending: defense.is_none(),
            contact_reply: None,
        });
        Ok(Step::Event(args))
    }

    fn siren_contact(
        &mut self,
        players: &[Player],
        event_id: f64,
        target: &str,
    ) -> Result<NativeTask, String> {
        let owner = self
            .modern
            .siren_owner(event_id, self.now)
            .ok_or_else(|| err("ITEM_NOT_AVAILABLE"))?;
        let source = players.iter().find(|p| p.id == owner).unwrap();
        let target = players
            .iter()
            .find(|p| p.id == target)
            .ok_or_else(|| err("ITEM_NOT_AVAILABLE"))?;
        if source.finished
            || !self.opponent(&owner, target, players)
            || (source.id != "local" && target.id != "local")
            || self
                .modern
                .siren_until
                .get(&target.id)
                .is_some_and(|v| *v > self.now)
            || target.id != "local"
                && self
                    .modern
                    .oil
                    .get(&target.id)
                    .is_some_and(|v| *v > self.now)
            || !source.body.overlaps(&target.body)?
        {
            return Err(err("ITEM_NOT_AVAILABLE"));
        }
        let defense = self
            .modern
            .defend(&target.id, self.now, ProtectionMode::All);
        let next = self.sequence as f64 + 1.;
        if let Some(Defense {
            item,
            event_id: instance,
        }) = defense
        {
            if [10, 18].contains(&item) {
                self.shields.retain(|row| row.player != target.id);
            }
            return Ok(NativeTask::emit(event(
                StoryAction::Blocked,
                24,
                vec![target.id.clone()],
                target.position,
                -1,
                next,
                &owner,
                EventEffects::siren_defense(&target.id, item, instance),
            )));
        }
        self.modern
            .siren_until
            .insert(target.id.clone(), self.now + self.life(24, "Affect"));
        if target.id != "local" {
            self.modern
                .oil
                .insert(target.id.clone(), self.now + self.life(24, "Affect"));
        }
        Ok(NativeTask::Event {
            event: Some(event(
                StoryAction::Hit,
                24,
                vec![target.id.clone()],
                target.position,
                -1,
                next,
                &owner,
                EventEffects::default(),
            )),
            next: Some(ReceivedGift {
                item: 24,
                event_id: next,
                pending: target.id == "local",
                contact_reply: None,
            }),
            transaction_id: None,
        })
    }
}
fn event_args_escape(item: i32, id: f64, p: [f64; 3], map: Option<usize>) -> StoryEvent {
    event(
        StoryAction::Escape,
        item,
        vec!["local".into()],
        p,
        -1,
        id,
        "local",
        EventEffects::map(map),
    )
}
#[cfg(test)]
mod boundary_tests {
    use super::*;
    #[test]
    fn map_identity_and_geometry_are_validated_before_mutation() {
        let valid = json!({"item":17.0,"position":[0.,0.,0.],"radius":1000.});
        assert!(valid_map_contacts(&[valid.clone()]));
        for item in [
            json!(17.9),
            json!("17"),
            Value::Null,
            json!(-1),
            json!(2147483648u64),
        ] {
            let mut invalid = valid.clone();
            invalid["item"] = item;
            assert!(!valid_map_contacts(&[invalid]));
        }
        for radius in [0., -1., 1000.1] {
            let mut invalid = valid.clone();
            invalid["radius"] = json!(radius);
            assert!(!valid_map_contacts(&[invalid]));
        }
        assert_eq!(exact_item(&json!(29.0)), Some(29));
        assert_eq!(exact_item(&json!(29.9)), None);
    }
}

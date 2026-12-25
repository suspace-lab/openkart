//! Driving school and license objectives, trap assignments and NPC item placement.
use super::*;

/// Course objectives have a verdict phase separate from ordinary story driving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoursePhase {
    Countdown,
    Racing,
    Result,
}

impl CoursePhase {
    pub fn requests_stop(self, passed: Option<bool>) -> bool {
        self == Self::Result && passed == Some(false)
    }
}

#[derive(Clone, Copy)]
pub enum PlacementKind {
    Ground,
    Mines,
}

#[derive(Debug, PartialEq)]
pub enum ItemPlacements {
    Ground(Option<[f64; 3]>),
    Mines([Option<[f64; 3]>; 3]),
}

#[derive(Debug, PartialEq)]
pub struct TrapClaim {
    pub choices: u32,
}

impl ScenarioFleet {
    pub fn record_hit(&mut self, item: u32, targets: &[&str]) {
        if matches!(item, 0 | 7 | 13) {
            self.hits
                .extend(targets.iter().map(|target| (*target).to_owned()));
        }
    }

    pub fn record_block(&mut self, item: u32, targets: &[&str]) {
        if item == 13 && targets.contains(&"ai-0") {
            self.protected = true;
        }
    }

    pub fn record_ufo_clear(&mut self) {
        self.cleared_ufo = true;
    }

    /// Only a racing course records crossings. Read the local driver first to
    /// break ties, then the NPCs in grid order. This never advances a vehicle.
    pub fn record_course_finishes(
        &mut self,
        params: &mut ScenarioParams<'_, '_>,
        kernel: &mut impl core::Kernel,
        now: u32,
        phase: CoursePhase,
    ) -> Result<()> {
        if phase != CoursePhase::Racing
            || !(self.config.school_team()
                || matches!(self.config.exam.as_str(), "33" | "34" | "42" | "school-22"))
        {
            return Ok(());
        }
        let actors = params.actors.phase(&self.actors)?;
        let mut w = world_with(&self.config, kernel);
        let laps = self.config.total_laps as f64;
        if w.route_state(0)?[1] > laps && !self.finishes.iter().any(|(id, _)| id == "local") {
            self.finishes.push(("local".into(), now));
        }
        for (index, actor) in actors.iter().enumerate() {
            if actor.shared.route_with(&mut w)?[1] > laps {
                let id = format!("ai-{index}");
                if !self.finishes.iter().any(|(other, _)| *other == id) {
                    self.finishes.push((id, now));
                }
            }
        }
        if self.winner.is_none() {
            self.winner = self
                .finishes
                .iter()
                .min_by_key(|(_, t)| *t)
                .map(|(id, _)| id.clone());
        }
        Ok(())
    }

    pub(super) fn info_with(
        &self,
        access: &mut shared::storage::ActorParams<'_, '_, Actor>,
        w: &mut Environment<'_, impl core::Kernel>,
    ) -> Result<ScenarioInfo> {
        let actors = access.phase(&self.actors)?;
        // Read every route even after one finisher so invalid bindings still fail.
        let mut any_finished = false;
        for actor in actors.iter() {
            any_finished |= actor.shared.route_with(w)?[1] > self.config.total_laps as f64;
        }
        let winner = self.winner.as_deref();
        let (goals_met, failed) = match self.config.exam.as_str() {
            "33" => {
                let hit = self.hits.contains("ai-0");
                (
                    hit,
                    !hit && self.finishes.iter().any(|(id, _)| id == "ai-0"),
                )
            }
            // Protection and clearance do not suppress the ordinary finish check.
            "34" => (self.protected && self.cleared_ufo, any_finished),
            "school-22" => (winner == Some("local"), winner == Some("ai-0")),
            "school-15" | "school-26" => (
                winner == Some("ai-0"),
                winner.is_some_and(|id| id != "ai-0"),
            ),
            "42" => {
                let won = winner.is_some_and(|id| self.team(id) == Some(0));
                (won, winner.is_some() && !won)
            }
            _ => (true, any_finished),
        };
        Ok(ScenarioInfo {
            contacts: self.contacts,
            failed,
            goals_met,
            protected: self.protected,
            cleared_ufo: self.cleared_ufo,
            winner: self.winner.clone(),
            finishes: self.finishes.clone(),
            hits: self.hits.clone(),
        })
    }

    fn team(&self, id: &str) -> Option<u32> {
        if id == "local" {
            Some(0)
        } else {
            id.strip_prefix("ai-")?
                .parse::<usize>()
                .ok()
                .and_then(|i| self.config.drivers.get(i).map(|d| d.team))
        }
    }

    /// Slots correspond to trap1 through trap4. Once assigned, even a spent
    /// slot stays reserved until the next course reset.
    pub fn assign_traps(&mut self, slots: [usize; 4]) -> Result<()> {
        if slots.iter().any(|&index| {
            ![1, 2].contains(&index)
                || self
                    .config
                    .drivers
                    .get(index)
                    .is_none_or(|actor| actor.team != 1)
        }) {
            return Err("Invalid L1 trap actor");
        }
        self.trap_actors.get_or_insert(slots);
        Ok(())
    }
}

impl ScenarioParams<'_, '_> {
    pub fn claim_trap<K: core::Kernel>(
        &mut self,
        fleet: &mut ScenarioFleet,
        kernel: &mut K,
        index: usize,
        phase: u32,
    ) -> Result<Option<TrapClaim>> {
        let mut world = world_with(&fleet.config, kernel);
        let actors = self.actors.phase(&fleet.actors)?;
        let actor = actors.get(index).ok_or("Foreign trap actor")?;
        let tag = route_tag(&fleet.config, &actor.shared, &mut world)?;
        let Some(ordinal) = tag
            .strip_prefix("trap")
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|ordinal| (1..=4).contains(ordinal))
        else {
            return Ok(None);
        };
        let Some(slots) = fleet.trap_actors.as_mut() else {
            return Ok(None);
        };
        if phase != 2
            || index == 0
            || actor.shared.route_with(&mut world)?[1] > fleet.config.total_laps as f64
            || slots[ordinal - 1] != index
        {
            return Ok(None);
        }
        slots[ordinal - 1] = 0;
        Ok(Some(TrapClaim {
            choices: if ordinal == 4 { 4 } else { 3 },
        }))
    }

    /// The fleet supplies the release pose and road queries. Shared item
    /// geometry projects each site independently, in native coordinates.
    pub fn item_placements<K: core::Kernel>(
        &mut self,
        fleet: &ScenarioFleet,
        kernel: &mut K,
        index: usize,
        kind: PlacementKind,
    ) -> Result<ItemPlacements> {
        use crate::race_items::geometry;
        let mut world = world_with(&fleet.config, kernel);
        let actors = self.actors.phase(&fleet.actors)?;
        let actor = actors.get(index).ok_or("Foreign mine actor")?;
        let state = &actor.shared.state;
        let road_ray = |origin: [f64; 3], direction: [f64; 3]| {
            let hit = world.item_road_ray(V::read(&origin).ai(), direction[1])?;
            Ok(hit.map(|hit| std::array::from_fn(|i| f(origin[i] + direction[i] * hit.fraction))))
        };
        let position = state.position.course().values();
        match kind {
            PlacementKind::Ground => Ok(ItemPlacements::Ground(
                geometry::ground_item_point(position, road_ray)?
                    .map(|point| V::read(&point).ai().values()),
            )),
            PlacementKind::Mines => Ok(ItemPlacements::Mines(geometry::mine_placements(
                position,
                axis(&state.matrix, 0).course().values(),
                axis(&state.matrix, 2).course().values(),
                road_ray,
            )?)),
        }
    }
}

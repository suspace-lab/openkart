//! NPC slot/rank choices and their explicit random continuation.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct DecisionParameters {
    level: u32,
    free: bool,
    allowed: u32,
    pub(super) team_mode: bool,
}

impl DecisionParameters {
    pub(super) fn read(wire: &Value) -> Result<Self, &'static str> {
        let level = wire["itemLevel"].as_f64().unwrap_or(0.);
        let allowed = wire["allowedItems"]
            .as_array()
            .ok_or("Invalid NPC item list")?;
        if level.fract() != 0.
            || !(0. ..=4.).contains(&level)
            || !wire["itemFree"].is_boolean()
            || allowed
                .iter()
                .any(|item| item.as_u64().is_none_or(|id| id > 17))
        {
            return Err("Invalid NPC item parameters/ranks");
        }
        Ok(Self {
            level: level as u32,
            free: wire["itemFree"].as_bool().unwrap_or(false),
            allowed: allowed
                .iter()
                .fold(0, |bits, item| bits | (1 << item.as_u64().unwrap())),
            team_mode: wire["teamMode"].as_bool().unwrap_or(false),
        })
    }
}

pub(super) struct ScheduledAi {
    pub(super) enabled: bool,
    pub(super) parameters: Result<DecisionParameters, &'static str>,
}

impl ScheduledAi {
    pub(super) fn read(wire: &Value) -> Self {
        Self {
            enabled: wire["itemLevel"].as_f64().unwrap_or(0.) != 0.,
            parameters: DecisionParameters::read(wire),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
pub(super) enum DecisionIdentity {
    Player(String),
    Wire(Box<serde_json::value::RawValue>),
}

impl DecisionIdentity {
    pub(super) fn as_player(&self) -> &str {
        match self {
            Self::Player(id) => id,
            Self::Wire(_) => "",
        }
    }
}

#[derive(Clone)]
pub(super) struct DecisionPlayer {
    pub(super) id: DecisionIdentity,
    pub(super) team: Option<usize>,
    pub(super) rank: f64,
    pub(super) progress: f64,
}

impl DecisionPlayer {
    fn read_roster(wire: &[Value]) -> Result<Vec<Self>, String> {
        if !(2..=8).contains(&wire.len()) {
            return Err(err("Invalid NPC item parameters/ranks"));
        }
        let mut players = Vec::with_capacity(wire.len());
        for (index, row) in wire.iter().enumerate() {
            let rank = row["rank"]
                .as_u64()
                .filter(|rank| *rank < wire.len() as u64);
            let progress = row["progress"].as_f64().filter(|value| value.is_finite());
            let (Some(rank), Some(progress)) = (rank, progress) else {
                return Err(err("Invalid NPC item parameters/ranks"));
            };
            let id = &row["id"];
            if wire[..index].iter().any(|other| other["id"] == *id) {
                return Err(err("Invalid NPC item parameters/ranks"));
            }
            let id = match id.as_str() {
                Some(id) => DecisionIdentity::Player(id.to_owned()),
                None => DecisionIdentity::Wire(serde_json::value::to_raw_value(id).map_err(err)?),
            };
            let team = &row["team"];
            players.push(Self {
                id,
                team: (!team.is_null()).then(|| {
                    wire[..=index]
                        .iter()
                        .position(|other| other["team"] == *team)
                        .unwrap()
                }),
                rank: rank as f64,
                progress,
            });
        }
        Ok(players)
    }
}

#[derive(Clone, Copy)]
pub(super) enum DecisionStage {
    Start,
    Chance,
    Actor,
    Target,
    Peer,
    Item,
}

#[derive(Clone, Copy)]
pub(super) struct DecisionWeight {
    choice: i32,
    weight: i32,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DecisionResult {
    pub(super) actor_id: DecisionIdentity,
    pub(super) target_id: DecisionIdentity,
    pub(super) item: i32,
}

#[derive(Clone)]
pub(super) struct Decision {
    pub(super) parameters: DecisionParameters,
    pub(super) players: Vec<DecisionPlayer>,
    pub(super) stage: DecisionStage,
    pub(super) actor: usize,
    pub(super) target: usize,
    pub(super) weights: Vec<DecisionWeight>,
    target_candidates: Vec<usize>,
}
pub(super) enum Draw {
    Pick(u32),
    Done(Option<DecisionResult>),
}
impl Decision {
    pub(super) fn from_wire(wire: &Value) -> Result<Self, String> {
        let players = wire["players"]
            .as_array()
            .ok_or_else(|| err("Missing NPC decision players"))?;
        let parameters = DecisionParameters::read(&wire["parameters"]).map_err(err)?;
        let players = DecisionPlayer::read_roster(players)?;
        Ok(Self::start(parameters, players))
    }

    pub(super) fn from_native(
        parameters: DecisionParameters,
        players: Vec<DecisionPlayer>,
    ) -> Result<Self, String> {
        let size = players.len();
        if !(2..=8).contains(&size)
            || players.iter().enumerate().any(|(index, player)| {
                !player.progress.is_finite()
                    || player.rank >= size as f64
                    || players[..index]
                        .iter()
                        .any(|other| other.id.as_player() == player.id.as_player())
            })
        {
            return Err(err("Invalid NPC item parameters/ranks"));
        }
        Ok(Self::start(parameters, players))
    }

    fn start(parameters: DecisionParameters, players: Vec<DecisionPlayer>) -> Self {
        Self {
            parameters,
            players,
            stage: DecisionStage::Start,
            actor: 0,
            target: 0,
            weights: vec![],
            target_candidates: vec![],
        }
    }
    pub(super) fn choose(weights: &[DecisionWeight], mut roll: i32) -> Option<i32> {
        for row in weights {
            roll -= row.weight;
            if roll < 0 {
                return Some(row.choice);
            }
        }
        None
    }
    fn item_draw(&mut self) -> Draw {
        let level = self.parameters.level as i32;
        let local = &self.players[0];
        let actor = &self.players[self.actor];
        let target = &self.players[self.target];
        let free = self.parameters.free;
        self.weights = [
            (0, 10),
            (3, 3),
            (2, 4),
            (4, 7),
            (7, 13),
            (8, 8),
            (9, 11),
            (10, 7),
            (17, 5),
            (6, 15),
        ]
        .into_iter()
        .map(|(choice, weight)| DecisionWeight { choice, weight })
        .collect();
        for row in &mut self.weights {
            if !free && self.parameters.allowed & (1 << row.choice) == 0 {
                row.weight = 0;
            }
        }
        for row in &mut self.weights {
            if if target.rank > actor.rank {
                [4, 9, 7].contains(&row.choice)
            } else {
                [0, 8, 17].contains(&row.choice)
            } {
                row.weight = 0;
            }
        }
        if local.rank == 0. && self.target == 0 {
            if let Some(row) = self.weights.iter_mut().find(|row| row.choice == 3) {
                if free || row.weight != 0 {
                    row.weight += level * 4 + 4;
                }
            }
        }
        let f = |v: f64| v as f32 as f64;
        let gap = f(f(target.progress) - f(actor.progress)).abs();
        if !free && self.target == 0 && gap > 100. && gap <= 150. {
            if let Some(row) = self.weights.iter_mut().find(|row| row.choice == 9) {
                if row.weight != 0 {
                    row.weight += level * 4 + 4;
                }
            }
        }
        self.stage = DecisionStage::Item;
        let total = self.weights.iter().map(|row| row.weight as u32).sum();
        if total == 0 {
            Draw::Done(None)
        } else {
            Draw::Pick(total)
        }
    }
    pub(super) fn advance(&mut self, roll: Option<u32>) -> Result<Draw, String> {
        let level = self.parameters.level;
        Ok(match self.stage {
            DecisionStage::Start => {
                if level == 0 {
                    Draw::Done(None)
                } else {
                    self.stage = DecisionStage::Chance;
                    Draw::Pick(100)
                }
            }
            DecisionStage::Chance => {
                if roll.ok_or_else(|| err("Missing NPC roll"))? > level * 20 + 20 {
                    Draw::Done(None)
                } else {
                    self.weights = self
                        .players
                        .iter()
                        .enumerate()
                        .skip(1)
                        .map(|(i, p)| {
                            let gap = (self.players[0].rank - p.rank).abs() as i32;
                            DecisionWeight {
                                choice: i as i32,
                                weight: (8 - gap) * if gap == 1 { level as i32 } else { 1 },
                            }
                        })
                        .collect();
                    self.stage = DecisionStage::Actor;
                    Draw::Pick(self.weights.iter().map(|row| row.weight as u32).sum())
                }
            }
            DecisionStage::Actor => {
                self.actor = Self::choose(
                    &self.weights,
                    roll.ok_or_else(|| err("Missing NPC actor roll"))? as i32,
                )
                .ok_or_else(|| err("Invalid NPC actor roll"))?
                    as usize;
                self.stage = DecisionStage::Target;
                Draw::Pick(100)
            }
            DecisionStage::Target => {
                let prefer_npc =
                    roll.ok_or_else(|| err("Missing NPC target roll"))? >= level * 10 + 40;
                if self.parameters.team_mode {
                    let actor = &self.players[self.actor];
                    let eligible = |index: usize, player: &DecisionPlayer| {
                        index != self.actor
                            && (actor.team.is_none()
                                || player.team.is_none()
                                || actor.team != player.team)
                    };
                    self.target_candidates = self
                        .players
                        .iter()
                        .enumerate()
                        .skip(1)
                        .filter(|(index, player)| eligible(*index, player))
                        .map(|(i, _)| i)
                        .collect();
                    let local = eligible(0, &self.players[0]);
                    if !self.target_candidates.is_empty() && (prefer_npc || !local) {
                        self.stage = DecisionStage::Peer;
                        Draw::Pick(self.target_candidates.len() as u32)
                    } else if local {
                        self.target = 0;
                        self.item_draw()
                    } else {
                        Draw::Done(None)
                    }
                } else if prefer_npc && self.players.len() > 2 {
                    self.stage = DecisionStage::Peer;
                    Draw::Pick(self.players.len() as u32 - 1)
                } else {
                    self.target = 0;
                    self.item_draw()
                }
            }
            DecisionStage::Peer => {
                let roll = roll.ok_or_else(|| err("Missing NPC peer roll"))? as usize;
                let mut index = if self.parameters.team_mode {
                    *self
                        .target_candidates
                        .get(roll)
                        .ok_or_else(|| err("Invalid NPC peer roll"))?
                } else {
                    roll + 1
                };
                if index == self.actor {
                    index = index % (self.players.len() - 1) + 1
                }
                self.target = index;
                self.item_draw()
            }
            DecisionStage::Item => {
                let item = Self::choose(
                    &self.weights,
                    roll.ok_or_else(|| err("Missing NPC item roll"))? as i32,
                )
                .ok_or_else(|| err("Invalid NPC item roll"))?;
                Draw::Done(Some(DecisionResult {
                    actor_id: self.players[self.actor].id.clone(),
                    target_id: self.players[self.target].id.clone(),
                    item,
                }))
            }
        })
    }
}

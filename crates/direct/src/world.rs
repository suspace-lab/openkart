//! Full display state for courses and rules that preclude single-car replay.
use super::*;
use openkart_race_host::{items, TeamScore};

/// Any of these rules makes the static single-driver replay contract inapplicable.
pub fn requires_baselines(m: &Manifest) -> bool {
    m.dynamic
        || m.contact
        || m.roster.teams().is_some()
        || m.seeds.iter().any(|(name, _)| name == "items-v1")
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Score {
    pub team_id: u8,
    pub points: u8,
    pub best_rank: Option<u8>,
}
impl From<&TeamScore> for Score {
    fn from(s: &TeamScore) -> Self {
        Self {
            team_id: s.team_id,
            points: s.points,
            best_rank: s.best_rank,
        }
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy)]
pub enum Prize {
    Shield,
    Rocket,
}
impl From<items::Item> for Prize {
    fn from(i: items::Item) -> Self {
        match i {
            items::Item::Shield => Self::Shield,
            items::Item::Rocket => Self::Rocket,
        }
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub enum Effect {
    Pickup(u32),
    Cast,
    Hit,
    Blocked,
    Miss,
}
impl From<&items::ItemEvent> for Reliable {
    fn from(e: &items::ItemEvent) -> Self {
        use items::Outcome::*;
        Self::Item {
            id: e.id,
            owner: e.owner,
            target: e.target,
            item: e.item.into(),
            cast: e.cast,
            outcome: match e.outcome {
                Pickup(i) => Effect::Pickup(i),
                Cast => Effect::Cast,
                Hit => Effect::Hit,
                Blocked => Effect::Blocked,
                Miss => Effect::Miss,
            },
        }
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Inventory {
    pub slot: Option<Prize>,
    pub shield_until: u64,
    pub hit_until: u64,
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Items {
    pub ready: Vec<u64>,
    pub cars: Vec<Inventory>,
    /// Cast ID, owner and target grid indices, impact step.
    pub flights: Vec<(u64, usize, usize, u64)>,
    pub last_resolved: Option<u64>,
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct World {
    pub ranked: Vec<Event>,
    pub teams: Option<Vec<u8>>,
    pub scores: Vec<Score>,
    pub items: Option<Items>,
    pub contacts: Vec<(u64, [u8; 2])>,
}
impl World {
    pub(crate) fn capture(a: &Authority) -> Self {
        Self {
            ranked: a.finishers().iter().map(Event::from).collect(),
            teams: a.manifest().roster.teams().map(<[u8]>::to_vec),
            scores: a
                .team_scores()
                .expect("validated authority ranks")
                .iter()
                .map(Score::from)
                .collect(),
            contacts: a.contact_events().iter().map(|e| (e.id, e.slots)).collect(),
            items: a.items().map(|s| Items {
                ready: s.ready.clone(),
                cars: s
                    .cars
                    .iter()
                    .map(|c| Inventory {
                        slot: c.slot.map(Prize::from),
                        shield_until: c.shield_until,
                        hit_until: c.hit_until,
                    })
                    .collect(),
                flights: s.flights().collect(),
                last_resolved: s.last_resolved,
            }),
        }
    }
}

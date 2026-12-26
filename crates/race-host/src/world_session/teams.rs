use super::*;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TeamScore {
    pub team_id: u8,
    pub points: u8,
    pub best_rank: Option<u8>,
}

impl TeamScore {
    /// A table with no finishers is ordered by ID for display only.
    pub fn winner(standings: &[Self]) -> Option<u8> {
        standings
            .first()
            .filter(|s| s.best_rank.is_some())
            .map(|s| s.team_id)
    }

    /// The same ranking contract is used for accepted gates and recovered receipts.
    pub fn from_ranked_slots(
        roster: &Roster,
        items: bool,
        ranks: impl IntoIterator<Item = (u8, u8)>,
    ) -> Result<Vec<Self>, String> {
        let Some(ids) = roster.teams() else {
            return Ok(vec![]);
        };
        let mut scores = Vec::new();
        for &team_id in ids {
            if !scores.iter().any(|s: &Self| s.team_id == team_id) {
                scores.push(Self {
                    team_id,
                    points: 0,
                    best_rank: None,
                });
            }
        }
        let mut scored = [false; 8];
        for (index, (slot, rank)) in ranks.into_iter().enumerate() {
            let i = roster
                .entries()
                .iter()
                .position(|e| e.slot == slot)
                .ok_or("Unknown finisher")?;
            if scored[i] || rank != index as u8 + 1 {
                return Err("Invalid team finish order".into());
            }
            scored[i] = true;
            let team = scores.iter_mut().find(|s| s.team_id == ids[i]).unwrap();
            team.points += crate::match_rules::TEAM_POINTS[index];
            team.best_rank.get_or_insert(rank);
        }
        // Item races still report points, but only the first finisher decides the win.
        // In speed races the first finisher breaks a points tie.
        scores.sort_by_key(|s| {
            (
                std::cmp::Reverse(if items { 0 } else { s.points }),
                s.best_rank.unwrap_or(9),
                s.team_id,
            )
        });
        Ok(scores)
    }
}

pub(super) fn standings(
    roster: &Roster,
    finishers: &[crate::GateEvent],
    items: bool,
) -> Result<Vec<TeamScore>, String> {
    TeamScore::from_ranked_slots(
        roster,
        items,
        finishers
            .iter()
            .map(|f| (f.slot, f.rank.filter(|_| f.pass.finish).unwrap_or(0))),
    )
}

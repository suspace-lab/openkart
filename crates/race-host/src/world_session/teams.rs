use super::*;
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TeamScore {
    pub team_id: u8,
    pub points: u8,
    pub best_rank: Option<u8>,
}

/// Standings in winning order. Recompute from the bounded accepted finish list.
pub(super) fn standings(
    roster: &Roster,
    finishers: &[crate::GateEvent],
) -> Result<Vec<TeamScore>, String> {
    let Some(ids) = roster.teams() else {
        return Ok(vec![]);
    };
    let mut scores = Vec::new();
    for &team_id in ids {
        if !scores.iter().any(|s: &TeamScore| s.team_id == team_id) {
            scores.push(TeamScore {
                team_id,
                points: 0,
                best_rank: None,
            });
        }
    }
    let mut scored = [false; 8];
    for (rank, f) in finishers.iter().enumerate() {
        let i = roster
            .entries()
            .iter()
            .position(|e| e.slot == f.slot)
            .ok_or("Unknown finisher")?;
        if scored[i] || !f.pass.finish || f.rank != Some(rank as u8 + 1) {
            return Err("Invalid team finish order".into());
        }
        scored[i] = true;
        let team = scores.iter_mut().find(|s| s.team_id == ids[i]).unwrap();
        team.points += crate::match_rules::TEAM_POINTS[rank];
        team.best_rank = team.best_rank.or(f.rank);
    }
    scores.sort_by_key(|s| {
        (
            std::cmp::Reverse(s.points),
            s.best_rank.unwrap_or(9),
            s.team_id,
        )
    });
    Ok(scores)
}

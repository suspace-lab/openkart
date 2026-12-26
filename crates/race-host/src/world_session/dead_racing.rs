//! Two independent route graphs on one practice clock. No room, contact
//! between banks, record writer, or settlement authority is involved.
use super::*;
use crate::{
    assets::Client,
    host::inputs::{Entry, RaceId, VehicleId},
    GateEvent, RaceOptions, Region,
};
use std::path::Path;

pub struct DeadRacingPractice {
    banks: [WorldSession; 2],
    roster: Roster,
    gates: Vec<GateEvent>,
    finished: bool,
    failed: bool,
}

impl DeadRacingPractice {
    /// Fixed practice seats 0/1 forward, 4/5 reverse. The supplied team
    /// selects the forward bank, independently of the scoring order.
    pub fn load(directory: &Path, track: &str, forward_team: u8) -> Result<Self, String> {
        if !matches!(forward_team, 1 | 2) {
            return Err("Invalid forward team".into());
        }
        let mut client = Client::open_with_region(directory, Region::Cn)?;
        if !client.is_p872() {
            return Err("Dead Racing practice requires P872 CN".into());
        }
        let (models, laps) = models(&mut client, track)?;
        let entries = [0, 1, 4, 5].map(|slot| Entry {
            participant: ParticipantId(u64::from(slot) + 1),
            vehicle: VehicleId(u64::from(slot) + 1),
            slot,
        });
        let race = RaceId(1);
        let roster = Roster::new(race, entries.to_vec())?.with_teams(vec![
            forward_team,
            forward_team,
            3 - forward_team,
            3 - forward_team,
        ])?;
        let bank = |index: usize| -> Result<WorldSession, String> {
            let mut prepared = PreparedRace::load(
                directory,
                &models[index],
                "practiceR4",
                "dao",
                RaceOptions::new(laps),
                Region::Cn,
            )?;
            prepared
                .0
                .legacy_mut()?
                .preparation
                .as_mut()
                .ok_or("Missing training tables")?
                .reverse_practice = index == 1;
            // The second route has its own origin. Keep global identities
            // while positioning both pairs at local grid offsets 0 and 1.
            let mut pair = entries[index * 2..index * 2 + 2].to_vec();
            for entry in &mut pair {
                entry.slot %= 4;
            }
            prepared.world_session(
                Roster::new(race, pair)?,
                Policy {
                    ahead: 0,
                    hold_steps: 0,
                },
                None,
            )
        };
        Ok(Self {
            banks: [bank(0)?, bank(1)?],
            roster,
            gates: Vec::new(),
            finished: false,
            failed: false,
        })
    }

    pub fn roster(&self) -> &Roster {
        &self.roster
    }

    pub fn observe(
        &mut self,
        participant: ParticipantId,
    ) -> Result<crate::session::Observation, String> {
        let i = self.roster.index(self.roster.race(), participant)?;
        self.banks[i / 2].observe(participant)
    }

    /// Commit both banks before ranking any crossing in the step.
    pub fn advance(&mut self, inputs: &[StepInput]) -> Result<&[GateEvent], String> {
        if self.failed || self.finished {
            return Err("Practice closed".into());
        }
        let mut batches = [Vec::new(), Vec::new()];
        for input in inputs {
            let i = self.roster.index(input.race, input.participant)?;
            batches[i / 2].push(input.clone());
        }
        self.failed = true;
        self.gates.clear();
        for (index, (world, batch)) in self.banks.iter_mut().zip(batches).enumerate() {
            world.advance(&batch)?;
            for mut gate in world.gate_events().iter().copied() {
                gate.slot += index as u8 * 4;
                self.gates.push(gate);
            }
        }
        self.gates
            .sort_by(|a, b| a.pass.time_ms().total_cmp(&b.pass.time_ms()));
        let mut rank = 0;
        for (i, gate) in self.gates.iter_mut().enumerate() {
            gate.id = (u64::from(gate.step) << 32) | i as u64;
            if gate.pass.finish {
                rank += 1;
                gate.rank = Some(rank);
            }
        }
        self.finished = rank > 0;
        self.failed = false;
        Ok(&self.gates)
    }

    /// Display only. A closed practice without a confirmed winner has no
    /// score table. Never substitute ordinary speed points for missing totals.
    pub fn scores(&self, totals: Option<[u8; 2]>) -> Result<Vec<TeamScore>, String> {
        if self.failed {
            return Err("Failed practice step".into());
        }
        let finishes: Vec<_> = self
            .gates
            .iter()
            .copied()
            .filter(|g| g.pass.finish)
            .collect();
        teams::practice_scores(&self.roster, &finishes, totals)
    }
}

fn models(client: &mut Client<'_>, track: &str) -> Result<([String; 2], u32), String> {
    use crate::discovery::attr;
    let doc = crate::assets::read_pack_document(
        &client
            .find("track_/common/track.bml")?
            .ok_or("Missing track table")?,
    )?;
    let row = crate::assets::rows(&doc, "track")
        .find(|r| {
            attr(r, "id") == Some(track)
                && attr(r, "gameType") == Some("deadRacing")
                && attr(r, "choosable") != Some("false")
        })
        .ok_or("Expected selectable Dead Racing track")?;
    let folder = crate::assets::token(attr(row, "folder").unwrap_or(track))?;
    let laps = attr(row, "laps")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| *n > 0)
        .ok_or("Invalid lap count")?;
    let forward = format!("{folder}:track");
    let reverse = if client
        .find(&format!("track_/{folder}/track_rvs_d.1s"))?
        .is_some()
    {
        format!("{folder}:track_rvs_d")
    } else {
        forward.clone()
    };
    Ok(([forward, reverse], laps))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires OPENKART_TEST_P872_DATA"]
    fn special_model_starts_opposite_and_abandonment_has_no_scores() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
        let mut practice = DeadRacingPractice::load(data.as_ref(), "village_A06", 2)?;
        assert_eq!(practice.roster().teams(), Some(&[2, 2, 1, 1][..]));
        practice.advance(&[])?;
        let forward = practice.observe(ParticipantId(1))?.forward;
        let reverse = practice.observe(ParticipantId(5))?.forward;
        let dot: f32 = forward.iter().zip(reverse).map(|(a, b)| a * b).sum();
        assert!(dot < -0.9, "directions {forward:?} {reverse:?}");
        assert!(practice.scores(Some([1, 2])).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P872_DATA"]
    fn p872_routes_follow_the_selected_folder() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        assert!(client.is_p872());
        for (id, folder, special, laps) in [
            ("village_A01", "village_R01", false, 2),
            ("forest_A02", "forest_R02", false, 2),
            ("forest_A04", "forest_I04", true, 3),
            ("village_A06", "village_A06", true, 3),
        ] {
            let (pair, n) = models(&mut client, id)?;
            assert_eq!(n, laps);
            assert_eq!(pair[0], format!("{folder}:track"));
            assert_eq!(
                pair[1],
                if special {
                    format!("{folder}:track_rvs_d")
                } else {
                    pair[0].clone()
                }
            );
            for model in pair {
                client.read_track(&model)?;
            }
        }
        for id in ["village_A05", "village_R01", "unknown"] {
            assert!(models(&mut client, id).is_err());
        }
        Ok(())
    }
}

use crate::replay_runtime::FleetCollision;
use openkart_rules::dead_racing::{
    approach_distance, crash_alpha, targets_enabled, team_warning_visible,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Hud {
    crash_at: Option<f64>,
    warning: bool,
    warning_cue: bool,
    approach_cue: bool,
    blood_alpha: u8,
    target: Option<[f64; 3]>,
    rotation: f64,
    target_alpha: u8,
}

pub(super) struct DeadRacing {
    teams: BTreeMap<String, u8>,
    local: String,
    last_crash_count: f64,
    recent_crash: Option<f64>,
    unsent_crash: Option<f64>,
    warning_at: Option<f64>,
    warning_cue: bool,
    target: Option<([f64; 3], String)>,
    announced_target: Option<String>,
}

impl DeadRacing {
    pub(super) fn new(local: &str, teams: &Value) -> super::Result<Self> {
        let teams: BTreeMap<String, u8> =
            serde_json::from_value(teams.clone()).map_err(|_| "Invalid Dead Racing roster")?;
        if !teams.contains_key(local)
            || !matches!(teams.len(), 4 | 6 | 8)
            || teams.values().any(|&team| !matches!(team, 1 | 2))
            || teams.values().filter(|&&team| team == 1).count() != teams.len() / 2
        {
            return Err("Invalid Dead Racing teams");
        }
        Ok(Self {
            teams,
            local: local.into(),
            last_crash_count: 0.,
            recent_crash: None,
            unsent_crash: None,
            warning_at: None,
            warning_cue: false,
            target: None,
            announced_target: None,
        })
    }

    pub(super) fn sample(
        &mut self,
        time: f64,
        start: f64,
        active: bool,
        crash_count: f64,
        body: &[f64],
        rows: &[FleetCollision],
    ) {
        let active = active && targets_enabled(start, time);
        if active && crash_count > self.last_crash_count {
            self.recent_crash = Some(time);
            self.unsent_crash = Some(time);
        }
        self.last_crash_count = crash_count;
        self.target = None;
        if !active {
            return;
        }

        // The driver buffer is Web coordinates; the fleet retains the client
        // course basis. Original target center is two forward and 1.5 up.
        let origin = [body[0], -body[2], body[1]];
        let forward = [body[12], -body[14], body[13]];
        let mut nearest = f32::INFINITY;
        for row in rows {
            if self
                .teams
                .get(&row.id)
                .is_none_or(|team| *team == self.teams[&self.local])
            {
                continue;
            }
            let Some(distance) = approach_distance(origin, forward, row.position) else {
                continue;
            };
            if distance < nearest {
                nearest = distance;
                let point: [f64; 3] = std::array::from_fn(|i| {
                    row.position[i] - 2. * row.basis_rows[i][1] + 1.5 * row.basis_rows[i][2]
                });
                self.target = Some(([point[0], point[2], -point[1]], row.id.clone()));
            }
        }
    }

    pub(super) fn accept_notices(&mut self, time: f64, notices: Vec<(String, f64)>) {
        for (player_id, at_ms) in notices {
            if player_id != self.local
                && self.teams.get(&player_id) == self.teams.get(&self.local)
                && team_warning_visible(at_ms, time)
            {
                self.warning_at = Some(time);
                self.warning_cue = true;
            }
        }
    }

    pub(super) fn hud(&mut self, time: f64, active: bool) -> Hud {
        let target = self.target.as_ref().filter(|_| active);
        let id = target.map(|(_, id)| id);
        let approach_cue = id.is_some() && self.announced_target.as_ref() != id;
        self.announced_target = id.cloned();
        Hud {
            crash_at: self.unsent_crash.take().filter(|_| active),
            warning: active
                && self
                    .warning_at
                    .is_some_and(|at| team_warning_visible(at, time)),
            blood_alpha: self
                .recent_crash
                .filter(|_| active)
                .map_or(0, |at| crash_alpha(at, time)),
            warning_cue: std::mem::take(&mut self.warning_cue) && active,
            approach_cue,
            target: target.map(|(point, _)| *point),
            rotation: f64::from((time as u32 / 20) % 360) * f64::from(3.141592_f32) / 180.,
            target_alpha: ((time as u32 / 2) % 255) as u8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DeadRacing;
    use serde_json::json;

    #[test]
    fn warnings_only_announce_live_teammate_crashes() {
        let mut mode = DeadRacing::new("a", &json!({"a":1,"b":1,"c":2,"d":2})).unwrap();
        mode.accept_notices(
            9_000.,
            vec![
                ("a".into(), 9_000.),
                ("c".into(), 9_000.),
                ("unknown".into(), 9_000.),
                ("b".into(), 5_999.),
            ],
        );
        assert!(!mode.hud(9_000., true).warning);
        mode.accept_notices(9_010., vec![("b".into(), 9_000.)]);
        assert!(mode.hud(9_010., true).warning_cue);
        let last = mode.hud(12_010., true);
        assert!(last.warning);
        assert!(!last.warning_cue);
        assert!(!mode.hud(12_011., true).warning);
    }
}

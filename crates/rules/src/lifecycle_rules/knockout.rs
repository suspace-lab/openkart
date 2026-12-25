use crate::wire::boolean_or_false;
use crate::wire::{err, number_or_zero, text_or_empty};
use serde_json::Value;
enum KnockoutMode {
    Lap,
    Rank,
}

struct KnockoutParticipant {
    id: usize,
    lap: f64,
    rank: Option<f64>,
}

impl KnockoutParticipant {
    fn new(id: usize, lap: f64, rank: Option<f64>) -> Result<Self, String> {
        if lap < 0. || lap.fract() != 0. {
            return Err(err("Invalid knockout participant route"));
        }
        Ok(Self { id, lap, rank })
    }
}

pub struct KnockoutRow {
    pub id: Option<f64>,
    pub lap: Option<f64>,
    pub rank: Option<f64>,
}

pub struct KnockoutUpdate {
    pub lap: f64,
    pub rows: Option<Vec<KnockoutRow>>,
}

pub struct KnockoutConfig {
    count: usize,
    laps: f64,
    mode: KnockoutMode,
}

#[derive(Default)]
struct KnockoutPatch {
    retired: Option<Vec<usize>>,
    threshold: Option<f64>,
    failed: Option<bool>,
    complete: Option<bool>,
}

enum KnockoutCommand {
    Reset,
    Plan(f64),
    Update {
        update: KnockoutUpdate,
        started: bool,
    },
    Unknown,
}

pub struct KnockoutRequest {
    patch: KnockoutPatch,
    command: KnockoutCommand,
}

impl KnockoutRequest {
    pub fn from_wire(cmd: &Value) -> Self {
        let patch = &cmd["patch"];
        let patch = KnockoutPatch {
            retired: patch["retired"].as_array().map(|rows| {
                rows.iter()
                    .filter_map(Value::as_u64)
                    .map(|value| value as usize)
                    .collect()
            }),
            threshold: patch
                .get("threshold")
                .map(|_| number_or_zero(&patch["threshold"])),
            failed: patch
                .get("failed")
                .map(|_| boolean_or_false(&patch["failed"])),
            complete: patch
                .get("complete")
                .map(|_| boolean_or_false(&patch["complete"])),
        };
        let command = match text_or_empty(&cmd["op"]) {
            "reset" => KnockoutCommand::Reset,
            "plan" => KnockoutCommand::Plan(number_or_zero(&cmd["localLap"])),
            "update" => KnockoutCommand::Update {
                update: KnockoutUpdate::read(number_or_zero(&cmd["localLap"]), &cmd["rows"]),
                started: boolean_or_false(&cmd["started"]),
            },
            _ => KnockoutCommand::Unknown,
        };
        Self { patch, command }
    }
}

impl KnockoutUpdate {
    pub fn read(lap: f64, rows: &Value) -> Self {
        Self {
            lap,
            rows: rows
                .as_array()
                .filter(|rows| (2..=8).contains(&rows.len()))
                .map(|rows| {
                    rows.iter()
                        .map(|row| KnockoutRow {
                            id: row["id"].as_f64(),
                            lap: row["lap"].as_f64(),
                            rank: row["rank"].as_f64(),
                        })
                        .collect()
                }),
        }
    }
}

fn validate_knockout_roster(
    rows: Option<Vec<KnockoutRow>>,
    count: usize,
) -> Result<Vec<KnockoutParticipant>, String> {
    let rows = rows
        .filter(|rows| rows.len() == count)
        .ok_or_else(|| err("Invalid knockout participant roster"))?;
    let mut seen = std::collections::BTreeSet::new();
    rows.into_iter()
        .map(|row| {
            let id = row
                .id
                .ok_or_else(|| err("Knockout participant id missing"))?;
            let lap = row
                .lap
                .ok_or_else(|| err("Knockout participant lap missing"))?;
            if id < 0. || id >= count as f64 || id.fract() != 0. || !seen.insert(id as usize) {
                return Err(err("Invalid knockout participant route"));
            }
            KnockoutParticipant::new(id as usize, lap, row.rank)
        })
        .collect()
}

pub struct Knockout {
    count: usize,
    laps: f64,
    mode: KnockoutMode,
    retired: Vec<usize>,
    threshold: f64,
    failed: bool,
    complete: bool,
}

#[derive(Clone, PartialEq, serde::Serialize)]
pub struct KnockoutSnapshot {
    pub retired: Vec<usize>,
    threshold: f64,
    pub failed: bool,
    pub complete: bool,
}

impl KnockoutConfig {
    pub fn from_wire(v: &Value) -> Result<Self, String> {
        let count = number_or_zero(&v["count"]);
        let laps = number_or_zero(&v["laps"]);
        let mode = match text_or_empty(&v["kind"]) {
            "lap" => KnockoutMode::Lap,
            "rank" => KnockoutMode::Rank,
            _ => return Err(err("Invalid knockout configuration")),
        };
        if count < 2. || count > 8. || count.fract() != 0. || laps < 1. || laps.fract() != 0. {
            return Err(err("Invalid knockout configuration"));
        }
        Ok(Self {
            count: count as usize,
            laps,
            mode,
        })
    }
}

impl Knockout {
    pub fn new(config: KnockoutConfig) -> Self {
        Self {
            count: config.count,
            laps: config.laps,
            mode: config.mode,
            retired: vec![],
            threshold: 1.,
            failed: false,
            complete: false,
        }
    }
    pub fn reset(&mut self) {
        self.retired.clear();
        self.threshold = 1.;
        self.failed = false;
        self.complete = false;
    }

    pub fn diagnostics(&self) -> KnockoutSnapshot {
        KnockoutSnapshot {
            retired: self.retired.clone(),
            threshold: self.threshold,
            failed: self.failed,
            complete: self.complete,
        }
    }
    fn plan(&mut self, lap: f64) -> Result<bool, String> {
        if self.failed || self.complete {
            return Ok(false);
        }
        if lap < 0. || !lap.is_finite() || lap.fract() != 0. {
            return Err(err("Knockout requires local lap"));
        }
        if lap > self.laps {
            self.complete = true;
            return Ok(false);
        }
        Ok(true)
    }
    fn update(&mut self, lap: f64, rows: &[KnockoutParticipant]) -> Result<(), String> {
        match self.mode {
            KnockoutMode::Rank => {
                let active = rows
                    .iter()
                    .filter(|row| !self.retired.contains(&row.id))
                    .collect::<Vec<_>>();
                let local = active
                    .iter()
                    .find(|row| row.id == 0)
                    .ok_or_else(|| err("Missing knockout local rank"))?;
                let mut ranks = std::collections::BTreeSet::new();
                for row in &active {
                    let rank = row.rank.ok_or_else(|| err("Knockout rank missing"))?;
                    if rank < 0.
                        || rank >= active.len() as f64
                        || rank.fract() != 0.
                        || !ranks.insert(rank as usize)
                    {
                        return Err(err("Incomplete knockout ranks"));
                    }
                }
                if active.iter().any(|row| row.id != 0 && row.lap > self.laps) {
                    self.failed = true;
                    return Ok(());
                }
                let local_rank = local.rank.expect("validated knockout rank");
                for row in active {
                    if row.id != 0 && row.rank.expect("validated knockout rank") > local_rank {
                        self.retired.push(row.id);
                    }
                }
                if local_rank == 0. {
                    self.complete = true;
                }
            }
            KnockoutMode::Lap => {
                let mut remaining = rows.iter().filter(|row| {
                    !self.retired.contains(&row.id)
                        && if row.id == 0 { lap } else { row.lap } <= self.threshold
                });
                let (Some(last), None) = (remaining.next(), remaining.next()) else {
                    return Ok(());
                };
                self.threshold += 1.;
                if last.id == 0 {
                    self.failed = true;
                } else {
                    self.retired.push(last.id);
                }
            }
        }
        Ok(())
    }
    /// Story progress in slot order (local first), as (lap, continuous distance).
    /// A retired racer remains in the roster but takes no active place.
    pub fn update_from_progress(&mut self, progress: &[(f64, f64)]) -> Result<(), String> {
        let &(lap, _) = progress
            .first()
            .ok_or("Invalid knockout participant roster")?;
        if !self.plan(lap)? {
            return Ok(());
        }
        if progress.len() != self.count {
            return Err(err("Invalid knockout participant roster"));
        }
        let mut rows = progress
            .iter()
            .enumerate()
            .map(|(id, &(lap, _))| KnockoutParticipant::new(id, lap, None))
            .collect::<Result<Vec<_>, _>>()?;
        if matches!(self.mode, KnockoutMode::Rank) {
            // Higher slots win exact ties, including in the reported retirement order.
            rows.sort_unstable_by(|a, b| {
                progress[b.id]
                    .1
                    .total_cmp(&progress[a.id].1)
                    .then_with(|| b.id.cmp(&a.id))
            });
            for (place, row) in rows
                .iter_mut()
                .filter(|row| !self.retired.contains(&row.id))
                .enumerate()
            {
                row.rank = Some(place as f64);
            }
        }
        self.update(lap, &rows)
    }

    pub fn apply_update(&mut self, update: KnockoutUpdate, started: bool) -> Result<(), String> {
        if !started && !self.plan(update.lap)? {
            return Ok(());
        }
        let rows = validate_knockout_roster(update.rows, self.count)?;
        self.update(update.lap, &rows)
    }
    pub fn apply(&mut self, request: KnockoutRequest) -> Result<Option<bool>, String> {
        let KnockoutRequest { patch, command } = request;
        if let Some(retired) = patch.retired {
            self.retired = retired;
        }
        self.threshold = patch.threshold.unwrap_or(self.threshold);
        self.failed = patch.failed.unwrap_or(self.failed);
        self.complete = patch.complete.unwrap_or(self.complete);

        match command {
            KnockoutCommand::Reset => {
                self.reset();
                Ok(None)
            }
            KnockoutCommand::Plan(lap) => self.plan(lap).map(Some),
            KnockoutCommand::Update { update, started } => {
                self.apply_update(update, started)?;
                Ok(None)
            }
            KnockoutCommand::Unknown => Err(err("Unknown knockout operation")),
        }
    }
}

#[cfg(test)]
mod tests;

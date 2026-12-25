#[derive(Clone, Copy)]
pub enum KnockoutMode {
    Lap,
    Rank,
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

impl Knockout {
    pub fn new(mode: KnockoutMode, count: usize, laps: u32) -> Result<Self, String> {
        if !(2..=8).contains(&count) || laps == 0 {
            return Err("Invalid knockout configuration".into());
        }
        Ok(Self {
            count,
            laps: f64::from(laps),
            mode,
            retired: vec![],
            threshold: 1.,
            failed: false,
            complete: false,
        })
    }

    pub fn reset(&mut self) {
        self.retired.clear();
        self.threshold = 1.;
        self.failed = false;
        self.complete = false;
    }

    pub fn retired(&self) -> &[usize] {
        &self.retired
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    /// Slot order is authoritative (local first), with one (lap, distance) per racer.
    /// Retired racers remain in the input but cannot take a place or trigger a loss.
    pub fn update_from_progress(&mut self, progress: &[(f64, f64)]) -> Result<(), String> {
        let &(lap, _) = progress
            .first()
            .ok_or("Invalid knockout participant roster")?;
        if self.failed || self.complete {
            return Ok(());
        }
        if lap < 0. || lap.fract() != 0. {
            return Err("Knockout requires local lap".into());
        }
        // A local finish wins even if a rival crosses on the same tick.
        if lap > self.laps {
            self.complete = true;
            return Ok(());
        }
        if progress.len() != self.count {
            return Err("Invalid knockout participant roster".into());
        }
        if progress
            .iter()
            .any(|&(lap, _)| lap < 0. || lap.fract() != 0.)
        {
            return Err("Invalid knockout participant route".into());
        }

        let active = (0..self.count).filter(|id| !self.retired.contains(id));
        match self.mode {
            KnockoutMode::Rank => {
                let mut slots = [0; 8];
                let mut len = 0;
                for id in active {
                    if progress[id].0 > self.laps {
                        self.failed = true;
                        return Ok(());
                    }
                    slots[len] = id;
                    len += 1;
                }
                // Higher slots win exact ties, including in the reported retirement order.
                let order = &mut slots[..len];
                order.sort_unstable_by(|&a, &b| {
                    progress[b]
                        .1
                        .total_cmp(&progress[a].1)
                        .then_with(|| b.cmp(&a))
                });
                let place = order
                    .iter()
                    .position(|&id| id == 0)
                    .ok_or("Missing knockout local rank")?;
                self.retired.extend_from_slice(&order[place + 1..]);
                self.complete = place == 0;
            }
            KnockoutMode::Lap => {
                let mut remaining = active.filter(|&id| progress[id].0 <= self.threshold);
                if let (Some(last), None) = (remaining.next(), remaining.next()) {
                    self.threshold += 1.;
                    if last == 0 {
                        self.failed = true;
                    } else {
                        self.retired.push(last);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

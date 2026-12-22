use super::*;
use std::collections::VecDeque;

#[derive(Clone, Default)]
struct Pending {
    last: Option<u64>,
    held: u8,
    missing: u64,
    // Each participant submits strictly increasing steps. Gaps stay queued
    // until the missing steps have been resolved by the hold policy.
    future: VecDeque<StepInput>,
}

/// One packet contains all ordered edges for one participant and step.
/// Freeze once and retain the returned batch until the world commits it.
#[derive(Clone)]
pub struct InputQueue {
    roster: Roster,
    policy: Policy,
    step: u64,
    rows: Vec<Pending>,
}

impl InputQueue {
    pub fn new(roster: Roster, policy: Policy) -> Self {
        let rows = roster
            .entries()
            .iter()
            .map(|_| Pending::default())
            .collect();
        Self {
            roster,
            policy,
            step: 0,
            rows,
        }
    }

    pub(crate) fn restart(&mut self) {
        self.step = 0;
        self.rows.fill(Pending::default());
    }

    pub fn roster(&self) -> &Roster {
        &self.roster
    }

    pub fn submit(&mut self, input: StepInput) -> Result<(), &'static str> {
        let (index, seq) = self.validate(&input)?;
        self.insert(index, seq, input);
        Ok(())
    }

    /// At most one submission per racer. Validate the entire boundary before
    /// mutating sequence watermarks or consuming any queued input.
    pub(crate) fn submit_batch(&mut self, inputs: &[StepInput]) -> Result<(), &'static str> {
        let mut validated = [None; 8];
        for input in inputs {
            let (index, seq) = self.validate(input)?;
            if validated[index].replace((seq, input)).is_some() {
                return Err("Duplicate participant in batch");
            }
        }
        for (index, row) in validated.into_iter().enumerate() {
            if let Some((seq, input)) = row {
                self.insert(index, seq, input.clone());
            }
        }
        Ok(())
    }

    fn validate(&self, input: &StepInput) -> Result<(usize, u64), &'static str> {
        let index = self.roster.index(input.race, input.participant)?;
        let row = &self.rows[index];
        input.validate(&self.roster, self.step, self.policy.ahead, row.last)?;
        let Decision::Received(seq) = input.decision else {
            unreachable!()
        };
        let previous = match row.future.back() {
            Some(last) if last.step >= input.step => return Err("Duplicate or stale input step"),
            Some(last) if input.step - last.step - 1 <= self.policy.hold_steps => last.held,
            None if row.missing.saturating_add(input.step - self.step)
                <= self.policy.hold_steps =>
            {
                row.held
            }
            _ => 0,
        };
        if input.frame.now != input.step as f64 * f64::from(crate::TICK_MS)
            || input.resulting_mask(previous) != input.held
        {
            return Err("Input time or held buttons disagree with target step");
        }
        Ok((index, seq))
    }

    fn insert(&mut self, index: usize, seq: u64, input: StepInput) {
        let row = &mut self.rows[index];
        row.last = Some(seq);
        row.future.push_back(input);
    }

    pub(crate) fn missing_steps(&self, index: usize) -> u64 {
        self.rows[index].missing
    }

    pub(crate) fn freeze_batch(
        &mut self,
        inputs: &[StepInput],
    ) -> Result<Vec<StepInput>, &'static str> {
        self.submit_batch(inputs)?;
        self.freeze()
    }

    pub fn freeze(&mut self) -> Result<Vec<StepInput>, &'static str> {
        let step = self.step;
        let now = (step as f64) * f64::from(crate::TICK_MS);
        let mut batch = Vec::with_capacity(self.rows.len());
        self.step = step.checked_add(1).ok_or("Step counter exhausted")?;
        for (row, entry) in self.rows.iter_mut().zip(self.roster.entries()) {
            if row.future.front().is_some_and(|input| input.step == step) {
                let input = row.future.pop_front().unwrap();
                row.missing = 0;
                row.held = input.held;
                batch.push(input);
                continue;
            }
            let decision = if row.missing < self.policy.hold_steps {
                Decision::Hold
            } else if row.missing == self.policy.hold_steps {
                Decision::Release
            } else {
                Decision::Neutral
            };
            row.missing = row.missing.saturating_add(1);
            if decision == Decision::Release {
                row.held = 0;
            }
            batch.push(StepInput {
                race: self.roster.race(),
                participant: entry.participant,
                step,
                decision,
                held: row.held,
                frame: InputFrame {
                    now,
                    cancel: decision == Decision::Release,
                    acknowledged: 0,
                    edges: Default::default(),
                },
                timed: false,
            });
        }
        Ok(batch)
    }
}

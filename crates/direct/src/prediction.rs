use super::*;
use openkart_race_host::{PreparedRace, RaceCheckpoint, WorldSession};
use std::collections::VecDeque;

#[derive(Clone)]
struct Point {
    end: u32,
    held: u8,
    missing: u64,
    frame: RolloutFrame,
    checkpoint: Option<RaceCheckpoint>,
}
/// Local checkpoints never leave this world. End counts committed steps, so
/// the first unconfirmed command after a snapshot is exactly snapshot.end.
pub struct Prediction {
    world: WorldSession,
    policy: Policy,
    points: VecDeque<Point>,
    unconfirmed: VecDeque<Option<Controls>>,
    confirmed: u32,
    offset: [f64; 3],
}

#[derive(Debug, PartialEq)]
pub enum Correction {
    Stale,
    NeedBaseline,
    Verified,
    Replayed(f64),
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

impl Prediction {
    pub fn new(
        prepared: &mut PreparedRace,
        m: &Manifest,
        id: ParticipantId,
    ) -> Result<Self, String> {
        if requires_baselines(m) {
            return Err("This race requires authoritative snapshots".into());
        }
        let race = m.roster.race();
        let entry = m.roster.entries()[m.roster.index(race, id)?];
        let world =
            prepared.world_session(Roster::new(race, vec![entry])?, m.rules.policy, None)?;
        Ok(Self {
            world,
            policy: m.rules.policy,
            points: VecDeque::new(),
            unconfirmed: VecDeque::new(),
            confirmed: 0,
            offset: [0.; 3],
        })
    }
    pub fn steps(&self) -> u32 {
        self.world.steps()
    }
    pub fn frame(&self) -> Option<&RolloutFrame> {
        self.points.back().map(|p| &p.frame)
    }
    pub fn depth(&self) -> usize {
        self.unconfirmed.len()
    }
    pub fn observe(&mut self) -> Result<openkart_race_host::session::Observation, String> {
        self.world
            .observe(self.world.roster().entries()[0].participant)
    }
    pub fn display(&mut self) -> Option<[f64; 3]> {
        let p = self.frame()?.position;
        let shown = std::array::from_fn(|i| p[i] + self.offset[i]);
        self.offset = self.offset.map(|v| v * 0.75);
        Some(shown)
    }
    pub fn predict(&mut self, c: Option<Controls>) -> Result<(), String> {
        if self.depth() >= 128 {
            return Err("Prediction stalled: request baseline".into());
        }
        self.step(&c)?;
        self.unconfirmed.push_back(c);
        Ok(())
    }
    fn step(&mut self, c: &Option<Controls>) -> Result<(), String> {
        let roster = self.world.roster();
        let (mut held, mut missing) = self.points.back().map_or((0, 0), |p| (p.held, p.missing));
        let input = if let Some(c) = c {
            let packet = c.input(
                roster.race(),
                roster.entries()[0].participant,
                self.steps(),
                held,
            )?;
            held = c.0;
            missing = 0;
            Some(packet)
        } else {
            missing += 1;
            if missing > self.policy.hold_steps {
                held = 0;
            }
            None
        };
        let frame = self.world.advance(input.as_slice())?[0];
        let end = self.steps();
        let checkpoint = if end % 3 == 0 || end == 1 {
            Some(self.world.checkpoint()?)
        } else {
            None
        };
        self.points.push_back(Point {
            end,
            held,
            missing,
            frame,
            checkpoint,
        });
        Ok(())
    }
    /// Full reliable recovery also works in a fresh process. Reconstruct all
    /// hidden timers and physics using the same static simulator, then verify.
    pub fn baseline(
        &mut self,
        prepared: &mut PreparedRace,
        m: &Manifest,
        s: &NetworkSnapshot,
    ) -> Result<(), String> {
        self.validate(s)?;
        if s.history.len() != s.end as usize || s.end < self.confirmed {
            return Err("Invalid baseline".into());
        }
        let mut fresh = Self::new(prepared, m, ParticipantId(s.owner))?;
        for c in &s.history {
            fresh.step(c)?;
            if fresh.points.len() > 3 {
                fresh.points.pop_front();
            }
        }
        if !fresh.matches(s) {
            return Err("Static baseline diverged".into());
        }
        fresh.confirmed = s.end;
        fresh.points.back_mut().unwrap().checkpoint = Some(fresh.world.checkpoint()?);
        for c in self
            .unconfirmed
            .iter()
            .skip((s.end - self.confirmed) as usize)
        {
            fresh.predict(c.clone())?;
        }
        *self = fresh;
        Ok(())
    }
    fn validate(&self, s: &NetworkSnapshot) -> Result<(), String> {
        if s.owner != self.world.roster().entries()[0].participant.0
            || s.end == 0
            || s.history.len() > s.end as usize
            || s.cars.is_empty()
            || s.cars.len() > 8
            || s.history.iter().flatten().any(|c| !c.valid())
        {
            return Err("Invalid snapshot".into());
        }
        Ok(())
    }
    fn matches(&self, s: &NetworkSnapshot) -> bool {
        self.points
            .iter()
            .any(|p| p.end == s.end && p.held == s.held && State::from(&p.frame) == s.state)
    }
    pub fn reconcile(&mut self, s: &NetworkSnapshot) -> Result<Correction, String> {
        self.validate(s)?;
        if s.end <= self.confirmed {
            return Ok(Correction::Stale);
        }
        let n = (s.end - self.confirmed) as usize;
        let teleport = self
            .points
            .iter()
            .find(|p| p.end == s.end)
            .is_some_and(|p| distance(p.frame.position, s.state.position) > 10.);
        if n > s.history.len() || n > self.depth() || s.state.reset || teleport {
            return Ok(Correction::NeedBaseline);
        }
        let authoritative = &s.history[s.history.len() - n..];
        let mut result = Correction::Verified;
        if !self.unconfirmed.iter().take(n).eq(authoritative) || !self.matches(s) {
            let Some(index) = self
                .points
                .iter()
                .rposition(|p| p.end == self.confirmed && p.checkpoint.is_some())
            else {
                return Ok(Correction::NeedBaseline);
            };
            let old = self.frame().unwrap().position;
            let prior = self.world.checkpoint()?;
            let prior_points = self.points.clone();
            self.world
                .restore(self.points[index].checkpoint.as_ref().unwrap())?;
            self.points.truncate(index + 1);
            for c in authoritative {
                self.step(c)?;
            }
            if !self.matches(s) {
                self.world.restore(&prior)?;
                self.points = prior_points;
                return Ok(Correction::NeedBaseline);
            }
            let tail: Vec<_> = self.unconfirmed.iter().skip(n).cloned().collect();
            for c in &tail {
                self.step(c)?;
            }
            let new = self.frame().unwrap().position;
            let error = distance(old, new);
            self.offset = if error < 1. {
                std::array::from_fn(|i| old[i] - new[i])
            } else {
                [0.; 3]
            };
            result = Correction::Replayed(error);
        }
        self.confirmed = s.end;
        self.unconfirmed.drain(..n);
        while self.points.front().is_some_and(|p| p.end < s.end) {
            self.points.pop_front();
        }
        Ok(result)
    }
}

/// Render in server steps. Never extrapolate farther than two steps or
/// interpolate through a teleport.
pub fn interpolate(
    a: &NetworkSnapshot,
    b: &NetworkSnapshot,
    i: usize,
    at: f64,
) -> Option<[f64; 3]> {
    let x = a.cars.get(i)?.0.map(|v| f64::from(v) * 0.001);
    let y = b.cars.get(i)?.0.map(|v| f64::from(v) * 0.001);
    if b.end <= a.end || distance(x, y) > 10. {
        return Some(y);
    }
    let t =
        (at - f64::from(a.end)).clamp(0., f64::from(b.end - a.end) + 2.) / f64::from(b.end - a.end);
    Some(std::array::from_fn(|k| x[k] + (y[k] - x[k]) * t))
}

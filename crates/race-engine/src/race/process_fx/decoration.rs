//! Original Aura/HeadBand selectors. Scene/core bank identities are bound once;
//! phase deadlines and reset epochs stay in the shared App owner.
use super::{error, uint};
use crate::RuntimeError;
#[derive(Clone)]
pub(crate) struct Decoration {
    pub(crate) kind: u8,
    pub(crate) phase: u8,
    pub(crate) slot: i32,
    started: u32,
    offset: f64,
    spawn: u32,
    end: u32,
    loop_period: u32,
    pub(super) count: usize,
    pub(crate) bound: bool,
    pub(crate) scenes: Vec<[u32; 3]>,
    pub(crate) flight: super::headband::Shared,
}
impl Decoration {
    pub(crate) fn new(v: &[f64]) -> Result<Self, RuntimeError> {
        if v.len() != 5
            || v.iter().any(|v| !v.is_finite())
            || v[0] < 0.
            || v[0] > 2.
            || v[0] != v[0].trunc()
            || !matches!(v[3] as usize, 2 | 3 | 4)
            || v[3] != (v[3] as usize) as f64
        {
            return Err(error("Decoration owner shape"));
        }
        let kind = v[0] as u8;
        let count = v[3] as usize;
        if (kind == 2 && count != 4) || (kind != 2 && count == 4) {
            return Err(error("Decoration slot count"));
        }
        Ok(Self {
            kind,
            phase: 1,
            slot: 0,
            started: 0,
            offset: 0.,
            spawn: uint(v[1]),
            end: uint(v[2]),
            loop_period: uint(v[4]),
            count,
            bound: false,
            scenes: vec![],
            flight: Default::default(),
        })
    }
    pub(crate) fn snapshot(&self) -> Vec<f64> {
        vec![
            self.phase as f64,
            self.slot as f64,
            self.started as f64,
            self.offset,
            self.bound as u8 as f64,
        ]
    }
    /// [slot,time] reset actions; command 1 advances one exact source invocation.
    pub(crate) fn command(
        &mut self,
        op: u32,
        v: &[f64],
    ) -> Result<(Vec<f64>, Vec<(usize, f64)>), RuntimeError> {
        let time = v.first().copied().unwrap_or(0.);
        let now = uint(time);
        let mut reset = vec![];
        if op == 4
            && (v.len() != 2 && v.len() != 18
                || v.iter().any(|v| !v.is_finite())
                || !(0. ..=3.).contains(&time)
                || time.fract() != 0.)
        {
            return Err(error("Head band state/frame shape"));
        }
        match op {
            0 => {}
            1 => {
                if self.kind != 2 {
                    match self.phase {
                        1 => {
                            reset.push((0, now as f64));
                            self.phase = 2;
                            self.started = now;
                            self.slot = 0;
                        }
                        2 => {
                            let ready = if self.kind == 1 {
                                now > self.started.wrapping_add(self.spawn)
                            } else {
                                (now as f64 - self.started as f64) > self.spawn as f64
                            };
                            if ready {
                                reset.push((1, now as f64));
                                self.phase = 3;
                                self.slot = 1;
                                if self.kind == 1 {
                                    self.started = now;
                                }
                            }
                        }
                        3 => {}
                        4 => {
                            self.phase = 5;
                            if self.kind == 1 {
                                reset.push((1, now as f64 - self.offset));
                                self.started = now;
                                self.slot = 1;
                            }
                        }
                        5 => {
                            if self.kind == 0
                                || !(self.offset <= self.loop_period as f64 * 5.
                                    && now
                                        <= uint(
                                            self.started as f64 + self.loop_period as f64 * 5.
                                                - self.offset,
                                        ))
                            {
                                self.phase = 6;
                                self.started = now;
                                if self.count == 3 {
                                    reset.push((2, now as f64));
                                    self.slot = 2;
                                } else {
                                    self.slot = -1;
                                    self.phase = 0;
                                }
                            }
                        }
                        6 => {
                            let ready = if self.kind == 1 {
                                now > self.started.wrapping_add(self.end)
                            } else {
                                self.end == 0 || now as f64 - self.started as f64 >= self.end as f64
                            };
                            if ready {
                                self.slot = -1;
                                self.phase = 0;
                            }
                        }
                        0 => {}
                        _ => return Err(error("Decoration phase")),
                    }
                }
            }
            2 => {
                *self
                    .flight
                    .lock()
                    .map_err(|_| error("Head band owner poisoned"))? = Default::default();
                self.started = 0;
                self.offset = 0.;
                self.phase = 1;
                self.slot = 0;
                if self.kind == 2 {
                    for slot in 0..self.count {
                        reset.push((slot, time));
                    }
                } else {
                    reset.push((0, time));
                }
            }
            3 => {
                if self.kind != 2 && matches!(self.phase, 1 | 2 | 3) {
                    self.offset = if self.kind == 1 { time } else { 0. };
                    self.phase = 4;
                }
            }
            4 => {
                if self.kind != 2 {
                    return Err(error("Decoration state owner kind"));
                }
                let state = time.trunc();
                self.flight
                    .lock()
                    .map_err(|_| error("Head band owner poisoned"))?
                    .command(
                        state as u8,
                        v[1],
                        (v.len() == 18).then(|| v[2..18].try_into().unwrap()),
                    );
                let slot = if state == 0. {
                    Some(1)
                } else if state == 1. || state == 2. {
                    Some(2)
                } else if state == 3. {
                    Some(3)
                } else {
                    None
                };
                if let Some(slot) = slot {
                    if self.slot != slot as i32 {
                        self.slot = slot as i32;
                        reset.push((slot, v.get(1).copied().unwrap_or(0.)));
                    }
                }
            }
            _ => return Err(error("Unknown decoration command")),
        }
        Ok((self.snapshot(), reset))
    }
}
#[cfg(feature = "desktop")]
include!("decoration_view.rs");

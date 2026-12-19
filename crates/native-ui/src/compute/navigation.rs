use super::{integer, same_number};
use crate::numeric;
use std::collections::BTreeMap;

// Navigation preserves quiet windows, truncation, axis/slop thresholds and
// click suppression as one registered event owner. Keep momentum, reversal,
// canceled capture and nested callback ordering intact.
#[derive(Default)]
pub(super) struct Navigation {
    pointer: Option<f64>,
    x: f64,
    y: f64,
    last_x: f64,
    last_y: f64,
    axis: u8,
    moved: bool,
    direction: f64,
    last_wheel: Option<f64>,
    suppressed: Option<f64>,
    scrolls: BTreeMap<u32, (f64, f64)>,
}

impl Navigation {
    pub(super) fn event(&mut self, v: &[f64]) -> Result<Vec<f64>, String> {
        if v.is_empty() {
            return Err("Missing navigation event".into());
        }
        match v[0] as u32 {
            0 => {
                if v.len() != 8 {
                    return Err("Invalid wheel event".into());
                }
                let delta = if v[1].abs() > v[2].abs() { v[1] } else { v[2] };
                let delta = if delta.is_finite() { delta } else { 0. };
                let scaled = delta
                    * if v[3] == 1. {
                        v[5]
                    } else if v[3] == 2. {
                        v[6]
                    } else {
                        1.
                    };
                let direction = if delta == 0. {
                    0.
                } else if delta > 0. {
                    1.
                } else {
                    -1.
                };
                let fresh = self.last_wheel.map_or(true, |last| v[4] - last >= 180.);
                if direction != 0. {
                    self.last_wheel = Some(v[4]);
                }
                Ok(vec![scaled, if fresh { direction } else { 0. }])
            }
            1 => {
                if v.len() != 6 {
                    return Err("Invalid pointer begin".into());
                }
                self.suppressed = None;
                self.pointer = Some(v[1]);
                self.x = v[2];
                self.y = v[3];
                self.last_x = v[4];
                self.last_y = v[5];
                self.axis = 0;
                self.moved = false;
                self.direction = 0.;
                Ok(vec![])
            }
            2 | 3 => {
                if v.len() != 8 {
                    return Err("Invalid pointer event".into());
                }
                if self.pointer != Some(v[1]) {
                    return Ok(vec![0.; 7]);
                }
                let dx = v[2] - self.x;
                let dy = v[3] - self.y;
                let fresh = self.axis == 0;
                if fresh && dx.abs().max(dy.abs()) >= 8. {
                    self.axis = if dx.abs() > dy.abs() { 1 } else { 2 };
                }
                if self.axis == 0 {
                    if v[0] == 3. {
                        self.pointer = None;
                    }
                    return Ok(vec![0.; 7]);
                }
                let distance = if self.axis == 1 { dx } else { dy };
                if distance.abs() >= 8. {
                    self.moved = true;
                }
                let target = (-distance / 48.).trunc();
                if target != 0. {
                    self.direction = if target > 0. { 1. } else { -1. };
                }
                let scroll = if v[6] != 0. {
                    self.last_y - v[5]
                } else {
                    self.last_x - v[4]
                };
                self.last_x = v[4];
                self.last_y = v[5];
                let end = v[0] == 3.;
                let page = if end && self.moved && distance.abs() >= 48. {
                    self.direction
                } else {
                    0.
                };
                if end {
                    self.pointer = None;
                    if self.moved {
                        self.suppressed = Some(v[7] + 600.);
                    }
                }
                Ok(vec![
                    1.,
                    (fresh) as u8 as f64,
                    self.axis as f64,
                    scroll,
                    (self.moved) as u8 as f64,
                    page,
                    self.direction,
                ])
            }
            4 => {
                self.pointer = None;
                Ok(vec![])
            }
            5 => {
                if v.len() != 4 {
                    return Err("Invalid click event".into());
                }
                let suppress =
                    self.suppressed.is_some_and(|until| v[1] <= until) && v[2] != 0. && v[3] == 0.;
                if suppress {
                    self.suppressed = None;
                }
                Ok(vec![(suppress) as u8 as f64])
            }
            6 => {
                self.suppressed = None;
                Ok(vec![])
            }
            7 | 9 => {
                let delta = v[0] == 9.;
                if v.len() != if delta { 5 } else { 4 } {
                    return Err("Invalid scroll update".into());
                }
                let key = integer(v[1], u32::MAX as usize)? as u32;
                let observed = v[3];
                let entry = self.scrolls.entry(key).or_insert((observed, observed));
                if !same_number(observed, entry.1) {
                    entry.0 = observed;
                }
                entry.0 = numeric::max(
                    0.,
                    numeric::min(v[2], entry.0 + if delta { v[4] } else { 0. }),
                );
                entry.1 = entry.0;
                Ok(vec![
                    entry.0,
                    v[2],
                    (v[2] > 0.) as u8 as f64,
                    (entry.0 > 0.) as u8 as f64,
                    (entry.0 < v[2]) as u8 as f64,
                ])
            }
            8 => {
                if v.len() != 8 {
                    return Err("Invalid scroll page".into());
                }
                integer(v[1], u32::MAX as usize)?; // Retain original key validation.
                let offset = v[7];
                let direction = v[2];
                let max = v[3];
                let delta = if direction < 0. && offset <= 0. || direction > 0. && offset >= max {
                    if direction < 0. {
                        max
                    } else {
                        -max
                    }
                } else {
                    direction * if v[6] != 0. { v[5] } else { v[4] }
                };
                Ok(vec![delta])
            }
            10 => {
                if v.len() != 2 {
                    return Err("Invalid scroll removal".into());
                }
                self.scrolls
                    .remove(&(integer(v[1], u32::MAX as usize)? as u32));
                Ok(vec![])
            }
            11 => {
                if v.len() != 4 {
                    return Err("Invalid scrollbar action".into());
                }
                Ok(vec![numeric::max(0., numeric::min(1., v[1] + v[2] * v[3]))])
            }
            _ => Err("Unknown navigation event".into()),
        }
    }
}

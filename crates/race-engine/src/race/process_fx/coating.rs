//! Exact original coating clock/window state. Atlas bytes enter once, and the
//! resident material consumer reads windows without a host frame payload.
use super::{error, uint};
use crate::RuntimeError;
use std::{collections::BTreeMap, sync::Arc};
const CLOCK_ERROR: &str = "Coating clock must be a uint32";
pub(super) fn clock_time(time: f64, normalized: bool) -> Result<u32, &'static str> {
    if normalized {
        return Ok(uint(time));
    }
    if !time.is_finite() || time.fract() != 0. || time < 0. || time > u32::MAX as f64 {
        return Err(CLOCK_ERROR);
    }
    Ok(time as u32)
}
pub(super) fn frame_time(time: f64) -> Result<u32, &'static str> {
    if !time.is_finite() || time < 0. || time > u32::MAX as f64 {
        return Err(CLOCK_ERROR);
    }
    Ok(time.trunc() as u32)
}
pub fn tick(time: f64, normalized: bool) -> Result<f64, RuntimeError> {
    clock_time(time, normalized).map(f64::from).map_err(error)
}
fn relative(value: f64, length: usize) -> usize {
    let value = if value.is_nan() { 0. } else { value.trunc() };
    if value < 0. {
        (length as f64 + value).max(0.) as usize
    } else {
        value.min(length as f64) as usize
    }
}
/// Preserve TypedArray.subarray/set clipping, including already copied rows on
/// a later RangeError. Return true only when the original set would throw.
pub fn copy_window(width: f64, pixels: &[u8], start: f64, height: f64, out: &mut [u8]) -> bool {
    let mut row = 0usize;
    while (row as f64) < height {
        let offset = (row as f64 * width + start) * 4.;
        let begin = relative(offset, pixels.len());
        let end = relative(offset + 512., pixels.len()).max(begin);
        let at = row * 512;
        let count = end - begin;
        if at > out.len() || count > out.len() - at {
            return true;
        }
        out[at..at + count].copy_from_slice(&pixels[begin..end]);
        row += 1;
    }
    false
}
pub fn copy_packet(values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    if values.len() < 5 {
        return Err(error("Invalid coating copy packet"));
    }
    let count = |v: f64| {
        if v.is_finite() && v >= 0. && v.fract() == 0. && v <= 1024. * 1024. {
            Some(v as usize)
        } else {
            None
        }
    };
    let source = count(values[3]).ok_or_else(|| error("Invalid coating copy packet"))?;
    let output = count(values[4]).ok_or_else(|| error("Invalid coating copy packet"))?;
    if values.len() != 5 + source + output {
        return Err(error("Invalid coating copy packet"));
    }
    let pixels = values[5..5 + source]
        .iter()
        .map(|v| *v as u8)
        .collect::<Vec<_>>();
    let mut out = values[5 + source..]
        .iter()
        .map(|v| *v as u8)
        .collect::<Vec<_>>();
    let failed = copy_window(values[0], &pixels, values[1], values[2], &mut out);
    let mut result = Vec::with_capacity(1 + out.len());
    result.push(failed as u8 as f64);
    result.extend(out.into_iter().map(|v| v as f64));
    Ok(result)
}
#[derive(Clone)]
pub struct CoatingFrame {
    pub index: u32,
    pub source_index: u32,
    pub width: u32,
    pub height: u32,
    pub revision: u64,
    pub bytes: Arc<[u8]>,
}
struct Atlas {
    index: u32,
    manager: u32,
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
    window: Arc<[u8]>,
    revision: u64,
}
pub struct Clock {
    position: f64,
    direction: f64,
    deadline: f64,
    next: u32,
    next_manager: u32,
    managers: std::collections::BTreeSet<u32>,
    draws: usize,
    atlases: BTreeMap<u32, Atlas>,
}
impl Clock {
    pub fn new(values: &[f64]) -> Self {
        Self {
            position: values.first().copied().unwrap_or(0.),
            direction: values.get(1).copied().unwrap_or(1.),
            deadline: values.get(2).copied().unwrap_or(0.),
            next: 0,
            next_manager: 0,
            managers: Default::default(),
            draws: 0,
            atlases: BTreeMap::new(),
        }
    }
    fn advance(&mut self, time: u32) -> bool {
        if f64::from(time) <= self.deadline {
            return false;
        }
        self.deadline = f64::from(time.wrapping_add(30));
        self.position += self.direction;
        if self.position == 120. {
            self.direction = -1.;
        } else if self.position == 0. {
            self.direction = 1.;
        }

        true
    }
    fn update_windows(&mut self, leases: &[u32]) -> Result<(), RuntimeError> {
        let leases = leases
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        if leases.iter().any(|id| !self.atlases.contains_key(id)) {
            return Err(error("Coating atlas lease missing"));
        }
        let managers = leases
            .iter()
            .map(|id| self.atlases[id].manager)
            .collect::<std::collections::BTreeSet<_>>();
        for atlas in self
            .atlases
            .values_mut()
            .filter(|atlas| managers.contains(&atlas.manager))
        {
            if atlas.width >= 256 {
                if copy_window(
                    atlas.width as f64,
                    &atlas.pixels,
                    self.position,
                    128.,
                    Arc::make_mut(&mut atlas.window),
                ) {
                    return Err(error("Coating atlas window rejected"));
                }
                atlas.revision += 1;
            }
        }
        Ok(())
    }
    pub fn frame(&mut self, time: f64, leases: &[u32]) -> Result<Vec<CoatingFrame>, RuntimeError> {
        let time = frame_time(time).map_err(error)?;
        let leases = leases
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if leases.iter().any(|id| !self.atlases.contains_key(id)) {
            return Err(error("Coating atlas lease missing"));
        }
        if self.advance(time) {
            self.update_windows(&leases)?;
        }
        Ok(leases
            .into_iter()
            .map(|index| {
                let a = &self.atlases[&index];
                CoatingFrame {
                    index,
                    source_index: a.index,
                    width: 128,
                    height: a.height,
                    revision: a.revision,
                    bytes: a.window.clone(),
                }
            })
            .collect())
    }
    pub fn bind(&mut self) -> Result<(), RuntimeError> {
        self.draws = self
            .draws
            .checked_add(1)
            .ok_or_else(|| error("Coating draw lease budget"))?;
        Ok(())
    }
    pub fn unbind(&mut self) -> Result<(), RuntimeError> {
        if self.draws == 0 {
            return Err(error("Coating draw lease missing"));
        }
        self.draws -= 1;
        Ok(())
    }
    pub fn command(&mut self, op: u32, values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        let get = |i| values.get(i).copied().unwrap_or(0.);
        match op {
            0 => Ok(vec![
                self.position,
                self.direction,
                self.deadline,
                self.draws as f64,
            ]),
            1 | 6 => {
                let time = clock_time(get(0), op == 6).map_err(error)?;
                let changed = self.draws == 0 && self.advance(time);
                Ok(vec![changed as u8 as f64])
            }
            2 => {
                let (index, width, height) = (get(0), get(1), get(2));
                if index.fract() != 0. || !(1. ..=255.).contains(&index) {
                    return Err(error("Unsupported coating texture index"));
                }
                if !(if index == 255. {
                    width == 256. && height == 256.
                } else {
                    (width == 128. || width == 256.) && height == 128.
                }) {
                    return Err(error(&format!(
                        "Unsupported coating texture size {}×{}",
                        width, height
                    )));
                }
                let size = width as usize * height as usize * 4;
                if values.len() != 4 + size
                    || values[4..]
                        .iter()
                        .any(|v| !v.is_finite() || v.fract() != 0. || *v < 0. || *v > 255.)
                {
                    return Err(error("Invalid coating RGBA atlas"));
                }
                let manager = uint(get(3));
                if !self.managers.contains(&manager) {
                    return Err(error("Coating manager lease missing"));
                }
                let pixels = values[4..].iter().map(|v| *v as u8).collect::<Vec<_>>();
                let mut window = vec![0; 128 * height as usize * 4];
                if copy_window(width, &pixels, 0., height, &mut window) {
                    return Err(error("Coating atlas window rejected"));
                }
                self.next = self
                    .next
                    .checked_add(1)
                    .ok_or_else(|| error("Coating atlas lease budget"))?;
                let id = self.next;
                self.atlases.insert(
                    id,
                    Atlas {
                        index: index as u32,
                        manager,
                        width: width as u32,
                        height: height as u32,
                        pixels: pixels.into(),
                        window: window.into(),
                        revision: 0,
                    },
                );
                Ok(vec![id as f64])
            }
            3 => {
                let a = self
                    .atlases
                    .get(&uint(get(0)))
                    .ok_or_else(|| error("Coating atlas lease missing"))?;
                let mut out = vec![128., a.height as f64, a.revision as f64];
                out.extend(a.window.iter().map(|v| *v as f64));
                Ok(out)
            }
            4 => {
                if self.atlases.remove(&uint(get(0))).is_none() {
                    return Err(error("Coating atlas lease missing"));
                }
                Ok(vec![])
            }
            5 => {
                match uint(get(0)) {
                    0 => self.position = get(1),
                    1 => self.direction = get(1),
                    2 => self.deadline = get(1),
                    _ => return Err(error("Unknown coating clock field")),
                }
                Ok(vec![])
            }
            7 => {
                self.bind()?;
                Ok(vec![])
            }
            8 => {
                self.unbind()?;
                Ok(vec![])
            }
            // Headless observation of the SAME direct-frame path used by the
            // resident Model. Metadata only; RGBA never returns in this op.
            13 => {
                let leases = values
                    .get(1..)
                    .unwrap_or(&[])
                    .iter()
                    .map(|v| uint(*v))
                    .collect::<Vec<_>>();
                let frames = self.frame(get(0), &leases)?;
                Ok(frames
                    .into_iter()
                    .flat_map(|f| {
                        [
                            f.index as f64,
                            f.source_index as f64,
                            f.width as f64,
                            f.height as f64,
                            f.revision as f64,
                        ]
                    })
                    .collect())
            }
            11 => {
                self.next_manager = self
                    .next_manager
                    .checked_add(1)
                    .ok_or_else(|| error("Coating manager lease budget"))?;
                self.managers.insert(self.next_manager);
                Ok(vec![self.next_manager as f64])
            }
            12 => {
                let manager = uint(get(0));
                if self.atlases.values().any(|a| a.manager == manager) {
                    return Err(error("Coating manager still owns atlases"));
                }
                if !self.managers.remove(&manager) {
                    return Err(error("Coating manager lease missing"));
                }
                Ok(vec![])
            }
            10 => {
                let leases = values.iter().map(|v| uint(*v)).collect::<Vec<_>>();
                self.update_windows(&leases)?;
                Ok(vec![])
            }
            9 => Ok(vec![
                self.atlases.len() as f64,
                self.atlases
                    .values()
                    .map(|a| a.pixels.len() + a.window.len())
                    .sum::<usize>() as f64,
                self.draws as f64,
                self.managers.len() as f64,
            ]),
            _ => Err(error("Unknown coating clock operation")),
        }
    }
}
// Optimization note (coating-atlas-ingress): the existing ProcessFX numeric bridge
// transports one cold RGBA atlas. A byte-specific ABI could remove f64 expansion
// and copies; require identical registration/lease/errors/window and release A/B.
// Init/CPU/memory benefit NOT_MEASURED. Hot NativeWorld reads Arc byte windows
// directly, and no per-frame RGBA payload travels through host.

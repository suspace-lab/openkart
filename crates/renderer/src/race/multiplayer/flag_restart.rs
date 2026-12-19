//! The authoritative goldenAt only schedules local suspension and one grid
//! relocation. This owner does not decide golden mode, possession or outcomes.
use super::*;
pub(super) struct Restart {
    pose: [f64; 9],
    at: Option<f64>,
    restored: bool,
}
impl Restart {
    pub(super) fn read(config: &Value) -> Result<Option<Self>> {
        let Some(pose) = config.get("flagGridPose").filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        if !boolean_or_false(&config["flagMode"]) {
            return Err("Flag grid requires the immutable flag mode");
        }
        let mut out = [0.; 9];
        for (i, key) in ["position", "forward", "up"].into_iter().enumerate() {
            for (j, axis) in ["x", "y", "z"].into_iter().enumerate() {
                out[i * 3 + j] = pose[key][axis]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or("Invalid immutable flag grid pose")?;
            }
        }
        Ok(Some(Self {
            pose: out,
            at: None,
            restored: false,
        }))
    }
    pub(super) fn schedule(&mut self, at: f64) -> Result<bool> {
        if !at.is_finite() || at < 0. {
            return Err("Invalid authoritative golden clock");
        }
        if self.at.is_some() || self.restored {
            return Ok(false);
        }
        self.at = Some(at);
        Ok(true)
    }
    pub(super) fn waiting(&self, time: f64, finished: bool) -> bool {
        !finished && self.at.is_some_and(|at| time < at)
    }
    fn advance(&mut self, time: f64, phase: u32, finished: bool) -> (bool, bool) {
        let Some(at) = self.at.filter(|_| phase == 2 && !finished) else {
            return (false, false);
        };
        let waiting = time < at;
        let restore = !self.restored && time >= at - crate::presentation_rules::FLAG_GRID_LEAD_MS;
        if restore {
            self.restored = true;
        }
        if !waiting {
            self.at = None;
        }
        (waiting, restore)
    }
    pub(super) fn update<K: core::Kernel>(
        &mut self,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
        time: f64,
        phase: u32,
        finished: bool,
    ) -> Result<(bool, bool)> {
        let active = self.at.is_some() && phase == 2 && !finished;
        let (waiting, restore) = self.advance(time, phase, finished);
        if !active {
            return Ok((false, false));
        }
        driver.motion_lock(waiting)?;
        if restore {
            driver.restore_grid_pose(&self.pose, time)?;
        }
        if waiting {
            driver.locked_clock(time)?;
        }
        Ok((waiting, restore))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn owner() -> Restart {
        Restart::read(&json!({"flagMode":true,"flagGridPose":{"position":{"x":1,"y":2,"z":3},"forward":{"x":0,"y":0,"z":-1},"up":{"x":0,"y":1,"z":0}}})).unwrap().unwrap()
    }
    #[test]
    fn golden_grid_restore_and_release_are_once_and_finish_supersedes_wait() {
        let mut r = owner();
        assert!(r.schedule(10000.).unwrap());
        assert!(!r.schedule(11000.).unwrap());
        assert_eq!(r.advance(4999., 2, false), (true, false));
        assert_eq!(r.advance(5000., 2, false), (true, true));
        assert_eq!(r.advance(6000., 2, false), (true, false));
        assert_eq!(r.advance(10000., 2, false), (false, false));
        assert!(!r.schedule(12000.).unwrap());
        assert!(!r.waiting(10001., false));
        let mut r = owner();
        r.schedule(10000.).unwrap();
        assert_eq!(r.advance(5000., 2, true), (false, false));
        assert!(!r.waiting(5000., true));
    }
    #[test]
    fn late_golden_snapshot_still_restores_exactly_once() {
        let mut r = owner();
        r.schedule(10000.).unwrap();
        assert_eq!(r.advance(15000., 2, false), (false, true));
        assert_eq!(r.advance(15001., 2, false), (false, false));
        assert_eq!(r.advance(5000., 1, false), (false, false));
    }
}

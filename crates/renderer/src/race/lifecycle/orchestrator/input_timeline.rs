use crate::race_protocol::{InputEdge, InputFrame};
use openkart_simulation::{app_runtime as core, race_driver::DriverKernel};

/// Schedule accepted input in arrival order on the driver's integer clock.
/// Legacy packets still dispatch all edges before one coordinator call.
pub(super) struct InputTimeline {
    end: u32,
    cursor: u32,
    timed: bool,
    elapsed: Option<f64>,
}
impl InputTimeline {
    pub(super) fn new<K: core::Kernel>(
        frame: &InputFrame,
        driver: &mut DriverKernel<'_, K>,
        end: u32,
        timing_allowed: bool,
    ) -> Result<Self, &'static str> {
        let timed = timing_allowed && frame.has_timed_edges();
        let mut cursor = end;
        if timed {
            cursor = driver.input_interval_start(end)?;
        }
        Ok(Self {
            end,
            cursor,
            timed,
            elapsed: None,
        })
    }

    pub(super) fn edge_time(&self, edge: InputEdge, convert: impl FnOnce(f64) -> u32) -> u32 {
        if self.timed {
            edge.event_at
                .map_or(self.cursor, convert)
                .clamp(self.cursor, self.end)
        } else {
            self.end
        }
    }

    pub(super) fn has_interval(&self) -> bool {
        self.timed && self.cursor < self.end
    }

    pub(super) fn before(&mut self, time: u32) -> bool {
        if time <= self.cursor {
            return false;
        }
        self.cursor = time;
        true
    }

    pub(super) fn needs_tail(&self) -> bool {
        self.elapsed.is_none() || self.cursor < self.end
    }

    pub(super) fn record<K: core::Kernel>(&mut self, driver: &DriverKernel<'_, K>) {
        self.elapsed = Some(
            self.elapsed
                .map_or(driver.elapsed, |elapsed| elapsed + driver.elapsed),
        );
    }

    pub(super) fn publish<K: core::Kernel>(&self, driver: &mut DriverKernel<'_, K>) {
        if let Some(elapsed) = self.elapsed {
            driver.elapsed = elapsed;
        }
    }
}

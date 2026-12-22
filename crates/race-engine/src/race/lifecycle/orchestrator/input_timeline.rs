use super::Clock;
use crate::race_protocol::{InputEdge, InputFrame};
use openkart_simulation::{app_runtime as core, race_driver::DriverKernel};

/// A timed key may require driving up to its timestamp first. Commands
/// are decoded after that segment, preserving partial failure ordering.
pub(super) struct ScheduledEdge {
    pub(super) edge: InputEdge,
    pub(super) at: u32,
    pub(super) advance: bool,
}

pub(super) struct AcceptedEdge {
    pub(super) map_press: bool,
    response: smallvec::SmallVec<[f64; 32]>,
}

impl AcceptedEdge {
    pub(super) fn apply(clock: &mut Clock, edge: InputEdge) -> core::Result<Option<Self>> {
        let map_press = clock.input.map_press(edge.action, edge.down);
        let response = clock.input.command_inline(12, &edge.words())?;
        Ok((response[0] == 0.).then_some(Self {
            map_press,
            response,
        }))
    }

    pub(super) fn commands(&self, host_items: bool) -> impl Iterator<Item = (u32, f64, &[f64])> {
        self.response[24..].chunks_exact(3).filter_map(move |row| {
            let code = row[0] as u32;
            (!host_items || !matches!(code, 6 | 7)).then_some((
                code,
                row[1],
                &self.response[16..24],
            ))
        })
    }
}

/// Schedule accepted input in arrival order on the driver's integer clock.
/// Legacy packets still dispatch all edges before one coordinator call.
pub(super) struct InputTimeline<'a> {
    edges: &'a [InputEdge],
    deferred: &'a [InputEdge],
    end: u32,
    cursor: u32,
    timed: bool,
    elapsed: Option<f64>,
}
impl<'a> InputTimeline<'a> {
    pub(super) fn new<K: core::Kernel>(
        frame: &'a InputFrame,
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
            edges: &frame.edges,
            deferred: &[],
            end,
            cursor,
            timed,
            elapsed: None,
        })
    }

    pub(super) fn has_interval(&self) -> bool {
        self.timed && self.cursor < self.end
    }

    /// A peer snapshot consumes endpoint edges after its authoritative update.
    /// Every other edge has the same arrival ordering, clamping and splitting.
    pub(super) fn next(
        &mut self,
        defer_end: bool,
        convert: impl FnOnce(f64) -> u32,
    ) -> Option<ScheduledEdge> {
        let (&edge, rest) = self.edges.split_first()?;
        let at = if self.timed {
            edge.event_at
                .map_or(self.cursor, convert)
                .clamp(self.cursor, self.end)
        } else {
            self.end
        };
        if defer_end && at == self.end {
            self.deferred = self.edges;
            self.edges = &[];
            return None;
        }
        let advance = at > self.cursor;
        self.cursor = at;
        self.edges = rest;
        Some(ScheduledEdge { edge, at, advance })
    }

    pub(super) fn deferred(&self) -> &'a [InputEdge] {
        self.deferred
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_edges_are_ordered_and_endpoints_consumed_once() {
        let rows = [5., 12., 11., 20., 21.].map(|at| InputEdge {
            action: 2.,
            down: 1.,
            event_at: Some(at),
        });
        for deferred in [false, true] {
            let mut timeline = InputTimeline {
                edges: &rows,
                deferred: &[],
                end: 20,
                cursor: 10,
                timed: true,
                elapsed: None,
            };
            let mut consumed = vec![];
            while let Some(step) = timeline.next(deferred, |at| at as u32) {
                consumed.push((step.at, step.advance));
            }
            assert_eq!(consumed[..3], [(10, false), (12, true), (12, false)]);
            if deferred {
                assert_eq!(consumed.len(), 3);
                assert_eq!(timeline.deferred().len(), 2);
                assert_eq!(timeline.deferred()[0].event_at, Some(20.));
                assert_eq!(timeline.deferred()[1].event_at, Some(21.));
            } else {
                assert_eq!(consumed[3..], [(20, true), (20, false)]);
                assert!(timeline.deferred().is_empty());
            }
        }
    }
}

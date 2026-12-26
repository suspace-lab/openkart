//! Countdown-timed sliding rows from the authored race enchant panel.
use crate::presentation::COUNTDOWN_MS;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Row {
    pub template_origin: [f64; 2],
    pub sliding_window: bool,
}

impl Row {
    fn target(self, index: usize, step: f64) -> [f64; 2] {
        let [x, y] = if self.sliding_window {
            self.template_origin
        } else {
            [110., 445.]
        };
        [x + index as f64 * 20., y - index as f64 * step]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DrawRow {
    pub offset: [f64; 2],
    pub visible: bool,
}

#[derive(Clone, Default)]
pub struct EnchantIntro {
    generation: Option<u32>,
    rows: Vec<Row>,
    anchor: Option<f64>,
    last_elapsed: Option<f64>,
    positions: Vec<Option<f64>>,
}

impl EnchantIntro {
    pub fn plan(
        &mut self,
        generation: u32,
        rows: &[Row],
        time_ms: f64,
        anchor: Option<f64>,
    ) -> Result<Vec<DrawRow>, &'static str> {
        self.plan_rows(generation, rows, time_ms, anchor, 28.)
    }

    /// Slide from fully offscreen, tracking the right edge so a window
    /// authored at x=0 still travels its full width.
    pub fn plan_p3563(
        &mut self,
        generation: u32,
        count: usize,
        rect: [f64; 4],
        canvas: [f64; 2],
        time_ms: f64,
        anchor: Option<f64>,
    ) -> Result<Vec<DrawRow>, &'static str> {
        let [_, top, right, _] = rect;
        let row = Row {
            template_origin: [
                right + (canvas[0] - 1024.) / 2.,
                top + (canvas[1] - 768.) / 2.,
            ],
            sliding_window: true,
        };
        let mut draws = self.plan_rows(
            generation,
            &[row; 10][..count.min(10)],
            time_ms,
            anchor,
            38.,
        )?;
        for draw in &mut draws {
            draw.offset[0] += row.template_origin[0] - right;
            draw.offset[1] += row.template_origin[1] - top;
        }
        Ok(draws)
    }

    fn plan_rows(
        &mut self,
        generation: u32,
        rows: &[Row],
        time_ms: f64,
        anchor: Option<f64>,
        step: f64,
    ) -> Result<Vec<DrawRow>, &'static str> {
        if !time_ms.is_finite()
            || anchor.is_some_and(|time| !time.is_finite())
            || rows
                .iter()
                .any(|row| !row.template_origin.into_iter().all(f64::is_finite))
        {
            return Err("Invalid enchant intro geometry or clock");
        }
        let elapsed = anchor
            .filter(|&start| time_ms >= start)
            .map(|start| time_ms - start);
        if self.generation != Some(generation)
            || self.rows != rows
            || self.anchor != anchor
            || elapsed.is_none()
            || self
                .last_elapsed
                .zip(elapsed)
                .is_some_and(|(old, next)| next < old)
        {
            self.generation = Some(generation);
            self.rows.clear();
            self.rows.extend_from_slice(rows);
            self.anchor = anchor;
            self.last_elapsed = None;
            self.positions.clear();
            self.positions.resize(rows.len(), None);
        }

        if let Some(elapsed) = elapsed.filter(|&elapsed| self.last_elapsed != Some(elapsed)) {
            if self.last_elapsed.is_none() || self.positions.iter().any(Option::is_some) {
                for (index, (row, position)) in rows.iter().zip(&mut self.positions).enumerate() {
                    let [x, _] = row.target(index, step);
                    let previous = position.unwrap_or(0.);
                    if elapsed < COUNTDOWN_MS {
                        let next = previous + x * elapsed / 1000.;
                        *position = Some(if x - next < 5. { x } else { next });
                    } else {
                        let next = previous - x * (elapsed - COUNTDOWN_MS) / 1000.;
                        *position = (next > 1.).then_some(next);
                    }
                }
            }
            self.last_elapsed = Some(elapsed);
        }

        Ok(rows
            .iter()
            .zip(&self.positions)
            .enumerate()
            .map(|(index, (row, position))| {
                let [x, y] = row.template_origin;
                DrawRow {
                    offset: [position.unwrap_or(0.) - x, row.target(index, step)[1] - y],
                    visible: position.is_some(),
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_windows_use_canvas_and_own_clock() {
        let mut intro = EnchantIntro::default();
        let mut plan = |n, time| {
            intro
                .plan_p3563(1, n, [0., 10., 100., 30.], [1124., 808.], time, Some(500.))
                .unwrap()
        };
        assert!(plan(0, 500.).is_empty());
        assert!(!plan(12, 499.)[0].visible);
        let start = plan(12, 500.);
        assert_eq!(start.len(), 10);
        assert_eq!(start[0].offset, [-100., 20.]);
        let settled = plan(12, 1500.);
        assert_eq!(settled[0].offset, [50., 20.]);
        assert_eq!(settled[1].offset, [70., -18.]);
        assert_eq!(settled, plan(12, 3500.));
        let leaving = plan(12, 4000.);
        assert_eq!(leaving[0].offset, [-25., 20.]);
        assert_eq!(leaving, plan(12, 4000.));
        let hidden = plan(12, 4500.);
        assert_eq!(hidden.len(), 10);
        assert!(hidden.iter().all(|row| !row.visible));
        assert_eq!(plan(12, 500.), start);
    }

    #[test]
    fn enchant_rows_keep_authored_steps_and_repeated_frames_are_idempotent() {
        let mut intro = EnchantIntro::default();
        let rows = [
            Row {
                template_origin: [90., 430.],
                sliding_window: false,
            },
            Row {
                template_origin: [128., 410.],
                sliding_window: true,
            },
        ];
        let start = Some(14_000.);
        let hidden = intro.plan(1, &rows, 13_999., start).unwrap();
        assert_eq!(
            hidden,
            [
                DrawRow {
                    offset: [-90., 15.],
                    visible: false
                },
                DrawRow {
                    offset: [-128., -28.],
                    visible: false
                }
            ]
        );
        let entry = intro.plan(1, &rows, 14_000., start).unwrap();
        assert!(entry.iter().all(|row| row.visible));
        assert_eq!(entry[0].offset, hidden[0].offset);
        let moving = intro.plan(1, &rows, 14_100., start).unwrap();
        assert_eq!(moving[0].offset, [-79., 15.]);
        assert_eq!(intro.plan(1, &rows, 14_100., start).unwrap(), moving);
        let settled = intro.plan(1, &rows, 16_999., start).unwrap();
        assert_eq!(settled[0].offset, [20., 15.]);
        assert_eq!(settled[1].offset, [20., -28.]);
        assert_eq!(intro.plan(1, &rows, 17_000., start).unwrap(), settled);
        assert_eq!(
            intro.plan(1, &rows, 17_250., start).unwrap()[0].offset,
            [-7.5, 15.]
        );
        assert_eq!(intro.plan(1, &rows, 18_000., start).unwrap(), hidden);
        assert_eq!(intro.plan(1, &rows, 19_000., start).unwrap(), hidden);
        assert_eq!(intro.plan(2, &rows, 10_000., None).unwrap(), hidden);
        assert_eq!(intro.plan(2, &rows, 14_100., start).unwrap(), moving);
        assert_eq!(intro.plan(2, &rows, 14_000., start).unwrap(), entry);
    }
}

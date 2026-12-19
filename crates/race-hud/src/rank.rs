//! Ranked seat updates for retained multiplayer and replay boards.
//! Roster identities and text live with the host's retained row nodes.

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub rank: f64,
    pub out: bool,
    pub finished: bool,
}

pub fn layout_due(
    time: f64,
    previous: u32,
    finish_only: bool,
    finished: usize,
    last: usize,
) -> bool {
    let delta = (time - previous as f64).trunc() as i64 as u32;
    delta >= 500 || (finish_only && finished != last)
}

/// Input rows are in stable slot order. Only the first row at a rank moves.
pub fn arrange<E>(
    rows: &[Row],
    finish_only: bool,
    gap: f64,
    mut height: impl FnMut(usize) -> Result<f64, E>,
) -> Result<Vec<(usize, f64, f64)>, E> {
    let mut patches = Vec::with_capacity(rows.len());
    let mut y = 0.;
    for rank in 0..=rows.len() {
        if let Some(index) = rows
            .iter()
            .position(|r| !r.out && (!finish_only || r.finished) && r.rank == rank as f64)
        {
            patches.push((index, 2., y));
            // PARITY-LOCK(rank): f32 at the height and again after adding the gap.
            y += ((height(index)? as f32 as f64 + gap) as f32 as f64).trunc();
        }
    }
    Ok(patches)
}

/// Original stable lap/distance ordering. Input order is the explicit tie breaker.
pub fn rank_rows(rows: &[(u32, f64, f64)]) -> Vec<(u32, f64, u32)> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|a, b| {
        let lap = rows[*b].1 - rows[*a].1;
        if lap != 0. {
            lap.partial_cmp(&0.).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            let progress = rows[*b].2 - rows[*a].2;
            if progress != 0. {
                progress
                    .partial_cmp(&0.)
                    .unwrap_or(std::cmp::Ordering::Equal)
            } else {
                a.cmp(b)
            }
        }
    });
    order
        .iter()
        .enumerate()
        .map(|(rank, index)| (rows[*index].0, rows[*index].1, rank as u32 + 1))
        .collect()
}

#[test]
fn tied_and_out_rows_keep_their_seats() {
    let row = Row {
        rank: 1.,
        out: false,
        finished: true,
    };
    let rows = [
        row,
        row,
        Row {
            rank: 2.,
            out: true,
            ..row
        },
        Row { rank: 3., ..row },
    ];
    assert!(layout_due(400., 500, false, 0, 0));
    assert!(!layout_due(999., 500, false, 0, 0));
    assert!(layout_due(999., 500, true, 1, 0));
    assert_eq!(
        arrange(&rows, false, 2., |_| Ok::<_, ()>(14.75)).unwrap(),
        vec![(0, 2., 0.), (3, 2., 16.)]
    );
}

use crate::orchestrator::{AttributeKind, NodePatch};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Board {
    /// The local driver is first. Recorded-driver slots are stable for the race.
    rows: Vec<Binding>,
    gap: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Binding {
    id: String,
    row: u32,
    height: f64,
    rank: Option<u32>,
    name: Option<u32>,
    name_text: Option<String>,
    marker: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Observation {
    time_ms: f64,
    participants: Vec<Participant>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Participant {
    id: String,
    distance: f64,
    finished: bool,
}

#[derive(Default)]
pub(crate) struct BoardLayout {
    last_tick: Option<u32>,
    y: Vec<f64>,
    painted: Vec<PaintedRow>,
}

#[derive(Clone, Copy)]
struct PaintedRow {
    rank: u32,
    finished: bool,
    y: f64,
}

pub(crate) struct BoardFrame {
    pub(crate) local_rank: u32,
    pub(crate) local_y: f64,
    pub(crate) patches: Vec<NodePatch>,
    pub(crate) motions: Vec<(u32, [f64; 2])>,
}

impl Board {
    pub(crate) fn is_local_row(&self, node: u32) -> bool {
        self.rows.first().is_some_and(|row| row.row == node)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        use std::collections::BTreeSet;
        let mut ids = BTreeSet::new();
        let mut nodes = BTreeSet::new();
        if !(2..=9).contains(&self.rows.len())
            || !self.gap.is_finite()
            || self.gap < 0.
            || !((self.gap * self.rows.len() as f64
                + self.rows.iter().map(|row| row.height).sum::<f64>()) as f32)
                .is_finite()
            || self.rows.iter().any(|row| {
                row.id.is_empty()
                    || !ids.insert(&row.id)
                    || !row.height.is_finite()
                    || row.height <= 0.
                    || (row.name_text.is_some() && row.name.is_none())
            })
            || self.nodes().any(|node| !nodes.insert(node))
        {
            return Err("Invalid ordinary ghost rank bindings".into());
        }
        Ok(())
    }

    pub(crate) fn nodes(&self) -> impl Iterator<Item = u32> + '_ {
        self.rows
            .iter()
            .flat_map(|row| [Some(row.row), row.rank, row.name, row.marker])
            .flatten()
    }

    pub(crate) fn plan(
        &self,
        layout: &mut BoardLayout,
        observation: &Observation,
        sample_time_ms: f64,
        layout_time_ms: f64,
        refresh: bool,
    ) -> Result<BoardFrame, String> {
        if observation.time_ms != sample_time_ms
            || observation.participants.len() != self.rows.len()
            || self
                .rows
                .iter()
                .zip(&observation.participants)
                .any(|(binding, sample)| binding.id != sample.id || !sample.distance.is_finite())
        {
            return Err("Ghost rank sample must match the frame time and bound roster".into());
        }
        let entries: Vec<_> = observation
            .participants
            .iter()
            .enumerate()
            .map(|(slot, sample)| (slot as u32, 0., sample.distance))
            .collect();
        let mut rows = vec![
            Row {
                rank: 0.,
                out: false,
                finished: false
            };
            entries.len()
        ];
        for (slot, _, rank) in rank_rows(&entries) {
            let index = slot as usize;
            rows[index].rank = f64::from(rank);
            rows[index].finished = observation.participants[index].finished;
        }
        if layout
            .last_tick
            .is_none_or(|previous| layout_due(layout_time_ms, previous, false, 0, 0))
        {
            layout.y.resize(rows.len(), 0.);
            for (slot, _, y) in arrange(&rows, false, self.gap, |slot| {
                Ok::<_, String>(self.rows[slot].height)
            })? {
                layout.y[slot] = y;
            }
            layout.last_tick = Some(layout_time_ms as u32);
        }
        let mut frame = BoardFrame {
            local_rank: rows[0].rank as u32,
            local_y: layout.y[0],
            patches: Vec::new(),
            motions: Vec::new(),
        };
        let mut painted = Vec::with_capacity(rows.len());
        for (index, (row, binding)) in rows.iter().zip(&self.rows).enumerate() {
            let next = PaintedRow {
                rank: row.rank as u32,
                finished: row.finished,
                y: layout.y[index],
            };
            let previous = layout.painted.get(index).filter(|_| !refresh);
            if previous.is_none() {
                for node in [Some(binding.row), binding.marker].into_iter().flatten() {
                    frame.patches.push(NodePatch {
                        node,
                        kind: AttributeKind::Visible,
                        value: "true".into(),
                    });
                }
                if let Some((node, name)) = binding.name.zip(binding.name_text.as_ref()) {
                    frame.patches.push(NodePatch {
                        node,
                        kind: AttributeKind::Text,
                        value: name.clone(),
                    });
                }
            }
            if previous.is_none_or(|row| row.y != next.y) {
                frame.motions.push((binding.row, [0., next.y]));
            }
            if let Some(node) = binding
                .rank
                .filter(|_| previous.is_none_or(|row| row.rank != next.rank))
            {
                frame.patches.push(NodePatch {
                    node,
                    kind: AttributeKind::Text,
                    value: next.rank.to_string(),
                });
            }
            if let Some(node) = binding
                .name
                .filter(|_| previous.is_none_or(|row| row.finished != next.finished))
            {
                frame.patches.push(NodePatch {
                    node,
                    kind: AttributeKind::TextColor2,
                    value: if next.finished { "blue" } else { "black" }.into(),
                });
            }
            painted.push(next);
        }
        layout.painted = painted;
        Ok(frame)
    }
}

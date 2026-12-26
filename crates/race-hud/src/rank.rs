//! Ranked seat updates for retained multiplayer and replay boards.
//! Roster identities and text live with the host's retained row nodes.

/// Team 1 is red and team 2 is blue, as for the room's team water effects.
pub fn team_color(team: u8) -> Option<[u8; 3]> {
    const COLORS: [[u8; 3]; 8] = [
        [255, 86, 91],
        [84, 160, 255],
        [64, 209, 152],
        [250, 195, 62],
        [195, 130, 255],
        [255, 158, 79],
        [55, 219, 222],
        [236, 132, 184],
    ];
    COLORS.get(usize::from(team.checked_sub(1)?)).copied()
}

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
    rank_rows_with_tie_priority(rows, false)
}

/// Finished drivers lead unfinished drivers. Earlier finishes win; a
/// recording wins an exact tie against the local driver in slot zero.
pub fn ghost_race_rows(progress: &[(f64, Option<f64>)]) -> Vec<(u32, f64, u32)> {
    let entries: Vec<_> = progress
        .iter()
        .enumerate()
        .map(|(slot, &(distance, finish))| {
            (
                slot as u32,
                f64::from(finish.is_some()),
                finish.map_or(distance, |time| -time),
            )
        })
        .collect();
    rank_rows_with_tie_priority(&entries, true)
}

fn rank_rows_with_tie_priority(
    rows: &[(u32, f64, f64)],
    opponents_win_ties: bool,
) -> Vec<(u32, f64, u32)> {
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
                match (
                    opponents_win_ties && rows[*a].0 == 0,
                    opponents_win_ties && rows[*b].0 == 0,
                ) {
                    (true, false) => std::cmp::Ordering::Greater,
                    (false, true) => std::cmp::Ordering::Less,
                    _ => a.cmp(b),
                }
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
fn ghost_finishes_and_distance_ties_set_local_rank() {
    let rank = |progress: &[_]| {
        ghost_race_rows(progress)
            .into_iter()
            .find(|(slot, _, _)| *slot == 0)
            .unwrap()
            .2
    };
    assert_eq!(rank(&[(20., None), (20., None)]), 2);
    assert_eq!(rank(&[(40., None), (20., None)]), 1);
    assert_eq!(rank(&[(40., None), (20., Some(1000.))]), 2);
    assert_eq!(
        rank(&[(40., Some(900.)), (20., Some(1000.)), (50., None)]),
        1
    );
    assert_eq!(
        rank(&[(40., Some(1000.)), (20., Some(1000.)), (50., None)]),
        2
    );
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
pub struct Board {
    /// The local driver is first. Recorded-driver slots are stable for the race.
    pub rows: Vec<Binding>,
    pub gap: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub id: String,
    pub row: u32,
    pub height: f64,
    pub rank: Option<u32>,
    pub name: Option<u32>,
    pub name_text: Option<String>,
    pub marker: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub time_ms: f64,
    #[serde(default)]
    pub opponents_win_ties: bool,
    #[serde(default)]
    pub finish_only: bool,
    pub participants: Vec<Participant>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Participant {
    pub id: String,
    pub distance: f64,
    pub finished: bool,
    #[serde(default)]
    pub out: bool,
}

#[derive(Default)]
pub struct BoardLayout {
    live_order: bool,
    last_tick: Option<u32>,
    finish_only: bool,
    y: Vec<f64>,
    painted: Vec<PaintedRow>,
}

impl BoardLayout {
    /// Live standings publish the current order with the displayed digits.
    /// Ghost playback keeps its independently sampled seat positions.
    pub fn live() -> Self {
        Self {
            live_order: true,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy)]
struct PaintedRow {
    rank: u32,
    finished: bool,
    visible: bool,
    y: f64,
}

pub struct BoardFrame {
    pub local_rank: u32,
    pub local_y: f64,
    pub patches: Vec<NodePatch>,
    pub motions: Vec<(u32, [f64; 2])>,
}

impl Board {
    pub fn is_local_row(&self, node: u32) -> bool {
        self.rows.first().is_some_and(|row| row.row == node)
    }

    pub fn validate(&self) -> Result<(), String> {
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

    pub fn plan(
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
            .filter(|(_, sample)| !sample.out)
            .map(|(slot, sample)| (slot as u32, 0., sample.distance))
            .collect();
        let mut rows = vec![
            Row {
                rank: 0.,
                out: false,
                finished: false
            };
            observation.participants.len()
        ];
        for (slot, _, rank) in rank_rows_with_tie_priority(&entries, observation.opponents_win_ties) {
            let index = slot as usize;
            rows[index].rank = f64::from(rank);
            rows[index].finished = observation.participants[index].finished;
        }
        let active = entries.len() as u32;
        let mut retired_rank = active;
        for (index, participant) in observation.participants.iter().enumerate() {
            if participant.out {
                retired_rank += 1;
                rows[index] = Row {
                    rank: f64::from(retired_rank),
                    out: true,
                    finished: participant.finished,
                };
            }
        }
        let finish_only = observation.finish_only
            || observation.participants.first().is_some_and(|row| row.finished);
        let finished = observation.participants.iter().filter(|row| row.finished).count();
        if layout.last_tick.is_none_or(|previous| {
            // A live list changes order even when its rows use icons instead of digits.
            layout.finish_only != finish_only
                || layout.live_order
                    && rows
                        .iter()
                        .zip(&layout.painted)
                        .any(|(row, old)| old.rank != row.rank as u32)
                || layout_due(
                    layout_time_ms,
                    previous,
                    finish_only,
                    finished,
                    layout.painted.iter().filter(|row| row.finished).count(),
                )
        }) {
            layout.y.resize(rows.len(), 0.);
            for (slot, _, y) in arrange(&rows, finish_only, self.gap, |slot| {
                Ok::<_, String>(self.rows[slot].height)
            })? {
                layout.y[slot] = y;
            }
            layout.last_tick = Some(layout_time_ms as u32);
            layout.finish_only = finish_only;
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
                visible: !row.out && (!finish_only || row.finished),
                y: layout.y[index],
            };
            let previous = layout.painted.get(index).filter(|_| !refresh);
            if previous.is_none() {
                for node in [Some(binding.row), binding.marker].into_iter().flatten() {
                    frame.patches.push(NodePatch {
                        node,
                        kind: AttributeKind::Visible,
                        value: next.visible.to_string(),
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
            if previous.is_some_and(|old| old.visible != next.visible) {
                for node in [Some(binding.row), binding.marker].into_iter().flatten() {
                    frame.patches.push(NodePatch {
                        node,
                        kind: AttributeKind::Visible,
                        value: next.visible.to_string(),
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
            if index != 0 {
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
            }
            painted.push(next);
        }
        layout.painted = painted;
        Ok(frame)
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;

    #[test]
    fn live_rows_swap_immediately_with_or_without_digits() {
        let mut board: Board = serde_json::from_value(serde_json::json!({
            "rows": [
                {"id":"local", "row":1, "height":67., "rank":11},
                {"id":"opponent", "row":2, "height":18., "rank":12}
            ],
            "gap":10.
        }))
        .unwrap();
        let sample = |time, distance| Observation {
            time_ms: time,
            opponents_win_ties: false,
            finish_only: false,
            participants: [("local", distance), ("opponent", 10.)]
                .into_iter()
                .map(|(id, distance)| Participant {
                    id: id.to_owned(),
                    distance,
                    finished: false,
                    out: false,
                })
                .collect(),
        };
        for numbered in [true, false] {
            if !numbered {
                for row in &mut board.rows {
                    row.rank = None;
                }
            }
            let mut layout = BoardLayout::live();
            let mut plan = |now, distance| {
                board
                    .plan(&mut layout, &sample(now, distance), now, now, false)
                    .unwrap()
            };
            let start = plan(500., 11.);
            assert_eq!(start.local_y, 0.);
            let changed = plan(516., 9.);
            assert_eq!(changed.local_rank, 2);
            assert_eq!(changed.local_y, 28.);
            assert_eq!(changed.motions, vec![(1, [0., 28.]), (2, [0., 0.])]);
            if numbered {
                assert!(changed
                    .patches
                    .iter()
                    .any(|p| p.node == 11 && p.value == "2"));
                assert!(changed
                    .patches
                    .iter()
                    .any(|p| p.node == 12 && p.value == "1"));
            }
            assert!(plan(516., 9.).motions.is_empty());
            assert_eq!(plan(1000., 9.).local_y, 28.);
        }
    }

    #[test]
    fn board_preserves_out_rows_and_can_put_opponents_ahead_on_ties() {
        let board: Board = serde_json::from_value(serde_json::json!({
            "rows": [
                {"id":"local", "row":1, "height":20.0, "rank":11},
                {"id":"opponent", "row":2, "height":20.0, "rank":12},
                {"id":"retired", "row":3, "height":20.0, "rank":13}
            ],
            "gap": 2.0
        })).unwrap();
        let observation: Observation = serde_json::from_value(serde_json::json!({
            "timeMs": 1000.0,
            "opponentsWinTies": true,
            "participants": [
                {"id":"local", "distance":50.0, "finished":false},
                {"id":"opponent", "distance":50.0, "finished":false},
                {"id":"retired", "distance":10.0, "finished":false, "out":true}
            ]
        })).unwrap();
        let frame = board.plan(
            &mut BoardLayout::default(),
            &observation,
            1000.0,
            1000.0,
            false,
        ).unwrap();
        assert_eq!(frame.local_rank, 2);
        assert_eq!(
            frame.patches.iter()
                .filter(|patch| patch.kind == AttributeKind::Visible && patch.value == "false")
                .map(|patch| patch.node).collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(
            frame.patches.iter()
                .filter(|patch| patch.kind == AttributeKind::Visible && patch.value == "true")
                .map(|patch| patch.node).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn finished_local_row_uses_finish_only_without_blue_name_tint() {
        let board: Board = serde_json::from_value(serde_json::json!({
            "rows": [
                {"id":"local", "row":1, "height":20.0, "rank":11, "name":21, "nameText":"Driver"},
                {"id":"opponent", "row":2, "height":20.0, "rank":12, "name":22, "nameText":"Ghost"}
            ],
            "gap": 2.0
        })).unwrap();
        let observation: Observation = serde_json::from_value(serde_json::json!({
            "timeMs": 1000.0,
            "participants": [
                {"id":"local", "distance":50.0, "finished":true},
                {"id":"opponent", "distance":60.0, "finished":false}
            ]
        })).unwrap();
        let frame = board.plan(
            &mut BoardLayout::default(),
            &observation,
            1000.0,
            1000.0,
            false,
        ).unwrap();
        assert_eq!(frame.local_rank, 2);
        assert_eq!(
            frame.patches.iter()
                .filter(|patch| patch.kind == AttributeKind::Visible)
                .map(|patch| (patch.node, patch.value.as_str())).collect::<Vec<_>>(),
            vec![(1, "true"), (2, "false")]
        );
        assert!(!frame.patches.iter().any(|patch| {
            patch.node == 21 && patch.kind == AttributeKind::TextColor2
        }));
    }
}

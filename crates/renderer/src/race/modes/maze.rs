use super::{err, number_or_zero};
use crate::RuntimeError;
use serde::Serialize;
use serde_json::{json, Value};
use std::{cmp::Ordering, collections::BTreeSet};

struct Member<'a> {
    id: &'a str,
    source: usize,
    slot: f64,
}

struct Finish<'a> {
    id: &'a str,
    elapsed: f64,
}

struct MazeFrame<'a> {
    local: &'a str,
    roster: Vec<Member<'a>>,
    loaded: BTreeSet<&'a str>,
    active: BTreeSet<&'a str>,
    finishes: Vec<Finish<'a>>,
    start: Option<f64>,
    offset: Option<f64>,
    end: Option<f64>,
    limit: f64,
    time: f64,
}

impl<'a> MazeFrame<'a> {
    fn from_wire(command: &'a Value) -> Self {
        let race = &command["race"];
        let strings = |value: &'a Value| {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect()
        };
        Self {
            local: command["localId"].as_str().unwrap_or_default(),
            roster: race["roster"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(source, member)| Member {
                    id: member["playerId"].as_str().unwrap_or_default(),
                    source,
                    slot: number_or_zero(&member["slot"]),
                })
                .collect(),
            loaded: strings(&race["loadedIds"]),
            active: strings(&command["active"]),
            finishes: race["finishes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|finish| Finish {
                    id: finish["playerId"].as_str().unwrap_or_default(),
                    elapsed: number_or_zero(&finish["elapsedMs"]),
                })
                .collect(),
            start: race["startAt"].as_f64(),
            offset: command["offset"].as_f64(),
            end: if command["kind"].as_str() == Some("roadblock") {
                race["roadblockOutcome"]["endAt"].as_f64()
            } else {
                race["finishDeadline"].as_f64()
            },
            limit: number_or_zero(&command["limitMs"]),
            time: number_or_zero(&command["time"]),
        }
    }

    fn participating(&self, id: &str) -> bool {
        self.loaded.contains(id)
            && self.active.contains(id)
            && !self.finishes.iter().any(|finish| finish.id == id)
    }

    fn candidates(&self) -> Vec<&Member<'a>> {
        self.roster
            .iter()
            .filter(|member| member.id != self.local && self.participating(member.id))
            .collect()
    }

    fn remaining(&self) -> f64 {
        let Some((start, offset)) = self.start.zip(self.offset) else {
            return self.limit;
        };
        let value =
            self.limit - (self.end.map_or(self.time, |end| end - offset) - (start - offset));
        if value <= 0. {
            0.
        } else if value > self.limit {
            self.limit
        } else {
            value
        }
    }

    fn minimap(&self) -> bool {
        self.start.zip(self.offset).is_some_and(|(start, offset)| {
            self.time >= start - offset
                && (self.remaining() <= 300000.
                    || self
                        .roster
                        .iter()
                        .filter(|member| self.participating(member.id))
                        .count()
                        == 1)
        })
    }

    fn ranked(&self) -> Vec<&Finish<'a>> {
        let mut sorted = self.finishes.iter().collect::<Vec<_>>();
        let position = |id| self.roster.iter().position(|member| member.id == id);
        sorted.sort_by(|a, b| {
            a.elapsed
                .partial_cmp(&b.elapsed)
                .unwrap_or(Ordering::Equal)
                .then_with(|| position(a.id).cmp(&position(b.id)))
        });
        sorted
    }

    fn slot(&self, id: &str) -> usize {
        if id == self.local {
            0
        } else {
            self.roster
                .iter()
                .filter(|member| member.id != self.local)
                .position(|member| member.id == id)
                .unwrap()
                + 1
        }
    }
}

#[derive(Default, Serialize)]
pub(super) struct Maze {
    selected: Option<String>,
}

impl Maze {
    pub(super) fn command(&mut self, command: &Value) -> Result<Value, RuntimeError> {
        let frame = MazeFrame::from_wire(command);
        match command["op"].as_str().unwrap_or_default() {
            "remaining" => Ok(json!(frame.remaining())),
            "minimap" => Ok(json!(frame.minimap())),
            "rank-state" => {
                let finished = frame.ranked();
                let rank = |id| {
                    finished
                        .iter()
                        .rposition(|finish| finish.id == id)
                        .map_or(0, |index| index + 1)
                };
                let colors = command["colors"].as_array();
                let rows = frame.roster.iter().map(|member| {
                    let name = &command["race"]["roster"][member.source]["name"];
                    let color = colors.and_then(|rows| rows.iter().find(|row| row[0] == member.id)).map(|row| &row[1]);
                    let position = rank(member.id);
                    json!({"participantId":member.id,"slot":frame.slot(member.id),"local":member.id==frame.local,
                        "name":name,"displayName":name,"color":color,"rank":position,"finished":position!=0})
                }).collect::<Vec<_>>();
                Ok(json!({"rank":rank(frame.local),"riderCount":frame.roster.len(),"rows":rows}))
            }
            "candidates" => Ok(json!(frame
                .candidates()
                .iter()
                .map(|member| &command["race"]["roster"][member.source])
                .collect::<Vec<_>>())),
            "update" => {
                self.keep_selected(&frame.candidates());
                Ok(json!(self.selected))
            }
            "command" => Ok(json!(self.select(
                &frame.candidates(),
                command["key"].as_str().unwrap_or_default()
            ))),
            _ => Err(err("Unknown maze spectator command")),
        }
    }

    fn keep_selected(&mut self, candidates: &[&Member<'_>]) {
        if !candidates
            .iter()
            .any(|member| Some(member.id) == self.selected.as_deref())
        {
            self.selected = candidates.first().map(|member| member.id.to_owned());
        }
    }

    fn select(&mut self, candidates: &[&Member<'_>], key: &str) -> bool {
        self.keep_selected(candidates);
        if candidates.is_empty() {
            return false;
        }
        let index = candidates
            .iter()
            .position(|member| Some(member.id) == self.selected.as_deref())
            .unwrap_or(0);
        let selected = match key.as_bytes() {
            [digit @ b'1'..=b'8'] => candidates
                .iter()
                .copied()
                .find(|member| member.slot == f64::from(*digit - b'1')),
            b"-" => Some(candidates[(index + candidates.len() - 1) % candidates.len()]),
            b"+" | b"=" => Some(candidates[(index + 1) % candidates.len()]),
            _ => None,
        };
        if let Some(member) = selected {
            self.selected = Some(member.id.to_owned());
            true
        } else {
            false
        }
    }
}

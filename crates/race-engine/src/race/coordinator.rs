//! Original coordinator ownership/order; host retains registered consumer callbacks.
use std::collections::BTreeMap;
#[derive(Clone)]
struct Object {
    category: f64,
    remove: bool,
}
#[derive(Clone, Default)]
pub struct Coordinator {
    owned: BTreeMap<u32, Object>,
    pending: Vec<u32>,
    active: Vec<u32>,
    cursor: usize,
}
impl Coordinator {
    fn descriptors(args: &[f64]) -> Result<Vec<(u32, Object)>, &'static str> {
        if args.len() % 4 != 0 || args.len() > 256 * 4 {
            return Err("Coordinator metadata budget");
        }
        let mut rows = vec![];
        for row in args.chunks_exact(4) {
            if row.iter().any(|v| !v.is_finite())
                || row[0] < 1.
                || row[0] > u32::MAX as f64
                || row[0].fract() != 0.
                || ![0., 1.].contains(&row[2])
                || ![0., 1.].contains(&row[3])
                || rows.iter().any(|(id, _)| *id == row[0] as u32)
            {
                return Err("Invalid coordinator metadata");
            }
            rows.push((
                row[0] as u32,
                Object {
                    category: row[1],
                    remove: row[3] != 0.,
                },
            ));
        }
        Ok(rows)
    }
    pub fn command(&mut self, op: u32, args: &[f64]) -> Result<Vec<f64>, &'static str> {
        if op == 0 {
            let rows = Self::descriptors(args)?;
            if rows.len() != 1 {
                return Err("Coordinator queue requires one object");
            }
            let (id, object) = rows.into_iter().next().unwrap();
            if self.owned.contains_key(&id) || self.owned.len() >= 256 {
                return Err("Coordinator object already owned or budget exceeded");
            }
            self.owned.insert(id, object);
            self.pending.push(id);
            return Ok(vec![]);
        }
        if op == 6 {
            if args.len() != 1
                || !args[0].is_finite()
                || args[0].fract() != 0.
                || args[0] < 1.
                || args[0] > u32::MAX as f64
            {
                return Err("Coordinator release ID");
            }
            return Ok(vec![
                self.owned.remove(&(args[0] as u32)).is_some() as u8 as f64
            ]);
        }
        if op > 8 {
            return Err("Unknown coordinator operation");
        }
        if [1, 2, 3].contains(&op) {
            let rows = Self::descriptors(args)?;
            if rows.iter().any(|(id, _)| !self.owned.contains_key(id)) {
                return Err("Unknown coordinator metadata ID");
            }
            for (id, row) in rows {
                self.owned.insert(id, row);
            }
        } else if !args.is_empty() {
            return Err("Coordinator command arguments");
        }
        let ids = match op {
            1 => {
                self.active.append(&mut self.pending);
                self.cursor = 0;
                self.active.clone()
            }
            2 => {
                let mut ids = vec![];
                for category in 0..4 {
                    ids.extend(
                        self.active
                            .iter()
                            .filter(|id| self.owned[id].category == category as f64)
                            .copied(),
                    );
                }
                ids
            }
            3 => {
                let mut ids = vec![];
                while self.cursor < self.active.len() {
                    let id = self.active[self.cursor];
                    if self.owned[&id].remove {
                        self.active.remove(self.cursor);
                        self.owned.remove(&id);
                        ids.push(id);
                        break;
                    }
                    self.cursor += 1;
                }
                ids
            }
            4 => self.active.clone(),
            5 => {
                let ids = self
                    .pending
                    .drain(..)
                    .chain(self.active.drain(..))
                    .collect();
                self.cursor = 0;
                ids
            }
            7 => {
                self.cursor = 0;
                vec![]
            }
            8 => {
                let mut out = vec![
                    self.pending.len() as f64,
                    self.active.len() as f64,
                    self.owned.len() as f64,
                ];
                out.extend(
                    self.pending
                        .iter()
                        .chain(&self.active)
                        .chain(self.owned.keys())
                        .map(|id| *id as f64),
                );
                return Ok(out);
            }
            _ => unreachable!(),
        };
        Ok(ids.into_iter().map(|id| id as f64).collect())
    }
}
// Optimization note (m5-coordinator-consumers): keep callback eligibility, immediate
// mutations and destruction seams in their existing consumers. Rust owns the
// queues, active order, category order and lifetime. Typed native handlers can
// fuse these calls (gains NOT_MEASURED); prove queue-during-callback, removal,
// mutation/failure and actual driving A/B before removing continuation seams.

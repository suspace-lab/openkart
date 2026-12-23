//! A primary hit follows the leader. Each nearby kart owns one refreshable
//! child even when several fields overlap or their owners change.
use super::*;
use crate::story_item_authority::area_ufo_outside;

impl ItemState {
    pub(super) fn area_ufo_contacts(
        &mut self,
        def: &Definition,
        field: &[Racer],
        actions: &mut Vec<Action>,
    ) {
        // Resolve after the cast queue so a refresh finds the old child in
        // either launch order. Keep the indices already emitted by impacts.
        let mut sources = [None; 8];
        let mut children = [None; 8];
        let mut cleared = [false; 8];
        for (index, c) in self.casts.iter().enumerate() {
            if c.name == "emp" && c.hit && c.impact == self.now {
                cleared[c.target] = true;
            }
            if c.name != "areaUfo" || !c.hit || c.end <= self.now {
                continue;
            }
            let radius = match c.phase {
                "area" => {
                    children[c.target] = Some(index);
                    continue;
                }
                "hit" => def.radius,
                "bonus" => def.blast,
                _ => continue,
            };
            let center = &field[c.target];
            if !center.active {
                continue;
            }
            for (slot, car) in field.iter().enumerate() {
                if slot != c.target
                    && car.active
                    && sources[slot].is_none()
                    && !area_ufo_outside(center.pos, car.pos, radius)
                {
                    sources[slot] = Some(index);
                }
            }
        }
        let life = def.life("area");
        for (slot, source) in sources.into_iter().enumerate() {
            if cleared[slot] {
                // The EMP may precede its recipient's child in the queue.
                if let Some(index) = children[slot] {
                    self.casts[index].end = self.now;
                }
                continue;
            }
            let Some(source) = source else { continue };
            let index = if let Some(index) = children[slot] {
                let child = &mut self.casts[index];
                if child.end == self.now + life {
                    continue;
                }
                child.end = self.now + life;
                index
            } else {
                let mut child = self.casts[source].clone();
                child.target = slot;
                self.phase(&mut child, "area", life);
                self.emit(
                    &field[child.owner],
                    &field[slot],
                    Item::AreaUfo,
                    Outcome::Hit,
                    Some(child.id),
                );
                self.casts.push(child);
                self.casts.len() - 1
            };
            actions.push(Action::Impact(index));
        }
    }
}

//! A primary hit follows the leader. Each nearby kart owns one refreshable
//! child even when several fields overlap or their owners change.
use super::*;

/// Both item clocks include the radius itself. Preserve the original f32
/// rounding after each operation, including the ordered sum and square root.
pub(crate) fn area_ufo_outside(center: [f64; 3], point: [f64; 3], radius: f64) -> bool {
    let delta = std::array::from_fn::<_, 3, _>(|i| (point[i] - center[i]) as f32 as f64);
    let distance = (((delta[0] * delta[0]) as f32 as f64 + (delta[1] * delta[1]) as f32 as f64)
        as f32 as f64
        + (delta[2] * delta[2]) as f32 as f64) as f32 as f64;
    (distance.sqrt() as f32) as f64 > radius
}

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
        for (index, c) in self.casts.iter().enumerate() {
            if c.item != Item::AreaUfo || !c.hit || c.end <= self.now {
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

#[test]
fn area_ufo_radius_preserves_axis_order_and_rounding() {
    // Same exact length. Adding the small squares first rounds the final
    // distance back to 1.0, while adding them separately puts it just outside.
    let d = 0.00025;
    assert!(!area_ufo_outside([0.; 3], [d, d, 1.], 1.));
    assert!(area_ufo_outside([0.; 3], [1., d, d], 1.));
}

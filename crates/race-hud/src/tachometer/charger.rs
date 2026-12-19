use super::*;
#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChargeInput {
    pub count: u32,
    pub capacity: u32,
    pub active: bool,
    pub duration_ms: u32,
}
#[derive(Clone, Default, Debug)]
pub(super) struct Charger {
    count: Option<u32>,
    previous: u32,
    capacity: u32,
    step: u32,
    interpolating: bool,
    started: Option<u32>,
    ratio: f32,
    visible: Flags,
}
impl Charger {
    pub(super) fn update(&mut self, i: &Input, names: &Flags, c: &mut Commands) -> (f64, bool) {
        let s = &i.charger;
        if s.capacity > 0 {
            self.capacity = s.capacity
        }
        let armed = self.capacity > 0 && s.count == self.capacity - 1;
        let initial = self.count.is_none();
        let fraction = |capacity: u32| {
            if capacity == 0 {
                0.
            } else {
                s.count as f32 / capacity as f32
            }
        };
        if self.count != Some(s.count) {
            if initial {
                self.ratio = fraction(self.capacity);
                if s.count != 0 && names.contains_key("charger") {
                    self.visible.insert("charger".into(), true);
                    if armed {
                        self.visible.insert("charger2".into(), true);
                    }
                }
            } else if self.started.is_none() && self.count.is_some_and(|old| s.count > old) {
                self.interpolating = true;
                self.previous = self.count.unwrap_or_default();
                self.visible.insert("charger2".into(), armed);
                if armed {
                    self.visible.insert("charger".into(), false);
                }
                let key = if armed { "charger2" } else { "charger" };
                if names.contains_key(key) {
                    c.play(key, 0)
                }
            }
            if self.started.is_none() && s.active {
                self.interpolating = false;
                self.started = Some(i.frame_tick_ms);
                if names.contains_key("charger_bg") {
                    self.visible.insert("charger_bg".into(), true);
                    c.play.push(Play {
                        name: "charger_bg".into(),
                        duration_ms: s.duration_ms,
                        source_tick_ms: i.wall_clock_ms.wrapping_sub(i.frame_tick_ms),
                    })
                }
            }
            self.count = Some(s.count);
            if s.count == 0 {
                self.visible.insert("charger".into(), false);
                self.visible.insert("charger2".into(), false);
            } else if !initial && !armed {
                self.visible.insert("charger".into(), true);
            }
        }
        if !initial {
            if let Some(start) = self.started {
                let t = i.frame_tick_ms.wrapping_sub(start);
                if t > s.duration_ms && !s.active {
                    self.started = None;
                    self.ratio = fraction(s.capacity)
                } else if s.duration_ms != 0 {
                    self.ratio = 1. - t as f32 / s.duration_ms as f32
                }
            } else if self.interpolating {
                self.step += 1;
                if self.step == 10 {
                    self.step = 0;
                    self.interpolating = false;
                    self.ratio = fraction(self.capacity)
                } else if self.capacity > 0 {
                    self.ratio =
                        (self.previous as f32 + self.step as f32 / 10.) / self.capacity as f32
                } else {
                    self.ratio = 0.
                }
            }
        }
        for (k, &v) in &self.visible {
            if names.contains_key(k) {
                c.set(k, v)
            }
        }
        if names.contains_key("incCharger_none") {
            c.set("incCharger_none", s.count == 0)
        }
        (
            self.ratio as f64,
            s.capacity > 0 && s.count == s.capacity - 1 && self.started.is_none(),
        )
    }
}

//! World-space item highlights. Rebuild from the accepted snapshot, including
//! all remote racers. Neither the camera nor the local display clock owns a cast.
use openkart_race_engine::{BevyRenderer, RuntimeError};
use openkart_rules::item_presentation::projectile::{devil_color, infected_post_color};
use openkart_rules::race_items::{Item, ItemView};

fn pulse(item: Item, phase: &str, now: u32, at: u32) -> Option<u32> {
    let rgb = match (item, phase) {
        (_, "countdown" | "sub") if item.lockdown() => 0xffffff,
        (Item::InfectedBomb | Item::TimeInfectedBomb, "post") => {
            return Some(infected_post_color(now.into(), at.into(), false))
        }
        (
            Item::TigerRocket
            | Item::DeliveryRocket
            | Item::PantherRocket
            | Item::LionMaskRocket
            | Item::DinoClawRocket,
            "hit" | "small",
        ) => 0xfffa20,
        (item, "hit") => return devil(item.name(), now, at),
        _ => return None,
    };
    Some((devil_color(now.into(), at.into()) & 0xff00_0000) | rgb)
}

fn devil(name: &str, now: u32, at: u32) -> Option<u32> {
    let rgb = match name {
        "devil" => 0xaa00aa,
        "newDevil" => 0x00a2ff,
        // Palette only. The independent Drmad item is outside the draw pool.
        "drmad" => 0xf8017a,
        _ => return None,
    };
    Some((devil_color(now.into(), at.into()) & 0xff00_0000) | rgb)
}

fn bomb_cycle(mut t: u32) -> (u32, u32) {
    let mut period = 500;
    while t > period {
        if period == 100 {
            // Keep the right endpoint on exact multiples, even on late join.
            t = (t - 1) % period + 1;
            break;
        }
        t -= period;
        period = (period - 80).max(100);
    }
    (period, t)
}

fn bomb(elapsed: u32) -> u32 {
    if elapsed == 0 {
        return 0xffaa_aa00;
    }
    let (period, t) = bomb_cycle(elapsed);
    let q = 256 * t.min(period - t) / (period / 2) & 255;
    (128 + q / 2) << 24 | (74 * q / 256) << 16 | (110 + 100 * q / 256) << 8 | 255
}

// The live rows are the references. Removing a cast reveals any surviving
// one without needing to replay Enter/Leave events after a rewind or reconnect.
fn color(view: &ItemView, slot: usize) -> Option<u32> {
    view.active
        .iter()
        .filter_map(|row| {
            if !(row.at..row.until).contains(&view.now) {
                return None;
            }
            let center = match (row.item, row.phase.as_str()) {
                (Item::TimeBomb, "use") if row.owner == slot => bomb(view.now.wrapping_sub(row.at)),
                (item, phase) if row.target == slot => pulse(item, phase, view.now, row.at)?,
                _ => return None,
            };
            Some(((row.at, row.cast), center))
        })
        .max_by_key(|(key, _)| *key)
        .map(|(_, center)| center)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Surface {
    Infection,
    WaterShield,
}

impl Surface {
    fn apply(
        self,
        renderer: &mut BevyRenderer,
        view: u32,
        scene: u32,
        color: Option<u32>,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Infection => renderer.map_item_outline(view, scene, "Box02_Geom", color),
            // The first child carries the emblem. Only the second is the shield shell.
            Self::WaterShield => {
                renderer.map_item_node_outline(view, scene, "Box01", Some(1), color)
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Outlines {
    pending: Vec<(u32, u32)>,
    applied: Vec<u32>,
    keys: Vec<((u32, Surface), u32)>,
    applied_keys: Vec<(u32, Surface)>,
}

impl Outlines {
    pub(super) fn begin_placements(&mut self) {
        self.keys.clear();
    }
    pub(super) fn placement(&mut self, scene: u32, key: &str, now: u32, start: Option<u32>) {
        let Some(at) = start else { return };
        let (surface, center) = match key {
            "infectedBomb-post" | "timeInfectedBomb-post" => (
                Surface::Infection,
                infected_post_color(now.into(), at.into(), false),
            ),
            "waterBomb-escape" | "waterFly-escape" | "waterMine-escape" => (
                Surface::WaterShield,
                devil_color(now.into(), at.into()) & 0xff00_0000 | 0x0246e1,
            ),
            _ => return,
        };
        self.keys.push(((scene, surface), center));
    }
    pub(super) fn stage(
        &mut self,
        view: &ItemView,
        actors: impl Iterator<Item = (usize, u32)>,
        projected: Option<&[crate::RolloutFrame]>,
    ) {
        self.pending.clear();
        // Projection and mounted actors are focus-first. A finished camera
        // driver must not turn off an opponent who is still racing.
        for (index, (slot, actor)) in actors.enumerate() {
            if projected
                .and_then(|frames| frames.get(index))
                .is_some_and(|f| f.finish_ms.is_some())
            {
                continue;
            }
            if let Some(center) = color(view, slot) {
                self.pending.push((actor, center));
            }
        }
    }

    fn publish<E>(
        &mut self,
        clear: bool,
        mut write: impl FnMut(u32, Option<u32>) -> Result<(), E>,
    ) -> Result<(), E> {
        if clear {
            self.pending.clear();
        }
        for &actor in &self.applied {
            if !self.pending.iter().any(|&(next, _)| next == actor) {
                write(actor, None)?;
            }
        }
        self.applied.clear();
        for &(actor, center) in &self.pending {
            write(actor, Some(center))?;
            self.applied.push(actor);
        }
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        renderer: &mut BevyRenderer,
        view: u32,
        clear: bool,
    ) -> Result<(), RuntimeError> {
        if clear {
            self.keys.clear();
        }
        for &(scene, surface) in &self.applied_keys {
            if !self.keys.iter().any(|&(id, _)| id == (scene, surface)) {
                surface.apply(renderer, view, scene, None)?;
            }
        }
        self.applied_keys.clear();
        for &((scene, surface), center) in &self.keys {
            surface.apply(renderer, view, scene, Some(center))?;
            self.applied_keys.push((scene, surface));
        }
        self.publish(clear, |actor, center| {
            renderer.map_driver_outline(view, actor, center)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_rules::race_items::Visible;

    fn row(item: Item, phase: &str, at: u32, until: u32) -> Visible {
        Visible {
            cast: at.into(),
            item,
            phase: phase.into(),
            owner: 2,
            target: 1,
            at,
            until,
            flight: None,
            ground: None,
            from: [0.; 3],
        }
    }

    #[test]
    fn time_bomb_use_strict_cycle_and_midpoint_wrap() {
        let mut view = ItemView {
            active: vec![row(Item::TimeBomb, "use", 0, 3000)],
            ..Default::default()
        };
        for (now, period, t, argb) in [
            (0, 500, 0, 0xffaa_aa00),
            (249, 500, 249, 0xff49_d1ff),
            (250, 500, 250, 0x8000_6eff),
            (251, 500, 251, 0xff49_d1ff),
            (500, 500, 500, 0x8000_6eff),
            (501, 420, 1, 0x8000_6eff),
            (920, 420, 420, 0x8000_6eff),
            (921, 340, 1, 0x8000_6eff),
            (1260, 340, 340, 0x8000_6eff),
            (1520, 260, 260, 0x8000_6eff),
            (1700, 180, 180, 0x8000_6eff),
            (1701, 100, 1, 0x8201_6fff),
            (2999, 100, 99, 0x8201_6fff),
        ] {
            view.now = now;
            assert_eq!(bomb_cycle(now), (period, t));
            assert_eq!(color(&view, 2), Some(argb));
            assert_eq!(color(&view, 1), None);
        }
        view.now = 3000;
        assert_eq!(bomb_cycle(view.now), (100, 100));
        for phase in ["set", "hit"] {
            view.active.push(row(Item::TimeBomb, phase, 3000, 4000));
            assert_eq!(color(&view, 2), None);
        }
    }

    #[test]
    fn receiver_only_and_live_references_across_skips() {
        assert_eq!(devil("drmad", 1000, 1000), Some(0x54f8017a));
        assert_eq!(Item::parse("drmad"), None);
        for (item, rgb, end) in [
            (Item::Devil, 0xaa00aa, 4000),
            (Item::NewDevil, 0x00a2ff, 6000),
        ] {
            let mut view = ItemView {
                active: vec![
                    row(item, "use", 0, 500),
                    row(item, "pre", 0, 1000),
                    row(item, "hit", 1000, end),
                ],
                ..Default::default()
            };
            for (now, a) in [
                (0, None),
                (500, None),
                (1000, Some(84u32)),
                (1500, Some(250)),
                (1513, Some(255)),
                (2024, Some(84)),
                (end, None),
            ] {
                view.now = now;
                assert_eq!(color(&view, 1), a.map(|a| a << 24 | rgb));
                assert_eq!(color(&view, 2), None);
            }
            view.now = 4000;
            assert_eq!(
                color(&view, 1),
                (item == Item::NewDevil).then_some(0x6d00a2ff)
            );
            view.active.push(row(item, "hit", 2000, end + 1000));
            view.now = 2100;
            let latest = color(&view, 1);
            view.active.reverse();
            assert_eq!(latest, Some(117 << 24 | rgb));
            assert_eq!(color(&view, 1), latest);
            view.now = end;
            assert!(color(&view, 1).is_some());
            view.now = end + 1000;
            assert_eq!(color(&view, 1), None);
        }
    }

    #[test]
    fn finished_focus_keeps_the_live_peer_on_late_join() {
        let mut outlines = Outlines::default();
        let view = ItemView {
            now: 1000,
            active: vec![
                row(Item::Devil, "hit", 1000, 4000),
                row(Item::TimeBomb, "use", 0, 3000),
            ],
            ..Default::default()
        };
        let frames = [
            crate::RolloutFrame {
                finish_ms: Some(999.),
                ..Default::default()
            },
            Default::default(),
        ];
        outlines.stage(&view, [(2, 5), (1, 9)].into_iter(), Some(&frames));
        assert_eq!(outlines.pending, [(9, 0x54aa00aa)]);
    }

    #[test]
    fn rebind_and_reset_clear_the_previous_actor() {
        let mut outlines = Outlines::default();
        let view = ItemView {
            now: 1000,
            active: vec![row(Item::Devil, "hit", 1000, 4000)],
            ..Default::default()
        };
        let mut writes = vec![];
        for (actor, clear) in [(9, false), (5, false), (5, true)] {
            outlines.stage(&view, [(1, actor), (2, 1)].into_iter(), None);
            outlines
                .publish(clear, |id, argb| {
                    writes.push((id, argb));
                    Ok::<_, ()>(())
                })
                .unwrap();
        }
        let purple = Some(0x54aa00aa);
        assert_eq!(writes, [(9, purple), (9, None), (5, purple), (5, None)]);
        assert!(outlines.pending.is_empty() && outlines.applied.is_empty());
    }

    #[test]
    fn phase_switches_are_receiver_scoped() {
        for item in [Item::LockdownRocket, Item::BlockRocket] {
            for phase in [
                "use",
                "set",
                "hit",
                "empIgnore",
                "empShield",
                "guard",
                "small",
            ] {
                assert_eq!(pulse(item, phase, 513, 0), None);
            }
            for phase in ["countdown", "sub"] {
                assert_eq!(pulse(item, phase, 513, 0), Some(0xffffffff));
            }
        }
        for item in [Item::InfectedBomb, Item::TimeInfectedBomb] {
            assert_eq!(pulse(item, "hit", 1000, 1000), None);
            assert_eq!(pulse(item, "post", 1000, 1000), Some(0x540add0a));
            assert_eq!(pulse(item, "post", 1513, 1000), Some(0xff0add0a));
        }
        for item in [
            Item::TigerRocket,
            Item::DeliveryRocket,
            Item::PantherRocket,
            Item::LionMaskRocket,
            Item::DinoClawRocket,
        ] {
            assert_eq!(pulse(item, "use", 513, 0), None);
            for phase in ["hit", "small"] {
                assert_eq!(pulse(item, phase, 513, 0), Some(0xfffffa20));
                assert_eq!(pulse(item, phase, 1024, 0), Some(0x54fffa20));
            }
        }
    }

    #[test]
    fn overlapping_receivers_resume_then_release() {
        let mut view = ItemView {
            active: vec![
                row(Item::InfectedBomb, "post", 0, 5000),
                row(Item::LockdownRocket, "countdown", 1000, 1500),
                row(Item::LockdownRocket, "empShield", 1500, 2500),
            ],
            ..Default::default()
        };
        for (now, want) in [
            (999, Some(0x0add0a)),
            (1000, Some(0xffffff)),
            (1500, Some(0x0add0a)),
            (5000, None),
        ] {
            view.now = now;
            assert_eq!(color(&view, 1).map(|x| x & 0xffffff), want);
            assert!(color(&view, 2).is_none());
        }
        let mut outlines = Outlines::default();
        outlines.placement(11, "infectedBomb-post", 513, Some(0));
        outlines.placement(12, "timeInfectedBomb-post", 513, Some(513));
        outlines.placement(13, "waterBomb-escape", 513, Some(0));
        outlines.placement(14, "waterFly-escape", 513, Some(513));
        outlines.placement(15, "waterFly-escape:1", 513, Some(0));
        outlines.placement(16, "waterBomb-escape", 513, None);
        outlines.placement(17, "waterMine-escape", 513, Some(0));
        outlines.placement(18, "waterMine-escape:1", 513, Some(0));
        assert_eq!(
            outlines.keys,
            [
                ((11, Surface::Infection), 0xff0add0a),
                ((12, Surface::Infection), 0x540add0a),
                ((13, Surface::WaterShield), 0xff0246e1),
                ((14, Surface::WaterShield), 0x540246e1),
                ((17, Surface::WaterShield), 0xff0246e1)
            ]
        );
        outlines.begin_placements();
        assert!(outlines.keys.is_empty());
    }
}

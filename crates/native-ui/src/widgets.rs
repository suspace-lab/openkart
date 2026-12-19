//! Stateful admitted HUD controls. Resource IDs are owned by the Main World.
use bevy_ecs::prelude::*;
use std::collections::BTreeMap;

#[derive(Default, Resource)]
struct Widgets {
    next: u32,
    slots: BTreeMap<u32, Slots>,
    boosts: BTreeMap<u32, Boost>,
}

#[derive(Default)]
struct Slots {
    item: bool,
    seats: Vec<Seat>,
    previous: Vec<f64>,
    pending: bool,
    count: Option<usize>,
    begin: Option<u32>,
}

struct Seat {
    logical: usize,
    size: f64,
    from: Option<[f64; 4]>,
    target: Option<[f64; 4]>,
}

struct Boost {
    duration: u32,
    full: bool,
    anchor: Option<u32>,
    requested: bool,
}

fn uint(v: f64) -> Result<u32, String> {
    if v < 0. || v > u32::MAX as f64 || v.fract() != 0. {
        Err("Invalid widget integer".into())
    } else {
        Ok(v as u32)
    }
}

fn f(x: f64) -> f64 {
    x as f32 as f64
}

fn rect(count: usize, logical: usize) -> [f64; 4] {
    let size = if logical == 0 { 72. } else { 56. };
    let left = (count as f64 - logical as f64 - 1.) * 64. + 30.;
    [left, 10., left + size, 10. + size]
}

fn boost_view(b: &Boost, play: bool, ended: bool) -> Vec<f64> {
    vec![
        b.full as u8 as f64,
        b.requested as u8 as f64,
        b.anchor.map_or(-1., |n| n as f64),
        play as u8 as f64,
        ended as u8 as f64,
    ]
}

pub fn slot_item_mode(world: &World, id: u32) -> Result<bool, String> {
    world
        .get_resource::<Widgets>()
        .and_then(|w| w.slots.get(&id))
        .map(|s| s.item)
        .ok_or_else(|| "Stale slot control".into())
}

/// [slot owners, logical seats, boost owners]. No observed copy owns state.
pub fn stats(world: &World) -> Vec<f64> {
    let Some(w) = world.get_resource::<Widgets>() else {
        return vec![0.; 3];
    };
    vec![
        w.slots.len() as f64,
        w.slots.values().map(|s| s.seats.len()).sum::<usize>() as f64,
        w.boosts.len() as f64,
    ]
}

pub fn command(world: &mut World, op: u32, v: &[f64]) -> Result<Vec<f64>, String> {
    world.init_resource::<Widgets>();
    let mut widgets = world.resource_mut::<Widgets>();
    if op == 8 || op == 13 {
        if v.len() != 1 {
            return Err("Invalid widget configuration".into());
        }
        let value = uint(v[0])?;
        if op == 8 && value > 1 || op == 13 && value == 0 {
            return Err("Invalid widget parameter".into());
        }
        widgets.next = widgets
            .next
            .checked_add(1)
            .ok_or_else(|| "Widget handle overflow".to_string())?;
        let id = widgets.next;
        if op == 8 {
            widgets.slots.insert(
                id,
                Slots {
                    item: value != 0,
                    ..Default::default()
                },
            );
        } else {
            widgets.boosts.insert(
                id,
                Boost {
                    duration: value,
                    full: false,
                    anchor: None,
                    requested: false,
                },
            );
        }
        return Ok(vec![id as f64]);
    }
    if v.is_empty() {
        return Err("Missing widget handle".into());
    }
    let id = uint(v[0])?;
    match op {
        9..=11 => {
            let slots = widgets
                .slots
                .get_mut(&id)
                .ok_or_else(|| "Stale slot control".to_string())?;
            match op {
                9 => update_slots(slots, v),
                10 => {
                    if v.len() != 2 {
                        return Err("Invalid reorder command".into());
                    }
                    slots.count = if v[1] == -1. {
                        None
                    } else {
                        Some(uint(v[1])? as usize)
                    };
                    slots.pending = true;
                    Ok(vec![])
                }
                11 => {
                    if v.len() != 1 {
                        return Err("Invalid slot reset".into());
                    }
                    slots.seats.clear();
                    slots.previous.clear();
                    slots.pending = false;
                    slots.begin = None;
                    Ok(vec![])
                }
                _ => unreachable!(),
            }
        }
        12 => {
            if v.len() != 1 {
                return Err("Invalid slot release".into());
            }
            widgets
                .slots
                .remove(&id)
                .ok_or_else(|| "Stale slot control".to_string())?;
            Ok(vec![])
        }
        14..=16 => {
            let b = widgets
                .boosts
                .get_mut(&id)
                .ok_or_else(|| "Stale boost control".to_string())?;
            if v.len() != if op == 15 { 2 } else { 1 } {
                return Err("Invalid boost command".into());
            }
            let mut play = false;
            let mut ended = false;
            match op {
                14 => {
                    b.full = true;
                    b.anchor = None;
                    b.requested = true;
                }
                15 => {
                    let time = crate::numeric::number_word(v[1]);
                    play = b.requested;
                    b.requested = false;
                    if b.full {
                        let anchor = *b.anchor.get_or_insert(time);
                        if time.wrapping_sub(anchor) >= b.duration {
                            b.full = false;
                            b.anchor = None;
                            b.requested = false;
                            ended = true;
                        }
                    }
                }
                16 => {
                    b.full = false;
                    b.anchor = None;
                    b.requested = false;
                }
                _ => unreachable!(),
            }
            Ok(boost_view(b, play, ended))
        }
        17 => {
            if v.len() != 1 {
                return Err("Invalid boost release".into());
            }
            widgets
                .boosts
                .remove(&id)
                .ok_or_else(|| "Stale boost control".to_string())?;
            Ok(vec![])
        }
        18 => {
            if v.len() != 1 {
                return Err("Invalid boost observation".into());
            }
            let b = widgets
                .boosts
                .get(&id)
                .ok_or_else(|| "Stale boost control".to_string())?;
            Ok(boost_view(b, false, false))
        }
        _ => Err("Unknown widget command".into()),
    }
}

fn update_slots(s: &mut Slots, v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() < 4 {
        return Err("Invalid slot frame".into());
    }
    let n = uint(v[3])? as usize;
    if n > 256 || v.len() != 4 + n * 2 || ![0., 1.].contains(&v[2]) {
        return Err("Invalid slot frame size".into());
    }
    let items = &v[4..4 + n];
    let disabled = &v[4 + n..];
    if items.iter().any(|x| {
        if s.item {
            x.fract() != 0. || *x < -1. || *x > 255.
        } else {
            ![-1., 6., 14.].contains(x)
        }
    }) || disabled.iter().any(|x| ![0., 1.].contains(x))
    {
        return Err("Invalid slot item".into());
    }
    if s.seats.is_empty() {
        s.seats = (0..n)
            .map(|i| Seat {
                logical: i,
                size: if i == 0 { 72. } else { 56. },
                from: None,
                target: None,
            })
            .collect();
    }
    if n != s.seats.len() {
        return Err("Slot capacity changed".into());
    }
    if s.pending {
        let count = s
            .count
            .unwrap_or(usize::MAX)
            .min(s.previous.iter().filter(|i| **i >= 0.).count());
        for seat in &mut s.seats {
            seat.from = Some(rect(n, seat.logical));
            if seat.logical < count {
                seat.logical = (seat.logical + count - 1) % count;
            }
            seat.target = Some(rect(n, seat.logical));
        }
        s.begin = Some(crate::numeric::number_word(v[1]));
        s.pending = false;
    }
    let elapsed = s
        .begin
        .map(|time| crate::numeric::number_word(v[1] - time as f64));
    if elapsed.is_some_and(|time| time > 350) {
        s.begin = None;
    }
    s.previous = items.to_vec();
    let mut out = Vec::with_capacity(n * 15);
    for (index, seat) in s.seats.iter().enumerate() {
        let r = rect(n, seat.logical);
        let size = r[2] - r[0];
        let mut drawn = r;
        let mut icon = size - 4.;
        if s.begin.is_some() && seat.logical < s.count.unwrap_or(usize::MAX) {
            if let (Some(from), Some(target), Some(time)) = (seat.from, seat.target, elapsed) {
                let time = time as f64;
                if time <= 200. {
                    let interpolate = |a: f64, b: f64| f(a + f(f(f(b - a) * f(time)) / 200.));
                    // Reorder bounce uses the local f32 sine wrapper; keep the
                    // angle scaling and amplitude truncation order unchanged.
                    let bounce = (crate::numeric::sin(f(f(time / 200.) * f(3.141592025756836)))
                        * 20.)
                        .trunc();
                    let y = if target[0] >= from[0] {
                        -bounce
                    } else {
                        bounce
                    };
                    drawn = [
                        interpolate(from[0], r[0]),
                        interpolate(from[1], r[1]) + y,
                        interpolate(from[2], r[2]),
                        interpolate(from[3], r[3]) + y,
                    ];
                    icon = interpolate(from[2] - from[0] - 4., size - 4.);
                } else {
                    let t = time - 200.;
                    let bounce = (15. * if t <= 75. { t } else { 150. - t } / 75.).trunc();
                    let ratio = 100. + bounce;
                    let width = f(f(size * ratio) / 100.);
                    let offset = f(f(size * bounce) / 200.);
                    let x = f(r[0] - offset);
                    let y = f(r[1] - offset);
                    drawn = [x, y, f(x + width), f(y + width)];
                    icon = f(f((size - 4.) * ratio) / 100.);
                }
            }
        }
        let item = items[seat.logical].max(0.);
        let item = if item == 14. && v[2] != 0. {
            if v[1] % 200. < 100. {
                14.
            } else {
                6.
            }
        } else {
            item
        };
        let present = !(s.item && items[seat.logical] < 0.);
        let item = if disabled[seat.logical] != 0. && v[2] == 0. {
            -item
        } else {
            item
        };
        let uv = if seat.size == 72. {
            [56., 0., 128., 72.]
        } else {
            [0., 0., 56., 56.]
        };
        out.extend([
            index as f64,
            present as u8 as f64,
            item,
            drawn[0],
            drawn[1],
            drawn[2],
            drawn[3],
            drawn[0] + 4.,
            drawn[1] + 4.,
            drawn[0] + icon,
            drawn[1] + icon,
            uv[0],
            uv[1],
            uv[2],
            uv[3],
        ]);
    }
    Ok(out)
}

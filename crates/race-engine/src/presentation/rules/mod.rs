//! Pure presentation math and stateful sound decisions; no host nodes.
// PARITY-LOCK(boundary-ui-rounding): retain the original Number/f32 boundaries
// rather than replacing chains with f32 SIMD, mul_add, or a layout math library.
// Gains are NOT_MEASURED; prove signed-zero/rounding, glyph/window/control traces,
// fractional/DPR/AA pixels and independent module/full-frame A/B first.
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;

fn err(message: &str) -> RuntimeError {
    RuntimeError::message(message)
}
fn valid(values: &[f64]) -> Result<(), RuntimeError> {
    if values.len() > 8192 || values.iter().any(|v| !v.is_finite()) {
        return Err(err("Invalid presentation packet"));
    }
    Ok(())
}
fn f(v: f64) -> f64 {
    v as f32 as f64
}
mod page;
#[cfg(feature = "desktop")]
pub fn ui(world: &mut World, op: u32, values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    if (19..=23).contains(&op) {
        return page::command(world, op, values);
    }
    if (62..=69).contains(&op) {
        return crate::camera_owner::command(world, op, values);
    }
    if (30..=69).contains(&op) {
        return crate::ui_completion::command(world, op, values);
    }
    valid(values)?;
    match op {
        0 => graduation(values),
        1 => {
            if values.is_empty() || (values.len() - 1) % 2 != 0 {
                return Err(err("Invalid key bindings"));
            }
            let code = values[0];
            if code < 0. || code.fract() != 0. {
                return Err(err("Invalid scan code"));
            }
            let mut out = vec![];
            for binding in values[1..].chunks_exact(2) {
                if binding[0] < 0.
                    || binding[0].fract() != 0.
                    || binding[1] < 0.
                    || binding[1].fract() != 0.
                {
                    return Err(err("Invalid key binding"));
                }
                if binding[1] == code {
                    out.push(binding[0]);
                }
            }
            Ok(out)
        }
        2..=4 => blink(world, op, values),
        5 => characters(values),
        6 => window(values),
        7 => intersection(values),
        8..=18 => crate::ui_widgets::command(world, op, values),
        24 => flag_hold_times(values),
        25 => quest_detail_geometry(values),
        26 => shop_stock_geometry(values),
        27 => bound_scrollbar(values),
        28 => match values {
            [time, period] if *time >= 0. && *period > 0. => {
                Ok(vec![alternating_frame(*time, *period)])
            }
            _ => Err(err("Invalid alternating frame clock")),
        },
        29 => authored_dialog_geometry(values),
        70 => match values {
            [columns, rows] if *rows > 0. => {
                let (columns, rows) = crate::ui::classes::grid_dimensions(*columns, *rows)
                    .map_err(|reason| err(&reason))?;
                let count = columns * rows;
                if count > ((1u64 << 53) - 1) as f64 {
                    return Err(err("Invalid UI grid capacity"));
                }
                Ok(vec![count])
            }
            _ => Err(err("Invalid UI grid capacity")),
        },
        _ => Err(err("Unknown presentation operation")),
    }
}

// Diagnostic/early layout borrows host glyph metrics, never a second TS layout policy.
#[cfg(feature = "desktop")]
fn host_text_geometry(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    use crate::ui_tree::Rect;
    let header = if v[0] == 4. { 20 } else { 6 };
    if v.len() < header
        || v[header - 1] < 0.
        || v[header - 1].fract() != 0.
        || v.len() != header + v[header - 1] as usize * 2
    {
        return Err(err("Invalid host text metrics"));
    }
    let mut text = String::new();
    let mut advances = std::collections::BTreeMap::new();
    for row in v[header..].chunks_exact(2) {
        if row[0] < 0. || row[0].fract() != 0. || row[0] > 0x10ffff as f64 || row[1] < 0. {
            return Err(err("Invalid host glyph metric"));
        }
        let c = char::from_u32(row[0] as u32).ok_or_else(|| err("Invalid host glyph"))?;
        text.push(c);
        advances.insert(c, row[1]);
    }
    let measure = |text: &str| {
        text.chars()
            .map(|c| advances.get(&c).copied().unwrap_or(0.))
            .sum::<f64>()
    };
    let (mut out, rows) = if v[0] == 4. {
        if v[13..=15]
            .iter()
            .chain(&v[18..=18])
            .any(|n| ![0., 1.].contains(n))
            || v[17] < 0.
        {
            return Err(err("Invalid tooltip text flags"));
        }
        let rect = |i| Rect {
            x: v[i],
            y: v[i + 1],
            w: v[i + 2],
            h: v[i + 3],
        };
        let (bounds, rows, gap, size) = crate::ui_tree_paint::tooltip_geometry(
            rect(1),
            rect(5),
            &v[9..13],
            v[13] != 0.,
            v[14] != 0.,
            v[15] != 0.,
            v[16],
            v[17],
            v[18] != 0.,
            &text,
            measure,
        );
        (
            vec![
                bounds.x, bounds.y, bounds.w, bounds.h, gap, size[0], size[1],
            ],
            rows,
        )
    } else {
        if v[1] < 0. || v[2..=3].iter().any(|n| ![0., 1.].contains(n)) || v[4] != 0. {
            return Err(err("Invalid wrapped host text"));
        }
        let text = if v[2] != 0. {
            text
        } else {
            text.replace('|', "\n")
        };
        (
            vec![],
            crate::ui_tree_paint::wrapped_text(&text, v[1], v[3] != 0., measure),
        )
    };
    out.push(rows.len() as f64);
    for row in rows {
        out.push(row.chars().count() as f64);
        out.extend(row.chars().map(|c| c as u32 as f64));
    }
    Ok(out)
}

#[cfg(feature = "desktop")]
fn authored_dialog_geometry(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    if matches!(v.first(), Some(4.) | Some(5.)) {
        return host_text_geometry(v);
    }
    match *v {
        // Expand the dialog and window by the difference in image and panel size.
        [0., panel_width, panel_height, window_width, window_height, image_width, image_height] => {
            let extra_height = image_height - panel_height;
            Ok(vec![
                window_width + image_width - panel_width,
                window_height + extra_height,
                extra_height,
            ])
        }
        // Inverted CN close control gets its extent from the authored icon.
        [1., right, top, width, height] => Ok(vec![right - width, top, right, top + height]),
        // Translate the messenger template and keep the one-pixel overlap.
        [2., slot, top, bottom] => Ok(vec![slot * (bottom - top - 1.)]),
        [3., zoom] if zoom > 0. => Ok(vec![
            crate::authored_panel_camera::half_angle(f(75. / zoom)) * 360. / std::f64::consts::PI,
        ]),
        _ => Err(err("Invalid authored dialog geometry")),
    }
}

fn alternating_frame(time: f64, period: f64) -> f64 {
    (time / period).floor() % 2.
}

fn shop_stock_geometry(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    let [count, list_left, list_top, list_right, list_bottom, window_left, window_top, window_right, window_bottom] =
        v
    else {
        return Err(err("Invalid shop stock geometry"));
    };
    // Size the stock list for up to five rows.
    let height = 5. + 56. * uint(*count)?.min(5) as f64;
    Ok(vec![
        *list_left,
        *list_top,
        *list_right,
        list_top + height,
        *window_left,
        *window_top,
        *window_right,
        window_bottom + height,
        list_top + height - list_bottom,
    ])
}

fn bound_scrollbar(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    match *v {
        [width, max, offset, step] if width >= 0. && max >= 0. && step > 0. => {
            let (value, step) = if max == 0. {
                (0., 1.)
            } else {
                (offset / max, (step / max).min(1.))
            };
            Ok(vec![width + max, value, step])
        }
        [position, max, offset] if max >= 0. => Ok(vec![(position.clamp(0., 1.) * max) - offset]),
        _ => Err(err("Invalid bound scrollbar geometry")),
    }
}

pub(crate) const FLAG_GRID_LEAD_MS: f64 = 5_000.;
const FLAG_COUNTDOWN_MS: f64 = 3_000.;

fn flag_hold_times(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    let Some((&server_time, rows)) = v.split_first() else {
        return Err(err("Missing flag display clock"));
    };
    if rows.len() % 2 != 0 || rows.len() > 16 {
        return Err(err("Invalid flag display roster"));
    }
    Ok(rows
        .chunks_exact(2)
        .map(|row| {
            openkart_rules::flag_race::hold_ms(
                row[0],
                server_time,
                (row[1] >= 0.).then_some(row[1]),
            )
        })
        .collect())
}

fn quest_detail_geometry(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    let [info, date, desc, title, mission, desc_panel, mission_panel, date_text, desc_text, title_text, mission_text, date_visible] =
        v
    else {
        return Err(err("Invalid quest detail geometry"));
    };
    let date_offset = if *date_visible == 1. {
        (date_text - date).max(0.)
    } else {
        0.
    };
    let (desc_height, title_height, mission_height) = (
        desc.max(*desc_text),
        title.max(*title_text),
        mission.max(*mission_text),
    );
    let mission_offset = title_height - title;
    let desc_growth = date_offset + desc_height - desc;
    let mission_growth = mission_offset + mission_height - mission;
    Ok(vec![
        *date_text,
        desc_height,
        title_height,
        mission_height,
        desc_panel + desc_growth,
        mission_panel + mission_growth,
        info + desc_growth + mission_growth,
        date_offset,
        desc_growth,
        mission_offset,
        mission_growth,
    ])
}

fn window(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    if v.len() != 14 {
        return Err(err("Invalid window layout"));
    }
    let align = uint(v[4])?;
    let width = f(f(v[2]) * f(v[12]));
    let height = f(f(v[3]) * f(v[13]));
    let coordinate = |position: f64, size: f64, extent: f64, bits: u32, adjust: f64| {
        if bits & 1 != 0 {
            adjust
        } else if bits & 2 != 0 {
            f(f(extent - size) - adjust)
        } else if bits & 4 != 0 {
            f(f(f(extent - size) * 0.5).floor() + adjust)
        } else {
            position
        }
    };
    let left = coordinate(
        v[0],
        width,
        f(f(v[10]) - f(v[8])),
        align & 7,
        if v[7] != 0. { v[5] } else { 0. },
    );
    let top = coordinate(
        v[1],
        height,
        f(f(v[11]) - f(v[9])),
        (align >> 4) & 7,
        if v[7] != 0. { v[6] } else { 0. },
    );
    Ok(vec![left, top, f(left + width), f(top + height)])
}
fn intersection(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    if v.len() != 8 {
        return Err(err("Invalid clip rectangles"));
    }
    // host Math.max/min choose +0/-0 on a tie; retain those signed-zero rules.
    let max = |a: f64, b: f64| {
        if a == 0. && b == 0. {
            if a.is_sign_negative() && b.is_sign_negative() {
                -0.
            } else {
                0.
            }
        } else {
            a.max(b)
        }
    };
    let min = |a: f64, b: f64| {
        if a == 0. && b == 0. {
            if a.is_sign_negative() || b.is_sign_negative() {
                -0.
            } else {
                0.
            }
        } else {
            a.min(b)
        }
    };
    let x = max(v[0], v[4]);
    let y = max(v[1], v[5]);
    Ok(vec![
        x,
        y,
        max(0., min(v[0] + v[2], v[4] + v[6]) - x),
        max(0., min(v[1] + v[3], v[5] + v[7]) - y),
    ])
}

#[derive(Default, Resource)]
struct Controls {
    next: u32,
    blink: std::collections::BTreeMap<u32, Blink>,
}
struct Blink {
    period: u32,
    previous: u32,
    image: u32,
    last: u32,
}
fn uint(v: f64) -> Result<u32, RuntimeError> {
    if v < 0. || v > u32::MAX as f64 || v.fract() != 0. {
        Err(err("Invalid UI integer"))
    } else {
        Ok(v as u32)
    }
}
fn blink(world: &mut World, op: u32, v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    world.init_resource::<Controls>();
    let mut controls = world.resource_mut::<Controls>();
    match op {
        2 => {
            if v.len() != 1 {
                return Err(err("Invalid blink configuration"));
            }
            let period = uint(v[0])?;
            controls.next = controls
                .next
                .checked_add(1)
                .ok_or_else(|| err("UI handle overflow"))?;
            let id = controls.next;
            controls.blink.insert(
                id,
                Blink {
                    period,
                    previous: 0,
                    image: 0,
                    last: 0,
                },
            );
            Ok(vec![id as f64])
        }
        3 => {
            if v.len() != 3 {
                return Err(err("Invalid blink frame"));
            }
            let id = uint(v[0])?;
            let state = uint(v[1])?;
            let now = openkart_simulation::app_runtime::number_word(v[2]);
            if state > 3 {
                return Err(err("Invalid button state"));
            }
            let b = controls
                .blink
                .get_mut(&id)
                .ok_or_else(|| err("Stale UI control"))?;
            if state != b.previous {
                b.image = state;
            }
            if (state == 0 || state == 3) && now.wrapping_sub(b.last) > b.period {
                b.image = if b.image == 0 { 4 } else { 0 };
                b.last = now;
            }
            if state == 3 {
                b.image = 3;
            }
            b.previous = state;
            Ok(vec![b.image as f64])
        }
        4 => {
            if v.len() != 1 {
                return Err(err("Invalid control release"));
            }
            controls
                .blink
                .remove(&uint(v[0])?)
                .ok_or_else(|| err("Stale UI control"))?;
            Ok(vec![])
        }
        _ => unreachable!(),
    }
}
pub(crate) fn characters(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    openkart_native_ui::presentation::characters(v).map_err(|message| err(&message))
}

#[derive(Clone, Default, Resource)]
pub struct SoundRules {
    generation: u32,
    last_motor: u32,
    last_collision: Option<u32>,
    interrupted: bool,
    state: u32,
    dual: u32,
    road: Option<u32>,
    spacing: Option<f64>,
    road_active: bool,
    previous: Option<f64>,
}
// Optimization note (audio-command-ack): checkpoint tokens preserve the original
// sequential source-failure boundary with one host acknowledgement per frame.
// A borrowed command/commit buffer could reduce copies (NOT_MEASURED); require
// failed starts, ended/reentry, pause/reset/dispose and full sound CPU A/B.
#[derive(Resource)]
struct SoundCommits {
    generation: u32,
    states: Vec<SoundRules>,
}
fn sound_push(out: &mut Vec<f64>, code: f64, x: f64, y: f64) {
    out.extend([code, x, y]);
}
fn sound_checkpoint(out: &mut Vec<f64>, states: &mut Vec<SoundRules>, state: &SoundRules) {
    let index = states.len();
    states.push(state.clone());
    sound_push(out, 15.0, index as f64, state.generation as f64);
}
pub fn clear(world: &mut World) {
    world.remove_resource::<SoundCommits>();
    world.remove_resource::<SoundRules>();
    world.remove_resource::<SourceInput>();
}
pub fn sound(
    world: &mut World,
    session: u32,
    op: u32,
    v: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    valid(v)?;
    world.init_resource::<SoundRules>();
    if op == 3 {
        if v.len() != 2 {
            return Err(err("Invalid sound acknowledgement"));
        }
        let index = uint(v[0])? as usize;
        let generation = uint(v[1])?;
        let pending = world
            .get_resource::<SoundCommits>()
            .ok_or_else(|| err("Stale sound acknowledgement"))?;
        if pending.generation != generation {
            return Err(err("Stale sound acknowledgement"));
        }
        let state = pending
            .states
            .get(index)
            .cloned()
            .ok_or_else(|| err("Invalid sound checkpoint"))?;
        world.insert_resource(state);
        world.remove_resource::<SoundCommits>();
        return Ok(Vec::new());
    }
    let mut a = world.resource::<SoundRules>().clone();
    if op == 1 || op == 2 {
        if !v.is_empty() {
            return Err(err("Invalid sound control"));
        }
        a.state = 0;
        a.dual = 0;
        a.road = None;
        a.spacing = None;
        a.road_active = false;
        if op == 2 {
            a.interrupted = false;
            a.last_motor = 0;
            a.previous = None;
        }
        world.insert_resource(a);
        world.remove_resource::<SoundCommits>();
        return Ok(vec![]);
    }
    if op != 0 || ![18, 26].contains(&v.len()) {
        return Err(err("Invalid sound frame"));
    }
    if [6, 10, 13, 15].iter().any(|i| v[*i] != 0. && v[*i] != 1.)
        || v[7] < -1.
        || v[7].fract() != 0.
        || v[11] < 0.
        || v[12] <= 0.
        || v[14] < 0.
        || v[14] > if v.len() == 26 { 511. } else { 15. }
        || v[14].fract() != 0.
    {
        return Err(err("Invalid sound capability packet"));
    }
    let mut out = vec![];

    let extended = v.len() == 26;
    let mode = if extended { uint(v[18])? } else { 0 };
    let available = if extended { uint(v[19])? } else { 0 };
    let policy = if extended { uint(v[20])? } else { 8 };
    if extended
        && ([16, 17, 23].iter().any(|i| v[*i] != 0.0 && v[*i] != 1.0)
            || mode > 3
            || available > 63
            || policy > 31)
    {
        return Err(err("Invalid modern sound packet"));
    }

    world.remove_resource::<SoundCommits>();
    a.generation = a
        .generation
        .checked_add(1)
        .ok_or_else(|| err("Sound generation capacity"))?;
    world.resource_mut::<SoundRules>().generation = a.generation;
    let mut commits = Vec::new();
    let now = openkart_simulation::app_runtime::number_word(v[0]);
    let speed = v[1].max(0.);
    let flags = v[14] as u32;
    let mut motor = flags & 1 != 0;
    if a.interrupted && !motor {
        sound_push(&mut out, 0., 0., 0.);
        motor = true;
        a.interrupted = false;
        a.last_motor = 0;
        if extended {
            sound_checkpoint(&mut out, &mut commits, &a);
        }
    }
    if motor && now.wrapping_sub(a.last_motor) > 64 {
        sound_push(
            &mut out,
            1.,
            if speed < 128. {
                f(f(speed * 0.01171875) + 0.25)
            } else {
                1.5
            },
            if speed < 64. {
                f(f(speed * 0.01171875) + 0.25)
            } else {
                1.
            },
        );
        a.last_motor = now;
        if extended {
            sound_checkpoint(&mut out, &mut commits, &a);
        }
    }
    if flags & 2 == 0
        && v[2] > 0.
        && a.last_collision
            .map_or(true, |old| now.wrapping_sub(old) > 2000)
    {
        sound_push(&mut out, 2., f(v[2] * 0.1).clamp(0.1, 1.), 0.);
        a.last_collision = Some(now);
        if extended {
            sound_checkpoint(&mut out, &mut commits, &a);
        }
    }
    if v[3] > 0.0 {
        if motor {
            a.interrupted = true;
            if extended {
                sound_checkpoint(&mut out, &mut commits, &a);
            }
        }
        sound_push(&mut out, 3.0, v[3], 0.0);
    }
    if extended && policy & 4 != 0 && v[23] != 0.0 && flags & 16 == 0 {
        sound_push(&mut out, 14.0, f(v[24] * 0.04).clamp(0.1, 1.0), 0.0);
    }
    let state = uint(v[4])?;
    let dual = uint(v[5])?;
    if state != a.state || dual != a.dual {
        if state != a.state
            && state != 10
            && !(a.state == 10 && (state == 3 || state == 4) && dual == 4)
        {
            sound_push(
                &mut out,
                4.,
                if state == 15 && v[15] == 0. {
                    -1.
                } else {
                    state as f64
                },
                0.,
            );
        }
        if extended {
            if state == 10 {
                if mode != 3 && available & 2 != 0 {
                    sound_push(&mut out, 9.0, 3.0, 0.0);
                } else if mode == 1 && available & 2 == 0 {
                    sound_push(&mut out, 10.0, 0.0, 0.0);
                }
            } else {
                if mode == 3 {
                    sound_push(&mut out, 10.0, 0.0, 0.0);
                }
                if dual == 6 && (mode == 0 || mode == 3) && available & 1 != 0 {
                    sound_push(&mut out, 9.0, 1.0, 0.0);
                }
            }
        }
        a.state = state;
        a.dual = dual;
        if extended {
            sound_checkpoint(&mut out, &mut commits, &a);
        }
    }
    if extended {
        if policy & 1 != 0 {
            if v[16] != 0.0 && flags & 64 == 0 && available & 4 != 0 {
                sound_push(&mut out, 11.0, 1.0, 0.0);
            } else if v[16] == 0.0 && flags & 64 != 0 {
                sound_push(&mut out, 11.0, 0.0, 0.0);
            }
        }
        // Bit 16: exceed without the grade-9 charger (grade 8 and later).
        if policy & 17 != 0 {
            if (v[17] != 0.0) != (flags & 128 != 0) {
                sound_push(&mut out, 12.0, v[17], 0.0);
            }
        }
        if policy & 2 != 0 && f(v[22]) != 0.0 && v[21] == 1.0 && flags & 256 == 0 {
            sound_push(&mut out, 13.0, 0.0, 0.0);
        }
    }
    if (v[6] != 0.) != (flags & 4 != 0) {
        sound_push(&mut out, 5., v[6], 0.);
    }
    let road = (v[7] >= 0. && v[13] != 0. && policy & 8 != 0).then_some(v[7] as u32);
    let changed = road != a.road;
    let mut active = flags & 8 != 0;
    if changed {
        a.spacing = None;
        if extended {
            sound_checkpoint(&mut out, &mut commits, &a);
        }
        sound_push(&mut out, 6.0, 0.0, 0.0);
        a.road = road;
        a.road_active = false;
        active = false;
        if extended {
            sound_checkpoint(&mut out, &mut commits, &a);
        }
    }
    let delta = a.previous.map_or(0., |time| (v[0] - time) / 1000.);
    if road.is_some() {
        let positive = f(speed);
        let volume = if positive >= v[8] {
            if positive < v[9] {
                f(f(positive - v[8]) / f(v[9] - v[8]))
            } else {
                1.
            }
        } else {
            0.
        };
        if v[10] == 0.0 {
            if !active {
                sound_push(&mut out, 7.0, 1.0, volume);
                a.road_active = true;
                if extended {
                    sound_checkpoint(&mut out, &mut commits, &a);
                }
            }
            sound_push(&mut out, 8.0, volume, 0.0);
            a.road_active = true;
        } else if active {
            sound_push(&mut out, 8., volume, 0.);
            a.road_active = true;
        } else {
            if a.road_active {
                a.spacing = Some(0.);
                a.road_active = false;
            }
            let ready = if let Some(elapsed) = a.spacing.as_mut() {
                *elapsed += delta.max(0.);
                let samples = if positive < 1. {
                    1048576.
                } else {
                    (v[11] * 5. / positive + 0.5).floor()
                };
                *elapsed >= samples / v[12]
            } else {
                true
            };
            if extended {
                sound_checkpoint(&mut out, &mut commits, &a);
            }
            if ready {
                sound_push(&mut out, 7., 0., volume);
                a.spacing = None;
                a.road_active = true;
            }
        }
    }
    a.previous = Some(v[0]);
    if extended {
        sound_checkpoint(&mut out, &mut commits, &a);
        world.insert_resource(SoundCommits {
            generation: a.generation,
            states: commits,
        });
    } else {
        world.insert_resource(a);
    }
    Ok(out)
}

#[derive(Default, Resource)]
struct SourceInput {
    session: u32,
    held: std::collections::BTreeMap<u32, std::collections::BTreeSet<(u32, u32)>>,
}
impl SourceInput {
    fn transition(&mut self, action: u32, source: (u32, u32), down: bool) -> bool {
        let held = self.held.entry(action).or_default();
        let was_down = !held.is_empty();
        if down {
            held.insert(source);
        } else {
            held.remove(&source);
        }
        let is_down = !held.is_empty();
        if !is_down {
            self.held.remove(&action);
        }
        was_down != is_down
    }
}
pub fn sources(
    world: &mut World,
    session: u32,
    cancel: bool,
    v: &[f64],
) -> Result<Vec<u32>, RuntimeError> {
    crate::simulation::validate(world, session)?;
    valid(v)?;
    if v.len() % 4 != 0
        || v.iter()
            .any(|n| *n < 0. || *n > u32::MAX as f64 || n.fract() != 0.)
        || v.chunks_exact(4)
            .any(|e| e[0] > 2. || e[2] > 1. || e[0] == 2. && e[2] != 1.)
    {
        return Err(err("Invalid source edges"));
    }
    world.init_resource::<SourceInput>();
    let mut input = world.resource_mut::<SourceInput>();
    if cancel || input.session != session {
        input.session = session;
        input.held.clear();
    }
    let mut accepted = vec![];
    for (i, edge) in v.chunks_exact(4).enumerate() {
        let action = edge[1] as u32;
        let source = edge[3] as u32;
        let emit = if edge[0] == 2. {
            input
                .held
                .get(&action)
                .is_some_and(|held| held.len() == 1 && held.contains(&(1, source)))
        } else {
            input.transition(action, (edge[0] as u32, source), edge[2] != 0.)
        };
        if emit {
            accepted.push(i as u32);
        }
    }
    Ok(accepted)
}

#[cfg(test)]
mod source_input_tests {
    use super::SourceInput;

    #[test]
    fn dual_bindings_release_only_after_the_last_physical_source() {
        let mut input = SourceInput::default();
        for (action, first, second) in [(4, 42, 54), (0, 203, 30)] {
            assert!(input.transition(action, (0, first), true));
            assert!(!input.transition(action, (0, second), true));
            assert!(!input.transition(action, (0, first), false));
            assert!(!input.transition(action, (0, first), true));
            assert!(!input.transition(action, (0, second), false));
            assert!(!input.transition(action, (1, 0), true));
            assert!(!input.transition(action, (0, first), false));
            assert!(input.transition(action, (1, 0), false));
            assert!(input.transition(action, (0, second), true));
            input.held.clear();
            assert!(!input.transition(action, (0, second), false));
        }
    }
}

pub(crate) fn graduation(v: &[f64]) -> Result<Vec<f64>, RuntimeError> {
    openkart_native_ui::presentation::graduation(v).map_err(|message| err(&message))
}

//! Ephemeral page presentation state, owned by the existing Main World.
//! host calls carry input/time and consume snapshots; no simulation or score.
use super::{alternating_frame, FLAG_COUNTDOWN_MS, FLAG_GRID_LEAD_MS};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_rules::flag_race::{hold_ms, regulation_clock, REGULATION_MS};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;
const HALF_TURN: f64 = 3.141592025756836;
const FULL_TURN: f64 = 6.283185005187988;
fn f(value: f64) -> f64 {
    value as f32 as f64
}

#[derive(Resource, Default)]
struct Owners {
    next: u32,
    entries: BTreeMap<u32, Owner>,
}
struct Owner {
    state: State,
    last: Option<f64>,
}
enum State {
    Orbit {
        target: [f64; 3],
        offset: [f64; 3],
        yaw: f64,
        returning: bool,
        frame: Option<f64>,
    },
    Card {
        initial: [f64; 4],
        rotation: [f64; 4],
        previous: Option<f64>,
    },
    Tourney {
        round: u32,
        shuffle: Vec<Vec<u32>>,
        started: Option<f64>,
        cues: u32,
    },
    Rp {
        started: Option<f64>,
        revealed: Option<f64>,
        cues: u32,
    },
    Ready {
        started: Option<f64>,
        playing: bool,
        lead: f64,
        active: f64,
        exit: f64,
    },
    Flag {
        draw: Option<f64>,
        countdown: Option<f64>,
    },
}
fn integer(value: f64) -> Result<u32> {
    if value < 0. || value > u32::MAX as f64 || value.fract() != 0. {
        Err("Invalid page presentation integer".into())
    } else {
        Ok(value as u32)
    }
}
fn time(value: f64) -> Result<f64> {
    if !value.is_finite() || !(0. ..=9007199254740991.).contains(&value) {
        Err("Invalid page presentation time".into())
    } else {
        Ok(value)
    }
}
fn wrap_yaw(value: f64) -> f64 {
    let value = value % FULL_TURN;
    if value > HALF_TURN {
        value - FULL_TURN
    } else if value < -HALF_TURN {
        value + FULL_TURN
    } else {
        value
    }
}
fn advance_yaw(current: f64, elapsed: f64) -> (f64, bool) {
    let distance = f(-current);
    let speed = f(f(distance * 9.) + if distance > 0. { 0.5 } else { -0.5 });
    let next = f(current + f(f(f(elapsed) * speed) * f(0.001)));
    let complete = distance.abs() < f(0.01) || distance.signum() != f(-next).signum();
    (if complete { 0. } else { next }, complete)
}
fn quaternion_yaw(q: [f64; 4], angle: f64) -> [f64; 4] {
    let (s, c) = (angle * 0.5).sin_cos();
    [
        q[0] * c - q[2] * s,
        q[3] * s + q[1] * c,
        q[0] * s + q[2] * c,
        q[3] * c - q[1] * s,
    ]
}
impl Owner {
    fn create(v: &[f64]) -> Result<Self> {
        let state = match v.first().copied() {
            Some(0.) if v.len() == 7 => State::Orbit {
                target: v[1..4].try_into().unwrap(),
                offset: v[4..7].try_into().unwrap(),
                yaw: 0.,
                returning: false,
                frame: None,
            },
            Some(1.) if v.len() == 3 => {
                let round = integer(v[1])?;
                if round > 4 {
                    return Err("Invalid tournament round".into());
                }
                let mut seed = integer(v[2])?.max(1);
                let mut shuffle = Vec::with_capacity(14);
                for _ in 0..14 {
                    let mut previous = 8;
                    shuffle.push(
                        (0..40)
                            .map(|_| {
                                seed ^= seed << 13;
                                seed ^= seed >> 17;
                                seed ^= seed << 5;
                                previous = (previous + 1 + seed % 8) % 9;
                                previous + 1
                            })
                            .collect(),
                    );
                }
                State::Tourney {
                    round,
                    shuffle,
                    started: None,
                    cues: 0,
                }
            }
            Some(2.) if v.len() == 5 => {
                let initial = v[1..5].try_into().unwrap();
                State::Card {
                    initial,
                    rotation: initial,
                    previous: None,
                }
            }
            Some(3.) if v.len() == 1 => State::Rp {
                started: None,
                revealed: None,
                cues: 0,
            },
            Some(4.)
                if v.len() == 4
                    && v[1..]
                        .iter()
                        .all(|value| *value >= 0. && *value <= 3600000.) =>
            {
                State::Ready {
                    started: None,
                    playing: false,
                    lead: v[1],
                    active: v[2],
                    exit: v[3],
                }
            }
            Some(5.) if v.len() == 1 => State::Flag {
                draw: None,
                countdown: None,
            },
            _ => return Err("Invalid page presentation configuration".into()),
        };
        Ok(Self { state, last: None })
    }
    fn input(&mut self, v: &[f64]) -> Result<()> {
        match (&mut self.state, v) {
            (State::Orbit { yaw, returning, .. }, [0., delta]) => {
                *yaw = wrap_yaw(*yaw - delta * 0.02);
                *returning = false;
            }
            (
                State::Orbit {
                    returning, frame, ..
                },
                [1.],
            ) => {
                *returning = true;
                *frame = None;
            }
            (
                State::Orbit {
                    yaw,
                    returning,
                    frame,
                    ..
                },
                [2.],
            ) => {
                *yaw = 0.;
                *returning = false;
                *frame = None;
                self.last = None;
            }
            (State::Tourney { started, cues, .. }, [2.]) => {
                *started = None;
                *cues = 0;
                self.last = None;
            }
            (
                State::Rp {
                    started,
                    revealed,
                    cues,
                },
                [2.],
            ) => {
                *started = None;
                *revealed = None;
                *cues = 0;
                self.last = None;
            }
            (
                State::Ready {
                    started, playing, ..
                },
                [2.],
            ) => {
                *started = None;
                *playing = false;
                self.last = None;
            }
            (
                State::Card {
                    initial,
                    rotation,
                    previous,
                },
                [2.],
            ) => {
                *rotation = *initial;
                *previous = None;
                self.last = None;
            }
            _ => return Err("Invalid page presentation input".into()),
        }
        Ok(())
    }
    fn sample(&mut self, v: &[f64]) -> Result<Vec<f64>> {
        if v.is_empty() {
            return Err("Missing page presentation time".into());
        }
        let now = time(v[0])?;
        if self.last.is_some_and(|previous| now < previous) {
            return Err("Stale page presentation time".into());
        }
        let result = match &mut self.state {
            State::Orbit {
                target,
                offset,
                yaw,
                returning,
                frame,
            } if v.len() == 1 => {
                if *returning {
                    if let Some(previous) = *frame {
                        let (next, complete) = advance_yaw(*yaw, (now - previous).max(0.));
                        *yaw = next;
                        *returning = !complete;
                    }
                }
                *frame = Some(now);
                let (sin, cos) = yaw.sin_cos();
                vec![
                    *yaw,
                    *returning as u8 as f64,
                    target[0] + offset[0] * cos + offset[2] * sin,
                    target[1] + offset[1],
                    target[2] - offset[0] * sin + offset[2] * cos,
                ]
            }
            State::Card {
                initial,
                rotation,
                previous,
            } if v.len() == 2 && [0., 1.].contains(&v[1]) => {
                let elapsed = previous.map_or(0., |previous| (now - previous).max(0.));
                *previous = Some(now);
                *rotation = if v[1] == 1. {
                    quaternion_yaw(*rotation, f((elapsed % 10000.) / 10000. * 2. * HALF_TURN))
                } else {
                    *initial
                };
                rotation.to_vec()
            }
            State::Tourney {
                round,
                shuffle,
                started,
                cues,
            } if v.len() == 1 => {
                let elapsed = now - *started.get_or_insert(now);
                let matchup = if *round == 0 { 8200. } else { 2700. };
                let mut event = 0;
                if *round == 0 && elapsed >= 1000. && elapsed < 5500. && *cues & 1 == 0 {
                    event |= 1;
                }
                if elapsed >= if *round == 0 { 5500. } else { 500. }
                    && elapsed < matchup
                    && *cues & 2 == 0
                {
                    event |= 2;
                }
                if elapsed >= matchup && *cues & 4 == 0 {
                    event |= 4;
                }
                *cues |= event;
                let show_next = elapsed >= 2000.;
                let visible = ((elapsed / 200.).floor() as u64) % 2 == 0;
                let mut output = vec![
                    elapsed,
                    ((elapsed - 500.) / 1500.).clamp(0., 1.),
                    (*round == 0 || show_next) as u8 as f64,
                    visible as u8 as f64,
                    ((*round == 0 && elapsed >= 5500. || *round != 0 && show_next) && visible) as u8
                        as f64,
                    event as f64,
                    (elapsed >= matchup) as u8 as f64,
                    (elapsed > matchup + 1300.) as u8 as f64,
                ];
                for (slot, row) in shuffle.iter().enumerate() {
                    let roll = elapsed - 2100.;
                    let settle = (slot % 7) as f64 * 500. + 600.;
                    output.push(if *round != 0 || roll >= settle {
                        0.
                    } else if roll < 0. {
                        -1.
                    } else {
                        row[(roll / 100.).floor() as usize] as f64
                    });
                }
                output
            }
            State::Rp {
                started,
                revealed,
                cues,
            } if v.len() == 1 => {
                let elapsed = now - *started.get_or_insert(now);
                let mut event = 0;
                if *cues & 1 == 0 {
                    event |= 1;
                }
                if revealed.is_none() && elapsed > 2500. {
                    *revealed = Some(now);
                    event |= 2;
                }
                *cues |= event;
                vec![
                    elapsed,
                    revealed.is_some() as u8 as f64,
                    event as f64,
                    revealed.is_some_and(|at| now - at > 3000.) as u8 as f64,
                    revealed.unwrap_or(now),
                ]
            }
            State::Ready {
                started,
                playing,
                lead,
                active,
                exit,
            } if v.len() == 1 => {
                let elapsed = now - *started.get_or_insert(now);
                let visible = elapsed > *lead && elapsed <= *lead + *active;
                let cue = visible && !*playing;
                if visible {
                    *playing = true;
                }
                vec![
                    elapsed,
                    visible as u8 as f64,
                    cue as u8 as f64,
                    (elapsed > *lead + *active + *exit) as u8 as f64,
                ]
            }
            State::Flag { draw, countdown } if v.len() == 8 => {
                let [_, offset, start, clock_ready, end, golden, held, picked] = v else {
                    unreachable!()
                };
                let server_time = if *clock_ready == 1. {
                    now + offset
                } else {
                    start.max(0.)
                };
                let elapsed = if *start < 0. || *clock_ready == 0. {
                    0.
                } else {
                    (server_time - start).max(0.)
                };
                let remaining = if *end >= 0. || *golden >= 0. {
                    0.
                } else {
                    (REGULATION_MS - elapsed).max(0.)
                };
                let hold_clock = if *start < 0. {
                    server_time
                } else {
                    regulation_clock(*start, server_time)
                };
                let mut cue = 0.;
                let mut cue_at = 0.;
                if *golden >= 0. && *clock_ready == 1. {
                    let local_start = golden - offset;
                    let draw_start = local_start - FLAG_GRID_LEAD_MS;
                    let countdown_start = local_start - FLAG_COUNTDOWN_MS;
                    if now >= draw_start && now < countdown_start && *draw != Some(*golden) {
                        *draw = Some(*golden);
                        cue = 1.;
                        cue_at = draw_start;
                    } else if now >= countdown_start
                        && now < local_start
                        && *countdown != Some(*golden)
                    {
                        *countdown = Some(*golden);
                        cue = 2.;
                        cue_at = countdown_start;
                    }
                }
                vec![
                    remaining,
                    u8::from(remaining <= 10_000. && *golden < 0.) as f64,
                    hold_ms(*held, hold_clock, (*picked >= 0.).then_some(*picked)),
                    u8::from(*golden >= 0.) as f64,
                    alternating_frame(elapsed, 150.),
                    cue,
                    cue_at,
                ]
            }
            _ => return Err("Invalid page presentation sample".into()),
        };
        self.last = Some(now);
        Ok(result)
    }
}
fn execute(world: &mut World, op: u32, v: &[f64]) -> Result<Vec<f64>> {
    if v.len() > 16 || v.iter().any(|n| !n.is_finite()) {
        return Err("Invalid page presentation packet".into());
    }
    world.init_resource::<Owners>();
    let mut owners = world.resource_mut::<Owners>();
    if op == 19 {
        if owners.entries.len() >= 1024 {
            return Err("Page presentation owner budget".into());
        }
        let owner = Owner::create(v)?;
        let id = owners
            .next
            .checked_add(1)
            .ok_or("Page presentation handle overflow")?;
        owners.next = id;
        owners.entries.insert(id, owner);
        return Ok(vec![id as f64]);
    }
    if op == 23 && v.is_empty() {
        return Ok(vec![owners.entries.len() as f64]);
    }
    let id = integer(*v.first().ok_or("Missing page presentation owner")?)?;
    if !owners.entries.contains_key(&id) {
        return Err("Stale page presentation owner".into());
    }
    match op {
        20 => {
            owners.entries.get_mut(&id).unwrap().input(&v[1..])?;
            Ok(vec![])
        }
        21 => owners.entries.get_mut(&id).unwrap().sample(&v[1..]),
        22 if v.len() == 1 => {
            owners.entries.remove(&id);
            Ok(vec![])
        }
        _ => Err("Unknown page presentation operation".into()),
    }
}
pub(super) fn command(
    world: &mut World,
    op: u32,
    v: &[f64],
) -> std::result::Result<Vec<f64>, RuntimeError> {
    execute(world, op, v).map_err(|error| RuntimeError::message(&error))
}

#[cfg(test)]
mod page_presentation_tests {
    use super::*;
    #[test]
    fn tournament_cues_are_once_and_disposed_owner_rejects_stale_samples() {
        let mut world = World::new();
        let id = execute(&mut world, 19, &[1., 0., 19.]).unwrap()[0];
        assert_eq!(execute(&mut world, 21, &[id, 100.]).unwrap()[5], 0.);
        assert_eq!(execute(&mut world, 21, &[id, 1100.]).unwrap()[5], 1.);
        assert_eq!(execute(&mut world, 21, &[id, 1100.]).unwrap()[5], 0.);
        assert_eq!(execute(&mut world, 21, &[id, 5600.]).unwrap()[5], 2.);
        assert_eq!(execute(&mut world, 21, &[id, 8300.]).unwrap()[5], 4.);
        assert_eq!(execute(&mut world, 21, &[id, 9601.]).unwrap()[7], 1.);
        execute(&mut world, 20, &[id, 2.]).unwrap();
        assert_eq!(execute(&mut world, 21, &[id, 1.]).unwrap()[0], 0.);
        execute(&mut world, 22, &[id]).unwrap();
        assert!(execute(&mut world, 21, &[id, 2.]).is_err());
        assert_eq!(execute(&mut world, 23, &[]).unwrap(), vec![0.]);
    }
    #[test]
    fn orbit_releases_to_origin_and_card_hover_resets_original_rotation() {
        let mut orbit = Owner::create(&[0., 0., 0., 0., 0., 1., 4.]).unwrap();
        orbit.input(&[0., 20.]).unwrap();
        assert!(orbit.sample(&[0.]).unwrap()[0] < 0.);
        orbit.input(&[1.]).unwrap();
        for i in 0..100 {
            orbit.sample(&[i as f64 * 16.]).unwrap();
        }
        assert_eq!(orbit.sample(&[1600.]).unwrap(), vec![0., 0., 0., 1., 4.]);
        assert!(orbit.sample(&[100.]).is_err());
        let mut card = Owner::create(&[2., 0., 0., 0., 1.]).unwrap();
        card.sample(&[0., 1.]).unwrap();
        let quarter = card.sample(&[2500., 1.]).unwrap();
        assert!((2. * quarter[1] * quarter[3] - 1.).abs() < 1e-6);
        assert!((1. - 2. * quarter[1] * quarter[1]).abs() < 1e-6);
        assert_eq!(card.sample(&[2500., 1.]).unwrap(), quarter);
        assert_eq!(card.sample(&[2501., 0.]).unwrap(), vec![0., 0., 0., 1.]);
        let reentry = card.sample(&[2517., 1.]).unwrap();
        assert!(reentry[1] > 0. && reentry[1] < 0.01);
        assert!(card.sample(&[f64::NAN, 1.]).is_err());
    }
    #[test]
    fn ready_scene_keeps_strict_lead_hold_and_exit_and_resets_for_second_entry() {
        let mut ready = Owner::create(&[4., 500., 4000., 500.]).unwrap();
        ready.sample(&[0.]).unwrap();
        assert_eq!(ready.sample(&[500.]).unwrap()[1], 0.);
        assert_eq!(ready.sample(&[501.]).unwrap()[2], 1.);
        assert_eq!(ready.sample(&[501.]).unwrap()[2], 0.);
        assert_eq!(ready.sample(&[4500.]).unwrap()[1], 1.);
        assert_eq!(ready.sample(&[4501.]).unwrap()[1], 0.);
        assert_eq!(ready.sample(&[5000.]).unwrap()[3], 0.);
        assert_eq!(ready.sample(&[5001.]).unwrap()[3], 1.);
        ready.input(&[2.]).unwrap();
        ready.sample(&[1.]).unwrap();
        assert_eq!(ready.sample(&[502.]).unwrap()[2], 1.);
    }
    #[test]
    fn rp_reveal_and_audio_are_once_with_strict_elapsed_gates() {
        let mut rp = Owner::create(&[3.]).unwrap();
        assert_eq!(rp.sample(&[0.]).unwrap()[2], 1.);
        assert_eq!(rp.sample(&[2500.]).unwrap()[1], 0.);
        assert_eq!(rp.sample(&[2501.]).unwrap()[2], 2.);
        assert_eq!(rp.sample(&[2501.]).unwrap()[2], 0.);
        assert_eq!(rp.sample(&[5501.]).unwrap()[3], 0.);
        assert_eq!(rp.sample(&[5502.]).unwrap()[3], 1.);
    }
    #[test]
    fn flag_display_uses_authoritative_time_and_emits_each_golden_cue_once() {
        let mut flag = Owner::create(&[5.]).unwrap();
        let snapshot = |now, ready, golden| [now, 1000., 2000., ready, -1., golden, 500., 2000.];
        assert_eq!(
            flag.sample(&snapshot(1000., 0., -1.)).unwrap()[..4],
            [180000., 0., 500., 0.]
        );
        assert_eq!(flag.sample(&snapshot(1999., 1., 8000.)).unwrap()[5], 0.);
        assert_eq!(
            flag.sample(&snapshot(2000., 1., 8000.)).unwrap()[5..],
            [1., 2000.]
        );
        assert_eq!(flag.sample(&snapshot(3000., 1., 8000.)).unwrap()[5], 0.);
        assert_eq!(
            flag.sample(&snapshot(4000., 1., 8000.)).unwrap()[5..],
            [2., 4000.]
        );
        assert_eq!(flag.sample(&snapshot(4500., 1., 8000.)).unwrap()[5], 0.);
        assert_eq!(
            flag.sample(&snapshot(172000., 1., -1.)).unwrap()[..3],
            [9000., 1., 171500.]
        );
    }
}

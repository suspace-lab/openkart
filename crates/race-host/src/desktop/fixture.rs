//! Scripted motion and effect tests. Only built for the dedicated fixture entry.
use super::*;
use crate::{host::TimedInputEdge, session::live::ACTION_SLOTS, TICK_MS};
fn parse_capture_range(value: &str) -> Option<(u32, u32)> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let (start, end) = value
        .split_once(':')
        .map_or((value, ""), |(start, end)| (start, end));
    let start = start.trim().parse::<u32>().ok()?;
    let end = if end.trim().is_empty() {
        u32::MAX
    } else {
        end.trim().parse::<u32>().ok()?
    };
    Some((start, end))
}

pub(super) fn advance(
    session: &mut NativeSession<BevyRenderer>,
    clock: &mut SimulationClock,
    world: &mut WorldScene,
    client: &mut Client<'_>,
    race: &mut Race,
    metrics: ViewportMetrics,
) -> Result<u32, String> {
    let ranges = |name| {
        std::env::var(name)
            .unwrap_or_default()
            .split(',')
            .filter_map(parse_capture_range)
            .collect::<Vec<_>>()
    };
    let ticks = std::env::var("OPENKART_CAPTURE_TICKS")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| *n > 0)
        .ok_or("Missing fixture tick count")?;
    let inputs = [
        "LEFT", "RIGHT", "FORWARD", "REVERSE", "DRIFT", "BOOST", "REORDER", "INSTANT",
    ]
    .map(|name| ranges(format!("OPENKART_CAPTURE_{name}")));
    let draw = ranges("OPENKART_CAPTURE_DRAW".to_string());
    let reset_tick = ranges("OPENKART_CAPTURE_RESET".to_string())
        .first()
        .map(|r| r.0);
    let finish_tick = ranges("OPENKART_CAPTURE_FINISH".to_string())
        .first()
        .map(|r| r.0);
    let mut state = [false; 8];
    for tick in 1..=ticks {
        let sim_ms = clock.step_fixed(f64::from(TICK_MS));
        let active = |ranges: &[(u32, u32)]| {
            ranges
                .iter()
                .any(|&(start, end)| tick >= start && tick < end)
        };
        let mut edges = Vec::new();
        for (i, &action) in ACTION_SLOTS.iter().enumerate() {
            let down = active(&inputs[i]);
            if state[i] != down {
                edges.push(TimedInputEdge {
                    action,
                    down,
                    event_at_ms: sim_ms,
                });
                state[i] = down;
            }
        }
        let previous_slots = session.last.slots;
        let was_finished = session.last.finished;
        if finish_tick == Some(tick) {
            // Start the capture immediately after the last route gate.
            // The real lifecycle still owns the result and rider motion.
            session
                .engine
                .simulation_write(session.session, 3, 6, 0, 1, &[f64::from(race.laps) + 1.])
                .map_err(|err| err.to_string())?;
            eprintln!("capture finish fixture tick={tick} injects final route progress");
        }
        session.advance_timed(sim_ms, &edges)?;
        if let Some(m) = &mut race.story {
            let ended = m.update(session)?;
            world.update_story(
                &mut session.engine,
                session.story_fleet,
                m.items.as_mut(),
                session.last.elapsed_ms as u32,
                session.last.time_ms as u32,
            )?;
            if ended {
                return Ok(tick);
            }
        }
        let impact = session.audio_frame(race.laps, false, false);
        let reset = reset_tick == Some(tick);
        if reset {
            session.request_reset(sim_ms)?;
        }
        if tick < ticks
            && (tick % 30 == 0
                || active(&draw)
                || previous_slots != session.last.slots
                || !edges.is_empty()
                || impact.collision > 15.
                || impact.steering_collision > 15.
                || (!was_finished && session.last.finished)
                || reset)
        {
            world
                .draw(
                    &mut session.engine,
                    client,
                    &session.last,
                    0.,
                    race.laps,
                    metrics,
                    (false, None),
                )
                .map_err(|e| e.to_string())?;
            let (motion, face) = world.rider_motion(&mut session.engine)?;
            eprintln!(
                        "capture checkpoint tick={tick} phase={} boost={} speed={:.1} section={} slots={:?} reset={reset} rider_motion={motion} rider_face={face} finished={} raw_ms={sim_ms} race_ms={}",
                        session.last.phase,
                        session.last.booster_state,
                        session.last.speed_kmh,
                        session.last.section,
                        session.last.slots,
                        session.last.finished,
                        session.last.time_ms
                    );
            eprintln!(
                "capture race vehicle tick={tick} boost={} {}",
                session.last.booster_state,
                world.race_vehicle_evidence(&session.engine)?
            );
        }
    }
    Ok(ticks)
}

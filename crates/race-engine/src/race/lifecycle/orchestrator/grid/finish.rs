use openkart_simulation::race_driver::GatePass;

/// Race-local ID packs the zero-based input step and ordered event ordinal.
/// The published slot resolves to a participant and vehicle through the roster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateEvent {
    pub id: u64,
    pub step: u32,
    pub slot: u8,
    pub pass: GatePass,
    pub rank: Option<u8>,
}

pub(super) fn collect(
    events: &mut Vec<GateEvent>,
    step: u32,
    slot: u8,
    passes: &[GatePass],
    finished: bool,
) -> Result<(), &'static str> {
    // The lifecycle may reject a transient final crossing (e.g. backing
    // through it in another input segment). Only its accepted finish ranks.
    let final_index = if finished {
        Some(
            passes
                .iter()
                .rposition(|p| p.finish)
                .ok_or("Finish without an accepted gate")?,
        )
    } else {
        None
    };
    for (index, mut pass) in passes.iter().copied().enumerate() {
        pass.finish = Some(index) == final_index;
        events.push(GateEvent {
            id: 0,
            step,
            slot,
            pass,
            rank: None,
        });
        if pass.finish {
            break;
        }
    }
    Ok(())
}

pub(super) fn rank(events: &mut [GateEvent], finishers: &mut Vec<GateEvent>) {
    events.sort_by(|a, b| {
        a.step
            .cmp(&b.step)
            .then_with(|| a.pass.time_ms().total_cmp(&b.pass.time_ms()))
            .then_with(|| a.slot.cmp(&b.slot))
    });
    for (ordinal, event) in events.iter_mut().enumerate() {
        event.id = (u64::from(event.step) << 32) | ordinal as u64;
        if event.pass.finish && !finishers.iter().any(|prior| prior.slot == event.slot) {
            event.rank = Some(finishers.len() as u8 + 1);
            finishers.push(*event);
        }
    }
}

#[cfg(test)]
mod m1_finish {
    use super::*;
    fn pass(t0: f64, t1: f64, fraction: f64) -> GatePass {
        GatePass {
            gate: 12,
            lap: 3,
            t0,
            t1,
            fraction,
            finish: true,
        }
    }
    #[test]
    fn later_grid_slot_can_win_and_exact_ties_use_published_slot() {
        let run = |order: [u8; 3]| {
            let mut events = Vec::new();
            let mut finishers = Vec::new();
            for slot in order {
                let hit = match slot {
                    1 => pass(108., 116., 0.5),
                    3 => pass(100., 116., 0.25),
                    _ => pass(100., 108., 0.5),
                };
                collect(&mut events, 77, slot, &[hit], true).unwrap();
            }
            rank(&mut events, &mut finishers);
            assert_eq!(finishers, events);
            assert_eq!(events.iter().map(|e| e.slot).collect::<Vec<_>>(), [3, 7, 1]);
            for (i, event) in events.iter().enumerate() {
                assert_eq!(event.id, (77 << 32) + i as u64);
                assert_eq!(event.rank, Some(i as u8 + 1));
            }
            events
        };
        assert_eq!(run([1, 3, 7]), run([7, 3, 1]));
        assert_eq!(run([3, 7, 1]), run([1, 3, 7]));
    }
    #[test]
    fn segmented_crossings_only_rank_the_confirmed_finish_once() {
        let mut events = vec![];
        let mut finishers = vec![];
        assert!(collect(&mut events, 3, 2, &[], true).is_err());
        assert!(events.is_empty());
        let passes = [pass(0., 4., 0.75), pass(8., 16., 0.25)];
        collect(&mut events, 4, 2, &passes, false).unwrap();
        rank(&mut events, &mut finishers);
        assert!(finishers.is_empty());
        events.clear();
        collect(&mut events, 5, 2, &passes, true).unwrap();
        rank(&mut events, &mut finishers);
        assert_eq!(finishers[0].pass.time_ms(), 10.);
        assert_eq!(events[0].rank, None);
        events.clear();
        collect(&mut events, 6, 2, &passes, true).unwrap();
        rank(&mut events, &mut finishers);
        assert_eq!(finishers.len(), 1);
    }
}

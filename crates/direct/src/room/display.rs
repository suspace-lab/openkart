//! Optional local keyboard/display adapter. Simulation never waits for stdin.
use super::*;
use std::sync::mpsc;

/// A checkpoint request is a momentary action, not a ninth held key.
pub(super) enum Transition {
    Held(u8),
    Reset,
}

pub(super) struct Display {
    keys: Option<mpsc::Receiver<Transition>>,
    action: Action,
    pub(super) output: Option<native::FrameSink>,
    pub(super) steering: Option<f32>,
    grid: Option<Authority>,
    held: [u8; 8],
    guesses: BTreeMap<u32, [f64; 3]>,
}

impl Display {
    pub fn new(p: &PreparedRace, grid: Authority, keyboard: bool) -> Outcome<Self> {
        println!(
            "course={}",
            serde_json::to_string(&p.course_lines().ok_or("missing course")?)?
        );
        let keys = keyboard.then(|| {
            let (tx, rx) = mpsc::sync_channel(64);
            std::thread::spawn(move || {
                for line in std::io::stdin().lines() {
                    let Ok(mask) = line.unwrap_or_default().parse::<u8>() else {
                        break;
                    };
                    if tx.send(Transition::Held(mask)).is_err() {
                        break;
                    }
                }
            });
            rx
        });
        Self::open(grid, keys, None)
    }
    pub fn native(grid: Authority, output: native::Output) -> Outcome<Self> {
        let count = grid.manifest().roster.entries().len();
        let boxes = grid.items().map(|items| items.ready.len());
        let teams = grid.manifest().roster.teams().map(<[u8]>::to_vec);
        Self::open(
            grid,
            Some(output.keys),
            Some(native::FrameSink::new(output.frames, count, boxes, teams)),
        )
    }
    fn open(
        mut grid: Authority,
        keys: Option<mpsc::Receiver<Transition>>,
        output: Option<native::FrameSink>,
    ) -> Outcome<Self> {
        let m = grid.manifest().clone();
        let race = m.roster.race();
        grid.begin_loading(0)?;
        for e in m.roster.entries() {
            grid.loaded(0, race, e.participant, &m)?;
        }
        Ok(Self {
            output,
            keys,
            action: Action::default(),
            steering: None,
            grid: Some(grid),
            held: [0; 8],
            guesses: BTreeMap::new(),
        })
    }

    pub fn control(
        &mut self,
        bot: Action,
        previous: Action,
        live: bool,
    ) -> Outcome<(Action, Controls)> {
        let mut buf = [InputEdge::default(); 8];
        let Some(keys) = &self.keys else {
            return Ok((
                bot,
                Controls::from_edges(bot, bot.edges(previous, &mut buf))?,
            ));
        };
        // Consume at most one full key transition per generated step so a
        // press and release between display refreshes cannot cancel out.
        if live {
            match keys.try_recv() {
                Ok(Transition::Reset) => {
                    let mut edges = self.action.edges(previous, &mut buf).to_vec();
                    edges.extend([true, false].map(|down| InputEdge {
                        action: action::RESET,
                        down,
                    }));
                    return Ok((self.action, Controls::from_edges(self.action, &edges)?));
                }
                Ok(Transition::Held(mask)) => {
                    self.action = Action::from_mask(mask);
                    if self.output.is_none() {
                        println!("key={mask}");
                    }
                }
                Err(mpsc::TryRecvError::Empty) => (),
                Err(mpsc::TryRecvError::Disconnected) => return Err("keyboard disconnected".into()),
            }
        }
        Ok((
            self.action,
            Controls::from_edges(self.action, self.action.edges(previous, &mut buf))?,
        ))
    }

    fn apply(&mut self, step: u32, reloading: u8, commands: &[Option<Controls>]) -> Outcome<()> {
        let Some(a) = self.grid.as_mut() else {
            return Ok(());
        };
        let m = a.manifest();
        let race = m.roster.race();
        if a.steps() != step || m.roster.entries().len() != commands.len() {
            return Err("prediction history gap".into());
        }
        let mut inputs = vec![];
        for (i, c) in commands.iter().enumerate() {
            if let Some(c) = c {
                inputs.push(c.input(
                    race,
                    m.roster.entries()[i].participant,
                    step,
                    self.held[i],
                )?);
            }
        }
        for (i, row) in a
            .advance_reconnecting(race, u64::from(step) + 1, &inputs, reloading)?
            .iter()
            .enumerate()
        {
            self.held[i] = row.held;
        }
        Ok(())
    }

    pub fn applied(&mut self, seat: u8, step: u32, reloading: u8, commands: &[Option<Controls>]) {
        // A tap may start and end between two snapshots. For the keyboard
        // diagnostic, report the room's accepted changes before local replay.
        if self.keys.is_some() && self.output.is_none() && seat != 0 {
            if let Some(Some(c)) = commands.get(usize::from(seat - 1)) {
                // A repeated hold can restore a timed-out input. Only an
                // actual edge in the accepted command confirms a key event.
                if !c.1.is_empty() {
                    println!("accepted={}", c.0);
                }
            }
        }
        if let Err(e) = self.apply(step, reloading, commands) {
            self.disable(&e.to_string());
        }
    }

    fn disable(&mut self, reason: &str) {
        if self.grid.take().is_some() {
            eprintln!("using authoritative display: {reason}");
        }
        if let Some(output) = &mut self.output {
            output.clear_forecast();
        }
        self.guesses.clear();
        self.steering = None;
    }

    pub fn baseline(&mut self, s: &NetworkSnapshot, seat: u8) -> Outcome<()> {
        if let Some(output) = &mut self.output {
            output.baseline(s, seat)?;
        } else {
            println!("view={}", serde_json::to_string(s)?);
        }
        if seat == 0 {
            return Ok(());
        }
        let i = usize::from(seat - 1);
        if let Some(pos) = self.guesses.remove(&s.end) {
            let d = pos
                .iter()
                .zip(s.state.position)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
                .sqrt();
            if self.output.is_none() {
                println!("correction={d}");
            }
        }
        self.guesses.retain(|&end, _| end > s.end);
        if let Some(a) = &self.grid {
            if a.steps() != s.end
                || State::from(&a.frames()[i]) != s.state
                || s.frames
                    .get(i)
                    .is_some_and(|frame| frame.small_boost_ready != a.frames()[i].small_boost_ready)
                || s.frames.iter().zip(a.frames()).any(|(remote, local)| {
                    remote.draft != local.draft
                        || TeamNitroState::for_frame(remote) != TeamNitroState::for_frame(local)
                })
                || s.world.as_ref() != Some(&World::capture(a))
            {
                self.disable("baseline mismatch or late join");
            }
        }
        Ok(())
    }

    pub fn forecast(&mut self, driver: &FollowDriver, seat: u8) -> Outcome<()> {
        let Some(a) = self.grid.as_mut() else {
            return Ok(());
        };
        let id = ParticipantId(seat.into());
        if a.phase() == Phase::Settling || a.is_dnf(id)? || a.steps() >= driver.next {
            return Ok(());
        }
        let start = a.steps();
        let mut prior = self.held[usize::from(seat - 1)];
        let mut inputs = vec![];
        for t in start..driver.next {
            // Forecast held controls for opponents and replay all local
            // commands, including steps older than the four-packet window.
            let mut row = vec![];
            for (i, entry) in a.manifest().roster.entries().iter().enumerate() {
                if a.is_dnf(entry.participant)? {
                    continue;
                }
                let local = entry.participant == id;
                let before = if local { prior } else { self.held[i] };
                let hold = Controls(before, vec![]);
                let c = if local {
                    driver.pending.get(&t).unwrap_or(&hold)
                } else {
                    &hold
                };
                row.push(c.input(a.manifest().roster.race(), entry.participant, t, before)?);
                if local {
                    prior = c.0;
                }
            }
            inputs.push(row);
        }
        match a.forecast(&inputs, id) {
            Ok((frames, target)) => {
                self.steering = target;
                for (i, f) in frames.iter().enumerate() {
                    self.guesses.insert(start + i as u32 + 1, f.position);
                }
                if let Some(f) = frames.last() {
                    if let Some(output) = &mut self.output {
                        output.forecast(seat, driver.next, &frames);
                    } else {
                        println!("pose={}", serde_json::to_string(&(f.position, f.forward))?);
                    }
                }
            }
            Err(e) => self.disable(&e),
        }
        Ok(())
    }
}

#[test]
fn reset_tap_survives_a_lost_packet_without_changing_held_controls() -> Outcome<()> {
    let race = RaceId(7);
    let id = ParticipantId(1);
    let roster = Roster::new(
        race,
        vec![Entry {
            participant: id,
            vehicle: VehicleId(1),
            slot: 0,
        }],
    )?;
    let mut seat = Seat::new(&roster, id, POLICY)?;
    let (tx, keys) = mpsc::sync_channel(4);
    let mut display = Display {
        keys: Some(keys),
        action: Action::default(),
        output: None,
        steering: None,
        grid: None,
        held: [0; 8],
        guesses: BTreeMap::new(),
    };
    let mut driver = FollowDriver::default();
    assert!(tx.try_send(Transition::Held(1)).is_ok());
    assert!(tx.try_send(Transition::Reset).is_ok());
    assert!(driver.update(0, 0, 2, 0., false, Some(&mut display))?);
    let lost = driver.commands.packet(race, id.0)?;
    assert!(driver.update(0, 0, 3, 0., false, Some(&mut display))?);
    let retry = driver.commands.packet(race, id.0)?;
    assert!(seat.receive(&retry));
    assert!(!seat.receive(&retry));
    assert!(!seat.receive(&lost));
    let mut taps = Vec::new();
    for step in 0..3 {
        let row = seat.due()?.unwrap();
        assert_eq!(row.held, 1);
        for edge in &row.frame().edges {
            if edge.action as u32 == action::RESET {
                taps.push((step, edge.down != 0.));
            }
        }
        seat.commit();
    }
    assert_eq!(taps, [(1, true), (1, false)]);
    assert!(!seat.receive(&lost));
    Ok(())
}

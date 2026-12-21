//! A dedicated CPU world. The original race entity owns the only driving claim,
//! clock sample and frame transaction. Additional cars only own personal state.
use super::*;
use crate::{engine_frame::Frame, RolloutFrame};
use bevy::ecs::system::SystemState;
use openkart_simulation::race_driver::GridCourse;
use std::time::{Duration, Instant};

type Access = SystemState<(
    core::KernelParams<'static, 'static>,
    Query<'static, 'static, (&'static mut Lifecycle, &'static mut Frame)>,
)>;

use crate::race_multiplayer::pairs::grid as contact;
pub use contact::ContactEvent;
mod checkpoint;
pub use checkpoint::GridCheckpoint;
mod finish;
pub use finish::GateEvent;

pub struct StaticGrid {
    contacts: Option<Vec<ContactEvent>>,
    grid_slots: Vec<u8>,
    events: Vec<GateEvent>,
    finishers: Vec<GateEvent>,
    world: World,
    owner: Entity,
    access: Access,
    primary: core::VehicleBinding,
    peers: Vec<(core::VehicleBinding, Lifecycle)>,
    slots: usize,
    frames: Vec<RolloutFrame>,
    staging: Vec<RolloutFrame>,
    failed: bool,
    request: u32,
    physics: Duration,
    scene: Option<(u32, u32, [f64; 36])>,
    course: Option<GridCourse>,
    before: [[f64; 3]; 8],
    #[cfg(feature = "test-fixtures")]
    pub samples: [u32; 3],
    #[cfg(feature = "test-fixtures")]
    pub observed_samples: [[u32; 3]; 8],
}

fn grid_pairs(before: &[[f64; 3]]) -> impl Iterator<Item = (usize, usize, [f64; 3])> + '_ {
    (0..before.len()).flat_map(move |i| {
        (i + 1..before.len())
            .map(move |j| (i, j, std::array::from_fn(|k| before[j][k] - before[i][k])))
    })
}

#[test]
fn m1_course_frozen_pairs_are_unique_and_in_slot_order() {
    let poses: [_; 8] = std::array::from_fn(|i| [i as f64, 0., 0.]);
    let pairs = grid_pairs(&poses).collect::<Vec<_>>();
    assert_eq!(pairs.len(), 28);
    let mut count = 0;
    for i in 0..8 {
        for j in i + 1..8 {
            assert_eq!(pairs[count], (i, j, [(j - i) as f64, 0., 0.]));
            count += 1;
        }
    }
}

impl StaticGrid {
    pub(crate) fn new(
        mut world: World,
        session: u32,
        race: u32,
        positions: &[[f64; 3]],
        grid_slots: &[u8],
        scene: Option<(u32, [f64; 36])>,
    ) -> Result<Self, RuntimeError> {
        if grid_slots.len() != positions.len() + 1 || grid_slots.windows(2).any(|p| p[0] >= p[1]) {
            return Err(error("Invalid published grid order"));
        }
        let owner = validate_frame_owner(&world, session, race)?;
        let slots = crate::race_frame::training_slots(&world, session, race, 0)?;
        let life = world
            .get::<Lifecycle>(owner)
            .ok_or("Missing grid lifecycle")?;
        if !life.is_ordinary_solo()
            || life.recording.is_some()
            || life.ai.is_some()
            || life.warp.is_some()
            || life.clock.origin.is_some()
            || life.clock.word(0) != 0
            || world.get::<DrivingClaim>(owner).is_none()
        {
            return Err(error("Expected a fresh ordinary driving owner"));
        }
        let clock = life.clock.clone();
        let template = life.driver.as_ref().ok_or("Missing grid driver")?.clone();
        if template.needs_course_scene() && scene.is_none() {
            return Err(error("Missing grid course scene"));
        }
        let primary = core::with_kernel(&mut world, |k| k.primary_vehicle())?;
        let peers = template
            .fork_grid(&mut world, positions)?
            .into_iter()
            .map(|(binding, driver)| {
                let mut life = Lifecycle::new(None, true);
                life.clock = clock.clone();
                life.driver = Some(driver);
                (binding, life)
            })
            .collect();
        let mut course = if !positions.is_empty() && scene.is_some() {
            let mut first = world
                .get_mut::<Lifecycle>(owner)
                .ok_or("Missing grid owner")?;
            Some(GridCourse::take(
                first.driver.as_mut().ok_or("Missing grid driver")?,
                positions.len() + 1,
            ))
        } else {
            None
        };
        if let Some(course) = &mut course {
            course.bind(&mut world)?;
        }
        let access = SystemState::new(&mut world);
        Ok(Self {
            contacts: None,
            grid_slots: grid_slots.to_vec(),
            events: Vec::new(),
            finishers: Vec::with_capacity(grid_slots.len()),
            world,
            owner,
            access,
            primary,
            peers,
            slots,
            frames: vec![RolloutFrame::default(); positions.len() + 1],
            staging: vec![RolloutFrame::default(); positions.len() + 1],
            request: 0,
            failed: false,
            physics: Duration::ZERO,
            course,
            scene: scene.map(|(id, data)| (session, id, data)),
            before: [[0.; 3]; 8],
            #[cfg(feature = "test-fixtures")]
            samples: [0; 3],
            #[cfg(feature = "test-fixtures")]
            observed_samples: [[0; 3]; 8],
        })
    }

    pub fn sample_ahead<const N: usize>(
        &mut self,
        index: usize,
        distances: [f64; N],
    ) -> core::Result<[Option<[f64; 3]>; N]> {
        use openkart_simulation::app_runtime::Kernel;
        if self.failed || index >= self.frames.len() {
            return Err("Unavailable grid car");
        }
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|route| {
            let mut points = [None; N];
            for (point, distance) in points.iter_mut().zip(distances) {
                if !distance.is_finite() || distance < 0. {
                    return Err("Invalid lookahead distance");
                }
                *point = route
                    .sample_ahead(index as u32, distance, 0)?
                    .map(|p| [p[0], p[1], p[2]]);
            }
            Ok(points)
        })
    }

    /// Stable non-destructive broad phase over the last step's frozen poses.
    /// No collision response is applied in ghost racing.
    pub fn pairs(&self) -> impl Iterator<Item = (usize, usize, [f64; 3])> + '_ {
        let n = if self.request == 0 {
            0
        } else {
            self.frames.len()
        };
        grid_pairs(&self.before[..n])
    }

    /// Events of the last committed frame, in authoritative order.
    pub fn gate_events(&self) -> &[GateEvent] {
        &self.events
    }
    pub fn car_contact_enabled(&self) -> bool {
        self.contacts.is_some()
    }
    pub fn enable_car_contact(&mut self) -> core::Result<()> {
        if self.failed || self.request != 0 {
            return Err("Contact policy requires a fresh grid");
        }
        self.contacts = Some(Vec::new());
        Ok(())
    }
    pub fn contact_events(&self) -> &[ContactEvent] {
        self.contacts.as_deref().unwrap_or_default()
    }
    pub fn finishers(&self) -> &[GateEvent] {
        &self.finishers
    }
    pub fn all_finished(&self) -> bool {
        self.finishers.len() == self.grid_slots.len()
    }

    pub fn expired_events(&self) -> &[u32] {
        self.course.as_ref().map_or(&[], GridCourse::expired)
    }

    pub fn physics_time(&self) -> Duration {
        self.physics
    }

    pub fn frames(&self) -> &[RolloutFrame] {
        &self.frames
    }

    pub fn revision(&self) -> crate::engine_frame::Revision {
        self.world.get::<Frame>(self.owner).unwrap().revision()
    }

    /// A control is ordered between steps. It never bumps the world generation.
    pub fn reset(&mut self, index: usize) -> core::Result<bool> {
        if self.failed {
            return Err("Rebuild failed grid");
        }
        if index >= self.frames.len() {
            return Err("Unknown grid car");
        }
        self.failed = true;
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (mut first, _) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        let (binding, life) = if index == 0 {
            (self.primary, &mut *first)
        } else {
            let (binding, life) = &mut self.peers[index - 1];
            (*binding, life)
        };
        let reset = kernel.with_vehicle(binding, |k| {
            let mut actions = vec![];
            let mut driver = life
                .driver
                .as_mut()
                .ok_or("Missing grid car")?
                .with_kernel(k);
            resident::reset(&life.clock, &mut driver, true, &mut actions)?;
            Ok(!actions.is_empty())
        })?;
        self.failed = false;
        Ok(reset)
    }

    /// Input order is already frozen by the host. Any failure after admission
    /// invalidates the whole grid, since physics columns may have changed.
    pub fn advance<'a>(
        &mut self,
        inputs: impl ExactSizeIterator<Item = &'a InputFrame> + Clone,
    ) -> core::Result<()> {
        self.advance_selected(inputs, [true; 8])
    }

    /// Inactive rows are terminal DNFs. Keep the shared clock alive even if
    /// the original driving owner drops out before its peers.
    pub fn advance_selected<'a>(
        &mut self,
        inputs: impl ExactSizeIterator<Item = &'a InputFrame> + Clone,
        active: [bool; 8],
    ) -> core::Result<()> {
        self.advance_interactions(inputs, active, |_, _, _| [false; 8])
    }

    /// Resolve items after pair separation using the same frozen eligibility.
    /// A successful rocket hit halves velocity once, before scene publication.
    pub fn advance_interactions<'a>(
        &mut self,
        inputs: impl ExactSizeIterator<Item = &'a InputFrame> + Clone,
        active: [bool; 8],
        resolve: impl FnOnce(&[RolloutFrame], [bool; 8], usize) -> [bool; 8],
    ) -> core::Result<()> {
        if self.course.is_some() && active[..self.frames.len()].contains(&false) {
            return Err("Inactive actors require static course");
        }
        if self.failed {
            return Err("Rebuild failed grid");
        }
        let now = inputs.clone().next().ok_or("Empty grid input")?.now;
        if inputs.len() != self.frames.len()
            || !now.is_finite()
            || inputs.clone().any(|input| input.now != now)
        {
            return Err("Incomplete or inconsistent grid input");
        }
        let request = self.request.checked_add(1).ok_or("Grid step exhausted")?;
        self.world
            .get_mut::<Frame>(self.owner)
            .ok_or("Missing grid owner")?
            .admit(request)?;
        self.failed = true;
        let start = Instant::now();
        let primary = self
            .world
            .get::<Lifecycle>(self.owner)
            .ok_or("Missing grid owner")?;
        let mut before = [[0.; 3]; 8];
        for (dst, life) in before
            .iter_mut()
            .zip(std::iter::once(primary).chain(self.peers.iter().map(|p| &p.1)))
        {
            *dst = life.driver.as_ref().ok_or("Missing grid car")?.previous;
        }
        if let Some((session, id, packet)) = &mut self.scene {
            packet[2] = now.max(0.);
            packet[32..35].copy_from_slice(&before[0]);
            crate::asset_core_scene::access(&mut self.world, *session, *id, 8, packet)
                .map_err(|_| "Grid scene sample failed")?;
            #[cfg(feature = "test-fixtures")]
            {
                self.samples[0] += 1;
            }
        }
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (mut first, mut transaction) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        let sample = resident::StepTime::sample(&mut first.clock, now)?;
        if let Some(course) = &mut self.course {
            course.sample(&mut kernel, sample.effective)?;
            #[cfg(feature = "test-fixtures")]
            {
                self.samples[1] += 1;
            }
        }
        let cars = std::iter::once((self.primary, &mut *first)).chain(
            self.peers
                .iter_mut()
                .map(|(binding, life)| (*binding, life)),
        );
        let mut events = Vec::new();
        let mut receivers = [false; 8];
        let mut bodies: [Option<contact::Snapshot>; 8] = std::array::from_fn(|_| None);
        for (i, ((((binding, life), input), prior), output)) in cars
            .zip(inputs)
            .zip(&self.frames)
            .zip(&mut self.staging)
            .enumerate()
        {
            if !active[i] {
                *output = *prior;
                continue;
            }
            *output = kernel.with_vehicle(binding, |k| {
                if let Some(course) = &self.course {
                    let driver = life.driver.as_mut().ok_or("Missing grid car")?;
                    course.prepare(k, driver)?;
                    #[cfg(feature = "test-fixtures")]
                    {
                        self.observed_samples[driver.actor as usize] = self.samples;
                    }
                }
                let driver = life.driver.as_ref().ok_or("Missing grid car")?;
                let eligible =
                    prior.finish_ms.is_none() && driver.interaction && driver.reset_phase == 0.;
                let revision = driver.pose_revision;
                let result =
                    resident::advance(life, k, input, Some(&sample), |_, _, _, _, _, _| {
                        Err("Unexpected grid AI")
                    })?;
                let frame =
                    RolloutFrame::project(result, k.observation()?, self.slots, prior.wrong_way);
                let driver = life.driver.as_mut().ok_or("Missing grid car")?;
                if eligible
                    && frame.phase >= 2
                    && !frame.reset_kart_action
                    && driver.interaction
                    && driver.reset_phase == 0.
                    && driver.pose_revision == revision
                {
                    receivers[i] = frame.finish_ms.is_none();
                    if self.contacts.is_some() {
                        bodies[i] = Some(contact::Snapshot::read(
                            &mut driver.with_kernel(k),
                            before[i],
                        )?);
                    }
                }
                Ok(frame)
            })?;
            if prior.finish_ms.is_none() {
                let driver = life.driver.as_ref().ok_or("Missing grid car")?;
                finish::collect(
                    &mut events,
                    request - 1,
                    self.grid_slots[i],
                    driver.gate_passes(),
                    output.finish_ms.is_some(),
                )?;
            }
        }
        if let Some(contacts) = &mut self.contacts {
            let (changes, hits) = contact::solve(
                &bodies[..self.staging.len()],
                &self.grid_slots,
                request - 1,
                events.len(),
            );
            for (i, (binding, life)) in std::iter::once((self.primary, &mut *first))
                .chain(self.peers.iter_mut().map(|(b, l)| (*b, l)))
                .enumerate()
            {
                if bodies[i].is_some() {
                    kernel.with_vehicle(binding, |k| {
                        changes[i].apply(
                            &mut life
                                .driver
                                .as_mut()
                                .ok_or("Missing grid car")?
                                .with_kernel(k),
                            &mut self.staging[i],
                        )
                    })?;
                }
            }
            *contacts = hits;
        }
        let hits = resolve(
            &self.staging,
            receivers,
            events.len() + self.contacts.as_ref().map_or(0, Vec::len),
        );
        for (i, frame) in self.staging.iter_mut().enumerate() {
            if hits[i] && receivers[i] {
                use openkart_simulation::app_runtime::Kernel;
                let binding = if i == 0 {
                    self.primary
                } else {
                    self.peers[i - 1].0
                };
                frame.velocity = frame.velocity.map(|v| v * 0.5);
                kernel.with_vehicle(binding, |k| {
                    k.buffer(1, 0, 0, 3, 3, Some(&frame.velocity))?;
                    Ok(())
                })?;
            }
        }
        if let Some(course) = &mut self.course {
            let mut after = [[0.; 3]; 8];
            let count = self.staging.len();
            for (position, frame) in after.iter_mut().zip(&self.staging) {
                *position = frame.position;
            }
            course.publish(
                &mut kernel,
                core::number_word(sample.effective),
                &before[..count],
                &after[..count],
            )?;
            if course.has_zones() {
                for probe in [false, true] {
                    for (binding, life) in std::iter::once((self.primary, &mut *first))
                        .chain(self.peers.iter_mut().map(|(b, l)| (*b, l)))
                    {
                        kernel.with_vehicle(binding, |k| {
                            course.zones(
                                k,
                                life.driver.as_mut().ok_or("Missing grid car")?,
                                sample.effective,
                                probe,
                            )
                        })?;
                    }
                }
            }
            #[cfg(feature = "test-fixtures")]
            {
                self.samples[2] += 1;
            }
        }
        self.physics = start.elapsed();
        transaction.mark_simulated()?;
        transaction.commit(false)?;
        transaction.finish_host()?;
        self.events = events;
        finish::rank(&mut self.events, &mut self.finishers);
        std::mem::swap(&mut self.frames, &mut self.staging);
        self.before = before;
        self.request = request;
        self.failed = false;
        Ok(())
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    pub fn geometry_fixture(&mut self) -> (Option<u32>, u64) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        let mut query = self.world.query::<&core::physics::Geometry>();
        for geometry in query.iter(&self.world) {
            geometry.active_triangles().hash(&mut hash);
            for word in geometry.obstacle_state().iter().chain(geometry.vertices()) {
                word.to_bits().hash(&mut hash);
            }
        }
        (
            self.course.as_ref().and_then(GridCourse::road_time),
            hash.finish(),
        )
    }
    pub fn course_fixture(&self) -> [usize; 4] {
        self.course.as_ref().unwrap().capabilities()
    }
    pub fn zone_fixture(&self) -> Option<(u32, usize)> {
        self.course.as_ref()?.zone_contact(0)
    }
    /// Simulate a stale binding during the final car's turn.
    pub fn retire_last_fixture_car(&mut self) {
        let binding = self.peers.last().unwrap().0;
        assert!(core::release_vehicle(&mut self.world, binding));
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    pub fn fixture_unverified_finish(&mut self) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|route| {
            let mut state = route.state(0)?;
            state[1] = 99.;
            route.replace_state(0, state)
        })
    }

    pub fn seed_event_fixture(&mut self) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, _) = self.access.get_mut(&mut self.world);
        kernel.route(|track| {
            track.buffer(5, 0, 0, 2, Some(&[0., 0.]))?;
            if track.event(2, 0) != 1 {
                return Err("Missing event");
            }
            Ok(())
        })
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    /// Set up a controlled encounter without altering route progress.
    pub fn contact_fixture(
        &mut self,
        index: usize,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> core::Result<()> {
        use openkart_simulation::app_runtime::Kernel;
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (mut first, _) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        let (binding, life) = if index == 0 {
            (self.primary, &mut *first)
        } else {
            let (binding, life) = &mut self.peers[index - 1];
            (*binding, life)
        };
        kernel.with_vehicle(binding, |k| {
            k.buffer(1, 0, 0, 0, 3, Some(&position))?;
            k.buffer(1, 0, 0, 3, 3, Some(&velocity))?;
            Ok(())
        })?;
        life.driver.as_mut().unwrap().previous = position;
        Ok(())
    }
}

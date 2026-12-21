//! A dedicated CPU world. The original race entity owns the only driving claim,
//! clock sample and frame transaction. Additional cars only own personal state.
use super::*;
use crate::{engine_frame::Frame, RolloutFrame};
use bevy::ecs::system::SystemState;
use std::time::{Duration, Instant};

type Access = SystemState<(
    core::KernelParams<'static, 'static>,
    Query<'static, 'static, (&'static mut Lifecycle, &'static mut Frame)>,
)>;

pub struct StaticGrid {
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
}

impl StaticGrid {
    pub(crate) fn new(
        mut world: World,
        session: u32,
        race: u32,
        positions: &[[f64; 3]],
    ) -> Result<Self, RuntimeError> {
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
        let access = SystemState::new(&mut world);
        Ok(Self {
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
        let (mut kernel, mut owners) = self.access.get_mut(&mut self.world);
        let (mut first, mut transaction) = owners
            .get_mut(self.owner)
            .map_err(|_| "Missing grid owner")?;
        transaction.admit(request)?;
        self.failed = true;
        let start = Instant::now();
        let sample = resident::StepTime::sample(&mut first.clock, now)?;
        let cars = std::iter::once((self.primary, &mut *first)).chain(
            self.peers
                .iter_mut()
                .map(|(binding, life)| (*binding, life)),
        );
        for ((((binding, life), input), prior), output) in
            cars.zip(inputs).zip(&self.frames).zip(&mut self.staging)
        {
            *output = kernel.with_vehicle(binding, |k| {
                let result =
                    resident::advance(life, k, input, Some(&sample), |_, _, _, _, _, _| {
                        Err("Unexpected grid AI")
                    })?;
                Ok(RolloutFrame::project(
                    result,
                    k.observation()?,
                    self.slots,
                    prior.wrong_way,
                ))
            })?;
        }
        self.physics = start.elapsed();
        transaction.mark_simulated()?;
        transaction.commit(false)?;
        transaction.finish_host()?;
        std::mem::swap(&mut self.frames, &mut self.staging);
        self.request = request;
        self.failed = false;
        Ok(())
    }
}

#[cfg(feature = "test-fixtures")]
impl StaticGrid {
    /// Simulate a stale binding during the final car's turn.
    pub fn retire_last_fixture_car(&mut self) {
        let binding = self.peers.last().unwrap().0;
        assert!(core::release_vehicle(&mut self.world, binding));
    }
}

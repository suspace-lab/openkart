//! Same-world course branch. Mutable scratch is overwritten on the next advance.
use super::*;
use crate::race_lifecycle::practice::DrivingState;

#[derive(Clone)]
pub struct GridCheckpoint {
    physics: core::GridPhysics,
    scene: Option<(u32, u32, [f64; 36])>,
    course: Option<GridCourse>,
    drivers: Vec<DrivingState>,
    frame: Frame,
    owner: Entity,
    session: (u32, u32),
    slots: Vec<u8>,
    frames: Vec<RolloutFrame>,
    before: [[f64; 3]; 8],
    contacts: Option<Vec<ContactEvent>>,
    events: Vec<GateEvent>,
    finishers: Vec<GateEvent>,
    elapsed: Duration,
}

impl StaticGrid {
    fn boundary(&self) -> core::Result<&Frame> {
        if self.failed {
            return Err("Checkpoint requires a healthy grid");
        }
        let id = self
            .world
            .get::<RaceIdentity>(self.owner)
            .ok_or("Missing race identity")?;
        if validate_frame_owner(&self.world, id.session, id.handle).ok() != Some(self.owner)
            || self.world.get::<DrivingClaim>(self.owner).is_none()
        {
            return Err("Stale grid claim");
        }
        let frame = self
            .world
            .get::<Frame>(self.owner)
            .ok_or("Missing grid frame")?;
        if !frame.committed() || frame.revision().simulation != self.request {
            return Err("Checkpoint requires a completed grid step");
        }
        let first = self
            .world
            .get::<Lifecycle>(self.owner)
            .ok_or("Missing grid lifecycle")?;
        for (actor, life) in std::iter::once(first)
            .chain(self.peers.iter().map(|p| &p.1))
            .enumerate()
        {
            let driver = life.driver.as_ref().ok_or("Missing grid driver")?;
            if !life.is_ordinary_solo()
                || life.ai.is_some()
                || life.recording.is_some()
                || (driver.needs_course_scene() && self.scene.is_none())
                || driver.actor as usize != actor
            {
                return Err("Incompatible grid driver");
            }
        }
        Ok(frame)
    }

    fn bindings(&self) -> Vec<core::VehicleBinding> {
        std::iter::once(self.primary)
            .chain(self.peers.iter().map(|p| p.0))
            .collect()
    }

    pub fn checkpoint(&self) -> core::Result<GridCheckpoint> {
        let frame = self.boundary()?.clone();
        let id = self.world.get::<RaceIdentity>(self.owner).unwrap();
        let first = self.world.get::<Lifecycle>(self.owner).unwrap();
        let drivers = std::iter::once(first)
            .chain(self.peers.iter().map(|p| &p.1))
            .map(DrivingState::capture)
            .collect::<core::Result<_>>()?;
        Ok(GridCheckpoint {
            physics: core::GridPhysics::capture(&self.world, &self.bindings())?,
            scene: self.scene,
            course: self.course.clone(),
            drivers,
            frame,
            owner: self.owner,
            session: (id.session, id.handle),
            slots: self.grid_slots.clone(),
            frames: self.frames.clone(),
            before: self.before,
            contacts: self.contacts.clone(),
            events: self.events.clone(),
            finishers: self.finishers.clone(),
            elapsed: self.physics,
        })
    }

    pub fn restore(&mut self, saved: &GridCheckpoint) -> core::Result<()> {
        let frame = self.boundary()?;
        let id = self.world.get::<RaceIdentity>(self.owner).unwrap();
        if self.scene.map(|s| (s.0, s.1)) != saved.scene.map(|s| (s.0, s.1))
            || self.course.as_ref().map(GridCourse::capabilities)
                != saved.course.as_ref().map(GridCourse::capabilities)
            || saved.session != (id.session, id.handle)
            || frame.revision().generation != saved.frame.revision().generation
            || self.owner != saved.owner
            || self.grid_slots != saved.slots
            || saved.drivers.len() != self.frames.len()
        {
            return Err("Grid generation or slots changed");
        }
        if self.contacts.is_some() != saved.contacts.is_some() {
            return Err("Grid contact policy changed");
        }
        if let Some(events) = &saved.contacts {
            let mut previous = None;
            for (seq, event) in events.iter().enumerate() {
                let [a, b] = event.slots;
                if event.step.checked_add(1) != Some(saved.frame.revision().simulation)
                    || event.id
                        != ((u64::from(event.step) << 32) | (saved.events.len() + seq) as u64)
                    || a >= b
                    || !saved.slots.contains(&a)
                    || !saved.slots.contains(&b)
                    || previous.is_some_and(|last| last >= event.slots)
                {
                    return Err("Invalid grid contact event");
                }
                previous = Some(event.slots);
            }
        }
        let bindings = self.bindings();
        saved.physics.restore(&mut self.world, &bindings)?;
        // All validation precedes the physics copy. Remaining values are
        // private and cannot change identity while this world is borrowed.
        saved.drivers[0].restore(&mut self.world.get_mut::<Lifecycle>(self.owner).unwrap());
        for ((_, life), driver) in self.peers.iter_mut().zip(&saved.drivers[1..]) {
            driver.restore(life);
        }
        self.world
            .get_mut::<Frame>(self.owner)
            .unwrap()
            .clone_from(&saved.frame);
        self.scene = saved.scene;
        self.course.clone_from(&saved.course);
        self.request = saved.frame.revision().simulation;
        self.frames.clone_from(&saved.frames);
        self.before = saved.before;
        self.contacts.clone_from(&saved.contacts);
        self.events.clone_from(&saved.events);
        self.finishers.clone_from(&saved.finishers);
        self.physics = saved.elapsed;
        Ok(())
    }
}

#[cfg(feature = "test-fixtures")]
impl GridCheckpoint {
    pub fn invalidate_generation(&mut self) {
        self.frame.bump_generation().unwrap();
    }
}

#[cfg(feature = "test-fixtures")]
impl GridCheckpoint {
    pub fn invalidate_contact(&mut self) {
        self.contacts.as_mut().unwrap()[0].id ^= 1;
    }
}

impl GridCheckpoint {
    pub fn finishers(&self) -> &[GateEvent] {
        &self.finishers
    }
    pub fn steps(&self) -> u32 {
        self.frame.revision().simulation
    }
    pub fn event_count(&self) -> usize {
        self.events.len() + self.contacts.as_ref().map_or(0, Vec::len)
    }
}

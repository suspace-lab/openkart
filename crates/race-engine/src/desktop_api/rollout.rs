//! Solo CPU training. Consume the same lifecycle frame as the scheduled
//! renderer, without creating a display revision or encoding HUD/audio data.
use super::HeadlessRaceHost;
use crate::{race_lifecycle as life, race_protocol::InputFrame, RuntimeError};
pub use life::practice::RolloutCheckpoint;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RolloutFrame {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub right: [f64; 3],
    pub forward: [f64; 3],
    pub up: [f64; 3],
    pub slots: [f64; 3],
    pub speed_kmh: f64,
    pub gauge_ratio: f64,
    pub booster_state: u32,
    pub wheel_contact: bool,
    pub drifting: bool,
    pub crashes: u32,
    pub lap: u32,
    pub section: u32,
    pub continuous_distance: f64,
    pub phase: u32,
    pub elapsed_ms: f64,
    pub finish_ms: Option<f64>,
    pub wrong_way: bool,
    pub reset_kart_action: bool,
}

impl HeadlessRaceHost {
    pub fn prepare_rollout(&mut self, course: &mut super::SharedCourse, static_scene: Option<u32>) {
        course.share(&mut self.world);
        if let Some(scene) = static_scene {
            // Static geometry has already been admitted to the physics and
            // route owners. No scene sampling occurs on this path.
            let session = self.world.resource::<crate::simulation::Owner>().generation;
            crate::asset_core_scene::release_bank(&mut self.world, session, scene);
            openkart_simulation::app_runtime::scenes::dispose(&mut self.world, scene);
        }
        self.solo = Some(Box::new(life::orchestrator::native_phase::SoloAccess::new(
            &mut self.world,
        )));
    }
    pub fn restart_rollout(&mut self, session: u32, race: u32) -> Result<(), RuntimeError> {
        let control = crate::race_protocol::ControlFrame::decode(&[3., 0., 0., 0., 0.])?;
        life::orchestrator::control_typed(&mut self.world, session, race, &control)?;
        Ok(())
    }

    pub fn capture_rollout(
        &self,
        session: u32,
        race: u32,
    ) -> Result<RolloutCheckpoint, RuntimeError> {
        RolloutCheckpoint::capture(&self.world, session, race)
    }

    pub fn restore_rollout(
        &mut self,
        session: u32,
        race: u32,
        checkpoint: &RolloutCheckpoint,
    ) -> Result<(), RuntimeError> {
        checkpoint.restore(&mut self.world, session, race)
    }

    /// Only for dedicated training worlds. Do not interleave with presentation.
    pub fn advance_rollout(
        &mut self,
        session: u32,
        race: u32,
        packet: &[f64],
        wrong_way: bool,
    ) -> Result<RolloutFrame, RuntimeError> {
        let input = InputFrame::decode(packet, false)?;
        let frame = self
            .solo
            .as_mut()
            .ok_or("Missing training owner")?
            .advance(&mut self.world, session, race, &input)?;
        let count = crate::race_frame::training_slots(
            &self.world,
            session,
            race,
            frame.driver.route[0] as usize,
        )?;
        Ok(crate::physics_observation::read(
            &mut self.world,
            |physics| Ok(RolloutFrame::project(frame, physics, count, wrong_way)),
        )?)
    }
}

impl RolloutFrame {
    pub(crate) fn project(
        frame: crate::race_protocol::FrameResult,
        physics: openkart_simulation::app_runtime::physics::PhysicsRead<'_>,
        count: usize,
        mut wrong_way: bool,
    ) -> Self {
        let route = frame.driver.route;
        let phase = frame.life[0] as u32;
        let finished = matches!(phase, 3 | 4) || frame.life[3] > 0.;
        let elapsed_ms = frame.elapsed.max(0.);
        let finish_ms = finished.then(|| {
            frame
                .actions
                .iter()
                .find(|a| a[0] == 13.)
                .map_or(elapsed_ms, |a| a[1])
        });
        let reset_kart_action = frame.actions.iter().any(|a| a[0] == 17.);
        for effect in frame.driver.effects {
            if effect[0] == 11. {
                wrong_way = effect[2] == 1.;
            }
        }
        let a = physics.numbers();
        let vector = |i: usize| [a[i], a[i + 1], a[i + 2]];
        let mut slots = [0.; 3];
        slots[..count].copy_from_slice(&a[240..240 + count]);
        let (drifting, crashes) = physics.driving_events();
        Self {
            position: vector(0),
            velocity: vector(3),
            right: vector(9),
            forward: vector(12),
            up: vector(15),
            slots,
            speed_kmh: a[32 + 57].max(0.),
            gauge_ratio: a[223].clamp(0., 1.),
            booster_state: a[32 + 35] as u32,
            wheel_contact: a[222] != 0.,
            drifting,
            crashes,
            lap: (route[1] as u32).max(1).max(frame.life[6] as u32),
            section: route[0] as u32,
            continuous_distance: route[4],
            phase,
            elapsed_ms,
            finish_ms,
            wrong_way: wrong_way && !reset_kart_action && !finished,
            reset_kart_action,
        }
    }
}

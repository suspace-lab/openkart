//! Embedded warp phases borrow the existing Warp owner and
//! mutate the same Driver at its route and post-session seams.
use super::*;
use crate::race_modes::{Warp, WarpAction, WarpFrame, WarpSettings};
#[derive(Clone)]
pub struct SessionWarp {
    pub(crate) state: Warp,
    config: Option<WarpSettings>,
    has_camera: bool,
    hidden: bool,
}
impl SessionWarp {
    pub(super) fn new(state: Warp, config: Option<WarpSettings>, has_camera: bool) -> Self {
        Self {
            state,
            config,
            has_camera,
            hidden: false,
        }
    }
    fn actions_native<K: core::Kernel>(
        &mut self,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
        actions: Vec<WarpAction>,
    ) -> Result<(), &'static str> {
        if actions.len() > 128 {
            return Err("Native warp presentation queue budget");
        }
        for action in actions {
            match action {
                WarpAction::StartWarpPresentation => self.hidden = true,
                WarpAction::FinishWarpLetterbox => self.hidden = false,
                _ => {}
            }
            let events =
                crate::race_multiplayer::apply_warp_driver_native(driver, action, self.has_camera)?;
            for event in events {
                self.surface_native(&event, driver, driver.frame_time(), false)?;
            }
        }
        Ok(())
    }
    pub(crate) fn surface_native<K: core::Kernel>(
        &mut self,
        event: &openkart_simulation::race_driver::RouteEvent,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
        time: f64,
        finished: bool,
    ) -> Result<(), &'static str> {
        if finished || event.tag != "warpnext:in:next" {
            return Ok(());
        }
        let frame = WarpFrame::from_words(driver.warp_next_frame()?);
        let actions = self
            .state
            .enter(Some(frame), core::number_word(time), self.config.clone());
        self.actions_native(driver, actions)
    }
    pub(crate) fn tick_native<K: core::Kernel>(
        &mut self,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
        time: f64,
        finished: bool,
    ) -> Result<(), &'static str> {
        if finished {
            return self.reset_native(driver);
        }
        let actions = self.state.tick(core::number_word(time));
        self.actions_native(driver, actions)
    }
    pub(crate) fn reset_native<K: core::Kernel>(
        &mut self,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    ) -> Result<(), &'static str> {
        let active = (1..=4).contains(&self.state.phase) || self.hidden;
        self.state.reset();
        self.hidden = false;
        if active {
            driver.warp_presentation(false)?;
            driver.warp_press_protected(false)?;
            driver.kernel().buffer(1, 1, 0, 14, 1, Some(&[0.]))?;
            driver.restore_interaction()?;
        }
        Ok(())
    }
}

pub(crate) fn validate_embedded_warp(
    world: &World,
    session: u32,
    race: u32,
) -> Result<(), RuntimeError> {
    let life =
        super::super::read(world, session, race).ok_or_else(|| error("Stale native race"))?;
    if life.warp.is_some() {
        return Err(error("Native warp already configured"));
    }
    Ok(())
}

pub(crate) fn configure_embedded_warp(
    world: &mut World,
    session: u32,
    race: u32,
    config: Option<WarpSettings>,
    has_camera: bool,
) -> Result<(), RuntimeError> {
    validate_embedded_warp(world, session, race)?;
    let mut state = Warp::default();
    state.reset();
    let warp = SessionWarp::new(state, config, has_camera);
    super::super::read_mut(world, session, race).unwrap().warp = Some(warp);
    Ok(())
}

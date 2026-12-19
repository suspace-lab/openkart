//! Ordinary and Story/License warp phases borrow the existing Warp owner and
//! mutate the same Driver at its route and post-session seams.
use super::*;
use crate::race_modes::{Warp, WarpAction, WarpFrame, WarpSettings};
use serde_json::{json, Value};
#[derive(Clone)]
pub struct SessionWarp {
    pub(crate) state: Warp,
    config: Option<WarpSettings>,
    has_camera: bool,
    hidden: bool,
    pending: Vec<WarpAction>,
    publish_actions: bool,
}
impl SessionWarp {
    pub(super) fn new(state: Warp, config: Option<WarpSettings>, has_camera: bool) -> Self {
        Self {
            state,
            config,
            has_camera,
            hidden: false,
            pending: Vec::new(),
            publish_actions: true,
        }
    }
    pub(super) fn take_actions(&mut self) -> Value {
        json!({"state":self.state,"actions":std::mem::take(&mut self.pending)})
    }
    pub(crate) fn active_or_pending(&self) -> bool {
        self.state.phase != 0 || !self.pending.is_empty()
    }
    fn actions_native<K: core::Kernel>(
        &mut self,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
        actions: Vec<WarpAction>,
    ) -> Result<(), &'static str> {
        if self.pending.len() + actions.len() > 128 {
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
            if self.publish_actions {
                self.pending.push(action);
            }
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
        self.pending.clear();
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
    world: &World, session: u32, race: u32,
) -> Result<(), RuntimeError> {
    let life = super::super::read(world, session, race).ok_or_else(|| error("Stale native race"))?;
    if life.warp.is_some() {
        return Err(error("Native warp already configured"));
    }
    Ok(())
}

pub(crate) fn configure_embedded_warp(
    world: &mut World, session: u32, race: u32, config: Option<WarpSettings>, has_camera: bool,
) -> Result<(), RuntimeError> {
    validate_embedded_warp(world, session, race)?;
    let mut state = Warp::default();
    state.reset();
    let mut warp = SessionWarp::new(state, config, has_camera);
    warp.publish_actions = false;
    super::super::read_mut(world, session, race).unwrap().warp = Some(warp);
    Ok(())
}

pub(super) fn command(
    world: &mut World,
    session: u32,
    id: u32,
    c: &Value,
) -> Result<String, RuntimeError> {
    if c["op"] == "configure-warp" {
        crate::simulation::validate(world, session)?;
        if super::super::read(world, session, id)
            .ok_or_else(|| error("Stale native rule race"))?
            .warp
            .is_some()
        {
            return Err(error("Native warp already configured"));
        }
        let handle = c["handle"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v != 0)
            .ok_or_else(|| error("Native warp owner missing"))?;
        let config = serde_json::from_value(c["config"].clone())
            .map_err(|_| error("Invalid native warp configuration"))?;
        let state = crate::race_modes::bind_session_warp(world, handle, session, id)?;
        let mut life = super::super::read_mut(world, session, id)
            .ok_or_else(|| error("Stale native rule race"))?;
        life.warp = Some(SessionWarp::new(
            state,
            config,
            c["hasCamera"].as_bool().unwrap_or(false),
        ));
    }
    let (out, result) = native_phase::run(world, |params| params.command_warp(session, id, c))?;
    let projection = crate::race_frame::project_driver(
        world,
        session,
        id,
        &out.driver,
        out.time,
        out.input[19],
    )?;
    let mut rule = rule_observation(world, session, id);
    if let Some(rule) = rule.as_mut() {
        rule["actions"] = json!([]);
    }
    let source = serde_json::to_string(&crate::race_frame::observation_value(
        &out,
        projection,
        rule,
        Some(result),
    ))
    .map_err(|_| error("Native gameplay observation encoding"))?;
    crate::race_frame::seal_delivery(world, session, id)?;
    crate::race_frame::invalidate_sideband(world, session, id);
    Ok(source)
}

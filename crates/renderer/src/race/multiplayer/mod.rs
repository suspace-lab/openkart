//! Native multiplayer driving lifecycle. Authoritative reliable messages enter
//! command(), the existing Driver owns physics/track, and update() runs the
//! original production order without callbacks into host.
mod dead_racing;
use crate::{
    race_ai,
    race_mode_physics::{Giant, Lte},
    race_modes::{
        Ability, BoundModeKind, Lifecycle, LifecycleAction, LifecycleCommand, Magnet, MagnetBody,
        MagnetPeer, RandomAbility, RandomAbilityIdentity, TimingSignal, Warp, WarpAction,
        WarpFrame, WarpSettings,
    },
    replay_runtime::{MagnetRankRow, RankCapture, RankFinishes, RankProgress, RankSample},
};
use openkart_rules::{
    ability::{AbilityActivation, AbilityCommand, AbilityReply, RandomAbilityCommand},
    magnet::MagnetCommand,
    warp::WarpCommand,
};
use openkart_simulation::{app_runtime as core, race_driver::Driver};
use serde_json::{json, Value};
mod flag_restart;
pub(crate) use openkart_rules::item_authority;
pub(crate) mod mutation;
pub(crate) mod pairs;
type Result<T> = std::result::Result<T, &'static str>;
use openkart_rules::wire::{boolean_or_false, number_or_zero, text_or_empty};
fn tick(v: f64) -> u32 {
    core::number_word(v)
}
// These call sites formerly passed runtime clock words through JSON, which
// projected nonfinite values to null. The rule wire read null as zero.
fn legacy_mode_time(time: f64) -> f64 {
    if time.is_finite() {
        time
    } else {
        0.
    }
}
#[derive(Default, serde::Serialize)]
struct Weather {
    rain: Option<bool>,
    snow: Option<bool>,
    lensflare: Option<bool>,
}
fn route_presentation(
    event: &openkart_simulation::race_driver::RouteEvent,
    weather: &mut Weather,
    tags: &mut Vec<String>,
) {
    let surface = event.tag.split(':').next().unwrap_or("");
    if surface == "flash" || surface.starts_with("shake") || surface.starts_with("wave") {
        tags.push(event.tag.clone());
    }
    if surface == "lensflare" {
        weather.lensflare = Some(event.entering);
    }
    if surface == "norain" || surface == "rail, norain" {
        weather.rain = Some(!event.entering);
    }
    if surface == "nosnow" {
        weather.snow = Some(!event.entering);
    }
}
fn cancel_parts_native<K: core::Kernel>(
    driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    magnet: &mut Option<Magnet>,
    action: &mut Option<Ability>,
    lte: &mut Option<Lte>,
    time: f64,
) -> Result<()> {
    if let Some(m) = magnet {
        m.cancel(legacy_mode_time(time));
    }
    if let Some(a) = action {
        a.apply(AbilityCommand::Cancel { dispose: false })
            .map_err(|_| "Ability cancel rejected")?;
        driver.cancel_ground_boost()?;
    }
    if let Some(lte) = lte {
        lte.command(&json!({"op":"cancel-input"}))
            .map_err(|_| "LTE cancel rejected")?;
        let mut mode = driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
        lte.to_core(&mut mode);
        driver.kernel().buffer(1, 4, 0, 0, 64, Some(&mode))?;
    }
    Ok(())
}
pub(crate) fn apply_warp_driver_native<K: core::Kernel>(
    driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    action: WarpAction,
    has_camera: bool,
) -> Result<Vec<openkart_simulation::race_driver::RouteEvent>> {
    match action {
        WarpAction::StartWarpPresentation => {
            driver.warp_presentation(true)?;
            driver.warp_press_protected(true)?;
        }
        WarpAction::FreezeCamera => {
            if !has_camera {
                return Err("Multiplayer warp requires warpnextcamera_cam");
            }
        }
        WarpAction::Teleport {
            frame,
            clear_motion,
        } => {
            driver.complete_checkpoint_pose(&frame.unwrap_or_default().words(), clear_motion)?;
            driver.warp_press_protected(false)?;
            if clear_motion {
                return driver.complete_warp_rail();
            } else {
                driver.defer_warp_rail();
            }
        }
        WarpAction::FinishWarpPresentation => {
            driver.warp_presentation(false)?;
            driver.kernel().buffer(1, 1, 0, 14, 1, Some(&[0.]))?;
            driver.restore_interaction()?;
        }
        _ => {}
    }
    Ok(vec![])
}
pub struct Driving {
    pub driver: Driver,
    state: DrivingState,
}
impl std::ops::Deref for Driving {
    type Target = DrivingState;
    fn deref(&self) -> &DrivingState {
        &self.state
    }
}
impl std::ops::DerefMut for Driving {
    fn deref_mut(&mut self) -> &mut DrivingState {
        &mut self.state
    }
}
pub struct DrivingState {
    pub ai: Option<race_ai::Fleet>,
    pub(crate) life: Lifecycle,
    pub(crate) warp: Warp,
    pub(crate) magnet: Option<Magnet>,
    pub(crate) random: Option<RandomAbility>,
    pub(crate) action: Option<Ability>,
    pub(crate) giant: Option<Giant>,
    pub(crate) lte: Option<Lte>,
    transfer: crate::race_transfer::Bindings,
    warp_config: Option<WarpSettings>,
    has_warp_camera: bool,
    magnet_peers: Vec<MagnetPeer>,
    magnet_rank: Option<f64>,
    magnet_local: String,
    magnet_roster: Vec<String>,
    magnet_present: Vec<String>,
    magnet_finished: RankFinishes,
    magnet_input: Vec<bool>,
    item_race: bool,
    dead_racing: Option<dead_racing::DeadRacing>,
    shadow: bool,
    item_authority: Option<item_authority::ItemAuthority>,
    item_peers: Vec<MagnetPeer>,
    pub(crate) pairing: Option<pairs::Pairing>,
    weather: Weather,
    scheduled: bool,
    clock_origin: f64,
    driving_started: bool,
    early_start_lead: f64,
    flag_restart: Option<flag_restart::Restart>,
    free_finish: bool,
    roadblock: bool,
    roadblock_runner: bool,
    natural_finish: bool,
    authoritative_finish: bool,
    forced_elapsed: Option<u32>,
    finish_deadline: Option<f64>,
    race_over_at: Option<f64>,
    results_ready: bool,
    low_speed_started: u32,
    pending: Vec<LifecycleAction>,
    pub(crate) warp_actions: Vec<WarpAction>,
    pub route_tags: Vec<String>,
    reset_sound: bool,
    timed_lap: u32,
    lap_started_at: u32,
    pub best_lap_ms: u32,
    pub gauge_full: bool,
}
impl DrivingState {
    pub fn flag_restarting(&self, time: f64) -> bool {
        self.flag_restart
            .as_ref()
            .is_some_and(|restart| restart.waiting(time, self.finish_deadline.is_some()))
    }
    pub fn driving_available(&self, time: f64) -> bool {
        !self.flag_restarting(time)
            && (self.life.state == 2
                || self.scheduled
                    && self.life.state == 1
                    && self.early_start_lead > 0.
                    && time >= self.start_at() - self.early_start_lead)
    }
    pub fn start_at(&self) -> f64 {
        if self.scheduled {
            self.life.start_at_ms as f64 + self.clock_origin
        } else {
            0.
        }
    }
    pub(crate) fn warp_view_at(&self, time: f64) -> openkart_rules::warp::WarpView {
        self.warp.view(tick(time.trunc() - self.clock_origin))
    }
    pub fn early_booster_window(&self, time: f64) -> bool {
        self.early_start_lead <= 0.
            && self.scheduled
            && self.life.start_at_ms != 0
            && tick(time.trunc() - self.clock_origin) <= self.life.start_at_ms.wrapping_add(100)
            && tick(time.trunc() - self.clock_origin) >= self.life.start_at_ms.wrapping_sub(100)
    }
    pub fn elapsed(&self, time: f64) -> u32 {
        if !self.scheduled || self.life.state < 2 {
            0
        } else if self.life.state >= 3 {
            self.forced_elapsed.unwrap_or(self.life.finished_elapsed_ms)
        } else {
            tick((time.trunc() - self.clock_origin - self.life.start_at_ms as f64).max(0.))
        }
    }
    pub fn schedule(&mut self, time: f64) -> Result<()> {
        if self.scheduled || !time.is_finite() || time < 0. {
            return Err("Invalid or duplicate race start time");
        }
        self.scheduled = true;
        self.clock_origin = time.trunc() - 6000.;
        self.life.apply(LifecycleCommand::Timing {
            time: 6000,
            signal: TimingSignal::Start,
            finish_window_active: false,
        })?;
        if let Some(ai) = &mut self.ai {
            ai.schedule_start(tick(time))?;
        }
        Ok(())
    }
    fn lap(&mut self, time: u32, lap: u32) {
        if lap != self.timed_lap.wrapping_add(1) {
            return;
        }
        if self.timed_lap != 0 {
            let elapsed = time.wrapping_sub(self.lap_started_at);
            self.best_lap_ms = if self.best_lap_ms == 0 {
                elapsed
            } else {
                self.best_lap_ms.min(elapsed)
            };
        }
        self.lap_started_at = time;
        self.timed_lap = lap;
    }
    pub(crate) fn item_fleet(&self) -> Option<u32> {
        self.item_authority.as_ref()?.fleet()
    }
    pub(crate) fn item_affect(&self, player: &str, time: f64) -> Option<(u32, u32, f64)> {
        self.item_authority.as_ref()?.remote_affect(player, time)
    }
    pub(crate) fn item_stats(&self) -> Option<[f64; 6]> {
        self.item_authority.as_ref().map(|owner| owner.stats())
    }
    pub(crate) fn advance_item_input_edges(
        &mut self,
        edges: &[crate::race_protocol::InputEdge],
        time: f64,
    ) {
        if let Some(auth) = self.item_authority.as_mut() {
            auth.advance_input_edges(edges, time);
        }
    }
    pub(crate) fn handles_item_commands_in_host(&self) -> bool {
        self.item_authority
            .as_ref()
            .is_some_and(|auth| !auth.effects_only())
    }
    fn active_ability_allowed_with(&self, reset_phase: f64) -> bool {
        self.life.state == 2 && reset_phase == 0. && !(1..=4).contains(&self.warp.phase)
    }
}
impl Driving {
    #[cfg(test)]
    pub fn new(driver: Driver, config: &Value) -> Result<Self> {
        Self::new_with(&mut core::LegacyKernel, driver, config)
    }

    pub fn new_with(
        kernel: &mut impl core::Kernel,
        mut driver: Driver,
        config: &Value,
    ) -> Result<Self> {
        driver
            .with_kernel(kernel)
            .configure_capabilities(&config["capabilities"].to_string())?;
        driver.configure_wrong_way(
            !(boolean_or_false(&config["flagMode"])
                || boolean_or_false(&config["aiBonus"])
                || boolean_or_false(&config["roadblock"])),
            true,
        );
        let flag_restart = flag_restart::Restart::read(config)?;
        driver.with_kernel(kernel).motion_lock(true)?;
        let mode = text_or_empty(&config["drivingMode"]);
        let transfer =
            serde_json::from_value(config.get("transfer").cloned().unwrap_or_else(|| json!({})))
                .map_err(|_| "Invalid native transfer bindings")?;
        let mut policy = [0.; 64];
        policy[0] = 1.;
        policy[2] = (mode == "lte") as u8 as f64;
        policy[7] = (mode == "giant") as u8 as f64;
        policy[14] = 6.;

        let identity = config
            .get("randomAbility")
            .filter(|v| !v.is_null())
            .map(|value| serde_json::from_value::<RandomAbilityIdentity>(value.clone()))
            .transpose()
            .map_err(|_| "Invalid native random ability identity")?;
        let id = text_or_empty(&config["localId"]);
        let ability = identity
            .as_ref()
            .and_then(|identity| identity.draws.as_ref())
            .and_then(|draws| draws.get(id))
            .map(String::as_str)
            .unwrap_or("")
            .to_string();
        policy[1] = match ability.as_str() {
            "enhanced-drift-boost" => 1.,
            "progressive-nitro" => 2.,
            "super-charger" => 3.,
            _ => 0.,
        };
        kernel.buffer(1, 4, 0, 0, 64, Some(&policy))?;

        let action =
            matches!(ability.as_str(), "boost-pad" | "checkpoint-teleport").then(|| Ability {
                id: ability.clone(),
                ..Default::default()
            });
        let random = identity.map(|identity| RandomAbility {
            local_ability: ability.clone(),
            local_id: id.into(),
            identity: Some(identity),
            ..Default::default()
        });
        Ok(Self {
            driver,
            state: DrivingState {
                ai: None,
                life: Lifecycle {
                    last_announced_lap: 1,
                    ..Default::default()
                },
                warp: Warp {
                    fairy_fov_factor_value: 1.,
                    ..Default::default()
                },
                magnet: (ability == "magnet").then(Magnet::default),
                random,
                action,
                giant: (mode == "giant").then(|| Giant::new(true)),
                lte: (mode == "lte").then(Lte::default),
                transfer,
                warp_config: serde_json::from_value(config["warpConfig"].clone())
                    .map_err(|_| "Invalid native warp configuration")?,
                has_warp_camera: boolean_or_false(&config["hasWarpCamera"]),
                magnet_peers: vec![],
                magnet_rank: None,
                magnet_local: id.into(),
                magnet_roster: vec![],
                magnet_present: vec![],
                magnet_finished: RankFinishes::default(),
                magnet_input: vec![],
                item_race: boolean_or_false(&config["itemRace"]),
                dead_racing: (mode == "deadRacing")
                    .then(|| dead_racing::DeadRacing::new(id, &config["deadRacingTeams"]))
                    .transpose()?,
                shadow: mode == "shadow",
                weather: Weather::default(),
                item_authority: None,
                item_peers: Vec::new(),
                pairing: None,
                scheduled: false,
                clock_origin: 0.,
                driving_started: false,
                early_start_lead: if ability == "early-start" { 5000. } else { 0. },
                flag_restart,
                free_finish: boolean_or_false(&config["flagMode"])
                    || boolean_or_false(&config["aiBonus"]),
                roadblock: boolean_or_false(&config["roadblock"]),
                roadblock_runner: boolean_or_false(&config["roadblockRunner"]),
                natural_finish: false,
                authoritative_finish: false,
                forced_elapsed: None,
                finish_deadline: None,
                race_over_at: None,
                results_ready: false,
                low_speed_started: 0,
                pending: vec![],
                warp_actions: vec![],
                route_tags: vec![],
                reset_sound: false,
                timed_lap: 0,
                lap_started_at: 0,
                best_lap_ms: 0,
                gauge_full: false,
            },
        })
    }
    pub(crate) fn with_kernel<'a, K: core::Kernel, A: race_ai::AiAccess>(
        &'a mut self,
        kernel: &'a mut K,
        ai_context: &'a mut A,
    ) -> DrivingKernel<'a, K, A> {
        DrivingKernel {
            driver: self.driver.with_kernel(kernel),
            state: &mut self.state,
            ai_context,
        }
    }
}
pub(crate) struct DrivingKernel<'a, K: core::Kernel, A: race_ai::AiAccess> {
    pub(crate) driver: openkart_simulation::race_driver::DriverKernel<'a, K>,
    state: &'a mut DrivingState,
    ai_context: &'a mut A,
}
impl<K: core::Kernel, A: race_ai::AiAccess> std::ops::Deref for DrivingKernel<'_, K, A> {
    type Target = DrivingState;
    fn deref(&self) -> &DrivingState {
        self.state
    }
}
impl<K: core::Kernel, A: race_ai::AiAccess> std::ops::DerefMut for DrivingKernel<'_, K, A> {
    fn deref_mut(&mut self) -> &mut DrivingState {
        self.state
    }
}
impl<K: core::Kernel, A: race_ai::AiAccess> DrivingKernel<'_, K, A> {
    pub fn active_ability_allowed(&self) -> bool {
        self.state
            .active_ability_allowed_with(self.driver.reset_phase)
    }
    pub fn accept_end(
        &mut self,
        finish: Option<f64>,
        over: Option<f64>,
        ready: bool,
        finish_window_active: bool,
    ) -> Result<()> {
        if let Some(time) = finish {
            if self.state.finish_deadline.is_none() {
                self.state.finish_deadline = Some(time);
                self.state
                    .pending
                    .extend(self.state.life.apply(LifecycleCommand::Timing {
                        time: tick(time - self.state.clock_origin),
                        signal: TimingSignal::Finish,
                        finish_window_active,
                    })?);
            }
        }
        if let Some(time) = over {
            if self.state.race_over_at.is_none() {
                if self.state.scheduled && self.state.life.state < 3 {
                    if let Some(finish) = finish {
                        self.state.forced_elapsed =
                            Some((finish.trunc() - self.start_at()).max(0.) as u32);
                    }
                }
                self.state.race_over_at = Some(time);
                self.cancel_mode_input(time)?;
                self.state
                    .pending
                    .extend(self.state.life.apply(LifecycleCommand::Timing {
                        time: tick(time - self.state.clock_origin),
                        signal: TimingSignal::RaceOver,
                        finish_window_active: false,
                    })?);
                self.driver.motion_lock(true)?;
            }
        }
        self.state.results_ready = ready;
        Ok(())
    }
    pub fn accept_authoritative_finish(&mut self, elapsed: u32, time: f64) -> Result<()> {
        self.state.authoritative_finish = true;
        self.state.forced_elapsed = Some(elapsed);
        self.cancel_mode_input(time)?;
        self.state
            .pending
            .extend(self.state.life.apply(LifecycleCommand::Authoritative {
                elapsed_ms: f64::from(elapsed),
            })?);
        self.driver.motion_lock(true)
    }
    pub fn request_reset(&mut self, manual: bool, time: f64) -> Result<bool> {
        if self.state.life.state != 2
            || self.driver.reset_phase != 0.
            || manual && self.state.roadblock_runner
            || !self.driver.request_reset(manual)?
        {
            return Ok(false);
        }
        self.cancel_mode_input(time)?;
        self.state.reset_sound = true;
        Ok(true)
    }
    pub(crate) fn cancel_mode_input(&mut self, time: f64) -> Result<()> {
        cancel_parts_native(
            &mut self.driver,
            &mut self.state.magnet,
            &mut self.state.action,
            &mut self.state.lte,
            time,
        )
    }
    fn automatic_reset(&mut self, time: u32, input: &[f64]) -> Result<()> {
        if self.state.life.state != 2 {
            return Ok(());
        }
        if get_native(self.driver.kernel(), 0, 1, 1)?[0] < -5. {
            self.driver.low_height_reset_pose()?;
            self.request_reset(false, time as f64)?;
        }
        if self.driver.automatic_reset()? {
            self.request_reset(false, time as f64)?;
            return Ok(());
        }
        if (1..=4).contains(&self.state.warp.phase) || !self.driver.low_speed(input)? {
            self.state.low_speed_started = 0;
            return Ok(());
        }
        if self.state.low_speed_started == 0 {
            self.state.low_speed_started = time;
        }
        if self.state.low_speed_started != 0
            && self.state.low_speed_started.wrapping_add(2000) < time
        {
            self.state.low_speed_started = 0;
            self.request_reset(false, time as f64)?;
        }
        Ok(())
    }
    fn coordinator(
        &mut self,
        time: u32,
        input: &[f64],
        peer_frame: Option<&mut pairs::Frame<'_, '_, '_>>,
    ) -> Result<()> {
        self.sync_policy()?;
        let start = self.start_at();
        let scheduled = self.state.scheduled;
        let race_over = self.state.life.raceover_shown;
        let ai = &mut self.state.ai;
        let ai_context = &mut *self.ai_context;
        let giant = std::cell::RefCell::new(&mut self.state.giant);
        let peer_state =
            std::cell::RefCell::new((&mut self.state.pairing, peer_frame, &mut self.state.random));
        let warp = &mut self.state.warp;
        let pending = &mut self.state.warp_actions;
        let tags = &mut self.state.route_tags;
        let weather = &mut self.state.weather;
        let magnet = &mut self.state.magnet;
        let action = &mut self.state.action;
        let lte = &mut self.state.lte;
        let phase = self.state.life.state;
        let dead_racing = &mut self.state.dead_racing;
        let config = &self.state.warp_config;
        let has_camera = self.state.has_warp_camera;
        self.driver.coordinator_with_handlers(
            time as f64,
            input,
            |stage, driver| {
                if let Some(ai) = ai {
                    let v = driver.kernel().buffer(1, 0, 0, 257, 2, None)?;
                    ai_context.hook(
                        ai,
                        stage,
                        time,
                        driver.interaction && driver.reset_phase != 1. && driver.reset_phase != 2.,
                        [
                            (v[0] * driver.collision_scale()[0]) as f32 as f64,
                            (v[1] * driver.collision_scale()[1]) as f32 as f64,
                        ],
                        driver,
                    )?;
                }
                if stage == 0 {
                    let mut peers = peer_state.borrow_mut();
                    let (pairing, frame, random) = &mut *peers;
                    if let (Some(pairing), Some(frame)) = (pairing.as_mut(), frame.as_deref_mut()) {
                        pairing.hook(
                            stage,
                            time,
                            driver,
                            frame,
                            giant.borrow_mut().as_mut(),
                            random.as_mut(),
                            phase,
                            start,
                            scheduled,
                            race_over,
                        )?;
                    }
                }
                Ok(())
            },
            |event, driver| {
                route_presentation(event, weather, tags);
                if event.tag == "warpnext:in:next" && phase == 2 {
                    let frame = WarpFrame::from_words(driver.warp_next_frame()?);
                    for command in warp.enter(Some(frame), time, config.clone()) {
                        if matches!(command, WarpAction::StartWarpPresentation) {
                            cancel_parts_native(driver, magnet, action, lte, time as f64)?;
                        }
                        for event in apply_warp_driver_native(driver, command, has_camera)? {
                            route_presentation(&event, weather, tags);
                        }
                        pending.push(command);
                    }
                }
                Ok(())
            },
            |frame| {
                if let Some(giant) = giant.borrow_mut().as_mut() {
                    giant.native_frame(frame)?;
                }
                Ok(())
            },
            |stage, driver| {
                if stage == 5 {
                    let mut peers = peer_state.borrow_mut();
                    let (pairing, frame, random) = &mut *peers;
                    if let (Some(pairing), Some(frame)) = (pairing.as_mut(), frame.as_deref_mut()) {
                        pairing.hook(
                            stage,
                            time,
                            driver,
                            frame,
                            giant.borrow_mut().as_mut(),
                            random.as_mut(),
                            phase,
                            start,
                            scheduled,
                            race_over,
                        )?;
                        if let Some(mode) = dead_racing {
                            let rows = frame
                                .remote
                                .rows(pairing.roundtrip)
                                .map_err(|_| "Dead Racing approaches require live fleet poses")?;
                            let body = get_native(driver.kernel(), 0, 0, 18)?;
                            let crashes = get_native(driver.kernel(), 0, 49, 1)?[0];
                            mode.sample(
                                time as f64,
                                start,
                                phase == 2 && !race_over,
                                crashes,
                                &body,
                                &rows,
                            );
                            mode.accept_notices(
                                time as f64,
                                frame.remote.take_dead_racing_crashes(),
                            );
                        }
                    }
                }
                Ok(())
            },
        )?;
        if let Some(lte) = &mut self.state.lte {
            let mode = self.driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
            lte.from_core(&mode);
        }
        Ok(())
    }
    pub(crate) fn take_mode_frame(&mut self, time: f64) -> Value {
        let active = self.state.life.state == 2
            && !self.state.life.raceover_shown
            && openkart_rules::dead_racing::targets_enabled(self.start_at(), time);
        self.state
            .dead_racing
            .as_mut()
            .map_or(Value::Null, |mode| json!(mode.hud(time, active)))
    }

    pub(crate) fn can_subdivide_local_frame(&self, time: f64) -> bool {
        self.state.driving_started && self.driving_available(time)
    }

    /// Intermediate player ticks leave peer interpolation and the room
    /// lifecycle on their established outer-frame schedule.
    pub(crate) fn advance_local_segment(&mut self, time: u32, input: &[f64]) -> Result<()> {
        self.driver.update_moving_roads(time as f64)?;
        self.driver.reset_tick(time as f64)?;
        self.coordinator(time, input, None)
    }

    pub fn update_with_peers(
        &mut self,
        time: f64,
        input: &[f64],
        mut peer_frame: Option<&mut pairs::Frame<'_, '_, '_>>,
    ) -> Result<Vec<LifecycleAction>> {
        self.state.gauge_full = false;
        if !time.is_finite() || time < 0. || input.len() < 6 {
            return Err("Invalid race tick time or input");
        }
        let now = tick(time.trunc());
        self.driver.update_moving_roads(now as f64)?;
        if let Some(giant) = &mut self.state.giant {
            giant.set_driving(
                self.state.life.state == 2
                    && self.driver.reset_phase != 1.
                    && self.driver.reset_phase != 2.
                    && !(1..=4).contains(&self.state.warp.phase),
            );
        }
        let lte_available = self.active_ability_allowed()
            && get_native(self.driver.kernel(), 1, 12, 1)?[0] == 0.
            && get_native(self.driver.kernel(), 1, 14, 1)?[0] == 0.
            && get_native(self.driver.kernel(), 1, 29, 1)?[0] == 0.
            && get_native(self.driver.kernel(), 0, 32 + 63, 1)?[0] == 0.;
        if let Some(lte) = &mut self.state.lte {
            let mut mode = self.driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
            lte.from_core(&mode);
            lte.command(&json!({"op":"update-input","time":time,"available":lte_available}))
                .map_err(|_| "Native LTE frame rejected")?;
            lte.to_core(&mut mode);
            self.driver.kernel().buffer(1, 4, 0, 0, 64, Some(&mode))?;
        }

        if !self.active_ability_allowed() {
            if let Some(m) = &mut self.state.magnet {
                m.cancel(legacy_mode_time(time));
            }
        }
        if !self.state.scheduled || time.trunc() - self.state.clock_origin < 0. {
            self.driver.locked_clock(now as f64)?;
            return Ok(vec![]);
        }
        let effective = time.trunc() - self.state.clock_origin;
        if let Some(restart) = &mut self.state.flag_restart {
            let (waiting, restored) = restart.update(
                &mut self.driver,
                time,
                self.state.life.state,
                self.state.finish_deadline.is_some(),
            )?;
            if restored {
                self.state.low_speed_started = 0;
                self.state.reset_sound = false;
            }
            if waiting {
                self.cancel_mode_input(time)?;
                return Ok(vec![]);
            }
        }
        self.automatic_reset(now, input)?;
        let before = self.driver.reset_phase == 0. && !(1..=4).contains(&self.state.warp.phase);
        self.driver.reset_tick(now as f64)?;
        let route = self.driver.route()?;
        if self.state.life.state == 2 {
            self.lap(tick(effective), route[1] as u32);
        }
        let total = self.driver.kernel().buffer(3, 5, 0, 122, 1, None)?[0];
        let mut actions = std::mem::take(&mut self.state.pending);
        // A nonfinite route sample was previously JSON null, read as zero.
        let progress = if self.state.free_finish
            || self.state.roadblock && !self.state.roadblock_runner
            || !route[1].is_finite()
        {
            0.
        } else {
            route[1]
        };
        actions.extend(self.state.life.apply(LifecycleCommand::Update {
            time: tick(effective),
            progress,
            total: if total.is_finite() { total } else { 0. },
            result_roster_ready: self.state.results_ready,
        })?);
        actions.retain(|a| {
            !(matches!(a, LifecycleAction::SwitchDriveCamera)
                && self.state.early_start_lead > 0.
                && self.state.driving_started)
        });
        for action in &mut actions {
            action.use_host_clock(self.state.clock_origin);
            match action {
                LifecycleAction::NaturalFinish { .. } => self.state.natural_finish = true,
                LifecycleAction::SwitchDriveCamera => self.driver.camera_mode = 1,
                LifecycleAction::SwitchSurroundCamera => self.driver.camera_mode = 2,
                LifecycleAction::ReleaseRace { .. } => {
                    self.driver.motion_lock(false)?;
                    if !self.state.driving_started {
                        self.driver.synchronize_clock(now as f64, false)?;
                    }
                    self.state.driving_started = true;
                }
                _ => {}
            }
        }
        if let Some(ai) = self.state.ai.as_mut() {
            ai.set_local_finish(
                if self.state.natural_finish || self.state.authoritative_finish {
                    Some(
                        self.state
                            .forced_elapsed
                            .unwrap_or(self.state.life.finished_elapsed_ms),
                    )
                } else {
                    None
                },
            );
        }
        if self.state.life.state != 2 {
            if self.driving_available(time) {
                if !self.state.driving_started {
                    if !actions
                        .iter()
                        .any(|v| matches!(v, LifecycleAction::SwitchDriveCamera))
                    {
                        actions.push(LifecycleAction::SwitchDriveCamera);
                    }
                    self.driver.synchronize_clock(now as f64, false)?;
                    self.state.driving_started = true;
                }
                self.driver.motion_lock(false)?;
                self.coordinator(now, input, peer_frame.as_deref_mut())?;
                self.driver.mode_inventory()?;
            } else {
                self.driver.motion_lock(true)?;
                if self.state.life.state == 3 {
                    self.coordinator(now, input, peer_frame.as_deref_mut())?;
                    if self.state.authoritative_finish {
                        self.tick_warp(now)?;
                    }
                } else if self.state.life.state == 0 || self.state.life.state == 1 {
                    if self.state.ai.is_some() {
                        self.coordinator(now, input, peer_frame.as_deref_mut())?;
                    } else {
                        self.driver.locked_clock(now as f64)?;
                    }
                } else {
                    self.driver.synchronize_clock(now as f64, false)?;
                }
            }
        } else {
            self.coordinator(now, input, peer_frame.as_deref_mut())?;
            if let Some(action) = &mut self.state.action {
                let result = self.driver.consume_ground_boost_result()?;
                action
                    .apply(AbilityCommand::Settle {
                        result,
                        time: legacy_mode_time(time),
                    })
                    .map_err(|_| "Ground ability settlement rejected")?;
            }
            if self.driver.consume_rail_reset()? {
                self.request_reset(false, now as f64)?;
            }
            self.tick_warp(now)?;
            let allowed = before
                && self.driver.reset_phase == 0.
                && !(1..=4).contains(&self.state.warp.phase);
            let elapsed = f64::from(self.elapsed(time));
            if let Some(random) = &mut self.state.random {
                let value = random
                    .gauge(elapsed, allowed)
                    .map_err(|_| "Ability gauge rejected")?;
                if value > 0. {
                    command_native(self.driver.kernel(), 82, value, 0)?;
                }
            }
            self.driver.mode_inventory()?;
            let allowed =
                self.driver.reset_phase == 0. && !(1..=4).contains(&self.state.warp.phase);
            if let Some(random) = &mut self.state.random {
                if random
                    .update(elapsed, allowed)
                    .map_err(|_| "Ability interval rejected")?
                {
                    command_native(self.driver.kernel(), 81, 0., 0)?;
                }
            }
        }
        self.state.gauge_full = self.driver.gauge_full;
        Ok(actions)
    }
    fn tick_warp(&mut self, time: u32) -> Result<()> {
        let actions = self.state.warp.tick(time);
        self.apply_warp(actions, time)
    }
    fn apply_warp(&mut self, actions: Vec<WarpAction>, time: u32) -> Result<()> {
        for action in actions {
            if matches!(action, WarpAction::StartWarpPresentation) {
                self.cancel_mode_input(time as f64)?;
            }
            for event in
                apply_warp_driver_native(&mut self.driver, action, self.state.has_warp_camera)?
            {
                route_presentation(&event, &mut self.state.weather, &mut self.state.route_tags);
            }
            self.state.warp_actions.push(action);
        }
        Ok(())
    }
    pub(crate) fn mode_command(
        &mut self,
        kind: BoundModeKind,
        c: &Value,
    ) -> Result<(Value, Value, mutation::ModeMutation)> {
        // Validate coverage before dispatch: adding an accepted mode command
        // cannot mutate the Driver and only then discover a missing classifier.
        let nominal = mutation::classify(kind, text_or_empty(&c["op"]), 0)
            .ok_or("Unknown native mode commit classification")?;
        let rejected = "Native bound mode command rejected";
        let result = match kind {
            BoundModeKind::Lifecycle => LifecycleCommand::from_wire(c)
                .map_err(|_| rejected)
                .and_then(|command| self.state.life.apply(command).map_err(|_| rejected))
                .and_then(|reply| serde_json::to_value(reply).map_err(|_| rejected)),
            BoundModeKind::Warp => WarpCommand::from_wire(c, self.state.warp.phase == 0)
                .map_err(|_| rejected)
                .and_then(|command| {
                    serde_json::to_value(self.state.warp.apply(command)).map_err(|_| rejected)
                }),
            BoundModeKind::Giant => self
                .state
                .giant
                .as_mut()
                .ok_or("Native giant mode missing")?
                .command(c)
                .map_err(|_| rejected),
            BoundModeKind::Lte => {
                let lte = self.state.lte.as_mut().ok_or("Native LTE mode missing")?;
                let mut mode = self.driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
                lte.from_core(&mode);
                let result = lte.command(c);
                lte.to_core(&mut mode);
                self.driver.kernel().buffer(1, 4, 0, 0, 64, Some(&mode))?;
                result.map_err(|_| rejected)
            }
            BoundModeKind::Magnet => {
                let owner = self.state.magnet.as_mut().ok_or("Native magnet missing")?;
                MagnetCommand::from_wire(c)
                    .map_err(|_| rejected)
                    .and_then(|command| owner.apply(command).map_err(|_| rejected))
                    .and_then(|reply| serde_json::to_value(reply).map_err(|_| rejected))
            }
            BoundModeKind::Random => {
                let owner = self
                    .state
                    .random
                    .as_mut()
                    .ok_or("Native random ability missing")?;
                RandomAbilityCommand::from_wire(c)
                    .map_err(|_| rejected)
                    .and_then(|command| owner.apply(command).map_err(|_| rejected))
                    .and_then(|reply| serde_json::to_value(reply).map_err(|_| rejected))
            }
            BoundModeKind::Ability => {
                let owner = self
                    .state
                    .action
                    .as_mut()
                    .ok_or("Native ability action missing")?;
                AbilityCommand::from_wire(c)
                    .map_err(|_| rejected)
                    .and_then(|command| owner.apply(command).map_err(|_| rejected))
                    .and_then(|reply| serde_json::to_value(reply).map_err(|_| rejected))
            }
        }?;
        let mut result = result;
        let mut compensations = 0;
        if kind == BoundModeKind::Giant {
            let count = result["compensate"].as_u64().unwrap_or(0);
            compensations = count;
            for _ in 0..count {
                command_native(self.driver.kernel(), 81, 0., 0)?;
            }
            result["compensate"] = json!(0);
        }
        let state = match kind {
            BoundModeKind::Lifecycle => serde_json::to_value(&self.state.life),
            BoundModeKind::Warp => serde_json::to_value(&self.state.warp),
            BoundModeKind::Giant => serde_json::to_value(&self.state.giant),
            BoundModeKind::Lte => serde_json::to_value(&self.state.lte),
            BoundModeKind::Magnet => serde_json::to_value(&self.state.magnet),
            BoundModeKind::Random => serde_json::to_value(&self.state.random),
            BoundModeKind::Ability => serde_json::to_value(&self.state.action),
        }
        .map_err(|_| "Native mode observation")?;
        let mutation = if compensations != 0 {
            mutation::ModeMutation::Mutation
        } else {
            nominal
        };
        Ok((state, result, mutation))
    }
    fn item_body(&mut self) -> Result<item_authority::ItemBody> {
        let words = get_native(self.driver.kernel(), 0, 0, 18)?;
        Ok(item_authority::ItemBody::from_words(&words))
    }
    fn sync_policy(&mut self) -> Result<()> {
        let mut mode = self.driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
        if let Some(giant) = &self.state.giant {
            mode[8] = giant.force_bonus();
            mode[9] = giant.frozen as u8 as f64;
        }
        mode[20] = self.state.item_race as u8 as f64;
        mode[14] = if self.state.magnet_rank.is_some_and(|rank| rank > 1.) {
            5.
        } else {
            6.
        };
        mode[10] = 0.;
        if self.active_ability_allowed() {
            if let Some(target) = self
                .state
                .magnet
                .as_ref()
                .and_then(|m| m.target_position(&self.state.magnet_peers))
            {
                mode[10] = 1.;
                mode[11..14].copy_from_slice(&target);
            }
            if let Some(target) = self
                .state
                .item_authority
                .as_ref()
                .and_then(|owner| owner.target_position(&self.state.item_peers))
            {
                mode[10] = 1.;
                mode[11..14].copy_from_slice(&target);
            }
        }
        self.driver.kernel().buffer(1, 4, 0, 0, 64, Some(&mode))?;
        Ok(())
    }
    fn teleport_checkpoint(&mut self, time: f64) -> Result<bool> {
        teleport_checkpoint_native(&mut self.driver, &self.state.transfer, time)
    }
    pub fn command(
        &mut self,
        c: &Value,
        input: &[f64],
        forward_reverse_swapped: bool,
        item_participants: item_authority::ItemParticipants,
    ) -> Result<Value> {
        if let Some(value) =
            driver_command_native(&mut self.driver, self.state.giant.as_mut(), c, input)?
        {
            return Ok(value);
        }
        let time = number_or_zero(&c["time"]);
        let mut value = Value::Null;
        match text_or_empty(&c["op"]) {
            "ai-item" => {
                let fleet = self.state.ai.as_ref().ok_or("Native AI fleet missing")?;
                self.ai_context.item_command(
                    fleet,
                    text_or_empty(&c["player"]),
                    race_ai::ItemRequest::from_wire(&c["command"]),
                )?;
            }
            "configure-collisions" => {
                if self.state.pairing.is_some() {
                    return Err("Native collision owner already bound");
                }
                let mut pairing = pairs::Pairing::new(&c["config"])?;
                pairing.shadow = self.state.shadow;
                self.state.pairing = Some(pairing);
            }
            "collision-frame" => self
                .state
                .pairing
                .as_mut()
                .ok_or("Native collision owner missing")?
                .command(c),
            "item-authority-configure" => {
                if self.state.item_authority.is_some() {
                    return Err("Native item authority already configured");
                }
                let config = item_authority::AuthorityConfig::from_wire(&c["config"])?;
                self.state.item_authority =
                    Some(item_authority::ItemAuthority::from_config(config)?);
            }
            "item-authority" => {
                let body = self.item_body()?;
                let read_only = crate::race_frame::read_only_command(c);
                let item_authority::ItemParticipants { poses, peers } = item_participants;
                let peers = if read_only {
                    &peers
                } else {
                    self.state.item_peers = peers;
                    &self.state.item_peers
                };
                let owner = self
                    .state
                    .item_authority
                    .as_mut()
                    .ok_or("Native item authority is missing")?;
                let request = owner.decode_command(c, &poses)?;

                value = owner.apply_request(
                    request,
                    &mut self.driver,
                    item_authority::ItemCommandFrame {
                        input,
                        phase: self.state.life.state,
                        body,
                        poses: &poses,
                        peers,
                        number_hypot3: crate::race_transfer::number_hypot3,
                    },
                    |reply| {
                        serde_json::to_value(reply)
                            .map_err(|_| "Invalid native item authority reply")
                    },
                )?;
                if !read_only {
                    self.sync_policy()?;
                }
            }
            "observe" => {}
            "active-ability" => value = json!(self.active_ability_allowed()),
            "flag-restart" => {
                if let Some(restart) = &mut self.state.flag_restart {
                    value = json!(restart.schedule(number_or_zero(&c["at"]))?);
                }
            }
            "flag-restarting" => value = json!(self.flag_restarting(time)),
            "driving-available" => value = json!(self.driving_available(time)),
            "start-booster-window" => value = json!(self.early_booster_window(time)),
            "cancel-mode" => self.cancel_mode_input(time)?,
            "reset-sound" => value = json!(std::mem::take(&mut self.state.reset_sound)),
            "reset-visible" => {
                value = json!(
                    self.driver.reset_phase == 0.
                        || self.driver.reset_start == 0.
                        || (((tick(time) as f64 - self.driver.reset_start).max(0.) / 100.).floor()
                            as u64)
                            % 2
                            == 0
                )
            }
            "route-tags" => value = json!(std::mem::take(&mut self.state.route_tags)),
            "warp-actions" => value = json!(std::mem::take(&mut self.state.warp_actions)),
            "ability-label" => {
                if let Some(action) = &mut self.state.action {
                    let reply = action
                        .apply(AbilityCommand::Label(legacy_mode_time(time)))
                        .map_err(|_| "Ability label rejected")?;
                    value = serde_json::to_value(reply).map_err(|_| "Ability label rejected")?;
                }
            }
            "ability-action" => {
                let allowed = self.active_ability_allowed();
                if let Some(action) = self.state.action.as_mut() {
                    let effect = action
                        .apply(AbilityCommand::Press {
                            time: legacy_mode_time(time),
                            pressed: boolean_or_false(&c["pressed"]),
                            allowed,
                        })
                        .map_err(|_| "Ability press rejected")?;
                    if let AbilityReply::Activate(effect) = effect {
                        let success = if matches!(effect, AbilityActivation::BoostPad) {
                            self.driver.queue_ground_boost(39000., 1000.)?
                        } else {
                            teleport_checkpoint_native(
                                &mut self.driver,
                                &self.state.transfer,
                                time,
                            )?
                        };
                        action
                            .apply(AbilityCommand::Result {
                                time: legacy_mode_time(time),
                                success,
                            })
                            .map_err(|_| "Ability result rejected")?;
                    }
                }
            }
            "checkpoint-teleport" => value = json!(self.teleport_checkpoint(time)?),
            "configure-magnet" => {
                self.state.magnet_roster = serde_json::from_value(c["roster"].clone())
                    .map_err(|_| "Invalid native magnet roster")?;
                if self.state.magnet_roster.len() > 8
                    || !self.state.magnet_roster.contains(&self.state.magnet_local)
                    || self
                        .state
                        .magnet_roster
                        .iter()
                        .enumerate()
                        .any(|(i, id)| self.state.magnet_roster[..i].contains(id))
                {
                    return Err("Native magnet frozen roster is invalid");
                }
            }
            "magnet-room" => {
                self.state.magnet_present = serde_json::from_value(c["present"].clone())
                    .map_err(|_| "Invalid native magnet present roster")?;
                if self.state.magnet_present.len() > 8 {
                    return Err("Native magnet present roster budget");
                }
                self.state.magnet_finished = RankFinishes::from_wire(c.get("finished"));
            }
            "queue-magnet-input" => {
                value = json!(false);
                if let Some(magnet) = &self.state.magnet {
                    if magnet.aiming()
                        || !self.state.magnet_input.is_empty()
                        || boolean_or_false(&c["down"])
                            && get_native(self.driver.kernel(), 0, 240, 1)?[0] == 5.
                    {
                        if self.state.magnet_input.len() >= 512 {
                            return Err("Native magnet pending input budget");
                        }
                        self.state.magnet_input.push(boolean_or_false(&c["down"]));
                        value = json!(true);
                    }
                }
            }
            "cancel-magnet-input" => {
                self.state.magnet_input.clear();
                self.cancel_mode_input(time)?;
            }
            "magnet-frame" => self.apply_magnet_frame(
                time,
                MagnetPeer::from_commands(&c["peers"]),
                c["rank"].as_f64(),
            )?,
            "magnet-input" => {
                value = json!(self.apply_magnet_input(time, boolean_or_false(&c["down"]))?)
            }
            "driving-command" => {
                let command = &c["command"];
                let kind = text_or_empty(&command["kind"]);
                let (code, arg) = match kind {
                    "drift-start" => (Some(0), number_or_zero(&command["direction"])),
                    "drift-stop" => (
                        Some(1),
                        f64::from(boolean_or_false(&command["active"]) as u8),
                    ),
                    "forward-down" => (Some(2), 0.),
                    "forward-up" => (Some(3), 0.),
                    "reverse-down" => (Some(4), 0.),
                    "reverse-up" => (Some(5), 0.),
                    "use-item-or-booster" => (Some(6), 0.),
                    "reorder-items" => (Some(7), 0.),
                    "reset" => (Some(8), 0.),
                    "instant-acceleration" => (Some(9), 0.),
                    "unsupported-action" => (Some(10), number_or_zero(&command["action"])),
                    _ => (None, 0.),
                };
                if let Some(code) = code {
                    value = self.apply_driving_command(
                        code,
                        arg,
                        input,
                        time,
                        forward_reverse_swapped,
                    )?;
                }
            }
            "item-driver" => {
                self.state.item_race = boolean_or_false(&c["itemRace"]);
                self.sync_policy()?;
            }
            _ => return Err("Unknown native multiplayer semantic command"),
        }
        Ok(value)
    }
    pub fn apply_driving_command(
        &mut self,
        code: u32,
        arg: f64,
        input: &[f64],
        time: f64,
        forward_reverse_swapped: bool,
    ) -> Result<Value> {
        if code == 8 {
            return Ok(json!(self.request_reset(true, time)?));
        }
        if self.state.life.state >= 3 {
            return Ok(Value::Null);
        }
        if code == 10 {
            if [25., 26.].contains(&arg) {
                let available = self.active_ability_allowed()
                    && get_native(self.driver.kernel(), 1, 12, 1)?[0] == 0.
                    && get_native(self.driver.kernel(), 1, 14, 1)?[0] == 0.
                    && get_native(self.driver.kernel(), 1, 29, 1)?[0] == 0.
                    && get_native(self.driver.kernel(), 0, 32 + 63, 1)?[0] == 0.;
                if let Some(lte) = &mut self.state.lte {
                    let mut mode = self.driver.kernel().buffer(1, 4, 0, 0, 64, None)?;
                    lte.from_core(&mode);
                    let value = lte
                        .command(&json!({
                            "op": "dispatch",
                            "kind": "unsupported-action",
                            "action": arg,
                            "direction": if arg == 25. { 1. } else { -1. },
                            "time": time,
                            "available": available
                        }))
                        .map_err(|_| "LTE input rejected")?;
                    lte.to_core(&mut mode);
                    self.driver.kernel().buffer(1, 4, 0, 0, 64, Some(&mode))?;
                    return Ok(value);
                }
            }
            return Ok(Value::Null);
        }
        self.driver.driving_command(
            code,
            arg,
            input,
            self.early_booster_window(time),
            forward_reverse_swapped,
        )?;
        Ok(Value::Null)
    }
    fn apply_magnet_frame(
        &mut self,
        time: f64,
        peers: Vec<MagnetPeer>,
        rank: Option<f64>,
    ) -> Result<()> {
        self.state.magnet_peers = peers;
        self.state.magnet_rank = rank;
        let active = self.active_ability_allowed();
        let body = MagnetBody::from_words(&get_native(self.driver.kernel(), 0, 0, 18)?);
        if let Some(magnet) = &mut self.state.magnet {
            if active {
                magnet.update(time, body, &self.state.magnet_peers);
            } else {
                magnet.cancel(time);
            }
        }
        self.sync_policy()
    }

    fn apply_magnet_input(&mut self, time: f64, down: bool) -> Result<bool> {
        let active = self.active_ability_allowed();
        let body = MagnetBody::from_words(&get_native(self.driver.kernel(), 0, 0, 18)?);
        let pressed = if let Some(magnet) = &mut self.state.magnet {
            let consumed = if active && down && !magnet.aiming_or_using() {
                command_native(self.driver.kernel(), 26, 5., 0)? != 0
            } else {
                false
            };
            magnet
                .press(time, body, &self.state.magnet_peers, active, down, consumed)
                .map_err(|_| "Magnet input rejected")?
        } else {
            false
        };
        self.sync_policy()?;
        Ok(pressed)
    }

    pub(crate) fn update_native_magnet(
        &mut self,
        time: f64,
        remote: Vec<MagnetRankRow>,
    ) -> Result<()> {
        if self.state.magnet.is_none() {
            return Ok(());
        }
        let mut rows = self
            .state
            .ai
            .as_ref()
            .map(|fleet| {
                self.ai_context.magnet_rows(
                    fleet,
                    self.driver.kernel(),
                    |id, position, distance, lap| MagnetRankRow {
                        id,
                        position,
                        capture: RankCapture::Current(RankProgress::from_route(
                            distance, lap, None,
                        )),
                    },
                )
            })
            .transpose()?
            .unwrap_or_default();
        rows.extend(remote);
        let (peers, rank) = self.native_magnet_frame(&rows)?;
        self.apply_magnet_frame(time, peers, rank)?;
        for down in std::mem::take(&mut self.state.magnet_input) {
            self.apply_magnet_input(time, down)?;
        }
        Ok(())
    }

    fn native_magnet_frame(
        &mut self,
        rows: &[MagnetRankRow],
    ) -> Result<(Vec<MagnetPeer>, Option<f64>)> {
        let [body_x, body_y, body_z] = self.item_body()?.position();
        let identity = self.state.random.as_ref().and_then(RandomAbility::draws);
        let sight = identity.is_some_and(|draws| {
            draws.get(&self.state.magnet_local).map(String::as_str) != Some("short-sight")
                && draws
                    .iter()
                    .any(|(id, ability)| id != &self.state.magnet_local && ability == "short-sight")
        });
        let mut peers = vec![];
        for row in rows {
            let Some([x, y, z]) = row.position else {
                continue;
            };
            if identity.is_some_and(|draws| {
                row.id != self.state.magnet_local
                    && draws.get(&row.id).map(String::as_str) == Some("invisibility")
            }) {
                continue;
            }
            if sight
                && crate::race_transfer::number_hypot3(x - body_x, y - body_y, z - body_z) > 30.
            {
                continue;
            }
            peers.push(MagnetPeer::new(row.id.clone(), [x, y, z]));
        }
        let route = self.driver.route()?;
        let elapsed = (self.state.natural_finish || self.state.authoritative_finish).then(|| {
            self.state
                .forced_elapsed
                .unwrap_or(self.state.life.finished_elapsed_ms)
        });
        let progress = RankProgress::from_route(route[4], route[1], elapsed);
        let samples: Vec<_> = self
            .state
            .magnet_roster
            .iter()
            .filter(|id| self.state.magnet_present.contains(id))
            .map(|id| RankSample {
                id,
                progress: if id == &self.state.magnet_local {
                    Some(progress)
                } else {
                    rows.iter()
                        .rev()
                        .find(|row| row.id == *id && !matches!(row.capture, RankCapture::Missing))
                        .and_then(|row| row.capture.progress())
                },
            })
            .collect();
        let rank = self
            .state
            .magnet_finished
            .local_rank(&samples, &self.state.magnet_local)?;
        Ok((peers, rank))
    }

    pub fn observation(&mut self, time: f64) -> Result<Value> {
        let route = self.driver.route()?;
        let ai = self
            .state
            .ai
            .as_ref()
            .map(|fleet| self.ai_context.observe(fleet, self.driver.kernel()))
            .transpose()?;
        let progress = if self.state.natural_finish || self.state.authoritative_finish {
            json!({"distance":route[4],"lap":route[1],"finishElapsedMs":self.state.forced_elapsed.unwrap_or(self.state.life.finished_elapsed_ms)})
        } else {
            json!({"distance":route[4],"lap":route[1]})
        };
        Ok(
            json!({"startScheduled":self.state.scheduled,"scheduledStartAtMs":self.start_at(),"clockOriginMs":self.state.clock_origin,"elapsedMs":self.elapsed(time),"lifecycle":self.state.life,"bestLapMs":self.state.best_lap_ms,"naturallyFinished":self.state.natural_finish,"authoritativeFinished":self.state.authoritative_finish,"forcedElapsedMs":self.state.forced_elapsed,"boostGaugeFull":self.state.gauge_full,"lowSpeedResetStartedAtMs":self.state.low_speed_started,"resetState":{"phase":self.driver.reset_phase,"startMs":self.driver.reset_start},"warp":self.state.warp,"progress":progress,"activeAbilityAllowed":self.active_ability_allowed(),"drivingStarted":self.state.driving_started,"resultsReady":self.state.results_ready,"ai":ai,"weather":self.state.weather,"remoteFrameUpdated":self.state.pairing.as_ref().is_some_and(|pair|pair.updated)}),
        )
    }
}

pub(crate) fn driver_command_native<K: core::Kernel>(
    driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    giant: Option<&mut Giant>,
    c: &Value,
    input: &[f64],
) -> Result<Option<Value>> {
    let time = number_or_zero(&c["time"]);
    let mut value = Value::Null;
    match text_or_empty(&c["op"]) {
        "practice-blocked" => value = json!(driver.reset_phase != 0. || !driver.interaction),
        "practice-cancel-controls" => driver.kernel().physics(|phase| {
            phase.stop_drift();
            phase.clear_pending_start();
            Ok(())
        })?,
        "item-contact-state" => {
            let (allowed, suppressed) = driver.item_contact_state()?;
            value = json!({"canReceive":allowed,"steeringSuppressed":suppressed});
        }
        "ai-local-effects" => {
            match text_or_empty(&c["action"]) {
                "hit" => {
                    if giant.is_some() && text_or_empty(&c["name"]) == "robotBeam" {
                        return Err("Invalid native item body scale");
                    }
                    let event = c["eventId"]
                        .as_u64()
                        .filter(|v| *v <= u32::MAX as u64)
                        .ok_or("Invalid native item effect identity")?
                        as u32;
                    let until = c["until"]
                        .as_f64()
                        .ok_or("Invalid native item effect deadline")?;
                    driver.local_item_hit(
                        text_or_empty(&c["name"]),
                        event,
                        until,
                        c["at"].as_f64(),
                    )?;
                }
                "update" => driver.local_item_update(
                    c["time"]
                        .as_f64()
                        .ok_or("Invalid native item effect clock")?,
                )?,
                "dispose" => driver.dispose_local_items()?,
                "observe" => {}
                _ => return Err("Invalid native item effect action"),
            }
            let state = driver.local_item_effects_state();
            value = json!({"frostFactor":state[0],"frostCount":state[1],"lockCount":state[2],"robotActive":state[3]!=0.,"locked":state[4]!=0.,"flattened":state[5]!=0.});
        }
        "track-reset" => driver.reset_track_render()?,
        "track-rebase" => driver.rebase_moving_road()?,
        "clear-giant-effects" => {
            if giant.is_some() {
                driver.reset_visual_scale_effects();
                put_native(driver.kernel(), 0, 32 + 74, &[0., 0.])?;
                put_native(driver.kernel(), 1, 28, &[0., 0.])?;
                put_native(driver.kernel(), 1, 31, &[0.])?;
            }
        }
        "drift-infinite" => {
            let result = driver.kernel().drift_command(&c["command"])?;
            let state = driver.kernel().drift_command(&json!({"op":"snapshot"}))?;
            value = json!({"result":result,"state":state});
        }

        "item-slots" => {
            let slots = c["slots"].as_array().ok_or("Invalid native inventory")?;
            let count = get_native(driver.kernel(), 0, 308, 1)?[0] as usize;
            if slots.len() != count
                || slots
                    .iter()
                    .any(|v| v.as_i64().is_none_or(|n| n < -1 || n > 255))
            {
                return Err("Invalid native inventory");
            }
            let slots: Vec<f64> = slots.iter().map(|v| v.as_f64().unwrap()).collect();
            put_native(driver.kernel(), 0, 240, &slots)?;
        }
        "item-drag" => {
            let drag = number_or_zero(&c["value"]);
            if !drag.is_finite() || drag < 0. || !(drag as f32).is_finite() {
                return Err("Invalid live drag factor");
            }
            put_native(driver.kernel(), 0, 32 + 41, &[drag])?;
        }
        "item-affect" => driver.map_item_affect(
            text_or_empty(&c["kind"]) == "banana",
            boolean_or_false(&c["active"]),
        )?,
        "item-pose" => {
            let p = &c["position"];
            let pos = [
                number_or_zero(&p["x"]),
                number_or_zero(&p["y"]),
                number_or_zero(&p["z"]),
            ];
            let basis = c.get("basis").filter(|v| !v.is_null()).map(|v| {
                let mut out = vec![];
                for key in ["right", "forward", "up"] {
                    out.extend([
                        number_or_zero(&v[key]["x"]),
                        number_or_zero(&v[key]["y"]),
                        number_or_zero(&v[key]["z"]),
                    ]);
                }
                out
            });
            driver.apply_item_pose(&pos, basis.as_deref())?;
        }
        "consume-item" => {
            value = json!(command_native(driver.kernel(), 26, number_or_zero(&c["item"]), 0)? != 0)
        }
        "grant-booster" => value = json!(command_native(driver.kernel(), 81, 0., 0)? != 0),
        "start-normal-booster" => {
            let supplied = &c["input"];
            let mut controls = input.to_vec();
            for (index, key) in ["forward", "reverse", "steer", "rawSteer"]
                .iter()
                .enumerate()
            {
                if let Some(v) = supplied[*key].as_f64() {
                    if !v.is_finite() {
                        return Err("Invalid native booster input");
                    }
                    controls[index] = v;
                }
            }
            driver.input(&controls)?;
            value = json!(
                command_native(
                    driver.kernel(),
                    27,
                    0.,
                    boolean_or_false(&c["force"]) as u32
                )? != 0
            );
        }
        "play-booster" => {
            if get_native(driver.kernel(), 1, 12, 1)?[0] != 0.
                && boolean_or_false(&c["input"]["rawDriftHeld"])
            {
                put_native(driver.kernel(), 0, 67, &[18., 1000.])?;
                put_native(driver.kernel(), 0, 225, &[0.])?;
            }
        }
        "driving-scales" => {
            let f = |x: f64| x as f32 as f64;
            let drag = number_or_zero(&c["catchupDrag"]);
            let steer = number_or_zero(&c["catchupSteering"]);
            let draft = number_or_zero(&c["draftAcceleration"]);
            let duration = c["chargerDuration"].as_f64();
            if !drag.is_finite()
                || drag < f(0.85)
                || drag > 1.
                || !steer.is_finite()
                || steer < f(0.95)
                || steer > 1.
                || !draft.is_finite()
                || !(1. ..=4.).contains(&draft)
                || duration.is_some_and(|v| ![1., f(1.2), f(1.4), f(1.8)].contains(&v))
            {
                return Err("Invalid multiplayer driving scales");
            }
            put_native(driver.kernel(), 0, 118, &[f(drag), f(steer), f(draft)])?;
            if get_native(driver.kernel(), 0, 307, 1)?[0] != 0. {
                driver
                    .kernel()
                    .drift_command(&json!({"op":"draft","on":draft>1.}))?;
            }
            if let Some(duration) = duration {
                put_native(driver.kernel(), 0, 121, &[f(duration)])?;
            }
        }
        "dual-boost-auto" => {
            driver.set_dual_boost_automatic(
                boolean_or_false(&c["value"]),
                boolean_or_false(&c["arm"]),
            );
        }
        "visual-scale-mode" => {
            let mode = number_or_zero(&c["mode"]);
            let f = |x: f64| x as f32 as f64;
            let scale = if mode == 1. {
                [f(1.2), f(1.2), f(0.2)]
            } else {
                [f(0.2), f(1.2), f(1.2)]
            };
            driver.set_visual_scale(scale);
            if let Some(giant) = giant {
                giant
                    .command(
                        &json!({"op":"flatten","scale":{"x":scale[0],"y":scale[1],"z":scale[2]}}),
                    )
                    .map_err(|_| "Native Giant flatten rejected")?;
            } else {
                let at = get_native(driver.kernel(), 0, 51, 1)?[0];
                driver.events.extend([1., at, mode, 0., 0., 0.]);
            }
        }
        "team-target" => driver.enqueue_team_target(number_or_zero(&c["target"]))?,
        "team-charge" => value = json!(driver.consume_team_charge()?),
        "map-affect" => {
            let anchor = c["anchor"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .map(|x| x.as_f64().unwrap_or(0.))
                        .collect::<Vec<_>>()
                })
                .map(|v| v.try_into().map_err(|_| "Invalid native affect anchor"))
                .transpose()?;
            let kind = match text_or_empty(&c["kind"]) {
                "banana" => 1,
                "waterMine" => 2,
                "mineHidden" => 5,
                _ => 0,
            };
            let matrix = driver.map_affect(
                number_or_zero(&c["scene"]) as u32,
                number_or_zero(&c["node"]) as u32,
                kind,
                time,
                anchor,
            )?;
            value = json!(matrix);
        }
        "map-authority" => {
            use openkart_simulation::track::MapItemKind;
            let kind = match c["kind"].as_str() {
                None if c["kind"].is_null() => None,
                Some("forceZone") => Some(MapItemKind::ForceZone),
                Some("mineHidden") => Some(MapItemKind::HiddenMine),
                _ => return Err("Invalid native map authority kind"),
            };
            driver.map_authority(boolean_or_false(&c["enabled"]), kind);
        }
        "map-contacts" => value = json!(driver.pending_map_contacts()),
        "map-contact-result" => {
            value = json!(driver.resolve_map_contact(
                number_or_zero(&c["index"]) as u32,
                number_or_zero(&c["token"]) as u32,
                text_or_empty(&c["outcome"]),
                number_or_zero(&c["at"])
            )?)
        }
        "map-item-anchor" => value = json!(driver.kart_anchor(boolean_or_false(&c["upright"]))?),
        "map-item-place" => {
            let anchor: Vec<f64> = serde_json::from_value(c["anchor"].clone())
                .map_err(|_| "Invalid item placement anchor")?;
            let anchor: [f64; 16] = anchor
                .try_into()
                .map_err(|_| "Invalid item placement anchor")?;
            let convert = [
                1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
            ];
            value = json!(core::matrix_multiply(convert, anchor));
        }
        "release-item-model" => driver.release_dynamic_affect(number_or_zero(&c["scene"]) as u32),
        _ => return Ok(None),
    }
    Ok(Some(value))
}

// Optimization note (native-mode-register-columns): these are original authoritative
// Kart/Step SoA registers, accessed through the phase's explicit typed Kernel;
// no numeric command packet crosses the host boundary. Named per-mode field
// methods may remove the remaining bounded register slices (NOT_MEASURED), but
// must preserve Number bits, short-circuit/error order, inventory consumption,
// compensation and checkpoint/reliable-message ordering before replacement.
fn get_native<K: core::Kernel>(
    kernel: &mut K,
    kind: u32,
    offset: usize,
    count: usize,
) -> Result<Vec<f64>> {
    kernel.buffer(1, kind, 0, offset, count, None)
}
fn put_native<K: core::Kernel>(
    kernel: &mut K,
    kind: u32,
    offset: usize,
    values: &[f64],
) -> Result<()> {
    kernel
        .buffer(1, kind, 0, offset, values.len(), Some(values))
        .map(|_| ())
}
fn command_native<K: core::Kernel>(
    kernel: &mut K,
    op: u32,
    delta: f64,
    parameter: u32,
) -> Result<u32> {
    kernel.command(op, delta, parameter)
}

fn teleport_checkpoint_native<K: core::Kernel>(
    driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
    transfer: &crate::race_transfer::Bindings,
    time: f64,
) -> Result<bool> {
    let velocity = get_native(driver.kernel(), 0, 3, 3)?;
    if velocity.iter().any(|v| !v.is_finite()) {
        return Ok(false);
    }
    let speed =
        crate::race_transfer::number_hypot3(velocity[0], velocity[1], velocity[2]) as f32 as f64;
    if !speed.is_finite() {
        return Ok(false);
    }
    let raw = get_native(driver.kernel(), 0, 257, 2)?;
    let shape = [
        raw[0] * driver.collision_scale()[0],
        raw[1] * driver.collision_scale()[1],
        driver.frame_collision_shape()[2],
    ];
    let actor = driver.actor;
    let Some(frame) = transfer.next_checkpoint_kernel(driver.kernel(), actor, shape)? else {
        return Ok(false);
    };
    let length = crate::race_transfer::number_hypot3(frame[3], frame[4], frame[5]);
    if !length.is_finite() || length == 0. {
        return Err("Invalid warp speed or exit direction");
    }
    put_native(
        driver.kernel(),
        0,
        3,
        &[
            (frame[3] / length * speed) as f32 as f64,
            (frame[4] / length * speed) as f32 as f64,
            (frame[5] / length * speed) as f32 as f64,
            0.,
            0.,
            0.,
        ],
    )?;
    driver.complete_checkpoint_pose(&frame, false)?;
    driver.synchronize_clock(time, true)?;
    Ok(true)
}

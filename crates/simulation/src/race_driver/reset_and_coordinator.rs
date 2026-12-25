use super::*;

impl<K: crate::app_runtime::Kernel> DriverKernel<'_, K> {
    pub fn has_used_speed_booster(&mut self) -> Result<bool> {
        Ok(self.values(RuntimeField::ResultBoosterCount.word(), 1)?[0] > 0.)
    }

    pub fn cancel(&mut self, preserve: bool) -> Result<()> {
        if preserve {
            return Ok(());
        }
        self.cancel_boost()?;
        self.kernel.physics(|p| {
            p.stop_drift();
            Ok(())
        })?;
        self.kernel.physics(|p| {
            p.clear_pending_start();
            Ok(())
        })?;
        self.set_flag(Flag::TriggerPhase, false)?;
        self.set_flag(Flag::OneSubstepDrift, false)?;
        self.put(kart_word::DRIFTING, &[0., 0.])
    }
    pub fn driving_command(
        &mut self,
        code: u32,
        direction: f64,
        input: &[f64],
        start_window: bool,
        forward_reverse_swapped: bool,
    ) -> Result<bool> {
        self.apply_driving_command(
            code,
            direction,
            input,
            start_window,
            forward_reverse_swapped,
            true,
        )
    }

    pub fn touch_forward_command(&mut self, down: bool, input: &[f64]) -> Result<()> {
        // Touch assist synthesizes a Forward pulse to consume the small boost.
        // The pulse is not a driver input edge for the normal booster display.
        let code = if down { 2 } else { 3 };
        self.apply_driving_command(code, 0., input, false, false, false)?;
        Ok(())
    }

    fn apply_driving_command(
        &mut self,
        code: u32,
        direction: f64,
        input: &[f64],
        start_window: bool,
        forward_reverse_swapped: bool,
        from_driver: bool,
    ) -> Result<bool> {
        self.input(input)?;
        // Driving codes 3 and 4 are the Forward release and Reverse press edges.
        if from_driver && matches!(code, 3 | 4) {
            self.kernel.physics(|p| {
                p.cancel_booster_hud();
                Ok(())
            })?;
        }
        match code {
            0 | 1 => self.kernel.physics(|p| {
                p.kart_mut().set_drift_pressed(code == 0, direction);
                Ok(())
            })?,
            2 | 3 => self.kernel.physics(|p| {
                p.kart_mut().set_forward_pressed(code == 2);
                Ok(())
            })?,
            4 if forward_reverse_swapped => {
                self.kernel.physics(|p| {
                    p.start_button_boost();
                    Ok(())
                })?;
            }
            6 => {
                self.kernel.physics(|p| {
                    p.normal_booster(false)?;
                    p.arm_dual();
                    Ok(())
                })?;
            }
            7 => {
                self.kernel.physics(|p| {
                    p.reorder()?;
                    Ok(())
                })?;
            }
            8 => return Ok(true),
            9 => {
                self.kernel.physics(|p| {
                    p.kart_mut().try_instant_acceleration();
                    Ok(())
                })?;
            }
            _ => {}
        }
        if code == 2 || code == 3 {
            if start_window {
                if self.values(kart_word::DRIFT_INFINITE_CHARGE, 1)?[0] != 0.
                    && self.values(RuntimeField::PhysicsState.word(), 1)?[0] == 0.
                {
                    return Err("Infinite drift boost requires a valid start delta.");
                }
                self.kernel.physics(|p| {
                    p.start_booster();
                    Ok(())
                })?;
            }
            if code == 2 && self.flag(Flag::RaceMotionLocked)? && input[5] != 0. {
                self.put(RuntimeField::PhysicsState.word(), &[18., 1000.])?;
                self.put(kart_word::BOOST_SECONDS, &[0.])?;
            }
        }
        Ok(false)
    }
    pub fn request_reset(&mut self, manual: bool) -> Result<bool> {
        if self.driver.reset_phase != 0. || manual && self.flag(Flag::FullPhysicsBypass)? {
            return Ok(false);
        }
        if self.driver.wrong_way.state != 0 && self.driver.wrong_way_visible {
            let at = self.values(RuntimeField::CurrentUpdateMs.word(), 1)?[0];
            self.driver.events.extend([11., at, 0., 0., 0., 0.]);
        }
        self.driver.wrong_way.reset();
        if self.values(kart_word::DRIFT_INFINITE_CHARGE, 1)?[0] != 0. {
            self.kernel
                .drift_command(&serde_json::json!({"op":"clear"}))?;
        }
        self.cancel_boost()?;
        self.set_flag(Flag::FullPhysicsBypass, true)?;
        self.driver.interaction = false;
        self.set_flag(Flag::InteractionActive, false)?;
        let config = self.values(kart_word::WALL_COLL_GAUGE_COOLDOWN_TIME, 1)?[0];
        if crate::app_runtime::number_word(config) != 0 {
            self.put(RuntimeField::WallCollisionAnchorMs.word(), &[0.])?;
            if manual {
                self.put(RuntimeField::ResetRefillInitial.word(), &[0., 0., 0.])?;
            } else {
                if self.flag(Flag::DriftGaugeWindow)? {
                    self.kernel.physics(|p| {
                        p.commit_gauge();
                        Ok(())
                    })?;
                }
                let value = self.values(RuntimeField::CurrentUpdateMs.word(), 1)?;
                self.put(RuntimeField::ResetRefillAnchorMs.word(), &value)?;
                let gauge = self.values(RuntimeField::CommittedGauge.word(), 1)?[0];
                let max = self.values(kart_word::DRIFT_MAX_GAUGE, 1)?[0];
                if gauge != crate::f(max) {
                    self.put(
                        RuntimeField::ResetRefillInitial.word(),
                        &[crate::f(1.01), crate::f(1.01)],
                    )?;
                } else {
                    self.put(RuntimeField::ResetRefillInitial.word(), &[0., 0., 0.])?;
                }
            }
        }
        self.driver.reset_phase = 1.;
        self.driver.reset_start = 0.;
        Ok(true)
    }
    pub fn reset_tick(&mut self, time: f64) -> Result<()> {
        let timeline = self.kernel.route(|track| {
            track.reset_timeline(self.driver.reset_phase, self.driver.reset_start, time)
        })?;
        self.driver.reset_phase = timeline.phase;
        self.driver.reset_start = timeline.start;
        for &action in timeline.actions() {
            match action as u32 {
                0 => {
                    self.driver.interaction = true;
                    self.set_flag(Flag::InteractionActive, true)?;
                }
                1 => self.set_flag(Flag::FullPhysicsBypass, true)?,
                2 => self.checkpoint_pose()?,
                3 => self.set_flag(Flag::FullPhysicsBypass, false)?,
                _ => return Err("Invalid native reset action"),
            }
        }
        Ok(())
    }
    pub(super) fn checkpoint_pose(&mut self) -> Result<()> {
        let actor = self.driver.actor;
        let pose = self.kernel.route(|track| track.checkpoint_pose(actor))?;
        let surface = self.route_surface()?;
        self.kernel.route(|track| track.commit_checkpoint(actor))?;
        self.cancel_boost()?;
        self.driver.pose_revision = self
            .pose_revision
            .checked_add(1)
            .ok_or("Pose revision exhausted")?;
        self.put(kart_word::POSITION, &pose.position)?;
        self.put(kart_word::FORWARD, &pose.forward)?;
        self.put(kart_word::UP, &pose.up)?;
        // Preserve the existing track-coordinate cross product and signed zeros.
        let forward = [pose.forward[0], crate::f(-pose.forward[2]), pose.forward[1]];
        let up = [pose.up[0], crate::f(-pose.up[2]), pose.up[1]];
        let cross = crate::cross(forward, up);
        self.put(
            kart_word::RIGHT,
            &[
                crate::f(-cross[0]),
                crate::f(-cross[2]),
                crate::f(-crate::f(-cross[1])),
            ],
        )?;
        self.put(kart_word::VELOCITY, &[0.; 6])?;
        self.driver.previous.copy_from_slice(&pose.position);
        if matches!(surface.as_str(), "rail" | "rail, norain") {
            self.kernel.physics(|p| {
                p.reenter_rail_after_reset();
                Ok(())
            })?;
        }
        Ok(())
    }
    pub fn low_height_reset_pose(&mut self) -> Result<()> {
        self.put(kart_word::POSITION_Y, &[0.])?;
        self.put(kart_word::VELOCITY, &[0.; 6])?;
        let position = self.position()?;
        self.driver.previous.copy_from_slice(&position);
        Ok(())
    }
    pub fn restore_interaction(&mut self) -> Result<()> {
        self.driver.interaction = true;
        self.set_flag(Flag::InteractionActive, true)
    }
    pub fn warp_presentation(&mut self, active: bool) -> Result<()> {
        self.driver.interaction = !active;
        self.set_flag(Flag::InteractionActive, !active)
    }
    pub fn complete_checkpoint_pose(&mut self, pose: &[f64], clear: bool) -> Result<()> {
        if pose.len() != 9 || pose.iter().any(|v| !v.is_finite()) {
            return Err("Invalid native checkpoint pose");
        }
        self.cancel_ground_boost()?;
        self.driver.pose_revision = self
            .pose_revision
            .checked_add(1)
            .ok_or("Pose revision exhausted")?;
        self.put(kart_word::POSITION, &pose[..3])?;
        self.put(kart_word::FORWARD, &pose[3..6])?;
        self.put(kart_word::UP, &pose[6..9])?;
        let forward = [pose[3], crate::f(-pose[5]), pose[4]];
        let up = [pose[6], crate::f(-pose[8]), pose[7]];
        let cross = crate::cross(forward, up);
        self.put(
            9,
            &[
                crate::f(-cross[0]),
                crate::f(-cross[2]),
                crate::f(-crate::f(-cross[1])),
            ],
        )?;
        if clear {
            self.put(kart_word::VELOCITY, &[0.; 6])?;
        }
        self.driver.previous.copy_from_slice(&pose[..3]);
        Ok(())
    }
    /// A golden restart reuses the frozen authored grid inside this same Driver.
    /// Do not recreate physics, inventory, map resources or the scene lease.
    pub fn restore_grid_pose(&mut self, pose: &[f64; 9], time: f64) -> Result<()> {
        self.driver.reset_phase = 0.;
        self.driver.reset_start = 0.;
        if self.driver.wrong_way.state != 0 && self.driver.wrong_way_visible {
            self.driver.events.extend([11., time, 0., 0., 0., 0.]);
        }
        self.driver.wrong_way.reset();
        self.set_flag(Flag::FullPhysicsBypass, false)?;
        self.restore_interaction()?;
        self.cancel(false)?;
        self.input(&[0.; 5])?;
        self.complete_checkpoint_pose(pose, true)?;
        self.put(RuntimeField::LocalForwardSpeed.word(), &[0., 0.])?;
        let position = self.position()?;
        self.kernel
            .route(|phase| phase.initialize(self.driver.actor, position))?;
        for item in &mut self.driver.maps {
            item.invalidate_contact();
        }
        self.driver.paired = false;
        self.driver.committed = false;
        self.synchronize_clock(time, false)
    }
    pub fn coordinator(&mut self, time: f64, input: &[f64]) -> Result<()> {
        self.coordinator_with_ai(time, input, |_, _| Ok(()))
    }
    pub fn coordinator_with_ai(
        &mut self,
        time: f64,
        input: &[f64],
        ai: impl FnMut(u32, &mut DriverKernel<'_, K>) -> Result<()>,
    ) -> Result<()> {
        self.coordinator_with_surfaces(time, input, ai, |_, _| Ok(()))
    }
    pub fn coordinator_with_surfaces(
        &mut self,
        time: f64,
        input: &[f64],
        ai: impl FnMut(u32, &mut DriverKernel<'_, K>) -> Result<()>,
        surface: impl FnMut(&RouteEvent, &mut DriverKernel<'_, K>) -> Result<()>,
    ) -> Result<()> {
        self.coordinator_with_policy(time, input, ai, surface, |_| Ok(()))
    }
    pub fn coordinator_with_policy(
        &mut self,
        time: f64,
        input: &[f64],
        ai: impl FnMut(u32, &mut DriverKernel<'_, K>) -> Result<()>,
        surface: impl FnMut(&RouteEvent, &mut DriverKernel<'_, K>) -> Result<()>,
        policy: impl FnMut(crate::app_runtime::ModeFrame<'_>) -> Result<()>,
    ) -> Result<()> {
        self.coordinator_with_handlers(time, input, ai, surface, policy, |_, _| Ok(()))
    }
    pub fn coordinator_with_handlers(
        &mut self,
        time: f64,
        input: &[f64],
        mut ai: impl FnMut(u32, &mut DriverKernel<'_, K>) -> Result<()>,
        mut surface: impl FnMut(&RouteEvent, &mut DriverKernel<'_, K>) -> Result<()>,
        policy: impl FnMut(crate::app_runtime::ModeFrame<'_>) -> Result<()>,
        mut actors: impl FnMut(u32, &mut DriverKernel<'_, K>) -> Result<()>,
    ) -> Result<()> {
        self.driver.require_route_listeners()?;
        self.driver.route_events.clear();
        let scale = self.collision_scale();
        self.driver
            .packet
            .prepare_frame(time, input, scale, &self.driver.team_queue);
        self.capability_io()?;
        // Player physics consumes the snapshot committed on the previous frame.
        self.kernel.physics(|p| {
            p.use_obstacle_snapshot(self.driver.obstacle.filter(|_| self.driver.committed));
            Ok(())
        })?;
        let t0 = if self.driver.gate_passes.is_some() {
            self.retained_interval(crate::app_runtime::number_word(time))?
                .1 as f64
        } else {
            time
        };
        let result = self
            .kernel
            .drive_frame(self.driver.packet.as_wire(), policy)?;
        self.driver.packet.accept_header(&result.header);
        self.driver.elapsed = result.elapsed;
        // The kernel publishes append/pop decisions after native team-gauge
        // arithmetic. This resident queue preserves original append-before-pop.
        if result.commands & 2 != 0 {
            let target = self.values(kart_word::TEAM_QUEUE_APPEND, 1)?[0];
            self.driver.team_queue.push(target);
        }
        if result.commands & 1 != 0 && !self.driver.team_queue.is_empty() {
            self.driver.team_queue.remove(0);
        }
        self.driver.events.extend_from_slice(&result.events);
        // Obstacle slots follow the player, retaining previous-render
        // scene matrices. Track/course slots have no stateful handler here.
        let _position = self.position()?;
        if self.driver.obstacle.is_some() && !self.driver.shared_course {
            let paired_position = self.position()?;
            self.kernel.obstacle_position(paired_position)?;
            if self
                .kernel
                .obstacle_prepare(time as u32, self.driver.paired as u32)
                < 0
                || self.kernel.obstacle_update(time as u32) < 0
            {
                return Err("Native obstacle slot12 rejected");
            }
        }
        self.driver
            .track_events
            .slot12(self.kernel, crate::app_runtime::number_word(time))?;
        self.map_handlers(time, false)?;
        ai(0, self)?;
        actors(3, self)?;
        let position = self.position()?;
        // Course commit -> player update, then category-2 obstacle -> player pairing.
        let job = self
            .kernel
            .route(|phase| phase.begin_segment(self.driver.actor, self.driver.previous, position))
            .map_err(|_| "Native course handler rejected")?;
        loop {
            let status = self
                .kernel
                .route(|phase| {
                    let Some(passes) = self.driver.gate_passes.as_mut() else {
                        return Ok(phase.step_status(job));
                    };
                    Ok(phase.step_with_gates(job, |gate, fraction, lap, finish| {
                        passes.push(super::GatePass {
                            gate,
                            fraction,
                            lap,
                            finish,
                            t0,
                            t1: time,
                        });
                    }))
                })
                .unwrap_or(-1);
            if status == 0 {
                break;
            }
            if status < 0 {
                let _ = self.kernel.route(|phase| {
                    phase.cancel(job);
                    Ok(())
                });
                return Err("Native route transition rejected");
            }
            let event = self.route_event(status)?;
            if let Err(error) = self
                .apply_route_event(&event)
                .and_then(|_| surface(&event, self))
            {
                let _ = self.kernel.route(|phase| {
                    phase.cancel(job);
                    Ok(())
                });
                return Err(error);
            }
            self.driver.route_presentation.accept(&event);
            self.driver.route_events.push(event);
        }
        if self.driver.pending_warp_rail {
            self.driver.pending_warp_rail = false;
            for event in self.complete_warp_rail()? {
                surface(&event, self)?;
                self.driver.route_presentation.accept(&event);
                self.driver.route_events.push(event);
            }
        }
        for event in self.complete_contact_rail()? {
            self.apply_route_event(&event)?;
            surface(&event, self)?;
            self.driver.route_presentation.accept(&event);
            self.driver.route_events.push(event);
        }
        ai(1, self)?;
        actors(5, self)?;
        if self.driver.obstacle.is_some() && !self.driver.shared_course {
            let paired_position = self.position()?;
            self.kernel.obstacle_position(paired_position)?;
            if self.kernel.obstacle_pair() < 0 {
                return Err("Native obstacle pair rejected");
            }
            self.driver.paired = true;
        }
        let event_position = self.position()?;
        self.driver.track_events.register(
            self.kernel,
            event_position,
            crate::app_runtime::number_word(time),
        )?;
        self.map_handlers(time, true)?;
        ai(2, self)?;
        actors(4, self)?;
        // Original commit order: player position anchor before obstacle snapshot.
        let committed_position = self.position()?;
        self.driver.previous.copy_from_slice(&committed_position);
        if self.driver.obstacle.is_some() && !self.driver.shared_course {
            if self.kernel.obstacle_commit() < 0 {
                return Err("Native obstacle commit rejected");
            }
            self.driver.committed = true;
            self.kernel.physics(|p| {
                p.use_obstacle_snapshot(self.driver.obstacle);
                Ok(())
            })?;
        }
        self.driver.track_events.commit();
        Ok(())
    }
    pub fn mode_inventory(&mut self) -> Result<()> {
        self.driver.gauge_full = self.kernel.physics(|p| p.refresh_inventory())?;
        Ok(())
    }
    pub fn automatic_reset(&mut self) -> Result<bool> {
        let (body, time, protected) = self.kernel.physics(|p| {
            let protected = p.flag(Flag::RaceMotionLocked)
                || p.flag(Flag::FullPhysicsBypass)
                || p.flag(Flag::PressProtected1C0);
            Ok((p.body(), p.current_update_ms(), protected))
        })?;
        let check = self.driver.wrong_way_enabled
            && self.driver.interaction
            && self.driver.reset_phase == 0.
            && !protected;
        let wrong = self.kernel.route(|p| {
            p.with_direction_frames(self.driver.actor, |frames| {
                check && wrong_way::opposing(frames, body.forward, body.velocity)
            })
        })?;
        let previous = self.driver.wrong_way.state;
        let warning = self
            .driver
            .wrong_way
            .update(wrong, crate::app_runtime::number_word(time));
        if previous != warning && self.driver.wrong_way_visible {
            self.driver
                .events
                .extend([11., time, warning as f64, 0., 0., 0.]);
        }
        self.kernel.physics(|p| {
            let automatic = p.flag(Flag::AutomaticResetRequest);
            p.set_flag(Flag::AutomaticResetRequest, false);
            // A rail request survives a simultaneous automatic reset.
            if automatic {
                return Ok(true);
            }
            let rail = p.flag(Flag::RailResetRequest);
            p.set_flag(Flag::RailResetRequest, false);
            Ok(rail || warning == 2)
        })
    }
    pub fn observe(&mut self) -> Result<DriverObservation> {
        if let Some(basis) = self.driver.affect_basis {
            for column in 0..4 {
                let at = column * 4;
                self.driver.events.extend([
                    9.,
                    0.,
                    column as f64,
                    basis[at],
                    basis[at + 1],
                    basis[at + 2],
                ]);
            }
        }
        let (columns, io) = self.kernel.physics(|phase| {
            Ok((
                ObservationColumns::capture(phase.values(), phase.flags()),
                *phase.io(),
            ))
        })?;
        let packet = self.driver.packet.header();
        let route = self.kernel.route(|phase| phase.state(self.driver.actor))?;
        if self.driver.events.len() % 6 != 0 {
            return Err("Invalid native Driver event rows");
        }
        let effects = self
            .driver
            .events
            .chunks_exact(6)
            .map(|row| row.try_into().unwrap())
            .collect();
        self.driver.events.clear();
        Ok(DriverFrame {
            io,
            packet,
            route,
            reset_phase: self.driver.reset_phase,
            reset_start: self.driver.reset_start,
            interaction: self.driver.interaction,
            pose_revision: self.driver.pose_revision,
            elapsed: self.driver.elapsed,
            gauge_full: self.driver.gauge_full,
            effects,
        }
        .complete_with(columns))
    }
    pub fn snapshot(&mut self) -> Result<Vec<f64>> {
        self.observe().map(DriverObservation::into_wire)
    }
    pub fn read_frame(&mut self) -> Result<DriverFrame> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .frame()
    }
    pub fn read_compatibility_frame(&mut self) -> Result<DriverFrame> {
        let mut frame = self.read_frame()?;
        if self.driver.events.len() % 6 != 0 {
            return Err("Invalid native Driver event rows");
        }
        frame.effects.extend(
            self.driver
                .events
                .chunks_exact(6)
                .map(|row| <[f64; 6]>::try_from(row).unwrap()),
        );
        if let Some(basis) = self.driver.affect_basis {
            for column in 0..4 {
                let at = column * 4;
                frame.effects.push([
                    9.,
                    0.,
                    column as f64,
                    basis[at],
                    basis[at + 1],
                    basis[at + 2],
                ]);
            }
        }
        Ok(frame)
    }
    pub fn observe_frame(&mut self) -> Result<DriverFrame> {
        if let Some(basis) = self.driver.affect_basis {
            for column in 0..4 {
                let at = column * 4;
                self.driver.events.extend([
                    9.,
                    0.,
                    column as f64,
                    basis[at],
                    basis[at + 1],
                    basis[at + 2],
                ]);
            }
        }
        // Validate/read physics before route/event publication, as the raw ABI
        // does. Only the IO slice crosses this phase on the production path.
        let mut frame = self.read_frame()?;
        if self.driver.events.len() % 6 != 0 {
            return Err("Invalid native Driver event rows");
        }
        frame.effects.extend(
            self.driver
                .events
                .chunks_exact(6)
                .map(|row| <[f64; 6]>::try_from(row).unwrap()),
        );
        self.driver.events.clear();
        Ok(frame)
    }
    pub(super) fn capability_io(&mut self) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .capability_io()
    }
    pub(super) fn route_event(&mut self, status: i32) -> Result<RouteEvent> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .route_event(status)
    }
    pub fn route_surface(&mut self) -> Result<String> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .route_surface()
    }
    pub fn apply_route_event(&mut self, event: &RouteEvent) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .apply_route_event(event)
    }
    pub fn kart_anchor(&mut self, upright: bool) -> Result<[f64; 16]> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .kart_anchor(upright)
    }
    pub fn warp_next_frame(&mut self) -> Result<[f64; 9]> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .warp_next_frame()
    }
    pub(super) fn complete_contact_rail(&mut self) -> Result<Vec<RouteEvent>> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .complete_contact_rail()
    }
    pub(super) fn values(&mut self, offset: usize, count: usize) -> Result<Vec<f64>> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .values(offset, count)
    }
    pub(super) fn put(&mut self, offset: usize, values: &[f64]) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .put(offset, values)
    }
    pub(super) fn flag(&mut self, id: Flag) -> Result<bool> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .flag(id)
    }
    pub(super) fn set_flag(&mut self, id: Flag, value: bool) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .set_flag(id, value)
    }
    pub(super) fn position(&mut self) -> Result<[f64; 3]> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .position()
    }
    /// Current lap and the course target from a single resident route read.
    pub fn lap_progress(&mut self) -> Result<(f64, f64)> {
        self.kernel
            .route(|phase| phase.lap_progress(self.driver.actor))
    }

    pub fn route(&mut self) -> Result<Vec<f64>> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .route()
    }
    pub fn motion_lock(&mut self, locked: bool) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .motion_lock(locked)
    }
    pub fn acknowledge(&mut self, mask: u32) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .acknowledge(mask)
    }
    pub fn input(&mut self, input: &[f64]) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .input(input)
    }
    pub fn consume_team_charge(&mut self) -> Result<f64> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .consume_team_charge()
    }
    pub(super) fn cancel_boost(&mut self) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .cancel_boost()
    }
    fn retained_interval(&mut self, end: u32) -> Result<(u32, u32)> {
        let (last, limit) = self.kernel.physics(|phase| Ok(phase.clock_interval()))?;
        let start = if last == 0 || last >= end {
            end
        } else {
            last.max(end.saturating_sub(limit))
        };
        Ok((last, start))
    }

    /// Use the same last tick and catch-up limit as Kart::clock. A timed
    /// interval may subdivide the retained time, but cannot reclaim skipped ms.
    pub fn input_interval_start(&mut self, end: u32) -> Result<u32> {
        let (last, start) = self.retained_interval(end)?;
        if last != 0 && start > last {
            self.synchronize_clock(start as f64, true)?;
        }
        Ok(start)
    }

    pub fn synchronize_clock(&mut self, time: f64, preserve: bool) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .synchronize_clock(time, preserve)
    }
    pub fn cancel_ground_boost(&mut self) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .cancel_ground_boost()
    }
    pub fn consume_ground_boost_result(&mut self) -> Result<Option<bool>> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .consume_ground_boost_result()
    }
    pub fn queue_ground_boost(&mut self, strength: f64, duration: f64) -> Result<bool> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .queue_ground_boost(strength, duration)
    }
    pub fn locked_clock(&mut self, time: f64) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .locked_clock(time)
    }
    pub fn warp_press_protected(&mut self, active: bool) -> Result<()> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .warp_press_protected(active)
    }
    pub fn consume_rail_reset(&mut self) -> Result<bool> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .consume_rail_reset()
    }
    pub fn scene_placements(&mut self) -> Result<Vec<ScenePlacement>> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .scene_placements()
    }
    pub fn low_speed(&mut self, input: &[f64]) -> Result<bool> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .low_speed(input)
    }
    pub fn recording_sample(&mut self, time: f64) -> Result<[f64; 9]> {
        DriverReadKernel {
            driver: &*self.driver,
            kernel: &mut *self.kernel,
        }
        .recording_sample(time)
    }
}

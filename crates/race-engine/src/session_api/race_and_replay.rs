use crate::*;

impl BevyRenderer {
    pub fn story_item_reaction(
        &mut self,
        session: u32,
        race: u32,
        command: openkart_simulation::race_driver::ItemReaction,
    ) -> Result<Option<[f64; 16]>, RuntimeError> {
        crate::race_lifecycle::closed::with_driver(
            &mut *self.main_world()?,
            session,
            race,
            |driver| driver.item_reaction(command),
        )
    }
    pub fn story_local_item(
        &mut self,
        session: u32,
        race: u32,
        kind: &str,
        vector: [f64; 3],
        duration: f64,
    ) -> Result<(), RuntimeError> {
        crate::race_lifecycle::closed::with_driver(
            &mut *self.main_world()?,
            session,
            race,
            |driver| {
                use openkart_simulation::app_runtime::Kernel;
                driver.kernel().physics(|physics| {
                    match kind {
                        "booster" => physics.story_booster(duration),
                        "pull" => physics.magnet_force(vector),
                        "stop" => {
                            physics.cancel_boost();
                            physics.set_velocity(vector);
                        }
                        _ => return Err("unknown story action"),
                    }
                    Ok(())
                })
            },
        )
    }
    pub fn story_fleet_create(
        &mut self,
        source: &str,
        routes: &[f64],
    ) -> Result<u32, RuntimeError> {
        crate::race_modes::create_packed(&mut *self.main_world()?, "scenario-fleet", source, routes)
    }
    pub fn story_fleet_command(&mut self, id: u32, cmd: &str) -> Result<String, RuntimeError> {
        crate::race_modes::command(&mut *self.main_world()?, id, cmd)
    }
    pub fn story_route_drop(&mut self, pose: u32, route: u32) -> Result<(), RuntimeError> {
        self.ghost_route_owner_remove(route);
        self.ghost_owner_remove(pose);
        Ok(())
    }

    /// Emit the same camera and rider edges as a failed scenario rule.
    /// An early verdict must never be recorded as a completed lap.
    pub fn begin_story_failure(&mut self, session: u32, race: u32) -> Result<(), RuntimeError> {
        crate::race_lifecycle::edit_driver_local(
            &mut *self.main_world()?,
            session,
            race,
            |driver| {
                driver.camera_mode = 2;
                driver.finish_motion =
                    openkart_race_hud::finish::FinishOutcome::MissedTarget.rider_motion();
                Ok(())
            },
        )
    }

    pub fn story_item_eligible(&mut self, session: u32, race: u32) -> Result<bool, RuntimeError> {
        crate::race_lifecycle::closed::with_driver(
            &mut *self.main_world()?,
            session,
            race,
            |driver| Ok(driver.interaction && driver.reset_phase == 0.),
        )
    }

    pub fn story_item_destination(
        &mut self,
        session: u32,
        race: u32,
        actor: u32,
        ahead: f64,
    ) -> Result<[f64; 3], RuntimeError> {
        crate::race_lifecycle::closed::with_driver(
            &mut *self.main_world()?,
            session,
            race,
            |driver| {
                openkart_rules::race_items::geometry::route_ahead(driver.kernel(), actor, ahead)
            },
        )
    }

    pub fn story_fleet_drop(&mut self, id: u32) -> Result<(), RuntimeError> {
        crate::race_modes::drop_owner(&mut *self.main_world()?, id);
        Ok(())
    }

    pub fn race_coordinator_command(
        &mut self,
        session: u32,
        id: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::coordinator_command(&mut *self.main_world()?, session, id, op, values)
    }
    pub fn race_source_input(
        &mut self,
        session: u32,
        cancel: bool,
        values: &[f64],
    ) -> Result<Vec<u32>, RuntimeError> {
        presentation_rules::sources(&mut *self.main_world()?, session, cancel, values)
    }
    pub fn race_capabilities_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::configure_capabilities(
            &mut *self.main_world()?,
            session,
            id,
            source,
        )
    }
    pub fn race_frame_snapshot(
        &mut self,
        session: u32,
        id: u32,
        time: f64,
    ) -> Result<String, RuntimeError> {
        let frame = race_frame::read_driver(&mut *self.main_world()?, session, id, time)?;
        serde_json::to_string(&frame)
            .map_err(|_| RuntimeError::message("Full observation serialization"))
    }
    pub fn race_frame_reference(
        &mut self,
        session: u32,
        id: u32,
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::closed::with_driver(&mut *self.main_world()?, session, id, |driver| {
            let (original, kernel) = driver.parts();
            let mut reference = original.clone();
            reference.with_kernel(kernel).snapshot()
        })
    }
    pub fn race_multiplayer_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::configure_multiplayer(
            &mut *self.main_world()?,
            session,
            id,
            source,
            values,
        )
    }
    pub fn race_multiplayer_command(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<String, RuntimeError> {
        race_lifecycle::closed::command_multiplayer(&mut *self.main_world()?, session, id, source)
    }
    pub fn race_multiplayer_advance(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<String, RuntimeError> {
        race_lifecycle::closed::advance_multiplayer(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_rule_command(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<String, RuntimeError> {
        race_lifecycle::closed::command_rule(&mut *self.main_world()?, session, id, source)
    }
    pub fn race_rule_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::configure_rule(&mut *self.main_world()?, session, id, source)
    }

    pub fn race_attach_drivers(
        &mut self,
        session: u32,
        race: u32,
        positions: &[[f64; 3]],
        slots: &[u8],
        has_scene: bool,
    ) -> Result<(), RuntimeError> {
        crate::race_lifecycle::closed::grid::RaceField::attach(
            &mut *self.main_world()?,
            session,
            race,
            positions,
            slots,
            has_scene,
        )
    }
    /// Enable kart contact on a newly attached multiplayer field before its first step.
    pub fn race_enable_car_contact(&mut self, session: u32, race: u32) -> Result<(), RuntimeError> {
        crate::race_lifecycle::closed::grid::RaceField::enable_car_contact(
            &mut *self.main_world()?,
            session,
            race,
        )
    }

    pub fn race_peer_inputs(
        &mut self,
        session: u32,
        race: u32,
        inputs: &[openkart_race_core::protocol::InputFrame],
    ) -> Result<(), RuntimeError> {
        crate::race_lifecycle::closed::grid::RaceField::queue(
            &mut *self.main_world()?,
            session,
            race,
            inputs,
        )
    }
    pub fn race_driver_ranks(
        &mut self,
        session: u32,
        race: u32,
    ) -> Result<Vec<Option<u8>>, RuntimeError> {
        crate::race_lifecycle::closed::grid::RaceField::ranks(&*self.main_world()?, session, race)
    }

    pub fn race_driver_frames(
        &mut self,
        session: u32,
        race: u32,
    ) -> Result<Vec<crate::RolloutFrame>, RuntimeError> {
        crate::race_lifecycle::closed::grid::RaceField::snapshot(
            &*self.main_world()?,
            session,
            race,
        )
    }
    pub fn race_frame_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError> {
        race_frame::configure(&mut *self.main_world()?, session, id, source)
    }
    pub fn race_engine_begin(
        &mut self,
        session: u32,
        id: u32,
        request: u32,
    ) -> Result<String, RuntimeError> {
        engine_frame::begin(&mut *self.main_world()?, session, id, request)
    }
    pub fn race_engine_simulate(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<String, RuntimeError> {
        engine_frame::simulate(&mut *self.main_world()?, session, id, values, false)
    }
    pub fn race_engine_prepare(&mut self, session: u32, id: u32) -> Result<(), RuntimeError> {
        engine_frame::prepare(&mut *self.main_world()?, session, id)
    }
    pub fn race_engine_finish(&mut self, session: u32, id: u32) -> Result<(), RuntimeError> {
        engine_frame::finish(&mut *self.main_world()?, session, id)
    }
    pub fn race_engine_advance(
        &mut self,
        session: u32,
        id: u32,
        request: u32,
        values: &[f64],
    ) -> Result<String, RuntimeError> {
        engine_frame::advance(&mut *self.main_world()?, session, id, request, values)
    }
    pub fn race_engine_advance_binary(
        &mut self,
        session: u32,
        id: u32,
        request: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        engine_frame::advance_binary(&mut *self.main_world()?, session, id, request, values)
    }
    pub fn race_engine_multiplayer_advance(
        &mut self,
        session: u32,
        id: u32,
        request: u32,
        values: &[f64],
    ) -> Result<String, RuntimeError> {
        engine_frame::advance_multiplayer(&mut *self.main_world()?, session, id, request, values)
    }
    pub fn race_engine_multiplayer_advance_binary(
        &mut self,
        session: u32,
        id: u32,
        request: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        engine_frame::advance_multiplayer_binary(
            &mut *self.main_world()?,
            session,
            id,
            request,
            values,
        )
    }
    pub fn race_engine_present(
        &mut self,
        session: u32,
        id: u32,
        generation: u32,
        simulation: u32,
        presentation: u32,
    ) -> Result<String, RuntimeError> {
        engine_frame::present(
            &mut *self.main_world()?,
            session,
            id,
            engine_frame::Revision {
                generation,
                simulation,
                presentation,
            },
        )
    }
    pub fn race_frame_advance(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<String, RuntimeError> {
        race_frame::frame(&mut *self.main_world()?, session, id, values, false)
    }
    pub fn race_frame_control(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<String, RuntimeError> {
        engine_schedule::control(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_frame_control_binary(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        engine_schedule::control_binary(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_frame_take_sideband(
        &mut self,
        session: u32,
        id: u32,
    ) -> Result<Option<String>, RuntimeError> {
        race_frame::take_sideband(&mut *self.main_world()?, session, id)
    }
    pub fn race_ai_bind(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
        paths: &[f64],
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::bind_ai(&mut *self.main_world()?, session, id, source, paths)
    }
    pub fn race_audio_configure(
        &mut self,
        session: u32,
        id: u32,
        source: &str,
    ) -> Result<(), RuntimeError> {
        race_audio::configure(&mut *self.main_world()?, session, id, source)
    }
    pub fn race_audio_frame(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_audio::frame(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_audio_extract(&mut self, session: u32) -> Result<Vec<f64>, RuntimeError> {
        let world = &mut *self.main_world()?;
        crate::simulation::validate(world, session)?;
        Ok(crate::physics_observation::host_audio(world)?)
    }
    pub fn replay_local_source(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<String, RuntimeError> {
        replay_local::read(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_recording_bind(
        &mut self,
        session: u32,
        id: u32,
        recorder: u32,
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::bind_recording(&mut *self.main_world()?, session, id, recorder)
    }
    pub fn race_sound_rules(
        &mut self,
        session: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        presentation_rules::sound(&mut *self.main_world()?, session, op, values)
    }
    pub fn race_native_configure(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        race_lifecycle::closed::configure(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_native_advance(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::closed::advance(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_native_control(
        &mut self,
        session: u32,
        id: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::closed::control(&mut *self.main_world()?, session, id, values)
    }
    pub fn race_input_command(
        &mut self,
        session: u32,
        id: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::input_command(&mut *self.main_world()?, session, id, op, values)
    }
    pub fn race_driver_admit(&mut self, session: u32, race: u32) -> Result<(), RuntimeError> {
        race_lifecycle::claim_driving(&mut *self.main_world()?, session, race)
            .map_err(RuntimeError::message)
    }
    pub fn race_frame_acknowledge(
        &mut self,
        session: u32,
        race: u32,
        generation: u32,
        simulation: u32,
        accepted: bool,
    ) -> Result<bool, RuntimeError> {
        let mut world = self.main_world()?;
        race_lifecycle::validate_frame_owner(&world, session, race)?;
        Ok(race_frame::acknowledge(
            &mut world, session, race, generation, simulation, accepted,
        ))
    }
    pub fn race_lifecycle_create(
        &mut self,
        session: u32,
        best: &[f64],
        skip: bool,
    ) -> Result<u32, RuntimeError> {
        race_lifecycle::create(&mut *self.main_world()?, session, best, skip)
    }
    pub fn race_lifecycle_command(
        &mut self,
        session: u32,
        id: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        race_lifecycle::command(&mut *self.main_world()?, session, id, op, values)
    }
    pub fn race_practice_presentation(
        &mut self,
        session: u32,
        race: u32,
        time: f64,
    ) -> Result<String, RuntimeError> {
        race_practice_view::read(&mut *self.main_world()?, session, race, time)
    }
    pub fn race_practice_capture(
        &mut self,
        session: u32,
        race: u32,
        time: f64,
        allow_paused: bool,
    ) -> Result<String, RuntimeError> {
        let mut world_guard = self.main_world()?;
        let world = &mut *world_guard;
        let id = race_lifecycle::practice::command(
            world,
            session,
            race,
            15,
            &[time, allow_paused as u8 as f64],
        )?[0];
        let result = (|| {
            let presentation = race_practice_view::value(world, session, race, time)?;
            let mut value = race_lifecycle::practice::describe(world, session, race, id)?;
            value["presentation"] = presentation;
            serde_json::to_string(&value)
                .map_err(|_| RuntimeError::message("Practice capture serialization failed"))
        })();
        if result.is_err() {
            let _ = race_lifecycle::practice::command(world, session, race, 17, &[id]);
        }
        result
    }
}

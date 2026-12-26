use super::*;

impl<K: crate::app_runtime::Kernel> DriverReadKernel<'_, K> {
    pub fn frame(&mut self) -> Result<DriverFrame> {
        let io = self.kernel.physics(|phase| Ok(*phase.io()))?;
        let route = self.kernel.route(|phase| phase.state(self.driver.actor))?;
        Ok(DriverFrame {
            io,
            route,
            packet: self.driver.packet.header(),
            reset_phase: self.driver.reset_phase,
            reset_start: self.driver.reset_start,
            interaction: self.driver.interaction,
            pose_revision: self.driver.pose_revision,
            elapsed: self.driver.elapsed,
            gauge_full: self.driver.gauge_full,
            effects: Vec::new(),
        })
    }
    pub(super) fn capability_io(&mut self) -> Result<()> {
        if self.driver.shared_course {
            // The world supplied the previous contact list before any timed segment.
            return Ok(());
        }
        self.kernel.physics(|p| {
            p.configure_environment(
                self.driver.moving_road.map(|(id, _)| id),
                self.driver.rail_capture,
            );
            Ok(())
        })?;
        self.driver.track_events.prepare(self.kernel)
    }
    pub(super) fn route_event(&mut self, status: i32) -> Result<RouteEvent> {
        let transition = self.kernel.route(|phase| phase.transition())?;
        let section = transition.section;
        let surface = transition.surface;
        let tag = self
            .driver
            .surfaces
            .get(surface)
            .ok_or("Unregistered native route surface ID")?;
        let entering = status == 2;
        let next = transition.next;
        let suffix = match (entering, next) {
            (true, true) => ":in:next",
            (true, false) => ":in:prev",
            (false, true) => ":out:next",
            (false, false) => ":out:prev",
        };
        let frame = transition.frame;
        Ok(RouteEvent {
            tag: format!("{tag}{suffix}"),
            frame,
            section,
            entering,
            next,
        })
    }
    pub fn route_surface(&mut self) -> Result<String> {
        let surface = self
            .kernel
            .route(|phase| phase.surface(self.driver.actor))?;
        self.driver
            .surfaces
            .get(surface)
            .cloned()
            .ok_or("Unregistered native route surface ID")
    }
    pub fn apply_route_event(&mut self, event: &RouteEvent) -> Result<()> {
        let tag = [":in:next", ":out:next", ":in:prev", ":out:prev"]
            .iter()
            .find_map(|suffix| event.tag.strip_suffix(suffix))
            .unwrap_or(&event.tag);
        if !Driver::surface_supported(tag)
            && !self
                .driver
                .registered_surfaces
                .iter()
                .any(|registered| registered == tag)
        {
            return Err("Unregistered native route listener");
        }
        if tag == "rail" || tag == "rail, norain" {
            if !event.entering && event.next {
                self.kernel.physics(|p| {
                    p.request_mode(true, 6);
                    Ok(())
                })?;
            }
            if event.entering && event.next {
                self.kernel.physics(|p| {
                    p.enter_rail();
                    Ok(())
                })?;
            }
        }
        Ok(())
    }
    pub fn kart_anchor(&mut self, upright: bool) -> Result<[f64; 16]> {
        kart_anchor_with(self.kernel, upright)
    }
    pub fn warp_next_frame(&mut self) -> Result<[f64; 9]> {
        if self.route_surface()? != "warpnext" {
            return Err("Native warp destination is unavailable");
        }
        self.kernel
            .route(|phase| phase.warp_destination(self.driver.actor))
    }
    pub(super) fn complete_contact_rail(&mut self) -> Result<Vec<RouteEvent>> {
        if !self
            .kernel
            .physics(|phase| Ok(phase.rail_wheel_contact()))?
            || self.route_surface()?.contains("rail")
        {
            return Ok(vec![]);
        }
        if !self
            .kernel
            .route(|phase| phase.has_rail_exit(self.driver.actor))?
        {
            return Ok(vec![]);
        }
        let Some(radius) = self.driver.rail_capture else {
            return Err("Native rail landing requires capture distance");
        };
        let position = self.position()?;
        let Some(transitions) = self
            .kernel
            .route(|phase| phase.land_on_rail(self.driver.actor, radius, position))?
        else {
            return Ok(vec![]);
        };
        let mut events = Vec::new();
        for (transition, entering) in transitions.into_iter().zip([false, true]) {
            let tag = self
                .driver
                .surfaces
                .get(transition.surface)
                .ok_or("Native rail listener missing")?;
            if !tag.is_empty() {
                events.push(RouteEvent {
                    tag: format!("{tag}:{}:next", if entering { "in" } else { "out" }),
                    frame: transition.frame,
                    section: transition.section,
                    entering,
                    next: true,
                });
            }
        }
        Ok(events)
    }
    pub(super) fn values(&mut self, offset: usize, count: usize) -> Result<Vec<f64>> {
        values_with(self.kernel, offset, count)
    }
    pub(super) fn put(&mut self, offset: usize, values: &[f64]) -> Result<()> {
        put_with(self.kernel, offset, values)
    }
    pub(super) fn flag(&mut self, id: Flag) -> Result<bool> {
        flag_with(self.kernel, id)
    }
    pub(super) fn set_flag(&mut self, id: Flag, value: bool) -> Result<()> {
        set_flag_with(self.kernel, id, value)
    }
    pub(super) fn position(&mut self) -> Result<[f64; 3]> {
        self.kernel.physics(|phase| Ok(phase.position()))
    }
    pub fn route(&mut self) -> Result<Vec<f64>> {
        Ok(self
            .kernel
            .route(|phase| phase.state(self.driver.actor))?
            .to_vec())
    }
    pub fn motion_lock(&mut self, locked: bool) -> Result<()> {
        self.set_flag(Flag::RaceMotionLocked, locked)
    }
    pub fn acknowledge(&mut self, mask: u32) -> Result<()> {
        if mask & 63 == 0 {
            return Ok(());
        }
        self.kernel.physics(|phase| {
            phase.acknowledge(mask);
            Ok(())
        })
    }
    pub fn input(&mut self, input: &[f64]) -> Result<()> {
        self.kernel.physics(|phase| {
            phase.set_drive_input(input);
            Ok(())
        })
    }
    pub fn consume_team_charge(&mut self) -> Result<f64> {
        self.kernel.physics(|phase| Ok(phase.consume_team_charge()))
    }
    pub(super) fn cancel_boost(&mut self) -> Result<()> {
        self.kernel.physics(|p| {
            p.cancel_boost();
            Ok(())
        })?;
        Ok(())
    }
    pub fn synchronize_clock(&mut self, time: f64, preserve: bool) -> Result<()> {
        self.kernel.physics(|phase| {
            phase.synchronize_clock(time, preserve);
            Ok(())
        })
    }
    pub fn cancel_ground_boost(&mut self) -> Result<()> {
        self.kernel.physics(|p| {
            p.clear_ground_boost();
            Ok(())
        })?;
        Ok(())
    }
    pub fn consume_ground_boost_result(&mut self) -> Result<Option<bool>> {
        self.kernel.physics(|p| Ok(p.consume_ground_boost_result()))
    }
    pub fn queue_ground_boost(&mut self, strength: f64, duration: f64) -> Result<bool> {
        self.kernel
            .physics(|p| Ok(p.queue_ground_boost(strength, duration)))
    }
    pub fn locked_clock(&mut self, time: f64) -> Result<()> {
        self.synchronize_clock(time, self.driver.check_framerate)
    }
    pub fn warp_press_protected(&mut self, active: bool) -> Result<()> {
        self.set_flag(Flag::PressProtected1C0, active)
    }
    pub fn consume_rail_reset(&mut self) -> Result<bool> {
        self.kernel.physics(|phase| {
            let value = phase.flag(Flag::RailResetRequest);
            phase.set_flag(Flag::RailResetRequest, false);
            Ok(value)
        })
    }
    pub fn scene_placements(&mut self) -> Result<Vec<ScenePlacement>> {
        let convert = [
            1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
        ];
        let mut result = Vec::new();
        for item in &self.driver.maps {
            let state = item.state(self.kernel)?;
            let map = crate::scene_math::multiply(convert, item.anchor);
            for &(phase, scene) in &item.models {
                let visible = state.phase == phase as f64;
                result.push(ScenePlacement {
                    scene,
                    parent: map,
                    visible,
                    restart_at: state.phase_start.filter(|_| visible),
                });
            }
            if let Some(scene) = item.affect_scene {
                result.push(ScenePlacement {
                    scene,
                    parent: crate::scene_math::multiply(convert, item.affect_anchor),
                    visible: state.effect_active,
                    restart_at: state.effect_active.then_some(state.effect_start),
                });
            }
        }
        if let Some((scene, anchor)) = self.driver.dynamic_affect {
            result.push(ScenePlacement {
                scene,
                parent: crate::scene_math::multiply(convert, anchor),
                visible: true,
                restart_at: None,
            });
        }
        Ok(result)
    }
    pub fn low_speed(&mut self, input: &[f64]) -> Result<bool> {
        if !(crate::f(input[0]) > 0. || crate::f(input[1]) > 0.)
            || !self.driver.interaction
            || self.flag(Flag::FullPhysicsBypass)?
        {
            return Ok(false);
        }
        let [x, y, z] = self.kernel.physics(|phase| Ok(phase.velocity()))?;
        let f = crate::f;
        Ok(!(f(f(f(x * x) + f(z * z)) + f(y * y)) > f(1.)))
    }
    pub fn recording_sample(&mut self, time: f64) -> Result<[f64; 9]> {
        let mut sample = self
            .kernel
            .physics(|phase| Ok(phase.recording_sample(time)))?;
        let request = crate::app_runtime::ksv_motion_bits(f64::from(self.driver.finish_motion));
        sample[8] = f64::from(sample[8] as u32 | request);
        Ok(sample)
    }
}

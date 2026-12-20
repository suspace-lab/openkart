use super::*;

impl Driver {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn configure_capabilities(&mut self, source: &str) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .configure_capabilities(source)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn update_moving_roads(&mut self, time: f64) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .update_moving_roads(time)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn rebase_moving_road(&mut self) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .rebase_moving_road()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn reset_track_render(&mut self) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .reset_track_render()
    }
    pub fn take_expired_event_effects(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.track_events.expired)
    }
    pub fn configure_registered_surfaces(
        &mut self,
        surfaces: Vec<String>,
        registered: &[String],
    ) -> Result<()> {
        if self.surfaces_bound && self.surfaces != surfaces {
            return Err("Native route binding table cannot be replaced by a listener owner");
        }
        if surfaces.is_empty()
            || surfaces.len() > 4096
            || surfaces
                .iter()
                .any(|s| s.len() > 256 || !(Self::surface_supported(s) || registered.contains(s)))
        {
            return Err("Unregistered native route listener");
        }
        self.surfaces = surfaces;
        self.registered_surfaces = registered.to_vec();
        self.listeners_ready = true;
        Ok(())
    }
    pub(super) fn require_route_listeners(&self) -> Result<()> {
        if !self.surfaces_bound {
            return Err("Missing native track bindings");
        }
        if self.listeners_ready {
            Ok(())
        } else {
            Err("Unregistered native route listener")
        }
    }
    pub(super) fn surface_supported(tag: &str) -> bool {
        let numeric = |text: &str, count: usize| {
            let parts: Vec<_> = text.trim_end().split(',').collect();
            parts.len() == count
                && parts
                    .iter()
                    .all(|v| !v.is_empty() && v.bytes().all(|x| x.is_ascii_digit()))
        };
        if tag.starts_with("shake") {
            return numeric(&tag[5..], 2);
        }
        if tag.starts_with("wave") {
            return numeric(&tag[4..], 4);
        }
        !(tag == "petSuccess"
            || tag == "flyingPetDisable"
            || tag == "flyingPetEnable"
            || tag.starts_with("event")
            || tag.contains("rail") && tag != "rail" && tag != "rail, norain")
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn route_surface(&self) -> Result<String> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .route_surface()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn apply_route_event(&self, event: &RouteEvent) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .apply_route_event(event)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn kart_anchor(&self, upright: bool) -> Result<[f64; 16]> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .kart_anchor(upright)
    }
    pub fn configure_body_scale(&mut self, scale: f64) -> Result<()> {
        if !scale.is_finite() || scale <= 0. {
            return Err("Invalid native race body scale");
        }
        self.body_scale = scale;
        Ok(())
    }
    pub fn collision_scale(&self) -> [f64; 3] {
        let scale = self.packet.primary_scale();
        if self.body_scale == 1. {
            scale
        } else {
            scale.map(|axis| crate::f(axis * self.body_scale))
        }
    }
    pub fn kart_anchor_from_client(
        position: [f64; 3],
        basis: [[f64; 3]; 3],
        upright: bool,
    ) -> [f64; 16] {
        if upright {
            let forward_x = -basis[1][0];
            let forward_z = basis[1][1];
            let f = crate::f;
            let length = f(f(f(forward_x * forward_x) + f(forward_z * forward_z)).sqrt());
            let x = if length == 0. {
                forward_x
            } else {
                f(forward_x / length)
            };
            let z = if length == 0. {
                forward_z
            } else {
                f(forward_z / length)
            };
            [
                z,
                x,
                0.,
                0.,
                -x,
                z,
                0.,
                0.,
                0.,
                0.,
                1.,
                0.,
                position[0],
                position[1],
                position[2],
                1.,
            ]
        } else {
            [
                basis[0][0],
                basis[0][1],
                basis[0][2],
                0.,
                basis[1][0],
                basis[1][1],
                basis[1][2],
                0.,
                basis[2][0],
                basis[2][1],
                basis[2][2],
                0.,
                position[0],
                position[1],
                position[2],
                1.,
            ]
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn apply_affect_sample(
        &mut self,
        anchor: [f64; 16],
        basis: [f64; 16],
        kind: u32,
    ) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .apply_affect_sample(anchor, basis, kind)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn map_affect(
        &mut self,
        scene: u32,
        node: u32,
        kind: u32,
        time: f64,
        anchor: Option<[f64; 16]>,
    ) -> Result<[f64; 16]> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .map_affect(scene, node, kind, time, anchor)
    }
    pub fn release_dynamic_affect(&mut self, scene: u32) {
        if self.dynamic_affect.is_some_and(|v| v.0 == scene) {
            self.dynamic_affect = None;
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn map_item_affect(&mut self, banana: bool, active: bool) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .map_item_affect(banana, active)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn apply_item_pose(&mut self, position: &[f64], basis: Option<&[f64]>) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .apply_item_pose(position, basis)
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn warp_next_frame(&self) -> Result<[f64; 9]> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverReadKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .warp_next_frame()
    }
    pub fn defer_warp_rail(&mut self) {
        self.pending_warp_rail = true;
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn complete_warp_rail(&mut self) -> Result<Vec<RouteEvent>> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .complete_warp_rail()
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn configure_maps(&mut self, values: &[f64]) -> Result<()> {
        let mut kernel = crate::app_runtime::LegacyKernel;
        DriverKernel {
            driver: self,
            kernel: &mut kernel,
        }
        .configure_maps(values)
    }
}

impl<K: crate::app_runtime::Kernel> DriverKernel<'_, K> {
    pub fn kernel(&mut self) -> &mut K {
        self.kernel
    }
    pub fn parts(&mut self) -> (&mut Driver, &mut K) {
        (self.driver, self.kernel)
    }
    pub fn configure_surfaces(&mut self, surfaces: Vec<String>) -> Result<()> {
        self.driver.configure_surfaces(surfaces)
    }
    pub fn configure_capabilities(&mut self, source: &str) -> Result<()> {
        if source.len() > 16_777_216 {
            return Err("Native track capability budget");
        }
        let value: serde_json::Value =
            serde_json::from_str(source).map_err(|_| "Invalid native track capabilities")?;
        let surfaces: Vec<String> = serde_json::from_value(value["surfaces"].clone())
            .map_err(|_| "Missing native route surface bindings")?;
        if self.driver.surfaces_bound && self.driver.surfaces != surfaces {
            return Err("Native route binding table cannot be replaced by a listener owner");
        }
        let event_count = value["events"]
            .as_array()
            .ok_or("Missing native event bindings")?
            .len();
        let events = event_sources::Events::configure(self.kernel, &value["events"])?;
        let moving_value = value
            .get("movingRoadId")
            .ok_or("Missing native moving road binding")?;
        let moving = if !moving_value.is_null() {
            let id = moving_value.as_u64().ok_or("Invalid moving road source")?;
            let id = u32::try_from(id).map_err(|_| "Invalid moving road source")?;
            let last = self.kernel.buffer(5, 4, id, 0, 1, None)?[0];
            Some((id, crate::app_runtime::number_word(last)))
        } else {
            None
        };
        let rail_value = value
            .get("railCaptureDistance")
            .ok_or("Missing native rail capture binding")?;
        let rail = if rail_value.is_null() {
            None
        } else {
            Some(
                rail_value
                    .as_f64()
                    .ok_or("Invalid native rail capture distance")?,
            )
        };
        if rail.is_some_and(|v| !v.is_finite() || v < 0.) {
            return Err("Invalid native rail capture distance");
        }
        if event_count != self.driver.packet.event_rows() {
            return Err("Native event bindings disagree with physics definitions");
        }
        if self.driver.packet.has_rail_rows() && rail.is_none() {
            return Err("Native rail roads require capture distance");
        }
        self.kernel
            .route(|p| p.validate_driver_bindings(&surfaces, event_count))?;
        if !self.driver.surfaces_bound {
            let index = self
                .kernel
                .route(|phase| phase.surface(self.driver.actor))?;
            let initial = surfaces
                .get(index)
                .ok_or("Unregistered native route surface ID")?;
            self.driver.route_presentation.initialize(initial);
        }
        // Binding IDs never grants permission to consume mode-specific tags.
        // Rule admission may follow cold preparation, before the first frame.
        self.driver.listeners_ready = surfaces
            .iter()
            .all(|s| Driver::surface_supported(s) || self.driver.registered_surfaces.contains(s));
        self.driver.surfaces = surfaces;
        self.driver.surfaces_bound = true;
        self.driver.track_events = events;
        self.driver.moving_road = moving;
        self.driver.rail_capture = rail;
        self.capability_io()
    }
    pub fn update_moving_roads(&mut self, time: f64) -> Result<()> {
        if let Some((id, last)) = self.driver.moving_road {
            let now = crate::app_runtime::number_word(time);
            let elapsed = now.wrapping_sub(if last == 0 { now } else { last });
            self.kernel.update_road(id, elapsed, false)?;
            self.driver.moving_road = Some((id, now));
        }
        Ok(())
    }
    pub fn rebase_moving_road(&mut self) -> Result<()> {
        if let Some((id, _)) = self.driver.moving_road {
            self.kernel.update_road(id, 0, true)?;
            self.kernel.buffer(5, 4, id, 0, 1, Some(&[0.]))?;
            self.driver.moving_road = Some((id, 0));
        }
        Ok(())
    }
    pub fn reset_track_render(&mut self) -> Result<()> {
        self.rebase_moving_road()?;
        self.driver.track_events.reset(self.kernel)
    }
    pub fn take_expired_event_effects(&mut self) -> Vec<u32> {
        self.driver.take_expired_event_effects()
    }
    pub fn configure_registered_surfaces(
        &mut self,
        surfaces: Vec<String>,
        registered: &[String],
    ) -> Result<()> {
        self.driver
            .configure_registered_surfaces(surfaces, registered)
    }
    pub fn configure_body_scale(&mut self, scale: f64) -> Result<()> {
        self.driver.configure_body_scale(scale)
    }
    pub fn collision_scale(&mut self) -> [f64; 3] {
        self.driver.collision_scale()
    }
    pub fn apply_affect_sample(
        &mut self,
        anchor: [f64; 16],
        basis: [f64; 16],
        kind: u32,
    ) -> Result<()> {
        apply_affect_sample_with(
            self.kernel,
            &mut self.driver.affect_basis,
            anchor,
            basis,
            kind,
        )
    }
    pub fn map_affect(
        &mut self,
        scene: u32,
        node: u32,
        kind: u32,
        time: f64,
        anchor: Option<[f64; 16]>,
    ) -> Result<[f64; 16]> {
        let anchor = if kind == 1 {
            self.kart_anchor(false)?
        } else {
            anchor
                .or_else(|| {
                    self.driver
                        .dynamic_affect
                        .filter(|v| v.0 == scene)
                        .map(|v| v.1)
                })
                .ok_or("Dynamic affect anchor missing")?
        };
        let basis = self.kernel.scene_sample(scene, node, time)?;
        self.apply_affect_sample(anchor, basis, kind)?;
        self.driver.dynamic_affect = Some((scene, anchor));
        let convert = [
            1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
        ];
        Ok(crate::scene_math::multiply(convert, anchor))
    }
    pub fn release_dynamic_affect(&mut self, scene: u32) {
        self.driver.release_dynamic_affect(scene)
    }
    pub fn map_item_affect(&mut self, banana: bool, active: bool) -> Result<()> {
        self.set_flag(
            if banana {
                Flag::DriveSteeringSuppressed
            } else {
                Flag::FullPhysicsBypass
            },
            active,
        )?;
        if !active {
            self.driver.affect_basis = None;
            self.driver.dynamic_affect = None;
        }
        Ok(())
    }
    pub fn apply_item_pose(&mut self, position: &[f64], basis: Option<&[f64]>) -> Result<()> {
        if position.len() != 3
            || position.iter().any(|v| !v.is_finite())
            || basis.is_some_and(|v| v.len() != 9 || v.iter().any(|v| !v.is_finite()))
        {
            return Err("Invalid native item pose");
        }
        self.put(kart_word::POSITION, position)?;
        if let Some(basis) = basis {
            self.put(kart_word::RIGHT, basis)?;
        }
        self.put(kart_word::VELOCITY, &[0.; 6])
    }
    pub fn defer_warp_rail(&mut self) {
        self.driver.defer_warp_rail()
    }
    pub fn complete_warp_rail(&mut self) -> Result<Vec<RouteEvent>> {
        if self.route_surface()? != "warpnext" {
            return Ok(vec![]);
        }
        let Some(frames) = self
            .kernel
            .route(|track| track.complete_warp_rail(self.driver.actor, &self.driver.surfaces))?
        else {
            return Ok(vec![]);
        };
        let events = vec![
            RouteEvent {
                tag: "warpnext:out:next".into(),
                frame: frames.source_frame,
                section: frames.source_section,
                entering: false,
                next: true,
            },
            RouteEvent {
                tag: format!("{}:in:next", frames.destination_tag),
                frame: frames.destination_frame,
                section: frames.destination_section,
                entering: true,
                next: true,
            },
        ];
        for event in &events {
            self.apply_route_event(event)?;
        }
        Ok(events)
    }
    pub fn configure_maps(&mut self, values: &[f64]) -> Result<()> {
        let (&map_count, rows) = values.split_first().ok_or("Native map-item count")?;
        if map_count < 0. || map_count > 512. || map_count.fract() != 0. {
            return Err("Native map-item count");
        }
        let mut rows = rows;
        let mut maps = Vec::new();
        for id in 0..map_count as u32 {
            let (&length, rest) = rows.split_first().ok_or("Native map-item layout")?;
            let (row, remaining) = rest
                .split_at_checked(length as usize)
                .ok_or("Native map-item layout")?;
            maps.push(maps::Item::parse_with(self.kernel, id, row)?);
            rows = remaining;
        }
        if !rows.is_empty() {
            return Err("Native map-item trailing values");
        }
        self.driver.maps = maps;
        Ok(())
    }
    pub(super) fn map_handlers(&mut self, time: f64, pair: bool) -> Result<()> {
        let Driver {
            maps,
            events,
            affect_basis,
            interaction,
            ..
        } = self.driver;
        let mut context = maps::MapContext {
            kernel: self.kernel,
            events,
            affect_basis,
            interaction,
        };
        for item in maps {
            if pair {
                item.slot13(&mut context, time)?;
            } else {
                item.slot12(&mut context, time)?;
            }
        }
        Ok(())
    }
    pub fn map_press(&mut self, action: u32, time: f64) {
        for item in &mut self.driver.maps {
            item.press(action, time);
        }
    }
    pub fn map_authority(&mut self, enabled: bool, kind: Option<crate::track::MapItemKind>) {
        for item in &mut self.driver.maps {
            item.authority(enabled && kind.is_none_or(|kind| item.kind() == kind));
        }
    }
    pub fn pending_map_contacts(&self) -> Vec<serde_json::Value> {
        self.driver
            .maps
            .iter()
            .filter_map(maps::Item::pending)
            .collect()
    }
    pub fn resolve_map_contact(
        &mut self,
        index: u32,
        token: u32,
        outcome: &str,
        at: f64,
    ) -> Result<bool> {
        let Driver {
            maps,
            events,
            affect_basis,
            interaction,
            ..
        } = self.driver;
        let Some(item) = maps.get_mut(index as usize) else {
            return Ok(false);
        };
        let mut context = maps::MapContext {
            kernel: self.kernel,
            events,
            affect_basis,
            interaction,
        };
        item.resolve(&mut context, token, outcome, at)
    }
    pub fn restart(&mut self) -> Result<()> {
        // Reuse the admitted initial numerical/configuration image. No model
        // snapshot is re-uploaded when the user chooses Retry.
        self.kernel.physics(|p| {
            *p.values_mut() = self.driver.initial_values;
            *p.flags_mut() = self.driver.initial_flags;
            *p.io_mut() = self.driver.initial_io;
            p.clear_booster_hud_event();
            Ok(())
        })?;
        self.driver.packet.clone_from(&self.driver.initial_packet);
        self.driver.local_item_effects = Default::default();
        self.driver.wrong_way.reset();
        self.kernel.drift_initialize()?;
        self.capability_io()?;
        self.driver
            .team_queue
            .clone_from(&self.driver.initial_team_queue);
        self.driver.pose_revision = self
            .pose_revision
            .checked_add(2)
            .ok_or("Pose revision exhausted")?;
        self.driver.reset_phase = 0.;
        self.driver.reset_start = 0.;
        self.driver.interaction = true;
        self.driver.affect_basis = None;
        self.driver.events.clear();
        self.driver.gauge_full = false;
        self.driver.elapsed = 0.;
        self.driver.camera_mode = 0;
        self.driver.finish_motion = 0;
        // Retry owns the resident track state as well as the numerical kart
        // image: rebase moving-road clocks and rearm every track event before
        // the fresh route pose is exposed to the host.
        self.reset_track_render()?;
        let position = self.position()?;
        self.driver.previous.copy_from_slice(&position);
        self.kernel
            .route(|phase| phase.initialize(self.driver.actor, position))
            .map_err(|_| "Native restart route rejected")?;
        let start_surface = self
            .kernel
            .route(|phase| phase.surface(self.driver.actor))?;
        let start_surface = self
            .driver
            .surfaces
            .get(start_surface)
            .ok_or("Native restart start surface is unregistered")?;
        self.driver.route_presentation.reset(start_surface);
        // Original attach destroys/recreates map-item rule owners. Resident
        // motion assets remain in the same World and start on their next slot12.
        for (id, item) in self.driver.maps.iter_mut().enumerate() {
            item.invalidate_contact();
            let state = self
                .kernel
                .route(|track| track.map_observation(id as u32))?;
            if state.effect_active {
                self.driver
                    .events
                    .extend([7., state.tick, id as f64, 0., 0., 0.]);
            }
            self.kernel.route(|track| track.reset_map(id as u32))?;
            let _ = item;
        }
        Ok(())
    }
    pub fn enqueue_team_target(&mut self, target: f64) -> Result<()> {
        if self.values(kart_word::EXTERNAL_TEAM_GAUGE, 1)?[0] != 0.
            && target.is_finite()
            && (0. ..=1.).contains(&target)
        {
            self.driver.team_queue.push(target as f32 as f64);
        }
        Ok(())
    }
}

use crate::*;

impl BevyRenderer {
    /// Compile the selected dashboard's retained paint metadata in one call.
    /// The host registers returned aliases against the existing image handles.
    pub fn hud_dashboard_paint_json(&self, template: &str, source: &str) -> Result<String, RuntimeError> {
        let mut source = serde_json::from_str(source)
            .map_err(|error| RuntimeError::message(&error.to_string()))?;
        let aliases = openkart_race_hud::document::dashboard_paint_metadata(&mut source, template)
            .map_err(|error| RuntimeError::message(&error))?;
        Ok(serde_json::json!({"nodes": source["nodes"], "aliases": aliases}).to_string())
    }

    pub fn hud_dashboard_panels(
        &mut self,
        tree: u32,
        version: u32,
        hud: &openkart_race_hud::RaceHud,
    ) -> Result<Vec<(u32, openkart_race_hud::commands::DashboardPanelDraw)>, RuntimeError> {
        use openkart_race_hud::commands::dashboard_panel_draw;
        let world = self.hud_world()?;
        let barriers = openkart_native_ui::tree_paint::paint_barriers(&world, tree, version)
            .map_err(|error| RuntimeError::message(&error))?;
        Ok(barriers.iter().enumerate().filter_map(|(segment, barrier)| {
            let paint = hud.dashboard_panel_paint(barrier.node)?;
            Some((segment as u32, dashboard_panel_draw(barrier, paint, true)))
        }).collect())
    }

    pub fn ui_tree_slot_frame(
        &mut self,
        id: u32,
        node: u32,
        time: f64,
    ) -> Result<u32, RuntimeError> {
        ui_slots::frame(&mut *self.hud_world()?, id, node, time)
    }
    pub fn ui_tree_hud_frame(&mut self, id: u32, node: u32) -> Result<u32, RuntimeError> {
        ui_hud_direct::frame(&mut *self.hud_world()?, id, node)
    }
    /// Read the actual retained native slot output without advancing UI/physics.
    pub fn ui_tree_slot_state(&self, id: u32, node: u32) -> Result<Vec<f64>, RuntimeError> {
        ui_slots::state(&*self.diagnostic_world()?, id, node)
    }
    pub fn ui_tree_choice(
        &mut self,
        id: u32,
        node: u32,
        op: u32,
        arg: f64,
        time: f64,
    ) -> Result<String, RuntimeError> {
        ui_choices::command(&mut *self.hud_world()?, id, node, op, arg, time)
    }
    pub fn ui_tree_choices(&mut self, id: u32) -> Result<String, RuntimeError> {
        ui_choices::status(&mut *self.hud_world()?, id)
    }
    pub fn panel_create(&mut self, id: u32, source: &str, time: f64) -> Result<(), RuntimeError> {
        panel_scene::create(&mut *self.hud_world()?, id, source, time)
    }
    pub fn panel_command(
        &mut self,
        id: u32,
        op: u32,
        time: f64,
        duration: f64,
        source: f64,
    ) -> Result<(), RuntimeError> {
        panel_scene::command(&mut *self.hud_world()?, id, op, time, duration, source)
    }
    pub fn panel_prepare(&mut self, id: u32, width: f64, height: f64) -> Result<(), RuntimeError> {
        panel_scene::prepare(&mut *self.hud_world()?, id, width, height)
    }
    pub fn panel_state(&mut self, id: u32) -> Result<Vec<f64>, RuntimeError> {
        panel_scene::state(&mut *self.hud_world()?, id)
    }
    pub fn panel_remove(&mut self, id: u32) -> Result<(), RuntimeError> {
        panel_scene::remove(&mut *self.hud_world()?, id)
    }
    /// Allocate or update the shared native HUD widget owner (slot/boost
    /// controls) inside the same Main World as the retained UI tree.
    pub fn ui_widget_command(&mut self, op: u32, values: &[f64]) -> Result<Vec<f64>, RuntimeError> {
        crate::ui_widgets::command(&mut *self.hud_world()?, op, values)
    }
    pub fn hud_batch(&mut self, values: &[f64]) -> Result<Vec<u32>, RuntimeError> {
        apply_hud_batch(&mut *self.hud_world()?, values)
    }
    pub fn hud_queue(
        &mut self,
        kind: u32,
        id: u32,
        time: f64,
        value: f64,
    ) -> Result<(), RuntimeError> {
        let mut world = self.main_world()?;
        let mut queue = world.get_resource_or_init::<HudQueue>();
        if queue.0.len() == 512 * 4 {
            return Err(RuntimeError::message("HUD update budget"));
        }
        queue
            .0
            .extend([f64::from(kind), f64::from(id), time, value]);
        Ok(())
    }
    pub fn hud_flush(&mut self) -> Result<(), RuntimeError> {
        flush_pending_hud(&mut *self.main_world()?)
    }
    pub fn hud_scene_create(&mut self, session: u32, config: &str) -> Result<u32, RuntimeError> {
        hud_scene::create(&mut *self.hud_world()?, session, config)
    }
    pub fn hud_scene_command(
        &mut self,
        id: u32,
        op: u32,
        time: f64,
        value: f64,
    ) -> Result<(), RuntimeError> {
        hud_scene::command(&mut *self.hud_world()?, id, op, time, value)
    }
    pub fn hud_scene_ht_frame(
        &mut self,
        id: u32,
        time: f64,
        main: f64,
        team: f64,
        team_full_at_ms: f64,
    ) -> Result<(), RuntimeError> {
        hud_scene::ht_frame(
            &mut *self.hud_world()?,
            id,
            time,
            main,
            team,
            team_full_at_ms,
        )
    }
    pub fn hud_scene_remove(&mut self, id: u32) -> Result<(), RuntimeError> {
        hud_scene::remove(&mut *self.hud_world()?, id)
    }
    pub fn hud_scene_state(&self, id: u32) -> Result<Vec<f64>, RuntimeError> {
        hud_scene::state(&*self.hud_world()?, id)
    }
    pub fn hud_scene_peek_state(&self, id: u32) -> Result<Vec<f64>, RuntimeError> {
        hud_scene::state(&*self.diagnostic_world()?, id)
    }
    pub fn hud_geometry(
        &self,
        values: &[f32],
        depth: f32,
        position: u32,
        uv: u32,
    ) -> Result<Vec<f32>, RuntimeError> {
        hud_geometry::expand(values, depth, position as usize, uv as usize)
            .map_err(RuntimeError::message)
    }
    pub fn ui_tree_create_desktop(&mut self, source: &str) -> Result<u32, RuntimeError> {
        ui_tree_paint::create_desktop(&mut *self.main_world()?, source)
            .map_err(|e| RuntimeError::message(&e))
    }
    pub fn ui_tree_leased_images(
        &mut self,
        id: u32,
    ) -> Result<std::collections::BTreeSet<u32>, RuntimeError> {
        ui_tree_paint::leased_images(&*self.hud_world()?, id).map_err(|e| RuntimeError::message(&e))
    }
    pub fn ui_tree_discard(&mut self, id: u32, version: u32) -> Result<(), RuntimeError> {
        ui_tree_paint::discard(&mut *self.hud_world()?, id, version)
            .map_err(|e| RuntimeError::message(&e))
    }
    pub fn ui_tree_create(&mut self, source: &str) -> Result<u32, RuntimeError> {
        ui_tree::create(&mut *self.main_world()?, source)
    }
    pub fn ui_tree_patch_fields(
        &mut self,
        id: u32,
        source: &str,
        rows: &[u32],
        text: &[u16],
    ) -> Result<u32, RuntimeError> {
        ui_tree::patch_fields(&mut *self.hud_world()?, id, source, rows, text)
    }
    pub fn ui_tree_allocations(&mut self, id: u32, invalid: &[u32]) -> Result<(), RuntimeError> {
        ui_tree_paint::allocations(&mut *self.hud_world()?, id, invalid)
    }
    pub fn ui_tree_patch(&mut self, id: u32, source: &str) -> Result<u32, RuntimeError> {
        ui_tree::patch(&mut *self.hud_world()?, id, source)
    }
    pub fn ui_tree_frame(
        &mut self,
        id: u32,
        time: f64,
        frame: &[f64],
        input: &[u32],
        events: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        ui_tree_paint::advance(&mut *self.hud_world()?, id, time, frame, input, events)
    }
    pub fn ui_tree_geometry(&mut self, id: u32) -> Result<Vec<f64>, RuntimeError> {
        ui_tree::geometry(&mut *self.hud_world()?, id)
    }
    pub fn ui_tree_surface_clients(&mut self, id: u32) -> Result<Vec<f64>, RuntimeError> {
        ui_tree::surface_clients(&*self.hud_world()?, id)
    }
    pub fn ui_tree_surface_bitmaps(&mut self, id: u32) -> Result<Vec<f64>, RuntimeError> {
        ui_tree_paint::surface_bitmaps(&*self.hud_world()?, id)
    }
    pub fn ui_tree_rectangle(
        &mut self,
        id: u32,
        node: u32,
        parent: &[f64],
        source: &str,
    ) -> Result<Vec<f64>, RuntimeError> {
        ui_tree::rectangle(&mut *self.hud_world()?, id, node, parent, source)
    }
    pub fn ui_tree_arrangement(&mut self, id: u32, node: u32) -> Result<Vec<f64>, RuntimeError> {
        ui_tree::arrangement(&mut *self.hud_world()?, id, node)
    }
    pub fn ui_tree_slider(&mut self, id: u32, node: u32) -> Result<Vec<f64>, RuntimeError> {
        ui_tree::slider(&mut *self.hud_world()?, id, node)
    }
    pub fn ui_tree_slider_value(
        &mut self,
        id: u32,
        node: u32,
        x: f64,
        y: f64,
    ) -> Result<f64, RuntimeError> {
        ui_tree::slider_value(&mut *self.hud_world()?, id, node, x, y)
    }
    pub fn ui_tree_hit(&mut self, id: u32, x: f64, y: f64, mask: u32) -> Result<u32, RuntimeError> {
        ui_tree::hit(&mut *self.hud_world()?, id, x, y, mask)
    }
    pub fn ui_tree_menu(
        &mut self,
        id: u32,
        op: u32,
        button: u32,
        x: f64,
        y: f64,
    ) -> Result<Vec<u32>, RuntimeError> {
        ui_tree::menu(&mut *self.hud_world()?, id, op, button, x, y)
    }
    pub fn ui_tree_requests(&mut self, id: u32) -> Result<String, RuntimeError> {
        ui_tree_paint::requests(&mut *self.hud_world()?, id)
    }
    pub fn ui_tree_assets(
        &mut self,
        id: u32,
        source: &str,
        rows: &[u32],
        bytes: &[u8],
    ) -> Result<(), RuntimeError> {
        ui_tree_paint::resolve(&mut *self.hud_world()?, id, source, rows, bytes)
    }
    pub fn ui_tree_barriers(&mut self, id: u32, version: u32) -> Result<Vec<u32>, RuntimeError> {
        ui_tree_paint::barriers(&mut *self.hud_world()?, id, version)
    }
    pub fn ui_tree_remove(&mut self, id: u32) -> Result<(), RuntimeError> {
        let mut world = self.hud_world()?;
        ui_tree::remove(&mut world, id)?;
        crate::race_frame_presentation::solo_hud::release_tree(&mut world, id);
        Ok(())
    }
    pub fn hud_scene_flag(&mut self, id: u32, source: &str) -> Result<(), RuntimeError> {
        hud_scene::flag(&mut *self.hud_world()?, id, source)
    }
    pub fn hud_scene_driver_markers(
        &mut self,
        id: u32,
        handles: &[u32],
        tints: &[f64],
        drivers: &[Option<openkart_race_hud::scene::MarkerPose>],
    ) -> Result<(), RuntimeError> {
        hud_scene::driver_markers(&mut *self.hud_world()?, id, handles, tints, drivers)
    }

    pub fn hud_scene_markers(
        &mut self,
        id: u32,
        handles: &[u32],
        tints: &[f64],
    ) -> Result<(), RuntimeError> {
        hud_scene::markers(&mut *self.hud_world()?, id, handles, tints)
    }
}

impl BevyRenderer {
    fn hud_world(&self) -> Result<crate::cold_runtime::WorldGuard<'_>, RuntimeError> {
        let mut world = self.main_world()?;
        flush_pending_hud(&mut world)?;
        Ok(world)
    }
}

#[derive(Resource, Default)]
struct HudQueue(Vec<f64>);

pub(crate) fn flush_pending_hud(world: &mut World) -> Result<(), RuntimeError> {
    if let Some(mut queue) = world.get_resource_mut::<HudQueue>() {
        if queue.0.is_empty() {
            return Ok(());
        }
        let mut values = std::mem::take(&mut queue.0);
        let result = apply_hud_batch(world, &values);
        values.clear();
        world.resource_mut::<HudQueue>().0 = values;
        result?;
    }
    Ok(())
}

fn apply_hud_batch(world: &mut World, values: &[f64]) -> Result<Vec<u32>, RuntimeError> {
    if values.len() % 4 != 0 || values.len() > 512 * 4 || values.iter().any(|v| !v.is_finite()) {
        return Err(RuntimeError::message("Invalid HUD batch"));
    }
    // Validate the complete descriptor list before any updates. Once it is
    // admitted, runtime failures stop at the same original update boundary.
    for r in values.chunks_exact(4) {
        if ![0., 1., 2., 3., 4.].contains(&r[0])
            || r[1] < 1.
            || r[1] > u32::MAX as f64
            || r[1].fract() != 0.
            || r[2] < 0.
        {
            return Err(RuntimeError::message("Invalid HUD batch row"));
        }
        if r[0] == 0. || r[0] == 3. {
            hud_scene::validate(world, r[1] as u32)?;
        } else if r[0] == 2. {
            panel_scene::validate(world, r[1] as u32)?;
        } else if r[0] == 4. {
            if r[3] < 1. || r[3] > u32::MAX as f64 || r[3].fract() != 0. {
                return Err(RuntimeError::message("Invalid HUD node"));
            }
            ui_hud_direct::binding(world, r[1] as u32, r[3] as u32)?;
        } else {
            if r[3] < 1. || r[3] > u32::MAX as f64 || r[3].fract() != 0. {
                return Err(RuntimeError::message("Invalid slot node"));
            }
            ui_slots::binding(world, r[1] as u32, r[3] as u32)?;
        }
    }
    let mut result = Vec::new();
    for r in values.chunks_exact(4) {
        if r[0] == 0. {
            hud_scene::command(world, r[1] as u32, 0, r[2], r[3])?;
        } else if r[0] == 3. {
            hud_scene::command(world, r[1] as u32, 4, r[2], r[3])?;
        } else if r[0] == 2. {
            panel_scene::command(world, r[1] as u32, 0, r[2], 0., 0.)?;
        } else if r[0] == 4. {
            let revision = ui_hud_direct::frame(world, r[1] as u32, r[3] as u32)?;
            result.extend([r[1] as u32, revision]);
        } else {
            let revision = ui_slots::frame(world, r[1] as u32, r[3] as u32, r[2])?;
            result.extend([r[1] as u32, revision]);
        }
    }
    Ok(result)
}

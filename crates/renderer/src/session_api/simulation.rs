use crate::*;

impl BevyRenderer {
    pub fn simulation_operations(&self) -> String {
        openkart_simulation::app_runtime::OPERATIONS.to_string()
    }
    pub fn simulation_begin(&mut self) -> Result<u32, RuntimeError> {
        simulation::begin(&mut *self.main_world()?)
    }
    pub fn simulation_end(&mut self, session: u32) -> Result<(), RuntimeError> {
        simulation::end(&mut *self.main_world()?, session)
    }
    /// Roll back a partially admitted candidate that has no session handle yet.
    pub fn simulation_cancel_entry(&mut self) -> Result<(), RuntimeError> {
        let mut world = self.main_world()?;
        let owner = world.resource::<simulation::Owner>();
        if owner.active {
            let session = owner.generation;
            simulation::end(&mut world, session)?;
        }
        Ok(())
    }
    pub fn simulation_release_driving(&mut self, session: u32) -> Result<(), RuntimeError> {
        simulation::release_driving(&mut *self.main_world()?, session)
    }
    pub fn simulation_batch(
        &mut self,
        session: u32,
        ops: &[u32],
        args: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        simulation::batch(&mut *self.main_world()?, session, ops, args)
    }
    pub fn simulation_read(
        &mut self,
        session: u32,
        domain: u32,
        kind: u32,
        id: u32,
        offset: u32,
        count: u32,
    ) -> Result<Vec<f64>, RuntimeError> {
        simulation::buffer(
            &mut *self.main_world()?,
            session,
            domain,
            kind,
            id,
            offset,
            count,
            None,
        )
    }
    pub fn simulation_write(
        &mut self,
        session: u32,
        domain: u32,
        kind: u32,
        id: u32,
        offset: u32,
        values: &[f64],
    ) -> Result<(), RuntimeError> {
        simulation::buffer(
            &mut *self.main_world()?,
            session,
            domain,
            kind,
            id,
            offset,
            values.len() as u32,
            Some(values),
        )?;
        Ok(())
    }
    pub fn simulation_stage_prepare(
        &mut self,
        session: u32,
        ops: &[u32],
        args: &[f64],
        write: &[u32],
    ) -> Result<u32, RuntimeError> {
        stages::prepare(&mut *self.main_world()?, session, ops, args, write)
    }
    pub fn simulation_stage_remove(
        &mut self,
        session: u32,
        stage: u32,
    ) -> Result<(), RuntimeError> {
        stages::remove(&mut *self.main_world()?, session, stage)
    }
    pub fn simulation_stage_run(
        &mut self,
        session: u32,
        stage: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        stages::execute(&mut *self.main_world()?, session, stage, values, false)
    }
    /// One status command may submit a frame only on the caller's expected
    /// result. Unexpected status codes return before App.update or GPU submission.
    pub fn simulation_stage_frame(
        &mut self,
        session: u32,
        stage: u32,
        values: &[f64],
        view: u32,
        time: f64,
        expected: f64,
    ) -> Result<f64, RuntimeError> {
        if !time.is_finite() || time < 0. || time > 9_007_199_254_740_991. || !expected.is_finite()
        {
            return Err(RuntimeError::message("Invalid prepared frame arguments"));
        }
        if !self
            .main_world()?
            .resource::<views::Handles>()
            .views
            .contains_key(&view)
        {
            return Err(RuntimeError::message("Stale view"));
        }
        let results = stages::execute(&mut *self.main_world()?, session, stage, values, true)?;
        let status = results[0];
        if status == expected {
            self.frame_view(view, time)?;
        }
        Ok(status)
    }
    pub fn simulation_stats(&mut self, session: u32) -> Result<Vec<u32>, RuntimeError> {
        simulation::stats(&mut *self.main_world()?, session)
    }
    pub fn bind_scene_actor(
        &mut self,
        session: u32,
        view: u32,
        actor: u32,
        scene: u32,
        node: u32,
    ) -> Result<(), RuntimeError> {
        simulation::bind(&mut *self.main_world()?, session, view, actor, scene, node)
    }
    pub fn unbind_scene_actor(&mut self, view: u32, actor: u32) -> Result<(), RuntimeError> {
        simulation::unbind(&mut *self.main_world()?, view, actor)
    }
    pub fn map_normals(
        &mut self,
        view: u32,
        geometry: u32,
        normals: &[f32],
    ) -> Result<(), RuntimeError> {
        world_scene::edit(&mut *self.main_world()?, view, |m| {
            let g = m
                .instance
                .geometries
                .get_mut(geometry as usize)
                .ok_or("Stale actor geometry")?;
            if normals.len() != g.vertices.len() / 3 || normals.iter().any(|v| !v.is_finite()) {
                return Err("Invalid actor normals");
            }
            g.normals = normals.to_vec().into();
            Ok(())
        })
    }
    pub fn simulation_buffer_length(
        &mut self,
        session: u32,
        domain: u32,
        kind: u32,
        id: u32,
    ) -> Result<u32, RuntimeError> {
        let mut world_guard = self.main_world()?;
        let world = &mut *world_guard;
        simulation::validate(world, session)?;
        let len = openkart_simulation::app_runtime::buffer_len_in_world(world, domain, kind, id)
            .map_err(RuntimeError::message)?;
        u32::try_from(len)
            .map_err(|_| RuntimeError::message("Simulation buffer exceeds u32 capacity"))
    }
    pub fn kart_outer_frame(
        &mut self,
        session: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        let mut world_guard = self.main_world()?;
        let world = &mut *world_guard;
        simulation::validate(world, session)?;
        use openkart_simulation::app_runtime::{with_kernel, Kernel};
        with_kernel(world, |kernel| kernel.outer_frame(values, |_| Ok(())))
            .map_err(RuntimeError::message)
    }
    pub fn simulation_scene_resource(
        &mut self,
        session: u32,
        scene: u32,
        op: u32,
        values: &[f64],
    ) -> Result<Vec<f64>, RuntimeError> {
        asset_core_scene::access(&mut *self.main_world()?, session, scene, op, values)
    }
    /// With no visual handle, select additional roots and exclusions. Once the
    /// visual variant is installed, resolve ordered mirror and retain rows.
    pub fn simulation_track_projection_json(
        &mut self,
        session: u32,
        authority: u32,
        visual: Option<u32>,
        plan: &str,
    ) -> Result<String, RuntimeError> {
        asset_core_scene::track_projection_json(
            &*self.main_world()?, session, authority, visual, plan,
        )
    }

    pub fn simulation_raw_scene(
        &mut self,
        session: u32,
        asset: &asset_resources::ResourceAsset,
        roots: &[u32],
    ) -> Result<String, RuntimeError> {
        asset_core_scene::create(&mut *self.main_world()?, session, asset, roots)
    }
}

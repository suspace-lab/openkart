//! Direct ECS authority for the static-road SoA and its ordered query scratch.
//! Legacy commands lend the same stable Box; typed consumers borrow it through
//! Query<&mut RoadColumns> without entering the Core/TLS compatibility scope.
use crate::{kart::storage::Columns, World};
use bevy_ecs::prelude::Component;

#[derive(Component)]
pub struct RoadColumns {
    pub(crate) state: Option<Box<Option<World>>>,
    revision: u64,
}
impl Columns for RoadColumns {
    type State = Option<World>;
    fn new(state: Box<Self::State>) -> Self {
        Self {
            state: Some(state),
            revision: 0,
        }
    }
    #[cfg(any(test, feature = "test-fixtures"))]
    fn state(&self) -> &Option<Box<Self::State>> {
        &self.state
    }
    fn state_mut(&mut self) -> &mut Option<Box<Self::State>> {
        &mut self.state
    }
    fn written(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}
impl RoadColumns {
    pub(crate) fn exchange(
        &mut self,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.state
            .as_deref_mut()
            .ok_or("Native road phase active")?
            .as_mut()
            .ok_or("Road not configured")?
            .exchange(kind, offset, count, input)
    }
    pub(crate) fn normals(
        &mut self,
        values: &[f64],
        output: &mut [[f64; 3]],
    ) -> Result<usize, i32> {
        let road = self.state.as_deref_mut().ok_or(-20)?.as_mut().ok_or(-20)?;
        self.revision = self.revision.wrapping_add(1);
        road.simulation_normals(values, output)
    }
    pub(crate) fn contacts(&mut self, values: &[f64; 15]) -> Result<Vec<[f64; 3]>, i32> {
        let road = self.state.as_deref_mut().ok_or(-20)?.as_mut().ok_or(-20)?;
        self.revision = self.revision.wrapping_add(1);
        let mut out = Vec::new();
        road.simulation_contacts(values, |v| out.push(v))?;
        Ok(out)
    }
    pub fn phase_active(&self) -> bool {
        self.state.is_none()
    }
    pub fn access_revision(&self) -> u64 {
        self.revision
    }
    pub fn triangles(&self) -> Option<&[f64]> {
        Some(&self.state.as_deref()?.as_ref()?.geometry.triangles)
    }
    pub fn input(&self) -> Option<&[f64]> {
        Some(&self.state.as_deref()?.as_ref()?.input)
    }
    pub fn output(&self) -> Option<&[f64]> {
        Some(&self.state.as_deref()?.as_ref()?.output)
    }
    #[inline(always)]
    pub(crate) fn ray(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
        walls: bool,
    ) -> Result<Option<(usize, f64, [f64; 3])>, i32> {
        let road = self.state.as_deref_mut().ok_or(-20)?.as_mut().ok_or(-20)?;
        self.revision = self.revision.wrapping_add(1);
        road.simulation_ray(origin, direction, walls)
    }
}
impl World {
    pub(crate) fn exchange(
        &mut self,
        kind: u32,
        offset: usize,
        count: usize,
        input: Option<&[f64]>,
    ) -> crate::app_runtime::Result<Vec<f64>> {
        self.access_buffer(
            kind,
            &crate::app_runtime::BufferExchange {
                offset,
                count,
                input,
            },
        )
    }

    pub(crate) fn access_buffer<A: crate::app_runtime::BufferAccess>(
        &mut self,
        kind: u32,
        access: &A,
    ) -> crate::app_runtime::Result<A::Output> {
        match kind {
            0 => access.shared(&mut self.geometry, |g| &g.triangles, |g| &mut g.triangles),
            1 => access.shared(&mut self.geometry, |g| &g.centers, |g| &mut g.centers),
            2 => access.access(&mut self.input),
            3 => access.access(&mut self.output),
            _ => Err("Unknown road buffer"),
        }
    }
}

//! Ordered cross-domain queries injected into the existing substep kernel.
use super::*;
pub(crate) trait StepEnvironment {
    fn static_ray(&mut self, o: V, d: V, walls: bool) -> Result<Option<(usize, f64, V)>, i32>;
    fn dynamic_ray(
        &mut self,
        h: u32,
        o: V,
        d: V,
        walls: bool,
        latest: bool,
    ) -> Result<Option<(usize, f64, V, V)>, i32>;
    fn placement(&mut self, _handle: u32, _triangle: usize) -> Option<usize> {
        None
    }
    fn static_normals(&mut self, values: &[f64], output: &mut [V]) -> Result<usize, i32>;
    fn dynamic_normals(&mut self, h: u32, values: &[f64], output: &mut [V]) -> Result<usize, i32>;
    fn contact_records(
        &mut self,
        h: u32,
        values: &[f64],
        output: &mut [[f64; 8]],
    ) -> Result<usize, i32>;
    fn route_query(&mut self, op: u32, actor: u32, input: &[f64]) -> Result<[f64; 23], i32>;
    fn route_rail(&mut self, section: usize) -> bool;
    fn event(&mut self, id: u32, values: &[f64], time: f64, duration: f64, present: f64) -> i32;
}
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
pub(crate) struct LegacyEnvironment;
#[cfg(any(not(feature = "app-world"), test, feature = "test-fixtures"))]
impl StepEnvironment for LegacyEnvironment {
    fn static_ray(&mut self, o: V, d: V, w: bool) -> Result<Option<(usize, f64, V)>, i32> {
        crate::simulation_ray(o, d, w)
    }
    fn dynamic_ray(
        &mut self,
        h: u32,
        o: V,
        d: V,
        w: bool,
        l: bool,
    ) -> Result<Option<(usize, f64, V, V)>, i32> {
        crate::dynamic::simulation_ray(h, o, d, w, l)
    }
    fn static_normals(&mut self, v: &[f64], out: &mut [V]) -> Result<usize, i32> {
        crate::simulation_normals(v, out)
    }
    fn dynamic_normals(&mut self, h: u32, v: &[f64], out: &mut [V]) -> Result<usize, i32> {
        crate::dynamic::simulation_normals(h, v, out)
    }
    fn contact_records(&mut self, h: u32, v: &[f64], out: &mut [[f64; 8]]) -> Result<usize, i32> {
        crate::dynamic::simulation_contact_records(h, v, out)
    }
    fn route_query(&mut self, op: u32, a: u32, v: &[f64]) -> Result<[f64; 23], i32> {
        crate::track::simulation_query(op, a, v)
    }
    fn route_rail(&mut self, s: usize) -> bool {
        crate::track::simulation_rail(s)
    }
    fn event(&mut self, id: u32, v: &[f64], t: f64, d: f64, p: f64) -> i32 {
        crate::track::simulation_event(id, v, t, d, p)
    }
}
